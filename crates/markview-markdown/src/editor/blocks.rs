//! The built-in node types.
//!
//! Each is a [`BlockSpec`]; the registry holds them in the order registered,
//! which is the order the slash menu lists them. An application adds a node
//! type the same way: implement [`BlockSpec`], call
//! [`BlockRegistry::register`].

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Editor;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::{ActiveTheme, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};

use gpui_kit::TestSupportExt as _;
use gpui_kit::Pixels;

use super::block::{
    BlockAttrs, BlockCaps, BlockContext, BlockInputRule, BlockLayout, BlockRegistry, BlockSpec,
    BlockType, SlashItem, leading_slot, types,
};
use super::theme::EditorTheme;

/// Register the node types the Notion-like editor ships with.
pub fn init(cx: &mut App) {
    cx.set_global(BlockRegistry::new(std::sync::Arc::new(Paragraph)));
    BlockRegistry::register(cx, Heading);
    BlockRegistry::register(cx, BulletList);
    BlockRegistry::register(cx, OrderedList);
    BlockRegistry::register(cx, TaskList);
    BlockRegistry::register(cx, Blockquote);
    BlockRegistry::register(cx, CodeBlock);
    BlockRegistry::register(cx, HorizontalRule);
    BlockRegistry::register(cx, Image);
    BlockRegistry::register(cx, Callout);
    BlockRegistry::register(cx, Toggle);
    BlockRegistry::register(cx, Table);
}

// ------------------------------------------------------------------ paragraph

pub struct Paragraph;

impl BlockSpec for Paragraph {
    fn type_name(&self) -> &'static str {
        types::PARAGRAPH
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Text".into()
    }

    fn placeholder(&self, _: &BlockAttrs) -> SharedString {
        "Write, type '/' for commands…".into()
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Text",
            subtext: "Regular text paragraph",
            keywords: &["p", "paragraph", "text"],
            group: "Style",
            icon: "type",
            run: |editor, window, cx| editor.set_paragraph(window, cx),
        }]
    }
}

// -------------------------------------------------------------------- heading

pub struct Heading;

impl BlockSpec for Heading {
    fn type_name(&self) -> &'static str {
        types::HEADING
    }

    fn label(&self, attrs: &BlockAttrs) -> SharedString {
        format!("Heading {}", attrs.level.max(1)).into()
    }

    fn layout(&self, attrs: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        // The space above a heading is relative to the heading's own size, as
        // it is in the template, so the hierarchy survives a change of base.
        let heading = theme.heading(attrs.level);
        BlockLayout {
            text_size: heading.size,
            font_weight: heading.weight,
            line_height: heading.line_height,
            margin_top: heading.size * heading.margin_above,
            margin_bottom: theme.heading_gap_below,
            heading: true,
            ..BlockLayout::new(theme)
        }
    }

    fn placeholder(&self, attrs: &BlockAttrs) -> SharedString {
        format!("Heading {}", attrs.level.max(1)).into()
    }

    fn placeholder_always(&self) -> bool {
        true
    }

    fn wrap(&self, ctx: &BlockContext, content: AnyElement, _: &mut Window, cx: &mut App) -> AnyElement {
        let p = crate::theme::Palette::current(cx);
        let id = ctx.id;
        let editor = ctx.editor.clone();
        let copied = ctx
            .editor
            .upgrade()
            .is_some_and(|e| super::view::is_heading_copied(e.entity_id(), id));
        let show_anchor = copied || ctx.reveal_controls;
        let anchor_btn = div()
            .id(("heading-anchor", id.0 as usize))
            .flex_none()
            .h(px(22.))
            .px(px(6.))
            .rounded(px(crate::theme::RADIUS_PILL))
            .flex()
            .items_center()
            .gap(px(3.))
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(if copied { p.success } else { p.text_faint })
            .when(!show_anchor, |this| {
                this.invisible()
                    .group_hover(super::view::group_name(id), |this| this.visible())
            })
            .hover(|this| this.bg(p.ink(0.05)).text_color(p.accent))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Copy heading link").build(window, cx)
            })
            .on_click(move |_, _window, cx| {
                cx.stop_propagation();
                let _ = editor.update(cx, |editor, cx| editor.copy_heading_anchor(id, cx));
            })
            .child(if copied {
                gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Check)
                    .size(px(12.))
                    .text_color(p.success)
                    .into_any_element()
            } else {
                div().child("#").into_any_element()
            });
        let anchor_wrap = div()
            .absolute()
            .left(px(-28.))
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .child(anchor_btn);
        h_flex()
            .relative()
            .w_full()
            .items_center()
            .child(anchor_wrap)
            .child(div().flex_1().min_w(px(0.)).child(content))
            .into_any_element()
    }

    fn split_into(&self, attrs: &BlockAttrs, at_end: bool) -> (BlockType, BlockAttrs) {
        if at_end {
            (types::PARAGRAPH.into(), BlockAttrs::default())
        } else {
            (types::HEADING.into(), attrs.clone())
        }
    }

    fn input_rules(&self) -> Vec<BlockInputRule> {
        vec![BlockInputRule {
            pattern: r"^(#{1,6})\s$",
            build: |caps| {
                let level = caps.get(1)?.as_str().len() as u8;
                Some((types::HEADING.into(), BlockAttrs::level(level)))
            },
        }]
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![
            SlashItem {
                title: "Heading 1",
                subtext: "Top-level heading",
                keywords: &["h", "heading1", "h1"],
                group: "Style",
                icon: "heading-1",
                run: |editor, window, cx| editor.toggle_heading(1, window, cx),
            },
            SlashItem {
                title: "Heading 2",
                subtext: "Key section heading",
                keywords: &["h2", "heading2", "subheading"],
                group: "Style",
                icon: "heading-2",
                run: |editor, window, cx| editor.toggle_heading(2, window, cx),
            },
            SlashItem {
                title: "Heading 3",
                subtext: "Subsection and group heading",
                keywords: &["h3", "heading3", "subheading"],
                group: "Style",
                icon: "heading-3",
                run: |editor, window, cx| editor.toggle_heading(3, window, cx),
            },
        ]
    }
}

// ----------------------------------------------------------------- list items

fn list_layout(theme: &EditorTheme) -> BlockLayout {
    BlockLayout {
        // A list gets air above it; items inside it sit tight together,
        // which `collapse_with_siblings` takes care of.
        margin_top: theme.section_gap,
        leading_width: theme.marker_width,
        collapse_with_siblings: true,
        ..BlockLayout::new(theme)
    }
}

