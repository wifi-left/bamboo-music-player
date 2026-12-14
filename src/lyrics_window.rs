//! Standalone "immersive" lyrics window.
//!
//! Custom-drawn borderless top-level window: brand and window buttons in the
//! top bar, cover/track info on the left, the shared scrollable lyric control
//! in the right column, and progress + transport in the footer (see
//! [`crate::lyrics_screen`] for layout and painting). F11 toggles borderless
//! fullscreen; in windowed mode the top bar drags the window and the thin
//! border resizes it.
//!
//! The player keeps syncing it from the shared [`crate::app::App`] snapshot.
//! Clicking a line or the progress bar posts seek requests to the player; the
//! transport buttons post [`WM_APP_LYRICS_ACTION`]. Closing the window posts
//! [`WM_APP_LYRICS_CLOSED`] so the player clears its handle and remembers the
//! mode/geometry.

use std::cell::Cell;
use std::mem::size_of;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HDC, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GWL_STYLE, GetWindowPlacement, GetWindowRect, HTCAPTION,
    HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindowVisible, MINMAXINFO, PostMessageW, SW_HIDE,
    SW_SHOW, SW_SHOWMAXIMIZED, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW,
    SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOWPLACEMENT, WM_APP, WM_CAPTURECHANGED, WM_DPICHANGED,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_PAINT, WM_SIZE, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};
use bamboo_native_ui::backend::Renderer;
use bamboo_native_ui::{Host, PaintCtx, WindowBuilder, WindowHandle};
use tracing::warn;

use crate::app::App;
use crate::lyrics_screen::{Action, Screen};
use crate::lyrics_view::{LyricsChild, WM_APP_LYRIC_MENU, WM_APP_LYRIC_SEEK};

/// Posted to the player window when the user closes the standalone window.
pub const WM_APP_LYRICS_CLOSED: u32 = WM_APP + 4;
/// Posted to the player window after a resize/DPI/mode change so it syncs the
/// floating child immediately (no full tick needed).
pub const WM_APP_LYRICS_SYNC: u32 = WM_APP + 5;
/// Posted to the player window when the footer transport is used.
pub const WM_APP_LYRICS_ACTION: u32 = WM_APP + 6;
pub const LYRICS_ACTION_PREV: usize = 1;
pub const LYRICS_ACTION_PLAY_PAUSE: usize = 2;
pub const LYRICS_ACTION_NEXT: usize = 3;

const DEFAULT_WIDTH: f32 = 900.0;
const DEFAULT_HEIGHT: f32 = 620.0;
const MIN_WIDTH: f32 = 640.0;
const MIN_HEIGHT: f32 = 420.0;
const VK_ESCAPE: u16 = 0x1B;
const VK_F11: u16 = 0x7A;

/// Window-level state, stored in the top-level window's user data.
struct WindowState {
    main: HWND,
    child: HWND,
    windowed: bool,
    /// Windowed mode was maximized (native title-bar maximize), restored the
    /// next time the window opens and after leaving F11 fullscreen.
    maximized: bool,
    /// Normal (restored) placement used when leaving fullscreen or un-maximizing.
    saved: RECT,
    screen: Screen,
}

pub struct LyricsWindow {
    hwnd: HWND,
    child: LyricsChild,
}

impl LyricsWindow {
    pub(crate) fn adopt(hwnd: HWND, child: HWND) -> Self {
        Self {
            hwnd,
            child: LyricsChild::adopt(child),
        }
    }

