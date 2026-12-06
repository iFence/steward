//! SQLite wrappers and configuration file access.
//!
//! M1 stores two things in a single SQLite database: an application index cache
//! (so cold start renders before the first scan finishes) and per-application
//! usage frequency used to rank launcher results.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use rusqlite::{Connection, OpenFlags};

mod apps;
mod capabilities;
mod clipboard;
mod preferences;
mod schema;
mod settings;

pub use capabilities::{
    CapabilityAuditEntry, CapabilityGrant, NewCapabilityAuditEntry, NewCapabilityGrant,
};

/// The on-disk database file name inside the data directory.
const DB_FILE: &str = "steward.db";

/// A row in the clipboard-history cache: the copied text plus when it was
/// captured (unix seconds). The host clipboard watcher inserts one per
/// observed textual clipboard change; plugins read it only through the
/// injected `Clipboard.history()` snapshot (never directly).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardHistoryRow {
    pub id: i64,
    pub text: String,
    pub copied_at: i64,
}

/// An application row stored in the launcher index cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedApp {
    pub name: String,
    pub path: PathBuf,
}

/// Thin wrapper over a SQLite connection with a stable application schema.
pub struct Storage {
    conn: Connection,
}

impl Storage {
    /// Open (creating if needed) the database at the OS data directory, e.g.
    /// `%APPDATA%\Steward\steward.db` on Windows.
    ///
    /// `STEWARD_DATA_DIR` overrides that location, which the benchmarks and the
    /// tests use to run against a writable scratch directory instead of the
    /// real profile.
    pub fn open() -> Result<Self> {
        let data_dir = match std::env::var_os("STEWARD_DATA_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => dirs::data_dir()
                .context("no OS data directory available")?
                .join("Steward"),
        };
        Self::open_at(&data_dir)
    }

    /// Open (creating if needed) the database under an explicit directory. Used
    /// by callers that need a stable test path.
    pub fn open_at(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir).context("create data directory")?;
        let conn = Connection::open(data_dir.join(DB_FILE)).context("open sqlite database")?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .context("enable WAL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .context("set the SQLite busy timeout")?;
        let storage = Self { conn };
        storage.migrate()?;
        Ok(storage)
    }

