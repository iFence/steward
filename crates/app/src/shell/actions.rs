//! Launcher action-menu state, rendering, and command construction.

use super::*;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum ActionMenuItemKind {
    Primary,
    DismissUpdate,
    RunAsAdministrator,
    ShowInFileExplorer,
    CopyPath,
    ShowProperties,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ActionMenuItem {
    pub(super) kind: ActionMenuItemKind,
    pub(super) label: String,
    pub(super) icon: ActionPanelIcon,
    pub(super) keys: &'static [&'static str],
    pub(super) enter: bool,
    pub(super) enabled: bool,
}

pub(super) struct ActionMenuState {
    pub(super) search: Signal<String>,
    pub(super) selected: Signal<Option<ActionMenuItemKind>>,
    pub(super) input_ref: nsh_core::element::ElementRef,
    pub(super) accent_color: Signal<u32>,
    pub(super) activate_selected: Rc<dyn Fn() -> bool>,
    pub(super) set_open: Rc<dyn Fn(bool)>,
}

#[derive(Clone, Copy)]
pub(super) struct LauncherCaretState {
    pub(super) bounds: Signal<Option<Bounds<Points>>>,
    pub(super) focused: Signal<bool>,
    pub(super) collapsed: Signal<bool>,
    pub(super) composing: Signal<bool>,
    pub(super) blink_on: Signal<bool>,
    pub(super) accent_color: Signal<u32>,
}

pub(super) fn launcher_caret(state: LauncherCaretState) -> impl IntoElement {
    let LauncherCaretState {
        bounds,
        focused,
        collapsed,
        composing,
        blink_on,
        accent_color,
    } = state;
    view()
        .test_id("launcher-caret")
        .absolute()
        .left(move || px(bounds.get().map_or(0.0, |bounds| bounds.origin.x.0)))
        .top(move || px(bounds.get().map_or(0.0, |bounds| bounds.origin.y.0)))
        .w(px(LAUNCHER_CARET_WIDTH))
        .h(move || px(bounds.get().map_or(0.0, |bounds| bounds.size.height.0)))
        .bg(move || rgb(accent_color.get()))
        .opacity(move || {
            let has_bounds = bounds
                .get()
                .is_some_and(|bounds| bounds.size.width.0 > 0.0 && bounds.size.height.0 > 0.0);
            if focused.get() && blink_on.get() && has_bounds && (collapsed.get() || composing.get())
            {
                1.0_f32
            } else {
                0.0_f32
            }
        })
        .pointer_events(PointerEvents::None)
}

pub(super) struct ActionPanelRowOptions {
    keys: &'static [&'static str],
    enabled: bool,
    enter: bool,
    close_on_select: bool,
}

pub(super) fn primary_action_icon(action: Option<&RowAction>) -> ActionPanelIcon {
    match action {
        Some(RowAction::LaunchApp(_) | RowAction::RunAsAdministrator(_)) => ActionPanelIcon::Play,
        Some(RowAction::OpenFile(_)) => ActionPanelIcon::File,
        Some(RowAction::CopyText(_)) => ActionPanelIcon::Copy,
        Some(RowAction::OpenUrl(_)) => ActionPanelIcon::Globe,
        Some(RowAction::OpenSettings(_)) => ActionPanelIcon::Settings,
        Some(RowAction::OpenUpdateSettings) => ActionPanelIcon::Settings,
        Some(RowAction::DismissUpdate) => ActionPanelIcon::Close,
        Some(RowAction::DismissNotice) => ActionPanelIcon::Close,
        Some(RowAction::ConfirmNotice { .. }) => ActionPanelIcon::Play,
        Some(RowAction::OpenPlugin { .. }) => ActionPanelIcon::Package,
        Some(RowAction::InstallPlugin(_)) => ActionPanelIcon::Package,
        Some(RowAction::RevealInExplorer(_)) => ActionPanelIcon::FolderOpen,
        Some(RowAction::ShowProperties(_)) => ActionPanelIcon::Info,
        None => ActionPanelIcon::Application,
    }
}

