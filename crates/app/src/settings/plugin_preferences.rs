//! Plugin preference controls and localized field helpers.

use super::*;

pub(super) struct PreferenceInputState {
    input: Entity<InputState>,
    _subscription: Subscription,
}

pub(super) fn preference_text_input(
    id: SharedString,
    label: SharedString,
    current: SharedString,
    on_change: impl Fn(SharedString, &mut App) + 'static,
    window: &mut Window,
    cx: &mut Context<StewardSettings>,
) -> AnyElement {
    let state_entity = window.use_keyed_state(id, cx, {
        let current = current.clone();
        move |window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
            let _subscription = cx.subscribe(&input, move |_, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    on_change(input.read(cx).value(), cx);
                }
            });
            PreferenceInputState {
                input,
                _subscription,
            }
        }
    });

    state_entity.update(cx, |state, cx| {
        if state.input.read(cx).value() != current {
            state.input.update(cx, |input, cx| {
                input.set_value(current, window, cx);
            });
        }
    });

    Input::new(&state_entity.read(cx).input)
        .aria_label(label)
        .w(px(160.0))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_plugin_preference_fields(
    port: PluginManagementPort,
    snapshot: &PluginManagementSnapshot,
    plugin: &InstalledPlugin,
    i18n: &Localization,
    locale: &str,
    accent: u32,
    view: Entity<StewardSettings>,
    window: &mut Window,
    cx: &mut Context<StewardSettings>,
) -> Vec<AnyElement> {
    let plugin_id = plugin.manifest.id.clone();
    plugin
        .manifest
        .preferences
        .fields
        .iter()
        .map(|field| {
            let title = SharedString::from(preference_title(&plugin_id, field, locale, i18n));
            let description =
                preference_description(&plugin_id, field, locale, i18n).map(SharedString::from);
            let badge = field
                .required
                .then(|| SharedString::from(i18n.translate("settings-plugin-required")));
            let field_id =
                SharedString::from(format!("plugin-preference-{}-{}", plugin_id, field.key));

            let control = match field.kind {
                PluginPreferenceKind::Boolean => {
                    let default = field
                        .default
                        .as_ref()
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let checked = snapshot
                        .preferences
                        .get(&plugin_id)
                        .and_then(|values| values.get(&field.key))
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(default);
                    let write_port = port.clone();
                    let write_plugin = plugin_id.clone();
                    let write_key = field.key.clone();
                    let write_view = view.clone();
                    settings_switch(
                        field_id.clone(),
                        title.clone(),
                        checked,
                        accent,
                        move |enabled, cx| {
                            write_port.set_preference(
                                write_plugin.clone(),
                                write_key.clone(),
                                serde_json::json!(enabled),
                            );
                            write_view.update(cx, |_, cx| cx.notify());
                        },
                    )
                    .into_any_element()
                }
                PluginPreferenceKind::Select => {
                    let options = field
                        .options
                        .iter()
                        .map(|option| {
                            (
                                SharedString::from(option.value.clone()),
                                SharedString::from(preference_option_label(
                                    &plugin_id, field, option, locale, i18n,
                                )),
                            )
                        })
                        .collect::<Vec<_>>();
                    let default = field
                        .default
                        .as_ref()
                        .and_then(serde_json::Value::as_str)
                        .or_else(|| field.options.first().map(|option| option.value.as_str()))
                        .unwrap_or_default();
                    let current = snapshot
                        .preferences
                        .get(&plugin_id)
                        .and_then(|values| values.get(&field.key))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(default);
                    let write_port = port.clone();
                    let write_plugin = plugin_id.clone();
                    let write_key = field.key.clone();
                    let write_view = view.clone();
                    settings_dropdown(
                        field_id.clone(),
                        title.clone(),
                        options,
                        SharedString::from(current),
                        move |value, cx| {
                            write_port.set_preference(
                                write_plugin.clone(),
                                write_key.clone(),
                                serde_json::json!(value.to_string()),
                            );
                            write_view.update(cx, |_, cx| cx.notify());
                        },
                        150.0,
                    )
                }
                PluginPreferenceKind::Text
                | PluginPreferenceKind::Folder
                | PluginPreferenceKind::Application => {
                    let default = field
                        .default
                        .as_ref()
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    let current = snapshot
                        .preferences
                        .get(&plugin_id)
                        .and_then(|values| values.get(&field.key))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(default);
                    let write_port = port.clone();
                    let write_plugin = plugin_id.clone();
                    let write_key = field.key.clone();
                    let write_view = view.clone();
                    preference_text_input(
                        field_id.clone(),
                        title.clone(),
                        SharedString::from(current),
                        move |value, cx| {
                            write_port.set_preference(
                                write_plugin.clone(),
                                write_key.clone(),
                                serde_json::json!(value.to_string()),
                            );
                            write_view.update(cx, |_, cx| cx.notify());
                        },
                        window,
                        cx,
                    )
                }
            };

            settings_card_with_badge(field_id, title, badge, description, control)
                .into_any_element()
        })
        .collect()
}

