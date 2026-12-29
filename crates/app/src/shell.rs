//! Native NSH Rust launcher root. This surface never starts QuickJS.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use nsh_base::{menu, menu_item, MenuEvent};
use nsh_core::canvas::{LineCap, LineJoin};
use nsh_core::element::{input, StyleRefinement};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;
use steward_ui_components::{result_list, LauncherRow};

use crate::config::{
    LAUNCHER_HEADER_HEIGHT, LAUNCHER_INPUT_HEIGHT, LAUNCHER_INPUT_INSET, LAUNCHER_MARGIN,
    LAUNCHER_STATUS_BAR_HEIGHT,
};
use crate::launcher_model::{FeatureId, LauncherItem, LauncherSection};
use crate::services::{services, LauncherServices, RowAction, WindowCommand};

mod actions;
#[cfg(test)]
mod tests;

use actions::*;

const MAX_VISIBLE_ROWS: usize = 8;
const ROW_HEIGHT: f32 = 42.0;
const RESULT_SEPARATOR_HEIGHT: f32 = 1.0;
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(40);
/// NSH's native input caret is 1px and has no width style; the launcher draws
/// a slightly wider accent caret so it stays legible over glass backgrounds.
const LAUNCHER_CARET_WIDTH: f32 = 2.0;
const CARET_BLINK_INTERVAL: Duration = Duration::from_millis(530);
const ACTION_MENU_MIN_HEIGHT: f32 = 380.0;
const ACTION_MENU_HEADER_HEIGHT: f32 = 40.0;
const ACTION_MENU_ROW_HEIGHT: f32 = 32.0;
const ACTION_MENU_FOOTER_HEIGHT: f32 = 39.0;
const ACTION_MENU_EMPTY_HEIGHT: f32 = 40.0;
const ACTION_MENU_TOP_PADDING: f32 = 8.0;
const STATUS_HINT_HEIGHT: f32 = 26.0;
/// Keep reasserting the field across the activation/IME hand-off instead of
/// relying on one focus command landing on the right frame.
const FOCUS_RETRIES: u8 = 5;

#[derive(Clone, Copy)]
enum SelectionMode {
    Reset,
    Preserve,
}

type LauncherFilter = Rc<dyn Fn(&str, SelectionMode)>;

fn insert_update_available_row(
    items: &mut Vec<LauncherItem>,
    version: Option<&str>,
    strings: &crate::i18n::UiStrings,
) {
    let Some(version) = version else {
        return;
    };
    items.insert(
        0,
        LauncherItem::from_row(
            FeatureId::Update,
            LauncherSection::Favorites,
            LauncherRow {
                id: "steward-update-available".into(),
                title: strings.launcher_update_available.clone(),
                subtitle: format!("Steward v{version}"),
                icon: Some(crate::icons::owned(crate::icons::REFRESH)),
                subtitle_placement: Default::default(),
            },
            RowAction::OpenUpdateSettings,
        ),
    );
}

