//! WinUI-style settings window using GPUI primitives and retained app services.

use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::{Arc, LazyLock},
};

use gpui::{
    div, img, px, rgb, Anchor, AnyElement, App, AppContext as _, Context, Entity, FocusHandle,
    FontWeight, Image, ImageFormat, ImageSource, InteractiveElement, IntoElement, Keystroke,
    ParentElement, Render, Role, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Window,
};
use gpui_kit::{
    assets::IconName,
    component::{
        button::{Button, ButtonVariants as _},
        dialog::DialogFooter,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu as _, PopupMenuItem},
        scroll::ScrollableElement as _,
        text::TextView,
        v_flex, ActiveTheme, Disableable as _, Icon, Theme, ThemeMode, WindowExt as _,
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
        PluginManagementPort, PluginManagementSnapshot, PluginSettingsFocus,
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

mod diagnostics_updates;
mod installed_detail;
mod marketplace_detail;
mod plugin_browser;
mod plugin_preferences;

use diagnostics_updates::*;
use installed_detail::*;
use marketplace_detail::*;
use plugin_browser::*;
use plugin_preferences::*;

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

const SETTINGS_ICON_GENERAL: u32 = 0x6ea8ff;
const SETTINGS_ICON_APPEARANCE: u32 = 0xf08acb;
const SETTINGS_ICON_HOTKEYS: u32 = 0x5ed6b8;
const SETTINGS_ICON_PLUGINS: u32 = 0xa98bff;
const SETTINGS_ICON_ABOUT: u32 = 0xf3a66b;

const SETTINGS_SIDEBAR_WIDTH: f32 = 236.0;
const SETTINGS_SIDEBAR_ITEM_MARGIN: f32 = 4.0;
const SETTINGS_SIDEBAR_ACTIVE_INDICATOR_WIDTH: f32 = 3.0;
const SETTINGS_SIDEBAR_ICON_PADDING: f32 = 8.0;
const SETTINGS_SIDEBAR_HEADER_INSET: f32 = SETTINGS_SIDEBAR_ITEM_MARGIN
    + SETTINGS_SIDEBAR_ACTIVE_INDICATOR_WIDTH
    + SETTINGS_SIDEBAR_ICON_PADDING;
const SETTINGS_CONTENT_PADDING: f32 = 32.0;
const SETTINGS_CARD_RADIUS: f32 = 6.0;
const SETTINGS_CONTROL_RADIUS: f32 = 4.0;

static ABOUT_LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../../assets/steward.png").to_vec(),
    ))
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SettingsPageKind {
    #[default]
    General,
    Appearance,
    Shortcuts,
    Plugins,
    About,
}

impl SettingsPageKind {
    const ALL: [Self; 5] = [
        Self::General,
        Self::Appearance,
        Self::Shortcuts,
        Self::Plugins,
        Self::About,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Shortcuts => "shortcuts",
            Self::Plugins => "plugins",
            Self::About => "about",
        }
    }

    fn title_key(self) -> &'static str {
        match self {
            Self::General => "settings-general",
            Self::Appearance => "settings-appearance",
            Self::Shortcuts => "settings-hotkeys",
            Self::Plugins => "settings-plugins",
            Self::About => "settings-about",
        }
    }

    fn icon_data(self) -> &'static [u8] {
        match self {
            Self::General => include_bytes!("../../../assets/icons/settings-general.svg"),
            Self::Appearance => include_bytes!("../../../assets/icons/settings-appearance.svg"),
            Self::Shortcuts => include_bytes!("../../../assets/icons/settings-hotkeys.svg"),
            Self::Plugins => include_bytes!("../../../assets/icons/settings-plugins.svg"),
            Self::About => include_bytes!("../../../assets/icons/settings-about.svg"),
        }
    }

    fn icon_color(self) -> u32 {
        match self {
            Self::General => SETTINGS_ICON_GENERAL,
            Self::Appearance => SETTINGS_ICON_APPEARANCE,
            Self::Shortcuts => SETTINGS_ICON_HOTKEYS,
            Self::Plugins => SETTINGS_ICON_PLUGINS,
            Self::About => SETTINGS_ICON_ABOUT,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PluginListTab {
    #[default]
    Installed,
    Discover,
}

impl PluginListTab {
    const ALL: [Self; 2] = [Self::Installed, Self::Discover];

    fn id(self) -> &'static str {
        match self {
            Self::Installed => "installed",
            Self::Discover => "discover",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Installed => "settings-plugin-tab-installed",
            Self::Discover => "settings-plugin-tab-discover",
        }
    }
}

/// The plugin whose detail page replaces the plugin list. Installed plugins
/// are keyed by manifest ID; marketplace entries carry the exact request so
/// the detail page shows the release the user picked.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PluginDetailSelection {
    Installed(String),
    Marketplace(MarketplaceRequest),
}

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
    /// The plugin detail page currently shown instead of the plugin list.
    plugin_detail: Option<PluginDetailSelection>,
    pending_update_dialog: bool,
    selected_page: SettingsPageKind,
    plugin_list_tab: PluginListTab,
    use_mica: bool,
}

