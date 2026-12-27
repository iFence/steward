//! Local Steward plugin distribution, inspection, and lifecycle management.
//!
//! Package trust is always delegated to NSH. This crate adds the product-level
//! layer around it: the two-file distribution contract, local marketplace
//! index, version history, rollback, publisher identity, and policy reporting.

mod admission;
mod archive;
mod catalog_signature;
mod developer;
mod doctor;
mod marketplace;
mod operations;
mod package;
mod remote_marketplace;
mod revocation;
mod scaffold;
mod store;

use std::path::{Component, Path, PathBuf};

use anyhow::{Context as _, Result};
use nsh_package::TrustStore;
use serde::{Deserialize, Serialize};
use steward_plugin_contract::CapabilityDescriptor;
use steward_plugin_registry::PluginManifest;

pub use admission::{
    AdmissionCapabilityDelta, AdmissionCapabilityGroup, AdmissionCheck, AdmissionReview,
    PUBLIC_ADMISSION_POLICY_VERSION,
};
pub use developer::{
    default_developer_data_dir, package_development_project, request_development_reload,
    take_development_reload_requests, DevelopmentReloadRequest,
};
pub use doctor::{DoctorCheck, DoctorReport, DoctorStage};
pub use marketplace::{
    MarketplaceChannel, MarketplaceEntry, MarketplaceIndex, MarketplacePublisher,
    MarketplaceRequest, MarketplaceSource, MarketplaceSyncReport,
};
pub use operations::{
    IssuedPublisherCertificate, OperatorAuditRecord, PluginDisputeDecision, PluginDisputeStatus,
    PluginOwnershipDisputeRecord, PluginOwnershipRecord, PluginOwnershipStatus,
    PublishedPublisherSubmission, PublisherApplicationRecord, PublisherApplicationRequest,
    PublisherApplicationStatus, PublisherCertificateAlert, PublisherCertificateRecord,
    PublisherCertificateStatus, PublisherDomainChallenge, PublisherKeyRecord, PublisherKeyStatus,
    PublisherRecord, PublisherRegistrationRequest, PublisherStatus, PublisherSubmissionRecord,
    PublisherSubmissionStatus, QuarantineRecord, QuarantineRequest, QuarantineRevocation,
    QuarantineStatus, QuarantineTarget, OPERATIONS_SCHEMA_VERSION,
};
pub use package::{PackageInspection, PackagePolicyReport};
pub use remote_marketplace::RemoteMarketplaceSyncReport;
pub use revocation::{
    create_revocation_list, read_revocation_list, AppliedRevocations, CreatedRevocationList,
};
pub use scaffold::{scaffold_plugin, ScaffoldOptions, ScaffoldReport};

pub const STORE_SCHEMA_VERSION: u16 = 1;
pub const MARKETPLACE_SCHEMA_VERSION: u16 = 1;
pub const MAX_ARCHIVE_ENTRY_COUNT: usize = 64;
pub const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_UNPACKED_BYTES: u64 = 96 * 1024 * 1024;
pub const MAX_HISTORY_VERSIONS: usize = 5;
/// Directory under the Steward data directory that holds each plugin's
/// private host storage, keyed by plugin ID.
pub const PLUGIN_DATA_DIR: &str = "nsh-data";
pub const RETIRED_OFFICIAL_PLUGIN_IDS: &[&str] =
    &["com.example.ui-showcase", "it.aspirin.ui-showcase"];

pub(crate) fn is_retired_plugin_id(plugin_id: &str) -> bool {
    RETIRED_OFFICIAL_PLUGIN_IDS.contains(&plugin_id)
}

pub const DEFAULT_REMOTE_MARKETPLACE_URL: &str =
    "https://steward.hiaspirin.cc/data/plugins/catalog.json";
pub const FALLBACK_REMOTE_MARKETPLACE_URL: &str =
    "https://ifence.github.io/awesome-steward-plugins/catalog.json";
const PRODUCTION_CATALOG_TRUST_ROOTS: &str =
    include_str!("../../../assets/plugins/catalog-trust-roots.json");

#[derive(Debug, Clone)]
pub struct PluginStoreConfig {
    pub data_dir: PathBuf,
    pub plugins_root: PathBuf,
    pub trust_roots: Vec<String>,
    pub developer_mode: bool,
    pub remote_marketplace_urls: Vec<String>,
    pub catalog_trust_roots: Vec<String>,
}

