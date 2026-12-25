//! Image grids: images side by side, saved as a Markdown table that holds
//! nothing but images, so GitHub and other viewers show a grid too.
//!
//! Any table whose cells are all images or empty opens as a grid, drawn
//! without the table's frame: images in equal columns with a small gap.
//! Edit mode adds the tools on top (add, replace, remove, drag to reorder,
//! the column count); Preview draws the same grid without them.
//!
//! The images flow left to right, row by row, `columns` to a row. A grid
//! nobody edited is written back byte for byte, like any other block.

use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use pulldown_cmark::{Event, Tag, TagEnd};

use crate::editor::block::{
    BlockAttrs, BlockCaps, BlockContent, BlockContext, BlockId, BlockLayout, BlockSpec, SlashItem,
};
use crate::editor::history::Step;
use crate::editor::view::Caret;
use crate::editor::{EditorTheme, NotionEditor};

use super::markdown::kinds;

/// The images, in order: `src` and `alt` split by U+001F, images by U+001E.
const IMAGES: &str = "images";
/// How many images sit in a row.
const COLUMNS: &str = "imageColumns";
/// The folder relative image paths resolve against, for display.
pub(super) const BASE: &str = "md.base";

pub const MAX_COLUMNS: usize = 6;
const DEFAULT_COLUMNS: usize = 2;

/// One image of a grid, with its path as written in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridImage {
    pub src: String,
    pub alt: String,
}

impl GridImage {
    pub fn new(src: impl Into<String>, alt: impl Into<String>) -> Self {
        Self { src: src.into(), alt: alt.into() }
    }
}

// -------------------------------------------------------------------- model

pub fn images(attrs: &BlockAttrs) -> Vec<GridImage> {
    let Some(stored) = attrs.extra(IMAGES).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    stored
        .split('\u{1e}')
        .map(|entry| {
            let (src, alt) = entry.split_once('\u{1f}').unwrap_or((entry, ""));
            GridImage::new(src, alt)
        })
        .collect()
}

pub fn columns(attrs: &BlockAttrs) -> usize {
    attrs
        .extra(COLUMNS)
        .and_then(|c| c.parse().ok())
        .unwrap_or(DEFAULT_COLUMNS)
        .clamp(1, MAX_COLUMNS)
}

fn store(attrs: &mut BlockAttrs, images: &[GridImage], columns: usize) {
    let stored = images
        .iter()
        .map(|image| format!("{}\u{1f}{}", image.src, image.alt))
        .collect::<Vec<_>>()
        .join("\u{1e}");
    attrs.set_extra(IMAGES, stored);
    attrs.set_extra(COLUMNS, columns.clamp(1, MAX_COLUMNS).to_string());
}

pub fn grid_attrs(images: &[GridImage], columns: usize) -> BlockAttrs {
    let mut attrs = BlockAttrs::default();
    store(&mut attrs, images, columns);
    attrs
}

/// How many columns a new grid gets for its first `count` images: all in
/// one row up to three, two rows of two for four, rows of three after.
fn columns_for(count: usize) -> usize {
    match count {
        0..=2 => DEFAULT_COLUMNS,
        3 => 3,
        4 => 2,
        _ => 3,
    }
}

// ----------------------------------------------------------------- Markdown

/// The images of a table whose every cell is one image or empty, and how
/// many columns it has; `None` for any other table. `events` are the
/// table's, between its start and end.
pub(super) fn table_images<R>(events: &[(Event, R)]) -> Option<(Vec<GridImage>, usize)> {
    let mut images = Vec::new();
    let mut columns = 0;
    let mut in_row = 0;
    let mut cell: Option<Vec<&Event>> = None;
    for (event, _) in events {
        match event {
            Event::Start(Tag::TableHead) | Event::Start(Tag::TableRow) => in_row = 0,
            Event::Start(Tag::TableCell) => cell = Some(Vec::new()),
            Event::End(TagEnd::TableCell) => {
                in_row += 1;
                columns = columns.max(in_row);
                if let Some(image) = cell_image(&cell.take()?)? {
                    images.push(image);
                }
            }
            event => {
                if let Some(cell) = cell.as_mut() {
                    cell.push(event);
                }
            }
        }
    }
    (!images.is_empty()).then_some((images, columns))
}

/// `Some(None)` for an empty cell, `Some(Some(image))` for a cell holding
/// one image and nothing else, `None` for anything more.
fn cell_image(events: &[&Event]) -> Option<Option<GridImage>> {
    let solid: Vec<&Event> = events
        .iter()
        .copied()
        .filter(|e| !matches!(e, Event::Text(t) if t.trim().is_empty()) && !matches!(e, Event::SoftBreak))
        .collect();
    let [Event::Start(Tag::Image { dest_url, .. }), inner @ .., Event::End(TagEnd::Image)] = solid.as_slice() else {
        return solid.is_empty().then_some(None);
    };
    let mut alt = String::new();
    for event in inner {
        match event {
            Event::Text(t) | Event::Code(t) => alt.push_str(t),
            _ => return None,
        }
    }
    Some(Some(GridImage::new(dest_url.to_string(), alt)))
}