pub(super) fn action_menu_items(
    strings: &crate::i18n::UiStrings,
    action: Option<&RowAction>,
) -> Vec<ActionMenuItem> {
    let mut items = vec![ActionMenuItem {
        kind: ActionMenuItemKind::Primary,
        label: primary_action_label(action, strings),
        icon: primary_action_icon(action),
        keys: &[],
        enter: true,
        enabled: action.is_some(),
    }];
    if matches!(action, Some(RowAction::OpenUpdateSettings)) {
        items.push(ActionMenuItem {
            kind: ActionMenuItemKind::DismissUpdate,
            label: strings.launcher_close.clone(),
            icon: ActionPanelIcon::Close,
            keys: &[],
            enter: false,
            enabled: true,
        });
    }
    if action.is_some_and(can_run_as_administrator) {
        items.push(ActionMenuItem {
            kind: ActionMenuItemKind::RunAsAdministrator,
            label: strings.launcher_action_run_as_administrator.clone(),
            icon: ActionPanelIcon::Shield,
            keys: &["Ctrl", "Shift"],
            enter: true,
            enabled: true,
        });
    }
    if action.and_then(row_path).is_some() {
        items.extend([
            ActionMenuItem {
                kind: ActionMenuItemKind::ShowInFileExplorer,
                label: strings.launcher_action_show_in_file_explorer.clone(),
                icon: ActionPanelIcon::FolderOpen,
                keys: &[],
                enter: false,
                enabled: true,
            },
            ActionMenuItem {
                kind: ActionMenuItemKind::CopyPath,
                label: strings.launcher_copy_path.clone(),
                icon: ActionPanelIcon::Copy,
                keys: &[],
                enter: false,
                enabled: true,
            },
            ActionMenuItem {
                kind: ActionMenuItemKind::ShowProperties,
                label: strings.launcher_properties.clone(),
                icon: ActionPanelIcon::Info,
                keys: &[],
                enter: false,
                enabled: true,
            },
        ]);
    }
    items
}

pub(super) fn can_run_as_administrator(action: &RowAction) -> bool {
    matches!(action, RowAction::LaunchApp(_) | RowAction::OpenFile(_))
}

pub(super) fn action_menu_command(
    kind: ActionMenuItemKind,
    action: Option<&RowAction>,
) -> Option<WindowCommand> {
    match kind {
        ActionMenuItemKind::Primary => action.cloned().map(WindowCommand::Activate),
        ActionMenuItemKind::DismissUpdate => matches!(action, Some(RowAction::OpenUpdateSettings))
            .then_some(WindowCommand::Activate(RowAction::DismissUpdate)),
        ActionMenuItemKind::RunAsAdministrator => action
            .filter(|action| can_run_as_administrator(action))
            .and_then(row_path)
            .cloned()
            .map(RowAction::RunAsAdministrator)
            .map(WindowCommand::Activate),
        ActionMenuItemKind::ShowInFileExplorer => action
            .and_then(row_path)
            .cloned()
            .map(RowAction::RevealInExplorer)
            .map(WindowCommand::Activate),
        ActionMenuItemKind::CopyPath => action
            .and_then(row_path)
            .map(|path| RowAction::CopyText(path.display().to_string()))
            .map(WindowCommand::Activate),
        ActionMenuItemKind::ShowProperties => action
            .and_then(row_path)
            .cloned()
            .map(RowAction::ShowProperties)
            .map(WindowCommand::Activate),
    }
}

pub(super) fn filtered_action_indices(items: &[ActionMenuItem], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            (query.is_empty() || item.label.to_lowercase().contains(&query)).then_some(index)
        })
        .collect()
}

pub(super) fn next_action_selection(
    items: &[ActionMenuItem],
    matches: &[usize],
    current: Option<ActionMenuItemKind>,
    delta: isize,
) -> Option<ActionMenuItemKind> {
    let enabled: Vec<_> = matches
        .iter()
        .copied()
        .filter(|&index| items.get(index).is_some_and(|item| item.enabled))
        .collect();
    if enabled.is_empty() {
        return None;
    }
    let index = enabled
        .iter()
        .position(|&candidate| Some(items[candidate].kind) == current)
        .map_or_else(
            || {
                if delta < 0 {
                    enabled.len() - 1
                } else {
                    0
                }
            },
            |position| (position as isize + delta).rem_euclid(enabled.len() as isize) as usize,
        );
    Some(items[enabled[index]].kind)
}

pub(super) fn action_menu_item_handler(
    kind: ActionMenuItemKind,
    app: Arc<LauncherServices>,
    current_action: Rc<dyn Fn() -> Option<RowAction>>,
) -> impl Fn() + 'static {
    move || {
        activate_action_menu_item(kind, &app, &current_action);
    }
}

pub(super) fn activate_action_menu_item(
    kind: ActionMenuItemKind,
    app: &LauncherServices,
    current_action: &Rc<dyn Fn() -> Option<RowAction>>,
) -> bool {
    let action = current_action();
    if let Some(command) = action_menu_command(kind, action.as_ref()) {
        app.send_window_command(command);
        true
    } else {
        false
    }
}

