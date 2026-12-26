//! One window: a welcome screen, or one Markdown file in preview or edit mode.

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};


use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::{ManagedTooltipExt as _, Tooltip};
use gpui_kit::component::{ActiveTheme as _, Icon, Placement, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::appearance::SettingsDialog;
use crate::assets::Icons;
use crate::{drafts, edits, fsio};
use crate::edit::{MarkdownEditor, MarkdownEditorEvent};
use crate::motion::{self, Animator, MotionTarget};
use gpui_ce_motion::Motion;
use crate::scrollbar::{self, ScrollbarState};
use crate::settings::{Layout, Settings};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};

#[path = "sidebar.rs"]
mod sidebar;
#[path = "outline.rs"]
mod outline;
#[path = "drafts_menu.rs"]
mod drafts_menu;
use crate::theme::{Palette, RADIUS_CONTROL, RADIUS_DIALOG, RADIUS_PILL, RADIUS_SEGMENT_INNER, RADIUS_SHEET};

/// zeron's title bar height, raised for concentric clearance inside RADIUS_SHEET.
const HEADER_HEIGHT: f32 = 44.;
/// The recents card's geometry, from zeron's session card: its width, inset
/// from the right edge, and the least gap the reading column keeps from it.
const RECENTS_CARD_WIDTH: f32 = 272.0;
const RECENTS_CARD_INSET: f32 = 12.0;
const RECENTS_CARD_GAP: f32 = 24.0;
/// The card's inset below the header.
const RECENTS_TOP_OFFSET: f32 = HEADER_HEIGHT + 8.0;
/// The preview's own side gutters (48 px each side, gpui-notion's page padding).
const PREVIEW_GUTTER: f32 = 96.0;

actions!(
    markview,
    [Open, NewFile, Save, SaveAs, ToggleMode, ShowPreview, ShowEditor, ToggleTheme, OpenSettings, CloseWindow, Quit, ZoomIn, ZoomOut, ZoomReset, ToggleSidebar, TogglePalette, PaletteUp, PaletteDown, PaletteConfirm, PaletteCancel]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-o", Open, None),
        KeyBinding::new("ctrl-n", NewFile, None),
        KeyBinding::new("ctrl-s", Save, None),
        KeyBinding::new("ctrl-shift-s", SaveAs, None),
        KeyBinding::new("ctrl-e", ToggleMode, None),
        KeyBinding::new("ctrl-shift-l", ToggleTheme, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-w", CloseWindow, None),
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("ctrl-\\", ToggleSidebar, None),
        KeyBinding::new("ctrl-k", TogglePalette, None),
        KeyBinding::new("ctrl-p", TogglePalette, None),
        KeyBinding::new("cmd-k", TogglePalette, None),
        KeyBinding::new("cmd-p", TogglePalette, None),
        KeyBinding::new("up", PaletteUp, Some("CommandPalette")),
        KeyBinding::new("down", PaletteDown, Some("CommandPalette")),
        KeyBinding::new("enter", PaletteConfirm, Some("CommandPalette")),
        KeyBinding::new("escape", PaletteCancel, Some("CommandPalette")),
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-0", ZoomReset, None),
    ]);
    cx.on_action(|_: &Quit, cx| quit(cx));
    cx.on_action(|_: &ZoomIn, cx| zoom(Some(1), cx));
    cx.on_action(|_: &ZoomOut, cx| zoom(Some(-1), cx));
    cx.on_action(|_: &ZoomReset, cx| zoom(None, cx));
}

/// gpui-notion's zoom keys, over markview's document text size: a step
/// along the size ladder (or back to the default), in both modes, saved.
fn zoom(step: Option<isize>, cx: &mut App) {
    use crate::settings::{DEFAULT_MD_FONT_SIZE, MD_FONT_SIZES, nearest_size_ix};
    let mut settings = Settings::load();
    settings.md_font_size = match step {
        Some(step) => {
            let at = nearest_size_ix(&MD_FONT_SIZES, settings.md_font_size) as isize;
            MD_FONT_SIZES[(at + step).clamp(0, MD_FONT_SIZES.len() as isize - 1) as usize]
        }
        None => DEFAULT_MD_FONT_SIZE,
    };
    settings.save();
    let system_dark = if settings.dark.is_some() { false } else { crate::theme::detect_system_dark(cx) };
    crate::theme::apply_settings(&settings, system_dark, cx.reduce_motion(), cx);
    cx.refresh_windows();
}

/// The editor binds some of markview's keys to formatting (Ctrl+E is inline
/// code, Ctrl+Shift+S strikethrough), and inside it those would win. Call
/// after the editor's own bindings: markview keeps its keys, and code and
/// strikethrough move to Ctrl+` and Ctrl+Shift+X.
pub fn bind_editor_keys(cx: &mut App) {
    use markview_markdown::editor::actions::{CONTEXT, ToggleCode, ToggleStrike};
    cx.bind_keys([
        KeyBinding::new("ctrl-e", ToggleMode, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-s", SaveAs, Some(CONTEXT)),
        KeyBinding::new("ctrl-k", TogglePalette, Some(CONTEXT)),
        KeyBinding::new("ctrl-p", TogglePalette, Some(CONTEXT)),
        KeyBinding::new("cmd-k", TogglePalette, Some(CONTEXT)),
        KeyBinding::new("cmd-p", TogglePalette, Some(CONTEXT)),
        KeyBinding::new("ctrl-`", ToggleCode, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-x", ToggleStrike, Some(CONTEXT)),
    ]);
}

/// Every open workspace and its window: to keep unsaved files before
/// quitting, to focus the window a file is already open in, and to tell the
/// other windows when one renames, deletes or discards something.
struct Workspaces(Vec<(WeakEntity<Workspace>, AnyWindowHandle)>);
impl Global for Workspaces {}

/// The workspaces still open, dropping closed ones from the list.
fn live_workspaces(cx: &mut App) -> Vec<(Entity<Workspace>, AnyWindowHandle)> {
    let list = &mut cx.default_global::<Workspaces>().0;
    list.retain(|(workspace, _)| workspace.upgrade().is_some());
    list.iter().filter_map(|(workspace, handle)| Some((workspace.upgrade()?, *handle))).collect()
}

/// The window that shows `path`, other than the workspace `skip` (which may
/// be the one being updated, and can't be read then).
fn window_showing(path: &Path, skip: Option<EntityId>, cx: &mut App) -> Option<AnyWindowHandle> {
    live_workspaces(cx).into_iter().find_map(|(workspace, handle)| {
        if Some(workspace.entity_id()) == skip {
            return None;
        }
        let shows = workspace.read(cx).doc.as_ref().and_then(|d| d.path.as_deref()) == Some(path);
        shows.then_some(handle)
    })
}

fn activate(handle: AnyWindowHandle, cx: &mut App) {
    _ = handle.update(cx, |_, window, _| window.activate_window());
}

/// Files bigger than this are not opened: Markdown this size is a mistake.
const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;

/// A document's background writes (kept edits, a draft), in step with
/// saving. Once closed, by a save or a discard, a write still queued does
/// nothing, so a saved draft never reappears and discarded edits stay gone.
#[derive(Default)]
struct WriteGate(Mutex<bool>);

impl WriteGate {
    fn run(&self, write: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        let closed = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if *closed { Ok(()) } else { write() }
    }

    /// Wait for a write under way, then refuse any later one.
    fn close(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    }
}

/// What a look at the open file on disk found.
enum Disk {
    /// There, unchanged since last seen.
    Same,
    Missing,
    Changed { mtime: Option<SystemTime>, bytes: Vec<u8> },
}

fn probe_disk(path: &Path, known: Option<SystemTime>) -> Disk {
    match std::fs::metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Disk::Missing,
        Err(_) => Disk::Same,
        Ok(meta) => {
            let mtime = meta.modified().ok();
            if mtime == known {
                return Disk::Same;
            }
            match std::fs::read(path) {
                Ok(bytes) => Disk::Changed { mtime, bytes },
                Err(_) => Disk::Same,
            }
        }
    }
}

/// Read a file to open: refuses folders and files too big to be Markdown.
fn read_document(path: &Path) -> io::Result<Vec<u8>> {
    let meta = std::fs::metadata(path)?;
    if meta.is_dir() {
        return Err(io::Error::other("it is a folder"));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(io::Error::other(format!(
            "it is {} MB, more than markview opens",
            meta.len() / (1024 * 1024)
        )));
    }
    std::fs::read(path)
}

/// Text from a file's bytes, and whether they were not valid UTF-8 (then
/// the text is only an approximation, and must never be written back).
fn decode(bytes: Vec<u8>) -> (String, bool) {
    match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(err) => (String::from_utf8_lossy(err.as_bytes()).into_owned(), true),
    }
}

/// Send a file to the desktop's Trash, where it can be restored.
fn move_to_trash(path: &Path) -> io::Result<()> {
    let status = std::process::Command::new("gio").arg("trash").arg("--").arg(path).status()?;
    if status.success() { Ok(()) } else { Err(io::Error::other(format!("gio trash failed ({status})"))) }
}

const MARKDOWN_EXTENSIONS: [&str; 4] = ["md", "markdown", "mdown", "mkd"];

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| MARKDOWN_EXTENSIONS.iter().any(|m| e.eq_ignore_ascii_case(m)))
}

/// What the right-click menu on a library file does.
#[derive(Clone, Copy)]
enum RecentAction {
    Open,
    TogglePin,
    Rename,
    ShowInFolder,
    CopyPath,
    MoveUp,
    MoveDown,
    RemoveFromList,
    DiscardChanges,
    Delete,
}

/// A library row being dragged to a new place.
#[derive(Clone)]
struct LibraryDrag {
    path: PathBuf,
    name: SharedString,
}

/// What follows the pointer while a library row is dragged.
struct LibraryDragPreview {
    name: SharedString,
}

impl Render for LibraryDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        h_flex()
            .h(px(34.))
            .px(px(12.))
            .gap(px(8.))
            .rounded(px(RADIUS_PILL))
            .border_1()
            .border_color(p.accent.opacity(0.45))
            .bg(p.surface_overlay)
            .shadow(p.elevation_popover())
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text)
            .child(Icon::new(Icons::FileText).size(px(14.)).text_color(p.text_muted))
            .child(self.name.clone())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Preview,
    Edit,
}

struct Doc {
    /// `None` until a new file is first saved.
    path: Option<PathBuf>,
    /// A new file's draft, which markview keeps until it is saved to disk.
    draft: Option<String>,
    /// The file's content the edits here were made on: as last read or
    /// written, or the base of edits kept from an earlier session.
    saved: String,
    /// The current content.
    text: String,
    mtime: Option<SystemTime>,
    /// The file is not UTF-8. It is shown, but never edited or saved, so
    /// its bytes stay exactly as they are.
    read_only: bool,
    /// The file on disk no longer matches `saved`: another program changed
    /// it while there are edits here. Saving asks before replacing it.
    conflict: bool,
    /// The file was deleted or moved away while open.
    missing: bool,
    gate: Arc<WriteGate>,
}

impl Doc {
    fn new(path: Option<PathBuf>, draft: Option<String>, saved: String, text: String) -> Self {
        let mtime = path.as_deref().and_then(mtime);
        Self {
            path,
            draft,
            saved,
            text,
            mtime,
            read_only: false,
            conflict: false,
            missing: false,
            gate: Arc::new(WriteGate::default()),
        }
    }

    fn is_dirty(&self) -> bool {
        self.text != self.saved || (self.path.is_none() && !self.text.trim().is_empty())
    }

    fn name(&self) -> String {
        match &self.path {
            Some(path) => path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "Untitled.md".into()),
            None => drafts::file_name(&self.text),
        }
    }

    /// Write a new file's draft, or a file's unsaved edits, now. Nothing
    /// is ever lost by leaving a document, so nothing asks to save, unless
    /// this fails.
    fn keep_draft(&self) -> io::Result<()> {
        match (&self.path, &self.draft) {
            _ if self.read_only => Ok(()),
            (None, Some(id)) => self.gate.run(|| drafts::save(id, &self.text)),
            (Some(path), _) => self.gate.run(|| edits::keep(path, &self.saved, &self.text)),
            _ => Ok(()),
        }
    }
}

/// What the window shows next, once the current document is dealt with.
enum Next {
    File(PathBuf),
    New,
    Draft(String),
}

/// A file's name as the library lists it: without a Markdown extension.
fn library_name(path: &Path) -> String {
    let markdown = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["md", "markdown", "mdown", "mkd"].iter().any(|m| e.eq_ignore_ascii_case(m)));
    let name = if markdown { path.file_stem() } else { path.file_name() };
    name.map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Split a filename into `(stem, Some(".md"))` for Markdown files so headers
/// can render the extension subtly muted alongside the bold stem.
pub(super) fn split_md_extension(name: &str) -> (&str, Option<&str>) {
    if let Some((stem, ext)) = name.rsplit_once('.') {
        if !stem.is_empty()
            && MARKDOWN_EXTENSIONS
                .iter()
                .any(|m| ext.eq_ignore_ascii_case(m))
        {
            return (stem, Some(&name[stem.len()..]));
        }
    }
    (name, None)
}

/// Render a document filename with any Markdown extension subtly muted.
pub(super) fn render_doc_filename(name: &str, p: &Palette) -> AnyElement {
    let (stem, ext) = split_md_extension(name);
    h_flex()
        .min_w_0()
        .items_center()
        .text_size(p.ui_px(13.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(p.text)
                .child(stem.to_string()),
        )
        .when_some(ext, |el, ext| {
            el.child(
                div()
                    .flex_none()
                    .text_color(p.text_faint)
                    .child(ext.to_string()),
            )
        })
        .into_any_element()
}

/// A library row's box, the same for drafts and files: a fixed height that
/// a long list never squeezes, and the accent wash on the open one. Carries
/// an immediate M3 hover wash for non-active rows.
pub(crate) fn library_row_shell(id: ElementId, current: bool, p: &Palette) -> Stateful<Div> {
    let hover = p.element_hover;
    h_flex()
        .id(id)
        .relative()
        .flex_none()
        .h(p.ui_px(34.0))
        .px(px(12.0))
        .gap(px(9.0))
        .rounded(px(RADIUS_PILL))
        .cursor_pointer()
        .when(!current, |this| this.hover(move |style| style.bg(hover)))
        .active(|style| style.opacity(0.84))
        .when(current, |this| this.bg(p.secondary_container))
}

/// A small heading inside the library: "Pinned", "Drafts", "Files".
fn library_section(label: &'static str, p: &Palette) -> Div {
    h_flex()
        .flex_none()
        .px(px(12.0))
        .pt(px(14.0))
        .pb(px(5.0))
        .items_center()
        .child(
            div()
                .text_size(p.ui_px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_muted)
                .child(label),
        )
}

/// A compact monospace keycap chip for shortcut hints.
fn kbd_chip(label: impl Into<SharedString>, p: &Palette) -> Div {
    div()
        .flex_none()
        .h(p.ui_px(20.0))
        .px(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .bg(p.ink(0.06))
        .font_family(p.font_mono.clone())
        .text_size(p.ui_px(10.5))
        .text_color(p.text_muted)
        .child(label.into())
}

/// A name to save as gets `.md` unless it already ends in a Markdown or
/// text extension (`notes.v2` becomes `notes.v2.md`).
fn with_md_extension(path: PathBuf) -> PathBuf {
    let keeps = is_markdown(&path) || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"));
    if keeps {
        return path;
    }
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".md");
    path.with_file_name(name)
}

fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ if path == "~" => dirs::home_dir().unwrap_or_default(),
        _ => PathBuf::from(path),
    }
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Compact relative timestamp (`just now`, `12m`, `3h`, `2d`) for cards and drafts.
pub(super) fn relative_time(time: SystemTime) -> String {
    let secs = SystemTime::now()
        .duration_since(time)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if secs < 60 {
        "just now".to_string()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

/// Word count and estimated reading time in minutes (at ~220 wpm).
fn reading_stats(text: &str) -> (usize, usize) {
    let words = text.split_whitespace().count();
    let mins = if words == 0 { 0 } else { (words + 219) / 220 };
    (words, mins)
}

pub struct Workspace {
    doc: Option<Doc>,
    mode: Mode,
    /// The open file's one view, in Preview and in Edit alike: switching
    /// modes only turns its editing on or off.
    editor: Option<Entity<MarkdownEditor>>,
    _editor_subscription: Option<Subscription>,
    focus_handle: FocusHandle,
    /// The library, in the reader's order (see `Settings::library`).
    library: Vec<PathBuf>,
    /// Where a library row being dragged would land: the row under the
    /// pointer, and whether it drops below that row.
    library_drop: Option<(usize, bool)>,
    /// The recents card, zeron's session card adapted: on a wide window it
    /// docks at the right edge and stays until toggled; on a narrow one it
    /// floats over the document as a popup that a press elsewhere dismisses.
    recents_open: bool,
    recents_overlay: bool,
    /// Whether the card showed at the toggle's last press, so the click that
    /// follows a dismissing press closes rather than reopens.
    recents_pressed_open: Option<bool>,
    /// The last painted shown state and fit — what the toggle reads.
    recents_shown: bool,
    recents_fits: bool,
    /// The card's gpui-motion history: reveal opacity plus the entry offset
    /// (slides from the right when docked, drops from above when floating).
    recents_motion: Animator,
    recents_effects: Animator,
    /// The body's entrance, replayed when another document opens: the new
    /// content fades in and settles, as zeron's panes do. Switching modes
    /// does not replay it; the document stays as it is.
    body_motion: Animator,
    /// The dialog scrim's fade, in step with gpui-kit's dialog entrance.
    scrim_motion: Animator,
    /// The right-click menu on a recent file: the file, the menu, and the
    /// subscription that clears it on dismiss; and where it opened.
    recent_menu: Option<(PathBuf, Entity<PopupMenu>, Subscription)>,
    recent_menu_at: Point<Pixels>,
    /// The recents list's scroller and its floating scrollbar.
    recents_scroll: ScrollHandle,
    recents_rail: ScrollbarState,
    _watcher: Task<()>,
    /// Why the unsaved changes could not be kept, shown until a write works.
    keep_error: Option<String>,
    /// Set once the user agreed to close although the changes couldn't be
    /// kept.
    closing_anyway: bool,
    /// The sidebar layout's sidebar: shown or folded, its spring, and the
    /// outline it lists with the text it was taken from.
    sidebar_open: bool,
    /// A press in the sidebar's empty top row, waiting to become a drag.
    sidebar_drag: bool,
    sidebar_motion: Animator,
    /// markview: the sidebar is opening or folding this frame. The document
    /// is then held at the width it will end at, so its text wraps once
    /// rather than on every frame of the spring (see `render`).
    sidebar_animating: bool,
    outline: Vec<outline::OutlineEntry>,
    /// The text the outline was taken from.
    outline_source: String,
    /// Cached `(byte_len, hash)` of `outline_source` for fast-path skip in `refresh_outline`.
    outline_source_meta: Option<(usize, u64)>,
    /// Last active outline heading index observed from the editor.
    last_outline_active: Option<usize>,
    /// Last dirty state observed from the editor/document.
    last_editor_dirty: bool,
    /// Typing holds the outline back until it pauses; reading the whole
    /// file again on every key was most of a keystroke's work.
    outline_held: bool,
    outline_hold: Task<()>,
    /// Bumped whenever `outline` changes so `outline_rail` only clones on edits.
    outline_rev: u64,
    last_synced_outline_rev: u64,
    /// Standalone GPUI view for the outline rail and hover popover.
    outline_rail: Entity<outline::OutlineRail>,
    /// The Preview / Edit thumb's position, 0 (Preview) to 1 (Edit), split into
    /// spatial geometry (bouncy corner morph) and effects (color mix, zero bounce).
    mode_seg_state: std::rc::Rc<std::cell::RefCell<crate::liquid_glass::LiquidGlassSegmentedState>>,
    /// When the welcome screen came up, for its staggered entrance.
    welcome_since: Option<std::time::Instant>,
    /// The library's and the outline's rows, kept drawn so that a hover
    /// redraws one wash rather than the window (see `crate::hover`).
    library_list: crate::hover::HoverList,
    /// Redraws on the views' scrolling, so the outline rail follows.
    _scroll_observers: Vec<Subscription>,
    /// The pending write of a new file's draft, a moment after typing stops.
    draft_write: Task<()>,
    /// New files markview keeps, newest first: id, title and when changed.
    drafts: Vec<drafts_menu::DraftEntry>,
    /// The drafts menu: the menu, its dismiss subscription, and where.
    drafts_menu: Option<(Entity<PopupMenu>, Subscription)>,
    drafts_menu_at: Point<Pixels>,
    /// Files pinned to the top of the library (mirrors `Settings::pinned`).
    pinned: Vec<PathBuf>,
    /// Instant Library Search & Quick Switcher (Command Palette).
    palette_open: bool,
    palette_input: Option<Entity<InputState>>,
    palette_input_sub: Option<Subscription>,
    palette_selected: usize,
    palette_query: String,
    palette_focus: FocusHandle,
    palette_scroll: ScrollHandle,
    palette_rail: ScrollbarState,
    /// Quantized top/bottom edge-fade bucket for the command palette scroll area.
    palette_fade_bucket: (u8, u8),
    /// Cached reading metadata for the open document.
    word_count: usize,
    reading_mins: usize,
    /// External file drag-drop overlay state.
    external_drag_over: bool,
    external_drag_clear: Task<()>,
    /// Scroll handle for the sidebar library list (drives scroll-aware edge fades).
    sidebar_scroll: ScrollHandle,
    /// Quantized top/bottom edge-fade bucket for the sidebar scroll area.
    sidebar_fade_bucket: (u8, u8),
    /// In-place copy confirmation state for the top-bar filename pill.
    path_copied: bool,
    path_copied_task: Task<()>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

pub enum Opening {
    Welcome,
    File(PathBuf),
    New,
    /// The welcome screen with the Appearance dialog already open.
    Settings,
}

/// Open a window with a workspace in it.
pub fn open_window(opening: Opening, cx: &mut App) {
    // A file already open in a window is shown there, never twice.
    if let Opening::File(path) = &opening {
        let path = path.canonicalize().unwrap_or_else(|_| path.clone());
        if let Some(handle) = window_showing(&path, None, cx) {
            activate(handle, cx);
            return;
        }
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(size(px(980.), px(760.)), cx)),
        window_min_size: Some(size(px(420.), px(320.))),
        app_id: Some("markview".into()),
        ..TitleBar::window_options()
    };
    let result = gpui_kit::open_window(options, cx, |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(window, cx));
        workspace.update(cx, |this, cx| match opening {
            Opening::Welcome => {}
            Opening::File(path) => this.open_path(path, window, cx),
            Opening::New => this.new_file(window, cx),
            // The dialog opens once the window's root is in place.
            Opening::Settings => {
                let this = cx.entity();
                window.defer(cx, move |window, cx| {
                    _ = this.update(cx, |this, cx| this.open_settings(window, cx));
                });
            }
        });
        workspace
    });
    match result {
        Ok((window, workspace)) => {
            cx.default_global::<Workspaces>().0.push((workspace.downgrade(), window.into()));
            _ = window.update(cx, |_, window, cx| {
                // Every text in the window, dialogs and menus included, takes
                // its emoji from the bundled face.
                if let Some(root) = window.root::<gpui_kit::base::Root>().flatten() {
                    root.update(cx, |root, _| {
                        root.text_style().font_fallbacks = Some(markview_markdown::theme::font_fallbacks());
                    });
                }
                window.activate_window();
                let handle = workspace.read(cx).focus_handle.clone();
                window.focus(&handle, cx);
                let weak = workspace.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    weak.update(cx, |this, cx| this.should_close(window, cx)).unwrap_or(true)
                });
                if let Some(_backup) = crate::settings::take_recovered() {
                    window.push_notification(
                        markview_markdown::toast::warning(
                            "Settings couldn't be read — using defaults (backup saved).",
                        ),
                        cx,
                    );
                }
            });
        }
        Err(err) => eprintln!("markview: could not open a window: {err:#}"),
    }
}