/// The grid as a Markdown table: the first row of images is the header
/// row, every column centred, the last row padded with empty cells. An
/// empty grid writes nothing.
pub(super) fn grid_markdown(attrs: &BlockAttrs) -> String {
    let images = images(attrs);
    if images.is_empty() {
        return String::new();
    }
    let columns = columns(attrs);
    let mut lines = Vec::new();
    for (row, chunk) in images.chunks(columns).enumerate() {
        let mut cells: Vec<String> = chunk.iter().map(|image| format!(" {} ", image_markdown(image))).collect();
        cells.resize(columns, " ".into());
        lines.push(format!("|{}|", cells.join("|")));
        if row == 0 {
            lines.push(format!("| {} |", vec![":---:"; columns].join(" | ")));
        }
    }
    lines.join("\n")
}

fn image_markdown(image: &GridImage) -> String {
    let alt: String = image
        .alt
        .chars()
        .filter(|c| !matches!(c, '[' | ']' | '\n' | '\r'))
        .collect::<String>()
        .replace('|', "\\|");
    let src = image.src.replace('|', "%7C");
    let src = if src.contains([' ', '(', ')', '<', '>']) {
        format!("<{}>", src.replace('<', "%3C").replace('>', "%3E"))
    } else {
        src
    };
    format!("![{alt}]({src})")
}

/// `target` as a path from `dir`, with `/` between parts, when the two
/// share a folder below the root; otherwise `target` as it is.
fn relative_to(dir: &Path, target: &Path) -> String {
    fn normal(p: &Path) -> Vec<Component<'_>> {
        p.components().filter(|c| !matches!(c, Component::CurDir)).collect()
    }
    let (from, to) = (normal(dir), normal(target));
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let below_root = from.iter().take(shared).filter(|c| matches!(c, Component::Normal(_))).count();
    if !target.is_absolute() || below_root == 0 {
        return target.to_string_lossy().to_string();
    }
    let mut parts: Vec<String> = vec!["..".into(); from.len() - shared];
    parts.extend(to[shared..].iter().map(|c| c.as_os_str().to_string_lossy().to_string()));
    parts.join("/")
}

/// Where an image's file is, for drawing it.
fn display_source(src: &str, base: Option<&str>) -> ImageSource {
    if src.contains("://") {
        return src.to_string().into();
    }
    let path = Path::new(src);
    match base {
        Some(base) if path.is_relative() => Path::new(base).join(path).into(),
        _ => PathBuf::from(src).into(),
    }
}

// ----------------------------------------------------------------- commands

impl NotionEditor {
    /// The folder of the file shown, which new grid images are written
    /// relative to and relative paths are drawn from.
    pub fn set_document_dir(&mut self, dir: Option<PathBuf>) {
        *self.atom_base.borrow_mut() = dir.as_ref().map(|dir| dir.to_string_lossy().to_string());
        self.document_dir = dir;
    }

