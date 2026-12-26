//! markview: inline atoms — runs of a block's text drawn as something else.
//!
//! A host whose format keeps inline syntax as text (markview keeps an inline
//! image, `$math$`, a footnote reference or an escape as its Markdown
//! source) sets [`InlineAtoms`]. Every text block and table cell then asks
//! it, whenever its text or marks change, which runs are atoms and which bare
//! runs are links. Each atom is laid out as one inline token of the block's
//! input, drawn by the host's renderer over its source: the caret steps over
//! it whole, Backspace takes it whole, copying copies its source. Nothing
//! about it differs between reading and editing; while editing, a click on
//! one opens its source in place until the caret leaves it.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{EditorState, InlineToken, InlineTokenClickEvent, InlineTokenContext};
use gpui_kit::{AnyElement, App, Context, Entity, Global, SharedString, WeakEntity, Window};

use super::block::BlockId;
use super::mark::{MarkKind, MarkList};
use super::view::{Caret, LinkClicked, NotionEditor};

/// What [`InlineAtoms::scan`] finds in a block's text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AtomScan {
    /// Atoms, sorted and apart: the source range and the token drawn over it.
    pub tokens: Vec<(Range<usize>, InlineToken)>,
    /// Runs that are links without a link mark (bare URLs), and where they go.
    pub links: Vec<(Range<usize>, SharedString)>,
}

/// Where an atom is drawn.
pub struct AtomEnv {
    /// The folder of the file shown, for relative image paths.
    pub base: Option<String>,
}

pub type AtomRenderer = Rc<dyn Fn(&InlineTokenContext, &AtomEnv, &mut Window, &mut App) -> AnyElement>;

/// The host's inline atoms. Unset, a block's text is drawn as it is.
#[derive(Clone)]
pub struct InlineAtoms {
    pub scan: fn(&str, &MarkList) -> AtomScan,
    pub render: AtomRenderer,
}

impl Global for InlineAtoms {}

impl InlineAtoms {
    pub fn of(cx: &App) -> Option<Self> {
        cx.try_global::<Self>().cloned()
    }
}

/// The inline code and link runs of `marks`: atoms are never found in code,
/// and bare links never inside a link.
pub fn code_and_link_ranges(marks: &MarkList) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let mut code = Vec::new();
    let mut links = Vec::new();
    for mark in marks.iter() {
        match mark.kind {
            MarkKind::Code => code.push(mark.range.clone()),
            MarkKind::Link(_) => links.push(mark.range.clone()),
            _ => {}
        }
    }
    (code, links)
}

/// Install the host's renderer on a text input, with clicks reported to the
/// editor as atom clicks in that block (none for a table cell's).
pub(crate) fn present(
    state: &Entity<EditorState>,
    clicks: Option<(WeakEntity<NotionEditor>, BlockId)>,
    base: Rc<std::cell::RefCell<Option<String>>>,
    cx: &mut App,
) {
    let Some(atoms) = InlineAtoms::of(cx) else { return };
    let render = atoms.render.clone();
    let renderer: gpui_kit::base::input::InlineTokenRenderer = Rc::new(move |token, window, cx| {
        let env = AtomEnv { base: base.borrow().clone() };
        render(token, &env, window, cx)
    });
    let listener = clicks.map(|(editor, block)| {
        Rc::new(move |event: &InlineTokenClickEvent, window: &mut Window, cx: &mut App| {
            let (range, token) = (event.range(), event.token().clone());
            let _ = editor.update(cx, |editor, cx| editor.atom_clicked(block, range, token, window, cx));
        }) as gpui_kit::base::input::InlineTokenClickListener
    });
    state.update(cx, |state, _| state.pin_token_presentation(renderer, listener));
}

impl NotionEditor {
    /// Lay a block's atoms over its text. Called with its decorations, so
    /// whenever its text or marks change. Returns the bare links found.
    pub(crate) fn apply_atoms(&mut self, ix: usize, cx: &mut Context<Self>) -> Vec<(Range<usize>, SharedString)> {
        let Some(atoms) = InlineAtoms::of(cx) else { return Vec::new() };
        let block = &self.blocks[ix];
        let caps = super::block::BlockRegistry::global(cx).get(&block.ty).caps();
        let mut scan = if caps.textual && caps.marks && !caps.multiline {
            (atoms.scan)(&block.text, &block.marks)
        } else {
            AtomScan::default()
        };
        // The atom whose source is open stays text until the caret leaves.
        if let Some((id, open)) = &self.revealed_atom
            && *id == block.id
        {
            scan.tokens.retain(|(range, _)| !(range.start < open.end && open.start < range.end));
        }
        let tokens = scan.tokens;
        if let Some(state) = block.state.clone() {
            state.update(cx, |state, cx| {
                if state.set_derived_tokens(tokens) {
                    cx.notify();
                }
            });
        }
        scan.links
    }

