//! Markdown input rules — the shortcuts that turn typed text into nodes and
//! marks, matching Tiptap's StarterKit rules.
//!
//! Node rules come from the registered [`BlockSpec`]s, so a new node type
//! brings its own rule with it. Mark rules are listed here, matching the
//! template's regexes.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use gpui_kit::{App, Context, Window};
use regex::Regex;

use super::block::{BlockAttrs, BlockContent, BlockId, BlockRegistry};
use super::history::Step;
use super::mark::{Edit, MarkKind};
use super::view::{Caret, NotionEditor};

/// markview: what an automatic conversion replaced, so that Backspace right
/// after it puts back exactly what was typed (Tiptap's `undoInputRule`).
#[derive(Clone, Debug)]
pub(crate) struct RuleUndo {
    block: BlockId,
    /// The block's text and caret right after the rule; any other edit
    /// since voids the undo.
    after: String,
    caret_after: usize,
    before: BlockContent,
    caret_before: usize,
}

/// markview: a delimiter typed over selected text marks it instead of
/// replacing it, as Typora and Obsidian do.
fn wrapping_mark(typed: &str) -> Option<MarkKind> {
    Some(match typed {
        "`" => MarkKind::Code,
        "*" | "_" => MarkKind::Italic,
        "~" => MarkKind::Strike,
        "=" => MarkKind::Highlight(None),
        _ => return None,
    })
}

/// Compiled regexes, shared across blocks and edits.
fn regex_for(pattern: &str) -> Regex {
    static CACHE: OnceLock<Mutex<HashMap<String, Regex>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache.lock().unwrap();
    cache
        .entry(pattern.to_string())
        .or_insert_with(|| Regex::new(pattern).expect("input rule regex"))
        .clone()
}

/// An inline rule: `**bold**`, `` `code` `` and friends, applied when the
/// closing delimiter is typed.
struct InlineRule {
    /// Matched against the text before the caret; group 1 is the whole match
    /// including delimiters, group 2 the text to keep.
    pattern: &'static str,
    mark: fn() -> MarkKind,
}

const INLINE_RULES: &[InlineRule] = &[
    InlineRule {
        pattern: r"(?:^|\s)(\*\*(?P<body>[^*]+)\*\*)$",
        mark: || MarkKind::Bold,
    },
    InlineRule {
        pattern: r"(?:^|\s)(__(?P<body>[^_]+)__)$",
        mark: || MarkKind::Bold,
    },
    InlineRule {
        pattern: r"(?:^|\s)(~~(?P<body>[^~]+)~~)$",
        mark: || MarkKind::Strike,
    },
    InlineRule {
        pattern: r"(?:^|\s)(==(?P<body>[^=]+)==)$",
        mark: || MarkKind::Highlight(None),
    },
    InlineRule {
        pattern: r"(?:^|\s)(\*(?P<body>[^*\s][^*]*)\*)$",
        mark: || MarkKind::Italic,
    },
    InlineRule {
        pattern: r"(?:^|\s)(_(?P<body>[^_\s][^_]*)_)$",
        mark: || MarkKind::Italic,
    },
    InlineRule {
        pattern: r"(?:^|\s)(`(?P<body>[^`]+)`)$",
        mark: || MarkKind::Code,
    },
];

/// Smart punctuation, from the template's `Typography` extension.
const TYPOGRAPHY_RULES: &[(&str, &str)] = &[
    ("(c)", "©"),
    ("(C)", "©"),
    ("(r)", "®"),
    ("(R)", "®"),
    ("(tm)", "™"),
    ("(TM)", "™"),
    ("...", "…"),
    ("<-", "←"),
    ("->", "→"),
    ("--", "–"),
    ("!=", "≠"),
    ("<=", "≤"),
    (">=", "≥"),
    ("+/-", "±"),
];

impl NotionEditor {
    /// Convert a whole line that begins with a markdown prefix, the way a
    /// pasted document's lines are read. Unlike typing, the rest of the line
    /// is already there, so the rule only has to match its start.
    #[allow(dead_code)] // markview: pastes are read as Markdown instead.
    pub(crate) fn apply_markdown_prefix(
        &mut self,
        id: BlockId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ix) = self.index_of(id) else {
            return false;
        };
        if !self.spec_at(ix, cx).caps().input_rules {
            return false;
        }
        let text = self.blocks[ix].text.clone();

