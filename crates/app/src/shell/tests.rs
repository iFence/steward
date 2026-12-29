use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicU64, AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use nsh_core::element::EngineContext;
use nsh_core::geometry::{Points, Size};
use nsh_engine::EngineConfig;
use nsh_engine::Root;
use nsh_testing::Headless;
use steward_ui_components::LauncherRow;

use super::{
    action_menu_command, action_menu_height, action_menu_items, filtered_action_indices,
    insert_update_available_row, launcher_height, launcher_height_with_actions,
    next_action_selection, next_selection, primary_action_label, row_path, submission_action,
    ActionMenuItemKind, StewardLauncher,
};
use crate::{
    config::{LAUNCHER_MARGIN, LAUNCHER_STATUS_BAR_HEIGHT, LAUNCHER_WIDTH},
    i18n::UiStrings,
    launcher_model::{FeatureId, LauncherItem, LauncherSection},
    services::{AppServices, RowAction, SearchReply, SearchRequest, UiSettings, WindowCommand},
};

fn items_from_rows(rows: Vec<LauncherRow>, actions: Vec<RowAction>) -> Vec<LauncherItem> {
    assert_eq!(rows.len(), actions.len());
    rows.into_iter()
        .zip(actions)
        .map(|(row, action)| {
            LauncherItem::from_row(
                FeatureId::Application,
                LauncherSection::Applications,
                row,
                action,
            )
        })
        .collect()
}

fn ui_strings(placeholder: &str) -> UiStrings {
    UiStrings {
        search_placeholder: placeholder.into(),
        application: "Application".into(),
        file_search_unavailable: "Windows Search is unavailable".into(),
        file_search_repair: "Open Windows Search settings".into(),
        settings: "Windows Settings".into(),
        plugin: "Plugin".into(),
        plugin_marketplace: "Plugin Marketplace".into(),
        calculator: "Calculator".into(),
        open_url: "Open URL".into(),
        launcher_navigate: "Navigate".into(),
        launcher_open: "Open".into(),
        launcher_close: "Close".into(),
        launcher_confirm: "Confirm".into(),
        launcher_actions: "Actions".into(),
        launcher_copy: "Copy".into(),
        launcher_open_application: "Open Application".into(),
        launcher_open_file: "Open File".into(),
        launcher_open_settings: "Open Settings".into(),
        launcher_open_plugin: "Open Plugin".into(),
        launcher_install_plugin: "View Plugin".into(),
        launcher_open_location: "Open file location".into(),
        launcher_copy_path: "Copy path".into(),
        launcher_properties: "Properties".into(),
        launcher_action_application_window: "Application Window".into(),
        launcher_action_recent_files: "Open Files... / Recent".into(),
        launcher_action_run_as_administrator: "Run as Administrator".into(),
        launcher_action_run_as_different_user: "Run as Different User".into(),
        launcher_action_show_in_file_explorer: "Show in File Explorer".into(),
        launcher_action_search: "Search for actions...".into(),
        launcher_action_no_results: "No matching actions".into(),
        launcher_update_available: "Update available".into(),
    }
}

#[test]
fn update_row_is_only_inserted_when_a_version_is_available() {
    let strings = ui_strings("Search");
    let mut items = items_from_rows(
        vec![LauncherRow {
            id: "app:notepad".into(),
            title: "Notepad".into(),
            subtitle: "Application".into(),
            icon: None,
            subtitle_placement: Default::default(),
        }],
        vec![RowAction::LaunchApp(PathBuf::from(
            r"C:\Windows\notepad.exe",
        ))],
    );

    insert_update_available_row(&mut items, None, &strings);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "app:notepad");

    insert_update_available_row(&mut items, Some("0.5.0"), &strings);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].id, "steward-update-available");
    assert_eq!(items[0].title, "Update available");
    assert_eq!(items[0].subtitle.as_deref(), Some("Steward v0.5.0"));
    assert_eq!(items[0].feature, FeatureId::Update);
    assert_eq!(items[0].action, RowAction::OpenUpdateSettings);
    assert!(items[0]
        .icon
        .source()
        .is_some_and(|icon| icon.starts_with("<svg")));
    assert_eq!(items[1].id, "app:notepad");
    assert_eq!(
        submission_action(&[items[0].action.clone(), items[1].action.clone()], 0, ""),
        Some(RowAction::OpenUpdateSettings)
    );
}