pub struct BulletList;

impl BlockSpec for BulletList {
    fn type_name(&self) -> &'static str {
        types::BULLET_LIST
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Bullet List".into()
    }

    fn caps(&self) -> BlockCaps {
        BlockCaps::list()
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        list_layout(theme)
    }

    fn placeholder(&self, _: &BlockAttrs) -> SharedString {
        "List".into()
    }

    fn split_into(&self, _: &BlockAttrs, _: bool) -> (BlockType, BlockAttrs) {
        (types::BULLET_LIST.into(), BlockAttrs::default())
    }

    fn render_leading(&self, ctx: &BlockContext, _: &mut Window, cx: &mut App) -> Option<AnyElement> {
        // markview: the preview's marker.
        let theme = &crate::theme::Palette::current(cx);
        Some(leading_slot(ctx, crate::render::markdown::bullet_marker(theme, f32::from(ctx.line_height))))
    }

    fn input_rules(&self) -> Vec<BlockInputRule> {
        vec![BlockInputRule {
            pattern: r"^\s*([-+*])\s$",
            build: |_| Some((types::BULLET_LIST.into(), BlockAttrs::default())),
        }]
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Bullet List",
            subtext: "List with unordered items",
            keywords: &["ul", "li", "list", "bulletlist", "bullet list"],
            group: "Style",
            icon: "list",
            run: |editor, window, cx| editor.toggle_bullet_list(window, cx),
        }]
    }
}

pub struct OrderedList;

impl BlockSpec for OrderedList {
    fn type_name(&self) -> &'static str {
        types::ORDERED_LIST
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Numbered List".into()
    }

    fn caps(&self) -> BlockCaps {
        BlockCaps::list()
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        list_layout(theme)
    }

    fn placeholder(&self, _: &BlockAttrs) -> SharedString {
        "List".into()
    }

    fn split_into(&self, _: &BlockAttrs, _: bool) -> (BlockType, BlockAttrs) {
        (types::ORDERED_LIST.into(), BlockAttrs::default())
    }

    fn render_leading(&self, ctx: &BlockContext, _: &mut Window, cx: &mut App) -> Option<AnyElement> {
        // decimal → lower-alpha → lower-roman, cycling every three levels.
        let n = ctx.ordinal.max(1);
        let label = match ctx.indent % 3 {
            0 => format!("{n}."),
            1 => format!("{}.", alpha_ordinal(n)),
            _ => format!("{}.", roman_ordinal(n)),
        };
        // markview: the preview's marker.
        let theme = &crate::theme::Palette::current(cx);
        Some(leading_slot(
            ctx,
            crate::render::markdown::number_marker(
                label,
                theme,
                theme.md_text_size,
                f32::from(ctx.line_height),
            ),
        ))
    }

    fn input_rules(&self) -> Vec<BlockInputRule> {
        vec![BlockInputRule {
            pattern: r"^(\d+)[.)]\s$",
            build: |caps| {
                let start = caps.get(1)?.as_str().parse().ok();
                Some((
                    types::ORDERED_LIST.into(),
                    BlockAttrs {
                        start,
                        ..Default::default()
                    },
                ))
            },
        }]
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Numbered List",
            subtext: "List with ordered items",
            keywords: &["ol", "li", "list", "numberedlist", "numbered list"],
            group: "Style",
            icon: "list-ordered",
            run: |editor, window, cx| editor.toggle_ordered_list(window, cx),
        }]
    }
}

fn alpha_ordinal(n: usize) -> String {
    let mut n = n;
    let mut out = String::new();
    while n > 0 {
        let rem = (n - 1) % 26;
        out.insert(0, (b'a' + rem as u8) as char);
        n = (n - 1) / 26;
    }
    out
}

fn roman_ordinal(n: usize) -> String {
    const TABLE: [(usize, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut n = n;
    let mut out = String::new();
    for (value, glyph) in TABLE {
        while n >= value {
            out.push_str(glyph);
            n -= value;
        }
    }
    out
}

pub struct TaskList;

impl BlockSpec for TaskList {
    fn type_name(&self) -> &'static str {
        types::TASK_LIST
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "To-do list".into()
    }

    fn caps(&self) -> BlockCaps {
        BlockCaps::list()
    }

    fn layout(&self, attrs: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        BlockLayout {
            // A checked item is dimmed and struck through.
            text_opacity: if attrs.checked { 0.5 } else { 1.0 },
            strikethrough: attrs.checked,
            ..list_layout(theme)
        }
    }

    fn placeholder(&self, _: &BlockAttrs) -> SharedString {
        "To-do".into()
    }

    fn split_into(&self, _: &BlockAttrs, _: bool) -> (BlockType, BlockAttrs) {
        (types::TASK_LIST.into(), BlockAttrs::default())
    }

    fn render_leading(&self, ctx: &BlockContext, _: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let checked = ctx.attrs.checked;
        let id = ctx.id;
        let editor = ctx.editor.clone();
        // markview: the preview's checkbox.
        let theme = &crate::theme::Palette::current(cx);
        Some(leading_slot(
            ctx,
            crate::render::markdown::marker_slot(f32::from(ctx.line_height)).child(
                crate::render::markdown::task_box(checked, theme)
                    .id(("check", id.0 as usize))
                    .cursor_pointer()
                    .on_click(move |_, _window, cx| {
                        let _ = editor.update(cx, |editor, cx| editor.toggle_check(id, cx));
                    }),
            ),
        ))
    }

    fn input_rules(&self) -> Vec<BlockInputRule> {
        vec![BlockInputRule {
            pattern: r"^\s*\[([ xX])?\]\s$",
            build: |caps| {
                let checked = caps
                    .get(1)
                    .map(|m| m.as_str().eq_ignore_ascii_case("x"))
                    .unwrap_or(false);
                Some((
                    types::TASK_LIST.into(),
                    BlockAttrs {
                        checked,
                        ..Default::default()
                    },
                ))
            },
        }]
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "To-do list",
            subtext: "List with tasks",
            keywords: &["tasklist", "task list", "todo", "checklist"],
            group: "Style",
            icon: "list-todo",
            run: |editor, window, cx| editor.toggle_task_list(window, cx),
        }]
    }
}

