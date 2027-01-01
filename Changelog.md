# Changelog

This file tracks the user-facing release notes for each version.

Conventions:

- Each version uses `## vX.Y.Z` as the heading, e.g. `## v0.1.0`
- The content below the heading is what appears in the GitHub Release body and the in-app update dialog
- End each version section with `---` or by starting the next version heading

## Unreleased

- **Developer links**: Settings > About now includes clickable links to the
  developer's personal website, Lumia, Power Paste, and GitHub profile, with
  official app icons and short product descriptions.

---

## v0.4.3

- **Launcher update notices**: When automatic update checks are enabled,
  Steward checks for a newer release when the launcher opens, at most once
  every 15 minutes. An available update appears at the top of launcher results,
  opens the Updates section of Settings, and can be dismissed for that version.
- **Plugin detail navigation**: Plugin detail pages now place a compact
  arrow-and-label Back control at the top-left. Install, refresh, and removal
  actions remain right-aligned in the bottom action area.
- **Plugin window lifecycle**: Closing or returning from a plugin window now
  completes as a clean shutdown, avoids a false runtime error, and preserves
  the handoff back to the launcher.
- **Settings polish**: Removed redundant page descriptions and terminal
  sentence punctuation from setting text, and improved wrapping and alignment
  for update actions.

---

## v0.4.2

- **Plugin detail pages**: The Plugins page now separates **Installed** and
  **Discover** views. Selecting an installed plugin or marketplace entry opens a
  detail page where update, reload, removal, permissions, and preferences are
  reviewed in context. Marketplace plugins are installed only after the user
  confirms on the detail page; launcher results and `steward://` links open
  that page instead of installing immediately.
- **Required preference setup**: Required plugin preferences are marked and
  surfaced as **Needs setup**. Launching a plugin with missing or invalid
  required values opens its detail page, and pending permission reviews are
  also shown directly in the installed list.
- **Resizable plugin windows**: All official plugins now use ordinary resizable
  windows, even when an older installed package declares embedded presentation.
  Each plugin window uses the manifest icon in its title bar and taskbar, with a
  generic plugin fallback instead of Steward's application icon.
- **Localized plugin feedback**: Plugin installation, removal, updates,
  capability changes, reloads, and official auto-update results use clear,
  localized messages in the selected interface language.
- **Plugin catalog cleanup**: Retired UI Showcase installations are removed on
  startup together with package history, preferences, permissions, private
  data, encrypted secrets, and cached marketplace entries.
- **Marketplace artifact checksums**: Generated catalog entries now include the
  plugin archive SHA-256 checksum, matching the published checksum manifest.
- **Launcher first-frame stability**: Windows now renders the hidden launcher
  once off-screen at startup, preventing an unpainted white flash on the first
  summon while the swapchain, shaders, and glyph atlas initialize. Steward also
  remembers the last-used launcher height and creates the window at that size,
  avoiding a visible jump from short to tall on startup.
- **Launcher reset**: Resetting the launcher now clears the caret and collapsed
  selection together with the query.
- **Launcher translucency**: The launcher's frosted glass lets more of the
  blurred backdrop through over dim content (the scrim floor is now 60%
  instead of 75%), while the adaptive scrim still darkens the panel over
  bright backdrops to keep text readable.
- **Launcher edges**: The faint light strips along the launcher's left, right,
  and bottom edges are gone. The window's non-client frame is removed via
  `WM_NCCALCSIZE`, so the Acrylic backdrop ends exactly at the panel edge.
- **Launcher frosted glass and rounded corners**: The launcher's Acrylic
  backdrop was hidden behind an opaque theme layer, leaving the panel solid
  and square. The panel is now genuinely translucent with Windows 11 rounded
  corners, and the backdrop follows it edge to edge.
- **Translucent selection**: The selected launcher row is now a translucent
  wash that follows the frosted panel instead of an opaque gray block. The
  wash tracks the panel's scrim, brightening slightly over light backdrops
  so the selection stays readable.

---

## v0.4.1

- **WinUI 3 Settings redesign**: The Settings window now uses native Windows 11
  Mica, a 236px WinUI navigation rail with colored icon tiles and selection
  indicators, page-level headings, independent setting cards, WinUI switches
  and inputs, and visual accent-color swatches. Existing shortcuts, updates,
  plugins, and plugin preferences remain in place.