impl PluginStoreConfig {
    pub fn new(
        data_dir: impl Into<PathBuf>,
        plugins_root: impl Into<PathBuf>,
        trust_roots: Vec<String>,
    ) -> Self {
        Self {
            data_dir: data_dir.into(),
            plugins_root: plugins_root.into(),
            trust_roots,
            developer_mode: false,
            remote_marketplace_urls: remote_marketplace_urls_from_env(),
            catalog_trust_roots: serde_json::from_str(PRODUCTION_CATALOG_TRUST_ROOTS)
                .expect("assets/plugins/catalog-trust-roots.json must be a JSON string array"),
        }
    }

    pub fn with_developer_mode(mut self, enabled: bool) -> Self {
        self.developer_mode = enabled;
        self
    }

    pub fn with_remote_marketplace_url(mut self, url: Option<String>) -> Self {
        self.remote_marketplace_urls = url.into_iter().collect();
        self
    }

    pub fn with_remote_marketplace_urls(mut self, urls: Vec<String>) -> Self {
        self.remote_marketplace_urls = normalize_remote_marketplace_urls(urls);
        self
    }

    pub fn with_catalog_trust_roots(mut self, roots: Vec<String>) -> Self {
        self.catalog_trust_roots = roots;
        self
    }
}

fn remote_marketplace_urls_from_env() -> Vec<String> {
    if let Ok(value) = std::env::var("STEWARD_REMOTE_MARKETPLACE_URLS") {
        let urls = normalize_remote_marketplace_urls(value.split(',').map(str::to_owned));
        if !urls.is_empty() {
            return urls;
        }
    }
    if let Ok(value) = std::env::var("STEWARD_REMOTE_MARKETPLACE_URL") {
        let value = value.trim();
        if !value.is_empty() {
            return vec![value.to_owned()];
        }
    }
    vec![
        DEFAULT_REMOTE_MARKETPLACE_URL.to_owned(),
        FALLBACK_REMOTE_MARKETPLACE_URL.to_owned(),
    ]
}