    pub fn is_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() && !IsIconic(self.hwnd).as_bool() }
    }

    /// Whether the window currently uses the windowed frame instead of
    /// borderless fullscreen. Stored in the session so the mode survives a
    /// restart.
    pub fn is_windowed(&self) -> bool {
        window_state(self.hwnd)
            .map(|state| state.windowed)
            .unwrap_or(true)
    }

    /// Whether the windowed frame is maximized. While F11 fullscreen is active
    /// the flag is kept for the window the user returns to.
    pub fn is_maximized(&self) -> bool {
        window_state(self.hwnd).is_some_and(|state| state.maximized)
    }

    /// Push the current snapshot into the shell and the lyric child.
    pub fn sync(&mut self, app: &App) {
        let Some(state) = window_state_mut(self.hwnd) else {
            return;
        };
        let windowed = state.windowed;
        state
            .screen
            .update(self.hwnd, state.child, app, windowed);
        self.child.update_floating(app);
    }

    /// Show the window and do a first sync.
    pub fn show(&mut self, app: &App) {
        self.sync(app);
        let maximized = window_state(self.hwnd)
            .is_some_and(|state| state.windowed && state.maximized);
        unsafe {
            let _ = ShowWindow(
                self.hwnd,
                if maximized {
                    SW_SHOWMAXIMIZED
                } else {
                    SW_SHOW
                },
            );
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.sync(app);
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// Exclude the standalone window from screen capture when the setting is
    /// on. Applied live because the user can toggle it from the settings page.
    pub fn apply_capture_protection(&self, enabled: bool) {
        let _ = unsafe {
            SetWindowDisplayAffinity(
                self.hwnd,
                if enabled { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE },
            )
        };
    }

    /// Outer position and size in DIPs, stored in the session on close. In
    /// fullscreen this returns the remembered windowed placement.
    pub fn geometry(&self, dpi: f32) -> (Option<(f32, f32)>, Option<(f32, f32)>) {
        let mut current = RECT::default();
        let rect = match window_state(self.hwnd) {
            Some(state) if !state.windowed => state.saved,
            Some(state) if state.maximized => {
                // While maximized `GetWindowRect` reports the maximized frame;
                // the normal position is what restore-down should return to.
                let mut placement = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                if unsafe { GetWindowPlacement(self.hwnd, &mut placement) }.is_err() {
                    return (None, None);
                }
                placement.rcNormalPosition
            }
            _ => {
                if unsafe { GetWindowRect(self.hwnd, &mut current) }.is_err() {
                    return (None, None);
                }
                current
            }
        };
        let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
        (
            Some((rect.left as f32 / scale, rect.top as f32 / scale)),
            Some((
                (rect.right - rect.left) as f32 / scale,
                (rect.bottom - rect.top) as f32 / scale,
            )),
        )
    }
}

pub(crate) fn window_builder(
    main: HWND,
    pos: Option<(f32, f32)>,
    size: Option<(f32, f32)>,
    dpi: f32,
    windowed: bool,
    maximized: bool,
    created: Rc<Cell<Option<(isize, isize)>>>,
) -> WindowBuilder {
    let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
    let width = (size.map(|value| value.0).unwrap_or(DEFAULT_WIDTH) * scale)
        .round()
        .max(MIN_WIDTH * scale) as i32;
    let height = (size.map(|value| value.1).unwrap_or(DEFAULT_HEIGHT) * scale)
        .round()
        .max(MIN_HEIGHT * scale) as i32;
    let placement = pos.map(|(left, top)| {
        (
            (left * scale).round() as i32,
            (top * scale).round() as i32,
        )
    });
    let host = LyricsHost {
        main,
        placement,
        width,
        height,
        windowed,
        maximized,
        created,
        hwnd: None,
    };
    WindowBuilder::new(host)
        .title("Bamboo 歌词")
        .size(DEFAULT_WIDTH, DEFAULT_HEIGHT)
        .min_size(MIN_WIDTH, MIN_HEIGHT)
        .icon_resource(1)
        .app_window(true)
        .resizable(true)
        .maximizable(true)
        .minimizable(true)
        .renderer(Renderer::Gdi)
        .start_visible(false)
        .system_drop_target(false)
}

struct LyricsHost {
    main: HWND,
    placement: Option<(i32, i32)>,
    width: i32,
    height: i32,
    windowed: bool,
    maximized: bool,
    created: Rc<Cell<Option<(isize, isize)>>>,
    hwnd: Option<HWND>,
}

fn crate_handles_lyrics_message(message: u32) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_ACTIVATE, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_MOVE, WM_NCCREATE, WM_NCDESTROY,
        WM_SETFOCUS, WM_SETCURSOR, WM_SHOWWINDOW, WM_SYSCOMMAND, WM_WINDOWPOSCHANGED,
    };
    matches!(
        message,
        WM_NCCREATE
            | WM_NCDESTROY
            | WM_CREATE
            | WM_PAINT
            | WM_ERASEBKGND
            | WM_SIZE
            | WM_DPICHANGED
            | WM_SHOWWINDOW
            | WM_ACTIVATE
            | WM_WINDOWPOSCHANGED
            | WM_MOVE
            | WM_GETMINMAXINFO
            | WM_CLOSE
            | WM_DESTROY
            | WM_SYSCOMMAND
            | WM_SETFOCUS
            | WM_KILLFOCUS
            | WM_SETCURSOR
    )
}

