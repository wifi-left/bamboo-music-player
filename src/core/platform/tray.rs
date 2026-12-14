//! System tray state. The native icon and menu are owned by the crate host;
//! this module only keeps the application-side model and its action queue.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::{Language, ShortcutSettings};
use crate::model::RepeatMode;

#[derive(Clone, Debug)]
pub enum TrayAction {
    ShowWindow,
    HideWindow,
    ToggleWindow,
    PlayPause,
    Prev,
    Next,
    ToggleShuffle,
    CycleRepeat,
    ToggleDesktopLyrics,
    ToggleLockLyrics,
    Volume(f32),
    Quit,
}

pub const CMD_SHOW: u32 = 1;
pub const CMD_HIDE: u32 = 2;
pub const CMD_PLAY: u32 = 3;
pub const CMD_PREV: u32 = 4;
pub const CMD_NEXT: u32 = 5;
pub const CMD_DESKTOP: u32 = 6;
pub const CMD_LOCK: u32 = 7;
pub const CMD_SHUFFLE: u32 = 8;
pub const CMD_REPEAT: u32 = 9;
pub const CMD_QUIT: u32 = 10;
pub const CMD_VOLUME_BASE: u32 = 1000;

pub fn action_for_command(command: u32) -> Option<TrayAction> {
    if command >= CMD_VOLUME_BASE {
        let percent = (command - CMD_VOLUME_BASE) as f32;
        return Some(TrayAction::Volume((percent / 100.0).clamp(0.0, 1.0)));
    }
    match command {
        CMD_SHOW => Some(TrayAction::ShowWindow),
        CMD_HIDE => Some(TrayAction::HideWindow),
        CMD_PLAY => Some(TrayAction::PlayPause),
        CMD_PREV => Some(TrayAction::Prev),
        CMD_NEXT => Some(TrayAction::Next),
        CMD_DESKTOP => Some(TrayAction::ToggleDesktopLyrics),
        CMD_LOCK => Some(TrayAction::ToggleLockLyrics),
        CMD_SHUFFLE => Some(TrayAction::ToggleShuffle),
        CMD_REPEAT => Some(TrayAction::CycleRepeat),
        CMD_QUIT => Some(TrayAction::Quit),
        _ => None,
    }
}

pub struct Tray {
    pub lang: Language,
    pub playing: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub desktop_lyrics: bool,
    pub locked: bool,
    pub tooltip: String,
    pub shortcuts: ShortcutSettings,
    quit: Arc<AtomicBool>,
    actions: VecDeque<TrayAction>,
}

impl Tray {
    pub fn new(
        lang: Language,
        _accent: [u8; 3],
        _hwnd: isize,
        quit_request: Arc<AtomicBool>,
        _wake: Arc<dyn Fn() + Send + Sync>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            lang,
            playing: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            desktop_lyrics: false,
            locked: false,
            tooltip: "Bamboo Music Player".to_string(),
            shortcuts: ShortcutSettings::default(),
            quit: quit_request,
            actions: VecDeque::new(),
        })
    }

    pub fn set_shortcuts(&mut self, shortcuts: &ShortcutSettings) {
        self.shortcuts = shortcuts.clone();
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    pub fn set_tooltip(&mut self, text: &str) {
        self.tooltip = text.to_string();
    }

    pub fn set_shuffle(&mut self, on: bool) {
        self.shuffle = on;
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
    }

    pub fn set_desktop_lyrics(&mut self, on: bool) {
        self.desktop_lyrics = on;
    }

    pub fn set_locked(&mut self, on: bool) {
        self.locked = on;
    }

    pub fn push_action(&mut self, action: TrayAction) {
        self.actions.push_back(action);
    }

    pub fn poll(&mut self) -> Vec<TrayAction> {
        self.actions.drain(..).collect()
    }

    pub fn request_quit(&self) {
        self.quit.store(true, Ordering::Relaxed);
    }

    /// True once the tray Quit item has posted its close request.
    pub fn take_quit_request(&self) -> bool {
        self.quit.swap(false, Ordering::Relaxed)
    }
}
