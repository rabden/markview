//! The document view, wired to Markdown files.
//!
//! [`MarkdownEditor`] is the one view a file is shown in, in Preview and in
//! Edit alike: it parses the file into blocks once, draws them, and writes
//! Markdown back out on every change. Switching modes only turns editing on
//! or off ([`MarkdownEditor::set_editable`]); the blocks, their layout and
//! the scroll position stay exactly as they are.

pub mod blocks;
pub mod image_grid;
pub mod inline;
pub mod markdown;

use std::path::{Path, PathBuf};

use gpui_kit::*;
use crate::editor::view::{DocumentChanged, LinkClicked};
use crate::NotionEditor;

use crate::scrollbar::{self, ScrollbarState};

pub enum MarkdownEditorEvent {
    Changed,
    /// A link was followed: clicked while reading, Ctrl-clicked while
    /// editing.
    OpenLink(SharedString),
}

pub struct MarkdownEditor {
    editor: Entity<NotionEditor>,
    base: Option<PathBuf>,
    /// The floating scrollbar over the page, as in Preview.
    rail: ScrollbarState,
    scroll: ScrollHandle,
    editable: bool,
    _subscription: Subscription,
    _links: Subscription,
    _observe: Subscription,
}

impl EventEmitter<MarkdownEditorEvent> for MarkdownEditor {}

impl MarkdownEditor {
    /// Show `source`, editable or only to be read.
    pub fn new(
        source: &str,
        base: Option<&Path>,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (editor, subscription, links) = Self::open(source, base, editable, window, cx);
        let observe = Self::observe(&editor, cx);
        Self {
            editor,
            base: base.map(Path::to_path_buf),
            rail: ScrollbarState::default(),
            scroll: ScrollHandle::new(),
            editable,
            _subscription: subscription,
            _links: links,
            _observe: observe,
        }
    }

    pub fn is_editable(&self) -> bool {
        self.editable
    }

    /// Turn editing on or off. Nothing is parsed, laid out or drawn again
    /// differently: reading only hides the editing tools.
    pub fn set_editable(&mut self, editable: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.editable = editable;
        self.editor.update(cx, |editor, cx| editor.set_editable(editable, window, cx));
        cx.notify();
    }

    /// Give the document the keyboard. A block that already holds the
    /// caret (or a selection made while reading) keeps it; otherwise the
    /// page takes focus without moving anything, and a click puts the caret.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let editor = self.editor.read(cx);
        if editor.focused_id().is_none() {
            let handle = editor.focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    /// The page scrolls inside gpui-notion's view; redraw with it so the
    /// scrollbar follows.
    fn observe(editor: &Entity<NotionEditor>, cx: &mut Context<Self>) -> Subscription {
        cx.observe(editor, |_, _, cx| cx.notify())
    }

    fn open(
        source: &str,
        base: Option<&Path>,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<NotionEditor>, Subscription, Subscription) {
        let content = markdown::parse_in(source, base);
        let editor = cx.new(|cx| {
            let mut editor = NotionEditor::with_content(content, window, cx);
            editor.set_document_dir(base.map(Path::to_path_buf));
            editor.ensure_trailing_paragraph(window, cx);
            editor.set_editable(editable, window, cx);
            editor
        });
        let subscription = cx.subscribe_in(&editor, window, |_, editor, _: &DocumentChanged, window, cx| {
            editor.update(cx, |editor, cx| editor.ensure_trailing_paragraph(window, cx));
            cx.emit(MarkdownEditorEvent::Changed);
        });
        let links = cx.subscribe(&editor, |_, editor, event: &LinkClicked, cx| {
            // A link to a place in this document (a heading, a footnote)
            // scrolls there; anything else is for the app to open.
            if let Some(anchor) = event.0.strip_prefix('#') {
                let target = anchor_target(editor.read(cx), anchor);
                if let Some(ix) = target {
                    editor.update(cx, |editor, cx| editor.scroll_to_block_index(ix, px(0.), cx));
                }
                return;
            }
            cx.emit(MarkdownEditorEvent::OpenLink(event.0.clone()));
        });
        (editor, subscription, links)
    }

    /// Show `source` again, after the file changed on disk, keeping the
    /// mode and the block at the top of the page.
    pub fn reload(&mut self, source: &str, window: &mut Window, cx: &mut Context<Self>) {
        let base = self.base.clone();
        let top = self.editor.read(cx).top_visible_block();
        (self.editor, self._subscription, self._links) =
            Self::open(source, base.as_deref(), self.editable, window, cx);
        self._observe = Self::observe(&self.editor, cx);
        if let Some((ix, into)) = top {
            self.editor.update(cx, |editor, cx| editor.scroll_to_block_index(ix, into, cx));
        }
        cx.notify();
    }

    /// How much of the page's right edge something else covers.
    pub fn right_obstacle(&self, cx: &App) -> f32 {
        f32::from(self.editor.read(cx).right_obstacle())
    }

    pub fn set_right_obstacle(&mut self, width: f32, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| editor.set_right_obstacle(px(width), cx));
    }