#[test]
fn update_row_opens_settings_and_offers_dismissal() {
    let strings = ui_strings("Search");
    let action = RowAction::OpenUpdateSettings;
    let items = action_menu_items(&strings, Some(&action));

    assert_eq!(items.len(), 2);
    assert_eq!(items[0].kind, ActionMenuItemKind::Primary);
    assert_eq!(items[0].label, "Open Settings");
    assert_eq!(items[1].kind, ActionMenuItemKind::DismissUpdate);
    assert_eq!(items[1].label, "Close");
    assert!(matches!(
        action_menu_command(ActionMenuItemKind::Primary, Some(&action)),
        Some(WindowCommand::Activate(RowAction::OpenUpdateSettings))
    ));
    assert!(matches!(
        action_menu_command(ActionMenuItemKind::DismissUpdate, Some(&action)),
        Some(WindowCommand::Activate(RowAction::DismissUpdate))
    ));
}

#[test]
fn selection_stops_at_the_result_bounds() {
    assert_eq!(next_selection(0, 3, 1), Some(1));
    assert_eq!(next_selection(2, 3, 1), None);
    assert_eq!(next_selection(2, 3, -1), Some(1));
    assert_eq!(next_selection(0, 3, -1), None);
    assert_eq!(next_selection(9, 3, 1), None);
    assert_eq!(next_selection(9, 3, -1), Some(1));
    assert_eq!(next_selection(0, 0, 1), None);
}

#[test]
fn launcher_height_includes_the_status_bar() {
    assert_eq!(launcher_height(0), 102.0);
    assert_eq!(launcher_height(1), 145.0);
    assert_eq!(launcher_height(8), 439.0);
    assert_eq!(launcher_height_with_actions(0), 380.0);
    assert_eq!(launcher_height_with_actions(8), 439.0);
    assert_eq!(action_menu_height(0), 127.0);
    assert_eq!(action_menu_height(1), 119.0);
    assert_eq!(action_menu_height(5), 247.0);
}

#[test]
fn status_bar_stays_pinned_to_bottom_with_one_result() {
    let placeholder = "Search apps, files, settings, or type a command...";
    let (request_tx, request_rx) = crossbeam_channel::unbounded::<SearchRequest>();
    std::thread::spawn(move || {
        while let Ok(request) = request_rx.recv() {
            let _ = request.reply.send(SearchReply {
                generation: request.generation,
                items: items_from_rows(
                    vec![LauncherRow {
                        id: "app:notepad".into(),
                        title: "Notepad".into(),
                        subtitle: "Application".into(),
                        icon: None,
                        subtitle_placement: Default::default(),
                    }],
                    vec![RowAction::LaunchApp(PathBuf::from(
                        r"C:\Windows\notepad.exe",
                    ))],
                ),
            });
        }
    });
    let (command_tx, command_rx) = crossbeam_channel::unbounded();
    let services = Arc::new(AppServices::new(
        request_tx,
        command_tx,
        UiSettings::new(
            "en".into(),
            ui_strings(placeholder),
            "#863bff".into(),
            false,
            "alt+Space".into(),
            "control+Comma".into(),
            false,
        ),
        Arc::new(AtomicU64::new(0)),
    ));
    let config = EngineConfig {
        context: EngineContext::default().with(std::sync::Arc::new(services.launcher())),
        ..EngineConfig::new(Root::of::<StewardLauncher>())
    };
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:Notepad").unwrap();

    let height = command_rx
        .try_iter()
        .filter_map(|command| match command {
            WindowCommand::Resize { height } => Some(height),
            _ => None,
        })
        .last()
        .expect("the result count resizes the launcher");
    assert_eq!(height, launcher_height(1));
    app.set_viewport(Size::new(Points(LAUNCHER_WIDTH), Points(height)))
        .unwrap();

    let status = app
        .screen()
        .layout("id:launcher-status")
        .unwrap()
        .expect("the status bar is laid out");
    let status_bottom = status.bounds.origin.y.0 + status.bounds.size.height.0;
    let expected_bottom = height - LAUNCHER_MARGIN;
    assert!(
            (status_bottom - expected_bottom).abs() < 0.01,
            "status bottom {status_bottom} should be pinned to {expected_bottom} in a {height}px launcher"
        );
    assert!(
        status.bounds.size.height.0 >= LAUNCHER_STATUS_BAR_HEIGHT,
        "status height {} should not be compressed",
        status.bounds.size.height.0
    );
}

