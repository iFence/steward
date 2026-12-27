//! Static remote marketplace catalog fetching, caching, and package download.

use std::{
    collections::BTreeMap,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use steward_plugin_contract::CapabilityDescriptor;
use ureq::ResponseExt as _;
use url::Url;

use crate::archive::sha256_file;
use crate::catalog_signature::{self, MAX_SIGNATURE_BYTES};
use crate::{
    atomic_write, unique_suffix, unix_seconds, MarketplaceEntry, MarketplaceIndex,
    MarketplacePublisher, MarketplaceSource, PluginStore, MARKETPLACE_SCHEMA_VERSION,
    MAX_PACKAGE_BYTES,
};

const REMOTE_CATALOG_SCHEMA_VERSION: u16 = 1;
const MAX_CATALOG_BYTES: u64 = 4 * 1024 * 1024;
const MAX_CATALOG_ENTRIES: usize = 4_096;
const CATALOG_FILE: &str = "remote-catalog.json";
const SIGNATURE_FILE: &str = "remote-catalog.json.sig";
const CACHE_METADATA_FILE: &str = "remote-catalog.meta.json";
const USER_AGENT: &str = concat!("Steward/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteMarketplaceSyncReport {
    pub source_url: String,
    pub fetched: bool,
    pub not_modified: bool,
    pub entries: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteCatalog {
    schema_version: u16,
    #[serde(default)]
    generated_at: String,
    #[serde(default)]
    sequence: u64,
    #[serde(default)]
    channel: Option<String>,
    entries: Vec<RemoteCatalogEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteCatalogEntry {
    id: String,
    name: String,
    #[serde(default)]
    author: Option<String>,
    version: String,
    build: u64,
    #[serde(default)]
    description: String,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    command_count: usize,
    #[serde(default)]
    min_host_version: Option<String>,
    #[serde(default)]
    artifact_url: Option<String>,
    #[serde(default)]
    artifact_sha256: Option<String>,
    #[serde(default)]
    artifact_size: u64,
    #[serde(default)]
    package_sha256: Option<String>,
    #[serde(default)]
    publisher_key_id: Option<String>,
    #[serde(default)]
    publisher_id: Option<String>,
    #[serde(default)]
    capabilities: Vec<CapabilityDescriptor>,
    #[serde(default)]
    source_url: Option<String>,
    #[serde(default)]
    homepage: Option<String>,
    #[serde(default)]
    changelog_url: Option<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    revoked: bool,
    #[serde(default)]
    revoked_reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheMetadata {
    source_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_modified: Option<String>,
    fetched_at: i64,
    catalog_sha256: String,
    #[serde(default)]
    catalog_sequence: u64,
    #[serde(default)]
    source_sequences: BTreeMap<String, u64>,
}

struct FetchedCatalog {
    bytes: Vec<u8>,
    signature: Option<Vec<u8>>,
    metadata: CacheMetadata,
    fetched: bool,
    not_modified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CachedCatalogStatus {
    Verified,
    MissingSignature,
}

pub(crate) fn sync(store: &PluginStore) -> Result<RemoteMarketplaceSyncReport> {
    let sources = store.remote_marketplace_urls();
    if sources.is_empty() {
        anyhow::bail!("remote marketplace URLs are not configured");
    }

    let mut failures = Vec::with_capacity(sources.len());
    for source_url in sources {
        match sync_from_source(store, source_url) {
            Ok(report) => return Ok(report),
            Err(error) => failures.push(format!("{source_url}: {error:#}")),
        }
    }
    anyhow::bail!(
        "all remote marketplace sources failed:\n{}",
        failures.join("\n")
    )
}

fn sync_from_source(store: &PluginStore, source_url: &str) -> Result<RemoteMarketplaceSyncReport> {
    let mut fetched = fetch_catalog(store, source_url)?;
    let trust_roots = store.catalog_trust_roots();
    if !trust_roots.is_empty() {
        let signature = fetch_catalog_signature(source_url)?;
        catalog_signature::verify(&fetched.bytes, &signature, trust_roots)
            .with_context(|| format!("verify marketplace catalog from {source_url}"))?;
        fetched.signature = Some(signature);
    }
    let catalog: RemoteCatalog =
        serde_json::from_slice(&fetched.bytes).context("parse remote marketplace catalog")?;
    let sequence = catalog.sequence;
    let metadata_path = store.marketplace_dir().join(CACHE_METADATA_FILE);
    let previous_metadata = read_metadata(&metadata_path);
    let same_source_metadata = previous_metadata
        .as_ref()
        .filter(|metadata| metadata.source_url == source_url);
    // Sequence numbers are scoped to one catalog source. The CDN and the
    // GitHub fallback use independent sequences, while `sourceSequences`
    // keeps each source's high-water mark across failovers.
    let previous_sequence = same_source_metadata
        .map(|metadata| metadata.catalog_sequence)
        .unwrap_or_default()
        .max(
            previous_metadata
                .as_ref()
                .and_then(|metadata| metadata.source_sequences.get(source_url).copied())
                .unwrap_or_default(),
        );
    if sequence < previous_sequence {
        anyhow::bail!(
            "marketplace catalog sequence {} from {} is older than cached sequence {}",
            sequence,
            source_url,
            previous_sequence
        );
    }
    if fetched.fetched
        && sequence > 0
        && sequence == previous_sequence
        && same_source_metadata
            .is_some_and(|metadata| metadata.catalog_sha256 != fetched.metadata.catalog_sha256)
    {
        anyhow::bail!("marketplace catalog bytes changed without advancing sequence {sequence}");
    }
    let entries = catalog
        .into_entries(source_url)?
        .into_iter()
        .filter(|entry| !crate::is_retired_plugin_id(&entry.id))
        .collect::<Vec<_>>();
    let source_changed = previous_metadata
        .as_ref()
        .is_none_or(|metadata| metadata.source_url != source_url);
    let mut source_sequences = previous_metadata
        .as_ref()
        .map(|metadata| metadata.source_sequences.clone())
        .unwrap_or_default();
    if let Some(metadata) = previous_metadata.as_ref() {
        source_sequences
            .entry(metadata.source_url.clone())
            .and_modify(|known| *known = (*known).max(metadata.catalog_sequence))
            .or_insert(metadata.catalog_sequence);
    }
    source_sequences.insert(source_url.to_owned(), sequence);
    fetched.metadata.catalog_sequence = sequence;
    fetched.metadata.source_sequences = source_sequences;
    if let Some(signature) = fetched.signature.as_deref() {
        atomic_write(&store.marketplace_dir().join(SIGNATURE_FILE), signature)?;
    }
    if fetched.fetched || previous_sequence != sequence || source_changed {
        atomic_write(&store.marketplace_dir().join(CATALOG_FILE), &fetched.bytes)?;
        atomic_write(
            &metadata_path,
            &serde_json::to_vec_pretty(&fetched.metadata)
                .context("serialize marketplace cache metadata")?,
        )?;
    }
    let previous = crate::marketplace::read_index(store.marketplace_dir())?;

    let mut merged = BTreeMap::new();
    for entry in &entries {
        merged.insert(
            (entry.id.clone(), entry.version.clone(), entry.build),
            entry.clone(),
        );
    }
    for entry in previous
        .entries
        .into_iter()
        .filter(|entry| entry.source == MarketplaceSource::Local)
    {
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

    let mut publisher_counts = BTreeMap::<String, usize>::new();
    for entry in &entries {
        if !entry.publisher_key_id.is_empty() {
            *publisher_counts
                .entry(entry.publisher_key_id.clone())
                .or_default() += 1;
        }
    }
    let index = MarketplaceIndex {
        schema_version: MARKETPLACE_SCHEMA_VERSION,
        generated_at: fetched.metadata.fetched_at,
        remote_source: Some(source_url.to_owned()),
        publishers: publisher_counts
            .into_iter()
            .map(|(key_id, package_count)| MarketplacePublisher {
                key_id,
                package_count,
            })
            .collect(),
        entries,
    };
    atomic_write(
        &crate::marketplace::index_path(store.marketplace_dir()),
        &serde_json::to_vec_pretty(&index).context("serialize merged marketplace index")?,
    )?;

    Ok(RemoteMarketplaceSyncReport {
        source_url: source_url.to_owned(),
        fetched: fetched.fetched,
        not_modified: fetched.not_modified,
        entries: index.entries.len(),
    })
}

pub(crate) fn validate_cached_catalog(store: &PluginStore) -> Result<CachedCatalogStatus> {
    let trust_roots = store.catalog_trust_roots();
    if trust_roots.is_empty() {
        return Ok(CachedCatalogStatus::Verified);
    }
    let catalog_path = store.marketplace_dir().join(CATALOG_FILE);
    if !catalog_path.exists() {
        return Ok(CachedCatalogStatus::Verified);
    }
    let signature_path = store.marketplace_dir().join(SIGNATURE_FILE);
    let signature = match std::fs::read(&signature_path) {
        Ok(signature) => signature,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // Catalog and signature writes are paired, but earlier builds and
            // interrupted upgrades could leave the catalog behind. Treat this
            // as an unavailable cache and let the next sync repair both files.
            return Ok(CachedCatalogStatus::MissingSignature);
        }
        Err(error) => {
            return Err(error).with_context(|| {
                format!("read cached catalog signature {}", signature_path.display())
            });
        }
    };
    let catalog = std::fs::read(&catalog_path)
        .with_context(|| format!("read cached catalog {}", catalog_path.display()))?;
    catalog_signature::verify(&catalog, &signature, trust_roots)
        .context("verify cached remote marketplace catalog")?;
    Ok(CachedCatalogStatus::Verified)
}

pub(crate) fn download_entry(store: &PluginStore, entry: &MarketplaceEntry) -> Result<PathBuf> {
    let download_url = entry
        .download_url
        .as_deref()
        .context("remote marketplace entry has no download URL")?;
    let url = validate_remote_url(download_url).context("validate marketplace package URL")?;
    let destination = store.marketplace_dir().join(&entry.artifact);
    if destination.is_file() && sha256_file(&destination)? == entry.artifact_sha256 {
        return Ok(destination);
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }

    let agent = http_agent();
    let mut response = agent
        .get(url.as_str())
        .header("Accept", "application/zip")
        .header("User-Agent", USER_AGENT)
        .call()
        .with_context(|| format!("download marketplace package from {url}"))?;
    if response.status() != 200 {
        anyhow::bail!(
            "marketplace package request returned HTTP {}",
            response.status()
        );
    }
    validate_remote_url(response.get_uri().to_string().as_str())
        .context("validate redirected marketplace package URL")?;
    if let Some(length) = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
    {
        if length > MAX_PACKAGE_BYTES {
            anyhow::bail!("marketplace package exceeds the {MAX_PACKAGE_BYTES} byte limit");
        }
        if entry.artifact_size != 0 && length != entry.artifact_size {
            anyhow::bail!(
                "marketplace package length {length} does not match catalog size {}",
                entry.artifact_size
            );
        }
    }

    let temporary = destination.with_extension(format!("zip.tmp-{}", unique_suffix()));
    let mut file = std::fs::File::create(&temporary)
        .with_context(|| format!("create {}", temporary.display()))?;
    let mut hasher = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    let mut reader = response.body_mut().as_reader();
    loop {
        let read = reader
            .read(&mut buffer)
            .with_context(|| format!("read marketplace package from {url}"))?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > MAX_PACKAGE_BYTES {
            drop(file);
            let _ = std::fs::remove_file(&temporary);
            anyhow::bail!("marketplace package exceeds the {MAX_PACKAGE_BYTES} byte limit");
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .with_context(|| format!("write {}", temporary.display()))?;
    }
    file.flush()
        .with_context(|| format!("flush {}", temporary.display()))?;
    drop(file);

    if entry.artifact_size != 0 && total != entry.artifact_size {
        let _ = std::fs::remove_file(&temporary);
        anyhow::bail!(
            "marketplace package length {total} does not match catalog size {}",
            entry.artifact_size
        );
    }
    let actual_sha256 = format!("{:x}", hasher.finalize());
    if !actual_sha256.eq_ignore_ascii_case(&entry.artifact_sha256) {
        let _ = std::fs::remove_file(&temporary);
        anyhow::bail!(
            "marketplace package SHA-256 {actual_sha256} does not match catalog hash {}",
            entry.artifact_sha256
        );
    }
    if destination.exists() {
        std::fs::remove_file(&destination)
            .with_context(|| format!("replace {}", destination.display()))?;
    }
    std::fs::rename(&temporary, &destination)
        .with_context(|| format!("commit {}", destination.display()))?;
    Ok(destination)
}

impl RemoteCatalog {
    fn into_entries(self, source_url: &str) -> Result<Vec<MarketplaceEntry>> {
        if self.schema_version != REMOTE_CATALOG_SCHEMA_VERSION {
            anyhow::bail!(
                "remote marketplace schema {} is unsupported; expected {REMOTE_CATALOG_SCHEMA_VERSION}",
                self.schema_version
            );
        }
        if self.generated_at.trim().is_empty() {
            anyhow::bail!("remote marketplace catalog has no generatedAt");
        }
        if self.entries.len() > MAX_CATALOG_ENTRIES {
            anyhow::bail!(
                "remote marketplace catalog has {} entries; maximum is {MAX_CATALOG_ENTRIES}",
                self.entries.len()
            );
        }
        let catalog_channel = self
            .channel
            .as_deref()
            .map(validate_channel)
            .transpose()?
            .unwrap_or("stable");
        let base = validate_remote_url(source_url).context("validate marketplace source URL")?;
        let mut entries = Vec::with_capacity(self.entries.len());
        let mut seen = BTreeMap::<(String, String, u64), String>::new();

        for raw in self.entries {
            validate_plugin_id(&raw.id)?;
            Version::parse(&raw.version)
                .with_context(|| format!("parse version for marketplace entry '{}'", raw.id))?;
            if raw.name.trim().is_empty() {
                anyhow::bail!("marketplace entry '{}' has no name", raw.id);
            }
            if raw.build == 0 {
                anyhow::bail!("marketplace entry '{}' has a zero build number", raw.id);
            }
            if raw.categories.len() > 8 {
                anyhow::bail!("marketplace entry '{}' has more than 8 categories", raw.id);
            }
            if raw.icon.as_ref().is_some_and(|icon| icon.len() > 64 * 1024) {
                anyhow::bail!("marketplace entry '{}' icon exceeds 64 KiB", raw.id);
            }
            if raw
                .icon
                .as_deref()
                .is_some_and(|icon| !icon.trim_start().starts_with("<svg"))
            {
                anyhow::bail!("marketplace entry '{}' icon must be inline SVG", raw.id);
            }
            for (label, value) in [
                ("sourceUrl", raw.source_url.as_deref()),
                ("homepage", raw.homepage.as_deref()),
                ("changelogUrl", raw.changelog_url.as_deref()),
            ] {
                if let Some(value) = value {
                    validate_info_url(value)
                        .with_context(|| format!("validate {label} for '{}'", raw.id))?;
                }
            }
            if raw
                .capabilities
                .iter()
                .any(|capability| capability.legacy_wildcard)
            {
                anyhow::bail!(
                    "marketplace entry '{}' declares a migration-only wildcard capability",
                    raw.id
                );
            }
            if let Some(min_host_version) = raw.min_host_version.as_deref() {
                Version::parse(min_host_version).with_context(|| {
                    format!("parse minHostVersion for marketplace entry '{}'", raw.id)
                })?;
            } else if !raw.revoked {
                anyhow::bail!("marketplace entry '{}' has no minHostVersion", raw.id);
            }
            let channel = raw
                .channel
                .as_deref()
                .map(validate_channel)
                .transpose()?
                .unwrap_or(catalog_channel);

            let (artifact_url, artifact_sha256, artifact_size) = if raw.revoked {
                (None, String::new(), 0)
            } else {
                let artifact_url = raw
                    .artifact_url
                    .as_deref()
                    .context("published marketplace entry has no artifactUrl")?;
                let artifact_url = base
                    .join(artifact_url)
                    .context("resolve marketplace artifact URL")?;
                let artifact_url =
                    validate_remote_url(artifact_url.as_str()).context("validate artifact URL")?;
                let artifact_sha256 = raw
                    .artifact_sha256
                    .as_deref()
                    .context("published marketplace entry has no artifactSha256")?;
                validate_sha256(artifact_sha256)?;
                if raw.artifact_size == 0 {
                    anyhow::bail!("marketplace entry '{}' has no artifactSize", raw.id);
                }
                if raw.artifact_size > MAX_PACKAGE_BYTES {
                    anyhow::bail!(
                        "marketplace entry '{}' package exceeds the {MAX_PACKAGE_BYTES} byte limit",
                        raw.id
                    );
                }
                (
                    Some(artifact_url.to_string()),
                    artifact_sha256.to_ascii_lowercase(),
                    raw.artifact_size,
                )
            };
            if let Some(package_sha256) = raw.package_sha256.as_deref() {
                validate_sha256(package_sha256)?;
            } else if !raw.revoked {
                anyhow::bail!("marketplace entry '{}' has no packageSha256", raw.id);
            }
            if !raw.revoked
                && raw
                    .publisher_key_id
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty())
            {
                anyhow::bail!("marketplace entry '{}' has no publisherKeyId", raw.id);
            }
            if !raw.revoked
                && raw
                    .published_at
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty())
            {
                anyhow::bail!("marketplace entry '{}' has no publishedAt", raw.id);
            }

            let key = (raw.id.clone(), raw.version.clone(), raw.build);
            if let Some(previous_sha256) = seen.insert(key, artifact_sha256.clone()) {
                if previous_sha256 != artifact_sha256 {
                    anyhow::bail!(
                        "marketplace entry '{}' {} build {} appears with different hashes",
                        raw.id,
                        raw.version,
                        raw.build
                    );
                }
            }
            let artifact = format!(
                "remote/{}/{}-{}.zip",
                raw.id,
                raw.build,
                raw.version.replace('+', "_")
            );
            entries.push(MarketplaceEntry {
                id: raw.id,
                name: raw.name,
                author: raw.author,
                version: raw.version,
                build: raw.build,
                icon: raw.icon,
                command_count: raw.command_count,
                description: raw.description,
                categories: raw.categories,
                min_host_version: raw.min_host_version,
                source: MarketplaceSource::Remote,
                download_url: artifact_url,
                source_url: raw.source_url,
                homepage: raw.homepage,
                changelog_url: raw.changelog_url,
                license: raw.license,
                artifact_size,
                capabilities: raw.capabilities,
                published_at: raw.published_at,
                channel: Some(channel.into()),
                revoked: raw.revoked,
                revoked_reason: raw.revoked_reason,
                artifact,
                artifact_sha256,
                package_sha256: raw.package_sha256.unwrap_or_default(),
                publisher_key_id: raw.publisher_key_id.unwrap_or_default(),
                publisher_id: raw.publisher_id,
                review_required: false,
                admission_policy_version: None,
                admission: None,
            });
        }
        Ok(entries)
    }
}

fn fetch_catalog(store: &PluginStore, source_url: &str) -> Result<FetchedCatalog> {
    let source = validate_remote_url(source_url).context("validate marketplace source URL")?;
    let catalog_path = store.marketplace_dir().join(CATALOG_FILE);
    let metadata_path = store.marketplace_dir().join(CACHE_METADATA_FILE);
    let cached_metadata = read_metadata(&metadata_path);
    let cached_bytes = std::fs::read(&catalog_path).ok();
    let cached_sha256 = cached_bytes
        .as_ref()
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
        .unwrap_or_default();

    let agent = http_agent();
    let mut request = agent
        .get(source.as_str())
        .header("Accept", "application/json")
        .header("User-Agent", USER_AGENT);
    if let Some(metadata) = cached_metadata
        .as_ref()
        .filter(|metadata| metadata.source_url == source.as_str())
    {
        if let Some(etag) = metadata.etag.as_deref() {
            request = request.header("If-None-Match", etag);
        }
        if let Some(last_modified) = metadata.last_modified.as_deref() {
            request = request.header("If-Modified-Since", last_modified);
        }
    }

    let mut response = match request.call() {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(304)) => {
            return cached_catalog(
                cached_bytes,
                cached_metadata,
                source.as_str(),
                cached_sha256,
            );
        }
        Err(error) => {
            return Err(error)
                .with_context(|| format!("request marketplace catalog from {source}"));
        }
    };
    if response.status() == 304 {
        return cached_catalog(
            cached_bytes,
            cached_metadata,
            source.as_str(),
            cached_sha256,
        );
    }
    if response.status() != 200 {
        anyhow::bail!(
            "marketplace catalog request returned HTTP {}",
            response.status()
        );
    }
    validate_remote_url(response.get_uri().to_string().as_str())
        .context("validate redirected marketplace catalog URL")?;
    if let Some(length) = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
    {
        if length > MAX_CATALOG_BYTES {
            anyhow::bail!("marketplace catalog exceeds the {MAX_CATALOG_BYTES} byte limit");
        }
    }
    let etag = response
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let last_modified = response
        .headers()
        .get("last-modified")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_CATALOG_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("read marketplace catalog from {source}"))?;
    if bytes.len() as u64 > MAX_CATALOG_BYTES {
        anyhow::bail!("marketplace catalog exceeds the {MAX_CATALOG_BYTES} byte limit");
    }
    let catalog_sha256 = format!("{:x}", Sha256::digest(&bytes));
    let metadata = CacheMetadata {
        source_url: source.to_string(),
        etag,
        last_modified,
        fetched_at: unix_seconds(),
        catalog_sha256,
        catalog_sequence: 0,
        source_sequences: BTreeMap::new(),
    };
    Ok(FetchedCatalog {
        bytes,
        signature: None,
        metadata,
        fetched: true,
        not_modified: false,
    })
}

fn fetch_catalog_signature(source_url: &str) -> Result<Vec<u8>> {
    let mut signature_url =
        validate_remote_url(source_url).context("validate marketplace signature source URL")?;
    signature_url.set_path(&format!("{}.sig", signature_url.path()));
    signature_url.set_query(None);
    signature_url.set_fragment(None);

    let agent = http_agent();
    let mut response = agent
        .get(signature_url.as_str())
        .header("Accept", "application/json")
        .header("User-Agent", USER_AGENT)
        .call()
        .with_context(|| format!("request marketplace signature from {signature_url}"))?;
    if response.status() != 200 {
        anyhow::bail!(
            "marketplace signature request returned HTTP {}",
            response.status()
        );
    }
    validate_remote_url(response.get_uri().to_string().as_str())
        .context("validate redirected marketplace signature URL")?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_SIGNATURE_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("read marketplace signature from {signature_url}"))?;
    if bytes.len() as u64 > MAX_SIGNATURE_BYTES {
        anyhow::bail!("marketplace signature exceeds the {MAX_SIGNATURE_BYTES} byte limit");
    }
    Ok(bytes)
}

fn cached_catalog(
    cached_bytes: Option<Vec<u8>>,
    cached_metadata: Option<CacheMetadata>,
    source_url: &str,
    cached_sha256: String,
) -> Result<FetchedCatalog> {
    let bytes = cached_bytes.context("marketplace returned 304 but no cached catalog exists")?;
    let metadata = cached_metadata
        .filter(|metadata| {
            metadata.source_url == source_url && metadata.catalog_sha256 == cached_sha256
        })
        .context("marketplace returned 304 but its cached metadata is missing or stale")?;
    Ok(FetchedCatalog {
        bytes,
        signature: None,
        metadata,
        fetched: false,
        not_modified: true,
    })
}

fn read_metadata(path: &Path) -> Option<CacheMetadata> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(30)))
        .max_redirects(5)
        .build()
        .into()
}