    pub fn to_markdown(&self, cx: &App) -> String {
        markdown::serialize(&self.editor.read(cx).content())
    }

    /// Current vertical scroll offset in positive pixels (0.0 at top).
    pub fn scroll_offset_y(&self) -> f32 {
        (-f32::from(self.scroll.offset().y)).max(0.0)
    }

    /// Current vertical scroll position as a fraction in `0.0..=1.0`, or `None`
    /// when the document is not scrollable.
    pub fn scroll_fraction(&self) -> Option<f32> {
        let max_y = f32::from(self.scroll.max_offset().y);
        if max_y > 1.0 {
            let scroll_y = (-f32::from(self.scroll.offset().y)).max(0.0);
            Some((scroll_y / max_y).clamp(0.0, 1.0))
        } else {
            None
        }
    }

    /// The index of the block at the top of the page.
    pub fn top_block(&self, cx: &App) -> Option<usize> {
        self.editor.read(cx).top_visible_block().map(|(ix, _)| ix)
    }

    /// Where the page is scrolled to, as a byte offset into `text` (this
    /// editor's Markdown) of the top block, and how far into that block.
    pub fn scroll_anchor(&self, text: &str, cx: &App) -> Option<(usize, Pixels)> {
        let (ix, into) = self.editor.read(cx).top_visible_block()?;
        let starts = markdown::block_starts(text);
        // The trailing empty paragraph has no source of its own.
        Some(match starts.get(ix) {
            Some(&start) => (start, into),
            None => (text.len(), px(0.)),
        })
    }

    /// Scroll so the block holding byte `at` of `text` sits at the top,
    /// `into` pixels into it when the block starts exactly there, and put
    /// the caret there when editing.
    pub fn scroll_to_source(
        &mut self,
        text: &str,
        at: usize,
        into: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let starts = markdown::block_starts(text);
        let ix = starts.partition_point(|&start| start <= at).saturating_sub(1);
        let into = if starts.get(ix) == Some(&at) { into } else { px(0.) };
        let editable = self.editable;
        self.editor.update(cx, |editor, cx| {
            editor.scroll_to_block_index(ix, into, cx);
            if editable {
                editor.focus_near(ix, window, cx);
            }
        });
    }
}

impl scrollbar::ScrollRailHost for MarkdownEditor {
    fn rail_bar(&mut self) -> &mut ScrollbarState {
        &mut self.rail
    }

    fn rail_scroll(&self) -> Option<ScrollHandle> {
        Some(self.scroll.clone())
    }
}

impl Render for MarkdownEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scroll = self.editor.read(cx).page_scroll_handle();
        let theme = crate::theme::Palette::of(cx).clone();
        let rail = scrollbar::rail(self, "editor-scrollbar", &theme, cx);
        let max_scroll = f32::from(self.scroll.max_offset().y);
        let progress_bar = (!self.editable && max_scroll > 0.0).then(|| {
            let ratio = (self.scroll_offset_y() / max_scroll).clamp(0.0, 1.0);
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(2.0))
                .bg(theme.accent.opacity(0.10))
                .child(
                    div()
                        .h_full()
                        .w(relative(ratio))
                        .bg(theme.accent_luminous),
                )
        });
        div()
            .id("markdown-editor")
            .size_full()
            .relative()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.rail.set_list_hovered(*hovered) {
                    cx.notify();
                }
            }))
            .child(self.editor.clone())
            .children(progress_bar)
            .children(rail)
    }
}

