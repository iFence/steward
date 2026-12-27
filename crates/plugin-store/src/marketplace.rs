use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context as _, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use steward_plugin_contract::CapabilityDescriptor;

use crate::admission::{self, PUBLIC_ADMISSION_POLICY_VERSION};
use crate::archive::sha256_file;
use crate::operations;
use crate::remote_marketplace;
use crate::PackageInspection;
use crate::{
    atomic_write, safe_relative_path, unix_seconds, PluginStore, MARKETPLACE_SCHEMA_VERSION,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceEntry {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub version: String,
    pub build: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub command_count: usize,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub min_host_version: Option<String>,
    #[serde(default)]
    pub source: MarketplaceSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default)]
    pub artifact_size: u64,
    #[serde(default)]
    pub capabilities: Vec<CapabilityDescriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_reason: Option<String>,
    pub artifact: String,
    pub artifact_sha256: String,
    pub package_sha256: String,
    pub publisher_key_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher_id: Option<String>,
    pub review_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission_policy_version: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission: Option<admission::AdmissionReview>,
}

impl MarketplaceEntry {
    pub fn catalog_channel(&self) -> MarketplaceChannel {
        match self.channel.as_deref() {
            Some("preview") => MarketplaceChannel::Preview,
            _ => MarketplaceChannel::Stable,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MarketplaceSource {
    #[default]
    Local,
    Remote,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum MarketplaceChannel {
    #[default]
    Stable,
    Preview,
}

impl MarketplaceChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Preview => "preview",
        }
    }
}

impl FromStr for MarketplaceChannel {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "stable" => Ok(Self::Stable),
            "preview" => Ok(Self::Preview),
            other => Err(format!(
                "unsupported marketplace channel '{other}'; expected stable or preview"
            )),
        }
    }
}

/// A deterministic marketplace lookup. An omitted version selects the newest
/// matching entry in the requested channel; supplying both version and build
/// pins the exact release a catalog or website showed to the user.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceRequest {
    pub plugin_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<u64>,
    #[serde(default)]
    pub channel: MarketplaceChannel,
}

impl MarketplaceRequest {
    pub fn new(plugin_id: impl Into<String>) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            version: None,
            build: None,
            channel: MarketplaceChannel::Stable,
        }
    }

    pub fn exact(
        plugin_id: impl Into<String>,
        version: impl Into<String>,
        build: u64,
        channel: MarketplaceChannel,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            version: Some(version.into()),
            build: Some(build),
            channel,
        }
    }
}

