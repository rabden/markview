//! markview's look, shared by Preview and Edit: zeron's palette, typography
//! and syntax colors.
//!
//! Ported from zeron's `crates/ui/src/theme.rs` (MIT, (c) 2026 Wing). Two
//! appearances share one token set. Light is designed rather than inverted:
//! the content panel is white and the shell recedes to grey, and accents step
//! down to their 600-level siblings so they keep their contrast on white.
//!
//! [`Palette`] is a gpui global read by the preview renderer and the shell.
//! [`apply`] also pushes the palette into gpui-kit's theme, so its buttons,
//! menus, inputs and the block editor wear the same colors and fonts.

use std::borrow::Cow;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, BoxShadow, Global, Hsla, Pixels, SharedString, hsla, px};
use serde::{Deserialize, Serialize};


pub const FONT_SANS: &str = "Geist";
pub const FONT_MONO: &str = "Geist Mono";
/// The color emoji every text falls back to: a bundled bitmap build of Noto
/// Color Emoji, since GPUI draws nothing for COLRv1 emoji fonts (see
/// `assets/fonts/emoji/README.md`).
pub const FONT_EMOJI: &str = "Markview Emoji";
const EMOJI: &[u8] = include_bytes!("../assets/fonts/emoji/MarkviewEmoji.ttf");

/// zeron's body line height per unit of text size (22 px at 14 px).
/// gpui-notion's body leading.
pub const MD_LINE_RATIO: f32 = 1.6;

/// Shared Material 3 Expressive corner radii for shape tension across the
/// shell, inset document sheet, segmented tonal stacks, controls, and dialogs.
pub const RADIUS_PILL: f32 = 9999.0;
pub const RADIUS_SEGMENT_INNER: f32 = 6.0;
pub const RADIUS_CONTROL: f32 = 12.0;
pub const RADIUS_CARD: f32 = 18.0;
pub const RADIUS_SHEET: f32 = 22.0;
pub const RADIUS_DIALOG: f32 = 28.0;

const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Geist.ttf"),
    include_bytes!("../assets/fonts/Geist-Italic.ttf"),
    include_bytes!("../assets/fonts/Geist-Medium.ttf"),
    include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Geist-SemiBoldItalic.ttf"),
    include_bytes!("../assets/fonts/Geist-Bold.ttf"),
    include_bytes!("../assets/fonts/Geist-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/GeistMono.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Bold.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Italic.ttf"),
];

/// Core UI faces (Geist + Geist Mono, ~1.4 MB) loaded eagerly at startup
/// and used for SVG diagram rendering without paging in all 16 MB of fonts.
pub fn core_ui_fonts() -> impl Iterator<Item = &'static [u8]> {
    FONTS.iter().copied()
}

/// The bundled faces, Geist first, then the document fonts from
/// [`crate::fonts`], for tests and full-catalog checks.
pub fn bundled_fonts() -> impl Iterator<Item = &'static [u8]> {
    FONTS.iter().chain(crate::fonts::FILES).copied().chain(std::iter::once(EMOJI))
}

/// The fallbacks every text carries, so characters its own font lacks
/// (emoji) come from the bundled faces rather than whatever the device has.
pub fn font_fallbacks() -> gpui_kit::FontFallbacks {
    gpui_kit::FontFallbacks::from_fonts(vec![FONT_EMOJI.to_string()])
}

/// `family` with [`font_fallbacks`]: for text shaped outside an element,
/// which does not inherit them from the window's text style.
pub fn font(family: impl Into<SharedString>) -> gpui_kit::Font {
    gpui_kit::Font { fallbacks: Some(font_fallbacks()), ..gpui_kit::font(family) }
}

/// Register only the core UI faces (Geist + Geist Mono) at startup.
/// Document reading fonts and the 10.8 MB color emoji font load lazily on demand.
pub fn load_fonts(cx: &mut App) {
    let fonts = core_ui_fonts().map(Cow::Borrowed).collect();
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("markview: could not load the core bundled fonts: {error}");
    }
}

/// Lazily register a bundled document font family the first time it is selected.
pub fn ensure_font_family(family: &str, cx: &mut App) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static LOADED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let files = crate::fonts::files_for_family(family);
    if files.is_empty() {
        return;
    }
    let set = LOADED.get_or_init(|| Mutex::new(HashSet::new()));
    let newly_inserted = set.lock().map(|mut g| g.insert(family.to_string())).unwrap_or(false);
    if newly_inserted {
        let fonts = files.iter().copied().map(Cow::Borrowed).collect();
        if let Err(error) = cx.text_system().add_fonts(fonts) {
            eprintln!("markview: could not load font family {family}: {error}");
        }
    }
}