/// Dress gpui-notion's editor in markview's palette and fonts, on
/// gpui-notion's own spacing. The document text size from Appearance is the
/// editor's base size, so every metric scales with it. Called again whenever
/// the appearance changes, from [`crate::theme::apply`].
pub fn style(cx: &mut App) {
    use crate::editor::EditorTheme;
    let p = crate::theme::Palette::of(cx).clone();
    let sel_wash = p.accent.opacity(if p.dark { 0.34 } else { 0.22 });
    gpui_kit::component::Theme::update(cx, move |theme| {
        theme.colors.selection = sel_wash;
    });
    EditorTheme::customize(cx, move |tokens, kit| {
        let mut base = kit.clone();
        base.font_size = px(p.md_text_size);
        *tokens = EditorTheme::derive(&base);
        // Reading width is the text column, in the editor as in Preview.
        tokens.page_width = px(p.content_width) + tokens.page_padding * 2.;
        // The preview's rhythm: one gap between any two blocks, lists and
        // quotes included, list items 4px apart, nothing extra under a
        // heading.
        tokens.section_gap = tokens.block_gap;
        tokens.list_item_gap = px(4.);
        // Markers, toggles and nesting on the preview's measures.
        tokens.marker_width = px(crate::render::markdown::NEST_INDENT);
        tokens.indent_width = px(crate::render::markdown::NEST_INDENT);
        tokens.heading_gap_below = px(0.);
        tokens.code_text_size = px(p.code_text_size);
        tokens.body_font = Some(p.font_body.clone());
        tokens.heading_font = Some(p.font_heading.clone());
        tokens.code_background = p.code_wash;
        tokens.code_foreground = p.code_text;
        tokens.code_block_background = p.ink(0.035);
        tokens.quote_bar = p.accent.opacity(0.6);
        tokens.quote_background = Some(p.accent.opacity(0.05));
        tokens.list_marker_color = Some(p.accent);
        // The one highlight Markdown keeps, as the preview paints `<mark>`.
        tokens.highlight_palette.yellow = p.mark_wash;
        tokens.callout_background = p.accent.opacity(if p.dark { 0.12 } else { 0.07 });
        // Tables keep gpui-notion's own look, framed with a tinted header;
        // the preview draws the same.
        tokens.table_header_background = p.accent.opacity(if p.dark { 0.11 } else { 0.075 });
        tokens.table_rule = p.border_strong.opacity(if p.dark { 0.85 } else { 0.90 });
        tokens.reduce_motion = p.reduce_motion;
    });
}

/// The block a `#anchor` in this document points at: a footnote's note
/// (`#fn-label`, what a footnote reference opens), a heading by its
/// GitHub-style slug (`## Getting started` is `#getting-started`, a second
/// one `#getting-started-1`), or HTML carrying that `id` or `name`.
fn anchor_target(editor: &crate::editor::NotionEditor, anchor: &str) -> Option<usize> {
    let anchor = anchor.trim();
    let blocks = editor.content();
    if let Some(label) = anchor.strip_prefix("fn-") {
        let note = format!("[^{label}]:");
        if let Some(ix) = blocks.iter().position(|b| b.text.trim_start().starts_with(&note) || b.text.contains(&format!("\n{note}"))) {
            return Some(ix);
        }
    }
    let wanted = anchor.to_lowercase();
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (ix, block) in blocks.iter().enumerate() {
        if block.ty.as_ref() == crate::editor::types::HEADING {
            let base = slug(&block.text);
            let n = seen.entry(base.clone()).or_insert(0);
            let slug = if *n == 0 { base } else { format!("{base}-{n}") };
            *n += 1;
            if slug == wanted {
                return Some(ix);
            }
        } else if block.ty.as_ref() == markdown::kinds::RAW
            && [format!("id=\"{anchor}\""), format!("name=\"{anchor}\"")].iter().any(|a| block.text.contains(a.as_str()))
        {
            return Some(ix);
        }
    }
    None
}

/// GitHub's heading anchor: lower case, punctuation dropped, spaces as `-`.
pub fn slug(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn slugs_follow_github() {
        assert_eq!(super::slug("Getting Started!"), "getting-started");
        assert_eq!(super::slug("API & CLI (v2)"), "api--cli-v2");
        assert_eq!(super::slug("Ünïcode ok"), "ünïcode-ok");
    }
}
