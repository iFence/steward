//! Snapshot refresh helpers and official-plugin automatic updates.

use super::*;

pub(super) fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

pub(super) fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or_default()
}

pub(super) fn operation_notice(
    operation: steward_plugin_store::PluginOperation,
) -> PluginManagementNotice {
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

pub(super) fn remove_plugin(
    store: &PluginStore,
    plugin_id: &str,
) -> Result<PluginManagementNotice> {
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

pub(super) fn sync_marketplaces(store: &PluginStore) -> Result<MarketplaceRefreshStatus> {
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

pub(super) fn official_plugin_auto_update_enabled(storage: Option<&Storage>) -> bool {
    storage
        .and_then(|storage| storage.get_setting(OFFICIAL_PLUGIN_AUTO_UPDATE_SETTING))
        .as_deref()
        == Some("true")
}

pub(super) fn set_official_plugin_auto_update(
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
pub(super) struct OfficialUpdateReport {
    pub(super) updated: Vec<String>,
    pub(super) deferred: Vec<String>,
    pub(super) failures: Vec<String>,
}

impl OfficialUpdateReport {
    pub(super) fn notice(&self) -> Option<PluginManagementNotice> {
        (!self.updated.is_empty() || !self.deferred.is_empty()).then(|| {
            PluginManagementNotice::OfficialPluginsAutoUpdated {
                updated: self.updated.clone(),
                deferred: self.deferred.clone(),
            }
        })
    }
}

pub(super) fn auto_update_official_plugins(store: &PluginStore) -> OfficialUpdateReport {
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

pub(super) fn latest_automatic_update_candidate<'a>(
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

pub(super) fn marketplace_entry_is_compatible(entry: &MarketplaceEntry) -> bool {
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

pub(super) fn marketplace_entry_is_newer(
    entry: &MarketplaceEntry,
    installed_version: &str,
    installed_build: u64,
) -> bool {
    let ordering = compare_marketplace_versions(&entry.version, installed_version);
    ordering.is_gt() || (ordering.is_eq() && entry.build > installed_build)
}

pub(super) fn marketplace_publisher_matches(
    installed_publisher: Option<&str>,
    candidate_publisher: &str,
) -> bool {
    installed_publisher
        .is_some_and(|publisher| !publisher.is_empty() && publisher == candidate_publisher)
}

pub(super) fn compare_marketplace_versions(left: &str, right: &str) -> CmpOrdering {
    match (Version::parse(left), Version::parse(right)) {
        (Ok(left), Ok(right)) => left.cmp(&right),
        _ => left.cmp(right),
    }
}

pub(super) fn adds_declared_capability(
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
