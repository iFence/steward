# Plugin Ecosystem v1

> Status: M5 complete. Local package lifecycle, inspection, marketplace
> indexing, publisher identity, revocation, and automated policy checks are
> implemented. PC-5/PDX-4 public-admission and ecosystem operations are
> implemented, and P0-1 adds a cached static remote marketplace client.
> Public launch remains gated on clean-VM acceptance; see
> [plugin-public-admission.md](plugin-public-admission.md).

## Package Manager

`steward-plugin` is the command-line companion to the Plugins page in Settings:

```powershell
cargo run -p steward-plugin-cli --bin steward-plugin -- help
```

Use `--data-dir <path>` before the command to isolate tests. The installed
plugin directory can be overridden with `--plugins-dir`, and an additional NSH
trust root can be supplied with `--trust-root`. By default the CLI uses
`%APPDATA%\Steward`, the committed production trust roots, and
`%APPDATA%\Steward\plugins`.

Supported source forms are:

- a plugin zip containing one top-level directory with exactly `plugin.json`
  and `plugin.nshpkg`;
- a two-file plugin directory.

Packages are inspected with the same NSH trust store and release capability
policy used at launch. Steward never installs a package whose signature,
certificate, trust root, revocation state, build, manifest identity, or archive
layout is invalid.

## Scaffold A Plugin

```powershell
cargo run -p steward-plugin-cli --bin steward-plugin -- new .\my-plugin `
  --id com.example.my-plugin --name "My Plugin" --command my-plugin
```

The generated files are `App.tsx`, `nsh.json`, `plugin.json`, `package.json`,
`tsconfig.json`, `README.md`, and `.gitignore`. Continue with:

```powershell
cd .\my-plugin
nsh check App.tsx
nsh test .
nsh build App.tsx --release -o dist
```

The scaffold does not create a signing key or package. Production signing
continues to use the configured NSH release key and certificate.

## Inspect And Check

```powershell
steward-plugin inspect .\my-plugin.zip
steward-plugin check .\my-plugin.zip
steward-plugin check .\my-plugin.zip --strict --json
steward-plugin review .\my-plugin.zip --json
```

Inspection reports the app ID/version/build, package SHA-256, claimed publisher
key, signature validity, trust result, minimum NSH runtime, and policy findings.
Normal `check` fails on invalid signatures, untrusted packages, identity
mismatches, unsafe archive layouts, and malformed metadata. `--strict` also
fails when a package declares a capability outside the current release grant;
the declaration remains visible as a review item because NSH intersects it with
the release grant at launch.

`review` applies the public-marketplace admission policy. It fails for every
review item, wildcard declaration, missing publisher identity, incompatible
host requirement, or other release-policy violation. The JSON form includes
stable check codes and capability groups for publishing automation.

## Lifecycle

```powershell
steward-plugin install .\plugin.zip
steward-plugin update .\newer-plugin.zip
steward-plugin list
steward-plugin remove com.example.plugin
steward-plugin rollback com.example.plugin
steward-plugin rollback com.example.plugin --version 1.0.0
```

An update requires a higher semantic version and NSH build number. Before
activation, Steward moves the current package into managed history under
`%APPDATA%\Steward\plugin-history\<plugin-id>`. The five newest versions are
retained. State is recorded atomically in `plugin-store.json`, and the route
cache is refreshed after each operation.

Removing a plugin also deletes its host-owned state: stored preferences,
capability grants and their audit trail, and its private host storage. A later
reinstall therefore asks again for sensitive permissions. Retained package
history stays subject to the five-version limit.

Rollback restores a retained, re-verified package. It is intentionally subject
to NSH's anti-downgrade rule: after a newer build has been accepted as healthy,
NSH refuses older builds. In that case Steward reports the security refusal and
requires a newly signed forward build; it does not reset or weaken the trust
store.

## Local Marketplace

Place distributable zips under:

```text
%APPDATA%\Steward\marketplace\packages\
```

Then index and use them:

```powershell
steward-plugin marketplace sync
steward-plugin marketplace sync --public
steward-plugin marketplace list
steward-plugin marketplace install com.example.plugin
steward-plugin marketplace install com.example.plugin `
  --version 1.2.0 --build 7 --channel stable
steward-plugin marketplace update com.example.plugin --channel stable
```

