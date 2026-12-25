//! GPUI Kit settings window.

use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::{Arc, LazyLock},
};

use gpui::{
    div, img, px, rgb, Anchor, AnyElement, App, AppContext as _, Context, Entity, FocusHandle,
    FontWeight, Image, ImageFormat, ImageSource, InteractiveElement, IntoElement, Keystroke,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
};
use gpui_kit::{
    assets::IconName,
    component::{
        button::{Button, ButtonVariants as _},
        dialog::DialogFooter,
        group_box::GroupBoxVariant,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu as _, PopupMenuItem},
        scroll::ScrollableElement as _,
        setting::{RenderOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings},
        switch::Switch,
        text::TextView,
        v_flex, ActiveTheme, AxisExt as _, Disableable as _, FocusableExt as _, Icon, Sizable as _,
        Theme, ThemeMode, WindowExt as _,
    },
    prelude::FluentBuilder,
};

use crate::{
    capability_ui::{
        capability_label, capability_summary, grouped_capabilities, replace_placeholder,
        scope_label, sensitive_categories,
    },
    developer_diagnostics::DeveloperDiagnosticsPort,
    i18n::Localization,
    plugin_management::{
        MarketplaceRefreshStatus, PluginCapabilityAuditSnapshot, PluginCapabilitySnapshot,
        PluginManagementPort, PluginManagementSnapshot,
    },
    services::{AppServices, WindowCommand},
    updates::{localized_release_notes, UpdateState},
};
use steward_plugin_contract::{capabilities::is_official_plugin_id, CapabilityDescriptor};
use steward_plugin_registry::{
    PluginPreferenceField, PluginPreferenceKind, PluginPreferenceOption,
};
use steward_plugin_store::{
    InstalledPlugin, MarketplaceChannel, MarketplaceEntry, MarketplaceRequest, MarketplaceSource,
};
use steward_ui_components::palette;

const LANGUAGES: [(&str, &str); 7] = [
    ("en", "English"),
    ("zh", "中文"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("ru", "Русский"),
];

const ACCENTS: [(&str, &str, u32); 5] = [
    ("#863bff", "settings-theme-violet", 0x863bff),
    ("#4f8cff", "settings-theme-blue", 0x4f8cff),
    ("#2fbf71", "settings-theme-jade", 0x2fbf71),
    ("#ff8a3d", "settings-theme-amber", 0xff8a3d),
    ("#e85d75", "settings-theme-rose", 0xe85d75),
];

static ABOUT_LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../../assets/steward.png").to_vec(),
    ))
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HotkeyField {
    Summon,
    Settings,
}

pub(crate) struct StewardSettings {
    services: Arc<AppServices>,
    i18n: Rc<Localization>,
    language: String,
    accent: String,
    autostart: bool,
    summon_hotkey: String,
    settings_hotkey: String,
    check_updates_on_startup: bool,
    recording_hotkey: Option<HotkeyField>,
    summon_hotkey_focus: FocusHandle,
    settings_hotkey_focus: FocusHandle,
    summon_hotkey_status: SharedString,
    settings_hotkey_status: SharedString,
    plugin_search: Entity<InputState>,
    _plugin_search_subscription: Subscription,
    /// Installed plugins whose permission details are expanded in Settings.
    expanded_plugin_capabilities: BTreeSet<String>,
    pending_update_dialog: bool,
}

type BoolGetter = Rc<dyn Fn(&App) -> bool>;
type BoolSetter = Rc<dyn Fn(bool, &mut App)>;
type SharedStringGetter = Rc<dyn Fn(&App) -> SharedString>;
type SharedStringSetter = Rc<dyn Fn(SharedString, &mut App)>;

fn settings_row(
    title: SharedString,
    control: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> SettingItem {
    let keywords = [title.clone()];
    SettingItem::render(move |options, window, cx| {
        let title = div()
            .min_w_0()
            .flex_1()
            .text_size(px(14.0))
            .child(title.clone());
        let control = div().flex_shrink_0().child(control(window, cx));
        let content = if options.layout().is_vertical() {
            v_flex()
                .w_full()
                .items_start()
                .gap_3()
                .child(title)
                .child(control)
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_6()
                .child(title)
                .child(control)
                .into_any_element()
        };

        div()
            .w_full()
            .min_h(px(32.0))
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border.opacity(0.35))
            .child(content)
    })
    .keywords(keywords)
}

fn settings_switch_control(
    id: SharedString,
    accessibility_label: SharedString,
    checked: BoolGetter,
    on_change: BoolSetter,
) -> impl Fn(&mut Window, &mut App) -> AnyElement {
    move |_window, cx| {
        let checked = checked.clone();
        let on_change = on_change.clone();
        Switch::new(id.clone())
            .accessibility_label(accessibility_label.clone())
            .checked(checked(cx))
            .focus_ring(false)
            .on_click(move |checked, _, cx| on_change(*checked, cx))
            .into_any_element()
    }
}

fn settings_switch(
    id: SharedString,
    accessibility_label: SharedString,
    checked: impl Fn(&App) -> bool + 'static,
    on_change: impl Fn(bool, &mut App) + 'static,
    is_dirty: impl Fn(&App) -> bool + 'static,
    reset: impl Fn(&mut App) + 'static,
) -> SettingField<SharedString> {
    let checked = Rc::new(checked);
    let on_change = Rc::new(on_change);
    SettingField::render(move |options, _window, cx| {
        let checked = checked.clone();
        let on_change = on_change.clone();
        Switch::new(id.clone())
            .accessibility_label(accessibility_label.clone())
            .checked(checked(cx))
            .disabled(options.is_disabled())
            .with_size(options.size())
            .focus_ring(false)
            .on_click(move |checked, _, cx| on_change(*checked, cx))
    })
    .on_reset(move |cx| is_dirty(cx), move |_, cx| reset(cx))
}

fn settings_dropdown_control(
    id: SharedString,
    accessibility_label: SharedString,
    options: Vec<(SharedString, SharedString)>,
    value: SharedStringGetter,
    on_change: SharedStringSetter,
    width: f32,
) -> impl Fn(&mut Window, &mut App) -> AnyElement {
    move |_window, cx| {
        let current_value = value(cx);
        let current_label = options
            .iter()
            .find(|(option, _)| option == &current_value)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| current_value.clone());
        let menu_options = options.clone();
        let on_change = on_change.clone();

        Button::new(id.clone())
            .accessibility_label(format!("{accessibility_label}: {current_label}"))
            .label(current_label)
            .dropdown_caret(true)
            .outline()
            .w(px(width))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                menu_options.iter().fold(menu, |menu, (option, label)| {
                    let on_change = on_change.clone();
                    let option = option.clone();
                    let selected = option == current_value;
                    menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(selected)
                            .on_click(move |_, _, cx| {
                                on_change(option.clone(), cx);
                            }),
                    )
                })
            })
            .into_any_element()
    }
}

