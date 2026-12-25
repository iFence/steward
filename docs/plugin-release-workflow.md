# Plugin Release Workflow

Official plugins, the Extension SDK, and the Steward app use independent
release trains. Keeping them in one repository preserves contract tests and
atomic cross-component changes without forcing one product version or one
release workflow.

## Release identities

| Component                | Git tag           | Published assets                                           |
| ------------------------ | ----------------- | ---------------------------------------------------------- |
| Steward app              | `vX.Y.Z`          | MSI and MSI checksums                                      |
| Official plugin          | `<plugin>-vX.Y.Z` | plugin zip, admission report, catalog entry, and checksums |
| Extension SDK / Host API | `host-api-vX.Y.Z` | SDK tarball and SDK checksums                              |

Plugin and SDK versions are independent of the Steward package version.
`minHostVersion` in `plugin.json` is the compatibility boundary: plugin-only
changes can ship whenever the current host already provides that API.

Tags without a SemVer prerelease publish through the stable channel. A tag such
as `calendar-v0.4.0-preview.2` publishes through the preview channel. A stable
release requires its own SemVer such as `calendar-v0.4.0`; an existing preview
release is never relabeled or overwritten.

## Steward app releases

Pushing `vX.Y.Z` runs only the app release workflow. It builds the MSI,
generates its checksum, and attaches those files to the app GitHub Release.
It does not build, sign, upload, or install plugin packages or the Extension
SDK.

The Windows installer owns only the host. Plugin packages remain in the
managed plugin store and app upgrades do not overwrite them. A packaged seed
or recommendation may install a plugin only when it is absent and must never
replace a newer installed release.

## Official plugin releases

Plugin source remains under `packages/plugins/<plugin>`:

1. Change the plugin and update both `package.json` and the package
   `plugin.json` version in a normal pull request. Update `marketplace.json` in
   the same directory when its description, categories, publisher ID, homepage,
   or license changes.
2. Merge the reviewed change.
3. Create and push `<plugin>-v<version>` from that commit.
4. The plugin workflow resolves the tag, checks the host API contract,
   typechecks and tests only that plugin, signs and packages it, verifies it
   against the production NSH trust root, and applies public admission.
5. `scripts/plugin-release.mjs` rejects version rollback, merges
   `marketplace.json` into the reviewed release metadata, compares the release
   with earlier tags for the same plugin, and creates:
   - `catalog-entry.json`, conforming to
     `contracts/plugin-marketplace-catalog-v1.schema.json`;
   - `release-notes.md`, based on changes under that plugin directory;
   - checksums for the immutable release assets.
6. The workflow creates a draft Release, uploads all verified assets, and only
   then publishes it. A published release tag is immutable. Failed draft runs
   may be retried before publication.
7. The published Release dispatches `official-plugin-release` to
   `iFence/awesome-steward-plugins` when `STEWARD_PLUGIN_CATALOG_TOKEN` is
   configured.

The artifact and catalog URLs are versioned by release tag; they never
reference `latest`. Releases from plugins and the Extension SDK are marked
`latest=false` so they cannot replace the Steward app release used by
`releases/latest`.

Example:

```powershell
git tag calendar-v0.4.0
git push origin calendar-v0.4.0
```

The catalog repository consumes the release only after the artifact is
available. It must independently download and verify the plugin archive,
validate the admission report and catalog entry, compare capabilities with the
last admitted release, and then publish a new monotonically sequenced catalog.
The dispatch event is a wake-up signal, not an instruction to trust metadata
from the release.

## Extension SDK and Host API

Pushing `host-api-vX.Y.Z` runs the SDK workflow. Its tag must match
`packages/extension-api/package.json`, and `pnpm sdk:pack` checks that version
against the generated contract, compatibility matrix, and pinned NSH version.
No tag is created until those changes have merged.

SDK releases can be published independently of both the app and individual
plugins. An app release is still required when the new API needs new host
capabilities, host calls, or renderer behavior that the current app does not
implement.

## Catalog handoff

Each plugin Release contains a `catalog-entry.json` asset for example:

```text
steward-plugin-calendar-0.4.0.zip
steward-plugin-calendar-0.4.0.json
catalog-entry.json
SHA256SUMS-calendar.txt
release-notes.md
```

The catalog workflow should:

1. verify that the Release is published and belongs to a plugin tag;
2. download the exact immutable archive and admission report;
3. reconstruct or verify the catalog entry from downloaded bytes;
4. resolve the previous admitted release for capability-delta review;
5. verify the publisher, host API requirement, policy, signatures, and
   quarantine/revocation state;
6. route preview entries to the preview catalog and stable entries to the
   stable catalog;
7. sign the exact catalog bytes with `scripts/sign-catalog.mjs` and publish the
   matching `<catalog-url>.sig` sidecar;
8. upload all immutable assets first, then publish a catalog with a higher
   sequence and its sidecar.

The download origin is not a trust boundary. A compromised catalog or GitHub
Release must not bypass package signatures, publisher identity, Steward's
release capability ceiling, or user consent.

## Required secrets

- `STEWARD_NSH_RELEASE_KEY` and `STEWARD_NSH_RELEASE_CERT`: NSH signing material
  used by official plugin releases.
- `STEWARD_PLUGIN_CATALOG_TOKEN`: a fine-grained token that can dispatch to the
  catalog repository immediately. It is optional because the catalog workflow
  polls official Releases every 15 minutes; without the token plugin
  publication succeeds with a workflow notice and ingestion completes on the
  next scheduled run.

The catalog repository owns a separate Ed25519 signing secret, conventionally
`STEWARD_PLUGIN_CATALOG_SIGNING_KEY`. It materializes that key only in its
publishing job, runs `scripts/sign-catalog.mjs`, uploads the catalog and `.sig`
sidecar, and never stores or prints the private seed in Steward client
artifacts.

Private signing material is materialized only in the runner temporary
directory and is never committed or printed.

## Current production state

This repository owns the app, plugin, and SDK release boundaries, pins the
production catalog key, verifies signed catalogs, and provides an explicit
official-plugin auto-update switch with startup, manual, and six-hour refresh
checks. The external catalog workflow ingests official Releases, validates them
again, updates stable/preview registries, signs the exact Pages catalog bytes,
and deploys `catalog.json.sig` beside `catalog.json`.