`marketplace sync` verifies each archive before adding it to `index.json`. The
index records the artifact hash, signed package hash, version/build, and release
publisher key ID. Package bytes are verified again at installation time, so a
changed index or artifact cannot bypass trust.

Install and update requests resolve one channel at a time. Stable is the
default. `--version` and `--build` pin the exact release shown by a catalog or
website; a changed catalog cannot silently install a different build. The
Settings plugin page passes the exact release behind the selected card for the
same reason, while installed-plugin updates resolve only from the stable
channel.

Steward refreshes the remote catalog in the background at startup. Launcher
search includes matching stable catalog entries that are not installed, marked
as marketplace results. Selecting one installs that exact version and build
through the normal download, signature, publisher, policy, and staged-install
checks, then opens Settings to show progress or a failure.

The installed MSI registers the `steward://` URL protocol. Website links use:

```text
steward://plugins/<plugin-id>?version=<semver>&build=<build>&channel=stable
```

Version and build may be omitted to resolve the newest entry in the selected
channel, but a build requires a version. Only these fields are accepted; links
cannot supply package URLs, mirrors, or executable arguments. Links received by
a secondary process are queued by the primary process before signaling, so
rapid opens are bounded and processed on the application event loop.

`marketplace sync` indexes otherwise valid packages for local manual review.
`marketplace sync --public` applies the stricter public-admission gate and
rejects any package whose capability declarations need manual review. Accepted
entries record the admission policy version and full admission report in the
index. Public synchronization also requires an active registered publisher key
and filters active quarantine records. This command does not enable the hosted
public marketplace before clean-VM acceptance.

The Settings > Plugins page uses the same store in a background worker. It
shows installed packages, signature/trust state, publisher key ID, package
hash, policy-review count, local marketplace entries, and update/rollback
actions.

An opt-in setting can automatically update official `it.aspirin.*` plugins
after startup, manual refresh, or the six-hour resident refresh. The worker
only selects compatible remote stable releases with the same publisher key and
defers any release that adds capability declarations. Updates never create or
widen capability grants; the normal first-use consent path still applies.

Official plugins are versioned and released separately from the app and the
Extension SDK. See
[plugin-release-workflow.md](plugin-release-workflow.md) for the tag contract,
immutable release assets, catalog handoff, and channel rules.

## Remote Static Marketplace

The client can consume a CI-generated, versioned `catalog.json` without a
dynamic marketplace API. The schema is
[`contracts/plugin-marketplace-catalog-v1.schema.json`](../contracts/plugin-marketplace-catalog-v1.schema.json).

The default sources are tried in this order:

```text
https://steward.hiaspirin.cc/data/plugins/catalog.json
https://ifence.github.io/awesome-steward-plugins/catalog.json
```

The first address is the Cloudflare-backed distribution endpoint. GitHub Pages
remains as a second source for fresh installations when the primary endpoint
cannot be reached.

The source repository and submission workflow are at
<https://github.com/iFence/awesome-steward-plugins>. Its `main` branch requires
the `Validate marketplace` status check before merge.

Override one source with `STEWARD_REMOTE_MARKETPLACE_URL`, or provide an ordered
comma-separated list with `STEWARD_REMOTE_MARKETPLACE_URLS`. CLI commands still
accept a single explicit source:

```powershell
steward-plugin --marketplace-url https://plugins.example/catalog.json `
  marketplace sync --remote