    /// Turn the active block into an empty image grid, or add one below it
    /// when it holds text.
    pub fn insert_image_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active_index().filter(|_| self.editable) else { return };
        self.record(Step::Structural, cx);
        let mut attrs = grid_attrs(&[], DEFAULT_COLUMNS);
        if let Some(dir) = &self.document_dir {
            attrs.set_extra(BASE, dir.to_string_lossy().to_string());
        }
        let at = if self.blocks[ix].text.is_empty() {
            let id = self.blocks[ix].id;
            self.set_block_type(id, kinds::IMAGE_GRID.into(), attrs, window, cx);
            ix
        } else {
            self.insert_block(ix + 1, BlockContent::new(kinds::IMAGE_GRID, "").with_attrs(attrs), window, cx);
            ix + 1
        };
        let next = self.ensure_paragraph_after(at, window, cx);
        self.focus_block(next, Caret::Start, window, cx);
        self.document_changed(cx);
    }

    /// Ask for images to add to grid `id`, or one to put in place of image
    /// `replace`. The dialog lists only images markview can show.
    pub fn pick_grid_images(&mut self, id: BlockId, replace: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable {
            return;
        }
        let multiple = replace.is_none();
        cx.spawn_in(window, async move |this, cx| {
            let paths = match crate::editor::image_file::pick_image_paths(multiple).await {
                Ok(Some(paths)) => paths,
                Ok(None) => return,
                // No portal to filter with: GPUI's dialog, checked after.
                Err(_) => {
                    let Ok(paths) = this.update(cx, |_, cx| {
                        cx.prompt_for_paths(PathPromptOptions {
                            files: true,
                            directories: false,
                            multiple,
                            prompt: Some(if multiple { "Add images" } else { "Choose image" }.into()),
                        })
                    }) else {
                        return;
                    };
                    let Ok(Ok(Some(paths))) = paths.await else { return };
                    paths
                }
            };
            let _ = this.update_in(cx, |this, window, cx| this.add_grid_files(id, paths, replace, window, cx));
        })
        .detach();
    }

    /// Add picked or dropped files to grid `id` (or put the first in place
    /// of image `replace`). A file that is not an image markview can show
    /// is left out, with a note saying why.
    pub fn add_grid_files(
        &mut self,
        id: BlockId,
        paths: Vec<PathBuf>,
        replace: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable {
            return;
        }
        let dir = self.document_dir.clone();
        let mut added = Vec::new();
        for path in paths {
            match crate::editor::image_file::check_image_file(&path) {
                Ok(()) => {
                    let alt = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    let src = match &dir {
                        Some(dir) => relative_to(dir, &path),
                        None => path.to_string_lossy().to_string(),
                    };
                    added.push(GridImage::new(src, alt));
                }
                Err(rejected) => {
                    use gpui_kit::component::WindowExt as _;
                    window.push_notification(crate::toast::warning(rejected.to_string()), cx);
                }
            }
        }
        if added.is_empty() {
            return;
        }
        self.update_grid(id, cx, |images, columns| match replace {
            Some(at) if at < images.len() => images[at] = added.swap_remove(0),
            _ => {
                if images.is_empty() {
                    *columns = columns_for(added.len());
                }
                images.extend(added);
            }
        });
    }

    pub fn remove_grid_image(&mut self, id: BlockId, at: usize, cx: &mut Context<Self>) {
        self.update_grid(id, cx, |images, _| {
            if at < images.len() {
                images.remove(at);
            }
        });
    }

    /// Move image `from` to where image `to` is, the others shifting over.
    pub fn move_grid_image(&mut self, id: BlockId, from: usize, to: usize, cx: &mut Context<Self>) {
        if from == to {
            return;
        }
        self.update_grid(id, cx, |images, _| {
            if from < images.len() && to < images.len() {
                let image = images.remove(from);
                images.insert(to, image);
            }
        });
    }

    pub fn set_grid_columns(&mut self, id: BlockId, columns: usize, cx: &mut Context<Self>) {
        self.update_grid(id, cx, |_, current| *current = columns.clamp(1, MAX_COLUMNS));
    }

    fn update_grid(&mut self, id: BlockId, cx: &mut Context<Self>, change: impl FnOnce(&mut Vec<GridImage>, &mut usize)) {
        let Some(ix) = self.index_of(id).filter(|_| self.editable) else { return };
        let attrs = &self.blocks[ix].attrs;
        let (mut list, mut count) = (images(attrs), columns(attrs));
        change(&mut list, &mut count);
        if list == images(attrs) && count == columns(attrs) {
            return;
        }
        self.record(Step::Structural, cx);
        store(&mut self.blocks[ix].attrs, &list, count);
        self.document_changed(cx);
        cx.notify();
    }
}

// --------------------------------------------------------------------- block

#[derive(Default)]
struct GridDragState {
    grid_origin: Point<Pixels>,
    cell_bounds: Vec<Bounds<Pixels>>,
    active: Option<ActiveGridDrag>,
}

struct ActiveGridDrag {
    from: usize,
    start_pos: Point<Pixels>,
    cursor_pos: Point<Pixels>,
    dragging: bool,
    /// Hovered cell index and whether insertion is on its right edge (`true`) or left edge (`false`).
    target: Option<(usize, bool)>,
    source: ImageSource,
}

/// Given `from`, hovered cell `hover_ix`, and `insert_after` (right half = true, left half = false),
/// returns `Some(to)` for `move_grid_image(id, from, to)`, or `None` if dropping here is a no-op.
fn compute_drop_index(from: usize, hover_ix: usize, insert_after: bool) -> Option<usize> {
    let slot = if insert_after { hover_ix + 1 } else { hover_ix };
    if slot == from || slot == from + 1 {
        return None;
    }
    Some(if slot > from { slot - 1 } else { slot })
}

fn resolve_target(cursor: Point<Pixels>, bounds: &[Bounds<Pixels>]) -> Option<(usize, bool)> {
    let mut best: Option<(usize, f32)> = None;
    for (i, b) in bounds.iter().enumerate() {
        if f32::from(b.size.width) <= 0.0 || f32::from(b.size.height) <= 0.0 {
            continue;
        }
        if b.contains(&cursor) {
            return Some((i, cursor.x > b.center().x));
        }
        let center = b.center();
        let dx = f32::from(cursor.x - center.x);
        let dy = f32::from(cursor.y - center.y);
        let dist_sq = dx * dx + dy * dy;
        if dist_sq <= 180.0 * 180.0 && best.map_or(true, |(_, d)| dist_sq < d) {
            best = Some((i, dist_sq));
        }
    }
    best.map(|(i, _)| (i, cursor.x > bounds[i].center().x))
}

pub struct ImageGrid;

