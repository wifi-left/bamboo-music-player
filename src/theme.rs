//! Runtime color palette shared by every GDI surface.
//!
//! `paint.rs` used to hard-code one dark palette. Themes need the same colors
//! in several places (main window, lyric child, playback flyout, painted TextEdit
//! controls), so the values now live in [`Palette`], derived from
//! [`crate::config::ThemeSettings`] once per frame. Brushes are still cached by
//! the painter, so switching themes only costs one repaint.

use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::{ThemeMode, ThemeSettings};
use windows::Win32::Foundation::COLORREF;

pub use bamboo_native_ui::theme::{ACCENT_NAMES, ACCENT_PRESETS};

/// Number of list rows per viewport at each density.
pub fn density_row_height(settings: &crate::config::ThemeSettings) -> f32 {
    to_crate_theme(settings).row_height()
}

/// Map the player's persisted theme settings to the shared crate model.
pub(crate) fn crate_theme_settings(theme: &ThemeSettings) -> bamboo_native_ui::ThemeSettings {
    to_crate_theme(theme)
}

fn to_crate_theme(theme: &ThemeSettings) -> bamboo_native_ui::ThemeSettings {
    bamboo_native_ui::ThemeSettings {
        accent: theme.accent,
        font_family: theme.font_family.clone(),
        font_size: theme.font_size,
        list_density: match theme.list_density {
            crate::config::ListDensity::Compact => bamboo_native_ui::ListDensity::Compact,
            crate::config::ListDensity::Comfortable => bamboo_native_ui::ListDensity::Comfortable,
            crate::config::ListDensity::Spacious => bamboo_native_ui::ListDensity::Spacious,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub dark: bool,
    pub background: COLORREF,
    pub sidebar: COLORREF,
    pub player: COLORREF,
    pub cover: COLORREF,
    pub nav_active: COLORREF,
    pub accent: COLORREF,
    pub text: COLORREF,
    pub muted: COLORREF,
    pub divider: COLORREF,
    pub row_selected: COLORREF,
    pub scroll_track: COLORREF,
    pub scroll_thumb: COLORREF,
    pub accent_text: COLORREF,
    pub search_bg: COLORREF,
    pub button_bg: COLORREF,
    pub button_hover: COLORREF,
    pub button_pressed: COLORREF,
    pub button_active: COLORREF,
    pub button_active_hover: COLORREF,
    pub explicit_border: COLORREF,
    pub nav_hover: COLORREF,
    pub row_hover: COLORREF,
    pub nav_pressed: COLORREF,
    pub row_pressed: COLORREF,
    pub scroll_thumb_hover: COLORREF,
    pub card: COLORREF,
    pub panel: COLORREF,
    pub button_disabled: COLORREF,
    pub text_disabled: COLORREF,
    pub play_button: COLORREF,
    pub play_hover: COLORREF,
}

impl Palette {
    /// Build the palette for the current settings. `dark` is the resolved
    /// light/dark decision (`ThemeMode::System` is resolved by the caller).
    /// The color rules live in the shared crate; this is the `COLORREF`
    /// projection the GDI shell reads.
    pub fn new(theme: &ThemeSettings, dark: bool) -> Self {
        let base = bamboo_native_ui::Palette::new(&to_crate_theme(theme), dark);
        Self {
            dark: base.dark,
                background: COLORREF(base.background.to_colorref()),
                sidebar: COLORREF(base.sidebar.to_colorref()),
                player: COLORREF(base.player.to_colorref()),
                cover: COLORREF(base.cover.to_colorref()),
                nav_active: COLORREF(base.nav_active.to_colorref()),
                accent: COLORREF(base.accent.to_colorref()),
                text: COLORREF(base.text.to_colorref()),
                muted: COLORREF(base.muted.to_colorref()),
                divider: COLORREF(base.divider.to_colorref()),
                row_selected: COLORREF(base.row_selected.to_colorref()),
                scroll_track: COLORREF(base.scroll_track.to_colorref()),
                scroll_thumb: COLORREF(base.scroll_thumb.to_colorref()),
                accent_text: COLORREF(base.accent_text.to_colorref()),
                search_bg: COLORREF(base.search_bg.to_colorref()),
                button_bg: COLORREF(base.button_bg.to_colorref()),
                button_hover: COLORREF(base.button_hover.to_colorref()),
                button_pressed: COLORREF(base.button_pressed.to_colorref()),
                button_active: COLORREF(base.button_active.to_colorref()),
                button_active_hover: COLORREF(base.button_active_hover.to_colorref()),
                explicit_border: COLORREF(base.explicit_border.to_colorref()),
                nav_hover: COLORREF(base.nav_hover.to_colorref()),
                row_hover: COLORREF(base.row_hover.to_colorref()),
                nav_pressed: COLORREF(base.nav_pressed.to_colorref()),
                row_pressed: COLORREF(base.row_pressed.to_colorref()),
                scroll_thumb_hover: COLORREF(base.scroll_thumb_hover.to_colorref()),
                card: COLORREF(base.card.to_colorref()),
                panel: COLORREF(base.panel.to_colorref()),
                button_disabled: COLORREF(base.button_disabled.to_colorref()),
                text_disabled: COLORREF(base.text_disabled.to_colorref()),
                play_button: COLORREF(base.play_button.to_colorref()),
                play_hover: COLORREF(base.play_hover.to_colorref()),
        }
    }
}

/// Resolve `ThemeMode` (including "follow system") to a dark/light decision.
///
/// The registry is only read for `System`, at most once every two seconds, so
/// painting can call this freely.
pub fn resolve_dark(mode: ThemeMode) -> bool {
    match mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => system_prefers_dark(),
    }
}

fn system_prefers_dark() -> bool {
    static CACHE: AtomicI32 = AtomicI32::new(-1);
    static STAMP: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let cached = CACHE.load(Ordering::Relaxed);
    let stamp = STAMP.load(Ordering::Relaxed);
    if cached >= 0 && now.saturating_sub(stamp) < 2 {
        return cached == 1;
    }
    let dark = read_apps_use_dark().unwrap_or(true);
    CACHE.store(dark as i32, Ordering::Relaxed);
    STAMP.store(now, Ordering::Relaxed);
    dark
}

/// `HKCU\...\Themes\Personalize\AppsUseLightTheme` is 1 for the light theme.
fn read_apps_use_dark() -> Option<bool> {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, RRF_RT_REG_DWORD, RegCloseKey, RegGetValueW,
        RegOpenKeyExW,
    };
    use windows::core::w;

    let mut key = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            Some(0),
            KEY_QUERY_VALUE,
            &mut key,
        )
    };
    if status.is_err() {
        return None;
    }
    let mut value = 1u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            key,
            None,
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    let _ = unsafe { RegCloseKey(key) };
    status.ok().ok().map(|_| value == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::COLORREF;

    fn colorref(r: u8, g: u8, b: u8) -> COLORREF {
        COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
    }

    #[test]
    fn accent_presets_include_the_default_green() {
        assert_eq!(ACCENT_PRESETS[0].1, ThemeSettings::default().accent);
    }

    #[test]
    fn light_palette_has_dark_text_and_light_background() {
        let theme = ThemeSettings {
            accent: ACCENT_PRESETS[1].1,
            ..ThemeSettings::default()
        };
        let light = Palette::new(&theme, false);
        let dark = Palette::new(&theme, true);
        assert!(light.background.0 & 0xff > 0xc0);
        assert!(light.text.0 & 0xff < 0x60);
        assert!(dark.background.0 & 0xff < 0x40);
        assert!(dark.text.0 & 0xff > 0xc0);
        assert_ne!(light.accent_text, dark.accent_text);
    }

    #[test]
    fn palette_projects_crate_colors_to_colorref() {
        let theme = ThemeSettings::default();
        let base = bamboo_native_ui::Palette::new(&to_crate_theme(&theme), true);
        let pal = Palette::new(&theme, true);
        assert_eq!(pal.background, COLORREF(base.background.to_colorref()));
        assert_eq!(pal.play_hover, COLORREF(base.play_hover.to_colorref()));
        assert_eq!(pal.text, colorref(232, 235, 238));
    }
}
