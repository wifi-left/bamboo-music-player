//! Ticket 09: simple pages (Search, Discover, Statistics, Smart, Duplicates,
//! Downloads) hosted on the crate `Ui`/`Widget` model.
//!
//! The page widgets paint through the crate `Painter`/`Canvas` into the host
//! back buffer and receive input through `Ui`, while the legacy `App` keeps
//! owning all business state and commands. Lists stay virtualized: the paint
//! model only holds the visible rows, refreshed after every state sync.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bamboo_native_ui::widgets::PlaylistView;
use bamboo_native_ui::{
    A11yInfo, A11yRole, Color, Cursor, ImageId, Point, Rect, Row, TextAlign, TextOverflow,
    TextStyleRole, Ui, UiImage, Widget, WidgetId, WidgetInput, WidgetPaint, WidgetProps,
    WidgetState,
};

use crate::app::{App, Page};
use crate::layout;
use crate::ui::DownloadAction;

const ID_STATS_BG: WidgetId = WidgetId::new("page-stats-bg");
const ID_SEARCH_PAGER: WidgetId = WidgetId::new("page-search-pager");
const ID_PLACEHOLDER: WidgetId = WidgetId::new("page-placeholder");
const ID_WALL: WidgetId = WidgetId::new("page-wall");
const ID_LIST: WidgetId = WidgetId::new("page-list");
pub(crate) const ID_QUEUE_LIST: WidgetId = WidgetId::new("page-queue-list");

const PAGE_BUTTON_IDS: [WidgetId; PageButtonKind::COUNT] = [
    WidgetId::new("page-btn-search-kind"),
    WidgetId::new("page-btn-search-queue"),
    WidgetId::new("page-btn-search-random"),
    WidgetId::new("page-btn-search-prev"),
    WidgetId::new("page-btn-search-next"),
    WidgetId::new("page-btn-search-wall"),
    WidgetId::new("page-btn-discover-refresh"),
    WidgetId::new("page-btn-stats-refresh"),
    WidgetId::new("page-btn-stats-reset"),
    WidgetId::new("page-btn-smart-kind"),
    WidgetId::new("page-btn-dupe-mode"),
    WidgetId::new("page-btn-downloads-clean"),
    WidgetId::new("page-btn-downloads-clear"),
    WidgetId::new("page-btn-queue-import"),
    WidgetId::new("page-btn-queue-export"),
    WidgetId::new("page-btn-queue-clear"),
];

/// A page-level button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PageButtonKind {
    SearchKind,
    SearchQueueAll,
    SearchRandom,
    SearchPrev,
    SearchNext,
    SearchWall,
    DiscoverRefresh,
    StatsRefresh,
    StatsReset,
    SmartKind,
    DuplicateMode,
    DownloadsCleanPart,
    DownloadsClearFinished,
    QueueImport,
    QueueExport,
    QueueClear,
}

impl PageButtonKind {
    pub(crate) const ALL: [Self; 16] = [
        Self::SearchKind,
        Self::SearchQueueAll,
        Self::SearchRandom,
        Self::SearchPrev,
        Self::SearchNext,
        Self::SearchWall,
        Self::DiscoverRefresh,
        Self::StatsRefresh,
        Self::StatsReset,
        Self::SmartKind,
        Self::DuplicateMode,
        Self::DownloadsCleanPart,
        Self::DownloadsClearFinished,
        Self::QueueImport,
        Self::QueueExport,
        Self::QueueClear,
    ];
    pub(crate) const COUNT: usize = Self::ALL.len();

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|kind| *kind == self)
            .unwrap_or(0)
    }

    fn weight(self) -> i32 {
        match self {
            Self::SearchKind => 1002,
            Self::SearchQueueAll => 1004,
            Self::SearchRandom => 1006,
            Self::SearchPrev => 1900,
            Self::SearchNext => 1905,
            Self::SearchWall => 1910,
            Self::DiscoverRefresh => 900,
            Self::StatsRefresh => 900,
            Self::StatsReset => 910,
            Self::SmartKind => 900,
            Self::DuplicateMode => 900,
            Self::DownloadsCleanPart => 900,
            Self::DownloadsClearFinished => 910,
            Self::QueueImport => 1000,
            Self::QueueExport => 1005,
            Self::QueueClear => 1010,
        }
    }
}

/// Messages emitted by the migrated page widgets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PageMsg {
    Button(PageButtonKind),
    ActivateRow(usize),
    DownloadAction(usize, DownloadAction),
    WallActivate(usize),
    ScrollRows(f32),
    ScrollToY(f32),
    QueueActivate(usize),
    QueueReorder(usize, usize),
}

#[derive(Clone, Debug, PartialEq)]
struct ButtonView {
    label: String,
    visible: bool,
    enabled: bool,
    active: bool,
}

