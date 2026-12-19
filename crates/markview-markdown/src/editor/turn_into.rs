//! markview: what a block can be turned into. Each block falls in a family
//! by what it holds, and only a conversion that keeps what it holds, and
//! that Markdown can write, is offered:
//!
//! - prose (text, headings, lists, quote, callout, toggle) turns into any
//!   other prose type, or a code block; a heading or a toggle's summary is
//!   one line, so text with line breaks is never offered either;
//! - source (code, math, Mermaid) turns into another kind of source, or
//!   text; raw HTML only into a code block, which shows it as written;
//! - a divider, image, image grid or table holds nothing to carry over and
//!   turns into nothing: its menus leave "Turn into" out.
//!
//! With several blocks selected, the menu offers what every one of them can
//! become.

use crate::edit::markdown::{kinds, note_callout_attrs};

use super::block::{BlockAttrs, types};

/// One "Turn into" entry: its label and the type and attributes it sets.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub label: &'static str,
    pub ty: &'static str,
    pub attrs: BlockAttrs,
}

fn target(label: &'static str, ty: &'static str, attrs: BlockAttrs) -> Target {
    Target { label, ty, attrs }
}

/// Every prose type, in menu order.
fn prose() -> Vec<Target> {
    vec![
        target("Text", types::PARAGRAPH, BlockAttrs::default()),
        target("Heading 1", types::HEADING, BlockAttrs::level(1)),
        target("Heading 2", types::HEADING, BlockAttrs::level(2)),
        target("Heading 3", types::HEADING, BlockAttrs::level(3)),
        target("Bulleted list", types::BULLET_LIST, BlockAttrs::default()),
        target("Numbered list", types::ORDERED_LIST, BlockAttrs::default()),
        target("To-do list", types::TASK_LIST, BlockAttrs::default()),
        target("Quote", types::BLOCKQUOTE, BlockAttrs::default()),
        target("Callout", types::CALLOUT, note_callout_attrs()),
        target("Toggle", types::TOGGLE, BlockAttrs::default()),
    ]
}

fn code() -> Target {
    target("Code block", types::CODE_BLOCK, BlockAttrs::default())
}

fn is_prose(ty: &str) -> bool {
    [
        types::PARAGRAPH,
        types::HEADING,
        types::BULLET_LIST,
        types::ORDERED_LIST,
        types::TASK_LIST,
        types::BLOCKQUOTE,
        types::CALLOUT,
        types::TOGGLE,
    ]
    .contains(&ty)
}

/// Whether `t` is what the block already is.
fn is_same(t: &Target, ty: &str, level: u8) -> bool {
    t.ty == ty && (ty != types::HEADING || t.attrs.level == level)
}

/// What one block, of type `ty` (a heading's `level`) holding `text`, can be
/// turned into.
pub fn targets_for(ty: &str, level: u8, text: &str) -> Vec<Target> {
    let mut out = family(ty, text);
    out.retain(|t| !is_same(t, ty, level));
    out
}

/// Every type of the block's family it may take, its own among them.
fn family(ty: &str, text: &str) -> Vec<Target> {
    let one_line = !text.contains('\n');
    if is_prose(ty) {
        let mut out: Vec<Target> = prose()
            .into_iter()
            .filter(|t| one_line || !matches!(t.ty, types::HEADING | types::TOGGLE))
            .collect();
        out.push(code());
        out
    } else if ty == types::CODE_BLOCK || ty == kinds::MATH || ty == kinds::MERMAID {
        vec![
            target("Text", types::PARAGRAPH, BlockAttrs::default()),
            code(),
            target("Math", kinds::MATH, BlockAttrs::default()),
            target("Mermaid diagram", kinds::MERMAID, BlockAttrs::default()),
        ]
    } else if ty == kinds::RAW {
        vec![code()]
    } else {
        Vec::new()
    }
}