pub(super) fn preference_title(
    plugin_id: &str,
    field: &PluginPreferenceField,
    locale: &str,
    i18n: &Localization,
) -> String {
    if let Some(title) = field
        .localization_for(locale)
        .and_then(|localization| localization.title.as_ref())
    {
        return title.clone();
    }
    builtin_preference_title_key(plugin_id, &field.key)
        .map(|key| i18n.translate(key))
        .unwrap_or_else(|| field.title.clone())
}

pub(super) fn preference_description(
    plugin_id: &str,
    field: &PluginPreferenceField,
    locale: &str,
    i18n: &Localization,
) -> Option<String> {
    let description = if let Some(description) = field
        .localization_for(locale)
        .and_then(|localization| localization.description.as_ref())
    {
        Some(description.clone())
    } else {
        builtin_preference_description_key(plugin_id, &field.key)
            .map(|key| i18n.translate(key))
            .or_else(|| field.description.clone())
    };
    description.map(|description| without_trailing_sentence_period(&description))
}

pub(super) fn preference_option_label(
    plugin_id: &str,
    field: &PluginPreferenceField,
    option: &PluginPreferenceOption,
    locale: &str,
    i18n: &Localization,
) -> String {
    if let Some(label) = field
        .localization_for(locale)
        .and_then(|localization| localization.options.get(&option.value))
    {
        return label.clone();
    }
    builtin_preference_option_key(plugin_id, &field.key, &option.value)
        .map(|key| i18n.translate(key))
        .unwrap_or_else(|| option.label.clone())
}

pub(super) fn builtin_preference_title_key(
    plugin_id: &str,
    field_key: &str,
) -> Option<&'static str> {
    match (plugin_id, field_key) {
        ("it.aspirin.calendar", "weekStartsOn") => {
            Some("plugin-preference-calendar-week-start-title")
        }
        ("it.aspirin.calendar", "showWeekNumbers") => {
            Some("plugin-preference-calendar-week-numbers-title")
        }
        ("it.aspirin.git-repos", "scanDepth") => {
            Some("plugin-preference-git-repos-scan-depth-title")
        }
        _ => None,
    }
}

pub(super) fn builtin_preference_description_key(
    plugin_id: &str,
    field_key: &str,
) -> Option<&'static str> {
    match (plugin_id, field_key) {
        ("it.aspirin.calendar", "weekStartsOn") => {
            Some("plugin-preference-calendar-week-start-description")
        }
        ("it.aspirin.calendar", "showWeekNumbers") => {
            Some("plugin-preference-calendar-week-numbers-description")
        }
        ("it.aspirin.git-repos", "scanDepth") => {
            Some("plugin-preference-git-repos-scan-depth-description")
        }
        _ => None,
    }
}

pub(super) fn builtin_preference_option_key(
    plugin_id: &str,
    field_key: &str,
    option_value: &str,
) -> Option<&'static str> {
    match (plugin_id, field_key, option_value) {
        ("it.aspirin.calendar", "weekStartsOn", "monday") => {
            Some("plugin-preference-calendar-week-start-monday")
        }
        ("it.aspirin.calendar", "weekStartsOn", "sunday") => {
            Some("plugin-preference-calendar-week-start-sunday")
        }
        _ => None,
    }
}

