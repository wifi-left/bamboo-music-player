//! Shell controls hosted on the `bamboo-native-ui` widget/`Ui` model.
//!
//! Ticket 07 moves the sidebar, header title strip and player bar out of the
//! legacy `Target`/`Interaction` hit-testing and GDI painting into crate
//! widgets. The page content still paints through the legacy bridge until the
//! page tickets migrate it; page focus targets are mirrored into the same
//! `Ui` as non-painted proxy widgets so Tab/arrow/gamepad navigation, the
//! focus ring and the UIA tree all come from one source of truth.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bamboo_native_ui::widgets::Slider;
use bamboo_native_ui::{
    A11yInfo, A11yRole, Color, Cursor, CustomWidget, ImageId, KeyEvent, Point, Rect, TextAlign,
    TextStyleRole, ThemeSettings, Ui, UiImage, WidgetId, WidgetInput, WidgetPaint, WidgetProps,
    WidgetState, WindowHandle,
};
use windows::Win32::Foundation::HWND;

use crate::app::{App, Page, SettingsTab};
use crate::edits::{EditField, EditMsg, EditUi};
use crate::pages::{PageMsg, PageUi};
use crate::layout::NAV_ITEMS;
use crate::ui::Target;

const ID_SIDEBAR_BG: WidgetId = WidgetId::new("shell-sidebar");
const ID_SIDEBAR_SCROLLBAR: WidgetId = WidgetId::new("shell-sidebar-scrollbar");
const ID_HEADER: WidgetId = WidgetId::new("shell-header");
const ID_PLAYER_BG: WidgetId = WidgetId::new("shell-player");
const ID_COVER: WidgetId = WidgetId::new("shell-cover");
const ID_TRACK_TEXT: WidgetId = WidgetId::new("shell-track");
const ID_SHUFFLE: WidgetId = WidgetId::new("shell-shuffle");
const ID_PREV: WidgetId = WidgetId::new("shell-prev");
const ID_PLAY: WidgetId = WidgetId::new("shell-play");
const ID_NEXT: WidgetId = WidgetId::new("shell-next");
const ID_REPEAT: WidgetId = WidgetId::new("shell-repeat");
const ID_VOLUME: WidgetId = WidgetId::new("shell-volume");
const ID_PROGRESS: WidgetId = WidgetId::new("shell-progress");
const ID_MUTE: WidgetId = WidgetId::new("shell-mute");
const ID_SETTINGS: WidgetId = WidgetId::new("shell-settings");
const ID_PLAYLIST: WidgetId = WidgetId::new("shell-playlist");
const ID_MINI: WidgetId = WidgetId::new("shell-mini");
const ID_DESKTOP: WidgetId = WidgetId::new("shell-desktop-lyrics");
const ID_TIME_LEFT: WidgetId = WidgetId::new("shell-time-left");
const ID_TIME_RIGHT: WidgetId = WidgetId::new("shell-time-right");
const ID_TOAST: WidgetId = WidgetId::new("shell-toast");

const NAV_WIDGET_IDS: [WidgetId; NAV_ITEMS] = [
    WidgetId::new("shell-nav-0"),
    WidgetId::new("shell-nav-1"),
    WidgetId::new("shell-nav-2"),
    WidgetId::new("shell-nav-3"),
    WidgetId::new("shell-nav-4"),
    WidgetId::new("shell-nav-5"),
    WidgetId::new("shell-nav-6"),
    WidgetId::new("shell-nav-7"),
    WidgetId::new("shell-nav-8"),
    WidgetId::new("shell-nav-9"),
    WidgetId::new("shell-nav-10"),
];

const SHELL_FOCUS_WEIGHT_NAV: i32 = 100;
const SHELL_FOCUS_WEIGHT_PAGE: i32 = 1000;
const SHELL_FOCUS_WEIGHT_PLAYER: i32 = 2000;

/// A message emitted by a shell widget or a page-focus proxy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ShellMsg {
    Navigate(usize),
    NowPlayingInfo,
    Shuffle,
    Prev,
    Play,
    Next,
    Repeat,
    Mute,
    PlaySettings,
    Playlist,
    MiniPlayer,
    DesktopLyrics,
    Volume(f32),
    ProgressPreview(f32),
    ProgressCommit(f32),
    SidebarScroll(f32),
    LegacyActivate(Target),
    Page(PageMsg),
    Edit(EditMsg),
}

/// Display state the shell paint closures and dynamic accessibility nodes read.
#[derive(Clone, Debug, PartialEq)]
struct ShellView {
    page_index: usize,
    header_title: String,
    header_subtitle: String,
    header_subtitle_right: f32,
    track_title: String,
    track_artist: String,
    cover_id: Option<u64>,
    playing: bool,
    shuffle: bool,
    repeat_on: bool,
    repeat_one: bool,
    muted: bool,
    volume: f32,
    panel_open: bool,
    desktop_lyrics: bool,
    mini_player: bool,
    sidebar_scroll: f32,
    sidebar_max_scroll: f32,
    sidebar_view: f32,
    sidebar_content: f32,
    external_drag_highlight: bool,
    toast: Option<(String, bool)>,
    time_left: String,
    time_right: String,
    progress_position: f32,
    duration: f32,
    seek_step: f32,
}

impl Default for ShellView {
    fn default() -> Self {
        Self {
            page_index: 0,
            header_title: String::new(),
            header_subtitle: String::new(),
            header_subtitle_right: 0.0,
            track_title: String::new(),
            track_artist: String::new(),
            cover_id: None,
            playing: false,
            shuffle: false,
            repeat_on: false,
            repeat_one: false,
            muted: false,
            volume: 0.0,
            panel_open: false,
            desktop_lyrics: false,
            mini_player: false,
            sidebar_scroll: 0.0,
            sidebar_max_scroll: 0.0,
            sidebar_view: 0.0,
            sidebar_content: 0.0,
            external_drag_highlight: false,
            toast: None,
            time_left: String::new(),
            time_right: String::new(),
            progress_position: 0.0,
            duration: 0.0,
            seek_step: 5.0,
        }
    }
}

struct ShellModel {
    view: ShellView,
}

fn header_subtitle(app: &App) -> String {
    match app.page {
        Page::Queue => {
            if let Some(hint) = app.external_drag_hint() {
                hint
            } else if app.queue_filter_text().trim().is_empty() {
                let base = if app.queue_shows_shuffle() {
                    format!("{} 首歌曲 · 乱序播放", app.queue_len())
                } else {
                    crate::trf!("{} 首歌曲", app.queue_len())
                };
                app.with_position_label(base)
            } else {
                let filtered = format!(
                    "{} / {} 首 · 筛选：{}",
                    app.row_count(),
                    app.queue_len(),
                    app.queue_filter_text()
                );
                let filtered = if app.queue_shows_shuffle() {
                    format!("{filtered} · 乱序")
                } else {
                    filtered
                };
                app.with_position_label(filtered)
            }
        }
        Page::Library => app.library_status(),
        Page::Folders => app.folder_status(),
        Page::NowPlaying => {
            app.with_position_label(crate::i18n::tr("歌词可滚动，点击歌词可跳转").to_string())
        }
        Page::Search => app.online_status(),
        Page::Discover => app.discover_status(),
        Page::Statistics => app.statistics_status(),
        Page::Smart => app.smart_status(),
        Page::Duplicates => app.duplicate_status(),
        Page::Downloads => app.downloads_status(),
        Page::Settings => {
            if app.settings_tab == SettingsTab::Debug {
                crate::i18n::tr("实时诊断 · 每 2 秒刷新").to_string()
            } else {
                crate::i18n::tr("修改后自动保存").to_string()
            }
        }
    }
}