impl Host for LyricsHost {
    fn paint(&mut self, ctx: &mut PaintCtx<'_>) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let Some(raw_dc) = ctx.canvas.raw_gdi_dc() else {
            return;
        };
        let scale = ctx.scale();
        let mut bounds: Option<(i32, i32, i32, i32)> = None;
        for rect in ctx.dirty {
            let left = (rect.left * scale).floor() as i32;
            let top = (rect.top * scale).floor() as i32;
            let right = (rect.right * scale).ceil() as i32;
            let bottom = (rect.bottom * scale).ceil() as i32;
            bounds = Some(match bounds {
                Some((bl, bt, br, bb)) => {
                    (bl.min(left), bt.min(top), br.max(right), bb.max(bottom))
                }
                None => (left, top, right, bottom),
            });
        }
        let paint = match bounds {
            Some((left, top, right, bottom)) => RECT {
                left,
                top,
                right,
                bottom,
            },
            None => RECT {
                left: 0,
                top: 0,
                right: (ctx.size.width * scale).ceil() as i32,
                bottom: (ctx.size.height * scale).ceil() as i32,
            },
        };
        if let Some(state) = window_state_mut(hwnd) {
            state
                .screen
                .paint(hwnd, HDC(raw_dc as *mut _), paint);
        }
    }

    fn message_hook(
        &mut self,
        message: u32,
        wparam: usize,
        lparam: isize,
        window: &mut WindowHandle<'_>,
    ) -> Option<isize> {
        if crate_handles_lyrics_message(message) {
            return None;
        }
        let hwnd = HWND(window.hwnd() as *mut _);
        Some(unsafe { legacy_window_proc(hwnd, message, WPARAM(wparam), LPARAM(lparam)) }.0)
    }

    fn started(&mut self, window: &mut WindowHandle<'_>) {
        let raw = window.hwnd();
        let hwnd = HWND(raw as *mut _);
        self.hwnd = Some(hwnd);
        if let Some((x, y)) = self.placement {
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    x,
                    y,
                    self.width,
                    self.height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        } else {
            let mut rect = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    self.width,
                    self.height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        }
        let child = match LyricsChild::new(hwnd) {
            Ok(child) => child,
            Err(err) => {
                warn!(?err, "standalone lyrics child unavailable");
                window.quit(1);
                return;
            }
        };
        let screen = match Screen::new() {
            Ok(screen) => screen,
            Err(err) => {
                warn!(?err, "standalone lyrics screen unavailable");
                window.quit(1);
                return;
            }
        };
        let mut saved = RECT::default();
        let _ = unsafe { GetWindowRect(hwnd, &mut saved) };
        let state = Box::new(WindowState {
            main: self.main,
            child: child.hwnd(),
            windowed: self.windowed,
            maximized: self.windowed && self.maximized,
            saved,
            screen,
        });
        WINDOW_HWND.store(raw, Ordering::Relaxed);
        WINDOW_STATE.store(Box::into_raw(state) as isize, Ordering::Relaxed);
        if !self.windowed {
            enter_fullscreen(hwnd);
            if let Some(state) = window_state_mut(hwnd) {
                state.maximized = self.maximized;
            }
        }
        self.created.set(Some((raw, child.hwnd().0 as isize)));
    }

    fn resize(
        &mut self,
        _size: bamboo_native_ui::Size,
        _dpi: f32,
        window: &mut WindowHandle<'_>,
    ) {
        let hwnd = HWND(window.hwnd() as *mut _);
        if let Some(state) = window_state_mut(hwnd) {
            state.screen.resize(hwnd, state.child);
            notify_main(hwnd);
        }
    }

    fn dpi_changed(&mut self, _dpi: f32, window: &mut WindowHandle<'_>) {
        let hwnd = HWND(window.hwnd() as *mut _);
        notify_main(hwnd);
    }

    fn close_requested(
        &mut self,
        _reason: bamboo_native_ui::CloseReason,
        window: &mut WindowHandle<'_>,
    ) -> bool {
        let hwnd = HWND(window.hwnd() as *mut _);
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        if let Some(state) = window_state(hwnd) {
            unsafe {
                let _ =
                    PostMessageW(Some(state.main), WM_APP_LYRICS_CLOSED, WPARAM(0), LPARAM(0));
            }
        }
        false
    }

    fn destroy(&mut self) {
        let Some(hwnd) = self.hwnd.take() else {
            return;
        };
        let key = hwnd.0 as isize;
        if WINDOW_HWND.load(Ordering::Relaxed) == key {
            WINDOW_HWND.store(0, Ordering::Relaxed);
            let pointer = WINDOW_STATE.swap(0, Ordering::Relaxed) as *mut WindowState;
            if !pointer.is_null() {
                unsafe { drop(Box::from_raw(pointer)) };
            }
        }
    }
}