/// Lazily register the bundled 10.8 MB bitmap color emoji font on first emoji encounter.
pub fn ensure_emoji_font(cx: &mut App) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static LOADED: AtomicBool = AtomicBool::new(false);
    if !LOADED.swap(true, Ordering::AcqRel) {
        if let Err(error) = cx.text_system().add_fonts(vec![Cow::Borrowed(EMOJI)]) {
            eprintln!("markview: could not load the emoji font: {error}");
        }
    }
}

/// Scan text for likely emoji / pictograph codepoints and lazily register the emoji font if present.
pub fn ensure_emoji_font_for_text(text: &str, cx: &mut App) {
    if text.chars().any(|c| matches!(c as u32, 0x2300..=0x27BF | 0x1F000..=0x1FAFF)) {
        ensure_emoji_font(cx);
    }
}

/// The accent overlays zeron offers on top of its theme: the default indigo
/// plus six preset hues, each with a dark- and a light-mode shade. Ported
/// from zeron's `AccentPreset`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccentPreset {
    #[default]
    Zeron,
    Orange,
    Amber,
    Green,
    Cyan,
    Blue,
    Pink,
}

impl AccentPreset {
    pub const ALL: [Self; 7] = [
        Self::Zeron,
        Self::Orange,
        Self::Amber,
        Self::Green,
        Self::Cyan,
        Self::Blue,
        Self::Pink,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Zeron => "Indigo",
            Self::Orange => "Orange",
            Self::Amber => "Amber",
            Self::Green => "Green",
            Self::Cyan => "Cyan",
            Self::Blue => "Blue",
            Self::Pink => "Pink",
        }
    }

    /// This preset's accent for one appearance, from zeron's built-in table.
    pub fn color(self, dark: bool) -> Hsla {
        let (dark_hex, light_hex) = match self {
            Self::Zeron => (0x8b7cf6, 0x5b43e8),
            Self::Orange => (0xfb923c, 0xc2410c),
            Self::Amber => (0xfbbf24, 0xa16207),
            Self::Green => (0x4ade80, 0x15803d),
            Self::Cyan => (0x22d3ee, 0x0e7490),
            Self::Blue => (0x60a5fa, 0x2563eb),
            Self::Pink => (0xf472b6, 0xbe185d),
        };
        hex_hsla(if dark { dark_hex } else { light_hex })
    }

    /// Hand-picked, hue-shifted high-luminance companion ("1 + 1 = 3" energy)
    /// for luminous washes, active highlights, and subtle ambient glows.
    pub fn luminous(self, dark: bool) -> Hsla {
        let (dark_hex, light_hex) = match self {
            Self::Zeron => (0x7cb3ff, 0x4f7cff),  // electric periwinkle / sky-violet
            Self::Blue => (0x38e2ff, 0x06b6d4),   // electric cyan
            Self::Cyan => (0x5ef2d6, 0x14b8a6),   // luminous aqua-mint
            Self::Green => (0x6ef7a7, 0x10b981),  // vibrant emerald-spring
            Self::Amber => (0xffdf6b, 0xf59e0b),  // incandescent warm gold
            Self::Orange => (0xff7a70, 0xf97316), // luminous coral-amber
            Self::Pink => (0xf9a8ff, 0xe879f9),   // warm rose-orchid
        };
        hex_hsla(if dark { dark_hex } else { light_hex })
    }
}

/// An exact `#rrggbb` color as `Hsla`.
fn hex_hsla(hex: u32) -> Hsla {
    let r = ((hex >> 16) & 0xff) as f32 / 255.0;
    let g = ((hex >> 8) & 0xff) as f32 / 255.0;
    let b = (hex & 0xff) as f32 / 255.0;
    let (h, s, l) = rgb_to_hsl(r, g, b);
    hsla(h, s, l, 1.0)
}

/// Where the window's controls live.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layout {
    /// markview's own: every control in one top bar, recents in a card.
    #[default]
    TopBar,
    /// zeron's: a sidebar with open and new, the outline and recent files.
    Sidebar,
}

/// Which side of the title bar Linux client-side window controls sit on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowControlsPosition {
    /// Mac-like: close / minimize / maximize on the left.
    Left,
    /// Current default: minimize / maximize / close on the right.
    #[default]
    Right,
}

/// Visual style of Linux client-side window controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowControlsStyle {
    /// Current circular glyph buttons.
    #[default]
    Default,
    /// macOS-style red / yellow / green traffic light dots.
    TrafficLight,
}

