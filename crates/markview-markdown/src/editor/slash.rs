//! The suggestion menus: `/` for blocks, `:` for emoji, `@` for mentions.
//!
//! One menu state serves all three. A trigger character typed at a word
//! boundary opens it, the characters after it filter, Enter commits and
//! Escape closes, leaving the typed text alone.

use super::history::Step;
use gpui_kit::{
    Anchor, AnyElement, App, Context, InteractiveElement as _, IntoElement, MouseMoveEvent,
    ParentElement as _, Point, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    deferred, div, px,
};

use super::block::{BlockId, BlockRegistry};
use super::mark::MarkKind;
use super::suggestion::{EMOJI, Emoji, Mention, Trigger, default_mentions, matches};
use super::toolbar::OVERLAY_PRIORITY;
use super::theme::ActiveEditorTheme;
use super::ui;
use super::view::NotionEditor;

/// An open suggestion menu.
pub struct SuggestionMenu {
    pub trigger: Trigger,
    /// Block the query lives in.
    pub block: BlockId,
    /// Byte offset of the trigger character.
    pub start: usize,
    pub query: String,
    pub selected: usize,
}

/// One row of a menu, whatever opened it.
pub enum SuggestionItem {
    Block {
        title: &'static str,
        subtext: &'static str,
        group: &'static str,
        icon: &'static str,
        run: fn(&mut NotionEditor, &mut Window, &mut Context<NotionEditor>),
    },
    Emoji(&'static Emoji),
    Mention(Mention),
}

impl SuggestionItem {
    pub fn title(&self) -> SharedString {
        match self {
            Self::Block { title, .. } => SharedString::from(*title),
            Self::Emoji(emoji) => SharedString::from(emoji.name),
            Self::Mention(mention) => mention.name.clone(),
        }
    }

    pub fn subtext(&self) -> Option<&'static str> {
        match self {
            Self::Block { subtext, .. } if !subtext.is_empty() => Some(*subtext),
            _ => None,
        }
    }

    pub fn group(&self) -> &'static str {
        match self {
            Self::Block { group, .. } => group,
            Self::Emoji(_) => "Emoji",
            Self::Mention(_) => "People",
        }
    }
}

/// Group order of the menu, matching the template's AI → Style → Insert →
/// Upload. Groups a block spec invents are appended after these.
const GROUP_ORDER: &[&str] = &["AI", "Style", "Insert", "Upload", "Emoji", "People"];

fn group_rank(group: &str) -> usize {
    GROUP_ORDER
        .iter()
        .position(|known| *known == group)
        .unwrap_or(GROUP_ORDER.len())
}

impl NotionEditor {
    pub fn suggestion_is_open(&self) -> bool {
        self.suggestion.is_some()
    }

    /// Kept for the `/` affordances: the gutter `+` and `Mod+/`.
    pub fn slash_menu_is_open(&self) -> bool {
        self.suggestion
            .as_ref()
            .is_some_and(|menu| menu.trigger == Trigger::Slash)
    }