impl BlockSpec for ImageGrid {
    fn type_name(&self) -> &'static str {
        kinds::IMAGE_GRID
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Image grid".into()
    }

    fn caps(&self) -> BlockCaps {
        BlockCaps::atom()
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        // One gap above, as between any two blocks.
        BlockLayout { margin_top: theme.section_gap, ..BlockLayout::new(theme) }
    }

    fn render_body(&self, ctx: &BlockContext, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let list = images(ctx.attrs);
        if list.is_empty() {
            return Some(empty_grid(ctx, cx));
        }
        let id = ctx.id;
        let editable = ctx.editable;
        let count = columns(ctx.attrs);
        let base = ctx.attrs.extra(BASE).map(|b| b.to_string());
        let gap = ctx.theme.rems(0.5);
        let group: SharedString = format!("image-grid-{}", id.0).into();
        let drag_state: Rc<RefCell<GridDragState>> = window
            .use_keyed_state(
                SharedString::from(format!("image-grid-drag-{}", id.0)),
                cx,
                |_, _| Rc::new(RefCell::new(GridDragState::default())),
            )
            .read(cx)
            .clone();

        let (is_dragging, drag_from, drop_indicator, preview) = {
            let mut st = drag_state.borrow_mut();
            st.cell_bounds.resize(list.len(), Bounds::default());
            if st.active.as_ref().is_some_and(|a| a.from >= list.len()) {
                st.active = None;
            }
            match st.active.as_ref().filter(|a| a.dragging) {
                Some(active) => {
                    let indicator = active.target.filter(|&(hover_ix, insert_after)| {
                        compute_drop_index(active.from, hover_ix, insert_after).is_some()
                    });
                    (
                        true,
                        Some(active.from),
                        indicator,
                        Some((active.source.clone(), active.cursor_pos, st.grid_origin)),
                    )
                }
                None => (false, None, None, None),
            }
        };

        // Images take a set width (GPUI sizes an image by its own pixels
        // when given only a share of a row), so the columns are worked out
        // here from the text column.
        let width = ((ctx.column_width - gap * (count - 1) as f32) / count as f32).max(px(24.));

        let mut slots: Vec<AnyElement> = list
            .iter()
            .enumerate()
            .map(|(at, image)| {
                let indicator = drop_indicator.and_then(|(hover_ix, after)| (hover_ix == at).then_some(after));
                grid_cell(
                    ctx,
                    at,
                    width,
                    display_source(&image.src, base.as_deref()),
                    &drag_state,
                    is_dragging,
                    drag_from == Some(at),
                    indicator,
                    cx,
                )
            })
            .collect();
        // An empty place at the end of the last row offers to add more;
        // a full grid takes no extra row for it, so editing never moves
        // anything (the hover bar adds images then).
        if editable && list.len() % count != 0 {
            slots.push(add_tile(ctx, width, cx));
        }
        let rows = slots.into_iter().fold(Vec::<Vec<AnyElement>>::new(), |mut rows, slot| {
            match rows.last_mut().filter(|row| row.len() < count) {
                Some(row) => row.push(slot),
                None => rows.push(vec![slot]),
            }
            rows
        });

        let editor = ctx.editor.clone();
        let dropped = ctx.editor.clone();
        let origin_state = drag_state.clone();
        let move_state = drag_state.clone();
        let up_state = drag_state.clone();
        let up_out_state = drag_state.clone();
        let up_editor = ctx.editor.clone();
        let up_out_editor = ctx.editor.clone();
        fn finish_drag(
            id: BlockId,
            state: &Rc<RefCell<GridDragState>>,
            ed: &WeakEntity<NotionEditor>,
            window: &mut Window,
            cx: &mut App,
        ) {
            let active = state.borrow_mut().active.take();
            if let Some(active) = active {
                if active.dragging {
                    if let Some((hover_ix, insert_after)) = active.target {
                        if let Some(to) = compute_drop_index(active.from, hover_ix, insert_after) {
                            let _ = ed.update(cx, |editor, cx| editor.move_grid_image(id, active.from, to, cx));
                        }
                    }
                    window.refresh();
                }
            }
        }

        Some(
            div()
                .id(("image-grid", id.0 as usize))
                .group(group.clone())
                .relative()
                .w_full()
                .flex()
                .flex_col()
                .gap(gap)
                .when(is_dragging, |this| this.cursor_grabbing())
                .child(
                    canvas(
                        move |bounds, _, _| {
                            origin_state.borrow_mut().grid_origin = bounds.origin;
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
                // The selected grid's ring, around it and taking no room.
                .when(ctx.selected, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(-3.))
                            .left(px(-3.))
                            .right(px(-3.))
                            .bottom(px(-3.))
                            .rounded(ctx.theme.radius + px(3.))
                            .border_2()
                            .border_color(cx.theme().primary),
                    )
                })
                .children(rows.into_iter().map(|row| div().w_full().flex().gap(gap).children(row)))
                .when(editable, |this| {
                    this.when(!is_dragging, |this| {
                        this.child(columns_control(ctx, count, group, editor, cx))
                    })
                    .on_mouse_move(move |ev: &MouseMoveEvent, window, _cx| {
                        let mut st = move_state.borrow_mut();
                        let needs_refresh = if let Some(active) = st.active.as_mut() {
                            active.cursor_pos = ev.position;
                            if !active.dragging {
                                let dx = f32::from(ev.position.x - active.start_pos.x);
                                let dy = f32::from(ev.position.y - active.start_pos.y);
                                if dx * dx + dy * dy > 25.0 {
                                    active.dragging = true;
                                }
                            }
                            active.dragging
                        } else {
                            false
                        };
                        if needs_refresh {
                            let target = resolve_target(ev.position, &st.cell_bounds);
                            if let Some(active) = st.active.as_mut() {
                                active.target = target;
                            }
                            window.refresh();
                        }
                    })
                    .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, window, cx| {
                        finish_drag(id, &up_state, &up_editor, window, cx);
                    })
                    .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, window, cx| {
                        finish_drag(id, &up_out_state, &up_out_editor, window, cx);
                    })
                    .on_drop(move |paths: &ExternalPaths, window, cx| {
                        let paths = paths.paths().to_vec();
                        let _ = dropped.update(cx, |editor, cx| editor.add_grid_files(id, paths, None, window, cx));
                    })
                })
                .when_some(preview, |this, (source, cursor_pos, grid_origin)| {
                    let lx = cursor_pos.x - grid_origin.x - px(64.);
                    let ly = cursor_pos.y - grid_origin.y - px(44.);
                    this.child(
                        div()
                            .absolute()
                            .left(lx)
                            .top(ly)
                            .w(px(128.))
                            .rounded(ctx.theme.radius)
                            .overflow_hidden()
                            .opacity(0.92)
                            .border_1()
                            .border_color(cx.theme().primary.opacity(0.6))
                            .shadow_xl()
                            .child(
                                crate::render::image::doc_image(
                                    source,
                                    Some(crate::parse::parser::Length::Px(128.)),
                                    None,
                                )
                                .radius(ctx.theme.radius),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Image grid",
            subtext: "Images side by side, saved as a table",
            keywords: &["image", "grid", "gallery", "images", "photos", "table", "media"],
            group: "Upload",
            icon: "layout-grid",
            run: |editor, window, cx| editor.insert_image_grid(window, cx),
        }]
    }
}

