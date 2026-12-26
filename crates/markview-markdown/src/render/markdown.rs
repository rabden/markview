//! BlockTree to gpui elements, in zeron's Markdown design.
//!
//! Ported from zeron's `crates/ui/src/markdown/render.rs` (MIT, (c) 2026
//! Wing), without its chat-only parts (streaming veil, workspace file links,
//! comments). Numbers drive layout (font sizes, line heights, paddings: all
//! constants here); colors are paint. Code blocks render per line, so their
//! height is exactly `lines × line_height`, and syntax highlighting is
//! recolored runs on the same mono font: it never changes layout.
//!
//! Every painted text element registers itself, in paint order, with a
//! per-frame registry, and window-level mouse listeners resolve a drag
//! against it. That is how one selection runs across paragraphs, list items,
//! table cells and code lines although each is its own element.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::Icon;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BorderStyle, Bounds, CursorStyle, Div, FontStyle, FontWeight, Hsla,
    InteractiveText, SharedString, StyledText, TextRun, UnderlineStyle, Window, canvas, div,
    point, px, quad, size,
};
use crate::parse::mend::PENDING_LINK_URL;
use crate::parse::parser::{Block, Definition, HtmlCell, InlineImage, InlineRun, InlineStyle, Length, TableAlign, TaskMarker};

use super::math::{self, MathSlot, MathStyle};
use super::selection;
use gpui_kit::assets::IconName as Icons;
use crate::theme::Palette as Theme;
use crate::theme::font;

// Code blocks are gpui-notion's: 1.5 lines, the code inset 16px on every
// side of a 6px-rounded frame.
pub const CODE_TEXT_SIZE: f32 = 14.0;
/// Line height per unit of code size.
pub const CODE_LINE_RATIO: f32 = 1.5;
pub const CODE_LINE_HEIGHT: f32 = CODE_TEXT_SIZE * CODE_LINE_RATIO;
pub const CODE_PADDING_X: f32 = 16.0;
pub const CODE_PADDING_Y: f32 = 16.0;
const CODE_RADIUS: f32 = crate::theme::RADIUS_CONTROL;
const CODE_ACTION_SIZE: f32 = 22.0;

// Tables are frameless ("flat hairline"): 1px rules under the header and
// between rows are the only chrome. Cells use the body scale with a uniform
// 12px padding; the header row is bold.
pub const TABLE_CELL_PADDING: f32 = 12.0;
pub const TABLE_DIVIDER: f32 = 1.0;
pub const TABLE_HEADER_WEIGHT: FontWeight = FontWeight::SEMIBOLD;
/// Cell text against the body's, and the cells' vertical padding, as
/// gpui-notion's table draws them.
pub const TABLE_TEXT_SCALE: f32 = 0.9375;
pub const TABLE_CELL_PADDING_Y: f32 = 8.0;
/// Floor for a column's max-content share, so a short column beside a prose
/// column keeps a readable width.
pub const TABLE_MIN_COLUMN_CONTENT: f32 = 48.0;
/// Narrower columns keep their content width; wider ones wrap down to this
/// floor, then the table scrolls.
pub const TABLE_MIN_COLUMN_WIDTH: f32 = 96.0;

/// Inline-code wash geometry: x extends 5.5px past the glyphs, y insets 2.5px
/// from the line box.
pub const INLINE_CODE_RADIUS: f32 = 6.0;
pub const INLINE_CODE_PAD_X: f32 = 5.5;
pub const INLINE_CODE_INSET_Y: f32 = 2.5;

/// Per-line syntax colors for a code block: `(byte range in the line, color)`.
pub type Highlight = Rc<Vec<Vec<(Range<usize>, Hsla)>>>;

/// What the owning view wires into one rendered row.
#[derive(Clone)]
pub struct RenderOptions {
    /// Stable row key: prefixes element ids and selection keys.
    pub row_key: SharedString,
    /// Which painted surface (window) the row belongs to, for selection.
    pub surface: u64,
    pub math: MathStyle,
    pub link: Option<Rc<dyn Fn(&str, &mut Window, &mut App)>>,
    pub task: Option<Rc<dyn Fn(&TaskMarker, &mut Window, &mut App)>>,
    pub copy: Option<CopyUi>,
    pub diagram: Option<Rc<dyn Fn(&str, SharedString, &Theme) -> DiagramView>>,
    pub image: Option<Rc<dyn Fn(&InlineImage, SharedString, &Theme) -> AnyElement>>,
    pub highlight: Option<Rc<dyn Fn(Option<&str>, &str) -> Option<Highlight>>>,
    /// Whether the details element at a key is open, given what its source
    /// asks for; and the handler that flips it.
    pub details_open: Option<Rc<dyn Fn(usize, bool) -> bool>>,
    pub toggle_details: Option<Rc<dyn Fn(usize, &mut Window, &mut App)>>,
    /// How far a table may grow past the reading column's right edge.
    pub wide_room: f32,
    /// How the content is aligned (an HTML `align`): images in a row follow
    /// it, as text does.
    pub align: TableAlign,
}

impl RenderOptions {
    pub fn new(row_key: SharedString, surface: u64) -> Self {
        Self {
            row_key,
            surface,
            math: MathStyle::default(),
            link: None,
            task: None,
            copy: None,
            diagram: None,
            image: None,
            highlight: None,
            details_open: None,
            toggle_details: None,
            wide_room: 0.0,
            align: TableAlign::Left,
        }
    }
}

/// Copy-button wiring: the handler writes the code to the clipboard and flips
/// a transient "Copied" state owned by the view; `copied` is the block
/// currently showing that feedback.
#[derive(Clone)]
pub struct CopyUi {
    pub handler: Rc<dyn Fn(SharedString, SharedString, &mut Window, &mut App)>,
    pub copied: Option<SharedString>,
}

/// How a Mermaid fence presents itself.
pub enum DiagramView {
    /// The ordinary source fence (no diagram is available).
    Source,
    /// The source fence, flagged with the reason it cannot be drawn.
    Failed(SharedString),
    Diagram(DiagramUi),
}

pub struct DiagramUi {
    pub body: AnyElement,
    pub show_source: bool,
    pub toggle_source: Rc<dyn Fn(&mut Window, &mut App)>,
}

fn quote_child_ix(ix: usize, child_ix: usize) -> usize {
    ix * 100 + child_ix
}

fn list_child_ix(ix: usize, item_ix: usize, child_ix: usize) -> usize {
    ix * 100 + item_ix * 10 + child_ix
}

/// Render one block (top-level or nested). `ix` is the per-element
/// discriminator used in element ids and selection keys.
pub fn render_block(
    block: &Block,
    ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
    window: &Window,
) -> AnyElement {
    match block {
        Block::Paragraph { runs } => text_element(
            runs,
            theme.md_text_size,
            theme.md_line_height,
            false,
            ix,
            opts,
            theme,
            window,
        ),
        Block::Heading { level, runs } => {
            let (size, line) = heading_metrics(*level, theme.md_text_size);
            // In the heading face the editor's own headings use.
            let mut heading = theme.clone();
            heading.font_body = theme.font_heading.clone();
            text_element(runs, size, line, true, ix, opts, &heading, window)
        }
        Block::CodeBlock { language, code } => {
            render_code_block(language.as_deref(), code, ix, opts, theme)
        }
        Block::Math { tex } => render_math_block(tex, ix, opts, theme),
        Block::BlockQuote { children } if alert_tone_of(children).is_some() => {
            let (tone, children) = alert_tone_of(children).unwrap();
            callout_with_tone(
                Some(tone),
                callout_icon_with_color(tone.icon_name(), tone.color(theme)),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(children.iter().enumerate().map(|(ci, child)| {
                        render_block(child, quote_child_ix(ix, ci), opts, theme, window)
                    }))
                    .into_any_element(),
                theme,
            )
        }
        Block::BlockQuote { children } => div()
            .w_full()
            .flex()
            .flex_row()
            .items_stretch()
            .bg(theme.surface_card.opacity(0.45))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .overflow_hidden()
            .child(div().w(px(3.0)).flex_none().bg(theme.accent.opacity(0.55)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(14.0))
                    .pr(px(14.0))
                    .py(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .text_color(theme.text.opacity(0.86))
                    .children(children.iter().enumerate().map(|(ci, child)| {
                        render_block(child, quote_child_ix(ix, ci), opts, theme, window)
                    })),
            )
            .into_any_element(),
        Block::List {
            ordered_start,
            items,
        } => div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .children(items.iter().enumerate().map(|(item_ix, item)| {
                render_list_item(*ordered_start, item_ix, item, ix, opts, theme, window)
            }))
            .into_any_element(),
        Block::Table {
            header,
            rows,
            align,
        } => render_table(header, rows, align, ix, opts, theme, window),
        Block::Rule => div()
            .h(px(1.0))
            .w_full()
            .bg(theme.border)
            .into_any_element(),
        Block::Details {
            summary,
            open,
            key,
            children,
        } => render_details(summary, *open, *key, children, ix, opts, theme, window),
        // HTML that was never laid out reads as its text.
        Block::Html { html } => text_element(
            &[InlineRun { text: html.clone(), style: InlineStyle::default() }],
            theme.md_text_size,
            theme.md_line_height,
            false,
            ix,
            opts,
            theme,
            window,
        ),
        Block::Aligned { align, children } => {
            let mut opts = opts.clone();
            opts.align = *align;
            let column = block_column(children, ix, &opts, theme, window);
            match align {
                TableAlign::Left => column,
                TableAlign::Center => column.text_center(),
                TableAlign::Right => column.text_right(),
            }
            .into_any_element()
        }
        Block::HtmlTable { rows } => render_html_table(rows, ix, opts, theme, window),
        Block::Definitions { items } => render_definitions(items, ix, opts, theme, window),
    }
}

/// Blocks one under another, a block gap apart, as the page sets them.
fn block_column(children: &[Block], ix: usize, opts: &RenderOptions, theme: &Theme, window: &Window) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(theme.md_text_size * BLOCK_GAP_EMS))
        .children(
            children
                .iter()
                .enumerate()
                .map(|(ci, child)| render_block(child, quote_child_ix(ix, ci), opts, theme, window)),
        )
}

