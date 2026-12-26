import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

import {
  buildCatalogEntry,
  compareSemver,
  parseSemver,
  pluginTagVersion,
  validateAdmission,
  validateMarketplaceMetadata,
} from "./plugin-release.mjs";

const scriptPath = join(dirname(fileURLToPath(import.meta.url)), "plugin-release.mjs");

const manifest = {
  schemaVersion: 3,
  id: "com.example.calendar",
  name: "Calendar",
  version: "1.2.0",
  minHostVersion: "1.1.0",
  package: "plugin.nshpkg",
  icon: "<svg></svg>",
  commands: [{ name: "calendar" }],
};

const admission = {
  policyVersion: 1,
  accepted: true,
  packageSha256: "a".repeat(64),
  pluginId: "com.example.calendar",
  name: "Calendar",
  version: "1.2.0",
  build: 7,
  publisherKeyId: "publisher-key",
  requiredHostApi: "1.1.0",
};

const marketplaceMetadata = {
  description: "Calendar for a local test release.",
  categories: ["productivity"],
  publisherId: "steward-team",
  homepage: "https://github.com/iFence/steward",
  license: "MIT",
};

test("plugin release SemVer ordering distinguishes preview releases", () => {
  const versions = ["1.0.0", "1.0.0-preview.2", "1.0.0-preview.10", "1.0.1", "1.1.0-preview.1"].map(
    (value) => parseSemver(value, "version"),
  );

  assert.deepEqual(
    versions.sort(compareSemver).map((version) => version.raw),
    ["1.0.0-preview.2", "1.0.0-preview.10", "1.0.0", "1.0.1", "1.1.0-preview.1"],
  );
  assert.throws(() => parseSemver("1.2.3+build.4", "version"), /without build metadata/);
});

test("plugin tags resolve only their own version segment", () => {
  assert.equal(pluginTagVersion("calendar-v1.2.0-preview.1", "calendar"), "1.2.0-preview.1");
  assert.throws(() => pluginTagVersion("v1.2.0", "calendar"), /does not belong/);
});

test("public admission identity must match the tagged plugin", () => {
  assert.doesNotThrow(() => validateAdmission(admission, manifest, "1.2.0"));
  assert.throws(
    () => validateAdmission({ ...admission, version: "1.1.0" }, manifest, "1.2.0"),
    /does not match/,
  );
  assert.throws(
    () => validateAdmission({ ...admission, publisherKeyId: null }, manifest, "1.2.0"),
    /publisher key/,
  );
});

test("catalog entries use immutable release URLs and preview routing", () => {
  const entry = buildCatalogEntry({
    manifest,
    marketplaceMetadata,
    plugin: "calendar",
    version: "1.2.0",
    admission,
    archiveName: "steward-plugin-calendar-1.2.0.zip",
    artifactSha256: "b".repeat(64),
    archiveSize: 1234,
    repository: "iFence/steward",
    tag: "calendar-v1.2.0-preview.1",
    channel: "preview",
    publishedAt: "2026-12-25T00:00:00.000Z",
  });

  assert.equal(entry.id, "com.example.calendar");
  assert.equal(entry.description, marketplaceMetadata.description);
  assert.deepEqual(entry.categories, marketplaceMetadata.categories);
  assert.equal(entry.publisherId, "steward-team");
  assert.equal(entry.channel, "preview");
  assert.equal(entry.build, 7);
  assert.equal(
    entry.artifactUrl,
    "https://github.com/iFence/steward/releases/download/calendar-v1.2.0-preview.1/steward-plugin-calendar-1.2.0.zip",
  );
  assert.equal(entry.artifactSha256, "b".repeat(64));
  assert.equal(
    entry.sourceUrl,
    "https://github.com/iFence/steward/tree/calendar-v1.2.0-preview.1/packages/plugins/calendar",
  );
  assert.equal(entry.changelogUrl.includes("/releases/tag/"), true);
  assert.equal(entry.icon, "<svg></svg>");
});

