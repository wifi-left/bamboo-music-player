//! Self-drawn text fields (ticket 09 follow-up).
//!
//! Every edit box in the main window now uses the crate's framework-painted
//! `TextEdit` (typing, selection, IME composition, clipboard, undo/redo and
//! context menu) instead of a native `EDIT` child window.

use std::collections::HashMap;

use bamboo_native_ui::widgets::TextEdit;
use bamboo_native_ui::{
    KeyEvent, Point, Rect, TextAlign, Ui, Widget, WidgetId, WidgetProps, WindowHandle,
};
use windows::Win32::Foundation::HWND;

use crate::app::{App, Page, SettingsTab};
use crate::shell::ShellMsg;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditField {
    Search,
    Extensions,
    SettingNumber,
    SettingText,
    FolderPath,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditMsg {
    Changed(EditField),
    Commit(EditField),
    Key(EditField, u16),
}

pub(crate) const EDIT_SEARCH: WidgetId = WidgetId::new("main-edit-search");
pub(crate) const EDIT_EXTENSIONS: WidgetId = WidgetId::new("main-edit-extensions");
pub(crate) const EDIT_NUMBER: WidgetId = WidgetId::new("main-edit-number");
pub(crate) const EDIT_TEXT: WidgetId = WidgetId::new("main-edit-text");
pub(crate) const EDIT_FOLDER: WidgetId = WidgetId::new("main-edit-folder");

const EDIT_IDS: [WidgetId; 5] = [
    EDIT_SEARCH,
    EDIT_EXTENSIONS,
    EDIT_NUMBER,
    EDIT_TEXT,
    EDIT_FOLDER,
];

fn field_id(field: EditField) -> WidgetId {
    match field {
        EditField::Search => EDIT_SEARCH,
        EditField::Extensions => EDIT_EXTENSIONS,
        EditField::SettingNumber => EDIT_NUMBER,
        EditField::SettingText => EDIT_TEXT,
        EditField::FolderPath => EDIT_FOLDER,
    }
}

pub(crate) fn is_edit_widget(id: WidgetId) -> bool {
    EDIT_IDS.contains(&id)
}

fn widget_text(ui: &Ui<ShellMsg>, id: WidgetId) -> String {
    ui.with_widget::<TextEdit<ShellMsg>, _>(id, |edit| edit.text().to_string())
        .unwrap_or_default()
}

fn widget_editing(ui: &Ui<ShellMsg>, id: WidgetId) -> bool {
    ui.with_widget::<TextEdit<ShellMsg>, _>(id, |edit| edit.is_editing())
        .unwrap_or(false)
}

fn widget_cue(ui: &Ui<ShellMsg>, id: WidgetId) -> String {
    ui.with_widget::<TextEdit<ShellMsg>, _>(id, |edit| edit.cue_text().to_string())
        .unwrap_or_default()
}

#[derive(Default)]
pub(crate) struct EditUi {
    rects: HashMap<WidgetId, Rect>,
    visible: HashMap<WidgetId, bool>,
    last_page: Option<Page>,
    last_tab: Option<SettingsTab>,
}

impl EditUi {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn add_widgets(&self, ui: &mut Ui<ShellMsg>) {
        let field_widget = |id: WidgetId,
                            field: EditField,
                            max_length: u32,
                            align_center: bool,
                            weight: i32| {
            let mut widget = TextEdit::new(id.0, "", move |_text| {
                ShellMsg::Edit(EditMsg::Commit(field))
            })
            .painted()
            .max_length(max_length)
            .on_change(move |_text| Some(ShellMsg::Edit(EditMsg::Changed(field))))
            .on_key_down(move |key: KeyEvent| {
                Some(ShellMsg::Edit(EditMsg::Key(field, key.vk)))
            });
            if align_center {
                widget = widget.align(TextAlign::Center);
            }
            (widget, WidgetProps::new().visible(false).focus_order(weight))
        };
        let (search, props) = field_widget(EDIT_SEARCH, EditField::Search, 200, false, 1000);
        ui.add_with(search, props);
        let (ext, props) =
            field_widget(EDIT_EXTENSIONS, EditField::Extensions, 400, false, 1210);
        ui.add_with(ext, props);
        let (number, props) =
            field_widget(EDIT_NUMBER, EditField::SettingNumber, 8, true, 1500);
        ui.add_with(number, props);
        let (text, props) = field_widget(EDIT_TEXT, EditField::SettingText, 2048, false, 1510);
        ui.add_with(text, props);
        let (folder, props) =
            field_widget(EDIT_FOLDER, EditField::FolderPath, 1024, false, 1035);
        ui.add_with(folder, props);
    }

    fn place(
        &mut self,
        ui: &mut Ui<ShellMsg>,
        sink: &mut WindowHandle<'_>,
        id: WidgetId,
        rect: Rect,
        visible: bool,
    ) {
        let old_rect = self.rects.get(&id).copied().unwrap_or_default();
        let old_visible = self.visible.get(&id).copied().unwrap_or(false);
        if old_visible != visible {
            ui.set_visible(id, visible, sink);
            self.visible.insert(id, visible);
            sink.invalidate(old_rect.union(rect));
        }
        if old_rect != rect {
            ui.set_rect(id, rect);
            self.rects.insert(id, rect);
            if visible {
                sink.invalidate(old_rect.union(rect));
            }
            ui.mark_dirty(id);
        }
    }

    fn set_cue(&self, ui: &mut Ui<ShellMsg>, id: WidgetId, cue: &str) {
        if widget_cue(ui, id) != cue {
            ui.edit_widget::<TextEdit<ShellMsg>>(id, |edit| {
                edit.set_cue(cue.to_string());
                true
            });
        }
    }

    fn update_text(
        &self,
        ui: &mut Ui<ShellMsg>,
        id: WidgetId,
        force: bool,
        target: &str,
    ) {
        let editing = widget_editing(ui, id);
        if (force || !editing) && widget_text(ui, id) != target {
            ui.set_text(id, target.to_string());
        }
    }

    fn close_overlay(
        &mut self,
        app: &mut App,
        hwnd: HWND,
        field: EditField,
        ui: &mut Ui<ShellMsg>,
        sink: &mut WindowHandle<'_>,
    ) {
        let id = field_id(field);
        let editing = widget_editing(ui, id);
        let focused = ui.focus_id() == Some(id);
        if editing {
            let text = widget_text(ui, id);
            ui.edit_widget::<TextEdit<ShellMsg>>(id, |edit| {
                let _ = <TextEdit<ShellMsg> as Widget<ShellMsg>>::finish_edit(edit, false);
                true
            });
            match field {
                EditField::SettingNumber if app.number_edit_row.is_some() => {
                    app.commit_number_edit(hwnd, &text);
                }
                EditField::SettingText if app.text_edit_row.is_some() => {
                    app.commit_text_edit(hwnd, &text);
                }
                _ => {}
            }
        }
        if focused {
            ui.clear_focus(sink);
        }
    }

    pub(crate) fn sync(
        &mut self,
        app: &mut App,
        hwnd: HWND,
        ui: &mut Ui<ShellMsg>,
        sink: &mut WindowHandle<'_>,
    ) {
        let page = app.page;
        let library_tab = page == Page::Settings
            && app.settings_tab == SettingsTab::Library;
        let page_changed = self.last_page != Some(page);

        // Search box: library search / online search / queue filter share one
        // painted field moving between the three slots.
        let (search_rect, search_visible, search_text, search_cue, search_weight) = match page {
            Page::Library => (
                app.layout.search,
                true,
                app.core.library_search_text().to_string(),
                "搜索曲库…".to_string(),
                1035,
            ),
            Page::Search => (
                app.layout.online_search,
                true,
                app.core.snapshot().online.query.clone(),
                "搜索在线曲库，或粘贴链接后回车…".to_string(),
                1000,
            ),
            Page::Queue => (
                app.layout.queue_filter,
                true,
                app.queue_filter_text().to_string(),
                "筛选队列…".to_string(),
                1025,
            ),
            _ => (Rect::default(), false, String::new(), String::new(), 1000),
        };
        self.place(
            ui,
            sink,
            EDIT_SEARCH,
            search_rect,
            search_visible,
        );
        ui.set_focus_order(EDIT_SEARCH, search_weight);
        if search_visible {
            self.set_cue(ui, EDIT_SEARCH, &search_cue);
            self.update_text(ui, EDIT_SEARCH, page_changed, &search_text);
        }

        // Folder address bar.
        let folder_visible = page == Page::Folders;
        self.place(
            ui,
            sink,
            EDIT_FOLDER,
            if folder_visible {
                app.layout.folder_address
            } else {
                Rect::default()
            },
            folder_visible,
        );
        if folder_visible {
            self.set_cue(ui, EDIT_FOLDER, "输入路径，按 Enter 跳转");
            self.update_text(
                ui,
                EDIT_FOLDER,
                page_changed,
                &app.folder_address_text(),
            );
        }

        // Settings → library extensions field.
        let ext_visible = library_tab;
        self.place(
            ui,
            sink,
            EDIT_EXTENSIONS,
            if ext_visible {
                crate::layout::settings(&app.layout).ext_edit
            } else {
                Rect::default()
            },
            ext_visible,
        );
        if ext_visible {
            self.set_cue(ui, EDIT_EXTENSIONS, "扩展名，逗号分隔");
            let tab_changed = self.last_tab != Some(app.settings_tab);
            self.update_text(
                ui,
                EDIT_EXTENSIONS,
                page_changed || tab_changed,
                &app.settings_extensions_text(),
            );
        }

        // Numeric setting overlay.
        let number_rect = if page == Page::Settings
            && app.settings_tab != SettingsTab::Library
        {
            app.number_edit_row
                .and_then(|index| app.number_edit_value_rect(index))
                .map(|area| area.inset(1.0, 1.0))
        } else {
            None
        };
        let number_visible = number_rect.is_some();
        if self.visible.get(&EDIT_NUMBER).copied().unwrap_or(false) && !number_visible {
            self.close_overlay(app, hwnd, EditField::SettingNumber, ui, sink);
        }
        self.place(
            ui,
            sink,
            EDIT_NUMBER,
            number_rect.unwrap_or_default(),
            number_visible,
        );

        // Inline text setting overlay.
        let text_rect = if page == Page::Settings
            && app.settings_tab != SettingsTab::Library
        {
            app.text_edit_row
                .and_then(|index| app.text_edit_value_rect(index))
                .map(|area| area.inset(1.0, 1.0))
        } else {
            None
        };
        let text_visible = text_rect.is_some();
        if self.visible.get(&EDIT_TEXT).copied().unwrap_or(false) && !text_visible {
            self.close_overlay(app, hwnd, EditField::SettingText, ui, sink);
        }
        self.place(
            ui,
            sink,
            EDIT_TEXT,
            text_rect.unwrap_or_default(),
            text_visible,
        );

        self.last_page = Some(page);
        self.last_tab = Some(app.settings_tab);
    }

    pub(crate) fn open_number(
        &mut self,
        app: &App,
        text: &str,
        ui: &mut Ui<ShellMsg>,
        sink: &mut WindowHandle<'_>,
    ) -> bool {
        let Some(area) = app
            .number_edit_row
            .and_then(|index| app.number_edit_value_rect(index))
        else {
            return false;
        };
        self.place(ui, sink, EDIT_NUMBER, area.inset(1.0, 1.0), true);
        ui.set_text(EDIT_NUMBER, text.to_string());
        ui.edit_widget::<TextEdit<ShellMsg>>(EDIT_NUMBER, |edit| {
            edit.select_all();
            true
        });
        ui.begin_inline_edit(EDIT_NUMBER, sink)
    }

    pub(crate) fn open_text(
        &mut self,
        app: &App,
        text: &str,
        ui: &mut Ui<ShellMsg>,
        sink: &mut WindowHandle<'_>,
    ) -> bool {
        let Some(area) = app
            .text_edit_row
            .and_then(|index| app.text_edit_value_rect(index))
        else {
            return false;
        };
        self.place(ui, sink, EDIT_TEXT, area.inset(1.0, 1.0), true);
        ui.set_text(EDIT_TEXT, text.to_string());
        ui.edit_widget::<TextEdit<ShellMsg>>(EDIT_TEXT, |edit| {
            edit.set_caret(0);
            true
        });
        ui.begin_inline_edit(EDIT_TEXT, sink)
    }

    pub(crate) fn text(&self, ui: &Ui<ShellMsg>, field: EditField) -> String {
        widget_text(ui, field_id(field))
    }

    pub(crate) fn is_editing(&self, ui: &Ui<ShellMsg>) -> bool {
        let Some(id) = ui.focus_id() else {
            return false;
        };
        is_edit_widget(id) && widget_editing(ui, id)
    }

    pub(crate) fn focus_is_field(&self, ui: &Ui<ShellMsg>) -> bool {
        ui.focus_id().is_some_and(is_edit_widget)
    }

    pub(crate) fn focused_field(&self, ui: &Ui<ShellMsg>) -> Option<EditField> {
        match ui.focus_id()? {
            EDIT_SEARCH => Some(EditField::Search),
            EDIT_EXTENSIONS => Some(EditField::Extensions),
            EDIT_NUMBER => Some(EditField::SettingNumber),
            EDIT_TEXT => Some(EditField::SettingText),
            EDIT_FOLDER => Some(EditField::FolderPath),
            _ => None,
        }
    }

    pub(crate) fn hit(&self, ui: &Ui<ShellMsg>, pos: Point) -> bool {
        let Some(field) = self.focused_field(ui) else {
            return false;
        };
        self.rects
            .get(&field_id(field))
            .is_some_and(|rect| rect.contains(pos.x, pos.y))
    }
}
