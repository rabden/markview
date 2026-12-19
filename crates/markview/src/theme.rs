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
    }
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
        && markview_markdown::spell::languages().iter().any(|l| l.code == language && l.grammar);
    markview_markdown::editor::spell::SpellConfig {
        enabled: settings.spellcheck,
        options: markview_markdown::spell::Options { language, grammar },
    }
    .set(cx);
    apply(
        &appearance(settings, system_dark, system_reduced_motion),
        cx,
    );
}
