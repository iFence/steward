//! Schedules platform, search, and UI events on the application loop.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use gpui::App;
use tray_icon::{menu::MenuEvent, MouseButton, MouseButtonState, TrayIconEvent};

use crate::config::{MENU_QUIT, MENU_SETTINGS};
use crate::handlers;
use crate::state::AppState;

const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(20);
const PLUGIN_LAUNCH_POLL_INTERVAL: Duration = Duration::from_millis(4);

pub(crate) fn spawn(state: Rc<RefCell<AppState>>, cx: &mut App) -> anyhow::Result<()> {
    let hotkey_events = GlobalHotKeyEvent::receiver();
    let tray_events = TrayIconEvent::receiver();
    let menu_events = MenuEvent::receiver();

    // Windows can leave a freshly shown launcher visible without making it the
    // foreground window, so observe the foreground while it is visible.
    #[cfg(target_os = "windows")]
    let mut cached_launcher_hwnd: Option<windows_sys::Win32::Foundation::HWND> = None;
    #[cfg(target_os = "windows")]
    let mut launcher_was_foreground = false;
    #[cfg(target_os = "windows")]
    let mut launcher_was_visible = false;

    cx.spawn(async move |cx| loop {
        state.borrow_mut().search.borrow_mut().poll();
        handlers::drain_plugin_launches(cx, &state);
        // A plugin that closes its last window sends Close/Back before its
        // event pipe reaches EOF. Consume those lifecycle events first so the
        // process cleanup below cannot discard the launcher handoff.
        handlers::drain_plugin_events(cx, &state);
        crate::plugin_window::poll_processes(&state);
        handlers::drain_plugin_events(cx, &state);
        handlers::drain_requests(&state);
        handlers::drain_deep_links(cx, &state);
        handlers::drain_update_state(cx, &state);
        handlers::drain_plugin_management_state(cx, &state);
        handlers::drain_developer_diagnostics_state(cx, &state);
        handlers::drain_development_reloads(cx, &state);
        handlers::drain_commands(cx, &state);

        let activation_requested = state
            .borrow()
            ._instance
            .as_ref()
            .is_some_and(crate::instance::InstanceGuard::take_activation_request);
        if activation_requested {
            handlers::show_launcher(cx, &state);
        }

        while let Ok(event) = hotkey_events.try_recv() {
            if event.state == HotKeyState::Pressed {
                let action = state.borrow().hotkey_registry.resolve(event.id).cloned();
                if let Some(action) = action {
                    if action.as_str() == crate::hotkeys::SUMMON_ACTION {
                        let started = std::time::Instant::now();
                        handlers::toggle_launcher(cx, &state);
                        crate::metrics::duration(
                            "summon",
                            started.elapsed(),
                            serde_json::json!({}),
                        );
                    } else if action.as_str() == crate::hotkeys::SETTINGS_ACTION {
                        handlers::open_settings(cx, &state);
                    }
                }
            }
        }
        while let Ok(event) = tray_events.try_recv() {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                handlers::toggle_launcher(cx, &state);
            }
        }
        while let Ok(event) = menu_events.try_recv() {
            match event.id().as_ref() {
                MENU_SETTINGS => handlers::open_settings(cx, &state),
                MENU_QUIT => cx.update(|cx| cx.quit()),
                _ => {}
            }
        }

        #[cfg(target_os = "windows")]
        {
            let mut launcher_visible = false;
            let handle = state.borrow().window;
            match handle {
                None => cached_launcher_hwnd = None,
                Some(handle) if cached_launcher_hwnd.is_none() => {
                    cached_launcher_hwnd = handle
                        .update(cx, |_, window, _| crate::platform::hwnd(window))
                        .ok()
                        .flatten();
                }
                Some(_) => {}
            }

            if let Some(hwnd) = cached_launcher_hwnd {
                if crate::platform::is_hwnd_visible(hwnd) {
                    launcher_visible = true;
                    let foreground = crate::platform::foreground_hwnd();
                    if foreground == hwnd {
                        launcher_was_foreground = true;
                    } else if launcher_was_foreground {
                        // Hide on every tick after a real focus loss, not only
                        // on the transition frame. A newly opened window may
                        // cover the launcher while the cursor remains over the
                        // same screen point; that must not keep the stale
                        // launcher visible indefinitely.
                        launcher_was_foreground = false;
                        if let Some(handle) = state.borrow().window {
                            let _ = handle
                                .update(cx, |_, window, cx| crate::window::hide_window(window, cx));
                        }
                    }
                } else {
                    launcher_was_foreground = false;
                }
            }
            if launcher_visible != launcher_was_visible {
                launcher_was_visible = launcher_visible;
                let registration = if launcher_visible {
                    crate::hotkeys::register_launcher_settings_hotkey(&state)
                } else {
                    crate::hotkeys::unregister_launcher_settings_hotkey(&state)
                };
                if let Err(error) = registration {
                    tracing::warn!(
                        error = %format!("{error:#}"),
                        visible = launcher_visible,
                        "sync launcher settings hotkey"
                    );
                }
            }
        }

        // Package verification and child startup run off the UI thread. Poll
        // tightly only while a launch is in flight so Enter is not delayed by
        // most of the idle 20 ms frame budget.
        let poll_interval = if state.borrow().search.borrow().has_pending_launch() {
            PLUGIN_LAUNCH_POLL_INTERVAL
        } else {
            IDLE_POLL_INTERVAL
        };
        cx.background_executor().timer(poll_interval).await;
    })
    .detach();
    Ok(())
}