fn compute_view(app: &App) -> ShellView {
    let snapshot = app.core.snapshot();
    let page_index = Page::ALL
        .iter()
        .position(|page| *page == app.page)
        .unwrap_or(0);
    let header_title = if app.page == Page::Search {
        app.online_header_title()
    } else {
        app.page.label().to_string()
    };
    let track_title = app
        .current_track()
        .map(|track| track.display_title())
        .unwrap_or_else(|| "未播放".to_string());
    let track_artist = app
        .current_track()
        .map(|track| track.display_artist())
        .unwrap_or_default();
    let position = app.display_position().max(0.0);
    let duration = app.duration().max(0.0);
    let header_subtitle_right = match app.page {
        // Right-side header actions own their corner; keep the subtitle clear.
        Page::Library => app.layout.add_folder.left - 12.0,
        Page::Search => app.layout.header.right,
        Page::Queue => app.layout.queue_import.left - 12.0,
        Page::Discover => app.layout.discover_refresh.left - 12.0,
        Page::Smart | Page::Duplicates => app.layout.header_sort.left - 12.0,
        _ => app.layout.header.right,
    };
    ShellView {
        page_index,
        header_title,
        header_subtitle: header_subtitle(app),
        header_subtitle_right,
        track_title,
        track_artist,
        cover_id: app.current_cover().map(|(image, _)| image.id),
        playing: app.is_playing(),
        shuffle: snapshot.shuffle,
        repeat_on: snapshot.repeat != crate::core::model::RepeatMode::Off,
        repeat_one: snapshot.repeat == crate::core::model::RepeatMode::One,
        muted: snapshot.muted,
        volume: snapshot.volume,
        panel_open: app.player_panel_open,
        desktop_lyrics: app.desktop_lyrics_open(),
        mini_player: app.mini_player_open(),
        sidebar_scroll: app.sidebar_scroll(),
        sidebar_max_scroll: app.sidebar_max_scroll(),
        sidebar_view: app.layout.nav_viewport.height(),
        sidebar_content: app.layout.nav_content_height,
        external_drag_highlight: app.external_drag_highlight(),
        toast: app
            .toast_text()
            .map(|(text, error)| (text.to_string(), error)),
        time_left: crate::paint::format_time(position),
        time_right: crate::paint::format_time(duration),
        progress_position: position,
        duration,
        seek_step: app.core.settings.playback.seek_step_secs.max(0.05) as f32,
    }
}

fn paint_icon_button(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    state: &WidgetState,
    glyph: &str,
    role: TextStyleRole,
    active: bool,
) {
    let pal = ctx.palette;
    if state.pressed {
        ctx.canvas.fill_rect(rect, pal.button_pressed);
    } else if state.hovered {
        ctx.canvas.fill_rect(rect, pal.button_hover);
    }
    let color = if state.pressed || (state.hovered && active) {
        pal.accent_text
    } else if state.hovered {
        pal.text
    } else if active {
        pal.accent_text
    } else {
        pal.muted
    };
    ctx.text(rect, glyph, role, TextAlign::Center, color);
}

fn paint_play_button(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    state: &WidgetState,
    playing: bool,
) {
    let pal = ctx.palette;
    let background = if state.pressed {
        pal.button_pressed
    } else if state.hovered {
        pal.play_hover
    } else {
        pal.play_button
    };
    ctx.canvas.fill_rect(rect, background);
    ctx.text(
        rect,
        if playing { "\u{E769}" } else { "\u{E768}" },
        TextStyleRole::Glyph,
        TextAlign::Center,
        pal.accent_text,
    );
}

fn nav_a11y(model: &Rc<RefCell<ShellModel>>, index: usize) -> Option<A11yInfo> {
    let model = model.borrow();
    let label = Page::ALL
        .get(index)
        .map(|page| page.label())
        .unwrap_or("");
    let name = crate::i18n::format_template("页面：{}", &[&label]);
    let mut info = A11yInfo::new(A11yRole::Button, name);
    info.selected = Some(model.view.page_index == index);
    Some(info)
}

fn paint_nav(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    state: &WidgetState,
    model: &ShellModel,
    index: usize,
) {
    let pal = ctx.palette;
    let selected = model.view.page_index == index;
    let drop_target = index == 1 && model.view.external_drag_highlight;
    ctx.canvas.fill_rect(rect, pal.sidebar);
    if selected || drop_target {
        ctx.canvas.fill_rect(rect, pal.nav_active);
        ctx.canvas.fill_rect(
            Rect::new(rect.left, rect.top, rect.left + 3.0, rect.bottom),
            pal.accent,
        );
    } else if state.pressed {
        ctx.canvas.fill_rect(rect, pal.nav_pressed);
    } else if state.hovered {
        ctx.canvas.fill_rect(rect, pal.nav_hover);
    }
    let label = Page::ALL
        .get(index)
        .map(|page| page.label())
        .unwrap_or("");
    ctx.text(
        rect.inset(18.0, 4.0),
        label,
        TextStyleRole::Body,
        TextAlign::Left,
        if selected || drop_target {
            pal.text
        } else {
            pal.muted
        },
    );
}

fn paint_sidebar(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    state: &WidgetState,
    model: &ShellModel,
) {
    let pal = ctx.palette;
    let scrollbar = model.view.sidebar_max_scroll > 0.5
        && model.view.sidebar_content > model.view.sidebar_view;
    if !scrollbar {
        return;
    }
    ctx.canvas.fill_rect(rect, pal.scroll_track);
    let view = model.view.sidebar_view;
    let content = model.view.sidebar_content;
    let thumb = (view * view / content).max(24.0).min(rect.height());
    let travel = (rect.height() - thumb).max(0.0);
    let ratio = (model.view.sidebar_scroll / model.view.sidebar_max_scroll).clamp(0.0, 1.0);
    let thumb_top = rect.top + travel * ratio;
    let color = if state.pressed || state.hovered {
        pal.scroll_thumb_hover
    } else {
        pal.scroll_thumb
    };
    ctx.canvas.fill_rect(
        Rect::new(rect.left, thumb_top, rect.right, thumb_top + thumb),
        color,
    );
}