/// Everything the look depends on, resolved from [`Settings`]: color scheme,
/// accent, fonts, sizes, math rendering, and motion.
#[derive(Clone, Debug)]
pub struct Appearance {
    pub dark: bool,
    pub accent: AccentPreset,
    /// The interface's font: menus, dialogs, the shell. Not the document's.
    pub ui_font: SharedString,
    /// The document's fonts, from [`crate::fonts`].
    pub body_font: SharedString,
    pub heading_font: SharedString,
    pub code_font: SharedString,
    pub ui_font_size: f32,
    pub md_text_size: f32,
    pub code_font_size: f32,
    pub content_width: f32,
    pub math_enabled: bool,
    pub math_scale: u16,
    /// Resolved (not `Option`): the system preference when unset in settings.
    pub reduce_motion: bool,
    pub layout: Layout,
    pub window_controls_position: WindowControlsPosition,
    pub window_controls_style: WindowControlsStyle,
}

#[derive(Debug, Clone)]
pub struct Palette {
    pub dark: bool,
    /// Outer window shell behind the inset document sheet (NotebookLM / Drive
    /// tonal frame: near-black obsidian in dark, soft cool mist in light).
    pub shell_bg: Hsla,
    /// Main document sheet. Dark: deep neutral charcoal. Light: pure white.
    pub bg: Hsla,
    /// Shell and sidebar rail: blends seamlessly with `shell_bg`.
    pub surface: Hsla,
    /// Borderless tonal card surface for grouped controls and recents.
    pub surface_card: Hsla,
    /// Opaque pills and chips that sit proud of the panel.
    pub surface_raised: Hsla,
    /// Popovers, menus and dialogs.
    pub surface_overlay: Hsla,
    pub element_hover: Hsla,
    pub element_active: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_faint: Hsla,
    /// Primary button plate: near-white on dark, near-black on light.
    pub solid: Hsla,
    pub on_solid: Hsla,
    pub accent: Hsla,
    pub accent_strong: Hsla,
    /// Hue-shifted high-luminance companion from [`AccentPreset::luminous`].
    pub accent_luminous: Hsla,
    /// Translucent luminous halo calibrated for light & dark surfaces.
    pub accent_glow: Hsla,
    pub accent_wash: Hsla,
    /// Crisp ink on solid `accent` fills (dark ink on bright dark-mode accents).
    pub on_accent: Hsla,
    /// M3 Expressive primary container (squircle FABs, vibrant floating toolbar).
    pub primary_container: Hsla,
    pub on_primary_container: Hsla,
    /// M3 Expressive secondary container (full-pill active nav & toggles).
    pub secondary_container: Hsla,
    pub on_secondary_container: Hsla,
    pub selection: Hsla,
    pub caret: Hsla,
    pub code_text: Hsla,
    pub code_wash: Hsla,
    /// Behind `<mark>` text, and the editor's highlight.
    pub mark_wash: Hsla,
    pub danger: Hsla,
    pub warning: Hsla,
    pub warning_muted: Hsla,
    pub success: Hsla,
    pub syntax: SyntaxPalette,
    /// The interface's font.
    pub font_sans: SharedString,
    /// The document's body text, headings and code.
    pub font_body: SharedString,
    pub font_heading: SharedString,
    pub font_mono: SharedString,
    /// Interface base font size (chrome, menus, dialogs, overlays).
    pub ui_font_size: f32,
    /// Document body text size in the preview (zeron: 14 px).
    pub md_text_size: f32,
    /// Body line height, kept at zeron's 22/14 ratio to the text size.
    pub md_line_height: f32,
    /// Code frame text size in the preview (zeron: 12.5 px).
    pub code_text_size: f32,
    /// The preview column's maximum reading width (zeron: 900 px).
    pub content_width: f32,
    /// Whether LaTeX math is typeset; off shows the source as code.
    pub math_enabled: bool,
    /// Math size in percent of the surrounding text.
    pub math_scale: u16,
    /// Resolved reduced-motion preference.
    pub reduce_motion: bool,
    /// Top bar or sidebar.
    pub layout: Layout,
    pub window_controls_position: WindowControlsPosition,
    pub window_controls_style: WindowControlsStyle,
}

impl Global for Palette {}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            dark: false,
            accent: AccentPreset::default(),
            ui_font: FONT_SANS.into(),
            body_font: crate::fonts::DEFAULT_BODY_FONT.into(),
            heading_font: crate::fonts::DEFAULT_HEADING_FONT.into(),
            code_font: FONT_MONO.into(),
            ui_font_size: 14.0,
            md_text_size: 16.0,
            code_font_size: 14.0,
            content_width: 620.0,
            math_enabled: true,
            math_scale: 100,
            reduce_motion: false,
            layout: Layout::default(),
            window_controls_position: WindowControlsPosition::default(),
            window_controls_style: WindowControlsStyle::default(),
        }
    }
}

impl Palette {
    pub fn of(cx: &App) -> &Palette {
        cx.global::<Palette>()
    }

    /// The palette, or the default light one where none has been applied
    /// (the editor running on its own, as in its tests).
    pub fn current(cx: &App) -> Palette {
        cx.try_global::<Palette>()
            .cloned()
            .unwrap_or_else(|| Palette::light(&Appearance::default()))
    }

