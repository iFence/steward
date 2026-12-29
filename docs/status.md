# Steward Delivery Status

This file is the single source of truth for milestone and release-gate status.
ROADMAP entries describe scope and ordering; design documents, acceptance
matrices, and changelogs contain requirements or evidence. They must not
maintain a competing completion checklist.

Last reviewed: 2026-12-29  
Release baseline: Steward v0.4.3

## Status Vocabulary

| Status | Meaning |
| --- | --- |
| Complete | Implementation and the required acceptance evidence are both present |
| Pending acceptance | Implementation and automated checks are complete; required production or clean-VM evidence is missing |
| In progress | Work has started but the documented exit criteria are not met |
| Planned | Scoped for the next approved stage |
| Later | Deliberately deferred |

“Local Release” results are development evidence. They do not satisfy a gate
that requires a clean interactive Windows VM or production-signed artifacts.

## Current Platform Baseline

| Component | Current line | Authoritative definition |
| --- | --- | --- |
| Steward application | `0.4.3` | [Cargo.toml](../Cargo.toml) |
| Plugin Host API and SDK | `1.1.0` | [plugin-compatibility.json](../contracts/plugin-compatibility.json) |
| Plugin manifest | v3, with v2 read compatibility | [plugin-manifest-spec.md](plugin-manifest-spec.md) |
| NSH runtime and CLI | `0.11.1` | [Cargo.toml](../Cargo.toml) |

## Milestone Status

| Area | Status | Required evidence or next action |
| --- | --- | --- |
| M0 core foundation | Complete | See [architecture-history.md](architecture-history.md) |
| M1 application launcher MVP | Complete | See [architecture-history.md](architecture-history.md) |
| NSH-0 through NSH-3 | Complete | See [nsh-migration.md](nsh-migration.md) |
| NSH-4 release hardening | Pending acceptance | Run the production-artifact and clean-VM gates in [windows-acceptance.md](windows-acceptance.md#p0-自动验收用例) |
| Plugin process isolation (Phase 3) | Pending acceptance | Pass [Phase 3 acceptance](windows-acceptance.md#phase-3-process-isolation-acceptance) with a production-signed MSI and plugin packages |
| Windows support polish (M4) | Pending acceptance | Complete the clean-VM MSI lifecycle, real Chinese IME, and mixed-DPI acceptance in [windows-acceptance.md](windows-acceptance.md) |
| Plugin ecosystem v1 (M5) | Complete | Local package, lifecycle, admission, and operator tooling are covered by automated checks; public admission is tracked separately below |
| Plugin capability layer (PC-0 through PC-4) | Complete | See [plugin-platform-refactor.md](plugin-platform-refactor.md) |
| Public third-party admission (PC-5 / PDX-4) | Pending acceptance | Pass [PDX-4 acceptance](windows-acceptance.md#pdx-4-public-admission-acceptance) with production-signed packages from at least three independent publishers |
| Plugin-private secure secrets (PDX-5.1) | Pending acceptance | Verify DPAPI lifecycle under the installed application identity on a clean interactive Windows VM |
| Extension SDK and developer workflow (PDX-0 through PDX-3) | Pending acceptance | Publish the `host-api-v1.1.0` artifacts and verify the documented external workflow on a clean Windows environment |
| AI capability and MCP (M6 through M8) | Planned | Do not start until the release, daily-launcher, and external-publisher gates below are accepted |
| External runtime compatibility (M9 through M10) | Later | Keep outside the launcher shell and require a separate compatibility design |

## Release Gates

The next public release is not complete until all of these rows pass:

| Gate | Evidence owner | Acceptance command or record |
| --- | --- | --- |
| Rust and TypeScript quality gates | CI | `.github/workflows/ci.yml` |
| Production MSI and official plugin signatures | Release workflow | `.github/workflows/release.yml` |
| Clean-VM install, upgrade, repair, and uninstall | Windows acceptance | [windows-acceptance.md](windows-acceptance.md#p0-自动验收用例) |
| Process isolation, crash containment, rollback, and uninstall | Windows acceptance | [windows-acceptance.md](windows-acceptance.md#phase-3-process-isolation-acceptance) |
| Embedded presentation and real IME/DPI behavior | Windows acceptance | [windows-acceptance.md](windows-acceptance.md#pc-4-embedded-presentation-acceptance) |
| Public admission with three independent publishers | Windows acceptance | [windows-acceptance.md](windows-acceptance.md#pdx-4-public-admission-acceptance) |
| Extension SDK tarball and checksum | SDK release | `host-api-v1.1.0` GitHub Release artifacts verified on a clean Windows environment |

Performance gates and local measurements are recorded in
[benchmarks.md](benchmarks.md). Release notes are recorded in
[Changelog.md](../Changelog.md) and [Changelog-zh-CN.md](../Changelog-zh-CN.md).

## Update Rules

1. Update this file when a milestone or release gate changes state.
2. Link the evidence from this file. Accepted clean-VM evidence belongs under
   the release evidence directory and is summarized in
   [windows-acceptance.md](windows-acceptance.md).
3. Use “Pending acceptance” when code is complete but a required production
   gate has not run.
4. Do not mark a release gate complete from local development-machine output.
5. Update the release baseline after the matching version tag and changelog
   exist.