fn paint_sidebar_backdrop(ctx: &mut WidgetPaint<'_>, rect: Rect, _state: &WidgetState) {
    let pal = ctx.palette;
    for index in 0..ctx.dirty.len() {
        let Some(clip) = rect.intersect(ctx.dirty[index]) else {
            continue;
        };
        ctx.canvas.push_clip(clip);
        ctx.canvas.fill_rect(rect, pal.sidebar);
        let logo = Rect::new(
            rect.left + 20.0,
            rect.top + 20.0,
            rect.right - 16.0,
            rect.top + 48.0,
        );
        ctx.text(logo, "Bamboo", TextStyleRole::Title, TextAlign::Left, pal.text);
        let subtitle = Rect::new(logo.left, logo.bottom + 2.0, logo.right, logo.bottom + 20.0);
        ctx.text(
            subtitle,
            crate::i18n::tr("音乐播放器"),
            TextStyleRole::Small,
            TextAlign::Left,
            pal.muted,
        );
        let footer = Rect::new(
            rect.left + 20.0,
            rect.bottom - 30.0,
            rect.right - 12.0,
            rect.bottom - 10.0,
        );
        ctx.text(
            footer,
            concat!("v", env!("CARGO_PKG_VERSION")),
            TextStyleRole::Small,
            TextAlign::Left,
            pal.muted,
        );
        ctx.canvas.pop_clip();
    }
}

fn paint_header(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    _state: &WidgetState,
    model: &ShellModel,
) {
    let pal = ctx.palette;
    let title = Rect::new(
        rect.left,
        rect.top + 10.0,
        rect.left + 360.0,
        rect.top + 42.0,
    );
    let subtitle = Rect::new(
        rect.left,
        rect.top + 38.0,
        model.view.header_subtitle_right.min(rect.right),
        rect.bottom - 4.0,
    );
    let divider = Rect::new(
        rect.left,
        rect.bottom - 1.0,
        rect.right,
        rect.bottom,
    );
    for index in 0..ctx.dirty.len() {
        let Some(clip) = rect.intersect(ctx.dirty[index]) else {
            continue;
        };
        ctx.canvas.push_clip(clip);
        ctx.text(
            title,
            &model.view.header_title,
            TextStyleRole::Title,
            TextAlign::Left,
            pal.text,
        );
        ctx.text(
            subtitle,
            &model.view.header_subtitle,
            TextStyleRole::Small,
            TextAlign::Left,
            pal.muted,
        );
        ctx.canvas.fill_rect(divider, pal.divider);
        ctx.canvas.pop_clip();
    }
}

fn paint_player_backdrop(ctx: &mut WidgetPaint<'_>, rect: Rect, _state: &WidgetState) {
    let pal = ctx.palette;
    for index in 0..ctx.dirty.len() {
        let Some(clip) = rect.intersect(ctx.dirty[index]) else {
            continue;
        };
        ctx.canvas.push_clip(clip);
        ctx.canvas.fill_rect(rect, pal.player);
        ctx.canvas.fill_rect(
            Rect::new(rect.left, rect.top, rect.right, rect.top + 1.0),
            pal.divider,
        );
        ctx.canvas.pop_clip();
    }
}

fn paint_cover(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    _state: &WidgetState,
    model: &ShellModel,
) {
    let pal = ctx.palette;
    ctx.canvas.fill_rect(rect, pal.cover);
    if let Some(id) = model.view.cover_id
        && ctx.image(rect, true, ImageId(id))
    {
        return;
    }
    ctx.text(
        rect,
        "♪",
        TextStyleRole::Title,
        TextAlign::Center,
        pal.muted,
    );
}

fn paint_track_text(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    _state: &WidgetState,
    model: &ShellModel,
) {
    let pal = ctx.palette;
    let title = Rect::new(rect.left, rect.top, rect.right, rect.top + 26.0);
    let artist = Rect::new(rect.left, rect.top + 26.0, rect.right, rect.top + 46.0);
    ctx.text(
        title,
        &model.view.track_title,
        TextStyleRole::Body,
        TextAlign::Left,
        pal.text,
    );
    ctx.text(
        artist,
        &model.view.track_artist,
        TextStyleRole::Small,
        TextAlign::Left,
        pal.muted,
    );
}

fn paint_time(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    _state: &WidgetState,
    text: &str,
    align: TextAlign,
) {
    ctx.text(
        rect,
        text,
        TextStyleRole::Small,
        align,
        ctx.palette.muted,
    );
}

fn paint_toast(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    _state: &WidgetState,
    model: &ShellModel,
) {
    let Some((text, error)) = model.view.toast.as_ref() else {
        return;
    };
    let pal = ctx.palette;
    ctx.canvas.fill_rect(rect, pal.card);
    let edge = if *error {
        Color::new(240, 90, 90)
    } else {
        pal.accent
    };
    ctx.canvas.fill_rect(
        Rect::new(rect.left, rect.top, rect.left + 3.0, rect.bottom),
        edge,
    );
    ctx.text(
        Rect::new(rect.left + 12.0, rect.top + 2.0, rect.right - 8.0, rect.bottom - 2.0),
        text,
        TextStyleRole::Small,
        TextAlign::Left,
        if *error { edge } else { pal.text },
    );
}

fn fixed_layout(app: &App) -> Vec<(WidgetId, Rect, bool)> {
    let layout = &app.layout;
    let mut out = Vec::with_capacity(NAV_ITEMS + 20);
    out.push((ID_SIDEBAR_BG, layout.sidebar, true));
    for index in 0..NAV_ITEMS {
        let item = app.nav_rect(index);
        let clipped = item
            .intersect(layout.nav_viewport)
            .unwrap_or_default();
        let visible = clipped.width() > 0.0 && clipped.height() > 0.0;
        out.push((NAV_WIDGET_IDS[index], clipped, visible));
    }
    let scrollbar = layout.nav_scrollbar.width() > 0.0 && app.sidebar_max_scroll() > 0.5;
    out.push((ID_SIDEBAR_SCROLLBAR, layout.nav_scrollbar, scrollbar));
    out.push((ID_HEADER, layout.header, true));
    out.push((ID_PLAYER_BG, layout.player, true));
    out.push((ID_COVER, layout.cover, true));
    out.push((ID_TRACK_TEXT, layout.track_text, true));
    out.push((ID_SHUFFLE, layout.shuffle, true));
    out.push((ID_PREV, layout.prev, true));
    out.push((ID_PLAY, layout.play, true));
    out.push((ID_NEXT, layout.next, true));
    out.push((ID_REPEAT, layout.repeat, true));
    let volume_rect = if layout.volume_slider.width() > 0.0 {
        Rect::new(
            layout.volume_slider.left - 8.0,
            layout.volume_slider.top - 11.0,
            layout.volume_slider.right + 8.0,
            layout.volume_slider.bottom + 11.0,
        )
    } else {
        Rect::default()
    };
    out.push((ID_VOLUME, volume_rect, layout.volume_slider.width() > 0.0));
    let progress_rect = layout.progress_hit;
    out.push((ID_PROGRESS, progress_rect, true));
    out.push((ID_MUTE, layout.mute, true));
    out.push((ID_SETTINGS, layout.player_settings, true));
    out.push((ID_PLAYLIST, layout.playlist, true));
    out.push((
        ID_MINI,
        layout.mini_player,
        layout.mini_player.width() > 0.0,
    ));
    out.push((
        ID_DESKTOP,
        layout.desktop_lyrics,
        layout.desktop_lyrics.width() > 0.0,
    ));
    out.push((ID_TIME_LEFT, layout.time_left, true));
    out.push((ID_TIME_RIGHT, layout.time_right, true));
    out.push((ID_TOAST, app.toast_rect(), app.toast_active()));
    out
}

