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
            PluginDetailSelection::Marketplace(request) => render_marketplace_detail(
                port,
                &snapshot,
                &i18n,
                view,
                request,
                busy,
                developer_mode,
                cx,
            ),
        };
        return content;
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

struct PreferenceInputState {
    input: Entity<InputState>,
    _subscription: Subscription,
}

fn preference_text_input(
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
fn render_plugin_preference_fields(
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

/// Shared back button for plugin detail pages. Sits in the bottom action row
/// next to the page's primary or destructive action.
fn plugin_detail_back_button(
    view: &Entity<StewardSettings>,
    i18n: &Localization,
) -> impl IntoElement {
    let back_view = view.clone();
    Button::new("plugin-detail-back")
        .label(i18n.translate("settings-plugin-back"))
        .outline()
        .compact()
        .on_click(move |_, _, cx| {
            back_view.update(cx, |settings, cx| {
                settings.plugin_detail = None;
                cx.notify();
            });
        })
}

fn plugin_row_badge(label: String, color: gpui::Rgba) -> impl IntoElement {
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

#[allow(clippy::too_many_arguments)]
fn render_plugins(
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

/// Resolves the exact release a request points at, falling back to the newest
/// entry in the requested channel when version/build are not pinned.
fn resolve_marketplace_request<'a>(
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
fn render_marketplace_detail(
    port: PluginManagementPort,
    snapshot: &PluginManagementSnapshot,
    i18n: &Localization,
    view: Entity<StewardSettings>,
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
                h_flex()
                    .w_full()
                    .justify_between()
                    .child(plugin_detail_back_button(&view, i18n))
                    .child(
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
        h_flex()
            .w_full()
            .justify_between()
            .child(plugin_detail_back_button(&view, i18n))
            .child(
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
fn render_installed_detail(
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
        h_flex()
            .w_full()
            .justify_between()
            .child(plugin_detail_back_button(&view, i18n))
            .child(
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
    /// Detail pages show permission details by default; list rows only expand
    /// them when a review is pending.
    default_expanded: bool,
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
    let test_services = services.clone();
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
    buttons = buttons.child(
        Button::new("settings-test-update-prompt")
            .label(i18n.translate("settings-test-update-prompt"))
            .outline()
            .compact()
            .disabled(busy)
            .on_click(move |_, _, _| {
                test_services.update_port().simulate_update_available();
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