    /// Open an in-memory database — used by tests.
    #[cfg(test)]
    fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().context("open in-memory sqlite database")?;
        let storage = Self { conn };
        storage.migrate()?;
        Ok(storage)
    }

    fn migrate(&self) -> Result<()> {
        schema::migrate(&self.conn)
    }

    /// Current SQLite application schema version.
    pub fn schema_version(&self) -> Result<i64> {
        self.conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .context("read schema version")
    }

    /// Inspect the existing database schema without creating the data
    /// directory, opening WAL mode, or applying migrations.
    ///
    /// Support diagnostics must be able to report a damaged or future schema
    /// without changing the user's installation.
    pub fn existing_schema_version(data_dir: &Path) -> Result<Option<i64>> {
        let path = data_dir.join(DB_FILE);
        if !path.is_file() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .context("open sqlite database for diagnostics")?;
        conn.query_row("PRAGMA user_version", [], |row| row.get(0))
            .map(Some)
            .context("read schema version for diagnostics")
    }

    /// Read a persisted application setting, or `None` when it was never set.
    pub fn get_setting(&self, key: &str) -> Option<String> {
        settings::get(&self.conn, key)
    }

    /// Persist an application setting (insert or replace).
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        settings::set(&self.conn, key, value)
    }

    /// Record that `text` was copied to the clipboard at `copied_at` (unix
    /// seconds). The host clipboard watcher calls this on every observed
    /// textual clipboard change; consecutive duplicates are collapsed by the
    /// watcher, not here. The cache is capped later by `trim_clipboard`.
    pub fn insert_clipboard(&self, text: &str, copied_at: i64) -> Result<()> {
        clipboard::insert(&self.conn, text, copied_at)
    }

    /// The most recent `limit` clipboard entries, newest first.
    pub fn recent_clipboard(&self, limit: i64) -> Result<Vec<ClipboardHistoryRow>> {
        clipboard::recent(&self.conn, limit)
    }

    /// Drop clipboard history older than `keep` newest rows (compact for long
    /// sessions). Called by the watcher when the cache grows past a cap.
    pub fn trim_clipboard(&self, keep: i64) -> Result<()> {
        clipboard::trim(&self.conn, keep)
    }

    /// Delete the clipboard history entry with the given row id.
    pub fn delete_clipboard(&self, id: i64) -> Result<()> {
        clipboard::delete(&self.conn, id)
    }

    /// Grant one capability to a plugin publisher and version range.
    ///
    /// Identical active grants are idempotent. A new row is inserted after a
    /// previous grant is revoked so audit history is never rewritten.
    pub fn grant_capability(&self, request: &NewCapabilityGrant) -> Result<CapabilityGrant> {
        capabilities::grant(&self.conn, request)
    }

    /// Revoke an active capability grant without deleting its history.
    pub fn revoke_capability(&self, id: i64, revoked_at: i64) -> Result<CapabilityGrant> {
        capabilities::revoke(&self.conn, id, revoked_at)
    }

    pub fn active_capability_grants(&self, plugin_id: &str) -> Result<Vec<CapabilityGrant>> {
        capabilities::active_for_plugin(&self.conn, plugin_id)
    }

    pub fn capability_grant_history(&self, plugin_id: &str) -> Result<Vec<CapabilityGrant>> {
        capabilities::history_for_plugin(&self.conn, plugin_id)
    }

    pub fn matching_capability_grants(
        &self,
        plugin_id: &str,
        publisher_fingerprint: &str,
        version: &str,
    ) -> Result<Vec<CapabilityGrant>> {
        capabilities::matching_active(&self.conn, plugin_id, publisher_fingerprint, version)
    }

    /// Append a structured capability audit record. Callers must keep secrets
    /// and full sensitive payloads out of `detail`.
    pub fn append_capability_audit(
        &self,
        entry: &NewCapabilityAuditEntry,
    ) -> Result<CapabilityAuditEntry> {
        capabilities::append_audit(&self.conn, entry)
    }

    pub fn capability_audit(&self, plugin_id: &str) -> Result<Vec<CapabilityAuditEntry>> {
        capabilities::audit_for_plugin(&self.conn, plugin_id)
    }

    /// Read every host-owned preference for one plugin. Preference rows are
    /// keyed by plugin ID rather than package version so values survive
    /// updates; the manifest schema determines defaults and migrations.
    pub fn plugin_preferences(
        &self,
        plugin_id: &str,
    ) -> Result<std::collections::BTreeMap<String, serde_json::Value>> {
        preferences::list(&self.conn, plugin_id)
    }

    /// Persist one host-owned preference for one plugin.
    pub fn set_plugin_preference(
        &self,
        plugin_id: &str,
        key: &str,
        value: &serde_json::Value,
        updated_at: i64,
    ) -> Result<()> {
        preferences::set(&self.conn, plugin_id, key, value, updated_at)
    }

    /// Delete every host-owned record for one plugin: preferences, capability
    /// grants, and the capability audit. Uninstall calls this so a later
    /// reinstall starts without retained grants.
    pub fn remove_plugin_state(&self, plugin_id: &str) -> Result<()> {
        let tx = self
            .conn
            .unchecked_transaction()
            .context("begin plugin state removal")?;
        tx.execute(
            "DELETE FROM plugin_preferences WHERE plugin_id = ?1",
            [plugin_id],
        )
        .context("delete plugin preferences")?;
        tx.execute(
            "DELETE FROM capability_grants WHERE plugin_id = ?1",
            [plugin_id],
        )
        .context("delete plugin capability grants")?;
        tx.execute(
            "DELETE FROM capability_audit WHERE plugin_id = ?1",
            [plugin_id],
        )
        .context("delete plugin capability audit")?;
        tx.commit().context("commit plugin state removal")
    }

    /// Record that `path` was launched: bump the count and update last-used.
    pub fn upsert_usage(&self, path: &Path) -> Result<()> {
        apps::upsert_usage(&self.conn, path)
    }

    /// Usage count for `path`, or 0 if never launched.
    pub fn frequency(&self, path: &Path) -> u32 {
        apps::frequency(&self.conn, path)
    }

    /// Convenience: resolve a usage count from a path string (matching the
    /// signature expected by `core_engine::Engine::query`).
    pub fn frequency_str(&self, path: &str) -> u32 {
        self.frequency(Path::new(path))
    }

    /// All cached applications from the last successful scan, for acceleration
    /// of cold start.
    pub fn cached_apps(&self) -> Result<Vec<CachedApp>> {
        apps::cached(&self.conn)
    }

    /// Merge the result of a full scan into the cache: upsert seen apps and
    /// drop entries that existed in a previous scan but were not seen this
    /// time. Unlike a clear-and-reinsert this avoids rewriting unchanged rows;
    /// callers only invoke it when the scanned set actually differs from the
    /// current index, so an idle reconcile does not touch the database.
    pub fn mark_seen(&mut self, apps: &[CachedApp]) -> Result<()> {
        apps::mark_seen(&mut self.conn, apps)
    }

    pub fn database_path(data_dir: &Path) -> PathBuf {
        data_dir.join(DB_FILE)
    }
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, path: &str) -> CachedApp {
        CachedApp {
            name: name.into(),
            path: PathBuf::from(path),
        }
    }

    #[test]
    fn migrate_and_usage_flow() {
        let storage = Storage::open_in_memory().unwrap();
        assert_eq!(
            storage.schema_version().unwrap(),
            schema::CURRENT_SCHEMA_VERSION
        );
        let p = Path::new("C:/calc.exe");
        assert_eq!(storage.frequency(p), 0);

        storage.upsert_usage(p).unwrap();
        storage.upsert_usage(p).unwrap();
        assert_eq!(storage.frequency(p), 2);
        // A different path is independent.
        assert_eq!(storage.frequency(Path::new("C:/term.exe")), 0);
    }

    #[test]
    fn mark_seen_then_cached_apps_roundtrips() {
        let mut storage = Storage::open_in_memory().unwrap();
        let apps = vec![
            entry("Calculator", "C:/calc.exe"),
            entry("Terminal", "C:/term.exe"),
        ];
        storage.mark_seen(&apps).unwrap();
        let cached = storage.cached_apps().unwrap();
        assert_eq!(cached.len(), 2);
        assert!(cached.iter().any(|a| a.name == "Calculator"));
    }

    #[test]
    fn mark_seen_is_incremental_and_removes_missing_apps() {
        let mut storage = Storage::open_in_memory().unwrap();
        storage
            .mark_seen(&[
                entry("Calculator", "C:/calc.exe"),
                entry("Terminal", "C:/term.exe"),
            ])
            .unwrap();
        // Second scan keeps the still-present app, adds a new one, and drops
        // the app that disappeared.
        storage
            .mark_seen(&[
                entry("Calculator", "C:/calc.exe"),
                entry("Paint", "C:/paint.exe"),
            ])
            .unwrap();
        let cached = storage.cached_apps().unwrap();
        assert_eq!(cached.len(), 2);
        assert!(cached.iter().any(|a| a.name == "Calculator"));
        assert!(cached.iter().any(|a| a.name == "Paint"));
        assert!(!cached.iter().any(|a| a.name == "Terminal"));
    }

    #[test]
    fn settings_roundtrip_and_overwrite() {
        let storage = Storage::open_in_memory().unwrap();
        assert_eq!(storage.get_setting("theme_color"), None);

        storage.set_setting("theme_color", "#89b4fa").unwrap();
        assert_eq!(
            storage.get_setting("theme_color").as_deref(),
            Some("#89b4fa")
        );

        // Setting the same key again replaces the value.
        storage.set_setting("theme_color", "#a6e3a1").unwrap();
        assert_eq!(
            storage.get_setting("theme_color").as_deref(),
            Some("#a6e3a1")
        );
    }

    #[test]
    fn legacy_file_index_storage_is_removed() {
        let storage = Storage::open_in_memory().unwrap();
        storage
            .conn
            .execute_batch(
                "CREATE TABLE settings_blob (
                    key TEXT PRIMARY KEY,
                    value BLOB NOT NULL
                );
                INSERT INTO settings_blob(key, value) VALUES ('file_index', x'000102');
                INSERT INTO settings(key, value) VALUES ('file_index', 'legacy json');",
            )
            .unwrap();
        storage.conn.pragma_update(None, "user_version", 0).unwrap();

        storage.migrate().unwrap();

        let blob_tables: i64 = storage
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'table' AND name = 'settings_blob'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(blob_tables, 0);
        assert_eq!(storage.get_setting("file_index"), None);
    }

    #[test]
    fn clipboard_history_insert_recent_trim_and_delete() {
        let storage = Storage::open_in_memory().unwrap();
        assert!(storage.recent_clipboard(10).unwrap().is_empty());

        storage.insert_clipboard("first", 100).unwrap();
        storage.insert_clipboard("second", 200).unwrap();
        storage.insert_clipboard("third", 300).unwrap();

        let recent = storage.recent_clipboard(10).unwrap();
        assert_eq!(recent.len(), 3);
        // Newest first.
        assert_eq!(recent[0].text, "third");
        assert_eq!(recent[2].text, "first");

        // Trim keeps the newest `keep` rows.
        storage.trim_clipboard(2).unwrap();
        let recent = storage.recent_clipboard(10).unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].text, "third");
        assert_eq!(recent[1].text, "second");

        // Delete by id.
        storage.delete_clipboard(recent[0].id).unwrap();
        let recent = storage.recent_clipboard(10).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].text, "second");
    }

    #[test]
    fn plugin_preferences_are_isolated_and_overwrite_in_place() {
        let storage = Storage::open_in_memory().unwrap();
        storage
            .set_plugin_preference("com.example.one", "theme", &serde_json::json!("dark"), 10)
            .unwrap();
        storage
            .set_plugin_preference("com.example.two", "theme", &serde_json::json!("light"), 11)
            .unwrap();
        storage
            .set_plugin_preference("com.example.one", "theme", &serde_json::json!("system"), 12)
            .unwrap();

        let one = storage.plugin_preferences("com.example.one").unwrap();
        let two = storage.plugin_preferences("com.example.two").unwrap();
        assert_eq!(one.get("theme"), Some(&serde_json::json!("system")));
        assert_eq!(two.get("theme"), Some(&serde_json::json!("light")));
    }

    #[test]
    fn remove_plugin_state_deletes_only_that_plugin() {
        let storage = Storage::open_in_memory().unwrap();
        for plugin_id in ["com.example.one", "com.example.two"] {
            storage
                .set_plugin_preference(plugin_id, "theme", &serde_json::json!("dark"), 10)
                .unwrap();
            storage
                .grant_capability(&NewCapabilityGrant {
                    plugin_id: plugin_id.into(),
                    publisher_fingerprint: "SHA256:publisher".into(),
                    version_range: "^1.0.0".into(),
                    capability: "steward.clipboard.write".into(),
                    scope: "host=steward".into(),
                    granted_at: 10,
                })
                .unwrap();
            storage
                .append_capability_audit(&NewCapabilityAuditEntry {
                    plugin_id: plugin_id.into(),
                    publisher_fingerprint: "SHA256:publisher".into(),
                    capability: "steward.clipboard.write".into(),
                    scope: "host=steward".into(),
                    outcome: "denied".into(),
                    occurred_at: 11,
                    detail: None,
                })
                .unwrap();
        }

        storage.remove_plugin_state("com.example.one").unwrap();

        assert!(storage
            .plugin_preferences("com.example.one")
            .unwrap()
            .is_empty());
        assert!(storage
            .capability_grant_history("com.example.one")
            .unwrap()
            .is_empty());
        assert!(storage
            .capability_audit("com.example.one")
            .unwrap()
            .is_empty());
        assert_eq!(
            storage.plugin_preferences("com.example.two").unwrap().len(),
            1
        );
        assert_eq!(
            storage
                .capability_grant_history("com.example.two")
                .unwrap()
                .len(),
            1
        );
        // Granting also appends an audit entry, so the untouched plugin has two.
        assert_eq!(
            storage.capability_audit("com.example.two").unwrap().len(),
            2
        );
    }
}