#[test]
fn file_result_actions_expose_the_path_for_context_commands() {
    let path = PathBuf::from(r"C:\Windows\notepad.exe");
    assert_eq!(row_path(&RowAction::LaunchApp(path.clone())), Some(&path));
    assert_eq!(row_path(&RowAction::OpenFile(path.clone())), Some(&path));
    assert_eq!(row_path(&RowAction::CopyText("text".into())), None);
}

#[test]
fn application_results_show_the_open_application_status_action() {
    let strings = ui_strings("Search");
    let action = RowAction::LaunchApp(PathBuf::from(r"C:\Windows\notepad.exe"));
    assert_eq!(
        primary_action_label(Some(&action), &strings),
        "Open Application"
    );
}

#[test]
fn action_menu_search_filters_labels_without_case_sensitivity() {
    let strings = ui_strings("Search");
    let action = RowAction::LaunchApp(PathBuf::from(r"C:\Windows\notepad.exe"));
    let items = action_menu_items(&strings, Some(&action));

    let matches = filtered_action_indices(&items, "ADMINISTRATOR");
    assert_eq!(matches.len(), 1);
    assert_eq!(
        items[matches[0]].kind,
        ActionMenuItemKind::RunAsAdministrator
    );

    let matches = filtered_action_indices(&items, "file explorer");
    assert_eq!(matches.len(), 1);
    assert_eq!(
        items[matches[0]].kind,
        ActionMenuItemKind::ShowInFileExplorer
    );
    let matches = filtered_action_indices(&items, "copy path");
    assert_eq!(matches.len(), 1);
    assert_eq!(items[matches[0]].kind, ActionMenuItemKind::CopyPath);
    let matches = filtered_action_indices(&items, "properties");
    assert_eq!(matches.len(), 1);
    assert_eq!(items[matches[0]].kind, ActionMenuItemKind::ShowProperties);
    assert!(filtered_action_indices(&items, "missing action").is_empty());
}

#[test]
fn action_menu_keyboard_navigation_cycles_through_available_actions() {
    let strings = ui_strings("Search");
    let action = RowAction::LaunchApp(PathBuf::from(r"C:\Windows\notepad.exe"));
    let items = action_menu_items(&strings, Some(&action));
    let all = filtered_action_indices(&items, "");

    assert_eq!(
        next_action_selection(&items, &all, Some(ActionMenuItemKind::Primary), 1),
        Some(ActionMenuItemKind::RunAsAdministrator)
    );
    assert_eq!(
        next_action_selection(
            &items,
            &all,
            Some(ActionMenuItemKind::RunAsAdministrator),
            1
        ),
        Some(ActionMenuItemKind::ShowInFileExplorer)
    );
    assert_eq!(
        next_action_selection(
            &items,
            &all,
            Some(ActionMenuItemKind::ShowInFileExplorer),
            1
        ),
        Some(ActionMenuItemKind::CopyPath)
    );
    assert_eq!(
        next_action_selection(&items, &all, Some(ActionMenuItemKind::CopyPath), 1),
        Some(ActionMenuItemKind::ShowProperties)
    );
    assert_eq!(
        next_action_selection(&items, &all, Some(ActionMenuItemKind::ShowProperties), 1),
        Some(ActionMenuItemKind::Primary)
    );

    let administrator = filtered_action_indices(&items, "administrator");
    assert_eq!(
        next_action_selection(&items, &administrator, None, 1),
        Some(ActionMenuItemKind::RunAsAdministrator)
    );
    assert!(filtered_action_indices(&items, "application window").is_empty());
    assert!(filtered_action_indices(&items, "recent files").is_empty());
    assert!(filtered_action_indices(&items, "different user").is_empty());
}