    /// Dark theme: deep obsidian document sheet (#131417) framed by subtly
    /// accent-harmonized dark tonal surfaces (0.06-0.09 saturation toward
    /// `accent.h`) with M3 Expressive containers and luminous companions.
    pub fn dark(a: &Appearance) -> Self {
        let danger = oklch(0.704, 0.191, 22.216);
        let accent = a.accent.color(true);
        let accent_luminous = a.accent.luminous(true);
        let strong = mix(accent, black(), 0.18);
        let text = hex_hsla(0xf0f1f4);
        let shell_bg = tint_neutral(0.055, accent.h, 0.06);
        let bg = hex_hsla(0x131417);
        let surface = shell_bg;
        let surface_card = tint_neutral(0.125, accent.h, 0.065);
        let surface_raised = tint_neutral(0.175, accent.h, 0.07);
        let surface_overlay = tint_neutral(0.215, accent.h, 0.075);
        let primary_container = hsla(accent.h, (accent.s * 0.54).min(0.64), 0.23, 1.0);
        let on_primary_container = hsla(accent_luminous.h, (accent_luminous.s * 0.82).min(0.92), 0.88, 1.0);
        let secondary_container = hsla(accent.h, (accent.s * 0.42).min(0.52), 0.19, 1.0);
        let on_secondary_container = hsla(accent_luminous.h, (accent_luminous.s * 0.78).min(0.88), 0.88, 1.0);
        Self {
            dark: true,
            shell_bg,
            bg,
            surface,
            surface_card,
            surface_raised,
            surface_overlay,
            element_hover: hsla(0.0, 0.0, 1.0, 0.075),
            element_active: hsla(0.0, 0.0, 1.0, 0.13),
            border: hsla(0.0, 0.0, 1.0, 0.075),
            border_strong: hsla(0.0, 0.0, 1.0, 0.14),
            text,
            text_muted: hex_hsla(0x9ea2ad),
            text_faint: hex_hsla(0x858a96),
            solid: text,
            on_solid: shell_bg,
            accent,
            accent_strong: strong,
            accent_luminous,
            accent_glow: accent_luminous.opacity(0.28),
            accent_wash: mix(accent, accent_luminous, 0.35).opacity(0.24),
            on_accent: hex_hsla(0x090a0c),
            primary_container,
            on_primary_container,
            secondary_container,
            on_secondary_container,
            selection: accent_luminous.opacity(0.36),
            caret: accent_luminous,
            code_text: accent_luminous,
            code_wash: accent_luminous.opacity(0.13),
            mark_wash: gpui_kit::hsla(0.13, 0.8, 0.5, 0.30),
            danger,
            warning: oklch(0.828, 0.189, 84.429),
            warning_muted: oklch(0.924, 0.12, 95.746),
            success: oklch(0.765, 0.177, 163.223),
            syntax: SyntaxPalette::dark(text, hex_hsla(0x7c8396), danger),
            font_sans: a.ui_font.clone(),
            font_body: a.body_font.clone(),
            font_heading: a.heading_font.clone(),
            font_mono: a.code_font.clone(),
            ui_font_size: a.ui_font_size,
            md_text_size: a.md_text_size,
            md_line_height: a.md_text_size * MD_LINE_RATIO,
            code_text_size: a.code_font_size,
            content_width: a.content_width,
            math_enabled: a.math_enabled,
            math_scale: a.math_scale,
            reduce_motion: a.reduce_motion,
            layout: a.layout,
            window_controls_position: a.window_controls_position,
            window_controls_style: a.window_controls_style,
        }
    }

