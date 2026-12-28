//! GPUI Fast window shell around NSH AppViews.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    px, rgb, size, App, AppContext, Bounds, Focusable, QuitMode, Styled as _, TitlebarOptions,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use gpui_kit::component::Root as KitRoot;
use nsh_platform_gpui::{App as NshApp, Root};
use tracing::error;

use crate::config::{LAUNCHER_HEIGHT, LAUNCHER_WIDTH};
use crate::nsh_surface::{new_view, shell_options};
use crate::platform;
use crate::services::AppServices;
use crate::settings::StewardSettings;
use crate::shell::StewardLauncher;
use crate::state::AppState;
use crate::theme;

// NSH paints an opaque theme background under its view tree by default,
// which would cover GPUI's Acrylic window background. The launcher paints
// its own translucent scrim, so its host surface must stay transparent.
const LAUNCHER_GLASS_THEME: &str = r#"{"cssVars":{"theme":{"background":"transparent"}}}"#;

pub(crate) fn init_common(cx: &mut App) {
    cx.set_quit_mode(QuitMode::Explicit);
}

pub(crate) fn open_launcher_window(
    cx: &mut App,
    state: Rc<RefCell<AppState>>,
    services: Arc<AppServices>,
    data_dir: std::path::PathBuf,
) {
    // Create at the last-used height: a window that later grows while visible
    // exposes unpainted swapchain area as a white flash on the transparent
    // panel. The post-reset resize becomes a no-op when the height matches.
    let bounds = Bounds::centered(
        None,
        size(px(LAUNCHER_WIDTH), px(state.borrow().launcher_height)),
        cx,
    );
    let show_on_start = std::env::var_os("STEWARD_SHOW_ON_START").is_some();
    {
        let mut state = state.borrow_mut();
        if state.window.is_some() {
            return;
        }
        if show_on_start {
            state.reveal_launcher_when_opened = true;
        }
        if state.launcher_window_opening {
            return;
        }
        state.launcher_window_opening = true;
    }
    let reveal_on_open = state.borrow().reveal_launcher_when_opened;
    let window_services = services.clone();
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                appears_transparent: true,
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Blurred,
            show: show_on_start || reveal_on_open,
            focus: show_on_start || reveal_on_open,
            kind: WindowKind::PopUp,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        },
        move |window, cx| {
            window.set_window_title("Steward");
            #[cfg(target_os = "windows")]
            platform::install_launcher_chrome(window);
            let activation_services = window_services.clone();
            let view = cx.new(|cx| {
                let was_active = std::rc::Rc::new(Cell::new(false));
                let activation_state = was_active.clone();
                cx.observe_window_activation(window, move |_, window, cx| {
                    if window.is_window_active() {
                        activation_state.set(true);
                        // The pre-show focus request can land before Windows
                        // finishes activating the window. Reassert it once the
                        // host reports that keyboard input is actually active.
                        activation_services.request_launcher_focus();
                    } else if activation_state.get() && platform::is_visible(window) {
                        activation_state.set(false);
                        hide_window(window, cx);
                    }
                })
                .detach();
                let view = new_view(
                    shell_options(window_services.clone(), data_dir.clone()),
                    window,
                    cx,
                );
                view.load(NshApp::Rust(Root::of::<StewardLauncher>()));
                view.set_theme_json(LAUNCHER_GLASS_THEME, cx)
                    .expect("launcher glass theme is valid");
                view.focus_handle(cx).focus(window, cx);
                view
            });
            // GPUI Kit dialogs and overlays register as plugins on the base
            // root. The launcher must host them just like Settings, otherwise
            // capability consent panics when opening its dialog. The Kit root
            // plugin paints the gpui-component theme background over the whole
            // window; override it with a transparent one so the Acrylic
            // backdrop shows through the launcher's translucent scrim.
            cx.new(|cx| KitRoot::new(view, window, cx).bg(rgb(0x000000).opacity(0.0)))
        },
    );
    cx.spawn(async move |cx| match opening.await {
        Ok(window) => {
            let handle: gpui::AnyWindowHandle = window.into();
            let reveal = cx.update(|_| {
                let mut state = state.borrow_mut();
                state.launcher_window_opening = false;
                state.window = Some(handle);
                std::mem::take(&mut state.reveal_launcher_when_opened)
            });
            let target = handle
                .update(cx, |_, window, _| platform::capture(window))
                .ok()
                .flatten();
            if let Some(target) = target {
                if reveal {
                    if services.check_updates_on_startup() {
                        services.update_port().check_for_updates_on_summon();
                    }
                    services.request_launcher_reset();
                    let height = cx.update(|_| state.borrow().launcher_height);
                    show_launcher_target(target, height, &services);
                    cx.update(|cx| cx.activate(true));
                } else {
                    // The window stays hidden until the first summon. Draw its
                    // first frame off-screen now so that summon does not flash
                    // an unpainted (white) surface.
                    platform::warm_up_target(target);
                }
            }
        }
        Err(error) => {
            cx.update(|_| {
                let mut state = state.borrow_mut();
                state.launcher_window_opening = false;
                state.reveal_launcher_when_opened = false;
            });
            error!(
                error = %format!("{error:#}"),
                "failed to open Steward launcher window"
            );
        }
    })
    .detach();
}