/// A grid with no images yet: a drop zone, like an empty image block.
fn empty_grid(ctx: &BlockContext, cx: &App) -> AnyElement {
    let id = ctx.id;
    let editor = ctx.editor.clone();
    let dropped = ctx.editor.clone();
    div()
        .id(("image-grid-drop", id.0 as usize))
        .w_full()
        .h(ctx.theme.rems(7.5))
        .rounded(ctx.theme.radius)
        .border_1()
        .border_dashed()
        .border_color(if ctx.selected { cx.theme().primary } else { cx.theme().border })
        .flex()
        .items_center()
        .justify_center()
        .gap(ctx.theme.rems(0.375))
        .text_color(cx.theme().muted_foreground)
        .child(crate::editor::ui::icon("layout-grid", ctx.theme.rems(1.125), cx.theme().muted_foreground))
        .child(if ctx.editable { "Click to add images or drag them here" } else { "Image grid" })
        .when(ctx.editable, |this| {
            let accent = cx.theme().ring;
            this.cursor_pointer()
                .hover(|this| this.bg(cx.theme().muted.opacity(0.4)))
                // markview: files held over the zone light it in the accent,
                // edge and wash, so it is plain where they will land.
                .drag_over::<ExternalPaths>(move |style, _, _, _| {
                    style.border_color(accent).bg(accent.opacity(0.08)).text_color(accent)
                })
                .on_click(move |_, window, cx| {
                    let _ = editor.update(cx, |editor, cx| editor.pick_grid_images(id, None, window, cx));
                })
                .on_drop(move |paths: &ExternalPaths, window, cx| {
                    let paths = paths.paths().to_vec();
                    let _ = dropped.update(cx, |editor, cx| editor.add_grid_files(id, paths, None, window, cx));
                })
        })
        .into_any_element()
}