    /// Light theme: pure white inset document sheet (#ffffff) framed by calm
    /// accent-harmonized mist surfaces (0.10-0.18 saturation toward `accent.h`),
    /// with M3 Expressive pastel containers and hue-shifted luminous washes.
    pub fn light(a: &Appearance) -> Self {
        let danger = oklch(0.577, 0.245, 27.325);
        let accent = a.accent.color(false);
        let accent_luminous = a.accent.luminous(false);
        let text = hex_hsla(0x1b1e24);
        let shell_bg = tint_neutral(0.955, accent.h, 0.05);
        let surface = shell_bg;
        let surface_card = tint_neutral(0.925, accent.h, 0.055);
        let surface_raised = tint_neutral(0.978, accent.h, 0.03);
        let surface_overlay = tint_neutral(0.994, accent.h, 0.02);
        let primary_container = hsla(accent_luminous.h, (accent_luminous.s * 0.76).min(0.88), 0.90, 1.0);
        let on_primary_container = hsla(accent.h, (accent.s * 0.92).min(0.96), 0.26, 1.0);
        let secondary_container = hsla(accent.h, (accent.s * 0.68).min(0.82), 0.92, 1.0);
        let on_secondary_container = hsla(accent.h, (accent.s * 0.88).min(0.94), 0.28, 1.0);
        Self {
            dark: false,
            shell_bg,
            bg: hex_hsla(0xffffff),
            surface,
            surface_card,
            surface_raised,
            surface_overlay,
            element_hover: hsla(0.62, 0.18, 0.14, 0.055),
            element_active: hsla(0.62, 0.18, 0.14, 0.10),
            border: hsla(0.0, 0.0, 0.0, 0.07),
            border_strong: hsla(0.0, 0.0, 0.0, 0.12),
            text,
            text_muted: hex_hsla(0x525866),
            text_faint: hex_hsla(0x5e6574),
            solid: hex_hsla(0x181b20),
            on_solid: hex_hsla(0xffffff),
            accent,
            accent_strong: accent,
            accent_luminous,
            accent_glow: accent_luminous.opacity(0.20),
            accent_wash: mix(accent, accent_luminous, 0.40).opacity(0.12),
            on_accent: hex_hsla(0xffffff),
            primary_container,
            on_primary_container,
            secondary_container,
            on_secondary_container,
            selection: accent_luminous.opacity(0.20),
            caret: accent,
            code_text: hsla(accent.h, accent.s * 0.62, accent.l * 0.88, 1.0),
            code_wash: hsla(0.0, 0.0, 0.0, 0.055),
            mark_wash: gpui_kit::hsla(0.14, 0.95, 0.55, 0.38),
            danger,
            warning: oklch(0.555, 0.163, 48.998),
            warning_muted: oklch(0.473, 0.137, 46.201),
            success: oklch(0.596, 0.145, 163.225),
            syntax: SyntaxPalette::light(text, hex_hsla(0x6e7687), oklch(0.505, 0.213, 27.518)),
            font_sans: a.ui_font.clone(),
            font_body: a.body_font.clone(),
            font_heading: a.heading_font.clone(),
            font_mono: a.code_font.clone(),
            ui_font_size: a.ui_font_size,
            md_text_size: a.md_text_size,
            md_line_height: a.md_text_size * MD_LINE_RATIO,
            code_text_size: a.code_font_size,
            content_width: a.content_width,
            math_enabled: a.math_enabled,
            math_scale: a.math_scale,
            reduce_motion: a.reduce_motion,
            layout: a.layout,
            window_controls_position: a.window_controls_position,
            window_controls_style: a.window_controls_style,
        }
    }

    /// Overhead specular top-edge rim highlight for dark-mode floating surfaces.
    pub fn specular_rim(&self) -> Hsla {
        if self.dark {
            hsla(0.0, 0.0, 1.0, 0.16)
        } else {
            self.border
        }
    }

    /// Subtle perimeter border for floating popovers, menus, and toasts.
    pub fn floating_border(&self) -> Hsla {
        if self.dark {
            hsla(0.0, 0.0, 1.0, 0.08)
        } else {
            self.border.opacity(0.65)
        }
    }

    /// Two-tier ambient + tight contact elevation shadow for popovers, menus,
    /// toolbars, and toasts.
    pub fn elevation_popover(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow::new(px(0.0), px(6.0), hsla(0.0, 0.0, 0.0, if self.dark { 0.30 } else { 0.09 }))
                .blur_radius(px(20.0))
                .spread_radius(px(-4.0)),
            BoxShadow::new(px(0.0), px(2.0), hsla(0.0, 0.0, 0.0, if self.dark { 0.18 } else { 0.05 }))
                .blur_radius(px(6.0))
                .spread_radius(px(0.0)),
        ]
    }

    /// Two-tier ambient + tight contact elevation shadow for dialogs and modals.
    pub fn elevation_modal(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow::new(px(0.0), px(16.0), hsla(0.0, 0.0, 0.0, if self.dark { 0.38 } else { 0.12 }))
                .blur_radius(px(40.0))
                .spread_radius(px(-8.0)),
            BoxShadow::new(px(0.0), px(4.0), hsla(0.0, 0.0, 0.0, if self.dark { 0.22 } else { 0.06 }))
                .blur_radius(px(12.0))
                .spread_radius(px(-2.0)),
        ]
    }

    /// Backward-compatible alias for [`Self::elevation_popover`].
    pub fn floating_shadows(&self) -> Vec<BoxShadow> {
        self.elevation_popover()
    }

    /// Translucent fill ink: soft white on dark, soft black on light. Alphas
    /// are quoted in dark-mode terms.
    pub fn ink(&self, alpha: f32) -> Hsla {
        if self.dark {
            hsla(0.0, 0.0, 1.0, alpha)
        } else {
            hsla(0.0, 0.0, 0.0, alpha)
        }
    }

    /// Translucent hairline ink. Edges need more ink on white than fills do.
    pub fn hairline(&self, alpha: f32) -> Hsla {
        if self.dark {
            hsla(0.0, 0.0, 1.0, alpha)
        } else {
            hsla(0.0, 0.0, 0.0, (alpha * 1.35).min(0.5))
        }
    }

    #[inline]
    pub fn ui_scale(&self) -> f32 {
        (self.ui_font_size / 14.0).clamp(0.75, 1.5)
    }

    #[inline]
    pub fn ui_f32(&self, base: f32) -> f32 {
        base * self.ui_scale()
    }

    #[inline]
    pub fn ui_px(&self, base: f32) -> Pixels {
        px(self.ui_f32(base))
    }
}

