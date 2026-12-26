//! The typefaces markview ships for documents: a choice of heading, body
//! and code fonts that look the same on every machine, whatever the device
//! has installed. The reading fonts are under the SIL Open Font License (see
//! `assets/fonts/reading/OFL.md`); Geist and Geist Mono come with the theme.
//! Anthropic Serif (`assets/fonts/anthropic`, the Display cut) was added by
//! the project owner as the default heading face; it is not OFL.

/// Whether a face is a serif or a sans, for the settings' labels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Serif,
    Sans,
    Mono,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Serif => "Serif",
            Self::Sans => "Sans",
            Self::Mono => "Mono",
        }
    }
}

/// Fonts for headings: five serifs, then five sans.
pub const HEADING_FONTS: [(&str, Kind); 10] = [
    ("Anthropic Serif Display", Kind::Serif),
    ("Newsreader", Kind::Serif),
    ("Fraunces", Kind::Serif),
    ("Spectral", Kind::Serif),
    ("Literata", Kind::Serif),
    ("Inter", Kind::Sans),
    ("Geist", Kind::Sans),
    ("Plus Jakarta Sans", Kind::Sans),
    ("DM Sans", Kind::Sans),
    ("Manrope", Kind::Sans),
];

/// Fonts for body text: five serifs, then five sans.
pub const BODY_FONTS: [(&str, Kind); 10] = [
    ("Literata", Kind::Serif),
    ("Newsreader", Kind::Serif),
    ("Crimson Pro", Kind::Serif),
    ("Spectral", Kind::Serif),
    ("Noto Serif", Kind::Serif),
    ("Geist", Kind::Sans),
    ("Inter", Kind::Sans),
    ("Noto Sans", Kind::Sans),
    ("Public Sans", Kind::Sans),
    ("Work Sans", Kind::Sans),
];

/// Fonts for code.
pub const CODE_FONTS: [(&str, Kind); 5] = [
    ("Geist Mono", Kind::Mono),
    ("JetBrains Mono", Kind::Mono),
    ("Fira Code", Kind::Mono),
    ("Roboto Mono", Kind::Mono),
    ("Inconsolata", Kind::Mono),
];

/// A serif for headings and a sans for the text under them.
pub const DEFAULT_HEADING_FONT: &str = "Anthropic Serif Display";
pub const DEFAULT_BODY_FONT: &str = "Geist";
pub const DEFAULT_CODE_FONT: &str = "Geist Mono";