fn normalize_remote_marketplace_urls(urls: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut normalized = Vec::new();
    for url in urls {
        let url = url.trim();
        if !url.is_empty() && !normalized.iter().any(|existing| existing == url) {
            normalized.push(url.to_owned());
        }
    }
    normalized
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryVersion {
    pub version: String,
    pub build: u64,
    pub package_sha256: String,
    pub publisher_key_id: String,
    pub installed_at: i64,
    pub directory: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginOperation {
    pub action: PluginOperationKind,
    pub plugin_id: String,
    pub name: String,
    pub version: String,
    pub publisher_key_id: String,
    pub package_sha256: String,
    pub previous_version: Option<String>,
    pub added_capabilities: Vec<CapabilityDescriptor>,
    pub consent_required: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PluginOperationKind {
    Install,
    Update,
    Remove,
    Rollback,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPlugin {
    pub manifest: PluginManifest,
    pub directory: PathBuf,
    pub package_path: PathBuf,
    pub inspection: Option<PackageInspection>,
    pub error: Option<String>,
    pub history: Vec<HistoryVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginCatalog {
    pub installed: Vec<InstalledPlugin>,
    pub marketplace: MarketplaceIndex,
    pub marketplace_errors: Vec<String>,
    pub revocations: Option<AppliedRevocations>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoreState {
    schema_version: u16,
    plugins: std::collections::BTreeMap<String, InstalledRecord>,
}

impl Default for StoreState {
    fn default() -> Self {
        Self {
            schema_version: STORE_SCHEMA_VERSION,
            plugins: Default::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstalledRecord {
    current: Option<HistoryVersion>,
    history: Vec<HistoryVersion>,
}

pub struct PluginStore {
    config: PluginStoreConfig,
    marketplace_dir: PathBuf,
}

impl PluginStore {
    pub fn open(config: PluginStoreConfig) -> Result<Self> {
        std::fs::create_dir_all(&config.data_dir).context("create plugin data directory")?;
        std::fs::create_dir_all(&config.plugins_root).context("create plugins directory")?;
        let store = Self {
            marketplace_dir: config.data_dir.join("marketplace"),
            config,
        };
        std::fs::create_dir_all(store.marketplace_dir.join("packages"))
            .context("create local marketplace directory")?;
        Ok(store)
    }

    pub fn data_dir(&self) -> &Path {
        &self.config.data_dir
    }

    pub fn plugins_root(&self) -> &Path {
        &self.config.plugins_root
    }

    pub fn marketplace_dir(&self) -> &Path {
        &self.marketplace_dir
    }

    pub fn developer_mode(&self) -> bool {
        self.config.developer_mode
    }

    pub fn remote_marketplace_url(&self) -> Option<&str> {
        self.config
            .remote_marketplace_urls
            .first()
            .map(String::as_str)
    }

    pub fn remote_marketplace_urls(&self) -> &[String] {
        &self.config.remote_marketplace_urls
    }

    pub fn catalog_trust_roots(&self) -> &[String] {
        &self.config.catalog_trust_roots
    }

    pub fn inspect(&self, path: &Path) -> Result<PackageInspection> {
        let prepared = archive::prepare_source(path)?;
        self.inspect_prepared(&prepared)
    }

    pub fn review(&self, path: &Path) -> Result<AdmissionReview> {
        Ok(admission::review(&self.inspect(path)?))
    }

    pub fn review_with_previous(&self, path: &Path, previous: &Path) -> Result<AdmissionReview> {
        let current = self.inspect(path)?;
        let previous = self.inspect(previous)?;
        if current.app_id != previous.app_id {
            anyhow::bail!(
                "previous release plugin '{}' does not match current plugin '{}'",
                previous.app_id,
                current.app_id
            );
        }
        let current_version =
            semver::Version::parse(&current.version).context("parse current plugin version")?;
        let previous_version =
            semver::Version::parse(&previous.version).context("parse previous plugin version")?;
        if previous_version >= current_version {
            anyhow::bail!(
                "previous plugin version {} must be older than current version {}",
                previous.version,
                current.version
            );
        }
        Ok(admission::review_with_previous(&current, Some(&previous)))
    }

    pub fn install(&self, path: &Path) -> Result<PluginOperation> {
        store::install(
            self,
            archive::prepare_source(path)?,
            store::ActivationMode::Install,
        )
    }

    pub fn update(&self, path: &Path) -> Result<PluginOperation> {
        store::install(
            self,
            archive::prepare_source(path)?,
            store::ActivationMode::Update,
        )
    }

    /// Replace an installed development build even when its version and build
    /// number are unchanged. Signature, trust-root, publisher, and capability
    /// policy checks are identical to a normal install.
    pub fn replace_development(&self, path: &Path) -> Result<PluginOperation> {
        if !self.config.developer_mode {
            anyhow::bail!("development replacement requires developer mode; use install or update");
        }
        store::install(
            self,
            archive::prepare_source(path)?,
            store::ActivationMode::DeveloperReplace,
        )
    }

    pub fn remove(&self, plugin_id: &str) -> Result<PluginOperation> {
        store::remove(self, plugin_id)
    }

    /// Permanently removes retired first-party plugins and every host-owned
    /// artifact left by an older installation. Normal uninstall intentionally
    /// keeps package history for rollback, so retired plugins use this
    /// separate destructive migration.
    pub fn purge_retired_plugins(&self) -> Result<Vec<String>> {
        let mut purged = Vec::new();
        for plugin_id in RETIRED_OFFICIAL_PLUGIN_IDS {
            if store::purge(self, plugin_id)? {
                purged.push((*plugin_id).to_owned());
            }
        }
        // Rebuild even when only a stale route-cache row remains from an
        // interrupted older cleanup.
        self.refresh_route_cache()?;
        Ok(purged)
    }

    pub fn rollback(&self, plugin_id: &str, version: Option<&str>) -> Result<PluginOperation> {
        store::rollback(self, plugin_id, version)
    }

    pub fn list_installed(&self) -> Vec<InstalledPlugin> {
        store::list_installed(self)
    }

    pub fn history(&self, plugin_id: &str) -> Result<Vec<HistoryVersion>> {
        store::history(self, plugin_id)
    }

    pub fn refresh_route_cache(&self) -> Result<()> {
        store::refresh_route_cache(self)
    }

    pub fn marketplace(&self) -> Result<MarketplaceIndex> {
        if remote_marketplace::validate_cached_catalog(self)?
            == remote_marketplace::CachedCatalogStatus::MissingSignature
        {
            // Never expose remote entries when their signature is missing.
            // Installed plugins remain available, and the next marketplace
            // sync downloads a new catalog and signature pair.
            return Ok(MarketplaceIndex::default());
        }
        marketplace::read_index(&self.marketplace_dir)
    }

    pub fn sync_marketplace(&self) -> Result<MarketplaceSyncReport> {
        marketplace::sync(self, false)
    }

    pub fn sync_public_marketplace(&self) -> Result<MarketplaceSyncReport> {
        marketplace::sync(self, true)
    }

    pub fn sync_remote_marketplace(&self) -> Result<RemoteMarketplaceSyncReport> {
        remote_marketplace::sync(self)
    }

    pub fn install_from_marketplace(&self, plugin_id: &str) -> Result<PluginOperation> {
        self.install_from_marketplace_request(&MarketplaceRequest::new(plugin_id))
    }

    pub fn install_from_marketplace_request(
        &self,
        request: &MarketplaceRequest,
    ) -> Result<PluginOperation> {
        let (artifact, entry) = marketplace::resolve(self, request)?;
        let operation = self.install(&artifact)?;
        if operation.plugin_id != entry.id
            || operation.version != entry.version
            || operation.publisher_key_id != entry.publisher_key_id
            || operation.package_sha256 != entry.package_sha256
        {
            anyhow::bail!("marketplace artifact identity changed during installation");
        }
        Ok(operation)
    }

    pub fn update_from_marketplace(&self, plugin_id: &str) -> Result<PluginOperation> {
        self.update_from_marketplace_request(&MarketplaceRequest::new(plugin_id))
    }

    pub fn update_from_marketplace_request(
        &self,
        request: &MarketplaceRequest,
    ) -> Result<PluginOperation> {
        let (artifact, entry) = marketplace::resolve(self, request)?;
        let operation = self.update(&artifact)?;
        if operation.plugin_id != entry.id
            || operation.version != entry.version
            || operation.publisher_key_id != entry.publisher_key_id
            || operation.package_sha256 != entry.package_sha256
        {
            anyhow::bail!("marketplace artifact identity changed during update");
        }
        Ok(operation)
    }

    pub fn catalog(&self) -> PluginCatalog {
        let marketplace_path = marketplace::index_path(&self.marketplace_dir);
        let (marketplace, marketplace_errors) = match self.marketplace() {
            Ok(index) => (index, Vec::new()),
            Err(_error) if !marketplace_path.exists() => (MarketplaceIndex::default(), Vec::new()),
            Err(error) => (
                MarketplaceIndex::default(),
                vec![format!("{}: {error:#}", marketplace_path.display())],
            ),
        };
        PluginCatalog {
            installed: self.list_installed(),
            marketplace,
            marketplace_errors,
            revocations: self.applied_revocations().ok().flatten(),
        }
    }

    pub fn register_publisher(
        &self,
        request: PublisherRegistrationRequest,
        signed_package: &Path,
        actor: &str,
    ) -> Result<PublisherRecord> {
        operations::register_publisher(self, request, signed_package, actor)
    }

    pub fn create_publisher_application(
        &self,
        request: PublisherApplicationRequest,
    ) -> Result<PublisherApplicationRecord> {
        operations::create_publisher_application(self, request)
    }

    pub fn verify_publisher_domain(
        &self,
        application_id: &str,
        domain: &str,
        dns_txt: &str,
        actor: &str,
    ) -> Result<PublisherApplicationRecord> {
        operations::verify_publisher_domain(self, application_id, domain, dns_txt, actor)
    }

    pub fn reject_publisher_application(
        &self,
        application_id: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PublisherApplicationRecord> {
        operations::reject_publisher_application(self, application_id, actor, reason)
    }

    pub fn issue_publisher_certificate(
        &self,
        application_id: &str,
        root_key_path: &Path,
        days: u64,
        output: &Path,
        actor: &str,
    ) -> Result<IssuedPublisherCertificate> {
        operations::issue_publisher_certificate(
            self,
            application_id,
            root_key_path,
            days,
            output,
            actor,
        )
    }

    pub fn renew_publisher_certificate(
        &self,
        publisher_id: &str,
        root_key_path: &Path,
        days: u64,
        output: &Path,
        actor: &str,
        reason: &str,
    ) -> Result<IssuedPublisherCertificate> {
        operations::renew_publisher_certificate(
            self,
            publisher_id,
            root_key_path,
            days,
            output,
            actor,
            reason,
        )
    }

    pub fn revoke_publisher_certificate(
        &self,
        fingerprint: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PublisherCertificateRecord> {
        operations::revoke_publisher_certificate(self, fingerprint, actor, reason)
    }

    pub fn publisher_applications(&self) -> Result<Vec<PublisherApplicationRecord>> {
        operations::publisher_applications(self)
    }

    pub fn publisher_application(
        &self,
        application_id: &str,
    ) -> Result<PublisherApplicationRecord> {
        operations::publisher_application(self, application_id)
    }

    pub fn publisher_certificates(&self) -> Result<Vec<PublisherCertificateRecord>> {
        operations::publisher_certificates(self)
    }

    pub fn publisher_certificate_alerts(
        &self,
        warning_days: u64,
    ) -> Result<Vec<PublisherCertificateAlert>> {
        operations::publisher_certificate_alerts(self, warning_days)
    }

    pub fn submit_publisher_package(
        &self,
        source: &Path,
        actor: &str,
    ) -> Result<PublisherSubmissionRecord> {
        operations::submit_publisher_package(self, source, actor)
    }

    pub fn publisher_submissions(&self) -> Result<Vec<PublisherSubmissionRecord>> {
        operations::publisher_submissions(self)
    }

    pub fn publisher_submission(&self, submission_id: &str) -> Result<PublisherSubmissionRecord> {
        operations::publisher_submission(self, submission_id)
    }

    pub fn approve_publisher_submission(
        &self,
        submission_id: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PublisherSubmissionRecord> {
        operations::approve_publisher_submission(self, submission_id, actor, reason)
    }

    pub fn reject_publisher_submission(
        &self,
        submission_id: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PublisherSubmissionRecord> {
        operations::reject_publisher_submission(self, submission_id, actor, reason)
    }

    pub fn publish_publisher_submission(
        &self,
        submission_id: &str,
        actor: &str,
    ) -> Result<PublishedPublisherSubmission> {
        operations::publish_publisher_submission(self, submission_id, actor)
    }

    pub fn withdraw_publisher_submission(
        &self,
        submission_id: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PublisherSubmissionRecord> {
        operations::withdraw_publisher_submission(self, submission_id, actor, reason)
    }

    pub fn plugin_owner(&self, plugin_id: &str) -> Result<Option<PluginOwnershipRecord>> {
        operations::plugin_owner(self, plugin_id)
    }

    pub fn plugin_ownership_history(&self, plugin_id: &str) -> Result<Vec<PluginOwnershipRecord>> {
        operations::plugin_ownership_history(self, plugin_id)
    }

    pub fn claim_plugin_id(
        &self,
        publisher_id: &str,
        plugin_id: &str,
        actor: &str,
    ) -> Result<PluginOwnershipRecord> {
        operations::claim_plugin_id(self, publisher_id, plugin_id, actor)
    }

    pub fn transfer_plugin_id(
        &self,
        plugin_id: &str,
        from_publisher: &str,
        to_publisher: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PluginOwnershipRecord> {
        operations::transfer_plugin_id(self, plugin_id, from_publisher, to_publisher, actor, reason)
    }

    pub fn open_plugin_dispute(
        &self,
        plugin_id: &str,
        claimant_publisher_id: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PluginOwnershipDisputeRecord> {
        operations::open_plugin_dispute(self, plugin_id, claimant_publisher_id, actor, reason)
    }

    pub fn plugin_disputes(&self) -> Result<Vec<PluginOwnershipDisputeRecord>> {
        operations::plugin_disputes(self)
    }

    pub fn plugin_dispute(&self, dispute_id: &str) -> Result<PluginOwnershipDisputeRecord> {
        operations::plugin_dispute(self, dispute_id)
    }

    pub fn resolve_plugin_dispute(
        &self,
        dispute_id: &str,
        decision: PluginDisputeDecision,
        actor: &str,
        reason: &str,
    ) -> Result<PluginOwnershipDisputeRecord> {
        operations::resolve_plugin_dispute(self, dispute_id, decision, actor, reason)
    }

    pub fn reject_plugin_dispute(
        &self,
        dispute_id: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PluginOwnershipDisputeRecord> {
        operations::reject_plugin_dispute(self, dispute_id, actor, reason)
    }

    pub fn rotate_publisher_key(
        &self,
        publisher_id: &str,
        signed_package: &Path,
        actor: &str,
        reason: &str,
        recovery: bool,
    ) -> Result<PublisherRecord> {
        operations::rotate_publisher_key(
            self,
            publisher_id,
            signed_package,
            actor,
            reason,
            recovery,
        )
    }

    pub fn revoke_publisher_key(
        &self,
        publisher_id: &str,
        key_id: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PublisherRecord> {
        operations::revoke_publisher_key(self, publisher_id, key_id, actor, reason)
    }

    pub fn set_publisher_status(
        &self,
        publisher_id: &str,
        status: PublisherStatus,
        actor: &str,
        reason: &str,
    ) -> Result<PublisherRecord> {
        operations::set_publisher_status(self, publisher_id, status, actor, reason)
    }

    pub fn publishers(&self) -> Result<Vec<PublisherRecord>> {
        operations::publishers(self)
    }

    pub fn publisher(&self, publisher_id: &str) -> Result<PublisherRecord> {
        operations::publisher(self, publisher_id)
    }

    pub fn operator_audit(&self) -> Result<Vec<OperatorAuditRecord>> {
        operations::operator_audit(self)
    }

    pub fn create_quarantine(&self, request: QuarantineRequest) -> Result<QuarantineRecord> {
        operations::create_quarantine(self, request)
    }

    pub fn quarantines(&self) -> Result<Vec<QuarantineRecord>> {
        operations::quarantines(self)
    }

    pub fn release_quarantine(
        &self,
        quarantine_id: &str,
        operator: &str,
        reason: &str,
    ) -> Result<QuarantineRecord> {
        operations::release_quarantine(self, quarantine_id, operator, reason)
    }

    pub fn revoke_quarantine(
        &self,
        quarantine_id: &str,
        root_key_path: &Path,
        previous: Option<&Path>,
        sequence: u64,
        output: &Path,
        operator: &str,
    ) -> Result<(QuarantineRecord, CreatedRevocationList)> {
        operations::revoke_quarantine(
            self,
            quarantine_id,
            root_key_path,
            previous,
            sequence,
            output,
            operator,
        )
    }

    pub fn apply_revocations(&self, path: &Path) -> Result<AppliedRevocations> {
        revocation::apply(self, path)
    }

    pub fn applied_revocations(&self) -> Result<Option<AppliedRevocations>> {
        revocation::applied(self)
    }

    pub fn doctor(&self, id_or_source: &str) -> DoctorReport {
        doctor::diagnose(self, id_or_source)
    }

    pub(crate) fn trust_store(&self) -> Result<TrustStore> {
        let mut store = TrustStore::open(self.config.data_dir.join("nsh-trust"))
            .context("open NSH trust store")?;
        for root in &self.config.trust_roots {
            store.add_root(
                nsh_package::PublicKey::from_base64(root.trim())
                    .with_context(|| format!("parse NSH trust root '{}'", short_id(root)))?,
            );
        }
        Ok(store)
    }

    pub(crate) fn inspect_prepared(
        &self,
        prepared: &archive::PreparedPackage,
    ) -> Result<PackageInspection> {
        package::inspect_prepared(&self.config, prepared.clone())
    }

    pub(crate) fn require_trust_roots(&self) -> Result<()> {
        if self.config.trust_roots.is_empty() {
            anyhow::bail!("no NSH trust root is configured");
        }
        Ok(())
    }

    pub(crate) fn store_state_path(&self) -> PathBuf {
        self.config.data_dir.join("plugin-store.json")
    }

    pub(crate) fn history_root(&self) -> PathBuf {
        self.config.data_dir.join("plugin-history")
    }
}

pub(crate) fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) fn unique_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("tmp-{}", unique_suffix()));
    std::fs::write(&tmp, bytes).with_context(|| format!("write {}", tmp.display()))?;
    if path.exists() {
        std::fs::remove_file(path).with_context(|| format!("replace {}", path.display()))?;
    }
    std::fs::rename(&tmp, path).with_context(|| format!("rename {}", path.display()))?;
    Ok(())
}

pub(crate) fn safe_relative_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

pub(crate) fn remove_directory_under(root: &Path, target: &Path) -> Result<()> {
    let root = root
        .canonicalize()
        .with_context(|| format!("resolve {}", root.display()))?;
    let target = target
        .canonicalize()
        .with_context(|| format!("resolve {}", target.display()))?;
    if target == root || !target.starts_with(&root) {
        anyhow::bail!(
            "refusing to remove {} outside {}",
            target.display(),
            root.display()
        );
    }
    std::fs::remove_dir_all(&target).with_context(|| format!("remove {}", target.display()))
}

fn short_id(value: &str) -> String {
    value.chars().take(12).collect()
}