/// An HTML `<table>`, GitHub's way: a framed grid whose cells hold blocks,
/// columns as wide as the cells' `width` asks (else an even share).
fn render_html_table(rows: &[Vec<HtmlCell>], ix: usize, opts: &RenderOptions, theme: &Theme, window: &Window) -> AnyElement {
    let cols = rows.iter().map(|row| row.iter().map(|cell| cell.colspan).sum::<usize>()).max().unwrap_or(0);
    if cols == 0 {
        return gpui_kit::Empty.into_any_element();
    }
    let hairline = theme.hairline(0.10);
    let even = 100.0 / cols as f32;
    let mut frame = div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(6.0))
        .border_1()
        .border_color(hairline)
        .overflow_hidden();
    for (r, row) in rows.iter().enumerate() {
        if r > 0 {
            frame = frame.child(div().flex_none().h(px(TABLE_DIVIDER)).w_full().bg(hairline));
        }
        let header = !row.is_empty() && row.iter().all(|cell| cell.header);
        let mut row_el = div().w_full().flex().flex_row().when(header, |this| this.bg(theme.hairline(0.03)));
        let mut used = 0;
        for (c, cell) in row.iter().enumerate() {
            used += cell.colspan;
            let share = match cell.width {
                Some(Length::Percent(percent)) => percent,
                // Pixels against the reading column, as a share.
                Some(Length::Px(width)) => width / theme.content_width.max(1.0) * 100.0,
                None => even * cell.colspan as f32,
            };
            let mut opts = opts.clone();
            opts.align = cell.align.unwrap_or_default();
            let content = block_column(&cell.children, table_cell_ix(ix, r, c), &opts, theme, window);
            let content = match opts.align {
                TableAlign::Left => content,
                TableAlign::Center => content.text_center(),
                TableAlign::Right => content.text_right(),
            };
            row_el = row_el.child(
                div()
                    .when(c + 1 < row.len() || used < cols, |this| this.border_r_1().border_color(hairline))
                    .flex_grow(share)
                    .flex_shrink(share)
                    .flex_basis(px(0.0))
                    .min_w(px(TABLE_MIN_COLUMN_CONTENT))
                    .overflow_hidden()
                    .px(px(TABLE_CELL_PADDING))
                    .py(px(TABLE_CELL_PADDING_Y))
                    .child(content),
            );
        }
        // Cells a short row leaves out still take their room.
        if used < cols {
            let share = even * (cols - used) as f32;
            row_el = row_el.child(div().flex_grow(share).flex_shrink(share).flex_basis(px(0.0)));
        }
        frame = frame.child(row_el);
    }
    frame.into_any_element()
}

/// An HTML definition list: each term semibold, its description indented
/// under it.
fn render_definitions(items: &[Definition], ix: usize, opts: &RenderOptions, theme: &Theme, window: &Window) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .children(items.iter().enumerate().map(|(i, item)| {
            let child_ix = quote_child_ix(ix, i);
            if item.term {
                let children: Vec<Block> = item.children.iter().cloned().map(emboldened).collect();
                block_column(&children, child_ix, opts, theme, window)
                    .when(i > 0, |this| this.mt(px(theme.md_text_size * BLOCK_GAP_EMS)))
                    .into_any_element()
            } else {
                block_column(&item.children, child_ix, opts, theme, window)
                    .pl(px(NEST_INDENT))
                    .mt(px(4.0))
                    .into_any_element()
            }
        }))
        .into_any_element()
}

/// A block with its text set bold (a definition term).
fn emboldened(block: Block) -> Block {
    match block {
        Block::Paragraph { runs } => Block::Paragraph {
            runs: runs
                .into_iter()
                .map(|mut run| {
                    run.style.bold = true;
                    run
                })
                .collect(),
        },
        other => other,
    }
}

/// A `<details>` element as a toggle, the editor's way: a chevron and the
/// summary, then the content indented under it while open.
fn render_details(
    summary: &[InlineRun],
    open: bool,
    key: usize,
    children: &[Block],
    ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
    window: &Window,
) -> AnyElement {
    // Preview reads a toggle as its source has it; it opens and closes only
    // in Edit.
    let _ = (key, &opts.details_open, &opts.toggle_details);
    let line = theme.md_line_height;
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(MARKER_GAP))
                .child(marker_slot(line).child(toggle_chevron(open, theme)))
                .child(div().flex_1().min_w_0().child(text_element(
                    summary,
                    theme.md_text_size,
                    theme.md_line_height,
                    false,
                    quote_child_ix(ix, 99),
                    opts,
                    theme,
                    window,
                ))),
        )
        .when(open, |el| {
            el.child(
                div()
                    .pl(px(NEST_INDENT))
                    .flex()
                    .flex_col()
                    .gap(px(theme.md_text_size * BLOCK_GAP_EMS))
                    .children(children.iter().enumerate().map(|(ci, child)| {
                        render_block(child, quote_child_ix(ix, ci), opts, theme, window)
                    })),
            )
        })
        .into_any_element()
}

// ------------------------------------------------------------------ chrome
//
// The pieces around text that Preview and Edit both draw, so a list, a task
// or a toggle looks the same in either mode.

/// Width of a list item's marker column, and the gap from it to the text.
pub const MARKER_WIDTH: f32 = 18.0;
pub const MARKER_GAP: f32 = 8.0;
/// How far nested content sits in from its parent: past the marker.
pub const NEST_INDENT: f32 = MARKER_WIDTH + MARKER_GAP;

/// A bullet: a 5px accent disc, centred on a line `line` tall.
pub fn bullet_marker(theme: &Theme, line: f32) -> Div {
    div()
        .flex_none()
        .min_w(px(MARKER_WIDTH))
        .h(px(line))
        .flex()
        .items_center()
        .child(div().ml(px(1.0)).w(px(5.0)).h(px(5.0)).rounded_full().bg(theme.accent))
}

/// An ordered item's number, in the accent, at the text's size.
pub fn number_marker(label: String, theme: &Theme, size: f32, line: f32) -> Div {
    div()
        .flex_none()
        .min_w(px(MARKER_WIDTH))
        .text_size(px(size))
        .line_height(px(line))
        .text_color(theme.accent)
        .child(SharedString::from(label))
}

/// The task checkbox, 16px, filled with the accent once checked. The caller
/// gives it an id and what a click does.
pub fn task_box(checked: bool, theme: &Theme) -> Div {
    let unchecked_border = if theme.dark {
        theme.text_muted.opacity(0.65)
    } else {
        theme.text_faint.opacity(0.60)
    };
    div()
        .size(px(16.0))
        .border_1()
        .rounded(px(6.0))
        .border_color(if checked { theme.accent } else { unchecked_border })
        .bg(if checked { theme.accent } else { gpui_kit::transparent_black() })
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |el| el.child(Icon::new(Icons::Check).size(px(12.0)).text_color(theme.on_accent)))
}