// ----------------------------------------------------------------- blockquote

pub struct Blockquote;

impl BlockSpec for Blockquote {
    fn type_name(&self) -> &'static str {
        types::BLOCKQUOTE
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Blockquote".into()
    }

    fn caps(&self) -> BlockCaps {
        BlockCaps {
            lifts_when_empty: true,
            ..Default::default()
        }
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        BlockLayout {
            margin_top: theme.section_gap,
            margin_bottom: px(0.),
            // markview: the panel's 14px and 10px sides, as an average.
            inner_padding: if theme.quote_background.is_some() { px(12.) } else { theme.block_padding },
            collapse_with_siblings: true,
            ..BlockLayout::new(theme)
        }
    }

    fn placeholder(&self, _: &BlockAttrs) -> SharedString {
        "Empty quote".into()
    }

    fn wrap(
        &self,
        ctx: &BlockContext,
        content: AnyElement,
        _: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let _ = ctx;
        let p = crate::theme::Palette::current(cx);
        h_flex()
            .w_full()
            .items_stretch()
            .bg(p.surface_card.opacity(0.45))
            .rounded_r(px(10.))
            .overflow_hidden()
            .child(
                div()
                    .w(px(3.))
                    .flex_none()
                    .bg(p.accent.opacity(0.55)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .pl(px(14.))
                    .pr(px(14.))
                    .py(px(10.))
                    .text_color(p.text.opacity(0.88))
                    .child(content),
            )
            .into_any_element()
    }

    fn input_rules(&self) -> Vec<BlockInputRule> {
        vec![BlockInputRule {
            pattern: r"^\s*>\s$",
            build: |_| Some((types::BLOCKQUOTE.into(), BlockAttrs::default())),
        }]
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Blockquote",
            subtext: "Blockquote block",
            keywords: &["quote", "blockquote"],
            group: "Style",
            icon: "quote",
            run: |editor, window, cx| editor.toggle_blockquote(window, cx),
        }]
    }
}

// ------------------------------------------------------------------ code block

pub struct CodeBlock;

impl BlockSpec for CodeBlock {
    fn type_name(&self) -> &'static str {
        types::CODE_BLOCK
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Code Block".into()
    }

    fn caps(&self) -> BlockCaps {
        BlockCaps {
            marks: false,
            input_rules: false,
            multiline: true,
            ..Default::default()
        }
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        BlockLayout {
            text_size: theme.code_text_size,
            line_height: theme.code_line_height,
            margin_top: theme.section_gap,
            margin_bottom: px(0.),
            mono: true,
            inner_padding: theme.block_padding,
            ..BlockLayout::new(theme)
        }
    }

    fn wrap(&self, ctx: &BlockContext, content: AnyElement, _: &mut Window, cx: &mut App) -> AnyElement {
        let p = crate::theme::Palette::current(cx);
        let id = ctx.id;
        let editor = ctx.editor.clone();
        let copied = ctx
            .editor
            .upgrade()
            .is_some_and(|e| super::view::is_code_copied(e.entity_id(), id));
        let language = ctx
            .attrs
            .language
            .clone()
            .unwrap_or(SharedString::new_static("plain text"));

        let language_pill = if ctx.editable {
            div()
                .rounded(px(crate::theme::RADIUS_PILL))
                .bg(p.ink(0.055))
                .overflow_hidden()
                .child(
                    Button::new(("code-language", id.0 as usize))
                        .ghost()
                        .xsmall()
                        .label(language)
                        .dropdown_menu(move |menu, _window, _cx| {
                            let mut menu = menu.label("Language");
                            for language in CODE_LANGUAGES {
                                menu = menu.menu(
                                    *language,
                                    Box::new(super::actions::SetCodeLanguage(language)),
                                );
                            }
                            menu
                        }),
                )
                .into_any_element()
        } else {
            div()
                .h(px(20.))
                .px(px(8.))
                .rounded(px(crate::theme::RADIUS_PILL))
                .bg(p.ink(0.055))
                .flex()
                .items_center()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_muted)
                .child(language)
                .into_any_element()
        };

        let copy_button = div()
            .id(("code-copy", id.0 as usize))
            .h(px(22.))
            .px(px(8.))
            .rounded(px(crate::theme::RADIUS_PILL))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .hover(|style| style.bg(p.ink(0.08)))
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if copied { p.success } else { p.text_muted })
            .on_click(move |_, _window, cx| {
                cx.stop_propagation();
                let _ = editor.update(cx, |editor, cx| editor.copy_code_block(id, cx));
            })
            .child(
                gpui_kit::component::Icon::new(if copied {
                    gpui_kit::assets::IconName::Check
                } else {
                    gpui_kit::assets::IconName::Copy
                })
                .size(px(12.))
                .text_color(if copied { p.success } else { p.text_muted }),
            )
            .child(SharedString::from(if copied { "Copied" } else { "Copy" }));

        let header = div()
            .w_full()
            .h(px(32.))
            .flex_none()
            .px_3()
            .bg(p.ink(0.025))
            .border_b_1()
            .border_color(p.border.opacity(0.5))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(language_pill)
            .child(copy_button);

        v_flex()
            .w_full()
            .rounded(ctx.theme.radius)
            .border_1()
            .border_color(p.border.opacity(0.65))
            .bg(ctx.theme.code_block_background)
            .overflow_hidden()
            .child(header)
            .child(div().w_full().p(ctx.theme.block_padding).child(content))
            .into_any_element()
    }

    fn input_rules(&self) -> Vec<BlockInputRule> {
        vec![
            BlockInputRule {
                pattern: r"^```([a-zA-Z0-9+#-]+)?[\s]$",
                build: |caps| {
                    let language = caps.get(1).map(|m| SharedString::from(m.as_str().to_string()));
                    Some((
                        types::CODE_BLOCK.into(),
                        BlockAttrs {
                            language,
                            ..Default::default()
                        },
                    ))
                },
            },
            BlockInputRule {
                pattern: r"^~~~([a-zA-Z0-9+#-]+)?[\s]$",
                build: |caps| {
                    let language = caps.get(1).map(|m| SharedString::from(m.as_str().to_string()));
                    Some((
                        types::CODE_BLOCK.into(),
                        BlockAttrs {
                            language,
                            ..Default::default()
                        },
                    ))
                },
            },
        ]
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Code Block",
            subtext: "Code block with syntax highlighting",
            keywords: &["code", "pre"],
            group: "Style",
            icon: "code",
            run: |editor, window, cx| editor.toggle_code_block(window, cx),
        }]
    }
}

