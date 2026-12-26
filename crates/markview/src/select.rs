//! A spring-driven pop-up list for choosing one of a few named options:
//! the font pickers in Settings.
//!
//! The trigger is a soft field showing the current choice (in its own
//! typeface) and an up-down chevron. Pressing it opens the list with the
//! current option lying exactly over the trigger, unfolding up and down from
//! that row; the list keeps the trigger's text column, so nothing jumps. A
//! highlight plate glides between rows on a spring. Choosing an option blinks
//! its row once, then the list exits on a spring.
//!
//! Mouse: press and release to open, then click; or press, drag onto an
//! option and release. Keyboard: Space, Enter or the arrow keys open it;
//! arrows, Home and End move; Enter or Space choose; Esc closes (and, with
//! the list closed, goes on to close the dialog); typing a name's first
//! letters jumps to it. Reduced motion skips the springs and fades.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::accesskit::Role;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use markview_markdown::spring::Spring;

use crate::assets::Icons;
use crate::theme::{Palette, RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL};

actions!(markview_select, [SelectPrev, SelectNext, SelectFirst, SelectLast, SelectConfirm, SelectCancel]);

const CONTEXT: &str = "MarkviewSelect";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPrev, Some(CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(CONTEXT)),
        KeyBinding::new("home", SelectFirst, Some(CONTEXT)),
        KeyBinding::new("end", SelectLast, Some(CONTEXT)),
        KeyBinding::new("enter", SelectConfirm, Some(CONTEXT)),
        KeyBinding::new("space", SelectConfirm, Some(CONTEXT)),
        KeyBinding::new("escape", SelectCancel, Some(CONTEXT)),
    ]);
}

/// The trigger.
const TRIGGER_HEIGHT: f32 = 36.0;
const TRIGGER_RADIUS: f32 = RADIUS_PILL;
const TRIGGER_PAD_X: f32 = 14.0;
const TEXT_SIZE: f32 = 14.5;
/// The list: its inner padding, rows, group headers and separators (unzoid/liquid-glass GlassSelect).
const PAD: f32 = 6.0;
const ROW_HEIGHT: f32 = 36.0;
const HEADER_HEIGHT: f32 = 28.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const PANEL_RADIUS: f32 = RADIUS_CARD;
const ROW_RADIUS: f32 = 12.0;
/// Vertical inset for the scrollable viewport inside the rounded glass frame.
/// With `PANEL_RADIUS = 18` (`RADIUS_CARD`) and row `PAD = 6`, the panel curve
/// crosses `x = 6` at `y = 18 - sqrt(18^2 - 12^2) ≈ 4.6`; `6` keeps GPUI's
/// rectangular scroll clip strictly inside the rounded top/bottom corners.
const SCROLL_INSET_Y: f32 = 6.0;
/// In a row: left text padding, trailing checkmark column, and gap.
const ROW_PAD_X: f32 = 14.0;
const CHECK_COLUMN: f32 = 16.0;
const CHECK_GAP: f32 = 10.0;
/// Where a row's name starts, from the list's left edge (aligns with trigger text).
const NAME_X: f32 = PAD + ROW_PAD_X;
/// The list never comes closer than this to the window's edges.
const WINDOW_MARGIN: f32 = 8.0;
/// A release this soon after the press that opened the list, without a
/// move, is the end of that click and does not choose.
const CLICK_GRACE: Duration = Duration::from_millis(250);
/// The chosen row blinks off, then on, then the list exits on a spring.
const BLINK_OFF: Duration = Duration::from_millis(70);
const BLINK_ON: Duration = Duration::from_millis(140);
/// Typed letters reset after this pause.
const TYPEAHEAD_RESET: Duration = Duration::from_millis(800);

/// One option: its name, and the group it is listed under.
#[derive(Clone)]
pub struct Choice {
    pub name: SharedString,
    pub group: Option<SharedString>,
    /// Drawn in this family (a font picker shows each face in itself).
    pub family: Option<SharedString>,
    /// A quiet tag after the name, like "Default".
    pub tag: Option<SharedString>,
}