    /// The source ranges of a block's atoms, as laid over its text.
    pub fn atom_ranges(&self, block: BlockId, cx: &App) -> Vec<Range<usize>> {
        self.block(block)
            .and_then(|b| b.state.as_ref())
            .map(|state| state.read(cx).derived_tokens().iter().map(|span| span.range()).collect())
            .unwrap_or_default()
    }

    /// An atom was clicked: a footnote reference scrolls to its note; while
    /// editing, anything else opens its source for editing.
    pub(crate) fn atom_clicked(
        &mut self,
        block: BlockId,
        range: Range<usize>,
        token: InlineToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if token.id().as_ref() == "footnote" {
            let label = token.label().to_string();
            if self.editable {
                // While editing a click is for the text; Ctrl+click follows,
                // as links do.
                if !window.modifiers().secondary(cx) {
                    return self.reveal_atom(block, range, window, cx);
                }
            }
            cx.emit(LinkClicked(format!("#fn-{label}").into()));
            return;
        }
        if self.editable {
            self.reveal_atom(block, range, window, cx);
        }
    }

    /// Show an atom's source as text, with the caret at its end (inside a
    /// formula's closing `$`), until the caret leaves it.
    pub(crate) fn reveal_atom(&mut self, block: BlockId, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(block) else { return };
        let text = &self.blocks[ix].text;
        let caret = if text[range.clone()].ends_with('$') && range.len() > 2 {
            range.end - text[range.clone()].len() + text[range.clone()].trim_end_matches('$').len()
        } else {
            range.end
        };
        self.revealed_atom = Some((block, range));
        self.apply_decorations(block, cx);
        self.focus_block(block, Caret::At(caret), window, cx);
        cx.notify();
    }

    /// Fold the open atom back once the caret has left it (or its block lost
    /// the caret). Checked every frame; cheap when nothing is open.
    pub(crate) fn fold_revealed_atom(&mut self, cx: &mut Context<Self>) {
        let Some((block, range)) = self.revealed_atom.clone() else { return };
        let inside = self.focused == Some(block)
            && self.block(block).is_some_and(|b| {
                let Some(state) = b.state.as_ref() else { return false };
                let caret = state.read(cx).selected_range();
                caret.start >= range.start && caret.end <= range.end
            });
        if inside {
            return;
        }
        self.revealed_atom = None;
        // A frame may not change what it is drawing: re-lay the block's
        // atoms after it.
        let editor = cx.entity();
        cx.defer(move |cx| {
            editor.update(cx, |editor, cx| {
                // A caret left inside would read as the atom selected.
                if let Some(state) = editor.block(block).and_then(|b| b.state.clone()) {
                    state.update(cx, |state, cx| {
                        let caret = state.selected_range();
                        let within = |at: usize| at > range.start && at < range.end;
                        if within(caret.start) || within(caret.end) {
                            state.set_selected_range(range.end..range.end, cx);
                        }
                    });
                }
                editor.apply_decorations(block, cx);
                cx.notify();
            });
        });
    }

    /// Keep the open atom's range on its text as the text is edited.
    pub(crate) fn remap_revealed_atom(&mut self, block: BlockId, edit: &super::mark::Edit) {
        let Some((id, range)) = &mut self.revealed_atom else { return };
        if *id != block {
            return;
        }
        if edit.range.start >= range.start && edit.range.end <= range.end {
            range.end = range.end - edit.range.len() + edit.new_len;
        } else if edit.range.end <= range.start {
            let shift = edit.new_len as isize - edit.range.len() as isize;
            range.start = (range.start as isize + shift) as usize;
            range.end = (range.end as isize + shift) as usize;
        } else if edit.range.start >= range.end {
        } else {
            self.revealed_atom = None;
        }
    }
}
