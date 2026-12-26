//! markview's look lives in the `markview-markdown` crate, shared by Preview
//! and Edit; this resolves the app's settings into it.

use gpui_kit::{App, SharedString};

pub use markview_markdown::theme::*;
use markview_markdown::fonts;

use crate::settings::{self, Settings};

/// The look the settings ask for. `system_dark` is the appearance the
/// desktop reports; it stands in for the `None` (follow the system) color
/// scheme and motion preferences.
pub fn appearance(
    settings: &Settings,
    system_dark: bool,
    system_reduced_motion: bool,
) -> Appearance {
    Appearance {
        dark: settings.dark.unwrap_or(system_dark),
        accent: settings.accent,
        // The interface is always set in the bundled Geist.
        ui_font: SharedString::from(FONT_SANS),
        body_font: fonts::pick(&fonts::BODY_FONTS, settings.body_font.as_deref(), fonts::DEFAULT_BODY_FONT).into(),
        heading_font: fonts::pick(
            &fonts::HEADING_FONTS,
            settings.heading_font.as_deref(),
            fonts::DEFAULT_HEADING_FONT,
        )
        .into(),
        code_font: fonts::pick(&fonts::CODE_FONTS, settings.code_font.as_deref(), fonts::DEFAULT_CODE_FONT).into(),
        ui_font_size: settings.ui_font_size,
        md_text_size: settings.md_font_size,
        code_font_size: settings::code_size_for(settings.md_font_size),
        content_width: settings.content_width,
        math_enabled: settings.math_enabled,
        math_scale: settings::DEFAULT_MATH_SCALE,
        reduce_motion: settings.reduce_motion.unwrap_or(system_reduced_motion),
        layout: settings.layout,
        window_controls_position: settings.window_controls_position,
        window_controls_style: settings.window_controls_style,
    }
}

fn cached_spell_languages() -> &'static [markview_markdown::spell::Language] {
    static LANGUAGES: std::sync::OnceLock<Vec<markview_markdown::spell::Language>> =
        std::sync::OnceLock::new();
    LANGUAGES.get_or_init(markview_markdown::spell::languages)
}

/// Resolve settings against what the system reports and apply them.
pub fn apply_settings(
    settings: &Settings,
    system_dark: bool,
    system_reduced_motion: bool,
    cx: &mut App,
) {
    crate::web::set_enabled(settings.remote_images);
    let language = settings.spell_language();
    let grammar = settings.grammar_check
        && cached_spell_languages().iter().any(|l| l.code == language && l.grammar);
    markview_markdown::editor::spell::SpellConfig {
        enabled: settings.spellcheck,
        options: markview_markdown::spell::Options { language, grammar },
    }
    .set(cx);
    let appearance = appearance(settings, system_dark, system_reduced_motion);
    let cursor_blink = if appearance.reduce_motion {
        gpui_kit::component::input::CursorBlink::steady()
    } else {
        gpui_kit::component::input::CursorBlink::blinking(std::time::Duration::from_millis(500))
            .with_idle_timeout(std::time::Duration::from_secs(10))
    };
    apply(&appearance, cx);
    if gpui_kit::component::Theme::global(cx).cursor_blink != cursor_blink {
        gpui_kit::component::Theme::update(cx, |theme| {
            theme.cursor_blink = cursor_blink;
        });
    }
}


/// Detect whether the OS currently prefers dark appearance.
///
/// Checks GPUI's `window_appearance()` first. On Linux, GPUI's async XDG
/// Desktop Portal read can still be uninitialized on the first frame (returning
/// `WindowAppearance::Light` even on dark desktops), so when `window_appearance`
/// reports light on Linux we synchronously probe XDG Desktop Portal, GNOME
/// `gsettings`, `GTK_THEME`, and KDE `kdeglobals`.
pub fn detect_system_dark(cx: &App) -> bool {
    if matches!(
        cx.window_appearance(),
        gpui_kit::WindowAppearance::Dark | gpui_kit::WindowAppearance::VibrantDark
    ) {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        if linux_desktop_prefers_dark() {
            return true;
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn linux_desktop_prefers_dark() -> bool {
    use std::process::Command;

    // 1. XDG Desktop Portal org.freedesktop.appearance color-scheme (1 = prefer-dark)
    if let Ok(out) = Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply=literal",
            "--dest=org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings.Read",
            "string:org.freedesktop.appearance",
            "string:color-scheme",
        ])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout);
            if s.contains("uint32 1") {
                return true;
            }
            if s.contains("uint32 2") {
                return false;
            }
        }
    }

    // 2. GNOME / GTK4 gsettings color-scheme
    if let Ok(out) = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).to_lowercase();
            if s.contains("prefer-dark") {
                return true;
            }
            if s.contains("prefer-light") {
                return false;
            }
        }
    }

    // 3. GTK_THEME environment variable
    if let Ok(theme) = std::env::var("GTK_THEME") {
        let lower = theme.to_lowercase();
        if lower.ends_with(":dark") || lower.contains("-dark") {
            return true;
        }
    }

    // 4. GTK3 gsettings gtk-theme
    if let Ok(out) = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "gtk-theme"])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).to_lowercase();
            if s.contains("dark") {
                return true;
            }
        }
    }

    // 5. KDE Plasma ~/.config/kdeglobals ColorScheme
    if let Some(cfg) = dirs::config_dir() {
        if let Ok(kde) = std::fs::read_to_string(cfg.join("kdeglobals")) {
            for line in kde.lines() {
                let trimmed = line.trim();
                if let Some(val) = trimmed.strip_prefix("ColorScheme=") {
                    if val.to_lowercase().contains("dark") {
                        return true;
                    }
                }
            }
        }
    }

    false
}