#[component]
pub fn StewardLauncher() -> impl IntoElement {
    let app: Arc<LauncherServices> = services().expect("launcher services in EngineContext");
    let query = signal(String::new());
    let rows = signal(Vec::<LauncherRow>::new());
    let actions = signal(Vec::<RowAction>::new());
    let selected = signal(0_usize);
    let first_visible = signal(0_usize);
    let generation = signal(0_u64);
    let actions_open = signal(false);
    let action_search = signal(String::new());
    let action_selected = signal(None::<ActionMenuItemKind>);
    let input_ref = element_ref();
    let action_input_ref = element_ref();
    let list_ref = element_ref();

    let filter: LauncherFilter = {
        let app = app.clone();
        Rc::new(move |text: &str, selection_mode: SelectionMode| {
            let preserve_selection = matches!(selection_mode, SelectionMode::Preserve);
            query.set(text.to_owned());
            let next = generation.with_untracked(|generation| *generation + 1);
            generation.set(next);
            let app = app.clone();
            let query_text = text.to_owned();
            set_timeout(SEARCH_DEBOUNCE, move || {
                if generation.get_untracked() != next {
                    return;
                }
                spawn(async move {
                    if let Some(reply) = app.search(next, query_text).await {
                        if generation.get() == reply.generation {
                            let mut items = reply.items;
                            if let Some(notice) = app.notice() {
                                let action = match notice.kind {
                                    steward_plugin_contract::PluginNoticeKind::Confirmation {
                                        id,
                                        confirm_label,
                                        ..
                                    } => RowAction::ConfirmNotice {
                                        plugin_id: notice.plugin_id.unwrap_or_default(),
                                        id,
                                        label: confirm_label,
                                    },
                                    _ => RowAction::DismissNotice,
                                };
                                items.insert(
                                    0,
                                    LauncherItem::from_row(
                                        FeatureId::Notice,
                                        LauncherSection::Favorites,
                                        LauncherRow {
                                            id: "launch-notice".into(),
                                            title: notice.title,
                                            subtitle: notice.message,
                                            icon: None,
                                            subtitle_placement: Default::default(),
                                        },
                                        action,
                                    ),
                                );
                            }
                            let update = app.available_update();
                            insert_update_available_row(
                                &mut items,
                                update.as_deref(),
                                &app.ui_strings(),
                            );
                            let rows_value =
                                items.iter().map(LauncherItem::to_row).collect::<Vec<_>>();
                            let actions_value = items
                                .iter()
                                .map(|item| item.action.clone())
                                .collect::<Vec<_>>();
                            let previous_selected = selected.get_untracked();
                            let previous_first_visible = first_visible.get_untracked();
                            let selected_id = if preserve_selection {
                                rows.with_untracked(|rows| {
                                    rows.get(previous_selected).map(|row| row.id.clone())
                                })
                            } else {
                                None
                            };
                            let preserved_index = selected_id
                                .as_ref()
                                .and_then(|id| rows_value.iter().position(|row| &row.id == id));
                            let height = launcher_height(rows_value.len().min(MAX_VISIBLE_ROWS));
                            if !preserve_selection || preserved_index.is_none() {
                                actions_open.set(false);
                                action_search.set(String::new());
                                action_selected.set(None);
                            }
                            rows.set(rows_value);
                            actions.set(actions_value);
                            let selected_index = if preserve_selection {
                                preserved_index.unwrap_or_else(|| {
                                    rows.with_untracked(|rows| {
                                        previous_selected.min(rows.len().saturating_sub(1))
                                    })
                                })
                            } else {
                                0
                            };
                            selected.set(selected_index);
                            if preserve_selection {
                                let first = previous_first_visible;
                                if selected_index < first {
                                    list_ref.scroll_to_index(
                                        selected_index as u32,
                                        percentage(0.0),
                                        px(0.0),
                                        false,
                                    );
                                } else if selected_index >= first + MAX_VISIBLE_ROWS {
                                    list_ref.scroll_to_index(
                                        selected_index as u32,
                                        percentage(1.0),
                                        px(0.0),
                                        false,
                                    );
                                }
                            } else {
                                first_visible.set(0);
                                if previous_first_visible != 0 {
                                    list_ref.scroll_to_index(0, percentage(0.0), px(0.0), false);
                                }
                            }
                            app.send_window_command(WindowCommand::Resize { height });
                        }
                    }
                });
            });
        })
    };
    filter("", SelectionMode::Reset);

    let observed_revision = signal(app.search_revision());
    let observed_locale = signal(app.locale_revision());
    let observed_update_revision = signal(app.update_revision());
    let observed_launcher_reset = signal(app.launcher_reset_revision());
    let observed_launcher_focus = signal(app.launcher_focus_revision());
    let focus_retries = signal(0_u8);
    let scrim_alpha = signal(app.launcher_scrim_alpha());
    let accent_color = signal(app.accent_color());
    let caret_bounds = signal(None::<Bounds<Points>>);
    let caret_focused = signal(true);
    let caret_collapsed = signal(true);
    let caret_composing = signal(false);
    let caret_blink_on = signal(true);
    set_interval(CARET_BLINK_INTERVAL, move || {
        if caret_focused.get_untracked() {
            caret_blink_on.update(|visible| *visible = !*visible);
        }
    });
    set_interval(Duration::from_millis(250), {
        let app = app.clone();
        let filter = filter.clone();
        move || {
            let revision = app.search_revision();
            let locale_revision = app.locale_revision();
            let update_revision = app.update_revision();
            let search_changed = revision != observed_revision.get_untracked();
            let locale_changed = locale_revision != observed_locale.get_untracked();
            let update_changed = update_revision != observed_update_revision.get_untracked();
            if search_changed {
                observed_revision.set(revision);
            }
            if locale_changed {
                observed_locale.set(locale_revision);
            }
            if update_changed {
                observed_update_revision.set(update_revision);
            }
            if search_changed || locale_changed || update_changed {
                filter(&query.get_untracked(), SelectionMode::Preserve);
            }
        }
    });
    set_interval(Duration::from_millis(20), {
        let app = app.clone();
        let filter = filter.clone();
        move || {
            let reset_revision = app.launcher_reset_revision();
            let focus_revision = app.launcher_focus_revision();
            let launcher_scrim_alpha = app.launcher_scrim_alpha();
            let launcher_accent_color = app.accent_color();
            let reset_changed = reset_revision != observed_launcher_reset.get_untracked();
            let focus_changed = focus_revision != observed_launcher_focus.get_untracked();
            if reset_changed {
                observed_launcher_reset.set(reset_revision);
                filter("", SelectionMode::Reset);
                input_ref.set_selection(0, 0);
                caret_bounds.set(None);
                caret_collapsed.set(true);
            }
            if focus_changed {
                observed_launcher_focus.set(focus_revision);
            }
            if launcher_scrim_alpha != scrim_alpha.get_untracked() {
                scrim_alpha.set(launcher_scrim_alpha);
            }
            if launcher_accent_color != accent_color.get_untracked() {
                accent_color.set(launcher_accent_color);
            }
            if reset_changed || focus_changed {
                app.send_window_command(WindowCommand::FocusLauncher);
                input_ref.focus();
                focus_retries.set(FOCUS_RETRIES);
            } else if focus_retries.get_untracked() > 0 {
                focus_retries.update(|remaining| *remaining -= 1);
                app.send_window_command(WindowCommand::FocusLauncher);
                input_ref.focus();
            }
        }
    });

    let activate: Rc<dyn Fn(usize)> = {
        let app = app.clone();
        Rc::new(move |index: usize| {
            let action = actions.with_untracked(|actions| actions.get(index).cloned());
            if let Some(action) = action {
                app.send_window_command(WindowCommand::Activate(action));
            }
        })
    };
    let submit: Rc<dyn Fn(&str)> = {
        let app = app.clone();
        Rc::new(move |text: &str| {
            let action = actions.with_untracked(|actions| {
                submission_action(actions, selected.get_untracked(), text)
            });
            if let Some(action) = action {
                app.send_window_command(WindowCommand::Activate(action));
            }
        })
    };
    let activate_selected_action: Rc<dyn Fn() -> bool> = {
        let app = app.clone();
        Rc::new(move || {
            let selected_index = selected.get_untracked();
            let action = actions.with_untracked(|actions| actions.get(selected_index).cloned());
            let items = action_menu_items(&app.ui_strings(), action.as_ref());
            let selected = action_selected.get_untracked();
            let Some(item) = items
                .iter()
                .find(|item| Some(item.kind) == selected && item.enabled)
            else {
                return false;
            };
            let command = action_menu_command(item.kind, action.as_ref());
            if let Some(command) = command {
                app.send_window_command(command);
                true
            } else {
                false
            }
        })
    };
    let select_relative: Rc<dyn Fn(isize)> = {
        Rc::new(move |delta: isize| {
            let len = rows.with_untracked(Vec::len);
            if len == 0 {
                return;
            }
            let Some(next) = next_selection(selected.get_untracked(), len, delta) else {
                let current = selected.get_untracked().min(len - 1);
                let first = first_visible.get_untracked();
                // At either boundary the selection is already correct. Avoid
                // issuing a scroll command on every repeat key when the row is
                // already visible, but still recover from a pending or native
                // scroll that has moved the boundary row out of view.
                if current >= first && current < first + MAX_VISIBLE_ROWS {
                    return;
                }
                let position = if delta < 0 { 0.0 } else { 1.0 };
                selected.update(|selection| *selection = current);
                list_ref.scroll_to_index(current as u32, percentage(position), px(0.0), false);
                return;
            };
            selected.set(next);
            let first = first_visible.get_untracked();
            if next < first {
                list_ref.scroll_to_index(next as u32, percentage(0.0), px(0.0), false);
            } else if next >= first + MAX_VISIBLE_ROWS {
                list_ref.scroll_to_index(next as u32, percentage(1.0), px(0.0), false);
            }
        })
    };
    let set_actions_open: Rc<dyn Fn(bool)> = {
        let app = app.clone();
        Rc::new(move |open: bool| {
            actions_open.set(open);
            if open {
                action_search.set(String::new());
                action_selected.set(Some(ActionMenuItemKind::Primary));
                let action_input_ref = action_input_ref;
                set_timeout(Duration::from_millis(10), move || {
                    action_input_ref.focus();
                });
            } else {
                let input_ref = input_ref;
                set_timeout(Duration::from_millis(10), move || {
                    input_ref.focus();
                });
            }
            let visible_rows = rows.with_untracked(Vec::len).min(MAX_VISIBLE_ROWS);
            let height = if open {
                launcher_height_with_actions(visible_rows)
            } else {
                launcher_height(visible_rows)
            };
            app.send_window_command(WindowCommand::Resize { height });
        })
    };
    let select_action_relative: Rc<dyn Fn(isize)> = {
        let app = app.clone();
        Rc::new(move |delta: isize| {
            let selected_index = selected.get_untracked();
            let action = actions.with_untracked(|actions| actions.get(selected_index).cloned());
            let items = action_menu_items(&app.ui_strings(), action.as_ref());
            let matches = filtered_action_indices(&items, &action_search.get_untracked());
            if let Some(next) =
                next_action_selection(&items, &matches, action_selected.get_untracked(), delta)
            {
                action_selected.set(Some(next));
            }
        })
    };
    let key_handler: Rc<dyn Fn(&str)> = {
        let app = app.clone();
        let select_relative = select_relative.clone();
        let select_action_relative = select_action_relative.clone();
        let activate_selected_action = activate_selected_action.clone();
        let submit = submit.clone();
        let set_actions_open = set_actions_open.clone();
        Rc::new(move |key: &str| {
            if crate::metrics::enabled() {
                crate::metrics::value("launcher_key", 1, serde_json::json!({ "key": key }));
            }
            match key {
                "up" | "ArrowUp" => {
                    if actions_open.get_untracked() {
                        select_action_relative(-1);
                    } else {
                        select_relative(-1);
                    }
                }
                "down" | "ArrowDown" => {
                    if actions_open.get_untracked() {
                        select_action_relative(1);
                    } else {
                        select_relative(1);
                    }
                }
                "escape" | "Escape" => {
                    if actions_open.get_untracked() {
                        set_actions_open(false);
                    } else if app.notice().is_some_and(|notice| {
                        matches!(
                            notice.kind,
                            steward_plugin_contract::PluginNoticeKind::Confirmation { .. }
                        )
                    }) {
                        app.send_window_command(WindowCommand::Activate(RowAction::DismissNotice));
                    } else {
                        app.send_window_command(WindowCommand::Hide);
                    }
                }
                "enter" | "Enter" => {
                    if actions_open.get_untracked() {
                        if activate_selected_action() {
                            set_actions_open(false);
                        }
                    } else {
                        submit(&query.get_untracked());
                    }
                }
                "ctrl+k" | "control+k" if actions.with_untracked(Vec::len) > 0 => {
                    set_actions_open(!actions_open.get_untracked());
                }
                _ => {}
            }
        })
    };

    bind_launcher_key("up", true, key_handler.clone());
    bind_launcher_key("down", true, key_handler.clone());
    bind_launcher_key("enter", false, key_handler.clone());
    bind_launcher_key("ctrl+k", false, key_handler.clone());
    bind_launcher_key("escape", false, key_handler);
    let open_settings_handler: Rc<dyn Fn(&str)> = {
        let app = app.clone();
        Rc::new(move |pressed| {
            let configured = crate::hotkeys::launcher_shortcut(&app.settings_hotkey());
            if configured.is_some_and(|configured| configured.eq_ignore_ascii_case(pressed)) {
                app.send_window_command(WindowCommand::OpenSettings);
            }
        })
    };
    let settings_shortcut = crate::hotkeys::launcher_shortcut(&app.settings_hotkey())
        .unwrap_or_else(|| "ctrl+,".into());
    bind_launcher_key(&settings_shortcut, false, open_settings_handler);

    add_input_focus(&input_ref);
    let has_rows = move || rows.with(|rows| !rows.is_empty());
    let current_action: Rc<dyn Fn() -> Option<RowAction>> =
        Rc::new(move || actions.with(|actions| actions.get(selected.get()).cloned()));
    let run_as_administrator_handler: Rc<dyn Fn(&str)> = {
        let app = app.clone();
        let current_action = current_action.clone();
        Rc::new(move |_| {
            let action = current_action();
            if let Some(command) =
                action_menu_command(ActionMenuItemKind::RunAsAdministrator, action.as_ref())
            {
                app.send_window_command(command);
            }
        })
    };
    bind_launcher_key("ctrl+shift+enter", false, run_as_administrator_handler);
    let current_row: Rc<dyn Fn() -> LauncherRow> = {
        Rc::new(move || rows.with(|rows| rows.get(selected.get()).cloned().unwrap_or_default()))
    };
    let primary_action_label: Rc<dyn Fn() -> String> = {
        let app = app.clone();
        let current_action = current_action.clone();
        Rc::new(move || {
            let _ = observed_locale.get();
            primary_action_label(current_action().as_ref(), &app.ui_strings())
        })
    };
    let settings_button_app = app.clone();

    view()
        .relative()
        .size_full()
        .py(px(LAUNCHER_MARGIN))
        .window_drag(true)
        .bg(rgb(steward_ui_components::palette::BACKGROUND).opacity(scrim_alpha.get()))
        .child(
            view()
                .size_full()
                .flex_col()
                .overflow_hidden()
                .child(
                    view()
                        .h(px(LAUNCHER_HEADER_HEIGHT))
                        .px(px(LAUNCHER_INPUT_INSET))
                        .flex_row()
                        .items_center()
                        .window_drag(true)
                        .child(
                            input()
                                .element_ref(&input_ref)
                                .native_id("steward-launcher-input")
                                .role(AccessibilityRole::Search)
                                .flex_1()
                                .h(px(LAUNCHER_INPUT_HEIGHT))
                                .bg(rgba(0x00000000))
                                .value(move || query.get())
                                .placeholder({
                                    let app = app.clone();
                                    move || {
                                        let _ = observed_locale.get();
                                        app.search_placeholder()
                                    }
                                })
                                .on_change({
                                    let filter = filter.clone();
                                    move |text: &str| {
                                        caret_blink_on.set(true);
                                        if crate::metrics::enabled() {
                                            crate::metrics::value(
                                                "launcher_input_update",
                                                text.chars().count() as u64,
                                                serde_json::json!({}),
                                            );
                                        }
                                        filter(text, SelectionMode::Reset);
                                    }
                                })
                                .on_submit({
                                    let submit = submit.clone();
                                    move |text: &str| submit(text)
                                })
                                .on_focus(move || {
                                    caret_focused.set(true);
                                    caret_blink_on.set(true);
                                })
                                .on_blur(move || {
                                    caret_focused.set(false);
                                    caret_blink_on.set(false);
                                })
                                .on_caret_move(move |event: &CaretEvent| {
                                    let bounds = event.page_bounds;
                                    caret_bounds.set(
                                        (bounds.size.width.0 > 0.0 && bounds.size.height.0 > 0.0)
                                            .then_some(bounds),
                                    );
                                    caret_blink_on.set(true);
                                })
                                .on_selection_change(move |selection: &Selection| {
                                    caret_collapsed.set(selection.start == selection.end);
                                    caret_blink_on.set(true);
                                })
                                .on_composition_change(move |composition: &Composition| {
                                    caret_composing.set(composition.composing);
                                    caret_blink_on.set(true);
                                })
                                .text_size(px(16.0))
                                .text_color(rgb(steward_ui_components::palette::FOREGROUND))
                                .placeholder_color(
                                    rgb(steward_ui_components::palette::FOREGROUND).opacity(
                                        steward_ui_components::palette::PLACEHOLDER_OPACITY,
                                    ),
                                )
                                .caret(false)
                                .selection_color(move || rgb(accent_color.get())),
                        ),
                )
                .when(has_rows(), |this| {
                    this.child(
                        view()
                            .flex_none()
                            .w_full()
                            .h(px(RESULT_SEPARATOR_HEIGHT))
                            .bg(rgb(0xffffff).opacity(0.04)),
                    )
                })
                .child(
                    view()
                        .test_id("launcher-results")
                        .flex_1()
                        .min_h(px(0.0))
                        .flex_col()
                        .window_drag(false)
                        .child(result_list(
                            rows,
                            selected,
                            &list_ref,
                            first_visible,
                            move || {
                                rgb(0xffffff).opacity(crate::theme::adaptive_selection_alpha(
                                    scrim_alpha.get(),
                                ))
                            },
                            {
                                let activate = activate.clone();
                                move |index| activate(index)
                            },
                        )),
                )
                .child(
                    view()
                        .test_id("launcher-status")
                        .flex_none()
                        .h(px(LAUNCHER_STATUS_BAR_HEIGHT))
                        .w_full()
                        .px(px(LAUNCHER_INPUT_INSET))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .border_t(px(1.0))
                        .border_color(rgb(steward_ui_components::palette::FOREGROUND).opacity(0.04))
                        .window_drag(false)
                        .child(selection_status_icon(rows, selected, move || {
                            settings_button_app.send_window_command(WindowCommand::OpenSettings);
                        }))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(primary_action_status_hint(
                                    {
                                        let primary_action_label = primary_action_label.clone();
                                        move || primary_action_label()
                                    },
                                    {
                                        let activate = activate.clone();
                                        move || {
                                            activate(selected.with_untracked(|selected| *selected));
                                        }
                                    },
                                ))
                                .child({
                                    let app = app.clone();
                                    let set_actions_open = set_actions_open.clone();
                                    let current_action = current_action.clone();
                                    let current_row = current_row.clone();
                                    let on_open_change = set_actions_open.clone();
                                    menu()
                                        .open(move || Some(actions_open.get()))
                                        .placement(Placement::Top)
                                        .align(Align::End)
                                        .popup_style(actions_popup_style)
                                        .on_open_change(move |event: &MenuEvent| {
                                            if let MenuEvent::OpenChange(open, _) = event {
                                                if *open && actions.with_untracked(Vec::len) == 0 {
                                                    return;
                                                }
                                                on_open_change(*open);
                                            }
                                        })
                                        .trigger(action_status_hint({
                                            let app = app.clone();
                                            move || {
                                                let _ = observed_locale.get();
                                                app.ui_strings().launcher_actions
                                            }
                                        }))
                                        .child(action_menu_content(
                                            app,
                                            current_action,
                                            current_row,
                                            ActionMenuState {
                                                search: action_search,
                                                selected: action_selected,
                                                input_ref: action_input_ref,
                                                accent_color,
                                                activate_selected: activate_selected_action,
                                                set_open: set_actions_open,
                                            },
                                        ))
                                }),
                        ),
                ),
        )
        .child(launcher_caret(LauncherCaretState {
            bounds: caret_bounds,
            focused: caret_focused,
            collapsed: caret_collapsed,
            composing: caret_composing,
            blink_on: caret_blink_on,
            accent_color,
        }))
}

