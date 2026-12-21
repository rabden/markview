//! markview's own block types for the editor: Markdown it cannot model
//! (kept as source), display math and Mermaid diagrams. The rendered math
//! and diagrams come from the preview's renderer, through [`Rendered`].

use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use crate::editor::block::{
    BlockAttrs, BlockCaps, BlockContext, BlockInputRule, BlockLayout, BlockRegistry, BlockSpec, SlashItem,
};
use crate::editor::EditorTheme;

use super::markdown::kinds;

/// Draws what a math or Mermaid block's source renders to, for the editor
/// to show under the source. Installed by the app; `None` when the source
/// does not render (yet).
pub struct Rendered(pub Rc<dyn Fn(&str, &str, &RenderContext, &mut Window, &mut App) -> Option<AnyElement>>);

/// Where a block's source is drawn: what its relative image paths are
/// relative to, and whether the document is being edited (links in it then
/// don't follow on a click, which opens the source).
#[derive(Clone, Default)]
pub struct RenderContext {
    pub base: Option<String>,
    pub editable: bool,
}

impl Global for Rendered {}

/// Register markview's block types, drawn by the preview's renderer.
pub fn init(cx: &mut App) {
    cx.set_global(Rendered(Rc::new(crate::render::render_for_editor)));
    cx.set_global(crate::editor::atoms::InlineAtoms {
        scan: super::inline::atom_scan,
        render: Rc::new(crate::render::atom_element),
    });
    cx.set_global(crate::editor::CellCodec {
        decode: super::markdown::decode_cell,
        encode: super::markdown::encode_cell,
    });
    BlockRegistry::register(cx, Raw);
    BlockRegistry::register(cx, Math);
    BlockRegistry::register(cx, Mermaid);
    BlockRegistry::register(cx, super::image_grid::ImageGrid);
}

fn source_caps() -> BlockCaps {
    BlockCaps { marks: false, input_rules: false, multiline: true, ..Default::default() }
}

fn source_layout(theme: &EditorTheme) -> BlockLayout {
    BlockLayout {
        text_size: theme.code_text_size,
        line_height: theme.code_line_height,
        margin_top: theme.section_gap,
        mono: true,
        inner_padding: theme.block_padding,
        ..BlockLayout::new(theme)
    }
}