fn settings_hotkey_control(
    id: &'static str,
    field: HotkeyField,
    view: Entity<StewardSettings>,
    focus: FocusHandle,
    recording_label: SharedString,
) -> impl Fn(&RenderOptions, &mut Window, &mut App) -> AnyElement + 'static {
    move |_options, window, cx| {
        let (recording, value, status) = {
            let settings = view.read(cx);
            let recording = settings.recording_hotkey == Some(field) && focus.is_focused(window);
            let value = if recording {
                recording_label.clone()
            } else {
                SharedString::from(hotkey_display(match field {
                    HotkeyField::Summon => &settings.summon_hotkey,
                    HotkeyField::Settings => &settings.settings_hotkey,
                }))
            };
            let status = match field {
                HotkeyField::Summon => settings.summon_hotkey_status.clone(),
                HotkeyField::Settings => settings.settings_hotkey_status.clone(),
            };
            (recording, value, status)
        };
        let click_focus = focus.clone();
        let click_view = view.clone();
        let key_view = view.clone();
        v_flex()
            .gap_1()
            .child(
                div()
                    .id(id)
                    .h(px(34.0))
                    .w(px(220.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(if recording {
                        cx.theme().ring
                    } else {
                        cx.theme().border
                    })
                    .bg(cx.theme().muted)
                    .text_sm()
                    .text_color(cx.theme().foreground)
                    .track_focus(&focus)
                    .tab_index(0)
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        click_focus.focus(window, cx);
                        click_view.update(cx, |settings, cx| {
                            settings.begin_hotkey_recording(field, cx);
                        });
                    })
                    .on_key_down(move |event, _, cx| {
                        if event.is_held {
                            return;
                        }
                        key_view.update(cx, |settings, cx| {
                            settings.record_hotkey(field, &event.keystroke, cx);
                        });
                    })
                    .child(value),
            )
            .when(!status.is_empty(), |this| {
                this.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(cx.theme().muted_foreground)
                        .child(status),
                )
            })
            .into_any_element()
    }
}

impl StewardSettings {
    pub(crate) fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        services: Arc<AppServices>,
        i18n: Rc<Localization>,
    ) -> Self {
        let language = services.locale();
        gpui_kit::component::set_locale(component_locale(&language));
        let accent = services.accent();
        let autostart = services.autostart();
        let hotkey = services.summon_hotkey();
        let settings_hotkey = services.settings_hotkey();
        let check_updates_on_startup = services.check_updates_on_startup();
        let summon_hotkey_focus = cx.focus_handle();
        let settings_hotkey_focus = cx.focus_handle();
        let plugin_search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(SharedString::from(i18n.translate("settings-plugin-search")))
        });
        let _plugin_search_subscription =
            cx.subscribe_in(&plugin_search, window, Self::on_plugin_search_event);
        services.plugin_management().sync_marketplace();

        Self {
            services,
            i18n,
            language,
            accent,
            autostart,
            summon_hotkey: hotkey,
            settings_hotkey,
            check_updates_on_startup,
            recording_hotkey: None,
            summon_hotkey_focus,
            settings_hotkey_focus,
            summon_hotkey_status: SharedString::default(),
            settings_hotkey_status: SharedString::default(),
            plugin_search,
            _plugin_search_subscription,
            expanded_plugin_capabilities: BTreeSet::new(),
            pending_update_dialog: false,
        }
    }

    fn toggle_plugin_capabilities(&mut self, plugin_id: String, cx: &mut Context<Self>) {
        if !self.expanded_plugin_capabilities.remove(&plugin_id) {
            self.expanded_plugin_capabilities.insert(plugin_id);
        }
        cx.notify();
    }

    fn on_plugin_search_event(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    }

    fn open_pending_update_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_update_dialog {
            return;
        }
        match self.services.update_port().state() {
            UpdateState::Available {
                latest_version,
                release_notes,
                ..
            } => {
                self.pending_update_dialog = false;
                open_update_available_dialog(
                    window,
                    self.services.clone(),
                    self.i18n.clone(),
                    latest_version,
                    release_notes,
                    cx,
                );
            }
            UpdateState::Checking => {}
            _ => self.pending_update_dialog = false,
        }
    }

    fn select_language(&mut self, language: String, cx: &mut Context<Self>) {
        gpui_kit::component::set_locale(component_locale(&language));
        self.language = language.clone();
        self.services
            .send_window_command(WindowCommand::SetLanguage(language));
        cx.notify();
    }

    fn select_accent(&mut self, accent: String, cx: &mut Context<Self>) {
        let Some(accent) = normalize_accent(&accent) else {
            return;
        };
        self.accent = accent.clone();
        self.services
            .send_window_command(WindowCommand::SetAccent(accent.clone()));
        apply_theme(cx, &accent);
        cx.notify();
    }

    fn begin_hotkey_recording(&mut self, field: HotkeyField, cx: &mut Context<Self>) {
        self.recording_hotkey = Some(field);
        *self.hotkey_status_mut(field) = SharedString::default();
        cx.notify();
    }

    fn record_hotkey(&mut self, field: HotkeyField, keystroke: &Keystroke, cx: &mut Context<Self>) {
        if self.recording_hotkey != Some(field) {
            return;
        }
        if matches!(keystroke.key.as_str(), "escape" | "tab") {
            self.recording_hotkey = None;
            *self.hotkey_status_mut(field) = SharedString::default();
            cx.notify();
            return;
        }
        if is_modifier_key(&keystroke.key) {
            cx.notify();
            return;
        }
        let Some(value) = hotkey_from_keystroke(keystroke) else {
            self.set_hotkey_invalid(field);
            cx.notify();
            return;
        };
        let conflicts = match field {
            HotkeyField::Summon => value == self.settings_hotkey,
            HotkeyField::Settings => value == self.summon_hotkey,
        };
        if conflicts {
            self.set_hotkey_invalid(field);
            cx.notify();
            return;
        }
        self.recording_hotkey = None;
        *self.hotkey_status_mut(field) = SharedString::default();
        match field {
            HotkeyField::Summon => {
                self.summon_hotkey = value.clone();
                self.services
                    .send_window_command(WindowCommand::SetSummonHotkey(value));
            }
            HotkeyField::Settings => {
                self.settings_hotkey = value.clone();
                self.services
                    .send_window_command(WindowCommand::SetSettingsHotkey(value));
            }
        }
        cx.notify();
    }

    fn hotkey_status_mut(&mut self, field: HotkeyField) -> &mut SharedString {
        match field {
            HotkeyField::Summon => &mut self.summon_hotkey_status,
            HotkeyField::Settings => &mut self.settings_hotkey_status,
        }
    }

    fn set_hotkey_invalid(&mut self, field: HotkeyField) {
        let message = self.i18n.translate("settings-hotkey-invalid");
        *self.hotkey_status_mut(field) = message.into();
        self.recording_hotkey = None;
    }
}