/// What every one of `blocks` (type, heading level, text) can be turned
/// into, in menu order.
pub fn targets<'a>(blocks: impl IntoIterator<Item = (&'a str, u8, &'a str)>) -> Vec<Target> {
    let mut common: Option<Vec<Target>> = None;
    let mut types_seen = Vec::new();
    for (ty, level, text) in blocks {
        types_seen.push((ty, level));
        let these = family(ty, text);
        common = Some(match common {
            None => these,
            Some(common) => common.into_iter().filter(|t| these.iter().any(|o| o.label == t.label)).collect(),
        });
    }
    let mut out = common.unwrap_or_default();
    // A mixed selection may turn into what some of it already is (all of
    // it text, say); one of a kind leaves itself out.
    if types_seen.windows(2).all(|w| w[0] == w[1]) {
        if let Some((ty, level)) = types_seen.first() {
            out.retain(|t| !is_same(t, ty, *level));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(targets: &[Target]) -> Vec<&'static str> {
        targets.iter().map(|t| t.label).collect()
    }

    #[test]
    fn text_offers_every_other_prose_type_and_code() {
        let out = labels(&targets_for(types::PARAGRAPH, 0, "hello"));
        assert!(!out.contains(&"Text"));
        for label in ["Heading 1", "Heading 3", "To-do list", "Quote", "Callout", "Toggle", "Code block"] {
            assert!(out.contains(&label), "{label} missing from {out:?}");
        }
        assert!(!out.contains(&"Math"));
    }

    #[test]
    fn a_heading_leaves_out_only_its_own_level() {
        let out = labels(&targets_for(types::HEADING, 2, "Title"));
        assert!(out.contains(&"Heading 1") && out.contains(&"Heading 3") && out.contains(&"Text"));
        assert!(!out.contains(&"Heading 2"));
    }

    #[test]
    fn text_with_line_breaks_cannot_become_one_line_types() {
        let out = labels(&targets_for(types::PARAGRAPH, 0, "one\ntwo"));
        assert!(!out.iter().any(|l| l.starts_with("Heading") || *l == "Toggle"));
        assert!(out.contains(&"Quote") && out.contains(&"Code block"));
    }

    #[test]
    fn source_turns_into_source_or_text() {
        assert_eq!(labels(&targets_for(types::CODE_BLOCK, 0, "x")), ["Text", "Math", "Mermaid diagram"]);
        assert_eq!(labels(&targets_for(kinds::MERMAID, 0, "graph")), ["Text", "Code block", "Math"]);
        assert_eq!(labels(&targets_for(kinds::RAW, 0, "<div>")), ["Code block"]);
    }

    #[test]
    fn atoms_turn_into_nothing() {
        for ty in [types::HORIZONTAL_RULE, types::IMAGE, types::TABLE, kinds::IMAGE_GRID] {
            assert!(targets_for(ty, 0, "").is_empty(), "{ty}");
        }
    }

    #[test]
    fn a_selection_offers_what_all_of_it_can_become() {
        let mixed = labels(&targets([(types::PARAGRAPH, 0, "a"), (types::CODE_BLOCK, 0, "b")]));
        assert_eq!(mixed, ["Text", "Code block"]);
        let lists = labels(&targets([(types::BULLET_LIST, 0, "a"), (types::BULLET_LIST, 0, "b")]));
        assert!(!lists.contains(&"Bulleted list") && lists.contains(&"Numbered list"));
        assert!(targets([(types::PARAGRAPH, 0, "a"), (types::IMAGE, 0, "")]).is_empty());
    }
}

impl super::view::NotionEditor {
    /// What the selected blocks, or else the block with the caret, can be
    /// turned into.
    pub fn turn_into_targets(&self) -> Vec<Target> {
        let ids = if self.has_block_selection() {
            self.selected_blocks()
        } else {
            self.active_id().into_iter().collect()
        };
        targets(
            ids.iter()
                .filter_map(|id| self.block(*id))
                .map(|b| (b.ty.as_ref(), b.attrs.level, b.text.as_str())),
        )
    }
}

/// `targets` as entries of a "Turn into" menu, each turning the blocks of
/// `editor` it was built for.
pub fn menu_items(
    mut menu: gpui_kit::component::menu::PopupMenu,
    editor: gpui_kit::WeakEntity<super::view::NotionEditor>,
    targets: &[Target],
) -> gpui_kit::component::menu::PopupMenu {
    use gpui_kit::component::menu::PopupMenuItem;
    for target in targets.iter().cloned() {
        let editor = editor.clone();
        menu = menu.item(PopupMenuItem::new(target.label).on_click(move |_, window, cx| {
            let (editor, target) = (editor.clone(), target.clone());
            window.defer(cx, move |window, cx| {
                _ = editor.update(cx, |editor, cx| editor.turn_into(target.ty, target.attrs, window, cx));
            });
        }));
    }
    menu
}
