#!/usr/bin/env node

import { createHash, createPrivateKey, createPublicKey, sign } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { basename, dirname, resolve } from "node:path";

const MAX_CATALOG_BYTES = 4 * 1024 * 1024;
const SIGNATURE_CONTEXT = Buffer.from("steward-plugin-catalog-v1\0", "utf8");
const ED25519_PKCS8_PREFIX = Buffer.from("302e020100300506032b657004220420", "hex");

function fail(message) {
  throw new Error(message);
}

function parseArgs(argv) {
  const values = new Map();
  const flags = new Set();
  const keys = [];
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index];
    if (!argument.startsWith("--")) {
      fail(`invalid argument '${argument}'`);
    }
    if (argument === "--print-public-key") {
      flags.add(argument);
      continue;
    }
    if (index + 1 >= argv.length) {
      fail(`missing value for ${argument}`);
    }
    const name = argument.slice(2);
    if (name === "key") {
      keys.push(argv[index + 1]);
    } else {
      values.set(name, argv[index + 1]);
    }
    index += 1;
  }
  return { values, flags, keys };
}

function required(values, name) {
  const value = values.get(name);
  if (!value) {
    fail(`missing required argument --${name}`);
  }
  return value;
}

function loadPrivateKey(path) {
  const contents = readFileSync(path, "utf8").trim();
  if (contents.startsWith("-----BEGIN")) {
    const key = createPrivateKey(contents);
    if (key.asymmetricKeyType !== "ed25519") {
      fail("catalog signing key must be Ed25519");
    }
    return key;
  }
  const seed = Buffer.from(contents, "base64");
  if (seed.length !== 32) {
    fail("base64 catalog signing key must decode to a 32-byte Ed25519 seed");
  }
  const key = createPrivateKey({
    key: Buffer.concat([ED25519_PKCS8_PREFIX, seed]),
    format: "der",
    type: "pkcs8",
  });
  if (key.asymmetricKeyType !== "ed25519") {
    fail("catalog signing key must be Ed25519");
  }
  return key;
}

function rawPublicKey(privateKey) {
  const exported = createPublicKey(privateKey).export({
    format: "der",
    type: "spki",
  });
  const raw = exported.subarray(exported.length - 32);
  if (raw.length !== 32) {
    fail("failed to derive the Ed25519 public key");
  }
  return raw;
}

try {
  const { values, flags, keys } = parseArgs(process.argv.slice(2));
  const catalogPath = resolve(required(values, "catalog"));
  const outputPath = resolve(values.get("output") ?? `${catalogPath}.sig`);
  if (keys.length === 0 || keys.length > 8) {
    fail("provide between 1 and 8 --key files");
  }
  const catalog = readFileSync(catalogPath);
  if (catalog.length === 0 || catalog.length > MAX_CATALOG_BYTES) {
    fail(`catalog size ${catalog.length} is outside the marketplace limit`);
  }

  const signedMessage = Buffer.concat([SIGNATURE_CONTEXT, catalog]);
  const signatures = [];
  const publicKeys = [];
  const keyIds = [];
  for (const keyFile of keys) {
    const privateKey = loadPrivateKey(resolve(keyFile));
    const publicKey = rawPublicKey(privateKey);
    const keyId = createHash("sha256").update(publicKey).digest().subarray(0, 8).toString("hex");
    if (keyIds.includes(keyId)) {
      fail(`duplicate catalog signing key ${keyId}`);
    }
    const signature = sign(null, signedMessage, privateKey);
    if (signature.length !== 64) {
      fail("Ed25519 signer returned an invalid signature length");
    }
    signatures.push({
      keyId,
      signature: signature.toString("base64"),
    });
    publicKeys.push(publicKey);
    keyIds.push(keyId);
  }
  const document = {
    schemaVersion: 1,
    signatures,
  };
  mkdirSync(dirname(outputPath), { recursive: true });
  const temporary = `${outputPath}.tmp-${process.pid}`;
  writeFileSync(temporary, `${JSON.stringify(document, null, 2)}\n`, "utf8");
  renameSync(temporary, outputPath);

  if (flags.has("--print-public-key")) {
    for (const publicKey of publicKeys) {
      console.log(publicKey.toString("base64"));
    }
  }
  console.error(
    `Signed ${basename(catalogPath)} as ${basename(outputPath)} with key(s) ${keyIds.join(", ")}.`,
  );
} catch (error) {
  console.error(`catalog signing failed: ${error.message}`);
  process.exitCode = 1;
}