impl Render for StewardSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.open_pending_update_dialog(window, cx);
        window.set_window_title(&format!("Steward {}", self.i18n.translate("app-settings")));
        let view = cx.entity();
        let services = self.services.clone();
        let language_options = LANGUAGES
            .iter()
            .map(|(code, name)| (SharedString::from(*code), SharedString::from(*name)))
            .collect::<Vec<_>>();
        let accent_options = ACCENTS
            .iter()
            .map(|(value, name, _)| {
                (
                    SharedString::from(*value),
                    SharedString::from(self.i18n.translate(name)),
                )
            })
            .collect::<Vec<_>>();

        let language_value_view = view.clone();
        let language_set_view = view.clone();
        let language_dirty_view = view.clone();
        let language_reset_view = view.clone();
        let autostart_checked_view = view.clone();
        let autostart_set_view = view.clone();
        let autostart_services = services.clone();
        let autostart_dirty = view.clone();
        let autostart_reset_view = view.clone();
        let autostart_reset_services = services.clone();
        let updates_checked_view = view.clone();
        let updates_set_view = view.clone();
        let updates_services = services.clone();
        let updates_dirty = view.clone();
        let updates_reset_view = view.clone();
        let updates_reset_services = services.clone();
        let accent_value = view.clone();
        let accent_set = view.clone();
        let summon_hotkey_view = view.clone();
        let settings_hotkey_view = view.clone();
        let language_title = SharedString::from(self.i18n.translate("settings-language"));
        let autostart_title = SharedString::from(self.i18n.translate("settings-launch-at-startup"));
        let updates_title =
            SharedString::from(self.i18n.translate("settings-update-check-on-startup"));
        let summon_hotkey_title = SharedString::from(self.i18n.translate("settings-global-hotkey"));
        let settings_hotkey_title =
            SharedString::from(self.i18n.translate("settings-settings-hotkey"));
        let language_value: SharedStringGetter =
            Rc::new(move |cx| SharedString::from(language_value_view.read(cx).language.clone()));
        let language_set: SharedStringSetter = Rc::new(move |value, cx| {
            let language = value.to_string();
            language_set_view.update(cx, |settings, cx| {
                settings.select_language(language, cx);
            });
        });
        let autostart_checked: BoolGetter =
            Rc::new(move |cx| autostart_checked_view.read(cx).autostart);
        let autostart_set: BoolSetter = Rc::new(move |enabled, cx| {
            autostart_services.send_window_command(WindowCommand::SetAutostart(enabled));
            autostart_set_view.update(cx, |settings, cx| {
                settings.autostart = enabled;
                cx.notify();
            });
        });
        let updates_checked: BoolGetter =
            Rc::new(move |cx| updates_checked_view.read(cx).check_updates_on_startup);
        let updates_set: BoolSetter = Rc::new(move |enabled, cx| {
            updates_services.send_window_command(WindowCommand::SetCheckUpdatesOnStartup(enabled));
            updates_set_view.update(cx, |settings, cx| {
                settings.check_updates_on_startup = enabled;
                cx.notify();
            });
        });
        let hotkey_recording_label =
            SharedString::from(self.i18n.translate("settings-hotkey-recording"));
        let plugin_port = services.plugin_management();
        let plugin_snapshot = plugin_port.snapshot();
        let developer_diagnostics = services.developer_diagnostics();
        let plugin_i18n = self.i18n.clone();
        let plugin_search = self.plugin_search.clone();
        let plugin_preference_groups = render_plugin_preferences(
            plugin_port.clone(),
            &plugin_snapshot,
            &self.i18n,
            &self.language,
        );
        Settings::new(SharedString::from(format!(
            "steward-settings-{}",
            self.language
        )))
        .sidebar_width(px(190.0))
        .sidebar_size_range(px(160.0)..px(260.0))
        .pages(vec![
            SettingPage::new(self.i18n.translate("settings-general"))
                .default_open(true)
                .icon(Icon::new(IconName::Settings2))
                .group(
                    SettingGroup::new()
                        .variant(GroupBoxVariant::Normal)
                        .item(
                            settings_row(
                                language_title.clone(),
                                settings_dropdown_control(
                                    "settings-language-dropdown".into(),
                                    language_title.clone(),
                                    language_options,
                                    language_value,
                                    language_set,
                                    132.0,
                                ),
                            )
                            .on_reset(
                                move |cx| language_dirty_view.read(cx).language != "en",
                                move |_, cx| {
                                    language_reset_view.update(cx, |settings, cx| {
                                        settings.select_language("en".into(), cx);
                                    });
                                },
                            ),
                        )
                        .item(
                            settings_row(
                                autostart_title.clone(),
                                settings_switch_control(
                                    "settings-autostart-switch".into(),
                                    autostart_title.clone(),
                                    autostart_checked,
                                    autostart_set,
                                ),
                            )
                            .on_reset(
                                move |cx| autostart_dirty.read(cx).autostart,
                                move |_, cx| {
                                    if autostart_reset_view.read(cx).autostart {
                                        autostart_reset_services.send_window_command(
                                            WindowCommand::SetAutostart(false),
                                        );
                                        autostart_reset_view.update(cx, |settings, cx| {
                                            settings.autostart = false;
                                            cx.notify();
                                        });
                                    }
                                },
                            ),
                        )
                        .item(
                            settings_row(
                                updates_title.clone(),
                                settings_switch_control(
                                    "settings-update-switch".into(),
                                    updates_title.clone(),
                                    updates_checked,
                                    updates_set,
                                ),
                            )
                            .on_reset(
                                move |cx| !updates_dirty.read(cx).check_updates_on_startup,
                                move |_, cx| {
                                    if !updates_reset_view.read(cx).check_updates_on_startup {
                                        updates_reset_services.send_window_command(
                                            WindowCommand::SetCheckUpdatesOnStartup(true),
                                        );
                                        updates_reset_view.update(cx, |settings, cx| {
                                            settings.check_updates_on_startup = true;
                                            cx.notify();
                                        });
                                    }
                                },
                            ),
                        ),
                ),
            SettingPage::new(self.i18n.translate("settings-appearance"))
                .icon(Icon::new(IconName::Palette))
                .group(
                    SettingGroup::new().item(SettingItem::new(
                        self.i18n.translate("settings-accent-color"),
                        SettingField::dropdown(
                            accent_options,
                            move |cx| SharedString::from(accent_value.read(cx).accent.clone()),
                            move |value, cx| {
                                let accent = value.to_string();
                                accent_set.update(cx, |settings, cx| {
                                    settings.select_accent(accent, cx);
                                });
                            },
                        )
                        .default_value(SharedString::from("#863bff")),
                    )),
                ),
            SettingPage::new(self.i18n.translate("settings-hotkeys"))
                .icon(Icon::default().data(include_bytes!("../../../assets/icons/keyboard.svg")))
                .group(
                    SettingGroup::new()
                        .variant(GroupBoxVariant::Normal)
                        .item(SettingItem::new(
                            summon_hotkey_title,
                            SettingField::render(settings_hotkey_control(
                                "summon-hotkey-recorder",
                                HotkeyField::Summon,
                                summon_hotkey_view,
                                self.summon_hotkey_focus.clone(),
                                hotkey_recording_label.clone(),
                            )),
                        ))
                        .item(SettingItem::new(
                            settings_hotkey_title,
                            SettingField::render(settings_hotkey_control(
                                "settings-hotkey-recorder",
                                HotkeyField::Settings,
                                settings_hotkey_view,
                                self.settings_hotkey_focus.clone(),
                                hotkey_recording_label,
                            )),
                        )),
                ),
            SettingPage::new(self.i18n.translate("settings-plugins"))
                .icon(Icon::new(IconName::Puzzle))
                .description(self.i18n.translate("settings-plugins-description"))
                .group(SettingGroup::new().item(SettingItem::render({
                    let port = plugin_port.clone();
                    let snapshot = plugin_snapshot.clone();
                    let developer_diagnostics = developer_diagnostics.clone();
                    let i18n = plugin_i18n.clone();
                    let plugin_search = plugin_search.clone();
                    let plugin_settings = view.clone();
                    move |_options, _window, cx| {
                        render_plugins(
                            port.clone(),
                            snapshot.clone(),
                            developer_diagnostics.clone(),
                            i18n.clone(),
                            &plugin_search,
                            &plugin_settings,
                            cx,
                        )
                    }
                })))
                .groups(plugin_preference_groups)
                .group(SettingGroup::new().item(SettingItem::render({
                    let port = plugin_port;
                    let snapshot = plugin_snapshot;
                    let i18n = plugin_i18n;
                    let plugin_search = plugin_search;
                    move |_options, _window, cx| {
                        let query = plugin_search.read(cx).value().trim().to_lowercase();
                        render_marketplace(
                            port.clone(),
                            &snapshot,
                            &i18n,
                            &query,
                            snapshot.busy,
                            developer_diagnostics.is_enabled(),
                            cx,
                        )
                    }
                }))),
            SettingPage::new(self.i18n.translate("settings-about"))
                .resettable(false)
                .icon(Icon::new(IconName::Info))
                .group(SettingGroup::new().variant(GroupBoxVariant::Normal).item(
                    SettingItem::render({
                        let services = services.clone();
                        let i18n = self.i18n.clone();
                        let settings = view.clone();
                        move |_options, _window, cx| {
                            render_about_updates(
                                services.clone(),
                                i18n.clone(),
                                settings.clone(),
                                cx,
                            )
                        }
                    }),
                )),
        ])
    }
}