fn launcher_height(visible_rows: usize) -> f32 {
    LAUNCHER_HEADER_HEIGHT
        + LAUNCHER_MARGIN * 2.0
        + visible_rows as f32 * ROW_HEIGHT
        + LAUNCHER_STATUS_BAR_HEIGHT
        + if visible_rows == 0 {
            0.0
        } else {
            RESULT_SEPARATOR_HEIGHT
        }
}

fn launcher_height_with_actions(visible_rows: usize) -> f32 {
    launcher_height(visible_rows).max(ACTION_MENU_MIN_HEIGHT)
}

fn action_menu_height(visible_actions: usize) -> f32 {
    let actions_height = if visible_actions == 0 {
        ACTION_MENU_EMPTY_HEIGHT
    } else {
        visible_actions as f32 * ACTION_MENU_ROW_HEIGHT
    };
    ACTION_MENU_TOP_PADDING + ACTION_MENU_HEADER_HEIGHT + actions_height + ACTION_MENU_FOOTER_HEIGHT
}

fn selection_status_icon(
    rows: Signal<Vec<LauncherRow>>,
    selected: Signal<usize>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let icon = move || {
        rows.with(|rows| {
            rows.get(selected.get())
                .and_then(|row| row.icon.clone())
                .unwrap_or_default()
        })
    };
    let has_icon =
        move || rows.with(|rows| rows.get(selected.get()).is_some_and(|r| r.icon.is_some()));
    view()
        .test_id("launcher-settings")
        .w(px(24.0))
        .h(px(24.0))
        .rounded(px(6.0))
        .items_center()
        .justify_center()
        .hover(|style| style.bg(rgb(steward_ui_components::palette::FOREGROUND).opacity(0.08)))
        .cursor_pointer()
        .on_press(on_press)
        .child(
            view()
                .w(px(18.0))
                .h(px(18.0))
                .items_center()
                .justify_center()
                .when(has_icon(), move |status| {
                    status.child(image(icon).w(px(18.0)).h(px(18.0)).flex_shrink_0())
                })
                .when(!has_icon(), |status| status.child(generic_status_icon())),
        )
}

