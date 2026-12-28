//! Domain handlers dispatched by the application event loop.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, AsyncApp};
use steward_plugin_contract::{LaunchRequest, PluginNotice};
use tracing::{error, warn};

use crate::config::{
    CHECK_UPDATES_SETTING, DISMISSED_UPDATE_SETTING, LANGUAGE_SETTING, SETTINGS_HOTKEY_SETTING,
    SUMMON_HOTKEY_SETTING, THEME_COLOR_SETTING,
};
use crate::plugin_management::PluginSettingsFocus;
use crate::services::{PluginLaunchOutcome, RowAction, WindowCommand};
use crate::state::{AppState, PluginRuntimeEvent};

pub(crate) fn drain_requests(state: &Rc<RefCell<AppState>>) {
    let requests = state.borrow().requests.clone();
    while let Ok(request) = requests.try_recv() {
        state.borrow().search.borrow_mut().handle(request);
    }
}

pub(crate) fn drain_deep_links(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    let data_dir = state.borrow().data_dir.clone();
    for request in crate::deep_link::take_pending(&data_dir) {
        // Nothing installs until the user confirms on the detail page. Refresh
        // the catalog so a link for a not-yet-cached plugin can resolve.
        let port = state.borrow().services.plugin_management();
        port.focus_plugin_settings(PluginSettingsFocus::Marketplace(request));
        port.sync_marketplace();
        open_settings(cx, state);
        if let Some(handle) = state.borrow().window {
            let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
        }
    }
}

pub(crate) fn drain_commands(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    let commands = state.borrow().commands.clone();
    while let Ok(command) = commands.try_recv() {
        match command {
            WindowCommand::Hide => {
                if let Some(handle) = state.borrow().window {
                    let _ =
                        handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
                }
            }
            WindowCommand::FocusLauncher => {
                if let Some(handle) = state.borrow().window {
                    let _ = handle.update(cx, |_, window, _| {
                        if crate::platform::is_visible(window) {
                            crate::platform::focus(window);
                        }
                    });
                }
            }
            WindowCommand::Resize { height } => {
                state.borrow_mut().launcher_height = height;
                if let Some(handle) = state.borrow().window {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::window::resize_launcher(window, height)
                    });
                }
            }
            WindowCommand::Activate(action) => activate(cx, state, action),
            WindowCommand::SetLanguage(locale) => set_language(cx, state, &locale),
            WindowCommand::SetAccent(accent) => set_accent(state, &accent),
            WindowCommand::SetAutostart(enabled) => {
                let effective = crate::autostart::set_autostart(enabled);
                state.borrow().services.set_autostart(effective);
            }
            WindowCommand::SetSummonHotkey(requested) => {
                match crate::hotkeys::replace_summon_hotkey(state, &requested) {
                    Ok(hotkey) => {
                        let value = hotkey.to_string();
                        let storage = state.borrow().storage.clone();
                        if let Err(error) =
                            storage.borrow().set_setting(SUMMON_HOTKEY_SETTING, &value)
                        {
                            error!(error = %format!("{error:#}"), "persist summon hotkey");
                        }
                        state.borrow().services.set_summon_hotkey(value);
                    }
                    Err(error) => error!(error = %format!("{error:#}"), "change summon hotkey"),
                }
            }
            WindowCommand::SetSettingsHotkey(requested) => {
                match crate::hotkeys::replace_settings_hotkey(state, &requested) {
                    Ok(hotkey) => {
                        let value = hotkey.to_string();
                        let storage = state.borrow().storage.clone();
                        if let Err(error) = storage
                            .borrow()
                            .set_setting(SETTINGS_HOTKEY_SETTING, &value)
                        {
                            error!(error = %format!("{error:#}"), "persist settings hotkey");
                        }
                        state.borrow().services.set_settings_hotkey(value);
                        state.borrow().services.request_launcher_focus();
                    }
                    Err(error) => error!(error = %format!("{error:#}"), "change settings hotkey"),
                }
            }
            WindowCommand::SetCheckUpdatesOnStartup(enabled) => {
                let storage = state.borrow().storage.clone();
                if let Err(error) = storage.borrow().set_setting(
                    CHECK_UPDATES_SETTING,
                    if enabled { "true" } else { "false" },
                ) {
                    error!(error = %format!("{error:#}"), "persist update preference");
                    continue;
                }
                state
                    .borrow()
                    .services
                    .set_check_updates_on_startup(enabled);
            }
            WindowCommand::OpenSettings => open_settings(cx, state),
            WindowCommand::Quit => {
                cx.update(|cx| cx.quit());
            }
        }
    }
}