fn render_plugin_preferences(
    port: PluginManagementPort,
    snapshot: &PluginManagementSnapshot,
    i18n: &Localization,
    locale: &str,
) -> Vec<SettingGroup> {
    snapshot
        .catalog
        .installed
        .iter()
        .filter(|plugin| !plugin.manifest.preferences.is_empty())
        .map(|plugin| {
            let plugin_id = plugin.manifest.id.clone();
            let items = plugin
                .manifest
                .preferences
                .fields
                .iter()
                .map(|field| {
                    let title = preference_title(&plugin_id, field, locale, i18n);
                    let description = preference_description(&plugin_id, field, locale, i18n);
                    let field_item = match field.kind {
                        PluginPreferenceKind::Boolean => {
                            let read_port = port.clone();
                            let write_port = port.clone();
                            let dirty_port = port.clone();
                            let reset_port = port.clone();
                            let read_plugin = plugin_id.clone();
                            let write_plugin = plugin_id.clone();
                            let dirty_plugin = plugin_id.clone();
                            let reset_plugin = plugin_id.clone();
                            let read_key = field.key.clone();
                            let write_key = field.key.clone();
                            let dirty_key = field.key.clone();
                            let reset_key = field.key.clone();
                            let title = SharedString::from(title.clone());
                            let switch_id = SharedString::from(format!(
                                "plugin-preference-switch-{}-{}",
                                plugin_id, field.key
                            ));
                            let default = field
                                .default
                                .as_ref()
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false);
                            SettingItem::new(
                                title.clone(),
                                settings_switch(
                                    switch_id,
                                    title,
                                    move |_| {
                                        read_port
                                            .snapshot()
                                            .preferences
                                            .get(&read_plugin)
                                            .and_then(|values| values.get(&read_key))
                                            .and_then(serde_json::Value::as_bool)
                                            .unwrap_or(false)
                                    },
                                    move |enabled, _| {
                                        write_port.set_preference(
                                            write_plugin.clone(),
                                            write_key.clone(),
                                            serde_json::json!(enabled),
                                        );
                                    },
                                    move |_| {
                                        let enabled = dirty_port
                                            .snapshot()
                                            .preferences
                                            .get(&dirty_plugin)
                                            .and_then(|values| values.get(&dirty_key))
                                            .and_then(serde_json::Value::as_bool)
                                            .unwrap_or(default);
                                        enabled != default
                                    },
                                    move |_| {
                                        let enabled = reset_port
                                            .snapshot()
                                            .preferences
                                            .get(&reset_plugin)
                                            .and_then(|values| values.get(&reset_key))
                                            .and_then(serde_json::Value::as_bool)
                                            .unwrap_or(default);
                                        if enabled != default {
                                            reset_port.set_preference(
                                                reset_plugin.clone(),
                                                reset_key.clone(),
                                                serde_json::json!(default),
                                            );
                                        }
                                    },
                                ),
                            )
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
                            let read_port = port.clone();
                            let write_port = port.clone();
                            let read_plugin = plugin_id.clone();
                            let write_plugin = plugin_id.clone();
                            let read_key = field.key.clone();
                            let write_key = field.key.clone();
                            let default = field
                                .default
                                .as_ref()
                                .and_then(serde_json::Value::as_str)
                                .or_else(|| {
                                    field.options.first().map(|option| option.value.as_str())
                                })
                                .unwrap_or_default()
                                .to_owned();
                            SettingItem::new(
                                title,
                                SettingField::dropdown(
                                    options,
                                    move |_| {
                                        SharedString::from(
                                            read_port
                                                .snapshot()
                                                .preferences
                                                .get(&read_plugin)
                                                .and_then(|values| values.get(&read_key))
                                                .and_then(serde_json::Value::as_str)
                                                .unwrap_or_default(),
                                        )
                                    },
                                    move |value, _| {
                                        write_port.set_preference(
                                            write_plugin.clone(),
                                            write_key.clone(),
                                            serde_json::json!(value.to_string()),
                                        );
                                    },
                                )
                                .default_value(SharedString::from(default)),
                            )
                        }
                        PluginPreferenceKind::Text
                        | PluginPreferenceKind::Folder
                        | PluginPreferenceKind::Application => {
                            let read_port = port.clone();
                            let write_port = port.clone();
                            let read_plugin = plugin_id.clone();
                            let write_plugin = plugin_id.clone();
                            let read_key = field.key.clone();
                            let write_key = field.key.clone();
                            let default = field
                                .default
                                .as_ref()
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or_default()
                                .to_owned();
                            SettingItem::new(
                                title,
                                SettingField::input(
                                    move |_| {
                                        SharedString::from(
                                            read_port
                                                .snapshot()
                                                .preferences
                                                .get(&read_plugin)
                                                .and_then(|values| values.get(&read_key))
                                                .and_then(serde_json::Value::as_str)
                                                .unwrap_or_default(),
                                        )
                                    },
                                    move |value, _| {
                                        write_port.set_preference(
                                            write_plugin.clone(),
                                            write_key.clone(),
                                            serde_json::json!(value.to_string()),
                                        );
                                    },
                                )
                                .default_value(SharedString::from(default)),
                            )
                        }
                    };
                    match description {
                        Some(description) => field_item.description(description),
                        None => field_item,
                    }
                })
                .collect::<Vec<_>>();
            SettingGroup::new()
                .title(replace_placeholder(
                    i18n.translate("settings-plugin-preferences-title"),
                    "plugin",
                    &plugin.manifest.name,
                ))
                .description(i18n.translate("settings-plugin-preferences-description"))
                .items(items)
        })
        .collect()
}