// -------------------------------------------------------------- horizontal rule

pub struct HorizontalRule;

impl BlockSpec for HorizontalRule {
    fn type_name(&self) -> &'static str {
        types::HORIZONTAL_RULE
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Separator".into()
    }

    fn caps(&self) -> BlockCaps {
        BlockCaps::atom()
    }

    // markview: the rule sits in a band one text line tall, taken out of
    // its margins, so it is as easy to hover, click and grab as a line of
    // text, and the gutter centres on it; the line itself stays put.
    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        let base = BlockLayout::new(theme);
        let band = (base.line_height_px() - px(1.)) / 2.;
        BlockLayout {
            margin_top: theme.section_gap - band,
            margin_bottom: theme.section_gap - band,
            ..base
        }
    }

    fn render_body(&self, ctx: &BlockContext, _: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let p = crate::theme::Palette::current(cx);
        let wing = || div().flex_1().h(px(1.)).bg(p.border.opacity(0.55));
        let dot = || div().size(px(3.)).rounded_full().bg(p.border_strong.opacity(0.7));
        Some(
            div()
                .w_full()
                .h(BlockLayout::new(&ctx.theme).line_height_px())
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(wing())
                .child(
                    h_flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .child(dot())
                        .child(dot())
                        .child(dot()),
                )
                .child(wing())
                .into_any_element(),
        )
    }

    fn input_rules(&self) -> Vec<BlockInputRule> {
        vec![BlockInputRule {
            pattern: r"^(---|___|\*\*\*)$",
            build: |_| Some((types::HORIZONTAL_RULE.into(), BlockAttrs::default())),
        }]
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Separator",
            subtext: "Horizontal line to separate content",
            keywords: &["hr", "horizontalRule", "line", "separator"],
            group: "Insert",
            icon: "minus",
            run: |editor, window, cx| editor.set_horizontal_rule(window, cx),
        }]
    }
}

// ----------------------------------------------------------------------- image

pub struct Image;

impl BlockSpec for Image {
    fn type_name(&self) -> &'static str {
        types::IMAGE
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Image".into()
    }

    fn caps(&self) -> BlockCaps {
        BlockCaps::atom()
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        BlockLayout {
            margin_top: theme.section_gap,
            margin_bottom: theme.section_gap,
            ..BlockLayout::new(theme)
        }
    }

    fn render_body(&self, ctx: &BlockContext, _: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let id = ctx.id;
        let editor = ctx.editor.clone();
        let selected = ctx.selected;

        let Some(src) = ctx.attrs.src.clone() else {
            let dropped = editor.clone();
            return Some(
                div()
                    .id(("image-drop", id.0 as usize))
                    .w_full()
                    .h(ctx.theme.rems(7.5))
                    .rounded(ctx.theme.radius)
                    .border_1()
                    .border_dashed()
                    .border_color(if selected {
                        cx.theme().primary
                    } else {
                        cx.theme().border
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(ctx.theme.rems(0.375))
                    .text_color(cx.theme().muted_foreground)
                    .child(super::ui::icon(
                        "image-up",
                        ctx.theme.rems(1.125),
                        cx.theme().muted_foreground,
                    ))
                    .child(if ctx.editable { "Click to upload or drag and drop" } else { "Image" })
                    .when(ctx.editable, |this| this.cursor_pointer().hover(|this| this.bg(cx.theme().muted.opacity(0.4))))
                    .on_click(move |_, window, cx| {
                        let _ = editor.update(cx, |editor, cx| editor.pick_image(id, window, cx));
                    })
                    .on_drop(move |paths: &gpui_kit::ExternalPaths, window, cx| {
                        let Some(path) = paths.paths().first().cloned() else {
                            return;
                        };
                        // markview: only an image file markview can show.
                        let _ = dropped.update(cx, |editor, cx| {
                            editor.add_image_file(id, path, window, cx)
                        });
                    })
                    .into_any_element(),
            );
        };
        // markview: its size and crop as the file gives them.
        use crate::edit::markdown::image_attrs;
        let px_of = |key: &str| {
            ctx.attrs.extra(key).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0).map(|v| v.min(10_000.0)).map(crate::parse::parser::Length::Px)
        };
        let crop = ctx.attrs.extra(image_attrs::CROP).and_then(|c| image_attrs::parse_crop(c));
        let source = super::image_edit::source_of(&src);
        let picture = crate::render::image::doc_image(source.clone(), px_of(image_attrs::WIDTH), px_of(image_attrs::HEIGHT))
            .crop(crop)
            .radius(ctx.theme.radius)
            .into_any_element();
        // markview: editing, it shows handles to size it; reading, a click
        // opens it large.
        Some(if ctx.editable {
            super::image_edit::sizable(
                super::image_edit::Sizable {
                    id,
                    picture,
                    source,
                    selected,
                    stretched: ctx.attrs.extra(image_attrs::HEIGHT).is_some(),
                    cropped: crop.is_some(),
                    sized: ctx.attrs.extra(image_attrs::WIDTH).is_some(),
                    editor: editor.clone(),
                },
                cx,
            )
        } else {
            super::lightbox::zoomable(("image-zoom", ctx.id.0 as usize), picture, source, crop, ctx.editor.clone())
        })
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Image",
            subtext: "Resizable image with caption",
            keywords: &["image", "imageUpload", "upload", "img", "picture", "media"],
            group: "Upload",
            icon: "image",
            run: |editor, window, cx| editor.set_image("", "", window, cx),
        }]
    }
}

// --------------------------------------------------------------------- callout

pub struct Callout;