/// The slot a marker sits in: as wide as the marker column, one line tall.
pub fn marker_slot(line: f32) -> Div {
    div().flex_none().min_w(px(MARKER_WIDTH)).h(px(line)).flex().items_center()
}

/// A toggle's chevron, pointing down while open.
pub fn toggle_chevron(open: bool, theme: &Theme) -> Div {
    div()
        .size(px(MARKER_WIDTH + 2.0))
        .ml(px(-2.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .text_color(theme.text_muted)
        .child(Icon::new(if open { Icons::ChevronDown } else { Icons::ChevronRight }).size(px(14.0)))
}

/// Semantic tone for GitHub alerts (`> [!NOTE]`, `TIP`, `IMPORTANT`, `WARNING`, `CAUTION`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalloutTone {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutTone {
    /// Resolve a tone from an alert label (`NOTE`) or the emoji the editor keeps for it.
    pub fn from_kind(kind: &str) -> Option<Self> {
        match kind.trim().to_ascii_uppercase().as_str() {
            "NOTE" | "ℹ️" | "ℹ" => Some(Self::Note),
            "TIP" | "💡" => Some(Self::Tip),
            "IMPORTANT" | "❗" => Some(Self::Important),
            "WARNING" | "⚠️" | "⚠" => Some(Self::Warning),
            "CAUTION" | "🛑" => Some(Self::Caution),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "NOTE",
            Self::Tip => "TIP",
            Self::Important => "IMPORTANT",
            Self::Warning => "WARNING",
            Self::Caution => "CAUTION",
        }
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Note => "info",
            Self::Tip => "lightbulb",
            Self::Important => "message-square-warning",
            Self::Warning => "triangle-alert",
            Self::Caution => "octagon-alert",
        }
    }

    pub fn color(self, theme: &Theme) -> Hsla {
        match self {
            Self::Note => theme.accent_luminous,
            Self::Tip => theme.success,
            Self::Important => theme.accent,
            Self::Warning => theme.warning,
            Self::Caution => theme.danger,
        }
    }
}

/// A GitHub alert (`> [!NOTE]` and its kin) as the editor's callout: the
/// tone its kind stands for, and the quote's blocks without the marker.
fn alert_tone_of(children: &[Block]) -> Option<(CalloutTone, Vec<Block>)> {
    let Some(Block::Paragraph { runs }) = children.first() else { return None };
    let first = runs.first()?;
    let text = first.text.trim_start();
    let close = text.find(']')?;
    let label = text.strip_prefix("[!")?.get(..close - 2)?;
    let tone = CalloutTone::from_kind(label)?;
    let mut rest = runs.clone();
    let after = text[close + 1..].trim_start().to_string();
    if after.is_empty() {
        rest.remove(0);
    } else {
        rest[0].text = after;
    }
    while rest.first().is_some_and(|run| run.text.trim().is_empty()) {
        rest.remove(0);
    }
    let mut blocks = Vec::with_capacity(children.len());
    if !rest.is_empty() {
        blocks.push(Block::Paragraph { runs: rest });
    }
    blocks.extend(children[1..].iter().cloned());
    Some((tone, blocks))
}

/// The Lucide icon for an alert's kind, by its label (`NOTE`) or by the
/// emoji the editor keeps for it.
pub fn alert_icon(kind: &str) -> Option<&'static str> {
    CalloutTone::from_kind(kind).map(CalloutTone::icon_name)
}

/// A callout's icon tinted in an explicit semantic color.
pub fn callout_icon_with_color(name: &'static str, color: Hsla) -> AnyElement {
    crate::editor::ui::icon(name, px(16.0), color).into_any_element()
}

/// A callout's icon, in the muted text color.
pub fn callout_icon(name: &'static str, theme: &Theme) -> AnyElement {
    crate::editor::ui::icon(name, px(18.0), theme.text_muted).into_any_element()
}

/// An expressive callout card: `RADIUS_CONTROL` corners, a `3px` left accent
/// spine, calibrated semantic wash, tinted icon, and optional uppercase
/// micro-label header.
pub fn callout_with_tone(
    tone: Option<CalloutTone>,
    marker: AnyElement,
    content: AnyElement,
    theme: &Theme,
) -> AnyElement {
    let accent = tone.map(|t| t.color(theme)).unwrap_or(theme.accent);
    let wash = accent.opacity(if theme.dark { 0.13 } else { 0.08 });
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_stretch()
        .rounded(px(crate::theme::RADIUS_CONTROL))
        .bg(wash)
        .overflow_hidden()
        .child(div().w(px(3.0)).flex_none().bg(accent))
        .child(match tone {
            Some(tone) => div()
                .flex_1()
                .min_w_0()
                .px(px(14.0))
                .py(px(12.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(marker)
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(accent)
                                .child(SharedString::from(tone.label())),
                        ),
                )
                .child(content),
            None => div()
                .flex_1()
                .min_w_0()
                .px(px(14.0))
                .py(px(12.0))
                .flex()
                .flex_row()
                .items_start()
                .gap(px(10.0))
                .child(div().flex_none().h(px(theme.md_line_height)).flex().items_center().child(marker))
                .child(div().flex_1().min_w_0().child(content)),
        })
        .into_any_element()
}

/// A callout: a tinted panel with its icon beside the content.
pub fn callout(marker: AnyElement, content: AnyElement, theme: &Theme) -> AnyElement {
    callout_with_tone(None, marker, content, theme)
}

fn render_list_item(
    ordered_start: Option<u64>,
    item_ix: usize,
    item: &[Block],
    ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
    window: &Window,
) -> AnyElement {
    // Accent markers (the inline-code hue): ordered numbers as tinted text,
    // unordered as a real 5px disc (the glyph "•" reads too small at 14px).
    let task = item.first().and_then(|block| match block {
        Block::Paragraph { runs } => runs.first()?.style.task.clone(),
        _ => None,
    });
    let marker: AnyElement = if let Some(task) = &task {
        task_checkbox(task, ix, item_ix, opts, theme)
    } else {
        match ordered_start {
            Some(start) => number_marker(
                format!("{}.", start + item_ix as u64),
                theme,
                theme.md_text_size,
                theme.md_line_height,
            )
            .into_any_element(),
            None => bullet_marker(theme, theme.md_line_height).into_any_element(),
        }
    };
    div()
        .flex()
        .flex_row()
        .gap(px(MARKER_GAP))
        .child(marker)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .children(item.iter().enumerate().map(|(ci, child)| {
                    let child_ix = list_child_ix(ix, item_ix, ci);
                    if ci == 0
                        && task.is_some()
                        && let Block::Paragraph { runs } = child
                    {
                        // The task marker run itself is drawn as the checkbox.
                        let body = Block::Paragraph {
                            runs: runs.iter().skip(1).cloned().collect(),
                        };
                        return render_block(&body, child_ix, opts, theme, window);
                    }
                    render_block(child, child_ix, opts, theme, window)
                })),
        )
        .into_any_element()
}

fn task_checkbox(
    task: &TaskMarker,
    ix: usize,
    item_ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
) -> AnyElement {
    let toggle = opts.task.clone();
    let marker = task.clone();
    marker_slot(theme.md_line_height)
        .child(
            task_box(task.checked, theme)
                .id(SharedString::from(format!("{}-task-{ix}-{item_ix}", opts.row_key)))
                .when(toggle.is_some(), |el| el.cursor_pointer())
                .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    if let Some(toggle) = &toggle {
                        toggle(&marker, window, cx);
                    }
                }),
        )
        .into_any_element()
}

/// Display math: the formula centered in the column on a line box of its
/// own height, scrolling sideways when wider than the column. It is one line
/// of selectable text, so drags cross it and copy yields `$$tex$$`. Source
/// zatex can't render stays a `math` code block.
pub(crate) fn render_math_block(tex: &str, ix: usize, opts: &RenderOptions, theme: &Theme) -> AnyElement {
    let style = opts.math;
    let formula = style
        .enabled
        .then(|| math::formula(tex, true, style.face))
        .flatten();
    let Some(formula) = formula else {
        return render_code_block(Some("math"), tex, ix, opts, theme);
    };
    let line_height = math::display_line_height(
        &formula,
        style.scale(),
        theme.md_text_size,
        theme.md_line_height,
    );
    let Some(flat) = math::display_flat(tex, formula, style.scale(), theme.text) else {
        return render_code_block(Some("math"), tex, ix, opts, theme);
    };
    let line = div()
        .min_w_full()
        .flex_none()
        .flex()
        .justify_center()
        .whitespace_nowrap()
        .text_size(px(theme.md_text_size))
        .line_height(px(line_height))
        .child(flat_text_element(&flat, ix, opts, theme));
    div()
        .id(SharedString::from(format!("{}-math{ix}", opts.row_key)))
        .w_full()
        .min_w_0()
        .flex()
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .child(line)
        .into_any_element()
}

