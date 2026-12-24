//! Validated `steward://` plugin links and cross-instance handoff.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result};
use semver::Version;
use steward_plugin_store::{MarketplaceChannel, MarketplaceRequest};
use url::Url;

const MAX_LINK_BYTES: usize = 8192;
const MAX_PENDING_LINKS: usize = 32;
const PENDING_DIRECTORY: &str = "pending-plugin-links";
static NEXT_FILE_ID: AtomicU64 = AtomicU64::new(0);

pub(crate) fn find_argument(args: &[String]) -> Option<&str> {
    args.iter()
        .find(|argument| argument.to_ascii_lowercase().starts_with("steward://"))
        .map(String::as_str)
}

pub(crate) fn parse(value: &str) -> Result<MarketplaceRequest> {
    if value.len() > MAX_LINK_BYTES {
        anyhow::bail!("Steward link exceeds {MAX_LINK_BYTES} bytes");
    }
    let lowercase = value.to_ascii_lowercase();
    if lowercase.contains("/../") || lowercase.contains("/%2e%2e") {
        anyhow::bail!("Steward link must not contain parent path segments");
    }
    let url = Url::parse(value).context("parse Steward link")?;
    if url.scheme() != "steward" || url.host_str() != Some("plugins") {
        anyhow::bail!("unsupported Steward link; expected steward://plugins/<plugin-id>");
    }
    if url.username() != "" || url.password().is_some() || url.port().is_some() {
        anyhow::bail!("Steward link must not contain credentials or a port");
    }
    let mut segments = url.path_segments().context("Steward link has no path")?;
    let plugin_id = segments.next().context("Steward link has no plugin id")?;
    if plugin_id.is_empty() || segments.next().is_some() {
        anyhow::bail!("Steward link must name exactly one plugin id");
    }
    if !valid_plugin_id(plugin_id) {
        anyhow::bail!("invalid plugin id in Steward link");
    }

    let mut seen = BTreeSet::new();
    let mut version = None;
    let mut build = None;
    let mut channel = MarketplaceChannel::Stable;
    for (key, value) in url.query_pairs() {
        if !seen.insert(key.to_string()) {
            anyhow::bail!("duplicate '{key}' query parameter in Steward link");
        }
        match key.as_ref() {
            "channel" => {
                channel = value
                    .parse()
                    .map_err(|error: String| anyhow::anyhow!(error))?;
            }
            "version" => {
                Version::parse(&value).context("parse plugin version in Steward link")?;
                version = Some(value.into_owned());
            }
            "build" => {
                let parsed = value
                    .parse::<u64>()
                    .context("parse plugin build in Steward link")?;
                if parsed == 0 {
                    anyhow::bail!("plugin build in Steward link must be positive");
                }
                build = Some(parsed);
            }
            other => anyhow::bail!("unsupported Steward link parameter '{other}'"),
        }
    }
    if build.is_some() && version.is_none() {
        anyhow::bail!("Steward link build parameter requires version");
    }

    Ok(MarketplaceRequest {
        plugin_id: plugin_id.to_owned(),
        version,
        build,
        channel,
    })
}

pub(crate) fn enqueue(data_dir: &Path, link: &str) -> Result<()> {
    parse(link).context("validate plugin link before queuing")?;
    let directory = data_dir.join(PENDING_DIRECTORY);
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("create {}", directory.display()))?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_FILE_ID.fetch_add(1, Ordering::Relaxed);
    let stem = format!("{timestamp:032}-{:010}-{sequence:010}", std::process::id());
    let temporary = directory.join(format!(".{stem}.tmp"));
    let destination = directory.join(format!("{stem}.uri"));
    std::fs::write(&temporary, link.as_bytes())
        .with_context(|| format!("write {}", temporary.display()))?;
    std::fs::rename(&temporary, &destination).with_context(|| {
        let _ = std::fs::remove_file(&temporary);
        format!("commit {}", destination.display())
    })
}

pub(crate) fn take_pending(data_dir: &Path) -> Vec<MarketplaceRequest> {
    let directory = data_dir.join(PENDING_DIRECTORY);
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    let mut files = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("uri"))
        .collect::<Vec<_>>();
    files.sort();

    files
        .into_iter()
        .take(MAX_PENDING_LINKS)
        .filter_map(|path| {
            let bytes = std::fs::read(&path).ok();
            let _ = std::fs::remove_file(path);
            let bytes = bytes?;
            if bytes.len() > MAX_LINK_BYTES {
                return None;
            }
            let link = std::str::from_utf8(&bytes).ok()?;
            parse(link).ok()
        })
        .collect()
}

fn valid_plugin_id(value: &str) -> bool {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    value.len() >= 2
        && value.len() <= 128
        && first.is_ascii_alphanumeric()
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "steward-deep-link-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ))
    }

    #[test]
    fn parses_a_pinned_plugin_link() {
        let request =
            parse("steward://plugins/it.aspirin.calendar?version=0.3.0&build=3&channel=stable")
                .unwrap();
        assert_eq!(request.plugin_id, "it.aspirin.calendar");
        assert_eq!(request.version.as_deref(), Some("0.3.0"));
        assert_eq!(request.build, Some(3));
        assert_eq!(request.channel, MarketplaceChannel::Stable);
    }

    #[test]
    fn rejects_unsupported_or_unpinned_links() {
        assert!(parse("https://example.test/plugins/it.aspirin.calendar").is_err());
        assert!(parse("steward://plugins/../secret").is_err());
        assert!(parse("steward://plugins/it.aspirin.calendar?build=3").is_err());
        assert!(parse("steward://plugins/it.aspirin.calendar?download=https://evil.test").is_err());
    }

    #[test]
    fn queues_links_for_the_primary_instance() {
        let root = temp_dir("queue");
        let link = "steward://plugins/it.aspirin.calendar?channel=stable";
        enqueue(&root, link).unwrap();
        let pending = take_pending(&root);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].plugin_id, "it.aspirin.calendar");
        assert!(take_pending(&root).is_empty());
        std::fs::remove_dir_all(root).ok();
    }
}