pub(super) fn action_menu_content(
    app: Arc<LauncherServices>,
    current_action: Rc<dyn Fn() -> Option<RowAction>>,
    current_row: Rc<dyn Fn() -> LauncherRow>,
    state: ActionMenuState,
) -> impl IntoElement {
    let ActionMenuState {
        search: action_search,
        selected: action_selected,
        input_ref: action_input_ref,
        accent_color,
        activate_selected: activate_selected_action,
        set_open: set_actions_open,
    } = state;
    let strings = app.ui_strings();
    let search_placeholder = strings.launcher_action_search.clone();
    let no_results = strings.launcher_action_no_results.clone();
    let height_action = current_action.clone();
    let height_strings = strings.clone();
    let actions = view()
        .flex_1()
        .flex_col()
        .px(px(8.0))
        .pt(px(ACTION_MENU_TOP_PADDING))
        .child({
            let current_action_for_items = current_action.clone();
            let strings = strings.clone();
            each(
                move || {
                    let action = current_action_for_items();
                    let items = action_menu_items(&strings, action.as_ref());
                    filtered_action_indices(&items, &action_search.get())
                        .into_iter()
                        .map(|index| items[index].clone())
                        .collect::<Vec<ActionMenuItem>>()
                },
                |item| item.kind,
                {
                    let app = app.clone();
                    let current_action = current_action.clone();
                    move |item: nsh_core::element::ReadSignal<ActionMenuItem>,
                          _: nsh_core::element::ReadSignal<usize>| {
                        let item = item.get_untracked();
                        let kind = item.kind;
                        action_panel_row(
                            item.label,
                            action_panel_icon(item.icon),
                            ActionPanelRowOptions {
                                keys: item.keys,
                                enabled: item.enabled,
                                enter: item.enter,
                                close_on_select: item.enabled,
                            },
                            move || action_selected.get() == Some(kind),
                            action_menu_item_handler(kind, app.clone(), current_action.clone()),
                        )
                    }
                },
            )
        })
        .child({
            let current_action = current_action.clone();
            let strings = strings.clone();
            when(
                move || {
                    let action = current_action();
                    let items = action_menu_items(&strings, action.as_ref());
                    filtered_action_indices(&items, &action_search.get()).is_empty()
                },
                move || {
                    view()
                        .w_full()
                        .h(px(ACTION_MENU_EMPTY_HEIGHT))
                        .items_center()
                        .justify_center()
                        .child(text(no_results.clone()).text_size(px(12.0)).text_color(rgb(
                            steward_ui_components::palette::RESULT_LABEL_FOREGROUND,
                        )))
                },
            )
        });

    view()
        .w_full()
        .h(move || {
            let action = height_action();
            let items = action_menu_items(&height_strings, action.as_ref());
            let visible_actions = filtered_action_indices(&items, &action_search.get()).len();
            px(action_menu_height(visible_actions))
        })
        .flex_col()
        .bg(rgb(0x363636))
        .child(action_menu_header(current_row, strings.application.clone()))
        .child(actions)
        .child(
            view()
                .h(px(ACTION_MENU_FOOTER_HEIGHT))
                .w_full()
                .px(px(16.0))
                .flex_row()
                .items_center()
                .gap_2()
                .border_t(px(1.0))
                .border_color(rgb(0x4a4a4a))
                .child(action_panel_icon(ActionPanelIcon::Search))
                .child(
                    input()
                        .test_id("action-search")
                        .element_ref(&action_input_ref)
                        .native_id("steward-action-search-input")
                        .role(AccessibilityRole::Search)
                        .flex_1()
                        .h(px(30.0))
                        .bg(rgba(0x00000000))
                        .value(move || action_search.get())
                        .placeholder(move || search_placeholder.clone())
                        .on_change({
                            let current_action = current_action.clone();
                            let strings = strings.clone();
                            move |text: &str| {
                                action_search.set(text.to_owned());
                                let action = current_action();
                                let items = action_menu_items(&strings, action.as_ref());
                                let matches = filtered_action_indices(&items, text);
                                action_selected
                                    .set(next_action_selection(&items, &matches, None, 1));
                            }
                        })
                        .on_submit({
                            let activate_selected_action = activate_selected_action.clone();
                            let set_actions_open = set_actions_open.clone();
                            move |_text: &str| {
                                if activate_selected_action() {
                                    set_actions_open(false);
                                }
                            }
                        })
                        .text_size(px(12.0))
                        .text_color(rgb(0xffffff))
                        .placeholder_color(rgb(
                            steward_ui_components::palette::RESULT_LABEL_FOREGROUND,
                        ))
                        .caret_color(move || rgb(accent_color.get()))
                        .selection_color(move || rgb(accent_color.get())),
                ),
        )
}