fn player_focus_weights(app: &App) -> HashMap<WidgetId, i32> {
    let mut entries = vec![
        (ID_SHUFFLE, app.layout.shuffle),
        (ID_PREV, app.layout.prev),
        (ID_PLAY, app.layout.play),
        (ID_NEXT, app.layout.next),
        (ID_REPEAT, app.layout.repeat),
        (
            ID_MUTE,
            app.layout.mute,
        ),
        (ID_SETTINGS, app.layout.player_settings),
        (ID_MINI, app.layout.mini_player),
        (ID_DESKTOP, app.layout.desktop_lyrics),
        (ID_PLAYLIST, app.layout.playlist),
        (
            ID_VOLUME,
            app.layout.volume_slider,
        ),
        (ID_PROGRESS, app.layout.progress),
    ];
    entries.sort_by(|(_, a), (_, b)| {
        let a_center = a.top + a.height() * 0.5;
        let b_center = b.top + b.height() * 0.5;
        a_center
            .total_cmp(&b_center)
            .then_with(|| a.left.total_cmp(&b.left))
    });
    entries
        .into_iter()
        .enumerate()
        .map(|(index, (id, _))| (id, SHELL_FOCUS_WEIGHT_PLAYER + index as i32 * 10))
        .collect()
}

pub(crate) struct ShellUi {
    pub(crate) ui: Ui<ShellMsg>,
    pages: PageUi,
    edits: EditUi,
    model: Rc<RefCell<ShellModel>>,
    last_view: Option<ShellView>,
    rects: HashMap<WidgetId, Rect>,
    visible: HashMap<WidgetId, bool>,
    proxies: HashMap<Target, WidgetId>,
    proxy_targets: HashMap<WidgetId, Target>,
    proxy_info: HashMap<WidgetId, Rc<RefCell<A11yInfo>>>,
    last_app_focus: Option<Target>,
    cover_id: Option<u64>,
    cover_ready: bool,
    last_theme: Option<(ThemeSettings, bool)>,
    pointer_active: bool,
}

