//! The editor view: the document, its blocks, and everything that happens to
//! them. State lives in one entity, the way GPUI wants it; each block owns a
//! child `EditorState` entity for its own text.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::DragMoveEvent;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    Font, FontStyle, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, LineFragment,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _,
    StrikethroughStyle, Styled as _, UnderlineStyle, Window, canvas, div, px, relative,
};

use super::actions;
use super::block::{
    Block, BlockAttrs, BlockContext, BlockContent, BlockId, BlockLayout, BlockRegistry, BlockSpec,
    BlockType, types,
};
use gpui_kit::TestSupportExt as _;

use super::gutter::DraggedBlock;
use super::mark::{MarkKind, diff_edit};
use super::theme::ActiveEditorTheme;

/// Emitted when the document changes, so a host can persist it.
pub struct DocumentChanged;

/// markview: a link was followed — clicked while reading, Ctrl-clicked
/// while editing.
pub struct LinkClicked(pub SharedString);

pub struct NotionEditor {
    pub(crate) blocks: Vec<Block>,
    next_id: u64,
    pub(crate) focus_handle: FocusHandle,
    /// Block whose input currently holds focus.
    pub(crate) focused: Option<BlockId>,
    /// Review aid: show every block's gutter controls without hovering.
    pub(crate) always_show_gutter: bool,
    /// Where each block sits on screen, refreshed every frame, so the pointer
    /// can be turned into a block.
    pub(crate) block_bounds: HashMap<BlockId, Bounds<Pixels>>,
    /// markview: each block row's height when it last laid out, what the row
    /// held then (see `row_key`), and whether the height came out the same
    /// twice in a row (an input settles its insets over its first frames).
    /// Rows well out of sight whose content is unchanged and whose height
    /// has settled are drawn as one empty box as tall as they are, so a frame
    /// of a long document lays out only what is near the screen.
    pub(crate) rows: HashMap<BlockId, RowMeasure>,
    /// markview: the column width each block's wrapped `rows` were counted
    /// at, and whether that count was taken against its input laid out at
    /// that width. A row is counted again when it is next drawn at another
    /// width, never the whole document at once.
    rows_at: HashMap<BlockId, (Pixels, bool)>,
    /// markview: the page's scroll offset when the last frame was painted,
    /// which `block_bounds` hold positions for. See `keep_anchor`.
    painted_offset: Pixels,
    /// markview: where each shown row's top was put last frame, keyed by
    /// block id for O(1) lookup. See `keep_anchor`.
    laid_tops: HashMap<BlockId, Pixels>,
    /// markview: bumped whenever block structure, mode, wrapped row counts,
    /// or measured row heights/chrome hints change, to invalidate
    /// `cached_extents` without recomputing on pure-scroll frames.
    layout_version: u64,
    /// markview: cached output of `row_extents`, reused across pure-scroll
    /// frames when `cached_extents_key` still matches.
    cached_extents: Vec<RowExtent>,
    /// markview: `(layout_version, page_key, blocks.len(), visible.len())`
    /// for `cached_extents`.
    cached_extents_key: Option<(u64, u64, usize, usize)>,
    /// markview: frames drawn since the column last changed width. Rows out
    /// of sight are measured only once it has held still.
    width_settle: u8,
    /// markview: the fit the last input of each block type learned, which a
    /// block drawn for the first time starts from (see `InputFit::adopt`).
    fit_hints: HashMap<BlockType, super::fit::InputFit>,
    /// markview: for each block type, how much taller its last measured row
    /// was than its text: the padding, frame and label around the text. A
    /// text block never laid out is estimated as its text plus this.
    chrome_hints: HashMap<BlockType, Pixels>,
    /// markview: the blocks drawn as placeholders last frame; their inputs
    /// did not lay out, so there is nothing new to learn from them.
    pub(crate) placeheld: std::collections::HashSet<BlockId>,
    /// markview: how many rows the last frame laid out out of sight, only
    /// to learn their heights.
    measured_out_of_sight: usize,
    /// The block a press started in, which anchors a drag selection.
    pub(crate) mouse_anchor: Option<BlockId>,
    /// Where each block's text was given room to start, refreshed per frame.
    pub(crate) text_slots: HashMap<BlockId, gpui_kit::Point<Pixels>>,
    /// Child text areas of blocks that hold a grid, keyed by block.
    pub(crate) grids: HashMap<BlockId, super::grid::CellGrid>,
    /// Which cell has the caret, when one does.
    pub(crate) focused_cell: Option<(BlockId, super::grid::CellPosition)>,
    /// Kept alive so a theme change repaints the marks.
    theme: Vec<gpui_kit::Subscription>,
    /// Comment threads, and which one is on screen.
    pub(crate) comments: Vec<super::comments::Thread>,
    pub(crate) next_thread_id: u64,
    pub(crate) open_thread: Option<super::comments::ThreadId>,
    pub(crate) comment_draft: Option<super::comments::CommentDraft>,
    /// Blocks selected as nodes, e.g. by a drag or Escape.
    pub(crate) selected: Vec<BlockId>,
    /// markview: the end of a block selection that Shift+arrows move; the
    /// other end stays put. `None` when the selection has no moving end
    /// (Select all, Escape).
    pub(crate) selection_head: Option<BlockId>,
    /// markview: a `DocumentChanged` is on its way for this update.
    change_pending: bool,
    /// Width the text column last laid out at, for wrapping measurements.
    pub(crate) wrap_width: Pixels,
    /// markview: the column width each block's input last laid out at. Its
    /// text bounds are only as good as that width, so a block is measured
    /// against them shifted by however much the column changed since.
    /// Also the hash of the text it laid out (see `text_key`).
    pub(crate) laid_at: HashMap<BlockId, (Pixels, u64)>,
    /// The open suggestion menu, if any.
    pub(crate) suggestion: Option<super::slash::SuggestionMenu>,
    /// markview: the suggestion menu's scroll, and the row it last brought
    /// into view, so arrowing through it keeps the choice showing.
    pub(crate) suggestion_scroll: gpui_kit::ScrollHandle,
    pub(crate) suggestion_scrolled: std::cell::Cell<Option<usize>>,
    /// markview: the suggestion menu's gliding highlight. Rows are measured
    /// (top, height, relative to the list's first row) as they paint; the
    /// plate springs to the chosen row's span.
    pub(crate) suggestion_spans: std::rc::Rc<std::cell::RefCell<Vec<Option<(f32, f32)>>>>,
    pub(crate) suggestion_top: std::rc::Rc<std::cell::Cell<f32>>,
    pub(crate) suggestion_plate: std::cell::RefCell<Option<(crate::spring::Spring, crate::spring::Spring)>>,
    /// People offered by the `@` menu.
    pub(crate) mentions: Vec<super::suggestion::Mention>,
    /// Where a dragged block would land.
    pub(crate) drop_target: Option<super::gutter::DropTarget>,
    /// The page's scroll, so a drag near its edge can scroll it.
    pub(crate) page_scroll: gpui_kit::ScrollHandle,
    /// markview: see [`NotionEditor::set_right_obstacle`].
    right_obstacle: Pixels,
    /// The open block menu and the block it belongs to (markview: opened on
    /// click, so pressing the handle to drag does not open it).
    pub(crate) block_menu: Option<(BlockId, Entity<gpui_kit::component::menu::PopupMenu>, gpui_kit::Subscription)>,
    /// Where the block menu hangs from, in window coordinates.
    pub(crate) block_menu_at: gpui_kit::Point<Pixels>,
    /// markview: the right-click menu over selected blocks.
    pub(crate) context_menu: Option<super::context_menu::ContextMenu>,
    /// markview: the image opened large, if any.
    pub(crate) lightbox: Option<super::lightbox::Lightbox>,
    pub(crate) image_resize: Option<super::image_edit::ImageResize>,
    pub(crate) crop_editor: Option<super::image_edit::CropEditor>,
    /// The open link editor, if any.
    pub(crate) link_editor: Option<super::toolbar::LinkEditor>,
    /// Undo and redo for the document as a whole.
    pub(crate) history: super::history::History,
    /// markview: a scroll to (block index, offset into it) waiting for that
    /// block to lay out, and how many frames it has waited.
    pub(crate) pending_scroll: Option<(usize, Pixels, u8)>,
    /// markview: the first shown block whose height was not known when the
    /// last frame was planned (`usize::MAX` when every one was). A scroll
    /// to a block waits until everything above it has been measured.
    pub(crate) unmeasured_from: usize,
    /// markview: blocks whose inputs hold off their syntax highlighting.
    pub(crate) highlighting_deferred: std::collections::HashSet<BlockId>,
    /// markview: where the selection toolbar sat last frame, if it showed.
    pub(crate) toolbar_bounds: Option<gpui_kit::Bounds<Pixels>>,
    /// markview: a menu from the selection toolbar is open.
    pub(crate) toolbar_menu_open: bool,
    /// markview: whether the document is being edited. Preview and Edit
    /// are this one view; reading only hides the editing tools and makes
    /// every input read-only, so nothing is laid out or drawn differently.
    pub(crate) editable: bool,
    /// markview: where the open source popover (a math, diagram or raw
    /// block's source) sat last frame; a press in it is for its input.
    pub(crate) source_popover: Option<Bounds<Pixels>>,
    /// markview: the folder of the file being shown, which relative image
    /// paths resolve against; `None` for a document not saved yet.
    pub(crate) document_dir: Option<std::path::PathBuf>,
    /// markview: the same folder, as the inline-atom renderer reads it.
    pub(crate) atom_base: std::rc::Rc<std::cell::RefCell<Option<String>>>,
    /// markview: the inline atom whose source is open for editing, and the
    /// range it spans (see `atoms`).
    pub(crate) revealed_atom: Option<(BlockId, Range<usize>)>,
    /// markview: the last automatic conversion, which Backspace can undo.
    pub(crate) last_rule: Option<super::input_rules::RuleUndo>,
    /// markview: spelling and grammar underlines (see `spell`).
    pub(crate) spell: super::spell::SpellLayer,
    /// markview: the page scrolling by itself while a selection is dragged
    /// past its edge (see `autoscroll`).
    pub(crate) edge_scroll: Option<super::autoscroll::EdgeScroll>,
    /// markview: a block of table cells selected by dragging across them
    /// (see `cell_selection`).
    pub(crate) cell_range: Option<super::cell_selection::CellRange>,
    /// markview: the table cell a press landed in, which a drag across
    /// cells is anchored on.
    pub(crate) cell_press: Option<(BlockId, super::grid::CellPosition)>,
    /// markview: where each drawn table cell sat last frame.
    pub(crate) cell_bounds: HashMap<(BlockId, super::grid::CellPosition), Bounds<Pixels>>,
    /// markview: where the editor sat last frame. A drag that leaves it is
    /// still followed, through a window-wide listener.
    pub(crate) editor_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
}