impl BlockSpec for Callout {
    fn type_name(&self) -> &'static str {
        types::CALLOUT
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Callout".into()
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        BlockLayout {
            margin_top: theme.section_gap,
            inner_padding: theme.block_padding,
            ..BlockLayout::new(theme)
        }
    }

    fn placeholder(&self, _: &BlockAttrs) -> SharedString {
        "Callout".into()
    }

    fn wrap(&self, ctx: &BlockContext, content: AnyElement, _: &mut Window, cx: &mut App) -> AnyElement {
        // markview: the preview's callout. An alert's emoji stands for its
        // Lucide icon and semantic tone, which renders whether or not a color
        // emoji font is installed; any other emoji shows as itself.
        let theme = &crate::theme::Palette::current(cx);
        let emoji = ctx.attrs.emoji.clone();
        let tone = emoji
            .as_ref()
            .and_then(|e| crate::render::markdown::CalloutTone::from_kind(e));
        let marker = match tone {
            Some(tone) => crate::render::markdown::callout_icon_with_color(
                tone.icon_name(),
                tone.color(theme),
            ),
            None => match emoji {
                Some(emoji) => div().child(emoji).into_any_element(),
                None => crate::render::markdown::callout_icon("lightbulb", theme),
            },
        };
        crate::render::markdown::callout_with_tone(tone, marker, content, theme)
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Callout",
            subtext: "Make writing stand out",
            keywords: &["callout", "note", "info"],
            group: "Insert",
            icon: "info",
            run: |editor, window, cx| editor.toggle_callout(window, cx),
        }]
    }
}

// ---------------------------------------------------------------------- toggle

pub struct Toggle;

impl BlockSpec for Toggle {
    fn type_name(&self) -> &'static str {
        types::TOGGLE
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Toggle list".into()
    }

    fn caps(&self) -> BlockCaps {
        BlockCaps {
            lifts_when_empty: true,
            ..Default::default()
        }
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        BlockLayout {
            leading_width: theme.marker_width,
            // markview: a block like any other, as the preview spaces it.
            margin_top: theme.section_gap,
            ..BlockLayout::new(theme)
        }
    }

    fn placeholder(&self, _: &BlockAttrs) -> SharedString {
        "Toggle".into()
    }

    fn render_leading(&self, ctx: &BlockContext, _: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let id = ctx.id;
        let collapsed = ctx.attrs.collapsed;
        let editor = ctx.editor.clone();
        // markview: the chevron opens and closes the toggle while editing;
        // while reading it only shows which way it is.
        let theme = &crate::theme::Palette::current(cx);
        let hover = theme.element_hover;
        let editable = ctx.editable;
        Some(leading_slot(
            ctx,
            crate::render::markdown::toggle_chevron(!collapsed, theme)
                .id(("toggle", id.0 as usize))
                .when(editable, |this| {
                    this.cursor_pointer()
                        .hover(move |this| this.bg(hover))
                        .on_click(move |_, _window, cx| {
                            let _ = editor.update(cx, |editor, cx| editor.toggle_collapsed(id, cx));
                        })
                }),
        ))
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Toggle list",
            subtext: "Hide and show content",
            keywords: &["toggle", "details", "collapse"],
            group: "Style",
            icon: "chevron-right",
            run: |editor, window, cx| editor.toggle_node(types::TOGGLE, BlockAttrs::default(), window, cx),
        }]
    }
}

/// Languages offered by a code block's language menu. The set a build can
/// actually highlight comes from the `tree-sitter-*` features it enables.
pub const CODE_LANGUAGES: &[&str] = &[
    "bash", "c", "cpp", "css", "diff", "go", "html", "java", "javascript", "json", "kotlin", "lua",
    "markdown", "php", "plain text", "python", "ruby", "rust", "sql", "swift", "toml", "tsx",
    "typescript", "yaml",
];

/// Line height helper shared by specs that size their own children.
pub fn line_height(layout: &BlockLayout) -> gpui_kit::Pixels {
    layout.text_size * layout.line_height
}

/// Relative line height for a text element.
pub fn relative_line_height(layout: &BlockLayout) -> gpui_kit::DefiniteLength {
    relative(layout.line_height)
}


// ---------------------------------------------------------------------- table

/// A table of text cells. The block itself holds no text: its content lives
/// in the [`CellGrid`](super::grid::CellGrid) the editor keeps beside it.
pub struct Table;

impl BlockSpec for Table {
    fn type_name(&self) -> &'static str {
        types::TABLE
    }

    fn label(&self, _: &BlockAttrs) -> SharedString {
        "Table".into()
    }

    fn caps(&self) -> BlockCaps {
        BlockCaps::grid()
    }

    fn layout(&self, _: &BlockAttrs, theme: &EditorTheme) -> BlockLayout {
        BlockLayout {
            // markview: less the column controls above the table and the
            // add-row bar below it, which reach into the gaps.
            margin_top: theme.section_gap - theme.rems(1.375),
            margin_bottom: -theme.rems(1.375),
            ..BlockLayout::new(theme)
        }
    }

    fn render_body(
        &self,
        ctx: &BlockContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let grid = ctx.grid?;
        let columns = grid.columns();
        let widths = column_widths(ctx, grid, window, cx);
        let aligns = column_aligns(ctx, columns);
        let family = BlockLayout::new(&ctx.theme).family(&ctx.theme, cx.theme());
        let palette = crate::theme::Palette::current(cx);
        let fg = cx.theme().foreground;
        let sel_bg = cx.theme().selection.opacity(0.55);
        let border = cx.theme().border;
        let rows: Vec<AnyElement> = (0..grid.rows())
            .map(|row| {
                render_row(
                    ctx, grid, row, &widths, &aligns, &family, &palette, fg, sel_bg, border, window,
                    cx,
                )
            })
            .collect();

        // markview: a table whose columns want more than the text column
        // keeps the column's left edge and grows to the right, into the page
        // margin as far as it allows. Past that it scrolls sideways rather
        // than squeezing its columns below their comfortable widths.
        let natural: Pixels = widths.iter().map(|(natural, _)| *natural).sum::<Pixels>() + px(2.);
        let minimum: Pixels = widths.iter().map(|(_, minimum)| *minimum).sum();
        let text_column = ctx.theme.page_width - ctx.theme.page_padding * 2.;
        let reach = (natural - text_column).max(px(0.)).min(ctx.wide_room);
        ctx.reach_right.set(reach);

        // markview: the controls sit around the frame. Row deletes on the
        // left, pulled into the margin so the table stays level with the
        // text; column deletes above each column; the add-row bar along the
        // bottom and the add-column bar down the right, inside the frame.
        let side = ctx.theme.rems(1.375);
        let gap = ctx.theme.rems(0.125);
        let bar = ctx.theme.rems(1.375);

        if !ctx.editable {
            return Some(
                div()
                    .id(("table-scroll", ctx.id.0 as usize))
                    .mr(-reach)
                    .pt(side)
                    .pb(bar + px(4.))
                    .min_w(px(0.))
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .child(
                        v_flex()
                            .w_full()
                            .min_w(minimum + px(2.))
                            .child(table_frame(ctx, rows, cx)),
                    )
                    .into_any_element(),
            );
        }

        let inset = ctx.theme.table_cell_inset * 2.;
        let row_controls: Vec<AnyElement> = (0..grid.rows())
            .map(|row| row_control(ctx, row, grid.row_height(row) + inset, cx))
            .collect();
        let column_controls = h_flex()
            .pl(px(1.))
            .pr(px(1.))
            .children(
                widths
                    .iter()
                    .enumerate()
                    .map(|(column, width)| column_control(ctx, column, columns, *width, cx)),
            );

        // markview: the column controls above, the add-row bar below and
        // the add-column bar on the right all stay inside the block, so
        // hovering them keeps them showing, while the frame itself is the
        // preview's table exactly. The block row reaches right as far as
        // the table does (it reads `reach_right`), so the controls stay
        // while hovering all of it.
        Some(
            h_flex()
                .ml(-(side + gap))
                .mr(-(reach + bar + gap))
                .items_start()
                .gap(gap)
                .child(
                    v_flex()
                        .flex_none()
                        .w(side)
                        // Level with the rows: past the column controls and
                        // the frame's top border.
                        .pt(side + px(1.))
                        .children(row_controls),
                )
                .child(
                    div()
                        .id(("table-scroll", ctx.id.0 as usize))
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_x_scroll()
                        .restrict_scroll_to_axis()
                        .child(
                            v_flex()
                                .w_full()
                                .min_w(minimum + px(2.))
                                .child(column_controls)
                                .child(table_frame(ctx, rows, cx))
                                .child(add_row_button(ctx, cx)),
                        ),
                )
                .child(
                    v_flex()
                        .flex_none()
                        .self_stretch()
                        .w(bar)
                        .pt(side)
                        .pb(bar)
                        .child(add_column_button(ctx, cx)),
                )
                .into_any_element(),
        )
    }

    fn slash_items(&self) -> Vec<SlashItem> {
        vec![SlashItem {
            title: "Table",
            subtext: "Insert a table",
            keywords: &["table", "grid", "rows", "columns"],
            group: "Insert",
            icon: "table",
            run: |editor, window, cx| editor.insert_table(3, 3, window, cx),
        }]
    }
}