/// A block kept as source (math, a diagram, Markdown the editor has no
/// block for) reads as what its source renders to, in both modes and in the
/// same place. Editing it opens its source in a popover under it, the way
/// Notion edits an equation, so the document around it never moves.
fn source_block(
    ctx: &BlockContext,
    label: &'static str,
    content: AnyElement,
    rendered: Option<AnyElement>,
    empty: Option<&'static str>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let id = ctx.id;
    let shown = match (rendered, empty) {
        (Some(rendered), _) => rendered,
        (None, Some(empty)) => div()
            .w_full()
            .py(ctx.theme.rems(0.5))
            .text_size(ctx.theme.ui_small_text_size)
            .text_color(theme.muted_foreground)
            .child(empty)
            .into_any_element(),
        (None, None) => div().into_any_element(),
    };
    let editor = ctx.editor.clone();
    let editable = ctx.editable;
    // The source input stays in the tree while the popover is shut, out of
    // sight and taking no room, so focusing the block (a click, an arrow
    // key) has an input to land in; the popover then shows it.
    let (content, parked) = if ctx.focused {
        (Some(content), None)
    } else {
        (None, Some(div().w_full().h(px(0.)).overflow_hidden().child(content)))
    };
    div()
        .id(("source-block", id.0 as usize))
        .relative()
        .w_full()
        .child(
            div()
                .w_full()
                .rounded(px(crate::theme::RADIUS_CONTROL))
                .border_1()
                .when(ctx.focused, |this| {
                    let p = crate::theme::Palette::current(cx);
                    this.bg(p.accent.opacity(if p.dark { 0.08 } else { 0.05 }))
                        .border_color(p.accent.opacity(0.35))
                })
                .when(!ctx.focused, |this| this.border_color(transparent_black()))
                .when(editable, |this| {
                    this.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        // Ahead of the page, which would take the focus back.
                        window.prevent_default();
                        let _ = editor.update(cx, |editor, cx| {
                            editor.focus_block(id, crate::editor::view::Caret::End, window, cx)
                        });
                    })
                })
                .child(shown),
        )
        .children(parked)
        .when_some(content, |this, content| {
            let width = ctx.theme.page_width - ctx.theme.page_padding * 2.;
            let editor = ctx.editor.clone();
            let p = crate::theme::Palette::current(cx);
            this.child(
                div().absolute().top_full().left_0().child(
                    deferred(
                        anchored().snap_to_window_with_margin(px(8.)).child(crate::editor::ui::pop_in(
                            ("source-popover-enter", id.0 as usize),
                            // markview: harmonized floating surface (RADIUS_CARD,
                            // whisper border, two-layer ambient shadow), header
                            // naming the source with a luminous Done pill and
                            // its Escape keycap.
                            div()
                                .occlude()
                                .mt(ctx.theme.rems(0.25))
                                .w(width)
                                .flex()
                                .flex_col()
                                .rounded(px(crate::theme::RADIUS_CARD))
                                .border_1()
                                .border_color(p.accent_glow)
                                .bg(p.surface_overlay)
                                .shadow(vec![
                                    BoxShadow::new(
                                        px(0.),
                                        px(12.),
                                        hsla(0., 0., 0., if p.dark { 0.40 } else { 0.14 }),
                                    )
                                    .blur_radius(px(32.)),
                                    BoxShadow::new(
                                        px(0.),
                                        px(3.),
                                        hsla(0., 0., 0., if p.dark { 0.24 } else { 0.08 }),
                                    )
                                    .blur_radius(px(8.)),
                                ])
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .px(ctx.theme.block_padding)
                                        .py(ctx.theme.rems(0.375))
                                        .border_b_1()
                                        .border_color(p.border.opacity(0.45))
                                        .text_size(ctx.theme.ui_small_text_size)
                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                        .text_color(p.text_muted)
                                        .child(label)
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child({
                                                    let editor_done = editor.clone();
                                                    div()
                                                        .id(("source-done", id.0 as usize))
                                                        .px(px(12.))
                                                        .py(px(3.))
                                                        .rounded(px(crate::theme::RADIUS_PILL))
                                                        .bg(p.accent)
                                                        .text_color(p.on_accent)
                                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                        .cursor_pointer()
                                                        .hover(|s| s.opacity(0.88))
                                                        .active(|s| s.opacity(0.76))
                                                        .on_click(move |_, window, cx| {
                                                            let _ = editor_done.update(cx, |editor, cx| {
                                                                editor.select_block_as_node(id, window, cx);
                                                            });
                                                        })
                                                        .child("Done")
                                                })
                                                .child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(2.))
                                                        .rounded(px(6.))
                                                        .border_1()
                                                        .border_color(p.border.opacity(0.7))
                                                        .bg(p.surface_raised)
                                                        .text_size(px(11.))
                                                        .text_color(p.text_muted)
                                                        .child("Esc"),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .px(ctx.theme.block_padding)
                                        .pt(ctx.theme.rems(0.375))
                                        .pb(ctx.theme.rems(0.5))
                                        .child(content),
                                )
                                .child(
                                    canvas(
                                        move |bounds, _, cx| {
                                            let _ = editor.update(cx, |editor, _| {
                                                editor.note_source_popover(bounds)
                                            });
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full(),
                                ),
                            -4.,
                            cx,
                        )),
                    )
                    .with_priority(1),
                ),
            )
        })
        .into_any_element()
}

fn rendered(kind: &str, ctx: &BlockContext, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if ctx.text.trim().is_empty() {
        return None;
    }
    let render = cx.try_global::<Rendered>()?.0.clone();
    let context = RenderContext {
        base: ctx.attrs.extra(super::image_grid::BASE).map(|base| base.to_string()),
        editable: ctx.editable,
    };
    render(kind, ctx.text, &context, window, cx)
}

