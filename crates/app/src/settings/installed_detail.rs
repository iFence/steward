//! Installed-plugin detail, capability, and confirmation rendering.

use super::*;

pub(super) fn marketplace_matches_query(entry: &MarketplaceEntry, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    entry.name.to_lowercase().contains(query)
        || entry.id.to_lowercase().contains(query)
        || entry
            .author
            .as_deref()
            .is_some_and(|author| author.to_lowercase().contains(query))
        || entry.description.to_lowercase().contains(query)
        || entry
            .categories
            .iter()
            .any(|category| category.to_lowercase().contains(query))
        || entry
            .capabilities
            .iter()
            .any(|capability| capability.permission.to_lowercase().contains(query))
}

pub(super) fn marketplace_entry_is_compatible(entry: &MarketplaceEntry) -> bool {
    let Some(required) = entry.min_host_version.as_deref() else {
        return true;
    };
    let Ok(required) = semver::Version::parse(required) else {
        return false;
    };
    let Ok(current) = semver::Version::parse(steward_plugin_contract::HOST_API_VERSION) else {
        return false;
    };
    required <= current
}

pub(super) fn marketplace_entry_is_newer(
    entry: &MarketplaceEntry,
    installed_version: &str,
    installed_build: u64,
) -> bool {
    let version_order = compare_versions(&entry.version, installed_version);
    version_order.is_gt() || (version_order.is_eq() && entry.build > installed_build)
}

pub(super) fn marketplace_publisher_matches(
    installed_publisher: Option<&str>,
    candidate_publisher: &str,
) -> bool {
    installed_publisher
        .is_some_and(|publisher| !publisher.is_empty() && publisher == candidate_publisher)
}

/// One line naming what the plugin needs access to. The decision itself is
/// made in the consent dialog on first launch.
pub(super) fn render_marketplace_access(
    capabilities: &[CapabilityDescriptor],
    i18n: &Localization,
    cx: &App,
) -> AnyElement {
    let categories = sensitive_categories(capabilities.iter());
    let text = if categories.is_empty() {
        i18n.translate("settings-plugin-capability-none-needed")
    } else {
        replace_placeholder(
            i18n.translate("settings-plugin-marketplace-access"),
            "access",
            &capability_summary(&categories, i18n),
        )
    };
    div()
        .text_size(px(11.0))
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}

pub(super) struct InstalledCapabilityView<'a> {
    pub(super) port: PluginManagementPort,
    pub(super) settings: Entity<StewardSettings>,
    pub(super) plugin_id: &'a str,
    pub(super) plugin_name: &'a str,
    pub(super) publisher: &'a str,
    pub(super) capabilities: Vec<PluginCapabilitySnapshot>,
    pub(super) audit: Vec<PluginCapabilityAuditSnapshot>,
    pub(super) pending_review: bool,
    pub(super) expanded: bool,
    /// Detail pages show permission details by default; list rows only expand
    /// them when a review is pending.
    pub(super) default_expanded: bool,
    pub(super) busy: bool,
    pub(super) i18n: &'a Rc<Localization>,
}