/// Switch to the appearance (dark or light, with its accent and typography)
/// and push the palette into gpui-kit's theme.
pub fn apply(a: &Appearance, cx: &mut App) {
    ensure_font_family(a.heading_font.as_ref(), cx);
    ensure_font_family(a.body_font.as_ref(), cx);
    ensure_font_family(a.code_font.as_ref(), cx);
    let palette = if a.dark { Palette::dark(a) } else { Palette::light(a) };
    Theme::change(
        if a.dark { ThemeMode::Dark } else { ThemeMode::Light },
        None,
        cx,
    );
    // Inline code in the document is set in the code font.
    gpui_kit::base::input::set_code_font_family(Some(palette.font_mono.clone()));
    let p = palette.clone();
    Theme::update(cx, move |theme| {
        theme.font_family = p.font_sans.clone();
        theme.mono_font_family = p.font_mono.clone();
        theme.font_size = px(a.ui_font_size);
        theme.mono_font_size = px(a.code_font_size);
        theme.radius = px(14.0);
        theme.radius_lg = px(20.0);
        theme.shadow = false;
        crate::toast::configure(theme);
        let c = &mut theme.colors;
        c.background = p.bg;
        c.foreground = p.text;
        c.muted = p.surface_card;
        c.muted_foreground = p.text_muted;
        c.border = p.border;
        c.input = p.border_strong;
        // PopupMenu paints its gliding hover/active plate with `theme.ring`
        // and mixes hovered text toward white (`mix(popover_foreground, white, lit)`).
        // Replace `accent_luminous` (harsh sky-blue `#7cb3ff` on Zeron dark) with
        // a calm M3 Expressive tonal fill that keeps white menu text legible in
        // both appearances (`secondary_container` alone is L=0.92 in light mode).
        c.ring = if p.dark {
            mix(p.secondary_container, p.accent, 0.28)
        } else {
            p.accent
        };
        c.caret = p.caret;
        c.selection = p.selection;
        c.accent = p.secondary_container;
        c.accent_foreground = p.on_secondary_container;
        c.primary = p.solid;
        c.primary_hover = p.solid.opacity(0.9);
        c.primary_active = p.solid.opacity(0.8);
        c.primary_foreground = p.on_solid;
        c.secondary = p.ink(0.06);
        c.secondary_hover = p.element_hover;
        c.secondary_active = p.element_active;
        c.secondary_foreground = p.text;
        c.button = p.ink(0.0);
        c.button_hover = p.element_hover;
        c.button_active = p.element_active;
        c.button_foreground = p.text;
        c.popover = p.surface_overlay;
        c.popover_foreground = p.text;
        c.list = p.surface_overlay;
        c.list_hover = p.secondary_container;
        c.list_active = p.primary_container;
        c.list_active_border = p.floating_border();
        c.sidebar = p.surface;
        c.sidebar_foreground = p.text;
        c.sidebar_border = p.border;
        c.sidebar_accent = p.element_hover;
        c.sidebar_accent_foreground = p.text;
        c.title_bar = p.surface;
        c.title_bar_border = p.border;
        c.window_border = p.border;
        c.link = p.text;
        c.link_hover = p.accent;
        c.link_active = p.accent;
        c.danger = p.danger;
        c.warning = p.warning;
        c.success = p.success;
        c.tab_bar = p.surface;
        c.tab_bar_segmented = p.ink(0.06);
        c.tab = p.ink(0.0);
        c.tab_active = p.surface_overlay;
        c.tab_foreground = p.text_muted;
        c.tab_active_foreground = p.text;
        c.scrollbar = p.ink(0.0);
        c.scrollbar_thumb = p.text.opacity(0.30);
        c.scrollbar_thumb_hover = p.text.opacity(0.42);
        c.drop_target = p.accent_glow;
        c.drag_border = p.accent_luminous;
        c.overlay = hsla(0.0, 0.0, 0.0, if p.dark { 0.6 } else { 0.25 });
    });
    cx.set_global(palette);
    crate::edit::style(cx);
}