fn validate_remote_url(value: &str) -> Result<Url> {
    let url = Url::parse(value).context("parse URL")?;
    let loopback = url
        .host_str()
        .is_some_and(|host| matches!(host, "127.0.0.1" | "::1" | "localhost"));
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        anyhow::bail!("URL must use HTTPS (HTTP is accepted only for loopback tests)");
    }
    if !url.username().is_empty() || url.password().is_some() {
        anyhow::bail!("URL must not contain embedded credentials");
    }
    Ok(url)
}

fn validate_info_url(value: &str) -> Result<()> {
    let url = Url::parse(value).context("parse URL")?;
    if !matches!(url.scheme(), "https" | "http") {
        anyhow::bail!("URL must use HTTP or HTTPS");
    }
    if !url.username().is_empty() || url.password().is_some() {
        anyhow::bail!("URL must not contain embedded credentials");
    }
    Ok(())
}

fn validate_channel(value: &str) -> Result<&str> {
    match value.trim() {
        "stable" => Ok("stable"),
        "preview" => Ok("preview"),
        other => anyhow::bail!("unsupported marketplace channel {other:?}"),
    }
}

fn validate_plugin_id(value: &str) -> Result<()> {
    if value.len() < 2
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        || value.starts_with('.')
        || value.ends_with('.')
        || value.contains("..")
    {
        anyhow::bail!("invalid marketplace plugin ID {value:?}");
    }
    Ok(())
}