pub(super) fn render_installed_capabilities(
    view: InstalledCapabilityView<'_>,
    cx: &App,
) -> AnyElement {
    let InstalledCapabilityView {
        port,
        settings,
        plugin_id,
        plugin_name,
        publisher,
        capabilities,
        audit,
        pending_review,
        expanded,
        default_expanded,
        busy,
        i18n,
    } = view;
    if capabilities.is_empty() {
        return div()
            .text_size(px(11.0))
            .text_color(cx.theme().muted_foreground)
            .child(i18n.translate("settings-plugin-no-capabilities"))
            .into_any_element();
    }

    // Only sensitive declarations need a decision from the user. Auto-granted
    // rows are enforced silently and are not listed.
    let managed = capabilities
        .iter()
        .filter(|capability| !capability.automatic)
        .cloned()
        .collect::<Vec<_>>();
    let categories = sensitive_categories(managed.iter().map(|capability| &capability.descriptor));
    let unallowed = managed
        .iter()
        .filter(|capability| capability.needs_user_grant() && capability.release_allowed)
        .count();
    let mut summary = if categories.is_empty() {
        i18n.translate("settings-plugin-capability-none-needed")
    } else {
        format!(
            "{}: {}",
            i18n.translate("settings-plugin-capabilities"),
            capability_summary(&categories, i18n)
        )
    };
    if unallowed > 0 {
        summary = format!(
            "{summary} · {}",
            replace_placeholder(
                i18n.translate("settings-plugin-capability-unallowed-count"),
                "count",
                &unallowed.to_string(),
            )
        );
    }
    // The toggle flips membership relative to the view's default: list rows
    // open only for pending reviews, detail pages open by default.
    let show_details = expanded ^ default_expanded;
    let mut row = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .min_w(px(0.0))
                .flex_1()
                .text_size(px(11.0))
                .text_color(cx.theme().muted_foreground)
                .child(summary),
        );
    if !managed.is_empty() {
        let toggle_settings = settings.clone();
        let toggle_id = plugin_id.to_owned();
        row = row.child(
            Button::new(format!("plugin-capability-toggle-{plugin_id}"))
                .label(i18n.translate(if show_details {
                    "settings-plugin-capability-collapse"
                } else {
                    "settings-plugin-capability-manage"
                }))
                .ghost()
                .compact()
                .on_click(move |_, _, cx| {
                    toggle_settings.update(cx, |settings, cx| {
                        settings.toggle_plugin_capabilities(toggle_id.clone(), cx);
                    });
                }),
        );
    }
    let section = v_flex().w_full().gap_2().child(row);
    if !show_details {
        return section.into_any_element();
    }

    let grouped = grouped_capabilities(managed.iter().map(|capability| &capability.descriptor));
    let mut panel = v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .rounded(px(8.0))
        .bg(cx.theme().muted)
        .child(
            h_flex()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(i18n.translate("settings-plugin-capabilities")),
                )
                .child(
                    div()
                        .text_size(px(9.0))
                        .text_color(cx.theme().muted_foreground)
                        .child(i18n.translate("settings-plugin-capability-applies-immediately")),
                ),
        );

    if pending_review {
        panel = panel.child(
            v_flex()
                .gap_1()
                .p_2()
                .rounded(px(6.0))
                .bg(cx.theme().primary.opacity(0.1))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(i18n.translate("settings-plugin-capability-review-required")),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(cx.theme().muted_foreground)
                        .child(i18n.translate("settings-plugin-capability-review-description")),
                ),
        );
    }

    for (category, descriptors) in grouped {
        let mut group = v_flex().w_full().gap_1().child(
            div()
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child(category.label(i18n)),
        );
        for descriptor in descriptors {
            let snapshot = capabilities
                .iter()
                .find(|capability| capability.descriptor == *descriptor)
                .expect("grouped capability belongs to the plugin snapshot");
            let status_key = if snapshot.legacy_compatible {
                "settings-plugin-capability-legacy"
            } else if snapshot.automatic {
                "settings-plugin-capability-automatic"
            } else if !snapshot.release_allowed {
                "settings-plugin-capability-blocked"
            } else if snapshot.allowed() {
                "settings-plugin-capability-granted"
            } else {
                "settings-plugin-capability-denied"
            };
            let mut actions = h_flex().flex_shrink_0().gap_1();
            if snapshot.needs_user_grant() && snapshot.release_allowed {
                let allow_port = port.clone();
                let allow_plugin = plugin_id.to_owned();
                let allow_capability = descriptor.permission.clone();
                let allow_scope = descriptor.scope.clone();
                actions = actions.child(
                    Button::new(format!(
                        "plugin-capability-allow-{plugin_id}-{}-{}",
                        descriptor.permission, descriptor.scope
                    ))
                    .label(i18n.translate("settings-plugin-capability-allow"))
                    .primary()
                    .compact()
                    .disabled(busy)
                    .on_click(move |_, _, _| {
                        allow_port.grant_capability(
                            allow_plugin.clone(),
                            allow_capability.clone(),
                            allow_scope.clone(),
                        );
                    }),
                );
            }
            if !snapshot.grant_ids.is_empty() {
                let revoke_port = port.clone();
                let revoke_plugin = plugin_id.to_owned();
                let revoke_capability = descriptor.permission.clone();
                let revoke_scope = descriptor.scope.clone();
                actions = actions.child(
                    Button::new(format!(
                        "plugin-capability-revoke-{plugin_id}-{}-{}",
                        descriptor.permission, descriptor.scope
                    ))
                    .label(i18n.translate("settings-plugin-capability-revoke"))
                    .outline()
                    .compact()
                    .disabled(busy)
                    .on_click(move |_, _, _| {
                        revoke_port.revoke_capability(
                            revoke_plugin.clone(),
                            revoke_capability.clone(),
                            revoke_scope.clone(),
                        );
                    }),
                );
            }

            group = group.child(
                h_flex()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap_2()
                    .p_2()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(settings_control_border())
                    .bg(settings_nested_card_fill())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap_1()
                            .child(
                                div()
                                    .w_full()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(capability_label(&descriptor.permission, i18n)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_size(px(9.0))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · {}",
                                        scope_label(&descriptor.scope, i18n),
                                        i18n.translate(status_key)
                                    )),
                            ),
                    )
                    .child(actions),
            );
        }
        panel = panel.child(group);
    }

    panel = panel.child(
        div()
            .text_size(px(9.0))
            .text_color(cx.theme().muted_foreground)
            .child(replace_placeholder(
                i18n.translate("settings-plugin-capability-publisher-declared"),
                "publisher",
                publisher,
            )),
    );
    let denied = audit
        .into_iter()
        .filter(|entry| {
            matches!(
                entry.outcome.as_str(),
                "denied" | "permission_denied" | "host_failure"
            )
        })
        .collect::<Vec<_>>();
    if denied.is_empty() {
        panel = panel.child(
            div()
                .text_size(px(9.0))
                .text_color(cx.theme().muted_foreground)
                .child(i18n.translate("settings-plugin-capability-no-recent-denied")),
        );
    } else {
        let denied_count = denied.len();
        let plugin_name = plugin_name.to_owned();
        let i18n = i18n.clone();
        panel = panel.child(
            Button::new(format!("plugin-capability-denied-{plugin_id}"))
                .label(format!(
                    "{} ({denied_count})",
                    i18n.translate("settings-plugin-capability-recent-denied")
                ))
                .outline()
                .compact()
                .on_click(move |_, window, cx| {
                    open_denied_capability_dialog(
                        window,
                        cx,
                        plugin_name.clone(),
                        denied.clone(),
                        i18n.clone(),
                    );
                }),
        );
    }
    section.child(panel).into_any_element()
}