/// markview: each column's width from the widest text in it (its share of
/// the table, as the preview sizes columns) and the narrowest it may get,
/// which still holds its longest word and is comfortable to read.
fn column_widths(
    ctx: &BlockContext,
    grid: &super::grid::CellGrid,
    window: &mut Window,
    cx: &mut App,
) -> Vec<(Pixels, Pixels)> {
    grid.cached_column_widths(ctx.theme.table_text_size, ctx.theme.table_framed, || {
        // The cell's padding, both sides, as the preview's (12px each).
        let room = px(24.);
        (0..grid.columns())
            .map(|column| {
                let mut widest = px(0.);
                let mut longest_word = px(0.);
                for row in 0..grid.rows() {
                    let Some(cell) = grid.cell(super::grid::CellPosition::new(row, column)) else {
                        continue;
                    };
                    let (width, word) = cell_text_width(ctx, cell, row, window, cx);
                    widest = widest.max(width);
                    longest_word = longest_word.max(word);
                }
                // The preview's measures: content at least 48px wide; a column
                // holds its longest word (with a little slack) and wraps long
                // text no narrower than is comfortable, past which the table
                // scrolls.
                let natural = widest.max(px(48.)) + room;
                let minimum = (longest_word + room + px(14.))
                    .max(natural.min(ctx.theme.table_comfortable_column));
                (natural, minimum)
            })
            .collect()
    })
}

/// How wide a cell's text is set on one line, and its longest word.
fn cell_text_width(
    ctx: &BlockContext,
    cell: &super::grid::Cell,
    row: usize,
    window: &mut Window,
    cx: &mut App,
) -> (Pixels, Pixels) {
    let size = ctx.theme.table_text_size;
    let text = cell.text().replace('\n', " ");
    if text.is_empty() {
        return (px(0.), px(0.));
    }
    let base = gpui_kit::Font {
        // markview: the header's weight as drawn (framed).
        weight: if row == 0 { FontWeight::SEMIBOLD } else { FontWeight::NORMAL },
        ..crate::theme::font(BlockLayout::new(&ctx.theme).family(&ctx.theme, cx.theme()))
    };
    // markview: measured with the cell's marks as drawn: inline
    // code in the mono font, bold text bold.
    let runs = cell.marks().runs();
    let font_at = |at: usize| {
        let kinds = runs
            .iter()
            .find(|(range, _)| range.contains(&at))
            .map(|(_, kinds)| kinds.as_slice())
            .unwrap_or(&[]);
        let mut font = base.clone();
        if kinds.contains(&super::mark::MarkKind::Code) {
            font.family = cx.theme().mono_font_family.clone();
        } else if kinds.contains(&super::mark::MarkKind::Bold) {
            font.weight = FontWeight::BOLD;
        }
        font
    };
    let shape = |range: std::ops::Range<usize>| {
        let mut runs: Vec<gpui_kit::TextRun> = Vec::new();
        for (at, c) in text[range.clone()].char_indices() {
            let font = font_at(range.start + at);
            match runs.last_mut() {
                Some(run) if run.font == font => run.len += c.len_utf8(),
                _ => runs.push(gpui_kit::TextRun {
                    len: c.len_utf8(),
                    font,
                    color: cx.theme().foreground,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }),
            }
        }
        window
            .text_system()
            .shape_line(text[range].to_string().into(), size, &runs, None)
            .width
    };
    // Each word shaped on its own, as the preview measures them.
    let mut longest_word = px(0.);
    let mut start = 0;
    for (at, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        if c == ' ' {
            if at > start {
                longest_word = longest_word.max(shape(start..at).ceil());
            }
            start = at + 1;
        }
    }
    (shape(0..text.len()), longest_word)
}

/// markview: how each column's cells sit, from the table's alignment row
/// (`:---`, `:---:`, `---:`), kept in the `columns` attribute.
#[derive(Clone, Copy, PartialEq)]
enum ColumnAlign {
    Start,
    Center,
    End,
}