impl ShellUi {
    pub(crate) fn new(app: &App) -> Self {
        let view = compute_view(app);
        let model = Rc::new(RefCell::new(ShellModel {
            view: view.clone(),
        }));
        let mut ui: Ui<ShellMsg> = Ui::new();
        let layout_map: HashMap<WidgetId, (Rect, bool)> = fixed_layout(app)
            .into_iter()
            .map(|(id, rect, visible)| (id, (rect, visible)))
            .collect();
        let initial = |id: WidgetId| {
            layout_map
                .get(&id)
                .copied()
                .unwrap_or_else(|| (Rect::default(), true))
        };
        let weights = player_focus_weights(app);

        // Backdrops and static chrome first so controls paint above them.
        {
            let (rect, visible) = initial(ID_SIDEBAR_BG);
            ui.add_with(
                CustomWidget::new("shell-sidebar", paint_sidebar_backdrop)
                    .rect(rect)
                    .focusable(false)
                    .interactive(false),
                WidgetProps::new().visible(visible).focusable(false),
            );
        }
        for index in 0..NAV_ITEMS {
            let id = NAV_WIDGET_IDS[index];
            let (rect, visible) = initial(id);
            let model_paint = model.clone();
            let model_a11y = model.clone();
            let widget = CustomWidget::new(id.name(), move |ctx, rect, state| {
                let model = model_paint.borrow();
                paint_nav(ctx, rect, state, &model, index);
            })
            .rect(rect)
            .focusable(true)
            .interactive(true)
            .cursor(Cursor::Hand)
            .a11y_fn(move || nav_a11y(&model_a11y, index))
            .input(move |_rect, input| match input {
                WidgetInput::ClickAt(_) | WidgetInput::Activate => Some(ShellMsg::Navigate(index)),
                _ => None,
            });
            ui.add_with(
                widget,
                WidgetProps::new()
                    .visible(visible)
                    .focus_order(SHELL_FOCUS_WEIGHT_NAV + index as i32),
            );
        }
        {
            let (rect, visible) = initial(ID_SIDEBAR_SCROLLBAR);
            let model_paint = model.clone();
            let widget = CustomWidget::new("shell-sidebar-scrollbar", move |ctx, rect, state| {
                let model = model_paint.borrow();
                paint_sidebar(ctx, rect, state, &model);
            })
            .rect(rect)
            .focusable(false)
            .interactive(true)
            .cursor(Cursor::Arrow)
            .input(|_rect, input| match input {
                WidgetInput::PressAt(pos) | WidgetInput::DragTo(pos) => {
                    Some(ShellMsg::SidebarScroll(pos.y))
                }
                _ => None,
            });
            ui.add_with(
                widget,
                WidgetProps::new().visible(visible).focusable(false),
            );
        }
        {
            let (rect, visible) = initial(ID_HEADER);
            let model_paint = model.clone();
            ui.add_with(
                CustomWidget::new("shell-header", move |ctx, rect, state| {
                    let model = model_paint.borrow();
                    paint_header(ctx, rect, state, &model);
                })
                .rect(rect)
                .focusable(false)
                .interactive(false),
                WidgetProps::new().visible(visible).focusable(false),
            );
        }
        {
            let (rect, visible) = initial(ID_PLAYER_BG);
            ui.add_with(
                CustomWidget::new("shell-player", paint_player_backdrop)
                    .rect(rect)
                    .focusable(false)
                    .interactive(false),
                WidgetProps::new().visible(visible).focusable(false),
            );
        }

        // Player bar cover / track info (click jumps to Now Playing).
        {
            let (rect, visible) = initial(ID_COVER);
            let model_paint = model.clone();
            let widget = CustomWidget::new("shell-cover", move |ctx, rect, state| {
                let model = model_paint.borrow();
                paint_cover(ctx, rect, state, &model);
            })
            .rect(rect)
            .focusable(false)
            .interactive(true)
            .cursor(Cursor::Hand)
            .input(|_rect, input| match input {
                WidgetInput::ClickAt(_) => Some(ShellMsg::NowPlayingInfo),
                _ => None,
            });
            ui.add_with(
                widget,
                WidgetProps::new().visible(visible).focusable(false),
            );
        }
        {
            let (rect, visible) = initial(ID_TRACK_TEXT);
            let model_paint = model.clone();
            let widget = CustomWidget::new("shell-track", move |ctx, rect, state| {
                let model = model_paint.borrow();
                paint_track_text(ctx, rect, state, &model);
            })
            .rect(rect)
            .focusable(false)
            .interactive(true)
            .cursor(Cursor::Hand)
            .input(|_rect, input| match input {
                WidgetInput::ClickAt(_) => Some(ShellMsg::NowPlayingInfo),
                _ => None,
            });
            ui.add_with(
                widget,
                WidgetProps::new().visible(visible).focusable(false),
            );
        }

        let add_icon = |ui: &mut Ui<ShellMsg>,
                        id: WidgetId,
                        msg: ShellMsg,
                        glyph: fn(&ShellModel) -> &'static str,
                        role: fn() -> TextStyleRole,
                        active: fn(&ShellModel) -> bool,
                        name: fn(&ShellModel) -> String| {
            let (rect, visible) = initial(id);
            let weight = weights.get(&id).copied().unwrap_or(SHELL_FOCUS_WEIGHT_PLAYER);
            let model_paint = model.clone();
            let model_a11y = model.clone();
            let widget = CustomWidget::new(id.name(), move |ctx, rect, state| {
                let model = model_paint.borrow();
                paint_icon_button(ctx, rect, state, glyph(&model), role(), active(&model));
            })
            .rect(rect)
            .focusable(true)
            .interactive(true)
            .cursor(Cursor::Hand)
            .a11y_fn(move || {
                let model = model_a11y.borrow();
                let name = name(&model);
                let mut info = A11yInfo::new(A11yRole::Button, name);
                info.selected = Some(active(&model));
                Some(info)
            })
            .input(move |_rect, input| match input {
                WidgetInput::ClickAt(_) | WidgetInput::Activate => Some(msg),
                _ => None,
            });
            ui.add_with(
                widget,
                WidgetProps::new().visible(visible).focus_order(weight),
            );
        };

        add_icon(
            &mut ui,
            ID_SHUFFLE,
            ShellMsg::Shuffle,
            |_m| "\u{E8B1}",
            || TextStyleRole::Glyph,
            |m| m.view.shuffle,
            |m| {
                crate::i18n::format_template(
                    "随机播放：{}",
                    &[&crate::i18n::tr(if m.view.shuffle { "开" } else { "关" })],
                )
            },
        );
        add_icon(
            &mut ui,
            ID_PREV,
            ShellMsg::Prev,
            |_m| "\u{E892}",
            || TextStyleRole::Glyph,
            |_m| false,
            |_m| crate::i18n::tr("上一首").to_string(),
        );
        {
            let (rect, visible) = initial(ID_PLAY);
            let weight = weights.get(&ID_PLAY).copied().unwrap_or(SHELL_FOCUS_WEIGHT_PLAYER);
            let model_paint = model.clone();
            let model_a11y = model.clone();
            let widget = CustomWidget::new("shell-play", move |ctx, rect, state| {
                let model = model_paint.borrow();
                paint_play_button(ctx, rect, state, model.view.playing);
            })
            .rect(rect)
            .focusable(true)
            .interactive(true)
            .cursor(Cursor::Hand)
            .a11y_fn(move || {
                let model = model_a11y.borrow();
                let name = crate::i18n::tr(if model.view.playing { "暂停" } else { "播放" });
                Some(A11yInfo::new(A11yRole::Button, name))
            })
            .input(|_rect, input| match input {
                WidgetInput::ClickAt(_) | WidgetInput::Activate => Some(ShellMsg::Play),
                _ => None,
            });
            ui.add_with(
                widget,
                WidgetProps::new().visible(visible).focus_order(weight),
            );
        }
        add_icon(
            &mut ui,
            ID_NEXT,
            ShellMsg::Next,
            |_m| "\u{E893}",
            || TextStyleRole::Glyph,
            |_m| false,
            |_m| crate::i18n::tr("下一首").to_string(),
        );
        add_icon(
            &mut ui,
            ID_REPEAT,
            ShellMsg::Repeat,
            |m| if m.view.repeat_one { "\u{E8ED}" } else { "\u{E8EE}" },
            || TextStyleRole::Glyph,
            |m| m.view.repeat_on,
            |m| {
                let mode = match (m.view.repeat_on, m.view.repeat_one) {
                    (false, _) => crate::i18n::tr("关闭"),
                    (true, false) => crate::i18n::tr("列表循环"),
                    (true, true) => crate::i18n::tr("单曲循环"),
                };
                crate::i18n::format_template("循环模式：{}", &[&mode])
            },
        );

        // Built-in Slider widgets for volume and progress.
        {
            let (rect, visible) = initial(ID_VOLUME);
            let weight = weights.get(&ID_VOLUME).copied().unwrap_or(SHELL_FOCUS_WEIGHT_PLAYER);
            let widget = Slider::new("shell-volume", view.volume.clamp(0.0, 1.0), 0.0..=1.0, |value| {
                ShellMsg::Volume(value)
            })
            .step(0.05)
            .on_drag(|value| ShellMsg::Volume(value))
            .corner_radius(2.0);
            ui.add_with(
                widget,
                WidgetProps::new()
                    .visible(visible)
                    .focus_order(weight)
                    .name(crate::i18n::tr("音量").to_string()),
            );
            ui.set_rect(ID_VOLUME, rect);
        }
        {
            let (rect, visible) = initial(ID_PROGRESS);
            let weight = weights.get(&ID_PROGRESS).copied().unwrap_or(SHELL_FOCUS_WEIGHT_PLAYER);
            let max = if view.duration > 0.5 { view.duration } else { 1.0 };
            let widget = Slider::new(
                "shell-progress",
                view.progress_position.clamp(0.0, max),
                0.0..=max,
                |value| ShellMsg::ProgressCommit(value),
            )
            .step(view.seek_step)
            .on_drag_start(|value| ShellMsg::ProgressPreview(value))
            .on_drag(|value| ShellMsg::ProgressPreview(value))
            .corner_radius(2.0);
            ui.add_with(
                widget,
                WidgetProps::new()
                    .visible(visible)
                    .focus_order(weight)
                    .name(crate::i18n::tr("播放进度").to_string()),
            );
            ui.set_rect(ID_PROGRESS, rect);
        }
        add_icon(
            &mut ui,
            ID_MUTE,
            ShellMsg::Mute,
            |m| if m.view.muted { "\u{E74F}" } else { "\u{E767}" },
            || TextStyleRole::Glyph,
            |m| m.view.muted,
            |m| {
                crate::i18n::tr(if m.view.muted { "取消静音" } else { "静音" }).to_string()
            },
        );
        add_icon(
            &mut ui,
            ID_SETTINGS,
            ShellMsg::PlaySettings,
            |_m| "\u{E713}",
            || TextStyleRole::Glyph,
            |m| m.view.panel_open,
            |_m| crate::i18n::tr("播放设置").to_string(),
        );
        add_icon(
            &mut ui,
            ID_PLAYLIST,
            ShellMsg::Playlist,
            |_m| "\u{E8FD}",
            || TextStyleRole::Glyph,
            |_m| false,
            |_m| crate::i18n::tr("播放列表").to_string(),
        );
        add_icon(
            &mut ui,
            ID_MINI,
            ShellMsg::MiniPlayer,
            |_m| "\u{E8A7}",
            || TextStyleRole::Glyph,
            |m| m.view.mini_player,
            |_m| crate::i18n::tr("迷你播放器").to_string(),
        );
        add_icon(
            &mut ui,
            ID_DESKTOP,
            ShellMsg::DesktopLyrics,
            |_m| "词",
            || TextStyleRole::Body,
            |m| m.view.desktop_lyrics,
            |_m| crate::i18n::tr("桌面歌词").to_string(),
        );

        // Time labels.
        {
            let (rect, visible) = initial(ID_TIME_LEFT);
            let model_paint = model.clone();
            ui.add_with(
                CustomWidget::new("shell-time-left", move |ctx, rect, state| {
                    let model = model_paint.borrow();
                    paint_time(ctx, rect, state, &model.view.time_left, TextAlign::Left);
                })
                .rect(rect)
                .focusable(false)
                .interactive(false),
                WidgetProps::new().visible(visible).focusable(false),
            );
        }
        {
            let (rect, visible) = initial(ID_TIME_RIGHT);
            let model_paint = model.clone();
            ui.add_with(
                CustomWidget::new("shell-time-right", move |ctx, rect, state| {
                    let model = model_paint.borrow();
                    paint_time(ctx, rect, state, &model.view.time_right, TextAlign::Right);
                })
                .rect(rect)
                .focusable(false)
                .interactive(false),
                WidgetProps::new().visible(visible).focusable(false),
            );
        }
        let pages = PageUi::new(app);
        pages.add_widgets(&mut ui);
        let edits = EditUi::new();
        edits.add_widgets(&mut ui);

        // Toast paints last so it stays above the shell chrome.
        {
            let (rect, visible) = initial(ID_TOAST);
            let model_paint = model.clone();
            ui.add_with(
                CustomWidget::new("shell-toast", move |ctx, rect, state| {
                    let model = model_paint.borrow();
                    paint_toast(ctx, rect, state, &model);
                })
                .rect(rect)
                .focusable(false)
                .interactive(false),
                WidgetProps::new().visible(visible).focusable(false),
            );
        }

        let mut rects = HashMap::new();
        let mut visible_map = HashMap::new();
        for (id, rect, visible) in fixed_layout(app) {
            rects.insert(id, rect);
            visible_map.insert(id, visible);
        }

        let cover_id = view.cover_id;
        let mut this = Self {
            ui,
            pages,
            edits,
            model,
            last_view: None,
            rects,
            visible: visible_map,
            proxies: HashMap::new(),
            proxy_targets: HashMap::new(),
            proxy_info: HashMap::new(),
            last_app_focus: None,
            cover_id: None,
            cover_ready: false,
            last_theme: None,
            pointer_active: false,
        };
        this.register_cover(app, cover_id);
        this
    }