- **Default shortcut**: `Alt+Space` now summons Steward by default, replacing
  `Ctrl+Alt+Space`. Existing saved custom shortcuts remain unchanged.
- **Marketplace signature recovery**: If an older or interrupted refresh leaves
  the cached remote catalog without its signature, Steward now hides the
  unverified remote entries instead of exposing a raw file-system error. The
  next successful refresh downloads and verifies a new catalog/signature pair,
  while installed plugins remain available. Marketplace errors shown to users
  no longer direct them to check their network for local cache problems.
- **Tabbed plugin browser**: The Plugins page now has **All**, **Installed**,
  and **Not installed** tabs to the right of the search field. The separate
  marketplace refresh button was removed, and installed plugin cards no longer
  expose rollback.
- **Launcher input performance**: Steward now keeps the status bar pinned when
  there are only a few results, avoids redundant scrolling and telemetry
  allocation on repeated key presses, and builds GPUI's Windows accessibility
  tree only when Windows reports an active screen reader (with an environment
  override for other assistive technologies). Unrelated UI Automation clients
  can no longer trigger a full accessibility-tree rebuild on every repaint.
- **Calendar window**: Calendar now opens in an ordinary resizable window that
  can be moved, minimized, and switched behind other applications. The launcher
  clears as soon as a windowed plugin starts, and pending launches are processed
  without waiting for the idle polling interval.
- **Launcher caret**: The main launcher input now draws a 2px caret and
  selection highlight with the selected theme accent instead of white or the
  fixed default violet.
- **Independent plugin updates**: Official plugins can now be released and
  updated without waiting for a Steward app release. Settings > Plugins includes
  an opt-in switch for compatible stable official plugins; updates adding new
  permissions are left for manual review, and permissions are never granted
  automatically. Catalog refreshes run at startup, on demand, and every six
  hours while Steward is resident.
- **Signed marketplace catalogs**: Steward can now pin one or more Ed25519
  catalog keys, verify the `catalog.json.sig` sidecar, and reject tampered or
  unsigned cached catalog entries whenever trust roots are configured.
- **Localized plugin settings**: Plugin preference titles, descriptions, and
  select options can now provide per-language text in `plugin.json`; official
  Calendar and Git Repositories preferences also work on packages already
  installed. The Plugins page now uses a single-column Raycast-style layout,
  places each plugin's settings before marketplace discovery, and keeps
  publisher keys, package hashes, source labels, and raw categories under
  developer mode.
- **Friendlier plugin marketplace**: Refreshing now shows a localized
  up-to-date, updated, or offline message instead of internal archive counts
  and raw network errors. A failed refresh keeps the last saved catalog without
  a red technical alert. Normal Settings relies on online marketplace cards for
  installation; **Install ZIP...** and **Install Folder...** remain available
  in developer mode.
- **Remote catalog CDN failover**: Steward now loads the plugin catalog from
  the Cloudflare-backed `steward.hiaspirin.cc` endpoint first and falls back to
  GitHub Pages when that source is unavailable or stale. Custom ordered mirrors
  can be configured through `STEWARD_REMOTE_MARKETPLACE_URLS`, while each source
  keeps its own sequence rollback and changed-byte checks so incompatible CDN
  sequences do not disable a valid fallback.
- **Normal Settings window**: Settings now opens as an ordinary application
  window and clears the launcher's topmost flag when refocused, so switching to
  another application no longer leaves Settings floating above it.
- **Legacy plugin updates**: Settings now recognizes older/manual plugin
  installations whose directory name differs from the manifest ID, and update
  can replace legacy directories that still contain extra build output such as
  `dist/`. Update, rollback, and removal operate on the resolved installed
  directory while still strictly validating the incoming package. Settings no
  longer offers Update when the marketplace release belongs to a different
  publisher key; those packages require an explicit remove and reinstall.
- **Plugin catalog cleanup**: Removed the UI Showcase official example and its
  marketplace package. The remaining official plugins continue to cover the
  component behaviors it demonstrated.