    /// Open the block menu at the caret, inserting the `/` if needed.
    pub fn open_slash_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_suggestion(Trigger::Slash, window, cx);
    }

    /// Open a menu at the caret, typing its trigger character if it is not
    /// already there — what the gutter `+`, `Mod+/` and the menu's own
    /// Mention and Emoji entries do.
    pub fn open_suggestion(&mut self, trigger: Trigger, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active_index() else { return };
        if !self.spec_at(ix, cx).caps().input_rules {
            return;
        }
        let character = trigger.character();
        let caret = self.blocks[ix].state.read(cx).cursor();
        let present = self.blocks[ix].text[..caret].ends_with(character);
        if !present {
            let mut typed = String::new();
            // A trigger needs whitespace in front of it to count as one.
            if caret > 0 && !self.blocks[ix].text[..caret].ends_with(char::is_whitespace) {
                typed.push(' ');
            }
            typed.push(character);
            let caret_after = caret + typed.len();
            self.edit_block_text(ix, caret..caret, &typed, Some(caret_after), window, cx);
        }
        let caret = self.blocks[ix].state.read(cx).cursor();
        self.reset_suggestion_visuals();
        self.suggestion = Some(SuggestionMenu {
            trigger,
            block: self.blocks[ix].id,
            start: caret - character.len_utf8(),
            query: String::new(),
            selected: 0,
        });
        cx.notify();
    }

    fn reset_suggestion_visuals(&self) {
        self.suggestion_scrolled.set(None);
        self.suggestion_plate.replace(None);
        self.suggestion_spans.borrow_mut().clear();
    }

    pub fn close_suggestion_menu(&mut self, cx: &mut Context<Self>) {
        self.reset_suggestion_visuals();
        if self.suggestion.take().is_some() {
            cx.notify();
        }
    }

    /// Called after every edit: open on a fresh trigger, or re-read the query.
    pub(crate) fn sync_suggestion_menu(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active_index() else {
            self.reset_suggestion_visuals();
            self.suggestion = None;
            return;
        };
        let caret = self.blocks[ix].state.read(cx).cursor();
        let text = self.blocks[ix].text.clone();
        let id = self.blocks[ix].id;

        if let Some(menu) = &mut self.suggestion {
            let trigger = menu.trigger.character();
            let still_open = menu.block == id
                && caret > menu.start
                && text[menu.start..].starts_with(trigger)
                && menu.start < text.len();
            if !still_open {
                self.reset_suggestion_visuals();
                self.suggestion = None;
                cx.notify();
                return;
            }
            let query = text[menu.start + trigger.len_utf8()..caret].to_string();
            let query_changed = query != menu.query;
            if query_changed {
                menu.query = query;
                menu.selected = 0;
            }
            // A query that matches nothing ends the menu, as the suggestion
            // plugin does, so ordinary prose is not held hostage by a `:`.
            if self.suggestion_items(cx).is_empty() {
                self.reset_suggestion_visuals();
                self.suggestion = None;
            } else if query_changed {
                self.reset_suggestion_visuals();
            }
            cx.notify();
            return;
        }

        if caret == 0 || !self.spec_at(ix, cx).caps().input_rules {
            return;
        }
        let Some(character) = text[..caret].chars().next_back() else {
            return;
        };
        let Some(trigger) = Trigger::from_character(character) else {
            return;
        };
        if trigger == Trigger::Mention && !super::Features::of(cx).mentions {
            return;
        }
        let start = caret - character.len_utf8();
        let preceding = text[..start].chars().next_back();
        if preceding.is_some_and(|previous| !previous.is_whitespace()) {
            return;
        }

        self.reset_suggestion_visuals();
        self.suggestion = Some(SuggestionMenu {
            trigger,
            block: id,
            start,
            query: String::new(),
            selected: 0,
        });
        if !trigger.opens_empty() {
            // The emoji menu waits for a shortcode before showing anything.
            cx.notify();
            return;
        }
        cx.notify();
    }

    /// Items matching the current query, in registry order.
    pub fn suggestion_items(&self, cx: &App) -> Vec<SuggestionItem> {
        let Some(menu) = self.suggestion.as_ref() else {
            return Vec::new();
        };
        let query = menu.query.clone();

        match menu.trigger {
            Trigger::Slash => {
                let mentions = super::Features::of(cx).mentions;
                let mut items: Vec<SuggestionItem> = BlockRegistry::global(cx)
                    .slash_items()
                    .into_iter()
                    .chain(TRIGGER_ITEMS.iter().filter(|item| mentions || item.title != "Mention").map(|item| super::block::SlashItem {
                        title: item.title,
                        subtext: item.subtext,
                        keywords: item.keywords,
                        group: item.group,
                        icon: item.icon,
                        run: item.run,
                    }))
                    .filter(|item| matches(&query, item.title, item.keywords))
                    .map(|item| SuggestionItem::Block {
                        title: item.title,
                        subtext: item.subtext,
                        group: item.group,
                        icon: item.icon,
                        run: item.run,
                    })
                    .collect();
                // Groups appear in the template's order; items keep the order
                // their specs were registered in.
                items.sort_by_key(|item| group_rank(item.group()));
                items
            }
            Trigger::Emoji => {
                if query.is_empty() {
                    return Vec::new();
                }
                EMOJI
                    .iter()
                    .filter(|emoji| matches(&query, emoji.name, emoji.keywords))
                    .map(SuggestionItem::Emoji)
                    .collect()
            }
            Trigger::Mention => self
                .mentions
                .iter()
                .filter(|mention| matches(&query, &mention.name, &[]))
                .cloned()
                .map(SuggestionItem::Mention)
                .collect(),
        }
    }

    /// Kept for the tests and hosts that speak in terms of the slash menu.
    /// The highlighted row of the open menu.
    pub fn suggestion_selected(&self) -> Option<usize> {
        self.suggestion.as_ref().map(|menu| menu.selected)
    }

    pub fn slash_items(&self, cx: &App) -> Vec<SuggestionItem> {
        self.suggestion_items(cx)
    }

    /// The people offered by `@`; an application sets its own list.
    pub fn set_mentions(&mut self, mentions: Vec<Mention>, cx: &mut Context<Self>) {
        self.mentions = mentions;
        cx.notify();
    }

    pub fn move_suggestion_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.suggestion_items(cx).len();
        let Some(menu) = &mut self.suggestion else {
            return;
        };
        if count == 0 {
            return;
        }
        menu.selected = (menu.selected as isize + delta).rem_euclid(count as isize) as usize;
        cx.notify();
    }

    pub fn confirm_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.suggestion_items(cx);
        let Some(menu) = self.suggestion.take() else {
            return;
        };
        let Some(item) = items.into_iter().nth(menu.selected) else {
            cx.notify();
            return;
        };
        let Some(ix) = self.index_of(menu.block) else {
            return;
        };
        // markview: choosing from the menu is one undo step, which takes
        // the document back to the typed `/query`.
        self.record(Step::Structural, cx);
        // markview: what the menu replaces is its trigger and the query
        // typed after it, never more: the caret may have moved on into
        // text that was there before.
        let typed = menu.trigger.character().len_utf8() + menu.query.len();
        let text = &self.blocks[ix].text;
        let mut end = (menu.start + typed).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let end = end.max(menu.start);

        match item {
            SuggestionItem::Block { run, .. } => {
                self.edit_block_text(ix, menu.start..end, "", Some(menu.start), window, cx);
                // The step was recorded above; the command joins it.
                self.while_not_recording(|this| run(this, window, cx));
            }
            SuggestionItem::Emoji(emoji) => {
                let caret_after = menu.start + emoji.character.len();
                self.edit_block_text(
                    ix,
                    menu.start..end,
                    emoji.character,
                    Some(caret_after),
                    window,
                    cx,
                );
            }
            SuggestionItem::Mention(mention) => {
                let text = format!("@{} ", mention.name);
                let caret_after = menu.start + text.len();
                let marked = menu.start..menu.start + text.trim_end().len();
                self.edit_block_text(ix, menu.start..end, &text, Some(caret_after), window, cx);
                if let Some(block) = self.blocks.get_mut(ix) {
                    block.marks.add(mention.mark(), marked);
                    block.stored_marks = Some(Vec::new());
                }
                self.apply_decorations(menu.block, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn run_suggestion_item(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(menu) = &mut self.suggestion {
            menu.selected = index;
        }
        self.confirm_suggestion(window, cx);
    }

    /// The menu, anchored under the caret.
    pub(crate) fn render_suggestion_menu(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.suggestion.as_ref()?;
        let ix = self.index_of(menu.block)?;
        let state = self.blocks[ix].state.read(cx);
        let (caret, line_height) = state.cursor_layout()?;
        let theme = cx.editor_theme().clone();
        let position = caret.origin + Point::new(px(0.), line_height + theme.rems(0.375));

        let items = self.suggestion_items(cx);
        if items.is_empty() {
            return None;
        }
        let selected_ix = menu.selected.min(items.len() - 1);

        // markview: where the chosen row sits, from the rows measured on the
        // last paint. The row index is the position in `rows` below, which
        // only shifts when the filtered items change.
        let selected_row_guess = {
            let mut row = 0;
            let mut group = "";
            let mut found = 0;
            for (index, item) in items.iter().enumerate() {
                if item.group() != group {
                    row += if group.is_empty() { 1 } else { 2 };
                    group = item.group();
                }
                if index == selected_ix {
                    found = row;
                }
                row += 1;
            }
            found
        };
        let (plate_y, plate_h) = {
            let span = self.suggestion_spans.borrow().get(selected_row_guess).copied().flatten();
            let reduce = crate::theme::Palette::current(cx).reduce_motion;
            let mut plate = self.suggestion_plate.borrow_mut();
            match span {
                Some((top, height)) => {
                    let (y, h) = plate.get_or_insert_with(|| {
                        (
                            crate::spring::Spring::with(top, 900.0, 0.9),
                            crate::spring::Spring::with(height, 900.0, 0.9),
                        )
                    });
                    let out = (y.step(top, reduce), h.step(height, reduce));
                    if y.moving() || h.moving() {
                        window.request_animation_frame();
                        cx.notify();
                    }
                    out
                }
                // Not measured yet (the first frame): seed from `menu_row`
                // height and estimated preceding header/row heights so the
                // highlight plate renders immediately on frame 0.
                None => {
                    let row_h = f32::from(theme.rems(2.));
                    let sep_h = 1.0 + f32::from(theme.rems(0.375));
                    let header_h = f32::from(theme.rems(0.75)) + 2.0 + f32::from(theme.ui_small_text_size) * 1.4;
                    let mut est_y = 0.0;
                    let mut g = "";
                    for (index, item) in items.iter().enumerate() {
                        if item.group() != g {
                            if !g.is_empty() {
                                est_y += sep_h;
                            }
                            est_y += header_h;
                            g = item.group();
                        }
                        if index == selected_ix {
                            break;
                        }
                        est_y += row_h;
                    }
                    cx.notify();
                    (est_y, row_h)
                }
            }
        };
        let lit = |row: usize, selected: bool| -> f32 {
            let Some(Some((y, h))) = self.suggestion_spans.borrow().get(row).copied() else {
                return if selected { 1.0 } else { 0.0 };
            };
            if h <= 0.0 || plate_h <= 0.0 {
                return if selected { 1.0 } else { 0.0 };
            }
            (((plate_y + plate_h).min(y + h) - plate_y.max(y)).max(0.0) / h).clamp(0.0, 1.0)
        };
        let mix = |a: gpui_kit::Hsla, b: gpui_kit::Hsla, t: f32| {
            let (a, b) = (gpui_kit::Rgba::from(a), gpui_kit::Rgba::from(b));
            let l = |x: f32, y: f32| x + (y - x) * t;
            gpui_kit::Hsla::from(gpui_kit::Rgba { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: l(a.a, b.a) })
        };

        let p = crate::theme::Palette::current(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut selected_row = 0;
        let mut group = "";
        for (index, item) in items.iter().enumerate() {
            if item.group() != group {
                if !group.is_empty() {
                    rows.push(
                        div()
                            .flex_none()
                            .h(px(1.))
                            .mt(theme.rems(0.125))
                            .mb(theme.rems(0.25))
                            .mx(theme.rems(0.375))
                            .bg(p.border.opacity(0.35))
                            .into_any_element(),
                    );
                }
                group = item.group();
                rows.push(
                    div()
                        .flex_none()
                        .px(theme.rems(0.5))
                        .pt(theme.rems(0.5))
                        .pb(theme.rems(0.25) + px(2.))
                        .text_size(theme.ui_small_text_size)
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(p.text_muted.opacity(0.85))
                        .child(group.to_string())
                        .into_any_element(),
                );
            }

            let selected = index == selected_ix;
            let row_ix = rows.len();
            if selected {
                selected_row = row_ix;
            }
            let on = lit(row_ix, selected);
            let leading = match item {
                SuggestionItem::Block { icon, .. } => ui::icon(
                    icon,
                    theme.text_size,
                    mix(p.text_muted, p.text, on),
                )
                .into_any_element(),
                SuggestionItem::Emoji(emoji) => div()
                    .w(theme.text_size)
                    .child(emoji.character.to_string())
                    .into_any_element(),
                SuggestionItem::Mention(mention) => div()
                    .w(theme.text_size)
                    .text_color(mix(p.text_muted, p.text, on))
                    .child(
                        mention
                            .name
                            .chars()
                            .next()
                            .map(|initial| initial.to_string())
                            .unwrap_or_default(),
                    )
                    .into_any_element(),
            };

            let spans = self.suggestion_spans.clone();
            let top = self.suggestion_top.clone();
            let measure = gpui_kit::canvas(
                move |bounds, window, _| {
                    let mut spans = spans.borrow_mut();
                    if spans.len() <= row_ix {
                        spans.resize(row_ix + 1, None);
                    }
                    let span = Some((
                        f32::from(bounds.origin.y) - top.get(),
                        f32::from(bounds.size.height),
                    ));
                    // A row that moved (the list was filtered) draws again,
                    // so the plate follows it.
                    if spans[row_ix] != span {
                        spans[row_ix] = span;
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full();
            // Build the row without `ui::menu_row`'s separate `.hover(bg)` fill:
            // pointer movement moves the single active selection plate instead,
            // so keyboard and hover never show two competing bright pills.
            let subtext = item.subtext();
            let title_color = mix(p.text_muted, p.text, on);
            let label = div()
                .flex()
                .flex_col()
                .min_w(px(0.))
                .child(
                    div()
                        .text_size(theme.ui_text_size)
                        .text_color(title_color)
                        .child(item.title()),
                )
                .children(subtext.map(|text| {
                    div()
                        .text_size(theme.ui_small_text_size)
                        .text_color(p.text_faint)
                        .child(text)
                }));
            rows.push(
                div()
                    .relative()
                    .id(("suggestion", index))
                    .flex_none()
                    .min_h(theme.rems(2.))
                    .py(px(4.))
                    .px(theme.rems(0.5))
                    .flex()
                    .items_center()
                    .gap(theme.rems(0.5))
                    .rounded(px(crate::theme::RADIUS_PILL))
                    .cursor_pointer()
                    .child(leading)
                    .child(label)
                    .child(measure)
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        let changed = if let Some(menu) = &mut this.suggestion {
                            if menu.selected != index {
                                menu.selected = index;
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if changed {
                            // Do not trigger scroll_to_item when the pointer selects a row,
                            // so hovering near the edge never jumps the list under the cursor.
                            this.suggestion_scrolled.set(Some(row_ix));
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_suggestion_item(index, window, cx)
                    }))
                    .into_any_element(),
            );
        }

        // markview: bring the choice into view when it changes (not every
        // frame, so the wheel still scrolls the menu freely).
        if self.suggestion_scrolled.get() != Some(selected_row) {
            self.suggestion_scrolled.set(Some(selected_row));
            // The group title above the first item of a group comes along.
            let target = if selected_row == 1 { 0 } else { selected_row };
            // One more for the plate's zero-height row at the top.
            self.suggestion_scroll.scroll_to_item(target + 1);
        }

        let plate_bg = if p.dark {
            gpui_kit::hsla(0.0, 0.0, 1.0, 0.11)
        } else {
            gpui_kit::hsla(0.0, 0.0, 0.0, 0.09)
        };
        let radius = crate::theme::RADIUS_CARD;

        Some(
            deferred(
                gpui_kit::base::Positioner::corner(Anchor::TopLeft, position)
                    .margin(theme.rems(0.5))
                    .occlude()
                    .child(ui::pop_in(
                        "suggestion-menu-enter",
                        div()
                            .relative()
                            .w(theme.rems(20.))
                            .rounded(px(radius))
                            .text_color(p.text)
                            .child(crate::liquid_glass::glass_popover_backdrop(radius, p.dark))
                            .child(
                                div()
                                    .id("suggestion-menu")
                                    .relative()
                                    .w_full()
                                    .max_h(theme.rems(22.5))
                                    .rounded(px(radius))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.suggestion_scroll)
                                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                                    .flex()
                                    .flex_col()
                                    .p(px(6.))
                                    // markview: the plate hangs from a
                                    // zero-height first row, so it paints under
                                    // the rows and scrolls with them.
                                    .child({
                                        let top = self.suggestion_top.clone();
                                        div()
                                            .relative()
                                            .w_full()
                                            .h(px(0.))
                                            .flex_none()
                                            .child(
                                                gpui_kit::canvas(
                                                    move |bounds, _, _| top.set(f32::from(bounds.origin.y)),
                                                    |_, _, _, _| {},
                                                )
                                                .absolute()
                                                .top_0()
                                                .left_0()
                                                .size_full(),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .left_0()
                                                    .right_0()
                                                    .top(px(plate_y))
                                                    .h(px(plate_h))
                                                    .rounded(px(crate::theme::RADIUS_PILL))
                                                    .bg(plate_bg),
                                            )
                                    })
                                    .children(rows),
                            ),
                        -4.,
                        cx,
                    )),
            )
            .with_priority(OVERLAY_PRIORITY)
            .into_any_element(),
        )
    }
}

/// Menu entries that open another menu, so `/` can reach emoji and mentions.
const TRIGGER_ITEMS: &[super::block::SlashItem] = &[
    super::block::SlashItem {
        title: "Mention",
        subtext: "Mention a user or item",
        keywords: &["mention", "user", "item", "tag"],
        group: "Insert",
        icon: "at-sign",
        run: |editor, window, cx| editor.open_suggestion(Trigger::Mention, window, cx),
    },
    super::block::SlashItem {
        title: "Emoji",
        subtext: "Insert an emoji",
        keywords: &["emoji", "emoticon", "smiley"],
        group: "Insert",
        icon: "face-slightly-smiling",
        run: |editor, window, cx| editor.open_suggestion(Trigger::Emoji, window, cx),
    },
];

/// Mentions are styled like a soft chip; the mark carries the person's id.
pub fn mention_mark_id(kind: &MarkKind) -> Option<SharedString> {
    match kind {
        MarkKind::Mention(id) => Some(id.clone()),
        _ => None,
    }
}

/// Default people list, exposed so an application can start from it.
pub fn default_people() -> Vec<Mention> {
    default_mentions()
}
