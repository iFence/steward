//! Platform glue: Win32 window styling, DPI-aware geometry, and the
//! foreground-window / cursor checks the event poll uses to detect that the
//! user clicked away from the launcher. Non-Windows targets get a functional
//! stub so the app still builds (a future milestone adds the native guests).

/// Screen-space rectangle in physical pixels: a monitor work area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[cfg(target_os = "windows")]
pub use windows::*;

#[cfg(target_os = "windows")]
mod windows {
    use std::path::PathBuf;

    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use tokio::sync::oneshot;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetFocus, GetKeyState, GetKeyboardState, SetActiveWindow, SetFocus,
        SetKeyboardState, VK_LMENU, VK_MENU, VK_RMENU,
    };
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::{
            Dwm::{
                DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
                DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
            },
            Gdi::{
                BitBlt, CreateBitmap, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection,
                DeleteDC, DeleteObject, GetDC, GetMonitorInfoW, GetPixel, MonitorFromPoint,
                MonitorFromWindow, RedrawWindow, ReleaseDC, ScreenToClient, SelectObject,
                BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HMONITOR, MONITORINFO,
                MONITOR_DEFAULTTONEAREST, RDW_INVALIDATE, RDW_UPDATENOW, SRCCOPY,
            },
        },
        System::LibraryLoader::{GetProcAddress, LoadLibraryA},
        System::Threading::{AttachThreadInput, GetCurrentThreadId},
        UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI},
        UI::Shell::{DefSubclassProc, SetWindowSubclass},
        UI::WindowsAndMessaging::{
            CreateIconIndirect, DefWindowProcW, DestroyIcon, GetClientRect, GetCursorPos,
            GetForegroundWindow, GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId,
            IsWindowVisible, PostMessageW, SendMessageW, SetForegroundWindow, SetWindowPos,
            ShowWindow, GUITHREADINFO, HICON, HTCAPTION, HWND_NOTOPMOST, HWND_TOPMOST, ICONINFO,
            ICON_BIG, ICON_SMALL, ICON_SMALL2, SM_CXICON, SM_CXSMICON, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOW, SW_SHOWNA,
            WM_CHAR, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_SETICON, WM_SIZE,
            WM_SYSCHAR,
        },
    };

    use crate::config::{
        LAUNCHER_HEADER_HEIGHT, LAUNCHER_HEIGHT, LAUNCHER_INPUT_HEIGHT, LAUNCHER_INPUT_INSET,
        LAUNCHER_MARGIN,
    };

    use super::Rect;

    const LAUNCHER_SUBCLASS_ID: usize = 0x5354_4557;

    /// Declare PerMonitorV2 DPI awareness (Windows 10 1703+). Without this the
    /// OS virtualizes the process at 96 DPI and upscales the window, which
    /// breaks both the launcher's physical size and its dynamic resize. The
    /// call is a no-op (returns false) when the executable already declares
    /// awareness via its manifest, which is fine: the process is aware either
    /// way.
    pub fn set_dpi_awareness() {
        unsafe {
            use windows_sys::Win32::System::Threading::GetCurrentProcess;
            use windows_sys::Win32::UI::HiDpi::{
                GetProcessDpiAwareness, SetProcessDpiAwarenessContext,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            };
            let result = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // Diagnose mixed-DPI summons (see `dbg_dpi`): if the process failed
            // to reach per-monitor awareness (e.g. a library set it earlier),
            // Windows never delivers WM_DPICHANGED and the bar renders at the
            // system scale on every monitor.
            if std::env::var_os("STEWARD_DBG_DPI").is_some() {
                let mut awareness: i32 = -1;
                let hr = GetProcessDpiAwareness(GetCurrentProcess(), &mut awareness);
                let _ = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(std::env::temp_dir().join("steward-dpi.log"))
                    .and_then(|mut f| {
                        use std::io::Write;
                        writeln!(
                            f,
                            "startup SetProcessDpiAwarenessContext ok={result} \
                             GetProcessDpiAwareness hr={hr:#x} value={awareness} \
                             (0=unaware 1=system 2=per-monitor)"
                        )
                    });
            }
            let _ = result;
        }
    }

    /// Opt the process into Windows dark mode so native surfaces Steward owns
    /// — the tray context menu, the settings window's title bar — render dark
    /// even when the OS is in light mode.
    ///
    /// Native menus cannot take GPUI's dark theme, so this uses the
    /// undocumented `uxtheme` API (the same technique as win32-darkmode and
    /// tao): set the process-wide preferred app mode to `ForceDark`, then
    /// flush cached menu themes so menus (tray context menu included) are
    /// rebuilt with the dark theme. Must run before any window is created.
    pub fn enable_dark_mode() {
        unsafe {
            let uxtheme = LoadLibraryA(c"uxtheme.dll".as_ptr().cast());
            if uxtheme.is_null() {
                return;
            }

            type SetPreferredAppMode = unsafe extern "system" fn(u32) -> u32;
            type FlushMenuThemes = unsafe extern "system" fn();

            // Undocumented uxtheme ordinals:
            // 135 = SetPreferredAppMode (PreferredAppMode::ForceDark = 2)
            // 136 = FlushMenuThemes
            if let Some(set_preferred_app_mode) =
                std::mem::transmute::<
                    windows_sys::Win32::Foundation::FARPROC,
                    Option<SetPreferredAppMode>,
                >(GetProcAddress(uxtheme, 135usize as *const u8))
            {
                set_preferred_app_mode(2);
            }
            if let Some(flush_menu_themes) =
                std::mem::transmute::<
                    windows_sys::Win32::Foundation::FARPROC,
                    Option<FlushMenuThemes>,
                >(GetProcAddress(uxtheme, 136usize as *const u8))
            {
                flush_menu_themes();
            }
        }
    }

    /// The launcher's native window handle (`None` before the window exists or
    /// after it is closed). Exposed to the event-poll thread so the foreground
    /// watch can query Win32 state without round-tripping through GPUI.
    pub fn hwnd(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        }
    }

    pub struct WindowIcon {
        small: HICON,
        large: HICON,
    }

    impl WindowIcon {
        pub fn from_svg(window: &Window, svg: &str) -> Option<Self> {
            let hwnd = hwnd(window)?;
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            let small = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) };
            let large = unsafe { GetSystemMetricsForDpi(SM_CXICON, dpi) };
            Self::from_svg_sizes(
                svg,
                (if small > 0 { small.clamp(16, 64) } else { 16 }) as u32,
                (if large > 0 { large.clamp(32, 128) } else { 32 }) as u32,
            )
        }

        fn from_svg_sizes(svg: &str, small: u32, large: u32) -> Option<Self> {
            let renderer = gpui::SvgRenderer::new(std::sync::Arc::new(()));
            let parsed = renderer.parse_svg(svg.as_bytes()).ok()?;
            let render = |size: u32| {
                renderer
                    .render_parsed(
                        &parsed,
                        gpui::SvgSize::ExactSize(gpui::Size::new(
                            gpui::DevicePixels(size as i32),
                            gpui::DevicePixels(size as i32),
                        )),
                    )
                    .ok()
            };
            let small_image = render(small)?;
            let large_image = render(large)?;
            let small_handle = icon_handle(&small_image, small)?;
            let Some(large_handle) = icon_handle(&large_image, large) else {
                unsafe {
                    DestroyIcon(small_handle);
                }
                return None;
            };
            Some(Self {
                small: small_handle,
                large: large_handle,
            })
        }

        pub fn apply(&self, window: &Window) {
            let Some(hwnd) = hwnd(window) else {
                return;
            };
            unsafe {
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, self.small as LPARAM);
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    ICON_SMALL2 as WPARAM,
                    self.small as LPARAM,
                );
                SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, self.large as LPARAM);
            }
        }
    }

    impl Drop for WindowIcon {
        fn drop(&mut self) {
            unsafe {
                if !self.small.is_null() {
                    DestroyIcon(self.small);
                }
                if !self.large.is_null() {
                    DestroyIcon(self.large);
                }
            }
        }
    }

    fn icon_handle(image: &gpui::RenderImage, size: u32) -> Option<HICON> {
        let pixels = image.as_bytes(0)?;
        let expected = usize::try_from(size)
            .ok()?
            .checked_mul(size as usize)?
            .checked_mul(4)?;
        if pixels.len() != expected {
            return None;
        }

        let bitmap_info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: size as i32,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut color_bits = std::ptr::null_mut();
        let color = unsafe {
            CreateDIBSection(
                std::ptr::null_mut(),
                &bitmap_info,
                DIB_RGB_COLORS,
                &mut color_bits,
                std::ptr::null_mut(),
                0,
            )
        };
        if color.is_null() || color_bits.is_null() {
            return None;
        }
        let row_bytes = size as usize * 4;
        for row in 0..size as usize {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    pixels.as_ptr().add(row * row_bytes),
                    color_bits
                        .cast::<u8>()
                        .add((size as usize - 1 - row) * row_bytes),
                    row_bytes,
                );
            }
        }

        let mask_stride = (size as usize).div_ceil(16) * 2;
        let mask_bits = vec![0u8; mask_stride * size as usize];
        let mask =
            unsafe { CreateBitmap(size as i32, size as i32, 1, 1, mask_bits.as_ptr().cast()) };
        if mask.is_null() {
            unsafe {
                DeleteObject(color);
            }
            return None;
        }

        let icon = unsafe {
            CreateIconIndirect(&ICONINFO {
                fIcon: 1,
                hbmMask: mask,
                hbmColor: color,
                ..Default::default()
            })
        };
        unsafe {
            DeleteObject(mask);
            DeleteObject(color);
        }
        (!icon.is_null()).then_some(icon)
    }

    pub fn is_visible(window: &Window) -> bool {
        hwnd(window).is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd) != 0 })
    }

    /// An owned native window target that can be used after the GPUI window
    /// borrow has ended. Cross-monitor moves must not run inside
    /// `AnyWindowHandle::update`: Windows dispatches `WM_MOVE` synchronously,
    /// and GPUI's display-change callback re-enters `AsyncApp::update` while
    /// the outer update still holds the `AppCell` borrow.
    #[derive(Clone, Copy, Debug)]
    pub struct WindowTarget(HWND);

    pub fn capture(window: &Window) -> Option<WindowTarget> {
        hwnd(window).map(WindowTarget)
    }

    pub fn is_target_visible(target: WindowTarget) -> bool {
        unsafe { IsWindowVisible(target.0) != 0 }
    }

    pub fn hide_target(target: WindowTarget) {
        unsafe {
            ShowWindow(target.0, SW_HIDE);
        }
    }

    /// Pre-render the launcher off-screen so the first real summon does not
    /// flash. GPUI's frame scheduler skips hidden windows entirely, so without
    /// this the launcher's first frame — D3D device and swapchain warmup,
    /// shader pipeline compilation, glyph atlas allocation — renders only
    /// after `ShowWindow`, leaving the window visible but unpainted (white)
    /// for the duration. Showing the window far off-screen without activation
    /// makes it presentable to the scheduler, forcing one synchronous paint;
    /// hiding it again right after keeps the presented content warm, so the
    /// first on-screen summon re-presents in milliseconds.
    ///
    /// Must run outside any GPUI window update: the paint below dispatches
    /// GPUI's frame callback synchronously, which needs the app context.
    pub fn warm_up_target(target: WindowTarget) {
        let hwnd = target.0;
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                -32000,
                -32000,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            ShowWindow(hwnd, SW_SHOWNA);
            // ShowWindow only paints already-invalid regions; force one full
            // synchronous paint so GPUI draws and presents the first frame.
            RedrawWindow(
                hwnd,
                std::ptr::null(),
                std::ptr::null_mut(),
                RDW_INVALIDATE | RDW_UPDATENOW,
            );
            ShowWindow(hwnd, SW_HIDE);
        }
    }

    /// Install the launcher's native-only chrome:
    ///
    /// - force the dark system material so Acrylic does not pick up a light
    ///   tint on a light Windows theme;
    /// - mark the header outside the search input as a drag area (NSH's
    ///   `window_drag` prop currently reaches Windows as `HTCLIENT`);
    /// - swallow the non-client frame so the client area covers the whole
    ///   window (see `WM_NCCALCSIZE` in the subclass below);
    /// - extend the DWM glass frame across the whole window and round the
    ///   corners, so the Acrylic backdrop fills the panel edge to edge.
    ///
    /// GPUI creates `WindowKind::PopUp` as an overlapped `WS_CAPTION` window.
    /// Although the caption is hidden, Windows reserves non-client strips on
    /// the left, right and bottom, and DWM paints the Acrylic backdrop across
    /// the whole window rect, so those strips render as a light edge around
    /// the panel. Clipping with `SetWindowRgn` does not help: the region clips
    /// the client content but NOT the DWM-drawn backdrop, which keeps filling
    /// the full window rect. Removing the non-client area outright is the
    /// only way to make the backdrop match the panel edge to edge.
    ///
    /// Two more DWM details matter here:
    ///
    /// - `DWMWA_SYSTEMBACKDROP_TYPE` (set by GPUI for
    ///   `WindowBackgroundAppearance::Blurred`) only paints the window frame;
    ///   without `DwmExtendFrameIntoClientArea(-1)` the Acrylic never reaches
    ///   behind the client area, and the panel reads as a solid dark surface.
    /// - DWM's corner rounding clips the whole window — content AND backdrop —
    ///   so `DWMWCP_ROUND` is what gives the panel its rounded corners.
    pub fn install_launcher_chrome(window: &Window) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        force_dark_titlebar(window);
        unsafe {
            // The native popup border is still visible on some Windows 11
            // configurations even after GPUI asks DWM to hide it. Reapply the
            // attribute after the backdrop and titlebar have been configured.
            let border_color = DWMWA_COLOR_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR as u32,
                &border_color as *const _ as *const _,
                std::mem::size_of_val(&border_color) as u32,
            );

            if SetWindowSubclass(hwnd, Some(launcher_subclass_proc), LAUNCHER_SUBCLASS_ID, 0) == 0 {
                tracing::warn!("failed to install launcher window subclass");
            }
            // The window was created with a non-client frame; ask Windows to
            // recompute it so the subclass' WM_NCCALCSIZE takes effect now.
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            apply_launcher_material(hwnd);
        }
    }

    /// Round the window corners and extend the DWM glass frame across the
    /// whole window.
    ///
    /// - `DWMWCP_ROUND` gives the standard Windows 11 radius; DWM applies it
    ///   at the composition level, so the Acrylic backdrop is clipped too.
    /// - `DwmExtendFrameIntoClientArea(-1)` puts GPUI's Acrylic system
    ///   backdrop (which otherwise paints only the window frame) behind the
    ///   panel's translucent scrim.
    ///
    /// Both are reset by later window-setup steps when applied at creation
    /// time, so [`apply_exact`] re-applies them on every summon.
    unsafe fn apply_launcher_material(hwnd: HWND) {
        let corner_preference = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner_preference as *const _ as *const _,
            std::mem::size_of_val(&corner_preference) as u32,
        );
        let margins = windows_sys::Win32::UI::Controls::MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }

    unsafe extern "system" fn launcher_subclass_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _subclass_id: usize,
        _reference_data: usize,
    ) -> LRESULT {
        if message == WM_NCCALCSIZE && wparam != 0 {
            // Swallow the non-client frame: the client area becomes the whole
            // window rect, so DWM has no left/right/bottom strips to paint.
            // Returning 0 keeps the proposed rect (rgrc[0]) as the client.
            return 0;
        }
        if message == WM_SIZE {
            // A resizing SetWindowPos recalculates the frame and silently
            // resets DwmExtendFrameIntoClientArea's margins (and on some
            // builds the corner preference), which would un-frost the panel
            // every time the result list changes height. Re-apply.
            apply_launcher_material(hwnd);
        }
        if message == WM_NCHITTEST {
            let mut point = POINT {
                x: (lparam as i32 & 0xffff) as i16 as i32,
                y: ((lparam as i32 >> 16) & 0xffff) as i16 as i32,
            };
            let mut client = std::mem::zeroed();
            if ScreenToClient(hwnd, &mut point) != 0 && GetClientRect(hwnd, &mut client) != 0 {
                let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
                if launcher_drag_at(
                    point.x as f32 / scale,
                    point.y as f32 / scale,
                    client.right as f32 / scale,
                ) {
                    return HTCAPTION as LRESULT;
                }
            }
        }
        if message == WM_NCLBUTTONDOWN && wparam as u32 == HTCAPTION {
            // GPUI routes the non-client press through NSH's pointer handlers
            // before DefWindowProc sees it. NSH's drag layer consumes that
            // event, so the native modal move loop never starts even though
            // the preceding hit test returned HTCAPTION. Bypass the framework
            // dispatcher for this one message and let Windows begin SC_MOVE.
            tracing::debug!("starting launcher native move loop");
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        if message == WM_SYSCHAR && has_stale_alt_state() {
            // Showing the launcher while Alt is still physically down can
            // leave this thread's keyboard state believing Alt is held after
            // the release went to the previous foreground window. Windows
            // then turns ordinary typing into WM_SYSCHAR, which
            // DefWindowProc answers with the system beep.
            clear_alt_keyboard_state();
            PostMessageW(hwnd, WM_CHAR, wparam, lparam);
            return 0;
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }

    unsafe fn has_stale_alt_state() -> bool {
        GetKeyState(VK_MENU as i32) < 0 && GetAsyncKeyState(VK_MENU as i32) >= 0
    }

    unsafe fn clear_alt_keyboard_state() {
        let mut keyboard_state = [0_u8; 256];
        if GetKeyboardState(keyboard_state.as_mut_ptr()) != 0 {
            keyboard_state[VK_MENU as usize] = 0;
            keyboard_state[VK_LMENU as usize] = 0;
            keyboard_state[VK_RMENU as usize] = 0;
            SetKeyboardState(keyboard_state.as_ptr());
        }
    }

    fn launcher_drag_at(x: f32, y: f32, width: f32) -> bool {
        let header_bottom = LAUNCHER_MARGIN + LAUNCHER_HEADER_HEIGHT;
        let input_top = LAUNCHER_MARGIN + (LAUNCHER_HEIGHT - LAUNCHER_INPUT_HEIGHT) / 2.0;
        let input_bottom = input_top + LAUNCHER_INPUT_HEIGHT;
        let in_header = (0.0..header_bottom).contains(&y);
        let in_input = (LAUNCHER_INPUT_INSET..width - LAUNCHER_INPUT_INSET).contains(&x)
            && (input_top..input_bottom).contains(&y);
        in_header && !in_input
    }

    /// HWND-based visibility check, safe to call from the event-poll thread
    /// (only used by the foreground watch).
    pub fn is_hwnd_visible(hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd) != 0 }
    }

    /// Open the native picker for a plugin package. `files` selects a `.zip`;
    /// otherwise a two-file plugin directory. The dialog is owned by `window`
    /// and starts in Downloads, then reopens in the last-used folder.
    ///
    /// The dialog runs on a dedicated STA thread so the GPUI foreground keeps
    /// rendering while it is modal.
    pub fn pick_plugin_package(
        window: &Window,
        _cx: &mut gpui::App,
        files: bool,
        title: String,
    ) -> oneshot::Receiver<anyhow::Result<Option<PathBuf>>> {
        let owner = hwnd(window).map(|hwnd| hwnd as isize);
        let (sender, receiver) = oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name("plugin-package-dialog".into())
            .spawn(move || {
                let _ = sender.send(package_dialog::show(owner, files, title));
            });
        if let Err(error) = spawned {
            // The dropped sender makes the caller observe a cancelled pick.
            tracing::warn!("failed to start the plugin package dialog: {error}");
        }
        receiver
    }

    /// Native Windows file dialog for plugin packages.
    ///
    /// GPUI's `prompt_for_paths` cannot set a start folder, so Windows drops it
    /// in Documents. This dialog starts in Downloads, where downloaded packages
    /// land, and reopens in the last-used folder under a stable client GUID.
    mod package_dialog {
        use std::path::PathBuf;

        use anyhow::Result;
        use windows::core::{w, GUID, HRESULT, HSTRING};
        use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
            COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
        use windows::Win32::UI::Shell::{
            FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
            FOS_FILEMUSTEXIST, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        };

        /// Identity under which the shell remembers the last-used folder.
        const CLIENT_GUID: u128 = 0x5f2b_7c1e_9a4d_4c3b_8e6a_2d7f_1b9c_4a55;

        /// Show the dialog and return `None` when the user cancels.
        pub(super) fn show(
            owner: Option<isize>,
            files: bool,
            title: String,
        ) -> Result<Option<PathBuf>> {
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
            let result = (|| {
                let dialog = configure(files, title)?;
                let owner = owner.map(|hwnd| HWND(hwnd as *mut _));
                if let Err(error) = unsafe { dialog.Show(owner) } {
                    if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                        return Ok(None);
                    }
                    return Err(error.into());
                }
                let results = unsafe { dialog.GetResults()? };
                if unsafe { results.GetCount()? } == 0 {
                    return Ok(None);
                }
                let item = unsafe { results.GetItemAt(0)? };
                let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
                let path = unsafe { name.to_string()? };
                unsafe { CoTaskMemFree(Some(name.0.cast())) };
                Ok(Some(PathBuf::from(path)))
            })();
            unsafe { CoUninitialize() };
            result
        }

        /// Create and configure the dialog without showing it. `files` selects
        /// a `.zip`; otherwise a two-file plugin directory. COM must already be
        /// initialized on the calling thread.
        fn configure(files: bool, title: String) -> Result<IFileOpenDialog> {
            let dialog: IFileOpenDialog =
                unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)? };
            let mut options = FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST;
            if !files {
                options |= FOS_PICKFOLDERS;
            }
            unsafe {
                dialog.SetOptions(options)?;
                dialog.SetTitle(&HSTRING::from(title))?;
                dialog.SetClientGuid(&GUID::from_u128(CLIENT_GUID))?;
                if let Some(folder) = dirs::download_dir().filter(|folder| folder.is_dir()) {
                    let folder: IShellItem = SHCreateItemFromParsingName(
                        &HSTRING::from(folder.display().to_string()),
                        None,
                    )?;
                    dialog.SetDefaultFolder(&folder)?;
                }
                if files {
                    dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                        pszName: w!("*.zip"),
                        pszSpec: w!("*.zip"),
                    }])?;
                }
            }
            Ok(dialog)
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            /// Configures the real dialog without showing it and runs `check`
            /// while the object is alive, before the apartment is torn down.
            fn check_configured_dialog<T>(
                files: bool,
                check: impl FnOnce(&IFileOpenDialog) -> Result<T>,
            ) -> Result<T> {
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
                let result = configure(files, "Install Package".to_owned())
                    .and_then(|dialog| check(&dialog));
                unsafe { CoUninitialize() };
                result
            }

            #[test]
            fn zip_dialog_offers_only_zip_files() -> Result<()> {
                check_configured_dialog(true, |dialog| {
                    unsafe {
                        assert!(!dialog.GetOptions()?.contains(FOS_PICKFOLDERS));
                        // No filter exists unless `configure` installed one.
                        dialog.SetFileTypeIndex(1)?;
                    }
                    Ok(())
                })
            }

            #[test]
            fn folder_dialog_selects_folders_instead_of_files() -> Result<()> {
                check_configured_dialog(false, |dialog| {
                    assert!(unsafe { dialog.GetOptions()? }.contains(FOS_PICKFOLDERS));
                    Ok(())
                })
            }
        }
    }

    /// The current foreground (keyboard-focus) window.
    pub fn foreground_hwnd() -> HWND {
        unsafe { GetForegroundWindow() }
    }

    pub fn hide(window: &Window) {
        if let Some(target) = capture(window) {
            hide_target(target);
        }
    }

    /// Show the launcher and return the sampled luminance of the backdrop
    /// behind it (`None` when it could not be sampled, e.g. the screen DC
    /// failed). The caller adapts the scrim to that value. `width`/`height` are
    /// the intended logical client size in GPUI pixels, identical to what
    /// `resize` was given. Sampling runs *before* `ShowWindow` (so the pixels
    /// read are the backdrop, never the launcher itself), at the rect where
    /// the bar will sit.
    pub fn show(window: &Window, width: f32, height: f32) -> Option<f32> {
        let backdrop = show_target(capture(window)?, width, height)?;
        // GPUI Fast 0.1.23 presents before showing windows that it opens
        // itself. Plugin host windows start hidden so Steward can place them
        // on the monitor under the cursor first, which bypasses that path.
        // Ask GPUI to present the already-drawn first frame now; otherwise
        // the Win32 window can become visible with an empty black surface.
        window.activate_window();
        Some(backdrop)
    }

    /// Present an ordinary application window without giving it launcher-only
    /// positioning or topmost behavior. Re-showing Settings clears a previous
    /// topmost flag before restoring focus.
    pub fn show_normal(window: &Window) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            ShowWindow(hwnd, SW_SHOW);
            focus_for_keyboard(hwnd);
        }
    }

    /// Show and position a captured native window. Call this after leaving
    /// the GPUI window update so synchronous `WM_MOVE` and `WM_DPICHANGED`
    /// callbacks can safely acquire the application context.
    pub fn show_target(target: WindowTarget, width: f32, height: f32) -> Option<f32> {
        let hwnd = target.0;
        unsafe {
            // Where the bar will sit: on the monitor under the cursor. The
            // window is created hidden on the primary display, so
            // `MonitorFromWindow` would always report that monitor; the cursor
            // query picks the one the user summoned from instead.
            let current_monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let target_monitor = {
                let mut cursor: POINT = std::mem::zeroed();
                if GetCursorPos(&mut cursor) != 0 {
                    MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
                } else {
                    current_monitor
                }
            };
            let (x, y, width_px, height_px, target_dpi) =
                launcher_rect(hwnd, width, height, target_monitor);
            let cross = target_monitor != current_monitor;

            // Sample the backdrop *there* while the window is still hidden.
            let backdrop = sample_backdrop_brightness(x, y, width_px, height_px);

            dbg_dpi("before", hwnd, target_dpi, cross, x, y, width_px, height_px);
            if cross {
                // Cross-monitor summon. Windows does not re-evaluate a
                // *hidden* window's DPI when it is moved, so a hidden move
                // leaves GPUI's scale factor stale (the content renders at the
                // previous monitor's size — the original multi-monitor bug).
                // Show the window on its current monitor first so its DPI
                // context commits, then move it (now visible) to the target: a
                // visible cross-DPI move reliably delivers WM_DPICHANGED,
                // which updates GPUI's scale factor and resizes the window to
                // the system-suggested rect.
                ShowWindow(hwnd, SW_SHOW);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    width_px,
                    height_px,
                    SWP_NOACTIVATE,
                );
                dbg_dpi("moved", hwnd, target_dpi, cross, x, y, width_px, height_px);
            } else {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    width_px,
                    height_px,
                    SWP_NOACTIVATE,
                );
                ShowWindow(hwnd, SW_SHOW);
            }
            // Self-heal: now that the window is visible, `GetDpiForWindow`
            // reflects its real DPI. Re-apply the exact geometry so any
            // position drift from the system-suggested rect in
            // `WM_DPICHANGED` is corrected and the client area is exactly
            // on-design on this monitor.
            apply_exact(hwnd, width, height);
            dbg_dpi("after", hwnd, target_dpi, cross, 0, 0, 0, 0);
            focus_for_keyboard(hwnd);
            crate::metrics::value(
                "launcher_monitor",
                target_dpi as u64,
                serde_json::json!({
                    "crossMonitor": cross,
                    "widthPx": width_px,
                    "heightPx": height_px,
                }),
            );
            backdrop
        }
    }

    /// Restore keyboard input to the launcher after showing it. This checks
    /// the foreground, active and focused HWNDs independently because Windows
    /// can make a popup visible without completing all three transitions.
    pub fn focus(window: &Window) -> bool {
        let Some(hwnd) = hwnd(window) else {
            return false;
        };
        let focused = unsafe { focus_for_keyboard(hwnd) };
        if !focused {
            // GPUI's own activation path is the last fallback. It also clears
            // its stale modifier state when the resulting WM_ACTIVATE arrives.
            window.activate_window();
        }
        focused
    }

    /// Average relative luminance (Rec. 709, 0..1) of the desktop region within
    /// the given physical rect, sampled as a coarse grid of pixels on the
    /// screen DC. The adaptive scrim uses this to raise its opacity over a
    /// bright backdrop (a white document behind the bar), where the frosted
    /// composite would otherwise go light and wash out the white query text.
    /// Returns `None` when the rect or screen DC is unavailable.
    fn sample_backdrop_brightness(left: i32, top: i32, width: i32, height: i32) -> Option<f32> {
        if width <= 0 || height <= 0 {
            return None;
        }
        // GetPixel on the screen DC performs one synchronous display readback
        // per call (measured ~30 ms each on some drivers), which turns a
        // 72-sample grid into a multi-second summon. Instead, copy the launcher
        // region into a memory bitmap with a single BitBlt and sample that
        // in-memory copy: one readback total, and GetPixel on a memory DC reads
        // plain pixels with no round-trip to the display.
        let screen_dc = unsafe { GetDC(std::ptr::null_mut()) };
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
        if mem_dc.is_null() {
            unsafe { ReleaseDC(std::ptr::null_mut(), screen_dc) };
            return None;
        }
        let bitmap = unsafe { CreateCompatibleBitmap(screen_dc, width, height) };
        if bitmap.is_null() {
            unsafe {
                DeleteDC(mem_dc);
                ReleaseDC(std::ptr::null_mut(), screen_dc);
            }
            return None;
        }
        let previous = unsafe { SelectObject(mem_dc, bitmap) };
        let copied = unsafe { BitBlt(mem_dc, 0, 0, width, height, screen_dc, left, top, SRCCOPY) };
        // 12x6 grid (72 samples): cheap, and averages out text lines or a
        // busy window behind the bar without missing a mostly-white page.
        const COLS: i32 = 12;
        const ROWS: i32 = 6;
        let mut luminance = 0.0f64;
        let mut samples = 0u32;
        if copied != 0 {
            for col in 0..COLS {
                for row in 0..ROWS {
                    let x = left + (width * (2 * col + 1)) / (2 * COLS);
                    let y = top + (height * (2 * row + 1)) / (2 * ROWS);
                    let color = unsafe { GetPixel(mem_dc, x - left, y - top) };
                    // CLR_INVALID (0xFFFFFFFF): the sample fell outside the DC,
                    // e.g. over a monitor not covered by the virtual-screen DC.
                    if color == u32::MAX {
                        continue;
                    }
                    let r = color & 0xFF;
                    let g = (color >> 8) & 0xFF;
                    let b = (color >> 16) & 0xFF;
                    luminance += crate::theme::relative_luminance(r | (g << 8) | (b << 16)) as f64;
                    samples += 1;
                }
            }
        }
        unsafe {
            SelectObject(mem_dc, previous);
            DeleteObject(bitmap);
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
        }
        (samples > 0).then(|| (luminance / samples as f64) as f32)
    }

    /// Force the native titlebar to render dark regardless of the OS theme.
    /// GPUI derives `DWMWA_USE_IMMERSIVE_DARK_MODE` from the system appearance
    /// at window creation (light mode => light titlebar); re-applying the
    /// attribute pins the window to the app's dark look, so the settings
    /// window keeps a black titlebar even when Windows is in light mode.
    pub fn force_dark_titlebar(window: &Window) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        unsafe {
            use windows_sys::Win32::Graphics::Dwm::{
                DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
            };
            let enabled: i32 = 1;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                &enabled as *const _ as *const _,
                std::mem::size_of_val(&enabled) as u32,
            );
        }
    }

    /// Windows 11 22H2 introduced `DWMWA_SYSTEMBACKDROP_TYPE`, which GPUI uses
    /// for native Mica windows. Older systems keep the opaque dark fallback.
    pub fn supports_mica() -> bool {
        #[repr(C)]
        struct OsVersionInfo {
            size: u32,
            major: u32,
            minor: u32,
            build: u32,
            platform: u32,
            service_pack: [u16; 128],
        }

        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn RtlGetVersion(info: *mut OsVersionInfo) -> i32;
        }

        let mut info = OsVersionInfo {
            size: std::mem::size_of::<OsVersionInfo>() as u32,
            major: 0,
            minor: 0,
            build: 0,
            platform: 0,
            service_pack: [0; 128],
        };
        let status = unsafe { RtlGetVersion(&mut info) };
        status >= 0 && info.major >= 10 && info.build >= 22621
    }

    /// Convert a desired logical client size into the physical window size
    /// including the native non-client frame. The launcher is borderless, but
    /// Windows still frames WS_POPUP windows with a few device pixels; if they
    /// are not added, the client area ends up shorter than requested and the
    /// flex column clips the drop-down's last row.
    ///
    /// `dpi` is the scale to size for explicitly: `resize` sizes in place
    /// (the window's own DPI), while `launcher_rect_for_cursor` sizes for the
    /// *target* monitor before the window moves there, so a cross-DPI move
    /// lands at the right physical size.
    unsafe fn client_to_window_px(hwnd: HWND, width: f32, height: f32, dpi: u32) -> (i32, i32) {
        let dpi = dpi.max(96);
        let scale = dpi as f32 / 96.0;
        let mut window_rect: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
        let mut client_rect: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut window_rect);
        GetClientRect(hwnd, &mut client_rect);
        let border_x = (window_rect.right - window_rect.left) - client_rect.right;
        let border_y = (window_rect.bottom - window_rect.top) - client_rect.bottom;
        (
            (width * scale).round() as i32 + border_x,
            (height * scale).round() as i32 + border_y,
        )
    }

    /// Resize the launcher in place so its client area is exactly `width` ×
    /// `height` logical px. GPUI's own `Window::resize` derives the outer rect
    /// from border offsets captured at window creation; the launcher's
    /// subclass strips the non-client frame (see [`install_launcher_chrome`]),
    /// so those stale offsets would overshoot every resize.
    pub fn set_launcher_client_size(window: &Window, width: f32, height: f32) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        unsafe {
            let dpi = GetDpiForWindow(hwnd).max(96);
            let (width, height) = client_to_window_px(hwnd, width, height, dpi);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                width,
                height,
                SWP_NOMOVE | SWP_NOACTIVATE,
            );
        }
    }

    /// Compute where the launcher should sit on `monitor`: sized for `height`
    /// logical px at that monitor's DPI (borders included) and placed by
    /// [`place`]. Returns `(x, y, width_px, height_px, dpi)`.
    ///
    /// `GetDpiForWindow` is read only as a fallback: before a cross-monitor
    /// move the window still sits on the monitor it was last shown on, so on
    /// mixed-DPI setups it would size the bar for the wrong scale — read the
    /// *target* monitor's DPI instead.
    unsafe fn launcher_rect(
        hwnd: HWND,
        width: f32,
        height: f32,
        monitor: HMONITOR,
    ) -> (i32, i32, i32, i32, u32) {
        let mut dpi_x: u32 = 0;
        let mut dpi_y: u32 = 0;
        let dpi = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) >= 0
            && dpi_x > 0
            && dpi_y > 0
        {
            dpi_x.max(dpi_y)
        } else {
            GetDpiForWindow(hwnd)
        }
        .max(96);
        let work = work_area(monitor);
        let (width, height_px) =
            fit_to_work_area(work, client_to_window_px(hwnd, width, height, dpi));
        let (x, y) = place(work, width, height_px);
        (x, y, width, height_px, dpi)
    }

    /// Work area of `monitor`: the part of it not covered by the taskbar.
    unsafe fn work_area(monitor: HMONITOR) -> Rect {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut info);
        Rect {
            left: info.rcWork.left,
            top: info.rcWork.top,
            right: info.rcWork.right,
            bottom: info.rcWork.bottom,
        }
    }

    /// Center the launcher horizontally and place it in the upper third of the
    /// monitor's work area.
    fn place(work: Rect, width: i32, height_px: i32) -> (i32, i32) {
        (
            work.left + ((work.right - work.left) - width) / 2,
            work.top + ((work.bottom - work.top) - height_px) / 3,
        )
    }

    /// Keep the native launcher inside the target work area even when its
    /// logical width at the target scale is wider or taller than a small or
    /// unusually scaled display.
    fn fit_to_work_area(work: Rect, (width, height): (i32, i32)) -> (i32, i32) {
        (
            width.min(work.right - work.left).max(1),
            height.min(work.bottom - work.top).max(1),
        )
    }

    /// Re-apply the launcher's exact geometry on the monitor it currently sits
    /// on, using the window's own DPI. Called after `ShowWindow`, when
    /// `GetDpiForWindow` is truthful: it self-heals any position drift or size
    /// rounding introduced by the system-suggested rect in `WM_DPICHANGED`.
    unsafe fn apply_exact(hwnd: HWND, width: f32, height: f32) {
        let dpi = GetDpiForWindow(hwnd).max(96);
        let (width, height_px) = client_to_window_px(hwnd, width, height, dpi);

        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let work = work_area(monitor);
        let (width, height_px) = fit_to_work_area(work, (width, height_px));
        let (x, y) = place(work, width, height_px);

        SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height_px, SWP_NOACTIVATE);
        // Creation-time application does not survive window setup (see the
        // helper's comment), so re-apply on every summon.
        apply_launcher_material(hwnd);
    }

    /// Append a one-line snapshot of the summon-time DPI state to
    /// `%TEMP%\steward-dpi.log` while the `STEWARD_DBG_DPI` env var is set (a
    /// no-op otherwise). Used to diagnose cross-monitor sizing on mixed-DPI
    /// setups. `dpi`/`cross` are the caller's expected target dpi and
    /// cross-monitor flag; `set_x`..`set_h` the rect about to be applied.
    #[allow(clippy::too_many_arguments)]
    fn dbg_dpi(
        tag: &str,
        hwnd: HWND,
        dpi: u32,
        cross: bool,
        set_x: i32,
        set_y: i32,
        set_w: i32,
        set_h: i32,
    ) {
        if std::env::var_os("STEWARD_DBG_DPI").is_none() {
            return;
        }
        unsafe {
            let mut cursor: POINT = std::mem::zeroed();
            let cursor_ok = GetCursorPos(&mut cursor) != 0;
            let mut window_rect: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
            let rect_ok = GetWindowRect(hwnd, &mut window_rect) != 0;
            let mut client_rect: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
            let client_ok = GetClientRect(hwnd, &mut client_rect) != 0;
            let line = format!(
                "{tag} cursor=({},{},ok={}) target_dpi={} cross={} win_dpi={} window=({},{},{},{},ok={}) client=({},{},ok={}) set=({},{},{},{})\n",
                cursor.x,
                cursor.y,
                cursor_ok,
                dpi,
                cross,
                GetDpiForWindow(hwnd),
                window_rect.left,
                window_rect.top,
                window_rect.right,
                window_rect.bottom,
                rect_ok,
                client_rect.right,
                client_rect.bottom,
                client_ok,
                set_x,
                set_y,
                set_w,
                set_h,
            );
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(std::env::temp_dir().join("steward-dpi.log"))
                .and_then(|mut f| {
                    use std::io::Write;
                    f.write_all(line.as_bytes())
                });
        }
    }

    /// Windows restricts `SetForegroundWindow`. Try the direct call first and
    /// only attach the previous foreground thread's input queue as a fallback.
    /// SetActiveWindow and SetFocus complete the Win32 side of keyboard focus;
    /// changing NSH's FocusHandle alone cannot recover a missing HWND focus.
    unsafe fn focus_for_keyboard(hwnd: HWND) -> bool {
        if focus_attempt(hwnd) {
            return true;
        }

        let current_thread = GetCurrentThreadId();
        let target_thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        let foreground = GetForegroundWindow();
        let foreground_thread = GetWindowThreadProcessId(foreground, std::ptr::null_mut());

        let attached_target = current_thread != target_thread
            && target_thread != 0
            && AttachThreadInput(current_thread, target_thread, 1) != 0;
        let attached_foreground = current_thread != foreground_thread
            && foreground_thread != target_thread
            && foreground_thread != 0
            && AttachThreadInput(current_thread, foreground_thread, 1) != 0;

        let focused = focus_attempt(hwnd);

        if attached_foreground {
            AttachThreadInput(current_thread, foreground_thread, 0);
        }
        if attached_target {
            AttachThreadInput(current_thread, target_thread, 0);
        }
        focused && keyboard_focus_is(hwnd)
    }

    unsafe fn focus_attempt(hwnd: HWND) -> bool {
        SetForegroundWindow(hwnd);
        SetActiveWindow(hwnd);
        SetFocus(hwnd);
        keyboard_focus_is(hwnd)
    }

    unsafe fn keyboard_focus_is(hwnd: HWND) -> bool {
        if GetForegroundWindow() != hwnd {
            return false;
        }
        let thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(thread, &mut info) == 0 {
            return GetFocus() == hwnd;
        }
        info.hwndActive == hwnd && info.hwndFocus == hwnd
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A 1920x1080 work area with the taskbar at the bottom.
        fn work() -> Rect {
            Rect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            }
        }

        #[test]
        fn placement_stays_centered_in_the_upper_third() {
            assert_eq!(place(work(), 760, 60), (580, 326));
        }

        #[test]
        fn oversized_launcher_is_fitted_to_the_monitor_work_area() {
            let small = Rect {
                left: -800,
                top: 100,
                right: -200,
                bottom: 500,
            };

            assert_eq!(fit_to_work_area(small, (900, 600)), (600, 400));
            assert_eq!(place(small, 600, 400), (-800, 100));
        }

        #[test]
        fn launcher_header_drag_area_excludes_the_search_input() {
            let width = 760.0;

            assert!(launcher_drag_at(4.0, 4.0, width));
            assert!(launcher_drag_at(4.0, 30.0, width));
            assert!(launcher_drag_at(380.0, 19.0, width));
            assert!(launcher_drag_at(380.0, 48.0, width));
            assert!(launcher_drag_at(748.0, 30.0, width));

            assert!(!launcher_drag_at(12.0, 30.0, width));
            assert!(!launcher_drag_at(380.0, 20.0, width));
            assert!(!launcher_drag_at(380.0, 47.0, width));
            assert!(!launcher_drag_at(747.0, 30.0, width));
            assert!(!launcher_drag_at(380.0, 64.0, width));
        }

        #[test]
        fn plugin_svg_icons_create_native_window_icon_handles() {
            for source in [
                include_str!("../../../packages/plugins/calendar/plugin.json"),
                include_str!("../../../packages/plugins/clipboard-history/plugin.json"),
                include_str!("../../../packages/plugins/git-repos/plugin.json"),
                include_str!("../../../packages/plugins/local-files/plugin.json"),
                include_str!("../../../packages/plugins/network-check/plugin.json"),
                include_str!("../../../packages/plugins/secret-notes/plugin.json"),
            ] {
                let manifest: serde_json::Value = serde_json::from_str(source).unwrap();
                let svg = manifest["icon"].as_str().unwrap();
                let icon = WindowIcon::from_svg_sizes(svg, 16, 32)
                    .unwrap_or_else(|| panic!("{} icon should create handles", manifest["id"]));
                assert!(!icon.small.is_null());
                assert!(!icon.large.is_null());
            }

            let fallback = WindowIcon::from_svg_sizes(crate::icons::PLUGIN, 16, 32)
                .expect("fallback plugin icon should create native handles");
            assert!(!fallback.small.is_null());
            assert!(!fallback.large.is_null());
            assert!(WindowIcon::from_svg_sizes("<svg", 16, 32).is_none());
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub use stub::*;

#[cfg(not(target_os = "windows"))]
mod stub {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use gpui::Window;
    use tokio::sync::oneshot;

    static WINDOW_VISIBLE: AtomicBool = AtomicBool::new(true);

    #[derive(Clone, Copy, Debug)]
    pub struct WindowTarget;

    pub struct WindowIcon;

    impl WindowIcon {
        pub fn from_svg(_window: &Window, _svg: &str) -> Option<Self> {
            None
        }

        pub fn apply(&self, _window: &Window) {}
    }

    pub fn capture(_window: &Window) -> Option<WindowTarget> {
        Some(WindowTarget)
    }

    pub fn is_visible(_window: &Window) -> bool {
        WINDOW_VISIBLE.load(Ordering::Relaxed)
    }

    pub fn is_target_visible(_target: WindowTarget) -> bool {
        WINDOW_VISIBLE.load(Ordering::Relaxed)
    }

    pub fn hide(_window: &Window) {
        WINDOW_VISIBLE.store(false, Ordering::Relaxed);
    }

    pub fn hide_target(_target: WindowTarget) {
        WINDOW_VISIBLE.store(false, Ordering::Relaxed);
    }

    /// Off-screen first-frame warmup is a Windows swapchain workaround; other
    /// platforms present hidden windows without flashing.
    pub fn warm_up_target(_target: WindowTarget) {}

    pub fn show(window: &Window, width: f32, height: f32) -> Option<f32> {
        show_target(capture(window)?, width, height)
    }

    pub fn show_normal(_window: &Window) {}

    pub fn show_target(_target: WindowTarget, _width: f32, _height: f32) -> Option<f32> {
        WINDOW_VISIBLE.store(true, Ordering::Relaxed);
        None
    }

    /// Native titlebar dark-mode forcing is Windows-only; other platforms
    /// already follow the app theme.
    pub fn force_dark_titlebar(_window: &Window) {}

    /// Non-Windows launchers keep their frame, so GPUI's resize is exact.
    pub fn set_launcher_client_size(window: &mut Window, width: f32, height: f32) {
        window.resize(gpui::size(gpui::px(width), gpui::px(height)));
    }

    pub fn supports_mica() -> bool {
        false
    }

    /// Other platforms use GPUI's generic picker.
    pub fn pick_plugin_package(
        _window: &Window,
        cx: &mut gpui::App,
        files: bool,
        _title: String,
    ) -> oneshot::Receiver<anyhow::Result<Option<PathBuf>>> {
        use gpui::PathPromptOptions;

        let (sender, receiver) = oneshot::channel();
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories: !files,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |_| {
            let selected = selected
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("the system picker closed unexpectedly")))
                .and_then(|paths| Ok(paths.into_iter().next()));
            let _ = sender.send(selected);
        })
        .detach();
        receiver
    }

    pub fn focus(_window: &Window) -> bool {
        false
    }
}