    fn register_cover(&mut self, app: &App, cover_id: Option<u64>) {
        if self.cover_id == cover_id {
            return;
        }
        if let Some(old) = self.cover_id {
            self.ui.remove_image(ImageId(old));
        }
        self.cover_id = cover_id;
        self.cover_ready = false;
        if cover_id.is_some()
            && let Some((image, _)) = app.current_cover()
            && let Some(ui_image) = UiImage::new(
                ImageId(image.id),
                image.size[0] as u32,
                image.size[1] as u32,
                image.pixels.clone(),
            )
        {
            self.ui.set_image(ui_image);
            self.cover_ready = true;
        }
    }

    fn update_sliders(&mut self, view: &ShellView) {
        let max = if view.duration > 0.5 {
            view.duration
        } else {
            1.0
        };
        let step = view.seek_step.max(0.05);
        self.ui.edit_widget::<Slider<ShellMsg>>(ID_PROGRESS, |slider| {
            let range_changed = slider.set_range(0.0, max);
            let step_changed = slider.set_step(step);
            range_changed || step_changed
        });
        let dragging_progress =
            self.ui
                .with_widget::<Slider<ShellMsg>, _>(ID_PROGRESS, |slider| slider.is_dragging())
                .unwrap_or(false);
        if !dragging_progress {
            let target = view
                .progress_position
                .clamp(0.0, view.duration.max(0.0))
                .min(max);
            let current = self
                .ui
                .with_widget::<Slider<ShellMsg>, _>(ID_PROGRESS, |slider| slider.value())
                .unwrap_or(f32::NAN);
            if !(current - target).abs().is_finite() || (current - target).abs() > 0.0005 {
                self.ui.set_value(ID_PROGRESS, target);
            }
        }
        let dragging_volume =
            self.ui
                .with_widget::<Slider<ShellMsg>, _>(ID_VOLUME, |slider| slider.is_dragging())
                .unwrap_or(false);
        if !dragging_volume {
            let target = view.volume.clamp(0.0, 1.0);
            let current = self
                .ui
                .with_widget::<Slider<ShellMsg>, _>(ID_VOLUME, |slider| slider.value())
                .unwrap_or(f32::NAN);
            if !(current - target).abs().is_finite() || (current - target).abs() > 0.0005 {
                self.ui.set_value(ID_VOLUME, target);
            }
        }
    }

    fn update_model(&mut self, app: &App) -> ShellView {
        let mut view = compute_view(app);
        self.register_cover(app, view.cover_id);
        if !self.cover_ready {
            view.cover_id = None;
        }
        if let Ok(mut model) = self.model.try_borrow_mut() {
            model.view = view.clone();
        }
        self.update_sliders(&view);
        view
    }

    /// Refresh the paint model without touching the window (called from the
    /// host paint callback, after event-time sync has already run).
    pub(crate) fn sync_view(&mut self, app: &App) {
        let _ = self.update_model(app);
    }

    fn place(
        &mut self,
        id: WidgetId,
        rect: Rect,
        visible: bool,
        sink: &mut WindowHandle<'_>,
    ) {
        let old_rect = self.rects.get(&id).copied().unwrap_or_default();
        let old_visible = self.visible.get(&id).copied().unwrap_or(true);
        if old_visible != visible {
            self.ui.set_visible(id, visible, sink);
            self.visible.insert(id, visible);
            sink.invalidate(old_rect.union(rect));
        }
        if old_rect != rect {
            self.ui.set_rect(id, rect);
            self.rects.insert(id, rect);
            if visible {
                sink.invalidate(old_rect.union(rect));
            }
            self.ui.mark_dirty(id);
        }
    }

