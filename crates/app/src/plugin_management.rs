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

fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or_default()
}

fn operation_notice(operation: steward_plugin_store::PluginOperation) -> PluginManagementNotice {
    let added_sensitive_permissions = if operation.consent_required {
        operation.added_capabilities.len()
    } else {
        0
    };
    PluginManagementNotice::Operation {
        action: operation.action,
        plugin: operation.name,
        version: operation.version,
        added_sensitive_permissions,
    }
}

fn remove_plugin(store: &PluginStore, plugin_id: &str) -> Result<PluginManagementNotice> {
    let operation = store.remove(plugin_id)?;
    if let Err(error) = crate::plugin_secrets::remove_plugin_secrets(store.data_dir(), plugin_id) {
        tracing::warn!(
            plugin_id,
            error = ?error,
            "plugin was removed but its encrypted secret namespace could not be cleaned"
        );
    }
    Ok(operation_notice(operation))
}

fn sync_marketplaces(store: &PluginStore) -> Result<MarketplaceRefreshStatus> {
    store.sync_marketplace().context("sync local marketplace")?;
    let remote = store
        .sync_remote_marketplace()
        .context("sync remote marketplace")?;
    Ok(if remote.fetched {
        MarketplaceRefreshStatus::Updated
    } else {
        MarketplaceRefreshStatus::UpToDate
    })
}

fn official_plugin_auto_update_enabled(storage: Option<&Storage>) -> bool {
    storage
        .and_then(|storage| storage.get_setting(OFFICIAL_PLUGIN_AUTO_UPDATE_SETTING))
        .as_deref()
        == Some("true")
}

fn set_official_plugin_auto_update(
    storage: &Storage,
    enabled: bool,
) -> Result<PluginManagementNotice> {
    storage.set_setting(
        OFFICIAL_PLUGIN_AUTO_UPDATE_SETTING,
        if enabled { "true" } else { "false" },
    )?;
    Ok(PluginManagementNotice::OfficialAutoUpdateChanged { enabled })
}

#[derive(Default)]
struct OfficialUpdateReport {
    updated: Vec<String>,
    deferred: Vec<String>,
    failures: Vec<String>,
}

impl OfficialUpdateReport {
    fn notice(&self) -> Option<PluginManagementNotice> {
        (!self.updated.is_empty() || !self.deferred.is_empty()).then(|| {
            PluginManagementNotice::OfficialPluginsAutoUpdated {
                updated: self.updated.clone(),
                deferred: self.deferred.clone(),
            }
        })
    }
}

fn auto_update_official_plugins(store: &PluginStore) -> OfficialUpdateReport {
    let catalog = store.catalog();
    let mut report = OfficialUpdateReport::default();
    for plugin in &catalog.installed {
        if !is_official_plugin_id(&plugin.manifest.id) {
            continue;
        }
        let Some(inspection) = plugin.inspection.as_ref() else {
            continue;
        };
        let Some(entry) = latest_automatic_update_candidate(
            &plugin.manifest.id,
            &plugin.manifest.version,
            inspection.build,
            inspection.publisher_key_id.as_deref(),
            &catalog.marketplace.entries,
        ) else {
            continue;
        };
        let label = format!("{} {}", entry.name, entry.version);
        if adds_declared_capability(&inspection.declared_capabilities, &entry.capabilities) {
            report.deferred.push(label);
            continue;
        }
        match store.update_from_marketplace_request(&MarketplaceRequest::from(entry)) {
            Ok(_) => report.updated.push(label),
            Err(error) => report.failures.push(format!("{label}: {error:#}")),
        }
    }
    report
}

fn latest_automatic_update_candidate<'a>(
    plugin_id: &str,
    installed_version: &str,
    installed_build: u64,
    installed_publisher: Option<&str>,
    entries: &'a [MarketplaceEntry],
) -> Option<&'a MarketplaceEntry> {
    entries
        .iter()
        .filter(|entry| {
            entry.id == plugin_id
                && entry.source == MarketplaceSource::Remote
                && entry.catalog_channel() == MarketplaceChannel::Stable
                && !entry.revoked
                && marketplace_entry_is_compatible(entry)
                && marketplace_entry_is_newer(entry, installed_version, installed_build)
                && marketplace_publisher_matches(installed_publisher, &entry.publisher_key_id)
        })
        .max_by(|left, right| {
            compare_marketplace_versions(&left.version, &right.version)
                .then_with(|| left.build.cmp(&right.build))
        })
}