impl NotionEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            blocks: Vec::new(),
            next_id: 1,
            focus_handle: cx.focus_handle(),
            focused: None,
            always_show_gutter: false,
            block_bounds: HashMap::new(),
            rows: HashMap::new(),
            rows_at: HashMap::new(),
            painted_offset: px(0.),
            laid_tops: HashMap::new(),
            layout_version: 0,
            cached_extents: Vec::new(),
            cached_extents_key: None,
            width_settle: u8::MAX,
            fit_hints: HashMap::new(),
            chrome_hints: HashMap::new(),
            placeheld: Default::default(),
            measured_out_of_sight: 0,
            text_slots: HashMap::new(),
            mouse_anchor: None,
            grids: HashMap::new(),
            focused_cell: None,
            comments: Vec::new(),
            next_thread_id: 1,
            open_thread: None,
            comment_draft: None,
            selected: Vec::new(),
            selection_head: None,
            change_pending: false,
            wrap_width: cx.editor_theme().page_width - cx.editor_theme().page_padding * 2.,
            laid_at: HashMap::new(),
            suggestion: None,
            suggestion_scroll: gpui_kit::ScrollHandle::new(),
            suggestion_scrolled: std::cell::Cell::new(None),
            suggestion_spans: Default::default(),
            suggestion_top: Default::default(),
            suggestion_plate: std::cell::RefCell::new(None),
            mentions: super::suggestion::default_mentions(),
            drop_target: None,
            page_scroll: gpui_kit::ScrollHandle::new(),
            right_obstacle: px(0.),
            block_menu: None,
            block_menu_at: gpui_kit::point(px(0.), px(0.)),
            context_menu: None,
            lightbox: None,
            image_resize: None,
            crop_editor: None,
            link_editor: None,
            history: super::history::History::default(),
            pending_scroll: None,
            unmeasured_from: usize::MAX,
            highlighting_deferred: Default::default(),
            toolbar_bounds: None,
            toolbar_menu_open: false,
            editable: true,
            source_popover: None,
            document_dir: None,
            atom_base: Default::default(),
            revealed_atom: None,
            last_rule: None,
            edge_scroll: None,
            cell_range: None,
            cell_press: None,
            cell_bounds: HashMap::new(),
            editor_bounds: Default::default(),
            spell: Default::default(),
            theme: Vec::new(),
        };
        // Mark colours are baked into the decoration layer when they are
        // applied, so a theme change has to repaint them.
        let view = cx.entity_id();
        crate::render::image::view_opened(view);
        this.theme = vec![
            cx.observe_global::<gpui_kit::component::Theme>(|this, cx| this.reapply_decorations(cx)),
            // markview: let go of this document's pictures once it closes.
            cx.on_release(move |_, cx| crate::render::image::view_closed(view, cx)),
        ];
        // markview: spelling follows its options, the dictionary and the theme.
        this.theme.extend(super::spell::subscriptions(cx));
        this.insert_block(0, BlockContent::paragraph(""), window, cx);
        this
    }

    /// Build an editor holding `content`.
    pub fn with_content(
        content: Vec<BlockContent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(window, cx);
        if !content.is_empty() {
            this.blocks.clear();
            for (ix, block) in content.into_iter().enumerate() {
                this.insert_block(ix, block, window, cx);
            }
        }
        this
    }

    // ---------------------------------------------------------------- lookup

    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// markview: how many rows the last frame drew as empty space because
    /// they were far off screen.
    pub fn placeheld_rows(&self) -> usize {
        self.placeheld.len()
    }

    /// markview: how many rows the last frame laid out out of sight to
    /// learn their heights.
    pub fn rows_measured_out_of_sight(&self) -> usize {
        self.measured_out_of_sight
    }

    pub fn index_of(&self, id: BlockId) -> Option<usize> {
        self.blocks.iter().position(|b| b.id == id)
    }

    pub fn block(&self, id: BlockId) -> Option<&Block> {
        self.blocks.iter().find(|b| b.id == id)
    }

    pub fn block_mut(&mut self, id: BlockId) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|b| b.id == id)
    }

    pub fn spec_at(&self, ix: usize, cx: &App) -> Arc<dyn BlockSpec> {
        BlockRegistry::global(cx).get(&self.blocks[ix].ty)
    }

    /// The block that commands act on: the focused one, else the first.
    pub fn active_id(&self) -> Option<BlockId> {
        self.focused
            .or_else(|| self.selected.first().copied())
            .or_else(|| self.blocks.first().map(|b| b.id))
    }

    /// Adopt whichever block's input holds keyboard focus.
    ///
    /// A block input takes focus from a click without the editor hearing
    /// about it, so the window is the authority on which block is active and
    /// the field below is a cache of it, refreshed each frame.
    /// Reads which block input the window is focused on, and answers whether
    /// one of them holds the caret at all.
    pub(crate) fn refresh_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use gpui_kit::Focusable as _;
        // markview: asked every frame, so the cheap answers come first: the
        // block that had the caret still has it, or the focus is nowhere in
        // the editor. Only a move inside it walks the blocks.
        let still = self.focused.filter(|id| {
            self.block(*id).is_some_and(|block| {
                block
                    .state
                    .as_ref()
                    .is_some_and(|s| s.focus_handle(cx).is_focused(window))
            })
        });
        let focused = if still.is_some() {
            still
        } else if !self.focus_handle.contains_focused(window, cx) {
            None
        } else {
            self.blocks
                .iter()
                .find(|block| {
                    block
                        .state
                        .as_ref()
                        .is_some_and(|s| s.focus_handle(cx).is_focused(window))
                })
                .map(|block| block.id)
        };
        if focused == self.focused {
            return focused.is_some();
        }
        if focused.is_none() {
            // Focus went somewhere that is not a block. A popover that edits
            // the block it came from keeps it; anything else — a table cell,
            // another window — means no block holds the caret, and the
            // toolbar, the placeholder and every command have to know.
            if self.link_editor_is_open() || self.comment_draft_is_open() {
                return false;
            }
            // markview: a menu opened from the selection toolbar (turn into,
            // more) takes focus while it is open. It sits inside the editor,
            // so the editor still contains the focus; the block it acts on
            // keeps the caret, and the toolbar stays up under its menu.
            if self.focused.is_some() && (self.toolbar_menu_open || self.overlay_has_focus(window, cx)) {
                return true;
            }
            self.focused = None;
            self.sync_placeholders(window, cx);
            cx.notify();
            return false;
        }
        self.focused = focused;
        self.selected.clear();
        self.sync_placeholders(window, cx);
        true
    }

    /// markview: whether a menu or popover inside the editor — one opened
    /// from the selection toolbar — holds the focus, rather than a block, a
    /// cell or the editor itself.
    pub(crate) fn overlay_has_focus(&self, window: &Window, cx: &App) -> bool {
        use gpui_kit::Focusable as _;
        self.focus_handle.contains_focused(window, cx)
            && !self.focus_handle.is_focused(window)
            && !self.blocks.iter().any(|block| {
                block
                    .state
                    .as_ref()
                    .is_some_and(|s| s.focus_handle(cx).is_focused(window))
            })
            && !self.cell_has_focus(window, cx)
    }

    /// Whether a table cell holds the focus.
    fn cell_has_focus(&self, window: &Window, cx: &App) -> bool {
        use gpui_kit::Focusable as _;
        if let Some((block, at)) = self.focused_cell
            && self
                .grids
                .get(&block)
                .and_then(|grid| grid.cell(at))
                .and_then(|cell| cell.state())
                .is_some_and(|state| state.focus_handle(cx).is_focused(window))
        {
            return true;
        }
        self.grids.values().any(|grid| {
            grid.positions()
                .filter_map(|at| grid.cell(at))
                .any(|cell| cell.state().is_some_and(|state| state.focus_handle(cx).is_focused(window)))
        })
    }

    /// Hint the block being written in, and any block that always hints.
    ///
    /// Tiptap's template shows "Write, type '/' for commands…" only in the
    /// focused empty paragraph, while headings always name themselves.
    pub(crate) fn sync_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let registry = BlockRegistry::global(cx);
        let wanted: Vec<(usize, SharedString)> = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.state.is_some())
            .map(|(ix, block)| {
                let spec = registry.get(&block.ty);
                let show = self.editable
                    && (spec.placeholder_always() || self.focused == Some(block.id));
                let text = if show {
                    spec.placeholder(&block.attrs)
                } else {
                    SharedString::default()
                };
                (ix, text)
            })
            .collect();

        for (ix, text) in wanted {
            let Some(state) = self.blocks[ix].state.clone() else { continue };
            if state.read(cx).presentation().placeholder() != &text {
                state.update(cx, |state, cx| state.set_placeholder(text, window, cx));
            }
        }
    }

    /// Review aid: keep the gutter controls on screen for every block, for
    /// screenshots taken without a pointer. Off unless an application asks.
    pub fn show_gutter_always(&mut self) {
        self.always_show_gutter = true;
    }

    /// markview: a source popover reports where it sits.
    pub fn note_source_popover(&mut self, bounds: Bounds<Pixels>) {
        self.source_popover = Some(bounds);
    }

    /// markview: whether the document is being edited.
    pub fn is_editable(&self) -> bool {
        self.editable
    }

    /// markview: switch between reading and editing. Nothing about the
    /// document changes: the same blocks stay laid out exactly where they
    /// are, every input turns read-only (it still selects and copies, and
    /// shows no caret), and the editing tools — gutter handles, menus, the
    /// selection toolbar, table and source controls — hide or come back.
    pub fn set_editable(&mut self, editable: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.editable == editable {
            return;
        }
        self.editable = editable;
        self.layout_version = self.layout_version.wrapping_add(1);
        // markview: underlines show only while editing.
        self.spell_changed(cx);
        let states: Vec<Entity<EditorState>> = self
            .blocks
            .iter()
            .filter_map(|block| block.state.clone())
            .chain(self.grids.values().flat_map(|grid| {
                grid.positions()
                    .filter_map(|at| grid.cell(at).and_then(|cell| cell.state().cloned()))
                    .collect::<Vec<_>>()
            }))
            .collect();
        for state in states {
            state.update(cx, |state, cx| state.set_readonly(!editable, cx));
        }
        if !editable {
            self.release_all_block_states(cx);
            self.focused = None;
            self.close_suggestion_menu(cx);
            self.link_editor = None;
            self.block_menu = None;
            self.comment_draft = None;
            self.open_thread = None;
            self.drop_target = None;
            self.toolbar_bounds = None;
            self.toolbar_menu_open = false;
        }
        self.sync_placeholders(window, cx);
        cx.notify();
    }

    /// markview: follow the link a click landed on. Reading, any click on a
    /// link follows it; editing, only a Ctrl-click does, as a plain click
    /// puts the caret in it.
    fn follow_link_at_caret(&mut self, event: &gpui_kit::MouseUpEvent, cx: &mut Context<Self>) {
        if event.click_count != 1
            || (self.editable && !(event.modifiers.control || event.modifiers.platform))
        {
            return;
        }
        let Some(block) = self.focused.and_then(|id| self.block(id)) else {
            return;
        };
        let Some(state) = block.state.as_ref().map(|s| s.read(cx)) else {
            return;
        };
        let range = state.selected_range();
        if !range.is_empty() {
            return;
        }
        let url = block.marks.iter().find_map(|mark| match &mark.kind {
            MarkKind::Link(url)
                if mark.range.start <= range.start
                    && range.start <= mark.range.end
                    && state
                        .range_to_bounds(&mark.range)
                        .is_some_and(|bounds| bounds.contains(&event.position)) =>
            {
                Some(url.clone())
            }
            _ => None,
        });
        // markview: a bare URL, which is a link without a mark.
        let url = url.or_else(|| {
            block.links.iter().find_map(|(link, url)| {
                (link.start <= range.start
                    && range.start <= link.end
                    && state.range_to_bounds(link).is_some_and(|bounds| bounds.contains(&event.position)))
                .then(|| url.clone())
            })
        });
        if let Some(url) = url {
            cx.emit(LinkClicked(url.into()));
        }
    }

    /// Focus a block and select a byte range inside it.
    pub fn select_text_in_block(
        &mut self,
        ix: usize,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.blocks.get(ix) else {
            return;
        };
        let id = block.id;
        self.focus_block(id, Caret::At(range.start), window, cx);
        if let Some(state) = self.blocks.get(ix).and_then(|b| b.state.clone()) {
            state.update(cx, |state, cx| state.set_selected_range(range, cx));
        }
        cx.notify();
    }

    /// Put the caret in the last block of the document.
    pub fn focus_last_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.blocks.last().map(|block| block.id) else {
            return;
        };
        self.focus_block(id, Caret::End, window, cx);
    }

    /// Whether the block at `ix` is an empty paragraph, i.e. nothing would be
    /// gained by appending another one after it.
    pub(crate) fn block_is_empty_paragraph(&self, ix: usize) -> bool {
        self.blocks
            .get(ix)
            .is_some_and(|block| block.ty == types::PARAGRAPH && block.text.is_empty())
    }

    /// How far a block's input has scrolled inside itself. A block sized to
    /// its own text should never scroll; this is what proves it.
    pub fn block_scroll_offset(&self, id: BlockId, cx: &App) -> Option<gpui_kit::Point<Pixels>> {
        Some(self.block(id)?.state.as_ref()?.read(cx).scroll_offset())
    }

    /// Forget a drop target, however the drag ended.
    pub(crate) fn clear_drop_target(&mut self, cx: &mut Context<Self>) {
        if self.drop_target.take().is_some() {
            cx.notify();
        }
    }

    /// Repaint every block's inline marks, after something the colours are
    /// read from has changed.
    pub(crate) fn reapply_decorations(&mut self, cx: &mut Context<Self>) {
        for id in self.blocks.iter().map(|block| block.id).collect::<Vec<_>>() {
            self.apply_decorations(id, cx);
        }
        self.repaint_cell_marks(cx);
        cx.notify();
    }

    /// The line height a block's input laid out with, which is the one the
    /// markers and gutter controls have to line up against.
    fn line_height_at(&self, ix: usize, cx: &App) -> Pixels {
        let layout = self.layout_at(ix, cx);
        self.blocks[ix]
            .state
            .as_ref()
            .and_then(|s| s.read(cx).line_height())
            .unwrap_or_else(|| layout.line_height_px())
    }

    /// Where a block's first glyph actually sits on screen.
    ///
    /// This is not the origin of the input's text area: the input insets the
    /// glyphs from it, so anything that has to line up with the text — the
    /// selection toolbar, a comment popover — asks the input where the text
    /// is rather than working it out from the block's box.
    pub fn block_text_origin(&self, id: BlockId, cx: &App) -> Option<gpui_kit::Point<Pixels>> {
        let state = self.block(id)?.state.as_ref()?.read(cx);
        state
            .range_to_bounds(&(0..0))
            .map(|bounds| bounds.origin)
            .or_else(|| state.text_bounds().map(|bounds| bounds.origin))
    }

    /// Review aid: the input's own box and where it puts the first glyph.
    /// The hint a block's input shows while it is empty.
    pub fn placeholder_of(&self, id: BlockId, cx: &App) -> Option<SharedString> {
        Some(self.block(id)?.state.as_ref()?.read(cx).presentation().placeholder().clone())
    }

    pub fn input_geometry(&self, id: BlockId, cx: &App) -> Option<(f32, f32, f32, f32, f32, f32)> {
        let state = self.block(id)?.state.as_ref()?.read(cx);
        let area = state.text_bounds()?;
        let glyph = state.range_to_bounds(&(0..0))?.origin;
        Some((
            f32::from(area.origin.x),
            f32::from(area.origin.y),
            f32::from(area.size.width),
            f32::from(area.size.height),
            f32::from(glyph.x),
            f32::from(glyph.y),
        ))
    }

    /// Whether a block's text area is at least as tall as the text in it.
    ///
    /// This is the invariant that keeps a document still: a text area shorter
    /// than its text scrolls inside the block as the caret moves between
    /// rows, and the text appears to jump.
    pub fn text_area_fits_text(&self, id: BlockId, cx: &App) -> bool {
        let Some(ix) = self.index_of(id) else {
            return true;
        };
        let Some(state) = self.blocks[ix].state.as_ref() else {
            return true;
        };
        let layout = self.layout_at(ix, cx);
        let needed = self.block_text_height(ix, &layout, cx);
        let area = state
            .read(cx)
            .text_bounds()
            .map(|bounds| bounds.size.height);
        super::fit::InputFit::fits(needed, area)
    }

    /// Caret offset inside a block, in bytes.
    pub fn caret_offset(&self, id: BlockId, cx: &App) -> Option<usize> {
        Some(self.block(id)?.state.as_ref()?.read(cx).cursor())
    }

    /// Id of the block at `ix`, for tests and hosts.
    pub fn block_id_at(&self, ix: usize) -> Option<BlockId> {
        self.blocks.get(ix).map(|block| block.id)
    }

    /// Focus handle of the block at `ix`, for tests and hosts.
    pub fn block_focus_handle(&self, ix: usize, cx: &App) -> Option<FocusHandle> {
        use gpui_kit::Focusable as _;
        Some(self.blocks.get(ix)?.state.as_ref()?.focus_handle(cx))
    }

    /// The block whose input holds focus, if any.
    pub fn focused_id(&self) -> Option<BlockId> {
        self.focused
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active_id().and_then(|id| self.index_of(id))
    }

    /// Caret or selection in the active block, in byte offsets.
    pub fn selection(&self, cx: &App) -> Option<(BlockId, Range<usize>)> {
        let id = self.active_id()?;
        let block = self.block(id)?;
        Some((id, block.state.as_ref()?.read(cx).selected_range()))
    }

    pub fn content(&self) -> Vec<BlockContent> {
        self.blocks.iter().map(|b| b.content()).collect()
    }

    // ------------------------------------------------------- block lifecycle

    fn new_id(&mut self) -> BlockId {
        let id = BlockId(self.next_id);
        self.next_id += 1;
        id
    }

    fn make_state(
        &self,
        ty: &str,
        attrs: &BlockAttrs,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorState> {
        let spec = BlockRegistry::global(cx).get(ty);
        let caps = spec.caps();
        // A new block hints only if its type always does; the focused block's
        // hint is set by `sync_placeholders` (markview: every new line used
        // to keep "type '/'" after the caret moved on).
        let placeholder = if spec.placeholder_always() {
            spec.placeholder(attrs)
        } else {
            SharedString::default()
        };
        let language = attrs
            .language
            .clone()
            .unwrap_or(SharedString::new_static("plaintext"));
        let text = text.to_string();
        let readonly = !self.editable;

        cx.new(|cx| {
            let mut state = super::fit::document_text_state(window, cx)
                .auto_close(caps.multiline)
                .smart_indent(caps.multiline)
                .language(language)
                .placeholder(placeholder)
                .default_value(text);
            state.set_readonly(readonly, cx);
            state
        })
    }

    fn subscribe_to_block(
        &self,
        id: BlockId,
        state: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui_kit::Subscription> {
        vec![cx.subscribe_in(
            state,
            window,
            move |this, _state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.on_block_changed(id, window, cx),
                InputEvent::Focus => {
                    this.focused = Some(id);
                    this.selected.clear();
                    cx.notify();
                }
                _ => {}
            },
        )]
    }

    /// Lazily mount an `EditorState` for the block at `ix` when it needs editing/focus.
    pub(crate) fn ensure_block_state(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorState> {
        if let Some(existing) = self.blocks[ix].state.clone() {
            return existing;
        }
        let id = self.blocks[ix].id;
        let ty = self.blocks[ix].ty.clone();
        let attrs = self.blocks[ix].attrs.clone();
        let text = self.blocks[ix].text.clone();
        let state = self.make_state(&ty, &attrs, &text, window, cx);
        super::atoms::present(&state, Some((cx.entity().downgrade(), id)), self.atom_base.clone(), cx);
        let subscriptions = self.subscribe_to_block(id, &state, window, cx);
        self.blocks[ix].state = Some(state.clone());
        self.blocks[ix].subscriptions = subscriptions;
        self.blocks[ix].decorations = None;
        self.apply_decorations(id, cx);
        if self.spell.shown && super::spell::SpellConfig::of(cx).enabled && self.editable {
            self.spell_paint(id, cx);
        }
        state
    }

    /// Unmount a block's `EditorState` after syncing its latest text back to `block.text`.
    pub(crate) fn release_block_state(&mut self, ix: usize, cx: &App) {
        let Some(state) = self.blocks[ix].state.take() else {
            return;
        };
        let value = state.read(cx).value().to_string();
        if value != self.blocks[ix].text {
            self.blocks[ix].text = value;
        }
        let id = self.blocks[ix].id;
        self.blocks[ix].decorations = None;
        self.blocks[ix].subscriptions.clear();
        self.highlighting_deferred.remove(&id);
        self.spell.collections.remove(&id);
    }

    /// Unmount every block's `EditorState` (e.g. when switching from Edit to Preview).
    pub(crate) fn release_all_block_states(&mut self, cx: &App) {
        for ix in 0..self.blocks.len() {
            if self.blocks[ix].state.is_some() {
                self.release_block_state(ix, cx);
            }
        }
    }

    /// Insert a block at `ix` and return its id.
    pub fn insert_block(
        &mut self,
        ix: usize,
        content: BlockContent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> BlockId {
        let id = self.new_id();
        let mut block = Block {
            id,
            ty: content.ty,
            attrs: content.attrs,
            text: content.text,
            marks: content.marks,
            stored_marks: None,
            state: None,
            decorations: None,
            links: Vec::new(),
            indent: content.indent,
            rows: 1,
            fit: super::fit::InputFit::new(cx.editor_theme()),
            subscriptions: Vec::new(),
        };
        block.marks.clamp(block.text.len());

        let ix = ix.min(self.blocks.len());
        self.blocks.insert(ix, block);
        self.layout_version = self.layout_version.wrapping_add(1);
        if BlockRegistry::global(cx).get(&self.blocks[ix].ty).caps().grid {
            self.restore_grid(id, window, cx);
        }
        self.remeasure(id, cx);
        self.apply_decorations(id, cx);
        self.document_changed(cx);
        cx.notify();
        id
    }

    pub fn remove_block(&mut self, id: BlockId, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        self.blocks.remove(ix);
        self.layout_version = self.layout_version.wrapping_add(1);
        if self.focused == Some(id) {
            self.focused = None;
        }
        // A grid belongs to its block: leaving it behind keeps its cells
        // alive, and a focused cell of a deleted table still answers Tab.
        self.grids.remove(&id);
        if self.focused_cell.is_some_and(|(block, _)| block == id) {
            self.focused_cell = None;
        }
        self.selected.retain(|s| *s != id);
        self.document_changed(cx);
        cx.notify();
    }

    /// Replace a block's node type, keeping its text and marks.
    ///
    /// The new type may have a different size and line height, so what the
    /// old one learned about its input's inset is worth nothing.
    pub fn set_block_type(
        &mut self,
        id: BlockId,
        ty: BlockType,
        attrs: BlockAttrs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(id) else { return };
        if self.blocks[ix].ty == ty && self.blocks[ix].attrs == attrs {
            return;
        }

        let spec = BlockRegistry::global(cx).get(&ty);
        let caps = spec.caps();
        let was_multiline = self.spec_at(ix, cx).caps().multiline;

        self.blocks[ix].ty = ty.clone();
        self.blocks[ix].attrs = attrs;
        // Text size and line height come from the type, so the inset this
        // block learned belongs to the type it no longer is.
        self.blocks[ix].fit = super::fit::InputFit::new(cx.editor_theme());
        // A type that holds no grid holds no cells either.
        if !caps.grid {
            self.grids.remove(&id);
            if self.focused_cell.is_some_and(|(block, _)| block == id) {
                self.focused_cell = None;
            }
        }
        if !caps.marks {
            self.blocks[ix].marks.clear();
        }
        // markview: any block may sit inside a list item or toggle; only
        // one with nothing above to sit inside comes out.
        let deepest = self.deepest_indent(ix, cx);
        self.blocks[ix].indent = self.blocks[ix].indent.min(deepest);

        // A code block edits differently from prose, so it needs a fresh state
        // if this block currently has a mounted input.
        if was_multiline != caps.multiline && self.blocks[ix].state.is_some() {
            let text = self.blocks[ix].text.clone();
            let attrs = self.blocks[ix].attrs.clone();
            let state = self.make_state(&ty, &attrs, &text, window, cx);
            super::atoms::present(&state, Some((cx.entity().downgrade(), id)), self.atom_base.clone(), cx);
            let subscriptions = self.subscribe_to_block(id, &state, window, cx);
            self.blocks[ix].state = Some(state);
            self.blocks[ix].subscriptions = subscriptions;
            self.blocks[ix].decorations = None;
        }
        self.sync_placeholders(window, cx);

        self.remeasure(id, cx);
        self.apply_decorations(id, cx);
        self.document_changed(cx);
        cx.notify();
    }

    // ------------------------------------------------------------- edit sync

    /// Keep the block's mirror, marks and decorations in step with its input.
    fn on_block_changed(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        let Some(state) = self.blocks[ix].state.as_ref() else { return };
        let new_text = state.read(cx).value().to_string();
        if new_text == self.blocks[ix].text {
            return;
        }
        // markview: a paste (more than one character arriving at once) is a
        // step of its own instead of joining the typing around it, and the
        // step remembers the caret from before the edit, not after it.
        let guess = diff_edit(&self.blocks[ix].text, &new_text);
        let pasted_at_once = guess
            .as_ref()
            .is_some_and(|edit| new_text[edit.range.start..edit.range.start + edit.new_len].chars().nth(1).is_some());
        let caret_before = guess
            .as_ref()
            .map(|edit| if edit.new_len > 0 { edit.range.start } else { edit.range.end });
        let step = match pasted_at_once {
            true => super::history::Step::Structural,
            false => super::history::Step::Typing,
        };
        self.record_with_caret(step, caret_before, cx);
        let old_text = std::mem::replace(&mut self.blocks[ix].text, new_text.clone());
        // markview: any edit of its own voids the last rule's undo.
        self.last_rule = None;

        let edit = diff_edit(&old_text, &new_text);
        // markview: a delimiter typed, or a URL pasted, over selected text.
        if let Some(edit) = &edit
            && self.mark_replaced_selection(ix, &old_text, &new_text, edit, window, cx)
        {
            return;
        }
        // A lone newline is Shift-Enter's soft break; anything longer that
        // carries newlines arrived as a paste.
        let pasted = edit.as_ref().is_some_and(|edit| {
            edit.new_len > 1
                && new_text[edit.range.start..edit.range.start + edit.new_len].contains('\n')
        });
        let pasted_range = edit.as_ref().map(|edit| edit.range.start..edit.range.start + edit.new_len);

        if let Some(edit) = edit {
            // What the new text is formatted as: the marks armed at the caret
            // if any, otherwise the marks that were live where it was typed.
            let at = edit.range.start..edit.range.start;
            let inherited = self.blocks[ix]
                .marks
                .active(&at)
                .into_iter()
                .filter(MarkKind::is_inclusive)
                .collect();
            let applied: Vec<MarkKind> = self.blocks[ix]
                .stored_marks
                .take()
                .unwrap_or(inherited);

            self.blocks[ix].marks.remap(&edit);
            self.remap_revealed_atom(id, &edit);
            if edit.new_len > 0 {
                let range = edit.range.start..edit.range.start + edit.new_len;
                for kind in applied {
                    self.blocks[ix].marks.add(kind, range.clone());
                }
            }
            self.blocks[ix].marks.clamp(new_text.len());
        }

        self.remeasure(id, cx);
        self.apply_decorations(id, cx);
        if pasted
            && let Some(range) = pasted_range.clone()
            && self.split_pasted_lines(id, range, window, cx)
        {
            return;
        }
        // markview: one line of pasted Markdown arrives as its marks.
        if let Some(range) = pasted_range.filter(|r| r.len() > 1) {
            self.read_pasted_marks(ix, range, window, cx);
        }
        self.run_input_rules(id, window, cx);
        self.sync_suggestion_menu(window, cx);
        self.document_changed(cx);
        cx.notify();
    }

    /// Text arriving with newlines — a paste — becomes blocks. markview:
    /// read as Markdown, so pasted headings, lists, code, tables and images
    /// arrive as those blocks (plain lines as one paragraph each). The text
    /// before the paste keeps its block, a pasted first paragraph joining
    /// it; the text after it joins the last pasted block when that takes
    /// text, and is a paragraph of its own otherwise.
    fn split_pasted_lines(
        &mut self,
        id: BlockId,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ix) = self.index_of(id) else {
            return false;
        };
        if self.spec_at(ix, cx).caps().multiline || !self.blocks[ix].text.contains('\n') {
            return false;
        }
        let text = self.blocks[ix].text.clone();
        let (Some(head), Some(pasted), Some(tail)) =
            (text.get(..range.start), text.get(range.clone()), text.get(range.end..))
        else {
            return false;
        };
        let mut blocks = crate::edit::markdown::paste_blocks(pasted);
        if blocks.is_empty() {
            blocks.push(BlockContent::paragraph(""));
        }
        let indent = self.blocks[ix].indent;
        for block in &mut blocks {
            block.indent += indent;
        }

        let mut out: Vec<BlockContent> = Vec::new();
        if !head.is_empty() {
            let mut first = self.blocks[ix].content();
            first.text = head.to_string();
            first.marks.clamp(head.len());
            if blocks[0].ty.as_ref() == types::PARAGRAPH {
                let joined = blocks.remove(0);
                for (run, kinds) in joined.marks.runs() {
                    for kind in kinds {
                        first.marks.add(kind, run.start + head.len()..run.end + head.len());
                    }
                }
                first.text.push_str(&joined.text);
            }
            out.push(first);
        }
        out.extend(blocks);
        let registry = BlockRegistry::global(cx);
        let mut caret_from_end = 0;
        if !tail.is_empty() {
            caret_from_end = tail.len();
            match out.last_mut() {
                Some(last) if registry.get(&last.ty).caps().marks && !registry.get(&last.ty).caps().multiline => {
                    last.text.push_str(tail)
                }
                _ => out.push(BlockContent::paragraph(tail)),
            }
        }

        self.remove_block(id, cx);
        let mut last = id;
        for (n, content) in out.into_iter().enumerate() {
            last = self.insert_block(ix + n, content, window, cx);
        }
        if let Some(at) = self.index_of(last) {
            let caret = self.blocks[at].text.len().saturating_sub(caret_from_end);
            self.focus_block(last, Caret::At(caret), window, cx);
        }
        self.document_changed(cx);
        cx.notify();
        true
    }

    /// Push the block's marks into the input's decoration layer.
    pub(crate) fn apply_decorations(&mut self, id: BlockId, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        let layout = self.layout_at(ix, cx);
        // markview: inline atoms over the text, and bare URLs drawn as the
        // links they are.
        let links = self.apply_atoms(ix, cx);
        let mut runs = if links.is_empty() {
            self.blocks[ix].marks.runs()
        } else {
            let mut marks = self.blocks[ix].marks.clone();
            for (range, url) in &links {
                marks.add(MarkKind::Link(url.clone()), range.clone());
            }
            marks.runs()
        };
        self.blocks[ix].links = links;
        if layout.strikethrough {
            runs = vec![(0..self.blocks[ix].text.len(), vec![MarkKind::Strike])];
        }

        let decorations: Vec<_> = runs
            .into_iter()
            .map(|(range, kinds)| {
                gpui_kit::component::input::TextDecoration::new(range, highlight_style(&kinds, cx))
            })
            .collect();

        let Some(state) = self.blocks[ix].state.clone() else {
            return;
        };
        let collection = match self.blocks[ix].decorations.clone() {
            Some(collection) => collection,
            None => {
                let collection = state.update(cx, |state, cx| {
                    state.create_decorations_collection(Vec::new(), cx)
                });
                self.blocks[ix].decorations = Some(collection.clone());
                collection
            }
        };
        collection.set(decorations, cx);
    }

    // ----------------------------------------------------------------- focus

    /// Scroll the page so the block sits near its top, and put the caret at
    /// the block's start. For jumping to a heading from an outline.
    pub fn reveal_block(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(block) = self.block_bounds(id) {
            let viewport = self.page_scroll.bounds();
            let max = self.page_scroll.max_offset().y;
            let mut offset = self.page_scroll.offset();
            offset.y = (offset.y - (block.top() - viewport.top() - px(24.))).clamp(-max, px(0.));
            self.page_scroll.set_offset(offset);
        }
        self.focus_block(id, Caret::Start, window, cx);
    }

    /// The page's scroll handle, for a host-drawn scrollbar.
    pub fn page_scroll_handle(&self) -> gpui_kit::ScrollHandle {
        self.page_scroll.clone()
    }

    /// Current vertical scroll offset in positive pixels (0.0 at top).
    pub fn scroll_offset_y(&self) -> f32 {
        (-f32::from(self.page_scroll.offset().y)).max(0.0)
    }

    /// Current vertical scroll position as a fraction in `0.0..=1.0`, or `None`
    /// when the document is not scrollable.
    pub fn scroll_fraction(&self) -> Option<f32> {
        let max_y = f32::from(self.page_scroll.max_offset().y);
        if max_y > 1.0 {
            let scroll_y = (-f32::from(self.page_scroll.offset().y)).max(0.0);
            Some((scroll_y / max_y).clamp(0.0, 1.0))
        } else {
            None
        }
    }

    /// Copy a code block's text to the clipboard and flash "Copied" feedback for ~1.6s.
    pub(crate) fn copy_code_block(&mut self, id: BlockId, cx: &mut Context<Self>) {
        let Some(text) = self.block(id).map(|b| b.text.clone()) else {
            return;
        };
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        let editor_id = cx.entity_id();
        let gen_id = mark_copied_code(editor_id, id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1600))
                .await;
            clear_copied_code(editor_id, id, gen_id);
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Copy a heading block's `#slug` anchor to the clipboard and flash check feedback for ~1.6s.
    pub(crate) fn copy_heading_anchor(&mut self, id: BlockId, cx: &mut Context<Self>) {
        let Some(text) = self.block(id).map(|b| b.text.clone()) else {
            return;
        };
        let slug = crate::edit::slug(&text);
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(format!("#{slug}")));
        let editor_id = cx.entity_id();
        let gen_id = mark_copied_heading(editor_id, id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1600))
                .await;
            clear_copied_heading(editor_id, id, gen_id);
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The first block showing at the top of the page, and how far the
    /// page has scrolled into it. `None` before the first layout.
    pub fn top_visible_block(&self) -> Option<(usize, Pixels)> {
        let viewport = self.page_scroll.bounds();
        if viewport.size.height <= px(0.) {
            return None;
        }
        self.blocks.iter().enumerate().find_map(|(ix, block)| {
            let bounds = self.block_bounds.get(&block.id)?;
            (bounds.bottom() > viewport.top())
                .then(|| (ix, (viewport.top() - bounds.top()).max(px(0.))))
        })
    }

    /// Scroll so the page shows the block at `ix` from `offset` into it, at
    /// the top. Works on a page that has not laid out yet: the scroll waits
    /// for the block's first layout.
    pub fn scroll_to_block_index(&mut self, ix: usize, offset: Pixels, cx: &mut Context<Self>) {
        self.pending_scroll = Some((ix.min(self.blocks.len().saturating_sub(1)), offset, 0));
        cx.notify();
    }

    /// markview: how much of the page's right edge something else covers
    /// (an outline rail, a docked card), which wide blocks stay clear of.
    /// markview: how much of the page's right edge is covered (see
    /// [`Self::set_right_obstacle`]).
    pub fn right_obstacle(&self) -> Pixels {
        self.right_obstacle
    }

    pub fn set_right_obstacle(&mut self, width: Pixels, cx: &mut Context<Self>) {
        if self.right_obstacle != width {
            self.right_obstacle = width;
            cx.notify();
        }
    }

    /// How far a wide block may reach past the text column's right edge:
    /// the page's margin beside the column, less the margin kept clear, and
    /// clear of whatever covers the page's right edge.
    fn wide_room(&self, cx: &App) -> Pixels {
        let theme = cx.editor_theme();
        let page = self.page_scroll.bounds().size.width;
        let column = page.min(theme.page_width);
        let clear = theme.wide_table_margin.max(self.right_obstacle + theme.rems(1.5));
        ((page - column) / 2. + theme.page_padding - clear).max(px(0.))
    }

    /// Put the caret at the start of the first text block from `ix` on,
    /// without scrolling, so typing goes where the reader is looking.
    pub fn focus_near(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let id = (ix..self.blocks.len())
            .find(|&ix| self.is_visible(ix) && self.spec_at(ix, cx).caps().textual)
            .map(|ix| self.blocks[ix].id);
        match id {
            Some(id) => self.focus_block(id, Caret::Start, window, cx),
            None => self.focus_handle.focus(window, cx),
        }
    }

    fn apply_pending_scroll(&mut self, window: &mut Window) {
        let Some((ix, into, tries)) = self.pending_scroll else { return };
        let viewport = self.page_scroll.bounds();
        if self.unmeasured_from < ix {
            // Rows above it stood in at a guessed height; their batches are
            // still being measured, a frame at a time.
            window.request_animation_frame();
            return;
        }
        let bounds = self.blocks.get(ix).and_then(|block| self.block_bounds.get(&block.id).copied());
        match bounds {
            Some(block) if viewport.size.height > px(0.) => {
                let max = self.page_scroll.max_offset().y;
                let mut offset = self.page_scroll.offset();
                offset.y = if ix == 0 && into <= px(0.) {
                    // The top of the document: the page's own top padding
                    // included.
                    px(0.)
                } else {
                    (offset.y - (block.top() - viewport.top() + into)).clamp(-max, px(0.))
                };
                self.page_scroll.set_offset(offset);
                self.pending_scroll = None;
            }
            // A block hidden in a folded toggle never lays out; give up
            // rather than wait for it forever.
            _ if tries >= 8 => self.pending_scroll = None,
            _ => {
                self.pending_scroll = Some((ix, into, tries + 1));
                window.request_animation_frame();
            }
        }
    }

    pub fn focus_block(
        &mut self,
        id: BlockId,
        caret: Caret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(id) else { return };
        if !self.spec_at(ix, cx).caps().textual {
            self.focused = None;
            self.selected = vec![id];
            self.focus_handle.focus(window, cx);
            self.sync_placeholders(window, cx);
            cx.notify();
            return;
        }
        let len = self.blocks[ix].text.len();
        let offset = match caret {
            Caret::Start => 0,
            Caret::End => len,
            Caret::At(offset) => offset.min(len),
        };
        let prev = self.focused;
        if let Some(prev_id) = prev
            && prev_id != id
            && let Some(prev_ix) = self.index_of(prev_id)
        {
            self.release_block_state(prev_ix, cx);
        }
        self.focused = Some(id);
        self.selected.clear();
        let state = self.ensure_block_state(ix, window, cx);
        state.update(cx, |state, cx| {
            state.focus(window, cx);
            state.set_selected_range(offset..offset, cx);
        });
        self.sync_placeholders(window, cx);
        cx.notify();
    }

    /// Move focus to the next or previous textual block.
    pub(crate) fn focus_sibling(
        &mut self,
        from: usize,
        delta: isize,
        caret: Caret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut ix = from as isize + delta;
        while ix >= 0 && (ix as usize) < self.blocks.len() {
            let ix_usize = ix as usize;
            if self.spec_at(ix_usize, cx).caps().textual && self.is_visible(ix_usize) {
                let id = self.blocks[ix_usize].id;
                self.focus_block(id, caret, window, cx);
                return true;
            }
            ix += delta;
        }
        false
    }

    /// Whether a block is shown, i.e. no collapsed toggle encloses it.
    pub(crate) fn is_visible(&self, ix: usize) -> bool {
        let indent = self.blocks[ix].indent;
        !self.blocks[..ix]
            .iter()
            .rev()
            .any(|block| block.indent < indent && block.attrs.collapsed)
    }

    /// markview: every shown block's index, in one pass over the document
    /// (asking [`Self::is_visible`] of each block walks back over all the
    /// blocks before it, which a long document felt on every frame). Same
    /// rule: a block is hidden when any block before it that sits less
    /// indented is a collapsed toggle.
    pub(crate) fn visible_indices(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.blocks.len());
        // The least indent of a collapsed block so far.
        let mut folded_at: Option<usize> = None;
        for (ix, block) in self.blocks.iter().enumerate() {
            if folded_at.is_none_or(|indent| block.indent <= indent) {
                out.push(ix);
            }
            if block.attrs.collapsed {
                folded_at = Some(folded_at.map_or(block.indent, |indent| indent.min(block.indent)));
            }
        }
        out
    }

    pub fn toggle_collapsed(&mut self, id: BlockId, cx: &mut Context<Self>) {
        let Some(block) = self.block_mut(id) else {
            return;
        };
        block.attrs.collapsed = !block.attrs.collapsed;
        cx.notify();
    }

    // ------------------------------------------------------------ measurement

    pub(crate) fn layout_at(&self, ix: usize, cx: &App) -> BlockLayout {
        let block = &self.blocks[ix];
        BlockRegistry::global(cx)
            .get(&block.ty)
            .layout(&block.attrs, cx.editor_theme())
    }

    fn block_font(&self, layout: &BlockLayout, cx: &App) -> Font {
        let mut font = crate::theme::font(layout.family(cx.editor_theme(), cx.theme()));
        font.weight = layout.font_weight;
        font
    }

    /// Rows the text wraps into at the current column width.
    /// Re-measure a block's wrapped height. Called when its text, type or
    /// nesting changes — the only things that can change it.
    pub(crate) fn remeasure(&mut self, id: BlockId, cx: &App) {
        let Some(ix) = self.index_of(id) else { return };
        self.layout_version = self.layout_version.wrapping_add(1);
        self.recount_rows(ix, cx);
    }

    /// markview: count block `ix`'s wrapped rows at the current width.
    fn recount_rows(&mut self, ix: usize, cx: &App) {
        let layout = self.layout_at(ix, cx);
        let rows = self.measure_rows(ix, &layout, cx);
        let id = self.blocks[ix].id;
        if self.blocks[ix].rows != rows {
            self.blocks[ix].rows = rows;
            self.layout_version = self.layout_version.wrapping_add(1);
        }
        let exact = self.laid_at.get(&id).is_some_and(|(at, _)| (*at - self.wrap_width).abs() <= px(0.5));
        self.rows_at.insert(id, (self.wrap_width, exact));
    }

    /// markview: whether block `ix`'s row count was taken at another width,
    /// or before its input had laid out at this one and can now be taken
    /// against what it drew.
    fn rows_stale(&self, ix: usize) -> bool {
        let id = self.blocks[ix].id;
        match self.rows_at.get(&id) {
            None => true,
            Some((at, exact)) => {
                (*at - self.wrap_width).abs() > px(0.5)
                    || (!exact && self.laid_at.get(&id).is_some_and(|(at, _)| (*at - self.wrap_width).abs() <= px(0.5)))
            }
        }
    }

    fn measure_rows(&self, ix: usize, layout: &BlockLayout, cx: &App) -> usize {
        let block = &self.blocks[ix];
        // The width text wraps at is narrower than the text area: the input
        // keeps a gutter on the left — the distance measured into the fit's
        // lead — and the same margin again on the right. The arithmetic in
        // the fallback is only the guess for a block that has not laid out.
        let lead = block.fit.lead().x;
        let wrap_width = block
            .state
            .as_ref()
            .and_then(|s| s.read(cx).text_bounds())
            .map(|bounds| bounds.size.width - px(10.) + self.width_change_since_layout(block.id))
            .filter(|width| *width > px(1.))
            .unwrap_or_else(|| {
                self.wrap_width
                    - cx.editor_theme().indent_width * block.indent as f32
                    - layout.leading_width
                    - layout.inner_padding * 2.
            });
        if wrap_width <= px(1.) {
            return 1;
        }

        let font = self.block_font(layout, cx);
        let mut wrapper = cx.text_system().line_wrapper(font, layout.text_size);
        block
            .text
            .split('\n')
            .map(|line| {
                if line.is_empty() {
                    return 1;
                }
                1 + wrapper
                    .wrap_line(&[LineFragment::text(line)], wrap_width, gpui_kit::IndentAdjustment::NoIndent)
                    .count()
            })
            .sum::<usize>()
            .max(1)
    }

    /// markview: how much wider the column is now than when `id`'s input
    /// last laid out (negative when narrower).
    fn width_change_since_layout(&self, id: BlockId) -> Pixels {
        self.laid_at.get(&id).map_or(px(0.), |(at, _)| self.wrap_width - *at)
    }

    /// markview: what a block's laid-out text depends on besides the width.
    fn text_key(block: &Block) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (&block.ty, &block.text, block.indent).hash(&mut hasher);
        hasher.finish()
    }

    /// Height the text inside a block needs, before the input's own inset.
    fn block_text_height(&self, ix: usize, layout: &BlockLayout, cx: &App) -> Pixels {
        let block = &self.blocks[ix];
        let state = block.state.as_ref().map(|s| s.read(cx));
        let line_height = state
            .and_then(|s| s.line_height())
            .unwrap_or(layout.line_height_px());
        let estimate = line_height * block.rows.max(1) as f32;

        // markview: the laid-out text only counts at the width it was laid
        // out at; after the column widened it is still the old, taller
        // wrap, and taking it would leave a gap under the block.
        // Laid out at this width with this text, what it drew is exact: the
        // row count is a guess that can run a row long near a wrap point.
        let Some(state) = state else { return estimate };
        let Some(&(width, key)) = self.laid_at.get(&block.id) else { return estimate };
        if (self.wrap_width - width).abs() > px(0.5) {
            return estimate;
        }
        let measured = state.laid_out_text_height();
        match measured {
            Some(measured) if key == Self::text_key(block) => measured.max(line_height),
            Some(measured) => estimate.max(measured),
            None => estimate,
        }
    }

    /// Learn how much of the height an input keeps for itself.
    ///
    /// A block is sized to its own text, so its input must never have to
    /// scroll: a text area even a pixel short of its content makes the text
    /// jump by that pixel whenever the caret moves to another row — the
    /// document rattles as it is clicked around. The gap between the height
    /// handed to the input and the height its text area ends up with is
    /// measured rather than assumed, and only ever widened, because the text
    /// area is snapped to whole device pixels and chasing that snapping in
    /// both directions never settles.
    pub(crate) fn sync_input_insets(&mut self, window: &Window, cx: &mut Context<Self>) {
        let theme = cx.editor_theme().clone();
        // What one physical pixel is worth here: the resolution at which the
        // measurements below are worth acting on at all.
        let device_pixel = px(1.) / window.scale_factor();
        for ix in 0..self.blocks.len() {
            if self.placeheld.contains(&self.blocks[ix].id) {
                continue;
            }
            let Some(state) = self.blocks[ix].state.clone() else {
                continue;
            };
            let layout = self.layout_at(ix, cx);
            let needed = self.block_text_height(ix, &layout, cx);
            let area = state
                .read(cx)
                .text_bounds()
                .map(|bounds| bounds.size.height);
            if let Some(area) = area {
                self.blocks[ix].fit.observe(needed, area, &theme);
            }
            let glyph = state
                .read(cx)
                .range_to_bounds(&(0..0))
                .map(|bounds| bounds.origin);
            let slot = self.text_slots.get(&self.blocks[ix].id).copied();
            if let (Some(slot), Some(glyph)) = (slot, glyph) {
                self.blocks[ix]
                    .fit
                    .observe_lead(slot, glyph, &theme, device_pixel);
                self.fit_hints.insert(self.blocks[ix].ty.clone(), self.blocks[ix].fit);
            }

            super::fit::reset_scroll_when_text_fits(&state, needed, cx);
        }
        self.sync_cell_insets(cx);
    }

    /// Height the block's input needs for its text.
    ///
    /// The input lays out inside the height it is given, so the height has to
    /// be known before layout: it is estimated by wrapping the text the way
    /// the text system will, reconciled with what the last layout produced,
    /// and widened by the inset the input keeps for itself.
    pub(crate) fn block_height(&self, ix: usize, layout: &BlockLayout, cx: &App) -> Pixels {
        self.blocks[ix]
            .fit
            .height(self.block_text_height(ix, layout, cx))
    }

    // ------------------------------------------------------------- rendering

    fn block_context(&self, ix: usize, cx: &Context<Self>) -> BlockContext<'_> {
        let block = &self.blocks[ix];
        BlockContext {
            id: block.id,
            ix,
            grid: self.grids.get(&block.id),
            reveal_controls: self.always_show_gutter,
            line_height: self.line_height_at(ix, cx),
            leading_width: self.layout_at(ix, cx).leading_width,
            wide_room: self.wide_room(cx),
            reach_right: std::cell::Cell::new(px(0.)),
            column_width: self.wrap_width,
            theme: super::theme::EditorTheme::shared(cx),
            attrs: &block.attrs,
            text: &block.text,
            indent: block.indent,
            focused: self.editable && self.focused == Some(block.id),
            selected: self.selected.contains(&block.id),
            editable: self.editable,
            cell_range: self
                .cell_range
                .as_ref()
                .filter(|range| range.block == block.id)
                .map(|range| (range.anchor, range.head)),
            ordinal: self.list_ordinal(ix),
            editor: cx.entity().downgrade(),
        }
    }

    fn render_text(&self, ix: usize, layout: &BlockLayout, cx: &mut Context<Self>) -> AnyElement {
        let block = &self.blocks[ix];
        let family = layout.family(cx.editor_theme(), cx.theme());
        let mut color = cx.theme().foreground;
        color.a *= layout.text_opacity;

        let Some(state) = block.state.clone() else {
            return self.render_static_text(ix, layout, family, color, cx);
        };

        let height = self.block_height(ix, layout, cx);
        let p = crate::theme::Palette::current(cx);
        let inline_sel_bounds = if p.dark && self.focused == Some(block.id) {
            let state = state.read(cx);
            let range = state.selected_range();
            let line_h = state.line_height().unwrap_or_else(|| layout.line_height_px());
            (!range.is_empty())
                .then(|| state.range_to_bounds(&range))
                .flatten()
                .filter(|b| b.size.height <= line_h * 1.5)
        } else {
            None
        };
        let inline_sel_color = cx.theme().selection.alpha(0.24);

        // An input insets its own text, so the block pulls the box back by
        // however much that turned out to be, and its first glyph lands on
        // the corner the layout gave it — beside the marker, inside the quote
        // bar, level with the block above.
        let lead = block.fit.lead();
        let right_pad = cx.editor_theme().input_pad_x + px(10.);
        h_flex()
            .w_full()
            .items_start()
            .child(self.slot_probe(block.id, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(0.))
                    .ml(-lead.x)
                    .mr(-right_pad)
                    .mt(-lead.y)
                    .mb(-(block.fit.inset() - lead.y))
                    .when_some(inline_sel_bounds, |this, sel_bounds| {
                        this.child(
                            canvas(
                                move |_, _, _| {},
                                move |_, _, window, _| {
                                    window.paint_quad(gpui_kit::fill(sel_bounds, inline_sel_color).corner_radii(px(3.)));
                                },
                            )
                            .absolute()
                            .size_full(),
                        )
                    })
                    .child(
                        Editor::new(&state)
                            // markview: the element sets the state's mode
                            // each frame; reading, it is read-only.
                            .readonly(!self.editable)
                            // markview: spelling fixes, then Cut, Copy, Paste.
                            .context_menu(self.text_menu_builder(block.id, cx))
                            .appearance(false)
                            .bordered(false)
                            .h(height)
                            .font_family(family)
                            .text_size(layout.text_size)
                            .font_weight(layout.font_weight)
                            .line_height(relative(layout.line_height))
                            .text_color(color),
                    ),
            )
            .into_any_element()
    }

    /// Lightweight static text rendering for blocks without a mounted `EditorState`.
    /// Visually matches the mounted `Editor` (font, size, weight, line height, color,
    /// inline marks, and placeholder), and lazily mounts + focuses on click in Edit mode.
    fn render_static_text(
        &self,
        ix: usize,
        layout: &BlockLayout,
        family: SharedString,
        color: gpui_kit::Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let block = &self.blocks[ix];
        let id = block.id;
        let line_height_px = layout.line_height_px();
        let min_h = (line_height_px * block.rows.max(1) as f32).max(line_height_px);
        let editor = cx.entity().downgrade();
        let editable = self.editable;

        let text_el: AnyElement = if block.text.is_empty() {
            let spec = self.spec_at(ix, cx);
            let show_placeholder = editable && spec.placeholder_always();
            if show_placeholder {
                div()
                    .w_full()
                    .text_color(cx.theme().muted_foreground)
                    .child(spec.placeholder(&block.attrs))
                    .into_any_element()
            } else {
                div().w_full().h(line_height_px).into_any_element()
            }
        } else {
            let text_len = block.text.len();
            let mut runs_meta = if block.links.is_empty() {
                block.marks.runs()
            } else {
                let mut marks = block.marks.clone();
                for (range, url) in &block.links {
                    marks.add(MarkKind::Link(url.clone()), range.clone());
                }
                marks.runs()
            };
            if layout.strikethrough {
                runs_meta = vec![(0..text_len, vec![MarkKind::Strike])];
            }

            let base_font = {
                let mut font = crate::theme::font(family.clone());
                font.weight = layout.font_weight;
                font
            };
            let mono_font = crate::theme::font(cx.theme().mono_font_family.clone());

            let make_run = |len: usize, kinds: &[MarkKind]| -> gpui_kit::TextRun {
                let style = highlight_style(kinds, cx);
                let mut font = if kinds.contains(&MarkKind::Code) {
                    mono_font.clone()
                } else {
                    base_font.clone()
                };
                if let Some(weight) = style.font_weight {
                    font.weight = weight;
                }
                if let Some(fs) = style.font_style
                    && fs != FontStyle::Oblique
                {
                    font.style = fs;
                }
                gpui_kit::TextRun {
                    len,
                    font,
                    color: style.color.unwrap_or(color),
                    background_color: style.background_color,
                    underline: style.underline,
                    strikethrough: style.strikethrough,
                }
            };

            let mut text_runs: Vec<gpui_kit::TextRun> = Vec::with_capacity(runs_meta.len() * 2 + 1);
            let mut cursor = 0usize;
            for (range, kinds) in &runs_meta {
                let start = range.start.min(text_len);
                let end = range.end.min(text_len);
                if start > cursor {
                    text_runs.push(make_run(start - cursor, &[]));
                }
                if end > start {
                    text_runs.push(make_run(end - start, kinds));
                }
                cursor = cursor.max(end);
            }
            if cursor < text_len {
                text_runs.push(make_run(text_len - cursor, &[]));
            }
            if text_runs.is_empty() {
                text_runs.push(make_run(text_len, &[]));
            }

            let text = SharedString::from(block.text.clone());
            gpui_kit::StyledText::new(text)
                .with_runs(text_runs)
                .into_any_element()
        };

        div()
            .w_full()
            .min_h(min_h)
            .font_family(family)
            .text_size(layout.text_size)
            .font_weight(layout.font_weight)
            .line_height(relative(layout.line_height))
            .text_color(color)
            .when(editable, |this| {
                this.cursor_text().on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    move |_, window, cx| {
                        let _ = editor.update(cx, |this, cx| {
                            this.focus_block(id, Caret::End, window, cx);
                        });
                    },
                )
            })
            .child(text_el)
            .into_any_element()
    }

    /// A zero-sized element at the corner the layout gave the block, so the
    /// distance from there to the first glyph can be measured rather than
    /// assumed.
    fn slot_probe(&self, id: BlockId, cx: &mut Context<Self>) -> AnyElement {
        let editor = cx.entity().downgrade();
        canvas(
            move |bounds, _window, cx| {
                let _ = editor.update(cx, |this, _| {
                    this.text_slots.insert(id, bounds.origin);
                });
            },
            |_, _, _, _| {},
        )
        .w(px(0.))
        .h(px(0.))
        .flex_none()
        .into_any_element()
    }

    fn render_block(&self, ix: usize, in_flow: bool, page_key: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let spec = self.spec_at(ix, cx);
        let layout = spec.layout(&self.blocks[ix].attrs, cx.editor_theme());
        let id = self.blocks[ix].id;
        let indent = self.blocks[ix].indent;

        let (body, reach) = {
            let ctx = self.block_context(ix, cx);
            let body = spec.render_body(&ctx, window, cx);
            (body, ctx.reach_right.get())
        };
        let content = match body {
            Some(body) => body,
            None => self.render_text(ix, &layout, cx),
        };

        let leading = {
            let ctx = self.block_context(ix, cx);
            spec.render_leading(&ctx, window, cx)
        };

        let inner = h_flex()
            .w_full()
            .items_start()
            .when_some(leading, |this, leading| this.child(leading))
            .child(div().flex_1().min_w(px(0.)).child(content))
            .into_any_element();

        let wrapped = {
            let ctx = self.block_context(ix, cx);
            spec.wrap(&ctx, inner, window, cx)
        };

        // The text wrapper cancels the input's inset on both sides, so a
        // block occupies exactly its text and these margins are the ones the
        // layout asks for, with nothing to trim back.
        let margin_top = self.row_margin_top(ix, &layout, cx);

        let selected = self.selected.contains(&id);
        let probe = self.bounds_probe(id, self.row_key(ix), page_key, in_flow, cx);
        // markview: the gutter sits in the margin, out of the layout, so
        // leaving it out while reading moves nothing.
        let gutter = self.editable.then(|| self.render_gutter(ix, window, cx));
        let indicator = self.drop_indicator(ix, cx).filter(|_| self.editable);
        // markview: in Preview mode, only headings use `group_hover` on the
        // block group (for their `#` copy-link anchor in `blocks.rs`).
        // Skipping `.group(...)` on all other blocks avoids per-frame
        // hover-group tracking across the document on scroll/pointer move.
        let needs_group =
            self.editable || self.blocks[ix].ty.as_ref() == super::block::types::HEADING;

        div()
            .id(("block", id.0 as usize))
            .test_support()
            .child(probe)
            .when(needs_group, |this| this.group(group_name(id)))
            .relative()
            // markview: no `w_full` — stretched by the column instead, the
            // row's negative left margin widens it rather than pulling its
            // right edge in, so the text column is the full reading width.
            .mt(margin_top)
            .mb(layout.margin_bottom)
            // The row reaches into the left margin so hovering it covers the
            // gutter controls, which live in that reach.
            .ml(-cx.editor_theme().gutter_controls_width)
            .pl(cx.editor_theme().gutter_controls_width
                + cx.editor_theme().indent_width * indent as f32)
            // markview: and into the right margin as far as the block's body
            // reaches there (a wide table and its add-column bar), so
            // hovering any of it keeps the controls showing.
            .mr(-(cx.editor_theme().rems(1.25) + reach))
            .pr(cx.editor_theme().rems(1.25) + reach)
            .children(gutter)
            .child(
                // The tint belongs to the block, not to the gutter the row
                // reaches into, so it goes on the content rather than the row.
                div()
                    .w_full()
                    .when(selected, |this| {
                        let p = crate::theme::Palette::current(cx);
                        let alpha = if p.dark { 0.45 } else { 0.30 };
                        this.rounded(cx.editor_theme().radius_sm)
                            .bg(cx.theme().selection.alpha(alpha))
                    })
                    .child(wrapped),
            )
            .children(indicator)
            .into_any_element()
    }

    /// The space above a block's row: none for the first, the list gap
    /// between items of one list, else what its layout asks for.
    fn row_margin_top(&self, ix: usize, layout: &super::block::BlockLayout, cx: &App) -> Pixels {
        if ix == 0 {
            px(0.)
        } else if layout.collapse_with_siblings && self.blocks[ix - 1].ty == self.blocks[ix].ty {
            cx.editor_theme().list_item_gap
        } else {
            layout.margin_top
        }
    }

    /// markview: what a row's height depends on in the row itself, hashed:
    /// its type, text, attributes, indent and wrapped rows. A row whose key
    /// changed is laid out again before it may stand in as a placeholder.
    /// Only rows near the screen are checked (see `row_plan`); the column
    /// and the type scale are [`Self::page_key`].
    fn row_key(&self, ix: usize) -> u64 {
        use std::hash::{Hash, Hasher};
        let block = &self.blocks[ix];
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        block.ty.hash(&mut hasher);
        block.text.hash(&mut hasher);
        block.indent.hash(&mut hasher);
        block.rows.hash(&mut hasher);
        f32::from(block.fit.inset()).to_bits().hash(&mut hasher);
        let attrs = &block.attrs;
        (attrs.level, attrs.checked, attrs.collapsed, attrs.start).hash(&mut hasher);
        (&attrs.language, &attrs.src, &attrs.alt, &attrs.emoji).hash(&mut hasher);
        let mut extra = 0u64;
        for (key, value) in &attrs.extra {
            let mut entry = std::collections::hash_map::DefaultHasher::new();
            (key, value).hash(&mut entry);
            extra ^= entry.finish();
        }
        extra.hash(&mut hasher);
        hasher.finish()
    }

    /// markview: what every row's height depends on besides itself: the
    /// column width, the type scale and the faces. A row measured under
    /// another page key stands in at that height only as a guess.
    fn page_key(&self, cx: &App) -> u64 {
        use std::hash::{Hash, Hasher};
        let theme = cx.editor_theme();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        f32::from(self.wrap_width).to_bits().hash(&mut hasher);
        f32::from(theme.page_width).to_bits().hash(&mut hasher);
        f32::from(theme.text_size).to_bits().hash(&mut hasher);
        f32::from(theme.code_text_size).to_bits().hash(&mut hasher);
        (&theme.body_font, &theme.heading_font).hash(&mut hasher);
        hasher.finish()
    }

    /// markview: where each shown row sits on the page this frame, from
    /// what is known of the heights above it. A row measured under the
    /// current [`Self::page_key`] stands at that height; any other at its
    /// last height, or a guess from its wrapped lines. Nothing here reads a
    /// row's text, so a frame costs the same whatever the document's length.
    fn row_extents(&self, visible: &[usize], page_key: u64, cx: &App) -> Vec<RowExtent> {
        let mut y = cx.editor_theme().page_padding;
        visible
            .iter()
            .map(|&ix| {
                let block = &self.blocks[ix];
                let layout = self.layout_at(ix, cx);
                let margin_top = self.row_margin_top(ix, &layout, cx);
                let known = self.rows.get(&block.id).copied();
                // The same twice in a row: an input settles its insets over
                // its first frames.
                let usable = known.filter(|row| row.settled && row.page == page_key);
                // markview: a text block's height is its wrapped text and
                // what surrounds it, and only the text changes with the
                // width. Its rows are counted without laying it out (see
                // `measure_rows`), so the block is known well enough to
                // stand in out of sight; it is measured exactly once it
                // comes near the screen, and `keep_anchor` absorbs the
                // difference. Anything else (an image, a table, a diagram)
                // has to be laid out to be known.
                let estimable = Self::estimable(&block.ty);
                let height = match (usable, known) {
                    (Some(row), _) => row.height,
                    (None, Some(row)) if estimable => row.height - row.text + self.text_estimate(ix, &layout, cx),
                    (None, None) if estimable => match self.chrome_hints.get(&block.ty) {
                        Some(chrome) => self.text_estimate(ix, &layout, cx) + *chrome,
                        None => self.block_height(ix, &layout, cx),
                    },
                    (None, Some(row)) => row.height,
                    (None, None) => self.block_height(ix, &layout, cx),
                };
                let top = y + margin_top;
                y = top + height + layout.margin_bottom;
                RowExtent {
                    ix,
                    margin_top,
                    top,
                    height,
                    margin_bottom: layout.margin_bottom,
                    usable: usable.map(|row| row.key),
                    // A row measured before, at another width, stands in at
                    // that height until it comes near: an image or a table
                    // is about as tall at a nearby width, and laying every
                    // one of them out again on each width change is what
                    // made resizing slow.
                    needs_layout: known.is_none() && !estimable,
                }
            })
            .collect()
    }

    /// markview: whether a block of type `ty` is its text and a frame that
    /// does not change with the width (see `row_extents`).
    fn estimable(ty: &BlockType) -> bool {
        use super::block::types;
        [
            types::PARAGRAPH,
            types::HEADING,
            types::BULLET_LIST,
            types::ORDERED_LIST,
            types::TASK_LIST,
            types::BLOCKQUOTE,
            types::CODE_BLOCK,
            types::CALLOUT,
            types::TOGGLE,
            types::HORIZONTAL_RULE,
        ]
        .contains(&ty.as_ref())
    }

    /// markview: block `ix`'s text height from its counted rows at the
    /// current width, without laying it out.
    fn text_estimate(&self, ix: usize, layout: &BlockLayout, cx: &App) -> Pixels {
        let line_height = self.blocks[ix]
            .state
            .as_ref()
            .and_then(|s| s.read(cx).line_height())
            .unwrap_or_else(|| layout.line_height_px());
        line_height * self.blocks[ix].rows.max(1) as f32
    }

    /// markview: keep the row at the top of the view where it is. Rows
    /// above it that were standing in at a guessed height (a new document,
    /// a new column width) change height as they are measured; the page is
    /// scrolled by as much, so what the reader is looking at never moves.
    /// The row is found where it was painted last frame, after any scrolling
    /// since.
    ///
    /// Only a row whose place on the page moved since the last frame is
    /// held: `row_extents` adds up heights and margins the layout rounds to
    /// whole device pixels, so a row's computed top can sit a pixel or so
    /// off where it lands. Corrected every frame, that difference moved the
    /// page by it each frame, for ever (a stopped page crept a pixel per
    /// redraw); with nothing above the row changed, the frame lays out as
    /// the last one did and there is nothing to hold.
    fn keep_anchor(&mut self, extents: &[RowExtent], extents_changed: bool) {
        if !extents_changed && !self.laid_tops.is_empty() {
            return;
        }
        let viewport = self.page_scroll.bounds();
        let mut wanted_scroll = None;
        if viewport.size.height > px(0.) && self.pending_scroll.is_none() {
            let offset = self.page_scroll.offset();
            // How far the page scrolled down since it was painted: the point at
            // the top of the view now was this much lower then.
            let scrolled = self.painted_offset - offset.y;
            let line = viewport.top() + scrolled;
            let anchor = extents.iter().find_map(|row| {
                let id = self.blocks[row.ix].id;
                let bounds = self.block_bounds.get(&id)?;
                (bounds.bottom() > line).then(|| (id, row.top, line - bounds.top()))
            });
            if let Some((id, top, into)) = anchor {
                let moved = self
                    .laid_tops
                    .get(&id)
                    .is_none_or(|&laid| (laid - top).abs() > px(0.01));
                if moved {
                    let wanted = (-(top + into)).min(px(0.));
                    if (wanted - offset.y).abs() > px(0.5) {
                        wanted_scroll = Some(gpui_kit::point(offset.x, wanted));
                    }
                }
            }
        }
        self.laid_tops.clear();
        self.laid_tops
            .reserve(extents.len().saturating_sub(self.laid_tops.len()));
        self.laid_tops
            .extend(extents.iter().map(|row| (self.blocks[row.ix].id, row.top)));
        if let Some(point) = wanted_scroll {
            self.page_scroll.set_offset(point);
        }
    }

    /// markview: how each shown row is drawn this frame. Rows within a
    /// little of the viewport are drawn ([`Row::Draw`]), as are the focused
    /// and selected blocks and the block a scroll is waiting for; the rest
    /// stand in as empty space their height ([`Row::StandIn`]).
    ///
    /// A row whose height is not known (a new document, a new column width)
    /// stands in at a guess, and up to [`MEASURE_BATCH`] such rows per frame,
    /// top down, are laid out out of sight to learn theirs
    /// ([`Row::Measure`], twice each, as a height only counts once it comes
    /// out the same two frames running). Measuring waits while the column is
    /// still changing width, and takes bigger batches while a scroll waits
    /// for the rows above its target. A long document is so measured over
    /// its first frames instead of laid out whole in one.
    /// Also returns the index of the first shown row still unmeasured after
    /// this frame, `usize::MAX` when none is.
    fn row_plan(&self, extents: &[RowExtent], cx: &App) -> (Vec<Row>, usize) {
        let _ = cx;
        let viewport = self.page_scroll.bounds();
        // Before the page has laid out once, assume a tall window at the top.
        let (top, height) = if viewport.size.height > px(0.) {
            (-self.page_scroll.offset().y, viewport.size.height)
        } else {
            (px(0.), px(FIRST_VIEWPORT))
        };
        let (near_top, near_bottom) = (top - height * NEAR_ABOVE, top + height * (1. + NEAR_BELOW));
        let waiting_for = self.pending_scroll.map(|(ix, _, _)| ix);
        let mut budget = if waiting_for.is_some() {
            MEASURE_BATCH_WAITING
        } else if self.width_settle < WIDTH_SETTLE_FRAMES {
            0
        } else {
            MEASURE_BATCH
        };
        let mut unmeasured_from = usize::MAX;
        let plan = extents
            .iter()
            .map(|row| {
                let ix = row.ix;
                let block = &self.blocks[ix];
                let forced = self.focused == Some(block.id)
                    || self.selected.contains(&block.id)
                    || self.focused_cell.is_some_and(|(id, _)| id == block.id)
                    || waiting_for == Some(ix);
                let far = row.top + row.height < near_top || row.top > near_bottom;
                // Far off, a measured row is taken as it was: nothing changes
                // a row out of sight but an edit, and an edit draws its row.
                // Near the screen it is checked against what it holds now.
                // markview: far off, a text row is taken at its estimate.
                let measured = match row.usable {
                    Some(_) if far => true,
                    Some(key) => key == self.row_key(ix),
                    None => far && !row.needs_layout,
                };
                let stand_in = Row::StandIn(row.margin_top + row.height + row.margin_bottom);
                match measured {
                    true if far && !forced => stand_in,
                    true => Row::Draw,
                    false if !far || forced => Row::Draw,
                    false if budget > 0 => {
                        // markview: a table lays out an input per cell.
                        let cost = self.grids.get(&block.id).map_or(1, |grid| grid.rows() * grid.columns()).max(1);
                        budget = budget.saturating_sub(cost);
                        Row::Measure
                    }
                    false => {
                        unmeasured_from = unmeasured_from.min(ix);
                        stand_in
                    }
                }
            })
            .collect();
        (plan, unmeasured_from)
    }

    /// Whether a block is being rendered at all — a block inside a collapsed
    /// toggle is not, and nothing may be anchored to it.
    pub(crate) fn block_is_on_screen(&self, id: BlockId) -> bool {
        self.index_of(id).is_some_and(|ix| self.is_visible(ix))
    }

    /// Where a block sits on screen as of the last frame.
    ///
    /// The origin is the block's *content* corner — past the gutter the row
    /// reaches into and past any indent — while the size is the row's, which
    /// includes that reach. Consumers here use the origin and the height.
    pub fn block_bounds(&self, id: BlockId) -> Option<Bounds<Pixels>> {
        self.block_bounds.get(&id).copied()
    }

    /// markview: the space under the last block: enough that the last line
    /// can be scrolled up to the top of the view, never less than the
    /// theme's own bottom margin.
    fn overscroll(&self, cx: &App) -> Pixels {
        let theme = cx.editor_theme();
        let line = theme.text_size * theme.line_height;
        let view = self.page_scroll.bounds().size.height;
        (view - line - theme.page_padding).max(theme.page_bottom)
    }

    /// An invisible element that reports how wide the content column came out,
    /// which is the width text wraps at before a block has laid out once,
    /// and (markview) the scroll offset the frame is painted at.
    fn column_probe(&self, cx: &mut Context<Self>) -> AnyElement {
        let editor = cx.entity().downgrade();
        canvas(
            move |bounds, _window, cx| {
                _ = editor.update(cx, |this, cx| {
                    this.painted_offset = this.page_scroll.offset().y;
                    if (this.wrap_width - bounds.size.width).abs() <= px(0.5) {
                        return;
                    }
                    this.wrap_width = bounds.size.width;
                    // markview: text wraps differently at a new width. Each
                    // row counts its wrapped lines again when it is next drawn
                    // (`rows_stale`), and rows out of sight are measured once
                    // the width holds still, so a frame of a resize costs
                    // what is on screen, not the whole document.
                    this.width_settle = 0;
                    cx.notify();
                });
            },
            |_, _, _, _| {},
        )
        .w_full()
        .h(px(0.))
        .into_any_element()
    }

    /// An invisible element that reports where the block landed, which is how
    /// a pointer position becomes a block.
    /// markview: `in_flow` is false for a row laid out in the measuring
    /// layer, whose position is not where the block is.
    fn bounds_probe(&self, id: BlockId, key: u64, page: u64, in_flow: bool, cx: &mut Context<Self>) -> AnyElement {
        let editor = cx.entity().downgrade();
        canvas(
            move |bounds, _window, cx| {
                let _ = editor.update(cx, |this, cx| {
                    if in_flow {
                        this.block_bounds.insert(id, bounds);
                    }
                    let Some(ix) = this.blocks.iter().position(|b| b.id == id) else { return };
                    let text_key = Self::text_key(&this.blocks[ix]);
                    this.laid_at.insert(id, (this.wrap_width, text_key));
                    let height = bounds.size.height;
                    let prev = this.rows.get(&id).copied();
                    let settled = prev.is_some_and(|row| {
                        row.key == key && row.page == page && (row.height - height).abs() < px(0.01)
                    });
                    let layout = this.layout_at(ix, cx);
                    let text = this.text_estimate(ix, &layout, cx);
                    if settled && Self::estimable(&this.blocks[ix].ty) {
                        let new_chrome = (height - text).max(px(0.));
                        let prev_chrome = this.chrome_hints.get(&this.blocks[ix].ty).copied();
                        if prev_chrome.is_none_or(|c| (c - new_chrome).abs() >= px(0.01)) {
                            this.chrome_hints.insert(this.blocks[ix].ty.clone(), new_chrome);
                            this.layout_version = this.layout_version.wrapping_add(1);
                        }
                    }
                    let next = RowMeasure { height, key, page, settled, text };
                    let row_changed = prev.is_none_or(|r| {
                        (r.height - next.height).abs() >= px(0.01)
                            || r.key != next.key
                            || r.page != next.page
                            || r.settled != next.settled
                            || (r.text - next.text).abs() >= px(0.01)
                    });
                    if row_changed {
                        this.rows.insert(id, next);
                        this.layout_version = this.layout_version.wrapping_add(1);
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// Ordinal of an ordered-list item within its run at the same indent.
    fn list_ordinal(&self, ix: usize) -> usize {
        let block = &self.blocks[ix];
        let mut n = block.attrs.start.unwrap_or(1);
        for prev in self.blocks[..ix].iter().rev() {
            if prev.indent < block.indent {
                break;
            }
            if prev.indent > block.indent {
                continue;
            }
            if prev.ty == block.ty {
                n += 1;
                if let Some(start) = prev.attrs.start {
                    return n + start - 1;
                }
            } else {
                break;
            }
        }
        n
    }
}

/// Where a caret lands when focus moves to a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caret {
    Start,
    End,
    At(usize),
}

pub(crate) fn group_name(id: BlockId) -> SharedString {
    SharedString::from(format!("block-{}", id.0))
}

thread_local! {
    static COPIED_CODE: std::cell::RefCell<HashMap<(gpui_kit::EntityId, BlockId), u64>> =
        std::cell::RefCell::new(HashMap::new());
    static COPIED_HEADING: std::cell::RefCell<HashMap<(gpui_kit::EntityId, BlockId), u64>> =
        std::cell::RefCell::new(HashMap::new());
    static NEXT_COPY_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

fn next_copy_gen() -> u64 {
    NEXT_COPY_GEN.with(|cell| {
        let current = cell.get();
        cell.set(current.wrapping_add(1));
        current
    })
}

fn mark_copied_code(editor_id: gpui_kit::EntityId, id: BlockId) -> u64 {
    let gen_id = next_copy_gen();
    COPIED_CODE.with(|map| {
        map.borrow_mut().insert((editor_id, id), gen_id);
    });
    gen_id
}

fn clear_copied_code(editor_id: gpui_kit::EntityId, id: BlockId, gen_id: u64) {
    COPIED_CODE.with(|map| {
        let mut map = map.borrow_mut();
        if map.get(&(editor_id, id)) == Some(&gen_id) {
            map.remove(&(editor_id, id));
        }
    });
}

pub(crate) fn is_code_copied(editor_id: gpui_kit::EntityId, id: BlockId) -> bool {
    COPIED_CODE.with(|map| map.borrow().contains_key(&(editor_id, id)))
}

fn mark_copied_heading(editor_id: gpui_kit::EntityId, id: BlockId) -> u64 {
    let gen_id = next_copy_gen();
    COPIED_HEADING.with(|map| {
        map.borrow_mut().insert((editor_id, id), gen_id);
    });
    gen_id
}

fn clear_copied_heading(editor_id: gpui_kit::EntityId, id: BlockId, gen_id: u64) {
    COPIED_HEADING.with(|map| {
        let mut map = map.borrow_mut();
        if map.get(&(editor_id, id)) == Some(&gen_id) {
            map.remove(&(editor_id, id));
        }
    });
}

pub(crate) fn is_heading_copied(editor_id: gpui_kit::EntityId, id: BlockId) -> bool {
    COPIED_HEADING.with(|map| map.borrow().contains_key(&(editor_id, id)))
}

/// Turn a run's marks into the style the decoration layer paints.
pub(crate) fn highlight_style(kinds: &[MarkKind], cx: &App) -> HighlightStyle {
    let mut style = HighlightStyle::default();
    for kind in kinds {
        match kind {
            MarkKind::Bold => style.font_weight = Some(FontWeight::BOLD),
            MarkKind::Italic => style.font_style = Some(FontStyle::Italic),
            MarkKind::Underline => {
                style.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                })
            }
            MarkKind::Strike => {
                style.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                })
            }
            MarkKind::Code => {
                style.background_color = Some(cx.editor_theme().code_background);
                style.color = Some(cx.editor_theme().code_foreground);
            }
            MarkKind::Link(_) => {
                style.color = Some(cx.theme().link);
                style.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                });
            }
            MarkKind::Highlight(color) => {
                style.background_color = Some(cx.editor_theme().highlight_fill(*color))
            }
            MarkKind::TextColor(color) => style.color = cx.editor_theme().text_color(*color),
            MarkKind::Mention(_) => {
                style.color = Some(cx.theme().primary);
                style.background_color = Some(cx.theme().accent);
            }
            MarkKind::Comment(_) => {
                style.background_color = Some(cx.editor_theme().comment_fill);
                style.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(cx.editor_theme().comment_accent),
                    wavy: false,
                });
            }
            MarkKind::Superscript | MarkKind::Subscript => {}
        }
    }
    // markview: code is set in the code font (see vendor/gpui-base), which
    // a run asks for with the oblique style; it outranks italic.
    if kinds.contains(&MarkKind::Code) {
        style.font_style = Some(FontStyle::Oblique);
    }
    style
}

