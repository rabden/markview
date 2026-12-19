//! A Notion-like block editor for GPUI, built on `gpui-kit`.
//!
//! The document is a flat list of [`block::Block`]s, each backed by its own
//! `EditorState`; inline formatting lives in [`mark::MarkList`] and is rendered
//! through the input's decoration layer. Node types are registered
//! [`block::BlockSpec`]s, so an application can add its own. The command
//! surface in [`commands`] mirrors Tiptap's, so `toggle_bold`, `set_heading`
//! and `toggle_bullet_list` mean what they mean there.

pub mod actions;
pub mod atoms;
pub mod autoscroll;
pub mod block;
pub mod blocks;
pub mod cell_selection;
pub mod commands;
pub mod comments;
pub mod context_menu;
pub mod fit;
pub mod grid;
pub mod gutter;
pub mod history;
pub mod image_edit;
pub mod image_file;
pub mod input_rules;
pub mod keymap;
pub mod lightbox;
pub mod mark;
pub mod selection;
pub mod slash;
pub mod spell;
pub mod suggestion;
pub mod theme;
pub mod toolbar;
pub mod turn_into;
pub mod ui;
pub mod view;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod selection_tests;

pub use block::{
    Block, BlockAttrs, BlockContent, BlockId, BlockRegistry, BlockSpec, BlockType, types,
};
pub use comments::{Comment, Thread, ThreadId};
pub use fit::InputFit;
pub use grid::{Cell, CellCodec, CellGrid, CellPosition, table_content};
pub use mark::{HighlightColor, Mark, MarkKind, MarkList, TextColor};
pub use theme::{ActiveEditorTheme, EditorTheme, HeadingStyle, HighlightPalette, TextPalette};
pub use view::NotionEditor;

/// Parts of the editor an application can leave out. Everything is on
/// unless the application sets this global (markview: no comments, mentions
/// or text colors, which Markdown cannot keep).
#[derive(Clone, Copy, Debug)]
pub struct Features {
    pub comments: bool,
    pub mentions: bool,
    pub text_colors: bool,
    /// markview: highlights come in the palette's colours. Without, there is
    /// one highlight, toggled by a button, for a host whose format keeps no
    /// colour (Markdown's `<mark>`).
    pub highlight_colors: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self { comments: true, mentions: true, text_colors: true, highlight_colors: true }
    }
}

impl gpui_kit::Global for Features {}

impl Features {
    pub fn of(cx: &gpui_kit::App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    pub fn set(self, cx: &mut gpui_kit::App) {
        cx.set_global(self);
    }
}

/// Initialise the editor: tokens, node types, actions and key bindings.
///
/// The tokens are derived from the `gpui-kit` theme in force and derived
/// again whenever it changes, so an application only has to set its theme.
/// To change what the editor itself looks like, see [`EditorTheme::customize`].
pub fn init(cx: &mut gpui_kit::App) {
    EditorTheme::init(cx);
    cx.observe_global::<gpui_kit::component::Theme>(EditorTheme::refresh)
        .detach();
    blocks::init(cx);
    actions::init(cx);
    input_rules::init(cx);
}