/// `name` if it is one of `fonts`, else `fallback`: a stored family the app
/// no longer ships (or a device font from before) reads as the default.
pub fn pick(fonts: &[(&'static str, Kind)], name: Option<&str>, fallback: &'static str) -> &'static str {
    name.and_then(|name| fonts.iter().find(|(font, _)| *font == name).map(|(font, _)| *font))
        .unwrap_or(fallback)
}

pub(crate) const FILES: &[&[u8]] = &[
    include_bytes!("../assets/fonts/anthropic/AnthropicSerif-Display-Regular-Static.otf"),
    include_bytes!("../assets/fonts/anthropic/AnthropicSerif-Display-RegularItalic-Static.otf"),
    include_bytes!("../assets/fonts/anthropic/AnthropicSerif-Display-Semibold-Static.otf"),
    include_bytes!("../assets/fonts/anthropic/AnthropicSerif-Display-SemiboldItalic-Static.otf"),
    include_bytes!("../assets/fonts/anthropic/AnthropicSerif-Display-Bold-Static.otf"),
    include_bytes!("../assets/fonts/anthropic/AnthropicSerif-Display-BoldItalic-Static.otf"),
    include_bytes!("../assets/fonts/reading/CrimsonPro-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/CrimsonPro-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/CrimsonPro-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/CrimsonPro-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/CrimsonPro-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/DMSans-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/DMSans-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/DMSans-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/DMSans-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/DMSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/FiraCode-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/FiraCode-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/FiraCode-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/Fraunces-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/Fraunces-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/Fraunces-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/Fraunces-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/Fraunces-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/Inconsolata-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/Inconsolata-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/Inconsolata-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/Inter-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/Inter-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/JetBrainsMono-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/JetBrainsMono-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/JetBrainsMono-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/JetBrainsMono-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/Literata-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/Literata-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/Literata-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/Literata-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/Literata-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/Manrope-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/Manrope-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/Manrope-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/Newsreader-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/Newsreader-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/Newsreader-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/Newsreader-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/Newsreader-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/NotoSans-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/NotoSans-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/NotoSans-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/NotoSans-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/NotoSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/NotoSerif-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/NotoSerif-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/NotoSerif-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/NotoSerif-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/NotoSerif-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/PlusJakartaSans-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/PlusJakartaSans-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/PlusJakartaSans-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/PlusJakartaSans-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/PlusJakartaSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/PublicSans-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/PublicSans-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/PublicSans-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/PublicSans-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/PublicSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/RobotoMono-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/RobotoMono-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/RobotoMono-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/RobotoMono-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/RobotoMono-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/Spectral-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/Spectral-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/Spectral-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/Spectral-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/Spectral-SemiBold.ttf"),
    include_bytes!("../assets/fonts/reading/WorkSans-Bold.ttf"),
    include_bytes!("../assets/fonts/reading/WorkSans-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/reading/WorkSans-Italic.ttf"),
    include_bytes!("../assets/fonts/reading/WorkSans-Regular.ttf"),
    include_bytes!("../assets/fonts/reading/WorkSans-SemiBold.ttf"),
];

/// Returns only the bundled font slices for a specific document font family
/// (empty for Geist / Geist Mono, which are already loaded at startup).
pub(crate) fn files_for_family(family: &str) -> &'static [&'static [u8]] {
    match family {
        "Anthropic Serif Display" => &FILES[0..6],
        "Crimson Pro" => &FILES[6..11],
        "DM Sans" => &FILES[11..16],
        "Fira Code" => &FILES[16..19],
        "Fraunces" => &FILES[19..24],
        "Inconsolata" => &FILES[24..27],
        "Inter" => &FILES[27..32],
        "JetBrains Mono" => &FILES[32..37],
        "Literata" => &FILES[37..42],
        "Manrope" => &FILES[42..45],
        "Newsreader" => &FILES[45..50],
        "Noto Sans" => &FILES[50..55],
        "Noto Serif" => &FILES[55..60],
        "Plus Jakarta Sans" => &FILES[60..65],
        "Public Sans" => &FILES[65..70],
        "Roboto Mono" => &FILES[70..75],
        "Spectral" => &FILES[75..80],
        "Work Sans" => &FILES[80..85],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every family the settings offer is in a bundled file, with the
    /// regular and bold faces body text needs.
    #[test]
    fn every_offered_font_is_bundled() {
        let mut faces: Vec<(String, u16)> = Vec::new();
        for data in crate::theme::bundled_fonts() {
            let face = ttf_parser::Face::parse(data, 0).expect("a bundled font parses");
            let family = face
                .names()
                .into_iter()
                .filter(|name| name.name_id == 16 || name.name_id == 1)
                .find_map(|name| name.to_string())
                .expect("a family name");
            faces.push((family, face.weight().to_number()));
        }
        for (name, _) in HEADING_FONTS.iter().chain(&BODY_FONTS).chain(&CODE_FONTS) {
            for weight in [400, 700] {
                assert!(
                    faces.iter().any(|(family, w)| family == name && *w == weight),
                    "{name} at {weight} is not bundled"
                );
            }
        }
    }

    /// Emoji come from the bundled color face, a bitmap build GPUI can
    /// draw, under a family name no device font shares; its PostScript name
    /// is the one GPUI draws in color.
    #[test]
    fn the_emoji_face_is_bundled_and_drawable() {
        let emoji = crate::theme::bundled_fonts()
            .filter_map(|data| ttf_parser::Face::parse(data, 0).ok())
            .find(|face| {
                face.names().into_iter().any(|name| name.name_id == 1 && name.to_string().as_deref() == Some(crate::theme::FONT_EMOJI))
            })
            .expect("the emoji face");
        assert!(emoji.tables().cbdt.is_some(), "bitmap glyphs");
        let postscript = emoji.names().into_iter().find(|name| name.name_id == 6).and_then(|name| name.to_string());
        assert_eq!(postscript.as_deref(), Some("NotoColorEmoji"));
        for emoji_char in ['✨', '📸', '🎨', '🔑', '✅'] {
            assert!(emoji.glyph_index(emoji_char).is_some(), "{emoji_char} is covered");
        }
        // GPUI leaves a face without an 'm' out of a fallback list, and the
        // device's emoji font (Fedora's draws blank) takes over: the face
        // maps 'm' to its blank space so it is kept.
        assert!(emoji.glyph_index('m').is_some(), "kept as a fallback");
    }
}