        for (_, rule) in BlockRegistry::global(cx).input_rules() {
            let pattern = rule.pattern.trim_end_matches('$');
            let regex = regex_for(pattern);
            let Some(caps) = regex.captures(&text) else {
                continue;
            };
            let Some(whole) = caps.get(0) else { continue };
            if whole.start() != 0 || whole.end() == 0 {
                continue;
            }
            let Some((ty, attrs)) = (rule.build)(&caps) else {
                continue;
            };
            if self.blocks[ix].ty == ty && self.blocks[ix].attrs == attrs {
                continue;
            }

            self.edit_block_text(ix, 0..whole.end(), "", Some(0), window, cx);
            self.set_block_type(id, ty, attrs, window, cx);
            return true;
        }
        false
    }

    /// Turn every `**bold**`, `*italic*`, `` `code` ``… in a pasted line into
    /// marks. Typing applies a rule as its closing delimiter goes in; a paste
    /// arrives whole, so the rules are searched for across the line.
    #[allow(dead_code)] // markview: pastes are read as Markdown instead.
    pub(crate) fn apply_pasted_inline_rules(
        &mut self,
        id: BlockId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(id) else { return };
        let caps = self.spec_at(ix, cx).caps();
        if !caps.input_rules || !caps.marks {
            return;
        }
        // Each pass removes a rule's delimiters, so this ends; the bound is
        // only a guard.
        for _ in 0..256 {
            let Some(ix) = self.index_of(id) else { return };
            let text = self.blocks[ix].text.clone();
            let found = INLINE_RULES.iter().find_map(|rule| {
                let caps = regex_for(rule.pattern.trim_end_matches('$')).captures(&text)?;
                let (whole, body) = (caps.get(1)?, caps.name("body")?);
                (!body.as_str().trim().is_empty())
                    .then(|| (rule, whole.range(), body.as_str().to_string()))
            });
            let Some((rule, range, body)) = found else { break };
            let start = range.start;
            self.edit_block_text(ix, range, &body, None, window, cx);
            if let Some(block) = self.blocks.get_mut(ix) {
                block.marks.add((rule.mark)(), start..start + body.len());
            }
        }
        self.apply_decorations(id, cx);
    }

    /// Run the input rules after an edit. Returns true when one fired.
    pub(crate) fn run_input_rules(
        &mut self,
        id: BlockId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ix) = self.index_of(id) else {
            return false;
        };
        if !self.spec_at(ix, cx).caps().input_rules {
            return false;
        }
        let Some(state) = self.blocks[ix].state.clone() else {
            return false;
        };
        let caret = state.read(cx).cursor();
        let text = self.blocks[ix].text.clone();
        if caret > text.len() || !text.is_char_boundary(caret) {
            return false;
        }

        let before = self.blocks[ix].content();
        let fired = self.apply_node_rule(ix, &text, caret, window, cx)
            || self.apply_link_rule(ix, &text, caret, window, cx)
            || self.apply_inline_rule(ix, &text, caret, window, cx)
            || self.apply_typography_rule(ix, &text, caret, window, cx);
        // markview: remember what the rule replaced, for Backspace.
        if fired
            && self.focused == Some(id)
            && let Some(ix) = self.index_of(id)
            && self.spec_at(ix, cx).caps().textual
        {
            self.last_rule = Some(RuleUndo {
                block: id,
                after: self.blocks[ix].text.clone(),
                caret_after: self.blocks[ix]
                    .state
                    .as_ref()
                    .map_or(0, |s| s.read(cx).cursor()),
                before,
                caret_before: caret,
            });
        }
        fired
    }

    /// markview: Backspace right after an automatic conversion undoes it,
    /// putting back what was typed. True when it did.
    pub(crate) fn undo_input_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(undo) = self.last_rule.take() else { return false };
        let Some(ix) = self.index_of(undo.block) else { return false };
        let Some(selection) = self.blocks[ix].state.as_ref().map(|s| s.read(cx).selected_range()) else {
            return false;
        };
        if self.focused != Some(undo.block)
            || !selection.is_empty()
            || selection.start != undo.caret_after
            || self.blocks[ix].text != undo.after
        {
            return false;
        }
        self.record(Step::Structural, cx);
        let id = undo.block;
        self.set_block_type(id, undo.before.ty.clone(), undo.before.attrs.clone(), window, cx);
        let Some(ix) = self.index_of(id) else { return true };
        self.blocks[ix].marks = undo.before.marks.clone();
        self.blocks[ix].indent = undo.before.indent;
        self.blocks[ix].stored_marks = Some(Vec::new());
        self.set_block_text(ix, undo.before.text.clone(), Some(undo.caret_before), window, cx);
        self.focus_block(id, Caret::At(undo.caret_before), window, cx);
        true
    }

    /// markview: an edit that replaced selected text, read for what it
    /// means: a typed delimiter marks the selection, a pasted URL links it.
    /// True when it handled the edit (the text is back as it was).
    pub(crate) fn mark_replaced_selection(
        &mut self,
        ix: usize,
        old_text: &str,
        new_text: &str,
        edit: &Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let caps = self.spec_at(ix, cx).caps();
        if edit.range.is_empty() || !caps.marks || caps.multiline || !self.editable {
            return false;
        }
        let inserted = &new_text[edit.range.start..edit.range.start + edit.new_len];
        let selected = &old_text[edit.range.clone()];
        let mark = if let Some(mark) = wrapping_mark(inserted) {
            mark
        } else if !selected.contains('\n')
            && crate::edit::inline::bare_links(inserted).first().is_some_and(|(r, _)| r.start == 0 && r.end == inserted.len())
        {
            let url = crate::edit::inline::bare_links(inserted).remove(0).1;
            MarkKind::Link(url.into())
        } else {
            return false;
        };
        let range = edit.range.clone();
        self.set_block_text(ix, old_text.to_string(), None, window, cx);
        let id = self.blocks[ix].id;
        self.blocks[ix].marks.add(mark, range.clone());
        self.apply_decorations(id, cx);
        if let Some(state) = self.blocks[ix].state.clone() {
            state.update(cx, |state, cx| state.set_selected_range(range, cx));
        }
        self.document_changed(cx);
        cx.notify();
        true
    }

    /// markview: text pasted on one line that holds inline Markdown
    /// (`**bold**`, `[a](b)`) arrives as its marks, as a pasted paragraph
    /// does, instead of showing its delimiters until the file is reopened.
    pub(crate) fn read_pasted_marks(&mut self, ix: usize, range: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let caps = self.spec_at(ix, cx).caps();
        if range.len() < 2 || !caps.marks || caps.multiline {
            return;
        }
        let Some(codec) = cx.try_global::<super::grid::CellCodec>().copied() else { return };
        let Some(inserted) = self.blocks[ix].text.get(range.clone()).map(str::to_string) else { return };
        if inserted.contains('\n') {
            return;
        }
        let (plain, marks) = (codec.decode)(&inserted);
        if plain == inserted || marks.is_empty() {
            return;
        }
        let start = range.start;
        self.edit_block_text(ix, range, &plain, Some(start + plain.len()), window, cx);
        for (run, kinds) in marks.runs() {
            for kind in kinds {
                self.blocks[ix].marks.add(kind, run.start + start..run.end + start);
            }
        }
        let id = self.blocks[ix].id;
        self.apply_decorations(id, cx);
    }

    /// A rule at the start of a paragraph turns it into another node type.
    fn apply_node_rule(
        &mut self,
        ix: usize,
        text: &str,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let head = &text[..caret];
        let rules = BlockRegistry::global(cx).input_rules();

        for (_, rule) in &rules {
            let regex = regex_for(rule.pattern);
            let Some(caps) = regex.captures(head) else {
                continue;
            };
            // The rule must consume everything typed so far in the block.
            if caps.get(0).map(|m| m.end()) != Some(head.len()) {
                continue;
            }
            let Some((ty, attrs)) = (rule.build)(&caps) else {
                continue;
            };
            // A rule never re-fires on the node it produces, so typing `- `
            // inside a bullet item leaves the dashes alone.
            if self.blocks[ix].ty == ty && self.blocks[ix].attrs == attrs {
                continue;
            }

            let consumed = caps.get(0).map(|m| m.len()).unwrap_or(0);
            let id = self.blocks[ix].id;
            self.edit_block_text(ix, 0..consumed, "", Some(0), window, cx);
            self.set_block_type(id, ty.clone(), attrs, window, cx);

            if !BlockRegistry::global(cx).get(&ty).caps().textual {
                let next = self.ensure_paragraph_after(ix, window, cx);
                self.focus_block(next, Caret::Start, window, cx);
            } else {
                self.focus_block(id, Caret::Start, window, cx);
            }
            return true;
        }
        false
    }

    /// markview: whether `range` touches inline code, where what is typed
    /// stays as typed.
    fn in_code(&self, ix: usize, range: std::ops::Range<usize>) -> bool {
        self.blocks[ix]
            .marks
            .iter()
            .any(|m| m.kind == MarkKind::Code && m.range.start < range.end.max(range.start + 1) && range.start < m.range.end)
    }

    /// markview: `[text](url)` typed becomes a link, as Notion and Typora
    /// read it. Not `![alt](src)`, which is an image.
    fn apply_link_rule(
        &mut self,
        ix: usize,
        text: &str,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let head = &text[..caret];
        if !head.ends_with(')') || !self.spec_at(ix, cx).caps().marks {
            return false;
        }
        let regex = regex_for(r"(?:^|[^!\\])(\[(?P<text>[^\[\]]+)\]\((?P<url>[^()\s]+)\))$");
        let Some(caps) = regex.captures(head) else { return false };
        let (Some(whole), Some(label), Some(url)) = (caps.get(1), caps.name("text"), caps.name("url")) else {
            return false;
        };
        if self.in_code(ix, whole.range()) {
            return false;
        }
        let (label, url) = (label.as_str().to_string(), url.as_str().to_string());
        let start = whole.start();
        self.edit_block_text(ix, whole.range(), &label, Some(start + label.len()), window, cx);
        if let Some(block) = self.blocks.get_mut(ix) {
            block.marks.add(MarkKind::Link(url.into()), start..start + label.len());
            block.stored_marks = Some(Vec::new());
        }
        let id = self.blocks[ix].id;
        self.apply_decorations(id, cx);
        true
    }

    fn apply_inline_rule(
        &mut self,
        ix: usize,
        text: &str,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let head = &text[..caret];
        for rule in INLINE_RULES {
            let regex = regex_for(rule.pattern);
            let Some(caps) = regex.captures(head) else {
                continue;
            };
            let (Some(whole), Some(body)) = (caps.get(1), caps.name("body")) else {
                continue;
            };
            let body_text = body.as_str().to_string();
            if body_text.trim().is_empty() {
                continue;
            }

            let start = whole.start();
            let end = whole.end();
            let caret_after = start + body_text.len();
            if self.in_code(ix, start..end) {
                continue;
            }

            self.edit_block_text(ix, start..end, &body_text, Some(caret_after), window, cx);
            if let Some(block) = self.blocks.get_mut(ix) {
                block
                    .marks
                    .add((rule.mark)(), start..start + body_text.len());
                // What follows the rule is plain again.
                block.stored_marks = Some(Vec::new());
            }
            let id = self.blocks[ix].id;
            self.apply_decorations(id, cx);
            return true;
        }
        false
    }

    fn apply_typography_rule(
        &mut self,
        ix: usize,
        text: &str,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let head = &text[..caret];
        // markview: never inside inline code, nor where it would spoil
        // Markdown being typed: the dashes of a divider, an HTML comment.
        if self.in_code(ix, caret.saturating_sub(1)..caret) {
            return false;
        }
        // markview: nor inside inline math (`$a <= b$` is LaTeX, not
        // prose), nor inside an HTML comment that is still open, whose
        // closing `-->` the `--` rule used to turn into `–>`.
        for (from, to) in TYPOGRAPHY_RULES {
            if !head.ends_with(from) {
                continue;
            }
            let before = &head[..head.len() - from.len()];
            // Judged on the text before the rule's own characters: the `->`
            // of a closing `-->` is still inside the comment it closes.
            if in_open_math(before) || in_open_comment(before) {
                return false;
            }
            if *from == "--" && (before.trim_start().chars().all(|c| c == '-') || before.ends_with("<!")) {
                continue;
            }
            // `-->` should become `→`, not `–>`; longer rules win by order.
            let start = caret - from.len();
            self.edit_block_text(ix, start..caret, to, Some(start + to.len()), window, cx);
            return true;
        }
        false
    }
}