pub(super) fn action_panel_row(
    label: impl Into<String>,
    icon: impl IntoElement,
    options: ActionPanelRowOptions,
    selected: impl Fn() -> bool + 'static,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    menu_item()
        .disabled(!options.enabled)
        .on_select(on_select)
        .close_on_select(options.close_on_select)
        .w_full()
        .h(px(ACTION_MENU_ROW_HEIGHT))
        .px(px(8.0))
        .rounded(px(8.0))
        .flex_row()
        .items_center()
        .gap_2()
        .bg(move || {
            if selected() {
                rgb(0x4a4a4a)
            } else {
                rgba(0x00000000)
            }
        })
        .hover(|style| style.bg(rgb(0x4a4a4a)))
        .child(icon)
        .child(
            view().flex_1().min_w(px(0.0)).child(
                text(label.into())
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(rgb(0xffffff))
                    .number_of_lines(1),
            ),
        )
        .child(action_shortcut_hint(options.keys, options.enter))
}

pub(super) fn action_shortcut_hint(keys: &'static [&'static str], enter: bool) -> impl IntoElement {
    let mut hint = view().flex_row().items_center().gap_1();
    for key in keys {
        hint = hint.child(action_shortcut_key(key));
    }
    if enter {
        hint = hint.child(action_shortcut_enter());
    }
    hint
}

pub(super) fn action_shortcut_key(key: &'static str) -> impl IntoElement {
    action_shortcut_keycap(
        text(key)
            .text_size(px(10.0))
            .line_height(px(18.0))
            .text_color(rgb(steward_ui_components::palette::RESULT_LABEL_FOREGROUND)),
    )
}

pub(super) fn action_shortcut_enter() -> impl IntoElement {
    action_shortcut_keycap(
        view().w(px(12.0)).h(px(12.0)).child(
            canvas(move || {
                Painter::new()
                    .stroke_color(rgb(steward_ui_components::palette::RESULT_LABEL_FOREGROUND))
                    .line_width(1.35)
                    .line_cap(LineCap::Round)
                    .line_join(LineJoin::Round)
                    .stroke_svg("M9 3.5 L9 7.5 L3.5 7.5 M5.5 5.5 L3.5 7.5 L5.5 9.5")
            })
            .size_full(),
        ),
    )
}