pub(crate) fn drain_update_state(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    let revision = state.borrow().services.update_port().revision();
    if state.borrow().last_update_revision == revision {
        return;
    }
    state.borrow_mut().last_update_revision = revision;
    cx.update(|cx| cx.refresh_windows());
}

pub(crate) fn drain_plugin_management_state(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    let revision = state.borrow().services.plugin_management().revision();
    if state.borrow().last_plugin_management_revision == revision {
        return;
    }
    let snapshot = state.borrow().services.plugin_management().snapshot();
    state.borrow_mut().last_plugin_management_revision = revision;
    {
        let state = state.borrow();
        let mut search = state.search.borrow_mut();
        search.set_plugin_catalog(&snapshot.catalog);
        search.refresh_plugins();
    }
    cx.update(|cx| cx.refresh_windows());
}

pub(crate) fn drain_developer_diagnostics_state(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    let revision = state.borrow().services.developer_diagnostics_revision();
    if state.borrow().last_developer_diagnostics_revision == revision {
        return;
    }
    state.borrow_mut().last_developer_diagnostics_revision = revision;
    cx.update(|cx| cx.refresh_windows());
}

pub(crate) fn drain_development_reloads(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    if !state.borrow().services.developer_diagnostics().is_enabled() {
        return;
    }
    let data_dir = state.borrow().data_dir.clone();
    let requests = match steward_plugin_store::take_development_reload_requests(&data_dir) {
        Ok(requests) => requests,
        Err(error) => {
            warn!(error = %format!("{error:#}"), "read development reload queue");
            return;
        }
    };
    for reload in requests {
        let existing = state
            .borrow()
            .plugin_windows
            .get(&reload.plugin_id)
            .map(|process| process.request().clone());
        if existing.is_none() && !reload.open {
            continue;
        }
        if let Err(error) = state
            .borrow_mut()
            .search
            .borrow_mut()
            .refresh_plugins_blocking()
        {
            report_launch_failure(
                state,
                &LaunchRequest {
                    plugin_id: reload.plugin_id.clone(),
                    command: reload.command.clone(),
                    title: reload.title.clone(),
                    input: String::new(),
                    locale: state.borrow().services.locale(),
                    accent: state.borrow().services.accent(),
                    dark: true,
                    presentation: steward_plugin_contract::PresentationMode::Windowed,
                },
                steward_plugin_contract::PluginErrorCode::LoadFailed,
                &format!("refresh plugin route cache before static reload: {error:#}"),
            );
            continue;
        }
        let (locale, accent) = {
            let state = state.borrow();
            (state.services.locale(), state.services.accent())
        };
        let request = existing.map_or_else(
            || LaunchRequest {
                plugin_id: reload.plugin_id.clone(),
                command: reload.command.clone(),
                title: reload.title.clone(),
                input: String::new(),
                locale: locale.clone(),
                accent: accent.clone(),
                dark: true,
                presentation: steward_plugin_contract::PresentationMode::Windowed,
            },
            |existing| LaunchRequest {
                plugin_id: reload.plugin_id.clone(),
                command: reload.command.clone(),
                title: reload.title.clone(),
                input: existing.input,
                locale: locale.clone(),
                accent: accent.clone(),
                dark: true,
                presentation: existing.presentation,
            },
        );
        cx.update(|cx| crate::plugin_window::close(cx, state, &reload.plugin_id));
        let result = state
            .borrow_mut()
            .search
            .borrow_mut()
            .start_launch(request.clone());
        if let Err(error) = result {
            record_failed_launch(state, &request.plugin_id, error.code());
            report_launch_failure(state, &request, error.code(), &error.to_string());
        } else {
            tracing::info!(
                plugin_id = %request.plugin_id,
                "static development reload started"
            );
        }
    }
}