/// gpui-notion's heading scale, in ems of the document text: (size, space
/// above in ems of the heading itself). Shared with the editor so both
/// modes put a heading in the same place.
pub fn heading_scale(level: u8) -> (f32, f32) {
    match level {
        1 => (1.68, 3.0),
        2 => (1.28, 2.5),
        3 => (1.125, 2.0),
        _ => (1.0, 2.0),
    }
}

/// Headings set tighter than body text, as in gpui-notion.
pub const HEADING_LINE_RATIO: f32 = 1.3;

/// Space between blocks, in ems of the document text.
pub const BLOCK_GAP_EMS: f32 = 1.25;

fn heading_metrics(level: u8, text_size: f32) -> (f32, f32) {
    let size = heading_scale(level).0 * text_size;
    (size, size * HEADING_LINE_RATIO)
}

/// Space a heading wants above it beyond the usual gap between blocks.
pub fn heading_extra_top(level: u8, text_size: f32) -> f32 {
    let (size, above) = heading_scale(level);
    (size * text_size * above - text_size * BLOCK_GAP_EMS).max(0.0)
}

/// Per-column table geometry.
pub struct TableColumns {
    /// Per-column max-content width, padding included.
    pub naturals: Vec<f32>,
    /// Per-column minimum width, padding included.
    pub minimums: Vec<f32>,
    /// The width below which the table stops shrinking and scrolls.
    pub min_table_width: f32,
}

pub fn table_columns(content_widths: &[f32]) -> TableColumns {
    let naturals: Vec<f32> = content_widths
        .iter()
        .map(|w| w.max(TABLE_MIN_COLUMN_CONTENT) + 2.0 * TABLE_CELL_PADDING)
        .collect();
    let minimums: Vec<f32> = naturals
        .iter()
        .map(|n| n.min(TABLE_MIN_COLUMN_WIDTH))
        .collect();
    let min_table_width = minimums.iter().sum();
    TableColumns {
        naturals,
        minimums,
        min_table_width,
    }
}

/// The narrowest a column of long text wraps to before its table scrolls.
const TABLE_COMFORTABLE_COLUMN: f32 = 180.0;

fn table_cell_ix(ix: usize, r: usize, c: usize) -> usize {
    ix * 100_000 + r * 100 + c
}

/// A GFM table. Each cell is `flex: <max-content> <max-content> 0` with a
/// floor of `min(max-content, 96px)`, so widths are content-proportional
/// with a readable per-column floor; past the floors the table scrolls
/// horizontally instead of crushing every column.
fn render_table(
    header: &[Vec<InlineRun>],
    rows: &[Vec<Vec<InlineRun>>],
    align: &[TableAlign],
    ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
    window: &Window,
) -> AnyElement {
    let all: Vec<&[Vec<InlineRun>]> = std::iter::once(header)
        .filter(|h| !h.is_empty())
        .map(|h| h as &[Vec<InlineRun>])
        .chain(rows.iter().map(|r| r.as_slice()))
        .collect();
    let cols = all.iter().map(|r| r.len()).max().unwrap_or(0);
    if cols == 0 {
        return gpui_kit::Empty.into_any_element();
    }
    let has_header = !header.is_empty();
    // gpui-notion's cells: a step down from the body, at 1.5 lines.
    let table_size = theme.md_text_size * TABLE_TEXT_SCALE;
    let table_line = table_size * 1.5;

    let text_system = window.text_system();
    let mut flats: Vec<Vec<Option<Rc<FlatText>>>> = Vec::with_capacity(all.len());
    let mut content = vec![0.0f32; cols];
    let mut widest_formula = vec![0.0f32; cols];
    let mut longest_word = vec![0.0f32; cols];
    for (r, row) in all.iter().enumerate() {
        let weight = if has_header && r == 0 {
            TABLE_HEADER_WEIGHT
        } else {
            FontWeight::NORMAL
        };
        let mut out = Vec::with_capacity(cols);
        for (c, natural) in content.iter_mut().enumerate() {
            let Some(runs) = row.get(c) else {
                out.push(None);
                continue;
            };
            let flat = Rc::new(flatten_runs(runs, theme, weight, opts.math));
            // A formula is atomic: its column may not shrink below it.
            for slot in &flat.math {
                let span = math::span(&slot.formula);
                let width = (span.end - span.start) * slot.scale * table_size;
                if width.is_finite() {
                    widest_formula[c] = widest_formula[c].max(width.ceil());
                }
            }
            if !flat.text.is_empty() {
                let line: SharedString = if flat.text.contains('\n') {
                    flat.text.replace('\n', " ").into()
                } else {
                    flat.text.clone()
                };
                let width = f32::from(
                    text_system
                        .shape_line(line.clone(), px(table_size), &flat.runs, None)
                        .width(),
                );
                *natural = natural.max(width);
                // A column never narrows past its longest word, so words
                // wrap whole instead of breaking mid-way. Estimated from
                // the line's average advance.
                // Each word shaped on its own, so a long word keeps its
                // true width.
                for word in line.split_whitespace() {
                    // The word in its own runs: a bold or code word
                    // measures in its own font.
                    let start = word.as_ptr() as usize - line.as_ptr() as usize;
                    let runs = runs_within(&flat.runs, start..start + word.len());
                    let shaped = text_system
                        .shape_line(word.to_string().into(), px(table_size), &runs, None)
                        .width();
                    longest_word[c] = longest_word[c].max(f32::from(shaped).ceil());
                }
            }
            out.push(Some(flat));
        }
        flats.push(out);
    }
    let mut geo = table_columns(&content);
    for (c, minimum) in geo.minimums.iter_mut().enumerate() {
        let widest = widest_formula[c].max(longest_word[c]);
        if widest > 0.0 {
            // A little slack past the measured word: the cell's text is
            // laid out a touch wider than it is measured. A word may push
            // the column past its natural width, so the table grows instead.
            *minimum = minimum.max(widest + 2.0 * TABLE_CELL_PADDING + 14.0);
        }
        // A long-text column wraps, but no narrower than is comfortable to
        // read; past that the table scrolls sideways.
        *minimum = minimum.max(geo.naturals[c].min(TABLE_COMFORTABLE_COLUMN));
    }
    geo.min_table_width = geo.minimums.iter().sum();

    // gpui-notion's table: a framed grid, a tinted header row, rules between
    // rows and between columns.
    let hairline = theme.hairline(0.10);
    let soft_col = theme.hairline(0.04);
    let mut inner = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w(px(geo.min_table_width))
        .rounded(px(crate::theme::RADIUS_CONTROL))
        .border_1()
        .border_color(hairline)
        .overflow_hidden();
    for (r, row) in flats.iter().enumerate() {
        if r > 0 {
            let rule_color = if has_header && r == 1 {
                theme.border_strong
            } else {
                hairline
            };
            inner = inner.child(div().flex_none().h(px(TABLE_DIVIDER)).w_full().bg(rule_color));
        }
        let mut row_el = div().flex().flex_row();
        if has_header && r == 0 {
            row_el = row_el.bg(theme.surface_card.opacity(if theme.dark { 0.72 } else { 0.65 }));
        }
        for (c, cell_flat) in row.iter().enumerate() {
            let mut cell = div()
                .when(c + 1 < cols, |this| this.border_r_1().border_color(soft_col))
                .overflow_hidden()
                .flex_grow(geo.naturals[c])
                .flex_shrink(geo.naturals[c])
                .flex_basis(px(0.0))
                .min_w(px(geo.minimums[c]))
                .text_size(px(table_size))
                .line_height(px(table_line));
            // Formulas are placed by slot positions, which a centered or
            // right-aligned line would shift: such cells stay left-aligned.
            let holds_formula = cell_flat.as_ref().is_some_and(|flat| !flat.math.is_empty());
            let align = if holds_formula {
                TableAlign::Left
            } else {
                align.get(c).copied().unwrap_or_default()
            };
            cell = match align {
                TableAlign::Left => cell,
                TableAlign::Center => cell.text_center(),
                TableAlign::Right => cell.text_right(),
            };
            if let Some(flat) = cell_flat {
                let text_el = flat_text_element(flat, table_cell_ix(ix, r, c), opts, theme);
                let mut inner_cell = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .px(px(TABLE_CELL_PADDING))
                    .py(px(TABLE_CELL_PADDING_Y));
                // Use flexible spacers so short single-line cells are positioned
                // strictly by flexbox while long cells still collapse spacers to 0
                // and wrap cleanly. Keeping flat_text_element shrink-wrapped also
                // preserves range_rects/selection alignment (position_for_index
                // does not offset for TextAlign).
                inner_cell = match align {
                    TableAlign::Left => inner_cell.justify_start().child(text_el),
                    TableAlign::Center => inner_cell
                        .justify_center()
                        .child(div().flex_1().min_w_0())
                        .child(div().max_w_full().min_w_0().child(text_el))
                        .child(div().flex_1().min_w_0()),
                    TableAlign::Right => inner_cell
                        .justify_end()
                        .child(div().flex_1().min_w_0())
                        .child(div().max_w_full().min_w_0().child(text_el)),
                };
                cell = cell
                    .flex()
                    .flex_col()
                    .line_height(px(math::line_height(
                        flat,
                        table_line,
                        table_size,
                        window,
                    )))
                    .child(
                        // The padding goes inside, so the columns share the
                        // width by their text alone, as the editor's do.
                        inner_cell,
                    );
            } else {
                cell = cell.child(div().h(px(table_line + 2.0 * TABLE_CELL_PADDING_Y)));
            }
            row_el = row_el.child(cell);
        }
        inner = inner.child(row_el);
    }
    // A table that wants more than the reading width keeps the column's left
    // edge and grows to the right, as far as `wide_room` allows; past that it
    // scrolls sideways.
    let natural: f32 = geo.naturals.iter().sum::<f32>() + 2.0;
    div()
        .id(SharedString::from(format!("{}-table{ix}", opts.row_key)))
        .mr(px(-(natural - theme.content_width).clamp(0.0, opts.wide_room)))
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .child(inner)
        .into_any_element()
}