fn column_aligns(ctx: &BlockContext, columns: usize) -> Vec<ColumnAlign> {
    let stored = ctx.attrs.extra(super::grid::COLUMNS_ATTRIBUTE).map(|s| s.to_string()).unwrap_or_default();
    let mut aligns: Vec<ColumnAlign> = stored
        .split('|')
        .map(|a| {
            let a = a.trim();
            match (a.starts_with(':'), a.ends_with(':') && a.len() > 1) {
                (true, true) => ColumnAlign::Center,
                (false, true) => ColumnAlign::End,
                _ => ColumnAlign::Start,
            }
        })
        .collect();
    aligns.resize(columns, ColumnAlign::Start);
    aligns
}

fn table_frame(ctx: &BlockContext, rows: Vec<AnyElement>, cx: &mut App) -> AnyElement {
    let id = ctx.id;
    let framed = ctx.theme.table_framed;
    v_flex()
        .id(("table", id.0 as usize))
        .test_support()
        .rounded(px(crate::theme::RADIUS_CONTROL))
        .overflow_hidden()
        .border_1()
        .border_color(if framed { cx.theme().border } else { gpui_kit::transparent_black() })
        .when(ctx.selected, |this| this.border_color(cx.theme().primary))
        .child(v_flex().w_full().children(rows))
        .into_any_element()
}

/// markview: the control above a column that takes the column away.
fn column_control(
    ctx: &BlockContext,
    column: usize,
    columns: usize,
    (natural, minimum): (Pixels, Pixels),
    cx: &mut App,
) -> AnyElement {
    let p = crate::theme::Palette::current(cx);
    let id = ctx.id;
    let editor = ctx.editor.clone();
    div()
        .flex_grow(f32::from(natural))
        .flex_shrink(f32::from(natural))
        .flex_basis(px(0.))
        .min_w(minimum)
        .h(ctx.theme.rems(1.375))
        .flex()
        .items_center()
        .justify_center()
        .when(!ctx.reveal_controls || !ctx.editable || columns <= 1, |this| {
            this.invisible()
                .when(ctx.editable && columns > 1, |this| {
                    this.group_hover(super::view::group_name(id), |this| this.visible())
                })
        })
        .child(
            div()
                .id(("drop-column", column))
                .size(px(22.))
                .rounded_full()
                .bg(p.ink(0.04))
                .border_1()
                .border_color(p.border.opacity(0.45))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(p.text_muted)
                .opacity(0.55)
                .hover(|this| {
                    this.opacity(1.0)
                        .bg(p.danger.opacity(0.12))
                        .border_color(p.danger.opacity(0.35))
                        .text_color(p.danger)
                })
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("Remove column").build(window, cx)
                })
                .on_click(move |_, window, cx| {
                    let _ = editor.update(cx, |editor, cx| editor.remove_column(id, column, window, cx));
                })
                .child(
                    gpui_kit::component::Icon::new(super::ui::Lucide("x"))
                        .size(px(12.)),
                ),
        )
        .into_any_element()
}