fn settings_card_fill() -> gpui::Rgba {
    rgb(0xffffff).opacity(0.05)
}

fn settings_card_fill_hover() -> gpui::Rgba {
    rgb(0xffffff).opacity(0.08)
}

fn settings_card_border() -> gpui::Rgba {
    rgb(0x000000).opacity(0.22)
}

fn settings_control_fill() -> gpui::Rgba {
    rgb(0xffffff).opacity(0.09)
}

fn settings_control_border() -> gpui::Rgba {
    rgb(0xffffff).opacity(0.16)
}

fn settings_plugin_card_fill() -> gpui::Rgba {
    rgb(0xffffff).opacity(0.075)
}

fn settings_plugin_card_hover() -> gpui::Rgba {
    rgb(0xffffff).opacity(0.12)
}

fn settings_nested_card_fill() -> gpui::Rgba {
    rgb(0xffffff).opacity(0.045)
}

fn settings_disabled_foreground() -> gpui::Rgba {
    rgb(0xffffff).opacity(0.64)
}

fn without_trailing_sentence_period(text: &str) -> String {
    let text = text.trim();
    if let Some(text) = text.strip_suffix('。') {
        text.to_owned()
    } else if text.ends_with('.') && !text.ends_with("...") {
        text[..text.len() - 1].to_owned()
    } else {
        text.to_owned()
    }
}

fn settings_card(
    id: impl Into<gpui::ElementId>,
    title: SharedString,
    description: Option<SharedString>,
    control: impl IntoElement,
) -> impl IntoElement {
    settings_card_with_badge(id, title, None, description, control)
}

fn settings_card_with_badge(
    id: impl Into<gpui::ElementId>,
    title: SharedString,
    badge: Option<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
) -> impl IntoElement {
    let description = description
        .map(|description| SharedString::from(without_trailing_sentence_period(&description)));
    let min_height = if description.is_some() { 64.0 } else { 50.0 };
    let accessibility_label = description.as_ref().map_or_else(
        || title.clone(),
        |description| SharedString::from(format!("{title}: {description}")),
    );
    div()
        .id(id)
        .w_full()
        .min_h(px(min_height))
        .px(px(16.0))
        .py(px(8.0))
        .rounded(px(SETTINGS_CARD_RADIUS))
        .border_1()
        .border_color(settings_card_border())
        .bg(settings_card_fill())
        .role(Role::Group)
        .aria_label(accessibility_label)
        .hover(|style| style.bg(settings_card_fill_hover()))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_6()
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .gap(px(3.0))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .text_color(rgb(palette::FOREGROUND))
                                        .child(title),
                                )
                                .when_some(badge, |this, badge| {
                                    this.child(
                                        div()
                                            .flex_shrink_0()
                                            .px_2()
                                            .py(px(1.0))
                                            .rounded(px(999.0))
                                            .bg(settings_control_fill())
                                            .text_size(px(10.0))
                                            .text_color(settings_disabled_foreground())
                                            .child(badge),
                                    )
                                }),
                        )
                        .when_some(description, |this, description| {
                            this.child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(16.0))
                                    .text_color(settings_disabled_foreground())
                                    .child(description),
                            )
                        }),
                )
                .child(div().flex_shrink_0().child(control)),
        )
}

fn settings_switch(
    id: impl Into<gpui::ElementId>,
    accessibility_label: SharedString,
    checked: bool,
    accent: u32,
    on_change: impl Fn(bool, &mut App) + 'static,
) -> impl IntoElement {
    let accent = rgb(accent);
    div()
        .id(id)
        .role(Role::Switch)
        .aria_label(accessibility_label)
        .aria_selected(checked)
        .w(px(40.0))
        .h(px(20.0))
        .p(px(3.0))
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(if checked {
            accent
        } else {
            rgb(0xffffff).opacity(0.62)
        })
        .bg(if checked {
            accent
        } else {
            rgb(0x000000).opacity(0.12)
        })
        .when(checked, |this| this.justify_end())
        .cursor_pointer()
        .hover(move |style| {
            style.border_color(if checked {
                accent
            } else {
                rgb(0xffffff).opacity(0.86)
            })
        })
        .on_click(move |_, _, cx| on_change(!checked, cx))
        .child(div().size(px(12.0)).rounded_full().bg(if checked {
            rgb(palette::FOREGROUND)
        } else {
            rgb(0xffffff).opacity(0.82)
        }))
}

