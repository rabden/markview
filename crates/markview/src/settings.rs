//! What markview remembers between runs: the appearance and the library.
//!
//! The settings dialog (see [`crate::appearance`]) offers a short list:
//! color scheme, accent, layout, interface size and motion; the document's
//! text size, reading width, fonts, and math rendering. Everything but `dark`
//! and the library was added later, so every field carries a serde default
//! and older `settings.json` files keep loading. Fields that settings no
//! longer offer (`ui_font`, `code_font_size`, `math_scale`) are ignored when
//! read and dropped on the next save.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::theme::AccentPreset;

pub use markview_markdown::theme::{Layout, WindowControlsPosition, WindowControlsStyle};

pub const DEFAULT_UI_FONT_SIZE: f32 = 14.0;
/// gpui-notion's scale: 16px body text and 14px code, in a text column about
/// as wide as theirs (612px inside a 708px page).
pub const DEFAULT_MD_FONT_SIZE: f32 = 16.0;
pub const DEFAULT_CODE_FONT_SIZE: f32 = 14.0;
pub const DEFAULT_CONTENT_WIDTH: f32 = 620.0;
/// Bumped when the default sizes or the offered choices change; older files
/// move to the new ones.
pub const LAYOUT_VERSION: u32 = 2;
/// Formulas are set at the size of the text around them.
pub const DEFAULT_MATH_SCALE: u16 = 100;

/// The interface size choices (chrome, menus, dialogs).
pub const UI_SIZES: [(f32, &str); 3] = [(13.0, "Small"), (14.0, "Default"), (15.0, "Large")];
/// The document text size ladder, shared by Settings and Ctrl+= / Ctrl+-.
pub const MD_FONT_SIZES: [f32; 7] = [12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0];
/// The reading width choices: the text column, in both modes.
pub const CONTENT_WIDTHS: [(f32, &str); 4] =
    [(560.0, "Narrow"), (620.0, "Standard"), (760.0, "Wide"), (920.0, "Extra wide")];

/// Code follows the text size: two pixels smaller, as at the default
/// 16 px text with 14 px code.
pub fn code_size_for(text_size: f32) -> f32 {
    (text_size - 2.0).max(10.0)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    /// Which set of default sizes the stored sizes came from. Files from
    /// before gpui-notion's scale have none and read as 0.
    #[serde(default)]
    pub layout_version: u32,
    /// `None` follows the system appearance.
    #[serde(default)]
    pub dark: Option<bool>,
    #[serde(default)]
    pub accent: AccentPreset,
    /// The document's fonts, from markview's bundled set
    /// (`markview_markdown::fonts`); `None` keeps the default.
    #[serde(default)]
    pub body_font: Option<String>,
    #[serde(default)]
    pub heading_font: Option<String>,
    #[serde(default)]
    pub code_font: Option<String>,
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size: f32,
    #[serde(default = "default_md_font_size")]
    pub md_font_size: f32,
    #[serde(default = "default_content_width")]
    pub content_width: f32,
    #[serde(default = "default_true")]
    pub math_enabled: bool,
    /// Whether pictures a document links to on the web are fetched.
    #[serde(default = "default_true")]
    pub remote_images: bool,
    /// `None` follows the system's reduced-motion preference.
    #[serde(default)]
    pub reduce_motion: Option<bool>,
    #[serde(default)]
    pub layout: Layout,
    /// Linux CSD window controls placement (Left = Mac-like, Right = current).
    #[serde(default)]
    pub window_controls_position: WindowControlsPosition,
    /// Linux CSD window controls visual style (Default or macOS-style TrafficLight).
    #[serde(default)]
    pub window_controls_style: WindowControlsStyle,
    /// Spelling underlines while editing (red), and with `grammar_check`
    /// grammar, punctuation and style too (blue). Off until turned on.
    #[serde(default)]
    pub spellcheck: bool,
    #[serde(default = "default_true")]
    pub grammar_check: bool,
    /// A code from `markview_markdown::spell::languages`; `None` follows the
    /// system's language.
    #[serde(default)]
    pub spell_language: Option<String>,
    /// Whether the sidebar layout's sidebar is shown or folded away.
    #[serde(default = "default_true")]
    pub sidebar_open: bool,
    /// The library: every file markview has opened or saved, in the order
    /// the reader keeps it. Opening a file never moves it; only Move up,
    /// Move down and dragging do. Stored as `recent` before it became a
    /// library, so older files load with their list intact.
    #[serde(default, alias = "recent")]
    pub library: Vec<PathBuf>,
    /// Files pinned to the top of the sidebar and welcome screen library.
    #[serde(default)]
    pub pinned: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        let mut settings: Self = serde_json::from_str("{}").expect("every field has a default");
        settings.layout_version = LAYOUT_VERSION;
        settings
    }
}