    fn update_layout(&mut self, app: &App, sink: &mut WindowHandle<'_>) {
        for (id, rect, visible) in fixed_layout(app) {
            self.place(id, rect, visible, sink);
        }
    }

    fn update_theme(&mut self, app: &App, sink: &mut WindowHandle<'_>) {
        let theme = crate::theme::crate_theme_settings(&app.core.settings.theme);
        let dark = crate::theme::resolve_dark(app.core.settings.theme.mode);
        let key = (theme.clone(), dark);
        if self.last_theme.as_ref() == Some(&key) {
            return;
        }
        self.last_theme = Some(key);
        sink.set_theme(theme, dark);
    }

    fn mark_view_changes(&mut self, old: Option<&ShellView>, new: &ShellView) {
        let Some(old) = old else {
            for id in [
                ID_SIDEBAR_BG,
                ID_SIDEBAR_SCROLLBAR,
                ID_HEADER,
                ID_PLAYER_BG,
                ID_COVER,
                ID_TRACK_TEXT,
                ID_SHUFFLE,
                ID_PREV,
                ID_PLAY,
                ID_NEXT,
                ID_REPEAT,
                ID_VOLUME,
                ID_PROGRESS,
                ID_MUTE,
                ID_SETTINGS,
                ID_PLAYLIST,
                ID_MINI,
                ID_DESKTOP,
                ID_TIME_LEFT,
                ID_TIME_RIGHT,
                ID_TOAST,
            ] {
                self.ui.mark_dirty(id);
            }
            for id in NAV_WIDGET_IDS {
                self.ui.mark_dirty(id);
            }
            return;
        };
        if old.page_index != new.page_index
            || old.header_title != new.header_title
            || old.header_subtitle != new.header_subtitle
        {
            self.ui.mark_dirty(ID_HEADER);
        }
        if old.page_index != new.page_index
            || old.external_drag_highlight != new.external_drag_highlight
            || old.sidebar_scroll != new.sidebar_scroll
            || old.sidebar_max_scroll != new.sidebar_max_scroll
        {
            for id in NAV_WIDGET_IDS {
                self.ui.mark_dirty(id);
            }
            self.ui.mark_dirty(ID_SIDEBAR_SCROLLBAR);
        }
        if old.track_title != new.track_title
            || old.track_artist != new.track_artist
            || old.cover_id != new.cover_id
        {
            self.ui.mark_dirty(ID_COVER);
            self.ui.mark_dirty(ID_TRACK_TEXT);
        }
        if old.playing != new.playing {
            self.ui.mark_dirty(ID_PLAY);
        }
        if old.shuffle != new.shuffle {
            self.ui.mark_dirty(ID_SHUFFLE);
        }
        if old.repeat_on != new.repeat_on || old.repeat_one != new.repeat_one {
            self.ui.mark_dirty(ID_REPEAT);
        }
        if old.muted != new.muted {
            self.ui.mark_dirty(ID_MUTE);
        }
        if old.panel_open != new.panel_open {
            self.ui.mark_dirty(ID_SETTINGS);
        }
        if old.desktop_lyrics != new.desktop_lyrics {
            self.ui.mark_dirty(ID_DESKTOP);
        }
        if old.mini_player != new.mini_player {
            self.ui.mark_dirty(ID_MINI);
        }
        if old.time_left != new.time_left {
            self.ui.mark_dirty(ID_TIME_LEFT);
        }
        if old.time_right != new.time_right {
            self.ui.mark_dirty(ID_TIME_RIGHT);
        }
        if old.toast != new.toast {
            self.ui.mark_dirty(ID_TOAST);
        }
        if old.volume != new.volume {
            self.ui.mark_dirty(ID_MUTE);
        }
    }

    pub(crate) fn edit_hit(&self, pos: Point) -> bool {
        self.edits.hit(&self.ui, pos)
    }

    pub(crate) fn clear_focus(&mut self, sink: &mut WindowHandle<'_>) -> bool {
        self.ui.clear_focus(sink)
    }

    pub(crate) fn focus_id(&self) -> Option<WidgetId> {
        self.ui.focus_id()
    }

    pub(crate) fn focus_target(&self) -> Option<Target> {
        self.ui
            .focus_id()
            .and_then(|id| self.proxy_targets.get(&id).copied())
    }

    pub(crate) fn is_adjusting_progress(&self) -> bool {
        self.ui.adjusting() && self.ui.focus_id() == Some(ID_PROGRESS)
    }

    pub(crate) fn is_adjusting_volume(&self) -> bool {
        self.ui.adjusting() && self.ui.focus_id() == Some(ID_VOLUME)
    }

    pub(crate) fn is_pointer_active(&self) -> bool {
        self.pointer_active
    }

    fn sync_proxies(&mut self, app: &App, sink: &mut WindowHandle<'_>) {
        let targets = app.focus_targets();
        let wanted: HashSet<Target> = targets.iter().copied().collect();
        let stale: Vec<Target> = self
            .proxies
            .keys()
            .copied()
            .filter(|target| !wanted.contains(target))
            .collect();
        for target in stale {
            if let Some(id) = self.proxies.remove(&target) {
                self.ui.remove(id, sink);
                self.proxy_targets.remove(&id);
                self.proxy_info.remove(&id);
            }
        }
        for (order, target) in targets.into_iter().enumerate() {
            let id = if let Some(id) = self.proxies.get(&target).copied() {
                id
            } else {
                let key = format!("page:{target:?}");
                let id = WidgetId::intern(&key);
                let info = Rc::new(RefCell::new(
                    crate::accessibility::target_a11y_info(app, target),
                ));
                let info_fn = info.clone();
                let widget = CustomWidget::new(id.name(), |_, _, _| {})
                    .rect(app.target_rect(target))
                    .focusable(true)
                    .interactive(false)
                    .a11y_fn(move || Some(info_fn.borrow().clone()))
                    .input(move |_rect, input| match input {
                        WidgetInput::Activate => Some(ShellMsg::LegacyActivate(target)),
                        _ => None,
                    });
                self.ui
                    .add_with(widget, WidgetProps::new().focus_order(SHELL_FOCUS_WEIGHT_PAGE + order as i32 * 10));
                self.proxies.insert(target, id);
                self.proxy_targets.insert(id, target);
                self.proxy_info.insert(id, info);
                id
            };
            self.ui
                .set_focus_order(id, SHELL_FOCUS_WEIGHT_PAGE + order as i32 * 10);
            let rect = app.target_rect(target);
            let old_rect = self.rects.insert(id, rect);
            self.ui.set_rect(id, rect);
            if let Some(old) = old_rect
                && old != rect
            {
                sink.invalidate(old.union(rect));
            }
        }
    }