#[test]
fn administrator_action_is_available_for_paths_but_not_other_results() {
    let strings = ui_strings("Search");
    let path = PathBuf::from(r"C:\Windows\notepad.exe");
    let app = RowAction::LaunchApp(path.clone());
    let file = RowAction::OpenFile(path.clone());
    let url = RowAction::OpenUrl("https://example.com".into());

    let enabled = |action: &RowAction| {
        action_menu_items(&strings, Some(action))
            .into_iter()
            .find(|item| item.kind == ActionMenuItemKind::RunAsAdministrator)
            .is_some_and(|item| item.enabled)
    };
    assert!(enabled(&app));
    assert!(enabled(&file));
    assert!(!enabled(&url));
    assert!(matches!(
        action_menu_command(ActionMenuItemKind::RunAsAdministrator, Some(&app)),
        Some(WindowCommand::Activate(RowAction::RunAsAdministrator(target)))
            if target == path
    ));
    assert!(matches!(
        action_menu_command(ActionMenuItemKind::ShowInFileExplorer, Some(&app)),
        Some(WindowCommand::Activate(RowAction::RevealInExplorer(target)))
            if target == path
    ));
    assert!(matches!(
        action_menu_command(ActionMenuItemKind::CopyPath, Some(&app)),
        Some(WindowCommand::Activate(RowAction::CopyText(target)))
            if target == path.display().to_string()
    ));
    assert!(matches!(
        action_menu_command(ActionMenuItemKind::ShowProperties, Some(&app)),
        Some(WindowCommand::Activate(RowAction::ShowProperties(target)))
            if target == path
    ));
}

#[test]
fn action_menu_search_is_editable_and_keyboard_selection_executes() {
    let placeholder = "Search apps, files, settings, or type a command...";
    let app_path = PathBuf::from(r"C:\Windows\notepad.exe");
    let reply_path = app_path.clone();
    let (request_tx, request_rx) = crossbeam_channel::unbounded::<SearchRequest>();
    std::thread::spawn(move || {
        while let Ok(request) = request_rx.recv() {
            let _ = request.reply.send(SearchReply {
                generation: request.generation,
                items: items_from_rows(
                    vec![LauncherRow {
                        id: "app:notepad".into(),
                        title: "Notepad".into(),
                        subtitle: "Application".into(),
                        icon: None,
                        subtitle_placement: Default::default(),
                    }],
                    vec![RowAction::LaunchApp(reply_path.clone())],
                ),
            });
        }
    });
    let (command_tx, command_rx) = crossbeam_channel::unbounded();
    let services = Arc::new(AppServices::new(
        request_tx,
        command_tx,
        UiSettings::new(
            "en".into(),
            ui_strings(placeholder),
            "#863bff".into(),
            false,
            "alt+Space".into(),
            "control+Comma".into(),
            false,
        ),
        Arc::new(AtomicU64::new(0)),
    ));
    let config = EngineConfig {
        context: EngineContext::default().with(std::sync::Arc::new(services.launcher())),
        ..EngineConfig::new(Root::of::<StewardLauncher>())
    };
    let mut app = Headless::start(config).unwrap();

    app.wait_for("text:Notepad").unwrap();
    app.press_key("ctrl+shift+enter").unwrap();
    let shortcut_commands = command_rx.try_iter().collect::<Vec<_>>();
    assert!(
        shortcut_commands.iter().any(|command| matches!(
            command,
            WindowCommand::Activate(RowAction::RunAsAdministrator(path)) if path == &app_path
        )),
        "{shortcut_commands:?}"
    );

    app.press("text:Actions").unwrap();
    app.wait_for("text:Search for actions...").unwrap();
    app.wait_for("text:Show in File Explorer").unwrap();
    app.wait_for("text:Copy path").unwrap();
    app.wait_for("text:Properties").unwrap();
    app.wait_for_gone("text:Application Window", Duration::from_millis(500))
        .unwrap();
    app.wait_for_gone("text:Open Files... / Recent", Duration::from_millis(500))
        .unwrap();
    app.wait_for_gone("text:Run as Different User", Duration::from_millis(500))
        .unwrap();

    app.type_text("id:action-search", "administrator").unwrap();
    app.wait_for("text:administrator").unwrap();
    app.wait_for("text:Run as Administrator").unwrap();
    app.wait_for_gone("text:Copy path", Duration::from_millis(500))
        .unwrap();
    app.press_key("enter").unwrap();

    let commands = command_rx.try_iter().collect::<Vec<_>>();
    assert!(
        commands.iter().any(|command| matches!(
            command,
            WindowCommand::Activate(RowAction::RunAsAdministrator(path)) if path == &app_path
        )),
        "{commands:?}"
    );

    app.wait_for_gone("id:action-search", Duration::from_millis(500))
        .unwrap();
    app.press("text:Actions").unwrap();
    app.wait_for("id:action-search").unwrap();
    app.type_text("id:action-search", "copy path").unwrap();
    app.press_key("enter").unwrap();
    assert!(command_rx.try_iter().any(|command| matches!(
        command,
        WindowCommand::Activate(RowAction::CopyText(path))
            if path == app_path.display().to_string()
    )));

    app.wait_for_gone("id:action-search", Duration::from_millis(500))
        .unwrap();
    app.press("text:Actions").unwrap();
    app.wait_for("id:action-search").unwrap();
    app.type_text("id:action-search", "properties").unwrap();
    app.press_key("enter").unwrap();
    assert!(command_rx.try_iter().any(|command| matches!(
        command,
        WindowCommand::Activate(RowAction::ShowProperties(path)) if path == app_path
    )));

    app.wait_for_gone("id:action-search", Duration::from_millis(500))
        .unwrap();
    app.press("text:Actions").unwrap();
    app.wait_for("id:action-search").unwrap();
    app.type_text("id:action-search", "zzzz").unwrap();
    app.wait_for("text:No matching actions").unwrap();
}