fn default_ui_font_size() -> f32 {
    DEFAULT_UI_FONT_SIZE
}
fn default_md_font_size() -> f32 {
    DEFAULT_MD_FONT_SIZE
}
fn default_content_width() -> f32 {
    DEFAULT_CONTENT_WIDTH
}
fn default_true() -> bool {
    true
}

/// Ladder position of a stored size; a hand-edited value in range but off the
/// ladder snaps to the nearest rung (zeron's approach).
pub fn nearest_size_ix(sizes: &[f32], size: f32) -> usize {
    sizes
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (**a - size).abs().total_cmp(&(**b - size).abs()))
        .map(|(ix, _)| ix)
        .unwrap_or_default()
}

/// The choice nearest a stored value.
pub fn nearest_choice(choices: &[(f32, &str)], value: f32) -> usize {
    let values: Vec<f32> = choices.iter().map(|(v, _)| *v).collect();
    nearest_size_ix(&values, value)
}

fn file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("markview").join("settings.json"))
}

/// Where a settings file that could not be read was moved, to tell the
/// reader once (see [`take_recovered`]).
static RECOVERED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The backup of a damaged settings file made since the last call, if any.
pub fn take_recovered() -> Option<PathBuf> {
    RECOVERED.lock().ok()?.take()
}

impl Settings {
    pub fn load() -> Self {
        let Some(path) = file() else { return Self::default() };
        load_from(&path)
    }

    /// Move sizes still at the old defaults (14px text, 900px width) to
    /// gpui-notion's scale, then settle free-form sizes from the old slider
    /// and ladders on the nearest choice settings offers now. Sizes someone
    /// picked otherwise stay as they are.
    fn migrated(mut self) -> Self {
        if self.layout_version < 1 {
            if self.md_font_size == 14.0 {
                self.md_font_size = DEFAULT_MD_FONT_SIZE;
            }
            if self.content_width == 900.0 {
                self.content_width = DEFAULT_CONTENT_WIDTH;
            }
        }
        if self.layout_version < 2 {
            self.ui_font_size = UI_SIZES[nearest_choice(&UI_SIZES, self.ui_font_size)].0;
            self.content_width =
                CONTENT_WIDTHS[nearest_choice(&CONTENT_WIDTHS, self.content_width)].0;
        }
        self.md_font_size = MD_FONT_SIZES[nearest_size_ix(&MD_FONT_SIZES, self.md_font_size)];
        self.layout_version = LAYOUT_VERSION;
        self
    }

    /// Write the settings. Atomic, so a crash or a second markview writing
    /// at the same moment never leaves a half file that would read as
    /// "no settings" and lose the library.
    pub fn save(&self) {
        let Some(path) = file() else { return };
        if let Err(err) = save_to(self, &path) {
            eprintln!("markview: could not save the settings: {err}");
        }
    }

    /// Restore the Appearance section: color scheme, accent, layout,
    /// interface size and motion.
    pub fn reset_appearance(&mut self) {
        self.dark = None;
        self.accent = AccentPreset::default();
        self.layout = Layout::default();
        self.window_controls_position = WindowControlsPosition::default();
        self.window_controls_style = WindowControlsStyle::default();
        self.ui_font_size = DEFAULT_UI_FONT_SIZE;
        self.reduce_motion = None;
    }

