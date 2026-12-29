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
    catalog.installed[0].manifest.preferences = serde_json::from_value(preferences_json).unwrap();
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