pub(crate) fn drain_plugin_launches(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    loop {
        let outcome = state.borrow_mut().search.borrow_mut().poll_launch();
        let Some(outcome) = outcome else {
            break;
        };
        match outcome {
            PluginLaunchOutcome::Ready {
                requested_at,
                initial,
                latest,
                launch,
            } => {
                let result = cx.update(|cx| {
                    crate::plugin_window::open_launch(
                        cx,
                        state.clone(),
                        requested_at,
                        initial,
                        latest.clone(),
                        *launch,
                    )
                });
                if let Err(error) = result {
                    record_failed_launch(
                        state,
                        &latest.plugin_id,
                        steward_plugin_contract::PluginErrorCode::LoadFailed,
                    );
                    report_launch_failure(
                        state,
                        &latest,
                        steward_plugin_contract::PluginErrorCode::LoadFailed,
                        &format!("{error:#}"),
                    );
                    show_launcher(cx, state);
                } else if let Some(session_id) =
                    state.borrow().plugin_windows.session_id(&latest.plugin_id)
                {
                    state
                        .borrow()
                        .services
                        .developer_diagnostics()
                        .record_launch(&latest.plugin_id, session_id, requested_at);
                }
            }
            PluginLaunchOutcome::Failed {
                request,
                code,
                error,
            } => {
                record_failed_launch(state, &request.plugin_id, code);
                state
                    .borrow()
                    .services
                    .developer_diagnostics()
                    .record_failure(&request.plugin_id, None, code, &error);
                report_launch_failure(state, &request, code, &error);
                if request.presentation == steward_plugin_contract::PresentationMode::Windowed {
                    show_launcher(cx, state);
                }
            }
        }
    }
}