fn generic_status_icon() -> impl IntoElement {
    let color = rgb(steward_ui_components::palette::RESULT_LABEL_FOREGROUND);
    view()
        .w(px(16.0))
        .h(px(16.0))
        .flex_col()
        .justify_center()
        .gap_1()
        .child(view().w(px(14.0)).h(px(2.0)).rounded(px(1.0)).bg(color))
        .child(view().w(px(10.0)).h(px(2.0)).rounded(px(1.0)).bg(color))
}

fn actions_popup_style(style: StyleRefinement) -> StyleRefinement {
    style
        .w(px(350.0))
        .p(px(0.0))
        .rounded(px(10.0))
        .bg(rgb(0x363636))
        .border_1()
        .border_color(rgb(0x5e5e5e))
        .overflow_hidden()
        .shadow_lg()
}

fn primary_action_status_hint(
    label: impl Fn() -> String + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .h(px(STATUS_HINT_HEIGHT))
        .px(px(6.0))
        .rounded(px(6.0))
        .hover(|style| style.bg(rgb(steward_ui_components::palette::FOREGROUND).opacity(0.06)))
        .on_press(on_press)
        .child(
            text(label)
                .text_size(px(11.0))
                .line_height(px(22.0))
                .text_color(rgb(steward_ui_components::palette::FOREGROUND))
                .number_of_lines(1),
        )
        .child(enter_status_key())
}