impl EventEmitter<DocumentChanged> for NotionEditor {}

impl NotionEditor {
    /// markview: say the document changed, once per update however many
    /// blocks the change touched. The host serializes the whole document on
    /// each event, so a paste of N blocks used to serialize it 2N times.
    pub(crate) fn document_changed(&mut self, cx: &mut Context<Self>) {
        self.layout_version = self.layout_version.wrapping_add(1);
        if std::mem::replace(&mut self.change_pending, true) {
            return;
        }
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = this.update(cx, |editor, cx| {
                editor.change_pending = false;
                editor.spell_changed(cx);
                cx.emit(DocumentChanged);
            });
        });
    }
}
impl EventEmitter<LinkClicked> for NotionEditor {}

impl Focusable for NotionEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// markview: how a frame shows a block row.
enum Row {
    /// Laid out and drawn.
    Draw,
    /// Laid out out of sight, to learn its height.
    Measure,
    /// Not laid out: empty space this tall, margins included.
    StandIn(Pixels),
}

/// markview: what a row's last layout learned: its height, under which
/// [`NotionEditor::row_key`] and [`NotionEditor::page_key`], and whether it
/// came out the same the frame before.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RowMeasure {
    height: Pixels,
    key: u64,
    page: u64,
    settled: bool,
    /// The block's text height by [`NotionEditor::text_estimate`] when it
    /// was measured; the rest of `height` is what surrounds the text.
    text: Pixels,
}

