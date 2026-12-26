//! markview: spelling and grammar underlines while editing, and the menu a
//! right-click on the text opens.
//!
//! Checking runs on the background executor (see [`crate::spell`]), a
//! moment after the typing stops, and only for blocks whose text or the
//! options changed since they were last checked. What it finds is drawn in
//! a decoration collection of the block's own, apart from the marks, so the
//! underlines move with the text as it is edited until the next check
//! lands. Only prose is checked (paragraphs, headings, list items, quotes,
//! callouts, toggles), never code, formulas, diagrams or HTML, and inside
//! prose not inline code, links, URLs or inline atoms. Tables' cells are
//! not checked yet.
//!
//! Underlines only show in Edit: Preview never draws them.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{
    Copy, Cut, EditorState, Paste, SelectAll, TextDecoration, TextDecorationCollection,
};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::{
    App, Context, DismissEvent, Entity, EntityId, Focusable as _, FontWeight, Global,
    HighlightStyle, Hsla, ParentElement as _, Pixels, Point, Styled as _, Subscription, Task,
    UnderlineStyle, Window, div, hsla, px,
};

use super::block::{BlockId, types};
use super::history::Step;
use super::view::{Caret, NotionEditor};
use crate::spell::{self, Issue, IssueKind, Options};

/// What the host asks for. Set it with [`SpellConfig::set`]; every editor
/// follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellConfig {
    /// Underline problems while editing.
    pub enabled: bool,
    pub options: Options,
}

impl Default for SpellConfig {
    fn default() -> Self {
        Self { enabled: false, options: Options { language: spell::DEFAULT_LANGUAGE.into(), grammar: true } }
    }
}

impl Global for SpellConfig {}

impl SpellConfig {
    pub fn of(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }

    /// Change the options; editors re-check only if something changed. The
    /// engine for a newly chosen language is loaded in the background.
    pub fn set(self, cx: &mut App) {
        if cx.try_global::<Self>() == Some(&self) {
            return;
        }
        if self.enabled {
            let language = self.options.language.clone();
            cx.background_executor().spawn(async move { spell::warm(&language) }).detach();
        }
        cx.set_global(self);
    }
}

/// The personal dictionary changed: every editor redraws its underlines.
#[derive(Default)]
struct DictionaryRevision(u64);

impl Global for DictionaryRevision {}

fn dictionary_changed(cx: &mut App) {
    let next = cx.try_global::<DictionaryRevision>().map_or(0, |r| r.0) + 1;
    cx.set_global(DictionaryRevision(next));
}

/// Add a word to the personal dictionary and redraw every editor.
pub fn add_to_dictionary(word: &str, cx: &mut App) {
    if spell::dictionary::add(word) {
        dictionary_changed(cx);
    }
}

/// Take a word out of the personal dictionary and redraw every editor.
pub fn remove_from_dictionary(word: &str, cx: &mut App) {
    if spell::dictionary::remove(word) {
        dictionary_changed(cx);
    }
}

/// Empty the personal dictionary and redraw every editor.
pub fn clear_dictionary(cx: &mut App) {
    spell::dictionary::clear();
    dictionary_changed(cx);
}

/// How long typing has to pause before the text is checked.
const SETTLE: Duration = Duration::from_millis(450);
/// Blocks checked in one go on the background executor; the underlines of
/// one batch show before the next starts, nearest the screen first.
const BATCH: usize = 48;

struct Checked {
    key: u64,
    issues: Vec<Issue>,
}

/// One editor's spelling state.
#[derive(Default)]
pub struct SpellLayer {
    checked: HashMap<BlockId, Checked>,
    /// Each block's underline collection, and the input it lives in (a
    /// block that gets a new input needs a new collection).
    pub(crate) collections: HashMap<BlockId, (EntityId, TextDecorationCollection)>,
    /// Words and problems ignored for this document, until it closes.
    ignored: HashSet<String>,
    task: Option<Task<()>>,
    /// Whether the underlines are up (off in Preview and while checking is
    /// turned off).
    shown: bool,
}

