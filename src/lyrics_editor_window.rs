//! Native lyrics editor window.
//!
//! A small MFC-style form: one multi-line `EDIT` holding the LRC document and
//! save/cancel buttons. It is deliberately not self-drawn: IME, selection,
//! clipboard and undo come from the system control, matching the project rule
//! "use a native EDIT, never a hand-painted text editor".
//!
//! The window owns no player state. `new` snapshots the current lyrics into a
//! `LyricsEditor`, `save` writes the edited text and posts the path back to the
//! main window, which reloads it through the normal `Command` path.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};

use bamboo_native_ui::backend::Renderer;
use bamboo_native_ui::{DialogId, DialogResult, FileDialog, Host, MessageDialog, MessageIcon, PaintCtx, WindowBuilder, WindowHandle};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, FillRect, SetBkColor, SetTextColor, FONT_CHARSET,
    FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, HBRUSH, HDC, HFONT, HGDIOBJ,
};
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetParent,
    GetWindowTextLengthW, GetWindowTextW, GWLP_WNDPROC,
    MoveWindow, PostMessageW, SetWindowLongPtrW, SetWindowTextW,
    ShowWindow, SW_SHOW, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_KEYDOWN,
    WM_SETFONT, WS_CHILD, WS_VISIBLE, WS_VSCROLL, WNDPROC,
};
use windows::core::{PCWSTR, w};

use crate::app::App;
use crate::core::lyrics::editor::LyricsEditor;

/// Posted to the player window when the editor is destroyed.
pub const WM_APP_EDITOR_CLOSED: u32 = WM_APP + 9;
/// `lparam` is a boxed `PathBuf` that the player takes ownership of and
/// reloads; 0 means the write failed.
pub const WM_APP_EDITOR_SAVED: u32 = WM_APP + 10;

const ID_EDIT: usize = 1201;
const ID_SAVE: usize = 1202;
const ID_CANCEL: usize = 1203;
const DEFAULT_WIDTH: f32 = 820.0;
const DEFAULT_HEIGHT: f32 = 600.0;
const MIN_WIDTH: f32 = 480.0;
const MIN_HEIGHT: f32 = 320.0;

/// Original EDIT window procedure, subclassed so Ctrl+S / Esc work while the
/// text control has focus (keyboard messages go to the focused child).
static EDIT_ORIG: AtomicIsize = AtomicIsize::new(0);

const C_EDIT_BG: COLORREF = rgb(22, 23, 26);
const C_TEXT: COLORREF = rgb(232, 235, 238);

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

struct EditorState {
    main: HWND,
    edit: HWND,
    save_button: HWND,
    cancel_button: HWND,
    font: HFONT,
    brush: HBRUSH,
    save_path: Option<PathBuf>,
    /// Text used to decide whether closing should ask for confirmation.
    initial: String,
    dirty: bool,
    confirmed_close: bool,
}

pub struct LyricsEditorWindow {
    hwnd: HWND,
}

pub(crate) struct EditorData {
    pub title: String,
    pub text: String,
    pub save_path: Option<PathBuf>,
}

pub(crate) fn data(app: &App) -> EditorData {
    let snapshot = app.core.snapshot();
    let track = snapshot.current;
    let track_key = track.map(|track| track.dedupe_key()).unwrap_or_default();
    let label = track
        .map(|track| track.display_title())
        .unwrap_or_else(|| crate::i18n::tr("无标题").to_string());
    let audio_path = track.and_then(|track| track.source.path().map(|path| path.to_path_buf()));
    let editor = LyricsEditor::from_lyrics(snapshot.lyrics, track_key, label, audio_path);
    let text = editor.to_lrc();
    let save_path = editor.default_save_path();
    let title = if track.is_some() {
        format!("歌词编辑器 · {}", editor.track_label)
    } else {
        "歌词编辑器".to_string()
    };
    EditorData {
        title,
        text,
        save_path,
    }
}

impl LyricsEditorWindow {
    pub(crate) fn adopt(hwnd: HWND) -> Self {
        Self { hwnd }
    }
}

pub(crate) fn window_builder(
    main: HWND,
    data: EditorData,
    created: Rc<Cell<Option<isize>>>,
) -> WindowBuilder {
    let title = data.title.clone();
    let host = EditorHost {
        main,
        data: Some(data),
        created,
        hwnd: None,
    };
    WindowBuilder::new(host)
        .title(title)
        .size(DEFAULT_WIDTH, DEFAULT_HEIGHT)
        .min_size(MIN_WIDTH, MIN_HEIGHT)
        .icon_resource(1)
        .owner(main.0 as isize)
        .resizable(true)
        .maximizable(true)
        .minimizable(true)
        .renderer(Renderer::Gdi)
        .start_visible(false)
        .system_drop_target(false)
}