impl Default for ButtonView {
    fn default() -> Self {
        Self {
            label: String::new(),
            visible: false,
            enabled: true,
            active: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct ActionView {
    kind: DownloadAction,
    rect: Rect,
    label: String,
    enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct DownloadView {
    detail: String,
    error: bool,
    active: bool,
    progress: Option<f32>,
    actions: Vec<ActionView>,
}

#[derive(Clone, Debug, PartialEq)]
struct RowView {
    index: usize,
    rect: Rect,
    title: String,
    subtitle: String,
    trailing: String,
    current: bool,
    missing: bool,
    header: bool,
    cover_id: Option<u64>,
    download: Option<DownloadView>,
}

#[derive(Clone, Debug, PartialEq)]
struct WallCardView {
    index: usize,
    rect: Rect,
    title: String,
    artist: String,
    cover_id: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
struct PlaceholderView {
    rect: Rect,
    title: String,
    title_rect: Rect,
    hint: String,
    hint_rect: Rect,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct StatsView {
    summary: Vec<(Rect, String, String)>,
    recent_header: Rect,
    artists_header: Rect,
    tracks_header: Rect,
    recent_panel: Rect,
    artists_panel: Rect,
    tracks_panel: Rect,
    recent_empty: bool,
    artists_empty: bool,
    tracks_empty: bool,
    artist_rows: Vec<(Rect, String, String)>,
    track_rows: Vec<(Rect, String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
struct PageView {
    page: Page,
    list_area: Rect,
    scrollbar: Rect,
    scroll: f32,
    scroll_max: f32,
    content_height: f32,
    rows: Vec<RowView>,
    wall_active: bool,
    wall_cards: Vec<WallCardView>,
    wall_content_height: f32,
    wall_scroll_max: f32,
    stats: StatsView,
    placeholder: Option<PlaceholderView>,
    pager_rect: Rect,
    pager_label: String,
    pager_label_rect: Rect,
    pager_size: String,
    pager_size_rect: Rect,
    buttons: Vec<ButtonView>,
}

impl Default for PageView {
    fn default() -> Self {
        Self {
            page: Page::NowPlaying,
            list_area: Rect::default(),
            scrollbar: Rect::default(),
            scroll: 0.0,
            scroll_max: 0.0,
            content_height: 0.0,
            rows: Vec::new(),
            wall_active: false,
            wall_cards: Vec::new(),
            wall_content_height: 0.0,
            wall_scroll_max: 0.0,
            stats: StatsView::default(),
            placeholder: None,
            pager_rect: Rect::default(),
            pager_label: String::new(),
            pager_label_rect: Rect::default(),
            pager_size: String::new(),
            pager_size_rect: Rect::default(),
            buttons: Vec::new(),
        }
    }
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let value = bytes as f64;
    if value >= GIB {
        format!("{:.1} GB", value / GIB)
    } else if value >= MIB {
        format!("{:.0} MB", value / MIB)
    } else if value >= KIB {
        format!("{:.0} KB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn build_stats_view(app: &App) -> StatsView {
    let metrics = layout::statistics(&app.layout);
    let snapshot = app.core.snapshot();
    let stats = snapshot.statistics;
    let values: [(&str, String); 8] = match stats {
        Some(stats) => [
            ("曲目", stats.tracks.to_string()),
            ("歌手", stats.artists.to_string()),
            ("专辑", stats.albums.to_string()),
            (
                "总时长",
                if stats.total_secs > 0.0 {
                    crate::core::util::format_time(stats.total_secs)
                } else {
                    "--".to_string()
                },
            ),
            ("播放次数", stats.total_plays.to_string()),
            ("无损曲目", stats.lossless.to_string()),
            ("缺失文件", stats.missing.to_string()),
            ("曲库占用", format_bytes(stats.total_bytes)),
        ],
        None => [
            ("曲目", "—".to_string()),
            ("歌手", "—".to_string()),
            ("专辑", "—".to_string()),
            ("总时长", "—".to_string()),
            ("播放次数", "—".to_string()),
            ("无损曲目", "—".to_string()),
            ("缺失文件", "—".to_string()),
            ("曲库占用", "—".to_string()),
        ],
    };
    let mut summary = Vec::with_capacity(8);
    for (index, (label, value)) in values.into_iter().enumerate() {
        summary.push((metrics.summary[index], label.to_string(), value));
    }
    let recent = stats.map(|stats| stats.recently_played.as_slice()).unwrap_or(&[]);
    let artists = stats.map(|stats| stats.top_artists.as_slice()).unwrap_or(&[]);
    let tracks = stats.map(|stats| stats.top_tracks.as_slice()).unwrap_or(&[]);
    let artist_limit = (metrics.artists.height() / 24.0).max(0.0) as usize;
    let track_limit = (metrics.tracks.height() / 24.0).max(0.0) as usize;
    let artist_rows = artists
        .iter()
        .take(artist_limit)
        .enumerate()
        .map(|(index, (artist, plays))| {
            let top = metrics.artists.top + index as f32 * 24.0;
            let row = Rect::new(
                metrics.artists.left + 8.0,
                top,
                metrics.artists.right - 8.0,
                top + 24.0,
            );
            (
                row,
                format!("{}. {}", index + 1, artist),
                format!("{plays} 次"),
            )
        })
        .collect();
    let track_rows = tracks
        .iter()
        .take(track_limit)
        .enumerate()
        .map(|(index, (title, artist, plays))| {
            let top = metrics.tracks.top + index as f32 * 24.0;
            let row = Rect::new(
                metrics.tracks.left + 8.0,
                top,
                metrics.tracks.right - 8.0,
                top + 24.0,
            );
            let title = if artist.trim().is_empty() {
                title.clone()
            } else {
                format!("{title} · {artist}")
            };
            (
                row,
                format!("{}. {title}", index + 1),
                format!("{plays} 次"),
            )
        })
        .collect();
    StatsView {
        summary,
        recent_header: metrics.recent_header,
        artists_header: metrics.artists_header,
        tracks_header: metrics.tracks_header,
        recent_panel: metrics.recent,
        artists_panel: metrics.artists,
        tracks_panel: metrics.tracks,
        recent_empty: recent.is_empty(),
        artists_empty: artists.is_empty(),
        tracks_empty: tracks.is_empty(),
        artist_rows,
        track_rows,
    }
}

fn build_queue_rows(app: &App) -> Vec<Row> {
    let len = app.row_count();
    let mut rows = Vec::with_capacity(len);
    for display in 0..len {
        let Some(info) = app.row_info(display) else {
            continue;
        };
        let trailing = info
            .duration
            .map(crate::core::util::format_time)
            .unwrap_or_default();
        rows.push(
            Row::new(info.title)
                .subtitle(info.artist)
                .trailing(trailing)
                .current(info.current),
        );
    }
    rows
}

fn build_page_view(app: &App) -> PageView {
    let layout = &app.layout;
    let snapshot = app.core.snapshot();
    let mut view = PageView {
        page: app.page,
        list_area: app.list_area(),
        scrollbar: app.scrollbar_rect(),
        scroll: app.scroll,
        scroll_max: app.max_scroll(),
        content_height: app.scroll_content_height(),
        ..Default::default()
    };
    view.buttons = vec![ButtonView::default(); PageButtonKind::COUNT];

    fn buttons(
        slot: &mut Vec<ButtonView>,
        kind: PageButtonKind,
        label: String,
        visible: bool,
        enabled: bool,
        active: bool,
    ) {
        slot[kind.index()] = ButtonView {
            label,
            visible,
            enabled,
            active,
        };
    }

    // Search toolbar and pager.
    let is_search = app.page == Page::Search;
    let detail = app.online_is_detail();
    let wall = app.online_wall_active();
    if is_search {
        let kind_label = if detail {
            "返回".to_string()
        } else {
            format!("类型 · {} ▾", app.online_kind_label())
        };
        buttons(&mut view.buttons, PageButtonKind::SearchKind, kind_label, true, true, false);
        let query = app.online_query_text();
        let trimmed = query.trim();
        let url = trimmed.starts_with("http://") || trimmed.starts_with("https://");
        let (queue_label, queue_enabled) = if url {
            ("打开链接".to_string(), true)
        } else if app.online_can_queue_all() {
            ("全部入队".to_string(), true)
        } else {
            ("全部入队".to_string(), false)
        };
        buttons(
            &mut view.buttons,
            PageButtonKind::SearchQueueAll,
            queue_label,
            true,
            queue_enabled,
            false,
        );
        buttons(
            &mut view.buttons,
            PageButtonKind::SearchRandom,
            if detail { "加载更多" } else { "随机推荐" }.to_string(),
            true,
            true,
            false,
        );
        buttons(
            &mut view.buttons,
            PageButtonKind::SearchPrev,
            "上一页".to_string(),
            true,
            app.online_page() > 0,
            false,
        );
        buttons(
            &mut view.buttons,
            PageButtonKind::SearchNext,
            "下一页".to_string(),
            true,
            app.online_has_more(),
            false,
        );
        buttons(
            &mut view.buttons,
            PageButtonKind::SearchWall,
            if wall { "列表" } else { "封面墙" }.to_string(),
            detail,
            true,
            wall,
        );
        view.pager_rect = layout.library_pager;
        view.pager_label = format!("第 {} 页", app.online_page() + 1);
        view.pager_label_rect = layout.library_page_label;
        if !detail && layout.library_page_size.width() > 0.0 {
            view.pager_size = format!(
                "本页 {} 项 · 每页 {}",
                app.row_count(),
                app.online_page_size()
            );
            view.pager_size_rect = layout.library_page_size;
        }
    }

    // Discover button.
    buttons(
        &mut view.buttons,
        PageButtonKind::DiscoverRefresh,
        "换一批".to_string(),
        app.page == Page::Discover,
        true,
        false,
    );

    // Smart / duplicates chips.
    if app.page == Page::Smart {
        buttons(
            &mut view.buttons,
            PageButtonKind::SmartKind,
            format!("智能 · {} ▾", snapshot.library_smart_kind.label()),
            true,
            true,
            false,
        );
    }
    if app.page == Page::Duplicates {
        let mode = match snapshot.library_duplicate_mode {
            crate::config::DedupeMode::Metadata => "元数据",
            crate::config::DedupeMode::Path => "路径",
            crate::config::DedupeMode::Fingerprint => "指纹",
        };
        buttons(
            &mut view.buttons,
            PageButtonKind::DuplicateMode,
            format!("查重 · {mode} ▾"),
            true,
            true,
            false,
        );
    }

    // Statistics buttons and data.
    if app.page == Page::Statistics {
        buttons(
            &mut view.buttons,
            PageButtonKind::StatsRefresh,
            "刷新".to_string(),
            true,
            true,
            false,
        );
        buttons(
            &mut view.buttons,
            PageButtonKind::StatsReset,
            "重置统计".to_string(),
            true,
            true,
            false,
        );
        view.stats = build_stats_view(app);
    }

    // Downloads buttons and rows.
    if app.page == Page::Downloads {
        let finished = snapshot
            .downloads
            .iter()
            .filter(|row| !row.state.is_active())
            .count();
        buttons(
            &mut view.buttons,
            PageButtonKind::DownloadsCleanPart,
            "清理 .part".to_string(),
            true,
            true,
            false,
        );
        buttons(
            &mut view.buttons,
            PageButtonKind::DownloadsClearFinished,
            format!("清除已完成 ({finished})"),
            true,
            true,
            false,
        );
        let (first, last) = app.visible_rows();
        for index in first..last {
            let row = app.row_rect(index);
            let Some(entry) = snapshot.downloads.get(index) else {
                continue;
            };
            let progress_text = match (entry.state.is_active(), entry.total) {
                (true, Some(total)) if total > 0 => {
                    format!("{:.0}%", entry.received as f64 * 100.0 / total as f64)
                }
                (true, _) => format!("{} KB", entry.received / 1024),
                _ => String::new(),
            };
            let mut detail = format!("{} · {}", entry.artist, entry.state.label());
            if !progress_text.is_empty() {
                detail.push_str(" · ");
                detail.push_str(&progress_text);
            }
            if let Some(error) = entry.error.as_deref() {
                detail.push_str(" · ");
                detail.push_str(error);
            }
            let mut actions = Vec::new();
            actions.push(ActionView {
                kind: DownloadAction::Quality,
                rect: app.download_action_rect(index, DownloadAction::Quality),
                label: app.download_quality_label(index),
                enabled: !entry.state.is_active(),
            });
            if entry.state.is_active() {
                actions.push(ActionView {
                    kind: DownloadAction::Cancel,
                    rect: app.download_action_rect(index, DownloadAction::Cancel),
                    label: "取消".to_string(),
                    enabled: true,
                });
            } else {
                let has_path = entry.path.as_ref().is_some_and(|path| path.exists());
                if has_path {
                    actions.push(ActionView {
                        kind: DownloadAction::Open,
                        rect: app.download_action_rect(index, DownloadAction::Open),
                        label: "打开".to_string(),
                        enabled: true,
                    });
                }
                actions.push(ActionView {
                    kind: DownloadAction::Retry,
                    rect: app.download_action_rect(index, DownloadAction::Retry),
                    label: "重试".to_string(),
                    enabled: true,
                });
            }
            let progress = (entry.state.is_active())
                .then(|| {
                    entry.total.filter(|total| *total > 0).map(|total| {
                        (entry.received as f32 / total as f32).clamp(0.0, 1.0)
                    })
                })
                .flatten();
            view.rows.push(RowView {
                index,
                rect: row,
                title: entry.title.clone(),
                subtitle: String::new(),
                trailing: String::new(),
                current: false,
                missing: false,
                header: false,
                cover_id: None,
                download: Some(DownloadView {
                    detail,
                    error: entry.error.is_some(),
                    active: entry.state.is_active(),
                    progress,
                    actions,
                }),
            });
        }
        if snapshot.downloads.is_empty() {
            let area = layout.download_list;
            view.placeholder = Some(PlaceholderView {
                rect: area,
                title: "暂无下载任务".to_string(),
                title_rect: Rect::new(
                    area.left + 24.0,
                    area.top + 40.0,
                    area.right - 24.0,
                    area.top + 78.0,
                ),
                hint: "在搜索页右键歌曲选择“下载”。可在此重试失败任务、清理 .part，并调整每个任务的音质。".to_string(),
                hint_rect: Rect::new(
                    area.left + 24.0,
                    area.top + 84.0,
                    area.right - 24.0,
                    area.top + 116.0,
                ),
            });
        }
    }

    // Search wall and placeholder.
    if is_search && wall {
        view.wall_active = true;
        view.wall_content_height = app.scroll_content_height();
        view.wall_scroll_max = app.max_scroll();
        let (first, last) = app.wall_visible_range();
        for index in first..last {
            let rect = app.wall_card_rect(index);
            let Some(info) = app.row_info(index) else {
                continue;
            };
            view.wall_cards.push(WallCardView {
                index,
                rect,
                title: info.title.to_string(),
                artist: info.artist.to_string(),
                cover_id: app.row_cover(index).map(|image| image.id),
            });
        }
    }
    if is_search && !wall && app.row_count() == 0 {
        let area = Rect::new(
            layout.content.left + 48.0,
            layout.header.bottom + 48.0,
            layout.content.right - 48.0,
            layout.content.bottom - 48.0,
        );
        let hint = if let Some(error) = snapshot.online.error() {
            error.to_string()
        } else if snapshot.online.loading() {
            "正在请求在线音源…".to_string()
        } else if snapshot.online.query.trim().is_empty() {
            "在上方输入歌名、歌手或专辑；也可以粘贴 http(s) 链接后回车直接播放。".to_string()
        } else {
            "没有找到匹配的曲目。换个关键词，或点“随机推荐”。".to_string()
        };
        view.placeholder = Some(PlaceholderView {
            rect: area,
            title: "在线搜索".to_string(),
            title_rect: Rect::new(area.left, area.top, area.right, area.top + 40.0),
            hint,
            hint_rect: Rect::new(area.left, area.top + 48.0, area.right, area.top + 90.0),
        });
    }

    // Statistics recent rows.
    if app.page == Page::Statistics {
        let recent = snapshot
            .statistics
            .map(|stats| stats.recently_played.as_slice())
            .unwrap_or(&[]);
        let metrics = layout::statistics(&app.layout);
        let row_height = layout::STATS_ROW_HEIGHT;
        let rows = ((metrics.recent.height() - 8.0) / row_height).max(0.0) as usize;
        for (index, entry) in recent.iter().take(rows).enumerate() {
            let top = metrics.recent.top + 4.0 + index as f32 * row_height;
            let rect = Rect::new(
                metrics.recent.left + 4.0,
                top,
                metrics.recent.right - 4.0,
                top + row_height - 2.0,
            );
            let title = if entry.title.trim().is_empty() {
                entry
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| entry.path.display().to_string())
            } else {
                entry.title.clone()
            };
            let subtitle = if entry.artist.trim().is_empty() {
                entry.format.clone()
            } else {
                entry.artist.clone()
            };
            let trailing = entry
                .duration
                .map(|seconds| crate::core::util::format_time(seconds))
                .unwrap_or_default();
            view.rows.push(RowView {
                index,
                rect,
                title,
                subtitle,
                trailing,
                current: false,
                missing: false,
                header: false,
                cover_id: None,
                download: None,
            });
        }
    }

    // Virtual list rows for the remaining list pages.
    if matches!(
        app.page,
        Page::Search | Page::Discover | Page::Smart | Page::Duplicates
    ) && !view.wall_active
    {
        let (first, last) = app.visible_rows();
        for index in first..last {
            let Some(info) = app.row_info(index) else {
                continue;
            };
            let rect = app.row_rect(index);
            let cover_id = if info.header || app.page == Page::Statistics {
                None
            } else {
                app.row_cover(index).map(|image| image.id)
            };
            let suffix = match app.page {
                Page::Search => String::new(),
                Page::Discover => String::new(),
                _ => crate::core::util::format_time(info.duration.unwrap_or(0.0)),
            };
            view.rows.push(RowView {
                index,
                rect,
                title: info.title.to_string(),
                subtitle: info.artist.to_string(),
                trailing: suffix,
                current: info.current,
                missing: info.missing,
                header: info.header,
                cover_id,
                download: None,
            });
        }
    }

    // Queue toolbar actions live in the header corner.
    if app.page == Page::Queue {
        buttons(
            &mut view.buttons,
            PageButtonKind::QueueImport,
            "导入歌单".to_string(),
            true,
            true,
            false,
        );
        let has_tracks = app.queue_len() > 0;
        buttons(
            &mut view.buttons,
            PageButtonKind::QueueExport,
            "导出歌单".to_string(),
            true,
            has_tracks,
            false,
        );
        buttons(
            &mut view.buttons,
            PageButtonKind::QueueClear,
            "清空列表".to_string(),
            true,
            has_tracks,
            false,
        );
    }

    view
}

fn paint_page_button(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    label: &str,
    enabled: bool,
    active: bool,
    hovered: bool,
    pressed: bool,
) {
    let pal = ctx.palette;
    let background = if !enabled {
        pal.button_disabled
    } else if pressed {
        pal.button_pressed
    } else if hovered {
        if active {
            pal.button_active_hover
        } else {
            pal.button_hover
        }
    } else if active {
        pal.button_active
    } else {
        pal.button_bg
    };
    ctx.canvas.fill_rect(rect, background);
    let color = if !enabled {
        pal.text_disabled
    } else if pressed || (hovered && active) {
        pal.accent_text
    } else if hovered || active {
        pal.text
    } else {
        pal.muted
    };
    ctx.text_overflow(
        rect,
        label,
        TextStyleRole::Small,
        TextAlign::Center,
        color,
        TextOverflow::Ellipsis,
    );
}

fn paint_scrollbar(
    ctx: &mut WidgetPaint<'_>,
    bar: Rect,
    view_height: f32,
    content_height: f32,
    scroll: f32,
    max_scroll: f32,
    hovered: bool,
    pressed: bool,
) {
    if bar.width() <= 0.0 || bar.height() <= 0.0 {
        return;
    }
    let pal = ctx.palette;
    ctx.canvas.fill_rect(bar, pal.scroll_track);
    if content_height > view_height && content_height > 0.0 {
        let thumb_height = (view_height * view_height / content_height).max(24.0);
        let travel = (view_height - thumb_height).max(0.0);
        let ratio = if max_scroll > 0.0 {
            (scroll / max_scroll).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let thumb_top = bar.top + travel * ratio;
        ctx.canvas.fill_rect(
            Rect::new(
                bar.left + 2.0,
                thumb_top,
                bar.right - 2.0,
                thumb_top + thumb_height,
            ),
            if hovered || pressed {
                pal.scroll_thumb_hover
            } else {
                pal.scroll_thumb
            },
        );
    }
}

fn paint_row_cover(
    ctx: &mut WidgetPaint<'_>,
    rect: Rect,
    cover_id: Option<u64>,
) {
    let pal = ctx.palette;
    ctx.canvas.fill_rect(rect, pal.cover);
    if let Some(id) = cover_id
        && ctx.image(rect, true, ImageId(id))
    {
        return;
    }
    ctx.text(
        rect,
        "♪",
        TextStyleRole::Small,
        TextAlign::Center,
        if pal.dark { pal.muted } else { pal.text_disabled },
    );
}

fn row_intersects_dirty(ctx: &WidgetPaint<'_>, rect: Rect) -> bool {
    let mut hit = false;
    for index in 0..ctx.dirty.len() {
        if rect.intersects(ctx.dirty[index]) {
            hit = true;
            break;
        }
    }
    hit
}

fn paint_error_color() -> Color {
    Color::new(240, 90, 90)
}

// ---------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------

struct PageButtonWidget {
    id: WidgetId,
    rect: Rect,
    kind: PageButtonKind,
    view: Rc<RefCell<PageView>>,
}

impl Widget<crate::shell::ShellMsg> for PageButtonWidget {
    fn id(&self) -> WidgetId {
        self.id
    }

    fn rect(&self) -> Rect {
        self.rect
    }

    fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn enabled(&self) -> bool {
        let view = self.view.borrow();
        view.buttons
            .get(self.kind.index())
            .is_some_and(|button| button.enabled && button.visible)
    }

    fn interactive(&self) -> bool {
        true
    }

    fn cursor(&self) -> Option<Cursor> {
        Some(Cursor::Hand)
    }

    fn paints_pointer_state(&self) -> bool {
        true
    }

    fn input(&mut self, input: WidgetInput) -> Option<crate::shell::ShellMsg> {
        if !self.enabled() {
            return None;
        }
        match input {
            WidgetInput::ClickAt(_) | WidgetInput::Activate => {
                Some(crate::shell::ShellMsg::Page(PageMsg::Button(self.kind)))
            }
            _ => None,
        }
    }

    fn paint(&self, ctx: &mut WidgetPaint<'_>, state: &WidgetState) {
        let view = self.view.borrow();
        let Some(button) = view.buttons.get(self.kind.index()) else {
            return;
        };
        paint_page_button(
            ctx,
            self.rect,
            &button.label,
            button.enabled,
            button.active,
            state.hovered,
            state.pressed,
        );
    }

    fn a11y(&self) -> Option<A11yInfo> {
        let view = self.view.borrow();
        let button = view.buttons.get(self.kind.index())?;
        if !button.visible {
            return None;
        }
        let mut info = A11yInfo::new(A11yRole::Button, button.label.clone());
        info.selected = Some(button.active);
        info.read_only = !button.enabled;
        Some(info)
    }
}

struct SearchPagerWidget {
    rect: Rect,
    view: Rc<RefCell<PageView>>,
}

impl Widget<crate::shell::ShellMsg> for SearchPagerWidget {
    fn id(&self) -> WidgetId {
        ID_SEARCH_PAGER
    }

    fn rect(&self) -> Rect {
        self.rect
    }

    fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn focusable(&self) -> bool {
        false
    }

    fn interactive(&self) -> bool {
        false
    }

    fn input(&mut self, _input: WidgetInput) -> Option<crate::shell::ShellMsg> {
        None
    }

    fn paint(&self, ctx: &mut WidgetPaint<'_>, _state: &WidgetState) {
        let view = self.view.borrow();
        if view.page != Page::Search {
            return;
        }
        let pal = ctx.palette;
        for index in 0..ctx.dirty.len() {
            let Some(clip) = self.rect.intersect(ctx.dirty[index]) else {
                continue;
            };
            ctx.canvas.push_clip(clip);
            let divider = Rect::new(
                self.rect.left,
                self.rect.top,
                self.rect.right,
                self.rect.top + 1.0,
            );
            ctx.canvas.fill_rect(divider, pal.divider);
            ctx.text_overflow(
                view.pager_label_rect,
                &view.pager_label,
                TextStyleRole::Small,
                TextAlign::Center,
                pal.muted,
                TextOverflow::Ellipsis,
            );
            if !view.pager_size.is_empty() {
                ctx.text_overflow(
                    view.pager_size_rect,
                    &view.pager_size,
                    TextStyleRole::Small,
                    TextAlign::Right,
                    pal.muted,
                    TextOverflow::Ellipsis,
                );
            }
            ctx.canvas.pop_clip();
        }
    }
}

struct PlaceholderWidget {
    rect: Rect,
    view: Rc<RefCell<PageView>>,
}

impl Widget<crate::shell::ShellMsg> for PlaceholderWidget {
    fn id(&self) -> WidgetId {
        ID_PLACEHOLDER
    }

    fn rect(&self) -> Rect {
        self.rect
    }

    fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn focusable(&self) -> bool {
        false
    }

    fn interactive(&self) -> bool {
        false
    }

    fn input(&mut self, _input: WidgetInput) -> Option<crate::shell::ShellMsg> {
        None
    }

    fn paint(&self, ctx: &mut WidgetPaint<'_>, _state: &WidgetState) {
        let view = self.view.borrow();
        let Some(placeholder) = view.placeholder.as_ref() else {
            return;
        };
        let pal = ctx.palette;
        ctx.text_overflow(
            placeholder.title_rect,
            &placeholder.title,
            TextStyleRole::Title,
            TextAlign::Left,
            pal.text,
            TextOverflow::Clip,
        );
        ctx.text_overflow(
            placeholder.hint_rect,
            &placeholder.hint,
            TextStyleRole::Body,
            TextAlign::Left,
            pal.muted,
            TextOverflow::Clip,
        );
    }
}

struct StatsBackdropWidget {
    rect: Rect,
    view: Rc<RefCell<PageView>>,
}

impl Widget<crate::shell::ShellMsg> for StatsBackdropWidget {
    fn id(&self) -> WidgetId {
        ID_STATS_BG
    }

    fn rect(&self) -> Rect {
        self.rect
    }

    fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn focusable(&self) -> bool {
        false
    }

    fn interactive(&self) -> bool {
        false
    }

    fn input(&mut self, _input: WidgetInput) -> Option<crate::shell::ShellMsg> {
        None
    }

    fn paint(&self, ctx: &mut WidgetPaint<'_>, _state: &WidgetState) {
        let view = self.view.borrow();
        if view.page != Page::Statistics {
            return;
        }
        let pal = ctx.palette;
        for dirty_index in 0..ctx.dirty.len() {
            let Some(clip) = self.rect.intersect(ctx.dirty[dirty_index]) else {
                continue;
            };
            ctx.canvas.push_clip(clip);
            let stats = &view.stats;
            for (card, label, value) in stats.summary.iter() {
                ctx.canvas.fill_rect(*card, pal.card);
                ctx.text_overflow(
                    Rect::new(
                        card.left + 12.0,
                        card.top + 4.0,
                        card.right - 8.0,
                        card.top + 22.0,
                    ),
                    label,
                    TextStyleRole::Small,
                    TextAlign::Left,
                    pal.muted,
                    TextOverflow::Ellipsis,
                );
                ctx.text_overflow(
                    Rect::new(
                        card.left + 12.0,
                        card.top + 20.0,
                        card.right - 8.0,
                        card.bottom - 2.0,
                    ),
                    value,
                    TextStyleRole::Body,
                    TextAlign::Left,
                    pal.text,
                    TextOverflow::Ellipsis,
                );
            }
            ctx.text_overflow(
                stats.recent_header,
                "最近播放",
                TextStyleRole::Body,
                TextAlign::Left,
                pal.text,
                TextOverflow::Ellipsis,
            );
            ctx.text_overflow(
                stats.artists_header,
                "歌手榜",
                TextStyleRole::Body,
                TextAlign::Left,
                pal.text,
                TextOverflow::Ellipsis,
            );
            ctx.text_overflow(
                stats.tracks_header,
                "曲目榜",
                TextStyleRole::Body,
                TextAlign::Left,
                pal.text,
                TextOverflow::Ellipsis,
            );
            ctx.canvas.fill_rect(stats.recent_panel, pal.panel);
            if stats.recent_empty {
                ctx.text_overflow(
                    stats.recent_panel.inset(12.0, 8.0),
                    "还没有播放记录",
                    TextStyleRole::Small,
                    TextAlign::Left,
                    pal.muted,
                    TextOverflow::Ellipsis,
                );
            }
            ctx.canvas.fill_rect(stats.artists_panel, pal.panel);
            if stats.artists_empty {
                ctx.text_overflow(
                    stats.artists_panel.inset(12.0, 8.0),
                    "暂无播放统计",
                    TextStyleRole::Small,
                    TextAlign::Left,
                    pal.muted,
                    TextOverflow::Ellipsis,
                );
            }
            for (row, left, right) in stats.artist_rows.iter() {
                ctx.text_overflow(
                    Rect::new(row.left, row.top, row.right - 54.0, row.bottom),
                    left,
                    TextStyleRole::Small,
                    TextAlign::Left,
                    pal.text,
                    TextOverflow::Ellipsis,
                );
                ctx.text_overflow(
                    Rect::new(row.right - 54.0, row.top, row.right, row.bottom),
                    right,
                    TextStyleRole::Small,
                    TextAlign::Right,
                    pal.muted,
                    TextOverflow::Ellipsis,
                );
            }
            ctx.canvas.fill_rect(stats.tracks_panel, pal.panel);
            if stats.tracks_empty {
                ctx.text_overflow(
                    stats.tracks_panel.inset(12.0, 8.0),
                    "暂无播放统计",
                    TextStyleRole::Small,
                    TextAlign::Left,
                    pal.muted,
                    TextOverflow::Ellipsis,
                );
            }
            for (row, left, right) in stats.track_rows.iter() {
                ctx.text_overflow(
                    Rect::new(row.left, row.top, row.right - 54.0, row.bottom),
                    left,
                    TextStyleRole::Small,
                    TextAlign::Left,
                    pal.text,
                    TextOverflow::Ellipsis,
                );
                ctx.text_overflow(
                    Rect::new(row.right - 54.0, row.top, row.right, row.bottom),
                    right,
                    TextStyleRole::Small,
                    TextAlign::Right,
                    pal.muted,
                    TextOverflow::Ellipsis,
                );
            }
            ctx.canvas.pop_clip();
        }
    }
}

struct SearchWallWidget {
    rect: Rect,
    view: Rc<RefCell<PageView>>,
    bar_hover: bool,
    bar_active: bool,
    hint: Option<Rect>,
}

impl SearchWallWidget {
    fn bar_at(&self, view: &PageView, pos: Point) -> bool {
        !view.scrollbar.is_empty() && view.scrollbar.contains_point(pos)
    }
}

impl Widget<crate::shell::ShellMsg> for SearchWallWidget {
    fn id(&self) -> WidgetId {
        ID_WALL
    }

    fn rect(&self) -> Rect {
        self.rect
    }

    fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn focusable(&self) -> bool {
        false
    }

    fn interactive(&self) -> bool {
        true
    }

    fn cursor(&self) -> Option<Cursor> {
        Some(Cursor::Hand)
    }

    fn repaint_on_move_at(&self, pos: Point) -> bool {
        let view = self.view.borrow();
        let over = self.bar_at(&view, pos);
        over != self.bar_hover || self.bar_active
    }

    fn take_repaint_hint(&mut self) -> Option<Rect> {
        self.hint.take()
    }

    fn input(&mut self, input: WidgetInput) -> Option<crate::shell::ShellMsg> {
        let view = self.view.borrow();
        match input {
            WidgetInput::HoverAt(pos) => {
                let old = self.bar_hover;
                self.bar_hover = self.bar_at(&view, pos);
                if old != self.bar_hover {
                    self.hint = Some(view.scrollbar);
                }
                None
            }
            WidgetInput::HoverLeave => {
                self.bar_hover = false;
                self.hint = Some(view.scrollbar);
                None
            }
            WidgetInput::PressAt(pos) => {
                if self.bar_at(&view, pos) {
                    self.bar_active = true;
                    Some(crate::shell::ShellMsg::Page(PageMsg::ScrollToY(pos.y)))
                } else {
                    None
                }
            }
            WidgetInput::DragTo(pos) => {
                if self.bar_active {
                    Some(crate::shell::ShellMsg::Page(PageMsg::ScrollToY(pos.y)))
                } else {
                    None
                }
            }
            WidgetInput::ReleaseAt(_) => {
                if self.bar_active {
                    self.bar_active = false;
                    self.hint = Some(view.scrollbar);
                }
                None
            }
            WidgetInput::ClickAt(pos) => {
                if self.bar_at(&view, pos) {
                    return None;
                }
                view.wall_cards
                    .iter()
                    .find(|card| card.rect.contains_point(pos))
                    .map(|card| {
                        crate::shell::ShellMsg::Page(PageMsg::WallActivate(card.index))
                    })
            }
            WidgetInput::Wheel(delta) => {
                if view.wall_scroll_max > 0.5 {
                    Some(crate::shell::ShellMsg::Page(PageMsg::ScrollRows(delta)))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn paint(&self, ctx: &mut WidgetPaint<'_>, _state: &WidgetState) {
        let view = self.view.borrow();
        if !view.wall_active {
            return;
        }
        let pal = ctx.palette;
        let area = view.list_area;
        ctx.canvas.push_clip(area);
        for card in &view.wall_cards {
            let bounds = Rect::new(
                card.rect.left,
                card.rect.top,
                card.rect.right,
                card.rect.bottom + 40.0,
            );
            if !row_intersects_dirty(ctx, bounds) {
                continue;
            }
            ctx.canvas.fill_rect(card.rect, pal.cover);
            let drawn = card
                .cover_id
                .is_some_and(|id| ctx.image(card.rect, true, ImageId(id)));
            if !drawn {
                ctx.canvas.fill_rect(card.rect, pal.button_bg);
                ctx.text(
                    card.rect,
                    "♪",
                    TextStyleRole::Glyph,
                    TextAlign::Center,
                    pal.text_disabled,
                );
            }
            ctx.text_overflow(
                Rect::new(
                    card.rect.left,
                    card.rect.bottom + 2.0,
                    card.rect.right,
                    card.rect.bottom + 21.0,
                ),
                &card.title,
                TextStyleRole::Body,
                TextAlign::Left,
                pal.text,
                TextOverflow::Ellipsis,
            );
            ctx.text_overflow(
                Rect::new(
                    card.rect.left,
                    card.rect.bottom + 20.0,
                    card.rect.right,
                    card.rect.bottom + 38.0,
                ),
                &card.artist,
                TextStyleRole::Small,
                TextAlign::Left,
                pal.muted,
                TextOverflow::Ellipsis,
            );
        }
        ctx.canvas.pop_clip();
        if row_intersects_dirty(ctx, view.scrollbar) {
            paint_scrollbar(
                ctx,
                view.scrollbar,
                view.list_area.height(),
                view.wall_content_height,
                view.scroll,
                view.wall_scroll_max,
                self.bar_hover,
                self.bar_active,
            );
        }
    }
}

struct PageListWidget {
    rect: Rect,
    view: Rc<RefCell<PageView>>,
    hover_row: Option<usize>,
    hover_action: Option<(usize, DownloadAction)>,
    press_row: Option<usize>,
    press_action: Option<(usize, DownloadAction)>,
    bar_hover: bool,
    bar_active: bool,
    hint: Option<Rect>,
}

impl PageListWidget {
    fn scrollbar_at(view: &PageView, pos: Point) -> bool {
        !view.scrollbar.is_empty() && view.scrollbar.contains_point(pos)
    }

    fn row_at(view: &PageView, pos: Point) -> Option<&RowView> {
        view.rows.iter().find(|row| row.rect.contains_point(pos))
    }

    fn action_at(
        row: &RowView,
        pos: Point,
    ) -> Option<DownloadAction> {
        let download = row.download.as_ref()?;
        download
            .actions
            .iter()
            .find(|action| action.rect.contains_point(pos))
            .map(|action| action.kind)
    }

    fn hit(&self, view: &PageView, pos: Point) -> (Option<usize>, Option<(usize, DownloadAction)>) {
        let Some(row) = Self::row_at(view, pos) else {
            return (None, None);
        };
        let action = Self::action_at(row, pos).map(|kind| (row.index, kind));
        (Some(row.index), action)
    }

    fn row_bounds(&self, view: &PageView, index: usize) -> Option<Rect> {
        view.rows
            .iter()
            .find(|row| row.index == index)
            .map(|row| row.rect)
    }

    fn union_optional(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
        match (a, b) {
            (Some(a), Some(b)) => Some(a.union(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}

impl Widget<crate::shell::ShellMsg> for PageListWidget {
    fn id(&self) -> WidgetId {
        ID_LIST
    }

    fn rect(&self) -> Rect {
        self.rect
    }

    fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn focusable(&self) -> bool {
        false
    }

    fn interactive(&self) -> bool {
        true
    }

    fn cursor_at(&self, pos: Point) -> Option<Cursor> {
        let view = self.view.borrow();
        if Self::scrollbar_at(&view, pos) {
            Some(Cursor::Arrow)
        } else if Self::row_at(&view, pos).is_some() {
            Some(Cursor::Hand)
        } else {
            Some(Cursor::Arrow)
        }
    }

    fn repaint_on_move_at(&self, pos: Point) -> bool {
        let view = self.view.borrow();
        let (row, action) = self.hit(&view, pos);
        let bar = Self::scrollbar_at(&view, pos);
        let over_disabled = action.is_some_and(|(index, kind)| {
            view.rows
                .iter()
                .find(|row| row.index == index)
                .and_then(|row| row.download.as_ref())
                .and_then(|d| d.actions.iter().find(|a| a.kind == kind))
                .is_some_and(|a| !a.enabled)
        });
        let action = if over_disabled { None } else { action };
        row != self.hover_row || action != self.hover_action || bar != self.bar_hover || self.bar_active
    }

    fn take_repaint_hint(&mut self) -> Option<Rect> {
        self.hint.take()
    }

    fn input(&mut self, input: WidgetInput) -> Option<crate::shell::ShellMsg> {
        let view = self.view.borrow();
        match input {
            WidgetInput::HoverAt(pos) => {
                let old_row = self.hover_row;
                let old_action = self.hover_action;
                let old_bar = self.bar_hover;
                let bar = Self::scrollbar_at(&view, pos);
                let (row, action) = if bar {
                    (None, None)
                } else {
                    self.hit(&view, pos)
                };
                let action = action.filter(|(index, kind)| {
                    view.rows
                        .iter()
                        .find(|row| row.index == *index)
                        .and_then(|row| row.download.as_ref())
                        .and_then(|d| d.actions.iter().find(|a| a.kind == *kind))
                        .is_some_and(|a| a.enabled)
                });
                self.hover_row = row;
                self.hover_action = action;
                self.bar_hover = bar;
                if old_row != row || old_action != action {
                    let old_rect = old_row.and_then(|index| self.row_bounds(&view, index));
                    let new_rect = row.and_then(|index| self.row_bounds(&view, index));
                    self.hint = Self::union_optional(old_rect, new_rect);
                } else if old_bar != bar {
                    self.hint = Some(view.scrollbar);
                }
                None
            }
            WidgetInput::HoverLeave => {
                let old_rect = self
                    .hover_row
                    .and_then(|index| self.row_bounds(&view, index));
                self.hover_row = None;
                self.hover_action = None;
                self.bar_hover = false;
                self.hint = old_rect.or(Some(view.scrollbar));
                None
            }
            WidgetInput::PressAt(pos) => {
                if Self::scrollbar_at(&view, pos) {
                    self.bar_active = true;
                    return Some(crate::shell::ShellMsg::Page(PageMsg::ScrollToY(pos.y)));
                }
                let (row, action) = self.hit(&view, pos);
                let action = action.filter(|(index, kind)| {
                    view.rows
                        .iter()
                        .find(|row| row.index == *index)
                        .and_then(|row| row.download.as_ref())
                        .and_then(|d| d.actions.iter().find(|a| a.kind == *kind))
                        .is_some_and(|a| a.enabled)
                });
                self.press_row = row;
                self.press_action = action;
                self.hint = row.and_then(|index| self.row_bounds(&view, index));
                None
            }
            WidgetInput::DragTo(pos) => {
                if self.bar_active {
                    Some(crate::shell::ShellMsg::Page(PageMsg::ScrollToY(pos.y)))
                } else {
                    None
                }
            }
            WidgetInput::ReleaseAt(_) => {
                if self.bar_active {
                    self.bar_active = false;
                    self.hint = Some(view.scrollbar);
                } else {
                    self.hint = self
                        .press_row
                        .and_then(|index| self.row_bounds(&view, index));
                    self.press_row = None;
                    self.press_action = None;
                }
                None
            }
            WidgetInput::ClickAt(pos) => {
                if Self::scrollbar_at(&view, pos) {
                    return None;
                }
                let Some(row) = Self::row_at(&view, pos) else {
                    return None;
                };
                if let Some(download) = row.download.as_ref() {
                    let action = Self::action_at(row, pos)?;
                    let enabled = download
                        .actions
                        .iter()
                        .find(|a| a.kind == action)
                        .is_some_and(|a| a.enabled);
                    if enabled {
                        Some(crate::shell::ShellMsg::Page(PageMsg::DownloadAction(
                            row.index, action,
                        )))
                    } else {
                        None
                    }
                } else if row.header {
                    None
                } else {
                    Some(crate::shell::ShellMsg::Page(PageMsg::ActivateRow(row.index)))
                }
            }
            WidgetInput::Wheel(delta) => {
                if view.scroll_max > 0.5 {
                    Some(crate::shell::ShellMsg::Page(PageMsg::ScrollRows(delta)))
                } else {
                    None
                }
            }
            _ => None,
        }
    }
    fn paint(&self, ctx: &mut WidgetPaint<'_>, _state: &WidgetState) {
        let view = self.view.borrow();
        if view.rows.is_empty() {
            return;
        }
        let pal = ctx.palette;
        ctx.canvas.push_clip(view.list_area);
        for row in &view.rows {
            if !row_intersects_dirty(ctx, row.rect) {
                continue;
            }
            self.paint_row(ctx, &view, row, &pal);
        }
        ctx.canvas.pop_clip();
        if row_intersects_dirty(ctx, view.scrollbar) {
            paint_scrollbar(
                ctx,
                view.scrollbar,
                view.list_area.height(),
                view.content_height,
                view.scroll,
                view.scroll_max,
                self.bar_hover,
                self.bar_active,
            );
        }
    }
}

impl PageListWidget {
    fn paint_row(
        &self,
        ctx: &mut WidgetPaint<'_>,
        view: &PageView,
        row: &RowView,
        pal: &bamboo_native_ui::Palette,
    ) {
        let _ = view;
        if let Some(download) = row.download.as_ref() {
            let over_body = self.hover_row == Some(row.index) && self.hover_action.is_none();
            let press_body = self.press_row == Some(row.index) && self.press_action.is_none();
            if press_body {
                ctx.canvas.fill_rect(row.rect, pal.row_pressed);
            } else if over_body {
                ctx.canvas.fill_rect(row.rect, pal.row_hover);
            }
            let quality_left = download
                .actions
                .first()
                .map(|action| action.rect.left)
                .unwrap_or(row.rect.right);
            let text_right = (quality_left - 10.0).max(row.rect.left + 120.0);
            ctx.text_overflow(
                Rect::new(
                    row.rect.left + 14.0,
                    row.rect.top + 4.0,
                    text_right,
                    row.rect.top + 22.0,
                ),
                &row.title,
                TextStyleRole::Body,
                TextAlign::Left,
                pal.text,
                TextOverflow::Ellipsis,
            );
            let detail_color = if download.error {
                paint_error_color()
            } else if download.active {
                pal.accent_text
            } else {
                pal.muted
            };
            ctx.text_overflow(
                Rect::new(
                    row.rect.left + 14.0,
                    row.rect.top + 20.0,
                    text_right,
                    row.rect.bottom - 3.0,
                ),
                &download.detail,
                TextStyleRole::Small,
                TextAlign::Left,
                detail_color,
                TextOverflow::Ellipsis,
            );
            if let Some(ratio) = download.progress {
                let track = Rect::new(
                    row.rect.left + 14.0,
                    row.rect.bottom - 2.0,
                    text_right,
                    row.rect.bottom,
                );
                ctx.canvas.fill_rect(track, pal.scroll_track);
                let filled = Rect::new(
                    track.left,
                    track.top,
                    track.left + track.width() * ratio,
                    track.bottom,
                );
                ctx.canvas.fill_rect(filled, pal.accent);
            }
            for action in &download.actions {
                let hovered = action.enabled
                    && self.hover_action == Some((row.index, action.kind));
                let pressed = action.enabled
                    && self.press_action == Some((row.index, action.kind));
                paint_page_button(
                    ctx,
                    action.rect,
                    &action.label,
                    action.enabled,
                    false,
                    hovered,
                    pressed,
                );
            }
            return;
        }
        if row.header {
            ctx.canvas.fill_rect(row.rect, pal.panel);
            ctx.text_overflow(
                Rect::new(
                    row.rect.left + 10.0,
                    row.rect.top,
                    row.rect.right - 10.0,
                    row.rect.top + 20.0,
                ),
                &row.title,
                TextStyleRole::Small,
                TextAlign::Left,
                pal.accent_text,
                TextOverflow::Ellipsis,
            );
            ctx.text_overflow(
                Rect::new(
                    row.rect.left + 10.0,
                    row.rect.top + 18.0,
                    row.rect.right - 10.0,
                    row.rect.bottom,
                ),
                &row.subtitle,
                TextStyleRole::Small,
                TextAlign::Left,
                pal.muted,
                TextOverflow::Ellipsis,
            );
            return;
        }
        if row.current {
            ctx.canvas.fill_rect(row.rect, pal.row_selected);
        } else if self.press_row == Some(row.index) {
            ctx.canvas.fill_rect(row.rect, pal.row_pressed);
        } else if self.hover_row == Some(row.index) {
            ctx.canvas.fill_rect(row.rect, pal.row_hover);
        }
        if view.page == Page::Statistics {
            ctx.text_overflow(
                Rect::new(
                    row.rect.left + 8.0,
                    row.rect.top,
                    row.rect.right - 70.0,
                    row.rect.top + 18.0,
                ),
                &row.title,
                TextStyleRole::Small,
                TextAlign::Left,
                pal.text,
                TextOverflow::Ellipsis,
            );
            ctx.text_overflow(
                Rect::new(
                    row.rect.left + 8.0,
                    row.rect.top + 18.0,
                    row.rect.right - 70.0,
                    row.rect.bottom,
                ),
                &row.subtitle,
                TextStyleRole::Small,
                TextAlign::Left,
                pal.muted,
                TextOverflow::Ellipsis,
            );
            if !row.trailing.is_empty() {
                ctx.text_overflow(
                    Rect::new(row.rect.right - 64.0, row.rect.top, row.rect.right - 6.0, row.rect.bottom),
                    &row.trailing,
                    TextStyleRole::Small,
                    TextAlign::Right,
                    pal.muted,
                    TextOverflow::Ellipsis,
                );
            }
            return;
        }
        let thumb = Rect::new(
            row.rect.left + 8.0,
            row.rect.top + 5.0,
            row.rect.left + 38.0,
            (row.rect.top + 35.0).min(row.rect.bottom - 5.0),
        );
        paint_row_cover(ctx, thumb, row.cover_id);
        let text_left = thumb.right + 8.0;
        if view.page == Page::Search {
            ctx.text_overflow(
                Rect::new(
                    text_left,
                    row.rect.top + 3.0,
                    row.rect.right - 170.0,
                    row.rect.top + 21.0,
                ),
                &row.title,
                TextStyleRole::Body,
                TextAlign::Left,
                pal.text,
                TextOverflow::Ellipsis,
            );
            let artist = if row.missing {
                if row.subtitle.trim().is_empty() {
                    "文件缺失".to_string()
                } else {
                    format!("{} · 文件缺失", row.subtitle.trim())
                }
            } else {
                row.subtitle.clone()
            };
            ctx.text_overflow(
                Rect::new(
                    text_left,
                    row.rect.top + 19.0,
                    row.rect.right - 170.0,
                    row.rect.bottom - 2.0,
                ),
                &artist,
                TextStyleRole::Small,
                TextAlign::Left,
                pal.muted,
                TextOverflow::Ellipsis,
            );
            return;
        }
        let area = view.list_area;
        let title_width = (area.width() * 0.46 - 56.0).max(60.0);
        ctx.text_overflow(
            Rect::new(
                text_left,
                row.rect.top + 2.0,
                text_left + title_width,
                row.rect.bottom - 2.0,
            ),
            &row.title,
            TextStyleRole::Body,
            TextAlign::Left,
            pal.text,
            TextOverflow::Ellipsis,
        );
        let artist_left = area.left + area.width() * 0.52;
        ctx.text_overflow(
            Rect::new(
                artist_left,
                row.rect.top + 2.0,
                artist_left + area.width() * 0.26,
                row.rect.bottom - 2.0,
            ),
            &row.subtitle,
            TextStyleRole::Body,
            TextAlign::Left,
            pal.muted,
            TextOverflow::Ellipsis,
        );
        if !row.trailing.is_empty() {
            ctx.text_overflow(
                Rect::new(
                    row.rect.right - 78.0,
                    row.rect.top + 2.0,
                    row.rect.right - 12.0,
                    row.rect.bottom - 2.0,
                ),
                &row.trailing,
                TextStyleRole::Body,
                TextAlign::Right,
                pal.muted,
                TextOverflow::Ellipsis,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// PageUi
// ---------------------------------------------------------------------------

pub(crate) struct PageUi {
    view: Rc<RefCell<PageView>>,
    rects: HashMap<WidgetId, Rect>,
    visible: HashMap<WidgetId, bool>,
    registered_covers: HashSet<u64>,
    queue_sig: Option<(u64, usize)>,
    queue_current: Option<usize>,
    queue_cover_rev: u64,
    queue_scroll: f32,
    queue_active: bool,
    queue_reorder_enabled: bool,
    queue_marker: Option<usize>,
}

fn list_box(app: &App) -> Rect {
    let area = app.list_area();
    let bar = app.scrollbar_rect();
    let right = if bar.width() > 0.0 {
        bar.right
    } else {
        area.right
    };
    Rect::new(area.left, area.top, right, area.bottom)
}

fn button_rect(app: &App, kind: PageButtonKind) -> Rect {
    let layout = &app.layout;
    match kind {
        PageButtonKind::SearchKind => layout.online_kind,
        PageButtonKind::SearchQueueAll => layout.online_queue_all,
        PageButtonKind::SearchRandom => layout.online_random,
        PageButtonKind::SearchPrev => layout.library_prev,
        PageButtonKind::SearchNext => layout.library_next,
        PageButtonKind::SearchWall => layout.online_wall,
        PageButtonKind::DiscoverRefresh => layout.discover_refresh,
        PageButtonKind::StatsRefresh => layout::statistics(layout).refresh,
        PageButtonKind::StatsReset => layout::statistics(layout).reset,
        PageButtonKind::SmartKind | PageButtonKind::DuplicateMode => layout.header_sort,
        PageButtonKind::DownloadsCleanPart => layout.download_clean_part,
        PageButtonKind::DownloadsClearFinished => layout.download_clear_finished,
        PageButtonKind::QueueImport => layout.queue_import,
        PageButtonKind::QueueExport => layout.queue_export,
        PageButtonKind::QueueClear => layout.queue_clear,
    }
}

fn fixed_page_layout(app: &App, view: &PageView) -> Vec<(WidgetId, Rect, bool)> {
    let layout = &app.layout;
    let content = Rect::new(
        layout.content.left,
        layout.header.bottom,
        layout.content.right,
        layout.player.top,
    );
    let boxed = list_box(app);
    let stats_metrics = layout::statistics(layout);
    let (list_rect, list_visible) = match app.page {
        Page::Search => (boxed, !view.wall_active),
        Page::Discover | Page::Smart | Page::Duplicates => (boxed, true),
        Page::Downloads => (boxed, true),
        Page::Statistics => (stats_metrics.recent, true),
        _ => (Rect::default(), false),
    };
    let placeholder = view
        .placeholder
        .as_ref()
        .map(|placeholder| placeholder.rect)
        .unwrap_or_default();
    let mut out = Vec::with_capacity(6 + PageButtonKind::COUNT);
    out.push((
        ID_STATS_BG,
        content,
        app.page == Page::Statistics,
    ));
    out.push((ID_SEARCH_PAGER, Rect::new(
        layout.library_pager.left,
        layout.library_pager.top - 8.0,
        layout.library_pager.right,
        layout.library_pager.bottom,
    ), app.page == Page::Search));
    out.push((
        ID_PLACEHOLDER,
        placeholder,
        view.placeholder.is_some(),
    ));
    out.push((ID_WALL, boxed, view.wall_active));
    out.push((ID_LIST, list_rect, list_visible));
    let queue_box = Rect::new(
        layout.queue_list.left,
        layout.queue_list.top,
        if layout.scrollbar.width() > 0.0 {
            layout.scrollbar.right
        } else {
            layout.queue_list.right
        },
        layout.queue_list.bottom,
    );
    out.push((ID_QUEUE_LIST, queue_box, app.page == Page::Queue));
    for kind in PageButtonKind::ALL {
        let visible = view
            .buttons
            .get(kind.index())
            .is_some_and(|button| button.visible);
        out.push((PAGE_BUTTON_IDS[kind.index()], button_rect(app, kind), visible));
    }
    out
}

impl PageUi {
    pub(crate) fn new(app: &App) -> Self {
        let view = Rc::new(RefCell::new(build_page_view(app)));
        let layout = {
            let borrowed = view.borrow();
            fixed_page_layout(app, &borrowed)
        };
        let rects = layout
            .iter()
            .map(|(id, rect, _)| (*id, *rect))
            .collect();
        let visible = layout
            .iter()
            .map(|(id, _, visible)| (*id, *visible))
            .collect();
        Self {
            view,
            rects,
            visible,
            registered_covers: HashSet::new(),
            queue_sig: None,
            queue_current: None,
            queue_cover_rev: 0,
            queue_scroll: 0.0,
            queue_active: false,
            queue_reorder_enabled: true,
            queue_marker: None,
        }
    }

    pub(crate) fn add_widgets(&self, ui: &mut Ui<crate::shell::ShellMsg>) {
        let rect = |id: WidgetId| self.rects.get(&id).copied().unwrap_or_default();
        let visible = |id: WidgetId| self.visible.get(&id).copied().unwrap_or(false);
        ui.add_with(
            StatsBackdropWidget {
                rect: rect(ID_STATS_BG),
                view: self.view.clone(),
            },
            WidgetProps::new()
                .visible(visible(ID_STATS_BG))
                .focusable(false),
        );
        ui.add_with(
            SearchWallWidget {
                rect: rect(ID_WALL),
                view: self.view.clone(),
                bar_hover: false,
                bar_active: false,
                hint: None,
            },
            WidgetProps::new().visible(visible(ID_WALL)).focusable(false),
        );
        ui.add_with(
            PageListWidget {
                rect: rect(ID_LIST),
                view: self.view.clone(),
                hover_row: None,
                hover_action: None,
                press_row: None,
                press_action: None,
                bar_hover: false,
                bar_active: false,
                hint: None,
            },
            WidgetProps::new().visible(visible(ID_LIST)).focusable(false),
        );
        ui.add_with(
            PlaylistView::new("page-queue-list")
                .activate_on_click(true)
                .drag_handle_width(46.0)
                .on_activate(|display| {
                    crate::shell::ShellMsg::Page(PageMsg::QueueActivate(display))
                })
                .on_reorder(|from, to| {
                    crate::shell::ShellMsg::Page(PageMsg::QueueReorder(from, to))
                }),
            WidgetProps::new()
                .visible(visible(ID_QUEUE_LIST))
                .focus_order(1040),
        );
        ui.add_with(
            PlaceholderWidget {
                rect: rect(ID_PLACEHOLDER),
                view: self.view.clone(),
            },
            WidgetProps::new()
                .visible(visible(ID_PLACEHOLDER))
                .focusable(false),
        );
        ui.add_with(
            SearchPagerWidget {
                rect: rect(ID_SEARCH_PAGER),
                view: self.view.clone(),
            },
            WidgetProps::new()
                .visible(visible(ID_SEARCH_PAGER))
                .focusable(false),
        );
        for kind in PageButtonKind::ALL {
            let id = PAGE_BUTTON_IDS[kind.index()];
            ui.add_with(
                PageButtonWidget {
                    id,
                    rect: rect(id),
                    kind,
                    view: self.view.clone(),
                },
                WidgetProps::new()
                    .visible(visible(id))
                    .focus_order(kind.weight()),
            );
        }
    }

    fn place(
        &mut self,
        ui: &mut Ui<crate::shell::ShellMsg>,
        id: WidgetId,
        rect: Rect,
        visible: bool,
        sink: &mut bamboo_native_ui::WindowHandle<'_>,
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

    fn register_cover(
        &mut self,
        ui: &mut Ui<crate::shell::ShellMsg>,
        app: &App,
        id: u64,
        index: usize,
    ) {
        if self.registered_covers.contains(&id) {
            return;
        }
        let Some(image) = app.row_cover(index) else {
            return;
        };
        let Some(ui_image) = UiImage::new(
            ImageId(id),
            image.size[0] as u32,
            image.size[1] as u32,
            image.pixels.clone(),
        ) else {
            return;
        };
        ui.set_image(ui_image);
        self.registered_covers.insert(id);
    }

    fn sync_queue(
        &mut self,
        app: &mut App,
        ui: &mut Ui<crate::shell::ShellMsg>,
        sink: &mut bamboo_native_ui::WindowHandle<'_>,
    ) -> HashSet<u64> {
        let _ = sink;
        let mut used = HashSet::new();
        if app.page != Page::Queue {
            self.queue_active = false;
            return used;
        }
        let list_scroll = |ui: &Ui<crate::shell::ShellMsg>| {
            ui.with_widget::<PlaylistView<crate::shell::ShellMsg>, _>(ID_QUEUE_LIST, |list| {
                list.scroll_offset()
            })
            .unwrap_or(0.0)
        };
        let row_height = app.row_height();
        ui.edit_widget::<PlaylistView<crate::shell::ShellMsg>>(ID_QUEUE_LIST, |list| {
            list.set_row_height(row_height)
        });
        let widget_scroll = list_scroll(ui);
        if self.queue_active {
            let app_external = (app.scroll - self.queue_scroll).abs() > 0.01;
            let widget_moved = (widget_scroll - self.queue_scroll).abs() > 0.01;
            if widget_moved && !app_external {
                app.scroll = widget_scroll;
                app.request_visible_covers();
            }
        }
        let signature = (app.queue_view_generation(), app.row_count());
        let rebuild = !self.queue_active || self.queue_sig != Some(signature);
        if rebuild {
            let rows = build_queue_rows(app);
            let current = app.queue_current_display();
            let entering = !self.queue_active;
            ui.edit_widget::<PlaylistView<crate::shell::ShellMsg>>(ID_QUEUE_LIST, |list| {
                list.set_rows(rows);
                if entering && let Some(index) = current {
                    list.set_selected(index);
                }
                true
            });
            self.queue_sig = Some(signature);
            self.queue_current = current;
        } else {
            let current = app.queue_current_display();
            if current != self.queue_current {
                let old = self.queue_current;
                ui.edit_widget::<PlaylistView<crate::shell::ShellMsg>>(ID_QUEUE_LIST, |list| {
                    let mut changed = false;
                    if let Some(index) = old
                        && let Some(row) = list.row_mut(index)
                        && row.current
                    {
                        row.current = false;
                        changed = true;
                    }
                    if let Some(index) = current
                        && let Some(row) = list.row_mut(index)
                        && !row.current
                    {
                        row.current = true;
                        changed = true;
                    }
                    changed
                });
                self.queue_current = current;
            }
        }
        let reorder_enabled = !app.queue_shows_shuffle();
        if self.queue_reorder_enabled != reorder_enabled || rebuild {
            ui.edit_widget::<PlaylistView<crate::shell::ShellMsg>>(ID_QUEUE_LIST, |list| {
                list.set_reorder_enabled(reorder_enabled)
            });
            self.queue_reorder_enabled = reorder_enabled;
        }
        let marker = app.queue_external_drop_marker();
        if self.queue_marker != marker || rebuild {
            ui.edit_widget::<PlaylistView<crate::shell::ShellMsg>>(ID_QUEUE_LIST, |list| {
                list.set_drop_marker(marker)
            });
            self.queue_marker = marker;
        }
        // A rebuild resets the widget's scroll; an external App scroll change
        // (filter reset, page entry, keyboard page scroll) overrides the
        // widget's internal offset.
        let widget_scroll = list_scroll(ui);
        let external = (app.scroll - widget_scroll).abs() > 0.01;
        if rebuild || external {
            let target = app.scroll.clamp(0.0, app.max_scroll());
            ui.edit_widget::<PlaylistView<crate::shell::ShellMsg>>(ID_QUEUE_LIST, |list| {
                list.scroll_to_offset(target)
            });
            let actual = list_scroll(ui);
            if (actual - app.scroll).abs() > 0.01 {
                app.scroll = actual;
            }
            app.request_visible_covers();
        }
        let was_active = self.queue_active;
        self.queue_scroll = list_scroll(ui);
        self.queue_active = true;
        if !was_active {
            app.request_visible_covers();
        }
        // Decorate only the rows currently on screen with decoded covers.
        let (first, last) = app.visible_rows();
        let mut updates = Vec::new();
        for display in first..last {
            let Some(id) = app.row_cover(display).map(|image| image.id) else {
                continue;
            };
            used.insert(id);
            let has_cover = ui
                .with_widget::<PlaylistView<crate::shell::ShellMsg>, _>(ID_QUEUE_LIST, |list| {
                    list.row(display).and_then(|row| row.cover) == Some(ImageId(id))
                })
                .unwrap_or(false);
            if !has_cover {
                self.register_cover(ui, app, id, display);
                updates.push((display, ImageId(id)));
            }
        }
        if !updates.is_empty() {
            ui.edit_widget::<PlaylistView<crate::shell::ShellMsg>>(ID_QUEUE_LIST, |list| {
                let mut changed = false;
                for (display, image) in &updates {
                    if let Some(row) = list.row_mut(*display)
                        && row.cover != Some(*image)
                    {
                        row.cover = Some(*image);
                        changed = true;
                    }
                }
                changed
            });
        }
        let cover_rev = app.row_cover_revision();
        if rebuild || (was_active && self.queue_cover_rev != cover_rev) {
            app.request_visible_covers();
        }
        self.queue_cover_rev = cover_rev;
        used
    }

    pub(crate) fn sync(
        &mut self,
        app: &mut App,
        ui: &mut Ui<crate::shell::ShellMsg>,
        sink: &mut bamboo_native_ui::WindowHandle<'_>,
        protected_cover: Option<u64>,
    ) {
        let new_view = build_page_view(app);
        let layout = fixed_page_layout(app, &new_view);
        let mut used = HashSet::new();
        for row in &new_view.rows {
            if let Some(id) = row.cover_id {
                used.insert(id);
                self.register_cover(ui, app, id, row.index);
            }
        }
        for card in &new_view.wall_cards {
            if let Some(id) = card.cover_id {
                used.insert(id);
                self.register_cover(ui, app, id, card.index);
            }
        }
        let queue_used = self.sync_queue(app, ui, sink);
        used.extend(queue_used);
        let stale: Vec<u64> = self
            .registered_covers
            .iter()
            .copied()
            .filter(|id| !used.contains(id) && Some(*id) != protected_cover)
            .collect();
        for id in stale {
            ui.remove_image(ImageId(id));
            self.registered_covers.remove(&id);
        }
        let changed = {
            let mut model = self.view.borrow_mut();
            if *model == new_view {
                false
            } else {
                *model = new_view;
                true
            }
        };
        for (id, rect, visible) in layout {
            self.place(ui, id, rect, visible, sink);
        }
        if changed {
            let mut ids = vec![
                ID_STATS_BG,
                ID_SEARCH_PAGER,
                ID_PLACEHOLDER,
                ID_WALL,
                ID_LIST,
            ];
            ids.extend(PAGE_BUTTON_IDS);
            for id in ids {
                if self.visible.get(&id).copied().unwrap_or(false) {
                    ui.mark_dirty(id);
                }
            }
        }
    }
}