pub(super) fn action_shortcut_keycap(content: impl IntoElement) -> impl IntoElement {
    view()
        .h(px(18.0))
        .min_w(px(22.0))
        .px(px(5.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(rgb(0x5e5e5e))
        .items_center()
        .justify_center()
        .child(content)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ActionPanelIcon {
    Application,
    Play,
    File,
    Copy,
    Globe,
    Settings,
    Close,
    Package,
    Shield,
    FolderOpen,
    Info,
    Search,
}

pub(super) fn action_menu_header(
    current_row: Rc<dyn Fn() -> LauncherRow>,
    fallback_title: String,
) -> impl IntoElement {
    let has_icon_row = current_row.clone();
    let icon_row = current_row.clone();
    let title_row = current_row;
    let has_icon = move || has_icon_row().icon.is_some();
    let icon_source: Rc<dyn Fn() -> String> = Rc::new(move || icon_row().icon.unwrap_or_default());
    view()
        .h(px(ACTION_MENU_HEADER_HEIGHT))
        .w_full()
        .px(px(16.0))
        .flex_row()
        .items_center()
        .gap_2()
        .border_b(px(1.0))
        .border_color(rgb(0x4a4a4a))
        .child(
            view()
                .w(px(18.0))
                .h(px(18.0))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .child(
                    when(has_icon, move || {
                        let icon_source = icon_source.clone();
                        image(move || icon_source()).w(px(18.0)).h(px(18.0))
                    })
                    .otherwise(|| action_panel_icon_sized(ActionPanelIcon::Application, 18.0)),
                ),
        )
        .child(
            view().flex_1().min_w(px(0.0)).child(
                text(move || {
                    let row = title_row();
                    if row.title.is_empty() {
                        fallback_title.clone()
                    } else {
                        row.title
                    }
                })
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(rgb(0xffffff))
                .number_of_lines(1),
            ),
        )
}

pub(super) fn action_panel_icon(kind: ActionPanelIcon) -> impl IntoElement {
    action_panel_icon_sized(kind, 14.0)
}

pub(super) fn action_panel_icon_sized(kind: ActionPanelIcon, size: f32) -> impl IntoElement {
    view().w(px(size)).h(px(size)).child(
        canvas(move || {
            // Lucide icons (ISC), kept at their 24-unit viewBox and scaled to the row size.
            Painter::new()
                .scale(size / 24.0, size / 24.0)
                .stroke_color(rgb(0xd0d0d0))
                .line_width(2.0)
                .line_cap(LineCap::Round)
                .line_join(LineJoin::Round)
                .stroke_svg(match kind {
                    ActionPanelIcon::Application => {
                        "M4 4 H20 A2 2 0 0 1 22 6 V18 A2 2 0 0 1 20 20 H4 A2 2 0 0 1 2 18 V6 A2 2 0 0 1 4 4 Z M10 4 V8 M2 8 H22 M6 4 V8"
                    }
                    ActionPanelIcon::Play => "M6 3 L20 12 L6 21 Z",
                    ActionPanelIcon::File => {
                        "M15 2 H6 A2 2 0 0 0 4 4 V20 A2 2 0 0 0 6 22 H18 A2 2 0 0 0 20 20 V7 Z M14 2 V6 A2 2 0 0 0 16 8 H20"
                    }
                    ActionPanelIcon::Copy => {
                        "M8 8 H18 A2 2 0 0 1 20 10 V20 A2 2 0 0 1 18 22 H8 A2 2 0 0 1 6 20 V10 A2 2 0 0 1 8 8 Z M4 16 C2.9 16 2 15.1 2 14 V4 C2 2.9 2.9 2 4 2 H14 C15.1 2 16 2.9 16 4"
                    }
                    ActionPanelIcon::Globe => {
                        "M12 2 A10 10 0 1 0 12 22 A10 10 0 1 0 12 2 Z M12 2 A14.5 14.5 0 0 0 12 22 M12 2 A14.5 14.5 0 0 1 12 22 M2 12 H22"
                    }
                    ActionPanelIcon::Settings => {
                        "M21 4 H14 M10 4 H3 M21 12 H12 M8 12 H3 M21 20 H16 M12 20 H3 M14 2 V6 M8 10 V14 M16 18 V22"
                    }
                    ActionPanelIcon::Close => "M18 6 L6 18 M6 6 L18 18",
                    ActionPanelIcon::Package => {
                        "M21 8 A2 2 0 0 0 20 6.27 L13 2.27 A2 2 0 0 0 11 2.27 L4 6.27 A2 2 0 0 0 3 8 V16 A2 2 0 0 0 4 17.73 L11 21.73 A2 2 0 0 0 13 21.73 L20 17.73 A2 2 0 0 0 21 16 Z M3.3 7 L12 12 L20.7 7 M12 22 V12"
                    }
                    ActionPanelIcon::Shield => {
                        "M20 13 C20 18 16.5 20.5 12.34 21.95 A1 1 0 0 1 11.67 21.94 C7.5 20.5 4 18 4 13 V6 A1 1 0 0 1 5 5 C7 5 9.5 3.8 11.24 2.28 A1.17 1.17 0 0 1 12.76 2.28 C14.51 3.81 17 5 19 5 A1 1 0 0 1 20 6 Z M9 12 L11 14 L15 10"
                    }
                    ActionPanelIcon::FolderOpen => {
                        "M6 14 L7.5 11.1 A2 2 0 0 1 9.24 10 H20 A2 2 0 0 1 21.94 12.5 L20.4 18.5 A2 2 0 0 1 18.45 20 H4 A2 2 0 0 1 2 18 V5 A2 2 0 0 1 4 3 H7.9 A2 2 0 0 1 9.59 3.9 L10.4 5.1 A2 2 0 0 0 12.07 6 H18 A2 2 0 0 1 20 8 V10"
                    }
                    ActionPanelIcon::Info => {
                        "M12 2 A10 10 0 1 0 12 22 A10 10 0 1 0 12 2 Z M12 16 V12 M12 8 H12.01"
                    }
                    ActionPanelIcon::Search => {
                        "M11 3 A8 8 0 1 0 11 19 A8 8 0 1 0 11 3 Z M21 21 L16.7 16.7"
                    }
                })
        })
        .size_full(),
    )
}

pub(super) fn row_path(action: &RowAction) -> Option<&std::path::PathBuf> {
    match action {
        RowAction::LaunchApp(path)
        | RowAction::RunAsAdministrator(path)
        | RowAction::OpenFile(path)
        | RowAction::RevealInExplorer(path)
        | RowAction::ShowProperties(path) => Some(path),
        _ => None,
    }
}
