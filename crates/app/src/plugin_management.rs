//! Background bridge between the settings surface and the local plugin store.

use std::cmp::Ordering as CmpOrdering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, RwLock,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result};
use semver::{Version, VersionReq};
use serde_json::Value;
use steward_plugin_contract::capabilities::{
    is_official_plugin_id, CALENDAR_HOLIDAYS, CLIPBOARD_HISTORY, CLIPBOARD_WRITE, EXEC_CANCEL,
    EXEC_RUN, FEEDBACK_CONFIRM, FEEDBACK_PROGRESS, FEEDBACK_TOAST, FS_CANCEL_WALK, FS_GRANTS,
    FS_PICK, FS_READ, FS_READ_TEXT, FS_WALK, FS_WRITE, FS_WRITE_TEXT, NET_FETCH, PREFERENCES_ALL,
    PREFERENCES_GET, SECRETS_DELETE, SECRETS_GET, SECRETS_LIST, SECRETS_SET, STORAGE_GET,
    STORAGE_SET, SYSTEM_APPLICATIONS, SYSTEM_OPEN_PATH, SYSTEM_OPEN_URL, SYSTEM_OPEN_WITH,
    SYSTEM_REVEAL_PATH, WINDOW_CLOSE,
};
use steward_plugin_contract::CapabilityDescriptor;
use steward_plugin_store::{
    request_development_reload, DevelopmentReloadRequest, MarketplaceChannel, MarketplaceEntry,
    MarketplaceIndex, MarketplaceRequest, MarketplaceSource, PluginCatalog, PluginOperationKind,
    PluginStore,
};
use steward_storage::{NewCapabilityGrant, Storage};

use crate::{
    capability_ui::{capability_label, replace_placeholder},
    i18n::Localization,
};

mod operations;
#[cfg(test)]
mod tests;

use operations::*;

const OFFICIAL_PLUGIN_AUTO_UPDATE_SETTING: &str = "plugin_official_auto_update";
const MARKETPLACE_REFRESH_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone)]
pub(crate) struct PluginCapabilitySnapshot {
    pub(crate) descriptor: CapabilityDescriptor,
    pub(crate) grant_ids: Vec<i64>,
    pub(crate) automatic: bool,
    pub(crate) legacy_compatible: bool,
    pub(crate) release_allowed: bool,
}

impl PluginCapabilitySnapshot {
    pub(crate) fn allowed(&self) -> bool {
        self.release_allowed
            && (self.automatic || self.legacy_compatible || !self.grant_ids.is_empty())
    }

