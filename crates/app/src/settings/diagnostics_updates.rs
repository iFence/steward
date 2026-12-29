//! Developer diagnostics and update dialogs.

use super::*;

pub(super) fn render_developer_diagnostics(
    port: PluginManagementPort,
    snapshot: PluginManagementSnapshot,
    developer_diagnostics: DeveloperDiagnosticsPort,
    i18n: Rc<Localization>,
    cx: &mut App,
) -> impl IntoElement {
    let diagnostics = developer_diagnostics.snapshot();
    let mut content = v_flex()
        .w_full()
        .gap_2()
        .p_3()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted)
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(i18n.translate("settings-plugin-developer-diagnostics")),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(cx.theme().muted_foreground)
                .child(format!(
                    "{} {}",
                    i18n.translate("settings-plugin-developer-data-dir"),
                    diagnostics.data_dir.display()
                )),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(cx.theme().muted_foreground)
                .child(i18n.translate("settings-plugin-developer-payloads-omitted")),
        );

    for plugin in &snapshot.catalog.installed {
        let runtime = diagnostics
            .plugins
            .iter()
            .find(|diagnostic| diagnostic.plugin_id == plugin.manifest.id);
        let audit = snapshot
            .capability_audit
            .get(&plugin.manifest.id)
            .cloned()
            .unwrap_or_default();
        let host_failures = audit
            .iter()
            .filter(|entry| {
                matches!(
                    entry.outcome.as_str(),
                    "denied" | "failed" | "permission_denied" | "host_failure"
                )
            })
            .count();
        let denied = audit
            .iter()
            .filter(|entry| matches!(entry.outcome.as_str(), "denied" | "permission_denied"))
            .count();
        let first_frame = runtime
            .and_then(|runtime| runtime.first_frame_ms)
            .map(|milliseconds| format!("{milliseconds} ms"))
            .unwrap_or_else(|| "-".into());
        let exits = runtime.map_or(0, |runtime| runtime.process_exits);
        let crashes = runtime.map_or(0, |runtime| runtime.crashes);
        let reload_port = port.clone();
        let plugin_id = plugin.manifest.id.clone();
        let mut plugin_content = v_flex()
            .w_full()
            .gap_2()
            .p_2()
            .rounded(px(8.0))
            .border_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(format!(
                                        "{} {}",
                                        plugin.manifest.name, plugin.manifest.version
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(plugin.manifest.id.clone()),
                            ),
                    )
                    .child(
                        Button::new(format!("developer-reload-{plugin_id}"))
                            .label(i18n.translate("settings-plugin-reload"))
                            .outline()
                            .compact()
                            .on_click(move |_, _, _| reload_port.reload_developer(&plugin_id)),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .text_size(px(10.0))
                    .child(format!(
                        "{}: {first_frame}",
                        i18n.translate("settings-plugin-developer-first-frame")
                    ))
                    .child(format!(
                        "{}: {host_failures}",
                        i18n.translate("settings-plugin-developer-host-failures")
                    ))
                    .child(format!(
                        "{}: {denied}",
                        i18n.translate("settings-plugin-developer-denied")
                    ))
                    .child(format!(
                        "{}: {exits}",
                        i18n.translate("settings-plugin-developer-exits")
                    ))
                    .child(format!(
                        "{}: {crashes}",
                        i18n.translate("settings-plugin-developer-crashes")
                    )),
            );
        if !audit.is_empty() {
            plugin_content = plugin_content.child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(i18n.translate("settings-plugin-developer-traces")),
                    )
                    .children(audit.iter().rev().take(8).map(|entry| {
                        div()
                            .text_size(px(10.0))
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{}  {}", entry.capability, entry.outcome))
                    })),
            );
        }
        if let Some(runtime) = runtime {
            if let Some(error) = &runtime.last_error {
                plugin_content = plugin_content.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                );
            }
            if !runtime.recent_events.is_empty() {
                plugin_content = plugin_content.child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(i18n.translate("settings-plugin-developer-traces")),
                        )
                        .children(runtime.recent_events.iter().rev().take(8).map(|event| {
                            div()
                                .text_size(px(10.0))
                                .text_color(cx.theme().muted_foreground)
                                .child(event.clone())
                        })),
                );
            }
            if !runtime.log_excerpt.is_empty() {
                plugin_content = plugin_content.child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(i18n.translate("settings-plugin-developer-logs")),
                        )
                        .children(runtime.log_excerpt.iter().rev().take(8).map(|line| {
                            div()
                                .text_size(px(10.0))
                                .text_color(cx.theme().muted_foreground)
                                .child(line.clone())
                        })),
                );
            }
        }
        content = content.child(plugin_content);
    }
    content
}