#[test]
fn action_menu_header_and_actions_follow_the_selected_result() {
    let placeholder = "Search apps, files, settings, or type a command...";
    let notepad_path = PathBuf::from(r"C:\Windows\notepad.exe");
    let zed_path = PathBuf::from(r"C:\Program Files\Zed\zed.exe");
    let reply_notepad = notepad_path.clone();
    let reply_zed = zed_path.clone();
    let (request_tx, request_rx) = crossbeam_channel::unbounded::<SearchRequest>();
    std::thread::spawn(move || {
        while let Ok(request) = request_rx.recv() {
            let _ = request.reply.send(SearchReply {
                generation: request.generation,
                items: items_from_rows(
                    vec![
                        LauncherRow {
                            id: "app:notepad".into(),
                            title: "Notepad".into(),
                            subtitle: "Application".into(),
                            icon: None,
                            subtitle_placement: Default::default(),
                        },
                        LauncherRow {
                            id: "app:zed".into(),
                            title: "Zed".into(),
                            subtitle: "Application".into(),
                            icon: None,
                            subtitle_placement: Default::default(),
                        },
                    ],
                    vec![
                        RowAction::LaunchApp(reply_notepad.clone()),
                        RowAction::LaunchApp(reply_zed.clone()),
                    ],
                ),
            });
        }
    });
    let (command_tx, command_rx) = crossbeam_channel::unbounded();
    let services = Arc::new(AppServices::new(
        request_tx,
        command_tx,
        UiSettings::new(
            "en".into(),
            ui_strings(placeholder),
            "#863bff".into(),
            false,
            "alt+Space".into(),
            "control+Comma".into(),
            false,
        ),
        Arc::new(AtomicU64::new(0)),
    ));
    let config = EngineConfig {
        context: EngineContext::default().with(std::sync::Arc::new(services.launcher())),
        ..EngineConfig::new(Root::of::<StewardLauncher>())
    };
    let mut app = Headless::start(config).unwrap();

    app.wait_for("text:Zed").unwrap();
    app.press_key("down").unwrap();
    app.press("text:Actions").unwrap();
    app.wait_for("id:action-search").unwrap();

    assert!(
        app.screen()
            .texts()
            .iter()
            .filter(|text| **text == "Zed")
            .count()
            >= 2,
        "the popup header should repeat the selected result name: {:?}",
        app.screen().texts()
    );

    app.press_key("enter").unwrap();
    assert!(command_rx.try_iter().any(|command| matches!(
        command,
        WindowCommand::Activate(RowAction::LaunchApp(path)) if path == zed_path
    )));
}