struct EditorHost {
    main: HWND,
    data: Option<EditorData>,
    created: Rc<Cell<Option<isize>>>,
    hwnd: Option<HWND>,
}

fn crate_handles_editor_message(message: u32) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_ACTIVATE, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
        WM_GETMINMAXINFO, WM_KILLFOCUS, WM_MOVE, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETFOCUS,
        WM_SETCURSOR, WM_SHOWWINDOW, WM_SIZE, WM_SYSCOMMAND, WM_WINDOWPOSCHANGED,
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

impl Host for EditorHost {
    fn paint(&mut self, ctx: &mut PaintCtx<'_>) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let Some(raw_dc) = ctx.canvas.raw_gdi_dc() else {
            return;
        };
        if let Some(state) = state(hwnd) {
            let scale = ctx.scale();
            let rect = RECT {
                left: 0,
                top: 0,
                right: (ctx.size.width * scale).ceil() as i32,
                bottom: (ctx.size.height * scale).ceil() as i32,
            };
            unsafe {
                FillRect(HDC(raw_dc as *mut _), &rect, state.brush);
            }
        }
    }

    fn message_hook(
        &mut self,
        message: u32,
        wparam: usize,
        lparam: isize,
        window: &mut WindowHandle<'_>,
    ) -> Option<isize> {
        if crate_handles_editor_message(message) {
            return None;
        }
        let hwnd = HWND(window.hwnd() as *mut _);
        let result =
            unsafe { legacy_window_proc(hwnd, message, WPARAM(wparam), LPARAM(lparam)) }.0;
        crate::flush_dialog_requests(window);
        Some(result)
    }

    fn started(&mut self, window: &mut WindowHandle<'_>) {
        let raw = window.hwnd();
        let hwnd = HWND(raw as *mut _);
        self.hwnd = Some(hwnd);
        let Some(data) = self.data.take() else {
            return;
        };
        let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
        let dpi = if dpi > 0.0 { dpi } else { 96.0 };
        let scale = dpi / 96.0;
        let font = create_font(dpi);
        let result = (|| -> windows::core::Result<()> {
            let edit = unsafe {
                CreateWindowExW(
                    Default::default(),
                    w!("EDIT"),
                    PCWSTR::null(),
                    WS_CHILD
                        | WS_VISIBLE
                        | WS_VSCROLL
                        | WINDOW_STYLE(0x0004)
                        | WINDOW_STYLE(0x0040)
                        | WINDOW_STYLE(0x1000),
                    0,
                    0,
                    10,
                    10,
                    Some(hwnd),
                    Some(windows::Win32::UI::WindowsAndMessaging::HMENU(
                        ID_EDIT as *mut _,
                    )),
                    None,
                    None,
                )?
            };
            let save_button = unsafe {
                CreateWindowExW(
                    Default::default(),
                    w!("BUTTON"),
                    w!("保存"),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x0001_0000),
                    0,
                    0,
                    10,
                    10,
                    Some(hwnd),
                    Some(windows::Win32::UI::WindowsAndMessaging::HMENU(
                        ID_SAVE as *mut _,
                    )),
                    None,
                    None,
                )?
            };
            let cancel_button = unsafe {
                CreateWindowExW(
                    Default::default(),
                    w!("BUTTON"),
                    w!("取消"),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x0001_0000),
                    0,
                    0,
                    10,
                    10,
                    Some(hwnd),
                    Some(windows::Win32::UI::WindowsAndMessaging::HMENU(
                        ID_CANCEL as *mut _,
                    )),
                    None,
                    None,
                )?
            };
            for control in [edit, save_button, cancel_button] {
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                        control,
                        WM_SETFONT,
                        Some(WPARAM(font.0 as usize)),
                        Some(LPARAM(1)),
                    );
                }
            }
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                    edit,
                    0x00C5,
                    Some(WPARAM(2 * 1024 * 1024)),
                    Some(LPARAM(0)),
                );
            }
            let margin = (8.0 * scale) as u32;
            let packed = margin | (margin << 16);
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                    edit,
                    0x00D3,
                    Some(WPARAM(3)),
                    Some(LPARAM(packed as isize)),
                );
            }
            let _ = unsafe {
                SetWindowTheme(edit, w!("DarkMode_Explorer"), windows::core::PCWSTR::null())
            };
            let original =
                unsafe { SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize) };
            EDIT_ORIG.store(original, Ordering::Relaxed);
            set_edit_text(edit, &data.text);
            let state = Box::new(EditorState {
                main: self.main,
                edit,
                save_button,
                cancel_button,
                font,
                brush: unsafe { CreateSolidBrush(C_EDIT_BG) },
                save_path: data.save_path,
                initial: data.text,
                dirty: false,
                confirmed_close: false,
            });
            EDITOR_HWND.store(raw, Ordering::Relaxed);
            EDITOR_STATE.store(Box::into_raw(state) as isize, Ordering::Relaxed);
            layout(hwnd);
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetFocus(Some(edit));
            }
            self.created.set(Some(raw));
            Ok(())
        })();
        crate::flush_dialog_requests(window);
        if let Err(err) = result {
            tracing::warn!(?err, "lyrics editor window unavailable");
            window.quit(1);
        }
    }

    fn resize(
        &mut self,
        _size: bamboo_native_ui::Size,
        _dpi: f32,
        window: &mut WindowHandle<'_>,
    ) {
        layout(HWND(window.hwnd() as *mut _));
    }

    fn dpi_changed(&mut self, _dpi: f32, window: &mut WindowHandle<'_>) {
        layout(HWND(window.hwnd() as *mut _));
    }

    fn close_requested(
        &mut self,
        _reason: bamboo_native_ui::CloseReason,
        window: &mut WindowHandle<'_>,
    ) -> bool {
        let hwnd = HWND(window.hwnd() as *mut _);
        let (dirty, confirmed, main) = match state(hwnd) {
            Some(state) => (state.dirty, state.confirmed_close, state.main),
            None => return true,
        };
        if dirty && !confirmed {
            let raw = hwnd.0 as isize;
            crate::confirm_dialog("歌词编辑器", "放弃未保存的修改？", MessageIcon::Question, move || {
                let editor = HWND(raw as *mut _);
                if let Some(state) = state_mut(editor) {
                    state.confirmed_close = true;
                }
                let _ = unsafe { PostMessageW(Some(editor), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            });
            crate::flush_dialog_requests(window);
            return false;
        }
        let _ = unsafe {
            PostMessageW(Some(main), WM_APP_EDITOR_CLOSED, WPARAM(0), LPARAM(0))
        };
        true
    }

    fn dialog_finished(
        &mut self,
        id: DialogId,
        result: DialogResult,
        window: &mut WindowHandle<'_>,
    ) {
        let owner = window.hwnd();
        if let Some(continuation) = crate::take_dialog_continuation(owner, id) {
            continuation(result);
        }
        crate::flush_dialog_requests(window);
    }

    fn destroy(&mut self) {
        let Some(hwnd) = self.hwnd.take() else {
            return;
        };
        let key = hwnd.0 as isize;
        if EDITOR_HWND.load(Ordering::Relaxed) == key {
            EDITOR_HWND.store(0, Ordering::Relaxed);
            let pointer = EDITOR_STATE.swap(0, Ordering::Relaxed) as *mut EditorState;
            if !pointer.is_null() {
                let state = unsafe { Box::from_raw(pointer) };
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(state.font.0));
                    let _ = DeleteObject(HGDIOBJ(state.brush.0));
                }
            }
        }
    }
}

