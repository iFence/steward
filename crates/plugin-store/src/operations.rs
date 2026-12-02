use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use nsh_package::{PublicKey, SecretKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::admission::AdmissionReview;
use crate::archive;
use crate::marketplace::MarketplaceSyncReport;
use crate::revocation::{create_revocation_list, CreatedRevocationList};
use crate::{atomic_write, safe_relative_path, unix_seconds, PackageInspection, PluginStore};

pub const OPERATIONS_SCHEMA_VERSION: u16 = 3;
const PUBLISHER_APPLICATION_MAX_AGE_SECONDS: i64 = 30 * 24 * 60 * 60;
const PUBLISHER_CERTIFICATE_MAX_DAYS: u64 = 397;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PublisherStatus {
    Active,
    Suspended,
    Revoked,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PublisherKeyStatus {
    Active,
    Retired,
    Revoked,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublisherRegistrationRequest {
    pub id: String,
    pub display_name: String,
    pub contact: String,
    pub domains: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublisherApplicationRequest {
    pub publisher_id: String,
    pub display_name: String,
    pub contact: String,
    pub domains: Vec<String>,
    pub public_key: String,
    pub app_patterns: Vec<String>,
    #[serde(default)]
    pub recovery: bool,
}

impl PublisherApplicationRequest {
    pub fn new(
        publisher_id: impl Into<String>,
        display_name: impl Into<String>,
        contact: impl Into<String>,
        domains: Vec<String>,
        public_key: impl Into<String>,
        app_patterns: Vec<String>,
    ) -> Self {
        Self {
            publisher_id: publisher_id.into(),
            display_name: display_name.into(),
            contact: contact.into(),
            domains,
            public_key: public_key.into(),
            app_patterns,
            recovery: false,
        }
    }

    pub fn recovery(mut self) -> Self {
        self.recovery = true;
        self
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PublisherApplicationStatus {
    PendingVerification,
    ReadyForReview,
    Issued,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublisherDomainChallenge {
    pub domain: String,
    pub dns_txt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublisherApplicationRecord {
    pub id: String,
    pub publisher_id: String,
    pub display_name: String,
    pub contact: String,
    pub public_key: String,
    pub key_id: String,
    pub app_patterns: Vec<String>,
    pub recovery: bool,
    pub status: PublisherApplicationStatus,
    pub domains: Vec<PublisherDomainChallenge>,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PublisherCertificateStatus {
    Active,
    Superseded,
    Revoked,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublisherCertificateRecord {
    pub fingerprint: String,
    pub application_id: String,
    pub publisher_id: String,
    pub key_id: String,
    pub app_patterns: Vec<String>,
    pub domains: Vec<String>,
    pub not_before: i64,
    pub not_after: i64,
    pub issued_at: i64,
    pub status: PublisherCertificateStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IssuedPublisherCertificate {
    pub application: PublisherApplicationRecord,
    pub publisher: PublisherRecord,
    pub certificate: PublisherCertificateRecord,
    pub output: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublisherCertificateAlert {
    pub certificate: PublisherCertificateRecord,
    pub days_remaining: i64,
    pub expired: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PublisherSubmissionStatus {
    AwaitingReview,
    Quarantined,
    Approved,
    Rejected,
    Published,
    Withdrawn,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublisherSubmissionRecord {
    pub id: String,
    pub publisher_id: String,
    pub publisher_key_id: String,
    pub plugin_id: String,
    pub name: String,
    pub version: String,
    pub build: u64,
    pub package_sha256: String,
    pub artifact_sha256: String,
    pub status: PublisherSubmissionStatus,
    pub admission: AdmissionReview,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub automatic_blockers: Vec<String>,
    pub submitted_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_operator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_artifact: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublishedPublisherSubmission {
    pub submission: PublisherSubmissionRecord,
    pub sync: MarketplaceSyncReport,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PluginOwnershipStatus {
    Active,
    Transferred,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginOwnershipRecord {
    pub plugin_id: String,
    pub publisher_id: String,
    pub status: PluginOwnershipStatus,
    pub changed_at: i64,
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PluginDisputeStatus {
    Open,
    Resolved,
    Rejected,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PluginDisputeDecision {
    OwnerRetained,
    TransferApproved,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginOwnershipDisputeRecord {
    pub id: String,
    pub plugin_id: String,
    pub claimant_publisher_id: String,
    pub current_publisher_id: String,
    pub status: PluginDisputeStatus,
    pub reason: String,
    pub operator: String,
    pub opened_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<PluginDisputeDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_operator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_reason: Option<String>,
}

impl PublisherRegistrationRequest {
    pub fn new(
        id: impl Into<String>,
        display_name: impl Into<String>,
        contact: impl Into<String>,
        domains: Vec<String>,
    ) -> Self {
        Self {
            id: id.into(),
            display_name: display_name.into(),
            contact: contact.into(),
            domains,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublisherKeyRecord {
    pub key_id: String,
    pub status: PublisherKeyStatus,
    pub registered_at: i64,
    pub changed_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublisherRecord {
    pub id: String,
    pub display_name: String,
    pub contact: String,
    pub domains: Vec<String>,
    pub status: PublisherStatus,
    pub keys: Vec<PublisherKeyRecord>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl PublisherRecord {
    pub fn active_key_id(&self) -> Option<&str> {
        self.keys
            .iter()
            .find(|key| key.status == PublisherKeyStatus::Active)
            .map(|key| key.key_id.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OperatorAuditRecord {
    pub sequence: u64,
    pub recorded_at: i64,
    pub actor: String,
    pub action: String,
    pub subject: String,
    pub detail: String,
    pub previous_hash: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QuarantineTarget {
    Package {
        package_sha256: String,
    },
    Plugin {
        plugin_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
    },
    ReleaseKey {
        key_id: String,
    },
    Publisher {
        publisher_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QuarantineRequest {
    pub target: QuarantineTarget,
    pub reason: String,
    pub operator: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incident_ref: Option<String>,
}

impl QuarantineRequest {
    pub fn new(
        target: QuarantineTarget,
        reason: impl Into<String>,
        operator: impl Into<String>,
        incident_ref: Option<String>,
    ) -> Self {
        Self {
            target,
            reason: reason.into(),
            operator: operator.into(),
            incident_ref,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuarantineStatus {
    Active,
    Released,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QuarantineRevocation {
    pub sequence: u64,
    pub path: PathBuf,
    pub keys: Vec<String>,
    pub packages: Vec<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QuarantineRecord {
    pub id: String,
    pub target: QuarantineTarget,
    pub reason: String,
    pub operator: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incident_ref: Option<String>,
    pub status: QuarantineStatus,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation: Option<QuarantineRevocation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OperationsState {
    schema_version: u16,
    publishers: BTreeMap<String, PublisherRecord>,
    #[serde(default)]
    publisher_applications: BTreeMap<String, PublisherApplicationRecord>,
    #[serde(default)]
    publisher_certificates: BTreeMap<String, PublisherCertificateRecord>,
    #[serde(default)]
    publisher_submissions: BTreeMap<String, PublisherSubmissionRecord>,
    #[serde(default)]
    plugin_ownership: Vec<PluginOwnershipRecord>,
    #[serde(default)]
    plugin_disputes: Vec<PluginOwnershipDisputeRecord>,
    quarantines: Vec<QuarantineRecord>,
    audit: Vec<OperatorAuditRecord>,
}

impl Default for OperationsState {
    fn default() -> Self {
        Self {
            schema_version: OPERATIONS_SCHEMA_VERSION,
            publishers: BTreeMap::new(),
            publisher_applications: BTreeMap::new(),
            publisher_certificates: BTreeMap::new(),
            publisher_submissions: BTreeMap::new(),
            plugin_ownership: Vec::new(),
            plugin_disputes: Vec::new(),
            quarantines: Vec::new(),
            audit: Vec::new(),
        }
    }
}

pub(crate) fn create_publisher_application(
    store: &PluginStore,
    request: PublisherApplicationRequest,
) -> Result<PublisherApplicationRecord> {
    validate_publisher_application_request(&request)?;
    let public_key =
        PublicKey::from_base64(request.public_key.trim()).context("parse publisher public key")?;
    let key_id = public_key.id();
    let mut state = load(store)?;
    let existing_publisher = state.publishers.get(&request.publisher_id);
    if request.recovery {
        let publisher = existing_publisher.with_context(|| {
            format!(
                "publisher '{}' must already be registered before key recovery",
                request.publisher_id
            )
        })?;
        if publisher.status == PublisherStatus::Revoked {
            anyhow::bail!(
                "publisher '{}' is permanently revoked and cannot recover a key",
                request.publisher_id
            );
        }
        if publisher.keys.iter().any(|key| key.key_id == key_id) {
            anyhow::bail!(
                "recovery key '{key_id}' is already registered to publisher '{}'",
                request.publisher_id
            );
        }
    } else {
        if existing_publisher.is_some() {
            anyhow::bail!(
                "publisher '{}' already exists; use certificate renewal or key recovery",
                request.publisher_id
            );
        }
    }
    if let Some(existing) = publisher_for_key(&state, &key_id) {
        if existing.id != request.publisher_id {
            anyhow::bail!(
                "release key '{key_id}' is already registered to publisher '{}'",
                existing.id
            );
        }
    }

    let now = unix_seconds();
    let id = format!("publisher-app-{now}-{}", crate::unique_suffix());
    let domains = normalize_domains(request.domains.clone())?;
    let domains = domains
        .into_iter()
        .map(|domain| {
            let dns_txt = domain_challenge(&id, &request.publisher_id, &key_id, &domain);
            PublisherDomainChallenge {
                domain,
                dns_txt,
                verified_at: None,
            }
        })
        .collect();
    let application = PublisherApplicationRecord {
        id: id.clone(),
        publisher_id: request.publisher_id.clone(),
        display_name: request.display_name.trim().to_owned(),
        contact: request.contact.trim().to_owned(),
        public_key: public_key.to_base64(),
        key_id,
        app_patterns: normalize_app_patterns(request.app_patterns)?,
        recovery: request.recovery,
        status: PublisherApplicationStatus::PendingVerification,
        domains,
        created_at: now,
        updated_at: now,
        issued_at: None,
        rejection_reason: None,
    };
    state
        .publisher_applications
        .insert(id.clone(), application.clone());
    append_audit(
        &mut state,
        &request.contact,
        "publisher_application_created",
        &id,
        &format!(
            "publisher {} requested {} certificate for key {}",
            request.publisher_id,
            if request.recovery { "recovery" } else { "new" },
            application.key_id
        ),
    );
    save(store, &state)?;
    Ok(application)
}

pub(crate) fn verify_publisher_domain(
    store: &PluginStore,
    application_id: &str,
    domain: &str,
    dns_txt: &str,
    actor: &str,
) -> Result<PublisherApplicationRecord> {
    validate_actor(actor)?;
    let domain = normalize_domain(domain)?;
    let mut state = load(store)?;
    let application = state
        .publisher_applications
        .get_mut(application_id)
        .with_context(|| format!("publisher application '{application_id}' does not exist"))?;
    if matches!(
        application.status,
        PublisherApplicationStatus::Issued | PublisherApplicationStatus::Rejected
    ) {
        anyhow::bail!(
            "publisher application '{application_id}' is already {}",
            application_status_name(application.status)
        );
    }
    ensure_application_age(application)?;
    let challenge = application
        .domains
        .iter_mut()
        .find(|challenge| challenge.domain == domain)
        .with_context(|| {
            format!("domain '{domain}' is not part of publisher application '{application_id}'")
        })?;
    if dns_txt.trim() != challenge.dns_txt {
        anyhow::bail!("DNS TXT proof for '{domain}' does not match the application challenge");
    }
    let now = unix_seconds();
    challenge.verified_at.get_or_insert(now);
    application.updated_at = now;
    if application
        .domains
        .iter()
        .all(|challenge| challenge.verified_at.is_some())
    {
        application.status = PublisherApplicationStatus::ReadyForReview;
    }
    let application = application.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_domain_verified",
        application_id,
        &format!("verified DNS TXT control of {domain}"),
    );
    save(store, &state)?;
    Ok(application)
}

pub(crate) fn reject_publisher_application(
    store: &PluginStore,
    application_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherApplicationRecord> {
    validate_actor(actor)?;
    validate_reason("application rejection reason", reason)?;
    let mut state = load(store)?;
    let application = state
        .publisher_applications
        .get_mut(application_id)
        .with_context(|| format!("publisher application '{application_id}' does not exist"))?;
    if application.status == PublisherApplicationStatus::Issued {
        anyhow::bail!("publisher application '{application_id}' has already issued a certificate");
    }
    let now = unix_seconds();
    application.status = PublisherApplicationStatus::Rejected;
    application.updated_at = now;
    application.rejection_reason = Some(reason.trim().to_owned());
    let application = application.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_application_rejected",
        application_id,
        reason,
    );
    save(store, &state)?;
    Ok(application)
}

pub(crate) fn issue_publisher_certificate(
    store: &PluginStore,
    application_id: &str,
    root_key_path: &Path,
    days: u64,
    output: &Path,
    actor: &str,
) -> Result<IssuedPublisherCertificate> {
    validate_actor(actor)?;
    validate_certificate_validity(days)?;
    let root = load_offline_root(store, root_key_path)?;
    ensure_certificate_output_is_not_root(root_key_path, output)?;
    let mut state = load(store)?;
    let application = state
        .publisher_applications
        .get(application_id)
        .cloned()
        .with_context(|| format!("publisher application '{application_id}' does not exist"))?;
    if application.status != PublisherApplicationStatus::ReadyForReview {
        anyhow::bail!(
            "publisher application '{application_id}' is {}, not ready for certificate issuance",
            application_status_name(application.status)
        );
    }
    ensure_application_age(&application)?;
    if application
        .domains
        .iter()
        .any(|challenge| challenge.verified_at.is_none())
    {
        anyhow::bail!("every publisher domain must be verified before certificate issuance");
    }
    let public_key =
        PublicKey::from_base64(&application.public_key).context("parse application public key")?;
    if public_key.id() != application.key_id {
        anyhow::bail!("publisher application key identity changed");
    }
    if let Some(existing) = publisher_for_key(&state, &application.key_id) {
        if existing.id != application.publisher_id {
            anyhow::bail!(
                "release key '{}' is already registered to publisher '{}'",
                application.key_id,
                existing.id
            );
        }
    }
    let existing_publisher = state.publishers.get(&application.publisher_id).cloned();
    if application.recovery {
        let publisher = existing_publisher.as_ref().with_context(|| {
            format!("publisher '{}' is not registered", application.publisher_id)
        })?;
        if publisher.status == PublisherStatus::Revoked {
            anyhow::bail!(
                "publisher '{}' is permanently revoked",
                application.publisher_id
            );
        }
    } else if let Some(publisher) = &existing_publisher {
        if publisher.active_key_id() != Some(application.key_id.as_str()) {
            anyhow::bail!(
                "application key '{}' is not the active key for publisher '{}'; use recovery",
                application.key_id,
                application.publisher_id
            );
        }
    }
    let now = unix_seconds();
    let not_before = now.saturating_sub(300);
    let not_after = now.saturating_add((days * 24 * 60 * 60) as i64);
    let certificate = nsh_package::certify(
        &root,
        &public_key,
        &application.app_patterns,
        u64::try_from(not_before).unwrap_or(0),
        u64::try_from(not_after).unwrap_or(u64::MAX),
    );
    let certificate_json = certificate.to_json();
    let fingerprint = sha256_text(&certificate_json);
    if state.publisher_certificates.contains_key(&fingerprint) {
        anyhow::bail!("certificate fingerprint '{fingerprint}' already exists");
    }
    atomic_write(output, certificate_json.as_bytes())
        .with_context(|| format!("write publisher certificate {}", output.display()))?;

    let reason = if application.recovery {
        Some("release-key recovery".to_owned())
    } else {
        None
    };
    let publisher = apply_issued_key(
        &mut state,
        &application,
        &fingerprint,
        not_after,
        now,
        reason,
    )?;
    state.publisher_certificates.insert(
        fingerprint.clone(),
        PublisherCertificateRecord {
            fingerprint: fingerprint.clone(),
            application_id: application.id.clone(),
            publisher_id: application.publisher_id.clone(),
            key_id: application.key_id.clone(),
            app_patterns: application.app_patterns.clone(),
            domains: application
                .domains
                .iter()
                .map(|item| item.domain.clone())
                .collect(),
            not_before,
            not_after,
            issued_at: now,
            status: PublisherCertificateStatus::Active,
            reason: None,
        },
    );
    let stored_application = state
        .publisher_applications
        .get_mut(application_id)
        .expect("application checked above");
    stored_application.status = PublisherApplicationStatus::Issued;
    stored_application.updated_at = now;
    stored_application.issued_at = Some(now);
    let stored_application = stored_application.clone();
    claim_exact_patterns(
        &mut state,
        &application.publisher_id,
        &application.app_patterns,
        actor,
        &format!("certificate {fingerprint} issued"),
        now,
    );
    append_audit(
        &mut state,
        actor,
        if application.recovery {
            "publisher_certificate_recovered"
        } else {
            "publisher_certificate_issued"
        },
        application_id,
        &format!(
            "issued certificate {fingerprint} for key {} until {not_after}",
            application.key_id
        ),
    );
    save(store, &state)?;
    Ok(IssuedPublisherCertificate {
        application: stored_application,
        publisher,
        certificate: state
            .publisher_certificates
            .get(&fingerprint)
            .expect("certificate inserted above")
            .clone(),
        output: output.to_path_buf(),
    })
}

pub(crate) fn renew_publisher_certificate(
    store: &PluginStore,
    publisher_id: &str,
    root_key_path: &Path,
    days: u64,
    output: &Path,
    actor: &str,
    reason: &str,
) -> Result<IssuedPublisherCertificate> {
    validate_actor(actor)?;
    validate_reason("certificate renewal reason", reason)?;
    validate_certificate_validity(days)?;
    let root = load_offline_root(store, root_key_path)?;
    ensure_certificate_output_is_not_root(root_key_path, output)?;
    let mut state = load(store)?;
    let publisher = state
        .publishers
        .get(publisher_id)
        .cloned()
        .with_context(|| format!("publisher '{publisher_id}' is not registered"))?;
    if publisher.status != PublisherStatus::Active {
        anyhow::bail!("publisher '{publisher_id}' must be active before certificate renewal");
    }
    let key_id = publisher
        .active_key_id()
        .context("publisher has no active release key")?
        .to_owned();
    let previous = state
        .publisher_certificates
        .values()
        .filter(|certificate| {
            certificate.publisher_id == publisher_id
                && certificate.key_id == key_id
                && certificate.status == PublisherCertificateStatus::Active
        })
        .max_by_key(|certificate| certificate.issued_at)
        .cloned()
        .context("publisher has no active certificate to renew")?;
    let public_key = PublicKey::from_base64(
        &state
            .publisher_applications
            .get(&previous.application_id)
            .context("certificate application record is missing")?
            .public_key,
    )
    .context("parse active publisher key")?;
    let now = unix_seconds();
    let not_before = now.saturating_sub(300);
    let mut not_after = now.saturating_add((days * 24 * 60 * 60) as i64);
    let (certificate_json, fingerprint) = loop {
        let certificate = nsh_package::certify(
            &root,
            &public_key,
            &previous.app_patterns,
            u64::try_from(not_before).unwrap_or(0),
            u64::try_from(not_after).unwrap_or(u64::MAX),
        );
        let certificate_json = certificate.to_json();
        let fingerprint = sha256_text(&certificate_json);
        if !state.publisher_certificates.contains_key(&fingerprint) {
            break (certificate_json, fingerprint);
        }
        not_after = not_after.saturating_add(1);
    };
    atomic_write(output, certificate_json.as_bytes())
        .with_context(|| format!("write publisher certificate {}", output.display()))?;
    if let Some(active) = state.publisher_certificates.get_mut(&previous.fingerprint) {
        active.status = PublisherCertificateStatus::Superseded;
        active.reason = Some(format!("renewed as {fingerprint}"));
    }
    let renewal = PublisherCertificateRecord {
        fingerprint: fingerprint.clone(),
        application_id: previous.application_id.clone(),
        publisher_id: publisher_id.to_owned(),
        key_id,
        app_patterns: previous.app_patterns,
        domains: previous.domains,
        not_before,
        not_after,
        issued_at: now,
        status: PublisherCertificateStatus::Active,
        reason: Some(reason.trim().to_owned()),
    };
    state
        .publisher_certificates
        .insert(fingerprint.clone(), renewal.clone());
    append_audit(
        &mut state,
        actor,
        "publisher_certificate_renewed",
        publisher_id,
        &format!(
            "renewed certificate {} as {} until {not_after}: {reason}",
            previous.fingerprint, fingerprint
        ),
    );
    save(store, &state)?;
    Ok(IssuedPublisherCertificate {
        application: state
            .publisher_applications
            .get(&previous.application_id)
            .expect("application checked above")
            .clone(),
        publisher: state
            .publishers
            .get(publisher_id)
            .expect("publisher checked above")
            .clone(),
        certificate: renewal,
        output: output.to_path_buf(),
    })
}

pub(crate) fn revoke_publisher_certificate(
    store: &PluginStore,
    fingerprint: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherCertificateRecord> {
    validate_actor(actor)?;
    validate_reason("certificate revocation reason", reason)?;
    let mut state = load(store)?;
    let certificate = state
        .publisher_certificates
        .get(fingerprint)
        .cloned()
        .with_context(|| format!("publisher certificate '{fingerprint}' does not exist"))?;
    if certificate.status == PublisherCertificateStatus::Revoked {
        anyhow::bail!("publisher certificate '{fingerprint}' is already revoked");
    }
    let now = unix_seconds();
    for record in state.publisher_certificates.values_mut() {
        if record.publisher_id == certificate.publisher_id && record.key_id == certificate.key_id {
            record.status = PublisherCertificateStatus::Revoked;
            record.reason = Some(reason.trim().to_owned());
        }
    }
    let publisher = state
        .publishers
        .get_mut(&certificate.publisher_id)
        .with_context(|| format!("publisher '{}' is not registered", certificate.publisher_id))?;
    let key = publisher
        .keys
        .iter_mut()
        .find(|key| key.key_id == certificate.key_id)
        .context("certificate release key is not registered")?;
    key.status = PublisherKeyStatus::Revoked;
    key.changed_at = now;
    key.reason = Some(reason.trim().to_owned());
    publisher.status = PublisherStatus::Suspended;
    publisher.updated_at = now;
    let record = state
        .publisher_certificates
        .get(fingerprint)
        .expect("certificate checked above")
        .clone();
    append_audit(
        &mut state,
        actor,
        "publisher_certificate_revoked",
        &certificate.publisher_id,
        &format!(
            "revoked certificate {fingerprint} and release key {}: {reason}",
            certificate.key_id
        ),
    );
    save(store, &state)?;
    Ok(record)
}

pub(crate) fn publisher_applications(
    store: &PluginStore,
) -> Result<Vec<PublisherApplicationRecord>> {
    Ok(load(store)?.publisher_applications.into_values().collect())
}

pub(crate) fn publisher_application(
    store: &PluginStore,
    application_id: &str,
) -> Result<PublisherApplicationRecord> {
    load(store)?
        .publisher_applications
        .remove(application_id)
        .with_context(|| format!("publisher application '{application_id}' does not exist"))
}

pub(crate) fn publisher_certificates(
    store: &PluginStore,
) -> Result<Vec<PublisherCertificateRecord>> {
    Ok(load(store)?.publisher_certificates.into_values().collect())
}

pub(crate) fn publisher_certificate_alerts(
    store: &PluginStore,
    warning_days: u64,
) -> Result<Vec<PublisherCertificateAlert>> {
    if warning_days > 3_650 {
        anyhow::bail!("certificate alert window must be at most 3650 days");
    }
    let now = unix_seconds();
    let threshold = now.saturating_add((warning_days * 24 * 60 * 60) as i64);
    let mut alerts = load(store)?
        .publisher_certificates
        .into_values()
        .filter(|certificate| {
            certificate.status == PublisherCertificateStatus::Active
                && certificate.not_after <= threshold
        })
        .map(|certificate| PublisherCertificateAlert {
            days_remaining: (certificate.not_after - now).div_euclid(24 * 60 * 60),
            expired: certificate.not_after < now,
            certificate,
        })
        .collect::<Vec<_>>();
    alerts.sort_by_key(|alert| alert.certificate.not_after);
    Ok(alerts)
}

pub(crate) fn submit_publisher_package(
    store: &PluginStore,
    source: &Path,
    actor: &str,
) -> Result<PublisherSubmissionRecord> {
    validate_actor(actor)?;
    let prepared = archive::prepare_source(source)?;
    let inspection = store.inspect_prepared(&prepared)?;
    if !inspection.signature_valid || !inspection.trusted {
        anyhow::bail!("submission package must have a valid trusted NSH signature");
    }
    let key_id = inspection
        .publisher_key_id
        .as_deref()
        .context("submission package has no publisher identity")?;
    let mut state = load(store)?;
    let publisher_id = submission_publisher_id(&state, key_id, &inspection.app_id)?;
    if state
        .publisher_submissions
        .values()
        .any(|submission| submission.package_sha256 == inspection.package_sha256)
    {
        anyhow::bail!(
            "package {} has already been submitted",
            inspection.package_sha256
        );
    }
    let admission = crate::admission::review(&inspection);
    let mut automatic_blockers = admission
        .checks
        .iter()
        .filter(|check| !check.passed)
        .map(|check| format!("{}: {}", check.code, check.detail))
        .collect::<Vec<_>>();
    if let Some(quarantine) = package_quarantined(store, &inspection)? {
        automatic_blockers.push(format!(
            "active marketplace quarantine '{}': {}",
            quarantine.id, quarantine.reason
        ));
    }
    automatic_blockers.sort();
    automatic_blockers.dedup();

    let now = unix_seconds();
    let id = format!("submission-{now}-{}", crate::unique_suffix());
    let artifact_path = submission_artifact_path(store, &id);
    archive::write_distribution_zip(&prepared, &artifact_path)?;
    let artifact_sha256 = archive::sha256_file(&artifact_path)?;
    let status = if automatic_blockers.is_empty() {
        PublisherSubmissionStatus::AwaitingReview
    } else {
        PublisherSubmissionStatus::Quarantined
    };
    let submission = PublisherSubmissionRecord {
        id: id.clone(),
        publisher_id,
        publisher_key_id: key_id.to_owned(),
        plugin_id: inspection.app_id,
        name: inspection.name,
        version: inspection.version,
        build: inspection.build,
        package_sha256: inspection.package_sha256,
        artifact_sha256,
        status,
        admission,
        automatic_blockers: automatic_blockers.clone(),
        submitted_at: now,
        updated_at: now,
        decided_at: None,
        decision_operator: None,
        decision_reason: None,
        published_at: None,
        published_artifact: None,
    };
    state
        .publisher_submissions
        .insert(id.clone(), submission.clone());
    let detail = if automatic_blockers.is_empty() {
        format!(
            "{} {} passed automated review",
            submission.plugin_id, submission.version
        )
    } else {
        format!(
            "{} {} was quarantined: {}",
            submission.plugin_id,
            submission.version,
            automatic_blockers.join("; ")
        )
    };
    append_audit(
        &mut state,
        actor,
        "publisher_submission_created",
        &id,
        &detail,
    );
    save(store, &state)?;
    Ok(submission)
}

pub(crate) fn publisher_submissions(store: &PluginStore) -> Result<Vec<PublisherSubmissionRecord>> {
    Ok(load(store)?.publisher_submissions.into_values().collect())
}

pub(crate) fn publisher_submission(
    store: &PluginStore,
    submission_id: &str,
) -> Result<PublisherSubmissionRecord> {
    load(store)?
        .publisher_submissions
        .remove(submission_id)
        .with_context(|| format!("publisher submission '{submission_id}' does not exist"))
}

pub(crate) fn approve_publisher_submission(
    store: &PluginStore,
    submission_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherSubmissionRecord> {
    validate_actor(actor)?;
    validate_reason("submission approval reason", reason)?;
    let mut state = load(store)?;
    let current = state
        .publisher_submissions
        .get(submission_id)
        .cloned()
        .with_context(|| format!("publisher submission '{submission_id}' does not exist"))?;
    if current.status != PublisherSubmissionStatus::AwaitingReview {
        if current.status == PublisherSubmissionStatus::Quarantined {
            anyhow::bail!(
                "quarantined publisher submission '{submission_id}' must be fixed and resubmitted, or rejected; automatic blockers are not a manual-policy override"
            );
        }
        anyhow::bail!(
            "publisher submission '{submission_id}' is {}, not awaiting review",
            submission_status_name(current.status)
        );
    }
    let inspection = revalidate_submission(store, &state, &current)?;
    if let Some(quarantine) = package_quarantined(store, &inspection)? {
        anyhow::bail!(
            "publisher submission '{submission_id}' is under marketplace quarantine '{}': {}",
            quarantine.id,
            quarantine.reason
        );
    }
    let now = unix_seconds();
    let submission = state
        .publisher_submissions
        .get_mut(submission_id)
        .expect("submission checked above");
    submission.status = PublisherSubmissionStatus::Approved;
    submission.updated_at = now;
    submission.decided_at = Some(now);
    submission.decision_operator = Some(actor.trim().to_owned());
    submission.decision_reason = Some(reason.trim().to_owned());
    let submission = submission.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_submission_approved",
        submission_id,
        reason,
    );
    save(store, &state)?;
    Ok(submission)
}

pub(crate) fn reject_publisher_submission(
    store: &PluginStore,
    submission_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherSubmissionRecord> {
    validate_actor(actor)?;
    validate_reason("submission rejection reason", reason)?;
    let mut state = load(store)?;
    let submission = state
        .publisher_submissions
        .get_mut(submission_id)
        .with_context(|| format!("publisher submission '{submission_id}' does not exist"))?;
    if matches!(
        submission.status,
        PublisherSubmissionStatus::Published | PublisherSubmissionStatus::Withdrawn
    ) {
        anyhow::bail!("published or withdrawn submission '{submission_id}' cannot be rejected");
    }
    let now = unix_seconds();
    submission.status = PublisherSubmissionStatus::Rejected;
    submission.updated_at = now;
    submission.decided_at = Some(now);
    submission.decision_operator = Some(actor.trim().to_owned());
    submission.decision_reason = Some(reason.trim().to_owned());
    let submission = submission.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_submission_rejected",
        submission_id,
        reason,
    );
    save(store, &state)?;
    Ok(submission)
}

pub(crate) fn publish_publisher_submission(
    store: &PluginStore,
    submission_id: &str,
    actor: &str,
) -> Result<PublishedPublisherSubmission> {
    validate_actor(actor)?;
    let mut state = load(store)?;
    let current = state
        .publisher_submissions
        .get(submission_id)
        .cloned()
        .with_context(|| format!("publisher submission '{submission_id}' does not exist"))?;
    if current.status != PublisherSubmissionStatus::Approved {
        anyhow::bail!(
            "publisher submission '{submission_id}' is {}, not approved",
            submission_status_name(current.status)
        );
    }
    if state.publisher_submissions.values().any(|submission| {
        submission.id != current.id
            && submission.plugin_id == current.plugin_id
            && submission.version == current.version
            && submission.build == current.build
            && submission.status == PublisherSubmissionStatus::Published
    }) {
        anyhow::bail!(
            "another submission already publishes {} {} build {}",
            current.plugin_id,
            current.version,
            current.build
        );
    }
    let inspection = revalidate_submission(store, &state, &current)?;
    if let Some(quarantine) = package_quarantined(store, &inspection)? {
        anyhow::bail!(
            "publisher submission '{submission_id}' is under marketplace quarantine '{}': {}",
            quarantine.id,
            quarantine.reason
        );
    }
    let artifact_filename = format!(
        "{}-{}-{}.zip",
        current.plugin_id, current.build, current.version
    );
    let source = submission_artifact_path(store, submission_id);
    let destination = store
        .marketplace_dir()
        .join("packages")
        .join(&artifact_filename);
    let created_destination = !destination.exists();
    if destination.exists() {
        if archive::sha256_file(&destination)? != current.artifact_sha256 {
            anyhow::bail!(
                "marketplace artifact {} already exists with different bytes",
                destination.display()
            );
        }
    } else {
        archive::atomic_copy_new(&source, &destination)?;
    }
    let sync = store.sync_public_marketplace()?;
    let published = store.marketplace()?.entries.iter().any(|entry| {
        entry.id == current.plugin_id
            && entry.version == current.version
            && entry.package_sha256 == current.package_sha256
            && entry.publisher_key_id == current.publisher_key_id
    });
    if !published {
        if created_destination {
            remove_marketplace_artifact(store, &destination);
        }
        anyhow::bail!(
            "public marketplace synchronization did not admit submission '{submission_id}': {}",
            sync.errors.join("; ")
        );
    }
    state = load(store)?;
    let now = unix_seconds();
    let submission = state
        .publisher_submissions
        .get_mut(submission_id)
        .with_context(|| format!("publisher submission '{submission_id}' disappeared"))?;
    submission.status = PublisherSubmissionStatus::Published;
    submission.updated_at = now;
    submission.published_at = Some(now);
    submission.published_artifact = Some(artifact_filename);
    let submission = submission.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_submission_published",
        submission_id,
        &format!(
            "published {} {} build {}",
            submission.plugin_id, submission.version, submission.build
        ),
    );
    save(store, &state)?;
    Ok(PublishedPublisherSubmission { submission, sync })
}

pub(crate) fn withdraw_publisher_submission(
    store: &PluginStore,
    submission_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherSubmissionRecord> {
    validate_actor(actor)?;
    validate_reason("submission withdrawal reason", reason)?;
    let mut state = load(store)?;
    let current = state
        .publisher_submissions
        .get(submission_id)
        .cloned()
        .with_context(|| format!("publisher submission '{submission_id}' does not exist"))?;
    if current.status != PublisherSubmissionStatus::Published {
        anyhow::bail!(
            "publisher submission '{submission_id}' is {}, not published",
            submission_status_name(current.status)
        );
    }
    let artifact = current
        .published_artifact
        .as_deref()
        .context("published submission has no marketplace artifact")?;
    if !safe_relative_path(Path::new(artifact)) {
        anyhow::bail!("published submission artifact path is unsafe");
    }
    let destination = store.marketplace_dir().join("packages").join(artifact);
    let source = submission_artifact_path(store, submission_id);
    if destination.exists() {
        std::fs::remove_file(&destination)
            .with_context(|| format!("remove {}", destination.display()))?;
    }
    let sync = store.sync_public_marketplace();
    let still_published = sync.is_ok()
        && store.marketplace().is_ok_and(|index| {
            index.entries.iter().any(|entry| {
                entry.id == current.plugin_id
                    && entry.version == current.version
                    && entry.package_sha256 == current.package_sha256
            })
        });
    if sync.is_err() || still_published {
        restore_marketplace_artifact(store, &source, &destination);
        match sync {
            Ok(_) => anyhow::bail!(
                "public marketplace index still contains withdrawn submission '{submission_id}'"
            ),
            Err(error) => return Err(error).context("refresh public marketplace after withdrawal"),
        }
    }
    state = load(store)?;
    let now = unix_seconds();
    let submission = state
        .publisher_submissions
        .get_mut(submission_id)
        .with_context(|| format!("publisher submission '{submission_id}' disappeared"))?;
    submission.status = PublisherSubmissionStatus::Withdrawn;
    submission.updated_at = now;
    submission.decision_operator = Some(actor.trim().to_owned());
    submission.decision_reason = Some(reason.trim().to_owned());
    let submission = submission.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_submission_withdrawn",
        submission_id,
        reason,
    );
    save(store, &state)?;
    Ok(submission)
}

pub(crate) fn plugin_owner(
    store: &PluginStore,
    plugin_id: &str,
) -> Result<Option<PluginOwnershipRecord>> {
    Ok(load(store)?
        .plugin_ownership
        .into_iter()
        .rev()
        .find(|record| {
            record.plugin_id == plugin_id && record.status == PluginOwnershipStatus::Active
        }))
}

pub(crate) fn plugin_ownership_history(
    store: &PluginStore,
    plugin_id: &str,
) -> Result<Vec<PluginOwnershipRecord>> {
    Ok(load(store)?
        .plugin_ownership
        .into_iter()
        .filter(|record| record.plugin_id == plugin_id)
        .collect())
}

pub(crate) fn claim_plugin_id(
    store: &PluginStore,
    publisher_id: &str,
    plugin_id: &str,
    actor: &str,
) -> Result<PluginOwnershipRecord> {
    validate_actor(actor)?;
    validate_plugin_id(plugin_id)?;
    let mut state = load(store)?;
    ensure_publisher_can_own_plugin(&state, publisher_id, plugin_id)?;
    if state.plugin_ownership.iter().any(|record| {
        record.plugin_id == plugin_id && record.status == PluginOwnershipStatus::Active
    }) {
        anyhow::bail!("plugin id '{plugin_id}' already has an active owner");
    }
    let record = PluginOwnershipRecord {
        plugin_id: plugin_id.to_owned(),
        publisher_id: publisher_id.to_owned(),
        status: PluginOwnershipStatus::Active,
        changed_at: unix_seconds(),
        actor: actor.trim().to_owned(),
        reason: None,
    };
    state.plugin_ownership.push(record.clone());
    append_audit(
        &mut state,
        actor,
        "plugin_id_claimed",
        plugin_id,
        &format!("owned by publisher {publisher_id}"),
    );
    save(store, &state)?;
    Ok(record)
}

pub(crate) fn transfer_plugin_id(
    store: &PluginStore,
    plugin_id: &str,
    from_publisher: &str,
    to_publisher: &str,
    actor: &str,
    reason: &str,
) -> Result<PluginOwnershipRecord> {
    validate_actor(actor)?;
    validate_plugin_id(plugin_id)?;
    validate_reason("plugin id transfer reason", reason)?;
    let mut state = load(store)?;
    let record = transfer_plugin_id_in_state(
        &mut state,
        plugin_id,
        from_publisher,
        to_publisher,
        actor,
        reason,
    )?;
    save(store, &state)?;
    Ok(record)
}

fn transfer_plugin_id_in_state(
    state: &mut OperationsState,
    plugin_id: &str,
    from_publisher: &str,
    to_publisher: &str,
    actor: &str,
    reason: &str,
) -> Result<PluginOwnershipRecord> {
    let current = state
        .plugin_ownership
        .iter()
        .rposition(|record| {
            record.plugin_id == plugin_id && record.status == PluginOwnershipStatus::Active
        })
        .with_context(|| format!("plugin id '{plugin_id}' has no active owner"))?;
    if state.plugin_ownership[current].publisher_id != from_publisher {
        anyhow::bail!(
            "plugin id '{plugin_id}' is owned by '{}', not '{from_publisher}'",
            state.plugin_ownership[current].publisher_id
        );
    }
    ensure_publisher_can_own_plugin(state, to_publisher, plugin_id)?;
    let now = unix_seconds();
    state.plugin_ownership[current].status = PluginOwnershipStatus::Transferred;
    state.plugin_ownership[current].changed_at = now;
    state.plugin_ownership[current].actor = actor.trim().to_owned();
    state.plugin_ownership[current].reason =
        Some(format!("transferred to {to_publisher}: {reason}"));
    let record = PluginOwnershipRecord {
        plugin_id: plugin_id.to_owned(),
        publisher_id: to_publisher.to_owned(),
        status: PluginOwnershipStatus::Active,
        changed_at: now,
        actor: actor.trim().to_owned(),
        reason: Some(reason.trim().to_owned()),
    };
    state.plugin_ownership.push(record.clone());
    append_audit(
        state,
        actor,
        "plugin_id_transferred",
        plugin_id,
        &format!("transferred from {from_publisher} to {to_publisher}: {reason}"),
    );
    Ok(record)
}

pub(crate) fn open_plugin_dispute(
    store: &PluginStore,
    plugin_id: &str,
    claimant_publisher_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PluginOwnershipDisputeRecord> {
    validate_actor(actor)?;
    validate_plugin_id(plugin_id)?;
    validate_reason("plugin ownership dispute reason", reason)?;
    let mut state = load(store)?;
    let current = state
        .plugin_ownership
        .iter()
        .rev()
        .find(|record| {
            record.plugin_id == plugin_id && record.status == PluginOwnershipStatus::Active
        })
        .with_context(|| format!("plugin id '{plugin_id}' has no active owner"))?;
    if current.publisher_id == claimant_publisher_id {
        anyhow::bail!(
            "publisher '{}' already owns plugin id '{plugin_id}'",
            claimant_publisher_id
        );
    }
    let current_publisher_id = current.publisher_id.clone();
    if state.plugin_disputes.iter().any(|dispute| {
        dispute.plugin_id == plugin_id && dispute.status == PluginDisputeStatus::Open
    }) {
        anyhow::bail!("plugin id '{plugin_id}' already has an open ownership dispute");
    }
    ensure_publisher_can_own_plugin(&state, claimant_publisher_id, plugin_id)?;
    let now = unix_seconds();
    let dispute = PluginOwnershipDisputeRecord {
        id: format!("dispute-{now}-{}", crate::unique_suffix()),
        plugin_id: plugin_id.to_owned(),
        claimant_publisher_id: claimant_publisher_id.to_owned(),
        current_publisher_id: current_publisher_id.clone(),
        status: PluginDisputeStatus::Open,
        reason: reason.trim().to_owned(),
        operator: actor.trim().to_owned(),
        opened_at: now,
        resolved_at: None,
        decision: None,
        resolution_operator: None,
        resolution_reason: None,
    };
    state.plugin_disputes.push(dispute.clone());
    append_audit(
        &mut state,
        actor,
        "plugin_ownership_dispute_opened",
        &dispute.id,
        &format!(
            "{} claims {} from {}: {reason}",
            claimant_publisher_id, plugin_id, current_publisher_id
        ),
    );
    save(store, &state)?;
    Ok(dispute)
}

pub(crate) fn plugin_disputes(store: &PluginStore) -> Result<Vec<PluginOwnershipDisputeRecord>> {
    Ok(load(store)?.plugin_disputes)
}

pub(crate) fn plugin_dispute(
    store: &PluginStore,
    dispute_id: &str,
) -> Result<PluginOwnershipDisputeRecord> {
    load(store)?
        .plugin_disputes
        .into_iter()
        .find(|dispute| dispute.id == dispute_id)
        .with_context(|| format!("plugin ownership dispute '{dispute_id}' does not exist"))
}

pub(crate) fn resolve_plugin_dispute(
    store: &PluginStore,
    dispute_id: &str,
    decision: PluginDisputeDecision,
    actor: &str,
    reason: &str,
) -> Result<PluginOwnershipDisputeRecord> {
    validate_actor(actor)?;
    validate_reason("plugin ownership dispute resolution reason", reason)?;
    let mut state = load(store)?;
    let current = state
        .plugin_disputes
        .iter()
        .find(|dispute| dispute.id == dispute_id)
        .cloned()
        .with_context(|| format!("plugin ownership dispute '{dispute_id}' does not exist"))?;
    if current.status != PluginDisputeStatus::Open {
        anyhow::bail!("plugin ownership dispute '{dispute_id}' is not open");
    }
    let active_owner = state
        .plugin_ownership
        .iter()
        .rev()
        .find(|record| {
            record.plugin_id == current.plugin_id && record.status == PluginOwnershipStatus::Active
        })
        .with_context(|| format!("plugin id '{}' has no active owner", current.plugin_id))?;
    if active_owner.publisher_id != current.current_publisher_id {
        anyhow::bail!(
            "plugin ownership dispute '{dispute_id}' is stale because the current owner changed"
        );
    }
    if decision == PluginDisputeDecision::TransferApproved {
        transfer_plugin_id_in_state(
            &mut state,
            &current.plugin_id,
            &current.current_publisher_id,
            &current.claimant_publisher_id,
            actor,
            &format!("dispute {dispute_id}: {reason}"),
        )?;
    }
    let now = unix_seconds();
    let dispute = state
        .plugin_disputes
        .iter_mut()
        .find(|dispute| dispute.id == dispute_id)
        .expect("dispute checked above");
    dispute.status = PluginDisputeStatus::Resolved;
    dispute.resolved_at = Some(now);
    dispute.decision = Some(decision);
    dispute.resolution_operator = Some(actor.trim().to_owned());
    dispute.resolution_reason = Some(reason.trim().to_owned());
    let dispute = dispute.clone();
    append_audit(
        &mut state,
        actor,
        "plugin_ownership_dispute_resolved",
        dispute_id,
        &format!("{decision:?}: {reason}"),
    );
    save(store, &state)?;
    Ok(dispute)
}

pub(crate) fn reject_plugin_dispute(
    store: &PluginStore,
    dispute_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PluginOwnershipDisputeRecord> {
    validate_actor(actor)?;
    validate_reason("plugin ownership dispute rejection reason", reason)?;
    let mut state = load(store)?;
    let dispute = state
        .plugin_disputes
        .iter_mut()
        .find(|dispute| dispute.id == dispute_id)
        .with_context(|| format!("plugin ownership dispute '{dispute_id}' does not exist"))?;
    if dispute.status != PluginDisputeStatus::Open {
        anyhow::bail!("plugin ownership dispute '{dispute_id}' is not open");
    }
    dispute.status = PluginDisputeStatus::Rejected;
    dispute.resolved_at = Some(unix_seconds());
    dispute.resolution_operator = Some(actor.trim().to_owned());
    dispute.resolution_reason = Some(reason.trim().to_owned());
    let dispute = dispute.clone();
    append_audit(
        &mut state,
        actor,
        "plugin_ownership_dispute_rejected",
        dispute_id,
        reason,
    );
    save(store, &state)?;
    Ok(dispute)
}

pub(crate) fn register_publisher(
    store: &PluginStore,
    request: PublisherRegistrationRequest,
    signed_package: &Path,
    actor: &str,
) -> Result<PublisherRecord> {
    let inspection = inspect_verified_package(store, signed_package)?;
    validate_publisher_request(&request)?;
    validate_actor(actor)?;
    let key_id = inspection
        .publisher_key_id
        .clone()
        .context("verified package has no publisher key identity")?;
    let mut state = load(store)?;
    if state.publishers.contains_key(&request.id) {
        anyhow::bail!("publisher '{}' is already registered", request.id);
    }
    if let Some(existing) = publisher_for_key(&state, &key_id) {
        anyhow::bail!(
            "release key '{key_id}' is already registered to publisher '{}'",
            existing.id
        );
    }
    let now = unix_seconds();
    let publisher = PublisherRecord {
        id: request.id.clone(),
        display_name: request.display_name.trim().to_owned(),
        contact: request.contact.trim().to_owned(),
        domains: normalize_domains(request.domains)?,
        status: PublisherStatus::Active,
        keys: vec![PublisherKeyRecord {
            key_id: key_id.clone(),
            status: PublisherKeyStatus::Active,
            registered_at: now,
            changed_at: now,
            reason: None,
        }],
        created_at: now,
        updated_at: now,
    };
    state
        .publishers
        .insert(request.id.clone(), publisher.clone());
    append_audit(
        &mut state,
        actor,
        "publisher_registered",
        &request.id,
        &format!("activated release key {key_id}"),
    );
    save(store, &state)?;
    Ok(publisher)
}

pub(crate) fn rotate_publisher_key(
    store: &PluginStore,
    publisher_id: &str,
    signed_package: &Path,
    actor: &str,
    reason: &str,
    recovery: bool,
) -> Result<PublisherRecord> {
    let inspection = inspect_verified_package(store, signed_package)?;
    validate_actor(actor)?;
    validate_reason("key change reason", reason)?;
    let replacement_key = inspection
        .publisher_key_id
        .clone()
        .context("verified package has no publisher key identity")?;
    let mut state = load(store)?;
    let publisher = state
        .publishers
        .get(publisher_id)
        .cloned()
        .with_context(|| format!("publisher '{publisher_id}' is not registered"))?;
    if publisher.status == PublisherStatus::Revoked {
        anyhow::bail!("publisher '{publisher_id}' is permanently revoked");
    }
    if publisher
        .keys
        .iter()
        .any(|key| key.key_id == replacement_key)
    {
        anyhow::bail!(
            "release key '{replacement_key}' is already registered to publisher '{publisher_id}'"
        );
    }
    if let Some(existing) = publisher_for_key(&state, &replacement_key) {
        anyhow::bail!(
            "release key '{replacement_key}' is already registered to publisher '{}'",
            existing.id
        );
    }

    let now = unix_seconds();
    let replacement_status = if recovery {
        PublisherKeyStatus::Revoked
    } else {
        PublisherKeyStatus::Retired
    };
    let publisher = state
        .publishers
        .get_mut(publisher_id)
        .expect("publisher checked above");
    for key in &mut publisher.keys {
        if recovery {
            if key.status != PublisherKeyStatus::Revoked {
                key.status = PublisherKeyStatus::Revoked;
                key.changed_at = now;
                key.reason = Some(reason.trim().to_owned());
            }
        } else if key.status == PublisherKeyStatus::Active {
            key.status = replacement_status;
            key.changed_at = now;
            key.reason = Some(reason.trim().to_owned());
        }
    }
    publisher.keys.push(PublisherKeyRecord {
        key_id: replacement_key.clone(),
        status: PublisherKeyStatus::Active,
        registered_at: now,
        changed_at: now,
        reason: Some(reason.trim().to_owned()),
    });
    publisher.status = PublisherStatus::Active;
    publisher.updated_at = now;
    let publisher = publisher.clone();
    append_audit(
        &mut state,
        actor,
        if recovery {
            "publisher_key_recovered"
        } else {
            "publisher_key_rotated"
        },
        publisher_id,
        &format!("activated release key {replacement_key}: {reason}"),
    );
    save(store, &state)?;
    Ok(publisher)
}

pub(crate) fn revoke_publisher_key(
    store: &PluginStore,
    publisher_id: &str,
    key_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherRecord> {
    validate_actor(actor)?;
    validate_reason("key revocation reason", reason)?;
    let mut state = load(store)?;
    let publisher = state
        .publishers
        .get_mut(publisher_id)
        .with_context(|| format!("publisher '{publisher_id}' is not registered"))?;
    let key = publisher
        .keys
        .iter_mut()
        .find(|key| key.key_id == key_id)
        .with_context(|| {
            format!("release key '{key_id}' is not registered to publisher '{publisher_id}'")
        })?;
    if key.status == PublisherKeyStatus::Revoked {
        anyhow::bail!("release key '{key_id}' is already revoked");
    }
    let was_active = key.status == PublisherKeyStatus::Active;
    key.status = PublisherKeyStatus::Revoked;
    key.changed_at = unix_seconds();
    key.reason = Some(reason.trim().to_owned());
    publisher.updated_at = key.changed_at;
    if was_active {
        publisher.status = PublisherStatus::Suspended;
    }
    let publisher = publisher.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_key_revoked",
        publisher_id,
        &format!("revoked release key {key_id}: {reason}"),
    );
    save(store, &state)?;
    Ok(publisher)
}

pub(crate) fn set_publisher_status(
    store: &PluginStore,
    publisher_id: &str,
    status: PublisherStatus,
    actor: &str,
    reason: &str,
) -> Result<PublisherRecord> {
    validate_actor(actor)?;
    validate_reason("publisher status reason", reason)?;
    let mut state = load(store)?;
    let publisher = state
        .publishers
        .get_mut(publisher_id)
        .with_context(|| format!("publisher '{publisher_id}' is not registered"))?;
    if publisher.status == PublisherStatus::Revoked && status != PublisherStatus::Revoked {
        anyhow::bail!("publisher '{publisher_id}' is permanently revoked");
    }
    if status == PublisherStatus::Active
        && !publisher
            .keys
            .iter()
            .any(|key| key.status == PublisherKeyStatus::Active)
    {
        anyhow::bail!(
            "publisher '{publisher_id}' needs an active release key before it can be reactivated"
        );
    }
    publisher.status = status;
    publisher.updated_at = unix_seconds();
    let publisher = publisher.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_status_changed",
        publisher_id,
        &format!("status is now {status:?}: {reason}"),
    );
    save(store, &state)?;
    Ok(publisher)
}

pub(crate) fn publishers(store: &PluginStore) -> Result<Vec<PublisherRecord>> {
    Ok(load(store)?.publishers.into_values().collect())
}

pub(crate) fn publisher(store: &PluginStore, publisher_id: &str) -> Result<PublisherRecord> {
    load(store)?
        .publishers
        .remove(publisher_id)
        .with_context(|| format!("publisher '{publisher_id}' is not registered"))
}

pub(crate) fn operator_audit(store: &PluginStore) -> Result<Vec<OperatorAuditRecord>> {
    Ok(load(store)?.audit)
}

pub(crate) fn authorized_publisher_for_plugin(
    store: &PluginStore,
    key_id: &str,
    plugin_id: &str,
) -> Result<Option<PublisherRecord>> {
    let state = load(store)?;
    let publisher = publisher_for_key(&state, key_id)
        .filter(|publisher| publisher.status == PublisherStatus::Active)
        .filter(|publisher| {
            publisher
                .keys
                .iter()
                .any(|key| key.key_id == key_id && key.status == PublisherKeyStatus::Active)
        });
    let Some(publisher) = publisher else {
        return Ok(None);
    };
    let has_ownership_records = state
        .plugin_ownership
        .iter()
        .any(|record| record.plugin_id == plugin_id);
    if !has_ownership_records {
        return Ok(Some(publisher.clone()));
    }
    let active_owner = state
        .plugin_ownership
        .iter()
        .rev()
        .find(|record| {
            record.plugin_id == plugin_id && record.status == PluginOwnershipStatus::Active
        })
        .map(|record| record.publisher_id.as_str());
    Ok((active_owner == Some(publisher.id.as_str())).then(|| publisher.clone()))
}

fn submission_publisher_id(
    state: &OperationsState,
    key_id: &str,
    plugin_id: &str,
) -> Result<String> {
    let publisher = publisher_for_key(state, key_id)
        .filter(|publisher| publisher.status == PublisherStatus::Active)
        .filter(|publisher| {
            publisher
                .keys
                .iter()
                .any(|key| key.key_id == key_id && key.status == PublisherKeyStatus::Active)
        })
        .with_context(|| {
            format!("submission publisher key '{key_id}' is not registered, active, and current")
        })?;
    let owner = state
        .plugin_ownership
        .iter()
        .rev()
        .find(|record| {
            record.plugin_id == plugin_id && record.status == PluginOwnershipStatus::Active
        })
        .with_context(|| format!("plugin id '{plugin_id}' has no active publisher owner"))?;
    if owner.publisher_id != publisher.id {
        anyhow::bail!(
            "plugin id '{plugin_id}' is owned by publisher '{}', not '{}'",
            owner.publisher_id,
            publisher.id
        );
    }
    Ok(publisher.id.clone())
}

fn revalidate_submission(
    store: &PluginStore,
    state: &OperationsState,
    submission: &PublisherSubmissionRecord,
) -> Result<PackageInspection> {
    let inspection = store.inspect(&submission_artifact_path(store, &submission.id))?;
    if inspection.package_sha256 != submission.package_sha256
        || inspection.app_id != submission.plugin_id
        || inspection.version != submission.version
        || inspection.build != submission.build
        || inspection.publisher_key_id.as_deref() != Some(submission.publisher_key_id.as_str())
    {
        anyhow::bail!(
            "publisher submission '{}' no longer matches its immutable package",
            submission.id
        );
    }
    let publisher_id =
        submission_publisher_id(state, &submission.publisher_key_id, &submission.plugin_id)?;
    if publisher_id != submission.publisher_id {
        anyhow::bail!("publisher submission '{}' ownership changed", submission.id);
    }
    Ok(inspection)
}

fn submission_artifact_path(store: &PluginStore, submission_id: &str) -> PathBuf {
    store
        .data_dir()
        .join("publisher-submissions")
        .join(submission_id)
        .join("plugin.zip")
}

fn remove_marketplace_artifact(store: &PluginStore, destination: &Path) {
    let Ok(packages) = store.marketplace_dir().join("packages").canonicalize() else {
        return;
    };
    let Ok(destination) = destination.canonicalize() else {
        return;
    };
    if destination.starts_with(&packages) {
        let _ = std::fs::remove_file(destination);
        let _ = store.sync_public_marketplace();
    }
}

fn restore_marketplace_artifact(store: &PluginStore, source: &Path, destination: &Path) {
    if destination.exists() {
        return;
    }
    if archive::atomic_copy_new(source, destination).is_ok() {
        let _ = store.sync_public_marketplace();
    }
}

fn apply_issued_key(
    state: &mut OperationsState,
    application: &PublisherApplicationRecord,
    fingerprint: &str,
    not_after: i64,
    now: i64,
    reason: Option<String>,
) -> Result<PublisherRecord> {
    let verified_domains = application
        .domains
        .iter()
        .map(|challenge| challenge.domain.clone())
        .collect::<Vec<_>>();
    let publisher = if let Some(existing) = state.publishers.get(&application.publisher_id) {
        let mut publisher = existing.clone();
        if application.recovery {
            for key in &mut publisher.keys {
                if key.status != PublisherKeyStatus::Revoked {
                    key.status = PublisherKeyStatus::Revoked;
                    key.changed_at = now;
                    key.reason = reason.clone();
                }
            }
            for certificate in state.publisher_certificates.values_mut() {
                if certificate.publisher_id == application.publisher_id
                    && certificate.status != PublisherCertificateStatus::Revoked
                {
                    certificate.status = PublisherCertificateStatus::Revoked;
                    certificate.reason = reason.clone();
                }
            }
            publisher.keys.push(PublisherKeyRecord {
                key_id: application.key_id.clone(),
                status: PublisherKeyStatus::Active,
                registered_at: now,
                changed_at: now,
                reason: reason.clone(),
            });
        } else {
            let active = publisher
                .keys
                .iter_mut()
                .find(|key| key.key_id == application.key_id)
                .context("application release key is not registered to the publisher")?;
            if active.status != PublisherKeyStatus::Active {
                anyhow::bail!(
                    "application release key '{}' is not active",
                    application.key_id
                );
            }
            for certificate in state.publisher_certificates.values_mut() {
                if certificate.publisher_id == application.publisher_id
                    && certificate.key_id == application.key_id
                    && certificate.status == PublisherCertificateStatus::Active
                {
                    certificate.status = PublisherCertificateStatus::Superseded;
                    certificate.reason = Some(format!("superseded by {fingerprint}"));
                }
            }
        }
        publisher.domains.extend(verified_domains);
        publisher.domains.sort();
        publisher.domains.dedup();
        publisher.status = PublisherStatus::Active;
        publisher.updated_at = now;
        publisher
    } else {
        if application.recovery {
            anyhow::bail!(
                "publisher '{}' disappeared before recovery issuance",
                application.publisher_id
            );
        }
        PublisherRecord {
            id: application.publisher_id.clone(),
            display_name: application.display_name.clone(),
            contact: application.contact.clone(),
            domains: verified_domains,
            status: PublisherStatus::Active,
            keys: vec![PublisherKeyRecord {
                key_id: application.key_id.clone(),
                status: PublisherKeyStatus::Active,
                registered_at: now,
                changed_at: now,
                reason: Some(format!("certificate {fingerprint} valid until {not_after}")),
            }],
            created_at: now,
            updated_at: now,
        }
    };
    state
        .publishers
        .insert(application.publisher_id.clone(), publisher.clone());
    Ok(publisher)
}

fn claim_exact_patterns(
    state: &mut OperationsState,
    publisher_id: &str,
    patterns: &[String],
    actor: &str,
    reason: &str,
    now: i64,
) {
    for plugin_id in patterns.iter().filter(|pattern| !pattern.contains('*')) {
        let has_active_owner = state.plugin_ownership.iter().any(|record| {
            record.plugin_id == *plugin_id && record.status == PluginOwnershipStatus::Active
        });
        if !has_active_owner {
            state.plugin_ownership.push(PluginOwnershipRecord {
                plugin_id: plugin_id.clone(),
                publisher_id: publisher_id.to_owned(),
                status: PluginOwnershipStatus::Active,
                changed_at: now,
                actor: actor.trim().to_owned(),
                reason: Some(reason.to_owned()),
            });
        }
    }
}

fn ensure_publisher_can_own_plugin(
    state: &OperationsState,
    publisher_id: &str,
    plugin_id: &str,
) -> Result<()> {
    let publisher = state
        .publishers
        .get(publisher_id)
        .with_context(|| format!("publisher '{publisher_id}' is not registered"))?;
    if publisher.status != PublisherStatus::Active {
        anyhow::bail!("publisher '{publisher_id}' is not active");
    }
    let key_id = publisher
        .active_key_id()
        .context("publisher has no active release key")?;
    let certificates = state
        .publisher_certificates
        .values()
        .filter(|certificate| {
            certificate.publisher_id == publisher_id && certificate.key_id == key_id
        })
        .collect::<Vec<_>>();
    if certificates.is_empty() {
        return Ok(());
    }
    let now = unix_seconds();
    if certificates.iter().any(|certificate| {
        certificate.status == PublisherCertificateStatus::Active
            && certificate.not_before <= now
            && now <= certificate.not_after
            && certificate
                .app_patterns
                .iter()
                .any(|pattern| app_pattern_matches(pattern, plugin_id))
    }) {
        Ok(())
    } else {
        anyhow::bail!(
            "publisher '{publisher_id}' has no active certificate covering plugin id '{plugin_id}'"
        )
    }
}

fn app_pattern_matches(pattern: &str, plugin_id: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix(".*") {
        return plugin_id.len() > prefix.len() + 1
            && plugin_id.starts_with(prefix)
            && plugin_id.as_bytes().get(prefix.len()) == Some(&b'.');
    }
    pattern == plugin_id
}

pub(crate) fn create_quarantine(
    store: &PluginStore,
    request: QuarantineRequest,
) -> Result<QuarantineRecord> {
    validate_actor(&request.operator)?;
    validate_reason("quarantine reason", &request.reason)?;
    validate_quarantine_target(&request.target)?;
    let mut state = load(store)?;
    if state
        .quarantines
        .iter()
        .any(|record| record.status == QuarantineStatus::Active && record.target == request.target)
    {
        anyhow::bail!("the requested public marketplace target is already quarantined");
    }
    let now = unix_seconds();
    let id = format!(
        "quarantine-{now}-{}",
        state.quarantines.len().saturating_add(1)
    );
    let record = QuarantineRecord {
        id: id.clone(),
        target: request.target.clone(),
        reason: request.reason.trim().to_owned(),
        operator: request.operator.clone(),
        incident_ref: request
            .incident_ref
            .filter(|value| !value.trim().is_empty()),
        status: QuarantineStatus::Active,
        created_at: now,
        released_at: None,
        release_reason: None,
        revocation: None,
    };
    state.quarantines.push(record.clone());
    append_audit(
        &mut state,
        &request.operator,
        "marketplace_quarantined",
        &id,
        &format!("{:?}: {}", request.target, request.reason.trim()),
    );
    save(store, &state)?;
    Ok(record)
}

pub(crate) fn quarantines(store: &PluginStore) -> Result<Vec<QuarantineRecord>> {
    Ok(load(store)?.quarantines)
}

pub(crate) fn release_quarantine(
    store: &PluginStore,
    quarantine_id: &str,
    operator: &str,
    reason: &str,
) -> Result<QuarantineRecord> {
    validate_actor(operator)?;
    validate_reason("quarantine release reason", reason)?;
    let mut state = load(store)?;
    let record = state
        .quarantines
        .iter_mut()
        .find(|record| record.id == quarantine_id)
        .with_context(|| format!("quarantine '{quarantine_id}' does not exist"))?;
    if record.status != QuarantineStatus::Active {
        anyhow::bail!("quarantine '{quarantine_id}' is not active");
    }
    record.status = QuarantineStatus::Released;
    record.released_at = Some(unix_seconds());
    record.release_reason = Some(reason.trim().to_owned());
    let record = record.clone();
    append_audit(
        &mut state,
        operator,
        "marketplace_quarantine_released",
        quarantine_id,
        reason,
    );
    save(store, &state)?;
    Ok(record)
}

pub(crate) fn package_quarantined(
    store: &PluginStore,
    inspection: &PackageInspection,
) -> Result<Option<QuarantineRecord>> {
    let state = load(store)?;
    let publisher = inspection
        .publisher_key_id
        .as_deref()
        .and_then(|key_id| publisher_for_key(&state, key_id));
    Ok(state
        .quarantines
        .iter()
        .filter(|record| record.status == QuarantineStatus::Active)
        .find(|record| match &record.target {
            QuarantineTarget::Package { package_sha256 } => {
                package_sha256.eq_ignore_ascii_case(&inspection.package_sha256)
            }
            QuarantineTarget::Plugin { plugin_id, version } => {
                plugin_id == &inspection.app_id
                    && version
                        .as_deref()
                        .is_none_or(|version| version == inspection.version)
            }
            QuarantineTarget::ReleaseKey { key_id } => {
                inspection.publisher_key_id.as_ref() == Some(key_id)
            }
            QuarantineTarget::Publisher { publisher_id } => publisher
                .as_ref()
                .is_some_and(|publisher| publisher.id == *publisher_id),
        })
        .cloned())
}

pub(crate) fn revoke_quarantine(
    store: &PluginStore,
    quarantine_id: &str,
    root_key_path: &Path,
    previous: Option<&Path>,
    sequence: u64,
    output: &Path,
    operator: &str,
) -> Result<(QuarantineRecord, CreatedRevocationList)> {
    validate_actor(operator)?;
    let mut state = load(store)?;
    let record = state
        .quarantines
        .iter()
        .find(|record| record.id == quarantine_id)
        .cloned()
        .with_context(|| format!("quarantine '{quarantine_id}' does not exist"))?;
    if record.status != QuarantineStatus::Active {
        anyhow::bail!("quarantine '{quarantine_id}' is not active");
    }
    let (keys, packages) = revocation_targets(store, &state, &record.target)?;
    let created =
        create_revocation_list(root_key_path, previous, sequence, &keys, &packages, output)?;
    let stored = state
        .quarantines
        .iter_mut()
        .find(|record| record.id == quarantine_id)
        .expect("quarantine checked above");
    stored.revocation = Some(QuarantineRevocation {
        sequence: created.sequence,
        path: created.path.clone(),
        keys: created.keys.clone(),
        packages: created.packages.clone(),
        created_at: unix_seconds(),
    });
    let stored = stored.clone();
    append_audit(
        &mut state,
        operator,
        "quarantine_revocations_published",
        quarantine_id,
        &format!(
            "root-signed revocation sequence {} written to {}",
            created.sequence,
            created.path.display()
        ),
    );
    save(store, &state)?;
    Ok((stored, created))
}

fn inspect_verified_package(store: &PluginStore, path: &Path) -> Result<PackageInspection> {
    let inspection = store.inspect(path)?;
    if !inspection.installable() {
        anyhow::bail!("publisher operation requires a trusted package accepted by Steward policy");
    }
    Ok(inspection)
}

fn validate_publisher_request(request: &PublisherRegistrationRequest) -> Result<()> {
    let id = request.id.trim();
    if id.is_empty()
        || id.len() > 128
        || !safe_relative_path(Path::new(id))
        || !id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "._-".contains(character))
    {
        anyhow::bail!("publisher id must contain only ASCII letters, digits, '.', '_', or '-'");
    }
    if request.display_name.trim().is_empty() || request.display_name.len() > 200 {
        anyhow::bail!("publisher display name must be between 1 and 200 bytes");
    }
    if request.contact.trim().is_empty() || request.contact.len() > 320 {
        anyhow::bail!("publisher contact must be between 1 and 320 bytes");
    }
    if request.domains.is_empty() {
        anyhow::bail!("at least one publisher domain is required");
    }
    Ok(())
}

fn validate_publisher_application_request(request: &PublisherApplicationRequest) -> Result<()> {
    validate_publisher_request(&PublisherRegistrationRequest {
        id: request.publisher_id.clone(),
        display_name: request.display_name.clone(),
        contact: request.contact.clone(),
        domains: request.domains.clone(),
    })?;
    PublicKey::from_base64(request.public_key.trim()).context("parse publisher public key")?;
    normalize_app_patterns(request.app_patterns.clone())?;
    Ok(())
}

fn normalize_app_patterns(patterns: Vec<String>) -> Result<Vec<String>> {
    if patterns.is_empty() || patterns.len() > 32 {
        anyhow::bail!("publisher application requires between 1 and 32 app patterns");
    }
    let mut normalized = BTreeSet::new();
    for pattern in patterns {
        let pattern = pattern.trim().to_owned();
        if pattern == "*" {
            anyhow::bail!("a publisher certificate cannot use the global '*' app pattern");
        }
        if let Some(prefix) = pattern.strip_suffix(".*") {
            validate_plugin_id(prefix)?;
        } else {
            if pattern.contains('*') {
                anyhow::bail!(
                    "invalid app pattern '{pattern}'; use an exact id or a trailing '.*'"
                );
            }
            validate_plugin_id(&pattern)?;
        }
        normalized.insert(pattern);
    }
    Ok(normalized.into_iter().collect())
}

fn validate_plugin_id(plugin_id: &str) -> Result<()> {
    let plugin_id = plugin_id.trim();
    if plugin_id.is_empty()
        || plugin_id.len() > 128
        || matches!(plugin_id, "." | "..")
        || !safe_relative_path(Path::new(plugin_id))
        || !plugin_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "._-".contains(character))
    {
        anyhow::bail!("invalid plugin id '{plugin_id}'");
    }
    Ok(())
}

fn normalize_domain(domain: &str) -> Result<String> {
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if domain.is_empty()
        || domain.len() > 253
        || domain.contains(['/', '\\', ':', '@'])
        || domain.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || !label
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-')
        })
    {
        anyhow::bail!("invalid publisher domain '{domain}'");
    }
    Ok(domain)
}

fn domain_challenge(
    application_id: &str,
    publisher_id: &str,
    key_id: &str,
    domain: &str,
) -> String {
    let digest = sha256_text(&format!(
        "steward-publisher-domain-v1\0{application_id}\0{publisher_id}\0{key_id}\0{domain}"
    ));
    format!("steward-verification={digest}")
}

fn sha256_text(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn ensure_application_age(application: &PublisherApplicationRecord) -> Result<()> {
    if unix_seconds().saturating_sub(application.created_at) > PUBLISHER_APPLICATION_MAX_AGE_SECONDS
    {
        anyhow::bail!(
            "publisher application '{}' expired after 30 days",
            application.id
        );
    }
    Ok(())
}

fn validate_certificate_validity(days: u64) -> Result<()> {
    if !(1..=PUBLISHER_CERTIFICATE_MAX_DAYS).contains(&days) {
        anyhow::bail!(
            "certificate validity must be between 1 and {PUBLISHER_CERTIFICATE_MAX_DAYS} days"
        );
    }
    Ok(())
}

fn load_offline_root(store: &PluginStore, root_key_path: &Path) -> Result<SecretKey> {
    let root_path = root_key_path
        .canonicalize()
        .with_context(|| format!("resolve offline root key {}", root_key_path.display()))?;
    let data_dir = store.data_dir().canonicalize().with_context(|| {
        format!(
            "resolve plugin data directory {}",
            store.data_dir().display()
        )
    })?;
    if root_path.starts_with(&data_dir) {
        anyhow::bail!("offline root key must be stored outside the Steward data directory");
    }
    let root_text = std::fs::read_to_string(&root_path)
        .with_context(|| format!("read offline root key {}", root_path.display()))?;
    let root = SecretKey::from_base64(root_text.trim()).context("parse NSH root secret key")?;
    if !store.trust_store()?.roots().contains(&root.public()) {
        anyhow::bail!("offline root key is not one of Steward's configured NSH trust roots");
    }
    Ok(root)
}

fn ensure_certificate_output_is_not_root(root_key_path: &Path, output: &Path) -> Result<()> {
    if output.exists()
        && output
            .canonicalize()
            .with_context(|| format!("resolve certificate output {}", output.display()))?
            == root_key_path
                .canonicalize()
                .with_context(|| format!("resolve offline root key {}", root_key_path.display()))?
    {
        anyhow::bail!("certificate output must not overwrite the offline root key");
    }
    Ok(())
}

fn application_status_name(status: PublisherApplicationStatus) -> &'static str {
    match status {
        PublisherApplicationStatus::PendingVerification => "pending_verification",
        PublisherApplicationStatus::ReadyForReview => "ready_for_review",
        PublisherApplicationStatus::Issued => "issued",
        PublisherApplicationStatus::Rejected => "rejected",
    }
}

fn submission_status_name(status: PublisherSubmissionStatus) -> &'static str {
    match status {
        PublisherSubmissionStatus::AwaitingReview => "awaiting_review",
        PublisherSubmissionStatus::Quarantined => "quarantined",
        PublisherSubmissionStatus::Approved => "approved",
        PublisherSubmissionStatus::Rejected => "rejected",
        PublisherSubmissionStatus::Published => "published",
        PublisherSubmissionStatus::Withdrawn => "withdrawn",
    }
}

fn normalize_domains(domains: Vec<String>) -> Result<Vec<String>> {
    let mut normalized = BTreeSet::new();
    for domain in domains {
        normalized.insert(normalize_domain(&domain)?);
    }
    Ok(normalized.into_iter().collect())
}

fn validate_actor(actor: &str) -> Result<()> {
    if actor.trim().is_empty() || actor.len() > 200 {
        anyhow::bail!("operator identity must be between 1 and 200 bytes");
    }
    Ok(())
}

fn validate_reason(label: &str, reason: &str) -> Result<()> {
    if reason.trim().is_empty() || reason.len() > 2_000 {
        anyhow::bail!("{label} must be between 1 and 2000 bytes");
    }
    Ok(())
}

fn validate_quarantine_target(target: &QuarantineTarget) -> Result<()> {
    match target {
        QuarantineTarget::Package { package_sha256 } => {
            if package_sha256.len() != 64
                || !package_sha256
                    .chars()
                    .all(|character| character.is_ascii_hexdigit())
            {
                anyhow::bail!("package quarantine target requires a full SHA-256 digest");
            }
        }
        QuarantineTarget::Plugin { plugin_id, version } => {
            if plugin_id.trim().is_empty()
                || !safe_relative_path(Path::new(plugin_id))
                || matches!(plugin_id.as_str(), "." | "..")
            {
                anyhow::bail!("plugin quarantine target requires a plugin id");
            }
            if version
                .as_deref()
                .is_some_and(|version| version.trim().is_empty())
            {
                anyhow::bail!("plugin quarantine version cannot be empty");
            }
            if let Some(version) = version {
                Version::parse(version)
                    .with_context(|| format!("invalid quarantine plugin version '{version}'"))?;
            }
        }
        QuarantineTarget::ReleaseKey { key_id } => {
            if key_id.trim().is_empty() {
                anyhow::bail!("release-key quarantine target requires a key id");
            }
        }
        QuarantineTarget::Publisher { publisher_id } => {
            if publisher_id.trim().is_empty() {
                anyhow::bail!("publisher quarantine target requires a publisher id");
            }
        }
    }
    Ok(())
}

fn publisher_for_key<'a>(state: &'a OperationsState, key_id: &str) -> Option<&'a PublisherRecord> {
    state
        .publishers
        .values()
        .find(|publisher| publisher.keys.iter().any(|key| key.key_id == key_id))
}

fn revocation_targets(
    store: &PluginStore,
    state: &OperationsState,
    target: &QuarantineTarget,
) -> Result<(Vec<String>, Vec<String>)> {
    let mut keys = Vec::new();
    let mut packages = Vec::new();
    match target {
        QuarantineTarget::Package { package_sha256 } => {
            packages.push(package_sha256.to_ascii_lowercase());
        }
        QuarantineTarget::Plugin { plugin_id, version } => {
            let index = store.marketplace()?;
            packages.extend(
                index
                    .entries
                    .iter()
                    .filter(|entry| {
                        entry.id == *plugin_id
                            && version
                                .as_deref()
                                .is_none_or(|version| entry.version == version)
                    })
                    .map(|entry| entry.package_sha256.clone()),
            );
            if packages.is_empty() {
                anyhow::bail!(
                    "no marketplace package matches quarantined plugin '{}'",
                    plugin_id
                );
            }
        }
        QuarantineTarget::ReleaseKey { key_id } => keys.push(key_id.clone()),
        QuarantineTarget::Publisher { publisher_id } => {
            let publisher = state
                .publishers
                .get(publisher_id)
                .with_context(|| format!("publisher '{publisher_id}' is not registered"))?;
            keys.extend(publisher.keys.iter().map(|key| key.key_id.clone()));
        }
    }
    keys.sort();
    keys.dedup();
    packages.sort();
    packages.dedup();
    Ok((keys, packages))
}

fn append_audit(
    state: &mut OperationsState,
    actor: &str,
    action: &str,
    subject: &str,
    detail: &str,
) {
    let sequence = state.audit.last().map_or(1, |record| record.sequence + 1);
    let previous_hash = state
        .audit
        .last()
        .map(|record| record.hash.clone())
        .unwrap_or_default();
    let mut record = OperatorAuditRecord {
        sequence,
        recorded_at: unix_seconds(),
        actor: actor.trim().to_owned(),
        action: action.to_owned(),
        subject: subject.to_owned(),
        detail: detail.to_owned(),
        previous_hash,
        hash: String::new(),
    };
    record.hash = audit_hash(&record);
    state.audit.push(record);
}

fn audit_hash(record: &OperatorAuditRecord) -> String {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct AuditPayload<'a> {
        sequence: u64,
        recorded_at: i64,
        actor: &'a str,
        action: &'a str,
        subject: &'a str,
        detail: &'a str,
        previous_hash: &'a str,
    }
    let payload = serde_json::to_vec(&AuditPayload {
        sequence: record.sequence,
        recorded_at: record.recorded_at,
        actor: &record.actor,
        action: &record.action,
        subject: &record.subject,
        detail: &record.detail,
        previous_hash: &record.previous_hash,
    })
    .expect("operator audit payload is serializable");
    format!("{:x}", Sha256::digest(payload))
}

fn load(store: &PluginStore) -> Result<OperationsState> {
    let path = operations_path(store);
    if !path.exists() {
        return Ok(OperationsState::default());
    }
    let mut state: OperationsState = serde_json::from_slice(
        &std::fs::read(&path).with_context(|| format!("read {}", path.display()))?,
    )
    .with_context(|| format!("parse {}", path.display()))?;
    if !(1..=OPERATIONS_SCHEMA_VERSION).contains(&state.schema_version) {
        anyhow::bail!(
            "plugin operations schema {} is unsupported; expected 1 through {}",
            state.schema_version,
            OPERATIONS_SCHEMA_VERSION
        );
    }
    state.schema_version = OPERATIONS_SCHEMA_VERSION;
    validate_state(&state)?;
    let mut previous_hash = "";
    for (index, record) in state.audit.iter().enumerate() {
        if record.sequence != (index as u64).saturating_add(1)
            || record.previous_hash != previous_hash
            || record.hash != audit_hash(record)
        {
            anyhow::bail!(
                "operator audit record {} failed integrity validation",
                index + 1
            );
        }
        previous_hash = &record.hash;
    }
    Ok(state)
}

fn validate_state(state: &OperationsState) -> Result<()> {
    for (publisher_id, publisher) in &state.publishers {
        if publisher.id != *publisher_id
            || publisher.display_name.trim().is_empty()
            || publisher.contact.trim().is_empty()
            || publisher.domains.is_empty()
        {
            anyhow::bail!("publisher '{publisher_id}' has invalid identity metadata");
        }
        let mut keys = BTreeSet::new();
        let mut active_keys = 0;
        for key in &publisher.keys {
            if key.key_id.trim().is_empty() || !keys.insert(key.key_id.as_str()) {
                anyhow::bail!("publisher '{publisher_id}' has an invalid or duplicate release key");
            }
            if key.status == PublisherKeyStatus::Active {
                active_keys += 1;
            }
        }
        if active_keys > 1 {
            anyhow::bail!("publisher '{publisher_id}' has more than one active release key");
        }
        if publisher.status == PublisherStatus::Active && active_keys != 1 {
            anyhow::bail!(
                "active publisher '{publisher_id}' must have exactly one active release key"
            );
        }
    }
    for (application_id, application) in &state.publisher_applications {
        if application.id != *application_id
            || application.publisher_id.trim().is_empty()
            || application.display_name.trim().is_empty()
            || application.contact.trim().is_empty()
            || application.public_key.trim().is_empty()
            || application.key_id.trim().is_empty()
            || application.domains.is_empty()
            || application.app_patterns.is_empty()
        {
            anyhow::bail!("publisher application '{application_id}' has invalid identity metadata");
        }
        let public_key = PublicKey::from_base64(&application.public_key)
            .with_context(|| format!("parse key for publisher application '{application_id}'"))?;
        if public_key.id() != application.key_id {
            anyhow::bail!(
                "publisher application '{application_id}' key id does not match its public key"
            );
        }
        if application.domains.iter().any(|domain| {
            domain.domain.trim().is_empty()
                || domain.dns_txt.trim().is_empty()
                || domain.verified_at.is_some_and(|verified_at| {
                    verified_at < application.created_at || verified_at > application.updated_at
                })
        }) {
            anyhow::bail!(
                "publisher application '{application_id}' contains an invalid domain challenge"
            );
        }
    }
    for (fingerprint, certificate) in &state.publisher_certificates {
        if certificate.fingerprint != *fingerprint
            || fingerprint.len() != 64
            || !fingerprint
                .chars()
                .all(|character| character.is_ascii_hexdigit())
            || certificate.application_id.trim().is_empty()
            || certificate.publisher_id.trim().is_empty()
            || certificate.key_id.trim().is_empty()
            || certificate.app_patterns.is_empty()
            || certificate.domains.is_empty()
            || certificate.not_before >= certificate.not_after
        {
            anyhow::bail!("publisher certificate '{fingerprint}' is invalid");
        }
    }
    for (submission_id, submission) in &state.publisher_submissions {
        if submission.id != *submission_id
            || submission.publisher_id.trim().is_empty()
            || submission.publisher_key_id.trim().is_empty()
            || submission.name.trim().is_empty()
            || submission.package_sha256.len() != 64
            || submission.artifact_sha256.len() != 64
            || !submission
                .package_sha256
                .chars()
                .all(|character| character.is_ascii_hexdigit())
            || !submission
                .artifact_sha256
                .chars()
                .all(|character| character.is_ascii_hexdigit())
            || submission.package_sha256 != submission.admission.package_sha256
            || submission.plugin_id != submission.admission.plugin_id
            || submission.version != submission.admission.version
            || submission.build != submission.admission.build
            || submission.build == 0
        {
            anyhow::bail!("publisher submission '{submission_id}' is invalid");
        }
        validate_plugin_id(&submission.plugin_id)?;
        Version::parse(&submission.version).with_context(|| {
            format!("publisher submission '{submission_id}' has an invalid version")
        })?;
        if submission.status == PublisherSubmissionStatus::Quarantined
            && submission.automatic_blockers.is_empty()
        {
            anyhow::bail!(
                "quarantined publisher submission '{submission_id}' has no recorded blocker"
            );
        }
        if submission.status == PublisherSubmissionStatus::Published
            && submission.published_artifact.as_deref().is_none()
        {
            anyhow::bail!(
                "published publisher submission '{submission_id}' has no marketplace artifact"
            );
        }
        if let Some(artifact) = &submission.published_artifact {
            if !safe_relative_path(Path::new(artifact)) {
                anyhow::bail!(
                    "publisher submission '{submission_id}' has an unsafe marketplace artifact path"
                );
            }
        }
    }
    let mut active_owners = BTreeSet::new();
    for record in &state.plugin_ownership {
        validate_plugin_id(&record.plugin_id)?;
        if record.publisher_id.trim().is_empty() || record.actor.trim().is_empty() {
            anyhow::bail!(
                "plugin ownership record for '{}' has invalid identity metadata",
                record.plugin_id
            );
        }
        if record.status == PluginOwnershipStatus::Active
            && !active_owners.insert(record.plugin_id.as_str())
        {
            anyhow::bail!(
                "plugin id '{}' has more than one active owner",
                record.plugin_id
            );
        }
    }
    let mut open_disputes = BTreeSet::new();
    let mut dispute_ids = BTreeSet::new();
    for dispute in &state.plugin_disputes {
        if dispute.id.trim().is_empty()
            || !dispute_ids.insert(dispute.id.as_str())
            || dispute.plugin_id.trim().is_empty()
            || dispute.claimant_publisher_id.trim().is_empty()
            || dispute.current_publisher_id.trim().is_empty()
            || dispute.reason.trim().is_empty()
            || dispute.operator.trim().is_empty()
            || dispute.claimant_publisher_id == dispute.current_publisher_id
        {
            anyhow::bail!("plugin ownership dispute '{}' is invalid", dispute.id);
        }
        validate_plugin_id(&dispute.plugin_id)?;
        if dispute.status == PluginDisputeStatus::Open
            && !open_disputes.insert(dispute.plugin_id.as_str())
        {
            anyhow::bail!(
                "plugin id '{}' has more than one open ownership dispute",
                dispute.plugin_id
            );
        }
        if dispute.status != PluginDisputeStatus::Open
            && (dispute.resolved_at.is_none() || dispute.resolution_reason.is_none())
        {
            anyhow::bail!(
                "resolved plugin ownership dispute '{}' is missing decision evidence",
                dispute.id
            );
        }
        if dispute.status == PluginDisputeStatus::Resolved && dispute.decision.is_none() {
            anyhow::bail!(
                "resolved plugin ownership dispute '{}' has no decision",
                dispute.id
            );
        }
    }
    let mut quarantines = BTreeSet::new();
    for record in &state.quarantines {
        if record.id.trim().is_empty()
            || !quarantines.insert(record.id.as_str())
            || record.reason.trim().is_empty()
            || record.operator.trim().is_empty()
        {
            anyhow::bail!("plugin operations state contains an invalid quarantine record");
        }
    }
    Ok(())
}

fn save(store: &PluginStore, state: &OperationsState) -> Result<()> {
    atomic_write(
        &operations_path(store),
        &serde_json::to_vec_pretty(state).context("serialize plugin operations state")?,
    )
}

fn operations_path(store: &PluginStore) -> PathBuf {
    store.data_dir().join("plugin-operations.json")
}