/// What the list shows, in order.
enum Entry {
    Header(SharedString),
    Separator,
    Option(usize),
}

pub struct Select {
    id: SharedString,
    label: SharedString,
    choices: Vec<Choice>,
    entries: Vec<Entry>,
    /// The option chosen now, as the app last reported it.
    current: usize,
    on_pick: Rc<dyn Fn(usize, &mut App)>,
    focus: FocusHandle,
    trigger: Rc<Cell<Bounds<Pixels>>>,
    open: bool,
    opened_at: Instant,
    /// The pointer moved since the list opened (a release then chooses).
    moved: bool,
    highlight: usize,
    /// The choice when the list opened: the row placed over the trigger,
    /// kept while a new pick blinks and fades so the list holds still.
    opened_with: usize,
    plate: Spring,
    reveal: Spring,
    picked: Option<(usize, Instant)>,
    closing: Option<Instant>,
    typed: String,
    typed_at: Instant,
    scroll: ScrollHandle,
    /// Each choice's text size, matched by x-height to the interface font
    /// at `TEXT_SIZE` (faces differ a lot: Crimson Pro looks two sizes
    /// smaller than Inter at the same size). Worked out on first draw.
    optical: Vec<f32>,
}

impl Select {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        choices: Vec<Choice>,
        on_pick: impl Fn(usize, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut entries = Vec::new();
        let mut group: Option<SharedString> = None;
        let grouped = choices.iter().any(|c| c.group != choices[0].group);
        for (ix, choice) in choices.iter().enumerate() {
            if grouped && choice.group != group {
                if ix > 0 {
                    entries.push(Entry::Separator);
                }
                group = choice.group.clone();
                if let Some(g) = &group {
                    entries.push(Entry::Header(g.clone()));
                }
            }
            entries.push(Entry::Option(ix));
        }
        Self {
            id: id.into(),
            label: label.into(),
            choices,
            entries,
            current: 0,
            on_pick: Rc::new(on_pick),
            focus: cx.focus_handle(),
            trigger: Rc::new(Cell::new(Bounds::default())),
            open: false,
            opened_at: Instant::now(),
            moved: false,
            highlight: 0,
            opened_with: 0,
            plate: Spring::with(0.0, 550.0, 0.85),
            reveal: Spring::with(0.0, 520.0, 1.0),
            picked: None,
            closing: None,
            typed: String::new(),
            typed_at: Instant::now(),
            scroll: ScrollHandle::new(),
            optical: Vec::new(),
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Report the option chosen now (the app owns the setting).
    pub fn set_current(&mut self, current: usize, cx: &mut Context<Self>) {
        let current = current.min(self.choices.len().saturating_sub(1));
        if current != self.current {
            self.current = current;
            cx.notify();
        }
    }

    // -- Geometry -------------------------------------------------------------

    fn entry_height(entry: &Entry, scale: f32) -> f32 {
        match entry {
            Entry::Header(_) => HEADER_HEIGHT * scale,
            Entry::Separator => SEPARATOR_HEIGHT * scale,
            Entry::Option(_) => ROW_HEIGHT * scale,
        }
    }

    /// The list's content height, padding included.
    fn content_height(&self, scale: f32) -> f32 {
        PAD * scale * 2.0 + self.entries.iter().map(|e| Self::entry_height(e, scale)).sum::<f32>()
    }

    /// The top of option `ix`'s row, from the list's top.
    fn row_top(&self, ix: usize, scale: f32) -> f32 {
        let mut y = PAD * scale;
        for entry in &self.entries {
            if matches!(entry, Entry::Option(i) if *i == ix) {
                return y;
            }
            y += Self::entry_height(entry, scale);
        }
        y
    }

    // -- Behaviour ----------------------------------------------------------

    fn open(&mut self, reduced: bool, scale: f32, cx: &mut Context<Self>) {
        if self.open && self.closing.is_none() {
            return;
        }
        self.open = true;
        self.closing = None;
        self.picked = None;
        self.moved = false;
        self.opened_at = Instant::now();
        self.highlight = self.current;
        self.opened_with = self.current;
        self.plate.snap(self.row_top(self.current, scale));
        self.reveal.snap(if reduced { 1.0 } else { 0.0 });
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.open && self.closing.is_none() {
            self.closing = Some(Instant::now());
            cx.notify();
        }
    }

    fn pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.picked.is_some() || self.closing.is_some() {
            return;
        }
        self.highlight = ix;
        self.picked = Some((ix, Instant::now()));
        if ix != self.current {
            self.current = ix;
            (self.on_pick)(ix, cx);
        }
        cx.notify();
    }

    fn move_highlight(&mut self, to: usize, cx: &mut Context<Self>) {
        let to = to.min(self.choices.len().saturating_sub(1));
        if self.highlight != to {
            self.highlight = to;
            cx.notify();
        }
    }

    fn on_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            let p = Palette::of(cx);
            return self.open(p.reduce_motion, p.ui_scale(), cx);
        }
        self.move_highlight(self.highlight.saturating_sub(1), cx);
    }

    fn on_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            let p = Palette::of(cx);
            return self.open(p.reduce_motion, p.ui_scale(), cx);
        }
        self.move_highlight(self.highlight + 1, cx);
    }

    fn on_first(&mut self, _: &SelectFirst, _: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.move_highlight(0, cx);
        }
    }

    fn on_last(&mut self, _: &SelectLast, _: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.move_highlight(self.choices.len().saturating_sub(1), cx);
        }
    }

    fn on_confirm(&mut self, _: &SelectConfirm, _: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.pick(self.highlight, cx);
        } else {
            let p = Palette::of(cx);
            self.open(p.reduce_motion, p.ui_scale(), cx);
        }
    }

    fn on_cancel(&mut self, _: &SelectCancel, _: &mut Window, cx: &mut Context<Self>) {
        if self.open && self.closing.is_none() {
            self.close(cx);
        } else {
            // Closed: Esc belongs to the dialog.
            cx.propagate();
        }
    }

    /// Typing jumps to the first option whose name starts with the letters
    /// typed so far.
    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(ch) = event.keystroke.key_char.as_deref() else { return };
        if !self.open || event.keystroke.modifiers.control || event.keystroke.modifiers.alt {
            return;
        }
        if ch.chars().count() != 1 || ch == " " && self.typed.is_empty() {
            return;
        }
        if self.typed_at.elapsed() > TYPEAHEAD_RESET {
            self.typed.clear();
        }
        self.typed_at = Instant::now();
        self.typed.push_str(&ch.to_lowercase());
        let typed = self.typed.clone();
        if let Some(ix) = self.choices.iter().position(|c| c.name.to_lowercase().starts_with(&typed)) {
            self.move_highlight(ix, cx);
        }
        cx.stop_propagation();
    }

    // -- Drawing --------------------------------------------------------------

    /// The x-height of `family` at `size`, from a shaped "x".
    fn x_height(family: &SharedString, size: f32, window: &Window) -> Option<f32> {
        let run = TextRun {
            len: 1,
            font: Font { family: family.clone(), ..Font::default() },
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line("x".into(), px(size), &[run], None);
        let id = line.runs.first()?.font_id;
        Some(window.text_system().x_height(id, px(size)).as_f32())
    }

    /// Text sizes that give every choice the same x-height as the interface
    /// font at `TEXT_SIZE`, within a step either way.
    fn measure_optical(&mut self, ui_family: &SharedString, window: &Window) {
        if self.optical.len() == self.choices.len() {
            return;
        }
        let target = Self::x_height(ui_family, TEXT_SIZE, window);
        self.optical = self
            .choices
            .iter()
            .map(|c| {
                let (Some(target), Some(family)) = (target, c.family.as_ref()) else { return TEXT_SIZE };
                match Self::x_height(family, TEXT_SIZE, window) {
                    Some(own) if own > 0.0 => (TEXT_SIZE * target / own).clamp(TEXT_SIZE - 1.5, TEXT_SIZE + 2.5),
                    _ => TEXT_SIZE,
                }
            })
            .collect();
    }

    fn text_size_of(&self, ix: usize, scale: f32) -> f32 {
        self.optical.get(ix).copied().unwrap_or(TEXT_SIZE) * scale
    }

    fn measure_text_width(text: &SharedString, family: &SharedString, size: f32, weight: FontWeight, window: &Window) -> f32 {
        let run = TextRun {
            len: text.len(),
            font: Font { family: family.clone(), weight, ..Font::default() },
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(text.clone(), px(size), &[run], None)
            .width
            .as_f32()
    }

    fn max_choice_width(&self, ui_family: &SharedString, scale: f32, window: &Window) -> f32 {
        self.choices
            .iter()
            .enumerate()
            .map(|(ix, c)| {
                let family = c.family.as_ref().unwrap_or(ui_family);
                let size = self.text_size_of(ix, scale) + 0.5 * scale;
                let name_w = Self::measure_text_width(&c.name, family, size, FontWeight::NORMAL, window);
                let tag_w = match c.tag.as_ref() {
                    Some(tag) => CHECK_GAP * scale + Self::measure_text_width(tag, ui_family, 11.0 * scale, FontWeight::MEDIUM, window),
                    None => 0.0,
                };
                name_w + tag_w
            })
            .fold(0.0_f32, f32::max)
    }

    fn render_panel(&mut self, widest_row: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.open {
            return None;
        }
        let p = Palette::of(cx).clone();
        let k = p.ui_scale();
        let trigger_height = p.ui_f32(TRIGGER_HEIGHT);
        let trigger_pad_x = p.ui_f32(TRIGGER_PAD_X);
        let pad = p.ui_f32(PAD);
        let row_height = p.ui_f32(ROW_HEIGHT);
        let header_height = p.ui_f32(HEADER_HEIGHT);
        let separator_height = p.ui_f32(SEPARATOR_HEIGHT);
        let row_radius = p.ui_f32(ROW_RADIUS);
        let scroll_inset_y_base = p.ui_f32(SCROLL_INSET_Y);
        let row_pad_x = p.ui_f32(ROW_PAD_X);
        let check_column = p.ui_f32(CHECK_COLUMN);
        let check_gap = p.ui_f32(CHECK_GAP);
        let name_x = pad + row_pad_x;
        let reduced = p.reduce_motion;
        let now = Instant::now();

        // The pick's blink, then the fade, then gone.
        let mut plate_on = true;
        if let Some((_, at)) = self.picked {
            let t = now.duration_since(at);
            plate_on = t < BLINK_OFF || t >= BLINK_ON;
            if t >= BLINK_ON && self.closing.is_none() {
                self.closing = Some(at + BLINK_ON);
            }
            if reduced && self.closing.is_none() {
                self.closing = Some(now);
            }
        }
        let closing = self.closing.is_some();
        let target = if closing { 0.0 } else { 1.0 };
        let reveal = self.reveal.step(target, reduced);
        if closing && (reduced || (!self.reveal.moving() && self.reveal.value() <= 0.01)) {
            self.open = false;
            self.closing = None;
            self.picked = None;
            return None;
        }
        if self.reveal.moving() || self.picked.is_some() || closing {
            window.request_animation_frame();
            cx.notify();
        }

        // Place the list so the chosen row lies over the trigger, its name
        // on the trigger's text, and strictly keep it inside the visible app
        // window (respecting Linux CSD shadow insets + safety margin).
        let trigger = self.trigger.get();
        let viewport = window.viewport_size();
        let csd_pad = match window.window_decorations() {
            gpui_kit::Decorations::Client { tiling } => {
                let inset = if window.is_maximized() { 0.0 } else { 18.0 };
                gpui_kit::Edges {
                    top: px(if tiling.top { 0.0 } else { inset }),
                    bottom: px(if tiling.bottom { 0.0 } else { inset }),
                    left: px(if tiling.left { 0.0 } else { inset }),
                    right: px(if tiling.right { 0.0 } else { inset }),
                }
            }
            gpui_kit::Decorations::Server => gpui_kit::Edges::all(px(0.0)),
        };
        let min_x = csd_pad.left.as_f32() + WINDOW_MARGIN;
        let max_x = (viewport.width.as_f32() - csd_pad.right.as_f32() - WINDOW_MARGIN).max(min_x + 220.0 * k);
        let min_y = csd_pad.top.as_f32() + WINDOW_MARGIN;
        let max_y = (viewport.height.as_f32() - csd_pad.bottom.as_f32() - WINDOW_MARGIN).max(min_y + row_height * 3.0);
        let avail_w = (max_x - min_x).max(220.0 * k);
        let avail_h = (max_y - min_y).max(row_height * 3.0);

        let content_h = self.content_height(k);
        let max_h = avail_h.min(420.0 * k).max(row_height * 3.0);
        let panel_h = content_h.min(max_h);
        let scrolls = content_h > panel_h + 0.5;
        let measured_panel_w = name_x + widest_row + row_pad_x + pad + p.ui_f32(8.0);
        let trigger_panel_w = trigger.size.width.as_f32() + (name_x - trigger_pad_x) + p.ui_f32(14.0);
        let width = measured_panel_w.max(trigger_panel_w).max(200.0 * k).min(avail_w);
        let current_top = self.row_top(self.opened_with, k) + if scrolls { scroll_inset_y_base - pad } else { 0.0 };
        let mut left = trigger.origin.x.as_f32() + trigger_pad_x - name_x;
        left = left.clamp(min_x, (max_x - width).max(min_x));
        let wanted_top = trigger.origin.y.as_f32() + (trigger_height - row_height) / 2.0 - current_top;
        let top = wanted_top.clamp(min_y, (max_y - panel_h).max(min_y));

        // The unfold: a band around the chosen row opening up and down to the
        // whole list (for both scrolling and non-scrolling lists). Clamp spring
        // overshoot so height never spills past panel_h.
        let reveal_clamped = reveal.clamp(0.0, 1.0);
        let row_at = current_top.clamp(0.0, (panel_h - row_height).max(0.0));
        let lerp = |a: f32, b: f32| a + (b - a) * reveal_clamped;
        let (clip_top, clip_bottom) = (
            lerp(row_at, 0.0).max(0.0),
            lerp(row_at + row_height, panel_h).min(panel_h),
        );
        let panel_height = (clip_bottom - clip_top).max(0.0);
        let panel_radius = PANEL_RADIUS.min(panel_height * 0.5);
        let alpha = (reveal * 1.6).clamp(0.0, 1.0);

        let hairline = p.floating_border();
        let glass_hover = if p.dark {
            hsla(0.0, 0.0, 1.0, 0.13)
        } else {
            hsla(0.0, 0.0, 0.0, 0.085)
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        if !scrolls {
            rows.push(div().flex_none().h(px(pad)).into_any_element());
        }
        for entry in &self.entries {
            match entry {
                Entry::Header(label) => rows.push(
                    div()
                        .flex_none()
                        .h(px(header_height))
                        .pl(px(name_x))
                        .pt(p.ui_px(10.0))
                        .text_size(p.ui_px(11.0))
                        .line_height(p.ui_px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_faint)
                        .child(label.clone())
                        .into_any_element(),
                ),
                Entry::Separator => rows.push(
                    div()
                        .flex_none()
                        .h(px(separator_height))
                        .flex()
                        .items_center()
                        .px(px(pad + row_pad_x))
                        .child(div().w_full().h(px(1.0)).bg(hairline))
                        .into_any_element(),
                ),
                Entry::Option(ix) => {
                    let ix = *ix;
                    let choice = &self.choices[ix];
                    let highlighted = plate_on && ix == self.highlight;
                    let fg = p.text;
                    let quiet = p.text_faint;
                    let check = p.text;
                    let size = self.text_size_of(ix, k);
                    rows.push(
                        h_flex()
                            .id(SharedString::from(format!("{}-option-{ix}", self.id)))
                            .role(Role::ListBoxOption)
                            .aria_label(choice.name.clone())
                            .aria_selected(ix == self.current)
                            .flex_none()
                            .h(px(row_height))
                            .mx(px(pad))
                            .px(px(row_pad_x))
                            .gap(px(check_gap))
                            .rounded(px(row_radius))
                            .when(highlighted, |el| el.bg(glass_hover))
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(size))
                                    .text_color(fg)
                                    .when_some(choice.family.clone(), |el, family| el.font_family(family))
                                    .child(choice.name.clone()),
                            )
                            .when_some(choice.tag.clone(), |el, tag| {
                                el.child(
                                    div()
                                        .flex_none()
                                        .text_size(p.ui_px(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(quiet)
                                        .child(tag),
                                )
                            })
                            .child(
                                div()
                                    .w(px(check_column))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(ix == self.current, |el| {
                                        el.child(
                                            Icon::new(Icons::Check)
                                                .size(p.ui_px(15.0))
                                                .text_color(check),
                                        )
                                    }),
                            )
                            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                                if this.opened_at.elapsed() > Duration::from_millis(40) {
                                    this.moved = true;
                                }
                                this.move_highlight(ix, cx);
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseUpEvent, _, cx| {
                                    if this.moved || this.opened_at.elapsed() > CLICK_GRACE {
                                        this.pick(ix, cx);
                                    }
                                }),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        if !scrolls {
            rows.push(div().flex_none().h(px(pad)).into_any_element());
        }

        let scroll_viewport_h = (panel_h - scroll_inset_y_base * 2.0).max(0.0);
        let scroll_inset_y = scroll_inset_y_base.min(panel_height * 0.5);
        let trigger_bounds = self.trigger.clone();
        let list = div()
            .id(SharedString::from(format!("{}-list", self.id)))
            .role(Role::ListBox)
            .aria_label(self.label.clone())
            .flex()
            .flex_col()
            .w(px(width))
            .mt(px(-clip_top))
            .when(scrolls, |el| el.h(px(scroll_viewport_h)).overflow_y_scroll().track_scroll(&self.scroll))
            .children(rows);

        let panel = div()
            .id(SharedString::from(format!("{}-panel", self.id)))
            .relative()
            .occlude()
            .w(px(width))
            .h(px(panel_height))
            .mt(px(clip_top))
            .rounded(px(panel_radius))
            .opacity(alpha)
            .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                // A press on the trigger toggles it itself.
                if !trigger_bounds.get().contains(&event.position) {
                    this.close(cx);
                }
            }))
            .child(crate::liquid_glass::glass_menu_backdrop(panel_radius, p.dark, alpha))
            .child(
                div()
                    .size_full()
                    .overflow_hidden()
                    .rounded(px(panel_radius))
                    .when(scrolls, |el| el.py(px(scroll_inset_y)))
                    .child(list),
            );

        Some(
            deferred(
                anchored()
                    .position(point(px(left), px(top)))
                    .snap_to_window_with_margin(gpui_kit::Edges {
                        top: px(min_y),
                        bottom: csd_pad.bottom + px(WINDOW_MARGIN),
                        left: px(min_x),
                        right: csd_pad.right + px(WINDOW_MARGIN),
                    })
                    .child(panel),
            )
            // Above dialogs (10 and up), like gpui-kit's own pop-ups.
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }
}

impl Render for Select {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx).clone();
        let k = p.ui_scale();
        let trigger_height = p.ui_f32(TRIGGER_HEIGHT);
        let trigger_pad_x = p.ui_f32(TRIGGER_PAD_X);
        let choice = self.choices.get(self.current).cloned();
        let focused = self.focus.is_focused(window);
        let ring = focused && window.last_input_was_keyboard();
        let open = self.open && self.closing.is_none();
        let trigger_bounds = self.trigger.clone();
        self.measure_optical(&p.font_sans, window);
        let widest_row = self.max_choice_width(&p.font_sans, k, window);
        let max_trigger_w = (window.viewport_size().width.as_f32() * 0.45).max(200.0 * k);
        let trigger_width = (widest_row + trigger_pad_x + p.ui_f32(10.0) + p.ui_f32(14.0) + p.ui_f32(10.0) + p.ui_f32(4.0))
            .ceil()
            .clamp(180.0 * k, max_trigger_w);
        let trigger_radius = TRIGGER_RADIUS;
        let panel = self.render_panel(widest_row, window, cx);

        div()
            .relative()
            .flex_none()
            .child(
                h_flex()
                    .id(self.id.clone())
                    .relative()
                    .overflow_hidden()
                    .track_focus(&self.focus.clone().tab_index(0).tab_stop(true))
                    .key_context(CONTEXT)
                    .role(Role::ComboBox)
                    .aria_label(match &choice {
                        Some(c) => format!("{}: {}", self.label, c.name),
                        None => self.label.to_string(),
                    })
                    .aria_expanded(open)
                    .on_action(cx.listener(Self::on_prev))
                    .on_action(cx.listener(Self::on_next))
                    .on_action(cx.listener(Self::on_first))
                    .on_action(cx.listener(Self::on_last))
                    .on_action(cx.listener(Self::on_confirm))
                    .on_action(cx.listener(Self::on_cancel))
                    .on_key_down(cx.listener(Self::on_key))
                    .w(px(trigger_width))
                    .h(px(trigger_height))
                    .pl(px(trigger_pad_x))
                    .pr(p.ui_px(10.0))
                    .gap(p.ui_px(10.0))
                    .rounded(px(trigger_radius))
                    .cursor_pointer()
                    .child(crate::liquid_glass::glass_icon_button_backdrop(p.dark))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(self.text_size_of(self.current, k)))
                            .text_color(p.text)
                            .when_some(choice.as_ref().and_then(|c| c.family.clone()), |el, f| el.font_family(f))
                            .when_some(choice.as_ref().map(|c| c.name.clone()), |el, name| el.child(name)),
                    )
                    .child(
                        Icon::new(Icons::ChevronsUpDown)
                            .size(p.ui_px(14.0))
                            .text_color(p.text.opacity(0.72)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            if this.open && this.closing.is_none() {
                                this.close(cx);
                            } else {
                                let p = Palette::of(cx);
                                this.open(p.reduce_motion, p.ui_scale(), cx);
                            }
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| trigger_bounds.set(bounds),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    ),
            )
            .when(ring, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(-3.0))
                        .left(px(-3.0))
                        .right(px(-3.0))
                        .bottom(px(-3.0))
                        .rounded(px(trigger_radius + 3.0))
                        .border_2()
                        .border_color(p.accent),
                )
            })
            .children(panel)
    }
}

/// `a` toward `b` by `t` (0..1), channel by channel in RGB.
pub(crate) fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let (x, y) = (a.to_rgb(), b.to_rgb());
    let l = |u: f32, v: f32| u + (v - u) * t;
    Rgba { r: l(x.r, y.r), g: l(x.g, y.g), b: l(x.b, y.b), a: l(x.a, y.a) }.into()
}