- **Online plugin discovery**: Steward now refreshes the remote marketplace at
  startup and includes matching uninstalled stable plugins in launcher search.
  Choosing a result downloads, verifies, and installs that exact release before
  opening Settings. Registered `steward://plugins/<id>` links provide the same
  install flow from the website, including pinned version, build, and channel.
  The new Steward website also exposes a dedicated searchable plugin directory
  with category counts, sorting, plugin details, and declared capabilities.
- **Deterministic marketplace installs**: Marketplace install and update
  requests now select a stable or preview channel and can pin an exact version
  and build. Settings installs the release shown on the selected card, installed
  updates resolve from the stable channel, and the remote catalog cache rejects
  sequence rollback or changed bytes that reuse an accepted sequence.
- **Dependency update**: Steward now uses Native Shell `0.10.1`, GPUI Fast
  `0.1.23`, GPUI Kit `1.0.0`, and Rust `1.100.0`.
- **Launcher actions**: The result action popup now provides working file
  location, copy path, and Properties commands. Incomplete application-window,
  recent-file, and alternate-user entries are hidden until they are implemented.
- **Settings access**: The launcher’s original bottom-left status icon is now
  clickable with hover feedback, and a configurable Settings shortcut opens the
  settings window while the launcher is visible; the default is `Ctrl+,`.
- **About page polish**: Check for Updates now has a visible outline, and the
  duplicate version label beside the update actions has been removed.
- **Plugin permission consent**: Sensitive capabilities are confirmed before
  the first plugin launch, update additions remain denied until approved, and
  revocation applies to open plugin windows. Each installed plugin shows a
  one-line permission summary, and Manage reveals the Allow and Revoke actions
  and recent denied calls. Marketplace cards state what a plugin needs access
  to.
- **Plugin uninstall**: Settings now asks for confirmation before removing a
  plugin. An uninstall deletes the plugin's preferences, permission grants,
  stored host data, and secrets, so reinstalling asks again for sensitive
  permissions.
- **Plugin install picker**: Install ZIP and Install Folder now open in the
  Downloads folder and remember the last-used folder. The ZIP picker only offers
  `.zip` files.
- **External publisher onboarding**: `steward-plugin` can now collect a
  publisher application, verify DNS TXT domain control, issue and renew
  certificates with an offline root, recover a compromised release key, revoke
  certificates, and transfer plugin ID ownership through the audited operator
  control plane. Signed packages can be submitted for automated quarantine
  review, manually approved or rejected, published, and withdrawn. Operators
  can also manage ownership disputes and inspect certificates nearing expiry.

---

## v0.4.0

### Plugin Ecosystem

- **Publisher and marketplace operations**: public-marketplace operators can
  register root-certified publishers, rotate or recover release keys without
  affecting unrelated publishers, and inspect a tamper-evident operator audit.
  Exact packages, plugin versions, release keys, or publishers can be
  quarantined; public sync and installation recheck quarantine state, and an
  incident can produce a root-signed NSH revocation response.
- **Release admission evidence**: `steward-plugin review` can compare a release
  with its predecessor and write a machine-readable report containing stable
  checks and capability additions/removals. The release workflow uploads these
  reports beside the signed plugin archives.
- **Developer loop**: new isolated developer mode runs alongside the installed
  app with its own data, plugins, trust roots, and instance lock. Settings can
  install local ZIPs or package folders, reload a plugin from its static
  bundle, and show plugin-scoped first-frame, host-call, capability, exit,
  crash, and log diagnostics without storing request payloads.
- **One-command rebuilds**: `steward-plugin --developer-mode dev <project>`
  rebuilds, signs, packages, validates, replaces unchanged development
  versions, and reopens the plugin. `steward-plugin doctor` identifies the
  failing launch stage for an ID, ZIP, or package directory.
- **Stable plugin API v1**: host API `1.0.0` freezes the command-oriented
  bridge, keeps `0.3.x` through `0.5.x` packages compatible, documents quotas
  and failure behavior for every API family, and publishes a reference
  generated directly from the machine-readable contract.
- **Native Shell 0.7.0**: Steward now runs on NSH `0.7.0` with GPUI Fast
  `0.1.19` and GPUI Kit `0.11.0`, including refreshed TSX build tooling and
  runtime keyboard-scope handling.