fn render_row(
    ctx: &BlockContext,
    grid: &super::grid::CellGrid,
    row: usize,
    widths: &[(Pixels, Pixels)],
    aligns: &[ColumnAlign],
    family: &SharedString,
    palette: &crate::theme::Palette,
    fg: gpui_kit::Hsla,
    sel_bg: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    _window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let header = row == 0;
    let columns = widths.len();
    let framed = ctx.theme.table_framed;
    let inset = ctx.theme.table_cell_inset;
    // Every cell in a row is as tall as the tallest text in it, and each one
    // asks its own input how much height that takes.
    let text_height = grid.row_text_height(row);
    let row_height = grid.row_height(row);
    let fallback_line_height = ctx.theme.table_text_size * ctx.theme.table_line_height;
    let hairline = palette.hairline(0.04);
    let cells: Vec<AnyElement> = (0..columns)
        .filter_map(|column| {
            let cell = grid.cell(super::grid::CellPosition::new(row, column))?;
            let mounted = cell.state();
            // markview: a centered or right-aligned column sets each active
            // cell's input as wide as its text (plus the caret's room), and
            // places it; static cells align with flex directly without
            // re-shaping text every frame.
            let align = aligns[column];
            let fitted = (mounted.is_some()
                && align != ColumnAlign::Start
                && !cell.text().contains('\n'))
            .then(|| cell_text_width(ctx, cell, row, _window, cx).0.ceil() + px(8.))
            .filter(|width| *width + px(24.) < widths[column].1);
            // markview: cells selected by a drag across them wear the
            // selection colour, and editable cells report where they sit so a
            // pointer can be turned into a cell.
            let at = super::grid::CellPosition::new(row, column);
            let picked = super::cell_selection::cell_is_selected(ctx.cell_range, at);
            let probe = ctx.editable.then(|| {
                let editor = ctx.editor.clone();
                let block = ctx.id;
                gpui_kit::canvas(
                    move |bounds, _, cx| {
                        let _ = editor.update(cx, |this, _| {
                            this.cell_bounds.insert((block, at), bounds);
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            });
            let outer = div()
                .relative()
                .flex_grow(f32::from(widths[column].0))
                .flex_shrink(f32::from(widths[column].0))
                .flex_basis(px(0.))
                .min_w(widths[column].1)
                .py(inset)
                .when_some(probe, |this, probe| this.child(probe))
                .when(picked, |this| this.bg(sel_bg))
                .when(framed && column + 1 < columns, |this| {
                    this.border_r_1().border_color(hairline)
                });
            if let Some(state) = mounted {
                let content = Editor::new(state)
                    .when_some(fitted, |this, width| this.w(width + px(24.)))
                    .readonly(!ctx.editable)
                    .appearance(false)
                    .bordered(false)
                    .h(cell.height(text_height))
                    .text_size(ctx.theme.table_text_size)
                    .line_height(relative(ctx.theme.table_line_height))
                    .font_family(family.clone())
                    .text_color(fg)
                    .when(header, |this| {
                        this.font_weight(if framed { FontWeight::SEMIBOLD } else { FontWeight::BOLD })
                    });
                Some(
                    outer
                        .when(fitted.is_some(), |this| {
                            this.flex()
                                .when(align == ColumnAlign::Center, |this| this.justify_center())
                                .when(align == ColumnAlign::End, |this| this.justify_end())
                        })
                        .child(content)
                        .into_any_element(),
                )
            } else {
                let text = cell.shared_text();
                Some(
                    outer
                        .min_h(cell.fallback_height(fallback_line_height))
                        .px(px(12.))
                        .text_size(ctx.theme.table_text_size)
                        .line_height(relative(ctx.theme.table_line_height))
                        .font_family(family.clone())
                        .text_color(fg)
                        .when(header, |this| {
                            this.font_weight(if framed { FontWeight::SEMIBOLD } else { FontWeight::BOLD })
                        })
                        .when(align != ColumnAlign::Start, |this| {
                            this.flex()
                                .when(align == ColumnAlign::Center, |this| this.justify_center())
                                .when(align == ColumnAlign::End, |this| this.justify_end())
                        })
                        .when(ctx.editable, |this| {
                            let editor = ctx.editor.clone();
                            let block = ctx.id;
                            this.cursor_text().on_mouse_down(
                                gpui_kit::MouseButton::Left,
                                move |_, window, cx| {
                                    cx.stop_propagation();
                                    let _ = editor.update(cx, |this, cx| {
                                        this.focus_cell(block, at, window, cx);
                                    });
                                },
                            )
                        })
                        .child(text)
                        .into_any_element(),
                )
            }
        })
        .collect();

    h_flex()
        .w_full()
        .h(row_height + inset * 2.)
        .items_stretch()
        .when(framed && header, |this| {
            this.bg(palette.surface_card.opacity(if palette.dark { 0.72 } else { 0.65 }))
        })
        .when(!header, |this| this.hover(|s| s.bg(palette.ink(0.03))))
        // Header row gets a crisp border_strong bottom rule; framed rows show
        // lines under every row; bare tables only between rows.
        .when(if framed { row < grid.rows() } else { row + 1 < grid.rows() }, |this| {
            this.border_b_1().border_color(if header {
                palette.border_strong
            } else if framed {
                border
            } else {
                ctx.theme.table_rule
            })
        })
        .children(cells)
        .into_any_element()
}

/// The control beside a row that takes the row away.
fn row_control(
    ctx: &BlockContext,
    row: usize,
    row_height: gpui_kit::Pixels,
    cx: &mut App,
) -> AnyElement {
    let p = crate::theme::Palette::current(cx);
    let id = ctx.id;
    let editor = ctx.editor.clone();
    div()
        .w(ctx.theme.rems(1.375))
        .h(row_height)
        .flex()
        .items_center()
        .justify_center()
        .when(!ctx.reveal_controls || !ctx.editable, |this| {
            this.invisible().when(ctx.editable, |this| {
                this.group_hover(super::view::group_name(id), |this| this.visible())
            })
        })
        .child(
            div()
                .id(("drop-row", row))
                .size(px(22.))
                .rounded_full()
                .bg(p.ink(0.04))
                .border_1()
                .border_color(p.border.opacity(0.45))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(p.text_muted)
                .opacity(0.55)
                .hover(|this| {
                    this.opacity(1.0)
                        .bg(p.danger.opacity(0.12))
                        .border_color(p.danger.opacity(0.35))
                        .text_color(p.danger)
                })
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("Remove row").build(window, cx)
                })
                .on_click(move |_, window, cx| {
                    let _ = editor.update(cx, |editor, cx| editor.remove_row(id, row, window, cx));
                })
                .child(
                    gpui_kit::component::Icon::new(super::ui::Lucide("x"))
                        .size(px(12.)),
                ),
        )
        .into_any_element()
}

fn add_row_button(ctx: &BlockContext, cx: &mut App) -> AnyElement {
    let p = crate::theme::Palette::current(cx);
    let id = ctx.id;
    let editor = ctx.editor.clone();
    let rows = ctx.grid.map(super::grid::CellGrid::rows).unwrap_or(1);
    div()
        .w_full()
        .h(ctx.theme.rems(1.375))
        .mt(px(4.))
        .rounded(px(crate::theme::RADIUS_PILL))
        .border_1()
        .border_dashed()
        .border_color(p.border.opacity(0.7))
        .bg(p.ink(0.02))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .cursor_pointer()
        .text_size(px(11.))
        .text_color(p.text_muted)
        .when(!ctx.reveal_controls || !ctx.editable, |this| {
            this.invisible().when(ctx.editable, |this| {
                this.group_hover(super::view::group_name(id), |this| this.visible())
            })
        })
        .hover(|this| {
            this.border_color(p.accent.opacity(0.75))
                .bg(p.accent.opacity(0.08))
                .text_color(p.accent)
        })
        .child(SharedString::from("+ Row"))
        .id(("add-row", id.0 as usize))
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Add row").build(window, cx)
        })
        .test_support()
        .on_click(move |_, window, cx| {
            let _ = editor.update(cx, |editor, cx| {
                editor.insert_row(id, rows.saturating_sub(1), window, cx)
            });
        })
        .into_any_element()
}

fn add_column_button(ctx: &BlockContext, cx: &mut App) -> AnyElement {
    let p = crate::theme::Palette::current(cx);
    let id = ctx.id;
    let editor = ctx.editor.clone();
    let columns = ctx.grid.map(super::grid::CellGrid::columns).unwrap_or(1);
    // markview: a bar down the table's full height, as the add-row bar runs
    // its full width.
    div()
        .flex_1()
        .w_full()
        .ml(px(4.))
        .rounded(px(crate::theme::RADIUS_PILL))
        .border_1()
        .border_dashed()
        .border_color(p.border.opacity(0.7))
        .bg(p.ink(0.02))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(p.text_muted)
        .when(!ctx.reveal_controls || !ctx.editable, |this| {
            this.invisible().when(ctx.editable, |this| {
                this.group_hover(super::view::group_name(id), |this| this.visible())
            })
        })
        .hover(|this| {
            this.border_color(p.accent.opacity(0.75))
                .bg(p.accent.opacity(0.08))
                .text_color(p.accent)
        })
        .child(
            gpui_kit::component::Icon::new(super::ui::Lucide("plus"))
                .size(px(12.)),
        )
        .id(("add-column", id.0 as usize))
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Add column").build(window, cx)
        })
        .test_support()
        .on_click(move |_, window, cx| {
            let _ = editor.update(cx, |editor, cx| {
                editor.insert_column(id, columns.saturating_sub(1), window, cx)
            });
        })
        .into_any_element()
}
