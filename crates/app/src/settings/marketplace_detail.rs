//! Marketplace request resolution and plugin detail rendering.

use super::*;

/// Resolves the exact release a request points at, falling back to the newest
/// entry in the requested channel when version/build are not pinned.
pub(super) fn resolve_marketplace_request<'a>(
    snapshot: &'a PluginManagementSnapshot,
    request: &MarketplaceRequest,
) -> Option<&'a MarketplaceEntry> {
    snapshot
        .catalog
        .marketplace
        .entries
        .iter()
        .filter(|entry| {
            entry.id == request.plugin_id
                && entry.catalog_channel() == request.channel
                && request
                    .version
                    .as_deref()
                    .is_none_or(|version| version == entry.version)
                && request.build.is_none_or(|build| build == entry.build)
        })
        .max_by(|left, right| {
            compare_versions(&left.version, &right.version)
                .then_with(|| left.build.cmp(&right.build))
        })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_marketplace_detail(
    port: PluginManagementPort,
    snapshot: &PluginManagementSnapshot,
    i18n: &Localization,
    request: MarketplaceRequest,
    busy: bool,
    developer_mode: bool,
    cx: &mut App,
) -> AnyElement {
    let Some(entry) = resolve_marketplace_request(snapshot, &request) else {
        // The catalog may not be cached yet (e.g. opened from a fresh deep
        // link). Offer a refresh instead of a dead end.
        let refresh_port = port.clone();
        return v_flex()
            .w_full()
            .gap_3()
            .p_3()
            .rounded(px(SETTINGS_CARD_RADIUS))
            .border_1()
            .border_color(settings_card_border())
            .bg(settings_card_fill())
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(cx.theme().muted_foreground)
                    .child(i18n.translate("settings-plugin-marketplace-entry-missing")),
            )
            .child(
                h_flex().w_full().justify_end().child(
                    Button::new("plugin-marketplace-detail-refresh")
                        .label(i18n.translate("settings-plugin-refresh"))
                        .outline()
                        .compact()
                        .disabled(busy)
                        .on_click(move |_, _, _| refresh_port.sync_marketplace()),
                ),
            )
            .into_any_element();
    };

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
    let source_label = match entry.source {
        MarketplaceSource::Local => i18n.translate("settings-plugin-local"),
        MarketplaceSource::Remote => i18n.translate("settings-plugin-remote"),
    };
    let compatible = marketplace_entry_is_compatible(entry);

    let mut header_title = h_flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_size(px(16.0))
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
        header_title = header_title.child(plugin_row_badge(
            i18n.translate("settings-plugin-preview-channel"),
            cx.theme().warning.into(),
        ));
    }

    let mut card = v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap_3()
        .p(px(16.0))
        .rounded(px(SETTINGS_CARD_RADIUS))
        .border_1()
        .border_color(settings_card_border())
        .bg(settings_card_fill())
        .child(
            h_flex()
                .items_start()
                .gap_3()
                .child(render_plugin_icon(entry.icon.as_deref(), cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_1()
                        .child(header_title)
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(11.0))
                                .text_color(cx.theme().muted_foreground)
                                .child(if developer_mode {
                                    format!("{author} · {source_label}")
                                } else {
                                    author
                                }),
                        ),
                ),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(cx.theme().foreground)
                .child(description),
        )
        .child(render_marketplace_access(&entry.capabilities, i18n, cx));

    if !compatible || developer_mode {
        if let Some(version) = entry.min_host_version.as_deref() {
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .text_color(if compatible {
                        cx.theme().muted_foreground
                    } else {
                        cx.theme().danger
                    })
                    .child(
                        i18n.translate("settings-plugin-requires-host")
                            .replace("{$version}", version)
                            .replace("{ $version }", version),
                    ),
            );
        }
    }
    if developer_mode {
        if !entry.categories.is_empty() {
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .text_color(cx.theme().muted_foreground)
                    .child(entry.categories.join(" · ")),
            );
        }
        let publisher = entry
            .publisher_id
            .as_deref()
            .or_else(|| {
                (!entry.publisher_key_id.is_empty()).then_some(entry.publisher_key_id.as_str())
            })
            .map(compact_identifier)
            .unwrap_or_else(|| i18n.translate("settings-plugin-unknown-publisher"));
        card = card.child(
            div()
                .text_size(px(10.0))
                .text_color(cx.theme().muted_foreground)
                .child(format!(
                    "{}: {publisher}",
                    i18n.translate("settings-plugin-publisher")
                )),
        );
        if !entry.artifact_sha256.is_empty() {
            card = card.child(
                div()
                    .text_size(px(10.0))
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{}: {}",
                        i18n.translate("settings-plugin-package-hash"),
                        compact_identifier(&entry.artifact_sha256)
                    )),
            );
        }
    }
    if entry.revoked {
        card = card.child(
            div()
                .text_size(px(11.0))
                .text_color(cx.theme().danger)
                .child(
                    entry
                        .revoked_reason
                        .clone()
                        .unwrap_or_else(|| "This plugin is unavailable.".into()),
                ),
        );
    }
    let install_request = MarketplaceRequest::from(entry);
    card.child(
        h_flex().w_full().justify_end().child(
            Button::new(format!("plugin-marketplace-install-{}", entry.id))
                .label(i18n.translate("settings-plugin-install"))
                .primary()
                .compact()
                .disabled(
                    busy || entry.revoked
                        || (entry.download_url.is_none()
                            && entry.source == MarketplaceSource::Remote)
                        || !compatible,
                )
                .on_click(move |_, _, _| port.install(install_request.clone())),
        ),
    )
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_installed_detail(
    port: PluginManagementPort,
    snapshot: &PluginManagementSnapshot,
    developer_diagnostics: DeveloperDiagnosticsPort,
    i18n: &Rc<Localization>,
    locale: &str,
    view: Entity<StewardSettings>,
    window: &mut Window,
    cx: &mut Context<StewardSettings>,
    plugin_id: &str,
    accent: u32,
    capabilities_expanded: bool,
) -> AnyElement {
    let busy = snapshot.busy;
    let developer_mode = developer_diagnostics.is_enabled();
    let Some(plugin) = snapshot
        .catalog
        .installed
        .iter()
        .find(|plugin| plugin.manifest.id == plugin_id)
    else {
        return div().into_any_element();
    };
    let publisher_key_id = plugin
        .inspection
        .as_ref()
        .and_then(|inspection| inspection.publisher_key_id.as_deref());
    let marketplace_entry = latest_marketplace_entry(snapshot, plugin_id);
    let description = marketplace_entry
        .map(|entry| entry.description.trim())
        .filter(|description| !description.is_empty())
        .map(without_trailing_sentence_period)
        .unwrap_or_else(|| i18n.translate("settings-plugin-no-description"));
    let author = plugin_author(
        snapshot,
        plugin_id,
        plugin.manifest.author.as_deref(),
        marketplace_entry.and_then(|entry| entry.publisher_id.as_deref()),
        publisher_key_id,
        i18n,
    );
    let installed_build = plugin
        .inspection
        .as_ref()
        .map(|inspection| inspection.build)
        .unwrap_or_default();
    let update = snapshot
        .catalog
        .marketplace
        .entries
        .iter()
        .filter(|entry| {
            entry.id == plugin_id
                && entry.catalog_channel() == MarketplaceChannel::Stable
                && !entry.revoked
                && marketplace_entry_is_compatible(entry)
                && marketplace_entry_is_newer(entry, &plugin.manifest.version, installed_build)
                && marketplace_publisher_matches(publisher_key_id, &entry.publisher_key_id)
        })
        .max_by(|left, right| {
            compare_versions(&left.version, &right.version)
                .then_with(|| left.build.cmp(&right.build))
        })
        .cloned()
        .map(|entry| MarketplaceRequest::from(&entry));
    let capabilities = snapshot
        .capabilities
        .get(plugin_id)
        .cloned()
        .unwrap_or_default();
    let audit = snapshot
        .capability_audit
        .get(plugin_id)
        .cloned()
        .unwrap_or_default();
    let pending_review = !plugin.history.is_empty()
        && capabilities
            .iter()
            .any(|capability| capability.needs_user_grant() && capability.release_allowed);
    let missing_keys = crate::plugin_management::missing_required_fields(
        &plugin.manifest.preferences,
        snapshot.preferences.get(plugin_id),
    );
    let missing_titles = plugin
        .manifest
        .preferences
        .fields
        .iter()
        .filter(|field| missing_keys.iter().any(|key| key == &field.key))
        .map(|field| preference_title(plugin_id, field, locale, i18n))
        .collect::<Vec<_>>();

    let mut actions = h_flex().flex_wrap().gap_2();
    if let Some(update_request) = update {
        let update_port = port.clone();
        actions = actions.child(
            Button::new(format!("plugin-update-{plugin_id}"))
                .label(i18n.translate("settings-plugin-update"))
                .primary()
                .compact()
                .disabled(busy)
                .on_click(move |_, _, _| update_port.update(update_request.clone())),
        );
    }
    if developer_mode {
        let reload_port = port.clone();
        let reload_id = plugin_id.to_owned();
        actions = actions.child(
            Button::new(format!("plugin-reload-{plugin_id}"))
                .label(i18n.translate("settings-plugin-reload"))
                .outline()
                .compact()
                .disabled(busy)
                .on_click(move |_, _, _| reload_port.reload_developer(&reload_id)),
        );
    }

    let header = v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap_3()
        .p(px(16.0))
        .rounded(px(SETTINGS_CARD_RADIUS))
        .border_1()
        .border_color(settings_card_border())
        .bg(settings_card_fill())
        .child(
            h_flex()
                .items_start()
                .gap_3()
                .child(render_plugin_icon(plugin.manifest.icon.as_deref(), cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_1()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(16.0))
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
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(11.0))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{} · {}",
                                    i18n.translate("settings-plugin-author"),
                                    author
                                )),
                        ),
                ),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(cx.theme().foreground)
                .child(description),
        )
        .child(actions);

    let mut body = v_flex().w_full().gap(px(18.0)).child(header);

    if !missing_titles.is_empty() {
        body = body.child(
            div()
                .w_full()
                .p_3()
                .rounded(px(SETTINGS_CARD_RADIUS))
                .border_1()
                .border_color(cx.theme().warning)
                .bg(cx.theme().warning.opacity(0.12))
                .text_size(px(12.0))
                .text_color(cx.theme().warning)
                .child(replace_placeholder(
                    i18n.translate("settings-plugin-preferences-missing"),
                    "fields",
                    &missing_titles.join(", "),
                )),
        );
    }

    if !plugin.manifest.preferences.is_empty() {
        let fields = render_plugin_preference_fields(
            port.clone(),
            snapshot,
            plugin,
            i18n,
            locale,
            accent,
            view.clone(),
            window,
            cx,
        );
        body = body.child(
            v_flex()
                .w_full()
                .gap(px(8.0))
                .child(
                    v_flex()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(replace_placeholder(
                                    i18n.translate("settings-plugin-preferences-title"),
                                    "plugin",
                                    &plugin.manifest.name,
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(settings_disabled_foreground())
                                .child(i18n.translate("settings-plugin-preferences-description")),
                        ),
                )
                .child(v_flex().w_full().gap(px(4.0)).children(fields)),
        );
    }

    body = body.child(
        v_flex()
            .w_full()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(i18n.translate("settings-plugin-capabilities")),
            )
            .child(
                div()
                    .w_full()
                    .rounded(px(SETTINGS_CARD_RADIUS))
                    .border_1()
                    .border_color(settings_card_border())
                    .bg(settings_card_fill())
                    .p(px(12.0))
                    .child(render_installed_capabilities(
                        InstalledCapabilityView {
                            port: port.clone(),
                            settings: view.clone(),
                            plugin_id,
                            plugin_name: &plugin.manifest.name,
                            publisher: &author,
                            capabilities,
                            audit,
                            pending_review,
                            expanded: capabilities_expanded,
                            default_expanded: true,
                            busy,
                            i18n,
                        },
                        cx,
                    )),
            ),
    );

    let remove_port = port.clone();
    let remove_id = plugin_id.to_owned();
    let remove_name = plugin.manifest.name.clone();
    let remove_i18n = i18n.clone();
    body = body.child(
        h_flex().w_full().justify_end().child(
            Button::new(format!("plugin-detail-remove-{plugin_id}"))
                .label(i18n.translate("settings-plugin-remove"))
                .danger()
                .compact()
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    open_remove_plugin_dialog(
                        window,
                        cx,
                        remove_port.clone(),
                        remove_id.clone(),
                        remove_name.clone(),
                        remove_i18n.clone(),
                    );
                }),
        ),
    );

    body.into_any_element()
}