- **Encrypted plugin secrets**: host API `1.1.0` adds plugin-private
  `getSecret`, `setSecret`, `deleteSecret`, and `listSecrets` helpers. Values
  are encrypted for the current Windows user with DPAPI, isolated by plugin,
  key, and data profile, and never written to SQLite or diagnostics. Network
  Check can optionally retain a GitHub token, and the new Secret Notes plugin
  demonstrates the complete lifecycle.
- **Plugin management**: Settings now has a Plugins page showing installed
  package versions, signature/trust status, publisher key IDs, package hashes,
  policy review items, rollback history, and local marketplace entries.
- **Safe package lifecycle**: install, update, remove, and rollback operations
  use staged writes and a managed five-version history. Updates require a newer
  semantic version and NSH build; rollback remains subject to NSH's
  anti-downgrade rule.
- **Local marketplace**: verified plugin zips can be indexed from
  `%APPDATA%\Steward\marketplace\packages` and installed or updated in-app.
- **Publisher and revocation operations**: the new `steward-plugin` CLI can
  inspect publisher identity, create or apply root-signed revocation lists, and
  scaffold NSH plugins.
- **Plugin SDK distribution**: `@steward/extension-api` now ships with compiled
  JavaScript, declarations, explicit package exports, and a versioned release
  tarball. `steward-plugin new` creates an external project with a released SDK
  dependency, a capability example, and a headless interaction plus mocked
  host-call test. CI verifies the SDK, external installation, signing,
  admission, and Steward store installation without a workspace SDK link.
- **Automated policy checks**: package inspection reports the release
  capability ceiling, and the release workflow checks every production plugin
  archive with Steward's installability policy in addition to `nsh verify`.
- **Public admission review**: `steward-plugin review` now returns stable,
  machine-readable signature, trust, publisher, host-version, and capability
  checks. Public marketplace synchronization rejects wildcards and any
  declaration that needs manual policy review.
- **Capability contract foundation**: new third-party packages declare
  `minHostVersion`, use named Steward permissions, and discover supported
  features at runtime. Launches are narrowed by active user grants, revoked
  grants take effect immediately, capability updates report new sensitive
  permissions, and allowed/denied host operations are audited without storing
  call payloads.
- **Capability controls**: Settings > Plugins now lists each declared
  capability with its explanation and Allow/Revoke controls. Calendar,
  Clipboard History, and UI Showcase use named host permissions with
  `minHostVersion`; older installed builds retain migration compatibility
  until updated.
- **Plugin preferences and feedback**: plugins can declare host-rendered text,
  boolean, select, folder, and application preferences that survive updates.
  Settings validates and edits these values without opening a plugin VM. The
  extension API now provides hosted toast, confirmation, and progress helpers,
  backed by the launcher across the isolated plugin process boundary.
- **Scoped filesystem and system resources**: plugins can ask the user to pick
  files or folders, then read, write, and recursively list bounded metadata
  under those exact grants. Paths are canonicalized on every call, revocation
  takes effect for open plugins, and walks support deadlines, result limits,
  and cancellation without following reparse points.
- **Host-owned system opening**: plugins can open a selected path, reveal it in
  Explorer, or open it with an installed application from Steward's catalog.
  The new Local File Inspector and Git Repositories examples validate the same
  APIs from unrelated document and repository workflows.
- **Scoped network and controlled tools**: plugins can request exact HTTPS
  host/method/path grants and run user-approved executables without a shell.
  The launcher owns process-tree limits, timeout, cancellation, environment
  scrubbing, and bounded output while the plugin VM remains isolated. Network
  Check and Git Repositories validate the new APIs across unrelated workloads.
- **Embedded plugin pages**: schema-v3 manifests can open a command as a
  launcher-positioned embedded page instead of a separate window. Back, Esc,
  and close restore launcher focus and destroy the isolated plugin process.
  Plugins can update the page title and observe visibility changes, while the
  QuickJS VM remains outside the launcher process.
- **Calendar refresh**: Calendar now opens as an embedded page with dynamic
  title and Back navigation, supports Monday or Sunday week starts and optional
  week numbers, refreshes the current-day marker when shown again, retries
  unavailable holiday data, and refreshes stale holiday-schedule caches.
