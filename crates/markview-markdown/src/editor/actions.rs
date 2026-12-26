//! Actions and key bindings, named after the Tiptap commands they run.

use gpui_kit::component::input;
use gpui_kit::{Action, App, KeyBinding, actions};
use serde::Deserialize;

use super::mark::{HighlightColor, TextColor};

/// Setting a code block's language, dispatched by its language menu.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Action)]
#[action(namespace = notion, no_json)]
pub struct SetCodeLanguage(pub &'static str);

/// Applying one of the palette colors, dispatched by the color menus.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Action)]
#[action(namespace = notion, no_json)]
pub enum ApplyColor {
    Text(TextColor),
    Highlight(HighlightColor),
}

actions!(
    notion,
    [
        ToggleBold,
        ToggleItalic,
        ToggleUnderline,
        ToggleStrike,
        ToggleCode,
        ToggleHighlight,
        ToggleSuperscript,
        ToggleSubscript,
        SetLink,
        ClearMarks,
        SetParagraph,
        SetHeading1,
        SetHeading2,
        SetHeading3,
        ToggleBulletList,
        ToggleOrderedList,
        ToggleTaskList,
        ToggleBlockquote,
        ToggleCodeBlock,
        SetHorizontalRule,
        OpenSlashMenu,
        AddComment,
        InsertRowAbove,
        InsertRowBelow,
        InsertColumnLeft,
        InsertColumnRight,
        DeleteRow,
        DeleteColumn,
        OpenEmojiMenu,
        OpenMentionMenu,
        InsertImage,
        DuplicateBlock,
        DeleteBlock,
        MoveBlockUp,
        MoveBlockDown,
        SelectBlock,
        CopyBlock,
        QuickFixSpell,
        FixAllSpellInBlock,
    ]
);

/// Key context of the editor surface; bindings below resolve inside it.
pub const CONTEXT: &str = "NotionEditor";

/// A binding whose keys may use `secondary-` (Ctrl here, Cmd on macOS).
///
/// markview: since gpui-kit 0.9, `KeyBinding::new` takes explicit modifiers
/// only and panics on `secondary-`; that alias is resolved for the host OS by
/// `KeyBinding::load`.
pub fn binding<A: Action>(keys: &str, action: A, context: Option<&str>, cx: &App) -> KeyBinding {
    let context = context.map(|context| {
        gpui_kit::KeyBindingContextPredicate::parse(context)
            .expect("key context")
            .into()
    });
    KeyBinding::load(keys, Box::new(action), context, false, None, cx).expect("key binding")
}

pub fn init(cx: &mut App) {
    let bindings = [
        // markview: Undo and Redo are bound by the block inputs only; with
        // a block selected whole (an image just resized or cropped) no input
        // has focus, so the editor binds them too.
        binding("secondary-z", gpui_kit::component::input::Undo, Some(CONTEXT), cx),
        binding("secondary-shift-z", gpui_kit::component::input::Redo, Some(CONTEXT), cx),
        binding("secondary-b", ToggleBold, Some(CONTEXT), cx),
        binding("secondary-i", ToggleItalic, Some(CONTEXT), cx),
        binding("secondary-u", ToggleUnderline, Some(CONTEXT), cx),
        binding("secondary-shift-s", ToggleStrike, Some(CONTEXT), cx),
        binding("secondary-e", ToggleCode, Some(CONTEXT), cx),
        binding("secondary-shift-h", ToggleHighlight, Some(CONTEXT), cx),
        binding("secondary-.", ToggleSuperscript, Some(CONTEXT), cx),
        binding("secondary-,", ToggleSubscript, Some(CONTEXT), cx),
        binding("secondary-shift-k", SetLink, Some(CONTEXT), cx),
        binding("secondary-/", OpenSlashMenu, Some(CONTEXT), cx),
        binding("alt-.", QuickFixSpell, Some(CONTEXT), cx),
        binding("alt-shift-.", FixAllSpellInBlock, Some(CONTEXT), cx),
        binding("secondary-shift-m", AddComment, Some(CONTEXT), cx),
        binding("secondary-shift-e", OpenEmojiMenu, Some(CONTEXT), cx),
        binding("secondary-shift-2", OpenMentionMenu, Some(CONTEXT), cx),
        binding("secondary-shift-i", InsertImage, Some(CONTEXT), cx),
        binding("secondary-r", ClearMarks, Some(CONTEXT), cx),
        binding("secondary-alt-0", SetParagraph, Some(CONTEXT), cx),
        binding("secondary-alt-1", SetHeading1, Some(CONTEXT), cx),
        binding("secondary-alt-2", SetHeading2, Some(CONTEXT), cx),
        binding("secondary-alt-3", SetHeading3, Some(CONTEXT), cx),
        binding("secondary-shift-8", ToggleBulletList, Some(CONTEXT), cx),
        binding("secondary-shift-7", ToggleOrderedList, Some(CONTEXT), cx),
        binding("secondary-shift-9", ToggleTaskList, Some(CONTEXT), cx),
        binding("secondary-shift-b", ToggleBlockquote, Some(CONTEXT), cx),
        binding("secondary-alt-c", ToggleCodeBlock, Some(CONTEXT), cx),
        binding("secondary-d", DuplicateBlock, Some(CONTEXT), cx),
        binding("secondary-shift-backspace", DeleteBlock, Some(CONTEXT), cx),
        binding("secondary-shift-up", MoveBlockUp, Some(CONTEXT), cx),
        binding("secondary-shift-down", MoveBlockDown, Some(CONTEXT), cx),
        // With whole blocks selected the caret is out of the inputs, so the
        // editing keys are bound here as well as in the `Input` context.
        binding("escape", input::Escape, Some(CONTEXT), cx),
        binding("backspace", input::Backspace, Some(CONTEXT), cx),
        binding("delete", input::Delete, Some(CONTEXT), cx),
        binding("secondary-c", input::Copy, Some(CONTEXT), cx),
        binding("secondary-x", input::Cut, Some(CONTEXT), cx),
        // markview: pasting over selected blocks.
        binding("secondary-v", input::Paste, Some(CONTEXT), cx),
        binding("up", input::MoveUp, Some(CONTEXT), cx),
        binding("down", input::MoveDown, Some(CONTEXT), cx),
        binding("shift-up", gpui_kit::base::actions::SelectUp, Some(CONTEXT), cx),
        binding("shift-down", gpui_kit::base::actions::SelectDown, Some(CONTEXT), cx),
        // The inputs bind redo per platform; the editor accepts both spellings.
        binding("secondary-shift-z", input::Redo, Some(CONTEXT), cx),
        binding("secondary-y", input::Redo, Some(CONTEXT), cx),
    ];
    cx.bind_keys(bindings);
}
