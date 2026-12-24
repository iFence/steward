use std::collections::BTreeSet;

use steward_plugin_store::{MarketplaceChannel, MarketplaceEntry, MarketplaceRequest};

use crate::launcher_model::{FeatureId, LauncherSection, RowAction};

use super::{row, SearchContribution, SearchSource};

const MAX_MARKETPLACE_RESULTS: usize = 16;

pub(crate) struct MarketplacePluginSource<'a> {
    pub entries: &'a [MarketplaceEntry],
    pub installed: &'a BTreeSet<String>,
    pub label: &'a str,
}

impl SearchSource for MarketplacePluginSource<'_> {
    fn contribute(&mut self, query: &str) -> SearchContribution {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return SearchContribution::default();
        }
        let mut contribution = SearchContribution::default();
        let mut entries = self
            .entries
            .iter()
            .filter(|entry| {
                entry.catalog_channel() == MarketplaceChannel::Stable
                    && !entry.revoked
                    && !self.installed.contains(&entry.id)
            })
            .filter(|entry| entry_matches(entry, &query))
            .collect::<Vec<_>>();
        entries.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| right.version.cmp(&left.version))
        });

        for entry in entries.into_iter().take(MAX_MARKETPLACE_RESULTS) {
            contribution.push(
                FeatureId::Plugin,
                LauncherSection::Plugins,
                row(
                    format!(
                        "marketplace:{}:{}:{}:{}",
                        entry.id,
                        entry.version,
                        entry.build,
                        entry.channel.as_deref().unwrap_or("stable")
                    ),
                    entry.name.clone(),
                    format!("{} · v{}", self.label, entry.version),
                    entry
                        .icon
                        .clone()
                        .or_else(|| Some(crate::icons::owned(crate::icons::PLUGIN))),
                ),
                RowAction::InstallPlugin(MarketplaceRequest::from(entry)),
            );
        }
        contribution
    }
}

fn entry_matches(entry: &MarketplaceEntry, query: &str) -> bool {
    entry.id.to_lowercase().contains(query)
        || entry.name.to_lowercase().contains(query)
        || entry.description.to_lowercase().contains(query)
        || entry
            .author
            .as_deref()
            .is_some_and(|author| author.to_lowercase().contains(query))
        || entry
            .categories
            .iter()
            .any(|category| category.to_lowercase().contains(query))
}

#[cfg(test)]
mod tests {
    use super::*;
    use steward_plugin_store::MarketplaceSource;

    fn entry(id: &str, name: &str, version: &str, build: u64) -> MarketplaceEntry {
        MarketplaceEntry {
            id: id.into(),
            name: name.into(),
            author: None,
            version: version.into(),
            build,
            icon: None,
            command_count: 1,
            description: "Search notes".into(),
            categories: vec!["productivity".into()],
            min_host_version: Some("1.1.0".into()),
            source: MarketplaceSource::Remote,
            download_url: Some("https://example.test/plugin.zip".into()),
            source_url: None,
            homepage: None,
            changelog_url: None,
            license: Some("MIT".into()),
            artifact_size: 1,
            capabilities: Vec::new(),
            published_at: None,
            channel: Some("stable".into()),
            revoked: false,
            revoked_reason: None,
            artifact: "plugin.zip".into(),
            artifact_sha256: "a".repeat(64),
            package_sha256: "b".repeat(64),
            publisher_key_id: "SHA256:test".into(),
            publisher_id: Some("steward-team".into()),
            review_required: false,
            admission_policy_version: Some(1),
            admission: None,
        }
    }

    #[test]
    fn marketplace_results_install_an_exact_release() {
        let entry = entry("it.aspirin.calendar", "Calendar", "0.3.0", 3);
        let installed = BTreeSet::new();
        let mut source = MarketplacePluginSource {
            entries: std::slice::from_ref(&entry),
            installed: &installed,
            label: "Plugin Marketplace",
        };

        let contribution = source.contribute("calendar");
        let item = contribution.items.first().unwrap();
        assert_eq!(item.title, "Calendar");
        assert!(matches!(
            &item.action,
            RowAction::InstallPlugin(request)
                if request
                    == &MarketplaceRequest::exact(
                        "it.aspirin.calendar",
                        "0.3.0",
                        3,
                        MarketplaceChannel::Stable,
                    )
        ));
    }

    #[test]
    fn installed_plugins_are_not_offered_for_download() {
        let entry = entry("it.aspirin.calendar", "Calendar", "0.3.0", 3);
        let installed = BTreeSet::from(["it.aspirin.calendar".to_owned()]);
        let mut source = MarketplacePluginSource {
            entries: std::slice::from_ref(&entry),
            installed: &installed,
            label: "Plugin Marketplace",
        };
        assert!(source.contribute("calendar").items.is_empty());
    }
}