- **Clipboard History refresh**: Clipboard History now opens directly as an
  embedded launcher page with search, pinned-first ordering, keyboard
  selection and copy, localized labels, theme-aware styling, and refresh when
  the page becomes visible again.

### Launcher

- **Settings styling**: the settings window now uses a `#1e1e1f` base
  surface, with white switch thumbs, gray off tracks, and no focus glow around
  switches.
- **General settings layout**: General settings now aligns titles and controls
  on opposite sides and separates each item with a subtle divider and roomier
  vertical spacing.
- **General settings dividers**: the language dropdown no longer overlaps the
  divider below its row.
- **Plugin settings header**: the Plugins page no longer shows the redundant
  management summary above its actions and installed-plugin details.
- **Plugin card layout**: Settings > Plugins now presents installed plugins as
  compact cards with colored icons, versions, authors, and actions. A search
  field replaces the former management and marketplace controls.
- **Redesigned About page**: Settings > About now has a centered brand
  presentation, a compact updates card, and a direct changelog link.
- **Localized update dialogs**: manual update checks now select the release
  notes matching the current interface language and show an available release
  in a Markdown-rendered dialog. Up-to-date checks remain inline.
- **SVG result icons**: calendar plugin results and URL actions once again show
  their SVG icons instead of leaving the icon column blank.
- **Tray version**: the tray context menu now shows the running Steward version
  using the same system menu style as the other items.

### Security and Reliability

- **Controlled process SDK**: fixed `runProcess()` to send the numeric request
  ID required by the plugin host while preserving the public string ID for
  cancellation and result correlation.
- **Plugin contract reliability**: the TypeScript SDK and Rust plugin host now
  share one machine-readable call contract and fixture set. Host rejections
  return stable structured error codes, and every official plugin has a CI
  test path.
- **Contained plugin processes**: each open plugin now runs under a Windows Job
  Object with memory, CPU, process-count, and handle limits. Unexpected plugin
  exits leave the launcher running, and repeated launches use a short backoff
  instead of entering a crash loop.
- **Windows support diagnostics**: `steward-app.exe --write-diagnostics` now
  creates a support report covering display DPI, autostart state, database
  schema, installed plugin package hashes, trust-root identity, and recent
  errors without reading clipboard contents or plugin-private storage.
- **Windows support regression coverage**: automated acceptance now exercises
  tray and hotkey lifetime, single-instance activation, autostart repair and
  removal, mixed-DPI monitor placement, Unicode keyboard input, and structured
  package-verification failures.
- **Plugin verification failures stay contained**: an invalid or unsigned
  package now records a structured launch failure and keeps the launcher alive
  instead of panicking while publishing the error notice.

---

## v0.3.2

### 🚀 Improvements

- **Calendar discovery and icon**: Calendar can now be opened with `calendar`,
  `日历`, `rili`, or `rl`, and launcher results show its orange calendar icon
  again.
- **Calendar day selection**: clicking a day now keeps a distinct selection
  highlight without copying the date to the clipboard.
- **Calendar relative dates and keyboard navigation**: the header shows how
  many days the selected date is from today, while arrow keys move the
  selection by one day or one week, crossing month boundaries as needed.
- **Streamlined and adaptive Calendar**: Calendar now shows ISO week numbers,
  quick previous/next year controls, a cleaner month view, a minimum window
  size, and a responsive grid without horizontal or vertical scrollbars.
- **Live Calendar holidays**: Calendar loads mainland China holiday and
  adjusted-workday data from Timor's free API. Each year is cached after the
  first request, and unavailable data is silently omitted.
- **Launcher result priority**: equally strong application and plugin matches
  now appear before file results, while a clearly stronger file match can still
  rank above weaker application or plugin matches.
- **Consistent launcher icons**: applications, files, Windows Settings,
  plugins, calculator results, and URL actions now always show an icon. UI
  Showcase has its own plugin icon, and links use Steward's browser SVG.

### ✨ New Features

- **Administrator actions**: applications and files can now be run as
  Administrator from Quick Actions with `Ctrl+Shift+Enter`, with localized
  action labels.

### 🐛 Bug Fixes