impl Drop for LyricsWindow {
    fn drop(&mut self) {
        // Owned by the player window; destroying it also destroys the child.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

static WINDOW_HWND: AtomicIsize = AtomicIsize::new(0);
static WINDOW_STATE: AtomicIsize = AtomicIsize::new(0);

fn window_state(hwnd: HWND) -> Option<&'static WindowState> {
    if hwnd.0 as isize != WINDOW_HWND.load(Ordering::Relaxed) {
        return None;
    }
    let pointer = WINDOW_STATE.load(Ordering::Relaxed) as *const WindowState;
    unsafe { pointer.as_ref() }
}

fn window_state_mut(hwnd: HWND) -> Option<&'static mut WindowState> {
    if hwnd.0 as isize != WINDOW_HWND.load(Ordering::Relaxed) {
        return None;
    }
    let pointer = WINDOW_STATE.load(Ordering::Relaxed) as *mut WindowState;
    unsafe { pointer.as_mut() }
}

/// Borderless fullscreen on the monitor that currently contains the window.
fn enter_fullscreen(hwnd: HWND) {
    unsafe {
        // Remember the windowed frame. `rcNormalPosition` is the pre-maximize
        // rectangle, so leaving fullscreen can restore the maximized state and
        // still un-maximize to the right size.
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut placement).is_ok()
            && let Some(state) = window_state_mut(hwnd)
        {
            state.saved = placement.rcNormalPosition;
            state.maximized = placement.showCmd == SW_SHOWMAXIMIZED.0 as u32;
        }
        SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize);
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                info.rcMonitor.left,
                info.rcMonitor.top,
                info.rcMonitor.right - info.rcMonitor.left,
                info.rcMonitor.bottom - info.rcMonitor.top,
                SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
        }
        if let Some(state) = window_state_mut(hwnd) {
            state.windowed = false;
        }
    }
}