impl Default for Workspaces {
    fn default() -> Self {
        Self(Vec::new())
    }
}

fn quit(cx: &mut App) {
    // New files' drafts and files' unsaved edits are kept; write the latest
    // of each before going. One that can't be kept stops the quit and asks.
    for (workspace, handle) in live_workspaces(cx) {
        let result = workspace.read(cx).doc.as_ref().map_or(Ok(()), Doc::keep_draft);
        if let Err(err) = result {
            _ = handle.update(cx, |_, window, cx| {
                window.activate_window();
                workspace.update(cx, |this, cx| this.ask_quit_anyway(err, window, cx));
            });
            return;
        }
    }
    cx.quit();
}

impl Workspace {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // A look at the open file every 800 ms. The look itself (a stat, and
        // a read when it changed) runs off the UI thread, so a slow or
        // sleeping drive never freezes the window.
        let watcher = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(800)).await;
                let Ok(watched) = this.update(cx, |this, _| this.watched()) else { break };
                let Some((path, known)) = watched else { continue };
                let probe_path = path.clone();
                let disk = cx.background_executor().spawn(async move { probe_disk(&probe_path, known) }).await;
                if this.update_in(cx, |this, window, cx| this.apply_disk(&path, disk, window, cx)).is_err() {
                    break;
                }
            }
        });
        window
            .observe_window_appearance(|window, cx| {
                let settings = Settings::load();
                if settings.dark.is_none() {
                    let system_dark = if settings.dark.is_some() { false } else { crate::theme::detect_system_dark(cx) };
                    crate::theme::apply_settings(&settings, system_dark, cx.reduce_motion(), cx);
                    window.refresh();
                }
            })
            .detach();
        let settings = Settings::load();
        let weak_ws = cx.entity().downgrade();
        Self {
            doc: None,
            mode: Mode::Preview,
            editor: None,
            _editor_subscription: None,
            focus_handle: cx.focus_handle(),
            library: settings.library_files(),
            library_drop: None,
            recents_open: false,
            recents_overlay: false,
            recents_pressed_open: None,
            recents_shown: false,
            recents_fits: false,
            recents_motion: Animator::new(),
            recents_effects: Animator::new(),
            body_motion: Animator::new(),
            scrim_motion: Animator::new(),
            recent_menu: None,
            recent_menu_at: Point::default(),
            recents_scroll: ScrollHandle::new(),
            recents_rail: ScrollbarState::default(),
            _watcher: watcher,
            keep_error: None,
            closing_anyway: false,
            sidebar_open: settings.sidebar_open,
            sidebar_drag: false,
            sidebar_motion: Animator::new(),
            sidebar_animating: false,
            outline: Vec::new(),
            outline_source: String::new(),
            outline_source_meta: None,
            last_outline_active: None,
            last_editor_dirty: false,
            outline_held: false,
            outline_hold: Task::ready(()),
            outline_rev: 0,
            last_synced_outline_rev: 0,
            outline_rail: cx.new(|_| outline::OutlineRail::new(weak_ws)),
            mode_seg_state: std::rc::Rc::new(std::cell::RefCell::new(
                crate::liquid_glass::LiquidGlassSegmentedState::default(),
            )),
            welcome_since: None,
            library_list: crate::hover::HoverList::new(px(RADIUS_PILL)),
            _scroll_observers: Vec::new(),
            draft_write: Task::ready(()),
            drafts: drafts_menu::entries(),
            drafts_menu: None,
            drafts_menu_at: Point::default(),
            pinned: settings.pinned_files(),
            palette_open: false,
            palette_input: None,
            palette_input_sub: None,
            palette_selected: 0,
            palette_query: String::new(),
            palette_focus: cx.focus_handle(),
            palette_scroll: ScrollHandle::new(),
            palette_rail: ScrollbarState::default(),
            palette_fade_bucket: (0, 0),
            word_count: 0,
            reading_mins: 0,
            external_drag_over: false,
            external_drag_clear: Task::ready(()),
            sidebar_scroll: ScrollHandle::new(),
            sidebar_fade_bucket: (0, 0),
            path_copied: false,
            path_copied_task: Task::ready(()),
        }
    }

    fn update_title(&self, window: &mut Window) {
        let title = match &self.doc {
            Some(doc) => format!("{}{} — markview", if doc.is_dirty() { "• " } else { "" }, doc.name()),
            None => "markview".to_string(),
        };
        window.set_window_title(&title);
    }

    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let path = path.canonicalize().unwrap_or(path);
        match read_document(&path) {
            Ok(bytes) => {
                let (disk, read_only) = decode(bytes);
                // Edits left unsaved last time come back, over the file.
                let kept = if read_only { None } else { edits::load(&path) };
                let kept = match kept {
                    // Kept "edits" that match the file are no edits.
                    Some(kept) if kept.text == disk => {
                        edits::forget(&path);
                        None
                    }
                    other => other,
                };
                let mut doc = match &kept {
                    // The edits keep the text they were made on as their
                    // base, so saving still sees that the file changed.
                    Some(kept) => Doc::new(Some(path.clone()), None, kept.base.clone(), kept.text.clone()),
                    None => Doc::new(Some(path.clone()), None, disk.clone(), disk.clone()),
                };
                doc.conflict = kept.as_ref().is_some_and(|kept| kept.base != disk);
                doc.read_only = read_only;
                let note = match (&kept, read_only) {
                    (_, true) => Some(
                        "This file isn't UTF-8 text, so markview shows it read-only and never writes to it.",
                    ),
                    (Some(_), _) if !doc.conflict => {
                        Some("Your unsaved changes are back. Save to write them to the file.")
                    }
                    _ => None,
                };
                if let Some(note) = note {
                    // On the next frame: the window may still be opening.
                    window.on_next_frame(move |window, cx| window.push_notification(markview_markdown::toast::info(note), cx));
                }
                self.doc = Some(doc);
                self.mode = Mode::Preview;
                self.load_view(window, cx);
                self.body_motion = Animator::new();
                let mut settings = Settings::load();
                settings.add_to_library(&path);
                settings.save();
                self.library = settings.library_files();
            }
            Err(err) => {
                window.push_notification(
                    markview_markdown::toast::error(format!("Could not open {}: {err}", path.display())),
                    cx,
                );
            }
        }
        self.update_title(window);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_untitled(drafts::new_id(), String::new(), window, cx);
    }

    /// Open a draft markview kept, in Edit mode where it was left.
    fn open_draft(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match drafts::load(&id) {
            Some(text) => self.open_untitled(id, text, window, cx),
            None => window.push_notification(markview_markdown::toast::info("That draft is no longer there"), cx),
        }
    }

    fn open_untitled(&mut self, id: String, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.doc = Some(Doc::new(None, Some(id), String::new(), text));
        self.body_motion = Animator::new();
        self.mode = Mode::Edit;
        self.load_view(window, cx);
        if let Some(editor) = self.editor.clone() {
            editor.update(cx, |editor, cx| {
                let text = String::new();
                editor.scroll_to_source(&text, 0, px(0.), window, cx);
                editor.focus(window, cx);
            });
        }
        self.update_title(window);
        cx.notify();
    }

    /// Show `next` in this window. The document here is put away first: a
    /// new file's draft, or a file's unsaved edits, is written to be picked
    /// up again later.
    fn show(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        if let Next::File(path) = &next {
            let path = path.canonicalize().unwrap_or_else(|_| path.clone());
            // Open in another window: show that window instead.
            if let Some(handle) = window_showing(&path, Some(cx.entity_id()), cx) {
                cx.defer(move |cx| activate(handle, cx));
                return;
            }
            if self.doc.as_ref().and_then(|d| d.path.as_ref()) == Some(&path) {
                return;
            }
        }
        if let Next::Draft(id) = &next
            && self.current_draft() == Some(id.as_str())
        {
            return;
        }
        let Some(doc) = self.doc.as_ref() else {
            return self.show_now(next, window, cx);
        };
        if let Err(err) = doc.keep_draft() {
            // Leaving would lose the changes: stay, and say why.
            self.keep_error = Some(err.to_string());
            window.push_notification(
                markview_markdown::toast::error(format!("Couldn't keep your unsaved changes ({err}). Save them before opening something else.")),
                cx,
            );
            cx.notify();
            return;
        }
        self.draft_write = Task::ready(());
        self.show_now(next, window, cx);
    }

    fn show_now(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        match next {
            Next::File(path) => self.open_path(path, window, cx),
            Next::New => self.new_file(window, cx),
            Next::Draft(id) => self.open_draft(id, window, cx),
        }
        self.refresh_drafts(cx);
    }

    /// Update the cached word count and reading time from the open document.
    fn refresh_reading_stats(&mut self) {
        let (words, mins) = self
            .doc
            .as_ref()
            .map(|d| reading_stats(&d.text))
            .unwrap_or((0, 0));
        self.word_count = words;
        self.reading_mins = mins;
    }

    /// Copy the active document's full path and show a 1.6s in-place check confirmation.
    pub(super) fn copy_doc_path(&mut self, path: String, _window: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(path));
        self.path_copied = true;
        self.path_copied_task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1600)).await;
            _ = this.update(cx, |this, cx| {
                this.path_copied = false;
                cx.notify();
            });
        });
        cx.notify();
    }

    /// Write the draft a moment after the last change, so typing stays
    /// smooth and a crash loses at most that moment.
    fn schedule_draft_write(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_ref() else { return };
        if doc.read_only {
            return;
        }
        let gate = doc.gate.clone();
        if let Some(path) = doc.path.clone() {
            let (base, text) = (doc.saved.clone(), doc.text.clone());
            self.draft_write = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                let result = cx
                    .background_executor()
                    .spawn(async move { gate.run(|| edits::keep(&path, &base, &text)) })
                    .await;
                _ = this.update(cx, |this, cx| {
                    this.refresh_reading_stats();
                    this.note_kept(result, cx);
                    cx.notify();
                });
            });
            return;
        }
        let (None, Some(id)) = (&doc.path, doc.draft.clone()) else { return };
        let text = doc.text.clone();
        self.draft_write = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let result = cx.background_executor().spawn(async move { gate.run(|| drafts::save(&id, &text)) }).await;
            _ = this.update(cx, |this, cx| {
                this.refresh_reading_stats();
                this.note_kept(result, cx);
                this.refresh_drafts(cx);
            });
        });
    }

    /// Show, until a later write works, that the changes are not kept.
    fn note_kept(&mut self, result: io::Result<()>, cx: &mut Context<Self>) {
        let error = result.err().map(|err| err.to_string());
        if self.keep_error != error {
            self.keep_error = error;
            cx.notify();
        }
    }

    /// Build the open document's view, in the current mode.
    fn load_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Release previous document's editor, images, and diagrams before allocating the new view.
        self.editor = None;
        self._editor_subscription = None;
        self._scroll_observers.clear();
        markview_markdown::render::clear_image_cache(Some(window), cx);
        markview_markdown::render::mermaid::clear_mermaid_cache();
        markview_markdown::render::clear_diagram_cache(Some(window), cx);
        crate::trim_process_memory();
        window.on_next_frame(|window, _| {
            crate::trim_process_memory();
            window.on_next_frame(|_, _| {
                crate::trim_process_memory();
            });
        });
        self.refresh_reading_stats();
        let text = self.doc.as_ref().map(|d| d.text.clone()).unwrap_or_default();
        markview_markdown::theme::ensure_emoji_font_for_text(&text, cx);
        let base = self.base_dir();
        let editable = self.mode == Mode::Edit;
        let editor = cx.new(|cx| MarkdownEditor::new(&text, base.as_deref(), editable, window, cx));
        let subscription = cx.subscribe_in(&editor, window, |this, editor, event, window, cx| match event {
            MarkdownEditorEvent::Changed => {
                let text = editor.read(cx).to_markdown(cx);
                if let Some(doc) = this.doc.as_mut() {
                    doc.text = text;
                }
                this.schedule_draft_write(cx);
                this.hold_outline(cx);
                this.update_title(window);
                cx.notify();
            }
            MarkdownEditorEvent::OpenLink(url) => this.follow_link(url, window, cx),
        });
        self.last_outline_active = None;
        self.last_editor_dirty = self.doc.as_ref().is_some_and(Doc::is_dirty);
        self._scroll_observers = vec![cx.observe(&editor, |this, _, cx| {
            let active = this.active_outline_entry(cx);
            let dirty = this.doc.as_ref().is_some_and(Doc::is_dirty);
            if active != this.last_outline_active {
                this.last_outline_active = active;
                this.outline_rail.update(cx, |rail, cx| rail.set_active(active, cx));
            }
            if dirty != this.last_editor_dirty {
                this.last_editor_dirty = dirty;
                cx.notify();
            }
        })];
        self.editor = Some(editor);
        self._editor_subscription = Some(subscription);
    }

    /// Switch between reading and editing. The document's one view stays
    /// as it is, in place and at its scroll position; only its editing
    /// tools hide or show.
    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc.is_none() || self.mode == mode {
            return;
        }
        if mode == Mode::Edit && self.doc.as_ref().is_some_and(|d| d.read_only) {
            window.push_notification(
                markview_markdown::toast::info("This file isn't UTF-8 text. markview keeps it read-only so its bytes stay exactly as they are."),
                cx,
            );
            return;
        }
        self.mode = mode;
        if let Some(editor) = self.editor.clone() {
            editor.update(cx, |editor, cx| {
                editor.set_editable(mode == Mode::Edit, window, cx);
                editor.focus(window, cx);
            });
        }
        if mode == Mode::Preview {
            crate::trim_process_memory();
            window.on_next_frame(|window, _| {
                crate::trim_process_memory();
                window.on_next_frame(|_, _| {
                    crate::trim_process_memory();
                });
            });
        }
        cx.notify();
    }

    /// The open file and the modification time last seen, for the watcher.
    fn watched(&self) -> Option<(PathBuf, Option<SystemTime>)> {
        let doc = self.doc.as_ref()?;
        Some((doc.path.clone()?, doc.mtime))
    }

    /// Act on what the watcher found: reload a clean file that changed,
    /// flag a conflict when there are edits here, notice a deleted file.
    fn apply_disk(&mut self, path: &Path, disk: Disk, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_mut().filter(|d| d.path.as_deref() == Some(path)) else { return };
        match disk {
            Disk::Same => {
                if doc.missing {
                    doc.missing = false;
                    cx.notify();
                }
                return;
            }
            Disk::Missing => {
                if !doc.missing {
                    doc.missing = true;
                    cx.notify();
                }
                return;
            }
            Disk::Changed { mtime, bytes } => {
                doc.missing = false;
                doc.mtime = mtime;
                let (text, read_only) = decode(bytes);
                if text == doc.saved && !read_only {
                    doc.conflict = false;
                } else if text == doc.text && !read_only {
                    // Saved elsewhere with the same content as here.
                    doc.saved = text;
                    doc.conflict = false;
                    doc.gate.close();
                    doc.gate = Arc::new(WriteGate::default());
                    edits::forget(path);
                } else if !doc.is_dirty() {
                    doc.saved = text.clone();
                    doc.text = text.clone();
                    doc.read_only = read_only;
                    if read_only && self.mode == Mode::Edit {
                        self.set_mode(Mode::Preview, window, cx);
                    }
                    if let Some(editor) = self.editor.clone() {
                        editor.update(cx, |editor, cx| editor.reload(&text, window, cx));
                    }
                } else {
                    // Edits here, and other changes on disk: keep both, and
                    // let saving ask (see `save`).
                    doc.conflict = true;
                }
            }
        }
        self.refresh_reading_stats();
        self.update_title(window);
        cx.notify();
    }

    fn save(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_ref() else { return };
        match (&doc.path, save_as) {
            (Some(path), false) => {
                if doc.read_only {
                    window.push_notification(
                        markview_markdown::toast::warning("This file isn't UTF-8 text, so markview never writes to it. Use Save as for a copy."),
                        cx,
                    );
                    return;
                }
                let path = path.clone();
                // Never replace what another program wrote without asking.
                match std::fs::read(&path) {
                    Ok(bytes) if bytes != doc.saved.as_bytes() => self.confirm_overwrite(path, window, cx),
                    _ => self.write_to(path, window, cx),
                }
            }
            _ => {
                let dir = doc
                    .path
                    .as_ref()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
                    .or_else(dirs::document_dir)
                    .or_else(dirs::home_dir)
                    .unwrap_or_else(|| PathBuf::from("."));
                let name = doc.name();
                let answer = cx.prompt_for_new_path(&dir, Some(&name));
                let suggested = dir.join(&name);
                cx.spawn_in(window, async move |this, cx| {
                    let picked = match answer.await {
                        Ok(Ok(picked)) => picked,
                        // No file chooser portal: ask in the window instead.
                        _ => {
                            _ = this.update_in(cx, |this, window, cx| {
                                this.ask_path("Save as", suggested, window, cx, |this, path, window, cx| {
                                    let path = with_md_extension(path);
                                    // Typed by hand, nothing asked about an
                                    // existing file yet.
                                    if path.exists() {
                                        this.confirm_replace(path, window, cx);
                                    } else {
                                        this.write_to(path, window, cx);
                                    }
                                });
                            });
                            return;
                        }
                    };
                    if let Some(path) = picked {
                        _ = this.update_in(cx, |this, window, cx| this.write_to(with_md_extension(path), window, cx));
                    }
                })
                .detach();
            }
        }
    }

    /// The file changed on disk since the edits here began: ask before
    /// replacing those other changes.
    fn confirm_overwrite(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = library_name(&path);
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("{name} changed on disk"),
            Some("Another program changed the file since you started editing. Saving replaces its changes with yours. Save as keeps both."),
            &["Replace", "Save as…", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            _ = this.update_in(cx, |this, window, cx| match choice {
                Ok(0) => this.write_to(path, window, cx),
                Ok(1) => this.save(true, window, cx),
                _ => {}
            });
        })
        .detach();
    }

    /// Save as onto a file that exists, typed by hand: ask first.
    fn confirm_replace(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Replace {name}?"),
            Some("A file with that name already exists in that folder."),
            &["Replace", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                _ = this.update_in(cx, |this, window, cx| this.write_to(path, window, cx));
            }
        })
        .detach();
    }

    fn write_to(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let old_dir = self.base_dir();
        let Some(doc) = self.doc.as_mut() else { return };
        // Written beside the file and renamed over it: a crash or a full
        // disk mid-save leaves the old file whole, never an empty one.
        match fsio::write_atomic(&path, doc.text.as_bytes()) {
            Ok(()) => {
                let path = path.canonicalize().unwrap_or(path);
                // Saved, the kept edits or the draft have done their job:
                // let a write under way finish, refuse any later one.
                doc.gate.close();
                doc.gate = Arc::new(WriteGate::default());
                self.draft_write = Task::ready(());
                self.keep_error = None;
                doc.saved = doc.text.clone();
                doc.mtime = mtime(&path);
                doc.conflict = false;
                doc.missing = false;
                doc.read_only = false;
                if let Some(old) = doc.path.as_ref() {
                    edits::forget(old);
                }
                edits::forget(&path);
                doc.path = Some(path.clone());
                if let Some(id) = doc.draft.take() {
                    drafts::remove(&id);
                    self.drafts.retain(|d| d.id != id);
                    // A window that still shows the draft closes it.
                    self.in_other_windows(cx, move |this, window, cx| {
                        if this.current_draft() == Some(id.as_str()) {
                            this.close_doc(window, cx);
                        }
                        this.refresh_drafts(cx);
                    });
                }
                let mut settings = Settings::load();
                settings.add_to_library(&path);
                settings.save();
                self.library = settings.library_files();
                self.refresh_library_everywhere(cx);
                // Pictures and links resolve from the file's folder: a
                // draft saved for the first time, or a file saved into
                // another folder, needs its view built for the new one.
                if old_dir != self.base_dir() {
                    self.load_view(window, cx);
                }
            }
            Err(err) => {
                window.push_notification(markview_markdown::toast::error(format!("Could not save {}: {err}", path.display())), cx);
            }
        }
        self.update_title(window);
        cx.notify();
    }

    /// Run `update` on every other window's workspace, once this one is
    /// done updating.
    fn in_other_windows(
        &self,
        cx: &mut Context<Self>,
        update: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    ) {
        let me = cx.entity_id();
        let update = Rc::new(update);
        cx.defer(move |cx| {
            for (workspace, handle) in live_workspaces(cx) {
                if workspace.entity_id() == me {
                    continue;
                }
                let update = update.clone();
                _ = handle.update(cx, |_, window, cx| workspace.update(cx, |this, cx| update(this, window, cx)));
            }
        });
    }

    /// Every other window lists the library as it now is.
    fn refresh_library_everywhere(&self, cx: &mut Context<Self>) {
        self.in_other_windows(cx, |this, _, cx| {
            let settings = Settings::load();
            this.library = settings.library_files();
            this.pinned = settings.pinned_files();
            cx.notify();
        });
    }

    /// Show the welcome screen instead of the document.
    fn close_doc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(doc) = self.doc.as_ref() {
            doc.gate.close();
        }
        self.draft_write = Task::ready(());
        self.doc = None;
        self.editor = None;
        self._editor_subscription = None;
        self.keep_error = None;
        self.word_count = 0;
        self.reading_mins = 0;
        self.path_copied = false;
        self.path_copied_task = Task::ready(());
        self.mode = Mode::Preview;
        self.update_title(window);
        cx.notify();
    }

    /// Show the file as it is on disk, dropping the edits here.
    fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_mut() else { return };
        let Some(path) = doc.path.clone() else { return };
        let Ok(bytes) = read_document(&path) else {
            window.push_notification(markview_markdown::toast::error(format!("Could not read {}", path.display())), cx);
            return;
        };
        let (text, read_only) = decode(bytes);
        doc.gate.close();
        doc.gate = Arc::new(WriteGate::default());
        self.draft_write = Task::ready(());
        edits::forget(&path);
        doc.saved = text.clone();
        doc.text = text.clone();
        doc.read_only = read_only;
        doc.conflict = false;
        doc.missing = false;
        doc.mtime = mtime(&path);
        self.keep_error = None;
        if read_only && self.mode == Mode::Edit {
            self.set_mode(Mode::Preview, window, cx);
        }
        if let Some(editor) = self.editor.clone() {
            editor.update(cx, |editor, cx| editor.reload(&text, window, cx));
        }
        self.refresh_reading_stats();
        self.update_title(window);
        cx.notify();
    }

    fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            match answer.await {
                Ok(Ok(Some(paths))) => {
                    _ = this.update_in(cx, |this, window, cx| {
                        if let Some(path) = paths.into_iter().next() {
                            this.show(Next::File(path), window, cx);
                        }
                    });
                }
                Ok(Ok(None)) => {}
                // No file chooser portal: ask in the window instead.
                _ => {
                    _ = this.update_in(cx, |this, window, cx| {
                        let start = std::env::current_dir().unwrap_or_default().join("");
                        this.ask_path("Open Markdown file", start, window, cx, |this, path, window, cx| {
                            this.show(Next::File(path), window, cx)
                        });
                    });
                }
            }
        })
        .detach();
    }

    /// Ask for a path in a dialog, for systems without a file chooser portal.
    fn ask_path(
        &mut self,
        title: &'static str,
        initial: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl Fn(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.ask_text(
            title,
            "No file chooser is available on this system. Type the file's path.",
            title,
            initial.display().to_string(),
            window,
            cx,
            move |this, text, window, cx| done(this, expand_home(&text), window, cx),
        );
    }

    /// A one-line text dialog: `message` above the field, `action` on the
    /// confirm button. Enter confirms; an empty answer does nothing.
    fn ask_text(
        &mut self,
        title: &'static str,
        message: &'static str,
        action: &'static str,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let this = cx.entity().downgrade();
        let done = std::rc::Rc::new(done);
        let confirm = {
            let input = input.clone();
            std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                let text = input.read(cx).value().trim().to_string();
                if text.is_empty() {
                    return;
                }
                window.close_dialog(cx);
                let done = done.clone();
                let this = this.clone();
                // The dialog closes first; act on the window once it has.
                window.defer(cx, move |window, cx| {
                    _ = this.update(cx, |this, cx| done(this, text, window, cx));
                });
            })
        };
        let enter = confirm.clone();
        cx.subscribe_in(&input, window, move |_, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                enter(window, cx);
            }
        })
        .detach();
        let focused = std::cell::Cell::new(false);
        window.open_dialog(cx, move |dialog, window, cx| {
            if !focused.replace(true) {
                input.focus_handle(cx).focus(window, cx);
            }
            let confirm = confirm.clone();
            dialog
                .title(title)
                .w(px(520.))
                .overlay(false)
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(message),
                        )
                        .child(Input::new(&input)),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("text-cancel").outline().label("Cancel").on_click(
                            |_, window, cx| window.close_dialog(cx),
                        ))
                        .child(
                            Button::new("text-ok")
                                .primary()
                                .label(action)
                                .on_click(move |_, window, cx| confirm(window, cx)),
                        ),
                )
        });
    }

    /// Whether the library lists anything: files or drafts.
    fn has_library(&self) -> bool {
        !self.library.is_empty() || !self.drafts.is_empty()
    }

    /// The right-click menu for a recent file, at the pointer.
    fn open_recent_menu(&mut self, path: PathBuf, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let menu_path = path.clone();
        let ix = self.library.iter().position(|p| p == &path);
        let first = ix == Some(0);
        let last = ix.is_some_and(|ix| ix + 1 == self.library.len());
        let open_here = self.doc.as_ref().filter(|d| d.path.as_ref() == Some(&path));
        let changed = open_here.map_or_else(|| edits::has(&path), Doc::is_dirty);
        let is_pinned = self.pinned.contains(&path);
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let item = |label: &'static str, action: RecentAction| {
                let this = this.clone();
                let path = menu_path.clone();
                PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let this = this.clone();
                    let path = path.clone();
                    window.defer(cx, move |window, cx| {
                        _ = this.update(cx, |this, cx| this.recent_action(action, path, window, cx));
                    });
                })
            };
            let menu = menu
                .item(item("Open", RecentAction::Open))
                .item(item(if is_pinned { "Unpin" } else { "Pin to top" }, RecentAction::TogglePin))
                .item(item("Rename…", RecentAction::Rename))
                .item(item("Show in folder", RecentAction::ShowInFolder))
                .item(item("Copy path", RecentAction::CopyPath))
                .separator()
                .item(item("Move up", RecentAction::MoveUp).disabled(first))
                .item(item("Move down", RecentAction::MoveDown).disabled(last))
                .separator();
            let menu = if changed {
                menu.item(item("Discard unsaved changes…", RecentAction::DiscardChanges))
            } else {
                menu
            };
            menu.item(item("Remove from library", RecentAction::RemoveFromList))
                .separator()
                .item(
                    PopupMenuItem::element(|_, cx| {
                        div().text_color(Palette::of(cx).danger).child("Delete file…")
                    })
                    .on_click({
                        let this = this.clone();
                        let path = menu_path.clone();
                        move |_, window, cx| {
                            let this = this.clone();
                            let path = path.clone();
                            window.defer(cx, move |window, cx| {
                                _ = this.update(cx, |this, cx| this.recent_action(RecentAction::Delete, path, window, cx));
                            });
                        }
                    }),
                )
        });
        let dismiss = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.recent_menu = None;
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.recent_menu = Some((path, menu, dismiss));
        self.recent_menu_at = at;
        cx.notify();
    }

    /// The open right-click menu, placed at the pointer and kept on screen.
    fn render_recent_menu(&self, dark: bool) -> Option<AnyElement> {
        let (_, menu, _) = self.recent_menu.as_ref()?;
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(self.recent_menu_at)
                    .snap_to_window_with_margin(px(8.))
                    .child(div().occlude().child(menu.clone())),
            )
            .with_priority(20)
            .into_any_element(),
        )
    }

    fn toggle_pin(&mut self, path: &Path, cx: &mut Context<Self>) {
        let mut settings = Settings::load();
        settings.toggle_pin(path);
        settings.save();
        self.pinned = settings.pinned_files();
        self.refresh_library_everywhere(cx);
        cx.notify();
    }

    fn recent_action(&mut self, action: RecentAction, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            RecentAction::Open => self.open_recent(path, window, cx),
            RecentAction::TogglePin => self.toggle_pin(&path, cx),
            RecentAction::Rename => {
                let initial = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let from = path.clone();
                self.ask_text(
                    "Rename file",
                    "Type the new name, without a folder.",
                    "Rename",
                    initial,
                    window,
                    cx,
                    move |this, name, window, cx| this.finish_rename(from.clone(), name, window, cx),
                );
            }
            RecentAction::ShowInFolder => {
                if let Some(dir) = path.parent() {
                    cx.open_with_system(dir);
                }
            }
            RecentAction::CopyPath => {
                cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
                window.push_notification(markview_markdown::toast::done("File path copied"), cx);
            }
            RecentAction::MoveUp => self.step_in_library(&path, true, cx),
            RecentAction::MoveDown => self.step_in_library(&path, false, cx),
            RecentAction::RemoveFromList => self.forget_recent(&path, cx),
            RecentAction::DiscardChanges => self.confirm_discard_changes(path, window, cx),
            RecentAction::Delete => self.confirm_delete(path, window, cx),
        }
    }

    /// Rename a file on disk and follow it everywhere it is listed: the
    /// library, its kept edits, and any window that shows it.
    fn finish_rename(&mut self, from: PathBuf, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if name.contains('/') || name == "." || name == ".." {
            window.push_notification(markview_markdown::toast::warning("Type a name without a folder"), cx);
            return;
        }
        let to = from.with_file_name(&name);
        if to == from {
            return;
        }
        // A hard link fails when the name is taken, so an existing file is
        // never replaced, even one that appeared a moment ago.
        let result = match std::fs::hard_link(&from, &to) {
            Ok(()) => std::fs::remove_file(&from),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                window.push_notification(markview_markdown::toast::warning(format!("{name} already exists in that folder")), cx);
                return;
            }
            // File systems without hard links.
            Err(_) if to.exists() => {
                window.push_notification(markview_markdown::toast::warning(format!("{name} already exists in that folder")), cx);
                return;
            }
            Err(_) => std::fs::rename(&from, &to),
        };
        if let Err(err) = result {
            window.push_notification(markview_markdown::toast::error(format!("Could not rename: {err}")), cx);
            return;
        }
        edits::rename(&from, &to);
        let mut settings = Settings::load();
        settings.rename_in_library(&from, &to);
        settings.save();
        self.library = settings.library_files();
        self.pinned = settings.pinned_files();
        self.refresh_library_everywhere(cx);
        let follow = move |this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
            if let Some(doc) = this.doc.as_mut()
                && doc.path.as_deref() == Some(from.as_path())
            {
                doc.path = Some(to.clone());
                doc.mtime = mtime(&to);
                doc.missing = false;
                this.update_title(window);
                cx.notify();
            }
        };
        follow(self, window, cx);
        self.in_other_windows(cx, follow);
    }

    /// Throw away a file's unsaved edits, after asking: the file reads as
    /// it is on disk again.
    fn confirm_discard_changes(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Discard unsaved changes to {}?", library_name(&path)),
            Some("The file stays as it is on disk. The changes can't be restored."),
            &["Discard", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            _ = this.update_in(cx, |this, window, cx| {
                edits::forget(&path);
                // Every window showing the file shows it as on disk again,
                // and none writes the discarded edits back.
                let discard = move |this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
                    if this.doc.as_ref().and_then(|d| d.path.as_ref()) == Some(&path) {
                        this.reload_from_disk(window, cx);
                    }
                };
                discard(this, window, cx);
                this.in_other_windows(cx, discard);
            });
        })
        .detach();
    }

    /// Move a file to the Trash, after asking.
    fn confirm_delete(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Move {name} to the Trash?"),
            Some("You can restore it from the Trash. Its unsaved changes in markview are dropped."),
            &["Move to Trash", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                _ = this.update_in(cx, |this, window, cx| this.delete_file(path, window, cx));
            }
        })
        .detach();
    }

    fn delete_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(err) = move_to_trash(&path) {
            window.push_notification(markview_markdown::toast::error(format!("Could not move it to the Trash: {err}")), cx);
            return;
        }
        edits::forget(&path);
        self.forget_recent(&path, cx);
        // A window showing it closes it: its edits went with the file.
        let close = move |this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
            if this.doc.as_ref().and_then(|d| d.path.as_ref()) == Some(&path) {
                this.close_doc(window, cx);
            }
        };
        close(self, window, cx);
        self.in_other_windows(cx, close);
    }

    /// Move a library file one place up or down, saving the change.
    fn step_in_library(&mut self, path: &Path, up: bool, cx: &mut Context<Self>) {
        let mut settings = Settings::load();
        if settings.step_in_library(path, up) {
            settings.save();
            self.library = settings.library_files();
            cx.notify();
        }
    }

    /// Drop a dragged library row where the drop line shows.
    fn drop_in_library(&mut self, drag: &LibraryDrag, cx: &mut Context<Self>) {
        if let Some((ix, after)) = self.library_drop.take()
            && let Some(target) = self.library.get(ix).cloned()
        {
            let mut settings = Settings::load();
            settings.move_in_library(&drag.path, &target, after);
            settings.save();
            self.library = settings.library_files();
        }
        cx.notify();
    }

    /// The library (drafts, then files) for the card (`in_card`) or the
    /// sidebar, filling the box it scrolls in. The rows are a hover-cheap
    /// list: built again only when what they show changes, with the hover
    /// wash drawn on a layer under them (see `crate::hover`).
    fn library_list(&mut self, in_card: bool, cx: &mut Context<Self>) -> AnyElement {
        let current = self.doc.as_ref().and_then(|d| d.path.clone());
        let drop = self.library_drop.filter(|_| cx.has_active_drag());
        let key = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            in_card.hash(&mut hasher);
            self.pinned.hash(&mut hasher);
            self.library.hash(&mut hasher);
            current.hash(&mut hasher);
            self.drafts.len().hash(&mut hasher);
            for d in &self.drafts {
                d.id.hash(&mut hasher);
                d.title.hash(&mut hasher);
            }
            self.current_draft().hash(&mut hasher);
            drop.hash(&mut hasher);
            hasher.finish()
        };
        let rows = self.library_list.rows(key, StyleRefinement::default().size_full(), cx, move |this, _, cx| {
            this.library_rows(in_card, cx)
        });
        div()
            .relative()
            .size_full()
            .child(self.library_list.layer_element(cx))
            .child(rows)
            .into_any_element()
    }

    /// The library's rows, built inside its hover-cheap list.
    fn library_rows(&mut self, in_card: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::of(cx).clone();
        let current = self.doc.as_ref().and_then(|d| d.path.clone());
        let mut pinned_rows: Vec<Stateful<Div>> = Vec::new();
        let mut file_rows: Vec<Stateful<Div>> = Vec::new();
        let library = self.library.clone();
        let pinned_set: Vec<PathBuf> = self.pinned.clone();
        for (i, path) in library.into_iter().enumerate() {
            let is_pinned = pinned_set.contains(&path);
            let row_path = path.clone();
            let row = self
                .library_row(i, &path, Some(&path) == current.as_ref(), is_pinned, cx)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_recent(row_path.clone(), window, cx);
                    if in_card && !this.recents_fits {
                        this.recents_overlay = false;
                    }
                }));
            if is_pinned {
                pinned_rows.push(row);
            } else {
                file_rows.push(row);
            }
        }
        let draft_rows: Vec<Stateful<Div>> = self
            .draft_rows(cx)
            .into_iter()
            .map(|row| {
                row.on_click(cx.listener(move |this, _, _, _| {
                    if in_card && !this.recents_fits {
                        this.recents_overlay = false;
                    }
                }))
            })
            .collect();
        let pinned_count = pinned_rows.len();
        let draft_count = draft_rows.len();
        let file_count = file_rows.len();
        let mut all_rows: Vec<Stateful<Div>> = Vec::with_capacity(pinned_count + draft_count + file_count);
        all_rows.extend(pinned_rows);
        all_rows.extend(draft_rows);
        all_rows.extend(file_rows);

        let mut elements: Vec<AnyElement> = all_rows
            .into_iter()
            .enumerate()
            .map(|(ix, row)| self.library_list.row(ix, row, cx).into_any_element())
            .collect();

        // Insert section headers from bottom to top so indices stay valid.
        let show_headers = pinned_count > 0 || draft_count > 0;
        if show_headers {
            let files_start = pinned_count + draft_count;
            if files_start < elements.len() {
                elements.insert(files_start, library_section("Files", &p).into_any_element());
            }
            if draft_count > 0 {
                elements.insert(
                    pinned_count,
                    library_section("Drafts", &p)
                        .when(pinned_count == 0, |el| el.pt(px(4.)))
                        .into_any_element(),
                );
            }
            if pinned_count > 0 {
                elements.insert(0, library_section("Pinned", &p).pt(px(4.)).into_any_element());
            }
        }
        let list = |id: &'static str| v_flex().id(id).size_full().overflow_y_scroll().gap(px(1.));
        if in_card {
            list("recents-list")
                .track_scroll(&self.recents_scroll)
                .px(px(12.))
                .pb(px(8.))
                .children(elements)
                .into_any_element()
        } else {
            list("sidebar-library")
                .track_scroll(&self.sidebar_scroll)
                .px(px(12.))
                .pb(px(8.))
                .when(!show_headers, |el| el.child(library_section("Library", &p)))
                .children(elements)
                .into_any_element()
        }
    }

    /// One library row, the same in the sidebar and the library card: the
    /// file's name only, a right-click menu, and a drag handle on the whole
    /// row. A thin accent line shows where a dragged row would land.
    fn library_row(
        &self,
        ix: usize,
        path: &Path,
        current: bool,
        pinned: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = Palette::of(cx).clone();
        let name: SharedString = library_name(path).into();
        let group: SharedString = format!("library-file-row-{ix}").into();
        let pin_path = path.to_path_buf();
        let btn_hover = p.ink(0.08);
        let line = |below: bool| {
            h_flex()
                .absolute()
                .left(px(4.))
                .right(px(4.))
                .items_center()
                .map(|el| if below { el.bottom(px(-3.)) } else { el.top(px(-3.)) })
                .child(div().size(px(6.)).flex_none().rounded_full().bg(p.accent))
                .child(div().flex_1().h(px(2.)).rounded_full().bg(p.accent))
        };
        let drop_line = self
            .library_drop
            .filter(|(at, _)| *at == ix && cx.has_active_drag())
            .map(|(_, below)| line(below));
        library_row_shell(("library-file", ix).into(), current, &p)
            .group(group.clone())
            .child(
                Icon::new(if pinned { Icons::Pin } else { Icons::FileText })
                    .flex_none()
                    .size(p.ui_px(15.0))
                    .text_color(if current {
                        p.on_secondary_container
                    } else {
                        p.text_muted
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(p.ui_px(13.0))
                    .text_color(if current { p.on_secondary_container } else { p.text })
                    .when(current, |this| this.font_weight(FontWeight::SEMIBOLD))
                    .child(name.clone()),
            )
            .child(
                div()
                    .id(("library-pin-btn", ix))
                    .flex_none()
                    .size(p.ui_px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .opacity(0.0)
                    .group_hover(group, |s| s.opacity(1.0))
                    .hover(move |s| s.bg(btn_hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_pin(&pin_path, cx);
                    }))
                    .managed_tooltip_at(Placement::Right, move |window, cx| {
                        Tooltip::new(if pinned { "Unpin" } else { "Pin to top" }).build(window, cx)
                    })
                    .child(
                        Icon::new(Icons::Pin)
                            .size(px(12.5))
                            .text_color(if current {
                                p.on_secondary_container
                            } else {
                                p.text_muted
                            }),
                    ),
            )
            .children(drop_line)
            .on_drag(LibraryDrag { path: path.to_path_buf(), name: name.clone() }, |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| LibraryDragPreview { name: drag.name.clone() })
            })
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<LibraryDrag>, _, cx| {
                let bounds = event.bounds;
                let y = event.event.position.y;
                if y < bounds.top() || y >= bounds.bottom() {
                    return;
                }
                let below = y > bounds.center().y;
                if this.library_drop != Some((ix, below)) {
                    this.library_drop = Some((ix, below));
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, drag: &LibraryDrag, _, cx| this.drop_in_library(drag, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let path = path.to_path_buf();
                    move |this, event: &MouseDownEvent, window, cx| {
                        this.open_recent_menu(path.clone(), event.position, window, cx)
                    }
                }),
            )
    }

    /// Take a file off the library, saving the change.
    fn forget_recent(&mut self, path: &Path, cx: &mut Context<Self>) {
        let mut settings = Settings::load();
        settings.remove_from_library(path);
        settings.save();
        self.library = settings.library_files();
        self.pinned = settings.pinned_files();
        self.refresh_library_everywhere(cx);
        cx.notify();
    }

    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.closing_anyway {
            return true;
        }
        // A new file's draft and a file's unsaved edits are kept, so closing
        // never loses anything and never asks, unless they can't be kept.
        let result = self.doc.as_ref().map_or(Ok(()), Doc::keep_draft);
        self.draft_write = Task::ready(());
        match result {
            Ok(()) => true,
            Err(err) => {
                self.ask_close_anyway(err, window, cx);
                false
            }
        }
    }

    /// The changes can't be kept (a full disk, a read-only home): closing
    /// would lose them, so this is the one time markview asks.
    fn ask_close_anyway(&mut self, err: io::Error, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_error = Some(err.to_string());
        let answer = window.prompt(
            PromptLevel::Critical,
            "Your unsaved changes can't be kept",
            Some(&format!("markview couldn't write them to its data folder ({err}). Closing now loses them.")),
            &["Save as…", "Close anyway", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            _ = this.update_in(cx, |this, window, cx| match choice {
                Ok(0) => this.save(true, window, cx),
                Ok(1) => {
                    this.closing_anyway = true;
                    window.remove_window();
                }
                _ => {}
            });
        })
        .detach();
    }

    /// As `ask_close_anyway`, for Quit.
    fn ask_quit_anyway(&mut self, err: io::Error, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_error = Some(err.to_string());
        let answer = window.prompt(
            PromptLevel::Critical,
            "Your unsaved changes can't be kept",
            Some(&format!("markview couldn't write them to its data folder ({err}). Quitting now loses them.")),
            &["Save as…", "Quit anyway", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            _ = this.update_in(cx, |this, window, cx| match choice {
                Ok(0) => this.save(true, window, cx),
                Ok(1) => cx.quit(),
                _ => {}
            });
        })
        .detach();
    }

    /// A link clicked in the document. Web and mail links open in their
    /// apps, Markdown files here; other local files only after asking, and
    /// any other kind of link not at all.
    fn follow_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let base = self.base_dir();
        match link_target(url, base.as_deref()) {
            Link::Web => cx.open_url(url),
            Link::Markdown(path) => self.show(Next::File(path), window, cx),
            Link::Open(path) => cx.open_with_system(&path),
            Link::Ask(path) => self.confirm_open_file(path, window, cx),
            Link::Missing(path) => {
                window.push_notification(markview_markdown::toast::error(format!("Link target not found: {}", path.display())), cx)
            }
            Link::Ignored => window.push_notification(markview_markdown::toast::info("markview doesn't open this kind of link"), cx),
            Link::None => {}
        }
    }

    /// A link to a local file that could be a program: show it in its
    /// folder rather than run it.
    fn confirm_open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let answer = window.prompt(
            PromptLevel::Info,
            &format!("Show {name} in its folder?"),
            Some("This link points to a file markview can't show, which could be a program. markview opens its folder rather than the file."),
            &["Show in folder", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |_, cx| {
            if answer.await == Ok(0)
                && let Some(dir) = path.parent().map(Path::to_path_buf)
            {
                _ = cx.update(|_, cx| cx.open_with_system(&dir));
            }
        })
        .detach();
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = !Palette::of(cx).dark;
        let mut settings = Settings::load();
        settings.dark = Some(dark);
        settings.save();
        let system_dark = if settings.dark.is_some() { false } else { crate::theme::detect_system_dark(cx) };
        crate::theme::apply_settings(&settings, system_dark, cx.reduce_motion(), cx);
        window.refresh();
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.has_active_dialog(cx) {
            SettingsDialog::open(window, cx);
            // The scrim rides this view's render; refresh so it appears with
            // the dialog rather than on the next unrelated redraw.
            window.refresh();
            cx.notify();
        }
    }

    fn base_dir(&self) -> Option<PathBuf> {
        self.doc.as_ref()?.path.as_ref()?.parent().map(Path::to_path_buf)
    }

    /// A 32x32 circular icon button (kept signature-compatible with `sidebar.rs`).
    /// Completely bare at rest (no bg/border/shadow/rim — just the crisp icon).
    fn icon_button(
        id: &'static str,
        icon: Icons,
        tooltip: &'static str,
        action: Option<Box<dyn Action>>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        toggled: bool,
        p: &Palette,
    ) -> impl IntoElement {
        let fg = if toggled {
            p.on_secondary_container
        } else {
            p.text_muted
        };
        let hover_bg = p.element_hover;
        let hover_fg = p.text;
        let active_bg = p.ink(if p.dark { 0.12 } else { 0.08 });
        // A press on the button stays with it: the title bar under it would
        // otherwise turn the slightest jitter into a window move, and the
        // compositor's move grab swallows the click.
        div()
            .id(id)
            .relative()
            .flex()
            .flex_none()
            .w(px(32.))
            .h(px(32.))
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .text_color(fg)
            .hover(move |style| style.bg(hover_bg).text_color(hover_fg))
            .active(move |style| style.bg(active_bg).text_color(hover_fg))
            .child(Icon::new(icon).size(px(16.5)))
            .managed_tooltip_at(Placement::Bottom, move |window, cx| {
                let tip = Tooltip::new(tooltip);
                let tip = match &action {
                    Some(a) => tip.action(a.as_ref(), None),
                    None => tip,
                };
                tip.build(window, cx)
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(on_click)
    }

    /// Ghost Liquid Glass 34x34 circular icon button for topbar & panel controls:
    /// completely bare at rest (no refraction, shadow, rim, glass, blur, or fill),
    /// painting `glass_button_backdrop_animated` behind the icon on hover or press.
    #[allow(clippy::too_many_arguments)]
    fn ghost_icon_button(
        &self,
        id: &'static str,
        icon: Icons,
        tooltip: &'static str,
        action: Option<Box<dyn Action>>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        toggled: bool,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[derive(Default)]
        struct GhostIconBtnState {
            hovered: bool,
            pressed: bool,
            btn: crate::liquid_glass::LiquidGlassButtonState,
        }

        let state = window.use_keyed_state(
            SharedString::from(format!("workspace-ghost-btn-{id}")),
            cx,
            |_, _| GhostIconBtnState::default(),
        );
        let (is_hovered, is_pressed, scale, light, moving) = state.update(cx, |s, _| {
            let (scale, light, moving) = s.btn.step(p.reduce_motion);
            (s.hovered, s.pressed, scale, light, moving)
        });
        if moving && !p.reduce_motion {
            window.request_animation_frame();
        }
        let show_glass = is_hovered || is_pressed;
        let fg = if show_glass {
            p.text
        } else if toggled {
            p.on_secondary_container
        } else {
            p.text_muted
        };
        let action = Rc::new(action);
        let state_hover = state.clone();
        let state_down = state.clone();
        let state_up = state.clone();
        let state_up_out = state.clone();
        let state_click = state.clone();

        // A press on the button stays with it: the title bar under it would
        // otherwise turn the slightest jitter into a window move, and the
        // compositor's move grab swallows the click.
        let btn_size = p.ui_px(34.);
        let button = div()
            .id(id)
            .relative()
            .flex()
            .flex_none()
            .w(btn_size)
            .h(btn_size)
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .text_color(fg)
            // Ghost Liquid Glass: completely bare at rest; glass backdrop appears on hover/press.
            .when(show_glass, |el| {
                el.child(crate::liquid_glass::glass_button_backdrop_animated(
                    p.dark,
                    scale,
                    light,
                ))
            })
            .on_hover(move |h: &bool, _, cx| {
                let hovered = *h;
                state_hover.update(cx, |s, cx| {
                    if s.hovered != hovered {
                        s.hovered = hovered;
                        if !hovered {
                            s.pressed = false;
                            s.btn.set_held(false);
                        }
                        cx.notify();
                    }
                });
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(icon).size(p.ui_px(16.5))),
            )
            .when(show_glass, |el| {
                el.when_some(
                    crate::liquid_glass::glass_button_press_lens(p.dark, scale, light),
                    |el, lens| el.child(lens),
                )
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                state_down.update(cx, |s, cx| {
                    s.pressed = true;
                    s.btn.set_held(true);
                    cx.notify();
                });
                window.refresh();
            })
            .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                state_up.update(cx, |s, cx| {
                    s.pressed = false;
                    s.btn.set_held(false);
                    cx.notify();
                });
                window.refresh();
            })
            .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                state_up_out.update(cx, |s, cx| {
                    s.pressed = false;
                    s.btn.set_held(false);
                    cx.notify();
                });
                window.refresh();
            })
            .on_click(move |ev, window, cx| {
                state_click.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        s.btn.set_held(false);
                        cx.notify();
                    }
                });
                on_click(ev, window, cx);
            });

        if tooltip.is_empty() {
            return button.into_any_element();
        }

        // Keep managed_tooltip_at on an outer wrapper because it installs its own
        // `.on_hover(...)`, which would otherwise overwrite the button's hover handler.
        div()
            .id(SharedString::from(format!("{id}-tip")))
            .flex_none()
            .managed_tooltip_at(Placement::Bottom, move |window, cx| {
                let mut tip = Tooltip::new(tooltip);
                if let Some(a) = action.as_deref() {
                    tip = tip.action(a, None);
                }
                tip.build(window, cx)
            })
            .child(button)
            .into_any_element()
    }

    /// Whether a header this wide has room for the tabs' names.
    pub(super) fn roomy(width: Pixels) -> bool {
        width >= px(820.)
    }

    /// The Preview / Edit switch as a calm M3 tonal segmented pill:
    /// a quiet `p.ink(0.05)` track holding two buttons where the active side
    /// fills with `p.secondary_container` / `p.on_secondary_container` and
    /// the inactive side stays transparent.
    pub(super) fn mode_tabs(&self, labeled: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::of(cx).clone();
        let selected = if self.mode == Mode::Edit { 1usize } else { 0 };
        let tabs: [(Icons, &'static str); 2] = [(Icons::Eye, "Preview"), (Icons::Pencil, "Edit")];
        let this = cx.entity().downgrade();
        crate::liquid_glass::liquid_glass_mode_tabs(
            "mode-tabs",
            self.mode_seg_state.clone(),
            &tabs,
            selected,
            labeled,
            p.ui_scale(),
            &p,
            window,
            move |ix, window, cx| {
                let mode = if ix == 1 { Mode::Edit } else { Mode::Preview };
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    _ = this.update(cx, |this, cx| this.set_mode(mode, window, cx));
                });
            },
        )
    }

    /// Open a recent file in this window.
    fn open_recent(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Next::File(path), window, cx);
    }

    /// Platform-native window controls (Minimize, Maximize/Restore, Close):
    /// macOS keeps its native traffic lights on the left, Windows uses flush
    /// full-height rectangular controls with red close hover, and Linux uses
    /// rounded button-like circular controls.
    fn render_window_controls(window: &Window, p: &Palette) -> Option<AnyElement> {
        if cfg!(target_os = "macos") || cfg!(target_family = "wasm") {
            return None;
        }
        #[cfg(target_os = "linux")]
        if !matches!(window.window_decorations(), Decorations::Client { .. }) {
            return None;
        }

        let is_linux = cfg!(target_os = "linux");
        let is_windows = cfg!(target_os = "windows");
        let supported = window.window_controls();
        let on_left = is_linux
            && p.window_controls_position == crate::theme::WindowControlsPosition::Left;
        let traffic_light = is_linux
            && p.window_controls_style == crate::theme::WindowControlsStyle::TrafficLight;
        let rest_fg = p.text_muted;
        let hover_fg = p.text;
        let (rest_bg, hover_bg, active_bg, close_hover_bg, close_active_bg, close_fg): (
            Hsla,
            Hsla,
            Hsla,
            Hsla,
            Hsla,
            Hsla,
        ) = if is_windows {
            (
                transparent_black(),
                p.element_hover,
                p.ink(if p.dark { 0.14 } else { 0.10 }),
                rgb(0xc42b1c).into(),
                rgb(0xb02619).into(),
                white(),
            )
        } else {
            (
                p.ink(if p.dark { 0.075 } else { 0.055 }),
                p.ink(if p.dark { 0.14 } else { 0.10 }),
                p.ink(if p.dark { 0.20 } else { 0.14 }),
                p.danger.opacity(0.18),
                p.danger.opacity(0.28),
                p.danger,
            )
        };

        let is_maximized = window.is_maximized();
        let make_btn = move |id: &'static str,
                             icon: gpui_kit::component::IconName,
                             icon_size: f32,
                             _tooltip: &'static str,
                             area: WindowControlArea,
                             is_close: bool| {
            if traffic_light {
                let (dot_bg, dot_border, dot_active, glyph_fg): (Hsla, Hsla, Hsla, Hsla) =
                    match area {
                        WindowControlArea::Close => (
                            rgb(0xff5f57).into(),
                            rgb(0xe0443e).into(),
                            rgb(0xbf4943).into(),
                            rgb(0x3a0000).into(),
                        ),
                        WindowControlArea::Min => (
                            rgb(0xfebc2e).into(),
                            rgb(0xd89e24).into(),
                            rgb(0xbf8e22).into(),
                            rgb(0x6b3800).into(),
                        ),
                        _ => (
                            rgb(0x28c840).into(),
                            rgb(0x1aab29).into(),
                            rgb(0x1d9730).into(),
                            rgb(0x004d00).into(),
                        ),
                    };
                return div()
                    .id(id)
                    .flex()
                    .flex_none()
                    .w(px(13.))
                    .h(px(13.))
                    .rounded_full()
                    .bg(gpui_kit::linear_gradient(
                        180.0,
                        gpui_kit::linear_color_stop(dot_bg, 0.0),
                        gpui_kit::linear_color_stop(dot_border, 1.0),
                    ))
                    .border_1()
                    .border_color(dot_border.opacity(if p.dark { 0.45 } else { 0.72 }))
                    .items_center()
                    .justify_center()
                    .cursor_default()
                    .active(move |style| style.bg(dot_active))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        match area {
                            WindowControlArea::Min => window.minimize_window(),
                            WindowControlArea::Max => window.zoom_window(),
                            WindowControlArea::Close => window.remove_window(),
                            WindowControlArea::Drag => {}
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.0)
                            .group_hover("topbar-traffic-lights", |s| s.opacity(1.0))
                            .text_color(glyph_fg)
                            .child(
                                svg()
                                    .path(match area {
                                        WindowControlArea::Close => "icons/traffic-close.svg",
                                        WindowControlArea::Min => "icons/traffic-minimize.svg",
                                        WindowControlArea::Max if is_maximized => "icons/traffic-restore.svg",
                                        _ => "icons/traffic-maximize.svg",
                                    })
                                    .size(px(9.5))
                                    .text_color(glyph_fg),
                            ),
                    )
                    .into_any_element();
            }

            let h_bg = if is_close { close_hover_bg } else { hover_bg };
            let a_bg = if is_close { close_active_bg } else { active_bg };
            let h_fg = if is_close { close_fg } else { hover_fg };
            div()
                .id(id)
                .flex()
                .flex_none()
                .when(is_windows, |el| el.w(px(46.)).h_full().rounded_none())
                .when(!is_windows, |el| {
                    el.w(px(28.)).h(px(28.)).rounded_full().bg(rest_bg)
                })
                .items_center()
                .justify_center()
                .cursor_default()
                .text_color(rest_fg)
                .hover(move |style| style.bg(h_bg).text_color(h_fg))
                .active(move |style| style.bg(a_bg).text_color(h_fg))
                .when(is_windows, |el| el.window_control_area(area))
                .when(is_linux, |el| {
                    el.on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        match area {
                            WindowControlArea::Min => window.minimize_window(),
                            WindowControlArea::Max => window.zoom_window(),
                            WindowControlArea::Close => window.remove_window(),
                            WindowControlArea::Drag => {}
                        }
                    })
                })
                .child(Icon::new(icon).size(px(icon_size)))
                .into_any_element()
        };

        let (max_icon, max_tooltip) = if window.is_maximized() {
            (gpui_kit::component::IconName::WindowRestore, "Restore")
        } else {
            (gpui_kit::component::IconName::WindowMaximize, "Maximize")
        };

        let min_btn = supported.minimize.then(|| {
            make_btn(
                "window-minimize",
                gpui_kit::component::IconName::WindowMinimize,
                14.0,
                "Minimize",
                WindowControlArea::Min,
                false,
            )
        });
        let max_btn = supported.maximize.then(|| {
            make_btn(
                "window-maximize",
                max_icon,
                14.0,
                max_tooltip,
                WindowControlArea::Max,
                false,
            )
        });
        let close_btn = make_btn(
            "window-close",
            gpui_kit::component::IconName::WindowClose,
            15.0,
            "Close",
            WindowControlArea::Close,
            true,
        );

        let row = h_flex()
            .id("window-controls")
            .when(traffic_light, |el| el.group("topbar-traffic-lights"))
            .flex_none()
            .items_center()
            .when(is_windows, |el| el.h_full().gap(px(0.)).ml(px(4.)))
            .when(!is_windows && traffic_light, |el| {
                el.gap(px(8.))
                    .when(on_left, |el| el.mr(px(12.)))
                    .when(!on_left, |el| el.ml(px(14.)))
            })
            .when(!is_windows && !traffic_light, |el| {
                el.gap(px(6.))
                    .when(on_left, |el| el.mr(px(10.)))
                    .when(!on_left, |el| el.ml(px(12.)))
            });

        let row = if on_left {
            row.child(close_btn).children(min_btn).children(max_btn)
        } else {
            row.children(min_btn).children(max_btn).child(close_btn)
        };

        Some(row.into_any_element())
    }

    fn render_header(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        struct HeaderDragState {
            should_move: bool,
        }

        let p = Palette::of(cx).clone();
        let corners = gpui_kit::component::window_inner_corner_radii(window);
        let dirty = self.doc.as_ref().is_some_and(Doc::is_dirty);
        let roomy = Self::roomy(window.viewport_size().width);
        let mode_tabs = self.mode_tabs(roomy, window, cx);
        let name_hover = p.element_hover;
        let is_macos = cfg!(target_os = "macos");
        let is_linux = cfg!(target_os = "linux");
        let is_web = cfg!(target_family = "wasm");
        let is_client_decorated = matches!(window.window_decorations(), Decorations::Client { .. });
        let controls_on_left = is_linux
            && p.window_controls_position == crate::theme::WindowControlsPosition::Left;
        let window_controls = Self::render_window_controls(window, &p);
        let (left_controls, right_controls) = if controls_on_left {
            (window_controls, None)
        } else {
            (None, window_controls)
        };
        let left_pad = if is_macos {
            px(80.)
        } else if left_controls.is_some() {
            px(12.)
        } else {
            px(14.)
        };
        let right_pad = if right_controls.is_some() && cfg!(target_os = "windows") {
            px(0.)
        } else if right_controls.is_some() {
            px(10.)
        } else {
            px(14.)
        };
        let drag_state = window.use_state(cx, |_, _| HeaderDragState { should_move: false });

        h_flex()
            .id("title-bar")
            .flex_none()
            .w_full()
            .h(p.ui_px(HEADER_HEIGHT))
            .occlude()
            .pl(left_pad)
            .pr(right_pad)
            .rounded_tl(corners.top_left)
            .rounded_tr(corners.top_right)
            .items_center()
            .justify_between()
            .when(is_linux, |this| {
                this.on_double_click(|_, window, _| window.zoom_window())
            })
            .when(is_macos, |this| {
                this.on_double_click(|_, window, _| window.titlebar_double_click())
            })
            .on_mouse_down_out(window.listener_for(&drag_state, |state, _, _, _| {
                state.should_move = false;
            }))
            .on_mouse_down(
                MouseButton::Left,
                window.listener_for(&drag_state, |state, _, _, _| {
                    state.should_move = true;
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                window.listener_for(&drag_state, |state, _, _, _| {
                    state.should_move = false;
                }),
            )
            .on_mouse_move(window.listener_for(&drag_state, |state, _, window, _| {
                if state.should_move {
                    state.should_move = false;
                    window.start_window_move();
                }
            }))
            .children(left_controls)
            .child(
                h_flex()
                    .id("header-drag-area")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap(px(8.))
                    .justify_between()
                    .when(!is_web, |this| {
                        this.window_control_area(WindowControlArea::Drag)
                            .when(window.is_fullscreen(), |this| this.pl_3())
                            .when(is_linux && is_client_decorated, |this| {
                                this.on_mouse_down(MouseButton::Right, |ev, window, _| {
                                    window.show_window_menu(ev.position);
                                })
                            })
                    })
                    // Left: open, new and save. Equal flex weight with the right
                    // slot keeps the filename locked to the horizontal center.
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_start()
                            .gap(px(2.))
                            .child(self.ghost_icon_button(
                                "header-open",
                                Icons::FolderOpen,
                                "Open Markdown file",
                                Some(Box::new(Open)),
                                cx.listener(|this, _, window, cx| this.open_dialog(window, cx)),
                                false,
                                &p,
                                window,
                                cx,
                            ))
                            .child(self.ghost_icon_button(
                                "header-new",
                                Icons::FilePlus,
                                "New Markdown file",
                                Some(Box::new(NewFile)),
                                cx.listener(|this, _, window, cx| this.on_new(&NewFile, window, cx)),
                                false,
                                &p,
                                window,
                                cx,
                            ))
                            .when(dirty, |this| {
                                this.child(self.ghost_icon_button(
                                    "header-save",
                                    Icons::Save,
                                    "Save",
                                    Some(Box::new(Save)),
                                    cx.listener(|this, _, window, cx| this.save(false, window, cx)),
                                    false,
                                    &p,
                                    window,
                                    cx,
                                ))
                            })
                    )
                    // Center: the file name, truncated to the room between
                    // the two groups. Hover shows the full path and Copy icon;
                    // clicking copies it and confirms with a toast.
                    .child(
                        h_flex()
                            .min_w_0()
                            .h_full()
                            .items_center()
                            .justify_center()
                            .gap(px(7.))
                            .map(|this| match &self.doc {
                                Some(doc) => {
                                    let filename = match doc.path.clone() {
                                        Some(path) => {
                                            let shown = path.display().to_string();
                                            let in_tooltip = if self.path_copied {
                                                "Path copied".to_string()
                                            } else {
                                                shown.clone()
                                            };
                                            let copied = self.path_copied;
                                            let group: SharedString = "header-filename-pill".into();
                                            h_flex()
                                                .id("header-filename")
                                                .group(group.clone())
                                                .max_w_full()
                                                .min_w_0()
                                                .px(px(8.))
                                                .py(px(3.))
                                                .gap(px(6.))
                                                .items_center()
                                                .rounded(px(RADIUS_PILL))
                                                .cursor_pointer()
                                                .when(copied, |style| style.bg(p.success.opacity(0.10)))
                                                .when(!copied, |style| style.hover(move |style| style.bg(name_hover)))
                                                .active(|style| style.opacity(0.84))
                                                .child(render_doc_filename(&doc.name(), &p))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .when(!copied, |el| {
                                                            el.opacity(0.0).group_hover(group, |style| style.opacity(1.0))
                                                        })
                                                        .child(
                                                            Icon::new(if copied { Icons::Check } else { Icons::Copy })
                                                                .size(p.ui_px(12.))
                                                                .text_color(if copied { p.success } else { p.text_faint }),
                                                        ),
                                                )
                                                .managed_tooltip_at(Placement::Bottom, move |window, cx| {
                                                    Tooltip::new(in_tooltip.clone()).build(window, cx)
                                                })
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.copy_doc_path(shown.clone(), window, cx);
                                                }))
                                                .into_any_element()
                                        }
                                        None => h_flex()
                                            .id("header-filename")
                                            .max_w_full()
                                            .min_w_0()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .gap(px(7.))
                                            .items_center()
                                            .child(render_doc_filename(&doc.name(), &p))
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .px(px(7.))
                                                    .py(px(1.5))
                                                    .rounded(px(RADIUS_PILL))
                                                    .bg(p.ink(0.06))
                                                    .text_size(p.ui_px(10.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(p.text_muted)
                                                    .child("Draft"),
                                            )
                                            .managed_tooltip_at(Placement::Bottom, |window, cx| {
                                                Tooltip::new("Kept in markview as a draft. Save to make it a file.").build(window, cx)
                                            })
                                            .into_any_element(),
                                    };
                                    this
                                        .when(dirty, |this| {
                                            this.child(
                                                div()
                                                    .id("dirty")
                                                    .size(px(7.))
                                                    .flex_none()
                                                    .rounded_full()
                                                    .bg(p.accent)
                                                    .managed_tooltip_at(Placement::Bottom, |window, cx| {
                                                        Tooltip::new("Unsaved changes").build(window, cx)
                                                    }),
                                            )
                                        })
                                        .child(filename)
                                }
                                None => this,
                            }),
                    )
                    // Right: reading stats, Preview / Edit switch, recents and
                    // settings.
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_end()
                            .gap(px(2.))
                            .when(self.doc.is_some(), |this| {
                                this.child(
                                    h_flex()
                                        .flex_none()
                                        .items_center()
                                        .gap(px(12.0))
                                        .mr(px(6.))
                                        .when(roomy && self.word_count > 0, |el| {
                                            let words = self.word_count;
                                            let mins = self.reading_mins;
                                            let stats_tip = format!("{words} words · ~{mins} min read (220 wpm)");
                                            el.child(
                                                h_flex()
                                                    .id("header-reading-stats")
                                                    .flex_none()
                                                    .items_center()
                                                    .text_size(p.ui_px(12.0))
                                                    .text_color(p.text_muted)
                                                    .managed_tooltip_at(Placement::Bottom, move |window, cx| {
                                                        Tooltip::new(stats_tip.clone()).build(window, cx)
                                                    })
                                                    .child(format!("~{mins} min · {words} w")),
                                            )
                                        })
                                        .child(mode_tabs),
                                )
                            })
                            .when(self.has_library(), |this| {
                                this.child(
                                    div()
                                        .id("header-recent-host")
                                        // Note what the press found, so the
                                        // click that follows the popup's
                                        // press-dismissal closes rather than
                                        // reopens (zeron's note-press).
                                        // Capture phase: the button keeps
                                        // its press to itself.
                                        .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                                            this.recents_pressed_open = Some(this.recents_shown);
                                        }))
                                        .child(self.ghost_icon_button(
                                            "header-recent",
                                            Icons::Library,
                                            if self.recents_shown {
                                                "Hide library"
                                            } else {
                                                "Show library"
                                            },
                                            None,
                                            cx.listener(|this, _, _, cx| {
                                                this.toggle_recents(cx)
                                            }),
                                            self.recents_shown,
                                            &p,
                                            window,
                                            cx,
                                        )),
                                )
                            })
                            .child(self.ghost_icon_button(
                                "header-settings",
                                Icons::Settings,
                                "Settings",
                                Some(Box::new(OpenSettings)),
                                cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                                false,
                                &p,
                                window,
                                cx,
                            )),
                    ),
            )
            .children(right_controls)
    }

    /// The recents panel on the right, opened and closed through one
    /// gpui-motion spring: the column's width and the panel's fade share the
    /// same declaration, so an interruption mid-flight keeps its velocity.
    /// The recents card: zeron's session card, adapted.
    ///
    /// While the reading column clears it, the card docks at the window's
    /// right edge and stays until toggled — the column shifts left just
    /// enough to keep its clearance, and the reveal slides in from the right.
    /// Once clearing it would narrow the column, the card floats over the
    /// document instead: it drops in from just above, a press elsewhere
    /// dismisses it, and widening the window again converts it back to
    /// docked. Returns the card and the right room the body should reserve.
    fn render_recents(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, f32) {
        let paddings = window_paddings(window);
        let body_width =
            f32::from(window.viewport_size().width - paddings.left - paddings.right);
        let column = Palette::of(cx).content_width;
        let reserve = recents_reserve(body_width, column);
        let fits = reserve.is_some();
        // Widening the window past the fit transforms an open popup into the
        // docked sheet; narrowing hides a docked card (it returns on toggle).
        if fits && self.recents_overlay {
            self.recents_overlay = false;
            self.recents_open = true;
        }
        self.recents_fits = fits;
        let shown = self.has_library() && if fits {
            self.recents_open
        } else {
            self.recents_overlay
        };
        self.recents_shown = shown;

        let reduced = motion::reduced_motion(cx);
        // Docked slides in from the right; floating drops in from above.
        // Separate spatial (bounce 0.18) and effects (opacity, zero bounce).
        let spatial_declaration = if fits {
            Motion::new(MotionTarget::default().x(0.0))
                .initial(MotionTarget::default().x(RECENTS_CARD_INSET))
                .exit(MotionTarget::default().x(RECENTS_CARD_INSET))
        } else {
            Motion::new(MotionTarget::default().y(0.0))
                .initial(MotionTarget::default().y(-6.0))
                .exit(MotionTarget::default().y(-6.0))
        }
        .present(shown)
        .transition(motion::spatial());
        let effects_declaration = Motion::new(MotionTarget::default().opacity(1.0))
            .initial(MotionTarget::default().opacity(0.0))
            .exit(MotionTarget::default().opacity(0.0))
            .present(shown)
            .transition(motion::effects());
        let spatial_frame = self.recents_motion.sample(spatial_declaration, reduced);
        let effects_frame = self.recents_effects.sample(effects_declaration, reduced);
        if !effects_frame.is_mounted() && !spatial_frame.is_mounted() {
            return (None, 0.0);
        }
        let target_alpha = if shown { 1.0 } else { 0.0 };
        let target_x = if shown { 0.0 } else if fits { RECENTS_CARD_INSET } else { 0.0 };
        let target_y = if shown { 0.0 } else if fits { 0.0 } else { -6.0 };
        let raw_alpha = effects_frame.target().alpha();
        let raw_dx = spatial_frame.target().x_px();
        let raw_dy = spatial_frame.target().y_px();
        let effects_settled = (raw_alpha - target_alpha).abs() <= 0.01;
        let spatial_settled = (raw_dx - target_x).abs() < 0.5 && (raw_dy - target_y).abs() < 0.5;
        let reveal = if effects_settled { target_alpha } else { raw_alpha };
        let dx = if spatial_settled { target_x } else { raw_dx };
        let dy = if spatial_settled { target_y } else { raw_dy };
        if (!spatial_settled && motion::is_animating(spatial_frame, reduced))
            || (!effects_settled && motion::is_animating(effects_frame, reduced))
        {
            window.request_animation_frame();
            cx.notify();
        }
        let reserve_px = if fits {
            reserve.unwrap_or(0.0) * reveal
        } else {
            0.0
        };

        let p = Palette::of(cx).clone();
        let list = self.library_list(true, cx);
        let card = div()
            .id("recents-card")
            .absolute()
            .top(px(p.ui_f32(HEADER_HEIGHT) + 8.0 + dy))
            .right(px(RECENTS_CARD_INSET - dx))
            .bottom(px(RECENTS_CARD_INSET))
            .w(p.ui_px(RECENTS_CARD_WIDTH))
            .rounded(px(RADIUS_SHEET))
            .occlude()
            // Over the document it is a popup: a press elsewhere dismisses
            // it. Docked, it stays until toggled.
            .when(!fits, |card| {
                card.on_mouse_down_out(
                    cx.listener(|this, _, _, cx| this.close_recents_overlay(cx)),
                )
            })
            // Unclipped outer Liquid Glass backdrop so its drop shadow & rim render cleanly.
            .child(crate::liquid_glass::glass_menu_backdrop(
                RADIUS_SHEET,
                p.dark,
                reveal,
            ))
            .child(
                v_flex()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .rounded(px(RADIUS_SHEET))
                    .opacity(reveal)
                    .child(
                        h_flex()
                            .flex_none()
                            .h(p.ui_px(52.0))
                            // Balanced concentric inset inside RADIUS_SHEET matching Settings modal.
                            .pl(px(18.))
                            .pr(px(10.))
                            .pt(px(6.))
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(p.ui_px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child("Library"),
                            )
                            .child(self.ghost_icon_button(
                                "recents-close",
                                Icons::X,
                                "",
                                None,
                                cx.listener(|this, _, _, cx| this.toggle_recents(cx)),
                                false,
                                &p,
                                window,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .id("recents-scroll-area")
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .mt(px(2.))
                            .mb(px(8.))
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if this.recents_rail.set_list_hovered(*hovered) {
                                    cx.notify();
                                }
                            }))
                            .child(list)
                            .children(scrollbar::rail(self, "recents-scrollbar", &p, cx)),
                    ),
            );

        (Some(card.into_any_element()), reserve_px)
    }

    /// The toggle: show what the press did not find shown. Reading the
    /// pressed-open note keeps a click that follows the popup's
    /// press-dismissal from reopening the card.
    fn toggle_recents(&mut self, cx: &mut Context<Self>) {
        let show = !self
            .recents_pressed_open
            .take()
            .unwrap_or(self.recents_shown);
        if self.recents_fits {
            self.recents_open = show;
        } else {
            self.recents_overlay = show;
        }
        cx.notify();
    }

    /// Dismiss the card floating over the document; one docked stays put.
    fn close_recents_overlay(&mut self, cx: &mut Context<Self>) {
        if self.recents_overlay {
            self.recents_overlay = false;
            cx.notify();
        }
    }

    fn render_welcome(&self, progress: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx).clone();
        let top_bar = p.layout == Layout::TopBar;
        let show_actions = top_bar || !self.sidebar_open;
        let show_library = (top_bar && !self.recents_shown || !top_bar && !self.sidebar_open)
            && !self.library.is_empty();
        // Rise 8px into place while fading up; the margins give the space
        // back so the rest of the layout never moves.
        let d = 8. * (1. - progress);
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p(px(32.))
            .pb(px(56.))
            .child(
                v_flex()
                    .items_center()
                    .gap(px(30.))
                    .opacity(progress)
                    .mt(px(d))
                    .mb(px(-d))
                    .child(
                        v_flex()
                            .items_center()
                            .gap(px(16.))
                            .child(
                                div()
                                    .size(p.ui_px(64.))
                                    .rounded(p.ui_px(20.))
                                    .bg(p.primary_container)
                                    .border_1()
                                    .border_color(p.accent.opacity(0.22))
                                    .shadow(p.elevation_popover())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_none()
                                    .child(Icon::new(Icons::BookOpenText).size(p.ui_px(28.)).text_color(p.on_primary_container)),
                            )
                            .child(
                                v_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(p.ui_px(36.))
                                            .line_height(p.ui_px(40.))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(p.text)
                                            .child("markview"),
                                    )
                                    .child(
                                        div()
                                            .text_size(p.ui_px(14.5))
                                            .text_color(p.text_muted)
                                            .text_center()
                                            .child("Read Markdown cleanly. Edit it like a Notion page."),
                                    )
                                    .child(
                                        h_flex()
                                            .pt(px(8.))
                                            .gap(px(12.))
                                            .flex_wrap()
                                            .justify_center()
                                            .items_center()
                                            .text_size(p.ui_px(12.))
                                            .text_color(p.text_faint)
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .child(kbd_chip(if cfg!(target_os = "macos") { "⌘N" } else { "Ctrl+N" }, &p))
                                                    .child("New"),
                                            )
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .child(kbd_chip(if cfg!(target_os = "macos") { "⌘O" } else { "Ctrl+O" }, &p))
                                                    .child("Open"),
                                            )
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .child(kbd_chip(if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl+K" }, &p))
                                                    .child("Search"),
                                            )
                                            .child(div().text_color(p.text_faint).child("·"))
                                            .child("Drop a .md file anywhere"),
                                    ),
                            ),
                    )
                    .when(show_actions, |this| {
                        this.child(
                            h_flex()
                                .p(px(5.))
                                .gap(px(6.))
                                .items_center()
                                .rounded(px(RADIUS_PILL))
                                .bg(p.surface_card)
                                .when(top_bar, |this| {
                                    this.child(
                                        h_flex()
                                            .id("welcome-open")
                                            .h(p.ui_px(40.))
                                            .px(px(18.))
                                            .gap(px(8.))
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(RADIUS_PILL))
                                            .bg(p.accent)
                                            .text_color(p.on_accent)
                                            .text_size(p.ui_px(13.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .hover(|style| style.opacity(0.92))
                                            .active(|style| style.opacity(0.84))
                                            .child(Icon::new(Icons::FolderOpen).size(p.ui_px(16.)).text_color(p.on_accent))
                                            .child("Open Markdown file")
                                            .on_click(cx.listener(|this, _, window, cx| this.open_dialog(window, cx))),
                                    )
                                    .child(
                                        h_flex()
                                            .id("welcome-new")
                                            .h(p.ui_px(40.))
                                            .px(px(18.))
                                            .gap(px(8.))
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(RADIUS_PILL))
                                            .bg(p.primary_container)
                                            .text_color(p.on_primary_container)
                                            .text_size(p.ui_px(13.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .hover(|style| style.opacity(0.92))
                                            .active(|style| style.opacity(0.84))
                                            .child(Icon::new(Icons::FilePlus).size(p.ui_px(16.)).text_color(p.on_primary_container))
                                            .child("New file")
                                            .on_click(cx.listener(|this, _, window, cx| this.on_new(&NewFile, window, cx))),
                                    )
                                })
                                .when(!top_bar, |this| {
                                    this.child(
                                        h_flex()
                                            .id("welcome-new")
                                            .h(p.ui_px(40.))
                                            .px(px(18.))
                                            .gap(px(8.))
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(RADIUS_PILL))
                                            .bg(p.primary_container)
                                            .text_color(p.on_primary_container)
                                            .text_size(p.ui_px(13.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .hover(|style| style.opacity(0.92))
                                            .active(|style| style.opacity(0.84))
                                            .child(Icon::new(Icons::FilePlus).size(p.ui_px(16.)).text_color(p.on_primary_container))
                                            .child("New file")
                                            .on_click(cx.listener(|this, _, window, cx| this.on_new(&NewFile, window, cx))),
                                    )
                                    .child(
                                        h_flex()
                                            .id("welcome-open")
                                            .h(p.ui_px(40.))
                                            .px(px(18.))
                                            .gap(px(8.))
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(RADIUS_PILL))
                                            .bg(p.surface_raised)
                                            .text_color(p.text)
                                            .text_size(p.ui_px(13.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .hover(|style| style.opacity(0.92))
                                            .active(|style| style.opacity(0.84))
                                            .child(Icon::new(Icons::FolderOpen).size(p.ui_px(16.)).text_color(p.text))
                                            .child("Open")
                                            .on_click(cx.listener(|this, _, window, cx| this.open_dialog(window, cx))),
                                    )
                                }),
                        )
                    })
                    .when(show_library, |this| {
                        let hover = p.element_hover;
                        let pinned_paths: Vec<PathBuf> = self.pinned.clone();
                        let unpinned: Vec<PathBuf> = self
                            .library
                            .iter()
                            .filter(|p| !pinned_paths.contains(*p))
                            .cloned()
                            .collect();
                        let visible: Vec<PathBuf> = unpinned.iter().take(6).cloned().collect();
                        let count = visible.len();
                        let overflow = unpinned.len().saturating_sub(count);
                        let first_dir = visible.first().and_then(|path| path.parent()).map(short_dir);
                        let shared_dir = first_dir.filter(|dir| {
                            visible
                                .iter()
                                .all(|path| path.parent().map(short_dir).as_deref() == Some(dir.as_str()))
                        });
                        let show_row_dir = shared_dir.is_none();
                        this.when(!pinned_paths.is_empty(), |this| {
                            let pcount = pinned_paths.len();
                            this.child(
                                v_flex()
                                    .w(p.ui_px(460.))
                                    .max_w_full()
                                    .gap(px(3.))
                                    .child(
                                        h_flex()
                                            .px(px(14.))
                                            .pb(px(5.))
                                            .gap(px(6.))
                                            .items_center()
                                            .child(Icon::new(Icons::Pin).size(p.ui_px(11.5)).text_color(p.accent))
                                            .child(
                                                div()
                                                    .text_size(p.ui_px(12.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.text_faint)
                                                    .child("Pinned"),
                                            ),
                                    )
                                    .children(pinned_paths.into_iter().enumerate().map(|(i, path)| {
                                        let name = library_name(&path);
                                        let rel = mtime(&path).map(relative_time);
                                        let group = SharedString::from(format!("welcome-pinned-{i}"));
                                        let single = pcount == 1;
                                        let first = i == 0;
                                        let last = i == pcount - 1;
                                        h_flex()
                                            .id(("welcome-pinned", i))
                                            .group(group.clone())
                                            .h(p.ui_px(42.))
                                            .px(px(16.))
                                            .gap(px(12.))
                                            .when(single, |el| el.rounded(px(20.)))
                                            .when(!single && first, |el| {
                                                el.rounded_t(px(20.)).rounded_b(px(RADIUS_SEGMENT_INNER))
                                            })
                                            .when(!single && last, |el| {
                                                el.rounded_t(px(RADIUS_SEGMENT_INNER)).rounded_b(px(20.))
                                            })
                                            .when(!single && !first && !last, |el| {
                                                el.rounded(px(RADIUS_SEGMENT_INNER))
                                            })
                                            .bg(p.surface_card)
                                            .cursor_pointer()
                                            .hover(move |style| style.bg(hover))
                                            .child(Icon::new(Icons::Pin).size(p.ui_px(14.)).text_color(p.accent))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(p.ui_px(13.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(p.text)
                                                    .child(name),
                                            )
                                            .children(rel.map(|ts| {
                                                div()
                                                    .flex_none()
                                                    .text_size(p.ui_px(11.))
                                                    .text_color(p.text_faint)
                                                    .child(ts)
                                            }))
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .opacity(0.)
                                                    .group_hover(group, |style| style.opacity(1.))
                                                    .child(Icon::new(Icons::ChevronRight).size(p.ui_px(14.)).text_color(p.text_faint)),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_recent(path.clone(), window, cx)
                                            }))
                                    })),
                            )
                        })
                        .when(!visible.is_empty(), |this| {
                            this.child(
                                v_flex()
                                    .w(p.ui_px(460.))
                                    .max_w_full()
                                    .gap(px(3.))
                                    .child(
                                        h_flex()
                                            .px(px(14.))
                                            .pb(px(5.))
                                            .gap(px(8.))
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .text_size(p.ui_px(12.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.text_faint)
                                                    .child("Library"),
                                            ),
                                    )
                                    .children(visible.into_iter().enumerate().map(|(i, path)| {
                                        let name = library_name(&path);
                                        let dir = path.parent().map(short_dir).unwrap_or_default();
                                        let rel = mtime(&path).map(relative_time);
                                        let group = SharedString::from(format!("welcome-recent-{i}"));
                                        let single = count == 1;
                                        let first = i == 0;
                                        let last = i == count - 1;
                                        h_flex()
                                            .id(("recent", i))
                                            .group(group.clone())
                                            .h(p.ui_px(42.))
                                            .px(px(16.))
                                            .gap(px(12.))
                                            .when(single, |el| el.rounded(px(20.)))
                                            .when(!single && first, |el| {
                                                el.rounded_t(px(20.)).rounded_b(px(RADIUS_SEGMENT_INNER))
                                            })
                                            .when(!single && last, |el| {
                                                el.rounded_t(px(RADIUS_SEGMENT_INNER)).rounded_b(px(20.))
                                            })
                                            .when(!single && !first && !last, |el| {
                                                el.rounded(px(RADIUS_SEGMENT_INNER))
                                            })
                                            .bg(p.surface_card)
                                            .cursor_pointer()
                                            .hover(move |style| style.bg(hover))
                                            .child(Icon::new(Icons::FileText).size(p.ui_px(15.)).text_color(p.text_muted))
                                            .child(
                                                div()
                                                    .when(show_row_dir, |el| el.flex_none().max_w(px(200.)))
                                                    .when(!show_row_dir, |el| el.flex_1().min_w_0())
                                                    .truncate()
                                                    .text_size(p.ui_px(13.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(p.text)
                                                    .child(name),
                                            )
                                            .when(show_row_dir, |el| {
                                                el.child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_right()
                                                        .text_size(p.ui_px(12.))
                                                        .text_color(p.text_faint)
                                                        .child(dir),
                                                )
                                            })
                                            .children(rel.map(|ts| {
                                                div()
                                                    .flex_none()
                                                    .text_size(p.ui_px(11.))
                                                    .text_color(p.text_faint)
                                                    .child(ts)
                                            }))
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .opacity(0.)
                                                    .group_hover(group, |style| style.opacity(1.))
                                                    .child(Icon::new(Icons::ChevronRight).size(p.ui_px(14.)).text_color(p.text_faint)),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_recent(path.clone(), window, cx)
                                            }))
                                    }))
                                    .when(overflow > 0, |el| {
                                        let hover_more = p.element_hover;
                                        el.child(
                                            h_flex()
                                                .id("welcome-more-chip")
                                                .mt(px(4.))
                                                .px(px(12.))
                                                .py(px(4.))
                                                .gap(px(6.))
                                                .items_center()
                                                .self_start()
                                                .rounded(px(RADIUS_PILL))
                                                .text_size(p.ui_px(12.))
                                                .text_color(p.text_faint)
                                                .cursor_pointer()
                                                .hover(move |style| style.bg(hover_more).text_color(p.text))
                                                .child(Icon::new(Icons::Search).size(p.ui_px(12.)).text_color(p.text_faint))
                                                .child(format!("+{overflow} more"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.toggle_palette(window, cx)
                                                })),
                                        )
                                    }),
                            )
                        })
                    }),
            )
    }

    fn on_open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(window, cx);
    }

    fn on_new(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Next::New, window, cx);
    }

    fn on_save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        self.save(false, window, cx);
    }

    fn on_save_as(&mut self, _: &SaveAs, window: &mut Window, cx: &mut Context<Self>) {
        self.save(true, window, cx);
    }

    fn on_toggle_mode(&mut self, _: &ToggleMode, window: &mut Window, cx: &mut Context<Self>) {
        let mode = if self.mode == Mode::Edit { Mode::Preview } else { Mode::Edit };
        self.set_mode(mode, window, cx);
    }

    fn on_toggle_theme(&mut self, _: &ToggleTheme, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_theme(window, cx);
    }

    fn on_open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
    }

    fn on_close(&mut self, _: &CloseWindow, window: &mut Window, cx: &mut Context<Self>) {
        if self.should_close(window, cx) {
            window.remove_window();
        }
    }

    fn on_toggle_palette(&mut self, _: &TogglePalette, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_palette(window, cx);
    }

    pub(super) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.close_palette(window, cx);
            return;
        }
        self.refresh_outline();
        self.palette_open = true;
        self.palette_selected = 0;
        self.palette_query.clear();
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search files, drafts, headings, or actions…")
        });
        let sub = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => {
                    this.palette_query = input.read(cx).value().to_string();
                    this.palette_selected = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.activate_selected_palette_item(window, cx);
                }
                _ => {}
            }
        });
        input.focus_handle(cx).focus(window, cx);
        self.palette_input = Some(input);
        self.palette_input_sub = Some(sub);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.palette_open {
            return;
        }
        self.palette_open = false;
        self.palette_input = None;
        self.palette_input_sub = None;
        self.palette_query.clear();
        self.palette_selected = 0;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn palette_scroll_index(items: &[PaletteItem], selected: usize) -> usize {
        if selected == 0 {
            return 0;
        }
        let mut last_group: Option<&'static str> = None;
        let mut headers = 0usize;
        for (ix, item) in items.iter().enumerate() {
            if last_group != Some(item.group) {
                last_group = Some(item.group);
                headers += 1;
            }
            if ix == selected {
                return ix + headers;
            }
        }
        selected
    }

    fn on_palette_up(&mut self, _: &PaletteUp, _: &mut Window, cx: &mut Context<Self>) {
        if !self.palette_open {
            return;
        }
        if self.palette_selected > 0 {
            self.palette_selected -= 1;
            let items = self.palette_items(cx);
            self.palette_scroll
                .scroll_to_item(Self::palette_scroll_index(&items, self.palette_selected));
            cx.notify();
        }
    }

    fn on_palette_down(&mut self, _: &PaletteDown, _: &mut Window, cx: &mut Context<Self>) {
        if !self.palette_open {
            return;
        }
        let items = self.palette_items(cx);
        let count = items.len();
        if count > 0 && self.palette_selected + 1 < count {
            self.palette_selected += 1;
            self.palette_scroll
                .scroll_to_item(Self::palette_scroll_index(&items, self.palette_selected));
            cx.notify();
        }
    }

    fn on_palette_confirm(&mut self, _: &PaletteConfirm, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.activate_selected_palette_item(window, cx);
        }
    }

    fn on_palette_cancel(&mut self, _: &PaletteCancel, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(window, cx);
    }

    fn activate_selected_palette_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.palette_items(cx);
        let Some(item) = items.get(self.palette_selected).cloned() else {
            return;
        };
        self.close_palette(window, cx);
        match item.target {
            PaletteTarget::File(path) => self.show(Next::File(path), window, cx),
            PaletteTarget::Draft(id) => self.show(Next::Draft(id), window, cx),
            PaletteTarget::Heading(offset) => {
                if let Some(editor) = self.editor.clone() {
                    let text = self.doc.as_ref().map(|d| d.text.clone()).unwrap_or_default();
                    editor.update(cx, |editor, cx| {
                        editor.scroll_to_source(&text, offset, px(0.), window, cx);
                    });
                }
            }
            PaletteTarget::NewDraft => self.show(Next::New, window, cx),
            PaletteTarget::OpenFile => self.open_dialog(window, cx),
            PaletteTarget::ToggleMode => {
                let mode = if self.mode == Mode::Edit { Mode::Preview } else { Mode::Edit };
                self.set_mode(mode, window, cx);
            }
            PaletteTarget::OpenSettings => self.open_settings(window, cx),
            PaletteTarget::ToggleSidebar => {
                if Palette::of(cx).layout == Layout::Sidebar {
                    self.toggle_sidebar(cx);
                }
            }
        }
    }

    fn palette_items(&self, cx: &App) -> Vec<PaletteItem> {
        let q = self.palette_query.trim().to_ascii_lowercase();
        let mut files: Vec<(u8, bool, PaletteItem)> = Vec::new();
        let mut drafts: Vec<(u8, PaletteItem)> = Vec::new();
        let mut headings: Vec<(u8, PaletteItem)> = Vec::new();
        let mut actions_out: Vec<(u8, PaletteItem)> = Vec::new();

        // (a) Library files (pinned first on ties).
        for path in &self.pinned {
            let name = library_name(path);
            let dir = path.parent().map(short_dir).unwrap_or_default();
            if let Some((score, highlights)) = palette_match(&name, &q) {
                files.push((
                    score,
                    true,
                    PaletteItem {
                        group: "Files",
                        icon: Icons::Pin,
                        label: name,
                        detail: None,
                        highlights,
                        target: PaletteTarget::File(path.clone()),
                    },
                ));
            } else if palette_match(&dir, &q).is_some() {
                files.push((
                    4,
                    true,
                    PaletteItem {
                        group: "Files",
                        icon: Icons::Pin,
                        label: name,
                        detail: Some(dir),
                        highlights: Vec::new(),
                        target: PaletteTarget::File(path.clone()),
                    },
                ));
            }
        }
        for path in &self.library {
            if self.pinned.contains(path) {
                continue;
            }
            let name = library_name(path);
            let dir = path.parent().map(short_dir).unwrap_or_default();
            if let Some((score, highlights)) = palette_match(&name, &q) {
                files.push((
                    score,
                    false,
                    PaletteItem {
                        group: "Files",
                        icon: Icons::FileText,
                        label: name,
                        detail: None,
                        highlights,
                        target: PaletteTarget::File(path.clone()),
                    },
                ));
            } else if palette_match(&dir, &q).is_some() {
                files.push((
                    4,
                    false,
                    PaletteItem {
                        group: "Files",
                        icon: Icons::FileText,
                        label: name,
                        detail: Some(dir),
                        highlights: Vec::new(),
                        target: PaletteTarget::File(path.clone()),
                    },
                ));
            }
        }
        if !q.is_empty() {
            files.sort_by_key(|(score, pinned, _)| (*score, !*pinned));
        }

        // (b) Drafts.
        for d in &self.drafts {
            if let Some((score, highlights)) = palette_match(&d.title, &q) {
                drafts.push((
                    score,
                    PaletteItem {
                        group: "Drafts",
                        icon: Icons::FilePen,
                        label: d.title.clone(),
                        detail: Some(relative_time(d.modified)),
                        highlights,
                        target: PaletteTarget::Draft(d.id.clone()),
                    },
                ));
            }
        }
        if !q.is_empty() {
            drafts.sort_by_key(|(score, _)| *score);
        }

        // (c) Active document outline headings.
        if self.doc.is_some() {
            for h in &self.outline {
                if let Some((score, highlights)) = palette_match(&h.text, &q) {
                    headings.push((
                        score,
                        PaletteItem {
                            group: "Outline",
                            icon: Icons::Hash,
                            label: h.text.clone(),
                            detail: Some(format!("H{}", h.level)),
                            highlights,
                            target: PaletteTarget::Heading(h.start),
                        },
                    ));
                }
            }
            if !q.is_empty() {
                headings.sort_by_key(|(score, _)| *score);
            }
        }

        // (d) Quick actions.
        let actions: [(&str, Icons, Option<&str>, PaletteTarget); 5] = [
            ("New Draft", Icons::FilePlus, Some("Ctrl+N"), PaletteTarget::NewDraft),
            ("Open File…", Icons::FolderOpen, Some("Ctrl+O"), PaletteTarget::OpenFile),
            (
                if self.mode == Mode::Edit { "Switch to Preview" } else { "Switch to Edit" },
                if self.mode == Mode::Edit { Icons::Eye } else { Icons::Pencil },
                Some("Ctrl+E"),
                PaletteTarget::ToggleMode,
            ),
            ("Appearance Settings…", Icons::Settings, Some("Ctrl+,"), PaletteTarget::OpenSettings),
            ("Toggle Sidebar", Icons::PanelLeft, Some("Ctrl+\\"), PaletteTarget::ToggleSidebar),
        ];
        let is_sidebar = Palette::of(cx).layout == Layout::Sidebar;
        for (label, icon, hint, target) in actions {
            if matches!(target, PaletteTarget::ToggleSidebar) && !is_sidebar {
                continue;
            }
            if let Some((score, highlights)) = palette_match(label, &q) {
                actions_out.push((
                    score,
                    PaletteItem {
                        group: "Actions",
                        icon,
                        label: label.to_string(),
                        detail: hint.map(str::to_string),
                        highlights,
                        target,
                    },
                ));
            }
        }
        if !q.is_empty() {
            actions_out.sort_by_key(|(score, _)| *score);
        }

        let mut items = Vec::with_capacity(files.len() + drafts.len() + headings.len() + actions_out.len());
        items.extend(files.into_iter().map(|(_, _, item)| item));
        items.extend(drafts.into_iter().map(|(_, item)| item));
        items.extend(headings.into_iter().map(|(_, item)| item));
        items.extend(actions_out.into_iter().map(|(_, item)| item));
        items
    }

    fn render_palette(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.palette_open {
            return None;
        }
        let input = self.palette_input.as_ref()?.clone();
        let p = Palette::of(cx).clone();
        let corners = gpui_kit::component::window_inner_corner_radii(window);
        let items = self.palette_items(cx);
        let selected = self.palette_selected.min(items.len().saturating_sub(1));
        self.palette_selected = selected;

        let active_path = self.doc.as_ref().and_then(|d| d.path.as_deref());
        let mut last_group: Option<&'static str> = None;
        let mut rows: Vec<AnyElement> = Vec::new();
        for (ix, item) in items.iter().enumerate() {
            if last_group != Some(item.group) {
                last_group = Some(item.group);
                rows.push(
                    div()
                        .flex_none()
                        .px(px(12.))
                        .pt(px(if ix == 0 { 4. } else { 10. }))
                        .pb(px(3.))
                        .text_size(p.ui_px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_faint)
                        .child(item.group)
                        .into_any_element(),
                );
            }
            let is_selected = ix == selected;
            let is_open_doc = match &item.target {
                PaletteTarget::File(path) => active_path == Some(path.as_path()),
                _ => false,
            };
            let hover_bg = if p.dark { hsla(0.0, 0.0, 1.0, 0.07) } else { hsla(0.0, 0.0, 0.0, 0.055) };
            let selected_bg = p.secondary_container;
            let base_color = p.text;
            let base_weight = if is_selected { FontWeight::MEDIUM } else { FontWeight::NORMAL };
            let label_el = highlighted_label(&item.label, &item.highlights, base_color, base_weight, &p);
            let is_action = item.group == "Actions";
            rows.push(
                h_flex()
                    .id(("palette-item", ix))
                    .flex_none()
                    .h(p.ui_px(38.))
                    .px(px(12.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(RADIUS_CONTROL))
                    .cursor_pointer()
                    .when(is_selected, |el| el.bg(selected_bg))
                    .when(!is_selected, |el| el.hover(move |style| style.bg(hover_bg)))
                    .child(
                        Icon::new(item.icon)
                            .flex_none()
                            .size(p.ui_px(15.))
                            .text_color(if is_selected { p.text } else { p.text_muted }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(p.ui_px(13.))
                            .text_color(base_color)
                            .when(is_selected, |el| el.font_weight(FontWeight::MEDIUM))
                            .child(label_el),
                    )
                    .when(is_open_doc, |el| {
                        el.child(
                            div()
                                .flex_none()
                                .px(px(7.))
                                .py(px(1.5))
                                .rounded(px(RADIUS_PILL))
                                .bg(p.ink(if p.dark { 0.08 } else { 0.06 }))
                                .text_size(p.ui_px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_muted)
                                .child("Open"),
                        )
                    })
                    .children(item.detail.clone().map(|detail| {
                        if is_action {
                            kbd_chip(detail, &p).into_any_element()
                        } else {
                            div()
                                .flex_none()
                                .text_size(p.ui_px(11.))
                                .text_color(p.text_faint)
                                .child(detail)
                                .into_any_element()
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.palette_selected = ix;
                        this.activate_selected_palette_item(window, cx);
                    }))
                    .into_any_element(),
            );
        }

        if rows.is_empty() {
            rows.push(
                div()
                    .flex_none()
                    .py(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(p.ui_px(13.))
                    .text_color(p.text_faint)
                    .child("No matching files, headings, or actions")
                    .into_any_element(),
            );
        }

        Some(
            div()
                .id("command-palette-scrim")
                .key_context("CommandPalette")
                .track_focus(&self.palette_focus)
                .on_action(cx.listener(Self::on_palette_up))
                .on_action(cx.listener(Self::on_palette_down))
                .on_action(cx.listener(Self::on_palette_confirm))
                .on_action(cx.listener(Self::on_palette_cancel))
                .absolute()
                .inset_0()
                .occlude()
                .rounded_tl(corners.top_left)
                .rounded_tr(corners.top_right)
                .rounded_bl(corners.bottom_left)
                .rounded_br(corners.bottom_right)
                .bg(hsla(0.0, 0.0, 0.0, if p.dark { 0.50 } else { 0.22 }))
                .flex()
                .items_start()
                .justify_center()
                .pt(px(88.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
                )
                .child(
                    div()
                        .id("command-palette")
                        .relative()
                        .w(p.ui_px(560.))
                        .max_h(p.ui_px(460.))
                        .max_w_full()
                        .rounded(px(RADIUS_DIALOG))
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(crate::liquid_glass::glass_menu_backdrop(RADIUS_DIALOG, p.dark, 1.0))
                        .child(
                            v_flex()
                                .size_full()
                                .max_h(p.ui_px(460.))
                                .overflow_hidden()
                                .rounded(px(RADIUS_DIALOG))
                                .child(
                                    h_flex()
                                        .flex_none()
                                        .h(p.ui_px(56.))
                                        .px(px(16.))
                                        .gap(px(10.))
                                        .items_center()
                                        .border_b_1()
                                        .border_color(p.ink(if p.dark { 0.10 } else { 0.10 }))
                                        .child(Icon::new(Icons::Search).flex_none().size(p.ui_px(17.)).text_color(p.text_muted))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(Input::new(&input).appearance(false).text_size(p.ui_px(15.))),
                                        )
                                        .child(
                                            div()
                                                .id("palette-esc")
                                                .flex_none()
                                                .cursor_pointer()
                                                .rounded(px(5.0))
                                                .hover({
                                                    let hover = p.element_hover;
                                                    move |style| style.bg(hover)
                                                })
                                                .active(|style| style.opacity(0.8))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.close_palette(window, cx);
                                                }))
                                                .child(kbd_chip("Esc", &p)),
                                        ),
                                )
                                .child({
                                    let palette_rail = self.render_palette_scrollbar(&p, cx);
                                    div()
                                        .id("command-palette-scroll-area")
                                        .relative()
                                        .flex_1()
                                        .min_h_0()
                                        .max_h(p.ui_px(404.))
                                        .overflow_hidden()
                                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                            if this.palette_rail.set_list_hovered(*hovered) {
                                                cx.notify();
                                            }
                                        }))
                                        .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                                            this.palette_rail.note_scroll(&this.palette_scroll);
                                            let scroll_y = f32::from(this.palette_scroll.offset().y);
                                            let max_scroll = f32::from(this.palette_scroll.max_offset().y);
                                            let top_alpha = (-scroll_y / 16.0).clamp(0.0, 1.0);
                                            let bottom_alpha = ((max_scroll + scroll_y) / 16.0).clamp(0.0, 1.0);
                                            let bucket = (
                                                (top_alpha * 10.0).round() as u8,
                                                (bottom_alpha * 10.0).round() as u8,
                                            );
                                            if bucket != this.palette_fade_bucket {
                                                this.palette_fade_bucket = bucket;
                                                cx.notify();
                                            }
                                        }))
                                        .child(
                                            v_flex()
                                                .id("command-palette-list")
                                                .track_scroll(&self.palette_scroll)
                                                .size_full()
                                                .max_h(px(404.))
                                                .overflow_y_scroll()
                                                .p(px(8.))
                                                .pb(px(12.))
                                                .gap(px(1.))
                                                .children(rows),
                                        )
                                        .children(palette_rail.map(|rail| {
                                            div()
                                                .absolute()
                                                .top(px(4.0))
                                                .bottom(px(4.0))
                                                .right(px(4.0))
                                                .w(px(scrollbar::HIT_WIDTH))
                                                .child(rail)
                                        }))
                                }),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Floating scrollbar rail for the command palette list, mirroring
    /// `scrollbar::rail` in `appearance.rs` and `recents_rail` on `Workspace`.
    fn render_palette_scrollbar(&mut self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.palette_rail.note_scroll(&self.palette_scroll);
        let metrics = scrollbar::Metrics::from_handle(&self.palette_scroll)?;
        scrollbar::schedule_hide(&mut self.palette_rail, cx);
        let strip = self.palette_rail.render_strip(p, metrics)?;
        Some(
            strip
                .id("palette-scrollbar")
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if this.palette_rail.set_bar_hovered(*hovered) {
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                        let Some(metrics) = scrollbar::Metrics::from_handle(&this.palette_scroll)
                        else {
                            return;
                        };
                        let track_top = this.palette_scroll.bounds().top();
                        this.palette_rail
                            .begin_press(&metrics, track_top, event.position.y);
                        if let Some(fraction) =
                            this.palette_rail
                                .drag_target(&metrics, track_top, event.position.y)
                        {
                            let offset = this.palette_scroll.offset();
                            this.palette_scroll
                                .set_offset(Point::new(offset.x, px(-fraction * metrics.max_scroll)));
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_drag(scrollbar::ScrollbarDrag, |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.new(|_| scrollbar::ScrollbarDragGhost)
                })
                .on_drag_move(cx.listener(
                    |this, event: &DragMoveEvent<scrollbar::ScrollbarDrag>, _, cx| {
                        let Some(metrics) = scrollbar::Metrics::from_handle(&this.palette_scroll)
                        else {
                            return;
                        };
                        let track_top = this.palette_scroll.bounds().top();
                        if let Some(fraction) =
                            this.palette_rail
                                .drag_target(&metrics, track_top, event.event.position.y)
                        {
                            let offset = this.palette_scroll.offset();
                            this.palette_scroll
                                .set_offset(Point::new(offset.x, px(-fraction * metrics.max_scroll)));
                            cx.notify();
                        }
                    },
                ))
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, cx| {
                        this.palette_rail.end_press();
                        cx.notify();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, cx| {
                        this.palette_rail.end_press();
                        cx.notify();
                    }),
                )
                .into_any_element(),
        )
    }

    fn render_drop_overlay(&self, corners: Corners<Pixels>, p: &Palette) -> Option<AnyElement> {
        if !self.external_drag_over {
            return None;
        }
        Some(
            div()
                .id("external-drop-overlay")
                .absolute()
                .inset_0()
                .rounded_tl(corners.top_left)
                .rounded_tr(corners.top_right)
                .rounded_bl(corners.bottom_left)
                .rounded_br(corners.bottom_right)
                .p(px(20.))
                .bg(p.bg.opacity(0.82))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    v_flex()
                        .size_full()
                        .rounded(px(RADIUS_SHEET))
                        .border_2()
                        .border_dashed()
                        .border_color(p.accent)
                        .bg(p.accent.opacity(if p.dark { 0.08 } else { 0.05 }))
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .child(Icon::new(Icons::FilePlus).size(px(30.)).text_color(p.accent))
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child("Drop Markdown file to open"),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[derive(Clone)]
enum PaletteTarget {
    File(PathBuf),
    Draft(String),
    Heading(usize),
    NewDraft,
    OpenFile,
    ToggleMode,
    OpenSettings,
    ToggleSidebar,
}

#[derive(Clone)]
struct PaletteItem {
    group: &'static str,
    icon: Icons,
    label: String,
    detail: Option<String>,
    highlights: Vec<std::ops::Range<usize>>,
    target: PaletteTarget,
}

/// Match `query` (already trimmed and ASCII-lowercased) against `text`.
/// Returns `(rank, byte_ranges)` where lower rank is stronger:
/// 0 = exact, 1 = prefix, 2 = substring, 3 = subsequence.
fn palette_match(text: &str, query: &str) -> Option<(u8, Vec<std::ops::Range<usize>>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let text_chars: Vec<(usize, char)> = text
        .char_indices()
        .map(|(i, c)| (i, c.to_ascii_lowercase()))
        .collect();
    let q_chars: Vec<char> = query.chars().collect();
    let q_len = q_chars.len();
    if q_len == 0 {
        return Some((0, Vec::new()));
    }

    // Exact or prefix match.
    if text_chars.len() >= q_len
        && text_chars[..q_len].iter().zip(&q_chars).all(|((_, tc), qc)| tc == qc)
    {
        let end = if q_len < text_chars.len() {
            text_chars[q_len].0
        } else {
            text.len()
        };
        let rank = if text_chars.len() == q_len { 0 } else { 1 };
        return Some((rank, vec![0..end]));
    }

    // Contiguous substring match.
    if text_chars.len() > q_len {
        for start in 1..=(text_chars.len() - q_len) {
            if text_chars[start..start + q_len]
                .iter()
                .zip(&q_chars)
                .all(|((_, tc), qc)| tc == qc)
            {
                let start_b = text_chars[start].0;
                let end_b = if start + q_len < text_chars.len() {
                    text_chars[start + q_len].0
                } else {
                    text.len()
                };
                return Some((2, vec![start_b..end_b]));
            }
        }
    }

    // Subsequence fuzzy match (merges adjacent matched bytes into spans).
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut qi = 0usize;
    for (idx, &(byte_start, tc)) in text_chars.iter().enumerate() {
        if qi < q_len && tc == q_chars[qi] {
            let byte_end = if idx + 1 < text_chars.len() {
                text_chars[idx + 1].0
            } else {
                text.len()
            };
            if let Some(last) = ranges.last_mut()
                && last.end == byte_start
            {
                last.end = byte_end;
            } else {
                ranges.push(byte_start..byte_end);
            }
            qi += 1;
        }
    }
    if qi == q_len {
        Some((3, ranges))
    } else {
        None
    }
}

fn highlighted_label(
    label: &str,
    highlights: &[std::ops::Range<usize>],
    base_color: Hsla,
    base_weight: FontWeight,
    p: &Palette,
) -> StyledText {
    let base_font = Font { family: p.font_sans.clone(), weight: base_weight, ..Font::default() };
    let match_font = Font { family: p.font_sans.clone(), weight: FontWeight::SEMIBOLD, ..Font::default() };
    let mut runs = Vec::new();
    let mut cursor = 0usize;
    for range in highlights {
        if range.start < cursor || range.end > label.len() || range.start >= range.end {
            continue;
        }
        if range.start > cursor {
            runs.push(TextRun {
                len: range.start - cursor,
                font: base_font.clone(),
                color: base_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        runs.push(TextRun {
            len: range.end - range.start,
            font: match_font.clone(),
            color: p.accent,
            background_color: None,
            underline: None,
            strikethrough: None,
        });
        cursor = range.end;
    }
    if cursor < label.len() {
        runs.push(TextRun {
            len: label.len() - cursor,
            font: base_font,
            color: base_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    StyledText::new(label.to_string()).with_runs(runs)
}

impl Workspace {
    /// A strip under the header for what needs the reader until it is
    /// dealt with: changes that can't be kept, a file another program
    /// changed under the edits, a file deleted while open, a read-only file.
    fn render_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let doc = self.doc.as_ref()?;
        let p = Palette::of(cx).clone();
        let name = doc.name();
        let button = |id: &'static str, label: &'static str| Button::new(id).small().outline().label(label);
        // The tone follows the toasts' (same icons, same colours): changes
        // at risk are an error, a file that moved under the edits a warning,
        // a read-only file a note.
        let (icon, tone) = if self.keep_error.is_some() {
            (gpui_kit::component::IconName::CircleX, p.danger)
        } else if doc.missing || doc.conflict {
            (gpui_kit::component::IconName::TriangleAlert, p.warning)
        } else {
            (gpui_kit::component::IconName::Info, p.accent)
        };
        let (message, actions): (String, Vec<AnyElement>) = if let Some(err) = &self.keep_error {
            (
                format!("Your unsaved changes can't be kept ({err}). Save them to be safe."),
                vec![
                    button("banner-save-as", "Save as…")
                        .on_click(cx.listener(|this, _, window, cx| this.save(true, window, cx)))
                        .into_any_element(),
                ],
            )
        } else if doc.missing {
            (
                format!("{name} was deleted or moved. Saving writes it again."),
                vec![
                    button("banner-save-as", "Save as…")
                        .on_click(cx.listener(|this, _, window, cx| this.save(true, window, cx)))
                        .into_any_element(),
                    button("banner-close", "Close file")
                        .on_click(cx.listener(|this, _, window, cx| this.close_doc(window, cx)))
                        .into_any_element(),
                ],
            )
        } else if doc.conflict {
            let path = doc.path.clone()?;
            (
                format!("{name} changed on disk while you were editing it. Saving will ask before replacing it."),
                vec![
                    button("banner-save-as", "Save as…")
                        .on_click(cx.listener(|this, _, window, cx| this.save(true, window, cx)))
                        .into_any_element(),
                    button("banner-reload", "Use the file on disk…")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.confirm_discard_changes(path.clone(), window, cx)
                        }))
                        .into_any_element(),
                ],
            )
        } else if doc.read_only {
            ("This file isn't UTF-8 text, so markview shows it read-only and never writes to it.".into(), Vec::new())
        } else {
            return None;
        };
        Some(
            h_flex()
                .id("doc-banner")
                .occlude()
                .flex_none()
                .w_full()
                .min_h(px(40.))
                .pl(px(14.))
                .pr(px(8.))
                .py(px(6.))
                .gap(px(10.))
                .items_center()
                .bg(tone.opacity(if p.dark { 0.14 } else { 0.08 }))
                .border_b_1()
                .border_color(tone.opacity(if p.dark { 0.28 } else { 0.18 }))
                .text_size(px(12.5))
                .text_color(p.text)
                .child(Icon::new(icon).size(px(15.)).text_color(tone))
                .child(div().flex_1().min_w_0().child(message))
                .children(actions)
                .into_any_element(),
        )
    }
}

/// zeron's `session_card_reserve`: the room the body holds free on its right
/// so the centered reading column clears the docked card — none while the
/// column already clears it, else just enough to shift it left. `None` once
/// that would narrow the column below its configured width: the card no
/// longer fits beside it.
fn recents_reserve(main: f32, column: f32) -> Option<f32> {
    let card_left = main - RECENTS_CARD_WIDTH - RECENTS_CARD_INSET;
    let reserve = (main + column - 2.0 * (card_left - RECENTS_CARD_GAP)).max(0.0);
    (main - reserve - PREVIEW_GUTTER >= column - 0.5).then_some(reserve)
}

/// The per-side inset of the window's content from its bounds: zero under
/// server-side decorations, the client frame's shadow margin under
/// client-side ones (gpui-kit keeps this private; this mirrors it).
fn window_paddings(window: &Window) -> gpui_kit::Edges<Pixels> {
    let shadow = window.client_inset().unwrap_or(px(20.0));
    match window.window_decorations() {
        gpui_kit::Decorations::Server => gpui_kit::Edges::all(px(0.0)),
        gpui_kit::Decorations::Client { tiling } => {
            let mut edges = gpui_kit::Edges::all(shadow);
            if tiling.top {
                edges.top = px(0.0);
            }
            if tiling.bottom {
                edges.bottom = px(0.0);
            }
            if tiling.left {
                edges.left = px(0.0);
            }
            if tiling.right {
                edges.right = px(0.0);
            }
            edges
        }
    }
}

/// Where a link in a document leads.
#[derive(Debug, PartialEq)]
enum Link {
    /// http, https or mailto: the browser or mail app.
    Web,
    /// A Markdown file: opens in markview.
    Markdown(PathBuf),
    /// A folder, a picture or a document: its default app is safe.
    Open(PathBuf),
    /// Another local file, possibly a program: never opened directly.
    Ask(PathBuf),
    Missing(PathBuf),
    /// Any other scheme (ssh:, vscode:, javascript:, custom handlers).
    Ignored,
    /// A place in this document; the view handles it.
    None,
}

/// File types whose default app only shows them.
const SAFE_EXTENSIONS: [&str; 16] = [
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "pdf", "txt", "csv", "tsv", "json", "log", "mp4", "webm",
];

fn has_scheme(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else { return false };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn link_target(url: &str, base: Option<&Path>) -> Link {
    use std::os::unix::ffi::OsStringExt as _;
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:") {
        return Link::Web;
    }
    if url.starts_with('#') || url.is_empty() {
        return Link::None;
    }
    let local = if lower.starts_with("file://") {
        let rest = &url["file://".len()..];
        rest.strip_prefix("localhost").unwrap_or(rest)
    } else if has_scheme(url) {
        return Link::Ignored;
    } else {
        url
    };
    // `notes%20v2.md?plain=1#usage` is the file `notes v2.md`.
    let target = local.split(['?', '#']).next().unwrap_or(local);
    let path = PathBuf::from(std::ffi::OsString::from_vec(crate::percent_decode(target.as_bytes())));
    let full = match base {
        Some(base) if path.is_relative() => base.join(&path),
        _ => path,
    };
    let Ok(meta) = std::fs::metadata(&full) else { return Link::Missing(full) };
    if meta.is_dir() {
        return Link::Open(full);
    }
    if is_markdown(&full) {
        return Link::Markdown(full);
    }
    let safe = full
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SAFE_EXTENSIONS.iter().any(|s| e.eq_ignore_ascii_case(s)));
    if safe { Link::Open(full) } else { Link::Ask(full) }
}


/// Concise parent directory for Library rows: the last 1–2 path segments
/// (with the home folder shortened to `~`).
fn short_dir(dir: &Path) -> String {
    let display = dir.display().to_string();
    let rel = match dirs::home_dir() {
        Some(home) => {
            let home_str = home.to_string_lossy();
            if display == *home_str {
                return "~".to_string();
            }
            display
                .strip_prefix(&*home_str)
                .map(|s| s.trim_start_matches(['/', '\\']))
        }
        None => None,
    };
    let source = rel.unwrap_or(&display);
    let segments: Vec<&str> = source
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .collect();
    if segments.is_empty() {
        return if rel.is_some() { "~".to_string() } else { display };
    }
    let take = segments.len().min(2);
    let tail = segments[segments.len() - take..].join("/");
    if rel.is_some() && segments.len() == 1 {
        format!("~/{tail}")
    } else {
        tail
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::frame_stats::tick();
        let p = Palette::of(cx).clone();
        let corners = gpui_kit::component::window_inner_corner_radii(window);
        let sidebar_layout = p.layout == Layout::Sidebar;
        let paddings = window_paddings(window);
        let content_width = (window.viewport_size().width - paddings.left - paddings.right).max(px(0.));
        // The sidebar lists recent files itself; the card is the top bar's.
        // Sampled before `render_welcome` so `self.recents_shown` is current
        // on the very first frame when toggling the right-side Library panel.
        let (recents, reserve) = if sidebar_layout {
            (None, 0.0)
        } else {
            self.render_recents(window, cx)
        };
        let body: AnyElement = match (&self.doc, &self.editor) {
            // markview: a cached view. The workspace redraws on its own for
            // the library card, the header, the dialog scrim and the sidebar;
            // when the document has not changed and sits where it sat, GPUI
            // reuses its last frame instead of laying all of it out again.
            (Some(_), Some(editor)) => div()
                .size_full()
                .child(editor.clone().cached(StyleRefinement::default().size_full()))
                .into_any_element(),
            _ => {
                // The welcome screen settles in smoothly on launch.
                let since = *self.welcome_since.get_or_insert_with(std::time::Instant::now);
                let elapsed = since.elapsed().as_secs_f32();
                let progress = welcome_progress(elapsed, p.reduce_motion);
                if elapsed < WELCOME_RISE && !p.reduce_motion && (1.0 - progress).abs() > 0.01 {
                    window.request_animation_frame();
                    cx.notify();
                }
                self.render_welcome(progress, cx).into_any_element()
            }
        };
        if self.doc.is_some() {
            self.welcome_since = None;
        }
        let sidebar_frame = sidebar_layout.then(|| self.sample_sidebar(content_width, window, cx));
        let (docked_sidebar, overlay_sidebar) = match sidebar_frame {
            Some(frame) => {
                let panel = self.render_sidebar(frame, window, cx);
                if frame.overlay { (None, panel) } else { (panel, None) }
            }
            None => {
                self.sidebar_animating = false;
                (None, None)
            }
        };
        let body_width = (content_width - px(sidebar_frame.map_or(0.0, |f| f.docked_width))).max(px(0.));
        // markview: while the sidebar springs open or shut, the document is
        // laid out at the width it ends at, centred in the room it has now
        // and clipped to it. Following the room frame by frame rewrapped and
        // re-shaped every line in view on every frame; this way the text
        // wraps once, when the spring starts, and only slides after that.
        let body = if sidebar_layout && self.sidebar_animating && self.editor.is_some() {
            let settled = (content_width - px(sidebar_frame.map_or(0.0, |f| f.settled_docked_width))).max(px(0.));
            div()
                .size_full()
                .flex()
                .justify_center()
                .overflow_hidden()
                .child(div().flex_none().h_full().w(settled).child(body))
                .into_any_element()
        } else {
            body
        };
        self.refresh_outline();
        let margin = (f32::from(body_width) - reserve - p.content_width) / 2.0;
        let rail_visible = self.doc.is_some()
            && !self.outline.is_empty()
            && margin >= outline::RAIL_ROOM + outline::RAIL_INSET;
        let active = if rail_visible { self.active_outline_entry(cx) } else { None };
        let entries_changed = self.outline_rev != self.last_synced_outline_rev;
        let entries_snapshot = entries_changed.then(|| self.outline.clone());
        if entries_changed {
            self.last_synced_outline_rev = self.outline_rev;
        }
        let rail_entity = self.outline_rail.clone();
        let outline_slice = entries_snapshot.as_deref().unwrap_or(&[]);
        let _ = rail_entity.update(cx, |rail, cx| {
            rail.sync(outline_slice, entries_changed, active, rail_visible, cx);
        });
        let rail = rail_visible.then(|| self.outline_rail.clone());
        // What covers the body's right edge, which wide tables stay clear
        // of: the outline rail in the sidebar layout, or the docked recents
        // card where it reaches past the body's reserve. A card on its way
        // out no longer counts: its spring takes a second or more to come
        // to rest after it has faded, and the tables would wait for that.
        let obstacle = if sidebar_layout {
            if rail_visible { outline::RAIL_RIGHT_EXTENT } else { 0.0 }
        } else if recents.is_some() && self.recents_fits && self.recents_shown {
            (p.ui_f32(RECENTS_CARD_WIDTH) + RECENTS_CARD_INSET + RECENTS_CARD_GAP - reserve).max(0.0)
        } else {
            0.0
        };
        // markview: the document is a cached view, and a view told of a
        // change while the window draws is not drawn again for it. The new
        // edge goes over once this frame is done, and draws the next.
        if let Some(editor) = self.editor.clone()
            && editor.read(cx).right_obstacle(cx) != obstacle
        {
            cx.defer(move |cx| editor.update(cx, |editor, cx| editor.set_right_obstacle(obstacle, cx)));
        }
        let header = match sidebar_frame {
            Some(frame) => self.render_sidebar_header(frame, content_width, window, cx).into_any_element(),
            None => self.render_header(window, cx).into_any_element(),
        };

        let reduced = motion::reduced_motion(cx);
        let entrance = self.body_motion.sample(motion::enter(0), reduced);
        let entrance_settled = entrance.target().y_px().abs() < 0.5
            && (entrance.target().alpha() - 1.0).abs() <= 0.01;
        let body = motion::apply_settle(div().size_full().min_w_0().overflow_hidden(), entrance).child(body);
        let dialog_present = window.has_active_dialog(cx);
        let scrim = self.scrim_motion.sample(
            Motion::new(MotionTarget::default().opacity(1.0))
                .initial(MotionTarget::default().opacity(0.0))
                .exit(MotionTarget::default().opacity(0.0))
                .present(dialog_present)
                .transition(motion::fade()),
            reduced,
        );
        let scrim_target = if dialog_present { 1.0 } else { 0.0 };
        let scrim_settled = (scrim.target().alpha() - scrim_target).abs() <= 0.01;
        if (!entrance_settled && motion::is_animating(entrance, reduced))
            || (!scrim_settled && motion::is_animating(scrim, reduced))
        {
            window.request_animation_frame();
            cx.notify();
        }

        let scroll_y = self
            .editor
            .as_ref()
            .map_or(0.0, |e| e.read(cx).scroll_offset_y());
        let _header_elev_t = (scroll_y / 28.0).clamp(0.0, 1.0);
        let drop_overlay = self.render_drop_overlay(corners, &p);
        let palette = self.render_palette(window, cx);
        let fixed_sidebar_toggle = (p.layout == Layout::Sidebar).then(|| {
            let tooltip = "";
            let entity = cx.entity().downgrade();
            let controls_on_left = cfg!(target_os = "linux")
                && p.window_controls_position == crate::theme::WindowControlsPosition::Left;
            let static_left_controls = if controls_on_left {
                sidebar::render_window_controls("fixed-top-left", window, &p)
            } else {
                None
            };
            let cluster_left = if static_left_controls.is_some() {
                px(12.0)
            } else {
                px(10.0)
            };
            h_flex()
                .id("fixed-sidebar-toggle")
                .absolute()
                .top_0()
                .left(cluster_left)
                .h(p.ui_px(HEADER_HEIGHT))
                .items_center()
                .gap(px(10.0))
                .occlude()
                .children(static_left_controls)
                .child(self.ghost_icon_button(
                    "fixed-sidebar-toggle-btn",
                    Icons::PanelLeft,
                    tooltip,
                    Some(Box::new(ToggleSidebar)),
                    move |_, _, cx| {
                        let _ = entity.update(cx, |this, cx| this.toggle_sidebar(cx));
                    },
                    false,
                    &p,
                    window,
                    cx,
                ))
                .into_any_element()
        });
        let left_corner_r = f32::from(corners.top_left).max(f32::from(corners.bottom_left));
        let main_rounds_left = docked_sidebar.is_none()
            || sidebar_frame.is_some_and(|frame| frame.docked_width < left_corner_r);

        h_flex()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_open))
            .on_action(cx.listener(Self::on_new))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_save_as))
            .on_action(cx.listener(Self::on_toggle_mode))
            .on_action(cx.listener(Self::on_toggle_theme))
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_close))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_toggle_palette))
            .children(self.render_recent_menu(p.dark))
            .children(self.render_drafts_menu(p.dark))
            .on_drag_move(cx.listener(|this, _: &DragMoveEvent<ExternalPaths>, _, cx| {
                if !this.external_drag_over {
                    this.external_drag_over = true;
                    cx.notify();
                }
                this.external_drag_clear = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    _ = this.update(cx, |this, cx| {
                        if this.external_drag_over {
                            this.external_drag_over = false;
                            cx.notify();
                        }
                    });
                });
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.external_drag_over = false;
                this.external_drag_clear = Task::ready(());
                // Markdown or plain text only: a picture or a program
                // dropped here is not a document to open.
                let text = |p: &&PathBuf| {
                    is_markdown(p) || p.extension().is_none_or(|e| e.eq_ignore_ascii_case("txt"))
                };
                match paths.paths().iter().find(text) {
                    Some(path) => this.show(Next::File(path.clone()), window, cx),
                    None if !paths.paths().is_empty() => {
                        window.push_notification(markview_markdown::toast::info("markview opens Markdown and text files"), cx)
                    }
                    None => {}
                }
                cx.notify();
            }))
            .size_full()
            .relative()
            .overflow_hidden()
            .rounded_tl(corners.top_left)
            .rounded_tr(corners.top_right)
            .rounded_bl(corners.bottom_left)
            .rounded_br(corners.bottom_right)
            .items_start()
            .bg(if main_rounds_left { p.bg } else { p.shell_bg })
            .text_color(p.text)
            .font_family(p.font_sans.clone())
            .children(docked_sidebar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .rounded_tr(corners.top_right)
                    .rounded_br(corners.bottom_right)
                    .when(main_rounds_left, |el| {
                        el.rounded_tl(corners.top_left)
                            .rounded_bl(corners.bottom_left)
                    })
                    .bg(p.bg)
                    // Full-height body host extends behind the floating topbar so
                    // scrolling content glides underneath and dissolves cleanly
                    // through the Apple-style soft top gradient fade.
                    .child(
                        div()
                            .id("body-host")
                            .size_full()
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .rounded_tr(corners.top_right)
                            .rounded_br(corners.bottom_right)
                            .when(main_rounds_left, |el| {
                                el.rounded_tl(corners.top_left)
                                    .rounded_bl(corners.bottom_left)
                            })
                            .relative()
                            .pr(px(reserve))
                            .pb(px(16.))
                            .child(body)
                            .children(rail),
                    )
                    // Apple ScrollEdgeEffectStyle.soft top fade using unzoid/liquid-glass
                    // ProgressiveBlur.tsx's exact 20% hold + 8-stop eased curve
                    // [1.0, 0.95, 0.82, 0.62, 0.38, 0.16, 0.04, 0.0] beneath the 44px header.
                    .child(
                        v_flex()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(px(108.0))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(24.0))
                                    .rounded_tr(corners.top_right)
                                    .when(main_rounds_left, |el| el.rounded_tl(corners.top_left))
                                    .bg(p.bg),
                            )
                            .child(div().w_full().h(px(12.0)).bg(linear_gradient(
                                180.0,
                                linear_color_stop(p.bg.opacity(1.0), 0.0),
                                linear_color_stop(p.bg.opacity(0.95), 1.0),
                            )))
                            .child(div().w_full().h(px(12.0)).bg(linear_gradient(
                                180.0,
                                linear_color_stop(p.bg.opacity(0.95), 0.0),
                                linear_color_stop(p.bg.opacity(0.82), 1.0),
                            )))
                            .child(div().w_full().h(px(12.0)).bg(linear_gradient(
                                180.0,
                                linear_color_stop(p.bg.opacity(0.82), 0.0),
                                linear_color_stop(p.bg.opacity(0.62), 1.0),
                            )))
                            .child(div().w_full().h(px(12.0)).bg(linear_gradient(
                                180.0,
                                linear_color_stop(p.bg.opacity(0.62), 0.0),
                                linear_color_stop(p.bg.opacity(0.38), 1.0),
                            )))
                            .child(div().w_full().h(px(12.0)).bg(linear_gradient(
                                180.0,
                                linear_color_stop(p.bg.opacity(0.38), 0.0),
                                linear_color_stop(p.bg.opacity(0.16), 1.0),
                            )))
                            .child(div().w_full().h(px(12.0)).bg(linear_gradient(
                                180.0,
                                linear_color_stop(p.bg.opacity(0.16), 0.0),
                                linear_color_stop(p.bg.opacity(0.04), 1.0),
                            )))
                            .child(div().w_full().h(px(12.0)).bg(linear_gradient(
                                180.0,
                                linear_color_stop(p.bg.opacity(0.04), 0.0),
                                linear_color_stop(p.bg.opacity(0.0), 1.0),
                            ))),
                    )
                    // Floating transparent header + optional banner right below it
                    .child(
                        v_flex()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .child(header)
                            .children(self.render_banner(cx)),
                    )
                    .children(recents),
            )
            .children(overlay_sidebar)
            .children(fixed_sidebar_toggle)
            .children(drop_overlay)
            .children(palette)
            // markview's own dialog scrim. gpui-kit's backdrop paints across
            // the whole window surface — which, under client-side
            // decorations, includes the shadow margin outside the visible
            // window — so its dialogs run `overlay(false)` and the dimming
            // comes from here, where it is clipped to the real content.
            .when(scrim.is_mounted(), |this| {
                let open = window.has_active_dialog(cx);
                this.child(
                    div()
                        .id("dialog-scrim")
                        .absolute()
                        .inset_0()
                        .rounded_tl(corners.top_left)
                        .rounded_tr(corners.top_right)
                        .rounded_bl(corners.bottom_left)
                        .rounded_br(corners.bottom_right)
                        .opacity(scrim.target().alpha())
                        .bg(hsla(
                            0.0,
                            0.0,
                            0.0,
                            if p.dark { 0.45 } else { 0.25 },
                        ))
                        // While it fades out, clicks go through.
                        .when(open, |scrim| {
                            scrim.occlude().on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.close_dialog(cx);
                                window.refresh();
                            })
                        }),
                )
            })
    }
}