fn settings_dropdown(
    id: SharedString,
    accessibility_label: SharedString,
    options: Vec<(SharedString, SharedString)>,
    current: SharedString,
    on_change: impl Fn(SharedString, &mut App) + 'static,
    width: f32,
) -> AnyElement {
    let current_label = options
        .iter()
        .find(|(option, _)| option == &current)
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| current.clone());
    let menu_options = options;
    let on_change = Rc::new(on_change);

    Button::new(id)
        .accessibility_label(format!("{accessibility_label}: {current_label}"))
        .label(current_label)
        .dropdown_caret(true)
        .outline()
        .h(px(32.0))
        .w(px(width))
        .bg(settings_control_fill())
        .border_color(settings_control_border())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            menu_options.iter().fold(menu, |menu, (option, label)| {
                let option = option.clone();
                let selected = option == current;
                let on_change = on_change.clone();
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

fn accent_swatches(
    current: &str,
    view: Entity<StewardSettings>,
    i18n: Rc<Localization>,
) -> Vec<AnyElement> {
    ACCENTS
        .iter()
        .map(|(value, name, color)| {
            let selected = current.eq_ignore_ascii_case(value);
            let label = SharedString::from(i18n.translate(name));
            let clicked_value = (*value).to_string();
            let clicked_view = view.clone();
            let swatch = div()
                .size(px(20.0))
                .rounded(px(4.0))
                .bg(rgb(*color))
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |this| {
                    this.child(
                        Icon::new(IconName::Check)
                            .size_4()
                            .text_color(rgb(palette::FOREGROUND)),
                    )
                });

            Button::new(SharedString::from(format!(
                "settings-accent-{}",
                value.trim_start_matches('#')
            )))
            .accessibility_label(label.clone())
            .aria_selected(selected)
            .ghost()
            .w(px(132.0))
            .h(px(44.0))
            .justify_start()
            .rounded(px(SETTINGS_CONTROL_RADIUS))
            .border_1()
            .border_color(if selected {
                rgb(*color)
            } else {
                settings_control_border()
            })
            .bg(if selected {
                rgb(0xffffff).opacity(0.09)
            } else {
                settings_control_fill()
            })
            .on_click(move |_, _, cx| {
                let accent = clicked_value.clone();
                clicked_view.update(cx, |settings, cx| settings.select_accent(accent, cx));
            })
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_3()
                    .child(swatch)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if selected {
                                rgb(palette::FOREGROUND)
                            } else {
                                settings_disabled_foreground()
                            })
                            .child(label),
                    ),
            )
            .into_any_element()
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn settings_hotkey_control(
    id: &'static str,
    field: HotkeyField,
    value: SharedString,
    recording: bool,
    status: SharedString,
    accent: u32,
    view: Entity<StewardSettings>,
    focus: FocusHandle,
) -> AnyElement {
    let click_focus = focus.clone();
    let click_view = view.clone();
    let key_view = view;
    v_flex()
        .gap_1()
        .child(
            div()
                .id(id)
                .h(px(32.0))
                .w(px(200.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .rounded(px(SETTINGS_CONTROL_RADIUS))
                .border_1()
                .border_color(if recording {
                    rgb(accent)
                } else {
                    settings_control_border()
                })
                .bg(settings_control_fill())
                .text_size(px(13.0))
                .text_color(rgb(palette::FOREGROUND))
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
                    .text_color(settings_disabled_foreground())
                    .child(status),
            )
        })
        .into_any_element()
}

fn render_settings_sidebar(
    selected: SettingsPageKind,
    accent: u32,
    view: Entity<StewardSettings>,
    i18n: Rc<Localization>,
) -> AnyElement {
    let nav_items = SettingsPageKind::ALL.into_iter().map(|page| {
        let is_selected = selected == page;
        let clicked_view = view.clone();
        let label = SharedString::from(i18n.translate(page.title_key()));
        let accessibility_label = label.clone();
        Button::new(SharedString::from(format!("settings-nav-{}", page.id())))
            .accessibility_label(accessibility_label)
            .aria_selected(is_selected)
            .ghost()
            .w(px(
                SETTINGS_SIDEBAR_WIDTH - SETTINGS_SIDEBAR_ITEM_MARGIN * 2.0
            ))
            .h(px(36.0))
            .mx(px(SETTINGS_SIDEBAR_ITEM_MARGIN))
            .rounded(px(SETTINGS_CONTROL_RADIUS))
            .p(px(0.0))
            .justify_start()
            .when(is_selected, |this| this.bg(rgb(0xffffff).opacity(0.06)))
            .on_click(move |_, _, cx| {
                clicked_view.update(cx, |settings, cx| {
                    if settings.selected_page != page {
                        settings.selected_page = page;
                        settings.plugin_detail = None;
                        cx.notify();
                    }
                });
            })
            .child(
                h_flex()
                    .size_full()
                    .items_center()
                    .child(
                        div()
                            .w(px(SETTINGS_SIDEBAR_ACTIVE_INDICATOR_WIDTH))
                            .h(px(16.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(if is_selected {
                                rgb(accent)
                            } else {
                                rgb(accent).opacity(0.0)
                            }),
                    )
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_1()
                            .h_full()
                            .items_center()
                            .pl(px(SETTINGS_SIDEBAR_ICON_PADDING))
                            .gap(px(14.0))
                            .child(
                                div()
                                    .size(px(16.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0))
                                    .bg(rgb(page.icon_color()))
                                    .child(
                                        Icon::default()
                                            .data(page.icon_data())
                                            .size(px(11.0))
                                            .text_color(rgb(palette::FOREGROUND)),
                                    ),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(14.0))
                                    .text_color(rgb(palette::FOREGROUND))
                                    .child(label),
                            ),
                    ),
            )
            .into_any_element()
    });

    v_flex()
        .w(px(SETTINGS_SIDEBAR_WIDTH))
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .pt(px(18.0))
        .child(
            v_flex()
                .pl(px(SETTINGS_SIDEBAR_HEADER_INSET))
                .gap(px(1.0))
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Steward"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(settings_disabled_foreground())
                        .child(i18n.translate("app-settings")),
                ),
        )
        .child(
            div()
                .id("settings-nav-scroll")
                .flex_1()
                .min_h_0()
                .mt(px(28.0))
                .overflow_y_scrollbar()
                .child(v_flex().w_full().gap(px(4.0)).children(nav_items)),
        )
        .into_any_element()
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
            plugin_detail: None,
            pending_update_dialog: false,
            selected_page: SettingsPageKind::General,
            plugin_list_tab: PluginListTab::Installed,
            use_mica: crate::platform::supports_mica(),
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

    /// Applies a pending navigation target from launcher flows (install
    /// confirmation, missing required preferences, deep links).
    fn consume_plugin_settings_focus(&mut self, cx: &mut Context<Self>) {
        let Some(focus) = self.services.plugin_management().take_settings_focus() else {
            return;
        };
        self.selected_page = SettingsPageKind::Plugins;
        match focus {
            PluginSettingsFocus::Installed { plugin_id } => {
                self.plugin_list_tab = PluginListTab::Installed;
                self.plugin_detail = Some(PluginDetailSelection::Installed(plugin_id));
            }
            PluginSettingsFocus::Marketplace(request) => {
                self.plugin_list_tab = PluginListTab::Discover;
                self.plugin_detail = Some(PluginDetailSelection::Marketplace(request));
            }
        }
        cx.notify();
    }

    fn consume_update_settings_focus(&mut self, cx: &mut Context<Self>) {
        if !self.services.take_update_settings_focus() {
            return;
        }
        self.selected_page = SettingsPageKind::About;
        cx.notify();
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

fn render_general_page(
    settings: &StewardSettings,
    view: Entity<StewardSettings>,
    services: Arc<AppServices>,
    accent: u32,
) -> AnyElement {
    let i18n = settings.i18n.clone();
    let language_title = SharedString::from(i18n.translate("settings-language"));
    let language_options = LANGUAGES
        .iter()
        .map(|(code, name)| (SharedString::from(*code), SharedString::from(*name)))
        .collect::<Vec<_>>();
    let language_view = view.clone();
    let language_control = settings_dropdown(
        SharedString::from("settings-language-dropdown"),
        language_title.clone(),
        language_options,
        SharedString::from(settings.language.clone()),
        move |value, cx| {
            let language = value.to_string();
            language_view.update(cx, |settings, cx| {
                settings.select_language(language, cx);
            });
        },
        150.0,
    );
    let language_card = settings_card(
        "settings-language-row",
        language_title,
        Some(SharedString::from(
            i18n.translate("settings-language-description"),
        )),
        language_control,
    );

    let autostart_title = SharedString::from(i18n.translate("settings-launch-at-startup"));
    let autostart_view = view.clone();
    let autostart_services = services.clone();
    let autostart_control = settings_switch(
        "settings-autostart-switch",
        autostart_title.clone(),
        settings.autostart,
        accent,
        move |enabled, cx| {
            autostart_services.send_window_command(WindowCommand::SetAutostart(enabled));
            autostart_view.update(cx, |settings, cx| {
                settings.autostart = enabled;
                cx.notify();
            });
        },
    );
    let autostart_card = settings_card(
        "settings-autostart-row",
        autostart_title,
        Some(SharedString::from(
            i18n.translate("settings-launch-at-startup-description"),
        )),
        autostart_control,
    );

    let updates_title = SharedString::from(i18n.translate("settings-update-check-on-startup"));
    let updates_view = view;
    let updates_services = services;
    let updates_control = settings_switch(
        "settings-update-switch",
        updates_title.clone(),
        settings.check_updates_on_startup,
        accent,
        move |enabled, cx| {
            updates_services.send_window_command(WindowCommand::SetCheckUpdatesOnStartup(enabled));
            updates_view.update(cx, |settings, cx| {
                settings.check_updates_on_startup = enabled;
                cx.notify();
            });
        },
    );
    let updates_card = settings_card(
        "settings-updates-row",
        updates_title,
        Some(SharedString::from(
            i18n.translate("settings-update-check-on-startup-description"),
        )),
        updates_control,
    );

    v_flex()
        .w_full()
        .gap(px(18.0))
        .child(
            v_flex()
                .w_full()
                .gap(px(4.0))
                .child(language_card)
                .child(autostart_card)
                .child(updates_card),
        )
        .into_any_element()
}

fn render_appearance_page(settings: &StewardSettings, view: Entity<StewardSettings>) -> AnyElement {
    let i18n = settings.i18n.clone();
    let swatches = accent_swatches(&settings.accent, view, i18n.clone());
    v_flex()
        .w_full()
        .rounded(px(SETTINGS_CARD_RADIUS))
        .border_1()
        .border_color(settings_card_border())
        .bg(settings_card_fill())
        .p(px(16.0))
        .gap(px(14.0))
        .child(
            v_flex()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(i18n.translate("settings-accent-color")),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(settings_disabled_foreground())
                        .child(i18n.translate("settings-accent-color-description")),
                ),
        )
        .child(
            h_flex()
                .id("settings-accent-picker")
                .w_full()
                .flex_wrap()
                .gap(px(10.0))
                .children(swatches),
        )
        .into_any_element()
}

fn render_shortcuts_page(
    settings: &StewardSettings,
    window: &Window,
    view: Entity<StewardSettings>,
    accent: u32,
) -> AnyElement {
    let i18n = settings.i18n.clone();
    let recording_label = SharedString::from(i18n.translate("settings-hotkey-recording"));
    let summon_title = SharedString::from(i18n.translate("settings-global-hotkey"));
    let summon_recording = settings.recording_hotkey == Some(HotkeyField::Summon)
        && settings.summon_hotkey_focus.is_focused(window);
    let summon_value = if summon_recording {
        recording_label.clone()
    } else {
        SharedString::from(hotkey_display(&settings.summon_hotkey))
    };
    let summon_control = settings_hotkey_control(
        "summon-hotkey-recorder",
        HotkeyField::Summon,
        summon_value,
        summon_recording,
        settings.summon_hotkey_status.clone(),
        accent,
        view.clone(),
        settings.summon_hotkey_focus.clone(),
    );
    let summon_card = settings_card(
        "settings-summon-hotkey-row",
        summon_title,
        Some(SharedString::from(
            i18n.translate("settings-global-hotkey-description"),
        )),
        summon_control,
    );

    let settings_title = SharedString::from(i18n.translate("settings-settings-hotkey"));
    let settings_recording = settings.recording_hotkey == Some(HotkeyField::Settings)
        && settings.settings_hotkey_focus.is_focused(window);
    let settings_value = if settings_recording {
        recording_label
    } else {
        SharedString::from(hotkey_display(&settings.settings_hotkey))
    };
    let settings_control = settings_hotkey_control(
        "settings-hotkey-recorder",
        HotkeyField::Settings,
        settings_value,
        settings_recording,
        settings.settings_hotkey_status.clone(),
        accent,
        view,
        settings.settings_hotkey_focus.clone(),
    );
    let settings_card = settings_card(
        "settings-open-hotkey-row",
        settings_title,
        Some(SharedString::from(
            i18n.translate("settings-settings-hotkey-description"),
        )),
        settings_control,
    );

    v_flex()
        .w_full()
        .gap(px(4.0))
        .child(summon_card)
        .child(settings_card)
        .into_any_element()
}

fn render_plugins_page(
    settings: &StewardSettings,
    window: &mut Window,
    cx: &mut Context<StewardSettings>,
    view: Entity<StewardSettings>,
) -> AnyElement {
    let services = settings.services.clone();
    let port = services.plugin_management();
    let snapshot = port.snapshot();
    let developer_diagnostics = services.developer_diagnostics();
    let developer_mode = developer_diagnostics.is_enabled();
    let i18n = settings.i18n.clone();
    let busy = snapshot.busy;
    let query = settings
        .plugin_search
        .read(cx)
        .value()
        .trim()
        .to_lowercase();
    let accent = parse_hex_color(&settings.accent).unwrap_or(palette::ACCENT);
    let active_tab = settings.plugin_list_tab;

    // A marketplace detail for a plugin that is installed by now (e.g. the
    // install just finished) resolves to the installed detail instead; an
    // installed detail for a removed plugin falls back to the list.
    let detail = match &settings.plugin_detail {
        Some(PluginDetailSelection::Marketplace(request))
            if snapshot
                .catalog
                .installed
                .iter()
                .any(|plugin| plugin.manifest.id == request.plugin_id) =>
        {
            Some(PluginDetailSelection::Installed(request.plugin_id.clone()))
        }
        Some(PluginDetailSelection::Installed(plugin_id))
            if !snapshot
                .catalog
                .installed
                .iter()
                .any(|plugin| plugin.manifest.id == *plugin_id) =>
        {
            None
        }
        other => other.clone(),
    };

    if let Some(detail) = detail {
        let back = plugin_detail_back_button(&view, &i18n);
        let content = match detail {
            PluginDetailSelection::Installed(plugin_id) => {
                let capabilities_expanded =
                    settings.expanded_plugin_capabilities.contains(&plugin_id);
                render_installed_detail(
                    port,
                    &snapshot,
                    developer_diagnostics,
                    &settings.i18n,
                    &settings.language,
                    view.clone(),
                    window,
                    cx,
                    &plugin_id,
                    accent,
                    capabilities_expanded,
                )
            }
            PluginDetailSelection::Marketplace(request) => {
                render_marketplace_detail(port, &snapshot, &i18n, request, busy, developer_mode, cx)
            }
        };
        return v_flex()
            .w_full()
            .gap(px(12.0))
            .child(back)
            .child(content)
            .into_any_element();
    }

    let tabs = PluginListTab::ALL.into_iter().map(|tab| {
        let selected = active_tab == tab;
        let clicked_view = view.clone();
        let button = Button::new(format!("plugin-list-tab-{}", tab.id()))
            .label(i18n.translate(tab.label_key()))
            .aria_selected(selected)
            .compact()
            .on_click(move |_, _, cx| {
                clicked_view.update(cx, |settings, cx| {
                    if settings.plugin_list_tab != tab {
                        settings.plugin_list_tab = tab;
                        settings.plugin_detail = None;
                        cx.notify();
                    }
                });
            });
        if selected {
            button.primary()
        } else {
            button.ghost()
        }
        .into_any_element()
    });
    let search = h_flex()
        .w_full()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .min_w(px(0.0))
                .flex_1()
                .on_mouse_down_out(|_, window, cx| window.blur(cx))
                .child(
                    Input::new(&settings.plugin_search)
                        .id("plugins-search")
                        .prefix(
                            Icon::new(IconName::Search)
                                .size(px(16.0))
                                .text_color(cx.theme().muted_foreground),
                        )
                        .cleanable(true)
                        .w_full(),
                ),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap(px(4.0))
                .p(px(3.0))
                .rounded(px(SETTINGS_CONTROL_RADIUS))
                .bg(settings_control_fill())
                .children(tabs),
        );

    let mut controls = v_flex()
        .w_full()
        .gap(px(12.0))
        .rounded(px(SETTINGS_CARD_RADIUS))
        .border_1()
        .border_color(settings_card_border())
        .bg(settings_card_fill())
        .p(px(12.0))
        .child(search);

    if developer_mode && active_tab == PluginListTab::Installed {
        let install_zip_port = port.clone();
        let install_directory_port = port.clone();
        let install_zip_title = i18n.translate("settings-plugin-install-package");
        let install_directory_title = install_zip_title.clone();
        controls = controls.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_2()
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
                ),
        );
    }

    let mut body = v_flex().w_full().gap(px(18.0)).child(controls);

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
        body = body.child(
            div()
                .text_size(px(12.0))
                .text_color(if status == MarketplaceRefreshStatus::Updated {
                    rgb(accent).into()
                } else {
                    cx.theme().muted_foreground
                })
                .child(i18n.translate(message_id)),
        );
    }
    if let Some(message) = &snapshot.message {
        body = body.child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(accent))
                .child(message.localized(&i18n)),
        );
    }
    if let Some(error) = &snapshot.error {
        body = body.child(
            div()
                .text_size(px(12.0))
                .text_color(cx.theme().danger)
                .child(error.clone()),
        );
    }
    if !snapshot.catalog.marketplace_errors.is_empty() {
        body = body.child(
            div()
                .text_size(px(12.0))
                .text_color(cx.theme().danger)
                .child(i18n.translate("settings-plugin-marketplace-cache-invalid")),
        );
        if developer_mode {
            for error in &snapshot.catalog.marketplace_errors {
                body = body.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(cx.theme().muted_foreground)
                        .child(error.clone()),
                );
            }
        }
    }
    if let Some(revocations) = &snapshot.catalog.revocations {
        body = body.child(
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

    match active_tab {
        PluginListTab::Installed => {
            body = body.child(
                div()
                    .w_full()
                    .rounded(px(SETTINGS_CARD_RADIUS))
                    .border_1()
                    .border_color(settings_card_border())
                    .bg(settings_card_fill())
                    .p(px(16.0))
                    .child(render_plugins(
                        port,
                        snapshot,
                        developer_diagnostics,
                        i18n,
                        &query,
                        view,
                        accent,
                        cx,
                    )),
            );
        }
        PluginListTab::Discover => {
            body = body.child(
                div()
                    .w_full()
                    .rounded(px(SETTINGS_CARD_RADIUS))
                    .border_1()
                    .border_color(settings_card_border())
                    .bg(settings_card_fill())
                    .p(px(16.0))
                    .child(render_marketplace(&snapshot, &i18n, &query, view, cx)),
            );
        }
    }

    body.into_any_element()
}

impl Render for StewardSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.consume_plugin_settings_focus(cx);
        self.consume_update_settings_focus(cx);
        self.open_pending_update_dialog(window, cx);
        window.set_window_title(&format!("Steward {}", self.i18n.translate("app-settings")));
        let view = cx.entity();
        let accent = parse_hex_color(&self.accent).unwrap_or(palette::ACCENT);
        let content_width = window.viewport_size().width
            - px(SETTINGS_SIDEBAR_WIDTH + SETTINGS_CONTENT_PADDING * 2.0);
        let page = self.selected_page;
        let body = match page {
            SettingsPageKind::General => {
                render_general_page(self, view.clone(), self.services.clone(), accent)
            }
            SettingsPageKind::Appearance => render_appearance_page(self, view.clone()),
            SettingsPageKind::Shortcuts => {
                render_shortcuts_page(self, window, view.clone(), accent)
            }
            SettingsPageKind::Plugins => render_plugins_page(self, window, cx, view.clone()),
            SettingsPageKind::About => {
                render_about_updates(self.services.clone(), self.i18n.clone(), view.clone(), cx)
                    .into_any_element()
            }
        };

        h_flex()
            .size_full()
            .when(!self.use_mica, |this| {
                this.bg(rgb(palette::SETTINGS_BACKGROUND))
            })
            .child(render_settings_sidebar(
                page,
                accent,
                view,
                self.i18n.clone(),
            ))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pt(px(26.0))
                    .child(
                        div()
                            .pl(px(SETTINGS_CONTENT_PADDING))
                            .h(px(38.0))
                            .line_height(px(38.0))
                            .text_size(px(28.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.i18n.translate(page.title_key())),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("settings-page-{}", page.id())))
                            .flex_1()
                            .min_h_0()
                            .mt(px(20.0))
                            .overflow_y_scrollbar()
                            .child(
                                v_flex()
                                    .w(content_width)
                                    .ml(px(SETTINGS_CONTENT_PADDING))
                                    .pb(px(32.0))
                                    .child(body),
                            ),
                    ),
            )
    }
}