impl Drop for LyricsEditorWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn create_font(dpi: f32) -> HFONT {
    let height = -((13.5 * dpi / 96.0).round() as i32);
    let face = w!("Microsoft YaHei UI");
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            FONT_CHARSET(1),
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            FONT_QUALITY(5),
            0,
            face,
        )
    }
}

static EDITOR_HWND: AtomicIsize = AtomicIsize::new(0);
static EDITOR_STATE: AtomicIsize = AtomicIsize::new(0);

fn state(hwnd: HWND) -> Option<&'static EditorState> {
    if hwnd.0 as isize != EDITOR_HWND.load(Ordering::Relaxed) {
        return None;
    }
    let pointer = EDITOR_STATE.load(Ordering::Relaxed) as *const EditorState;
    unsafe { pointer.as_ref() }
}

fn state_mut(hwnd: HWND) -> Option<&'static mut EditorState> {
    if hwnd.0 as isize != EDITOR_HWND.load(Ordering::Relaxed) {
        return None;
    }
    let pointer = EDITOR_STATE.load(Ordering::Relaxed) as *mut EditorState;
    unsafe { pointer.as_mut() }
}

fn layout(hwnd: HWND) {
    let Some(state) = state_mut(hwnd) else {
        return;
    };
    let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
    let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    let margin = (16.0 * scale).round() as i32;
    let gap = (8.0 * scale).round() as i32;
    let button_width = (88.0 * scale).round() as i32;
    let button_height = (30.0 * scale).round() as i32;
    let width = (client.right - client.left).max(1);
    let height = (client.bottom - client.top).max(1);
    let edit_height = (height - margin * 2 - button_height - gap).max(40);
    unsafe {
        let _ = MoveWindow(state.edit, margin, margin, width - margin * 2, edit_height, true);
        let save_x = width - margin - button_width * 2 - gap;
        let button_y = margin + edit_height + gap;
        let _ = MoveWindow(
            state.save_button,
            save_x,
            button_y,
            button_width,
            button_height,
            true,
        );
        let _ = MoveWindow(
            state.cancel_button,
            save_x + button_width + gap,
            button_y,
            button_width,
            button_height,
            true,
        );
    }
}