/// Maps offsets between shown text and the source text it stands for: a
/// formula shows as a slot of spaces but copies as `$tex$`. `omissions` are
/// `(source range, shown range)` pairs in order.
#[derive(Clone, Debug, Default)]
pub struct OffsetMap {
    pub omissions: Vec<(Range<usize>, Range<usize>)>,
}

impl OffsetMap {
    /// Shown offset to source offset.
    pub fn original(&self, displayed: usize) -> usize {
        let mut shift: isize = 0;
        for (original, shown) in &self.omissions {
            if displayed < shown.start {
                break;
            }
            if displayed < shown.end {
                return original.start;
            }
            shift = original.end as isize - shown.end as isize;
        }
        displayed.saturating_add_signed(shift)
    }

    /// Source offset to shown offset.
    pub fn displayed(&self, original: usize) -> usize {
        let mut shift: isize = 0;
        for (source, shown) in &self.omissions {
            if original < source.start {
                break;
            }
            if original < source.end {
                return shown.start;
            }
            shift = source.end as isize - shown.end as isize;
        }
        original.saturating_add_signed(-shift)
    }

    /// Source range to shown range; a range overlapping a replaced span
    /// expands to cover the replacement.
    pub fn displayed_range(&self, range: Range<usize>) -> Range<usize> {
        let mut result = self.displayed(range.start)..self.displayed(range.end);
        for (source, shown) in &self.omissions {
            if range.start < source.end && range.end > source.start {
                result.start = result.start.min(shown.start);
                result.end = result.end.max(shown.end);
            }
        }
        result
    }
}

#[derive(Clone)]
pub struct OriginalText {
    pub text: SharedString,
    pub offsets: OffsetMap,
}

/// The parts of `runs` (laid end to end) inside `range`, as runs of their own.
fn runs_within(runs: &[TextRun], range: Range<usize>) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut at = 0;
    for run in runs {
        let (start, end) = (at.max(range.start), (at + run.len).min(range.end));
        if start < end {
            out.push(TextRun { len: end - start, ..run.clone() });
        }
        at += run.len;
        if at >= range.end {
            break;
        }
    }
    out
}

/// Flattened inline runs: one string, its gpui `TextRun`s, the clickable
/// link ranges, and the inline-code ranges (their rounded washes paint on a
/// canvas under the text, since a run background can only be a square box).
#[derive(Clone)]
pub struct FlatText {
    pub original: Option<OriginalText>,
    pub text: SharedString,
    pub runs: Vec<TextRun>,
    pub links: Vec<(Range<usize>, String)>,
    pub code_ranges: Vec<Range<usize>>,
    /// Reserved slots for formulas, in shown-text coordinates.
    pub math: Vec<MathSlot>,
}

/// Flatten inline runs into shaped-text inputs. Strong runs never drop below
/// semibold; table headers pass bold as the base weight.
pub fn flatten_runs(
    runs: &[InlineRun],
    theme: &Theme,
    base_weight: FontWeight,
    math_style: MathStyle,
) -> FlatText {
    let mut text = String::new();
    let mut out: Vec<TextRun> = Vec::with_capacity(runs.len());
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    let mut code_ranges: Vec<Range<usize>> = Vec::new();
    let mut slots: Vec<MathSlot> = Vec::new();
    let relabeled = runs.iter().any(|run| run.style.math);
    let mut source = String::new();
    let mut omissions: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    // Slots are placed by left-to-right glyph positions: in a paragraph with
    // right-to-left text a formula would land on the words, so there its
    // source shows instead.
    let rtl = runs.iter().any(|run| {
        run.text.chars().any(|c| {
            matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
        })
    });
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        // Inline math reads back as `$tex$`. A formula shows as its slot;
        // one zatex can't render, or too big to set, shows its source as
        // inline code instead.
        let formula = run.style.math.then(|| {
            (math_style.enabled && !rtl)
                .then(|| math::formula(&run.text, false, math_style.face))
                .flatten()
                .filter(|formula| formula.height() * math_style.scale() <= math::MAX_INLINE_EMS)
                .and_then(|formula| {
                    let slot = math::slot_text(&formula, math_style.scale())?;
                    Some((formula, slot))
                })
        });
        let delimited = run.style.math.then(|| format!("${}$", run.text));
        let run_source = delimited.as_deref().unwrap_or(&run.text);
        let (formula, slot) = match formula {
            Some(Some((formula, slot))) => (Some(Some(formula)), Some(slot)),
            Some(None) => (Some(None), None),
            None => (None, None),
        };
        let code = run.style.code || matches!(formula, Some(None));
        let shown = match (&slot, &delimited) {
            (Some(slot), _) => slot.as_str(),
            (None, Some(delimited)) => delimited.as_str(),
            (None, None) => run.style.file_label.as_deref().unwrap_or(&run.text),
        };
        let start = text.len();
        text.push_str(shown);
        if relabeled {
            let source_start = source.len();
            source.push_str(run_source);
            if shown != run_source {
                omissions.push((source_start..source.len(), start..text.len()));
            }
        }
        if let Some(Some(formula)) = formula {
            slots.push(MathSlot {
                range: start..text.len(),
                formula,
                display: false,
                scale: math_style.scale(),
            });
        }
        let mut f = if slot.is_some() {
            // Slot spaces are pinned so their width is a fixed number of ems.
            math::slot_font()
        } else if code {
            font(theme.font_mono.clone())
        } else {
            font(theme.font_body.clone())
        };
        if slot.is_none() {
            f.weight = if run.style.bold && base_weight.0 < FontWeight::SEMIBOLD.0 {
                FontWeight::SEMIBOLD
            } else {
                base_weight
            };
            f.style = if run.style.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            };
        }
        // Links stay monochrome: foreground with a muted underline. The
        // accent is kept for code and list markers.
        let is_link = run.style.link.is_some();
        let color = if code {
            theme.code_text
        } else if run.style.strikethrough {
            theme.text_muted
        } else {
            theme.text
        };
        if code {
            match code_ranges.last_mut() {
                Some(range) if range.end == start => range.end = text.len(),
                _ => code_ranges.push(start..text.len()),
            }
        }
        if let Some(url) = &run.style.link
            && url != PENDING_LINK_URL
        {
            match links.last_mut() {
                Some((range, last_url)) if range.end == start && last_url == url => {
                    range.end = text.len();
                }
                _ => links.push((start..text.len(), url.clone())),
            }
        }
        out.push(TextRun {
            len: shown.len(),
            font: f,
            color,
            background_color: run.style.highlight.then_some(theme.mark_wash),
            // A formula in a link label paints over its slot; an underline
            // there would strike through it.
            underline: ((is_link || run.style.underline) && slot.is_none()).then_some(UnderlineStyle {
                color: Some(if is_link {
                    if theme.dark {
                        theme.accent_luminous.opacity(0.55)
                    } else {
                        theme.accent.opacity(0.45)
                    }
                } else {
                    color
                }),
                thickness: px(1.0),
                wavy: false,
            }),
            strikethrough: run.style.strikethrough.then_some(gpui_kit::StrikethroughStyle {
                thickness: px(1.0),
                color: Some(theme.text_muted.opacity(0.6)),
            }),
        });
    }
    FlatText {
        original: (!omissions.is_empty()).then(|| OriginalText {
            text: source.into(),
            offsets: OffsetMap { omissions },
        }),
        text: text.into(),
        runs: out,
        links,
        code_ranges,
        math: slots,
    }
}

