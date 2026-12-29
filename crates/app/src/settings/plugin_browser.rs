//! Installed-plugin browser and marketplace summary rendering.

use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_plugins(
    port: PluginManagementPort,
    snapshot: PluginManagementSnapshot,
    developer_diagnostics: DeveloperDiagnosticsPort,
    i18n: Rc<Localization>,
    query: &str,
    settings: Entity<StewardSettings>,
    accent: u32,
    cx: &mut App,
) -> impl IntoElement {
    let developer_mode = developer_diagnostics.is_enabled();
    let matching_plugins = snapshot
        .catalog
        .installed
        .iter()
        .filter(|plugin| {
            let marketplace_entry = latest_marketplace_entry(&snapshot, &plugin.manifest.id);
            let publisher_key_id = plugin
                .inspection
                .as_ref()
                .and_then(|inspection| inspection.publisher_key_id.as_deref());
            let author = plugin_author(
                &snapshot,
                &plugin.manifest.id,
                plugin.manifest.author.as_deref(),
                marketplace_entry.and_then(|entry| entry.publisher_id.as_deref()),
                publisher_key_id,
                &i18n,
            );
            plugin_matches_query(plugin, &author, query)
        })
        .collect::<Vec<_>>();
    let mut content = v_flex().gap_4().w_full();

    let auto_update_label =
        SharedString::from(i18n.translate("settings-plugin-auto-update-official"));
    let auto_update_description =
        SharedString::from(i18n.translate("settings-plugin-auto-update-official-description"));
    let auto_update_checked = snapshot.official_plugin_auto_update;
    let auto_update_port = port.clone();
    let auto_update_view = settings.clone();
    let auto_update_switch = settings_switch(
        "plugin-auto-update-official",
        auto_update_label.clone(),
        auto_update_checked,
        accent,
        move |enabled, cx| {
            auto_update_port.set_official_plugin_auto_update(enabled);
            auto_update_view.update(cx, |_, cx| cx.notify());
        },
    );
    content = content.child(settings_card(
        "plugin-auto-update-row",
        auto_update_label,
        Some(auto_update_description),
        auto_update_switch,
    ));

    content = content.child(render_section_heading(
        i18n.translate("settings-plugin-installed"),
        matching_plugins.len(),
        cx,
    ));
    if snapshot.catalog.installed.is_empty() {
        content = content.child(
            div()
                .text_size(px(12.0))
                .text_color(cx.theme().muted_foreground)
                .child(i18n.translate("settings-plugin-no-plugins")),
        );
    } else if matching_plugins.is_empty() {
        content = content.child(
            div()
                .text_size(px(12.0))
                .text_color(cx.theme().muted_foreground)
                .child(i18n.translate("settings-plugin-no-search-results")),
        );
    }
    let mut installed_rows = v_flex().w_full().gap_2();
    for plugin in matching_plugins {
        let plugin_id = plugin.manifest.id.clone();
        let publisher_key_id = plugin
            .inspection
            .as_ref()
            .and_then(|inspection| inspection.publisher_key_id.as_deref());
        let marketplace_entry = latest_marketplace_entry(&snapshot, &plugin_id);
        let description = marketplace_entry
            .map(|entry| entry.description.trim())
            .filter(|description| !description.is_empty())
            .map(without_trailing_sentence_period)
            .unwrap_or_else(|| i18n.translate("settings-plugin-no-description"));
        let author = plugin_author(
            &snapshot,
            &plugin_id,
            plugin.manifest.author.as_deref(),
            marketplace_entry.and_then(|entry| entry.publisher_id.as_deref()),
            publisher_key_id,
            &i18n,
        );
        let installed_build = plugin
            .inspection
            .as_ref()
            .map(|inspection| inspection.build)
            .unwrap_or_default();
        let has_update = snapshot.catalog.marketplace.entries.iter().any(|entry| {
            entry.id == plugin_id
                && entry.catalog_channel() == MarketplaceChannel::Stable
                && !entry.revoked
                && marketplace_entry_is_compatible(entry)
                && marketplace_entry_is_newer(entry, &plugin.manifest.version, installed_build)
                && marketplace_publisher_matches(
                    plugin
                        .inspection
                        .as_ref()
                        .and_then(|inspection| inspection.publisher_key_id.as_deref()),
                    &entry.publisher_key_id,
                )
        });
        let capabilities = snapshot
            .capabilities
            .get(&plugin_id)
            .cloned()
            .unwrap_or_default();
        let pending_review = !plugin.history.is_empty()
            && capabilities
                .iter()
                .any(|capability| capability.needs_user_grant() && capability.release_allowed);
        let missing_preferences = crate::plugin_management::missing_required_fields(
            &plugin.manifest.preferences,
            snapshot.preferences.get(&plugin_id),
        );
        let row_view = settings.clone();
        let row_plugin_id = plugin_id.clone();
        let mut title_row = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(
                div()
                    .min_w(px(0.0))
                    .flex_1()
                    .truncate()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(plugin.manifest.name.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_2()
                    .py(px(1.0))
                    .rounded(px(999.0))
                    .bg(cx.theme().muted)
                    .text_size(px(10.0))
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("v{}", plugin.manifest.version)),
            );
        if has_update {
            title_row = title_row.child(plugin_row_badge(
                i18n.translate("settings-plugin-update"),
                rgb(accent),
            ));
        }
        if pending_review {
            title_row = title_row.child(plugin_row_badge(
                i18n.translate("settings-plugin-capability-review-required"),
                cx.theme().warning.into(),
            ));
        }
        if !missing_preferences.is_empty() {
            title_row = title_row.child(plugin_row_badge(
                i18n.translate("settings-plugin-preferences-setup-required"),
                cx.theme().warning.into(),
            ));
        }
        installed_rows = installed_rows.child(
            div()
                .id(format!("plugin-row-{plugin_id}"))
                .w_full()
                .p_3()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(settings_control_border())
                .bg(settings_plugin_card_fill())
                .cursor_pointer()
                .hover(|this| this.bg(settings_plugin_card_hover()))
                .on_click(move |_, _, cx| {
                    row_view.update(cx, |settings, cx| {
                        settings.plugin_detail =
                            Some(PluginDetailSelection::Installed(row_plugin_id.clone()));
                        cx.notify();
                    });
                })
                .child(
                    h_flex()
                        .items_center()
                        .gap_3()
                        .child(render_plugin_icon(plugin.manifest.icon.as_deref(), cx))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap_1()
                                .child(title_row)
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(px(11.0))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("{author} · {description}")),
                                ),
                        )
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(16.0))
                                .flex_shrink_0()
                                .text_color(cx.theme().muted_foreground),
                        ),
                ),
        );
    }

    content = content.child(installed_rows);

    if developer_mode {
        content = content.child(render_developer_diagnostics(
            port,
            snapshot,
            developer_diagnostics,
            i18n,
            cx,
        ));
    }

    content
}