pub(crate) fn init_ui(cx: &mut App, accent: &str) {
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    apply_theme(cx, accent);
}

pub(crate) fn apply_theme(cx: &mut App, accent: &str) {
    let accent = parse_hex_color(accent).unwrap_or(palette::ACCENT);
    Theme::update(cx, |theme| {
        theme.colors.background = rgb(0x202020).into();
        theme.colors.foreground = rgb(palette::FOREGROUND).into();
        theme.colors.border = rgb(0xffffff).opacity(0.10).into();
        theme.colors.input = rgb(0xffffff).opacity(0.10).into();
        theme.colors.group_box = rgb(0xffffff).opacity(0.05).into();
        theme.colors.group_box_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.accent = rgb(0xffffff).opacity(0.10).into();
        theme.colors.accent_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.button = rgb(0xffffff).opacity(0.10).into();
        theme.colors.button_active = rgb(0xffffff).opacity(0.07).into();
        theme.colors.button_hover = rgb(0xffffff).opacity(0.16).into();
        theme.colors.button_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.list = rgb(0xffffff).opacity(0.06).into();
        theme.colors.list_active = rgb(0xffffff).opacity(0.14).into();
        theme.colors.list_even = rgb(0xffffff).opacity(0.03).into();
        theme.colors.list_hover = rgb(0xffffff).opacity(0.10).into();
        theme.colors.muted = rgb(0xffffff).opacity(0.10).into();
        theme.colors.muted_foreground = rgb(0xffffff).opacity(0.64).into();
        theme.colors.popover = rgb(0x303034).into();
        theme.colors.popover_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.primary = rgb(accent).into();
        theme.colors.primary_active = rgb(accent).into();
        theme.colors.primary_hover = rgb(accent).into();
        theme.colors.ring = rgb(accent).into();
        theme.colors.caret = rgb(accent).into();
        theme.colors.secondary = rgb(0xffffff).opacity(0.12).into();
        theme.colors.secondary_active = rgb(0xffffff).opacity(0.08).into();
        theme.colors.secondary_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.secondary_hover = rgb(0xffffff).opacity(0.16).into();
        theme.colors.switch = rgb(0xffffff).opacity(0.08).into();
        theme.colors.switch_thumb = rgb(palette::SWITCH_THUMB).into();
        theme.colors.sidebar = rgb(0x202020).into();
        theme.colors.sidebar_accent = rgb(0xffffff).opacity(0.06).into();
        theme.colors.sidebar_accent_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.sidebar_border = rgb(0xffffff).opacity(0.10).into();
        theme.colors.sidebar_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.sidebar_primary = rgb(accent).into();
        theme.colors.sidebar_primary_foreground = rgb(palette::FOREGROUND).into();
        theme.colors.title_bar = rgb(0x202020).into();
        theme.colors.title_bar_border = rgb(0xffffff).opacity(0.10).into();
        theme.radius = px(SETTINGS_CONTROL_RADIUS);
        theme.radius_lg = px(SETTINGS_CARD_RADIUS);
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

    #[test]
    fn setting_descriptions_drop_terminal_sentence_periods_only() {
        assert_eq!(
            without_trailing_sentence_period("个性化 Steward。"),
            "个性化 Steward"
        );
        assert_eq!(
            without_trailing_sentence_period("Personalize Steward."),
            "Personalize Steward"
        );
        assert_eq!(
            without_trailing_sentence_period("Keep ellipses..."),
            "Keep ellipses..."
        );
        assert_eq!(
            without_trailing_sentence_period("Keep questions?"),
            "Keep questions?"
        );
    }
    use gpui::{AssetSource as _, Modifiers};
    use steward_plugin_registry::{
        PluginCommand, PluginManifest, Trigger, TriggerType, PACKAGE_FILE, SCHEMA_VERSION,
    };

    #[test]
    fn recorded_keystroke_becomes_a_persistable_hotkey() {
        let keystroke = Keystroke {
            modifiers: Modifiers {
                alt: true,
                ..Default::default()
            },
            key: "space".into(),
            key_char: None,
        };

        assert_eq!(
            hotkey_from_keystroke(&keystroke).as_deref(),
            Some("alt+Space")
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
            Some("选择每周从星期一还是星期日开始")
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