/// Selectable, clickable text for a flattened block.
pub(super) fn flat_text_element(
    flat: &FlatText,
    ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
) -> AnyElement {
    let math_slots: Vec<_> = flat
        .math
        .iter()
        .filter_map(|slot| {
            let color = math::color_at(&flat.runs, slot.range.start)?;
            Some((slot.clone(), color))
        })
        .collect();
    let styled = StyledText::new(flat.text.clone()).with_runs(flat.runs.clone());
    let layout = styled.layout().clone();
    let math_layout = layout.clone();
    let text_el = if flat.links.is_empty() || opts.link.is_none() {
        styled.into_any_element()
    } else {
        let links = flat.links.clone();
        let handler = opts.link.clone();
        InteractiveText::new(
            SharedString::from(format!("{}-links{ix}", opts.row_key)),
            styled,
        )
        .on_click(
            links.iter().map(|(range, _)| range.clone()).collect(),
            move |clicked, window, cx| {
                if let (Some(handler), Some((_, url))) = (&handler, links.get(clicked)) {
                    handler(url, window, cx);
                }
            },
        )
        .into_any_element()
    };
    // Underlay canvas: inline-code washes and the selection wash, painted
    // before the text (an earlier sibling paints underneath), reading glyph
    // geometry from the text's own layout. The same paint pass registers the
    // element for selection and re-registers the window mouse listeners.
    let sel_key: Arc<str> = format!("{}:{ix}", opts.row_key).into();
    let code_ranges = flat.code_ranges.clone();
    let flat_text = flat
        .original
        .as_ref()
        .map_or_else(|| flat.text.clone(), |original| original.text.clone());
    let offsets = flat.original.as_ref().map(|original| original.offsets.clone());
    let wash = theme.code_wash;
    let code_border = theme.ink(0.09);
    let sel_wash = theme.selection;
    let surface = opts.surface;
    let underlay = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, gpui_kit::HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            for range in &code_ranges {
                for rect in range_rects(&layout, range, INLINE_CODE_PAD_X, INLINE_CODE_INSET_Y) {
                    window.paint_quad(quad(
                        rect,
                        px(INLINE_CODE_RADIUS),
                        wash,
                        gpui_kit::Edges::all(px(1.0)),
                        code_border,
                        BorderStyle::default(),
                    ));
                }
            }
            if let Some(range) = selection::wash_range(surface, &sel_key) {
                let range = offsets
                    .as_ref()
                    .map_or_else(|| range.clone(), |map| map.displayed_range(range.clone()));
                for rect in range_rects(&layout, &range, 0.0, 0.0) {
                    window.paint_quad(gpui_kit::fill(rect, sel_wash));
                }
            }
            REGISTRY.with(|r| {
                r.borrow_mut().push(RegEntry {
                    surface,
                    key: sel_key.clone(),
                    text: flat_text.clone(),
                    layout: layout.clone(),
                    offsets: offsets.clone(),
                })
            });
            register_selection_listeners(
                window,
                hitbox,
                &sel_key,
                surface,
                &flat_text,
                &layout,
                offsets.clone(),
            );
        },
    )
    .absolute()
    .size_full();
    let child = selectable_text_wrap()
        .child(underlay)
        .child(text_el)
        .into_any_element();
    // Formulas paint over their reserved slots, above everything else.
    if math_slots.is_empty() {
        return child;
    }
    math::MathGlyphs {
        id: format!("{}-math-{ix}", opts.row_key).into(),
        child,
        layout: math_layout,
        slots: math_slots,
    }
    .into_any_element()
}

/// The wrapper shared by every selectable text region: `relative` so the
/// selection underlay can paint beneath the text, and an I-beam cursor.
fn selectable_text_wrap() -> Div {
    div().relative().min_w_0().cursor(CursorStyle::IBeam)
}

fn selectable_text_element(
    key: Arc<str>,
    surface: u64,
    text: SharedString,
    runs: Vec<TextRun>,
    wash: Hsla,
) -> AnyElement {
    let styled = StyledText::new(text.clone()).with_runs(runs);
    let layout = styled.layout().clone();
    let underlay = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, gpui_kit::HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            if let Some(range) = selection::wash_range(surface, &key) {
                for rect in range_rects(&layout, &range, 0.0, 0.0) {
                    window.paint_quad(gpui_kit::fill(rect, wash));
                }
            }
            REGISTRY.with(|r| {
                r.borrow_mut().push(RegEntry {
                    surface,
                    key: key.clone(),
                    text: text.clone(),
                    layout: layout.clone(),
                    offsets: None,
                })
            });
            register_selection_listeners(window, hitbox, &key, surface, &text, &layout, None);
        },
    )
    .absolute()
    .size_full();
    selectable_text_wrap()
        .child(underlay)
        .child(styled)
        .into_any_element()
}

/// One painted text element, registered per frame in document order: the
/// continuity model that lets a drag span paragraphs and list items.
struct RegEntry {
    /// Which painted surface (window) the element belongs to.
    surface: u64,
    key: Arc<str>,
    text: SharedString,
    layout: gpui_kit::TextLayout,
    offsets: Option<OffsetMap>,
}

thread_local! {
    static REGISTRY: RefCell<Vec<RegEntry>> = const { RefCell::new(Vec::new()) };
    static PAINTING_SURFACE: Cell<u64> = const { Cell::new(0) };
}

/// A zero-size canvas that clears one surface's registry entries. Paint it
/// first in the preview root, so each frame's registry holds exactly that
/// frame's visible text elements in paint order.
pub fn selection_frame_reset(surface: u64) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, _, _| {
            PAINTING_SURFACE.with(|s| s.set(surface));
            REGISTRY.with(|r| r.borrow_mut().retain(|e| e.surface != surface));
        },
    )
    .absolute()
    .w(px(0.0))
    .h(px(0.0))
}

/// Drop a closed surface's entries.
pub fn forget_surface(surface: u64) {
    REGISTRY.with(|r| r.borrow_mut().retain(|e| e.surface != surface));
}

/// `(element index, byte offset)` for a window position: the registered
/// element whose bounds contain it, else the nearest one. Vertical distance
/// stays primary so dragging past a short paragraph's edge keeps selecting
/// that line; horizontal distance tells table cells apart.
fn registry_point(position: gpui_kit::Point<gpui_kit::Pixels>) -> Option<(usize, usize)> {
    REGISTRY.with(|r| {
        let reg = r.borrow();
        let anchor_surface = selection::anchor_surface();
        let mut best: Option<(usize, f32, f32)> = None;
        for (ei, entry) in reg.iter().enumerate() {
            if entry.surface != anchor_surface {
                continue;
            }
            let b = entry.layout.bounds();
            let dx = if position.x < b.left() {
                f32::from(b.left() - position.x)
            } else if position.x > b.right() {
                f32::from(position.x - b.right())
            } else {
                0.0
            };
            let dy = if position.y < b.top() {
                f32::from(b.top() - position.y)
            } else if position.y > b.bottom() {
                f32::from(position.y - b.bottom())
            } else {
                0.0
            };
            if best.is_none_or(|(_, best_dy, best_dx)| (dy, dx) < (best_dy, best_dx)) {
                best = Some((ei, dy, dx));
            }
            if dy == 0.0 && dx == 0.0 {
                break;
            }
        }
        let (ei, _, _) = best?;
        let ix = match reg[ei].layout.index_for_position(position) {
            Ok(ix) | Err(ix) => ix,
        };
        Some((
            ei,
            reg[ei].offsets.as_ref().map_or(ix, |map| map.original(ix)),
        ))
    })
}