test("the release generator builds metadata from the previous plugin tag", () => {
  const temporaryRoot = mkdtempSync(join(tmpdir(), "steward-plugin-release-"));
  try {
    const pluginDirectory = join(temporaryRoot, "packages", "plugins", "calendar");
    const scriptDirectory = join(temporaryRoot, "scripts");
    mkdirSync(pluginDirectory, { recursive: true });
    mkdirSync(scriptDirectory, { recursive: true });
    copyFileSync(scriptPath, join(scriptDirectory, "plugin-release.mjs"));

    const git = (...args) =>
      execFileSync("git", args, {
        cwd: temporaryRoot,
        encoding: "utf8",
        stdio: ["ignore", "pipe", "pipe"],
      });
    const writePlugin = (version, admissionVersion) => {
      writeFileSync(
        join(pluginDirectory, "plugin.json"),
        `${JSON.stringify({ ...manifest, version }, null, 2)}\n`,
      );
      writeFileSync(
        join(pluginDirectory, "package.json"),
        `${JSON.stringify({ name: "@steward/plugin-calendar", version }, null, 2)}\n`,
      );
      writeFileSync(
        join(pluginDirectory, "marketplace.json"),
        `${JSON.stringify(marketplaceMetadata, null, 2)}\n`,
      );
      writeFileSync(
        join(temporaryRoot, "admission.json"),
        `${JSON.stringify({ ...admission, version: admissionVersion }, null, 2)}\n`,
      );
    };

    git("init");
    git("config", "user.email", "test@example.com");
    git("config", "user.name", "Test User");
    writePlugin("1.1.0", "1.1.0");
    writeFileSync(join(pluginDirectory, "App.tsx"), "// first release\n");
    git("add", ".");
    git("commit", "-m", "feat(calendar): initial release");
    git("tag", "calendar-v1.1.0");

    writePlugin("1.2.0", "1.2.0");
    writeFileSync(join(pluginDirectory, "App.tsx"), "// second release\n");
    const archiveName = "steward-plugin-calendar-1.2.0.zip";
    writeFileSync(join(temporaryRoot, archiveName), "verified archive bytes");
    git("add", ".");
    git("commit", "-m", "fix(calendar): repair month navigation");
    git("tag", "calendar-v1.2.0");

    execFileSync(
      process.execPath,
      [
        join(scriptDirectory, "plugin-release.mjs"),
        "--plugin",
        "calendar",
        "--tag",
        "calendar-v1.2.0",
        "--repository",
        "iFence/steward",
        "--archive",
        archiveName,
        "--admission",
        "admission.json",
        "--output-dir",
        "release",
      ],
      {
        cwd: temporaryRoot,
        encoding: "utf8",
        stdio: ["ignore", "pipe", "pipe"],
      },
    );

    const entry = JSON.parse(readFileSync(join(temporaryRoot, "release", "catalog-entry.json")));
    const notes = readFileSync(join(temporaryRoot, "release", "release-notes.md"), "utf8");
    assert.equal(entry.version, "1.2.0");
    assert.equal(entry.channel, "stable");
    assert.match(entry.artifactSha256, /^[0-9a-f]{64}$/);
    assert.equal(notes.includes("Previous plugin release: `calendar-v1.1.0`"), true);
    assert.equal(notes.includes("fix(calendar): repair month navigation"), true);
    const checksums = readFileSync(
      join(temporaryRoot, "release", "SHA256SUMS-calendar.txt"),
      "utf8",
    )
      .trim()
      .split(/\r?\n/);
    assert.equal(checksums.length, 3);
    assert.equal(entry.artifactSha256, checksums[0].split(/\s+/)[0]);
  } finally {
    rmSync(temporaryRoot, { recursive: true, force: true });
  }
});

test("marketplace metadata enforces bounded categories and publisher fields", () => {
  assert.doesNotThrow(() => validateMarketplaceMetadata(marketplaceMetadata));
  assert.throws(
    () =>
      validateMarketplaceMetadata({
        ...marketplaceMetadata,
        categories: ["productivity", "productivity"],
      }),
    /unique strings/,
  );
  assert.throws(
    () =>
      validateMarketplaceMetadata({
        ...marketplaceMetadata,
        publisherId: "x".repeat(129),
      }),
    /publisherId/,
  );
});