pub(super) fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    match (semver::Version::parse(left), semver::Version::parse(right)) {
        (Ok(left), Ok(right)) => left.cmp(&right),
        _ => left.cmp(right),
    }
}

pub(super) fn render_about_updates(
    services: Arc<AppServices>,
    i18n: Rc<Localization>,
    settings: Entity<StewardSettings>,
    cx: &mut App,
) -> impl IntoElement {
    let state = services.update_port().state();
    let busy = state.is_busy();
    let has_update = state.has_update();
    let simulated_update = services.update_port().available_update_is_simulated();
    let version = SharedString::from(format!("v{}", env!("CARGO_PKG_VERSION")));

    let status = match &state {
        UpdateState::Idle => (
            i18n.translate("settings-update-idle"),
            cx.theme().muted_foreground,
        ),
        UpdateState::Checking => (
            i18n.translate("settings-checking-for-updates"),
            cx.theme().muted_foreground,
        ),
        UpdateState::Available { latest_version, .. } => (
            format!(
                "{} v{latest_version}",
                i18n.translate("settings-update-available")
            ),
            cx.theme().primary,
        ),
        UpdateState::Downloading {
            downloaded_bytes,
            total_bytes,
            ..
        } => {
            let percent = total_bytes
                .filter(|total| *total > 0)
                .map(|total| {
                    ((*downloaded_bytes as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as u32
                })
                .unwrap_or(0);
            (
                format!(
                    "{} {percent}%",
                    i18n.translate("settings-downloading-update")
                ),
                cx.theme().muted_foreground,
            )
        }
        UpdateState::Installing => (
            i18n.translate("settings-installing-update"),
            cx.theme().muted_foreground,
        ),
        UpdateState::UpToDate => (
            i18n.translate("settings-up-to-date"),
            cx.theme().muted_foreground,
        ),
        UpdateState::Error(message) => (
            format!(
                "{}: {message}",
                i18n.translate("settings-update-check-failed")
            ),
            cx.theme().danger,
        ),
    };

    let progress = if let UpdateState::Downloading {
        downloaded_bytes,
        total_bytes,
        ..
    } = &state
    {
        total_bytes
            .filter(|total| *total > 0)
            .map(|total| (*downloaded_bytes as f32 / total as f32).clamp(0.0, 1.0))
    } else {
        None
    };

    let check_services = services.clone();
    let install_services = services.clone();
    let check_settings = settings.clone();
    let mut buttons = h_flex().gap_2().flex_shrink_0().flex_wrap().justify_end();
    buttons = buttons.child(
        Button::new("settings-check-updates")
            .label(i18n.translate("settings-check-for-updates"))
            .outline()
            .compact()
            .loading(matches!(state, UpdateState::Checking))
            .disabled(busy)
            .on_click(move |_, _, cx| {
                check_settings.update(cx, |settings, cx| {
                    settings.pending_update_dialog = true;
                    cx.notify();
                });
                check_services.update_port().check_for_updates(true);
            }),
    );
    if has_update && !simulated_update {
        buttons = buttons.child(
            Button::new("settings-download-update")
                .label(i18n.translate("settings-download-and-install"))
                .primary()
                .compact()
                .on_click(move |_, _, _| {
                    install_services
                        .update_port()
                        .download_and_install(install_services.clone());
                }),
        );
    }

    let update_status = div()
        .text_size(px(13.0))
        .text_color(status.1)
        .child(status.0);
    let show_update_status = !matches!(&state, UpdateState::Idle);

    let updates_card = v_flex()
        .w_full()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted.opacity(0.35))
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_4()
                .px_4()
                .py_3()
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_1()
                        .gap_3()
                        .child(
                            div()
                                .size(px(36.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(cx.theme().muted)
                                .text_color(cx.theme().muted_foreground)
                                .child(Icon::new(IconName::RefreshCw).size(px(18.0))),
                        )
                        .child(
                            v_flex()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child("Steward Updates"),
                                )
                                .when(show_update_status, |this| this.child(update_status)),
                        ),
                )
                .child(buttons),
        )
        .when_some(progress, |this, progress| {
            this.child(
                div()
                    .mx_4()
                    .mb_3()
                    .h(px(4.0))
                    .rounded_full()
                    .bg(cx.theme().border)
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(progress))
                            .rounded_full()
                            .bg(cx.theme().primary),
                    ),
            )
        })
        .child(
            div()
                .id("settings-open-changelog")
                .w_full()
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(cx.theme().border)
                .cursor_pointer()
                .hover(|this| this.bg(cx.theme().muted.opacity(0.55)))
                .on_click(|_, _, _| {
                    let _ = crate::launch::open_url(
                        "https://github.com/iFence/steward/blob/main/Changelog.md",
                    );
                })
                .child(
                    div()
                        .size(px(32.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(cx.theme().muted)
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(IconName::BookOpen).size(px(16.0))),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(i18n.translate("settings-about-open-changelog")),
                ),
        );

    v_flex()
        .gap_5()
        .w_full()
        .max_w(px(680.0))
        .mx_auto()
        .child(
            v_flex()
                .w_full()
                .items_center()
                .gap_1()
                .child(img(ImageSource::Image(ABOUT_LOGO.clone())).size(px(64.0)))
                .child(
                    div()
                        .mt_1()
                        .text_size(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Steward"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(cx.theme().muted_foreground)
                        .child(version),
                )
                .child(
                    div()
                        .mt_1()
                        .text_size(px(11.0))
                        .text_color(cx.theme().muted_foreground.opacity(0.8))
                        .child("Steward contributors · 2026 All Rights Reserved."),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .gap_3()
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(i18n.translate("settings-about-updates")),
                )
                .child(updates_card),
        )
}

pub(super) fn open_update_available_dialog(
    window: &mut Window,
    services: Arc<AppServices>,
    i18n: Rc<Localization>,
    latest_version: semver::Version,
    release_notes: String,
    cx: &mut App,
) {
    let title = format!(
        "{} v{latest_version}",
        i18n.translate("settings-update-available")
    );
    let later = i18n.translate("settings-update-later");
    let download = i18n.translate("settings-download-and-install");
    let notes = localized_release_notes(&release_notes, &i18n.language());

    window.open_dialog(cx, move |dialog, _, _| {
        let install_services = services.clone();
        dialog
            .title(title.clone())
            .close_button(false)
            .w(px(640.0))
            .child(
                div()
                    .w_full()
                    .max_h(px(360.0))
                    .overflow_y_scrollbar()
                    .rounded(px(8.0))
                    .child(
                        TextView::markdown("update-release-notes-dialog", notes.clone())
                            .w_full()
                            .selectable(true),
                    ),
            )
            .footer(
                DialogFooter::new()
                    .justify_end()
                    .child(
                        Button::new("update-dialog-later")
                            .label(later.clone())
                            .outline()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("update-dialog-install")
                            .label(download.clone())
                            .primary()
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                install_services
                                    .update_port()
                                    .download_and_install(install_services.clone());
                            }),
                    ),
            )
    });
}