/// Resolve the drag head into document-ordered spans over the frame's
/// registry; true if the selection changed.
fn resolve_drag(head: (usize, usize)) -> bool {
    REGISTRY.with(|r| {
        let reg = r.borrow();
        let Some(entry) = reg.get(head.0) else {
            return false;
        };
        let filtered: Vec<_> = reg
            .iter()
            .enumerate()
            .filter(|(_, e)| e.surface == entry.surface)
            .collect();
        let Some(index) = filtered.iter().position(|(ix, _)| *ix == head.0) else {
            return false;
        };
        let elements: Vec<_> = filtered
            .iter()
            .map(|(_, e)| (e.key.as_ref(), e.text.as_ref()))
            .collect();
        selection::update_drag(&elements, (index, head.1))
    })
}

/// Continue the active drag at a window position.
pub(crate) fn update_drag_at(position: gpui_kit::Point<gpui_kit::Pixels>) -> bool {
    let Some(head) = registry_point(position) else {
        return false;
    };
    resolve_drag(head)
}

/// Register this frame's window-level mouse listeners for one text element:
/// window-level so a drag keeps tracking outside the element's bounds, and
/// frame-scoped, so every paint re-registers them.
fn register_selection_listeners(
    window: &mut Window,
    hitbox: gpui_kit::Hitbox,
    key: &Arc<str>,
    surface: u64,
    text: &SharedString,
    layout: &gpui_kit::TextLayout,
    offsets: Option<OffsetMap>,
) {
    use gpui_kit::{DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
    {
        let (key, text, layout) = (key.clone(), text.clone(), layout.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, _cx| {
            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left {
                return;
            }
            // Only start a selection when this surface receives the press;
            // later drag events stay window-wide to span text blocks.
            if hitbox.is_hovered(window) && layout.bounds().contains(&e.position) {
                let ix = match layout.index_for_position(e.position) {
                    Ok(ix) | Err(ix) => ix,
                };
                let ix = offsets.as_ref().map_or(ix, |map| map.original(ix));
                match e.click_count {
                    2 => {
                        let range = selection::word_range(&text, ix);
                        selection::begin_with_span_in(surface, &key, &text, range);
                    }
                    n if n >= 3 => {
                        selection::begin_with_span_in(surface, &key, &text, 0..text.len());
                    }
                    _ => selection::begin_in(surface, &key, ix),
                }
                window.refresh();
            } else if selection::clear_if_owner(&key) {
                window.refresh();
            }
        });
    }
    {
        let key = key.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _cx| {
            if phase != DispatchPhase::Bubble || !e.dragging() {
                return;
            }
            // Only the anchor element's listener drives the drag.
            if selection::drag_anchor(&key).is_none() {
                return;
            }
            if update_drag_at(e.position) {
                window.refresh();
            }
        });
    }
    {
        let key = key.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            if let Some(text) = selection::end_drag(&key) {
                // X11 middle-click paste.
                cx.write_to_primary(gpui_kit::ClipboardItem::new_string(text));
            }
        });
    }
}

/// The wash boxes for one byte range: one box per visual line the range
/// covers, in window coordinates. `pad_x` overhangs the box horizontally
/// (inline code); `inset_y` shrinks it vertically. Both are 0 for a
/// selection wash, which tiles seamlessly across wrapped rows.
pub(crate) fn range_rects(
    layout: &gpui_kit::TextLayout,
    range: &Range<usize>,
    pad_x: f32,
    inset_y: f32,
) -> Vec<Bounds<gpui_kit::Pixels>> {
    let bounds = layout.bounds();
    let line_height = layout.line_height();
    let position_for_index = |ix| layout.position_for_index(ix);
    let mut rects = Vec::new();
    let mut cur = range.start;
    let mut guard = 0;
    while cur < range.end && guard < 256 {
        guard += 1;
        let Some(mut p1) = position_for_index(cur) else {
            break;
        };
        // GPUI reports a soft-wrap boundary at the end of the preceding
        // row; when the next byte is on a lower row, start there instead.
        if let Some(after) = position_for_index(cur.saturating_add(1))
            && after.y > p1.y
        {
            p1 = point(bounds.left(), after.y);
        }
        let (seg_end, next) = match position_for_index(range.end) {
            Some(pe) if pe.y == p1.y => (range.end, range.end),
            _ => {
                // Largest index still on this row (binary search on y).
                let (mut lo, mut hi) = (cur, range.end);
                while hi - lo > 1 {
                    let mid = lo + (hi - lo) / 2;
                    match position_for_index(mid) {
                        Some(pm) if pm.y == p1.y => lo = mid,
                        _ => hi = mid,
                    }
                }
                (lo, lo)
            }
        };
        if let Some(p2) = position_for_index(seg_end)
            && p2.x > p1.x
        {
            rects.push(Bounds::new(
                point(p1.x - px(pad_x), p1.y + px(inset_y)),
                size(
                    p2.x - p1.x + px(2.0 * pad_x),
                    line_height - px(2.0 * inset_y),
                ),
            ));
        }
        if next <= cur {
            break;
        }
        cur = next;
    }
    rects
}

#[allow(clippy::too_many_arguments)]
fn text_element(
    runs: &[InlineRun],
    size: f32,
    line_height: f32,
    bold_default: bool,
    ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
    window: &Window,
) -> AnyElement {
    // Images become blocks of their own, splitting the paragraph around
    // them; images with only spaces between them (badges) share a row that
    // wraps, aligned as the text is.
    if let Some(image_ui) = opts.image.as_ref()
        && runs.iter().any(|run| run.style.image.is_some())
    {
        let mut elements = Vec::new();
        let mut row: Vec<AnyElement> = Vec::new();
        let mut text: Vec<InlineRun> = Vec::new();
        let sub_ix = |start: usize| ix.wrapping_mul(4099).wrapping_add(start + 1000);
        let align = opts.align;
        let flush_row = |row: &mut Vec<AnyElement>, elements: &mut Vec<AnyElement>| {
            if row.is_empty() {
                return;
            }
            let line = div().w_full().flex().flex_row().flex_wrap().items_center().gap(px(4.0));
            let line = match align {
                TableAlign::Left => line,
                TableAlign::Center => line.justify_center(),
                TableAlign::Right => line.justify_end(),
            };
            elements.push(line.children(row.drain(..)).into_any_element());
        };
        let flush_text = |text: &mut Vec<InlineRun>, elements: &mut Vec<AnyElement>, at: usize| {
            let runs = trim_lines(std::mem::take(text));
            if !runs.is_empty() {
                elements.push(text_element(&runs, size, line_height, bold_default, sub_ix(at), opts, theme, window));
            }
        };
        for (index, run) in runs.iter().enumerate() {
            if let Some(image) = &run.style.image {
                flush_text(&mut text, &mut elements, index);
                row.push(image_ui(image, format!("{}-image-{ix}-{index}", opts.row_key).into(), theme));
            } else if run.text.trim().is_empty() && !run.text.contains('\n') && !row.is_empty() {
                // A space between two images.
            } else {
                if run.text.contains('\n') || !run.text.trim().is_empty() {
                    flush_row(&mut row, &mut elements);
                }
                text.push(run.clone());
            }
        }
        flush_row(&mut row, &mut elements);
        flush_text(&mut text, &mut elements, runs.len());
        return div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .children(elements)
            .into_any_element();
    }
    let weight = if bold_default {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::NORMAL
    };
    inline_text(runs, size, line_height, weight, ix, opts, theme, window)
}