```

Remote refresh:

- limits the catalog to 4 MiB and rejects unknown schema versions;
- fetches and verifies the signed catalog sidecar before parsing when
  `assets/plugins/catalog-trust-roots.json` is non-empty;
- sends `If-None-Match` and `If-Modified-Since` when a previous cache exists;
- tries each configured source in order and keeps the last valid catalog when
  every source fails;
- keeps a separate sequence high-water mark for each mirror and rejects
  rollback or changed bytes for that source, including after source failovers;
- downloads packages only when the user installs or updates;
- verifies the ZIP SHA-256 and size from the catalog before NSH re-verifies
  signature, trust, manifest/package identity, policy, and capabilities;
- preserves separately indexed local marketplace packages when either source
  is refreshed.

Catalog metadata signing uses a separate Ed25519 key from plugin packages and
NSH root keys. The signature sidecar follows
`contracts/plugin-marketplace-catalog-signature-v1.schema.json` and signs the
exact catalog bytes with the domain prefix
`steward-plugin-catalog-v1\0`. Rotation can publish several signed key IDs while
both old and new public keys remain pinned.

`marketplace list`, `install`, and `update` operate over the merged local and
remote entries. A remote entry is identified by `source: "remote"` in
`marketplace/index.json`.

## Publisher Identity And Revocation

The publisher identity shown by Steward is the NSH release key ID certified by
a trusted root. Certificate bodies and package files cannot substitute a
different key. A package signed by a self-consistent but uncertified key is
shown as signature-valid but untrusted.

Apply a root-signed revocation list:

```powershell
steward-plugin revoke apply .\revocations.json
```

Create a new list with an offline root key:

```powershell
steward-plugin revoke create .\revocations-2.json `
  --root-key .\offline-root.secret `
  --previous .\revocations-1.json `
  --sequence 2 `
  --key-id <release-key-id> `
  --package-sha256 <package-sha256>
```

The root key is read only for the signing operation and is never written to
Steward state or logs. Applied revocation lists are validated by NSH before
being persisted and are also used by every subsequent plugin launch.

Publisher registration, scheduled key rotation, compromise recovery,
hash-chained operator audit, marketplace quarantine, and quarantine-generated
root revocation are documented in
[plugin-operations.md](plugin-operations.md). Public admission reports include
capability deltas from the previous release and are uploaded by the release
workflow.

## Automated Policy Checks

Rust tests cover inspection, publisher identity, update history, rollback,
marketplace indexing, revocation, unsafe archive rejection, and scaffolding.
The plugin release workflow runs
`scripts/check-plugin-policies.ps1 -PublicAdmission` against the
production-signed archive being published after `nsh verify`.

Current release policy review categories include:

- shell, interpreter, inherited-environment, and exit-control process requests;
- raw sockets, non-HTTPS requests, unrestricted hosts, and nonstandard ports;
- web views and web-view input/media;
- direct filesystem roots other than `${dataDir}`, while scoped path access is
  obtained through `steward.fs.pick`;
- generic NSH file picker, sharing, speech, notifications, audio, and
  application control;
- home-directory discovery and extra native windows;
- named host calls outside the current clipboard, storage, calendar, window,
  preference, feedback, scoped filesystem, installed-application, and
  system-open, scoped HTTPS, and controlled-execution allowlist;
- URL schemes other than `https` and `mailto`.

These declarations are reported rather than treated as an automatic
admissibility failure because NSH intersects them with the release grant and
the effective capability is still deny-by-default. Public marketplace
admission uses stricter automatic rejection without changing the package
format. See [plugin-public-admission.md](plugin-public-admission.md) for the
policy, publisher lifecycle, and release gate.

The filesystem/system-open allowlist only declares an API gate. A
`steward.fs.pick` call must still be followed by the user choosing a concrete
file or folder; that exact canonical selection is persisted as a separate path
grant. `openPath`, `revealPath`, `readText`, `writeText`, and `walk` re-read the
path grants on every call.

Scoped HTTPS and controlled execution follow the same two-layer rule. The
named host call is an API gate; a separate active `network.http` or exact
`process.execute` grant authorizes the concrete resource. Runtime handlers
reload those grants, and the launcher-owned execution broker owns the process
tree so the plugin host keeps its one-active-process limit.