pub(super) fn prompt_for_plugin_package(
    window: &mut Window,
    cx: &mut App,
    port: PluginManagementPort,
    files: bool,
    title: String,
) {
    let selected = crate::platform::pick_plugin_package(window, cx, files, title);
    cx.spawn(async move |_| {
        if let Ok(Ok(Some(path))) = selected.await {
            port.install_path(path);
        }
    })
    .detach();
}

pub(super) fn render_marketplace(
    snapshot: &PluginManagementSnapshot,
    i18n: &Localization,
    query: &str,
    view: Entity<StewardSettings>,
    cx: &mut App,
) -> AnyElement {
    let installed = snapshot
        .catalog
        .installed
        .iter()
        .map(|plugin| plugin.manifest.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut latest = BTreeMap::<(String, MarketplaceChannel), MarketplaceEntry>::new();
    for entry in &snapshot.catalog.marketplace.entries {
        let key = (entry.id.clone(), entry.catalog_channel());
        let replace = latest.get(&key).is_none_or(|current| {
            compare_versions(&entry.version, &current.version)
                .then_with(|| entry.build.cmp(&current.build))
                .is_gt()
        });
        if replace {
            latest.insert(key, entry.clone());
        }
    }
    let matching = latest
        .into_values()
        .filter(|entry| !installed.contains(entry.id.as_str()))
        .filter(|entry| marketplace_matches_query(entry, query))
        .collect::<Vec<_>>();

    let content = v_flex().gap_3().w_full().child(render_section_heading(
        i18n.translate("settings-plugin-tab-discover"),
        matching.len(),
        cx,
    ));
    if matching.is_empty() {
        return content
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n.translate("settings-plugin-marketplace-empty")),
            )
            .into_any_element();
    }

    let mut rows = v_flex().w_full().gap_2();
    for entry in matching {
        let author = entry
            .author
            .as_deref()
            .filter(|author| !author.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| i18n.translate("settings-plugin-unknown-publisher"));
        let description = if entry.description.trim().is_empty() {
            i18n.translate("settings-plugin-no-description")
        } else {
            without_trailing_sentence_period(&entry.description)
        };
        let row_view = view.clone();
        let row_request = MarketplaceRequest::from(&entry);
        let mut title_row = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(
                div()
                    .min_w(px(0.0))
                    .flex_1()
                    .truncate()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(entry.name.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_2()
                    .py(px(1.0))
                    .rounded(px(999.0))
                    .bg(cx.theme().muted)
                    .text_size(px(10.0))
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("v{}", entry.version)),
            );
        if entry
            .channel
            .as_deref()
            .is_some_and(|channel| channel == "preview")
        {
            title_row = title_row.child(plugin_row_badge(
                i18n.translate("settings-plugin-preview-channel"),
                cx.theme().warning.into(),
            ));
        }
        rows = rows.child(
            div()
                .id(format!("plugin-marketplace-row-{}", entry.id))
                .w_full()
                .p_3()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(settings_control_border())
                .bg(settings_plugin_card_fill())
                .cursor_pointer()
                .hover(|this| this.bg(settings_plugin_card_hover()))
                .on_click(move |_, _, cx| {
                    row_view.update(cx, |settings, cx| {
                        settings.plugin_detail =
                            Some(PluginDetailSelection::Marketplace(row_request.clone()));
                        cx.notify();
                    });
                })
                .child(
                    h_flex()
                        .items_center()
                        .gap_3()
                        .child(render_plugin_icon(entry.icon.as_deref(), cx))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap_1()
                                .child(title_row)
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(px(11.0))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("{author} · {description}")),
                                ),
                        )
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(16.0))
                                .flex_shrink_0()
                                .text_color(cx.theme().muted_foreground),
                        ),
                ),
        );
    }
    content.child(rows).into_any_element()
}