/// Text beside an image, without the spaces and line breaks that only
/// separated it from the image.
fn trim_lines(mut runs: Vec<InlineRun>) -> Vec<InlineRun> {
    while runs.first().is_some_and(|run| run.text.trim().is_empty() && run.style.image.is_none()) {
        runs.remove(0);
    }
    while runs.last().is_some_and(|run| run.text.trim().is_empty() && run.style.image.is_none()) {
        runs.pop();
    }
    if let Some(first) = runs.first_mut().filter(|run| !run.style.code) {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(last) = runs.last_mut().filter(|run| !run.style.code) {
        last.text = last.text.trim_end().to_string();
    }
    runs
}

/// A run of inline text at a size, leading and base weight: what a
/// paragraph's or heading's text is, and what the editor shows for a block
/// the caret is not in.
#[allow(clippy::too_many_arguments)]
pub fn inline_text(
    runs: &[InlineRun],
    size: f32,
    line_height: f32,
    weight: FontWeight,
    ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
    window: &Window,
) -> AnyElement {
    let flat = flatten_runs(runs, theme, weight, opts.math);
    // Lines open up just enough for tall inline formulas (fractions).
    let line_height = math::line_height(&flat, line_height, size, window);
    div()
        .text_size(px(size))
        .line_height(px(line_height))
        .child(flat_text_element(&flat, ix, opts, theme))
        .into_any_element()
}

fn render_code_block(
    language: Option<&str>,
    code: &str,
    ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
) -> AnyElement {
    if language.is_some_and(|l| l.eq_ignore_ascii_case("mermaid"))
        && let Some(handler) = opts.diagram.as_ref()
    {
        let frame_id: SharedString = format!("{}-mermaid-{ix}", opts.row_key).into();
        let diagram = match handler(code, frame_id.clone(), theme) {
            DiagramView::Source => {
                return render_code_block_source(language, code, ix, opts, theme, Vec::new());
            }
            DiagramView::Failed(reason) => {
                let notice = code_notice(format!("{frame_id}-failure").into(), reason, theme);
                return render_code_block_source(language, code, ix, opts, theme, vec![notice]);
            }
            DiagramView::Diagram(diagram) => diagram,
        };
        let toggle = diagram.toggle_source.clone();
        let toggle_action = code_icon_action(
            format!("{frame_id}-source-toggle").into(),
            if diagram.show_source {
                "Show diagram"
            } else {
                "Show source"
            },
            if diagram.show_source {
                Icons::Eye
            } else {
                Icons::FileCode
            },
            Rc::new(move |window, cx| toggle(window, cx)),
            theme,
        );
        if diagram.show_source {
            return render_code_block_source(language, code, ix, opts, theme, vec![toggle_action]);
        }
        let mut actions = vec![toggle_action];
        actions.extend(code_copy_button(code, ix, opts, theme));
        return code_block_frame(frame_id, language, actions, diagram.body, theme)
            .into_any_element();
    }
    render_code_block_source(language, code, ix, opts, theme, Vec::new())
}

fn code_icon_action(
    id: SharedString,
    label: &'static str,
    icon: Icons,
    handler: Rc<dyn Fn(&mut Window, &mut App)>,
    theme: &Theme,
) -> AnyElement {
    let hover = theme.ink(0.08);
    div()
        .id(id)
        .size(px(CODE_ACTION_SIZE))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            handler(window, cx);
        })
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
        })
        .child(Icon::new(icon).size(px(13.0)).text_color(theme.text_muted))
        .into_any_element()
}

/// A passive header marker whose tooltip explains why a fence stays source.
fn code_notice(id: SharedString, message: SharedString, theme: &Theme) -> AnyElement {
    div()
        .id(id)
        .size(px(CODE_ACTION_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(message.clone()).build(window, cx)
        })
        .child(
            Icon::new(Icons::TriangleAlert)
                .size(px(13.0))
                .text_color(theme.warning_muted),
        )
        .into_any_element()
}

fn code_copy_button(
    code: &str,
    ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
) -> Option<AnyElement> {
    opts.copy.clone().map(|copy| {
        let id: SharedString = format!("{}-copy{ix}", opts.row_key).into();
        let copied = copy.copied.as_ref() == Some(&id);
        let code_text: SharedString = code.to_string().into();
        let handler = copy.handler.clone();
        let hover = theme.ink(0.08);
        let key = id.clone();
        div()
            .id(id)
            .h(px(20.0))
            .px(px(8.0))
            .rounded(px(crate::theme::RADIUS_PILL))
            .bg(theme.ink(0.04))
            .border_1()
            .border_color(theme.border.opacity(0.45))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if copied { theme.success } else { theme.text_muted })
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                handler(key.clone(), code_text.clone(), window, cx);
            })
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Copy code").build(window, cx)
            })
            .child(
                Icon::new(if copied { Icons::Check } else { Icons::Copy })
                    .size(px(12.0))
                    .text_color(if copied { theme.success } else { theme.text_muted }),
            )
            .child(SharedString::from(if copied { "Copied" } else { "Copy" }))
            .into_any_element()
    })
}

/// Editorial code block frame: a bordered, tinted container with a dedicated
/// non-overlapping 32px top header bar (language pill left, persistent actions
/// right) so line 1 is never obscured.
fn code_block_frame(
    id: SharedString,
    language: Option<&str>,
    actions: Vec<AnyElement>,
    body: AnyElement,
    theme: &Theme,
) -> gpui_kit::Stateful<Div> {
    let lang_label: SharedString = language
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .unwrap_or("plain text")
        .to_string()
        .into();
    let header = div()
        .w_full()
        .h(px(32.0))
        .flex_none()
        .px_3()
        .bg(theme.ink(0.025))
        .border_b_1()
        .border_color(theme.border.opacity(0.5))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            div()
                .h(px(20.0))
                .px(px(8.0))
                .rounded(px(crate::theme::RADIUS_PILL))
                .bg(theme.ink(0.055))
                .flex()
                .items_center()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(lang_label),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .children(actions),
        );
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(px(CODE_RADIUS))
        .bg(theme.ink(0.035))
        .border_1()
        .border_color(theme.border.opacity(0.65))
        .overflow_hidden()
        .child(header)
        .child(body)
}

/// Code blocks above these limits render as plain monospace to avoid large
/// tree-sitter parse trees and highlight span caches on mega fences.
const MAX_HIGHLIGHT_LINES: usize = 250;
const MAX_HIGHLIGHT_BYTES: usize = 30 * 1024;

fn render_code_block_source(
    language: Option<&str>,
    code: &str,
    ix: usize,
    opts: &RenderOptions,
    theme: &Theme,
    mut extra_actions: Vec<AnyElement>,
) -> AnyElement {
    let mono = font(theme.font_mono.clone());
    let allow_highlight = code.len() <= MAX_HIGHLIGHT_BYTES
        && code.bytes().filter(|&b| b == b'\n').count() < MAX_HIGHLIGHT_LINES;
    let highlight = if allow_highlight {
        opts.highlight
            .as_ref()
            .and_then(|highlight| highlight(language, code))
    } else {
        None
    };
    let mut actions = Vec::new();
    actions.append(&mut extra_actions);
    actions.extend(code_copy_button(code, ix, opts, theme));
    let sel_wash = theme.selection;
    let lines = div()
        .min_w_full()
        .flex_none()
        .px(px(CODE_PADDING_X))
        .py(px(CODE_PADDING_Y))
        .font_family(theme.font_mono.clone())
        .text_size(px(theme.code_text_size))
        .line_height(px(theme.code_text_size * CODE_LINE_RATIO))
        .whitespace_nowrap()
        .flex()
        .flex_col()
        .children(code.split('\n').enumerate().map(|(li, line)| {
            let spans = highlight
                .as_ref()
                .and_then(|h| h.get(li))
                .map(|t| &t[..])
                .unwrap_or(&[]);
            let runs = runs_for_syntax_line(line, spans, &mono, theme.text);
            let key: Arc<str> = format!("{}-code{ix}-line{li}", opts.row_key).into();
            div().h(px(theme.code_text_size * CODE_LINE_RATIO)).flex_none().child(selectable_text_element(
                key,
                opts.surface,
                SharedString::from(line.to_string()),
                runs,
                sel_wash,
            ))
        }));
    let body = div()
        .id(SharedString::from(format!("{}-code{ix}", opts.row_key)))
        .w_full()
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .child(lines)
        .into_any_element();
    code_block_frame(
        format!("{}-code-frame{ix}", opts.row_key).into(),
        language,
        actions,
        body,
        theme,
    )
    .into_any_element()
}

/// The exact-cover `TextRun` list for one code line from its colored spans.
/// Same font everywhere, so recoloring can never change layout.
fn runs_for_syntax_line(
    line: &str,
    spans: &[(Range<usize>, Hsla)],
    mono: &gpui_kit::Font,
    plain_color: Hsla,
) -> Vec<TextRun> {
    if line.is_empty() {
        return Vec::new();
    }
    let plain = |len: usize, color: Hsla| TextRun {
        len,
        font: mono.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    if spans.is_empty() {
        return vec![plain(line.len(), plain_color)];
    }
    let push_coalesced = |runs: &mut Vec<TextRun>, len: usize, color: Hsla| {
        if len == 0 {
            return;
        }
        if let Some(last) = runs.last_mut()
            && last.color == color
        {
            last.len += len;
        } else {
            runs.push(plain(len, color));
        }
    };
    let mut runs = Vec::with_capacity(spans.len().saturating_mul(2).min(64));
    let mut at = 0usize;
    for (range, color) in spans {
        let range = range.start.max(at).min(line.len())..range.end.min(line.len());
        if range.start >= range.end {
            continue;
        }
        if range.start > at {
            push_coalesced(&mut runs, range.start - at, plain_color);
        }
        push_coalesced(&mut runs, range.len(), *color);
        at = range.end;
    }
    if at < line.len() {
        push_coalesced(&mut runs, line.len() - at, plain_color);
    }
    runs
}