fn preference_title(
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

fn preference_description(
    plugin_id: &str,
    field: &PluginPreferenceField,
    locale: &str,
    i18n: &Localization,
) -> Option<String> {
    if let Some(description) = field
        .localization_for(locale)
        .and_then(|localization| localization.description.as_ref())
    {
        return Some(description.clone());
    }
    builtin_preference_description_key(plugin_id, &field.key)
        .map(|key| i18n.translate(key))
        .or_else(|| field.description.clone())
}

fn preference_option_label(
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

fn builtin_preference_title_key(plugin_id: &str, field_key: &str) -> Option<&'static str> {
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

fn builtin_preference_description_key(plugin_id: &str, field_key: &str) -> Option<&'static str> {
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

fn builtin_preference_option_key(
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

fn render_plugin_icon(icon: Option<&str>, cx: &App) -> AnyElement {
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

fn render_section_heading(title: String, count: usize, cx: &App) -> AnyElement {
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

fn latest_marketplace_entry<'a>(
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

fn plugin_author(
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

fn plugin_matches_query(plugin: &InstalledPlugin, author: &str, query: &str) -> bool {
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

fn compact_identifier(value: &str) -> String {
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

fn render_plugins(
    port: PluginManagementPort,
    snapshot: PluginManagementSnapshot,
    developer_diagnostics: DeveloperDiagnosticsPort,
    i18n: Rc<Localization>,
    plugin_search: &Entity<InputState>,
    settings: &Entity<StewardSettings>,
    cx: &mut App,
) -> impl IntoElement {
    let developer_mode = developer_diagnostics.is_enabled();
    let busy = snapshot.busy;
    let expanded_plugin_capabilities = settings.read(cx).expanded_plugin_capabilities.clone();
    let query = plugin_search.read(cx).value().trim().to_lowercase();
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
            plugin_matches_query(plugin, &author, &query)
        })
        .collect::<Vec<_>>();
    let mut content = v_flex().gap_4().w_full().child(
        div()
            .w_full()
            .on_mouse_down_out(|_, window, cx| window.blur(cx))
            .child(
                Input::new(plugin_search)
                    .id("plugins-search")
                    .prefix(
                        Icon::new(IconName::Search)
                            .size(px(16.0))
                            .text_color(cx.theme().muted_foreground),
                    )
                    .cleanable(true)
                    .w_full(),
            ),
    );
    let refresh_port = port.clone();
    let mut actions = h_flex().w_full().flex_wrap().gap_2().child(
        Button::new("plugin-marketplace-refresh")
            .label(i18n.translate("settings-plugin-sync-marketplace"))
            .primary()
            .compact()
            .disabled(busy)
            .on_click(move |_, _, _| refresh_port.sync_marketplace()),
    );
    if developer_mode {
        let install_zip_port = port.clone();
        let install_directory_port = port.clone();
        let install_zip_title = i18n.translate("settings-plugin-install-package");
        let install_directory_title = install_zip_title.clone();
        actions = actions
            .child(
                Button::new("plugin-install-zip")
                    .label(i18n.translate("settings-plugin-install-zip"))
                    .outline()
                    .compact()
                    .disabled(busy)
                    .on_click(move |_, window, cx| {
                        prompt_for_plugin_package(
                            window,
                            cx,
                            install_zip_port.clone(),
                            true,
                            install_zip_title.clone(),
                        );
                    }),
            )
            .child(
                Button::new("plugin-install-directory")
                    .label(i18n.translate("settings-plugin-install-directory"))
                    .outline()
                    .compact()
                    .disabled(busy)
                    .on_click(move |_, window, cx| {
                        prompt_for_plugin_package(
                            window,
                            cx,
                            install_directory_port.clone(),
                            false,
                            install_directory_title.clone(),
                        );
                    }),
            );
    }
    content = content.child(actions);

    let auto_update_label =
        SharedString::from(i18n.translate("settings-plugin-auto-update-official"));
    let auto_update_description =
        SharedString::from(i18n.translate("settings-plugin-auto-update-official-description"));
    let auto_update_checked = snapshot.official_plugin_auto_update;
    let auto_update_port = port.clone();
    let auto_update_switch = Switch::new("plugin-auto-update-official")
        .accessibility_label(auto_update_label.clone())
        .checked(auto_update_checked)
        .focus_ring(false)
        .on_click(move |checked, _, _| {
            auto_update_port.set_official_plugin_auto_update(*checked);
        });
    content = content.child(
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_size(px(14.0)).child(auto_update_label))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(cx.theme().muted_foreground)
                            .child(auto_update_description),
                    ),
            )
            .child(auto_update_switch),
    );

    if let Some(status) = snapshot.marketplace_refresh {
        let message_id =
            match status {
                MarketplaceRefreshStatus::Updated => "settings-plugin-marketplace-updated",
                MarketplaceRefreshStatus::UpToDate => "settings-plugin-marketplace-current",
                MarketplaceRefreshStatus::Unavailable => {
                    if snapshot.catalog.marketplace.entries.iter().any(|entry| {
                        entry.source == steward_plugin_store::MarketplaceSource::Remote
                    }) {
                        "settings-plugin-marketplace-offline-saved"
                    } else {
                        "settings-plugin-marketplace-offline"
                    }
                }
            };
        content = content.child(
            div()
                .text_size(px(12.0))
                .text_color(if status == MarketplaceRefreshStatus::Updated {
                    cx.theme().primary
                } else {
                    cx.theme().muted_foreground
                })
                .child(i18n.translate(message_id)),
        );
    }

    if let Some(message) = &snapshot.message {
        content = content.child(
            div()
                .text_size(px(12.0))
                .text_color(cx.theme().primary)
                .child(message.clone()),
        );
    }
    if let Some(error) = &snapshot.error {
        content = content.child(
            div()
                .text_size(px(12.0))
                .text_color(cx.theme().danger)
                .child(error.clone()),
        );
    }
    for error in &snapshot.catalog.marketplace_errors {
        content = content.child(
            div()
                .text_size(px(12.0))
                .text_color(cx.theme().danger)
                .child(error.clone()),
        );
    }
    if let Some(revocations) = &snapshot.catalog.revocations {
        content = content.child(
            div()
                .text_size(px(12.0))
                .text_color(cx.theme().muted_foreground)
                .child(format!(
                    "{} {}",
                    i18n.translate("settings-plugin-revocations"),
                    revocations.sequence
                )),
        );
    }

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
    let mut installed_cards = v_flex().w_full().gap_2();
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
            .map(str::to_owned)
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
                    && marketplace_publisher_matches(
                        plugin
                            .inspection
                            .as_ref()
                            .and_then(|inspection| inspection.publisher_key_id.as_deref()),
                        &entry.publisher_key_id,
                    )
            })
            .max_by(|left, right| {
                compare_versions(&left.version, &right.version)
                    .then_with(|| left.build.cmp(&right.build))
            })
            .cloned()
            .map(|entry| MarketplaceRequest::from(&entry));
        let update_port = port.clone();
        let remove_port = port.clone();
        let rollback_port = port.clone();
        let reload_port = port.clone();
        let rollback_id = plugin_id.clone();
        let remove_id = plugin_id.clone();
        let remove_name = plugin.manifest.name.clone();
        let remove_i18n = i18n.clone();
        let reload_id = plugin_id.clone();
        let rollback_version = plugin
            .history
            .first()
            .map(|history| history.version.as_str())
            .unwrap_or_default();
        let mut actions = h_flex().flex_wrap().gap_1();
        if let Some(update_request) = update {
            actions = actions.child(
                Button::new(format!("plugin-update-{plugin_id}"))
                    .label(i18n.translate("settings-plugin-update"))
                    .primary()
                    .compact()
                    .disabled(busy)
                    .on_click(move |_, _, _| update_port.update(update_request.clone())),
            );
        }
        if !rollback_version.is_empty() {
            let label = format!(
                "{} {rollback_version}",
                i18n.translate("settings-plugin-rollback")
            );
            actions = actions.child(
                Button::new(format!("plugin-rollback-{plugin_id}"))
                    .label(label)
                    .outline()
                    .compact()
                    .disabled(busy)
                    .on_click(move |_, _, _| rollback_port.rollback(rollback_id.clone())),
            );
        }
        if developer_mode {
            actions = actions.child(
                Button::new(format!("plugin-reload-{plugin_id}"))
                    .label(i18n.translate("settings-plugin-reload"))
                    .outline()
                    .compact()
                    .disabled(busy)
                    .on_click(move |_, _, _| reload_port.reload_developer(&reload_id)),
            );
        }
        let capabilities = snapshot
            .capabilities
            .get(&plugin_id)
            .cloned()
            .unwrap_or_default();
        let audit = snapshot
            .capability_audit
            .get(&plugin_id)
            .cloned()
            .unwrap_or_default();
        let pending_review = !plugin.history.is_empty()
            && capabilities
                .iter()
                .any(|capability| capability.needs_user_grant() && capability.release_allowed);
        let mut card = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap_3()
            .p_3()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(if pending_review {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .bg(cx.theme().background)
            .hover(|this| this.bg(cx.theme().muted.opacity(0.65)))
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
                                    .w_full()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .min_w(px(0.0))
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(14.0))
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
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(description),
                            ),
                    ),
            )
            .child(render_installed_capabilities(
                InstalledCapabilityView {
                    port: port.clone(),
                    settings: settings.clone(),
                    plugin_id: &plugin_id,
                    plugin_name: &plugin.manifest.name,
                    publisher: &author,
                    capabilities,
                    audit,
                    pending_review,
                    expanded: expanded_plugin_capabilities.contains(&plugin_id),
                    busy,
                    i18n: &i18n,
                },
                cx,
            ));
        card = card.child(
            h_flex()
                .w_full()
                .items_end()
                .justify_between()
                .gap_2()
                .child(actions)
                .child(
                    div()
                        .id(format!("plugin-remove-{plugin_id}"))
                        .size(px(28.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .text_color(cx.theme().muted_foreground)
                        .aria_label(i18n.translate("settings-plugin-remove"))
                        .cursor_pointer()
                        .hover(|this| {
                            this.bg(cx.theme().danger.opacity(0.12))
                                .text_color(cx.theme().danger)
                        })
                        .on_click(move |_, window, cx| {
                            if !busy {
                                open_remove_plugin_dialog(
                                    window,
                                    cx,
                                    remove_port.clone(),
                                    remove_id.clone(),
                                    remove_name.clone(),
                                    remove_i18n.clone(),
                                );
                            }
                        })
                        .child(
                            Icon::default()
                                .data(include_bytes!("../../../assets/icons/trash.svg"))
                                .size(px(16.0)),
                        ),
                ),
        );
        installed_cards = installed_cards.child(card);
    }

    content = content.child(installed_cards);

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

fn prompt_for_plugin_package(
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

fn render_marketplace(
    port: PluginManagementPort,
    snapshot: &PluginManagementSnapshot,
    i18n: &Localization,
    query: &str,
    busy: bool,
    developer_mode: bool,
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
        i18n.translate("settings-plugin-marketplace"),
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

    let mut cards = v_flex().w_full().gap_2();
    for entry in matching {
        let install_port = port.clone();
        let install_request = MarketplaceRequest::from(&entry);
        let source_label = match entry.source {
            MarketplaceSource::Local => i18n.translate("settings-plugin-local"),
            MarketplaceSource::Remote => i18n.translate("settings-plugin-remote"),
        };
        let channel_label = entry
            .channel
            .as_deref()
            .filter(|channel| *channel == "preview")
            .map(|_| i18n.translate("settings-plugin-preview-channel"));
        let description = if entry.description.trim().is_empty() {
            i18n.translate("settings-plugin-no-description")
        } else {
            entry.description.clone()
        };
        let author = entry
            .author
            .as_deref()
            .filter(|author| !author.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| i18n.translate("settings-plugin-unknown-publisher"));
        let mut card = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap_3()
            .p_3()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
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
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .min_w(px(0.0))
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(14.0))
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
                                    ),
                            )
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
            );
        if developer_mode && !entry.categories.is_empty() {
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .text_color(cx.theme().muted_foreground)
                    .child(entry.categories.join(" · ")),
            );
        }
        if developer_mode {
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
        let compatible = marketplace_entry_is_compatible(&entry);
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
        card = card.child(render_marketplace_access(&entry.capabilities, i18n, cx));
        if let Some(channel) = channel_label {
            card = card.child(div().text_size(px(10.0)).child(channel));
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
        card = card.child(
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
                    .on_click(move |_, _, _| install_port.install(install_request.clone())),
            ),
        );
        cards = cards.child(card);
    }
    content.child(cards).into_any_element()
}