    pub fn appearance_is_default(&self) -> bool {
        self.dark.is_none()
            && self.accent == AccentPreset::default()
            && self.layout == Layout::default()
            && self.window_controls_position == WindowControlsPosition::default()
            && self.window_controls_style == WindowControlsStyle::default()
            && self.ui_font_size == DEFAULT_UI_FONT_SIZE
            && self.reduce_motion.is_none()
    }

    /// Restore the Reading section: text size, reading width, fonts and math.
    pub fn reset_reading(&mut self) {
        self.md_font_size = DEFAULT_MD_FONT_SIZE;
        self.content_width = DEFAULT_CONTENT_WIDTH;
        self.body_font = None;
        self.heading_font = None;
        self.code_font = None;
        self.math_enabled = true;
        self.remote_images = true;
    }

    pub fn reading_is_default(&self) -> bool {
        self.md_font_size == DEFAULT_MD_FONT_SIZE
            && self.content_width == DEFAULT_CONTENT_WIDTH
            && self.body_font.is_none()
            && self.heading_font.is_none()
            && self.code_font.is_none()
            && self.math_enabled
            && self.remote_images
    }

    pub fn reset_writing(&mut self) {
        self.spellcheck = false;
        self.grammar_check = true;
        self.spell_language = None;
    }

    pub fn writing_is_default(&self) -> bool {
        !self.spellcheck && self.grammar_check && self.spell_language.is_none()
    }

    /// The language spelling is checked in.
    pub fn spell_language(&self) -> String {
        match &self.spell_language {
            Some(code) => code.clone(),
            None => markview_markdown::spell::system_language(),
        }
    }

    /// Library files that still exist, in the reader's order. Missing ones
    /// stay stored (an unplugged drive comes back) but are not shown.
    pub fn library_files(&self) -> Vec<PathBuf> {
        self.library.iter().filter(|p| p.exists()).cloned().collect()
    }

    /// Put a file in the library, at the top. A file already there keeps its
    /// place.
    pub fn add_to_library(&mut self, path: &Path) {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if !self.library.contains(&path) {
            self.library.insert(0, path);
        }
    }

    /// Drop a file from the library (and unpin it). The file itself is left alone.
    pub fn remove_from_library(&mut self, path: &Path) {
        self.library.retain(|p| p != path);
        self.pinned.retain(|p| p != path);
    }

    /// Follow a renamed file in the library and pinned list, keeping its place.
    pub fn rename_in_library(&mut self, from: &Path, to: &Path) {
        for entry in &mut self.library {
            if entry == from {
                *entry = to.to_path_buf();
            }
        }
        for entry in &mut self.pinned {
            if entry == from {
                *entry = to.to_path_buf();
            }
        }
    }

    /// Pinned files that still exist and remain in the library, in pinned order.
    pub fn pinned_files(&self) -> Vec<PathBuf> {
        self.pinned
            .iter()
            .filter(|p| p.exists() && self.library.contains(p))
            .cloned()
            .collect()
    }

    /// Whether `path` is pinned.
    pub fn is_pinned(&self, path: &Path) -> bool {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.pinned.contains(&path)
    }

    /// Toggle whether `path` is pinned. Returns the new pinned state.
    pub fn toggle_pin(&mut self, path: &Path) -> bool {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if let Some(pos) = self.pinned.iter().position(|p| p == &path) {
            self.pinned.remove(pos);
            false
        } else {
            self.pinned.insert(0, path);
            true
        }
    }

    /// Drop pinned entries that no longer exist or are no longer in the library.
    #[allow(dead_code)]
    pub fn prune_pinned(&mut self) {
        self.pinned.retain(|p| p.exists() && self.library.contains(p));
    }

    /// Move `path` to just before (or after) `target`. Both are library
    /// entries; anything else leaves the order as it is.
    pub fn move_in_library(&mut self, path: &Path, target: &Path, after: bool) {
        if path == target || !self.library.iter().any(|p| p == target) {
            return;
        }
        let Some(from) = self.library.iter().position(|p| p == path) else { return };
        let entry = self.library.remove(from);
        let at = self.library.iter().position(|p| p == target).expect("target is still listed");
        self.library.insert(if after { at + 1 } else { at }, entry);
    }