/// One image. While editing, hovering shows replace and remove buttons,
/// and dragging it reorders the grid.
#[allow(clippy::too_many_arguments)]
fn grid_cell(
    ctx: &BlockContext,
    at: usize,
    width: Pixels,
    source: ImageSource,
    drag_state: &Rc<RefCell<GridDragState>>,
    is_dragging: bool,
    is_drag_source: bool,
    drop_after: Option<bool>,
    cx: &App,
) -> AnyElement {
    let id = ctx.id;
    let group: SharedString = format!("image-grid-{}-{at}", id.0).into();
    let p = crate::theme::Palette::current(cx);
    let tile_rim = if p.dark {
        hsla(0., 0., 1., 0.10)
    } else {
        hsla(0., 0., 0., 0.08)
    };
    let image_content = div()
        .relative()
        .w_full()
        .when(is_drag_source, |this| this.opacity(0.32))
        // markview: drawn like every other document image (one loader, and
        // let go when the document closes).
        .child(
            crate::render::image::doc_image(source.clone(), Some(crate::parse::parser::Length::Px(f32::from(width))), None)
                .radius(ctx.theme.radius),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(ctx.theme.radius)
                .border_1()
                .border_color(tile_rim),
        );
    let cell = div()
        .id(SharedString::from(format!("image-grid-{}-cell-{at}", id.0)))
        .group(group.clone())
        .relative()
        .flex_none()
        .w(width)
        .child(image_content);
    if !ctx.editable {
        // markview: reading, a click opens the image large.
        return crate::editor::lightbox::zoomable(
            SharedString::from(format!("image-grid-zoom-{}-{at}", id.0)),
            cell.into_any_element(),
            source,
            None,
            ctx.editor.clone(),
        );
    }
    let (expand, replace, remove) = (ctx.editor.clone(), ctx.editor.clone(), ctx.editor.clone());
    let reveal = ctx.reveal_controls;
    let bounds_state = drag_state.clone();
    let down_state = drag_state.clone();
    let expand_state = drag_state.clone();
    let source_for_drag = source.clone();
    let source_for_expand = source;
    cell.when(!is_dragging, |this| this.cursor_grab())
        .when(is_dragging, |this| this.cursor_grabbing())
        .child(
            canvas(
                move |bounds, _, _| {
                    let mut st = bounds_state.borrow_mut();
                    if at < st.cell_bounds.len() {
                        st.cell_bounds[at] = bounds;
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        // Ahead of the page, which would start selecting text.
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            let mut st = down_state.borrow_mut();
            st.active = Some(ActiveGridDrag {
                from: at,
                start_pos: ev.position,
                cursor_pos: ev.position,
                dragging: false,
                target: None,
                source: source_for_drag.clone(),
            });
            window.refresh();
        })
        .when(is_drag_source, |this| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .border_1()
                    .border_dashed()
                    .border_color(cx.theme().border)
                    .rounded(ctx.theme.radius),
            )
        })
        .when_some(drop_after, |this, insert_after| {
            this.child(
                div()
                    .absolute()
                    .top(px(4.))
                    .bottom(px(4.))
                    .when(insert_after, |this| this.right(px(-6.)))
                    .when(!insert_after, |this| this.left(px(-6.)))
                    .w(px(3.))
                    .bg(cx.theme().primary)
                    .rounded_full()
                    .shadow_sm(),
            )
        })
        .when(!is_dragging, |this| {
            this.child({
                div()
                    .absolute()
                    .bottom(ctx.theme.rems(0.375))
                    .right(ctx.theme.rems(0.375))
                    .h(px(30.))
                    .px(px(3.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(crate::liquid_glass::glass_popover_backdrop(15.0, p.dark))
                    .when(!reveal, |this| this.invisible().group_hover(group, |this| this.visible()))
                    .child(overlay_button(
                        SharedString::from(format!("image-grid-{}-expand-{at}", id.0)),
                        "maximize-2",
                        ctx,
                        cx,
                        move |_, cx| {
                            let from = expand_state.borrow().cell_bounds.get(at).copied().unwrap_or_default();
                            let source = source_for_expand.clone();
                            let _ = expand.update(cx, |editor, cx| editor.open_lightbox(source, None, from, cx));
                        },
                    ))
                    .child(overlay_button(
                        SharedString::from(format!("image-grid-{}-replace-{at}", id.0)),
                        "image-up",
                        ctx,
                        cx,
                        move |window, cx| {
                            let _ = replace.update(cx, |editor, cx| editor.pick_grid_images(id, Some(at), window, cx));
                        },
                    ))
                    .child(overlay_button(
                        SharedString::from(format!("image-grid-{}-remove-{at}", id.0)),
                        "x",
                        ctx,
                        cx,
                        move |_, cx| {
                            let _ = remove.update(cx, |editor, cx| editor.remove_grid_image(id, at, cx));
                        },
                    ))
            })
        })
        .into_any_element()
}

/// A rounded ghost icon button inside an image cell's Liquid Glass pill bar.
fn overlay_button(
    element: impl Into<ElementId>,
    icon: &'static str,
    ctx: &BlockContext,
    cx: &App,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let p = crate::theme::Palette::current(cx);
    let hover_bg = if p.dark {
        gpui_kit::white().opacity(0.12)
    } else {
        gpui_kit::black().opacity(0.08)
    };
    div()
        .id(element)
        .size(px(24.))
        .rounded_full()
        .hover(move |this| this.bg(hover_bg))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .child(crate::editor::ui::icon(icon, ctx.theme.rems(0.875), p.text.opacity(0.92)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            run(window, cx)
        })
        .into_any_element()
}

/// The slot after the last image: click to add more.
fn add_tile(ctx: &BlockContext, width: Pixels, cx: &App) -> AnyElement {
    let id = ctx.id;
    let editor = ctx.editor.clone();
    div()
        .id(SharedString::from(format!("image-grid-{}-add", id.0)))
        .flex_none()
        .w(width)
        .rounded(ctx.theme.radius)
        .border_1()
        .border_dashed()
        .border_color(cx.theme().border)
        .flex()
        .items_center()
        .justify_center()
        .gap(ctx.theme.rems(0.375))
        .text_size(ctx.theme.ui_small_text_size)
        .text_color(cx.theme().muted_foreground)
        .cursor_pointer()
        .hover(|this| this.bg(cx.theme().muted.opacity(0.4)))
        .drag_over::<ExternalPaths>({
            let accent = cx.theme().ring;
            move |style, _, _, _| style.border_color(accent).bg(accent.opacity(0.08)).text_color(accent)
        })
        .child(crate::editor::ui::icon("image-plus", ctx.theme.rems(1.), cx.theme().muted_foreground))
        .child("Add images")
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            let _ = editor.update(cx, |editor, cx| editor.pick_grid_images(id, None, window, cx));
        })
        .into_any_element()
}