/// markview: whether `head` (the text before the caret) ends inside inline
/// math: an odd number of unescaped `$`, or a `\(` not yet closed.
fn in_open_math(head: &str) -> bool {
    let mut dollars = 0usize;
    let mut escaped = false;
    for c in head.chars() {
        match c {
            '\\' if !escaped => escaped = true,
            '$' if !escaped => {
                dollars += 1;
                escaped = false;
            }
            _ => escaped = false,
        }
    }
    let paren_open = head.rfind("\\(").is_some_and(|open| !head[open..].contains("\\)"));
    dollars % 2 == 1 || paren_open
}

/// markview: whether `head` ends inside an HTML comment not yet closed.
fn in_open_comment(head: &str) -> bool {
    head.rfind("<!--").is_some_and(|open| !head[open + 4..].contains("-->"))
}

/// Node attributes a rule may need to look up by name, exposed for specs in
/// other crates.
pub fn attrs_from_capture(caps: &regex::Captures, name: &str) -> BlockAttrs {
    let mut attrs = BlockAttrs::default();
    if let Some(value) = caps.name(name) {
        attrs.set_extra(name.to_string(), value.as_str().to_string());
    }
    attrs
}

/// Initialise the rule engine; kept for symmetry with the other modules.
pub fn init(_cx: &mut App) {}