/// A perceptually calm neutral tinted toward `accent_h` with `chroma`
/// saturation (clamped so backgrounds remain subtle and harmonious).
pub fn tint_neutral(base_l: f32, accent_h: f32, chroma: f32) -> Hsla {
    hsla(
        accent_h.rem_euclid(1.0),
        chroma.clamp(0.0, 0.25),
        base_l.clamp(0.0, 1.0),
        1.0,
    )
}

/// Blend `color` toward `toward` by `amount` (0..1), in HSL space.
fn mix(color: Hsla, toward: Hsla, amount: f32) -> Hsla {
    Hsla {
        h: color.h + (toward.h - color.h) * amount,
        s: color.s + (toward.s - color.s) * amount,
        l: color.l + (toward.l - color.l) * amount,
        a: color.a + (toward.a - color.a) * amount,
    }
}

fn black() -> Hsla {
    hsla(0.0, 0.0, 0.0, 1.0)
}

/// zeron's syntax colors: indigo keywords and functions, emerald strings,
/// amber numbers and types, pink specials; text-safe darker tones on light.
#[derive(Debug, Clone)]
pub struct SyntaxPalette {
    pub comment: Hsla,
    pub keyword: Hsla,
    pub string: Hsla,
    pub special: Hsla,
    pub number: Hsla,
    pub type_name: Hsla,
    pub builtin: Hsla,
    pub function: Hsla,
    pub property: Hsla,
    pub constant: Hsla,
    pub text: Hsla,
    pub invalid: Hsla,
}

/// zeron softens the syntax hues to 72% of their saturation.
fn tone(mut color: Hsla) -> Hsla {
    color.s *= 0.72;
    color
}

impl SyntaxPalette {
    fn dark(text: Hsla, comment: Hsla, danger: Hsla) -> Self {
        Self::from_hues(
            text,
            comment,
            danger,
            [
                oklch(0.673, 0.182, 276.935),
                oklch(0.718, 0.202, 349.761),
                oklch(0.765, 0.177, 163.223),
                oklch(0.828, 0.189, 84.429),
            ],
        )
    }

    fn light(text: Hsla, comment: Hsla, danger: Hsla) -> Self {
        Self::from_hues(
            text,
            comment,
            danger,
            [
                oklch(0.47, 0.20, 276.966),
                oklch(0.47, 0.17, 0.584),
                oklch(0.46, 0.11, 163.225),
                oklch(0.47, 0.12, 48.998),
            ],
        )
    }

    fn from_hues(text: Hsla, comment: Hsla, danger: Hsla, hues: [Hsla; 4]) -> Self {
        let [indigo, pink, emerald, amber] = hues.map(tone);
        Self {
            comment,
            keyword: indigo,
            string: emerald,
            special: pink,
            number: amber,
            type_name: amber,
            builtin: emerald,
            function: indigo,
            property: amber,
            constant: emerald,
            text,
            invalid: tone(danger),
        }
    }

    /// The color for a tree-sitter capture name such as `function.method`.
    /// Mirrors zeron's capture table: the longest known prefix wins.
    pub fn capture(&self, name: &str) -> Option<Hsla> {
        let mut key = name;
        loop {
            let color = match key {
                "comment" => Some(self.comment),
                "keyword" | "conditional" | "repeat" | "include" | "exception" => {
                    Some(self.keyword)
                }
                "string" | "text.literal" => Some(self.string),
                "string.special" | "string.escape" | "string.regex" | "escape" | "text.uri"
                | "link_uri" | "function.builtin" | "function.macro" | "variable.builtin"
                | "variable.special" | "tag" | "text.emphasis" | "emphasis" => Some(self.special),
                "number" | "boolean" | "float" | "type" | "constructor" | "property"
                | "attribute" | "label" | "text.reference" | "variable.member" => {
                    Some(self.number)
                }
                "type.builtin" | "constant" | "constant.builtin" => Some(self.constant),
                "function" | "method" | "text.title" | "title" | "text.strong" | "strong" => {
                    Some(self.function)
                }
                "error" => Some(self.invalid),
                "variable" | "variable.parameter" | "operator" | "punctuation" => Some(self.text),
                _ => None,
            };
            if color.is_some() {
                return color;
            }
            key = key.rsplit_once('.')?.0;
        }
    }
}

/// An exact achromatic tone from an 8-bit channel value (`grey(13)` is #0d0d0d).
pub fn grey(value: u8) -> Hsla {
    hsla(0.0, 0.0, value as f32 / 255.0, 1.0)
}

/// A neutral (chroma 0) oklch tone.
pub fn neutral(lightness: f32) -> Hsla {
    let [v, _, _] = oklch_to_srgb(lightness, 0.0, 0.0);
    hsla(0.0, 0.0, v, 1.0)
}