fn checks(ty: &str) -> bool {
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

fn ignore_key(issue: &Issue, flagged: &str) -> String {
    match issue.kind {
        IssueKind::Spelling => format!("w:{}", flagged.to_lowercase()),
        IssueKind::Grammar => format!("g:{}:{}", flagged.to_lowercase(), issue.message),
    }
}

/// Google Docs' colours: red for spelling, blue for grammar.
fn underline_color(kind: IssueKind, cx: &App) -> Hsla {
    match kind {
        IssueKind::Spelling => cx.theme().danger,
        IssueKind::Grammar => hsla(217. / 360., 0.85, 0.58, 1.),
    }
}

/// The subscriptions an editor keeps for spelling: the options, the
/// personal dictionary and the theme (the underline colours).
pub(crate) fn subscriptions(cx: &mut Context<NotionEditor>) -> Vec<Subscription> {
    vec![
        cx.observe_global::<SpellConfig>(|this, cx| this.spell_schedule(Duration::ZERO, cx)),
        cx.observe_global::<DictionaryRevision>(|this, cx| this.spell_repaint_all(cx)),
        cx.observe_global::<gpui_kit::component::Theme>(|this, cx| this.spell_repaint_all(cx)),
    ]
}

impl NotionEditor {
    /// The document changed, or editing was turned on or off: check what
    /// changed once typing settles.
    pub(crate) fn spell_changed(&mut self, cx: &mut Context<Self>) {
        self.spell_schedule(SETTLE, cx);
    }

    fn spell_schedule(&mut self, after: Duration, cx: &mut Context<Self>) {
        let config = SpellConfig::of(cx);
        if !config.enabled || !self.editable {
            self.spell.task = None;
            self.spell_clear(cx);
            return;
        }
        if !std::mem::replace(&mut self.spell.shown, true) {
            self.spell_repaint_all(cx);
        }
        self.spell.task = Some(cx.spawn(async move |this, cx| {
            if !after.is_zero() {
                cx.background_executor().timer(after).await;
            }
            loop {
                let Ok(jobs) = this.update(cx, |this, cx| this.spell_jobs(&config.options, cx)) else { return };
                if jobs.is_empty() {
                    return;
                }
                let options = config.options.clone();
                let results = cx
                    .background_executor()
                    .spawn(async move {
                        jobs.into_iter()
                            .map(|(id, key, text, skip)| (id, key, spell::check(&options, &text, &skip)))
                            .collect::<Vec<_>>()
                    })
                    .await;
                let Ok(()) = this.update(cx, |this, cx| this.spell_land(results, cx)) else { return };
            }
        }));
    }

    /// The next batch of blocks to check: (block, key, text, ranges to
    /// skip). The focused block first, then those on screen, then the rest
    /// in document order.
    fn spell_jobs(&mut self, options: &Options, cx: &mut Context<Self>) -> Vec<(BlockId, u64, String, Vec<Range<usize>>)> {
        let live: HashSet<BlockId> = self.blocks.iter().map(|b| b.id).collect();
        self.spell.checked.retain(|id, _| live.contains(id));
        self.spell.collections.retain(|id, _| live.contains(id));

        let mut order: Vec<usize> = (0..self.blocks.len()).collect();
        let focused = self.focused;
        order.sort_by_key(|&ix| {
            let id = self.blocks[ix].id;
            (Some(id) != focused, !self.block_bounds.contains_key(&id), ix)
        });
        let mut jobs = Vec::new();
        for ix in order {
            let block = &self.blocks[ix];
            if !checks(block.ty.as_str()) {
                continue;
            }
            let key = options.key(&block.text);
            if self.spell.checked.get(&block.id).is_some_and(|c| c.key == key) {
                continue;
            }
            let (code, links) = super::atoms::code_and_link_ranges(&block.marks);
            let mut skip = code;
            skip.extend(links);
            skip.extend(block.links.iter().map(|(range, _)| range.clone()));
            skip.extend(self.atom_ranges(block.id, cx));
            jobs.push((block.id, key, block.text.clone(), skip));
            if jobs.len() == BATCH {
                break;
            }
        }
        jobs
    }

    fn spell_land(&mut self, results: Vec<(BlockId, u64, Vec<Issue>)>, cx: &mut Context<Self>) {
        let options = SpellConfig::of(cx).options;
        for (id, key, issues) in results {
            // A block edited while it was being checked keeps the result
            // anyway, so the next batch moves on; the edit has its own
            // check coming.
            let current = self.block(id).map(|b| options.key(&b.text));
            if current.is_none() {
                continue;
            }
            let fresh = current == Some(key);
            self.spell.checked.insert(id, Checked { key, issues });
            if fresh {
                self.spell_paint(id, cx);
            }
        }
    }

    fn spell_repaint_all(&mut self, cx: &mut Context<Self>) {
        if !SpellConfig::of(cx).enabled || !self.editable {
            return;
        }
        let ids: Vec<BlockId> = self.spell.checked.keys().copied().collect();
        for id in ids {
            self.spell_paint(id, cx);
        }
    }

    /// Draw a block's underlines from its last check.
    fn spell_paint(&mut self, id: BlockId, cx: &mut Context<Self>) {
        let Some(block) = self.block(id) else { return };
        let Some(state) = block.state.clone() else { return };
        let text = block.text.clone();
        let Some(checked) = self.spell.checked.get(&id) else { return };
        let decorations: Vec<TextDecoration> = checked
            .issues
            .iter()
            .filter(|issue| {
                let Some(flagged) = text.get(issue.range.clone()) else { return false };
                !spell::dictionary::contains(flagged) && !self.spell.ignored.contains(&ignore_key(issue, flagged))
            })
            .map(|issue| {
                let style = HighlightStyle {
                    underline: Some(UnderlineStyle {
                        thickness: px(1.5),
                        color: Some(underline_color(issue.kind, cx)),
                        wavy: true,
                    }),
                    ..Default::default()
                };
                TextDecoration::new(issue.range.clone(), style)
            })
            .collect();
        self.spell_collection(id, &state, cx).set(decorations, cx);
    }

    fn spell_collection(&mut self, id: BlockId, state: &Entity<EditorState>, cx: &mut Context<Self>) -> TextDecorationCollection {
        if let Some((input, collection)) = self.spell.collections.get(&id)
            && *input == state.entity_id()
        {
            return collection.clone();
        }
        let collection = state.update(cx, |state, cx| state.create_decorations_collection(Vec::new(), cx));
        self.spell.collections.insert(id, (state.entity_id(), collection.clone()));
        collection
    }

    /// Take every underline down (Preview, or checking turned off). The
    /// results are kept, so turning it back on draws them again at once.
    fn spell_clear(&mut self, cx: &mut Context<Self>) {
        self.spell.shown = false;
        for (_, collection) in self.spell.collections.values() {
            collection.clear(cx);
        }
    }

    // ------------------------------------------------------------- the menu

    /// What a block's input opens on a right-click: the editor's own text
    /// menu (see [`Self::open_text_menu`]) in place of the input's. The
    /// input's menu gets nothing, so it doesn't show.
    pub(crate) fn text_menu_builder(
        &self,
        id: BlockId,
        cx: &mut Context<Self>,
    ) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu + 'static {
        let editor = cx.entity().downgrade();
        move |_, window, cx| {
            let at = window.mouse_position();
            let _ = editor.update(cx, |editor, cx| editor.open_text_menu(id, at, window, cx));
            NativeMenu::new()
        }
    }

    /// The problem under the caret of a block, if any is shown there.
    fn issue_at(&self, id: BlockId, offset: usize, options: &Options) -> Option<(Issue, String)> {
        let block = self.block(id)?;
        let checked = self.spell.checked.get(&id)?;
        if checked.key != options.key(&block.text) {
            // Stale: the text moved on since; its ranges may be off.
            return None;
        }
        checked.issues.iter().find_map(|issue| {
            let flagged = block.text.get(issue.range.clone())?;
            let under = issue.range.start <= offset && offset <= issue.range.end;
            let hidden = spell::dictionary::contains(flagged) || self.spell.ignored.contains(&ignore_key(issue, flagged));
            (under && !hidden).then(|| (issue.clone(), flagged.to_string()))
        })
    }

    /// A right-click in a block's text: the fixes for the problem under the
    /// pointer, if spelling is on and there is one, then Cut, Copy and Paste.
    pub(crate) fn open_text_menu(&mut self, id: BlockId, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = self.block(id) else { return };
        let Some(state) = block.state.clone() else { return };
        let offset = state.read(cx).cursor();
        let config = SpellConfig::of(cx);
        let issue = (config.enabled && self.editable).then(|| self.issue_at(id, offset, &config.options)).flatten();
        let fixes = match &issue {
            Some((issue, flagged)) if issue.fixes.is_empty() && issue.kind == IssueKind::Spelling => {
                spell::suggest(&config.options.language, flagged)
            }
            Some((issue, _)) => issue.fixes.clone(),
            None => Vec::new(),
        };
        let editable = self.editable;
        let has_selection = !state.read(cx).selected_range().is_empty();
        let input_focus = state.read(cx).focus_handle(cx);
        let editor = cx.entity().downgrade();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let mut menu = menu.action_context(input_focus.clone()).min_w(px(200.)).max_w(px(320.));
            if let Some((issue, flagged)) = issue.clone() {
                let message = issue.message.clone();
                let category = issue.category;
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .py(px(2.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(underline_color(issue.kind, cx))
                                    .child(category),
                            )
                            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(message.clone()))
                    })
                    .disabled(true),
                );
                if fixes.is_empty() && issue.kind == IssueKind::Spelling {
                    menu = menu.item(PopupMenuItem::new("No suggestions").disabled(true));
                }
                for fix in fixes.iter().cloned() {
                    let editor = editor.clone();
                    let (range, flagged) = (issue.range.clone(), flagged.clone());
                    let label = if fix.label.is_empty() { "Remove".to_string() } else { fix.label.clone() };
                    menu = menu.item(PopupMenuItem::element(move |_, _| div().font_weight(FontWeight::SEMIBOLD).child(label.clone())).on_click(
                        move |_, window, cx| {
                            let _ = editor.update(cx, |editor, cx| {
                                editor.apply_spell_fix(id, range.clone(), &flagged, &fix.replacement, window, cx)
                            });
                        },
                    ));
                }
                menu = menu.separator();
                if issue.kind == IssueKind::Spelling {
                    let word = flagged.clone();
                    menu = menu.item(PopupMenuItem::new("Add to dictionary").on_click(move |_, _, cx| {
                        add_to_dictionary(&word, cx);
                    }));
                }
                let editor = editor.clone();
                let key = ignore_key(&issue, &flagged);
                menu = menu
                    .item(PopupMenuItem::new(if issue.kind == IssueKind::Spelling { "Ignore" } else { "Ignore this" }).on_click(
                        move |_, _, cx| {
                            let _ = editor.update(cx, |editor, cx| {
                                editor.spell.ignored.insert(key.clone());
                                editor.spell_repaint_all(cx);
                            });
                        },
                    ))
                    .separator();
            }
            if editable {
                menu.menu_with_disabled("Cut", Box::new(Cut), !has_selection)
                    .menu_with_disabled("Copy", Box::new(Copy), !has_selection)
                    .menu("Paste", Box::new(Paste))
                    .separator()
                    .menu("Select all", Box::new(SelectAll))
            } else {
                menu.menu_with_disabled("Copy", Box::new(Copy), !has_selection)
                    .menu("Select all", Box::new(SelectAll))
            }
        });
        menu.focus_handle(cx).focus(window, cx);
        let refocus = state.read(cx).focus_handle(cx);
        let dismiss = cx.subscribe_in(&menu, window, move |this, _, _: &DismissEvent, window, cx| {
            this.context_menu = None;
            refocus.focus(window, cx);
            cx.notify();
        });
        self.context_menu = Some(super::context_menu::ContextMenu::new(menu, at, dismiss));
        cx.notify();
    }

    /// Put a fix in, as its own undo step, if the flagged text is still
    /// where it was.
    fn apply_spell_fix(
        &mut self,
        id: BlockId,
        range: Range<usize>,
        flagged: &str,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(id) else { return };
        if self.blocks[ix].text.get(range.clone()) != Some(flagged) {
            return;
        }
        self.record(Step::Structural, cx);
        let caret = range.start + replacement.len();
        self.edit_block_text(ix, range, replacement, Some(caret), window, cx);
        self.focus_block(id, Caret::At(caret), window, cx);
        self.spell_schedule(Duration::ZERO, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::Root;
    use gpui_kit::{AppContext as _, TestAppContext, px, size};

    use super::super::block::BlockContent;
    use super::*;

    fn open(text: &str, cx: &mut TestAppContext) -> Entity<NotionEditor> {
        cx.update(gpui_kit::init);
        cx.update(super::super::init);
        let mut editor = None;
        let content = vec![BlockContent::paragraph(text), BlockContent::new(types::CODE_BLOCK, "let tset = 1;")];
        cx.open_window(size(px(900.), px(700.)), |window, cx| {
            let view = cx.new(|cx| NotionEditor::with_content(content, window, cx));
            editor = Some(view.clone());
            Root::new(view, window, cx)
        });
        editor.unwrap()
    }

    fn settle(cx: &mut TestAppContext) {
        cx.executor().advance_clock(SETTLE * 2);
        cx.run_until_parked();
    }

    fn underlined(editor: &Entity<NotionEditor>, ix: usize, cx: &mut TestAppContext) -> Vec<Range<usize>> {
        editor.update(cx, |editor, cx| {
            let id = editor.blocks[ix].id;
            editor.spell.collections.get(&id).map(|(_, c)| c.get_ranges(cx)).unwrap_or_default()
        })
    }

    #[gpui_kit::test]
    fn misspellings_are_underlined_only_when_on_and_editing(cx: &mut TestAppContext) {
        let text = "This is a tset of the editor.";
        let editor = open(text, cx);
        settle(cx);
        assert!(underlined(&editor, 0, cx).is_empty(), "off by default");

        cx.update(|cx| {
            SpellConfig { enabled: true, options: Options { language: "en-US".into(), grammar: true } }.set(cx)
        });
        settle(cx);
        let tset = text.find("tset").unwrap();
        assert_eq!(underlined(&editor, 0, cx), vec![tset..tset + 4]);
        assert!(underlined(&editor, 1, cx).is_empty(), "code is never checked");

        // Preview takes the underlines down; Edit brings them back.
        let window = cx.windows()[0];
        cx.update_window(window, |_, window, cx| editor.update(cx, |e, cx| e.set_editable(false, window, cx))).unwrap();
        settle(cx);
        assert!(underlined(&editor, 0, cx).is_empty());
        cx.update_window(window, |_, window, cx| editor.update(cx, |e, cx| e.set_editable(true, window, cx))).unwrap();
        settle(cx);
        assert_eq!(underlined(&editor, 0, cx), vec![tset..tset + 4]);

        // Ignoring the word hides it.
        editor.update(cx, |editor, cx| {
            editor.spell.ignored.insert("w:tset".into());
            editor.spell_repaint_all(cx);
        });
        assert!(underlined(&editor, 0, cx).is_empty());
    }

    #[gpui_kit::test]
    fn a_fix_replaces_the_word_as_one_undo_step(cx: &mut TestAppContext) {
        let text = "We shoud go.";
        let editor = open(text, cx);
        cx.update(|cx| {
            SpellConfig { enabled: true, options: Options { language: "en-US".into(), grammar: true } }.set(cx)
        });
        settle(cx);
        let (id, issue) = editor.update(cx, |editor, _| {
            let id = editor.blocks[0].id;
            (id, editor.spell.checked[&id].issues[0].clone())
        });
        assert_eq!(&text[issue.range.clone()], "shoud");
        let fix = issue.fixes.iter().find(|f| f.replacement == "should").expect("should offered").clone();
        let window = cx.windows()[0];
        cx.update_window(window, |_, window, cx| {
            editor.update(cx, |editor, cx| editor.apply_spell_fix(id, issue.range.clone(), "shoud", &fix.replacement, window, cx))
        })
        .unwrap();
        settle(cx);
        assert_eq!(editor.read_with(cx, |e, _| e.blocks[0].text.clone()), "We should go.");
        assert!(underlined(&editor, 0, cx).is_empty());
    }
}
