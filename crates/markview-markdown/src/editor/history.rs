//! Document-level undo and redo.
//!
//! Each block input keeps its own undo stack, but a Notion-like editor undoes
//! the document: splitting a block, turning it into a heading and typing into
//! it are all steps in one history. The editor therefore takes the `Undo` and
//! `Redo` actions for itself and replays whole-document snapshots.

use std::time::{Duration, Instant};

use gpui_kit::{Context, Focusable as _, Window};

use super::block::{BlockContent, BlockId};
use super::view::{Caret, NotionEditor};

/// Typing within this window of the last recorded step joins that step,
/// matching the grouping a text editor's own history uses.
const COALESCE: Duration = Duration::from_millis(500);

/// markview: a run of typing never grows past this, so one Ctrl+Z does not
/// take back a whole paragraph typed without a pause.
const MAX_RUN: Duration = Duration::from_secs(3);

/// markview: how many steps the history keeps. Each is a copy of the
/// document, so an unbounded history grew without end on a long session.
const MAX_STEPS: usize = 300;

/// The document as one undo step.
#[derive(Clone, Debug)]
pub struct Snapshot {
    blocks: Vec<BlockContent>,
    /// Block index and byte offset of the caret when the step was taken.
    caret: Option<(usize, usize)>,
    /// markview: the table cell that had the caret, by block index.
    cell: Option<(usize, super::grid::CellPosition)>,
    /// Comment threads, keyed by block *index*: restoring mints new block
    /// ids, so a thread that named a block by id would be orphaned.
    threads: Vec<(usize, super::comments::Thread)>,
}

/// Why a step is being recorded, which decides whether it joins the last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// A run of typing, coalesced by time.
    Typing,
    /// A structural change: always its own step.
    Structural,
}

#[derive(Default)]
pub struct History {
    past: Vec<Snapshot>,
    future: Vec<Snapshot>,
    last_recorded: Option<Instant>,
    last_step: Option<Step>,
    /// markview: when the current run of typing began, and in which block.
    run_started: Option<Instant>,
    run_block: Option<BlockId>,
    /// Set while a snapshot is being applied, so replaying does not record.
    replaying: bool,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    fn joins_last(&self, step: Step, block: Option<BlockId>) -> bool {
        if step != Step::Typing || self.last_step != Some(Step::Typing) {
            return false;
        }
        // markview: typing in another block, or for longer than a run may
        // last, starts a step of its own.
        self.run_block == block
            && self.run_started.is_some_and(|at| at.elapsed() < MAX_RUN)
            && self.last_recorded.is_some_and(|at| at.elapsed() < COALESCE)
    }
}

impl NotionEditor {
    /// Snapshot the document before a change, unless it joins the last step.
    pub(crate) fn record(&mut self, step: Step, cx: &Context<Self>) {
        self.record_with_caret(step, None, cx);
    }

    /// markview: record a step whose caret is known to the caller. Typing
    /// is recorded after the input has already changed, so the input's caret
    /// is where the typing ended; undo should put it where it began.
    pub(crate) fn record_with_caret(&mut self, step: Step, caret: Option<usize>, cx: &Context<Self>) {
        let block = self.focused_id();
        if self.history.replaying || self.history.joins_last(step, block) {
            self.history.last_recorded = Some(Instant::now());
            return;
        }
        let snapshot = self.snapshot(caret, cx);
        self.history.future.clear();
        self.history.last_recorded = Some(Instant::now());
        self.history.last_step = Some(step);
        self.history.run_started = Some(Instant::now());
        self.history.run_block = block;
        // markview: a command that records and then hands over to another
        // that records again (Enter on an empty nested item lifts it) took
        // two Ctrl+Z for one change. A step equal to the last one adds
        // nothing.
        if self.history.past.last().is_some_and(|top| top.blocks == snapshot.blocks) {
            return;
        }
        self.history.past.push(snapshot);
        if self.history.past.len() > MAX_STEPS {
            let excess = self.history.past.len() - MAX_STEPS;
            self.history.past.drain(..excess);
        }
    }