#[test]
fn background_refresh_preserves_selection_and_action_menu() {
    let placeholder = "Search apps, files, settings, or type a command...";
    let notepad_path = PathBuf::from(r"C:\Windows\notepad.exe");
    let zed_path = PathBuf::from(r"C:\Program Files\Zed\zed.exe");
    let aardvark_path = PathBuf::from(r"C:\Program Files\Aardvark\aardvark.exe");
    let reply_notepad = notepad_path.clone();
    let reply_zed = zed_path.clone();
    let reply_aardvark = aardvark_path.clone();
    let (request_tx, request_rx) = crossbeam_channel::unbounded::<SearchRequest>();
    let request_count = Arc::new(AtomicUsize::new(0));
    let reply_count = request_count.clone();
    std::thread::spawn(move || {
        while let Ok(request) = request_rx.recv() {
            let response_number = reply_count.fetch_add(1, Ordering::Relaxed) + 1;
            let (rows, actions) = if response_number == 1 {
                (
                    vec![
                        LauncherRow {
                            id: "app:notepad".into(),
                            title: "Notepad".into(),
                            subtitle: "Application".into(),
                            icon: None,
                            subtitle_placement: Default::default(),
                        },
                        LauncherRow {
                            id: "app:zed".into(),
                            title: "Zed".into(),
                            subtitle: "Application".into(),
                            icon: None,
                            subtitle_placement: Default::default(),
                        },
                    ],
                    vec![
                        RowAction::LaunchApp(reply_notepad.clone()),
                        RowAction::LaunchApp(reply_zed.clone()),
                    ],
                )
            } else {
                (
                    vec![
                        LauncherRow {
                            id: "app:aardvark".into(),
                            title: "Aardvark".into(),
                            subtitle: "Application".into(),
                            icon: None,
                            subtitle_placement: Default::default(),
                        },
                        LauncherRow {
                            id: "app:notepad".into(),
                            title: "Notepad".into(),
                            subtitle: "Application".into(),
                            icon: None,
                            subtitle_placement: Default::default(),
                        },
                        LauncherRow {
                            id: "app:zed".into(),
                            title: "Zed".into(),
                            subtitle: "Application".into(),
                            icon: None,
                            subtitle_placement: Default::default(),
                        },
                    ],
                    vec![
                        RowAction::LaunchApp(reply_aardvark.clone()),
                        RowAction::LaunchApp(reply_notepad.clone()),
                        RowAction::LaunchApp(reply_zed.clone()),
                    ],
                )
            };
            let _ = request.reply.send(SearchReply {
                generation: request.generation,
                items: items_from_rows(rows, actions),
            });
        }
    });
    let (command_tx, command_rx) = crossbeam_channel::unbounded();
    let search_revision = Arc::new(AtomicU64::new(0));
    let services = Arc::new(AppServices::new(
        request_tx,
        command_tx,
        UiSettings::new(
            "en".into(),
            ui_strings(placeholder),
            "#863bff".into(),
            false,
            "alt+Space".into(),
            "control+Comma".into(),
            false,
        ),
        search_revision.clone(),
    ));
    let config = EngineConfig {
        context: EngineContext::default().with(std::sync::Arc::new(services.launcher())),
        ..EngineConfig::new(Root::of::<StewardLauncher>())
    };
    let mut app = Headless::start(config).unwrap();

    app.wait_for("text:Zed").unwrap();
    app.press_key("down").unwrap();
    app.press_key("ctrl+k").unwrap();
    app.wait_for("id:action-search").unwrap();
    let initial_requests = request_count.load(Ordering::Relaxed);

    search_revision.fetch_add(1, Ordering::Relaxed);
    for _ in 0..40 {
        if request_count.load(Ordering::Relaxed) > initial_requests {
            break;
        }
        app.wait(Duration::from_millis(25)).unwrap();
    }
    assert!(
        request_count.load(Ordering::Relaxed) > initial_requests,
        "the revision change should trigger a background search"
    );
    app.wait(Duration::from_millis(50)).unwrap();

    app.wait_for("id:action-search").unwrap();
    assert!(
        app.screen()
            .texts()
            .iter()
            .filter(|text| **text == "Zed")
            .count()
            >= 2,
        "the selected row should remain Zed after the refreshed list inserts Aardvark"
    );

    app.press_key("enter").unwrap();
    assert!(command_rx.try_iter().any(|command| matches!(
        command,
        WindowCommand::Activate(RowAction::LaunchApp(path)) if path == zed_path
    )));
}

