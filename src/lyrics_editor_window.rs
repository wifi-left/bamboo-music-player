//! Lyrics editor window.
//!
//! A small form: one framework-painted multi-line `TextEdit` holding the LRC
//! document and save/cancel buttons. Typing, selection, IME composition,
//! clipboard, undo/redo and the context menu come from the crate widget; the
//! window only binds Ctrl+S / Esc and persist/close behavior.
//!
//! The window owns no player state. `new` snapshots the current lyrics into a
//! `LyricsEditor`, `save` writes the edited text and posts the path back to the
//! main window, which reloads it through the normal `Command` path.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};

use bamboo_native_ui::backend::Renderer;
use bamboo_native_ui::widgets::TextEdit;
use bamboo_native_ui::{
    A11yAction, A11yNode, Color, DialogId, DialogResult, Event, FileDialog, Host, KeyEvent,
    MessageDialog, MessageIcon, PaintCtx, Rect, ScrollBars, Ui, WidgetId, WidgetProps,
    WindowBuilder, WindowHandle,
};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION,
    FONT_QUALITY, HFONT, HGDIOBJ,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, MoveWindow, PostMessageW, ShowWindow, SW_SHOW,
    WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_SETFOCUS, WM_SETFONT, WS_CHILD, WS_VISIBLE,
};
use windows::core::w;

use crate::app::App;
use crate::core::lyrics::editor::LyricsEditor;

/// Posted to the player window when the editor is destroyed.
pub const WM_APP_EDITOR_CLOSED: u32 = WM_APP + 9;
/// `lparam` is a boxed `PathBuf` that the player takes ownership of and
/// reloads; 0 means the write failed.
pub const WM_APP_EDITOR_SAVED: u32 = WM_APP + 10;

const ID_SAVE: usize = 1202;
const ID_CANCEL: usize = 1203;
const EDIT_ID: WidgetId = WidgetId::new("lyrics-editor-input");
const DEFAULT_WIDTH: f32 = 820.0;
const DEFAULT_HEIGHT: f32 = 600.0;
const MIN_WIDTH: f32 = 480.0;
const MIN_HEIGHT: f32 = 320.0;

const C_EDIT_BG: (u8, u8, u8) = (22, 23, 26);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditorMsg {
    Changed,
    Commit,
    Key(u16),
}

struct EditorState {
    main: HWND,
    save_button: HWND,
    cancel_button: HWND,
    font: HFONT,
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
        ui: None,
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
    ui: Option<Ui<EditorMsg>>,
}

impl EditorHost {
    fn text(&self) -> Option<String> {
        self.ui
            .as_ref()
            .and_then(|ui| {
                ui.with_widget::<TextEdit<EditorMsg>, _>(EDIT_ID, |edit| edit.text().to_string())
            })
            .map(|text| text.replace("\r\n", "\n").replace('\r', "\n"))
    }

    fn sync_dirty(&mut self, hwnd: HWND) {
        let Some(text) = self.text() else {
            return;
        };
        if let Some(state) = state_mut(hwnd) {
            state.dirty = text != state.initial;
        }
    }

    fn drain(&mut self, hwnd: HWND, window: &mut WindowHandle<'_>) {
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        let messages = ui.drain_messages();
        if messages.is_empty() {
            return;
        }
        let changed = messages
            .iter()
            .any(|msg| matches!(msg, EditorMsg::Changed | EditorMsg::Commit));
        if changed {
            self.sync_dirty(hwnd);
        }
        crate::flush_dialog_requests(window);
    }

