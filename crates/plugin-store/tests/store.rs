use std::collections::BTreeSet;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

use nsh_package::{build as build_package, certify, Contents, SecretKey};
use sha2::{Digest as _, Sha256};
use steward_plugin_contract::HOST_API_VERSION;
use steward_plugin_store::{
    create_revocation_list, scaffold_plugin, MarketplaceChannel, MarketplaceRequest,
    PluginOperationKind, PluginStore, PluginStoreConfig, PublisherApplicationRequest,
    PublisherApplicationStatus, PublisherCertificateStatus, PublisherKeyStatus,
    PublisherRegistrationRequest, PublisherStatus, PublisherSubmissionStatus, QuarantineRequest,
    QuarantineStatus, QuarantineTarget, ScaffoldOptions, PLUGIN_DATA_DIR,
};
use steward_storage::{NewCapabilityGrant, Storage};

struct Signer {
    root: SecretKey,
    release: SecretKey,
    certificate: nsh_package::Certificate,
    root_base64: String,
    plugin_id: String,
    certificate_pattern: String,
}

impl Signer {
    fn new() -> Self {
        Self::with_identity("com.example.test", "com.example.*")
    }

    fn with_identity(plugin_id: &str, certificate_pattern: &str) -> Self {
        let root = SecretKey::generate().unwrap();
        let release = SecretKey::generate().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let certificate = certify(
            &root,
            &release.public(),
            &[certificate_pattern.into()],
            now.saturating_sub(60),
            now + 3_600,
        );
        Self {
            root_base64: root.public().to_base64(),
            root,
            release,
            certificate,
            plugin_id: plugin_id.into(),
            certificate_pattern: certificate_pattern.into(),
        }
    }

    fn package_with_release(
        &self,
        release: &SecretKey,
        certificate: &nsh_package::Certificate,
        version: &str,
        build: u64,
        capabilities: serde_json::Value,
    ) -> Vec<u8> {
        let contents = Contents::new(
            nsh_package::App {
                id: self.plugin_id.clone(),
                name: "Test Plugin".into(),
                version: version.into(),
                build,
            },
            "mount(() => null);",
        )
        .capabilities(capabilities);
        build_package(&contents, release, certificate).unwrap()
    }

    fn zip(&self, directory: &Path, version: &str, build: u64) -> PathBuf {
        self.zip_with_capabilities(
            directory,
            version,
            build,
            serde_json::json!({ "host": ["steward.storage.get"] }),
        )
    }

    fn zip_with_capabilities(
        &self,
        directory: &Path,
        version: &str,
        build: u64,
        capabilities: serde_json::Value,
    ) -> PathBuf {
        self.zip_with_host_version(directory, version, build, capabilities, Some("0.1.0"))
    }

    fn zip_with_host_version(
        &self,
        directory: &Path,
        version: &str,
        build: u64,
        capabilities: serde_json::Value,
        min_host_version: Option<&str>,
    ) -> PathBuf {
        self.zip_with_host_version_and_release(
            directory,
            version,
            build,
            capabilities,
            min_host_version,
            (&self.release, &self.certificate),
        )
    }

    fn zip_with_host_version_and_release(
        &self,
        directory: &Path,
        version: &str,
        build: u64,
        capabilities: serde_json::Value,
        min_host_version: Option<&str>,
        signing: (&SecretKey, &nsh_package::Certificate),
    ) -> PathBuf {
        let (release, certificate) = signing;
        std::fs::create_dir_all(directory).unwrap();
        let mut manifest = serde_json::json!({
            "schemaVersion": 2,
            "id": self.plugin_id,
            "name": "Test Plugin",
            "author": "Test Author",
            "version": version,
            "icon": "<svg viewBox=\"0 0 16 16\"><circle cx=\"8\" cy=\"8\" r=\"8\"/></svg>",
            "package": "plugin.nshpkg",
            "commands": [{
                "name": "test",
                "title": "Test Plugin",
                "trigger": { "type": "command" }
            }]
        });
        if let Some(min_host_version) = min_host_version {
            manifest["minHostVersion"] = serde_json::Value::String(min_host_version.into());
        }
        let path = directory.join(format!("test-{version}.zip"));
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.add_directory(format!("{}/", self.plugin_id), options)
            .unwrap();
        zip.start_file(format!("{}/plugin.json", self.plugin_id), options)
            .unwrap();
        zip.write_all(&serde_json::to_vec_pretty(&manifest).unwrap())
            .unwrap();
        zip.start_file(format!("{}/plugin.nshpkg", self.plugin_id), options)
            .unwrap();
        zip.write_all(&self.package_with_release(
            release,
            certificate,
            version,
            build,
            capabilities,
        ))
        .unwrap();
        zip.finish().unwrap();
        path
    }

    fn rotated_zip(
        &self,
        directory: &Path,
        version: &str,
        build: u64,
        capabilities: serde_json::Value,
    ) -> (PathBuf, SecretKey) {
        let release = SecretKey::generate().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let certificate = certify(
            &self.root,
            &release.public(),
            std::slice::from_ref(&self.certificate_pattern),
            now.saturating_sub(60),
            now + 3_600,
        );
        let path = self.zip_with_host_version_and_release(
            directory,
            version,
            build,
            capabilities,
            Some("0.1.0"),
            (&release, &certificate),
        );
        (path, release)
    }
}

fn store(root: &Path, signer: &Signer) -> PluginStore {
    store_with_roots(root, std::slice::from_ref(&signer.root_base64))
}

fn store_with_roots(root: &Path, roots: &[String]) -> PluginStore {
    PluginStore::open(
        PluginStoreConfig::new(
            root.join("data"),
            root.join("data").join("plugins"),
            roots.to_vec(),
        )
        .with_catalog_trust_roots(Vec::new()),
    )
    .unwrap()
}

fn temp_root(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "steward-plugin-store-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line == "\r\n" || line.is_empty() {
            break;
        }
        request.push_str(&line);
    }
    request
}

fn write_http_response(
    stream: &mut std::net::TcpStream,
    status: &str,
    content_type: &str,
    etag: Option<&str>,
    body: &[u8],
) {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    )
    .unwrap();
    if let Some(etag) = etag {
        write!(stream, "ETag: {etag}\r\n").unwrap();
    }
    write!(stream, "\r\n").unwrap();
    stream.write_all(body).unwrap();
    stream.flush().unwrap();
}

fn register_signer(
    store: &PluginStore,
    signer: &Signer,
    publisher_id: &str,
    domain: &str,
    package: &Path,
) -> steward_plugin_store::PublisherRecord {
    store
        .register_publisher(
            PublisherRegistrationRequest::new(
                publisher_id,
                publisher_id,
                format!("{publisher_id}@example.com"),
                vec![domain.into()],
            ),
            package,
            "pdx4-test-operator",
        )
        .unwrap_or_else(|error| {
            panic!(
                "registering {} key {} failed: {error:#}",
                publisher_id,
                signer.release.public().id()
            )
        })
}