#[test]
fn enter_copies_the_current_calculation_result() {
    assert_eq!(
        submission_action(&[], 0, "8*8"),
        Some(RowAction::CopyText("64".into()))
    );
}

#[test]
fn enter_still_activates_a_selected_non_calculator_row() {
    let calculator = RowAction::CopyText("64".into());
    let action = RowAction::OpenUrl("https://example.com".into());
    assert_eq!(
        submission_action(&[calculator, action.clone()], 1, "8*8"),
        Some(action)
    );
}

#[test]
fn enter_dismisses_a_notice_instead_of_copying_a_calculation() {
    let actions = [RowAction::DismissNotice, RowAction::CopyText("64".into())];
    assert_eq!(
        submission_action(&actions, 0, "8*8"),
        Some(RowAction::DismissNotice)
    );
}

#[test]
fn settings_button_and_ctrl_comma_request_the_settings_window() {
    let placeholder = "Search apps, files, settings, or type a command...";
    let (request_tx, _request_rx) = crossbeam_channel::unbounded::<SearchRequest>();
    let (command_tx, command_rx) = crossbeam_channel::unbounded();
    let services = Arc::new(AppServices::new(
        request_tx,
        command_tx,
        UiSettings::new(
            "en".into(),
            ui_strings(placeholder),
            "#863bff".into(),
            false,
            "alt+Space".into(),
            "control+Comma".into(),
            false,
        ),
        Arc::new(AtomicU64::new(0)),
    ));
    let config = EngineConfig {
        context: EngineContext::default().with(std::sync::Arc::new(services.launcher())),
        ..EngineConfig::new(Root::of::<StewardLauncher>())
    };
    let mut app = Headless::start(config).unwrap();

    app.wait_for("id:launcher-settings").unwrap();
    app.press("id:launcher-settings").unwrap();
    assert!(command_rx
        .try_iter()
        .any(|command| matches!(command, WindowCommand::OpenSettings)));

    app.press_key("ctrl+,").unwrap();
    assert!(command_rx
        .try_iter()
        .any(|command| matches!(command, WindowCommand::OpenSettings)));

    services.set_settings_hotkey("alt+KeyP");
    app.press_key("ctrl+,").unwrap();
    assert!(!command_rx
        .try_iter()
        .any(|command| matches!(command, WindowCommand::OpenSettings)));
}

#[test]
fn summoning_again_clears_the_launcher_query() {
    let placeholder = "Search apps, files, settings, or type a command...";
    let (request_tx, _request_rx) = crossbeam_channel::unbounded();
    let (command_tx, _command_rx) = crossbeam_channel::unbounded();
    let services = Arc::new(AppServices::new(
        request_tx,
        command_tx,
        UiSettings::new(
            "en".into(),
            ui_strings(placeholder),
            "#863bff".into(),
            false,
            "alt+Space".into(),
            "control+Comma".into(),
            false,
        ),
        Arc::new(AtomicU64::new(0)),
    ));
    let config = EngineConfig {
        context: EngineContext::default().with(std::sync::Arc::new(services.launcher())),
        ..EngineConfig::new(Root::of::<StewardLauncher>())
    };
    let mut app = Headless::start(config).unwrap();
    app.wait_for(&format!("text:{placeholder}")).unwrap();
    app.wait_for("text:Actions").unwrap();
    app.type_text(&format!("text:{placeholder}"), "8*8")
        .unwrap();
    app.wait_for("text:8*8").unwrap();

    services.request_launcher_reset();

    app.wait_for(&format!("text:{placeholder}")).unwrap();
    app.type_text(&format!("text:{placeholder}"), "2+2")
        .unwrap();
    app.wait_for("text:2+2").unwrap();

    services.request_launcher_focus();
    app.wait(Duration::from_millis(120)).unwrap();
    app.type_text("text:2+2", "3+3").unwrap();

    app.wait_for("text:2+23+3").unwrap();
}