/// Convert an oklch color (CSS notation: L 0..1, C, H in degrees) to Hsla.
pub fn oklch(l: f32, c: f32, h_deg: f32) -> Hsla {
    let [r, g, b] = oklch_to_srgb(l, c, h_deg);
    let (h, s, l) = rgb_to_hsl(r, g, b);
    hsla(h, s, l, 1.0)
}

/// oklch to sRGB (each 0..1, gamut-clipped per channel), per Björn
/// Ottosson's OKLab definition.
fn oklch_to_srgb(l: f32, c: f32, h_deg: f32) -> [f32; 3] {
    let h = h_deg.to_radians();
    let a = c * h.cos();
    let b = c * h.sin();
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_93 * s3;
    let g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_4 * s3;
    let b = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;
    [gamma_encode(r), gamma_encode(g), gamma_encode(b)]
}

fn gamma_encode(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let delta = max - min;
    if delta < f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };
    let h = if (max - r).abs() < f32::EPSILON {
        ((g - b) / delta).rem_euclid(6.0)
    } else if (max - g).abs() < f32::EPSILON {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    } / 6.0;
    (h, s, l)
}

/// `#rrggbb` for `color` composited over an opaque `background`.
pub fn hex_over(color: Hsla, background: Hsla) -> String {
    let c = color.to_rgb();
    let bg = background.to_rgb();
    let mix = |fg: f32, bg: f32| ((fg * c.a + bg * (1.0 - c.a)) * 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        mix(c.r, bg.r),
        mix(c.g, bg.g),
        mix(c.b, bg.b)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_presets_match_zerons_colors() {
        // The dark indigo is zeron's #8b7cf6.
        let indigo = AccentPreset::Zeron.color(true);
        assert!((indigo.to_rgb().r * 255.0 - 0x8b as f32).abs() < 0.5);
        assert!((indigo.to_rgb().g * 255.0 - 0x7c as f32).abs() < 0.5);
        assert!((indigo.to_rgb().b * 255.0 - 0xf6 as f32).abs() < 0.5);
        // Every preset has a distinct dark and light shade and luminous companion.
        for preset in AccentPreset::ALL {
            assert_ne!(preset.color(true), preset.color(false));
            assert_ne!(preset.luminous(true), preset.color(true));
            assert_ne!(preset.luminous(false), preset.color(false));
        }
    }

    #[test]
    fn light_and_dark_palettes_carry_the_accent() {
        let appearance = |dark: bool| Appearance {
            dark,
            accent: AccentPreset::Green,
            ui_font: FONT_SANS.into(),
            body_font: crate::fonts::DEFAULT_BODY_FONT.into(),
            heading_font: crate::fonts::DEFAULT_HEADING_FONT.into(),
            code_font: FONT_MONO.into(),
            ui_font_size: 14.0,
            md_text_size: 15.0,
            code_font_size: 13.0,
            content_width: 800.0,
            math_enabled: true,
            math_scale: 120,
            reduce_motion: false,
            layout: Default::default(),
            window_controls_position: Default::default(),
            window_controls_style: Default::default(),
        };
        for dark in [true, false] {
            let palette = if dark {
                Palette::dark(&appearance(true))
            } else {
                Palette::light(&appearance(false))
            };
            assert_eq!(palette.dark, dark);
            assert_eq!(palette.accent, AccentPreset::Green.color(dark));
            assert_eq!(palette.accent_luminous, AccentPreset::Green.luminous(dark));
            assert!(palette.accent_glow.a > 0.0 && palette.accent_glow.a < 0.5);
            assert_ne!(palette.surface_card, palette.bg);
            assert_eq!(palette.md_text_size, 15.0);
            assert_eq!(palette.md_line_height, 15.0 * MD_LINE_RATIO);
            assert_eq!(palette.code_text_size, 13.0);
            assert_eq!(palette.content_width, 800.0);
            assert_eq!(palette.math_scale, 120);
            assert!(palette.math_enabled);
        }
    }
}

#[cfg(test)]
mod font_load_timing {
    /// How long registering every bundled face takes, measured the way the
    /// text system does it (fontdb reads each face's tables). Run with
    /// `cargo test -p markview-markdown --release -- --ignored --nocapture font_load`.
    #[test]
    #[ignore]
    fn font_load_time() {
        let started = std::time::Instant::now();
        let mut db = resvg::usvg::fontdb::Database::new();
        let mut bytes = 0;
        for face in super::bundled_fonts() {
            bytes += face.len();
            db.load_font_source(resvg::usvg::fontdb::Source::Binary(std::sync::Arc::new(face)));
        }
        println!("{} faces, {} MB, {:?}", db.len(), bytes / (1024 * 1024), started.elapsed());
    }
}