fn marketplace_matches_query(entry: &MarketplaceEntry, query: &str) -> bool {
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

fn marketplace_entry_is_compatible(entry: &MarketplaceEntry) -> bool {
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

fn marketplace_entry_is_newer(
    entry: &MarketplaceEntry,
    installed_version: &str,
    installed_build: u64,
) -> bool {
    let version_order = compare_versions(&entry.version, installed_version);
    version_order.is_gt() || (version_order.is_eq() && entry.build > installed_build)
}

fn marketplace_publisher_matches(
    installed_publisher: Option<&str>,
    candidate_publisher: &str,
) -> bool {
    installed_publisher
        .is_some_and(|publisher| !publisher.is_empty() && publisher == candidate_publisher)
}

/// One line naming what the plugin needs access to. The decision itself is
/// made in the consent dialog on first launch.
fn render_marketplace_access(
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

struct InstalledCapabilityView<'a> {
    port: PluginManagementPort,
    settings: Entity<StewardSettings>,
    plugin_id: &'a str,
    plugin_name: &'a str,
    publisher: &'a str,
    capabilities: Vec<PluginCapabilitySnapshot>,
    audit: Vec<PluginCapabilityAuditSnapshot>,
    pending_review: bool,
    expanded: bool,
    busy: bool,
    i18n: &'a Rc<Localization>,
}

fn render_installed_capabilities(view: InstalledCapabilityView<'_>, cx: &App) -> AnyElement {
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
    // A version with not-yet-allowed permissions opens with its details shown.
    let show_details = expanded ^ pending_review;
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
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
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

fn open_remove_plugin_dialog(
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

fn open_denied_capability_dialog(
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

fn render_developer_diagnostics(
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

fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    match (semver::Version::parse(left), semver::Version::parse(right)) {
        (Ok(left), Ok(right)) => left.cmp(&right),
        _ => left.cmp(right),
    }
}

fn render_about_updates(
    services: Arc<AppServices>,
    i18n: Rc<Localization>,
    settings: Entity<StewardSettings>,
    cx: &mut App,
) -> impl IntoElement {
    let state = services.update_port().state();
    let busy = state.is_busy();
    let has_update = state.has_update();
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
    let mut buttons = h_flex().gap_2().flex_shrink_0();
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
    if has_update {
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
                                .bg(cx.theme().background)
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
                        .bg(cx.theme().background)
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

fn open_update_available_dialog(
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

pub(crate) fn init_ui(cx: &mut App, accent: &str) {
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    apply_theme(cx, accent);
}

pub(crate) fn apply_theme(cx: &mut App, accent: &str) {
    let accent = parse_hex_color(accent).unwrap_or(palette::ACCENT);
    Theme::update(cx, |theme| {
        theme.colors.background = rgb(palette::SETTINGS_BACKGROUND).into();
        theme.colors.foreground = rgb(palette::FOREGROUND).into();
        theme.colors.border = rgb(palette::BORDER).into();
        theme.colors.input = rgb(palette::BORDER).into();
        theme.colors.group_box = rgb(palette::BACKGROUND_ALT).into();
        theme.colors.group_box_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.muted = rgb(palette::BACKGROUND_ALT).into();
        theme.colors.muted_foreground = rgb(palette::MUTED_FOREGROUND).into();
        theme.colors.primary = rgb(accent).into();
        theme.colors.primary_active = rgb(accent).into();
        theme.colors.primary_hover = rgb(accent).into();
        theme.colors.ring = rgb(accent).into();
        theme.colors.caret = rgb(accent).into();
        theme.colors.switch = rgb(palette::SWITCH_TRACK_OFF).into();
        theme.colors.switch_thumb = rgb(palette::SWITCH_THUMB).into();
        theme.colors.sidebar = rgb(palette::SETTINGS_BACKGROUND).into();
        theme.colors.sidebar_accent = rgb(palette::BACKGROUND_ALT).into();
        theme.colors.sidebar_accent_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.sidebar_border = rgb(palette::BORDER).into();
        theme.colors.sidebar_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.sidebar_primary = rgb(accent).into();
        theme.colors.sidebar_primary_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.title_bar = rgb(palette::SETTINGS_BACKGROUND).into();
        theme.colors.title_bar_border = rgb(palette::BORDER).into();
        theme.radius = px(8.0);
        theme.radius_lg = px(10.0);
    });
}

fn normalize_accent(value: &str) -> Option<String> {
    let hex = value.trim().trim_start_matches('#');
    (hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_lowercase()))
}

fn hotkey_display(value: &str) -> String {
    value.to_ascii_uppercase()
}

fn is_modifier_key(key: &str) -> bool {
    matches!(
        key,
        "control" | "ctrl" | "alt" | "shift" | "platform" | "super" | "win" | "function" | "fn"
    )
}

pub(crate) fn hotkey_from_keystroke(keystroke: &Keystroke) -> Option<String> {
    if is_modifier_key(&keystroke.key) {
        return None;
    }

    let has_modifier = keystroke.modifiers.control
        || keystroke.modifiers.alt
        || keystroke.modifiers.shift
        || keystroke.modifiers.platform;
    if !has_modifier && !is_function_key(&keystroke.key) {
        return None;
    }

    let mut parts = Vec::with_capacity(5);
    if keystroke.modifiers.control {
        parts.push("control");
    }
    if keystroke.modifiers.alt {
        parts.push("alt");
    }
    if keystroke.modifiers.shift {
        parts.push("shift");
    }
    if keystroke.modifiers.platform {
        parts.push("super");
    }
    parts.push(&keystroke.key);

    parts
        .join("+")
        .parse::<global_hotkey::hotkey::HotKey>()
        .ok()
        .map(|hotkey| hotkey.into_string())
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('f').is_some_and(|number| {
        number
            .parse::<u8>()
            .is_ok_and(|number| (1..=24).contains(&number))
    })
}

fn parse_hex_color(value: &str) -> Option<u32> {
    let value = value.trim().trim_start_matches('#');
    (value.len() == 6)
        .then(|| u32::from_str_radix(value, 16).ok())
        .flatten()
}

fn component_locale(language: &str) -> &'static str {
    match language {
        "zh" => "zh-CN",
        _ => "en",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AssetSource as _, Modifiers};
    use steward_plugin_registry::{
        PluginCommand, PluginManifest, Trigger, TriggerType, PACKAGE_FILE, SCHEMA_VERSION,
    };

    #[test]
    fn recorded_keystroke_becomes_a_persistable_hotkey() {
        let keystroke = Keystroke {
            modifiers: Modifiers {
                control: true,
                alt: true,
                ..Default::default()
            },
            key: "space".into(),
            key_char: None,
        };

        assert_eq!(
            hotkey_from_keystroke(&keystroke).as_deref(),
            Some("control+alt+Space")
        );
    }

    #[test]
    fn ctrl_comma_is_a_persistable_settings_shortcut() {
        let keystroke = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            key: ",".into(),
            key_char: None,
        };

        assert_eq!(
            hotkey_from_keystroke(&keystroke).as_deref(),
            Some("control+Comma")
        );
        assert_eq!(
            hotkey_from_keystroke(&Keystroke::parse("ctrl-,").unwrap()).as_deref(),
            Some("control+Comma")
        );
    }

    #[test]
    fn modifier_keys_do_not_replace_the_hotkey() {
        let keystroke = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            key: "control".into(),
            key_char: None,
        };

        assert_eq!(hotkey_from_keystroke(&keystroke), None);
    }

    #[test]
    fn plain_letters_are_not_global_hotkeys() {
        let keystroke = Keystroke {
            modifiers: Modifiers::default(),
            key: "a".into(),
            key_char: Some("a".into()),
        };

        assert_eq!(hotkey_from_keystroke(&keystroke), None);
    }

    #[test]
    fn function_keys_can_be_used_without_modifiers() {
        let keystroke = Keystroke {
            modifiers: Modifiers::default(),
            key: "f8".into(),
            key_char: None,
        };

        assert_eq!(hotkey_from_keystroke(&keystroke).as_deref(), Some("F8"));
    }

    #[test]
    fn plugin_page_lucide_icon_is_bundled() {
        assert_eq!(IconName::Puzzle.path(), "icons/puzzle.svg");
        assert!(gpui_kit::assets::AllAssets
            .load("icons/puzzle.svg")
            .unwrap()
            .is_some());
    }

    #[test]
    fn official_plugins_use_the_official_author_label() {
        let snapshot = PluginManagementSnapshot::default();
        let i18n = Localization::new_with_language(Some("zh")).unwrap();
        assert_eq!(
            plugin_author(&snapshot, "it.aspirin.calendar", None, None, None, &i18n),
            "官方"
        );
        assert_eq!(
            plugin_author(
                &snapshot,
                "com.example.plugin",
                Some("Repository Author"),
                None,
                None,
                &i18n
            ),
            "Repository Author"
        );
    }

    #[test]
    fn marketplace_updates_require_the_installed_publisher() {
        assert!(marketplace_publisher_matches(
            Some("6d1eab8616ff0aea"),
            "6d1eab8616ff0aea"
        ));
        assert!(!marketplace_publisher_matches(
            Some("698f6c20c98ffa4d"),
            "6d1eab8616ff0aea"
        ));
        assert!(!marketplace_publisher_matches(None, "6d1eab8616ff0aea"));
    }

    #[test]
    fn released_official_preferences_have_hosted_translations() {
        let field: PluginPreferenceField = serde_json::from_value(serde_json::json!({
            "key": "weekStartsOn",
            "title": "Week starts on",
            "description": "Choose whether calendar weeks begin on Monday or Sunday.",
            "type": "select",
            "options": [
                { "value": "monday", "label": "Monday" },
                { "value": "sunday", "label": "Sunday" }
            ]
        }))
        .unwrap();
        let i18n = Localization::new_with_language(Some("zh")).unwrap();

        assert_eq!(
            preference_title("it.aspirin.calendar", &field, "zh", &i18n),
            "每周起始日"
        );
        assert_eq!(
            preference_description("it.aspirin.calendar", &field, "zh", &i18n).as_deref(),
            Some("选择每周从星期一还是星期日开始。")
        );
        assert_eq!(
            preference_option_label(
                "it.aspirin.calendar",
                &field,
                &field.options[0],
                "zh",
                &i18n
            ),
            "星期一"
        );
    }

    #[test]
    fn plugin_search_matches_metadata_and_commands() {
        let plugin = InstalledPlugin {
            manifest: PluginManifest {
                schema_version: SCHEMA_VERSION,
                id: "com.example.notes".into(),
                name: "Notes".into(),
                author: Some("Repository Author".into()),
                version: "1.2.3".into(),
                min_host_version: None,
                icon: None,
                package: PACKAGE_FILE.into(),
                preferences: Default::default(),
                commands: vec![PluginCommand {
                    name: "notes".into(),
                    title: "Quick Notes".into(),
                    keywords: Vec::new(),
                    trigger: Trigger {
                        kind: TriggerType::Command,
                        value: None,
                    },
                    presentation: None,
                }],
            },
            directory: Default::default(),
            package_path: Default::default(),
            inspection: None,
            error: None,
            history: Vec::new(),
        };
        let author = "Repository Author";

        assert!(plugin_matches_query(&plugin, author, "notes"));
        assert!(plugin_matches_query(&plugin, author, "example"));
        assert!(plugin_matches_query(&plugin, author, "1.2.3"));
        assert!(plugin_matches_query(&plugin, author, "repository"));
        assert!(plugin_matches_query(&plugin, author, "quick"));
        assert!(!plugin_matches_query(&plugin, author, "calendar"));
    }

    #[test]
    fn hotkey_display_uses_uppercase_key_names() {
        assert_eq!(hotkey_display("alt+Space"), "ALT+SPACE");
        assert_eq!(hotkey_display("control+alt+Space"), "CONTROL+ALT+SPACE");
    }
}