#[test]
fn scaffold_writes_a_buildable_two_file_ready_plugin() {
    let root = temp_root("scaffold");
    let report = scaffold_plugin(ScaffoldOptions {
        id: "com.example.scaffold".into(),
        name: "Scaffold".into(),
        version: "0.1.0".into(),
        command: None,
        sdk_dependency: Some("https://plugins.example/steward-extension-api-0.5.0.tgz".into()),
        directory: root.join("com.example.scaffold"),
    })
    .unwrap();
    assert_eq!(report.plugin_id, "com.example.scaffold");
    for name in [
        "plugin.json",
        "nsh.json",
        "package.json",
        "tsconfig.json",
        "App.tsx",
        "App.test.tsx",
        "README.md",
        ".gitignore",
    ] {
        assert!(report.directory.join(name).is_file(), "missing {name}");
    }
    let manifest: steward_plugin_registry::PluginManifest =
        serde_json::from_slice(&std::fs::read(report.directory.join("plugin.json")).unwrap())
            .unwrap();
    assert_eq!(manifest.commands[0].name, "scaffold");
    assert_eq!(manifest.min_host_version.as_deref(), Some(HOST_API_VERSION));
    let package: serde_json::Value =
        serde_json::from_slice(&std::fs::read(report.directory.join("package.json")).unwrap())
            .unwrap();
    assert_eq!(
        package["dependencies"]["@steward/extension-api"],
        "https://plugins.example/steward-extension-api-0.5.0.tgz"
    );
    let nsh: serde_json::Value =
        serde_json::from_slice(&std::fs::read(report.directory.join("nsh.json")).unwrap()).unwrap();
    assert_eq!(nsh["capabilities"]["host"][0], "steward.feedback.toast");
    let test = std::fs::read_to_string(report.directory.join("App.test.tsx")).unwrap();
    assert!(test.contains("app.press"));
    assert!(test.contains("app.host.calls"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn scaffold_rejects_workspace_and_raw_source_sdk_dependencies() {
    for dependency in ["workspace:*", "../packages/extension-api/src/host.ts"] {
        let root = temp_root("scaffold-sdk");
        let target = root.join("com.example.scaffold");
        let error = scaffold_plugin(ScaffoldOptions {
            id: "com.example.scaffold".into(),
            name: "Scaffold".into(),
            version: "0.1.0".into(),
            command: None,
            sdk_dependency: Some(dependency.into()),
            directory: target.clone(),
        })
        .unwrap_err();
        assert!(format!("{error:#}").contains("must name a released package"));
        assert!(!target.exists());
        std::fs::remove_dir_all(root).ok();
    }
}

#[test]
fn inspection_reports_signature_publisher_and_policy_review() {
    let root = temp_root("inspect");
    let signer = Signer::new();
    let zip = signer.zip_with_capabilities(
        &root,
        "1.0.0",
        1,
        serde_json::json!({
            "host": ["steward.net.fetch", "steward.exec.run"],
            "network": {
                "http": [{
                    "host": "api.example.com",
                    "schemes": ["https"],
                    "methods": ["GET"],
                    "pathPrefixes": ["/v1"]
                }],
                "sockets": ["example.com:9000"]
            },
            "process": {
                "execute": ["git.exe"],
                "env": ["SECRET_TOKEN"]
            }
        }),
    );
    let inspection = store(&root, &signer).inspect(&zip).unwrap();
    assert!(inspection.signature_valid);
    assert!(inspection.trusted);
    assert_eq!(
        inspection.publisher_key_id.as_deref(),
        Some(signer.release.public().id().as_str())
    );
    assert_eq!(inspection.app_id, "com.example.test");
    assert!(inspection.policy.passed);
    assert!(inspection
        .policy
        .denied_capabilities
        .contains(&"network".into()));
    assert!(inspection
        .policy
        .denied_capabilities
        .contains(&"process".into()));
    assert!(inspection
        .declared_capabilities
        .iter()
        .any(|capability| capability.permission == "steward.net.fetch"));
    assert!(inspection
        .declared_capabilities
        .iter()
        .any(|capability| capability.permission == "steward.exec.run"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn third_party_packages_require_a_host_version_and_named_host_permissions() {
    let root = temp_root("contract-policy");
    let signer = Signer::new();
    let zip = signer.zip_with_capabilities(
        &root,
        "1.0.0",
        1,
        serde_json::json!({ "host": ["steward.*"] }),
    );
    let inspection = store(&root, &signer).inspect(&zip).unwrap();
    assert!(!inspection.installable());
    assert!(inspection
        .policy
        .errors
        .iter()
        .any(|error| error.contains("cannot declare wildcard host permissions")));

    let missing_version = signer.zip_with_host_version(
        &root,
        "1.0.0",
        1,
        serde_json::json!({ "host": ["steward.storage.get"] }),
        None,
    );
    let inspection = store(&root, &signer).inspect(&missing_version).unwrap();
    assert!(!inspection.installable());
    assert!(inspection
        .policy
        .errors
        .iter()
        .any(|error| error.contains("minHostVersion is required")));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn public_admission_accepts_scoped_declarations_with_stable_evidence() {
    let root = temp_root("public-admission-pass");
    let signer = Signer::new();
    let zip = signer.zip_with_capabilities(
        &root,
        "1.0.0",
        1,
        serde_json::json!({
            "host": ["steward.net.fetch", "steward.exec.run", "steward.exec.cancel"],
            "network": {
                "http": [{
                    "host": "api.example.com",
                    "schemes": ["https"],
                    "methods": ["GET"],
                    "pathPrefixes": ["/v1"]
                }]
            },
            "process": { "execute": ["git.exe"] }
        }),
    );
    let review = store(&root, &signer).review(&zip).unwrap();
    assert!(review.accepted, "{:?}", review.checks);
    assert_eq!(review.policy_version, 1);
    assert!(review.checks.iter().all(|check| check.passed));
    assert!(review
        .capability_groups
        .iter()
        .any(|group| group.permission == "steward.net.fetch"));
    assert!(review
        .capability_groups
        .iter()
        .any(|group| group.permission == "steward.exec.run"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn public_admission_rejects_policy_warnings_and_overbroad_requests() {
    let root = temp_root("public-admission-reject");
    let signer = Signer::new();
    let zip = signer.zip_with_capabilities(
        &root,
        "1.0.0",
        1,
        serde_json::json!({
            "host": ["steward.net.fetch", "steward.exec.run"],
            "network": {
                "http": [{
                    "host": "api.example.com",
                    "schemes": ["https"],
                    "methods": ["GET"]
                }],
                "sockets": ["example.com:9000"]
            },
            "process": {
                "execute": ["git.exe"],
                "env": ["SECRET_TOKEN"]
            }
        }),
    );
    let review = store(&root, &signer).review(&zip).unwrap();
    assert!(!review.accepted);
    assert!(review
        .checks
        .iter()
        .any(|check| check.code == "capability_scope" && !check.passed));
    assert!(review.denied_capabilities.contains(&"network".into()));
    assert!(review.denied_capabilities.contains(&"process".into()));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn install_update_and_rollback_restore_verified_history() {
    let root = temp_root("lifecycle");
    let signer = Signer::new();
    let store = store(&root, &signer);
    let v1 = signer.zip(&root, "1.0.0", 1);
    let v2 = signer.zip(&root, "1.1.0", 2);

    assert!(store.update(&v1).is_err());
    let installed = store.install(&v1).unwrap();
    assert_eq!(installed.action, PluginOperationKind::Install);
    let updated = store.install(&v2).unwrap();
    assert_eq!(updated.action, PluginOperationKind::Update);
    assert_eq!(updated.previous_version.as_deref(), Some("1.0.0"));
    assert!(updated.added_capabilities.is_empty());
    assert!(!updated.consent_required);

    let history = store.history("com.example.test").unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].version, "1.0.0");

    let rolled_back = store.rollback("com.example.test", None).unwrap();
    assert_eq!(rolled_back.action, PluginOperationKind::Rollback);
    assert_eq!(rolled_back.version, "1.0.0");
    let installed = store.list_installed();
    assert_eq!(installed[0].manifest.version, "1.0.0");
    assert_eq!(
        store.history("com.example.test").unwrap()[0].version,
        "1.1.0"
    );

    let removed = store.remove("com.example.test").unwrap();
    assert_eq!(removed.action, PluginOperationKind::Remove);
    assert!(store.list_installed().is_empty());
    assert_eq!(
        store.history("com.example.test").unwrap()[0].version,
        "1.0.0"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn remove_purges_plugin_state_so_a_reinstall_needs_fresh_consent() {
    let root = temp_root("remove-purge");
    let signer = Signer::new();
    let store = store(&root, &signer);
    let zip = signer.zip(&root, "1.0.0", 1);
    store.install(&zip).unwrap();

    let data_dir = root.join("data");
    let storage = Storage::open_at(&data_dir).unwrap();
    for plugin_id in ["com.example.test", "com.example.other"] {
        storage
            .set_plugin_preference(
                plugin_id,
                "workspace",
                &serde_json::json!("D:\\projects"),
                1,
            )
            .unwrap();
        storage
            .grant_capability(&NewCapabilityGrant {
                plugin_id: plugin_id.into(),
                publisher_fingerprint: "SHA256:publisher".into(),
                version_range: "^1.0.0".into(),
                capability: "steward.clipboard.write".into(),
                scope: "host=steward".into(),
                granted_at: 1,
            })
            .unwrap();
        let host_storage = data_dir
            .join(PLUGIN_DATA_DIR)
            .join(plugin_id)
            .join("steward-host-storage.json");
        std::fs::create_dir_all(host_storage.parent().unwrap()).unwrap();
        std::fs::write(&host_storage, b"{\"pinned\":\"[]\"}").unwrap();
    }

    store.remove("com.example.test").unwrap();

    assert!(storage
        .plugin_preferences("com.example.test")
        .unwrap()
        .is_empty());
    assert!(storage
        .capability_grant_history("com.example.test")
        .unwrap()
        .is_empty());
    assert!(!data_dir
        .join(PLUGIN_DATA_DIR)
        .join("com.example.test")
        .exists());
    assert_eq!(
        storage
            .plugin_preferences("com.example.other")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        storage
            .capability_grant_history("com.example.other")
            .unwrap()
            .len(),
        1
    );
    assert!(data_dir
        .join(PLUGIN_DATA_DIR)
        .join("com.example.other")
        .join("steward-host-storage.json")
        .is_file());

    // Reinstalling the same package works and has no retained grant.
    store.install(&zip).unwrap();
    assert_eq!(store.list_installed().len(), 1);
    assert!(storage
        .active_capability_grants("com.example.test")
        .unwrap()
        .is_empty());
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn retired_ui_showcase_is_purged_from_every_install_location() {
    let root = temp_root("retired-ui-showcase");
    let signer = Signer::with_identity("it.aspirin.ui-showcase", "it.aspirin.*");
    let store = store(&root, &signer);
    let first = signer.zip(&root, "1.0.0", 1);
    store.install(&first).unwrap();
    let second = signer.zip(&root, "2.0.0", 2);
    store.install(&second).unwrap();

    let data_dir = root.join("data");
    let storage = Storage::open_at(&data_dir).unwrap();
    storage
        .set_plugin_preference(
            "it.aspirin.ui-showcase",
            "title",
            &serde_json::json!("Legacy Showcase"),
            1,
        )
        .unwrap();
    let host_storage = data_dir
        .join(PLUGIN_DATA_DIR)
        .join("it.aspirin.ui-showcase")
        .join("steward-host-storage.json");
    std::fs::create_dir_all(host_storage.parent().unwrap()).unwrap();
    std::fs::write(&host_storage, b"{\"legacy\":true}").unwrap();

    let legacy = store.plugins_root().join("ui-showcase");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(
        legacy.join("plugin.json"),
        br#"{"id":"com.example.ui-showcase","name":"UI Showcase","version":"1.0.0"}"#,
    )
    .unwrap();

    let packages = store.marketplace_dir().join("packages");
    std::fs::create_dir_all(&packages).unwrap();
    let package = packages.join("ui-showcase.zip");
    std::fs::copy(&first, &package).unwrap();
    assert_eq!(store.sync_marketplace().unwrap().entries, 0);
    assert!(!package.exists());

    let mut purged = store.purge_retired_plugins().unwrap();
    purged.sort();
    assert_eq!(
        purged,
        vec![
            "com.example.ui-showcase".to_owned(),
            "it.aspirin.ui-showcase".to_owned()
        ]
    );
    assert!(store.list_installed().is_empty());
    assert!(store.history("it.aspirin.ui-showcase").unwrap().is_empty());
    assert!(!store.plugins_root().join("it.aspirin.ui-showcase").exists());
    assert!(!legacy.exists());
    assert!(!data_dir
        .join("plugin-history")
        .join("it.aspirin.ui-showcase")
        .exists());
    assert!(storage
        .plugin_preferences("it.aspirin.ui-showcase")
        .unwrap()
        .is_empty());
    assert!(!host_storage.parent().unwrap().exists());
    assert!(store.marketplace().unwrap().entries.is_empty());

    // A following normal marketplace scan keeps the retired entry absent.
    assert_eq!(store.sync_marketplace().unwrap().entries, 0);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn developer_replacement_accepts_the_same_build_without_weakening_verification() {
    let root = temp_root("developer-replace");
    let signer = Signer::new();
    let first = signer.zip(&root, "1.0.0", 1);
    let ordinary = store(&root, &signer);
    ordinary.install(&first).unwrap();
    assert!(ordinary.replace_development(&first).is_err());
    assert!(ordinary.install(&first).is_err());

    let developer = PluginStore::open(
        PluginStoreConfig::new(
            root.join("data"),
            root.join("data").join("plugins"),
            vec![signer.root_base64.clone()],
        )
        .with_catalog_trust_roots(Vec::new())
        .with_developer_mode(true),
    )
    .unwrap();
    let replaced = developer.replace_development(&first).unwrap();
    assert_eq!(replaced.version, "1.0.0");
    assert_eq!(replaced.previous_version.as_deref(), Some("1.0.0"));
    let doctor = developer.doctor("com.example.test");
    assert!(doctor.passed, "{doctor:#?}");
    let bad_layout = root.join("bad-layout");
    std::fs::create_dir_all(&bad_layout).unwrap();
    std::fs::copy(
        root.join("data/plugins/com.example.test/plugin.json"),
        bad_layout.join("plugin.json"),
    )
    .unwrap();
    std::fs::copy(
        root.join("data/plugins/com.example.test/plugin.nshpkg"),
        bad_layout.join("plugin.nshpkg"),
    )
    .unwrap();
    std::fs::write(bad_layout.join("README.txt"), "unexpected").unwrap();
    let bad = developer.doctor(&bad_layout.to_string_lossy());
    assert!(!bad.passed);
    assert_eq!(bad.stage, Some(steward_plugin_store::DoctorStage::Layout));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn updates_surface_new_sensitive_capabilities_for_renewed_consent() {
    let root = temp_root("capability-upgrade");
    let signer = Signer::new();
    let store = store(&root, &signer);
    let v1 = signer.zip_with_capabilities(
        &root,
        "1.0.0",
        1,
        serde_json::json!({ "host": ["steward.storage.get"] }),
    );
    let v2 = signer.zip_with_capabilities(
        &root,
        "1.1.0",
        2,
        serde_json::json!({
            "host": [
                "steward.storage.get",
                "steward.clipboard.write"
            ]
        }),
    );
    store.install(&v1).unwrap();
    let update = store.update(&v2).unwrap();
    assert!(update.consent_required);
    assert_eq!(
        update
            .added_capabilities
            .iter()
            .map(|capability| capability.permission.as_str())
            .collect::<Vec<_>>(),
        vec!["steward.clipboard.write"]
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn marketplace_indexes_and_installs_verified_local_archives() {
    let root = temp_root("marketplace");
    let signer = Signer::new();
    let store = store(&root, &signer);
    let zip = signer.zip(&root, "2.0.0", 2);
    let destination = store
        .marketplace_dir()
        .join("packages")
        .join(zip.file_name().unwrap());
    std::fs::copy(zip, destination).unwrap();

    let report = store.sync_marketplace().unwrap();
    assert_eq!(report.entries, 1);
    let index = store.marketplace().unwrap();
    assert_eq!(index.entries[0].id, "com.example.test");
    assert_eq!(index.entries[0].author.as_deref(), Some("Test Author"));
    assert_eq!(index.entries[0].command_count, 1);
    assert!(index.entries[0]
        .icon
        .as_deref()
        .is_some_and(|icon| icon.starts_with("<svg")));
    assert_eq!(index.entries[0].admission_policy_version, None);
    assert_eq!(index.publishers[0].key_id, signer.release.public().id());

    let installed = store.install_from_marketplace("com.example.test").unwrap();
    assert_eq!(installed.version, "2.0.0");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn marketplace_installs_and_updates_the_exact_requested_release() {
    let root = temp_root("marketplace-exact");
    let signer = Signer::new();
    let store = store(&root, &signer);
    let packages = store.marketplace_dir().join("packages");
    std::fs::create_dir_all(&packages).unwrap();

    for (version, build) in [("1.0.0", 1), ("2.0.0", 2)] {
        let zip = signer.zip(&root, version, build);
        std::fs::copy(zip, packages.join(format!("{version}.zip"))).unwrap();
    }

    let report = store.sync_marketplace().unwrap();
    assert_eq!(report.entries, 2);

    let older =
        MarketplaceRequest::exact("com.example.test", "1.0.0", 1, MarketplaceChannel::Stable);
    let installed = store.install_from_marketplace_request(&older).unwrap();
    assert_eq!(installed.version, "1.0.0");

    let newer =
        MarketplaceRequest::exact("com.example.test", "2.0.0", 2, MarketplaceChannel::Stable);
    let updated = store.update_from_marketplace_request(&newer).unwrap();
    assert_eq!(updated.version, "2.0.0");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn marketplace_updates_rolls_back_and_removes_a_legacy_named_directory() {
    let root = temp_root("marketplace-legacy-directory");
    let signer = Signer::new();
    let store = store(&root, &signer);
    let packages = store.marketplace_dir().join("packages");
    std::fs::create_dir_all(&packages).unwrap();

    let first = signer.zip(&root, "1.0.0", 1);
    std::fs::copy(first, packages.join("first.zip")).unwrap();
    store.sync_marketplace().unwrap();
    store
        .install_from_marketplace_request(&MarketplaceRequest::exact(
            "com.example.test",
            "1.0.0",
            1,
            MarketplaceChannel::Stable,
        ))
        .unwrap();

    let canonical = store.plugins_root().join("com.example.test");
    let legacy = store.plugins_root().join("legacy-calendar");
    std::fs::rename(&canonical, &legacy).unwrap();
    std::fs::create_dir(legacy.join("dist")).unwrap();

    let second = signer.zip(&root, "2.0.0", 2);
    std::fs::copy(second, packages.join("second.zip")).unwrap();
    store.sync_marketplace().unwrap();
    let updated = store
        .update_from_marketplace_request(&MarketplaceRequest::exact(
            "com.example.test",
            "2.0.0",
            2,
            MarketplaceChannel::Stable,
        ))
        .unwrap();
    assert_eq!(updated.version, "2.0.0");
    assert!(legacy.is_dir());
    assert!(!canonical.exists());

    assert_eq!(
        store.rollback("com.example.test", None).unwrap().version,
        "1.0.0"
    );
    store.remove("com.example.test").unwrap();
    assert!(!legacy.exists());
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn remote_marketplace_downloads_and_reverifies_a_signed_archive() {
    let root = temp_root("marketplace-remote");
    let signer = Signer::new();
    let local_signer = Signer::with_identity("com.example.local", "com.example.*");
    let zip = signer.zip(&root, "3.0.0", 3);
    let archive = std::fs::read(&zip).unwrap();
    let artifact_sha256 = format!("{:x}", Sha256::digest(&archive));
    let package_sha256 = PluginStore::open(
        PluginStoreConfig::new(
            root.join("inspection-data"),
            root.join("inspection-data").join("plugins"),
            vec![signer.root_base64.clone()],
        )
        .with_catalog_trust_roots(Vec::new()),
    )
    .unwrap()
    .inspect(&zip)
    .unwrap()
    .package_sha256;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let catalog = serde_json::to_vec(&serde_json::json!({
        "schemaVersion": 1,
        "generatedAt": "2026-11-28T00:00:00Z",
        "channel": "stable",
        "entries": [{
            "id": "com.example.test",
            "name": "Test Plugin",
            "author": "Test Author",
            "version": "3.0.0",
            "build": 3,
            "description": "A remotely distributed test plugin.",
            "categories": ["developer"],
            "minHostVersion": "1.1.0",
            "artifactUrl": format!("http://{address}/plugin.zip"),
            "artifactSha256": artifact_sha256,
            "artifactSize": archive.len(),
            "packageSha256": package_sha256,
            "publisherKeyId": signer.release.public().id(),
            "capabilities": [],
            "channel": "stable",
            "publishedAt": "2026-11-28T00:00:00Z",
            "revoked": false
        }]
    }))
    .unwrap();
    let server_catalog = catalog.clone();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        assert!(read_http_request(&mut stream).starts_with("GET /catalog.json "));
        write_http_response(
            &mut stream,
            "200 OK",
            "application/json",
            Some("\"catalog-v1\""),
            &server_catalog,
        );

        let (mut stream, _) = listener.accept().unwrap();
        assert!(read_http_request(&mut stream).starts_with("GET /plugin.zip "));
        write_http_response(&mut stream, "200 OK", "application/zip", None, &archive);

        let (mut stream, _) = listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        assert!(request.starts_with("GET /catalog.json "));
        assert!(request
            .to_ascii_lowercase()
            .contains("if-none-match: \"catalog-v1\""));
        write_http_response(
            &mut stream,
            "304 Not Modified",
            "application/json",
            None,
            &[],
        );
    });
    let data_dir = root.join("data");
    let store = PluginStore::open(
        PluginStoreConfig::new(
            data_dir.clone(),
            data_dir.join("plugins"),
            vec![signer.root_base64.clone(), local_signer.root_base64.clone()],
        )
        .with_catalog_trust_roots(Vec::new())
        .with_remote_marketplace_url(Some(format!("http://{address}/catalog.json"))),
    )
    .unwrap();

    let synced = store.sync_remote_marketplace().unwrap();
    assert_eq!(synced.entries, 1);
    let operation = store.install_from_marketplace("com.example.test").unwrap();
    assert_eq!(operation.version, "3.0.0");
    assert_eq!(operation.package_sha256.len(), 64);
    assert_eq!(store.list_installed().len(), 1);

    let local_zip = local_signer.zip(&root, "1.0.0", 1);
    std::fs::copy(
        local_zip,
        store
            .marketplace_dir()
            .join("packages")
            .join("local-plugin.zip"),
    )
    .unwrap();
    let local = store.sync_marketplace().unwrap();
    assert_eq!(local.entries, 2);
    assert!(store
        .marketplace()
        .unwrap()
        .entries
        .iter()
        .any(|entry| entry.id == "com.example.local"));

    let second_remote = store.sync_remote_marketplace().unwrap();
    assert!(second_remote.not_modified);
    assert!(store
        .marketplace()
        .unwrap()
        .entries
        .iter()
        .any(|entry| entry.id == "com.example.local"));
    server.join().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn public_marketplace_sync_rejects_packages_that_need_manual_policy_review() {
    let root = temp_root("marketplace-public-admission");
    let signer = Signer::new();
    let store = store(&root, &signer);
    let zip = signer.zip_with_capabilities(
        &root,
        "2.0.0",
        2,
        serde_json::json!({
            "host": ["steward.net.fetch"],
            "network": {
                "hosts": ["*"],
                "http": [{
                    "host": "api.example.com",
                    "schemes": ["https"],
                    "methods": ["GET"]
                }]
            }
        }),
    );
    let destination = store
        .marketplace_dir()
        .join("packages")
        .join(zip.file_name().unwrap());
    std::fs::copy(zip, destination).unwrap();
    let accepted = signer.zip_with_capabilities(
        &root,
        "2.1.0",
        3,
        serde_json::json!({ "host": ["steward.storage.get"] }),
    );
    let destination = store
        .marketplace_dir()
        .join("packages")
        .join(accepted.file_name().unwrap());
    store
        .register_publisher(
            PublisherRegistrationRequest::new(
                "pub.example",
                "Example Publisher",
                "plugins@example.com",
                vec!["example.com".into()],
            ),
            &accepted,
            "release-operator",
        )
        .unwrap();
    std::fs::copy(accepted, destination).unwrap();

    let public = store.sync_public_marketplace().unwrap();
    assert!(public.public_admission);
    assert_eq!(public.entries, 1);
    assert!(public
        .errors
        .iter()
        .any(|error| error.contains("public admission rejected")));
    let public_index = store.marketplace().unwrap();
    assert_eq!(public_index.entries[0].version, "2.1.0");
    assert_eq!(public_index.entries[0].admission_policy_version, Some(1));
    assert!(!public_index.entries[0].review_required);

    let local = store.sync_marketplace().unwrap();
    assert!(!local.public_admission);
    assert_eq!(local.entries, 2);
    assert!(store
        .marketplace()
        .unwrap()
        .entries
        .iter()
        .any(|entry| entry.version == "2.0.0" && entry.review_required));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn applied_revocation_rejects_the_release_key() {
    let root = temp_root("revocation");
    let signer = Signer::new();
    let store = store(&root, &signer);
    let zip = signer.zip(&root, "1.0.0", 1);
    let root_key = root.join("root.secret");
    std::fs::write(&root_key, signer.root.to_base64()).unwrap();
    let revocation = root.join("revocations.json");
    create_revocation_list(
        &root_key,
        None,
        1,
        &[signer.release.public().id()],
        &[],
        &revocation,
    )
    .unwrap();
    let applied = store.apply_revocations(&revocation).unwrap();
    assert_eq!(applied.sequence, 1);

    let inspection = store.inspect(&zip).unwrap();
    assert!(inspection.signature_valid);
    assert!(!inspection.trusted);
    assert!(inspection
        .trust_error
        .as_deref()
        .is_some_and(|error| error.contains("revoked")));
    let review = store.review(&zip).unwrap();
    assert!(!review.accepted);
    assert!(review
        .checks
        .iter()
        .any(|check| check.code == "publisher_identity" && !check.passed));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn archive_contract_rejects_extra_files() {
    let root = temp_root("archive-contract");
    let file = std::fs::File::create(root.join("bad.zip")).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    zip.add_directory("test/", options).unwrap();
    zip.start_file("test/plugin.json", options).unwrap();
    zip.write_all(b"{}").unwrap();
    zip.start_file("test/extra.txt", options).unwrap();
    zip.write_all(b"unexpected").unwrap();
    zip.finish().unwrap();
    let signer = Signer::new();
    let error = store(&root, &signer)
        .inspect(&root.join("bad.zip"))
        .unwrap_err();
    assert!(format!("{error:#}").contains("unsupported file"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn pdx4_publisher_rotation_and_recovery_are_isolated_and_audited() {
    let root = temp_root("pdx4-publishers");
    let alpha = Signer::new();
    let beta = Signer::with_identity("dev.beta.tools", "dev.beta.*");
    let store = store_with_roots(
        &root,
        &[alpha.root_base64.clone(), beta.root_base64.clone()],
    );
    let alpha_v1 = alpha.zip_with_capabilities(
        &root.join("alpha"),
        "1.0.0",
        1,
        serde_json::json!({ "host": ["steward.storage.get"] }),
    );
    let beta_v1 = beta.zip_with_capabilities(
        &root.join("beta"),
        "1.0.0",
        1,
        serde_json::json!({ "host": ["steward.storage.get"] }),
    );
    register_signer(
        &store,
        &alpha,
        "alpha.publisher",
        "alpha.example",
        &alpha_v1,
    );
    register_signer(&store, &beta, "beta.publisher", "beta.example", &beta_v1);

    let beta_key = beta.release.public().id();
    let (alpha_v2, alpha_key_2) = alpha.rotated_zip(
        &root.join("alpha-v2"),
        "1.1.0",
        2,
        serde_json::json!({ "host": ["steward.storage.get"] }),
    );
    let alpha_record = store
        .rotate_publisher_key(
            "alpha.publisher",
            &alpha_v2,
            "key-operator",
            "scheduled release-key rotation",
            false,
        )
        .unwrap();
    assert_eq!(alpha_record.status, PublisherStatus::Active);
    assert_eq!(alpha_record.keys[0].status, PublisherKeyStatus::Retired);
    assert_eq!(
        alpha_record.active_key_id(),
        Some(alpha_key_2.public().id().as_str())
    );
    let beta_record = store.publisher("beta.publisher").unwrap();
    assert_eq!(beta_record.active_key_id(), Some(beta_key.as_str()));
    assert_eq!(beta_record.keys.len(), 1);

    let (alpha_v3, alpha_key_3) = alpha.rotated_zip(
        &root.join("alpha-v3"),
        "1.2.0",
        3,
        serde_json::json!({ "host": ["steward.storage.get"] }),
    );
    let recovered = store
        .rotate_publisher_key(
            "alpha.publisher",
            &alpha_v3,
            "security-operator",
            "previous release key was compromised",
            true,
        )
        .unwrap();
    assert_eq!(
        recovered.active_key_id(),
        Some(alpha_key_3.public().id().as_str())
    );
    assert_eq!(
        recovered
            .keys
            .iter()
            .filter(|key| key.status == PublisherKeyStatus::Revoked)
            .count(),
        2
    );
    assert_eq!(
        store.publisher("beta.publisher").unwrap().active_key_id(),
        Some(beta_key.as_str())
    );

    let audit = store.operator_audit().unwrap();
    assert_eq!(audit.len(), 4);
    assert_eq!(audit[0].sequence, 1);
    assert_eq!(audit[3].action, "publisher_key_recovered");
    assert!(audit
        .windows(2)
        .all(|window| window[1].previous_hash == window[0].hash));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn pdx4_public_marketplace_requires_registration_and_reports_capability_delta() {
    let root = temp_root("pdx4-public-marketplace");
    let publisher = Signer::new();
    let unregistered = Signer::with_identity("dev.gamma.tools", "dev.gamma.*");
    let store = store_with_roots(
        &root,
        &[
            publisher.root_base64.clone(),
            unregistered.root_base64.clone(),
        ],
    );
    let v1 = publisher.zip_with_capabilities(
        &root.join("publisher-v1"),
        "1.0.0",
        1,
        serde_json::json!({ "host": ["steward.storage.get"] }),
    );
    register_signer(
        &store,
        &publisher,
        "registered.publisher",
        "publisher.example",
        &v1,
    );
    let v2 = publisher.zip_with_capabilities(
        &root.join("publisher-v2"),
        "1.1.0",
        2,
        serde_json::json!({
            "host": ["steward.storage.get", "steward.clipboard.write"]
        }),
    );
    let gamma = unregistered.zip_with_capabilities(
        &root.join("unregistered"),
        "1.0.0",
        1,
        serde_json::json!({ "host": ["steward.storage.get"] }),
    );
    for (index, package) in [&v1, &v2, &gamma].into_iter().enumerate() {
        let file_name = package.file_name().unwrap().to_string_lossy();
        let destination = store
            .marketplace_dir()
            .join("packages")
            .join(format!("pdx4-{index}-{file_name}"));
        std::fs::copy(package, destination).unwrap();
    }

    let report = store.sync_public_marketplace().unwrap();
    assert_eq!(report.entries, 2);
    assert!(report
        .errors
        .iter()
        .any(|error| error.contains("not registered and active")));
    let index = store.marketplace().unwrap();
    let v2_entry = index
        .entries
        .iter()
        .find(|entry| entry.version == "1.1.0")
        .unwrap();
    assert_eq!(
        v2_entry.publisher_id.as_deref(),
        Some("registered.publisher")
    );
    let admission = v2_entry.admission.as_ref().unwrap();
    assert_eq!(admission.previous_version.as_deref(), Some("1.0.0"));
    assert!(admission
        .capability_delta
        .added
        .iter()
        .any(|capability| capability.permission == "steward.clipboard.write"));

    let quarantine = store
        .create_quarantine(QuarantineRequest::new(
            QuarantineTarget::Package {
                package_sha256: v2_entry.package_sha256.clone(),
            },
            "capability regression discovered during release review",
            "release-operator",
            Some("INC-PDX4-001".into()),
        ))
        .unwrap();
    assert_eq!(quarantine.status, QuarantineStatus::Active);
    let quarantined_sync = store.sync_public_marketplace().unwrap();
    assert_eq!(quarantined_sync.entries, 1);
    assert!(quarantined_sync
        .errors
        .iter()
        .any(|error| error.contains("quarantined")));
    assert_eq!(store.marketplace().unwrap().entries[0].version, "1.0.0");

    store
        .release_quarantine(
            &quarantine.id,
            "release-operator",
            "false positive confirmed by package owner",
        )
        .unwrap();
    let restored = store.sync_public_marketplace().unwrap();
    assert_eq!(restored.entries, 2);
    assert!(store.operator_audit().unwrap().iter().any(|record| {
        record.action == "marketplace_quarantine_released" && record.subject == quarantine.id
    }));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn pdx4_three_independent_publishers_exercise_unrelated_capability_domains() {
    let root = temp_root("pdx4-independent-publishers");
    let filesystem = Signer::with_identity("com.alpha.notes", "com.alpha.*");
    let network = Signer::with_identity("io.beta.feeds", "io.beta.*");
    let process = Signer::with_identity("dev.gamma.tools", "dev.gamma.*");
    let store = store_with_roots(
        &root,
        &[
            filesystem.root_base64.clone(),
            network.root_base64.clone(),
            process.root_base64.clone(),
        ],
    );
    let filesystem_package = filesystem.zip_with_capabilities(
        &root.join("filesystem"),
        "1.0.0",
        1,
        serde_json::json!({
            "host": ["steward.fs.pick", "steward.fs.walk", "steward.preferences.all"],
            "fs": { "read": ["${dataDir}"] }
        }),
    );
    let network_package = network.zip_with_capabilities(
        &root.join("network"),
        "1.0.0",
        1,
        serde_json::json!({
            "host": ["steward.net.fetch"],
            "network": {
                "http": [{
                    "host": "feeds.beta.example",
                    "schemes": ["https"],
                    "methods": ["GET"],
                    "pathPrefixes": ["/v1"]
                }]
            }
        }),
    );
    let process_package = process.zip_with_capabilities(
        &root.join("process"),
        "1.0.0",
        1,
        serde_json::json!({
            "host": ["steward.exec.run", "steward.exec.cancel"],
            "process": { "execute": ["git.exe"] }
        }),
    );
    register_signer(
        &store,
        &filesystem,
        "alpha.files",
        "alpha.example",
        &filesystem_package,
    );
    register_signer(
        &store,
        &network,
        "beta.feeds",
        "beta.example",
        &network_package,
    );
    register_signer(
        &store,
        &process,
        "gamma.tools",
        "gamma.example",
        &process_package,
    );
    for (index, package) in [&filesystem_package, &network_package, &process_package]
        .into_iter()
        .enumerate()
    {
        let file_name = package.file_name().unwrap().to_string_lossy();
        std::fs::copy(
            package,
            store
                .marketplace_dir()
                .join("packages")
                .join(format!("publisher-{index}-{file_name}")),
        )
        .unwrap();
    }

    let report = store.sync_public_marketplace().unwrap();
    assert_eq!(report.entries, 3, "{:?}", report.errors);
    let publishers = store
        .marketplace()
        .unwrap()
        .entries
        .into_iter()
        .map(|entry| entry.publisher_id.unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(publishers.len(), 3);
    assert!(store
        .marketplace()
        .unwrap()
        .entries
        .iter()
        .any(|entry| entry.id == "com.alpha.notes"));
    assert!(store
        .marketplace()
        .unwrap()
        .entries
        .iter()
        .any(|entry| entry.id == "io.beta.feeds"));
    assert!(store
        .marketplace()
        .unwrap()
        .entries
        .iter()
        .any(|entry| entry.id == "dev.gamma.tools"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn pdx4_quarantine_can_publish_a_root_signed_revocation_response() {
    let root = temp_root("pdx4-revocation-response");
    let publisher = Signer::new();
    let store = store(&root, &publisher);
    let package = publisher.zip_with_capabilities(
        &root.join("package"),
        "1.0.0",
        1,
        serde_json::json!({ "host": ["steward.storage.get"] }),
    );
    register_signer(
        &store,
        &publisher,
        "incident.publisher",
        "incident.example",
        &package,
    );
    let destination = store
        .marketplace_dir()
        .join("packages")
        .join(package.file_name().unwrap());
    std::fs::copy(&package, destination).unwrap();
    store.sync_public_marketplace().unwrap();
    let package_sha256 = store.marketplace().unwrap().entries[0]
        .package_sha256
        .clone();
    let quarantine = store
        .create_quarantine(QuarantineRequest::new(
            QuarantineTarget::Package {
                package_sha256: package_sha256.clone(),
            },
            "malicious package reported by multiple users",
            "incident-commander",
            Some("INC-PDX4-002".into()),
        ))
        .unwrap();
    let root_key = root.join("offline-root.secret");
    std::fs::write(&root_key, publisher.root.to_base64()).unwrap();
    let revocation = root.join("revocations-pdx4.json");
    let (record, created) = store
        .revoke_quarantine(
            &quarantine.id,
            &root_key,
            None,
            1,
            &revocation,
            "security-operator",
        )
        .unwrap();
    assert_eq!(created.packages, vec![package_sha256.clone()]);
    assert_eq!(
        record
            .revocation
            .as_ref()
            .map(|revocation| revocation.sequence),
        Some(1)
    );

    store.apply_revocations(&revocation).unwrap();
    let inspection = store.inspect(&package).unwrap();
    assert!(!inspection.trusted);
    assert!(inspection
        .trust_error
        .as_deref()
        .is_some_and(|error| error.contains("revoked")));
    assert!(store.operator_audit().unwrap().iter().any(|record| {
        record.action == "quarantine_revocations_published" && record.subject == quarantine.id
    }));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn p0_3_external_publisher_can_verify_issue_renew_and_revoke_a_certificate() {
    let root = temp_root("p0-3-publisher-onboarding");
    let signer = Signer::new();
    let store = store(&root, &signer);
    let application = store
        .create_publisher_application(PublisherApplicationRequest::new(
            "acme.plugins",
            "Acme Plugins",
            "plugins@acme.example",
            vec!["acme.example".into()],
            signer.release.public().to_base64(),
            vec!["com.example.test".into()],
        ))
        .unwrap();
    assert_eq!(
        application.status,
        PublisherApplicationStatus::PendingVerification
    );
    let challenge = application.domains[0].dns_txt.clone();
    let error = store
        .verify_publisher_domain(
            &application.id,
            "acme.example",
            "steward-verification=wrong",
            "marketplace-reviewer",
        )
        .unwrap_err();
    assert!(format!("{error:#}").contains("does not match"));
    let application = store
        .verify_publisher_domain(
            &application.id,
            "acme.example",
            &challenge,
            "marketplace-reviewer",
        )
        .unwrap();
    assert_eq!(
        application.status,
        PublisherApplicationStatus::ReadyForReview
    );

    let root_key = root.join("offline-root.secret");
    std::fs::write(&root_key, signer.root.to_base64()).unwrap();
    let error = store
        .issue_publisher_certificate(&application.id, &root_key, 365, &root_key, "root-custodian")
        .unwrap_err();
    assert!(format!("{error:#}").contains("must not overwrite the offline root key"));
    let certificate_path = root.join("certificates").join("acme-release.json");
    let issued = store
        .issue_publisher_certificate(
            &application.id,
            &root_key,
            365,
            &certificate_path,
            "root-custodian",
        )
        .unwrap();
    assert_eq!(
        issued.certificate.status,
        PublisherCertificateStatus::Active
    );
    assert_eq!(issued.publisher.id, "acme.plugins");
    assert_eq!(
        issued.publisher.active_key_id(),
        Some(issued.certificate.key_id.as_str())
    );
    let certificate =
        nsh_package::Certificate::from_json(&std::fs::read_to_string(&certificate_path).unwrap())
            .unwrap();
    let package = signer.zip_with_host_version_and_release(
        &root,
        "1.0.0",
        1,
        serde_json::json!({ "host": ["steward.storage.get"] }),
        Some("0.1.0"),
        (&signer.release, &certificate),
    );
    assert!(store.inspect(&package).unwrap().installable());
    assert_eq!(
        store
            .plugin_owner("com.example.test")
            .unwrap()
            .unwrap()
            .publisher_id,
        "acme.plugins"
    );
    let submission = store
        .submit_publisher_package(&package, "publisher:acme")
        .unwrap();
    assert_eq!(submission.status, PublisherSubmissionStatus::AwaitingReview);
    assert!(submission.admission.accepted);
    let approved = store
        .approve_publisher_submission(
            &submission.id,
            "marketplace-reviewer",
            "reviewed release notes and scoped capability",
        )
        .unwrap();
    assert_eq!(approved.status, PublisherSubmissionStatus::Approved);
    let published = store
        .publish_publisher_submission(&approved.id, "marketplace-reviewer")
        .unwrap();
    assert_eq!(
        published.submission.status,
        PublisherSubmissionStatus::Published
    );
    assert_eq!(published.sync.entries, 1);
    assert!(store.marketplace().unwrap().entries.iter().any(|entry| {
        entry.id == "com.example.test"
            && entry.version == "1.0.0"
            && entry.package_sha256 == submission.package_sha256
    }));
    let withdrawn = store
        .withdraw_publisher_submission(
            &published.submission.id,
            "marketplace-reviewer",
            "release withdrawn for documentation correction",
        )
        .unwrap();
    assert_eq!(withdrawn.status, PublisherSubmissionStatus::Withdrawn);
    assert!(store.marketplace().unwrap().entries.is_empty());

    let rejected_package = signer.zip_with_host_version(
        &root,
        "1.1.0",
        2,
        serde_json::json!({ "host": ["steward.storage.get"] }),
        None,
    );
    let quarantined = store
        .submit_publisher_package(&rejected_package, "publisher:acme")
        .unwrap();
    assert_eq!(quarantined.status, PublisherSubmissionStatus::Quarantined);
    assert!(quarantined
        .automatic_blockers
        .iter()
        .any(|blocker| blocker.starts_with("public_contract:")));
    assert!(store
        .approve_publisher_submission(
            &quarantined.id,
            "marketplace-reviewer",
            "attempted policy override",
        )
        .is_err());
    store
        .reject_publisher_submission(
            &quarantined.id,
            "marketplace-reviewer",
            "missing minHostVersion",
        )
        .unwrap();
    assert_eq!(
        store
            .publisher_certificate_alerts(365)
            .unwrap()
            .first()
            .map(|alert| alert.certificate.fingerprint.as_str()),
        Some(issued.certificate.fingerprint.as_str())
    );

    let renewed_path = root.join("certificates").join("acme-release-renewed.json");
    let renewed = store
        .renew_publisher_certificate(
            "acme.plugins",
            &root_key,
            365,
            &renewed_path,
            "marketplace-reviewer",
            "annual renewal",
        )
        .unwrap();
    assert_ne!(
        issued.certificate.fingerprint,
        renewed.certificate.fingerprint
    );
    let certificates = store.publisher_certificates().unwrap();
    assert!(certificates.iter().any(|certificate| {
        certificate.fingerprint == issued.certificate.fingerprint
            && certificate.status == PublisherCertificateStatus::Superseded
    }));

    store
        .revoke_publisher_certificate(
            &renewed.certificate.fingerprint,
            "incident-commander",
            "release key compromised",
        )
        .unwrap();
    let publisher = store.publisher("acme.plugins").unwrap();
    assert_eq!(publisher.status, PublisherStatus::Suspended);
    assert!(publisher
        .keys
        .iter()
        .all(|key| key.status == PublisherKeyStatus::Revoked));
    let actions = store
        .operator_audit()
        .unwrap()
        .into_iter()
        .map(|record| record.action)
        .collect::<BTreeSet<_>>();
    for action in [
        "publisher_application_created",
        "publisher_domain_verified",
        "publisher_certificate_issued",
        "publisher_certificate_renewed",
        "publisher_certificate_revoked",
    ] {
        assert!(actions.contains(action), "missing audit action {action}");
    }
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn p0_3_plugin_id_transfer_and_release_key_recovery_are_audited() {
    let root = temp_root("p0-3-transfer-recovery");
    let alpha = Signer::new();
    let beta = Signer::with_identity("com.example.test", "com.example.test");
    let store = store_with_roots(
        &root,
        &[alpha.root_base64.clone(), beta.root_base64.clone()],
    );

    let alpha_application = store
        .create_publisher_application(PublisherApplicationRequest::new(
            "alpha.publisher",
            "Alpha Publisher",
            "alpha@example.com",
            vec!["alpha.example".into()],
            alpha.release.public().to_base64(),
            vec!["com.example.test".into()],
        ))
        .unwrap();
    store
        .verify_publisher_domain(
            &alpha_application.id,
            "alpha.example",
            &alpha_application.domains[0].dns_txt,
            "reviewer",
        )
        .unwrap();
    let alpha_root_key = root.join("alpha-root.secret");
    std::fs::write(&alpha_root_key, alpha.root.to_base64()).unwrap();
    store
        .issue_publisher_certificate(
            &alpha_application.id,
            &alpha_root_key,
            90,
            &root.join("alpha-certificate.json"),
            "root-custodian",
        )
        .unwrap();

    let beta_application = store
        .create_publisher_application(PublisherApplicationRequest::new(
            "beta.publisher",
            "Beta Publisher",
            "beta@example.com",
            vec!["beta.example".into()],
            beta.release.public().to_base64(),
            vec!["com.example.test".into()],
        ))
        .unwrap();
    store
        .verify_publisher_domain(
            &beta_application.id,
            "beta.example",
            &beta_application.domains[0].dns_txt,
            "reviewer",
        )
        .unwrap();
    let beta_root_key = root.join("beta-root.secret");
    std::fs::write(&beta_root_key, beta.root.to_base64()).unwrap();
    store
        .issue_publisher_certificate(
            &beta_application.id,
            &beta_root_key,
            90,
            &root.join("beta-certificate.json"),
            "root-custodian",
        )
        .unwrap();
    let beta_certificate = nsh_package::Certificate::from_json(
        &std::fs::read_to_string(root.join("beta-certificate.json")).unwrap(),
    )
    .unwrap();
    let beta_package = beta.zip_with_host_version_and_release(
        &root,
        "1.0.0",
        1,
        serde_json::json!({ "host": ["steward.storage.get"] }),
        Some("0.1.0"),
        (&beta.release, &beta_certificate),
    );
    let staged = store
        .marketplace_dir()
        .join("packages")
        .join(beta_package.file_name().unwrap());
    std::fs::copy(&beta_package, &staged).unwrap();
    let before_transfer = store.sync_public_marketplace().unwrap();
    assert_eq!(before_transfer.entries, 0);
    assert!(before_transfer
        .errors
        .iter()
        .any(|error| error.contains("not authorized")));
    assert_eq!(
        store
            .plugin_owner("com.example.test")
            .unwrap()
            .unwrap()
            .publisher_id,
        "alpha.publisher"
    );
    let dispute = store
        .open_plugin_dispute(
            "com.example.test",
            "beta.publisher",
            "ownership-reviewer",
            "signed transfer agreement",
        )
        .unwrap();
    let resolved = store
        .resolve_plugin_dispute(
            &dispute.id,
            steward_plugin_store::PluginDisputeDecision::TransferApproved,
            "ownership-reviewer",
            "claimant evidence accepted",
        )
        .unwrap();
    assert_eq!(
        resolved.status,
        steward_plugin_store::PluginDisputeStatus::Resolved
    );
    let after_transfer = store.sync_public_marketplace().unwrap();
    assert_eq!(after_transfer.entries, 1);
    assert_eq!(
        store.marketplace().unwrap().entries[0]
            .publisher_id
            .as_deref(),
        Some("beta.publisher")
    );
    let ownership = store.plugin_ownership_history("com.example.test").unwrap();
    assert_eq!(ownership.len(), 2);
    assert_eq!(ownership[0].publisher_id, "alpha.publisher");
    assert_eq!(
        ownership[0].status,
        steward_plugin_store::PluginOwnershipStatus::Transferred
    );
    assert_eq!(ownership[1].publisher_id, "beta.publisher");

    let recovery_key = SecretKey::generate().unwrap();
    let recovery_application = store
        .create_publisher_application(
            PublisherApplicationRequest::new(
                "beta.publisher",
                "Beta Publisher",
                "beta@example.com",
                vec!["beta.example".into()],
                recovery_key.public().to_base64(),
                vec!["com.example.test".into()],
            )
            .recovery(),
        )
        .unwrap();
    store
        .verify_publisher_domain(
            &recovery_application.id,
            "beta.example",
            &recovery_application.domains[0].dns_txt,
            "security-reviewer",
        )
        .unwrap();
    let recovered = store
        .issue_publisher_certificate(
            &recovery_application.id,
            &beta_root_key,
            90,
            &root.join("beta-recovery-certificate.json"),
            "root-custodian",
        )
        .unwrap();
    assert_eq!(
        recovered.publisher.active_key_id(),
        Some(recovery_key.public().id().as_str())
    );
    assert!(recovered.publisher.keys.iter().any(|key| {
        key.key_id == beta.release.public().id() && key.status == PublisherKeyStatus::Revoked
    }));
    let actions = store
        .operator_audit()
        .unwrap()
        .into_iter()
        .map(|record| record.action)
        .collect::<BTreeSet<_>>();
    assert!(actions.contains("plugin_id_transferred"));
    assert!(actions.contains("plugin_ownership_dispute_opened"));
    assert!(actions.contains("plugin_ownership_dispute_resolved"));
    assert!(actions.contains("publisher_certificate_recovered"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn p0_3_operations_schema_one_migrates_without_losing_publisher_state() {
    let root = temp_root("p0-3-schema-migration");
    let signer = Signer::new();
    let store = store(&root, &signer);
    std::fs::write(
        store.data_dir().join("plugin-operations.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "schemaVersion": 1,
            "publishers": {},
            "quarantines": [],
            "audit": []
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(store.publishers().unwrap().is_empty());
    store
        .create_publisher_application(PublisherApplicationRequest::new(
            "schema.publisher",
            "Schema Publisher",
            "schema@example.com",
            vec!["schema.example".into()],
            signer.release.public().to_base64(),
            vec!["schema.example.plugin".into()],
        ))
        .unwrap();
    let state: serde_json::Value = serde_json::from_slice(
        &std::fs::read(store.data_dir().join("plugin-operations.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(state["schemaVersion"], 3);
    assert_eq!(
        state["publisherApplications"]
            .as_object()
            .map(|applications| applications.len()),
        Some(1)
    );
    std::fs::remove_dir_all(root).ok();
}