pub(crate) fn drain_plugin_events(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    let receiver = state.borrow().plugin_events_rx.clone();
    while let Ok(event) = receiver.try_recv() {
        match event {
            PluginRuntimeEvent::Healthy {
                plugin_id,
                session_id,
                receipt,
                requested_at,
                first_frame_at,
            } => {
                if !plugin_session_is_current(state, &plugin_id, session_id) {
                    continue;
                }
                state.borrow_mut().plugin_windows.record_healthy(&plugin_id);
                state
                    .borrow()
                    .services
                    .developer_diagnostics()
                    .record_first_frame(
                        &plugin_id,
                        session_id,
                        first_frame_at.saturating_duration_since(requested_at),
                    );
                // RefCell borrows in an `if let` scrutinee live through both
                // arms. Finish the nested borrow before reading services.
                let accepted = state.borrow().search.borrow_mut().accept_receipt(&receipt);
                if let Err(error) = accepted {
                    error!(
                        plugin_id = %plugin_id,
                        error = %format!("{error:#}"),
                        "accept plugin package receipt"
                    );
                } else {
                    let services = state.borrow().services.clone();
                    if services
                        .notice()
                        .is_some_and(|notice| notice.plugin_id.as_deref() == Some(&plugin_id))
                    {
                        services.clear_notice();
                    }
                    tracing::info!(plugin_id = %plugin_id, "plugin first frame healthy");
                    crate::metrics::duration(
                        "plugin_first_frame",
                        first_frame_at.saturating_duration_since(requested_at),
                        serde_json::json!({ "plugin_id": plugin_id }),
                    );
                }
            }
            PluginRuntimeEvent::Notice {
                plugin_id,
                session_id,
                notice,
            } => {
                if !plugin_session_is_current(state, &plugin_id, session_id) {
                    continue;
                }
                let requires_confirmation = matches!(
                    notice.kind,
                    steward_plugin_contract::PluginNoticeKind::Confirmation { .. }
                );
                state.borrow().services.publish_notice(notice);
                if requires_confirmation {
                    show_launcher(cx, state);
                } else {
                    cx.update(|cx| cx.refresh_windows());
                }
            }
            PluginRuntimeEvent::Presentation {
                plugin_id,
                session_id,
                event,
            } => {
                if !plugin_session_is_current(state, &plugin_id, session_id) {
                    continue;
                }
                match event {
                    steward_plugin_contract::PluginPresentationEvent::Back
                    | steward_plugin_contract::PluginPresentationEvent::Close => {
                        let embedded =
                            state
                                .borrow()
                                .plugin_windows
                                .get(&plugin_id)
                                .is_some_and(|process| {
                                    process.request().presentation
                                        == steward_plugin_contract::PresentationMode::Embedded
                                });
                        cx.update(|cx| crate::plugin_window::close(cx, state, &plugin_id));
                        if embedded {
                            show_launcher(cx, state);
                        }
                    }
                    steward_plugin_contract::PluginPresentationEvent::VisibilityChanged {
                        visible,
                    } => {
                        crate::metrics::value(
                            "plugin_presentation_visibility",
                            u64::from(visible),
                            serde_json::json!({
                                "plugin_id": plugin_id,
                                "session_id": session_id,
                            }),
                        );
                    }
                    steward_plugin_contract::PluginPresentationEvent::TitleChanged { title } => {
                        crate::metrics::value(
                            "plugin_presentation_title_length",
                            title.len() as u64,
                            serde_json::json!({
                                "plugin_id": plugin_id,
                                "session_id": session_id,
                            }),
                        );
                    }
                }
            }
            PluginRuntimeEvent::Stopped {
                plugin_id,
                session_id,
                request,
            } => {
                if state
                    .borrow()
                    .plugin_windows
                    .session_id(&plugin_id)
                    .is_some_and(|current| current != session_id)
                {
                    continue;
                }
                if request.presentation == steward_plugin_contract::PresentationMode::Embedded {
                    show_launcher(cx, state);
                }
                state
                    .borrow()
                    .services
                    .developer_diagnostics()
                    .record_stopped(&plugin_id, session_id);
            }
            PluginRuntimeEvent::Failed {
                plugin_id,
                session_id,
                request,
                code,
                error,
            } => {
                if !plugin_session_is_current(state, &plugin_id, session_id) {
                    continue;
                }
                record_plugin_process_failure(state, &plugin_id, session_id, code);
                state
                    .borrow()
                    .services
                    .developer_diagnostics()
                    .record_failure(&plugin_id, Some(session_id), code, &error);
                let embedded =
                    state
                        .borrow()
                        .plugin_windows
                        .get(&plugin_id)
                        .is_some_and(|process| {
                            process.request().presentation
                                == steward_plugin_contract::PresentationMode::Embedded
                        });
                cx.update(|cx| crate::plugin_window::close(cx, state, &plugin_id));
                report_launch_failure(state, &request, code, &error);
                if embedded {
                    show_launcher(cx, state);
                }
            }
            PluginRuntimeEvent::Exited {
                plugin_id,
                session_id,
                request,
                code,
                error,
            } => {
                // poll_processes removes an exited host before emitting this
                // event. Only reject it if a newer session has already replaced
                // the removed process for the same plugin.
                if state
                    .borrow()
                    .plugin_windows
                    .session_id(&plugin_id)
                    .is_some_and(|current| current != session_id)
                {
                    continue;
                }
                record_plugin_process_failure(state, &plugin_id, session_id, code);
                state
                    .borrow()
                    .services
                    .developer_diagnostics()
                    .record_failure(&plugin_id, Some(session_id), code, &error);
                report_launch_failure(state, &request, code, &error);
                if request.presentation == steward_plugin_contract::PresentationMode::Embedded {
                    show_launcher(cx, state);
                }
            }
        }
    }
}