/// A Win32 multiline EDIT only treats CRLF as a line break; LRC text uses LF.
/// Normalize both directions so the document keeps LF on disk/parse but still
/// displays one line per lyric line.
fn set_edit_text(edit: HWND, text: &str) {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let crlf = normalized.replace('\n', "\r\n");
    let wide: Vec<u16> = crlf.encode_utf16().chain([0]).collect();
    let _ = unsafe { SetWindowTextW(edit, PCWSTR(wide.as_ptr())) };
}

fn edit_text(edit: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(edit) }.max(0) as usize;
    let mut buffer = vec![0u16; length + 1];
    let written = unsafe { GetWindowTextW(edit, &mut buffer) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..written.min(buffer.len())])
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

/// Save the current text. The file picker (when there is no default path)
/// is queued and the write happens in its continuation.
unsafe fn save_and_close(hwnd: HWND) {
    let Some((text, save_path)) = state(hwnd).map(|state| (edit_text(state.edit), state.save_path.clone()))
    else {
        return;
    };
    if let Some(path) = save_path {
        write_and_close(hwnd, path, text);
        return;
    }
    let dialog = FileDialog::save()
        .filter("LRC", "*.lrc;*.txt")
        .initial_name("lyrics.lrc");
    let raw = hwnd.0 as isize;
    crate::pick_file_dialog(dialog, move |path| {
        let Some(path) = path else {
            return;
        };
        let editor = HWND(raw as *mut _);
        write_and_close(editor, path, text);
    });
}

fn write_and_close(hwnd: HWND, path: std::path::PathBuf, text: String) {
    if let Err(err) = std::fs::write(&path, text.as_bytes()) {
        crate::queue_dialog(
            MessageDialog::new(format!("保存失败：{err}"))
                .title("歌词编辑器")
                .icon(MessageIcon::Question),
            |_| {},
        );
        return;
    }
    if let Some(state) = state_mut(hwnd) {
        state.save_path = Some(path.clone());
        state.initial = text;
        state.dirty = false;
    }
    if let Some(state) = state(hwnd) {
        let path = Box::into_raw(Box::new(path));
        let main = state.main;
        unsafe {
            let _ =
                PostMessageW(Some(main), WM_APP_EDITOR_SAVED, WPARAM(0), LPARAM(path as isize));
        }
    }
    unsafe { request_close(hwnd) };
}

unsafe fn request_close(hwnd: HWND) {
    let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_KEYDOWN {
        let key = wparam.0 as u16;
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        if ctrl && key == b'S' as u16 {
            if let Ok(parent) = unsafe { GetParent(hwnd) } {
                let _ = unsafe { PostMessageW(Some(parent), WM_COMMAND, WPARAM(ID_SAVE), LPARAM(0)) };
            }
            return LRESULT(0);
        }
        if key == VK_ESCAPE.0 {
            if let Ok(parent) = unsafe { GetParent(hwnd) } {
                let _ = unsafe {
                    PostMessageW(Some(parent), WM_COMMAND, WPARAM(ID_CANCEL), LPARAM(0))
                };
            }
            return LRESULT(0);
        }
    }
    let original = EDIT_ORIG.load(Ordering::Relaxed);
    if original == 0 {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    let procedure: WNDPROC = unsafe { std::mem::transmute(original) };
    unsafe { CallWindowProcW(procedure, hwnd, message, wparam, lparam) }
}

unsafe extern "system" fn legacy_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CTLCOLOREDIT => {
            if let Some(state) = state(hwnd) {
                let hdc = HDC(wparam.0 as *mut _);
                unsafe {
                    SetTextColor(hdc, C_TEXT);
                    SetBkColor(hdc, C_EDIT_BG);
                }
                return LRESULT(state.brush.0 as isize);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            let notification = ((wparam.0 >> 16) & 0xFFFF) as u32;
            match id {
                ID_SAVE => {
                    unsafe { save_and_close(hwnd) };
                    return LRESULT(0);
                }
                ID_CANCEL => {
                    unsafe { request_close(hwnd) };
                    return LRESULT(0);
                }
                ID_EDIT if notification == 0x0300 => {
                    // EN_CHANGE: track dirtiness for the close prompt.
                    if let Some(state) = state_mut(hwnd) {
                        state.dirty = edit_text(state.edit) != state.initial;
                    }
                    return LRESULT(0);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u16;
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            if ctrl && key == b'S' as u16 {
                unsafe { save_and_close(hwnd) };
            } else if key == VK_ESCAPE.0 {
                unsafe { request_close(hwnd) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