pub(crate) fn open_settings_window(
    cx: &mut App,
    state: Rc<RefCell<AppState>>,
    services: Arc<AppServices>,
    _data_dir: std::path::PathBuf,
) {
    if let Some(handle) = state.borrow().settings_window {
        let _ = handle.update(cx, |_, window, cx| {
            platform::show_normal(window);
            cx.activate(true);
        });
        return;
    }
    {
        let mut state = state.borrow_mut();
        if state.settings_window_opening {
            return;
        }
        state.settings_window_opening = true;
    }
    let i18n = state.borrow().i18n.clone();
    let title = format!("Steward {}", i18n.translate("app-settings"));
    let window_title = title.clone();
    let bounds = Bounds::centered(None, size(px(940.0), px(660.0)), cx);
    let use_mica = platform::supports_mica();
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(800.0), px(540.0))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            show: true,
            focus: true,
            is_resizable: true,
            window_background: if use_mica {
                WindowBackgroundAppearance::MicaBackdrop
            } else {
                WindowBackgroundAppearance::Opaque
            },
            kind: WindowKind::Normal,
            ..Default::default()
        },
        move |window, cx| {
            window.set_window_title(&window_title);
            platform::force_dark_titlebar(window);
            let settings =
                cx.new(|cx| StewardSettings::new(window, cx, services.clone(), i18n.clone()));
            cx.new(|cx| {
                let root = KitRoot::new(settings, window, cx);
                if use_mica {
                    root.bg(rgb(0x000000).opacity(0.0))
                } else {
                    root
                }
            })
        },
    );
    cx.spawn(async move |cx| match opening.await {
        Ok(window) => {
            let handle: gpui::AnyWindowHandle = window.into();
            cx.update(|_| {
                let mut state = state.borrow_mut();
                state.settings_window_opening = false;
                state.settings_window = Some(handle);
            });
            let _ = handle.update(cx, |_, window, cx| {
                platform::show_normal(window);
                cx.activate(true);
            });
        }
        Err(error) => {
            cx.update(|_| {
                let mut state = state.borrow_mut();
                state.settings_window_opening = false;
            });
            error!(
                error = %format!("{error:#}"),
                "failed to open Steward settings window"
            );
        }
    })
    .detach();
}

pub(crate) fn hide_window(window: &mut Window, _cx: &mut App) {
    platform::hide(window);
}

pub(crate) fn show_launcher_target(
    target: platform::WindowTarget,
    height: f32,
    services: &AppServices,
) {
    let backdrop = platform::show_target(target, LAUNCHER_WIDTH, height);
    services.set_launcher_scrim_alpha(theme::adaptive_scrim_alpha(backdrop));
}

pub(crate) fn resize_launcher(window: &mut Window, height: f32) {
    if (window.viewport_size().height.as_f32() - height).abs() > 1.0 {
        platform::set_launcher_client_size(window, LAUNCHER_WIDTH, height.max(LAUNCHER_HEIGHT));
    }
}