pub(super) fn open_remove_plugin_dialog(
    window: &mut Window,
    cx: &mut App,
    port: PluginManagementPort,
    plugin_id: String,
    plugin_name: String,
    i18n: Rc<Localization>,
) {
    let title = replace_placeholder(
        i18n.translate("settings-plugin-remove-title"),
        "plugin",
        &plugin_name,
    );
    window.open_dialog(cx, move |dialog, _, _cx| {
        dialog
            .title(title.clone())
            .close_button(true)
            .w(px(460.0))
            .footer(
                DialogFooter::new()
                    .justify_end()
                    .child(
                        Button::new("plugin-remove-cancel")
                            .label(i18n.translate("settings-plugin-remove-cancel"))
                            .outline()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("plugin-remove-confirm")
                            .label(i18n.translate("settings-plugin-remove-confirm"))
                            .danger()
                            .on_click({
                                let port = port.clone();
                                let plugin_id = plugin_id.clone();
                                move |_, window, cx| {
                                    window.close_dialog(cx);
                                    port.remove(plugin_id.clone());
                                }
                            }),
                    ),
            )
    });
}

pub(super) fn open_denied_capability_dialog(
    window: &mut Window,
    cx: &mut App,
    plugin_name: String,
    denied: Vec<PluginCapabilityAuditSnapshot>,
    i18n: Rc<Localization>,
) {
    let title = replace_placeholder(
        i18n.translate("settings-plugin-capability-recent-denied-title"),
        "plugin",
        &plugin_name,
    );
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .title(title.clone())
            .close_button(true)
            .w(px(640.0))
            .child(
                v_flex()
                    .w_full()
                    .max_h(px(420.0))
                    .gap_2()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                i18n.translate(
                                    "settings-plugin-capability-recent-denied-description",
                                ),
                            ),
                    )
                    .children(denied.iter().rev().map(|entry| {
                        let mut row = v_flex()
                            .w_full()
                            .gap_1()
                            .p_2()
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(capability_label(&entry.capability, &i18n)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · {}",
                                        scope_label(&entry.scope, &i18n),
                                        entry.outcome
                                    )),
                            );
                        if let Some(detail) = &entry.detail {
                            row = row.child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(detail.clone()),
                            );
                        }
                        row
                    })),
            )
            .footer(
                DialogFooter::new().justify_end().child(
                    Button::new("capability-denied-dialog-close")
                        .label(i18n.translate("settings-plugin-capability-consent-cancel"))
                        .outline()
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    });
}