    pub(crate) fn needs_user_grant(&self) -> bool {
        self.descriptor.sensitive
            && !self.automatic
            && !self.legacy_compatible
            && self.grant_ids.is_empty()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PluginManagementSnapshot {
    pub(crate) busy: bool,
    pub(crate) catalog: PluginCatalog,
    pub(crate) publishers: BTreeMap<String, PluginPublisherSnapshot>,
    pub(crate) capabilities: BTreeMap<String, Vec<PluginCapabilitySnapshot>>,
    pub(crate) preferences: BTreeMap<String, BTreeMap<String, Value>>,
    pub(crate) capability_audit: BTreeMap<String, Vec<PluginCapabilityAuditSnapshot>>,
    pub(crate) message: Option<PluginManagementNotice>,
    pub(crate) error: Option<String>,
    pub(crate) marketplace_refresh: Option<MarketplaceRefreshStatus>,
    pub(crate) official_plugin_auto_update: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarketplaceRefreshStatus {
    Updated,
    UpToDate,
    Unavailable,
}

/// One-shot navigation target for the settings window. Launcher flows write a
/// focus here; the settings surface consumes it on its next render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PluginSettingsFocus {
    /// Open the installed plugin's detail page.
    Installed { plugin_id: String },
    /// Open the marketplace entry's detail page so the user can review it
    /// before installing.
    Marketplace(MarketplaceRequest),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PluginManagementNotice {
    Operation {
        action: PluginOperationKind,
        plugin: String,
        version: String,
        added_sensitive_permissions: usize,
    },
    CapabilitiesAllowed {
        plugin: String,
        count: usize,
    },
    CapabilityAllowed {
        plugin: String,
        version: String,
        capability: String,
    },
    CapabilityRevoked {
        plugin: String,
        version: String,
        capability: String,
    },
    DeveloperReloadRequested {
        plugin: String,
    },
    OfficialAutoUpdateChanged {
        enabled: bool,
    },
    OfficialPluginsAutoUpdated {
        updated: Vec<String>,
        deferred: Vec<String>,
    },
}

impl PluginManagementNotice {
    pub(crate) fn localized(&self, i18n: &Localization) -> String {
        match self {
            Self::Operation {
                action,
                plugin,
                version,
                added_sensitive_permissions,
            } => {
                let message_id = match action {
                    PluginOperationKind::Install => "settings-plugin-notice-installed",
                    PluginOperationKind::Update => "settings-plugin-notice-updated",
                    PluginOperationKind::Remove => "settings-plugin-notice-removed",
                    PluginOperationKind::Rollback => "settings-plugin-notice-rolled-back",
                };
                let mut message = localized_template(
                    i18n,
                    message_id,
                    &[("plugin", plugin), ("version", version)],
                );
                if *added_sensitive_permissions > 0 {
                    let message_id = if *added_sensitive_permissions == 1 {
                        "settings-plugin-notice-new-permission-one"
                    } else {
                        "settings-plugin-notice-new-permissions-many"
                    };
                    let count = added_sensitive_permissions.to_string();
                    message.push_str(sentence_separator(i18n));
                    message.push_str(&localized_template(i18n, message_id, &[("count", &count)]));
                }
                message
            }
            Self::CapabilitiesAllowed { plugin, count } => {
                let message_id = if *count == 1 {
                    "settings-plugin-notice-capabilities-allowed-one"
                } else {
                    "settings-plugin-notice-capabilities-allowed-many"
                };
                let count = count.to_string();
                localized_template(i18n, message_id, &[("plugin", plugin), ("count", &count)])
            }
            Self::CapabilityAllowed {
                plugin,
                version,
                capability,
            } => localized_template(
                i18n,
                "settings-plugin-notice-capability-allowed",
                &[
                    ("plugin", plugin),
                    ("version", version),
                    ("permission", &capability_label(capability, i18n)),
                ],
            ),
            Self::CapabilityRevoked {
                plugin,
                version,
                capability,
            } => localized_template(
                i18n,
                "settings-plugin-notice-capability-revoked",
                &[
                    ("plugin", plugin),
                    ("version", version),
                    ("permission", &capability_label(capability, i18n)),
                ],
            ),
            Self::DeveloperReloadRequested { plugin } => localized_template(
                i18n,
                "settings-plugin-notice-developer-reload",
                &[("plugin", plugin)],
            ),
            Self::OfficialAutoUpdateChanged { enabled } => i18n.translate(if *enabled {
                "settings-plugin-notice-auto-update-enabled"
            } else {
                "settings-plugin-notice-auto-update-disabled"
            }),
            Self::OfficialPluginsAutoUpdated { updated, deferred } => {
                let mut parts = Vec::new();
                if !updated.is_empty() {
                    parts.push(localized_template(
                        i18n,
                        "settings-plugin-notice-official-updated",
                        &[("plugins", &updated.join(", "))],
                    ));
                }
                if !deferred.is_empty() {
                    parts.push(localized_template(
                        i18n,
                        "settings-plugin-notice-official-deferred",
                        &[("plugins", &deferred.join(", "))],
                    ));
                }
                parts.join(sentence_separator(i18n))
            }
        }
    }
}

fn sentence_separator(i18n: &Localization) -> &'static str {
    if i18n.language().starts_with("zh") || i18n.language().starts_with("ja") {
        "；"
    } else {
        " — "
    }
}

fn localized_template(i18n: &Localization, message_id: &str, values: &[(&str, &str)]) -> String {
    values
        .iter()
        .fold(i18n.translate(message_id), |message, (name, value)| {
            replace_placeholder(message, name, value)
        })
}

impl Default for PluginManagementSnapshot {
    fn default() -> Self {
        Self {
            busy: false,
            catalog: PluginCatalog {
                installed: Vec::new(),
                marketplace: MarketplaceIndex::default(),
                marketplace_errors: Vec::new(),
                revocations: None,
            },
            publishers: BTreeMap::new(),
            capabilities: BTreeMap::new(),
            preferences: BTreeMap::new(),
            capability_audit: BTreeMap::new(),
            message: None,
            error: None,
            marketplace_refresh: None,
            official_plugin_auto_update: false,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PluginPublisherSnapshot {
    pub(crate) display_name: String,
    pub(crate) key_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct PluginCapabilityAuditSnapshot {
    pub(crate) capability: String,
    pub(crate) scope: String,
    pub(crate) outcome: String,
    pub(crate) detail: Option<String>,
}

#[derive(Clone)]
pub(crate) struct PluginManagementPort {
    state: Arc<RwLock<PluginManagementSnapshot>>,
    revision: Arc<AtomicU64>,
    commands: Option<crossbeam_channel::Sender<Command>>,
    data_dir: Option<PathBuf>,
    /// Pending settings navigation target. Kept outside the snapshot so
    /// background snapshot republishing cannot discard it before the settings
    /// surface consumes it.
    settings_focus: Arc<RwLock<Option<PluginSettingsFocus>>>,
}

impl Default for PluginManagementPort {
    fn default() -> Self {
        Self {
            state: Arc::new(RwLock::new(PluginManagementSnapshot::default())),
            revision: Arc::new(AtomicU64::new(0)),
            commands: None,
            data_dir: None,
            settings_focus: Arc::new(RwLock::new(None)),
        }
    }
}

impl PluginManagementPort {
    pub(crate) fn spawn(store: PluginStore) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let port = Self {
            state: Arc::new(RwLock::new(PluginManagementSnapshot::default())),
            revision: Arc::new(AtomicU64::new(0)),
            commands: Some(tx.clone()),
            data_dir: Some(store.data_dir().to_path_buf()),
            settings_focus: Arc::new(RwLock::new(None)),
        };
        let state = port.state.clone();
        let revision = port.revision.clone();
        let initial_storage = Storage::open_at(store.data_dir()).ok();
        publish_snapshot(
            &store,
            initial_storage.as_ref(),
            &state,
            &revision,
            None,
            None,
            None,
        );
        std::thread::spawn(move || {
            let storage = Storage::open_at(store.data_dir()).ok();
            loop {
                let command = match rx.recv_timeout(MARKETPLACE_REFRESH_INTERVAL) {
                    Ok(command) => command,
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => Command::SyncMarketplace,
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                };
                set_busy(&state, &revision, true, None, None);
                let outcome = match command {
                    Command::SyncMarketplace => {
                        let (status, message, error) = match sync_marketplaces(&store) {
                            Ok(status) => {
                                if official_plugin_auto_update_enabled(storage.as_ref()) {
                                    let report = auto_update_official_plugins(&store);
                                    (
                                        status,
                                        report.notice(),
                                        (!report.failures.is_empty())
                                            .then(|| report.failures.join("; ")),
                                    )
                                } else {
                                    (status, None, None)
                                }
                            }
                            Err(error) => {
                                tracing::warn!(
                                    error = %format!("{error:#}"),
                                    "plugin marketplace refresh failed"
                                );
                                (MarketplaceRefreshStatus::Unavailable, None, None)
                            }
                        };
                        publish_snapshot(
                            &store,
                            storage.as_ref(),
                            &state,
                            &revision,
                            message,
                            error,
                            Some(status),
                        );
                        continue;
                    }
                    Command::Install(request) => store
                        .install_from_marketplace_request(&request)
                        .map(|operation| Some(operation_notice(operation))),
                    Command::InstallPath(path) => {
                        let operation = if store.developer_mode() {
                            store.replace_development(&path)
                        } else {
                            store.install(&path)
                        };
                        operation.map(|operation| Some(operation_notice(operation)))
                    }
                    Command::Update(request) => store
                        .update_from_marketplace_request(&request)
                        .map(|operation| Some(operation_notice(operation))),
                    Command::Remove(plugin_id) => remove_plugin(&store, &plugin_id).map(Some),
                    Command::GrantCapability {
                        plugin_id,
                        capability,
                        scope,
                    } => storage
                        .as_ref()
                        .context("capability storage is unavailable")
                        .and_then(|storage| {
                            grant_capability(&store, storage, &plugin_id, &capability, &scope)
                        })
                        .map(Some),
                    Command::RevokeCapability {
                        plugin_id,
                        capability,
                        scope,
                    } => storage
                        .as_ref()
                        .context("capability storage is unavailable")
                        .and_then(|storage| {
                            revoke_capability(&store, storage, &plugin_id, &capability, &scope)
                        })
                        .map(Some),
                    Command::SetPreference {
                        plugin_id,
                        key,
                        value,
                    } => storage
                        .as_ref()
                        .context("preference storage is unavailable")
                        .and_then(|storage| {
                            set_preference(&store, storage, &plugin_id, &key, &value)
                        }),
                    Command::SetOfficialPluginAutoUpdate(enabled) => storage
                        .as_ref()
                        .context("plugin settings storage is unavailable")
                        .and_then(|storage| set_official_plugin_auto_update(storage, enabled))
                        .map(Some),
                };
                let (message, error) = match outcome {
                    Ok(message) => (message, None),
                    Err(error) => (None, Some(format!("{error:#}"))),
                };
                publish_snapshot(
                    &store,
                    storage.as_ref(),
                    &state,
                    &revision,
                    message,
                    error,
                    None,
                );
            }
        });
        port
    }

    pub(crate) fn snapshot(&self) -> PluginManagementSnapshot {
        self.state
            .read()
            .map(|state| state.clone())
            .unwrap_or_default()
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub(crate) fn sync_marketplace(&self) {
        self.send(Command::SyncMarketplace);
    }

    pub(crate) fn set_official_plugin_auto_update(&self, enabled: bool) {
        self.send(Command::SetOfficialPluginAutoUpdate(enabled));
    }

    pub(crate) fn install(&self, request: MarketplaceRequest) {
        self.send(Command::Install(request));
    }

    pub(crate) fn install_path(&self, path: impl Into<PathBuf>) {
        self.send(Command::InstallPath(path.into()));
    }

    pub(crate) fn update(&self, request: MarketplaceRequest) {
        self.send(Command::Update(request));
    }

    pub(crate) fn remove(&self, plugin_id: impl Into<String>) {
        self.send(Command::Remove(plugin_id.into()));
    }

    pub(crate) fn grant_capability(
        &self,
        plugin_id: impl Into<String>,
        capability: impl Into<String>,
        scope: impl Into<String>,
    ) {
        self.send(Command::GrantCapability {
            plugin_id: plugin_id.into(),
            capability: capability.into(),
            scope: scope.into(),
        });
    }

    pub(crate) fn revoke_capability(
        &self,
        plugin_id: impl Into<String>,
        capability: impl Into<String>,
        scope: impl Into<String>,
    ) {
        self.send(Command::RevokeCapability {
            plugin_id: plugin_id.into(),
            capability: capability.into(),
            scope: scope.into(),
        });
    }

    /// Requests that the settings window opens a specific plugin detail page.
    /// The revision bump makes the main loop refresh open windows so the
    /// settings surface picks the focus up even when it is already open.
    pub(crate) fn focus_plugin_settings(&self, focus: PluginSettingsFocus) {
        if let Ok(mut slot) = self.settings_focus.write() {
            *slot = Some(focus);
        }
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn take_settings_focus(&self) -> Option<PluginSettingsFocus> {
        self.settings_focus
            .write()
            .ok()
            .and_then(|mut slot| slot.take())
    }

    /// Required preferences that have no valid stored value or default. The
    /// snapshot's resolved preference map already drops invalid values and
    /// fills defaults, so a missing key means the user still has to provide
    /// one before the plugin can run correctly.
    pub(crate) fn missing_required_preferences(&self, plugin_id: &str) -> Result<Vec<String>> {
        let current = self.snapshot();
        let plugin = current
            .catalog
            .installed
            .iter()
            .find(|plugin| plugin.manifest.id == plugin_id)
            .with_context(|| format!("plugin '{plugin_id}' is not installed"))?;
        Ok(missing_required_fields(
            &plugin.manifest.preferences,
            current.preferences.get(plugin_id),
        ))
    }

    pub(crate) fn missing_launch_capabilities(
        &self,
        plugin_id: &str,
    ) -> Result<Vec<PluginCapabilitySnapshot>> {
        let data_dir = self
            .data_dir
            .as_ref()
            .context("plugin management is unavailable")?;
        let current = self.snapshot();
        if !current
            .catalog
            .installed
            .iter()
            .any(|plugin| plugin.manifest.id == plugin_id)
        {
            anyhow::bail!("plugin '{plugin_id}' is not installed");
        }
        let storage = Storage::open_at(data_dir)?;
        Ok(capability_snapshots(&current.catalog, &storage)
            .remove(plugin_id)
            .unwrap_or_default()
            .into_iter()
            .filter(PluginCapabilitySnapshot::needs_user_grant)
            .collect())
    }

    /// Applies the launch consent decision synchronously so the caller can
    /// start the plugin only after every grantable requested capability has
    /// been persisted. Blocked capabilities are intentionally left denied.
    pub(crate) fn grant_launch_capabilities(&self, plugin_id: &str) -> Result<usize> {
        let data_dir = self
            .data_dir
            .as_ref()
            .context("plugin management is unavailable")?;
        let current = self.snapshot();
        let plugin = current
            .catalog
            .installed
            .iter()
            .find(|plugin| plugin.manifest.id == plugin_id)
            .with_context(|| format!("plugin '{plugin_id}' is not installed"))?;
        let inspection = plugin
            .inspection
            .as_ref()
            .with_context(|| format!("plugin '{plugin_id}' failed package inspection"))?;
        let storage = Storage::open_at(data_dir)?;
        let required = capability_snapshots(&current.catalog, &storage)
            .remove(plugin_id)
            .unwrap_or_default()
            .into_iter()
            .filter(PluginCapabilitySnapshot::needs_user_grant)
            .filter(|capability| capability.release_allowed)
            .collect::<Vec<_>>();

        for capability in &required {
            grant_declared_capability(
                &storage,
                plugin_id,
                inspection,
                &capability.descriptor.permission,
                &capability.descriptor.scope,
            )?;
        }

        let capabilities = capability_snapshots(&current.catalog, &storage);
        let capability_audit = capability_audit_snapshots(&current.catalog, &storage);
        if let Ok(mut state) = self.state.write() {
            state.capabilities = capabilities;
            state.capability_audit = capability_audit;
            state.message =
                (!required.is_empty()).then(|| PluginManagementNotice::CapabilitiesAllowed {
                    plugin: inspection.name.clone(),
                    count: required.len(),
                });
            state.error = None;
        }
        self.revision.fetch_add(1, Ordering::Release);
        Ok(required.len())
    }

    pub(crate) fn set_preference(
        &self,
        plugin_id: impl Into<String>,
        key: impl Into<String>,
        value: Value,
    ) {
        let plugin_id = plugin_id.into();
        let key = key.into();
        let validation = {
            let current = self.snapshot();
            current
                .catalog
                .installed
                .iter()
                .find(|plugin| plugin.manifest.id == plugin_id)
                .ok_or_else(|| format!("plugin '{plugin_id}' is not installed"))
                .and_then(|plugin| {
                    plugin
                        .manifest
                        .preferences
                        .validate_value(&key, &value)
                        .map_err(|error| error.to_string())
                })
        };
        if let Err(error) = validation {
            if let Ok(mut current) = self.state.write() {
                if current
                    .catalog
                    .installed
                    .iter()
                    .any(|plugin| plugin.manifest.id == plugin_id)
                {
                    // Keep an invalid intermediate value as a UI draft. It is
                    // never sent to the plugin or persisted until it validates.
                    current
                        .preferences
                        .entry(plugin_id.clone())
                        .or_default()
                        .insert(key, value);
                }
                current.error = Some(error);
                current.marketplace_refresh = None;
            }
            self.revision.fetch_add(1, Ordering::Release);
            return;
        }
        if let Ok(mut current) = self.state.write() {
            current
                .preferences
                .entry(plugin_id.clone())
                .or_default()
                .insert(key.clone(), value.clone());
            current.error = None;
            current.marketplace_refresh = None;
        }
        self.revision.fetch_add(1, Ordering::Release);
        self.send(Command::SetPreference {
            plugin_id,
            key,
            value,
        });
    }

    pub(crate) fn reload_developer(&self, plugin_id: &str) {
        let Some(data_dir) = self.data_dir.as_deref() else {
            return;
        };
        let snapshot = self.snapshot();
        let plugin = snapshot
            .catalog
            .installed
            .iter()
            .find(|plugin| plugin.manifest.id == plugin_id);
        let plugin_name = plugin.map(|plugin| plugin.manifest.name.clone());
        let result = plugin
            .context("plugin is not installed")
            .and_then(|plugin| {
                let command = plugin
                    .manifest
                    .commands
                    .first()
                    .context("plugin has no launch command")?;
                request_development_reload(
                    data_dir,
                    &DevelopmentReloadRequest {
                        plugin_id: plugin_id.into(),
                        command: command.name.clone(),
                        title: plugin.manifest.name.clone(),
                        open: true,
                        requested_at: unix_millis(),
                    },
                )
                .map(|_| ())
            });
        if let Ok(mut current) = self.state.write() {
            match result {
                Ok(()) => {
                    current.message = Some(PluginManagementNotice::DeveloperReloadRequested {
                        plugin: plugin_name.unwrap_or_else(|| plugin_id.to_owned()),
                    });
                    current.error = None;
                    current.marketplace_refresh = None;
                }
                Err(error) => {
                    current.error = Some(format!("{error:#}"));
                    current.marketplace_refresh = None;
                }
            }
        }
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn show_error(&self, error: String) {
        if let Ok(mut current) = self.state.write() {
            current.error = Some(error);
            current.message = None;
            current.marketplace_refresh = None;
        }
        self.revision.fetch_add(1, Ordering::Release);
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }
}

fn publish_snapshot(
    store: &PluginStore,
    storage: Option<&Storage>,
    state: &Arc<RwLock<PluginManagementSnapshot>>,
    revision: &Arc<AtomicU64>,
    message: Option<PluginManagementNotice>,
    error: Option<String>,
    marketplace_refresh: Option<MarketplaceRefreshStatus>,
) {
    let catalog = store.catalog();
    if !catalog.marketplace_errors.is_empty() {
        tracing::warn!(
            errors = %catalog.marketplace_errors.join("; "),
            "plugin marketplace cache could not be verified"
        );
    }
    let publishers = publisher_snapshots(store);
    let capabilities = storage
        .map(|storage| capability_snapshots(&catalog, storage))
        .unwrap_or_default();
    let preferences = storage
        .map(|storage| preference_snapshots(&catalog, storage))
        .unwrap_or_default();
    let capability_audit = storage
        .map(|storage| capability_audit_snapshots(&catalog, storage))
        .unwrap_or_default();
    let official_plugin_auto_update = official_plugin_auto_update_enabled(storage);
    if let Ok(mut current) = state.write() {
        *current = PluginManagementSnapshot {
            busy: false,
            catalog,
            publishers,
            capabilities,
            preferences,
            capability_audit,
            message,
            error,
            marketplace_refresh,
            official_plugin_auto_update,
        };
    }
    revision.fetch_add(1, Ordering::Release);
}

fn publisher_snapshots(store: &PluginStore) -> BTreeMap<String, PluginPublisherSnapshot> {
    store
        .publishers()
        .unwrap_or_default()
        .into_iter()
        .map(|publisher| {
            (
                publisher.id,
                PluginPublisherSnapshot {
                    display_name: publisher.display_name,
                    key_ids: publisher.keys.into_iter().map(|key| key.key_id).collect(),
                },
            )
        })
        .collect()
}

#[allow(dead_code)]
enum Command {
    SyncMarketplace,
    Install(MarketplaceRequest),
    InstallPath(PathBuf),
    Update(MarketplaceRequest),
    Remove(String),
    GrantCapability {
        plugin_id: String,
        capability: String,
        scope: String,
    },
    RevokeCapability {
        plugin_id: String,
        capability: String,
        scope: String,
    },
    SetPreference {
        plugin_id: String,
        key: String,
        value: Value,
    },
    SetOfficialPluginAutoUpdate(bool),
}

/// Required preference keys without a valid value. `resolved` is the resolved
/// preference map from the snapshot (defaults applied, invalid values dropped)
/// or a UI draft overlay; either way, values that fail validation count as
/// missing because they never reach the plugin.
pub(crate) fn missing_required_fields(
    manifest_preferences: &steward_plugin_registry::PluginPreferences,
    resolved: Option<&BTreeMap<String, Value>>,
) -> Vec<String> {
    manifest_preferences
        .fields
        .iter()
        .filter(|field| field.required)
        .filter(|field| {
            resolved
                .and_then(|values| values.get(&field.key))
                .filter(|value| {
                    manifest_preferences
                        .validate_value(&field.key, value)
                        .is_ok()
                })
                .is_none()
        })
        .map(|field| field.key.clone())
        .collect()
}

fn capability_snapshots(
    catalog: &PluginCatalog,
    storage: &Storage,
) -> BTreeMap<String, Vec<PluginCapabilitySnapshot>> {
    let mut snapshots = BTreeMap::new();
    for plugin in &catalog.installed {
        let Some(inspection) = &plugin.inspection else {
            continue;
        };
        let matching = inspection
            .publisher_key_id
            .as_deref()
            .and_then(|publisher| {
                storage
                    .matching_capability_grants(&inspection.app_id, publisher, &inspection.version)
                    .ok()
            })
            .unwrap_or_default();
        let mut capabilities = inspection
            .declared_capabilities
            .iter()
            .map(|descriptor| PluginCapabilitySnapshot {
                descriptor: descriptor.clone(),
                grant_ids: matching
                    .iter()
                    .filter(|grant| {
                        grant.capability == descriptor.permission && grant.scope == descriptor.scope
                    })
                    .map(|grant| grant.id)
                    .collect(),
                automatic: !descriptor.sensitive,
                legacy_compatible: inspection.legacy_compatibility,
                release_allowed: release_allows_capability(descriptor),
            })
            .collect::<Vec<_>>();
        for grant in &matching {
            if !matches!(grant.capability.as_str(), FS_READ | FS_WRITE)
                || !grant.scope.starts_with("path=")
                || capabilities.iter().any(|capability| {
                    capability.descriptor.permission == grant.capability
                        && capability.descriptor.scope == grant.scope
                })
            {
                continue;
            }
            let descriptor =
                CapabilityDescriptor::new(grant.capability.clone(), grant.scope.clone());
            capabilities.push(PluginCapabilitySnapshot {
                release_allowed: release_allows_capability(&descriptor),
                descriptor,
                grant_ids: vec![grant.id],
                automatic: false,
                legacy_compatible: false,
            });
        }
        capabilities.sort_by(|left, right| left.descriptor.cmp(&right.descriptor));
        snapshots.insert(plugin.manifest.id.clone(), capabilities);
    }
    snapshots
}

fn preference_snapshots(
    catalog: &PluginCatalog,
    storage: &Storage,
) -> BTreeMap<String, BTreeMap<String, Value>> {
    catalog
        .installed
        .iter()
        .filter_map(|plugin| {
            if plugin.manifest.preferences.is_empty() {
                return None;
            }
            let stored = storage
                .plugin_preferences(&plugin.manifest.id)
                .unwrap_or_default();
            Some((
                plugin.manifest.id.clone(),
                plugin.manifest.preferences.resolve_values(&stored),
            ))
        })
        .collect()
}

fn capability_audit_snapshots(
    catalog: &PluginCatalog,
    storage: &Storage,
) -> BTreeMap<String, Vec<PluginCapabilityAuditSnapshot>> {
    catalog
        .installed
        .iter()
        .filter_map(|plugin| {
            let mut audit = storage
                .capability_audit(&plugin.manifest.id)
                .ok()?
                .into_iter()
                .map(|entry| PluginCapabilityAuditSnapshot {
                    capability: entry.capability,
                    scope: entry.scope,
                    outcome: entry.outcome,
                    detail: entry.detail,
                })
                .collect::<Vec<_>>();
            if audit.len() > 40 {
                audit.drain(..audit.len() - 40);
            }
            Some((plugin.manifest.id.clone(), audit))
        })
        .collect()
}

fn set_preference(
    store: &PluginStore,
    storage: &Storage,
    plugin_id: &str,
    key: &str,
    value: &Value,
) -> Result<Option<PluginManagementNotice>> {
    let catalog = store.catalog();
    let plugin = catalog
        .installed
        .iter()
        .find(|plugin| plugin.manifest.id == plugin_id)
        .with_context(|| format!("plugin '{plugin_id}' is not installed"))?;
    plugin
        .manifest
        .preferences
        .validate_value(key, value)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    storage.set_plugin_preference(plugin_id, key, value, unix_seconds())?;
    Ok(None)
}

pub(crate) fn release_allows_capability(descriptor: &CapabilityDescriptor) -> bool {
    match descriptor.permission.as_str() {
        CLIPBOARD_HISTORY | CLIPBOARD_WRITE | STORAGE_GET | STORAGE_SET | SECRETS_GET
        | SECRETS_SET | SECRETS_DELETE | SECRETS_LIST | CALENDAR_HOLIDAYS | WINDOW_CLOSE
        | PREFERENCES_GET | PREFERENCES_ALL | FEEDBACK_TOAST | FEEDBACK_CONFIRM
        | FEEDBACK_PROGRESS | FS_PICK | FS_WALK | FS_READ_TEXT | FS_WRITE_TEXT | FS_GRANTS
        | FS_CANCEL_WALK | SYSTEM_OPEN_PATH | SYSTEM_REVEAL_PATH | SYSTEM_OPEN_WITH
        | SYSTEM_APPLICATIONS | EXEC_CANCEL => true,
        FS_READ | FS_WRITE => {
            descriptor.scope == "path=${dataDir}" || descriptor.scope.starts_with("path=")
        }
        NET_FETCH => {
            let methods = descriptor
                .scope
                .split(';')
                .find_map(|part| part.strip_prefix("methods="))
                .unwrap_or_default();
            descriptor.scope == "host=steward"
                || (descriptor.scope.contains("schemes=https")
                    && !descriptor.scope.contains("schemes=http,")
                    && !descriptor.scope.contains(",http")
                    && !methods.is_empty()
                    && methods.split(',').all(|method| {
                        matches!(method, "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE")
                    })
                    && (descriptor.scope.ends_with("port=")
                        || descriptor.scope.ends_with("port=443")))
        }
        EXEC_RUN => {
            descriptor.scope == "host=steward"
                || descriptor
                    .scope
                    .strip_prefix("executable=")
                    .is_some_and(controlled_executable_allowed)
        }
        SYSTEM_OPEN_URL => matches!(
            descriptor.scope.strip_prefix("scheme=").unwrap_or_default(),
            "https" | "mailto"
        ),
        "steward.system.clipboard" => true,
        _ => false,
    }
}

fn controlled_executable_allowed(executable: &str) -> bool {
    let executable = executable.trim();
    if !executable.to_ascii_lowercase().ends_with(".exe") {
        return false;
    }
    let name = std::path::Path::new(executable)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    !matches!(
        name.as_str(),
        "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "wsl.exe"
            | "bash.exe"
            | "sh.exe"
            | "cscript.exe"
            | "wscript.exe"
            | "mshta.exe"
            | "rundll32.exe"
            | "python.exe"
            | "python3.exe"
            | "py.exe"
            | "node.exe"
            | "nodejs.exe"
            | "deno.exe"
            | "bun.exe"
            | "perl.exe"
            | "ruby.exe"
            | "java.exe"
            | "javaw.exe"
            | "dotnet.exe"
            | "powershell_ise.exe"
            | "wt.exe"
            | "conhost.exe"
    )
}

fn grant_capability(
    store: &PluginStore,
    storage: &Storage,
    plugin_id: &str,
    capability: &str,
    scope: &str,
) -> Result<PluginManagementNotice> {
    let plugin = store
        .list_installed()
        .into_iter()
        .find(|plugin| plugin.manifest.id == plugin_id)
        .with_context(|| format!("plugin '{plugin_id}' is not installed"))?;
    let inspection = plugin
        .inspection
        .with_context(|| format!("plugin '{plugin_id}' failed package inspection"))?;
    grant_declared_capability(storage, plugin_id, &inspection, capability, scope)
}

fn grant_declared_capability(
    storage: &Storage,
    plugin_id: &str,
    inspection: &steward_plugin_store::PackageInspection,
    capability: &str,
    scope: &str,
) -> Result<PluginManagementNotice> {
    if !inspection.installable() {
        anyhow::bail!("plugin '{plugin_id}' does not pass current trust and policy checks");
    }
    let descriptor = inspection
        .declared_capabilities
        .iter()
        .find(|descriptor| descriptor.permission == capability && descriptor.scope == scope)
        .with_context(|| format!("plugin '{plugin_id}' did not declare '{capability}'"))?;
    if !release_allows_capability(descriptor) {
        anyhow::bail!("'{capability}' is not available under the current host policy");
    }
    if !descriptor.sensitive {
        anyhow::bail!("'{capability}' is granted automatically and cannot be revoked");
    }
    if inspection.legacy_compatibility {
        anyhow::bail!("'{capability}' is covered by legacy official compatibility");
    }
    let publisher = inspection
        .publisher_key_id
        .as_deref()
        .context("package has no trusted publisher identity")?
        .to_owned();
    Version::parse(&inspection.version).context("parse installed plugin version")?;
    storage.grant_capability(&NewCapabilityGrant {
        plugin_id: plugin_id.into(),
        publisher_fingerprint: publisher,
        version_range: format!("^{}", inspection.version),
        capability: capability.into(),
        scope: scope.into(),
        granted_at: unix_seconds(),
    })?;
    Ok(PluginManagementNotice::CapabilityAllowed {
        plugin: inspection.name.clone(),
        version: inspection.version.clone(),
        capability: capability.into(),
    })
}

fn revoke_capability(
    store: &PluginStore,
    storage: &Storage,
    plugin_id: &str,
    capability: &str,
    scope: &str,
) -> Result<PluginManagementNotice> {
    let plugin = store
        .list_installed()
        .into_iter()
        .find(|plugin| plugin.manifest.id == plugin_id)
        .with_context(|| format!("plugin '{plugin_id}' is not installed"))?;
    let inspection = plugin
        .inspection
        .with_context(|| format!("plugin '{plugin_id}' failed package inspection"))?;
    revoke_declared_capability(storage, plugin_id, &inspection, capability, scope)
}

fn revoke_declared_capability(
    storage: &Storage,
    plugin_id: &str,
    inspection: &steward_plugin_store::PackageInspection,
    capability: &str,
    scope: &str,
) -> Result<PluginManagementNotice> {
    let publisher = inspection
        .publisher_key_id
        .as_deref()
        .context("package has no trusted publisher identity")?;
    let version = Version::parse(&inspection.version).context("parse installed plugin version")?;
    let grants = storage
        .active_capability_grants(plugin_id)?
        .into_iter()
        .filter(|grant| {
            grant.publisher_fingerprint == publisher
                && grant.capability == capability
                && grant.scope == scope
                && VersionReq::parse(&grant.version_range)
                    .map(|requirement| requirement.matches(&version))
                    .unwrap_or(false)
        })
        .collect::<Vec<_>>();
    if grants.is_empty() {
        anyhow::bail!("'{capability}' does not have an active grant");
    }
    let revoked_at = unix_seconds();
    for grant in &grants {
        storage.revoke_capability(grant.id, revoked_at)?;
    }
    Ok(PluginManagementNotice::CapabilityRevoked {
        plugin: inspection.name.clone(),
        version: inspection.version.clone(),
        capability: capability.into(),
    })
}

fn set_busy(
    state: &Arc<RwLock<PluginManagementSnapshot>>,
    revision: &Arc<AtomicU64>,
    busy: bool,
    message: Option<PluginManagementNotice>,
    error: Option<String>,
) {
    if let Ok(mut current) = state.write() {
        current.busy = busy;
        current.message = message;
        current.error = error;
        current.marketplace_refresh = None;
    }
    revision.fetch_add(1, Ordering::Release);
}