/// markview: a shown row's place on the page this frame (see
/// `NotionEditor::row_extents`): its margins, the top of its box, its
/// height, and the row key it was measured with when it was measured under
/// this page key.
struct RowExtent {
    ix: usize,
    margin_top: Pixels,
    top: Pixels,
    height: Pixels,
    margin_bottom: Pixels,
    usable: Option<u64>,
    /// No measure under this page key, and none can be worked out from its
    /// text: out of sight it has to be laid out to learn its height.
    needs_layout: bool,
}

/// markview: how many rows out of sight one frame lays out to learn their
/// heights (see `NotionEditor::row_plan`), and how many while a scroll
/// waits for them. A table counts as one row per cell.
const MEASURE_BATCH: usize = 60;
/// markview: how many rows out of sight one frame counts again after the
/// width changed (see `render`).
const RECOUNT_BATCH: usize = 500;
const MEASURE_BATCH_WAITING: usize = 400;
/// markview: how much beyond the viewport is drawn, in viewport heights,
/// above and below. Rows there are laid out at their real heights before
/// they scroll in.
const NEAR_ABOVE: f32 = 0.1;
const NEAR_BELOW: f32 = 0.2;
/// markview: frames the column must keep its width before rows out of
/// sight are measured at it.
const WIDTH_SETTLE_FRAMES: u8 = 3;
/// markview: where the measuring layer sits, far above the page.
const MEASURE_LAYER_TOP: f32 = -100_000.;
/// markview: the viewport height assumed before the page has laid out.
const FIRST_VIEWPORT: f32 = 1200.;