fn record_plugin_process_failure(
    state: &Rc<RefCell<AppState>>,
    plugin_id: &str,
    session_id: steward_plugin_contract::PluginSessionId,
    code: steward_plugin_contract::PluginErrorCode,
) {
    let retry_delay = state
        .borrow_mut()
        .plugin_windows
        .record_failure(plugin_id, std::time::Instant::now());
    crate::metrics::value(
        "plugin_process_failure",
        1,
        serde_json::json!({
            "plugin_id": plugin_id,
            "session_id": session_id,
            "error_code": code.as_str(),
            "retry_delay_ms": retry_delay.as_millis() as u64,
        }),
    );
}

fn plugin_session_is_current(
    state: &Rc<RefCell<AppState>>,
    plugin_id: &str,
    session_id: steward_plugin_contract::PluginSessionId,
) -> bool {
    state
        .borrow()
        .plugin_windows
        .session_id(plugin_id)
        .is_some_and(|current| current == session_id)
}

pub(crate) fn toggle_launcher(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    let (launcher, height, services) = {
        let state = state.borrow();
        (state.window, state.launcher_height, state.services.clone())
    };
    if let Some(handle) = launcher {
        let target = handle
            .update(cx, |_, window, _| crate::platform::capture(window))
            .ok()
            .flatten();
        let Some(target) = target else {
            return;
        };

        // Windows sends WM_MOVE synchronously from SetWindowPos. Moving a
        // launcher that is hidden on another monitor therefore re-enters
        // GPUI's display-change callback. Keep the native move outside the
        // window update borrow so that callback can safely update the app.
        if crate::platform::is_target_visible(target) {
            crate::platform::hide_target(target);
        } else {
            reveal_launcher(cx, state, target, height, &services);
        }
        return;
    }
    show_launcher(cx, state);
}

pub(crate) fn show_launcher(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    let (launcher, height, services) = {
        let state = state.borrow();
        (state.window, state.launcher_height, state.services.clone())
    };
    if let Some(handle) = launcher {
        let target = handle
            .update(cx, |_, window, _| crate::platform::capture(window))
            .ok()
            .flatten();
        if let Some(target) = target {
            reveal_launcher(cx, state, target, height, &services);
        }
        return;
    }
    let (services, data_dir) = {
        let state = state.borrow();
        (state.services.clone(), state.data_dir.clone())
    };
    state.borrow_mut().reveal_launcher_when_opened = true;
    cx.update(|cx| {
        crate::window::open_launcher_window(cx, state.clone(), services, data_dir);
    });
}

fn reveal_launcher(
    cx: &mut AsyncApp,
    state: &Rc<RefCell<AppState>>,
    target: crate::platform::WindowTarget,
    height: f32,
    services: &crate::services::AppServices,
) {
    if crate::platform::is_target_visible(target) {
        if let Some(handle) = state.borrow().window {
            let _ = handle.update(cx, |_, window, _| {
                crate::platform::focus(window);
            });
        }
    } else {
        if services.check_updates_on_startup() {
            services.update_port().check_for_updates_on_summon();
        }
        services.request_launcher_reset();
        crate::window::show_launcher_target(target, height, services);
    }
    cx.update(|cx| cx.activate(true));
}

pub(crate) fn open_settings(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>) {
    let (services, data_dir) = {
        let state = state.borrow();
        (state.services.clone(), state.data_dir.clone())
    };
    cx.update(|cx| {
        crate::window::open_settings_window(cx, state.clone(), services, data_dir);
    });
}