    /// markview: run `f` as part of the step already recorded.
    pub(crate) fn while_not_recording<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let was = std::mem::replace(&mut self.history.replaying, true);
        let result = f(self);
        self.history.replaying = was;
        result
    }

    fn snapshot(&self, caret: Option<usize>, cx: &Context<Self>) -> Snapshot {
        let caret = self.focused_id().and_then(|id| {
            let ix = self.index_of(id)?;
            let at = caret.unwrap_or_else(|| {
                self.blocks[ix]
                    .state
                    .as_ref()
                    .map_or(0, |s| s.read(cx).cursor())
            });
            Some((ix, at.min(self.blocks[ix].text.len())))
        });
        let threads = self
            .comment_threads()
            .iter()
            .filter_map(|thread| Some((self.index_of(thread.block())?, thread.clone())))
            .collect();
        let cell = self
            .focused_cell()
            .and_then(|(block, at)| Some((self.index_of(block)?, at)));
        Snapshot {
            blocks: self.content(),
            caret,
            cell,
            threads,
        }
    }

    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.snapshot(None, cx);
        // markview: a step that matches the document as it is would undo
        // nothing; skip it rather than make Ctrl+Z look broken.
        let previous = loop {
            let Some(previous) = self.history.past.pop() else {
                return;
            };
            if previous.blocks != current.blocks {
                break previous;
            }
        };
        self.history.future.push(current);
        self.restore(previous, window, cx);
    }

    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = self.history.future.pop() else {
            return;
        };
        let current = self.snapshot(None, cx);
        self.history.past.push(current);
        self.restore(next, window, cx);
    }

    fn restore(&mut self, snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        self.history.replaying = true;
        self.history.last_step = None;
        self.suggestion = None;
        self.link_editor = None;
        self.selected.clear();
        self.focused = None;

        // markview: change only what differs. Rebuilding every block gave
        // each a fresh input that had yet to measure itself, so the whole
        // page flickered through estimated heights and the scroll jumped
        // with them. Blocks equal at the start and end are kept as they
        // are; between them, a block of the same kind takes its new text in
        // place, and only the rest are replaced.
        let current = self.content();
        let target = snapshot.blocks;
        let prefix = current.iter().zip(&target).take_while(|(a, b)| a == b).count();
        let suffix = current[prefix..]
            .iter()
            .rev()
            .zip(target[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let old_middle = prefix..current.len() - suffix;
        let new_middle = prefix..target.len() - suffix;
        let grid = |ty: &str, cx: &Context<Self>| super::block::BlockRegistry::global(cx).get(ty).caps().grid;

        let mut ix = prefix;
        let mut removed = old_middle.start;
        for content in target[new_middle.clone()].iter().cloned() {
            let reusable = removed < old_middle.end
                && current[removed].ty == content.ty
                && current[removed].indent == content.indent
                && !grid(&content.ty, cx);
            if reusable {
                self.restore_block_in_place(ix, content, window, cx);
                removed += 1;
            } else {
                self.insert_block(ix, content, window, cx);
            }
            ix += 1;
        }
        // Whatever of the old middle was not reused sits after the new one.
        for _ in removed..old_middle.end {
            let id = self.blocks[ix].id;
            self.remove_block(id, cx);
        }
        let ids: Vec<BlockId> = self.blocks.iter().map(|block| block.id).collect();

        self.restore_comment_threads(&snapshot.threads, &ids);

        if let Some((ix, offset)) = snapshot.caret
            && let Some(id) = ids.get(ix).copied()
        {
            self.focus_block(id, Caret::At(offset), window, cx);
            // The inputs were only just created, so they reach the window's
            // focus tree on the next frame; focus again once they are there.
            if let Some(ix) = self.index_of(id)
                && let Some(state) = self.blocks[ix].state.as_ref()
            {
                let handle = state.focus_handle(cx);
                window.defer(cx, move |window, cx| handle.focus(window, cx));
            }
        } else if let Some((ix, at)) = snapshot.cell
            && let Some(id) = ids.get(ix).copied()
        {
            // markview: back into the cell the step was taken in; the
            // table may have just been rebuilt, so once its cells exist.
            self.focus_cell(id, at, window, cx);
            let this = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                let _ = this.update(cx, |editor, cx| editor.focus_cell(id, at, window, cx));
            });
        } else {
            // Keep the keyboard on the editor, so the next Ctrl+Z or
            // Ctrl+Shift+Z still reaches it.
            self.focus_handle.focus(window, cx);
        }
        self.history.replaying = false;
        cx.notify();
    }

    /// Give the block at `ix` the text, marks and attributes of `content`,
    /// which is of the block's own kind, keeping its input.
    fn restore_block_in_place(
        &mut self,
        ix: usize,
        content: BlockContent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.blocks[ix].id;
        if self.blocks[ix].text != content.text {
            self.set_block_text(ix, content.text, None, window, cx);
        }
        let block = &mut self.blocks[ix];
        block.attrs = content.attrs;
        block.marks = content.marks;
        block.marks.clamp(block.text.len());
        block.stored_marks = None;
        self.remeasure(id, cx);
        self.apply_decorations(id, cx);
    }
}