impl Render for NotionEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_input_insets(window, cx);
        let in_a_block = self.refresh_focus(window, cx);
        self.fold_revealed_atom(cx);
        self.refresh_focused_cell(in_a_block, window, cx);
        self.keep_cell_range(cx);
        self.apply_pending_scroll(window);
        if !self.selection_toolbar_visible(cx) {
            self.toolbar_bounds = None;
        }
        self.width_settle = self.width_settle.saturating_add(1);

        let visible = self.visible_indices();
        // markview: text rows out of sight stand in at a height worked out
        // from their wrapped rows (see `row_extents`). Once the column holds
        // its width, rows counted at another one are counted again; it is
        // cheap (no shaping, no layout), but a long document is spread over
        // a few frames.
        if self.width_settle >= WIDTH_SETTLE_FRAMES {
            let mut budget = RECOUNT_BATCH;
            for &ix in &visible {
                if Self::estimable(&self.blocks[ix].ty) && self.rows_stale(ix) {
                    if budget == 0 {
                        window.request_animation_frame();
                        break;
                    }
                    budget -= 1;
                    self.recount_rows(ix, cx);
                }
            }
        }
        // markview: where every row sits, from the heights known so far;
        // the row at the top of the view stays put as they change.
        let page_key = self.page_key(cx);
        let extents_key = (self.layout_version, page_key, self.blocks.len(), visible.len());
        let extents_changed = self.cached_extents_key != Some(extents_key);
        if extents_changed {
            self.cached_extents = self.row_extents(&visible, page_key, cx);
            self.cached_extents_key = Some(extents_key);
        }
        let extents = std::mem::take(&mut self.cached_extents);
        self.keep_anchor(&extents, extents_changed);
        // Block bounds are re-reported by every block that lays out this
        // frame, so blocks that went away leave nothing behind.
        self.block_bounds.clear();
        self.source_popover = None;
        // markview: rows far from the screen stand in as one empty box per
        // run, as tall as they are.
        let (plan, unmeasured_from) = self.row_plan(&extents, cx);
        self.cached_extents = extents;
        self.unmeasured_from = unmeasured_from;
        if unmeasured_from != usize::MAX {
            // More rows to measure: the next frame takes the next batch.
            window.request_animation_frame();
        }
        self.placeheld.clear();
        let mut blocks: Vec<AnyElement> = Vec::new();
        // markview: rows laid out only to learn their heights go in a
        // layer of their own, out of the flow and never painted, so what
        // they turn out to be cannot move what is on screen; the next frame
        // places them, and `keep_anchor` holds the view still.
        let mut measuring: Vec<AnyElement> = Vec::new();
        let mut gap = px(0.);
        for (ix, row) in visible.into_iter().zip(plan) {
            // Out of sight, a row laid out only to be measured skips its
            // syntax colours; one coming into sight gets them.
            let id = self.blocks[ix].id;
            let defer = matches!(row, Row::Measure);
            if defer != self.highlighting_deferred.contains(&id) {
                if defer {
                    self.highlighting_deferred.insert(id);
                } else {
                    self.highlighting_deferred.remove(&id);
                }
                if let Some(state) = self.blocks[ix].state.clone() {
                    state.update(cx, |state, _| state.set_highlighting_deferred(defer));
                }
            }
            if !matches!(row, Row::StandIn(_)) {
                if !self.blocks[ix].fit.learned()
                    && let Some(hint) = self.fit_hints.get(&self.blocks[ix].ty)
                {
                    let hint = *hint;
                    self.blocks[ix].fit.adopt(&hint);
                }
                if self.rows_stale(ix) {
                    self.recount_rows(ix, cx);
                }
            }
            match row {
                Row::StandIn(extent) => {
                    self.placeheld.insert(id);
                    gap += extent;
                }
                Row::Measure => measuring.push(self.render_block(ix, false, page_key, window, cx)),
                Row::Draw => {
                    if gap > px(0.) {
                        blocks.push(div().flex_none().w_full().h(gap).into_any_element());
                        gap = px(0.);
                    }
                    blocks.push(self.render_block(ix, true, page_key, window, cx));
                }
            }
        }
        if gap > px(0.) {
            blocks.push(div().flex_none().w_full().h(gap).into_any_element());
        }
        self.measured_out_of_sight = measuring.len();
        let page_padding = cx.editor_theme().page_padding;
        let measuring = (!measuring.is_empty()).then(|| {
            v_flex()
                .absolute()
                .top(px(MEASURE_LAYER_TOP))
                .left(page_padding)
                .right(page_padding)
                .children(measuring)
        });

        let root = div()
            .id("editor")
            .test_support()
            .key_context(actions::CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);

        // The editing overlays: the `/` menu, the selection toolbar, the
        // link editor. None of them shows while reading.
        let overlays: Vec<AnyElement> = if self.editable {
            [
                self.render_suggestion_menu(window, cx),
                self.render_selection_toolbar(window, cx),
                self.render_link_editor(window, cx),
                self.render_comment_popover(window, cx),
            ]
            .into_iter()
            .flatten()
            .chain(self.render_context_menu(cx))
            .collect()
        } else {
            self.render_context_menu(cx).into_iter().collect()
        };
        let mut overlays = overlays;
        overlays.extend(self.render_lightbox(window, cx));
        overlays.extend(self.render_crop_editor(window, cx));
        let root = if self.editable {
            self.with_key_handlers(root, cx)
        } else {
            self.with_reading_key_handlers(root, cx)
        };
        // markview: Escape puts an image opened large back.
        let root = root.when(self.lightbox_is_open(), |root| {
            root.capture_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_lightbox(cx);
                    cx.stop_propagation();
                }
            }))
        });
        // markview: Enter keeps a crop, Escape drops it, arrows nudge it.
        let root = root.when(self.crop_editor_is_open(), |root| {
            root.capture_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                if this.crop_key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
        });
        let editable = self.editable;
        root
            // markview: reading, a click on a link follows it; editing, a
            // Ctrl-click does.
            .on_mouse_up(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, event: &gpui_kit::MouseUpEvent, _window, cx| {
                    this.follow_link_at_caret(event, cx)
                }),
            )
            // A click anywhere in the page dismisses an open suggestion menu,
            // the way clicking away from a popover closes it.
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    this.close_suggestion_menu(cx);
                    this.open_thread_for_press(event, window, cx);
                }),
            )
            // markview: first, so its window-wide listeners run after
            // everything else's: a drag that leaves the editor (over the top
            // bar, out of the window) still selects and scrolls.
            .child(self.drag_follower(cx))
            .capture_any_mouse_down(cx.listener(Self::on_page_mouse_down))
            .on_mouse_move(cx.listener(Self::on_page_mouse_move))
            .capture_any_mouse_up(cx.listener(Self::on_page_mouse_up))
            // A drag let go anywhere — over the margin, the trailing space,
            // another window — ends it. Bubble phase, so a row that was
            // dropped on has already taken the drop.
            .on_mouse_up(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, _, _window, cx| this.clear_drop_target(cx)),
            )
            .child(
                v_flex()
                    .id("page")
                    .size_full()
                    .overflow_y_scroll()
                    // markview: sideways input never moves the page. Without
                    // this GPUI turns a horizontal wheel or swipe into a
                    // vertical scroll here, so a swipe across a wide table
                    // scrolled the table and the page at once. With it, a
                    // trackpad gesture keeps to the axis it started on, as
                    // the table's own scroll does, so the two agree.
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.page_scroll)
                    // markview: the whole page tracks and takes a dragged
                    // block, so the gaps between blocks are drop targets too.
                    .on_drag_move(cx.listener(|this, event: &DragMoveEvent<DraggedBlock>, _, cx| {
                        this.on_drag_over_page(event, cx)
                    }))
                    .on_drop(cx.listener(|this, dragged: &DraggedBlock, _, cx| {
                        this.on_drop_block(dragged, cx)
                    }))
                    .items_center()
                    .child(
                        v_flex()
                            // `minmax(auto, 708px)`: the column gives way on a
                            // narrow window instead of running off it.
                            .w_full()
                            .max_w(cx.editor_theme().page_width)
                            .px(cx.editor_theme().page_padding)
                            .pt(cx.editor_theme().page_padding + px(44.))
                            .relative()
                            .child(self.column_probe(cx))
                            .children(blocks)
                            .children(measuring)
                            .child(
                                // Clicking the space under the document puts
                                // the caret in a trailing paragraph.
                                div()
                                    .id("trailing-space")
                                    .test_support()
                                    .w_full()
                                    // markview: room enough to scroll the
                                    // last line up to the top of the view,
                                    // as a code editor does.
                                    .h(self.overscroll(cx))
                                    .when(editable, |this| {
                                        this.cursor_text().on_click(cx.listener(|this, _, window, cx| {
                                            this.focus_trailing_block(window, cx)
                                        }))
                                    }),
                            ),
                    ),
            )
            .children(overlays)
    }
}