- **Stable launcher selection**: background search refreshes no longer reset
  the selected result or dismiss an open Quick Actions menu.
- **Plugin reliability**: the official Calendar, Clipboard History, and UI
  Showcase plugins now open reliably after the runtime upgrade.

---

## v0.3.1

### Improvements

- **Clearer launcher actions**: the status bar now shows the selected result's
  primary action and icon, making it easier to recognize what Enter will do.

### ✨ New Features

- **Quick actions menu**: press `Ctrl+K` or choose **Actions** in the launcher
  to open a searchable menu for the selected result. It supports keyboard
  navigation and showing files in File Explorer.
- **Automatic update checks**: Steward checks GitHub Releases on startup by
  default and can be checked manually from **Settings > About**. Matching
  Windows installers are SHA-256 verified before the updater starts.

### Bug Fixes

- **Single-instance startup**: launching Steward again now focuses the existing
  launcher instead of creating another background process, tray icon, hotkey
  handler, and search service.
- **Cross-monitor activation**: revealing and focusing the launcher now works
  reliably when the active window and launcher are on different displays.
- **Plugin launch stability**: fixed a possible crash when a plugin package
  failed verification.

---

## v0.3.0

### Reliability

- **Plugin launch diagnostics**: plugin packages are verified off the UI thread,
  package receipts are accepted only after a healthy first frame, and launch
  failures now appear as dismissible launcher notices.
- **Support logs**: Steward writes daily rolling logs under its data directory
  and retains seven days for troubleshooting.
- **Launcher input focus**: summoning the launcher now restores the native
  Win32 foreground, active and focused HWNDs alongside short startup retries,
  and repairs a stale Alt/menu state that could make every keystroke beep
  instead of reaching the query.
- **Launcher contrast and dismissal**: the translucent surface now stays at
  least 75% opaque and darkens further over bright backdrops so query and
  placeholder text stay readable, result-type labels use larger high-contrast
  text, control-bar hints and the result counter use the same secondary-text
  contrast, and the launcher closes as soon as another application receives
  focus.
- **Launcher dragging**: the launcher header outside the search input now
  starts the native Windows move loop, so the panel can be dragged without
  affecting search or result clicks.
- **Mixed-monitor summoning**: reopening the launcher on a different monitor
  no longer re-enters GPUI while Windows reports the display change. The
  cross-monitor move now retains target-DPI sizing while avoiding a launcher
  hang or process exit, and oversized layouts are fitted to the target work
  area.

### New Plugin Platform

- **Native UI**: Steward's launcher runs as an NSH Rust surface on GPUI Fast,
  while settings use GPUI Kit's page, group, and field components. The shell
  starts no JavaScript VM.
- **Settings**: language, accent, autostart, and summon-hotkey changes are
  persisted.
- **Windows Settings search**: search common Windows Settings pages by name,
  localized title, alias, or pinyin and open the exact page through its
  `ms-settings:` deep link. Results use the Windows Settings system icon.
- **Indexed file search**: queries Windows Search's `SystemIndex` through
  `ISearchQueryHelper` across every location included in the Windows Search
  index. Indexed queries run off the launcher thread, and an unavailable search
  service produces a direct Windows Search settings repair action instead of
  falling back to disk scans.
- **Launcher readability**: the query field now uses high-contrast text and
  placeholder colors, result rows share the launcher surface with a violet
  selection fill, and the application list refreshes automatically when the
  initial background scan finishes.
- **Launcher keyboard navigation**: Up and Down move the result selection,
  including while the query field is focused, and the list follows the
  selection when it scrolls beyond the visible rows.
- **Launcher reset**: summoning or reopening the launcher clears the previous
  query and restores focus to the search field.
- **Stable result icons**: application icons follow their own rows as the
  virtualized list reuses cells, preventing one app from briefly showing
  another app's icon.
- **Launcher visuals**: the panel is edge-to-edge and translucent again,
  application rows show their shell icons, type labels are aligned on the
  right, and file paths stay immediately after file names.
- **Full plugin applications**: plugin commands open a signed TSX application
  in a complete NSH window instead of returning JSON views to the launcher.
- **Signed packages**: Release installs require verified `.nshpkg` files with
  Ed25519 signatures, certificate validation, revocation, and rollback
  protection.