/// Markdown the editor has no block for, edited as its source.
pub struct Raw;

impl BlockSpec for Raw {
    fn type_name(&self) -> &'static str {
        kinds::RAW
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Markdown".into()
    }

    fn caps(&self) -> BlockCaps {
        source_caps()
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        source_layout(theme)
    }

    fn placeholder(&self, _: &BlockAttrs) -> SharedString {
        "Markdown source".into()
    }

    fn wrap(&self, ctx: &BlockContext, content: AnyElement, window: &mut Window, cx: &mut App) -> AnyElement {
        let shown = rendered(kinds::RAW, ctx, window, cx);
        source_block(ctx, "Markdown", content, shown, None, cx)
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Markdown",
            subtext: "Raw Markdown or HTML, kept as written",
            keywords: &["markdown", "raw", "html", "source"],
            group: "Insert",
            icon: "file-code",
            run: |editor, window, cx| editor.turn_into(kinds::RAW, BlockAttrs::default(), window, cx),
        }]
    }
}

/// A display formula: TeX source, rendered above it.
pub struct Math;

impl BlockSpec for Math {
    fn type_name(&self) -> &'static str {
        kinds::MATH
    }

    /// `$$` and a space (or GitHub's ```` ```math ```` fence) start a math
    /// block. The pattern is long on purpose: rules are tried longest first,
    /// so this one wins over the code block's ```` ```lang ````.
    fn input_rules(&self) -> Vec<BlockInputRule> {
        vec![BlockInputRule {
            pattern: r"^(?:\$\$|```math|~~~math|```latex|~~~latex)[\s]$",
            build: |_| Some((kinds::MATH.into(), BlockAttrs::default())),
        }]
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Math".into()
    }

    fn caps(&self) -> BlockCaps {
        source_caps()
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        source_layout(theme)
    }

    fn placeholder(&self, _: &BlockAttrs) -> SharedString {
        "TeX, like e^{i\\pi} + 1 = 0".into()
    }

    fn wrap(&self, ctx: &BlockContext, content: AnyElement, window: &mut Window, cx: &mut App) -> AnyElement {
        let math = rendered(kinds::MATH, ctx, window, cx);
        source_block(ctx, "TeX", content, math, Some("Empty equation"), cx)
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Math",
            subtext: "A display formula in TeX",
            keywords: &["math", "equation", "latex", "tex", "formula"],
            group: "Insert",
            icon: "sigma",
            run: |editor, window, cx| editor.turn_into(kinds::MATH, BlockAttrs::default(), window, cx),
        }]
    }
}

/// A Mermaid diagram: its source, drawn above it.
pub struct Mermaid;

impl BlockSpec for Mermaid {
    fn type_name(&self) -> &'static str {
        kinds::MERMAID
    }

    /// ```` ```mermaid ```` starts a diagram, not a code block that only
    /// becomes one when the file is opened again.
    fn input_rules(&self) -> Vec<BlockInputRule> {
        vec![BlockInputRule {
            pattern: r"^(?:```|~~~)(?:mermaid|Mermaid|MERMAID)[\s]$",
            build: |_| Some((kinds::MERMAID.into(), BlockAttrs::default())),
        }]
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Mermaid".into()
    }

    fn caps(&self) -> BlockCaps {
        source_caps()
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        source_layout(theme)
    }

    fn placeholder(&self, _: &BlockAttrs) -> SharedString {
        "graph TD; A --> B".into()
    }

    fn wrap(&self, ctx: &BlockContext, content: AnyElement, window: &mut Window, cx: &mut App) -> AnyElement {
        let diagram = rendered(kinds::MERMAID, ctx, window, cx);
        source_block(ctx, "Mermaid", content, diagram, Some("Empty diagram"), cx)
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Diagram",
            subtext: "A Mermaid flowchart, sequence or chart",
            keywords: &["mermaid", "diagram", "chart", "flowchart", "graph"],
            group: "Insert",
            icon: "workflow",
            run: |editor, window, cx| editor.turn_into(kinds::MERMAID, BlockAttrs::default(), window, cx),
        }]
    }
}
