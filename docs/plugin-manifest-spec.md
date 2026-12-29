# Steward Plugin Manifest v3

> Delivery status lives only in [status.md](status.md). Schema v2 remains
> readable for existing packages.

`plugin.json` describes Steward launcher routing and optional host-rendered
preference metadata. Executable code, capabilities, assets, and UI come from
the signed `plugin.nshpkg` referenced by the manifest.

```json
{
  "schemaVersion": 3,
  "id": "it.aspirin.calendar",
  "name": "Calendar",
  "author": "Steward Team",
  "version": "0.1.4",
  "minHostVersion": "1.1.0",
  "package": "plugin.nshpkg",
  "preferences": {
    "schemaVersion": 1,
    "fields": [
      {
        "key": "theme",
        "title": "Theme",
        "type": "select",
        "default": "system",
        "options": [
          { "value": "system", "label": "System" },
          { "value": "dark", "label": "Dark" }
        ]
      }
    ]
  },
  "commands": [
    {
      "name": "calendar",
      "title": "Calendar",
      "trigger": { "type": "command" },
      "presentation": "embedded"
    }
  ]
}
```

Fields:

| Field            | Type   | Required    | Meaning                                                                                                                |
| ---------------- | ------ | ----------- | ---------------------------------------------------------------------------------------------------------------------- |
| `schemaVersion`  | number | yes         | `3` for new packages; `2` remains accepted for installed compatibility.                                                |
| `id`             | string | yes         | Reverse-domain id; must match `nsh.json`.                                                                              |
| `name`           | string | yes         | Display name.                                                                                                          |
| `author`         | string | no          | Repository or publisher display name, up to 128 bytes. Official Steward plugins are labelled as official in Settings. |
| `version`        | string | yes         | Must match the package app version.                                                                                    |
| `minHostVersion` | string | third-party | Minimum semantic Steward plugin host API version. Required for new non-official packages.                              |
| `icon`           | string | recommended | Inline SVG launcher and native window icon. Official plugins must provide it; older manifests receive Steward's generic plugin fallback. |
| `package`        | string | yes         | Must be `plugin.nshpkg`.                                                                                               |
| `preferences`    | object | no          | Host-rendered preference schema. It is read without loading the plugin VM.                                             |
| `commands`       | array  | yes         | At least one command.                                                                                                  |

Commands contain `name`, `title`, optional `keywords`, `trigger`, and optional
`presentation`. Supported triggers are `command`, `prefix`, and `regex`.
Supported presentations are:

| Value      | Behavior                                                                                                                            |
| ---------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| `windowed` | Default. Opens a normal resizable plugin window in the isolated plugin-host process.                                                |
| `embedded` | Opens a launcher-positioned frameless hosted surface in the same isolated plugin-host process. Back and Esc return to the launcher. |

The presentation value is part of signed routing metadata. Schema-v2 manifests
remain `windowed`; `presentation` requires schema v3. Steward policy pins
first-party `it.aspirin.*` commands to `windowed` even when an older installed
package still declares `embedded`. A launch request whose mode does not match
the command's effective presentation is rejected before package verification.

## Preferences

`preferences.schemaVersion` is currently `1`. Up to 64 unique fields may be
declared. Supported `type` values are:

| Type          | Value shape                    |
| ------------- | ------------------------------ |
| `text`        | string                         |
| `boolean`     | boolean                        |
| `select`      | one declared option value      |
| `folder`      | absolute local directory path  |
| `application` | absolute local executable path |

Each field requires a stable lowercase `key` and a `title`. Optional properties
are `description`, `default`, `required`, `maxLength`, `options`, and
`localizations`.
`maxLength` applies to text and path fields and is capped at 4096 bytes.
Relative paths, UNC paths, NUL characters, and `..` components are rejected.
Folder and application host access remains governed by the filesystem and
system-open capabilities; storing the preference alone does not grant file
access or an allowed launch target.

Localized field text uses language codes such as `zh`, `fr`, or `zh-CN`.
Steward matches the active language first, then falls back to its primary
language tag and finally to the required English `title`, `description`, and
option labels:

```json
{
  "key": "weekStartsOn",
  "title": "Week starts on",
  "description": "Choose whether calendar weeks begin on Monday or Sunday.",
  "type": "select",
  "options": [
    { "value": "monday", "label": "Monday" },
    { "value": "sunday", "label": "Sunday" }
  ],
  "localizations": {
    "zh": {
      "title": "每周起始日",
      "description": "选择每周从星期一还是星期日开始。",
      "options": { "monday": "星期一", "sunday": "星期日" }
    }
  }
}
```

Localized option keys must name declared option values. Localization text is
bounded by the same 4096-byte limit as the default field text.

Stored values are keyed by plugin ID and survive updates. If a schema renames a
key, declare an idempotent migration:

```json
{
  "migrations": [{ "from": "oldTheme", "to": "theme" }]
}
```

The migration source must be retired and the destination must be one of the
declared fields. Stored values that no longer pass the current schema are
replaced by the current default or omitted when a required field has no valid
value.

Installation layout:

```text
<plugin dir>/
  plugin.json
  plugin.nshpkg
```

Old `permissions`, `fs_roots`, `http`, `isolation`, `detachable`, and JSON View
fields are rejected.

The current host API is `1.1.0`. Existing official packages may omit
`minHostVersion` during migration. See
[plugin-host-api-compatibility.md](plugin-host-api-compatibility.md).