fn marketplace_entry_is_compatible(entry: &MarketplaceEntry) -> bool {
    let Some(required) = entry.min_host_version.as_deref() else {
        return true;
    };
    let Ok(required) = Version::parse(required) else {
        return false;
    };
    let Ok(current) = Version::parse(steward_plugin_contract::HOST_API_VERSION) else {
        return false;
    };
    required <= current
}

fn marketplace_entry_is_newer(
    entry: &MarketplaceEntry,
    installed_version: &str,
    installed_build: u64,
) -> bool {
    let ordering = compare_marketplace_versions(&entry.version, installed_version);
    ordering.is_gt() || (ordering.is_eq() && entry.build > installed_build)
}

fn marketplace_publisher_matches(
    installed_publisher: Option<&str>,
    candidate_publisher: &str,
) -> bool {
    installed_publisher
        .is_some_and(|publisher| !publisher.is_empty() && publisher == candidate_publisher)
}

fn compare_marketplace_versions(left: &str, right: &str) -> CmpOrdering {
    match (Version::parse(left), Version::parse(right)) {
        (Ok(left), Ok(right)) => left.cmp(&right),
        _ => left.cmp(right),
    }
}

fn adds_declared_capability(
    installed: &[CapabilityDescriptor],
    candidate: &[CapabilityDescriptor],
) -> bool {
    let installed = installed
        .iter()
        .map(|capability| {
            (
                capability.permission.as_str(),
                capability.scope.as_str(),
                capability.sensitive,
            )
        })
        .collect::<BTreeSet<_>>();
    candidate.iter().any(|capability| {
        !installed.contains(&(
            capability.permission.as_str(),
            capability.scope.as_str(),
            capability.sensitive,
        ))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use steward_plugin_registry::{
        PluginCommand, PluginManifest, PluginPreferences, Trigger, TriggerType, PACKAGE_FILE,
        SCHEMA_VERSION,
    };
    use steward_plugin_store::{
        InstalledPlugin, PackageInspection, PackagePolicyReport, PluginCatalog,
    };

    fn catalog() -> PluginCatalog {
        let preferences: PluginPreferences = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1,
            "fields": [{
                "key": "workspace",
                "title": "Workspace",
                "type": "folder"
            }]
        }))
        .unwrap();
        let manifest = PluginManifest {
            schema_version: SCHEMA_VERSION,
            id: "com.example.test".into(),
            name: "Test".into(),
            author: None,
            version: "1.2.3".into(),
            min_host_version: Some("0.1.0".into()),
            icon: None,
            package: PACKAGE_FILE.into(),
            preferences,
            commands: vec![PluginCommand {
                name: "test".into(),
                title: "Test".into(),
                keywords: Vec::new(),
                trigger: Trigger {
                    kind: TriggerType::Command,
                    value: None,
                },
                presentation: None,
            }],
        };
        let inspection = PackageInspection {
            manifest: manifest.clone(),
            app_id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            build: 1,
            package_sha256: "abc".into(),
            publisher_key_id: Some("SHA256:publisher".into()),
            signature_valid: true,
            signature_error: None,
            trusted: true,
            trust_error: None,
            min_runtime: None,
            min_host_version: manifest.min_host_version.clone(),
            legacy_compatibility: false,
            declared_capabilities: vec![
                CapabilityDescriptor::new("steward.clipboard.write", "host=steward"),
                CapabilityDescriptor::new("steward.storage.get", "host=steward"),
                CapabilityDescriptor::new(
                    "steward.net.fetch",
                    "host=example.com;schemes=https;methods=GET;paths=;pathPrefixes=;port=",
                ),
            ],
            policy: PackagePolicyReport {
                passed: true,
                errors: Vec::new(),
                warnings: Vec::new(),
                denied_capabilities: Vec::new(),
            },
        };
        PluginCatalog {
            installed: vec![InstalledPlugin {
                manifest,
                directory: PathBuf::new(),
                package_path: PathBuf::new(),
                inspection: Some(inspection),
                error: None,
                history: Vec::new(),
            }],
            marketplace: MarketplaceIndex::default(),
            marketplace_errors: Vec::new(),
            revocations: None,
        }
    }

    fn remote_entry(
        version: &str,
        build: u64,
        channel: &str,
        publisher_key_id: &str,
        capabilities: Vec<CapabilityDescriptor>,
    ) -> MarketplaceEntry {
        MarketplaceEntry {
            id: "it.aspirin.calendar".into(),
            name: "Calendar".into(),
            author: Some("Steward Team".into()),
            version: version.into(),
            build,
            icon: None,
            command_count: 1,
            description: String::new(),
            categories: Vec::new(),
            min_host_version: Some(steward_plugin_contract::HOST_API_VERSION.into()),
            source: MarketplaceSource::Remote,
            download_url: Some(format!("https://plugins.example.test/{version}.zip")),
            source_url: None,
            homepage: None,
            changelog_url: None,
            license: None,
            artifact_size: 1,
            capabilities,
            published_at: Some("2026-12-25T00:00:00Z".into()),
            channel: Some(channel.into()),
            revoked: false,
            revoked_reason: None,
            artifact: format!("remote/calendar/{version}.zip"),
            artifact_sha256: "a".repeat(64),
            package_sha256: "b".repeat(64),
            publisher_key_id: publisher_key_id.into(),
            publisher_id: Some("steward".into()),
            review_required: false,
            admission_policy_version: None,
            admission: None,
        }
    }

    #[test]
    fn official_auto_update_uses_only_compatible_matching_stable_entries() {
        let storage = CapabilityDescriptor::new("steward.storage.get", "host=steward");
        let mut incompatible =
            remote_entry("7.0.0", 7, "stable", "official-key", vec![storage.clone()]);
        incompatible.min_host_version = Some("99.0.0".into());
        let mut revoked = remote_entry("6.0.0", 6, "stable", "official-key", vec![storage.clone()]);
        revoked.revoked = true;
        let entries = vec![
            remote_entry("1.2.0", 2, "stable", "official-key", vec![storage.clone()]),
            remote_entry(
                "1.3.0",
                3,
                "stable",
                "official-key",
                vec![
                    storage.clone(),
                    CapabilityDescriptor::new("steward.clipboard.write", "host=steward"),
                ],
            ),
            remote_entry("9.0.0", 9, "stable", "other-key", vec![storage.clone()]),
            remote_entry("8.0.0", 8, "preview", "official-key", vec![storage.clone()]),
            incompatible,
            revoked,
        ];
        let candidate = latest_automatic_update_candidate(
            "it.aspirin.calendar",
            "1.1.0",
            1,
            Some("official-key"),
            &entries,
        )
        .unwrap();
        assert_eq!(candidate.version, "1.3.0");
        assert!(adds_declared_capability(
            std::slice::from_ref(&storage),
            &candidate.capabilities
        ));

        let without_new_capability = entries
            .iter()
            .find(|entry| entry.version == "1.2.0")
            .unwrap();
        assert!(!adds_declared_capability(
            std::slice::from_ref(&storage),
            &without_new_capability.capabilities
        ));
        assert!(latest_automatic_update_candidate(
            "it.aspirin.calendar",
            "1.3.0",
            3,
            Some("official-key"),
            &entries,
        )
        .is_none());
        assert!(latest_automatic_update_candidate(
            "it.aspirin.calendar",
            "1.1.0",
            1,
            Some("different-key"),
            &entries,
        )
        .is_none());
    }

    #[test]
    fn official_auto_update_setting_is_persisted() {
        let dir = std::env::temp_dir().join(format!(
            "steward-plugin-auto-update-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let storage = Storage::open_at(&dir).unwrap();
        assert!(!official_plugin_auto_update_enabled(Some(&storage)));
        set_official_plugin_auto_update(&storage, true).unwrap();
        assert!(official_plugin_auto_update_enabled(Some(&storage)));
        set_official_plugin_auto_update(&storage, false).unwrap();
        assert!(!official_plugin_auto_update_enabled(Some(&storage)));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn management_notices_use_friendly_localized_copy() {
        let english = Localization::new_with_language(Some("en")).unwrap();
        let chinese = Localization::new_with_language(Some("zh")).unwrap();
        let notice = PluginManagementNotice::CapabilitiesAllowed {
            plugin: "Local Files".into(),
            count: 7,
        };
        let visible = |text: String| text.replace(['\u{2068}', '\u{2069}'], "");

        assert_eq!(
            visible(notice.localized(&english)),
            "Allowed all 7 permissions requested by Local Files"
        );
        assert_eq!(
            visible(notice.localized(&chinese)),
            "已允许 Local Files 使用它请求的 7 项权限"
        );
        assert!(!notice.localized(&english).contains("scope"));
        assert!(!notice.localized(&chinese).contains("scope"));

        let operation = PluginManagementNotice::Operation {
            action: PluginOperationKind::Update,
            plugin: "Local Files".into(),
            version: "1.4.0".into(),
            added_sensitive_permissions: 2,
        };
        assert_eq!(
            visible(operation.localized(&english)),
            "Updated Local Files to 1.4.0 — This version adds 2 new sensitive permissions. They stay disabled until you allow them"
        );
        assert_eq!(
            visible(operation.localized(&chinese)),
            "已将 Local Files 更新到 1.4.0；此版本新增了 2 项敏感权限。在你允许前，它们不会被启用"
        );
    }

    #[test]
    fn capability_snapshot_separates_automatic_and_user_grants() {
        let dir = std::env::temp_dir().join(format!(
            "steward-plugin-management-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let storage = Storage::open_at(&dir).unwrap();
        storage
            .grant_capability(&NewCapabilityGrant {
                plugin_id: "com.example.test".into(),
                publisher_fingerprint: "SHA256:publisher".into(),
                version_range: "^1.2.3".into(),
                capability: "steward.clipboard.write".into(),
                scope: "host=steward".into(),
                granted_at: 1,
            })
            .unwrap();
        let capabilities = capability_snapshots(&catalog(), &storage)
            .remove("com.example.test")
            .unwrap();
        let clipboard = capabilities
            .iter()
            .find(|capability| capability.descriptor.permission == "steward.clipboard.write")
            .unwrap();
        assert!(!clipboard.automatic);
        assert!(clipboard.allowed());
        assert_eq!(clipboard.grant_ids.len(), 1);
        let storage_access = capabilities
            .iter()
            .find(|capability| capability.descriptor.permission == "steward.storage.get")
            .unwrap();
        assert!(storage_access.automatic);
        assert!(storage_access.grant_ids.is_empty());
        let network = capabilities
            .iter()
            .find(|capability| capability.descriptor.permission == "steward.net.fetch")
            .unwrap();
        assert!(network.release_allowed);
        assert!(!network.allowed());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn selected_path_grants_are_visible_and_revocable() {
        let dir = std::env::temp_dir().join(format!(
            "steward-plugin-path-grant-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let storage = Storage::open_at(&dir).unwrap();
        let grant = storage
            .grant_capability(&NewCapabilityGrant {
                plugin_id: "com.example.test".into(),
                publisher_fingerprint: "SHA256:publisher".into(),
                version_range: "^1.2.3".into(),
                capability: FS_READ.into(),
                scope: r"path=D:\projects".into(),
                granted_at: 1,
            })
            .unwrap();
        let snapshot = capability_snapshots(&catalog(), &storage)
            .remove("com.example.test")
            .unwrap()
            .into_iter()
            .find(|capability| capability.descriptor.permission == FS_READ)
            .unwrap();
        assert_eq!(snapshot.descriptor.scope, r"path=D:\projects");
        assert_eq!(snapshot.grant_ids, vec![grant.id]);
        assert!(snapshot.release_allowed);
        assert!(snapshot.allowed());

        storage.revoke_capability(grant.id, 2).unwrap();
        assert!(!capability_snapshots(&catalog(), &storage)
            .remove("com.example.test")
            .unwrap()
            .into_iter()
            .any(|capability| capability.descriptor.permission == FS_READ));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn settings_release_policy_accepts_scoped_https_and_exact_exec() {
        assert!(release_allows_capability(&CapabilityDescriptor::new(
            "steward.net.fetch",
            "host=api.example.com;schemes=https;methods=GET;paths=;pathPrefixes=/v1;port="
        )));
        assert!(release_allows_capability(&CapabilityDescriptor::new(
            "steward.exec.run",
            "executable=git.exe"
        )));
        assert!(!release_allows_capability(&CapabilityDescriptor::new(
            "steward.exec.run",
            "executable=cmd.exe"
        )));
        assert!(!release_allows_capability(&CapabilityDescriptor::new(
            "steward.net.fetch",
            "host=api.example.com;schemes=http;methods=GET;paths=;pathPrefixes=;port="
        )));
    }

    #[test]
    fn approval_and_revocation_only_accept_declared_sensitive_capabilities() {
        let dir = std::env::temp_dir().join(format!(
            "steward-plugin-capability-actions-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let storage = Storage::open_at(&dir).unwrap();
        let catalog = catalog();
        let inspection = catalog.installed[0].inspection.as_ref().unwrap();

        assert!(grant_declared_capability(
            &storage,
            "com.example.test",
            inspection,
            "steward.storage.get",
            "host=steward",
        )
        .is_err());
        assert!(grant_declared_capability(
            &storage,
            "com.example.test",
            inspection,
            "steward.clipboard.write",
            "host=other",
        )
        .is_err());
        grant_declared_capability(
            &storage,
            "com.example.test",
            inspection,
            "steward.net.fetch",
            "host=example.com;schemes=https;methods=GET;paths=;pathPrefixes=;port=",
        )
        .unwrap();
        grant_declared_capability(
            &storage,
            "com.example.test",
            inspection,
            "steward.clipboard.write",
            "host=steward",
        )
        .unwrap();
        assert_eq!(
            storage
                .active_capability_grants("com.example.test")
                .unwrap()
                .len(),
            2
        );
        revoke_declared_capability(
            &storage,
            "com.example.test",
            inspection,
            "steward.clipboard.write",
            "host=steward",
        )
        .unwrap();
        assert_eq!(
            storage
                .active_capability_grants("com.example.test")
                .unwrap()
                .len(),
            1
        );
        revoke_declared_capability(
            &storage,
            "com.example.test",
            inspection,
            "steward.net.fetch",
            "host=example.com;schemes=https;methods=GET;paths=;pathPrefixes=;port=",
        )
        .unwrap();
        assert!(storage
            .active_capability_grants("com.example.test")
            .unwrap()
            .is_empty());
        let audit = storage.capability_audit("com.example.test").unwrap();
        assert!(audit.iter().any(|entry| entry.outcome == "granted"));
        assert!(audit.iter().any(|entry| entry.outcome == "revoked"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn launch_consent_persists_only_grantable_sensitive_capabilities() {
        let dir = std::env::temp_dir().join(format!(
            "steward-plugin-launch-consent-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut catalog = catalog();
        catalog.installed[0]
            .inspection
            .as_mut()
            .unwrap()
            .declared_capabilities
            .push(CapabilityDescriptor::new(EXEC_RUN, "executable=cmd.exe"));
        let port = PluginManagementPort {
            state: Arc::new(RwLock::new(PluginManagementSnapshot {
                catalog,
                ..PluginManagementSnapshot::default()
            })),
            revision: Arc::new(AtomicU64::new(0)),
            commands: None,
            data_dir: Some(dir.clone()),
            settings_focus: Arc::new(RwLock::new(None)),
        };

        let missing = port
            .missing_launch_capabilities("com.example.test")
            .unwrap();
        assert_eq!(missing.len(), 3);
        assert!(missing
            .iter()
            .all(|capability| capability.descriptor.sensitive));
        assert!(missing
            .iter()
            .all(|capability| capability.descriptor.permission != "steward.storage.get"));

        assert_eq!(
            port.grant_launch_capabilities("com.example.test").unwrap(),
            2
        );
        let remaining = port
            .missing_launch_capabilities("com.example.test")
            .unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].descriptor.permission, EXEC_RUN);
        assert!(!remaining[0].release_allowed);
        let grants = Storage::open_at(&dir)
            .unwrap()
            .active_capability_grants("com.example.test")
            .unwrap();
        assert_eq!(grants.len(), 2);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn invalid_preference_values_remain_local_ui_drafts() {
        let port = PluginManagementPort::default();
        if let Ok(mut state) = port.state.write() {
            state.catalog = catalog();
        }
        port.set_preference(
            "com.example.test",
            "workspace",
            serde_json::json!("relative/path"),
        );
        let snapshot = port.snapshot();
        assert!(snapshot.error.is_some());
        assert_eq!(
            snapshot
                .preferences
                .get("com.example.test")
                .and_then(|values| values.get("workspace")),
            Some(&serde_json::json!("relative/path"))
        );
    }

    fn port_with_preferences(
        preferences_json: serde_json::Value,
        resolved: BTreeMap<String, Value>,
    ) -> PluginManagementPort {
        let mut catalog = catalog();
        catalog.installed[0].manifest.preferences =
            serde_json::from_value(preferences_json).unwrap();
        let port = PluginManagementPort::default();
        if let Ok(mut state) = port.state.write() {
            state.catalog = catalog;
            state
                .preferences
                .insert("com.example.test".to_owned(), resolved);
        }
        port
    }

    #[test]
    fn required_preferences_without_values_are_reported_missing() {
        let port = port_with_preferences(
            serde_json::json!({
                "schemaVersion": 1,
                "fields": [
                    { "key": "token", "title": "Token", "type": "text", "required": true },
                    { "key": "note", "title": "Note", "type": "text" }
                ]
            }),
            BTreeMap::new(),
        );

        assert_eq!(
            port.missing_required_preferences("com.example.test")
                .unwrap(),
            vec!["token".to_owned()]
        );
    }

    #[test]
    fn defaulted_or_filled_required_preferences_are_not_missing() {
        let port = port_with_preferences(
            serde_json::json!({
                "schemaVersion": 1,
                "fields": [
                    {
                        "key": "withDefault",
                        "title": "With Default",
                        "type": "text",
                        "required": true,
                        "default": "preset"
                    },
                    { "key": "filled", "title": "Filled", "type": "text", "required": true }
                ]
            }),
            BTreeMap::from([
                ("withDefault".to_owned(), serde_json::json!("preset")),
                ("filled".to_owned(), serde_json::json!("value")),
            ]),
        );

        assert!(port
            .missing_required_preferences("com.example.test")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn invalid_drafts_do_not_satisfy_required_preferences() {
        let port = port_with_preferences(
            serde_json::json!({
                "schemaVersion": 1,
                "fields": [
                    { "key": "token", "title": "Token", "type": "text", "required": true }
                ]
            }),
            BTreeMap::from([("token".to_owned(), serde_json::json!("   "))]),
        );

        assert_eq!(
            port.missing_required_preferences("com.example.test")
                .unwrap(),
            vec!["token".to_owned()]
        );
    }

    #[test]
    fn settings_focus_is_delivered_once() {
        let port = PluginManagementPort::default();
        let request =
            MarketplaceRequest::exact("com.example.test", "1.2.3", 1, MarketplaceChannel::Stable);
        port.focus_plugin_settings(PluginSettingsFocus::Marketplace(request.clone()));

        assert_eq!(
            port.take_settings_focus(),
            Some(PluginSettingsFocus::Marketplace(request))
        );
        assert_eq!(port.take_settings_focus(), None);
    }
}