impl From<&MarketplaceEntry> for MarketplaceRequest {
    fn from(entry: &MarketplaceEntry) -> Self {
        Self::exact(
            entry.id.clone(),
            entry.version.clone(),
            entry.build,
            entry.catalog_channel(),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MarketplacePublisher {
    pub key_id: String,
    pub package_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceIndex {
    pub schema_version: u16,
    pub generated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_source: Option<String>,
    pub publishers: Vec<MarketplacePublisher>,
    pub entries: Vec<MarketplaceEntry>,
}

impl Default for MarketplaceIndex {
    fn default() -> Self {
        Self {
            schema_version: MARKETPLACE_SCHEMA_VERSION,
            generated_at: 0,
            remote_source: None,
            publishers: Vec::new(),
            entries: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceSyncReport {
    pub index_path: PathBuf,
    pub public_admission: bool,
    pub packages_scanned: usize,
    pub entries: usize,
    pub errors: Vec<String>,
}

pub(crate) fn index_path(root: &Path) -> PathBuf {
    root.join("index.json")
}

pub(crate) fn read_index(root: &Path) -> Result<MarketplaceIndex> {
    let path = index_path(root);
    if !path.exists() {
        return Ok(MarketplaceIndex::default());
    }
    let mut index: MarketplaceIndex = serde_json::from_slice(
        &std::fs::read(&path).with_context(|| format!("read {}", path.display()))?,
    )
    .with_context(|| format!("parse {}", path.display()))?;
    if index.schema_version != MARKETPLACE_SCHEMA_VERSION {
        anyhow::bail!(
            "marketplace schema {} is unsupported; expected {}",
            index.schema_version,
            MARKETPLACE_SCHEMA_VERSION
        );
    }
    for entry in &index.entries {
        let artifact = Path::new(&entry.artifact);
        if !safe_relative_path(artifact) {
            anyhow::bail!(
                "marketplace entry '{}' has an unsafe artifact path",
                entry.id
            );
        }
    }
    index
        .entries
        .retain(|entry| !crate::is_retired_plugin_id(&entry.id));
    let mut publisher_counts = BTreeMap::<String, usize>::new();
    for entry in &index.entries {
        if !entry.publisher_key_id.is_empty() {
            *publisher_counts
                .entry(entry.publisher_key_id.clone())
                .or_default() += 1;
        }
    }
    index.publishers = publisher_counts
        .into_iter()
        .map(|(key_id, package_count)| MarketplacePublisher {
            key_id,
            package_count,
        })
        .collect();
    Ok(index)
}

pub(crate) fn sync(store: &PluginStore, public_admission: bool) -> Result<MarketplaceSyncReport> {
    let previous = read_index(store.marketplace_dir())?;
    let remote_source = previous.remote_source.clone();
    let packages_dir = store.marketplace_dir().join("packages");
    std::fs::create_dir_all(&packages_dir)
        .with_context(|| format!("create {}", packages_dir.display()))?;
    let mut errors = Vec::new();
    let mut candidates = BTreeMap::<(String, String), (MarketplaceEntry, PackageInspection)>::new();
    let mut publishers = BTreeSet::new();
    let mut scanned = 0;
    let entries = std::fs::read_dir(&packages_dir)
        .with_context(|| format!("read {}", packages_dir.display()))?;
    for entry in entries {
        let path = entry?.path();
        if !path.is_file()
            || !path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("zip"))
        {
            continue;
        }
        scanned += 1;
        let inspection = match store.inspect(&path) {
            Ok(inspection) => inspection,
            Err(error) => {
                errors.push(format!("{}: {error:#}", path.display()));
                continue;
            }
        };
        if crate::is_retired_plugin_id(&inspection.app_id) {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        if !inspection.installable() {
            errors.push(format!(
                "{}: package is not structurally trusted and policy-checkable ({})",
                path.display(),
                inspection
                    .policy
                    .errors
                    .iter()
                    .chain(inspection.trust_error.iter())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
            continue;
        }
        if public_admission {
            let review = admission::review(&inspection);
            if !review.accepted {
                errors.push(format!(
                    "{}: public admission rejected the package ({})",
                    path.display(),
                    review
                        .checks
                        .iter()
                        .filter(|check| !check.passed)
                        .map(|check| format!("{}: {}", check.code, check.detail))
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
                continue;
            }
            let publisher_key_id = inspection.publisher_key_id.as_deref().unwrap_or_default();
            if operations::authorized_publisher_for_plugin(
                store,
                publisher_key_id,
                &inspection.app_id,
            )?
            .is_none()
            {
                errors.push(format!(
                    "{}: public marketplace publisher key '{}' is not registered and active, or is not authorized for plugin '{}'",
                    path.display(),
                    publisher_key_id,
                    inspection.app_id
                ));
                continue;
            }
            if let Some(quarantine) = operations::package_quarantined(store, &inspection)? {
                errors.push(format!(
                    "{}: package is quarantined by '{}' ({})",
                    path.display(),
                    quarantine.id,
                    quarantine.reason
                ));
                continue;
            }
        }
        let file_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .context("marketplace package filename is not UTF-8")?;
        let display = path
            .strip_prefix(store.marketplace_dir())
            .context("marketplace package escaped its directory")?
            .to_string_lossy()
            .replace('\\', "/");
        let publisher_key_id = inspection.publisher_key_id.clone().unwrap_or_default();
        let publisher_id = if public_admission {
            operations::authorized_publisher_for_plugin(
                store,
                &publisher_key_id,
                &inspection.app_id,
            )?
            .map(|publisher| publisher.id)
        } else {
            None
        };
        let candidate = MarketplaceEntry {
            id: inspection.app_id.clone(),
            name: inspection.name.clone(),
            author: inspection.manifest.author.clone(),
            version: inspection.version.clone(),
            build: inspection.build,
            icon: inspection.manifest.icon.clone(),
            command_count: inspection.manifest.commands.len(),
            description: String::new(),
            categories: Vec::new(),
            min_host_version: inspection.manifest.min_host_version.clone(),
            source: MarketplaceSource::Local,
            download_url: None,
            source_url: None,
            homepage: None,
            changelog_url: None,
            license: None,
            artifact_size: std::fs::metadata(&path)
                .map(|metadata| metadata.len())
                .unwrap_or_default(),
            capabilities: inspection.declared_capabilities.clone(),
            published_at: None,
            channel: None,
            revoked: false,
            revoked_reason: None,
            artifact: display,
            artifact_sha256: sha256_file(&path)?,
            package_sha256: inspection.package_sha256.clone(),
            publisher_key_id: publisher_key_id.clone(),
            publisher_id,
            review_required: !public_admission && !inspection.policy.warnings.is_empty(),
            admission_policy_version: public_admission.then_some(PUBLIC_ADMISSION_POLICY_VERSION),
            admission: public_admission.then(|| admission::review(&inspection)),
        };
        let key = (candidate.id.clone(), candidate.version.clone());
        if let Some(existing) = candidates.get(&key) {
            if existing.0.package_sha256 != candidate.package_sha256 {
                errors.push(format!(
                    "{}: duplicate plugin {} {} with a different package hash",
                    file_name, candidate.id, candidate.version
                ));
                continue;
            }
        }
        publishers.insert(publisher_key_id);
        candidates.insert(key, (candidate, inspection));
    }

    if public_admission {
        let keys = candidates.keys().cloned().collect::<Vec<_>>();
        for key in keys {
            let current = candidates
                .get(&key)
                .expect("marketplace candidate key exists");
            let previous = candidates
                .iter()
                .filter(|(candidate_key, (entry, inspection))| {
                    candidate_key.0 == key.0
                        && entry
                            .admission
                            .as_ref()
                            .is_some_and(|review| review.accepted)
                        && inspection.version != current.1.version
                        && compare_versions(&inspection.version, &current.1.version)
                            == std::cmp::Ordering::Less
                })
                .max_by(|(_, (left_entry, _)), (_, (right_entry, _))| {
                    compare_versions(&left_entry.version, &right_entry.version)
                })
                .map(|(_, (_, inspection))| inspection.clone());
            if let Some(previous) = previous.as_ref() {
                let candidate = candidates.get_mut(&key).expect("candidate exists");
                candidate.0.admission = Some(admission::review_with_previous(
                    &candidate.1,
                    Some(previous),
                ));
            }
        }
    }

    let local_entries = candidates
        .into_values()
        .map(|(entry, _)| entry)
        .collect::<Vec<_>>();
    let mut merged = BTreeMap::new();
    for entry in previous
        .entries
        .into_iter()
        .filter(|entry| entry.source == MarketplaceSource::Remote)
    {
        merged.insert(
            (entry.id.clone(), entry.version.clone(), entry.build),
            entry,
        );
    }
    for entry in local_entries {
        merged.insert(
            (entry.id.clone(), entry.version.clone(), entry.build),
            entry,
        );
    }
    let mut entries = merged.into_values().collect::<Vec<_>>();
    entries.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| compare_versions(&right.version, &left.version))
            .then_with(|| right.build.cmp(&left.build))
    });
    let index = MarketplaceIndex {
        schema_version: MARKETPLACE_SCHEMA_VERSION,
        generated_at: unix_seconds(),
        remote_source,
        publishers: publishers
            .into_iter()
            .map(|key_id| MarketplacePublisher {
                package_count: entries
                    .iter()
                    .filter(|entry| entry.publisher_key_id == key_id)
                    .count(),
                key_id,
            })
            .collect(),
        entries: entries.clone(),
    };
    let index_path = index_path(store.marketplace_dir());
    atomic_write(
        &index_path,
        &serde_json::to_vec_pretty(&index).context("serialize marketplace index")?,
    )?;
    Ok(MarketplaceSyncReport {
        index_path,
        public_admission,
        packages_scanned: scanned,
        entries: entries.len(),
        errors,
    })
}

pub(crate) fn resolve(
    store: &PluginStore,
    request: &MarketplaceRequest,
) -> Result<(PathBuf, MarketplaceEntry)> {
    if request.build.is_some() && request.version.is_none() {
        anyhow::bail!("an exact marketplace build requires a version");
    }
    let index = read_index(store.marketplace_dir())?;
    let entry = select_entry(&index.entries, request)?;
    if entry.revoked {
        anyhow::bail!(
            "plugin '{}' is no longer available: {}",
            entry.id,
            entry
                .revoked_reason
                .as_deref()
                .unwrap_or("removed from the marketplace")
        );
    }
    let artifact = store.marketplace_dir().join(&entry.artifact);
    if !artifact.is_file() {
        if entry.source == MarketplaceSource::Remote {
            remote_marketplace::download_entry(store, &entry)?;
        } else {
            anyhow::bail!("marketplace artifact is missing: {}", artifact.display());
        }
    }
    if sha256_file(&artifact)? != entry.artifact_sha256 {
        if entry.source == MarketplaceSource::Remote {
            remote_marketplace::download_entry(store, &entry)?;
        }
        if sha256_file(&artifact)? != entry.artifact_sha256 {
            anyhow::bail!(
                "marketplace artifact hash does not match its index entry: {}",
                artifact.display()
            );
        }
    }
    if entry.admission_policy_version.is_some() {
        let inspection = store.inspect(&artifact)?;
        let key_id = inspection.publisher_key_id.as_deref().unwrap_or_default();
        if operations::authorized_publisher_for_plugin(store, key_id, &entry.id)?.is_none() {
            anyhow::bail!(
                "public marketplace publisher key '{key_id}' is not registered and active, or is not authorized for plugin '{}'",
                entry.id
            );
        }
        if let Some(quarantine) = operations::package_quarantined(store, &inspection)? {
            anyhow::bail!(
                "public marketplace package is quarantined by '{}' ({})",
                quarantine.id,
                quarantine.reason
            );
        }
    }
    Ok((artifact, entry))
}

fn select_entry(
    entries: &[MarketplaceEntry],
    request: &MarketplaceRequest,
) -> Result<MarketplaceEntry> {
    entries
        .iter()
        .filter(|entry| entry.id == request.plugin_id && entry.catalog_channel() == request.channel)
        .filter(|entry| {
            request
                .version
                .as_ref()
                .is_none_or(|version| entry.version == *version)
        })
        .filter(|entry| request.build.is_none_or(|build| entry.build == build))
        .max_by(|left, right| {
            compare_versions(&left.version, &right.version)
                .then_with(|| left.build.cmp(&right.build))
        })
        .cloned()
        .with_context(|| {
            let version = request
                .version
                .as_deref()
                .map(|version| {
                    request
                        .build
                        .map(|build| format!(" version {version} build {build}"))
                        .unwrap_or_else(|| format!(" version {version}"))
                })
                .unwrap_or_default();
            format!(
                "plugin '{}'{version} is not in the local marketplace {} channel",
                request.plugin_id,
                request.channel.as_str()
            )
        })
}

fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    match (Version::parse(left), Version::parse(right)) {
        (Ok(left), Ok(right)) => left.cmp(&right),
        _ => left.cmp(right),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, version: &str, build: u64, channel: &str) -> MarketplaceEntry {
        MarketplaceEntry {
            id: id.into(),
            name: id.into(),
            author: None,
            version: version.into(),
            build,
            icon: None,
            command_count: 0,
            description: String::new(),
            categories: Vec::new(),
            min_host_version: None,
            source: MarketplaceSource::Remote,
            download_url: None,
            source_url: None,
            homepage: None,
            changelog_url: None,
            license: None,
            artifact_size: 0,
            capabilities: Vec::new(),
            published_at: None,
            channel: Some(channel.into()),
            revoked: false,
            revoked_reason: None,
            artifact: String::new(),
            artifact_sha256: String::new(),
            package_sha256: String::new(),
            publisher_key_id: String::new(),
            publisher_id: None,
            review_required: false,
            admission_policy_version: None,
            admission: None,
        }
    }

    #[test]
    fn selection_honors_channel_and_exact_release() {
        let entries = vec![
            entry("com.example.tool", "1.0.0", 10, "stable"),
            entry("com.example.tool", "2.0.0", 20, "stable"),
            entry("com.example.tool", "3.0.0", 30, "preview"),
        ];

        let stable = select_entry(&entries, &MarketplaceRequest::new("com.example.tool")).unwrap();
        assert_eq!((stable.version.as_str(), stable.build), ("2.0.0", 20));

        let preview = select_entry(
            &entries,
            &MarketplaceRequest {
                plugin_id: "com.example.tool".into(),
                version: None,
                build: None,
                channel: MarketplaceChannel::Preview,
            },
        )
        .unwrap();
        assert_eq!((preview.version.as_str(), preview.build), ("3.0.0", 30));

        let exact =
            MarketplaceRequest::exact("com.example.tool", "1.0.0", 10, MarketplaceChannel::Stable);
        let selected = select_entry(&entries, &exact).unwrap();
        assert_eq!((selected.version.as_str(), selected.build), ("1.0.0", 10));
    }

    #[test]
    fn selection_rejects_incomplete_or_mismatched_exact_release() {
        let entries = vec![entry("com.example.tool", "2.0.0", 20, "stable")];

        assert!(
            select_entry(
                &entries,
                &MarketplaceRequest::exact(
                    "com.example.tool",
                    "2.0.0",
                    21,
                    MarketplaceChannel::Stable,
                ),
            )
            .is_err()
        );

        assert!(select_entry(
            &entries,
            &MarketplaceRequest::exact(
                "com.example.tool",
                "2.0.0",
                20,
                MarketplaceChannel::Preview,
            ),
        )
        .is_err());
    }
}
