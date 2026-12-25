#!/usr/bin/env node

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const maxArtifactBytes = 64 * 1024 * 1024;
const semverPattern =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/;

function fail(message) {
  throw new Error(message);
}

function parseArgs(argv) {
  const values = new Map();
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index];
    if (!argument.startsWith("--") || index + 1 >= argv.length) {
      fail(`invalid argument '${argument}'`);
    }
    values.set(argument.slice(2), argv[index + 1]);
    index += 1;
  }
  return values;
}

function required(args, name) {
  const value = args.get(name);
  if (!value) {
    fail(`missing required argument --${name}`);
  }
  return value;
}

function readJson(path) {
  return JSON.parse(readFileSync(path, "utf8"));
}

function sha256(path) {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

function parseSemver(value, label) {
  const match = semverPattern.exec(value);
  if (!match) {
    fail(`${label} '${value}' is not a release SemVer without build metadata`);
  }
  return {
    raw: value,
    major: Number(match[1]),
    minor: Number(match[2]),
    patch: Number(match[3]),
    prerelease: match[4] ? match[4].split(".") : [],
  };
}

function compareSemver(left, right) {
  for (const key of ["major", "minor", "patch"]) {
    if (left[key] !== right[key]) {
      return left[key] < right[key] ? -1 : 1;
    }
  }
  if (!left.prerelease.length || !right.prerelease.length) {
    return left.prerelease.length === right.prerelease.length ? 0 : left.prerelease.length ? -1 : 1;
  }
  const count = Math.max(left.prerelease.length, right.prerelease.length);
  for (let index = 0; index < count; index += 1) {
    const leftPart = left.prerelease[index];
    const rightPart = right.prerelease[index];
    if (leftPart === undefined || rightPart === undefined) {
      return leftPart === undefined ? -1 : 1;
    }
    if (leftPart === rightPart) {
      continue;
    }
    const leftNumeric = /^\d+$/.test(leftPart);
    const rightNumeric = /^\d+$/.test(rightPart);
    if (leftNumeric && rightNumeric) {
      return Number(leftPart) < Number(rightPart) ? -1 : 1;
    }
    if (leftNumeric !== rightNumeric) {
      return leftNumeric ? -1 : 1;
    }
    return leftPart < rightPart ? -1 : 1;
  }
  return 0;
}

function git(args) {
  return execFileSync("git", args, {
    cwd: root,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
}

function releaseHistory(plugin, tag, version) {
  const candidates = git(["tag", "--list", `${plugin}-v*`])
    .split(/\r?\n/)
    .filter(Boolean)
    .filter((candidate) => candidate !== tag)
    .map((candidate) => ({
      tag: candidate,
      version: parseSemver(candidate.slice(`${plugin}-v`.length), `tag ${candidate}`),
    }))
    .sort((left, right) => compareSemver(left.version, right.version));

  const current = parseSemver(version, `plugin version ${version}`);
  const equal = candidates.filter((candidate) => compareSemver(candidate.version, current) === 0);
  if (equal.length) {
    fail(`plugin version ${version} already has release tag ${equal.at(-1).tag}`);
  }
  const newer = candidates.find((candidate) => compareSemver(candidate.version, current) > 0);
  if (newer) {
    fail(`refusing to publish ${tag}: newer plugin tag ${newer.tag} already exists`);
  }
  const previous = candidates.at(-1);
  const range = previous ? `${previous.tag}..${tag}` : tag;
  const changes = git([
    "log",
    "--no-merges",
    "--format=- %s (%h)",
    range,
    "--",
    `packages/plugins/${plugin}`,
  ])
    .split(/\r?\n/)
    .filter(Boolean);
  const commit = git(["rev-parse", `${tag}^{commit}`]);
  return { commit, changes, previous };
}

function pluginTagVersion(tag, plugin) {
  const prefix = `${plugin}-v`;
  if (!tag.startsWith(prefix)) {
    fail(`tag '${tag}' does not belong to plugin '${plugin}'`);
  }
  return tag.slice(prefix.length);
}

function validateAdmission(admission, manifest, version) {
  if (!admission.accepted || admission.policyVersion !== 1) {
    fail("public admission report is not an accepted policy v1 report");
  }
  if (
    admission.pluginId !== manifest.id ||
    admission.name !== manifest.name ||
    admission.version !== version
  ) {
    fail("public admission report does not match plugin.json and the release tag");
  }
  if (!Number.isSafeInteger(admission.build) || admission.build < 1) {
    fail("public admission report has an invalid build");
  }
  if (!admission.publisherKeyId) {
    fail("public admission report has no publisher key id");
  }
  if (!admission.requiredHostApi || admission.requiredHostApi !== manifest.minHostVersion) {
    fail("public admission host API requirement does not match plugin.json");
  }
  if (!/^[0-9a-f]{64}$/i.test(admission.packageSha256)) {
    fail("public admission report has an invalid package SHA-256");
  }
}

function validateMarketplaceMetadata(metadata) {
  if (!metadata || typeof metadata !== "object" || Array.isArray(metadata)) {
    fail("marketplace.json must contain an object");
  }
  if (
    typeof metadata.description !== "string" ||
    !metadata.description.trim() ||
    metadata.description.length > 4096
  ) {
    fail("marketplace.json description must contain 1 to 4096 characters");
  }
  if (
    !Array.isArray(metadata.categories) ||
    metadata.categories.length < 1 ||
    metadata.categories.length > 8 ||
    metadata.categories.some(
      (category) => typeof category !== "string" || !category.trim() || category.length > 64,
    ) ||
    new Set(metadata.categories).size !== metadata.categories.length
  ) {
    fail("marketplace.json categories must contain 1 to 8 unique strings");
  }
  if (metadata.homepage !== undefined) {
    const url = new URL(metadata.homepage);
    if (!["https:", "http:"].includes(url.protocol)) {
      fail("marketplace.json homepage must use HTTP or HTTPS");
    }
  }
  if (
    metadata.publisherId !== undefined &&
    (typeof metadata.publisherId !== "string" || metadata.publisherId.length > 128)
  ) {
    fail("marketplace.json publisherId is invalid");
  }
  if (
    metadata.license !== undefined &&
    (typeof metadata.license !== "string" || metadata.license.length > 128)
  ) {
    fail("marketplace.json license is invalid");
  }
}

function buildCatalogEntry({
  manifest,
  marketplaceMetadata,
  plugin,
  version,
  admission,
  archiveName,
  archiveSha256,
  archiveSize,
  repository,
  tag,
  channel,
  publishedAt,
}) {
  const encodedTag = encodeURIComponent(tag);
  const releaseUrl = `https://github.com/${repository}/releases/tag/${encodedTag}`;
  const entry = {
    id: manifest.id,
    name: manifest.name,
    author: manifest.author || "Steward Team",
    description: marketplaceMetadata.description,
    categories: marketplaceMetadata.categories,
    version,
    build: admission.build,
    commandCount: manifest.commands?.length ?? 0,
    minHostVersion: admission.requiredHostApi,
    artifactUrl: `https://github.com/${repository}/releases/download/${encodedTag}/${archiveName}`,
    artifactSha256: archiveSha256,
    artifactSize: archiveSize,
    packageSha256: admission.packageSha256.toLowerCase(),
    publisherKeyId: admission.publisherKeyId,
    sourceUrl: `https://github.com/${repository}/tree/${encodedTag}/packages/plugins/${plugin}`,
    changelogUrl: releaseUrl,
    ...(marketplaceMetadata.publisherId ? { publisherId: marketplaceMetadata.publisherId } : {}),
    ...(marketplaceMetadata.homepage ? { homepage: marketplaceMetadata.homepage } : {}),
    ...(marketplaceMetadata.license ? { license: marketplaceMetadata.license } : {}),
    channel,
    publishedAt,
  };
  if (
    typeof manifest.icon === "string" &&
    manifest.icon.length <= 65_536 &&
    /^\s*<svg/.test(manifest.icon)
  ) {
    entry.icon = manifest.icon;
  }
  return entry;
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  const plugin = required(args, "plugin");
  const tag = required(args, "tag");
  const repository = required(args, "repository");
  const archive = resolve(root, required(args, "archive"));
  const admissionPath = resolve(root, required(args, "admission"));
  const outputDir = resolve(root, required(args, "output-dir"));
  const version = pluginTagVersion(tag, plugin);
  const parsedVersion = parseSemver(version, "plugin release version");
  const channel = parsedVersion.prerelease.length ? "preview" : "stable";
  const requestedChannel = args.get("channel");
  if (requestedChannel && requestedChannel !== channel) {
    fail(`channel '${requestedChannel}' does not match SemVer channel '${channel}'`);
  }
  if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repository)) {
    fail(`repository '${repository}' must be OWNER/NAME`);
  }

  const pluginDirectory = join(root, "packages", "plugins", plugin);
  const manifest = readJson(join(pluginDirectory, "plugin.json"));
  const packageJson = readJson(join(pluginDirectory, "package.json"));
  const marketplaceMetadata = readJson(join(pluginDirectory, "marketplace.json"));
  const admission = readJson(admissionPath);
  if (manifest.version !== version || packageJson.version !== version) {
    fail(
      `release tag version ${version} must match plugin.json ${manifest.version} and package.json ${packageJson.version}`,
    );
  }
  if (manifest.package !== "plugin.nshpkg") {
    fail("plugin.json must reference plugin.nshpkg");
  }
  validateMarketplaceMetadata(marketplaceMetadata);
  validateAdmission(admission, manifest, version);

  const expectedArchive = `steward-plugin-${plugin}-${version}.zip`;
  if (basename(archive) !== expectedArchive) {
    fail(`expected artifact ${expectedArchive}, found ${basename(archive)}`);
  }
  const archiveSize = statSync(archive).size;
  if (archiveSize < 1 || archiveSize > maxArtifactBytes) {
    fail(`artifact size ${archiveSize} is outside the catalog limit`);
  }
  const artifactSha256 = sha256(archive);
  const history = releaseHistory(plugin, tag, version);
  const publishedAt = new Date().toISOString();
  const entry = buildCatalogEntry({
    manifest,
    marketplaceMetadata,
    plugin,
    version,
    admission,
    archiveName: expectedArchive,
    artifactSha256,
    archiveSize,
    repository,
    tag,
    channel,
    publishedAt,
  });

  const changes = history.changes.length
    ? history.changes.join("\n")
    : "- Maintenance release with no source changes recorded in the plugin directory.";
  const releaseNotes = [
    `# ${manifest.name} v${version}`,
    "",
    `Official Steward plugin release for \`${manifest.id}\`.`,
    "",
    "## Release",
    "",
    `- Channel: \`${channel}\``,
    `- Required host API: \`${admission.requiredHostApi}\``,
    `- Package build: \`${admission.build}\``,
    `- Source commit: \`${history.commit}\``,
    history.previous ? `- Previous plugin release: \`${history.previous.tag}\`` : null,
    "",
    "## Changes",
    "",
    changes,
    "",
  ]
    .filter((line) => line !== null)
    .join("\n");

  mkdirSync(outputDir, { recursive: true });
  const entryPath = join(outputDir, "catalog-entry.json");
  const notesPath = join(outputDir, "release-notes.md");
  const checksumsPath = join(outputDir, `SHA256SUMS-${plugin}.txt`);
  writeFileSync(entryPath, `${JSON.stringify(entry, null, 2)}\n`, "utf8");
  writeFileSync(notesPath, releaseNotes, "utf8");

  const checksums = [
    [artifactSha256, basename(archive)],
    [sha256(admissionPath), basename(admissionPath)],
    [sha256(entryPath), basename(entryPath)],
  ]
    .map(([digest, name]) => `${digest}  ${name}`)
    .join("\n");
  writeFileSync(checksumsPath, `${checksums}\n`, "utf8");

  console.log(
    JSON.stringify(
      {
        plugin,
        tag,
        version,
        channel,
        previousTag: history.previous?.tag ?? null,
        archive: relative(root, archive),
        catalogEntry: relative(root, entryPath),
        releaseNotes: relative(root, notesPath),
        checksums: relative(root, checksumsPath),
      },
      null,
      2,
    ),
  );
}

const invokedPath = process.argv[1] ? resolve(process.argv[1]) : "";
if (invokedPath === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (error) {
    console.error(`plugin release metadata failed: ${error.message}`);
    process.exitCode = 1;
  }
}

export {
  buildCatalogEntry,
  compareSemver,
  parseSemver,
  pluginTagVersion,
  validateAdmission,
  validateMarketplaceMetadata,
};