    /// Full state sync run after every event / timer / callback. Layout,
    /// widget display properties, page-focus proxies and focus ownership are
    /// reconciled here and the accumulated damage is flushed to the window.
    pub(crate) fn sync(
        &mut self,
        app: &mut App,
        hwnd: HWND,
        sink: &mut WindowHandle<'_>,
    ) {
        self.update_theme(app, sink);
        let old = self.last_view.clone();
        let view = self.update_model(app);
        self.update_layout(app, sink);
        self.mark_view_changes(old.as_ref(), &view);
        let protected_cover = self.cover_id;
        self.pages.sync(app, &mut self.ui, sink, protected_cover);
        self.edits.sync(app, hwnd, &mut self.ui, sink);
        self.sync_proxies(app, sink);

        let app_focus = app.keyboard_focus();
        if app_focus != self.last_app_focus {
            match app_focus {
                Some(target) => {
                    if let Some(id) = self.proxies.get(&target).copied() {
                        self.ui.set_focus(id, sink);
                        self.ui.show_focus_ring(true, sink);
                    }
                }
                None => {
                    if self.focus_target().is_some() {
                        self.ui.clear_focus(sink);
                    }
                }
            }
            self.last_app_focus = app_focus;
        } else {
            let ui_target = self.focus_target();
            if ui_target != app.keyboard_focus() {
                app.set_keyboard_focus_from_ui(hwnd, ui_target);
                self.last_app_focus = ui_target;
                // Focusing a row/settings target may scroll the page; rebuild
                // the proxies once so their rects match the new scroll.
                self.sync_proxies(app, sink);
            }
        }
        self.ui.flush_damage(sink);
        self.last_view = Some(view);
    }

    pub(crate) fn reveal_gamepad_focus(
        &mut self,
        app: &App,
        sink: &mut WindowHandle<'_>,
    ) -> bool {
        if self.ui.focus_id().is_some() {
            return false;
        }
        let target = if app.page == Page::Settings && app.settings_tab != SettingsTab::Library {
            self.proxies.get(&Target::SettingsRow(0)).copied()
        } else if app.page == Page::Queue && app.row_count() > 0 {
            Some(crate::pages::ID_QUEUE_LIST)
        } else if app.page_shows_rows() && app.row_count() > 0 {
            let (first, last) = app.visible_rows();
            if first < last {
                self.proxies.get(&Target::Row(first)).copied()
            } else {
                Some(ID_PLAY)
            }
        } else {
            Some(ID_PLAY)
        };
        let Some(id) = target else {
            return false;
        };
        if self.ui.set_focus(id, sink) {
            self.ui.show_focus_ring(true, sink);
            self.ui.flush_damage(sink);
            true
        } else {
            false
        }
    }

    pub(crate) fn drain_messages(&mut self) -> Vec<ShellMsg> {
        self.ui.drain_messages()
    }

    pub(crate) fn pointer_move(&mut self, pos: Point, sink: &mut WindowHandle<'_>) -> bool {
        self.ui.pointer_move(pos, sink)
    }

    pub(crate) fn pointer_down(&mut self, pos: Point, sink: &mut WindowHandle<'_>) -> bool {
        let handled = self.ui.pointer_down(pos, sink);
        if handled {
            self.pointer_active = true;
        }
        handled
    }

    pub(crate) fn pointer_up(&mut self, pos: Point, sink: &mut WindowHandle<'_>) -> bool {
        let was_active = self.pointer_active;
        self.pointer_active = false;
        if was_active {
            self.ui.pointer_up(pos, sink);
            true
        } else {
            false
        }
    }

    pub(crate) fn pointer_leave(&mut self, sink: &mut WindowHandle<'_>) {
        self.ui.pointer_leave(sink);
        self.pointer_active = false;
    }

    pub(crate) fn key(&mut self, key: KeyEvent, sink: &mut WindowHandle<'_>) -> bool {
        self.ui.key(key, sink)
    }

    pub(crate) fn wheel(&mut self, pos: Point, delta: f32, sink: &mut WindowHandle<'_>) -> bool {
        self.ui.wheel(pos, delta, sink)
    }

    pub(crate) fn char(&mut self, ch: char, sink: &mut WindowHandle<'_>) -> bool {
        self.ui.char(ch, sink)
    }

    pub(crate) fn ime_compose(
        &mut self,
        text: &str,
        cursor: usize,
        sink: &mut WindowHandle<'_>,
    ) -> bool {
        self.ui.ime_compose(text, cursor, sink)
    }

    pub(crate) fn ime_commit(&mut self, text: &str, sink: &mut WindowHandle<'_>) -> bool {
        self.ui.ime_commit(text, sink)
    }

    pub(crate) fn ime_delete_surrounding(
        &mut self,
        offset: i32,
        nchars: usize,
        sink: &mut WindowHandle<'_>,
    ) -> bool {
        self.ui.ime_delete_surrounding(offset, nchars, sink)
    }

    pub(crate) fn key_up(
        &mut self,
        key: KeyEvent,
        sink: &mut WindowHandle<'_>,
    ) -> bool {
        self.ui.key_up(key, sink)
    }

    pub(crate) fn finish_inline_edit(
        &mut self,
        commit: bool,
        sink: &mut WindowHandle<'_>,
    ) -> Option<ShellMsg> {
        self.ui.finish_inline_edit(commit, sink)
    }

    pub(crate) fn edit_text(&self, field: EditField) -> String {
        self.edits.text(&self.ui, field)
    }

    pub(crate) fn text_editing(&self) -> bool {
        self.edits.is_editing(&self.ui)
    }

    pub(crate) fn focus_is_text_field(&self) -> bool {
        self.edits.focus_is_field(&self.ui)
    }

    pub(crate) fn focused_edit_field(&self) -> Option<EditField> {
        self.edits.focused_field(&self.ui)
    }

    pub(crate) fn open_number_edit(
        &mut self,
        app: &App,
        text: &str,
        sink: &mut WindowHandle<'_>,
    ) -> bool {
        self.edits.open_number(app, text, &mut self.ui, sink)
    }

    pub(crate) fn open_text_edit(
        &mut self,
        app: &App,
        text: &str,
        sink: &mut WindowHandle<'_>,
    ) -> bool {
        self.edits.open_text(app, text, &mut self.ui, sink)
    }

    pub(crate) fn apply_a11y(
        &mut self,
        action: &bamboo_native_ui::A11yAction,
        sink: &mut WindowHandle<'_>,
    ) -> (bool, Option<ShellMsg>) {
        let had_focus = self.ui.focus_id();
        let message = self.ui.apply_a11y(action, sink);
        (self.ui.focus_id() != had_focus, message)
    }

    /// Refresh the accessibility descriptions of the mirrored page targets.
    /// Called lazily when UIA asks for the tree so per-tick sync stays cheap.
    pub(crate) fn refresh_proxy_a11y(&mut self, app: &App) {
        for (target, id) in self.proxies.iter() {
            if let Some(slot) = self.proxy_info.get(id) {
                *slot.borrow_mut() = crate::accessibility::target_a11y_info(app, *target);
            }
        }
    }

    pub(crate) fn a11y_nodes(&self) -> Vec<bamboo_native_ui::A11yNode> {
        self.ui.a11y_nodes()
    }
}