fn set_language(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>, locale: &str) {
    {
        let state = state.borrow();
        if let Err(error) = state.storage.borrow().set_setting(LANGUAGE_SETTING, locale) {
            error!(error = %format!("{error:#}"), "persist language");
            return;
        }
        state.i18n.select_language(locale);
        let strings = state.i18n.ui_strings();
        state.services.set_locale(locale, strings.clone());
        state.search.borrow_mut().set_ui_strings(locale, strings);
        if let Some(tray) = state.tray.borrow().as_ref() {
            if let Err(error) = tray.set_language(&state.i18n) {
                error!(error = %format!("{error:#}"), "update tray language");
            }
        };
    }
    cx.update(|cx| cx.refresh_windows());
}

fn set_accent(state: &Rc<RefCell<AppState>>, accent: &str) {
    let Some(accent) = normalize_accent(accent) else {
        warn!(accent, "ignore invalid accent; expected #rrggbb");
        return;
    };
    let state_ref = state.borrow();
    if let Err(error) = state_ref
        .storage
        .borrow()
        .set_setting(THEME_COLOR_SETTING, &accent)
    {
        error!(error = %format!("{error:#}"), "persist accent");
        return;
    }
    state_ref.services.set_accent(&accent);
    drop(state_ref);
    crate::plugin_window::broadcast_theme(state, &accent);
}