    unsafe fn save_and_close(&mut self, hwnd: HWND) {
        let Some(text) = self.text() else {
            return;
        };
        let Some(save_path) = state(hwnd).map(|state| state.save_path.clone()) else {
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
}

impl Host for EditorHost {
    fn paint(&mut self, ctx: &mut PaintCtx<'_>) {
        let (r, g, b) = C_EDIT_BG;
        ctx.canvas.fill_rect(
            Rect::new(0.0, 0.0, ctx.size.width, ctx.size.height),
            Color::new(r, g, b),
        );
        if let Some(ui) = self.ui.as_mut() {
            ui.paint(ctx);
        }
    }

    fn message_hook(
        &mut self,
        message: u32,
        wparam: usize,
        _lparam: isize,
        window: &mut WindowHandle<'_>,
    ) -> Option<isize> {
        let hwnd = HWND(window.hwnd() as *mut _);
        if message == WM_COMMAND {
            let id = wparam & 0xFFFF;
            match id {
                ID_SAVE => {
                    unsafe { self.save_and_close(hwnd) };
                    crate::flush_dialog_requests(window);
                    return Some(0);
                }
                ID_CANCEL => {
                    unsafe { request_close(hwnd) };
                    return Some(0);
                }
                _ => {}
            }
        }
        if message == WM_SETFOCUS {
            if let Some(ui) = self.ui.as_mut() {
                ui.begin_inline_edit(EDIT_ID, window);
            }
        }
        None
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
        let font = create_font(dpi);
        let text = data.text.replace("\r\n", "\n").replace('\r', "\n");
        let result = (|| -> windows::core::Result<()> {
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
            for control in [save_button, cancel_button] {
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                        control,
                        WM_SETFONT,
                        Some(WPARAM(font.0 as usize)),
                        Some(LPARAM(1)),
                    );
                }
            }
            let state = Box::new(EditorState {
                main: self.main,
                save_button,
                cancel_button,
                font,
                save_path: data.save_path.clone(),
                initial: text.clone(),
                dirty: false,
                confirmed_close: false,
            });
            EDITOR_HWND.store(raw, Ordering::Relaxed);
            EDITOR_STATE.store(Box::into_raw(state) as isize, Ordering::Relaxed);
            layout(hwnd);
            let edit_rect = edit_rect_dip(hwnd);
            let mut ui: Ui<EditorMsg> = Ui::new();
            ui.add_with(
                TextEdit::new(EDIT_ID.0, text.clone(), |_text| EditorMsg::Commit)
                    .painted()
                    .multiline()
                    .scrollbars(ScrollBars::Vertical)
                    .on_change(|_text| Some(EditorMsg::Changed))
                    .on_key_down(|key: KeyEvent| Some(EditorMsg::Key(key.vk))),
                WidgetProps::new().focus_order(10),
            );
            ui.set_rect(EDIT_ID, edit_rect);
            self.ui = Some(ui);
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetFocus(Some(hwnd));
            }
            if let Some(ui) = self.ui.as_mut() {
                ui.begin_inline_edit(EDIT_ID, window);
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

    fn event(&mut self, event: &Event, window: &mut WindowHandle<'_>) -> bool {
        let hwnd = HWND(window.hwnd() as *mut _);
        match event {
            Event::Key(key) => {
                if key.ctrl && key.vk == b'S' as u16 {
                    unsafe { self.save_and_close(hwnd) };
                    crate::flush_dialog_requests(window);
                    return true;
                }
                if key.vk == 0x1B {
                    unsafe { request_close(hwnd) };
                    return true;
                }
                let handled = self
                    .ui
                    .as_mut()
                    .map(|ui| ui.key(*key, window))
                    .unwrap_or(false);
                if handled {
                    self.drain(hwnd, window);
                }
                handled
            }
            Event::KeyUp(key) => self
                .ui
                .as_mut()
                .map(|ui| ui.key_up(*key, window))
                .unwrap_or(false),
            Event::Char(ch) => {
                let handled = self
                    .ui
                    .as_mut()
                    .map(|ui| ui.char(*ch, window))
                    .unwrap_or(false);
                if handled {
                    self.drain(hwnd, window);
                }
                handled
            }
            Event::PointerMove { pos, .. } => {
                let handled = self
                    .ui
                    .as_mut()
                    .map(|ui| ui.pointer_move(*pos, window))
                    .unwrap_or(false);
                if handled {
                    self.drain(hwnd, window);
                }
                handled
            }
            Event::PointerDown {
                pos,
                button,
                modifiers,
            } => {
                let handled = self
                    .ui
                    .as_mut()
                    .map(|ui| ui.pointer_down_with(*pos, *button, *modifiers, window))
                    .unwrap_or(false);
                if handled {
                    self.drain(hwnd, window);
                }
                handled
            }
            Event::PointerUp {
                pos,
                button,
                modifiers,
            } => {
                let handled = self
                    .ui
                    .as_mut()
                    .map(|ui| ui.pointer_up_with(*pos, *button, *modifiers, window))
                    .unwrap_or(false);
                if handled {
                    self.drain(hwnd, window);
                }
                handled
            }
            Event::PointerDoubleClick { pos, .. } => {
                let handled = self
                    .ui
                    .as_mut()
                    .map(|ui| ui.pointer_double_click(*pos, window))
                    .unwrap_or(false);
                if handled {
                    self.drain(hwnd, window);
                }
                handled
            }
            Event::PointerLeave => {
                if let Some(ui) = self.ui.as_mut() {
                    ui.pointer_leave(window);
                }
                false
            }
            Event::Wheel {
                pos,
                delta_x,
                delta_y,
            } => {
                let handled = self
                    .ui
                    .as_mut()
                    .map(|ui| ui.wheel_xy(*pos, *delta_x, *delta_y, window))
                    .unwrap_or(false);
                if handled {
                    self.drain(hwnd, window);
                }
                handled
            }
            _ => false,
        }
    }

    fn ime_compose(&mut self, text: &str, cursor: usize, window: &mut WindowHandle<'_>) {
        let hwnd = HWND(window.hwnd() as *mut _);
        if let Some(ui) = self.ui.as_mut() {
            ui.ime_compose(text, cursor, window);
        }
        self.drain(hwnd, window);
    }

    fn ime_commit(&mut self, text: &str, window: &mut WindowHandle<'_>) {
        let hwnd = HWND(window.hwnd() as *mut _);
        if let Some(ui) = self.ui.as_mut() {
            ui.ime_commit(text, window);
        }
        self.drain(hwnd, window);
    }

    fn ime_delete_surrounding(&mut self, offset: i32, nchars: usize, window: &mut WindowHandle<'_>) {
        let hwnd = HWND(window.hwnd() as *mut _);
        if let Some(ui) = self.ui.as_mut() {
            ui.ime_delete_surrounding(offset, nchars, window);
        }
        self.drain(hwnd, window);
    }

    fn ime_surrounding(&mut self) -> Option<(String, usize, usize)> {
        self.ui.as_ref().and_then(|ui| ui.ime_surrounding())
    }

    fn a11y_nodes(&mut self) -> Vec<A11yNode> {
        self.ui.as_ref().map(|ui| ui.a11y_nodes()).unwrap_or_default()
    }

    fn a11y_action(&mut self, action: A11yAction, window: &mut WindowHandle<'_>) {
        let hwnd = HWND(window.hwnd() as *mut _);
        if let Some(ui) = self.ui.as_mut() {
            let _ = ui.apply_a11y(&action, window);
        }
        self.drain(hwnd, window);
    }

    fn resize(
        &mut self,
        _size: bamboo_native_ui::Size,
        _dpi: f32,
        window: &mut WindowHandle<'_>,
    ) {
        let hwnd = HWND(window.hwnd() as *mut _);
        layout(hwnd);
        if let Some(ui) = self.ui.as_mut() {
            ui.set_rect(EDIT_ID, edit_rect_dip(hwnd));
        }
        window.invalidate_all();
    }

    fn dpi_changed(&mut self, _dpi: f32, window: &mut WindowHandle<'_>) {
        let hwnd = HWND(window.hwnd() as *mut _);
        layout(hwnd);
        if let Some(ui) = self.ui.as_mut() {
            ui.set_rect(EDIT_ID, edit_rect_dip(hwnd));
        }
        window.invalidate_all();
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

fn edit_rect_dip(hwnd: HWND) -> Rect {
    let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
    let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    let width = (client.right - client.left).max(1) as f32 / scale;
    let height = (client.bottom - client.top).max(1) as f32 / scale;
    let margin = 16.0_f32;
    let gap = 8.0_f32;
    let button_height = 30.0_f32;
    let edit_height = (height - margin * 2.0 - button_height - gap).max(40.0);
    Rect::new(margin, margin, (width - margin).max(margin + 1.0), margin + edit_height)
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

