# Steward Roadmap

Steward is a Windows-first launcher and plugin platform. The current platform
is built on GPUI Fast and NSH. Milestone states, release baselines, and
acceptance gates live only in [status.md](status.md). This file defines scope
and ordering.

## Status

Do not duplicate milestone checkboxes here. Update [status.md](status.md) when
implementation or acceptance state changes.

Legacy M2/M3 records for QuickJS, JSON-RPC, JSON View, Virtual UI Tree, and
dock workspaces are historical only. They are preserved in
[architecture-history.md](architecture-history.md) and are not implementation
targets.

## Platform Architecture

```text
Steward
  |
  +-- NSH Rust shell (no plugin VM)
  |     +-- application search
  |     +-- settings and hotkeys
  |     +-- plugin route catalog
  |
  +-- NSH plugin host processes (one per open window)
  |     +-- signed plugin.nshpkg
  |     +-- TSX application and QuickJS VM
  |     +-- typed Steward host bridge
  |
  +-- Future capability layer
        +-- AI-callable plugin capabilities
        +-- MCP tools
        +-- automation workflows
```

## NSH-4 Release Hardening

Exit criteria:

- install the production-signed MSI on a clean Windows machine;
- launch all official plugins through the production trust root;
- pass the cold-start, RSS, summon, plugin first-frame, focus, and hidden-VM
  performance gates in [benchmarks.md](benchmarks.md).

## Plugin Process Isolation (Phase 3)

Exit criteria:

- pass signed-package install, upgrade, crash-containment, and rollback
  acceptance on a clean Windows VM;
- pass production-root plugin installation acceptance;
- retain zero hidden VMs and hosts when no plugin window is open.

## M4 - Windows Support Polish

Exit criteria:

- pass the clean-VM MSI install, upgrade, repair, and uninstall matrix;
- pass mixed-DPI and multi-monitor summon behavior;
- pass focused Unicode input, navigation, and real Chinese IME composition.

## M5 - Plugin Ecosystem v1

The stage includes:

- a plugin scaffolding CLI;
- package inspection and signature status UI;
- install, update, remove, and rollback flows;
- a local marketplace index;
- publisher identity and revocation operations;
- automated package policy checks.

Implementation and operating guidance are recorded in
[plugin-ecosystem.md](plugin-ecosystem.md). M5 is local-first: a public
third-party marketplace and admission service are not part of this milestone.
Rollback remains subject to NSH's anti-downgrade rule after a newer build is
accepted as healthy.

## M6 - AI Capability System

Plugins will be able to expose typed capabilities in addition to UI commands.
The initial model should cover:

- capability discovery and JSON schema descriptions;
- explicit user grants for data sources and side effects;
- audit logs and per-call budgets;
- examples spanning UI actions and AI-callable functions.

## M7 - MCP Compatibility

- expose selected Steward capabilities as MCP tools;
- consume external MCP servers through an explicit permission boundary;
- preserve cancellation, timeout, and audit semantics across the bridge;
- avoid making MCP a mandatory dependency of the launcher shell.

## M8 - AI Search and Research

- source-aware search over local and remote providers;
- citation and provenance metadata;
- streaming UI in NSH plugin windows;
- privacy controls for indexing and model requests.

## M9 - External Ecosystem Compatibility

Raycast, Vicinae, and Node compatibility should be implemented as optional
adapters or sidecars. They must not add a permanent Node runtime to the shell.

## M10 - Additional Runtimes and Marketplace

- evaluate WASM for compute-heavy plugins;
- add signed runtime-specific package types;
- publish a marketplace with package verification and rollback;
- keep route discovery and shell startup independent of runtime count.

## Priorities

1. Close the NSH-4 and Windows acceptance gates so installation and upgrades are
   trustworthy.
2. Finish the daily launcher loop with high-frequency commands, actions, and
   user content.
3. Close PC-5/PDX-4 with clean-VM and production independent-publisher
   acceptance.
4. Improve plugin authoring and package management. Deferred capability
   expansion needs a reviewed workload before it starts.
5. Add AI-callable capabilities with explicit consent and diagnostics.
6. Add MCP and external ecosystem adapters only where they preserve the
   launcher's latency and memory goals.