fn action_status_hint(label: impl Fn() -> String + 'static) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .h(px(STATUS_HINT_HEIGHT))
        .px(px(6.0))
        .rounded(px(6.0))
        .hover(|style| style.bg(rgb(steward_ui_components::palette::FOREGROUND).opacity(0.06)))
        .child(
            text(label)
                .text_size(px(11.0))
                .line_height(px(22.0))
                .text_color(rgb(steward_ui_components::palette::RESULT_LABEL_FOREGROUND)),
        )
        .child(status_key("Ctrl"))
        .child(status_key("K"))
}

fn primary_action_label(action: Option<&RowAction>, strings: &crate::i18n::UiStrings) -> String {
    match action {
        Some(RowAction::LaunchApp(_) | RowAction::RunAsAdministrator(_)) => {
            strings.launcher_open_application.clone()
        }
        Some(RowAction::OpenFile(_)) => strings.launcher_open_file.clone(),
        Some(RowAction::CopyText(_)) => strings.launcher_copy.clone(),
        Some(RowAction::OpenUrl(_)) => strings.open_url.clone(),
        Some(RowAction::OpenSettings(_)) => strings.launcher_open_settings.clone(),
        Some(RowAction::OpenUpdateSettings) => strings.launcher_open_settings.clone(),
        Some(RowAction::DismissUpdate) => strings.launcher_close.clone(),
        Some(RowAction::DismissNotice) => strings.launcher_close.clone(),
        Some(RowAction::ConfirmNotice { label, .. }) => label.clone(),
        Some(RowAction::OpenPlugin { .. }) => strings.launcher_open_plugin.clone(),
        Some(RowAction::InstallPlugin(_)) => strings.launcher_install_plugin.clone(),
        Some(RowAction::RevealInExplorer(_)) => strings.launcher_open_location.clone(),
        Some(RowAction::ShowProperties(_)) => strings.launcher_properties.clone(),
        None => strings.launcher_open.clone(),
    }
}

