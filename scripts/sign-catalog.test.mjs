import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash, verify } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const scriptPath = join(dirname(fileURLToPath(import.meta.url)), "sign-catalog.mjs");

test("catalog signer emits a verifiable domain-separated Ed25519 sidecar", () => {
  const temporaryRoot = mkdtempSync(join(tmpdir(), "steward-catalog-signature-"));
  try {
    const catalog = Buffer.from(
      '{"schemaVersion":1,"generatedAt":"2026-12-25T00:00:00Z","entries":[]}',
      "utf8",
    );
    const seed = Buffer.alloc(32, 5);
    const nextSeed = Buffer.alloc(32, 6);
    const catalogPath = join(temporaryRoot, "catalog.json");
    const keyPath = join(temporaryRoot, "catalog.seed");
    const nextKeyPath = join(temporaryRoot, "catalog-next.seed");
    const outputPath = join(temporaryRoot, "catalog.json.sig");
    writeFileSync(catalogPath, catalog);
    writeFileSync(keyPath, `${seed.toString("base64")}\n`);
    writeFileSync(nextKeyPath, `${nextSeed.toString("base64")}\n`);

    const publicKeys = execFileSync(
      process.execPath,
      [
        scriptPath,
        "--catalog",
        catalogPath,
        "--key",
        keyPath,
        "--key",
        nextKeyPath,
        "--output",
        outputPath,
        "--print-public-key",
      ],
      { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] },
    )
      .trim()
      .split(/\r?\n/);
    const document = JSON.parse(readFileSync(outputPath, "utf8"));

    assert.equal(document.schemaVersion, 1);
    assert.equal(document.signatures.length, 2);
    for (let index = 0; index < document.signatures.length; index += 1) {
      const rawPublicKey = Buffer.from(publicKeys[index], "base64");
      const keyId = createHash("sha256")
        .update(rawPublicKey)
        .digest()
        .subarray(0, 8)
        .toString("hex");
      assert.equal(document.signatures[index].keyId, keyId);
      assert.equal(
        verify(
          null,
          Buffer.concat([Buffer.from("steward-plugin-catalog-v1\0", "utf8"), catalog]),
          {
            key: Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), rawPublicKey]),
            format: "der",
            type: "spki",
          },
          Buffer.from(document.signatures[index].signature, "base64"),
        ),
        true,
      );
    }
  } finally {
    rmSync(temporaryRoot, { recursive: true, force: true });
  }
});