fn activate(cx: &mut AsyncApp, state: &Rc<RefCell<AppState>>, action: RowAction) {
    match action {
        RowAction::LaunchApp(path) => {
            let _ = state.borrow().storage.borrow().upsert_usage(&path);
            if let Err(error) = crate::launch::launch(&path) {
                error!(path = %path.display(), error = %format!("{error:#}"), "launch application");
            }
            if let Some(handle) = state.borrow().window {
                let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
            }
        }
        RowAction::RunAsAdministrator(path) => {
            let _ = state.borrow().storage.borrow().upsert_usage(&path);
            if let Err(error) = crate::launch::run_as_administrator(&path) {
                error!(
                    path = %path.display(),
                    error = %format!("{error:#}"),
                    "launch application as administrator"
                );
            }
            if let Some(handle) = state.borrow().window {
                let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
            }
        }
        RowAction::OpenFile(path) => {
            let _ = state.borrow().storage.borrow().upsert_usage(&path);
            if let Err(error) = crate::launch::open_file(&path) {
                error!(path = %path.display(), error = %format!("{error:#}"), "open file");
            }
            if let Some(handle) = state.borrow().window {
                let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
            }
        }
        RowAction::RevealInExplorer(path) => {
            if let Err(error) = crate::launch::reveal_in_explorer(&path) {
                error!(path = %path.display(), error = %format!("{error:#}"), "reveal file in Explorer");
            }
            if let Some(handle) = state.borrow().window {
                let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
            }
        }
        RowAction::ShowProperties(path) => {
            if let Err(error) = crate::launch::show_properties(&path) {
                error!(path = %path.display(), error = %format!("{error:#}"), "show file properties");
            }
            if let Some(handle) = state.borrow().window {
                let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
            }
        }
        RowAction::CopyText(text) => {
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                let _ = clipboard.set_text(text);
            }
            if let Some(handle) = state.borrow().window {
                let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
            }
        }
        RowAction::OpenUrl(url) => {
            if let Err(error) = crate::launch::open_url(&url) {
                error!(url, error = %format!("{error:#}"), "open URL");
            }
        }
        RowAction::OpenSettings(uri) => {
            if let Err(error) = crate::launch::open_settings(&uri) {
                error!(uri, error = %format!("{error:#}"), "open Windows Settings");
            }
            if let Some(handle) = state.borrow().window {
                let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
            }
        }
        RowAction::OpenUpdateSettings => {
            state.borrow().services.request_update_settings_focus();
            open_settings(cx, state);
            cx.update(|cx| cx.refresh_windows());
            if let Some(handle) = state.borrow().window {
                let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
            }
        }
        RowAction::DismissUpdate => {
            let (simulated, version) = {
                let services = state.borrow().services.clone();
                let port = services.update_port();
                let simulated = port.available_update_is_simulated();
                let version = port.dismiss_available_version();
                (simulated, version)
            };
            if let Some(version) = version.filter(|_| !simulated) {
                let storage = state.borrow().storage.clone();
                let result = storage
                    .borrow()
                    .set_setting(DISMISSED_UPDATE_SETTING, &version.to_string());
                if let Err(error) = result {
                    error!(
                        error = %format!("{error:#}"),
                        "persist dismissed update version"
                    );
                }
            }
            cx.update(|cx| cx.refresh_windows());
        }
        RowAction::DismissNotice => {
            let notice = state.borrow().services.notice();
            if let Some(notice) = notice {
                if let steward_plugin_contract::PluginNoticeKind::Confirmation { id, .. } =
                    notice.kind
                {
                    if let Some(plugin_id) = notice.plugin_id {
                        crate::plugin_window::resolve_confirmation(state, &plugin_id, id, false);
                    }
                }
            }
            state.borrow().services.clear_notice();
            cx.update(|cx| cx.refresh_windows());
        }
        RowAction::ConfirmNotice { plugin_id, id, .. } => {
            crate::plugin_window::resolve_confirmation(state, &plugin_id, id, true);
            state.borrow().services.clear_notice();
            cx.update(|cx| cx.refresh_windows());
        }
        RowAction::OpenPlugin {
            plugin_id,
            command,
            title,
            input,
            presentation,
        } => {
            let (locale, accent) = {
                let state = state.borrow();
                (state.services.locale(), state.services.accent())
            };
            let request = LaunchRequest {
                plugin_id,
                command,
                title,
                input,
                locale,
                accent,
                dark: true,
                presentation,
            };
            let missing_preferences = state
                .borrow()
                .services
                .plugin_management()
                .missing_required_preferences(&request.plugin_id)
                .unwrap_or_default();
            if !missing_preferences.is_empty() {
                // Required preferences must be configured before the plugin can
                // run. Route the user to the plugin's settings detail instead.
                state
                    .borrow()
                    .services
                    .plugin_management()
                    .focus_plugin_settings(PluginSettingsFocus::Installed {
                        plugin_id: request.plugin_id.clone(),
                    });
                open_settings(cx, state);
                if let Some(handle) = state.borrow().window {
                    let _ =
                        handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
                }
                return;
            }
            match cx
                .update(|cx| crate::plugin_consent::request_consent_if_needed(cx, state, &request))
            {
                Ok(true) => {}
                Ok(false) => {
                    cx.update(|cx| start_plugin_launch(cx, state, request));
                }
                Err(error) => {
                    report_launch_failure(
                        state,
                        &request,
                        steward_plugin_contract::PluginErrorCode::RuntimeError,
                        &format!("prepare plugin permissions: {error:#}"),
                    );
                }
            }
        }
        RowAction::InstallPlugin(request) => {
            // Nothing installs until the user confirms on the detail page.
            state
                .borrow()
                .services
                .plugin_management()
                .focus_plugin_settings(PluginSettingsFocus::Marketplace(request));
            open_settings(cx, state);
            if let Some(handle) = state.borrow().window {
                let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
            }
        }
    }
}