impl NotionEditor {
    /// Put the caret in the last block, appending a paragraph when the last
    /// block cannot hold one, the way clicking under a Notion page does.
    pub fn focus_trailing_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.blocks.len().saturating_sub(1);
        let textual = self
            .blocks
            .get(last)
            .map(|b| BlockRegistry::global(cx).get(&b.ty).caps().textual)
            .unwrap_or(false);
        let empty = self.blocks.get(last).map(|b| b.is_empty()).unwrap_or(true);

        if textual && empty {
            let id = self.blocks[last].id;
            self.focus_block(id, Caret::End, window, cx);
            return;
        }
        let id = self.insert_block(self.blocks.len(), BlockContent::paragraph(""), window, cx);
        self.focus_block(id, Caret::End, window, cx);
    }

    /// The editor's own focus handle, for node selection.
    pub(crate) fn focus_handle_for_editor(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    /// Ordinal helper used by list specs and tests.
    pub fn ordinal_at(&self, ix: usize) -> usize {
        self.list_ordinal(ix)
    }

    /// Type name of a block, for tests and hosts.
    pub fn block_type(&self, ix: usize) -> &str {
        self.blocks
            .get(ix)
            .map(|b| b.ty.as_ref())
            .unwrap_or(types::PARAGRAPH)
    }
}