fn validate_sha256(value: &str) -> Result<()> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        anyhow::bail!("invalid SHA-256 {value:?}");
    }
    Ok(())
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
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    use ed25519_dalek::{Signer as _, SigningKey};
    use std::io::{BufRead as _, BufReader};
    use std::net::TcpListener;

    fn read_request(stream: &mut std::net::TcpStream) -> String {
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

    fn write_response(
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

    fn sign_catalog(catalog: &[u8]) -> (String, Vec<u8>) {
        let signing_key = SigningKey::from_bytes(&[21; 32]);
        let public = signing_key.verifying_key().to_bytes();
        let root = BASE64.encode(public);
        let key_id = Sha256::digest(public)[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let mut message = b"steward-plugin-catalog-v1\0".to_vec();
        message.extend_from_slice(catalog);
        let signature = signing_key.sign(&message).to_bytes();
        let document = serde_json::json!({
            "schemaVersion": 1,
            "signatures": [{
                "keyId": key_id,
                "signature": BASE64.encode(signature),
            }]
        });
        (root, serde_json::to_vec(&document).unwrap())
    }

    #[test]
    fn catalog_rejects_unknown_schema_and_unsafe_artifacts() {
        let source = "https://plugins.example.test/catalog.json";
        let unknown_schema = RemoteCatalog {
            schema_version: 2,
            generated_at: "2026-11-28T00:00:00Z".into(),
            sequence: 1,
            channel: Some("stable".into()),
            entries: Vec::new(),
        };
        assert!(unknown_schema.into_entries(source).is_err());

        let unsafe_artifact = RemoteCatalog {
            schema_version: 1,
            generated_at: "2026-11-28T00:00:00Z".into(),
            sequence: 1,
            channel: Some("stable".into()),
            entries: vec![RemoteCatalogEntry {
                id: "com.example.test".into(),
                name: "Test".into(),
                author: None,
                version: "1.0.0".into(),
                build: 1,
                description: String::new(),
                categories: Vec::new(),
                icon: None,
                command_count: 1,
                min_host_version: Some("1.1.0".into()),
                artifact_url: Some("http://example.com/plugin.zip".into()),
                artifact_sha256: Some("a".repeat(64)),
                artifact_size: 1,
                package_sha256: None,
                publisher_key_id: Some("publisher".into()),
                publisher_id: None,
                capabilities: Vec::new(),
                source_url: None,
                homepage: None,
                changelog_url: None,
                license: None,
                channel: None,
                published_at: None,
                revoked: false,
                revoked_reason: None,
            }],
        };
        assert!(unsafe_artifact.into_entries(source).is_err());
    }

    #[test]
    fn revoked_entries_do_not_require_artifacts() {
        let catalog = RemoteCatalog {
            schema_version: 1,
            generated_at: "2026-11-28T00:00:00Z".into(),
            sequence: 1,
            channel: Some("stable".into()),
            entries: vec![RemoteCatalogEntry {
                id: "com.example.test".into(),
                name: "Test".into(),
                author: None,
                version: "1.0.0".into(),
                build: 1,
                description: String::new(),
                categories: Vec::new(),
                icon: None,
                command_count: 1,
                min_host_version: Some("1.1.0".into()),
                artifact_url: None,
                artifact_sha256: None,
                artifact_size: 0,
                package_sha256: None,
                publisher_key_id: None,
                publisher_id: None,
                capabilities: Vec::new(),
                source_url: None,
                homepage: None,
                changelog_url: None,
                license: None,
                channel: None,
                published_at: None,
                revoked: true,
                revoked_reason: Some("security".into()),
            }],
        };
        let entries = catalog
            .into_entries("https://plugins.example.test/catalog.json")
            .unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].revoked);
        assert!(entries[0].download_url.is_none());
    }

    #[test]
    fn remote_urls_require_https_except_loopback() {
        assert!(validate_remote_url("https://plugins.example.test/catalog.json").is_ok());
        assert!(validate_remote_url("http://127.0.0.1:8080/catalog.json").is_ok());
        assert!(validate_remote_url("http://plugins.example.test/catalog.json").is_err());
        assert!(
            validate_remote_url("https://user:pass@plugins.example.test/catalog.json").is_err()
        );
    }

    #[test]
    fn sha256_validation_is_strict() {
        assert!(validate_sha256(&"a".repeat(64)).is_ok());
        assert!(validate_sha256(&"g".repeat(64)).is_err());
        assert!(validate_sha256("abc").is_err());
    }

    #[test]
    fn signed_catalog_sidecar_is_required_when_trust_roots_are_configured() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let catalog = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "generatedAt": "2026-12-25T00:00:00Z",
            "sequence": 1,
            "channel": "stable",
            "entries": []
        }))
        .unwrap();
        let (root, signature) = sign_catalog(&catalog);
        let server = std::thread::spawn(move || {
            for include_signature in [true, false] {
                let (mut stream, _) = listener.accept().unwrap();
                let request = read_request(&mut stream);
                assert!(request.starts_with("GET /catalog.json "));
                write_response(&mut stream, "200 OK", "application/json", None, &catalog);

                let (mut stream, _) = listener.accept().unwrap();
                let request = read_request(&mut stream);
                assert!(request.starts_with("GET /catalog.json.sig "));
                if include_signature {
                    write_response(&mut stream, "200 OK", "application/json", None, &signature);
                } else {
                    write_response(&mut stream, "404 Not Found", "text/plain", None, b"");
                }
            }
        });

        let valid_root = std::env::temp_dir().join(format!(
            "steward-signed-marketplace-{}-{}",
            std::process::id(),
            crate::unique_suffix()
        ));
        let valid_store = PluginStore::open(
            crate::PluginStoreConfig::new(
                valid_root.join("data"),
                valid_root.join("data").join("plugins"),
                Vec::new(),
            )
            .with_remote_marketplace_url(Some(format!("http://{address}/catalog.json")))
            .with_catalog_trust_roots(vec![root.clone()]),
        )
        .unwrap();
        assert!(valid_store.sync_remote_marketplace().is_ok());
        assert!(valid_store.marketplace().is_ok());

        let cached_catalog = valid_store.marketplace_dir().join(CATALOG_FILE);
        let cached_signature = valid_store.marketplace_dir().join(SIGNATURE_FILE);
        let signature = std::fs::read(&cached_signature).unwrap();
        std::fs::remove_file(&cached_signature).unwrap();
        assert!(
            valid_store.marketplace().unwrap().remote_source.is_none(),
            "the unsigned cached catalog must stay hidden"
        );
        std::fs::write(&cached_signature, signature).unwrap();

        let mut cached_bytes = std::fs::read(&cached_catalog).unwrap();
        cached_bytes.push(b' ');
        std::fs::write(&cached_catalog, cached_bytes).unwrap();
        assert!(valid_store.marketplace().is_err());

        let invalid_root = std::env::temp_dir().join(format!(
            "steward-unsigned-marketplace-{}-{}",
            std::process::id(),
            crate::unique_suffix()
        ));
        let invalid_store = PluginStore::open(
            crate::PluginStoreConfig::new(
                invalid_root.join("data"),
                invalid_root.join("data").join("plugins"),
                Vec::new(),
            )
            .with_remote_marketplace_url(Some(format!("http://{address}/catalog.json")))
            .with_catalog_trust_roots(vec![root]),
        )
        .unwrap();
        let error = invalid_store.sync_remote_marketplace().unwrap_err();
        assert!(format!("{error:#}").contains("marketplace signature"));

        server.join().unwrap();
        std::fs::remove_dir_all(valid_root).ok();
        std::fs::remove_dir_all(invalid_root).ok();
    }

    #[test]
    fn missing_signature_cache_is_hidden_and_repaired_by_sync() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let catalog = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "generatedAt": "2026-12-26T00:00:00Z",
            "sequence": 1,
            "channel": "stable",
            "entries": []
        }))
        .unwrap();
        let (root, signature) = sign_catalog(&catalog);
        let server = std::thread::spawn(move || {
            for not_modified in [false, true] {
                let (mut stream, _) = listener.accept().unwrap();
                let request = read_request(&mut stream);
                assert!(request.starts_with("GET /catalog.json "));
                if not_modified {
                    write_response(
                        &mut stream,
                        "304 Not Modified",
                        "application/json",
                        Some("\"catalog-v1\""),
                        &[],
                    );
                } else {
                    write_response(
                        &mut stream,
                        "200 OK",
                        "application/json",
                        Some("\"catalog-v1\""),
                        &catalog,
                    );
                }

                let (mut stream, _) = listener.accept().unwrap();
                let request = read_request(&mut stream);
                assert!(request.starts_with("GET /catalog.json.sig "));
                write_response(&mut stream, "200 OK", "application/json", None, &signature);
            }
        });

        let temp = std::env::temp_dir().join(format!(
            "steward-marketplace-signature-repair-{}-{}",
            std::process::id(),
            crate::unique_suffix()
        ));
        std::fs::create_dir_all(&temp).unwrap();
        let store = PluginStore::open(
            crate::PluginStoreConfig::new(
                temp.join("data"),
                temp.join("data").join("plugins"),
                Vec::new(),
            )
            .with_catalog_trust_roots(vec![root])
            .with_remote_marketplace_url(Some(format!("http://{address}/catalog.json"))),
        )
        .unwrap();

        let first = store.sync_remote_marketplace().unwrap();
        assert!(first.fetched);
        assert!(store.marketplace().unwrap().remote_source.is_some());
        let signature_path = store.marketplace_dir().join(SIGNATURE_FILE);
        std::fs::remove_file(&signature_path).unwrap();
        assert!(
            store.marketplace().unwrap().remote_source.is_none(),
            "missing signatures must hide cached remote entries"
        );

        let repaired = store.sync_remote_marketplace().unwrap();
        assert!(repaired.not_modified);
        assert!(signature_path.is_file());
        assert!(store.marketplace().unwrap().remote_source.is_some());

        server.join().unwrap();
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn static_catalog_caches_downloads_and_revalidates_with_etag() {
        let artifact = b"signed plugin zip bytes";
        let artifact_sha256 = format!("{:x}", Sha256::digest(artifact));
        let package_sha256 = format!("{:x}", Sha256::digest(b"signed package"));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let catalog = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "generatedAt": "2026-11-28T00:00:00Z",
            "sequence": 1,
            "channel": "stable",
            "entries": [{
                "id": "com.example.remote",
                "name": "Remote Test",
                "author": "Example",
                "version": "1.2.3",
                "build": 7,
                "description": "Remote marketplace test entry",
                "categories": ["developer"],
                "minHostVersion": "1.1.0",
                "artifactUrl": format!("http://{address}/plugin.zip"),
                "artifactSha256": artifact_sha256,
                "artifactSize": artifact.len(),
                "packageSha256": package_sha256,
                "publisherKeyId": "SHA256:test-publisher",
                "capabilities": [],
                "channel": "stable",
                "publishedAt": "2026-11-28T00:00:00Z",
                "revoked": false
            }]
        }))
        .unwrap();
        let server_catalog = catalog.clone();
        let rollback_catalog = serde_json::to_vec(&{
            let mut value: serde_json::Value = serde_json::from_slice(&catalog).unwrap();
            value["sequence"] = serde_json::json!(0);
            value
        })
        .unwrap();
        let changed_catalog = serde_json::to_vec(&{
            let mut value: serde_json::Value = serde_json::from_slice(&catalog).unwrap();
            value["generatedAt"] = serde_json::json!("2026-12-23T00:00:00Z");
            value
        })
        .unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /catalog.json "));
            write_response(
                &mut stream,
                "200 OK",
                "application/json",
                Some("\"catalog-v1\""),
                &server_catalog,
            );

            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /plugin.zip "));
            write_response(&mut stream, "200 OK", "application/zip", None, artifact);

            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /catalog.json "));
            assert!(request
                .to_ascii_lowercase()
                .contains("if-none-match: \"catalog-v1\""));
            write_response(
                &mut stream,
                "304 Not Modified",
                "application/json",
                None,
                &[],
            );

            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /catalog.json "));
            write_response(
                &mut stream,
                "200 OK",
                "application/json",
                Some("\"catalog-v0\""),
                &rollback_catalog,
            );

            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /catalog.json "));
            write_response(
                &mut stream,
                "200 OK",
                "application/json",
                Some("\"catalog-v1-changed\""),
                &changed_catalog,
            );
        });

        let root = std::env::temp_dir().join(format!(
            "steward-remote-marketplace-{}-{}",
            std::process::id(),
            crate::unique_suffix()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = PluginStore::open(
            crate::PluginStoreConfig::new(
                root.join("data"),
                root.join("data").join("plugins"),
                Vec::new(),
            )
            .with_catalog_trust_roots(Vec::new())
            .with_remote_marketplace_url(Some(format!("http://{address}/catalog.json"))),
        )
        .unwrap();

        let first = store.sync_remote_marketplace().unwrap();
        assert!(first.fetched);
        assert!(!first.not_modified);
        assert_eq!(first.entries, 1);
        let index = store.marketplace().unwrap();
        let expected_source = format!("http://{address}/catalog.json");
        assert_eq!(
            index.remote_source.as_deref(),
            Some(expected_source.as_str())
        );
        let entry = index
            .entries
            .iter()
            .find(|entry| entry.id == "com.example.remote")
            .unwrap();
        assert_eq!(entry.source, MarketplaceSource::Remote);
        assert_eq!(entry.description, "Remote marketplace test entry");
        assert_eq!(entry.min_host_version.as_deref(), Some("1.1.0"));

        let downloaded = download_entry(&store, entry).unwrap();
        assert_eq!(std::fs::read(downloaded).unwrap(), artifact);

        let second = store.sync_remote_marketplace().unwrap();
        assert!(!second.fetched);
        assert!(second.not_modified);
        let rollback = store.sync_remote_marketplace().unwrap_err();
        assert!(format!("{rollback:#}").contains("older than cached sequence"));
        let changed = store.sync_remote_marketplace().unwrap_err();
        assert!(format!("{changed:#}").contains("changed without advancing sequence"));
        assert_eq!(store.marketplace().unwrap().entries.len(), 1);
        server.join().unwrap();
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn catalog_sync_falls_back_to_the_next_source() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let catalog = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "generatedAt": "2026-12-24T00:00:00Z",
            "sequence": 7,
            "channel": "stable",
            "entries": [{
                "id": "com.example.remote",
                "name": "Remote Test",
                "version": "1.2.3",
                "build": 7,
                "minHostVersion": "1.1.0",
                "artifactUrl": "https://plugins.example.test/plugin.zip",
                "artifactSha256": "a".repeat(64),
                "artifactSize": 8,
                "packageSha256": "b".repeat(64),
                "publisherKeyId": "SHA256:test-publisher",
                "capabilities": [],
                "channel": "stable",
                "publishedAt": "2026-12-24T00:00:00Z",
                "revoked": false
            }]
        }))
        .unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /primary/catalog.json "));
            write_response(
                &mut stream,
                "503 Service Unavailable",
                "text/plain",
                None,
                b"unavailable",
            );

            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /fallback/catalog.json "));
            write_response(&mut stream, "200 OK", "application/json", None, &catalog);
        });

        let root = std::env::temp_dir().join(format!(
            "steward-remote-marketplace-fallback-{}-{}",
            std::process::id(),
            crate::unique_suffix()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let primary = format!("http://{address}/primary/catalog.json");
        let fallback = format!("http://{address}/fallback/catalog.json");
        let store = PluginStore::open(
            crate::PluginStoreConfig::new(
                root.join("data"),
                root.join("data").join("plugins"),
                Vec::new(),
            )
            .with_catalog_trust_roots(Vec::new())
            .with_remote_marketplace_urls(vec![primary.clone(), fallback.clone()]),
        )
        .unwrap();
        let marketplace_dir = store.marketplace_dir();
        std::fs::create_dir_all(marketplace_dir).unwrap();
        std::fs::write(
            marketplace_dir.join(CACHE_METADATA_FILE),
            serde_json::to_vec(&serde_json::json!({
                "sourceUrl": primary,
                "fetchedAt": 1,
                "catalogSha256": "",
                "catalogSequence": 9_999u64
            }))
            .unwrap(),
        )
        .unwrap();

        let report = store.sync_remote_marketplace().unwrap();
        assert_eq!(report.source_url, fallback);
        assert!(report.fetched);
        assert_eq!(
            store.marketplace().unwrap().remote_source,
            Some(report.source_url)
        );
        server.join().unwrap();
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn catalog_sequences_are_scoped_to_their_sources() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let catalog = |sequence| {
            serde_json::to_vec(&serde_json::json!({
                "schemaVersion": 1,
                "generatedAt": "2026-12-24T00:00:00Z",
                "sequence": sequence,
                "channel": "stable",
                "entries": [{
                    "id": "com.example.remote",
                    "name": "Remote Test",
                    "version": "1.2.3",
                    "build": 7,
                    "minHostVersion": "1.1.0",
                    "artifactUrl": "https://plugins.example.test/plugin.zip",
                    "artifactSha256": "a".repeat(64),
                    "artifactSize": 8,
                    "packageSha256": "b".repeat(64),
                    "publisherKeyId": "SHA256:test-publisher",
                    "capabilities": [],
                    "channel": "stable",
                    "publishedAt": "2026-12-24T00:00:00Z",
                    "revoked": false
                }]
            }))
            .unwrap()
        };
        let newer = catalog(3);
        let older = catalog(2);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /primary/catalog.json "));
            write_response(&mut stream, "200 OK", "application/json", None, &newer);

            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            assert!(request.starts_with("GET /fallback/catalog.json "));
            write_response(&mut stream, "200 OK", "application/json", None, &older);
        });

        let root = std::env::temp_dir().join(format!(
            "steward-remote-marketplace-rollback-{}-{}",
            std::process::id(),
            crate::unique_suffix()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let data_dir = root.join("data");
        let plugins_dir = data_dir.join("plugins");
        let primary = format!("http://{address}/primary/catalog.json");
        let fallback = format!("http://{address}/fallback/catalog.json");
        let primary_store = PluginStore::open(
            crate::PluginStoreConfig::new(data_dir.clone(), plugins_dir.clone(), Vec::new())
                .with_catalog_trust_roots(Vec::new())
                .with_remote_marketplace_urls(vec![primary.clone()]),
        )
        .unwrap();
        primary_store.sync_remote_marketplace().unwrap();
        drop(primary_store);

        let fallback_store = PluginStore::open(
            crate::PluginStoreConfig::new(data_dir, plugins_dir, Vec::new())
                .with_catalog_trust_roots(Vec::new())
                .with_remote_marketplace_urls(vec![fallback.clone()]),
        )
        .unwrap();
        let report = fallback_store.sync_remote_marketplace().unwrap();
        assert_eq!(report.source_url, fallback);
        assert_eq!(
            fallback_store.marketplace().unwrap().remote_source,
            Some(report.source_url)
        );
        let metadata = read_metadata(&fallback_store.marketplace_dir().join(CACHE_METADATA_FILE))
            .expect("fallback metadata");
        assert_eq!(metadata.source_sequences.get(&primary), Some(&3));
        assert_eq!(metadata.source_sequences.get(&fallback), Some(&2));
        server.join().unwrap();
        std::fs::remove_dir_all(root).ok();
    }
}