pub(crate) fn start_plugin_launch(
    cx: &mut App,
    state: &Rc<RefCell<AppState>>,
    request: LaunchRequest,
) {
    let activation_started = std::time::Instant::now();
    let focused = crate::plugin_window::focus_and_send(cx, state, &request);
    if focused {
        if request.presentation == steward_plugin_contract::PresentationMode::Windowed {
            hide_launcher(cx, state);
        }
        crate::metrics::duration(
            "plugin_focus",
            activation_started.elapsed(),
            serde_json::json!({ "plugin_id": request.plugin_id }),
        );
        return;
    }
    let retry_after = state
        .borrow_mut()
        .plugin_windows
        .retry_after(&request.plugin_id, std::time::Instant::now());
    if let Some(retry_after) = retry_after {
        crate::metrics::value(
            "plugin_launch_backoff",
            retry_after.as_millis() as u64,
            serde_json::json!({
                "plugin_id": request.plugin_id.clone(),
                "command": request.command.clone(),
            }),
        );
        report_launch_failure(
            state,
            &request,
            steward_plugin_contract::PluginErrorCode::RuntimeError,
            &format!(
                "restart backoff active; retry in {} ms",
                retry_after.as_millis()
            ),
        );
        return;
    }
    // Keep the RefCell guard out of the `if let` scrutinee. A guard created
    // there lives through the error arm, so reporting the failure would
    // borrow the same state again and panic.
    let launch_result = state
        .borrow_mut()
        .search
        .borrow_mut()
        .start_launch(request.clone());
    match launch_result {
        Ok(()) => {
            if request.presentation == steward_plugin_contract::PresentationMode::Windowed {
                // Match normal application launches: remove the launcher
                // immediately instead of leaving it on screen while the
                // verified child process creates its first frame.
                hide_launcher(cx, state);
            }
        }
        Err(error) => {
            record_failed_launch(state, &request.plugin_id, error.code());
            state
                .borrow()
                .services
                .developer_diagnostics()
                .record_failure(&request.plugin_id, None, error.code(), &error.to_string());
            report_launch_failure(state, &request, error.code(), &error.to_string());
        }
    }
}

fn hide_launcher(cx: &mut App, state: &Rc<RefCell<AppState>>) {
    if let Some(handle) = state.borrow().window {
        let _ = handle.update(cx, |_, window, cx| crate::window::hide_window(window, cx));
    }
    // Remember the height for the next session: the window can then be
    // created at full size instead of growing visibly after the first show.
    let height = state.borrow().launcher_height;
    if let Err(error) = state
        .borrow()
        .storage
        .borrow()
        .set_setting(crate::config::LAUNCHER_HEIGHT_SETTING, &height.to_string())
    {
        error!(error = %format!("{error:#}"), "persist launcher height");
    }
}

fn report_launch_failure(
    state: &Rc<RefCell<AppState>>,
    request: &LaunchRequest,
    code: steward_plugin_contract::PluginErrorCode,
    error: &str,
) {
    error!(
        plugin_id = %request.plugin_id,
        command = %request.command,
        error_code = code.as_str(),
        error,
        "plugin launch failed"
    );
    let title = state.borrow().i18n.translate("plugin-launch-failed");
    state.borrow().services.publish_notice(PluginNotice {
        title,
        message: format!("{} - {}", request.title, code.as_str()),
        plugin_id: Some(request.plugin_id.clone()),
        code: Some(code),
        level: steward_plugin_contract::PluginNoticeLevel::Error,
        kind: steward_plugin_contract::PluginNoticeKind::Toast,
    });
}

fn record_failed_launch(
    state: &Rc<RefCell<AppState>>,
    plugin_id: &str,
    code: steward_plugin_contract::PluginErrorCode,
) {
    let retry_delay = state
        .borrow_mut()
        .plugin_windows
        .record_failure(plugin_id, std::time::Instant::now());
    crate::metrics::value(
        "plugin_launch_failure",
        1,
        serde_json::json!({
            "plugin_id": plugin_id,
            "error_code": code.as_str(),
            "retry_delay_ms": retry_delay.as_millis() as u64,
        }),
    );
}

fn normalize_accent(value: &str) -> Option<String> {
    let hex = value.trim().trim_start_matches('#');
    (hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::normalize_accent;

    #[test]
    fn accents_are_normalized_and_validated() {
        assert_eq!(normalize_accent("#863BFF").as_deref(), Some("#863bff"));
        assert_eq!(normalize_accent("a6e3a1").as_deref(), Some("#a6e3a1"));
        assert_eq!(normalize_accent("#12345"), None);
        assert_eq!(normalize_accent("#hello!"), None);
    }
}