/// The recents panel's floating scrollbar, over its tracked scroll handle.
impl scrollbar::ScrollRailHost for Workspace {
    fn rail_bar(&mut self) -> &mut ScrollbarState {
        &mut self.recents_rail
    }

    fn rail_scroll(&self) -> Option<ScrollHandle> {
        Some(self.recents_scroll.clone())
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui's prelude brings its own `test` attribute.
    use super::{Link, WriteGate, decode, link_target, with_md_extension};
    use std::path::PathBuf;

    #[test]
    fn links_open_only_what_is_safe() {
        let dir = std::env::temp_dir().join(format!("markview-links-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["my notes.md", "run.sh", "logo.png"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let base = Some(dir.as_path());
        assert_eq!(link_target("https://example.com", base), Link::Web);
        assert_eq!(link_target("MAILTO:a@b.c", base), Link::Web);
        assert_eq!(link_target("#usage", base), Link::None);
        assert_eq!(link_target("my%20notes.md?plain=1#usage", base), Link::Markdown(dir.join("my notes.md")));
        assert_eq!(link_target("run.sh", base), Link::Ask(dir.join("run.sh")));
        assert_eq!(link_target("logo.png", base), Link::Open(dir.join("logo.png")));
        assert_eq!(link_target("missing.md", base), Link::Missing(dir.join("missing.md")));
        assert_eq!(link_target("ssh://host", base), Link::Ignored);
        assert_eq!(link_target("javascript:alert(1)", base), Link::Ignored);
        let uri = format!("file://{}/my%20notes.md", dir.display());
        assert_eq!(link_target(&uri, None), Link::Markdown(dir.join("my notes.md")));
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_as_names_get_a_markdown_extension() {
        assert_eq!(with_md_extension("notes".into()), PathBuf::from("notes.md"));
        assert_eq!(with_md_extension("notes.v2".into()), PathBuf::from("notes.v2.md"));
        assert_eq!(with_md_extension("a.MD".into()), PathBuf::from("a.MD"));
        assert_eq!(with_md_extension("a.txt".into()), PathBuf::from("a.txt"));
    }

    #[test]
    fn a_closed_gate_refuses_later_writes() {
        let gate = WriteGate::default();
        let mut wrote = 0;
        gate.run(|| { wrote += 1; Ok(()) }).unwrap();
        gate.close();
        gate.run(|| { wrote += 1; Ok(()) }).unwrap();
        assert_eq!(wrote, 1);
    }

    #[test]
    fn non_utf8_files_are_flagged() {
        assert_eq!(decode(b"plain".to_vec()), ("plain".to_string(), false));
        assert!(decode(b"caf\xe9".to_vec()).1);
    }
}

/// How long the welcome screen takes to settle in.
const WELCOME_RISE: f32 = 0.38;

/// How far the welcome screen has settled, `elapsed` seconds after it came up
/// (eased out, 0 to 1).
fn welcome_progress(elapsed: f32, reduce: bool) -> f32 {
    if reduce {
        return 1.;
    }
    let t = (elapsed / WELCOME_RISE).clamp(0., 1.);
    1. - (1. - t).powi(3)
}