    /// Swap a file with the shown neighbour above (`up`) or below it.
    /// Returns whether it moved.
    pub fn step_in_library(&mut self, path: &Path, up: bool) -> bool {
        let shown = self.library_files();
        let Some(ix) = shown.iter().position(|p| p == path) else { return false };
        let neighbour = if up { ix.checked_sub(1) } else { Some(ix + 1) };
        let Some(target) = neighbour.and_then(|n| shown.get(n)) else { return false };
        self.move_in_library(path, target, !up);
        true
    }
}

fn load_from(path: &Path) -> Settings {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(_) => return Settings::default(),
    };
    match serde_json::from_slice::<Settings>(&bytes) {
        Ok(settings) => settings.migrated(),
        Err(err) => {
            // Never let the defaults overwrite a file that only failed to
            // read: move it aside first, so the library in it survives.
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let backup = path.with_file_name(format!("settings.json.bad-{secs}"));
            eprintln!("markview: could not read {}: {err}", path.display());
            if std::fs::rename(path, &backup).is_ok()
                && let Ok(mut recovered) = RECOVERED.lock()
            {
                *recovered = Some(backup);
            }
            Settings::default()
        }
    }
}

fn save_to(settings: &Settings, path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    crate::fsio::write_atomic(path, &json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_kept_aside_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("markview-settings-bad-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"library": ["/tmp/a.md"], "dark": tru"#).unwrap();
        let settings = load_from(&path);
        assert!(settings.library.is_empty());
        let backup = take_recovered().expect("a backup was made");
        assert!(std::fs::read_to_string(&backup).unwrap().contains("/tmp/a.md"));
        save_to(&settings, &path).unwrap();
        assert!(backup.exists());
        assert!(load_from(&path).library.is_empty());
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn older_settings_files_still_load() {
        let json = r#"{"dark": true, "recent": ["/tmp/a.md"]}"#;
        let settings: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.dark, Some(true));
        assert_eq!(settings.accent, AccentPreset::Zeron);
        assert_eq!(settings.ui_font_size, DEFAULT_UI_FONT_SIZE);
        assert_eq!(settings.md_font_size, DEFAULT_MD_FONT_SIZE);
        assert_eq!(settings.content_width, DEFAULT_CONTENT_WIDTH);
        assert!(settings.math_enabled);
        assert_eq!(settings.reduce_motion, None);
        assert_eq!(settings.library, vec![PathBuf::from("/tmp/a.md")]);
    }

    #[test]
    fn the_library_saves_under_its_own_name() {
        let mut settings = Settings::default();
        settings.library = vec![PathBuf::from("/tmp/a.md")];
        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains("\"library\""));
        assert!(!json.contains("\"recent\""));
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|n| PathBuf::from(format!("/nowhere/{n}"))).collect()
    }

    #[test]
    fn adding_a_listed_file_keeps_the_order() {
        let mut settings = Settings::default();
        settings.library = paths(&["a", "b", "c"]);
        settings.add_to_library(Path::new("/nowhere/c"));
        settings.add_to_library(Path::new("/nowhere/b"));
        assert_eq!(settings.library, paths(&["a", "b", "c"]));
        settings.add_to_library(Path::new("/nowhere/d"));
        assert_eq!(settings.library, paths(&["d", "a", "b", "c"]));
    }

    #[test]
    fn library_entries_move_before_or_after_a_target() {
        let mut settings = Settings::default();
        settings.library = paths(&["a", "b", "c", "d"]);
        settings.move_in_library(Path::new("/nowhere/a"), Path::new("/nowhere/c"), true);
        assert_eq!(settings.library, paths(&["b", "c", "a", "d"]));
        settings.move_in_library(Path::new("/nowhere/d"), Path::new("/nowhere/b"), false);
        assert_eq!(settings.library, paths(&["d", "b", "c", "a"]));
        settings.move_in_library(Path::new("/nowhere/d"), Path::new("/nowhere/x"), false);
        assert_eq!(settings.library, paths(&["d", "b", "c", "a"]));
    }

    #[test]
    fn stepping_skips_files_that_are_gone() {
        let dir = std::env::temp_dir().join(format!("markview-library-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |n: &str| {
            let path = dir.join(n);
            std::fs::write(&path, "").unwrap();
            path
        };
        let (a, c) = (file("a.md"), file("c.md"));
        let gone = dir.join("gone.md");
        let mut settings = Settings::default();
        settings.library = vec![a.clone(), gone.clone(), c.clone()];
        assert!(settings.step_in_library(&c, true));
        assert_eq!(settings.library_files(), vec![c.clone(), a.clone()]);
        assert!(!settings.step_in_library(&c, true));
        assert!(settings.step_in_library(&c, false));
        assert_eq!(settings.library_files(), vec![a.clone(), c.clone()]);
        assert!(settings.library.contains(&gone));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_file_gets_the_default_sizes() {
        let settings = Settings::default();
        assert_eq!(settings.md_font_size, DEFAULT_MD_FONT_SIZE);
        assert_eq!(settings.content_width, DEFAULT_CONTENT_WIDTH);
        assert_eq!(settings.layout_version, LAYOUT_VERSION);
    }

    #[test]
    fn old_default_sizes_move_to_the_new_scale() {
        let json = r#"{"md_font_size": 14.0, "code_font_size": 12.5, "content_width": 900.0}"#;
        let settings = serde_json::from_str::<Settings>(json).unwrap().migrated();
        assert_eq!(settings.md_font_size, 16.0);
        assert_eq!(settings.content_width, 620.0);

        let json = r#"{"layout_version": 1, "md_font_size": 17.0, "content_width": 1000.0}"#;
        let settings = serde_json::from_str::<Settings>(json).unwrap().migrated();
        assert_eq!(settings.md_font_size, 17.0);
        assert_eq!(settings.content_width, 920.0);
    }

    #[test]
    fn free_form_sizes_settle_on_the_offered_choices() {
        let json = r#"{"layout_version": 1, "ui_font_size": 12.5, "content_width": 700.0}"#;
        let settings = serde_json::from_str::<Settings>(json).unwrap().migrated();
        assert_eq!(settings.ui_font_size, 13.0);
        assert_eq!(settings.content_width, 760.0);
        assert_eq!(settings.layout_version, LAYOUT_VERSION);
    }

    #[test]
    fn settings_no_longer_offered_are_dropped_on_save() {
        let json = r#"{"ui_font": "Ubuntu", "code_font_size": 20.0, "math_scale": 150}"#;
        let settings = serde_json::from_str::<Settings>(json).unwrap().migrated();
        let saved = serde_json::to_string(&settings).unwrap();
        assert!(!saved.contains("ui_font\""));
        assert!(!saved.contains("code_font_size"));
        assert!(!saved.contains("math_scale"));
    }

    #[test]
    fn code_follows_the_text_size() {
        assert_eq!(code_size_for(DEFAULT_MD_FONT_SIZE), DEFAULT_CODE_FONT_SIZE);
        assert_eq!(code_size_for(12.0), 10.0);
        assert_eq!(code_size_for(18.0), 16.0);
    }

    #[test]
    fn each_section_resets_only_itself() {
        let mut settings = Settings::default();
        settings.dark = Some(true);
        settings.layout = Layout::Sidebar;
        settings.md_font_size = 18.0;
        settings.body_font = Some("Literata".into());
        assert!(!settings.appearance_is_default());
        assert!(!settings.reading_is_default());
        settings.reset_appearance();
        assert!(settings.appearance_is_default());
        assert_eq!(settings.md_font_size, 18.0);
        settings.reset_reading();
        assert!(settings.reading_is_default());
    }

    #[test]
    fn ladder_positions_snap_to_nearest_rung() {
        assert_eq!(nearest_size_ix(&MD_FONT_SIZES, 14.0), 2);
        assert_eq!(nearest_size_ix(&MD_FONT_SIZES, 14.6), 3);
        assert_eq!(nearest_choice(&CONTENT_WIDTHS, 600.0), 1);
        assert_eq!(nearest_choice(&UI_SIZES, 16.0), 2);
    }
}