fn status_key(key: &'static str) -> impl IntoElement {
    status_keycap(
        text(key)
            .text_size(px(10.0))
            .line_height(px(18.0))
            .text_color(rgb(steward_ui_components::palette::RESULT_LABEL_FOREGROUND)),
    )
}

fn enter_status_key() -> impl IntoElement {
    status_keycap(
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

fn status_keycap(content: impl IntoElement) -> impl IntoElement {
    view()
        .h(px(18.0))
        .min_w(px(22.0))
        .px(px(5.0))
        .rounded(px(5.0))
        .bg(rgb(steward_ui_components::palette::FOREGROUND).opacity(0.08))
        .items_center()
        .justify_center()
        .child(content)
}

fn bind_launcher_key(key: &str, repeat: bool, handler: Rc<dyn Fn(&str)>) {
    on_key_with(
        key,
        KeyOptions {
            scope: KeyScope::Window,
            when: When::Always,
            repeat,
            pass_through: false,
            for_focus: false,
            over_focused: OverFocused::Never,
        },
        move |key| handler(key),
    );
}

fn next_selection(current: usize, len: usize, delta: isize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let current = current.min(len - 1);
    let next = (current as isize + delta).clamp(0, len as isize - 1) as usize;
    (next != current).then_some(next)
}

/// Enter activates the selected row. The calculator row is always first, so
/// evaluate the current query directly when it is selected instead of
/// depending on an asynchronous search reply having updated `actions` yet.
fn submission_action(actions: &[RowAction], selected: usize, text: &str) -> Option<RowAction> {
    if selected == 0
        && actions
            .first()
            .is_none_or(|action| matches!(action, RowAction::CopyText(_)))
    {
        if let Some(value) = steward_core_engine::try_evaluate(text.trim()) {
            return Some(RowAction::CopyText(steward_core_engine::format_value(
                value,
            )));
        }
    }
    actions.get(selected).cloned()
}

fn add_input_focus(input: &nsh_core::element::ElementRef) {
    set_timeout(Duration::from_millis(10), {
        let input = *input;
        move || input.focus()
    });
}