- **Capability sandbox**: plugins receive a 64 MiB VM, time/node quotas, and
  least-privilege access. Network, process, webview, and image-picker access
  are denied by default.
- **Official plugins rewritten**: Calendar, Clipboard History, and UI Showcase
  are NSH TSX applications.
- **Official plugin IDs**: official packages now use the `it.aspirin.calendar`,
  `it.aspirin.clipboard-history`, and `it.aspirin.ui-showcase` IDs. Calendar
  and Clipboard History also have their Chinese search keywords restored.
- **Calendar lunar view**: the official calendar now shows lunar dates and
  festivals alongside Gregorian dates, including leap months, zodiac years,
  month navigation, and a selected-date detail card.

### Breaking Changes

- Old `plugin-runtime`, JSON-RPC IPC, JSON View/Virtual UI Tree plugins,
  dynamic triggers, detached panels, and the dock workspace are removed.
- Existing plugins must be rewritten as NSH applications and repackaged.
- Plugin storage and window layout are not migrated.
- Full-disk file indexing and the privileged index helper are removed. File
  search now depends on Windows Search's indexed locations.

---

## v0.2.0

### ✨ New Features

- **Virtual UI Trees**: plugins can return a `{ "type": "ui" }` view — a serializable element tree built with a React-style builder (`div()`, `col()`, `text()`, `button()`, `input()`, …). The host validates the tree and renders it with the same gpui components as the launcher, so plugins get real layout and styling without running any UI code and without leaving the plugin process.
- **Interactive elements**: buttons and links deliver `click`, inputs deliver `change` and `submit`, and a handler that returns a new tree redraws the view. Input text is owned by the host, so typing stays responsive even when a plugin is slow.
- **UI Showcase plugin**: an official example plugin (`uishowcase`) demonstrating layout containers, styled text, a click handler and a host-owned input, with the view poppable into its own window.
- **Dockable plugin workspace**: every plugin view (list, detail, form, grid, search, calendar and `ui` trees) opens into a workspace window where panels are tabbed, dragged, split and closed; the arrangement is saved and restored on the next launch.
- **Toasts**: plugin `showToast` messages now appear as transient toasts instead of being written to the log.
- **File search on its own page**: the launcher now has two levels. The main list is applications and commands only, and typing `fs` (or the command's full name, `file search` / `文件搜索`) offers a built-in **File Search** command that opens a second level searching the full-disk index. On that page the box searches files only, `fs report` drills in already searching `report`, and Esc (or the back control) returns to the main list. The old `file:` / `f:` / `app:` prefixes are gone — they are plain query text now.

### 🐛 Bug Fixes

- **A clean box on every summon**: the launcher kept whatever was typed during the previous visit, so after clicking away - or clicking a result to launch it - the old query was still sitting in the box the next time the hotkey summoned the bar. Hiding the launcher now clears the query and returns to the main list, so every summon opens on an empty box, with the most-used applications below it.
- **Calendar polish**: the selected day is drawn as a rectangle instead of a stretched oval, and the dockable plugin workspace no longer titles itself `No localization for id: "app-name"` or labels its tab `steward.plugin` - the window is titled Steward and the tab shows the plugin's own title.
- **Calendar navigation icons**: the month and year steps in the calendar panel are Lucide chevrons instead of `<<` `<` `>` `>>` text - a single chevron moves the month and a double one moves the year, so the pair reads as month/year at a glance.
- **Tags sit on the right of every row**: an application row's "Application" tag and a command row's "Command" tag were left-aligned inside the 280px secondary column, so a short label floated in the middle of the row. The secondary and size columns now align their text to the right, which puts the tags (and a file row's size) flush with the row's right edge while the columns stay lined up down the list.
- **Calendar controls reworked**: the month and year buttons are rounded rectangles instead of pills, the calendar header no longer carries a pushpin (a detachable calendar now opens in its own window through the launcher's shared pop-out control), and the selected day is marked with a theme-colored border around its box.
- **One panel, one tab**: the workspace used to dock a second copy of a command it had already restored from the saved layout (a calendar came up as two "Calendar" tabs), and a lone panel drew its title above its own content as well. Restored panels are now registered like freshly opened ones, duplicate dockings are dropped from a layout that already held them, and a panel alone in its group draws no title row - the calendar fills the window from the top.
- **No more crash on a plugin's text box**: the first `ui` tree a plugin drew that contained an input panicked with "RefCell already borrowed" (the registration read the input map and then wrote to it while the read borrow was still alive), which closed the launcher the moment a query routed to a plugin like UI Showcase. The entry is now read out before the map is written, so a plugin's input renders and takes typing as it should.
- **A plugin view no longer takes over on a fuzzy match**: typing `c` fuzzy-matches the UI Showcase command through its `showcase` keyword, and its demo tree replaced the whole results drop-down. A command reached only as a subsequence keeps its row but leaves the list alone; typing toward the command (`u`, `ui`, `show`, `calendar tomorrow`) still shows its view inline.
- **No more file-dialog popups**: Steward no longer attaches a directory picker under other applications' open/save dialogs. Opening a folder from a third-party app keeps that app's dialog in front, and the launcher only appears when you summon it with the hotkey or the tray icon.
- **The binary reports its real version**: `steward-app.exe` carried a hard-coded `0.1.0` version resource, so Explorer's Details tab, Task Manager and the installer's file table disagreed with the workspace (0.2.0). The resource is now generated from the package version during the build, so every place that reads a version reports the same one.
- **A silent installer**: installing or upgrading no longer flashes black console windows. The installer still stops a running Steward before its files are replaced, but it now hands the command to WiX's quiet launcher instead of letting the custom action spawn `taskkill` with a visible console (three times, six on a major upgrade).

---

## v0.1.0

Steward's first release: an instant, low-memory launcher for Windows with a process-isolated plugin platform.

### ✨ New Features

- **Summon instantly, stay out of the way**: Steward starts silently in the system tray; `Ctrl+Alt+Space` (or a tray click) brings up the launcher bar and `Esc` hides it again. The process keeps running, so the next summon is immediate.
- **Application search**: apps from the Start menu are indexed with their real shell icons and matched with a fuzzy matcher, so partial or out-of-order queries still find the right entry.
- **Full-disk file search**: an NTFS index built from the `$MFT` and the USN journal searches files across every volume, and keeps tracking installs, removals and renames while Steward runs.
- **Built-in calculator**: type an arithmetic expression and the result appears inline, ready to copy.
- **Links open in your browser**: a pasted URL is recognized as a result and opened with the system default browser.
- **Configurable hotkeys**: record a new global summon hotkey and a settings hotkey from the settings window; if a binding is already taken, Steward falls back to the default instead of failing to start.
- **Plugin platform**: TypeScript plugins run in a QuickJS runtime inside a separate process, speak JSON-RPC over a Windows named pipe, and declare permissions (filesystem, clipboard, network) that the host enforces. Plugins contribute declarative views (list, detail, form, grid, action panel, search bar) and can use a Node-compatible polyfill layer for the common standard modules.
- **Official plugins**: Calendar (with lunar dates, solar terms and festivals, following the app accent color) and Clipboard History.
- **Settings**: language (English, 中文, 日本語, 한국어, Deutsch, Français, Русский), theme accent color, launch at startup, and hotkey recording.

### 🚀 Improvements

- **Frosted-glass surfaces**: the launcher draws a dark, blurred bar and adapts its scrim to whatever is behind it, so white text stays readable over bright windows; the selected-row highlight follows the same curve.
- **Consistent theming**: the settings window, plugin panels and built-in plugin views pick up the accent color you choose at runtime instead of hard-coded colors.
- **Native Windows polish**: per-monitor DPI awareness, dark native tray menu and title bar, a borderless draggable launcher bar, and no console window in debug or release builds.
- **Fast by design**: GPUI, the app index and the plugin metadata cache load at startup so summoning the bar never waits on a scan; heavier capabilities stay behind the plugin process boundary.

### 🐛 Bug Fixes

- **Stable memory while the file index runs**: the full-disk index no longer copies itself on every background refresh — catch-up updates it in place, the index-to-file-id map is only built while a change batch needs it, and snapshots stream straight into the database. A machine with a million files no longer sees large periodic memory spikes after startup.

---