/// Restore the native frame and remembered placement.
fn exit_fullscreen(hwnd: HWND) {
    unsafe {
        let saved = window_state(hwnd)
            .map(|state| state.saved)
            .unwrap_or_default();
        let maximized = window_state(hwnd).is_some_and(|state| state.maximized);
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            (WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE).0 as isize,
        );
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_NOTOPMOST),
            saved.left,
            saved.top,
            (saved.right - saved.left).max(1),
            (saved.bottom - saved.top).max(1),
            SWP_FRAMECHANGED | SWP_NOACTIVATE,
        );
        if let Some(state) = window_state_mut(hwnd) {
            state.windowed = true;
        }
        if maximized {
            let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
        }
    }
}

fn toggle_fullscreen(hwnd: HWND) {
    let windowed = window_state(hwnd)
        .map(|state| state.windowed)
        .unwrap_or(true);
    if windowed {
        enter_fullscreen(hwnd);
    } else {
        exit_fullscreen(hwnd);
    }
    // Re-layout, refresh the fullscreen glyph and let the child resize.
    notify_main(hwnd);
}

/// Ask the player for a sync (data, DPI or mode changes).
fn notify_main(hwnd: HWND) {
    if let Some(state) = window_state(hwnd) {
        unsafe {
            let _ = PostMessageW(Some(state.main), WM_APP_LYRICS_SYNC, WPARAM(0), LPARAM(0));
        }
    }
}

fn post_action(hwnd: HWND, action: usize) {
    if let Some(state) = window_state(hwnd) {
        unsafe {
            let _ = PostMessageW(
                Some(state.main),
                WM_APP_LYRICS_ACTION,
                WPARAM(action),
                LPARAM(0),
            );
        }
    }
}

fn perform(hwnd: HWND, action: Action) {
    match action {
        Action::Close => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            if let Some(state) = window_state(hwnd) {
                unsafe {
                    let _ =
                        PostMessageW(Some(state.main), WM_APP_LYRICS_CLOSED, WPARAM(0), LPARAM(0));
                }
            }
        }
        Action::Fullscreen => toggle_fullscreen(hwnd),
        Action::Prev => post_action(hwnd, LYRICS_ACTION_PREV),
        Action::PlayPause => post_action(hwnd, LYRICS_ACTION_PLAY_PAUSE),
        Action::Next => post_action(hwnd, LYRICS_ACTION_NEXT),
        Action::Seek(ms) => {
            if let Some(state) = window_state(hwnd) {
                unsafe {
                    let _ = PostMessageW(
                        Some(state.main),
                        WM_APP_LYRIC_SEEK,
                        WPARAM(ms as usize),
                        LPARAM(0),
                    );
                }
            }
        }
        Action::Caption => unsafe {
            let _ = ReleaseCapture();
            SendMessageW(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::WM_NCLBUTTONDOWN,
                Some(WPARAM(HTCAPTION as usize)),
                Some(LPARAM(0)),
            );
        },
    }
}

fn point(lparam: LPARAM, scale: f32) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    (x / scale, y / scale)
}

fn track_mouse_leave(hwnd: HWND) {
    let mut event = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    let _ = unsafe { TrackMouseEvent(&mut event) };
}