pub(super) fn render_plugin_icon(icon: Option<&str>, cx: &App) -> AnyElement {
    let icon = icon.map(str::trim).filter(|icon| !icon.is_empty());
    match icon {
        Some(icon) => {
            let image = Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                icon.as_bytes().to_vec(),
            ));
            img(ImageSource::Image(image))
                .size(px(40.0))
                .flex_shrink_0()
                .into_any_element()
        }
        None => Icon::new(IconName::Puzzle)
            .size(px(32.0))
            .flex_shrink_0()
            .text_color(cx.theme().muted_foreground)
            .into_any_element(),
    }
}

pub(super) fn render_section_heading(title: String, count: usize, cx: &App) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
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
                .child(count.to_string()),
        )
        .into_any_element()
}

pub(super) fn latest_marketplace_entry<'a>(
    snapshot: &'a PluginManagementSnapshot,
    plugin_id: &str,
) -> Option<&'a MarketplaceEntry> {
    snapshot
        .catalog
        .marketplace
        .entries
        .iter()
        .filter(|entry| entry.id == plugin_id)
        .max_by(|left, right| {
            compare_versions(&left.version, &right.version)
                .then_with(|| left.build.cmp(&right.build))
        })
}

pub(super) fn plugin_author(
    snapshot: &PluginManagementSnapshot,
    plugin_id: &str,
    manifest_author: Option<&str>,
    publisher_id: Option<&str>,
    publisher_key_id: Option<&str>,
    i18n: &Localization,
) -> String {
    if is_official_plugin_id(plugin_id) {
        return i18n.translate("settings-plugin-official");
    }
    if let Some(author) = manifest_author.filter(|author| !author.trim().is_empty()) {
        return author.to_owned();
    }
    let publisher_id = publisher_id.filter(|value| !value.trim().is_empty());
    let publisher_key_id = publisher_key_id.filter(|value| !value.trim().is_empty());
    if let Some(publisher) = publisher_id.and_then(|id| snapshot.publishers.get(id)) {
        return publisher.display_name.clone();
    }
    if let Some(publisher) = publisher_key_id.and_then(|key_id| {
        snapshot
            .publishers
            .values()
            .find(|publisher| publisher.key_ids.iter().any(|known| known == key_id))
    }) {
        return publisher.display_name.clone();
    }
    publisher_id
        .map(compact_identifier)
        .or_else(|| publisher_key_id.map(compact_identifier))
        .unwrap_or_else(|| i18n.translate("settings-plugin-unknown-publisher"))
}

pub(super) fn plugin_matches_query(plugin: &InstalledPlugin, author: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let mut values = vec![
        plugin.manifest.name.as_str(),
        plugin.manifest.id.as_str(),
        plugin.manifest.version.as_str(),
        author,
    ];
    values.extend(
        plugin
            .manifest
            .commands
            .iter()
            .map(|command| command.title.as_str()),
    );
    values
        .into_iter()
        .any(|value| value.to_lowercase().contains(query))
}

pub(super) fn compact_identifier(value: &str) -> String {
    if value.chars().count() <= 18 {
        return value.to_owned();
    }
    let start = value.chars().take(10).collect::<String>();
    let end = value
        .chars()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>();
    format!("{start}...{end}")
}

/// Shared top-left navigation for plugin detail pages.
pub(super) fn plugin_detail_back_button(
    view: &Entity<StewardSettings>,
    i18n: &Localization,
) -> impl IntoElement {
    let back_view = view.clone();
    Button::new("plugin-detail-back")
        .icon(IconName::ArrowLeft)
        .label(i18n.translate("settings-plugin-back"))
        .ghost()
        .compact()
        .on_click(move |_, _, cx| {
            back_view.update(cx, |settings, cx| {
                settings.plugin_detail = None;
                cx.notify();
            });
        })
}

pub(super) fn plugin_row_badge(label: String, color: gpui::Rgba) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px_2()
        .py(px(1.0))
        .rounded(px(999.0))
        .bg(color.opacity(0.14))
        .text_size(px(10.0))
        .text_color(color)
        .child(label)
}