/// The column count and an add button, over the grid's top-left corner
/// while it is hovered.
fn columns_control(
    ctx: &BlockContext,
    count: usize,
    group: SharedString,
    editor: WeakEntity<NotionEditor>,
    cx: &App,
) -> AnyElement {
    let id = ctx.id;
    let p = crate::theme::Palette::current(cx);
    let hover_bg = if p.dark {
        gpui_kit::white().opacity(0.12)
    } else {
        gpui_kit::black().opacity(0.08)
    };
    let sep_bg = if p.dark {
        gpui_kit::white().opacity(0.16)
    } else {
        gpui_kit::black().opacity(0.12)
    };
    let (less, more) = (editor.clone(), editor.clone());
    let step = |name: SharedString, icon: &'static str, enabled: bool, run: Box<dyn Fn(&mut App)>| {
        div()
            .id(name)
            .size(px(24.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .child(crate::editor::ui::icon(
                icon,
                ctx.theme.rems(0.8125),
                p.text.opacity(if enabled { 0.92 } else { 0.32 }),
            ))
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(move |this| this.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        run(cx)
                    })
            })
    };
    let rim = if p.dark {
        hsla(0., 0., 1., 0.18)
    } else {
        hsla(0., 0., 1., 0.55)
    };
    div()
        .absolute()
        .top(ctx.theme.rems(0.375))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .when(!ctx.reveal_controls, |this| this.invisible().group_hover(group, |this| this.visible()))
        .child(
            div()
                .h(px(30.))
                .px(px(3.))
                .flex()
                .items_center()
                .gap(px(2.))
                .rounded_full()
                .border_1()
                .border_color(rim)
                .shadow_md()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(crate::liquid_glass::glass_popover_backdrop(15.0, p.dark))
                .text_size(ctx.theme.ui_small_text_size)
                .text_color(p.text)
                .child(step(
                    SharedString::from(format!("image-grid-{}-fewer", id.0)),
                    "minus",
                    count > 1,
                    Box::new(move |cx| {
                        let _ = less.update(cx, |editor, cx| editor.set_grid_columns(id, count - 1, cx));
                    }),
                ))
                .child(
                    div()
                        .px(px(6.))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .whitespace_nowrap()
                        .child(format!("{count} per row")),
                )
                .child(step(
                    SharedString::from(format!("image-grid-{}-more", id.0)),
                    "plus",
                    count < MAX_COLUMNS,
                    Box::new(move |cx| {
                        let _ = more.update(cx, |editor, cx| editor.set_grid_columns(id, count + 1, cx));
                    }),
                ))
                .child(div().w(px(1.)).h(px(14.)).mx(px(2.)).bg(sep_bg))
                .child(
                    div()
                        .id(SharedString::from(format!("image-grid-{}-add-more", id.0)))
                        .h(px(24.))
                        .px(px(8.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .cursor_pointer()
                        .hover(move |this| this.bg(hover_bg))
                        .whitespace_nowrap()
                        .child(crate::editor::ui::icon("image-plus", ctx.theme.rems(0.8125), p.text.opacity(0.92)))
                        .child("Add")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = editor.update(cx, |editor, cx| editor.pick_grid_images(id, None, window, cx));
                        }),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        GridImage, Path, columns, columns_for, compute_drop_index, grid_attrs, grid_markdown, images, kinds,
        relative_to,
    };
    use crate::edit::markdown::{parse, serialize};

    fn grid(md: &str) -> Option<(Vec<GridImage>, usize)> {
        let blocks = parse(md);
        let block = blocks.iter().find(|b| b.ty.as_ref() == kinds::IMAGE_GRID)?;
        Some((images(&block.attrs), columns(&block.attrs)))
    }

    #[test]
    fn a_table_of_only_images_opens_as_a_grid() {
        let md = "| ![a](a.png) | ![b](b.png) |\n| --- | --- |\n| ![c](<c d.png>) | |\n";
        let (list, columns) = grid(md).expect("a grid");
        assert_eq!(columns, 2);
        assert_eq!(
            list,
            vec![GridImage::new("a.png", "a"), GridImage::new("b.png", "b"), GridImage::new("c d.png", "c")]
        );
        // Untouched, it is written back exactly.
        assert_eq!(serialize(&parse(md)), md);
    }

    #[test]
    fn an_empty_header_row_still_makes_a_grid() {
        let md = "| | |\n|---|---|\n| ![a](a.png) | ![b](b.png) |\n";
        assert_eq!(grid(md).map(|(l, c)| (l.len(), c)), Some((2, 2)));
    }

    #[test]
    fn tables_with_anything_else_stay_tables() {
        assert!(grid("| ![a](a.png) | text |\n| --- | --- |\n").is_none());
        assert!(grid("| ![a](a.png) ![b](b.png) |\n| --- |\n").is_none());
        assert!(grid("| | |\n| --- | --- |\n").is_none());
        assert!(grid("| **![a](a.png)** |\n| --- |\n").is_none());
    }

    #[test]
    fn an_edited_grid_saves_as_a_centred_image_table() {
        let attrs = grid_attrs(
            &[
                GridImage::new("a.png", "a"),
                GridImage::new("shots/b c.png", "b | c"),
                GridImage::new("d.png", "[d]"),
            ],
            2,
        );
        let md = grid_markdown(&attrs);
        assert_eq!(
            md,
            "| ![a](a.png) | ![b \\| c](<shots/b c.png>) |\n| :---: | :---: |\n| ![d](d.png) | |"
        );
        // And it reads back as the same grid.
        let (list, columns) = grid(&md).unwrap();
        assert_eq!(columns, 2);
        assert_eq!(list[1], GridImage::new("shots/b c.png", "b | c"));
        assert_eq!(list[2].alt, "d");
    }

    #[test]
    fn one_row_grids_and_empty_grids() {
        let attrs = grid_attrs(&[GridImage::new("a.png", "a")], 3);
        assert_eq!(grid_markdown(&attrs), "| ![a](a.png) | | |\n| :---: | :---: | :---: |");
        assert_eq!(grid_markdown(&grid_attrs(&[], 2)), "");
    }

    #[test]
    fn picked_files_are_written_relative_to_the_document() {
        let dir = Path::new("/home/me/notes");
        assert_eq!(relative_to(dir, Path::new("/home/me/notes/img/a.png")), "img/a.png");
        assert_eq!(relative_to(dir, Path::new("/home/me/Pictures/a.png")), "../Pictures/a.png");
        assert_eq!(relative_to(dir, Path::new("/tmp/a.png")), "/tmp/a.png");
    }

    #[test]
    fn new_grids_pick_a_row_length_for_their_images() {
        assert_eq!(columns_for(1), 2);
        assert_eq!(columns_for(3), 3);
        assert_eq!(columns_for(4), 2);
        assert_eq!(columns_for(7), 3);
    }

    #[test]
    fn compute_drop_index_handles_forward_backward_and_noops() {
        // Dropping on either edge of the source cell is a no-op.
        assert_eq!(compute_drop_index(1, 1, false), None);
        assert_eq!(compute_drop_index(1, 1, true), None);
        // Dropping right after the previous cell or right before the next cell is a no-op.
        assert_eq!(compute_drop_index(1, 0, true), None);
        assert_eq!(compute_drop_index(1, 2, false), None);
        assert_eq!(compute_drop_index(0, 0, false), None);
        assert_eq!(compute_drop_index(0, 0, true), None);
        assert_eq!(compute_drop_index(0, 1, false), None);

        // Forward moves (slot > from + 1 -> slot - 1).
        assert_eq!(compute_drop_index(0, 1, true), Some(1));
        assert_eq!(compute_drop_index(0, 2, false), Some(1));
        assert_eq!(compute_drop_index(0, 2, true), Some(2));
        assert_eq!(compute_drop_index(0, 3, true), Some(3));
        assert_eq!(compute_drop_index(1, 3, false), Some(2));
        assert_eq!(compute_drop_index(1, 3, true), Some(3));

        // Backward moves (slot < from -> slot).
        assert_eq!(compute_drop_index(2, 0, false), Some(0));
        assert_eq!(compute_drop_index(2, 0, true), Some(1));
        assert_eq!(compute_drop_index(2, 1, false), Some(1));
        assert_eq!(compute_drop_index(3, 0, false), Some(0));
        assert_eq!(compute_drop_index(3, 1, true), Some(2));
    }
}