unsafe extern "system" fn legacy_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let _ = unsafe { windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps) };
            if let Some(state) = window_state_mut(hwnd) {
                state.screen.paint(hwnd, ps.hdc, ps.rcPaint);
            }
            let _ = unsafe { windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_GETOBJECT => {
            if lparam.0 as i32 == crate::accessibility::root_object_id() {
                let mut rect = RECT::default();
                let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
                let full = windows::Win32::UI::Accessibility::UiaRect {
                    left: rect.left as f64,
                    top: rect.top as f64,
                    width: (rect.right - rect.left) as f64,
                    height: (rect.bottom - rect.top) as f64,
                };
                let mut elements = Vec::new();
                let mut main = None;
                if let Some(state) = window_state(hwnd) {
                    elements = state.screen.uia_elements(hwnd);
                    main = Some(state.main);
                }
                if let Some(main) = main
                    && let Some(app) = unsafe { crate::state_mut(main) }
                {
                    let snapshot = app.app.core.snapshot();
                    let mut current = String::new();
                    if let Some(lyrics) = snapshot.lyrics {
                        let position_ms = (snapshot.position_secs * 1000.0).max(0.0) as u64;
                        for line in &lyrics.lines {
                            if line.start_ms <= position_ms {
                                current = line.text.clone();
                                if let Some(translation) = line.translation.as_deref()
                                    && !translation.trim().is_empty()
                                {
                                    current.push('\n');
                                    current.push_str(translation);
                                }
                            } else {
                                break;
                            }
                        }
                    }
                    if !current.trim().is_empty() {
                        elements.push(crate::accessibility::UiElement::text(current, full));
                    }
                }
                let provider = crate::accessibility::publish(hwnd, elements);
                return crate::accessibility::return_published(hwnd, wparam, lparam, &provider);
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        crate::accessibility::WM_APP_UIA_RANGE => {
            if wparam.0 == 2
                && let Some(state) = window_state(hwnd)
            {
                let seconds = f64::from_bits(lparam.0 as u64).max(0.0);
                let milliseconds = (seconds * 1000.0).round() as usize;
                let _ = unsafe {
                    PostMessageW(
                        Some(state.main),
                        WM_APP_LYRIC_SEEK,
                        WPARAM(milliseconds),
                        LPARAM(0),
                    )
                };
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            if let Some(state) = window_state_mut(hwnd) {
                state.screen.resize(hwnd, state.child);
                notify_main(hwnd);
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
                let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
                let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize.x = (MIN_WIDTH * scale).round() as i32;
                info.ptMinTrackSize.y = (MIN_HEIGHT * scale).round() as i32;
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            if lparam.0 != 0 {
                let suggested = unsafe { &*(lparam.0 as *const RECT) };
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
            }
            notify_main(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u16;
            if key == VK_F11 {
                toggle_fullscreen(hwnd);
            } else if key == VK_ESCAPE {
                if window_state(hwnd).is_some_and(|state| !state.windowed) {
                    exit_fullscreen(hwnd);
                    notify_main(hwnd);
                }
            } else if let Some(state) = window_state(hwnd) {
                // Space/arrows belong to the player.
                unsafe {
                    let _ = PostMessageW(Some(state.main), WM_KEYDOWN, wparam, lparam);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            track_mouse_leave(hwnd);
            let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
            let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
            let (x, y) = point(lparam, scale);
            if let Some(state) = window_state_mut(hwnd)
                && let Some(action) = state.screen.on_move(hwnd, x, y)
            {
                perform(hwnd, action);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Some(state) = window_state_mut(hwnd) {
                state.screen.clear_hover(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
            let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
            let (x, y) = point(lparam, scale);
            let action = window_state_mut(hwnd).and_then(|state| {
                let action = state.screen.on_press(hwnd, x, y);
                if matches!(action, Some(Action::Seek(_))) {
                    unsafe {
                        SetCapture(hwnd);
                    }
                }
                action
            });
            if let Some(action) = action {
                perform(hwnd, action);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
            let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
            let (x, y) = point(lparam, scale);
            let action = window_state_mut(hwnd)
                .and_then(|state| state.screen.on_release(hwnd, x, y));
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some(action) = action {
                perform(hwnd, action);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Some(state) = window_state_mut(hwnd) {
                state.screen.stop_drag();
            }
            LRESULT(0)
        }
        WM_APP_LYRIC_SEEK => {
            if let Some(state) = window_state(hwnd) {
                unsafe {
                    let _ = PostMessageW(Some(state.main), WM_APP_LYRIC_SEEK, wparam, lparam);
                }
            }
            LRESULT(0)
        }
        WM_APP_LYRIC_MENU => {
            // The shared lyric child reports right clicks; the player window
            // owns the menu and the lyrics document.
            if let Some(state) = window_state(hwnd) {
                unsafe {
                    let _ = PostMessageW(Some(state.main), WM_APP_LYRIC_MENU, wparam, lparam);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
