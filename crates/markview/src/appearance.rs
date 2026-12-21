//! Settings: one dialog with five sections, Appearance, Reading, Writing,
//! Keyboard and About.
//!
//! The left column lists the sections; the right shows one at a time, in
//! labelled cards of rows (a title, a line of help, a control). Every control
//! is a gpui-kit button, switch or menu where one fits; the color scheme,
//! layout and accent pickers are radio groups drawn here, so their cards can
//! show little window previews. Changes apply live and are saved to
//! `settings.json` immediately.
//!
//! Keyboard: Tab and Shift+Tab walk every control (the dialog keeps focus
//! inside). In the section list, Up and Down (Home, End) switch sections;
//! Ctrl+Page Up and Ctrl+Page Down do it from anywhere. In a radio group the
//! arrow keys move the choice. Esc closes. A control that takes focus below
//! the fold scrolls its card into view, and every focused control shows the
//! accent focus ring.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::accesskit::Role;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::assets::Icons;
use crate::motion::{self, Animator};
use crate::scrollbar::{self, ScrollbarState};
use crate::select::{self, Select};
use crate::stepper::Stepper;
use crate::settings::{
    self, CONTENT_WIDTHS, Layout, MD_FONT_SIZES, Settings, UI_SIZES, nearest_choice,
    nearest_size_ix,
};
use crate::theme::{self, AccentPreset, Palette, RADIUS_CONTROL, RADIUS_DIALOG, RADIUS_PILL, RADIUS_SEGMENT_INNER};
use markview_markdown::fonts;
use markview_markdown::spring::Spring;

actions!(
    markview_settings,
    [
        NavPrev,
        NavNext,
        NavFirst,
        NavLast,
        NextSection,
        PrevSection,
        ChoicePrev,
        ChoiceNext,
        ChoiceSelect,
        ScrollUp,
        ScrollDown,
        ScrollPageUp,
        ScrollPageDown,
        ScrollTop,
        ScrollBottom,
    ]
);

/// The whole dialog: section switching from anywhere inside it.
const CONTEXT: &str = "MarkviewSettings";
/// The section list.
const NAV_CONTEXT: &str = "MarkviewSettingsNav";
/// One option of a radio group.
const CHOICE_CONTEXT: &str = "MarkviewSettingsChoice";
/// The content pane, on pages with nothing else to focus.
const SCROLL_CONTEXT: &str = "MarkviewSettingsScroll";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-pagedown", NextSection, Some(CONTEXT)),
        KeyBinding::new("ctrl-pageup", PrevSection, Some(CONTEXT)),
        // The dialog binds Enter to "confirm and close"; inside settings,
        // Enter belongs to the focused control (a button presses, a menu
        // opens), like Space.
        KeyBinding::new("enter", NoAction, Some(CONTEXT)),
        KeyBinding::new("enter", ChoiceSelect, Some(CHOICE_CONTEXT)),
        KeyBinding::new("space", ChoiceSelect, Some(CHOICE_CONTEXT)),
        KeyBinding::new("up", NavPrev, Some(NAV_CONTEXT)),
        KeyBinding::new("down", NavNext, Some(NAV_CONTEXT)),
        KeyBinding::new("home", NavFirst, Some(NAV_CONTEXT)),
        KeyBinding::new("end", NavLast, Some(NAV_CONTEXT)),
        KeyBinding::new("left", ChoicePrev, Some(CHOICE_CONTEXT)),
        KeyBinding::new("up", ChoicePrev, Some(CHOICE_CONTEXT)),
        KeyBinding::new("right", ChoiceNext, Some(CHOICE_CONTEXT)),
        KeyBinding::new("down", ChoiceNext, Some(CHOICE_CONTEXT)),
        KeyBinding::new("up", ScrollUp, Some(SCROLL_CONTEXT)),
        KeyBinding::new("down", ScrollDown, Some(SCROLL_CONTEXT)),
        KeyBinding::new("pageup", ScrollPageUp, Some(SCROLL_CONTEXT)),
        KeyBinding::new("pagedown", ScrollPageDown, Some(SCROLL_CONTEXT)),
        KeyBinding::new("space", ScrollPageDown, Some(SCROLL_CONTEXT)),
        KeyBinding::new("home", ScrollTop, Some(SCROLL_CONTEXT)),
        KeyBinding::new("end", ScrollBottom, Some(SCROLL_CONTEXT)),
    ]);
}

/// The dialog's preferred size, border included. On a smaller window it
/// takes all but a thin margin (over 90% of the window either way), worked
/// out here each frame; see `dialog_size`.
const DIALOG_WIDTH: f32 = 1040.0;
const DIALOG_HEIGHT: f32 = 720.0;
/// Space kept clear around the dialog on a small window.
const DIALOG_MARGIN: f32 = 24.0;
/// Below this the dialog gives up its margin before it shrinks any further.
const DIALOG_MIN_HEIGHT: f32 = 240.0;
/// gpui-kit's own limit: its dialog surface never comes closer than this to
/// the window's edges, and scrolls whatever it holds past that.
const KIT_MARGIN: f32 = 16.0;
const TOP_BAR_HEIGHT: f32 = 52.0;
const NAV_WIDTH: f32 = 220.0;
/// Section list rows and the space between them.
const NAV_ROW: f32 = 36.0;
const NAV_GAP: f32 = 3.0;
/// The section list as icons only, on a dialog narrower than `COMPACT_BELOW`.
const NAV_WIDTH_COMPACT: f32 = 60.0;
const COMPACT_BELOW: f32 = 720.0;
/// Cards on a page, and rows in a card, that `follow_focus` keeps track of.
const CARDS: usize = 8;
const ROWS_PER_CARD: usize = 16;
/// Space above the page header, inside the scrolled content.
const PAGE_PAD_TOP: f32 = 18.0;
/// Room kept above and below a control scrolled into view.
const REVEAL_MARGIN: f32 = 12.0;
/// One arrow-key step in the content pane.
const SCROLL_STEP: f32 = 48.0;
/// Connected button group (segmented controls): matches Select & Stepper height.
const SEGMENT_HEIGHT: f32 = 32.0;
const SEGMENT_GAP: f32 = 2.0;
const SEGMENT_TEXT: f32 = 13.0;
const SEGMENT_PAD_X: f32 = 14.0;
const SEGMENT_MIN_WIDTH: f32 = 64.0;
/// Android 16 / M3 Expressive segmented tonal stack geometry.
const STACK_OUTER_RADIUS: f32 = 20.0;
const STACK_GAP: f32 = 3.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Section {
    Appearance,
    Reading,
    Writing,
    Keyboard,
    About,
}

impl Section {
    const ALL: [Self; 5] = [Self::Appearance, Self::Reading, Self::Writing, Self::Keyboard, Self::About];

    fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Reading => "Reading",
            Self::Writing => "Writing",
            Self::Keyboard => "Keyboard",
            Self::About => "About",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Appearance => "Color, layout and motion for the whole app.",
            Self::Reading => "How documents look, in Preview and Edit alike.",
            Self::Writing => "Spelling and grammar, checked on this computer while you edit.",
            Self::Keyboard => "Shortcuts. Text and block shortcuts work while editing.",
            Self::About => "markview, a Markdown viewer and editor for Linux.",
        }
    }

    fn icon(self) -> Icons {
        match self {
            Self::Appearance => Icons::Palette,
            Self::Reading => Icons::BookOpenText,
            Self::Writing => Icons::SpellCheck,
            Self::Keyboard => Icons::Keyboard,
            Self::About => Icons::Info,
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or_default()
    }
}

/// The radio groups drawn here, each with one focus handle per option.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Choice {
    Scheme,
    Accent,
    Layout,
    // Segmented controls.
    InterfaceSize,
    Motion,
    ReadingWidth,
}

const SCHEMES: [(Option<bool>, &str, Icons); 3] = [
    (None, "System", Icons::SunMoon),
    (Some(false), "Light", Icons::Sun),
    (Some(true), "Dark", Icons::Moon),
];

const LAYOUTS: [(Layout, &str, &str, Icons); 2] = [
    (Layout::TopBar, "Top bar", "Controls along the top", Icons::PanelTop),
    (Layout::Sidebar, "Sidebar", "Files and outline at the side", Icons::PanelLeft),
];

const MOTION: [(Option<bool>, &str); 3] = [(None, "System"), (Some(false), "Full"), (Some(true), "Reduced")];

/// Shortcuts listed on the Keyboard page, by group. Kept in step with
/// `workspace::bind_keys`, this dialog's keys, and the editor's bindings
/// (with markview's overrides).
const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    (
        "Files",
        &[
            ("Open a file", "ctrl-o"),
            ("New Markdown file", "ctrl-n"),
            ("Save", "ctrl-s"),
            ("Save as", "ctrl-shift-s"),
            ("Close window", "ctrl-w"),
            ("Quit", "ctrl-q"),
        ],
    ),
    (
        "View",
        &[
            ("Switch between Preview and Edit", "ctrl-e"),
            ("Switch light and dark", "ctrl-shift-l"),
            ("Show or hide the sidebar", "ctrl-\\"),
            ("Open settings", "ctrl-,"),
            ("Larger text", "ctrl-="),
            ("Smaller text", "ctrl--"),
            ("Default text size", "ctrl-0"),
        ],
    ),
    (
        "Text",
        &[
            ("Bold", "ctrl-b"),
            ("Italic", "ctrl-i"),
            ("Strikethrough", "ctrl-shift-x"),
            ("Inline code", "ctrl-`"),
            ("Link", "ctrl-shift-k"),
            ("Clear formatting", "ctrl-r"),
            ("Undo", "ctrl-z"),
            ("Redo", "ctrl-shift-z"),
        ],
    ),
    (
        "Blocks",
        &[
            ("Insert a block", "ctrl-/"),
            ("Text", "ctrl-alt-0"),
            ("Heading 1", "ctrl-alt-1"),
            ("Heading 2", "ctrl-alt-2"),
            ("Heading 3", "ctrl-alt-3"),
            ("Bulleted list", "ctrl-shift-8"),
            ("Numbered list", "ctrl-shift-7"),
            ("To-do list", "ctrl-shift-9"),
            ("Quote", "ctrl-shift-b"),
            ("Code block", "ctrl-alt-c"),
            ("Duplicate block", "ctrl-d"),
            ("Move block up", "ctrl-shift-up"),
            ("Move block down", "ctrl-shift-down"),
            ("Delete block", "ctrl-shift-backspace"),
        ],
    ),
    (
        "Settings",
        &[
            ("Next control", "tab"),
            ("Previous control", "shift-tab"),
            ("Next section", "ctrl-pagedown"),
            ("Previous section", "ctrl-pageup"),
            ("Close settings", "escape"),
        ],
    ),
];

/// The dialog's state. Every control writes through [`SettingsDialog::change`],
/// which applies the new look app-wide and saves.
pub struct SettingsDialog {
    settings: Settings,
    /// What the desktop reports, for the "System" color scheme and motion.
    system_dark: bool,
    system_reduced_motion: bool,
    section: Section,
    nav_focus: Vec<FocusHandle>,
    /// The section list's highlight, gliding between rows (made on the
    /// first render, already under the open section).
    nav_plate: RefCell<Option<Spring>>,
    /// Each option card's selection, 0 to 1, so the ring and tint grow in
    /// and fade out instead of popping.
    card_marks: RefCell<std::collections::HashMap<String, Spring>>,
    /// The page whose "Restore defaults" was pressed once and waits for a
    /// second press, and a counter that retires an older wait's timer.
    restore_armed: std::rc::Rc<std::cell::Cell<Option<&'static str>>>,
    restore_epoch: std::rc::Rc<std::cell::Cell<u64>>,
    scheme_focus: Vec<FocusHandle>,
    accent_focus: Vec<FocusHandle>,
    layout_focus: Vec<FocusHandle>,
    size_focus: Vec<FocusHandle>,
    motion_focus: Vec<FocusHandle>,
    width_focus: Vec<FocusHandle>,
    /// Body, heading and code font pickers.
    font_selects: [Entity<Select>; 3],
    /// Spellcheck language picker.
    language_select: Entity<Select>,
    /// The document text size.
    text_stepper: Entity<Stepper>,
    /// The content pane: a tab stop only on pages without controls, so the
    /// keyboard can still scroll them.
    content_focus: FocusHandle,
    /// One per card on the page, never tab stops: they tell which card
    /// holds focus, to scroll it into view.
    card_focus: Vec<FocusHandle>,
    /// The card that held focus at the last render.
    focused_card: Option<usize>,
    /// One per row of each card, never tab stops: they tell which row holds
    /// focus, for a card taller than the page area.
    row_focus: Vec<Vec<FocusHandle>>,
    /// Where each row was last laid out, as (top, height) from the top of
    /// the page's scrolled content. Measured from the page header drawn in
    /// the same frame, not from the window: the dialog's entrance moves the
    /// whole view, and a frame that reuses this view's cached layout does not
    /// measure again.
    row_bounds: Rc<RefCell<Vec<Vec<Option<(Pixels, Pixels)>>>>>,
    /// The page header's top in window coordinates, this frame.
    header_top: Rc<Cell<Pixels>>,
    /// The (card, row) that held focus at the last render.
    focused_row: Option<(usize, usize)>,
    scroll: ScrollHandle,
    rail: ScrollbarState,
    page_motion: Animator,
    /// Focus moves into the dialog once it is on screen.
    focus_pending: bool,
    /// Whether the keyboard moved focus last. Focus rings show only then,
    /// never for a click (CSS's `:focus-visible`).
    keyboard_nav: bool,
    /// The whole dialog, never a tab stop: tells a click inside it.
    root_focus: FocusHandle,
    /// Keyboard tab live shortcut filter input and current query text.
    shortcut_input: Entity<InputState>,
    shortcut_query: String,
    /// Brief "Copied" confirmation state for the About settings path button.
    path_copied: Rc<Cell<bool>>,
    copy_epoch: Rc<Cell<u64>>,
    _shortcut_sub: Subscription,
    _keystrokes: Subscription,
}

impl SettingsDialog {
    /// Open the settings dialog in this window.
    pub fn open(window: &mut Window, cx: &mut App) {
        let settings = Settings::load();
        let system_dark = system_dark(cx);
        let system_reduced_motion = cx.reduce_motion();
        let shortcut_input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter shortcuts…"));
        let shortcut_input_sub = shortcut_input.clone();
        let dialog = cx.new(|cx: &mut Context<Self>| {
            let shortcut_sub = cx.subscribe(&shortcut_input_sub, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.shortcut_query = input.read(cx).value().to_string();
                    this.scroll.set_offset(Point::default());
                    cx.notify();
                }
            });
            // Runs after a key is handled, so it also sees Tab, which the
            // window root takes before this view's own listeners.
            let keystrokes = cx.observe_keystrokes(move |this, event, _, cx| {
                let navigates = matches!(
                    event.keystroke.key.as_str(),
                    "tab" | "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown" | "space" | "enter"
                );
                if navigates && !this.keyboard_nav {
                    this.keyboard_nav = true;
                    cx.notify();
                }
            });
            let handles = |n: usize, cx: &mut Context<Self>| (0..n).map(|_| cx.focus_handle()).collect();
            Self {
                settings,
                system_dark,
                system_reduced_motion,
                section: Section::Appearance,
                nav_focus: handles(Section::ALL.len(), cx),
                nav_plate: RefCell::new(None),
                card_marks: RefCell::new(Default::default()),
                restore_armed: Default::default(),
                restore_epoch: Default::default(),
                scheme_focus: handles(SCHEMES.len(), cx),
                accent_focus: handles(AccentPreset::ALL.len(), cx),
                layout_focus: handles(LAYOUTS.len(), cx),
                size_focus: handles(UI_SIZES.len(), cx),
                motion_focus: handles(MOTION.len(), cx),
                width_focus: handles(CONTENT_WIDTHS.len(), cx),
                text_stepper: {
                    let this = cx.entity().downgrade();
                    cx.new(|cx| {
                        Stepper::new("text-size", "Text size", MD_FONT_SIZES.to_vec(), "px", move |ix, cx| {
                            if let Some(this) = this.upgrade() {
                                Self::edit(&this, cx, |settings| settings.md_font_size = MD_FONT_SIZES[ix]);
                            }
                        }, cx)
                    })
                },
                font_selects: {
                    let this = cx.entity().downgrade();
                    FONT_PICKERS.map(|(id, title, list, default, slot)| {
                        let this = this.clone();
                        cx.new(|cx| {
                            Select::new(id, title, font_choices(list, default), move |ix, cx| {
                                let name = list[ix].0;
                                if let Some(this) = this.upgrade() {
                                    Self::edit(&this, cx, |settings| {
                                        *slot(settings) = (name != default).then(|| name.to_string());
                                    });
                                }
                            }, cx)
                        })
                    })
                },
                language_select: {
                    let this = cx.entity().downgrade();
                    let languages = spell_languages();
                    let system = markview_markdown::spell::system_language();
                    let choices = language_choices(&languages, &system);
                    cx.new(|cx| {
                        Select::new(
                            "spell-language",
                            "Language",
                            choices,
                            move |ix, cx| {
                                let code = ix.checked_sub(1).and_then(|i| languages.get(i)).map(|l| l.code.clone());
                                if let Some(this) = this.upgrade() {
                                    Self::edit(&this, cx, move |settings| settings.spell_language = code);
                                }
                            },
                            cx,
                        )
                    })
                },
                content_focus: cx.focus_handle(),
                card_focus: handles(CARDS, cx),
                focused_card: None,
                row_focus: (0..CARDS).map(|_| handles(ROWS_PER_CARD, cx)).collect(),
                row_bounds: Rc::new(RefCell::new(vec![vec![None; ROWS_PER_CARD]; CARDS])),
                focused_row: None,
                header_top: Rc::new(Cell::new(px(0.0))),
                scroll: ScrollHandle::new(),
                rail: ScrollbarState::default(),
                page_motion: Animator::new(),
                focus_pending: true,
                keyboard_nav: false,
                root_focus: cx.focus_handle(),
                shortcut_input,
                shortcut_query: String::new(),
                path_copied: Rc::new(Cell::new(false)),
                copy_epoch: Rc::new(Cell::new(0)),
                _shortcut_sub: shortcut_sub,
                _keystrokes: keystrokes,
            }
        });

        window.open_dialog(cx, move |builder, window, _| {
            // Centred: the title bar and close button are this view's own,
            // on the same surface as everything else.
            let (width, height) = dialog_size(window);
            let top = ((window_area(window).height - height) / 2.0).max(DIALOG_MARGIN);
            builder
                .w(px(width))
                .margin_top(px(top))
                .p_0()
                .bg(transparent_black())
                .border_0()
                .rounded(px(RADIUS_DIALOG))
                .close_button(false)
                .keyboard(true)
                // markview dims dialogs itself, clipped to the visible
                // window; the built-in overlay paints over the client-side
                // decoration's shadow margin outside the window.
                .overlay(false)
                .child(dialog.clone())
        });
    }

    /// Apply one edit everywhere and persist it. Starts from the file, so
    /// whatever else changed it meanwhile (the library, Ctrl+=) is kept.
    fn change(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Settings)) {
        let mut settings = Settings::load();
        edit(&mut settings);
        self.settings = settings;
        theme::apply_settings(&self.settings, self.system_dark, self.system_reduced_motion, cx);
        self.settings.save();
        cx.refresh_windows();
        cx.notify();
    }

    /// Edit through the dialog entity from a control's `&mut App` callback.
    fn edit(this: &Entity<Self>, cx: &mut App, edit: impl FnOnce(&mut Settings)) {
        this.update(cx, |this, cx| this.change(cx, edit));
    }

    // -- Navigation ---------------------------------------------------------

    fn show(&mut self, section: Section, focus_nav: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.section != section {
            self.section = section;
            self.page_motion = Animator::new();
            self.focused_card = None;
            self.focused_row = None;
            self.scroll.set_offset(Point::default());
        }
        if focus_nav {
            self.nav_focus[section.index()].focus(window, cx);
        }
        cx.notify();
    }

    fn step_section(&mut self, delta: isize, wrap: bool, window: &mut Window, cx: &mut Context<Self>) {
        let n = Section::ALL.len() as isize;
        let at = self.section.index() as isize + delta;
        let at = if wrap { at.rem_euclid(n) } else { at.clamp(0, n - 1) };
        // The old page's controls go away, so focus lands on the new
        // section's entry in the list either way.
        self.show(Section::ALL[at as usize], true, window, cx);
    }

    fn choice_handles(&self, choice: Choice) -> &[FocusHandle] {
        match choice {
            Choice::Scheme => &self.scheme_focus,
            Choice::Accent => &self.accent_focus,
            Choice::Layout => &self.layout_focus,
            Choice::InterfaceSize => &self.size_focus,
            Choice::Motion => &self.motion_focus,
            Choice::ReadingWidth => &self.width_focus,
        }
    }

    /// Pick option `ix` of a radio group.
    fn choose(&mut self, choice: Choice, ix: usize, cx: &mut Context<Self>) {
        self.change(cx, |settings| match choice {
            Choice::Scheme => settings.dark = SCHEMES[ix].0,
            Choice::Accent => settings.accent = AccentPreset::ALL[ix],
            Choice::Layout => settings.layout = LAYOUTS[ix].0,
            Choice::InterfaceSize => settings.ui_font_size = UI_SIZES[ix].0,
            Choice::Motion => settings.reduce_motion = MOTION[ix].0,
            Choice::ReadingWidth => settings.content_width = CONTENT_WIDTHS[ix].0,
        });
    }

    /// Arrow keys in a radio group: move the choice and focus with it.
    fn step_choice(&mut self, choice: Choice, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let handles = self.choice_handles(choice);
        let Some(at) = handles.iter().position(|h| h.is_focused(window)) else { return };
        let next = (at as isize + delta).rem_euclid(handles.len() as isize) as usize;
        let handle = handles[next].clone();
        self.choose(choice, next, cx);
        handle.focus(window, cx);
    }

    /// Enter or Space on a radio option picks it.
    fn select_focused(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.choice_handles(choice).iter().position(|h| h.is_focused(window)) {
            self.choose(choice, ix, cx);
        }
    }

    fn scroll_by(&mut self, dy: f32, cx: &mut Context<Self>) {
        let offset = self.scroll.offset();
        let max = self.scroll.max_offset().y;
        let y = (offset.y - px(dy)).clamp(-max, px(0.0));
        self.scroll.set_offset(point(offset.x, y));
        self.rail.note_scroll(&self.scroll);
        cx.notify();
    }

    /// Keep what holds focus on screen, once per focus change: the whole
    /// card when it fits the page area, else the focused row of it (a short
    /// window can leave a card taller than the area).
    fn follow_focus(&mut self, window: &Window, cx: &App) {
        let card = self.card_focus.iter().position(|h| h.contains_focused(window, cx));
        let row = card.and_then(|c| {
            let row = self.row_focus[c].iter().position(|h| h.contains_focused(window, cx))?;
            Some((c, row))
        });
        let card_changed = card != self.focused_card;
        let row_changed = row != self.focused_row;
        self.focused_card = card;
        self.focused_row = row;
        let Some(card) = card else { return };
        let area = self.scroll.bounds();
        // Children of the scroller: the page header, then the cards.
        let fits = self
            .scroll
            .bounds_for_item(card + 1)
            .is_some_and(|b| b.size.height <= area.size.height - px(REVEAL_MARGIN * 2.0));
        if fits || row.is_none() {
            if card_changed {
                self.scroll.scroll_to_item(card + 1);
            }
        } else if row_changed && let Some((c, r)) = row {
            let row = self.row_bounds.borrow()[c][r];
            if let Some((top, height)) = row {
                self.reveal(top, height);
            }
        }
    }

    /// Scroll the page just enough to show the span `top..top + height` of
    /// its content, the top first if it cannot all fit.
    fn reveal(&mut self, top: Pixels, height: Pixels) {
        let view = self.scroll.bounds().size.height;
        let margin = px(REVEAL_MARGIN);
        let offset = self.scroll.offset();
        // The content shown runs from -offset.y to -offset.y + view.
        let mut shown = -offset.y;
        if top + height > shown + view - margin {
            shown = top + height - view + margin;
        }
        if top < shown + margin {
            shown = top - margin;
        }
        let max = self.scroll.max_offset().y;
        let y = (-shown).clamp(-max, px(0.0));
        if y != offset.y {
            self.scroll.set_offset(point(offset.x, y));
            self.rail.note_scroll(&self.scroll);
        }
    }

    // -- Building blocks ----------------------------------------------------

    /// A labelled Android 16 / M3 Expressive segmented tonal stack of rows.
    /// `ix` is its place on the page.
    fn card(&self, ix: usize, title: &'static str, rows: Vec<AnyElement>, p: &Palette) -> impl IntoElement {
        let len = rows.len();
        let top_rim = p.dark.then(|| specular_rim(p));
        v_flex()
            .id(SharedString::from(format!("card-{title}")))
            .track_focus(&self.card_focus[ix])
            .role(Role::Group)
            .aria_label(title)
            .gap(px(8.0))
            .child(
                div()
                    .px(px(4.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_faint)
                    .child(title.to_ascii_uppercase()),
            )
            .child(
                v_flex()
                    .gap(px(STACK_GAP))
                    .children(rows.into_iter().enumerate().map(move |(r, row)| {
                        let tracked = self.row_focus[ix].get(r);
                        let row_bounds = self.row_bounds.clone();
                        let header_top = self.header_top.clone();
                        div()
                            .relative()
                            .bg(p.surface_card)
                            .overflow_hidden()
                            .when_some(top_rim.filter(|_| r == 0), |el, rim| {
                                el.border_t_1().border_color(rim)
                            })
                            .map(|el| {
                                if len == 1 {
                                    el.rounded(px(STACK_OUTER_RADIUS))
                                } else if r == 0 {
                                    el.rounded_t(px(STACK_OUTER_RADIUS)).rounded_b(px(RADIUS_SEGMENT_INNER))
                                } else if r == len - 1 {
                                    el.rounded_t(px(RADIUS_SEGMENT_INNER)).rounded_b(px(STACK_OUTER_RADIUS))
                                } else {
                                    el.rounded(px(RADIUS_SEGMENT_INNER))
                                }
                            })
                            .when_some(tracked, |el, handle| el.track_focus(handle))
                            .child(row)
                            .when(tracked.is_some(), |el| {
                                el.child(
                                    canvas(
                                        move |bounds, _, _| {
                                            // The header comes first on the page, so it was measured.
                                            let top = bounds.top() - header_top.get() + px(PAGE_PAD_TOP);
                                            row_bounds.borrow_mut()[ix][r] = Some((top, bounds.size.height));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full(),
                                )
                            })
                    })),
            )
    }

    /// "Restore defaults" for the page, at place `ix` after its cards.
    fn restore_button(
        &self,
        cx: &App,
        p: &Palette,
        ix: usize,
        id: &'static str,
        is_default: bool,
        on_reset: impl Fn(&mut App) + 'static,
    ) -> impl IntoElement {
        // The button turns disabled once pressed, which would leave focus
        // nowhere; it moves to the section's entry in the list instead.
        let nav = self.nav_focus[self.section.index()].clone();
        // Two presses, so a stray click can't throw away a page of choices:
        // the first turns the button into a warning that asks for a second,
        // which restores. It settles back by itself after a few seconds.
        let armed = self.restore_armed.get() == Some(id) && !is_default;
        let state = self.restore_armed.clone();
        let epoch = self.restore_epoch.clone();
        let warn = p.warning;
        h_flex().id("restore-row").track_focus(&self.card_focus[ix]).justify_end().child(
            Button::new(SharedString::from(format!("restore-{id}")))
                .icon(Icon::new(if armed { Icons::TriangleAlert } else { Icons::RotateCcw }))
                .label(if armed { "Click again to restore" } else { "Restore defaults" })
                .accessibility_label(if armed {
                    format!("Confirm: restore {id} defaults")
                } else {
                    format!("Restore {id} defaults")
                })
                .map(|b| {
                    if armed {
                        b.custom(
                            gpui_kit::component::button::ButtonCustomVariant::new(cx)
                                .color(warn)
                                .foreground(warn)
                                .hover(warn.opacity(0.18))
                                .active(warn.opacity(0.24)),
                        )
                    } else {
                        b.ghost()
                    }
                })
                .small()
                .disabled(is_default)
                .on_click(move |_, window, cx| {
                    if state.get() == Some(id) {
                        state.set(None);
                        on_reset(cx);
                        nav.focus(window, cx);
                        return;
                    }
                    state.set(Some(id));
                    let mine = epoch.get() + 1;
                    epoch.set(mine);
                    window.refresh();
                    let (state, epoch) = (state.clone(), epoch.clone());
                    cx.spawn(async move |cx| {
                        cx.background_executor().timer(std::time::Duration::from_millis(3500)).await;
                        if epoch.get() == mine && state.get().is_some() {
                            state.set(None);
                            cx.update(|cx| cx.refresh_windows());
                        }
                    })
                    .detach();
                }),
        )
    }

    fn render_nav(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx).clone();
        let compact = is_compact(window);
        // One plate glides under the open section (on a spring, with a
        // little give), instead of the rows swapping fills.
        let target = self.section.index() as f32 * (NAV_ROW + NAV_GAP);
        let plate_y = {
            let mut plate = self.nav_plate.borrow_mut();
            let spring = plate.get_or_insert_with(|| Spring::with(target, 520.0, 0.82));
            let y = spring.step(target, p.reduce_motion);
            if spring.moving() {
                window.request_animation_frame();
                cx.notify();
            }
            y
        };
        let plate = div().flex_none().relative().w_full().h(px(0.0)).child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(plate_y))
                .h(px(NAV_ROW))
                .rounded(px(RADIUS_PILL))
                .bg(p.secondary_container),
        );
        v_flex()
            .id("settings-sections")
            .role(Role::TabList)
            .aria_label("Settings sections")
            // A narrower list on a small window leaves the page its room.
            .w(px(if compact {
                NAV_WIDTH_COMPACT
            } else if f32::from(window.viewport_size().width) < 900.0 {
                184.0
            } else {
                NAV_WIDTH
            }))
            .flex_none()
            .h_full()
            .rounded_l(px(RADIUS_DIALOG))
            .bg(p.shell_bg)
            .px(px(12.0))
            .when(compact, |el| el.pt(px(18.0)))
            .when(!compact, |el| {
                el.child(
                    div()
                        .id("settings-title")
                        .role(Role::Heading)
                        .flex_none()
                        .h(px(TOP_BAR_HEIGHT))
                        .px(px(12.0))
                        .flex()
                        .items_center()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child("Settings"),
                )
            })
            .child(plate)
            .children(Section::ALL.into_iter().enumerate().map(|(ix, section)| {
                let active = section == self.section;
                let focused = self.nav_focus[ix].is_focused(window);
                let row_y = ix as f32 * (NAV_ROW + NAV_GAP);
                let under = (1.0 - (plate_y - row_y).abs() / (NAV_ROW + NAV_GAP)).clamp(0.0, 1.0);
                let fg = select::mix(p.text_muted, p.on_secondary_container, under);
                h_flex()
                    .id(SharedString::from(format!("section-{}", section.title())))
                    .track_focus(&tab_stop(&self.nav_focus[ix], active))
                    .key_context(NAV_CONTEXT)
                    .role(Role::Tab)
                    .aria_selected(active)
                    .aria_label(section.title())
                    .aria_position_in_set(ix + 1)
                    .aria_size_of_set(Section::ALL.len())
                    .relative()
                    .h(px(NAV_ROW))
                    .when(ix > 0, |el| el.mt(px(NAV_GAP)))
                    .px(px(14.0))
                    .gap(px(10.0))
                    .when(compact, |el| el.justify_center().px_0())
                    .rounded(px(RADIUS_PILL))
                    .text_size(px(13.5))
                    .cursor_pointer()
                    .text_color(fg)
                    .when(active, |el| el.font_weight(FontWeight::SEMIBOLD))
                    .when(!active, |el| {
                        el.hover(|style| style.bg(p.element_hover).text_color(p.text))
                    })
                    .when(focused && self.keyboard_nav, |el| focus_ring_rounded(el, &p, RADIUS_PILL))
                    .child(
                        Icon::new(section.icon())
                            .size(px(16.0))
                            .text_color(fg),
                    )
                    .when(!compact, |el| el.child(section.title()))
                    .when(compact, |el| {
                        el.tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(section.title()).build(window, cx)
                        })
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.show(section, true, window, cx)))
                    .on_action(cx.listener(|this, _: &NavPrev, window, cx| this.step_section(-1, false, window, cx)))
                    .on_action(cx.listener(|this, _: &NavNext, window, cx| this.step_section(1, false, window, cx)))
                    .on_action(cx.listener(|this, _: &NavFirst, window, cx| {
                        this.show(Section::ALL[0], true, window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &NavLast, window, cx| {
                        this.show(Section::ALL[Section::ALL.len() - 1], true, window, cx)
                    }))
            }))

    }

    /// An M3 Expressive Connected Button Group: `gap(2px)` between options,
    /// unselected items use `surface_raised` with tight `RADIUS_SEGMENT_INNER`
    /// inner corners (and `RADIUS_PILL` outer corners on first/last), while
    /// the selected option morphs smoothly into a full pill filled with
    /// `accent` and `on_accent`.
    fn segmented(
        &self,
        choice: Choice,
        title: &'static str,
        labels: &[&'static str],
        selected: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx).clone();
        let handles = self.choice_handles(choice).to_vec();
        let count = labels.len();

        // Every segment as wide as the widest label, measured in the face
        // it is drawn in (the chosen one is medium, so measure that).
        let label_font = Font {
            family: p.font_sans.clone(),
            weight: FontWeight::MEDIUM,
            ..Font::default()
        };
        let widest = labels
            .iter()
            .map(|label| {
                let run = TextRun {
                    len: label.len(),
                    font: label_font.clone(),
                    color: p.text,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window
                    .text_system()
                    .shape_line(SharedString::from(*label), px(SEGMENT_TEXT), &[run], None)
                    .width
                    .as_f32()
            })
            .fold(0.0_f32, f32::max);
        let segment = (widest + SEGMENT_PAD_X * 2.0).ceil().max(SEGMENT_MIN_WIDTH);

        let segments = labels.iter().enumerate().map(|(ix, label)| {
            let chosen = ix == selected;
            let handle = &handles[ix];
            let seg_focused = handle.is_focused(window);
            let target_inner = if chosen || count == 1 {
                RADIUS_PILL
            } else {
                RADIUS_SEGMENT_INNER
            };
            let inner_r = {
                let mut marks = self.card_marks.borrow_mut();
                let spring = marks
                    .entry(format!("seg-r-{choice:?}-{ix}"))
                    .or_insert_with(|| Spring::with(target_inner, 380.0, 0.8));
                let r = spring.step(target_inner, p.reduce_motion);
                if spring.moving() {
                    window.request_animation_frame();
                }
                r.clamp(RADIUS_SEGMENT_INNER, RADIUS_PILL)
            };
            if (inner_r - target_inner).abs() > 0.05 {
                cx.notify();
            }
            div()
                .id(SharedString::from(format!("{choice:?}-{ix}")))
                .track_focus(&tab_stop(handle, chosen))
                .key_context(CHOICE_CONTEXT)
                .role(Role::RadioButton)
                .aria_label(*label)
                .aria_toggled(if chosen { accesskit::Toggled::True } else { accesskit::Toggled::False })
                .aria_position_in_set(ix + 1)
                .aria_size_of_set(count)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .w(px(segment))
                .h(px(SEGMENT_HEIGHT))
                .flex_none()
                .map(|el| {
                    if count == 1 {
                        el.rounded(px(RADIUS_PILL))
                    } else if ix == 0 {
                        el.rounded_l(px(RADIUS_PILL)).rounded_r(px(inner_r))
                    } else if ix == count - 1 {
                        el.rounded_l(px(inner_r)).rounded_r(px(RADIUS_PILL))
                    } else {
                        el.rounded(px(inner_r))
                    }
                })
                .bg(if chosen { p.accent } else { p.surface_raised })
                .text_size(px(SEGMENT_TEXT))
                .font_weight(if chosen { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                .text_color(if chosen { p.on_accent } else { p.text_muted })
                .when(!chosen, |el| {
                    let hover_bg = composite_over(p.surface_raised, p.element_hover);
                    let active_bg = composite_over(p.surface_raised, p.element_active);
                    el.cursor_pointer()
                        .hover(move |style| style.bg(hover_bg).text_color(p.text))
                        .active(move |style| style.bg(active_bg).rounded(px(RADIUS_CONTROL)))
                })
                .when(chosen, |el| {
                    el.cursor_pointer()
                        .active(|style| style.opacity(0.86).rounded(px(RADIUS_CONTROL)))
                })
                .when(seg_focused && self.keyboard_nav, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(-3.0))
                            .left(px(-3.0))
                            .right(px(-3.0))
                            .bottom(px(-3.0))
                            .map(|ring| {
                                if count == 1 {
                                    ring.rounded(px(RADIUS_PILL + 3.0))
                                } else if ix == 0 {
                                    ring.rounded_l(px(RADIUS_PILL + 3.0)).rounded_r(px(inner_r + 3.0))
                                } else if ix == count - 1 {
                                    ring.rounded_l(px(inner_r + 3.0)).rounded_r(px(RADIUS_PILL + 3.0))
                                } else {
                                    ring.rounded(px(inner_r + 3.0))
                                }
                            })
                            .border_2()
                            .border_color(p.accent_luminous)
                            .shadow(vec![
                                BoxShadow::new(px(0.0), px(0.0), p.accent_glow)
                                    .blur_radius(px(8.0))
                                    .spread_radius(px(1.0)),
                            ]),
                    )
                })
                .child(*label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose(choice, ix, cx);
                    this.choice_handles(choice)[ix].clone().focus(window, cx);
                }))
                .on_action(cx.listener(move |this, _: &ChoicePrev, window, cx| this.step_choice(choice, -1, window, cx)))
                .on_action(cx.listener(move |this, _: &ChoiceNext, window, cx| this.step_choice(choice, 1, window, cx)))
                .on_action(cx.listener(move |this, _: &ChoiceSelect, window, cx| this.select_focused(choice, window, cx)))
        });

        h_flex()
            .id(SharedString::from(format!("{choice:?}-track")))
            .role(Role::RadioGroup)
            .aria_label(title)
            .relative()
            .flex_none()
            .h(px(SEGMENT_HEIGHT))
            .gap(px(SEGMENT_GAP))
            .children(segments)
            .into_any_element()
    }

    /// One option card of a radio group, with a little window preview.
    #[allow(clippy::too_many_arguments)]
    fn option_card(
        &self,
        choice: Choice,
        ix: usize,
        selected: bool,
        label: &'static str,
        icon: Icons,
        preview: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx).clone();
        let handle = &self.choice_handles(choice)[ix];
        let focused = handle.is_focused(window);
        let count = self.choice_handles(choice).len();
        // The selection grows in on a spring: the edge turns to the accent,
        // the tint and the check fade up, and a soft halo opens around it.
        let t = {
            let mut marks = self.card_marks.borrow_mut();
            let target = if selected { 1.0 } else { 0.0 };
            let spring = marks
                .entry(format!("{choice:?}-{ix}"))
                .or_insert_with(|| Spring::with(target, 420.0, 0.8));
            let t = spring.step(target, p.reduce_motion);
            if spring.moving() {
                window.request_animation_frame();
            }
            t.clamp(0.0, 1.0)
        };
        if t > 0.0 && t < 1.0 {
            cx.notify();
        }
        let lift = vec![
            BoxShadow::new(px(0.0), px(2.0), hsla(0.0, 0.0, 0.0, if p.dark { 0.30 } else { 0.07 })).blur_radius(px(8.0)),
        ];
        v_flex()
            .id(SharedString::from(format!("{choice:?}-{label}")))
            .track_focus(&tab_stop(handle, selected))
            .key_context(CHOICE_CONTEXT)
            .role(Role::RadioButton)
            .aria_label(label)
            .aria_toggled(if selected { accesskit::Toggled::True } else { accesskit::Toggled::False })
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(count)
            .relative()
            .flex_1()
            // Narrower than this, the cards wrap onto another line.
            .min_w(px(118.0))
            .p(px(6.0))
            .gap(px(6.0))
            .rounded(px(14.0))
            .border_1()
            .border_color(crate::select::mix(p.border.opacity(0.6), p.accent_luminous, t))
            .bg(p.accent_wash.opacity(t))
            // A card under the pointer lifts a little; the chosen one is
            // already marked and stays put.
            .when(!selected, |el| el.hover(move |style| style.bg(p.element_hover).shadow(lift.clone())))
            .active(move |style| style.bg(p.element_active).pt(px(7.0)).pb(px(5.0)))
            .cursor_pointer()
            .when(t > 0.01 && !(focused && self.keyboard_nav), |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(-3.0))
                        .left(px(-3.0))
                        .right(px(-3.0))
                        .bottom(px(-3.0))
                        .rounded(px(17.0))
                        .border(px(3.0 * t))
                        .border_color(p.accent_glow.opacity(t)),
                )
            })
            .when(focused && self.keyboard_nav, |el| focus_ring(el, &p))
            .child(
                div()
                    .w_full()
                    .h(px(44.0))
                    .flex_none()
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .border_1()
                    .border_color(p.border.opacity(0.55))
                    .child(preview),
            )
            .child(
                h_flex()
                    .px(px(2.0))
                    .gap(px(6.0))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text)
                    .child(Icon::new(icon).size(px(14.0)).text_color(p.text_muted))
                    .child(label)
                    .when(t > 0.01, |el| {
                        el.child(
                            div()
                                .ml_auto()
                                .opacity(t)
                                .text_color(p.accent)
                                .child(Icon::new(Icons::Check).size(px(14.0 * (0.6 + 0.4 * t)))),
                        )
                    }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose(choice, ix, cx);
                this.choice_handles(choice)[ix].clone().focus(window, cx);
            }))
            .on_action(cx.listener(move |this, _: &ChoicePrev, window, cx| this.step_choice(choice, -1, window, cx)))
            .on_action(cx.listener(move |this, _: &ChoiceNext, window, cx| this.step_choice(choice, 1, window, cx)))
            .on_action(cx.listener(move |this, _: &ChoiceSelect, window, cx| this.select_focused(choice, window, cx)))
            .into_any_element()
    }

    /// Font picker `slot` (body, heading, code), told what is chosen now.
    fn font_select(&self, slot: usize, current: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let (_, _, list, default, _) = FONT_PICKERS[slot];
        let name = fonts::pick(list, current, default);
        let ix = list.iter().position(|(n, _)| *n == name).unwrap_or_default();
        let select = self.font_selects[slot].clone();
        select.update(cx, |select, cx| select.set_current(ix, cx));
        select.into_any_element()
    }

    // -- Appearance ---------------------------------------------------------

    fn appearance_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx).clone();
        let this = cx.entity();
        let s = self.settings.clone();

        let mut scheme_cards = Vec::new();
        for (ix, (dark, label, icon)) in SCHEMES.iter().enumerate() {
            let preview = match dark {
                None => split_miniature(s.accent).into_any_element(),
                Some(dark) => miniature(*dark, s.accent).into_any_element(),
            };
            scheme_cards.push(self.option_card(Choice::Scheme, ix, s.dark == *dark, label, *icon, preview, window, cx));
        }
        let schemes = h_flex()
            .id("scheme-choices")
            .flex_wrap()
            .role(Role::RadioGroup)
            .aria_label("Color scheme")
            .gap(px(10.0))
            .children(scheme_cards);
        let scheme_help = match (s.dark, self.system_dark) {
            (None, true) => "Following your desktop, which is dark now.",
            (None, false) => "Following your desktop, which is light now.",
            (Some(_), _) => "Ctrl+Shift+L switches between light and dark.",
        };

        let accents = h_flex()
            .id("accent-choices")
            .flex_wrap()
            .role(Role::RadioGroup)
            .aria_label("Accent color")
            .gap(px(6.0))
            .children(AccentPreset::ALL.into_iter().enumerate().map(|(ix, preset)| {
                let selected = preset == s.accent;
                let handle = &self.accent_focus[ix];
                let focused = handle.is_focused(window);
                let color = preset.color(p.dark);
                div()
                    .id(SharedString::from(format!("accent-{}", preset.label())))
                    .track_focus(&tab_stop(handle, selected))
                    .key_context(CHOICE_CONTEXT)
                    .role(Role::RadioButton)
                    .aria_label(preset.label())
                    .aria_toggled(if selected { accesskit::Toggled::True } else { accesskit::Toggled::False })
                    .aria_position_in_set(ix + 1)
                    .aria_size_of_set(AccentPreset::ALL.len())
                    .group(SharedString::from(format!("accent-{ix}")))
                    .relative()
                    .size(px(34.0))
                    .flex_none()
                    .rounded_full()
                    .border_2()
                    .border_color(if selected { color } else { gpui_kit::transparent_black() })
                    .when(selected, |el| {
                        el.bg(color.opacity(if p.dark { 0.16 } else { 0.10 })).shadow(vec![
                            BoxShadow::new(px(0.0), px(0.0), color.opacity(if p.dark { 0.45 } else { 0.28 }))
                                .blur_radius(px(10.0))
                                .spread_radius(px(1.0)),
                        ])
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(focused && self.keyboard_nav, |el| focus_ring_rounded(el, &p, RADIUS_PILL))
                    // As macOS draws accent swatches: a disc with a hairline
                    // edge a shade darker than itself, that swells a little
                    // under the pointer, and a contrasting dot when chosen.
                    .child(
                        div()
                            .size(px(22.0))
                            .rounded_full()
                            .bg(color)
                            .border_1()
                            .border_color(hsla(0.0, 0.0, 0.0, if p.dark { 0.25 } else { 0.14 }))
                            .when(!selected, |el| {
                                el.group_hover(SharedString::from(format!("accent-{ix}")), |style| {
                                    style.size(px(24.0))
                                })
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected, |el| {
                                el.child(
                                    div()
                                        .size(px(7.0))
                                        .rounded_full()
                                        .bg(p.on_accent)
                                        .shadow(vec![BoxShadow::new(px(0.0), px(0.5), hsla(0.0, 0.0, 0.0, 0.25))
                                            .blur_radius(px(1.0))]),
                                )
                            }),
                    )
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(preset.label()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose(Choice::Accent, ix, cx);
                        this.accent_focus[ix].clone().focus(window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &ChoicePrev, window, cx| {
                        this.step_choice(Choice::Accent, -1, window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ChoiceNext, window, cx| {
                        this.step_choice(Choice::Accent, 1, window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ChoiceSelect, window, cx| {
                        this.select_focused(Choice::Accent, window, cx)
                    }))
            }));

        let mut layout_cards = Vec::new();
        for (ix, (layout, label, _, icon)) in LAYOUTS.iter().enumerate() {
            let preview = layout_miniature(*layout, p.dark, s.accent).into_any_element();
            layout_cards.push(self.option_card(Choice::Layout, ix, s.layout == *layout, label, *icon, preview, window, cx));
        }
        let layouts = h_flex()
            .id("layout-choices")
            .flex_wrap()
            .role(Role::RadioGroup)
            .aria_label("Layout")
            .gap(px(10.0))
            .children(layout_cards);
        let layout_help = LAYOUTS
            .iter()
            .find(|(layout, ..)| *layout == s.layout)
            .map(|(_, _, help, _)| *help)
            .unwrap_or_default();

        let ui_size_ix = nearest_choice(&UI_SIZES, s.ui_font_size);
        let ui_size = self.segmented(Choice::InterfaceSize, "Interface size", &UI_SIZES.map(|(_, l)| l), ui_size_ix, window, cx);

        let motion_ix = MOTION.iter().position(|(v, _)| *v == s.reduce_motion).unwrap_or(0);
        let motion = self.segmented(Choice::Motion, "Motion", &MOTION.map(|(_, l)| l), motion_ix, window, cx);
        let motion_help = match (s.reduce_motion, self.system_reduced_motion) {
            (None, true) => "Following your desktop, which asks for less motion.",
            (None, false) => "Following your desktop, which allows motion.",
            (Some(true), _) => "Transitions skip straight to their end.",
            (Some(false), _) => "Transitions play even if the desktop asks for less.",
        };

        vec![
            self.card(
                0,
                "Theme",
                vec![
                    stacked_row("Color scheme", scheme_help, schemes, &p).into_any_element(),
                    row("Accent color", "Links, selection, quotes and highlights.", accents, &p)
                        .into_any_element(),
                ],
                &p,
            )
            .into_any_element(),
            self.card(
                1,
                "Window",
                vec![
                    stacked_row("Layout", layout_help, layouts, &p).into_any_element(),
                    row("Interface size", "Menus, buttons and dialogs. Documents have their own size under Reading.", ui_size, &p)
                        .into_any_element(),
                    row("Motion", motion_help, motion, &p).into_any_element(),
                ],
                &p,
            )
            .into_any_element(),
            self.restore_button(cx, &p, 2, "appearance", s.appearance_is_default(), {
                let this = this.clone();
                move |cx| Self::edit(&this, cx, Settings::reset_appearance)
            })
            .into_any_element(),
        ]
    }

    // -- Reading ------------------------------------------------------------

    fn reading_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx).clone();
        let this = cx.entity();
        let s = self.settings.clone();

        let size_ix = nearest_size_ix(&MD_FONT_SIZES, s.md_font_size);
        let text_size = self.text_stepper.clone();
        text_size.update(cx, |stepper, cx| stepper.set_current(size_ix, cx));

        let width_ix = nearest_choice(&CONTENT_WIDTHS, s.content_width);
        let width = self.segmented(Choice::ReadingWidth, "Reading width", &CONTENT_WIDTHS.map(|(_, l)| l), width_ix, window, cx);

        let math = Switch::new("render-math")
            .checked(s.math_enabled)
            .color(p.accent)
            .accessibility_label("Render math")
            .on_click({
                let this = this.clone();
                move |on: &bool, _, cx| {
                    let on = *on;
                    Self::edit(&this, cx, |settings| settings.math_enabled = on)
                }
            });

        let remote_images = Switch::new("remote-images")
            .checked(s.remote_images)
            .color(p.accent)
            .accessibility_label("Load pictures from the web")
            .on_click({
                let this = this.clone();
                move |on: &bool, _, cx| {
                    let on = *on;
                    Self::edit(&this, cx, |settings| settings.remote_images = on)
                }
            });

        vec![
            self.card(0, "Preview", vec![sample(&p).into_any_element()], &p).into_any_element(),
            self.card(
                1,
                "Text",
                vec![
                    row("Text size", "Also Ctrl+= and Ctrl+- anywhere. Code follows, two pixels smaller.", text_size, &p)
                        .into_any_element(),
                    row("Reading width", "The text column, in both modes.", width, &p).into_any_element(),
                    row(
                        "Body font",
                        "Paragraphs, lists, quotes and tables.",
                        self.font_select(0, s.body_font.as_deref(), cx),
                        &p,
                    )
                    .into_any_element(),
                    row(
                        "Heading font",
                        "Titles and section headings.",
                        self.font_select(1, s.heading_font.as_deref(), cx),
                        &p,
                    )
                    .into_any_element(),
                ],
                &p,
            )
            .into_any_element(),
            self.card(
                2,
                "Code, math and pictures",
                vec![
                    row(
                        "Code font",
                        "Code blocks and inline code.",
                        self.font_select(2, s.code_font.as_deref(), cx),
                        &p,
                    )
                    .into_any_element(),
                    row("Render math", "Typeset LaTeX formulas. Off shows their source as code.", math, &p)
                        .into_any_element(),
                    row(
                        "Pictures from the web",
                        "Badges and images a document links to online. Off, opening a file contacts no server.",
                        remote_images,
                        &p,
                    )
                    .into_any_element(),
                ],
                &p,
            )
            .into_any_element(),
            self.restore_button(cx, &p, 3, "reading", s.reading_is_default(), {
                let this = this.clone();
                move |cx| Self::edit(&this, cx, Settings::reset_reading)
            })
            .into_any_element(),
        ]
    }

    // -- Writing ------------------------------------------------------------

    fn writing_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx).clone();
        let this = cx.entity();
        let s = self.settings.clone();
        let languages = spell_languages();
        let language = s.spell_language();
        let current = languages.iter().find(|l| l.code == language).cloned();
        let has_grammar = current.as_ref().is_some_and(|l| l.grammar);

        let grammar_disabled = !s.spellcheck || !has_grammar;
        let enabled = Switch::new("spellcheck")
            .checked(s.spellcheck)
            .color(p.accent)
            .accessibility_label("Check spelling while editing")
            .on_click({
                let this = this.clone();
                move |on: &bool, _, cx| {
                    let on = *on;
                    Self::edit(&this, cx, |settings| settings.spellcheck = on)
                }
            });
        let grammar = Switch::new("grammar-check")
            .checked(s.spellcheck && s.grammar_check && has_grammar)
            .disabled(grammar_disabled)
            .color(if grammar_disabled { p.text_faint } else { p.accent })
            .accessibility_label("Check grammar and style")
            .on_click({
                let this = this.clone();
                move |on: &bool, _, cx| {
                    let on = *on;
                    Self::edit(&this, cx, |settings| settings.grammar_check = on)
                }
            });

        let current_ix = match s.spell_language.as_deref() {
            None => 0,
            Some(code) => languages.iter().position(|l| l.code == code).map(|ix| ix + 1).unwrap_or(0),
        };
        let language_select = self.language_select.clone();
        language_select.update(cx, |select, cx| select.set_current(current_ix, cx));

        let words = markview_markdown::spell::dictionary::all();
        let dictionary: AnyElement = if words.is_empty() {
            div()
                .px(px(16.0))
                .py(px(14.0))
                .text_size(px(12.5))
                .text_color(p.text_muted)
                .child("No words yet. Right-click a flagged word while editing and choose Add to dictionary.")
                .into_any_element()
        } else {
            let this_clear = this.clone();
            v_flex()
                .px(px(16.0))
                .py(px(12.0))
                .gap(px(10.0))
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(words.iter().enumerate().map(|(ix, word)| {
                            let this = this.clone();
                            let remove = word.clone();
                            h_flex()
                                .id(SharedString::from(format!("dict-word-{ix}")))
                                .pl(px(10.0))
                                .pr(px(2.0))
                                .h(px(26.0))
                                .gap(px(2.0))
                                .rounded(px(13.0))
                                .bg(p.accent_wash)
                                .text_size(px(12.5))
                                .text_color(p.text)
                                .child(word.clone())
                                .child(
                                    Button::new(SharedString::from(format!("dict-remove-{ix}")))
                                        .icon(Icon::new(Icons::X))
                                        .ghost()
                                        .xsmall()
                                        .accessibility_label(format!("Remove {word} from the dictionary"))
                                        .on_click(move |_, _, cx| {
                                            markview_markdown::editor::spell::remove_from_dictionary(&remove, cx);
                                            this.update(cx, |_, cx| cx.notify());
                                        }),
                                )
                        })),
                )
                .child(
                    h_flex().justify_end().child(
                        Button::new("dict-clear")
                            .label("Remove all")
                            .outline()
                            .small()
                            .on_click(move |_, _, cx| {
                                markview_markdown::editor::spell::clear_dictionary(cx);
                                this_clear.update(cx, |_, cx| cx.notify());
                            }),
                    ),
                )
                .into_any_element()
        };

        let grammar_help = if has_grammar {
            "Grammar, punctuation and word choice, underlined in blue."
        } else {
            "Only English has a grammar checker. This language is checked for spelling."
        };
        vec![
            self.card(
                0,
                "Spelling and grammar",
                vec![
                    row(
                        "Check spelling",
                        "Underline misspelled words in red while editing. Right-click one for suggestions.",
                        enabled,
                        &p,
                    )
                    .into_any_element(),
                    h_flex()
                        .flex_wrap()
                        .px(px(18.0))
                        .py(px(10.0))
                        .min_h(px(52.0))
                        .gap_x(px(20.0))
                        .gap_y(px(10.0))
                        .child(
                            label("Check grammar", grammar_help, &p)
                                .when(grammar_disabled, |el| el.opacity(0.55))
                                .flex_1()
                                .min_w(px(180.0)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .when(grammar_disabled, |el| el.opacity(0.45))
                                .child(grammar),
                        )
                        .into_any_element(),
                    row(
                        "Language",
                        "English uses the built-in checker. For other languages, install the system's Hunspell dictionary, such as hunspell-fr.",
                        language_select,
                        &p,
                    )
                    .into_any_element(),
                ],
                &p,
            )
            .into_any_element(),
            self.card(1, "Personal dictionary", vec![dictionary], &p).into_any_element(),
            self.restore_button(cx, &p, 2, "writing", s.writing_is_default(), {
                let this = this.clone();
                move |cx| Self::edit(&this, cx, Settings::reset_writing)
            })
            .into_any_element(),
        ]
    }

    // -- Keyboard and About -------------------------------------------------

    fn keyboard_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx).clone();
        let query = self.shortcut_query.trim().to_lowercase();
        let has_query = !query.is_empty();
        let total: usize = SHORTCUTS.iter().map(|(_, rows)| rows.len()).sum();

        let filtered: Vec<(&'static str, Vec<(&'static str, &'static str)>)> = SHORTCUTS
            .iter()
            .filter_map(|(group, rows)| {
                let matches: Vec<(&'static str, &'static str)> = rows
                    .iter()
                    .copied()
                    .filter(|(label, keys)| {
                        !has_query
                            || label.to_lowercase().contains(&query)
                            || keys.to_lowercase().contains(&query)
                            || group.to_lowercase().contains(&query)
                    })
                    .collect();
                (!matches.is_empty()).then_some((*group, matches))
            })
            .collect();
        let matched: usize = filtered.iter().map(|(_, rows)| rows.len()).sum();

        let filter_input = self.shortcut_input.clone();
        let search_bar = h_flex()
            .id("shortcut-filter-bar")
            .h(px(40.0))
            .px(px(14.0))
            .gap(px(8.0))
            .items_center()
            .rounded(px(RADIUS_PILL))
            .bg(p.surface_card)
            .border_1()
            .border_color(if has_query {
                p.accent_luminous.opacity(0.48)
            } else {
                p.border.opacity(0.75)
            })
            .when(p.dark && !has_query, |el| {
                el.border_t_1().border_color(specular_rim(&p))
            })
            .child(
                Icon::new(Icons::Search)
                    .size(px(15.0))
                    .text_color(if has_query { p.accent } else { p.text_muted }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        Input::new(&self.shortcut_input)
                            .id("shortcut-filter")
                            .appearance(false),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(RADIUS_PILL))
                    .bg(if has_query { p.accent_wash } else { p.surface_raised })
                    .font_family(p.font_mono.clone())
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if has_query { p.accent } else { p.text_muted })
                    .child(format!("{matched} of {total}")),
            )
            .when(has_query, |el| {
                let clear_input = filter_input.clone();
                el.child(
                    Button::new("shortcut-filter-clear")
                        .icon(Icon::new(Icons::X))
                        .ghost()
                        .xsmall()
                        .accessibility_label("Clear shortcut filter")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            clear_input.update(cx, |input, cx| input.set_value("", window, cx));
                            this.shortcut_query.clear();
                            cx.notify();
                        })),
                )
            });

        let mut elements: Vec<AnyElement> = vec![search_bar.into_any_element()];

        if filtered.is_empty() {
            let clear_empty = self.shortcut_input.clone();
            let raw_query = self.shortcut_query.trim().to_string();
            elements.push(
                v_flex()
                    .id("shortcut-empty")
                    .items_center()
                    .justify_center()
                    .py(px(40.0))
                    .px(px(24.0))
                    .gap(px(10.0))
                    .rounded(px(STACK_OUTER_RADIUS))
                    .bg(p.surface_card)
                    .when(p.dark, |el| el.border_t_1().border_color(specular_rim(&p)))
                    .child(
                        div()
                            .size(px(40.0))
                            .rounded_full()
                            .bg(p.surface_raised)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(Icons::Search).size(px(18.0)).text_color(p.text_faint)),
                    )
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child("No shortcuts match"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(p.text_muted)
                            .child(format!("Nothing matched “{raw_query}”. Try a key like ctrl or a command name.")),
                    )
                    .child(
                        Button::new("shortcut-empty-clear")
                            .label("Clear filter")
                            .outline()
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                clear_empty.update(cx, |input, cx| input.set_value("", window, cx));
                                this.shortcut_query.clear();
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
            return elements;
        }

        for (ix, (group, rows)) in filtered.into_iter().enumerate() {
            let row_elements = rows
                .into_iter()
                .map(|(label, keys)| {
                    h_flex()
                        .px(px(18.0))
                        .h(px(40.0))
                        .gap(px(12.0))
                        .child(div().flex_1().text_size(px(13.0)).text_color(p.text).child(label))
                        .child(
                            h_flex().flex_none().items_center().gap(px(4.0)).children(
                                keys.split(' ').filter_map(|k| Keystroke::parse(k).ok()).map(|ks| keycap(&ks, &p)),
                            ),
                        )
                        .into_any_element()
                })
                .collect();
            elements.push(self.card(ix, group, row_elements, &p).into_any_element());
        }
        elements
    }

    fn about_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx).clone();
        let raw_path = settings_file().map(|path| path.display().to_string());
        let config = settings_file()
            .map(|path| match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(PathBuf::from)) {
                Some(rest) => format!("~/{}", rest.display()),
                None => path.display().to_string(),
            })
            .unwrap_or_else(|| "Not available".into());
        let copied = self.path_copied.get();
        let line = |label: &'static str, value: String| {
            h_flex()
                .px(px(18.0))
                .min_h(px(44.0))
                .py(px(8.0))
                .gap(px(16.0))
                .child(div().w(px(120.0)).flex_none().text_size(px(13.0)).text_color(p.text_muted).child(label))
                .child(div().flex_1().min_w_0().text_size(px(13.0)).text_color(p.text).child(value))
                .into_any_element()
        };

        let copy_row = h_flex()
            .px(px(18.0))
            .min_h(px(44.0))
            .py(px(8.0))
            .gap(px(12.0))
            .items_center()
            .child(div().w(px(120.0)).flex_none().text_size(px(13.0)).text_color(p.text_muted).child("Settings file"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(p.font_mono.clone())
                    .text_size(px(12.0))
                    .text_color(p.text)
                    .child(config),
            )
            .when_some(raw_path, |el, path_to_copy| {
                let path_copied = self.path_copied.clone();
                let copy_epoch = self.copy_epoch.clone();
                el.child(
                    h_flex()
                        .id("about-copy-path")
                        .role(Role::Button)
                        .aria_label("Copy settings file path")
                        .flex_none()
                        .h(px(26.0))
                        .px(px(10.0))
                        .gap(px(5.0))
                        .items_center()
                        .rounded(px(RADIUS_PILL))
                        .bg(if copied {
                            p.success.opacity(if p.dark { 0.20 } else { 0.12 })
                        } else {
                            p.surface_raised
                        })
                        .border_1()
                        .border_color(if copied {
                            p.success.opacity(0.45)
                        } else {
                            p.border.opacity(0.75)
                        })
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if copied { p.success } else { p.text_muted })
                        .cursor_pointer()
                        .when(!copied, |el| {
                            let hover_bg = composite_over(p.surface_raised, p.element_hover);
                            el.hover(move |style| style.bg(hover_bg).text_color(p.text))
                        })
                        .child(Icon::new(if copied { Icons::Check } else { Icons::Copy }).size(px(12.5)))
                        .child(if copied { "Copied" } else { "Copy path" })
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path_to_copy.clone()));
                            window.push_notification(markview_markdown::toast::done("Settings path copied"), cx);
                            path_copied.set(true);
                            let mine = copy_epoch.get() + 1;
                            copy_epoch.set(mine);
                            window.refresh();
                            let (path_copied, copy_epoch) = (path_copied.clone(), copy_epoch.clone());
                            cx.spawn(async move |cx| {
                                cx.background_executor().timer(std::time::Duration::from_millis(2000)).await;
                                if copy_epoch.get() == mine {
                                    path_copied.set(false);
                                    cx.update(|cx| cx.refresh_windows());
                                }
                            })
                            .detach();
                        }),
                )
            })
            .into_any_element();

        let spec_chip = |label: &'static str, value: &'static str| {
            h_flex()
                .gap(px(5.0))
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(RADIUS_PILL))
                .bg(p.surface_card.opacity(if p.dark { 0.72 } else { 0.85 }))
                .border_1()
                .border_color(p.border.opacity(0.65))
                .text_size(px(11.5))
                .child(div().text_color(p.text_faint).child(label))
                .child(div().font_weight(FontWeight::MEDIUM).text_color(p.text).child(value))
        };

        let hero_card = v_flex()
            .id("about-hero")
            .relative()
            .p(px(22.0))
            .gap(px(16.0))
            .rounded(px(STACK_OUTER_RADIUS))
            .overflow_hidden()
            .bg(gpui_kit::linear_gradient(
                135.0,
                gpui_kit::linear_color_stop(p.accent_wash, 0.0),
                gpui_kit::linear_color_stop(p.surface_card, 1.0),
            ))
            .border_1()
            .border_color(if p.dark {
                specular_rim(&p)
            } else {
                p.accent_luminous.opacity(0.22)
            })
            .child(
                h_flex()
                    .gap(px(16.0))
                    .items_center()
                    .child(
                        div()
                            .size(px(54.0))
                            .flex_none()
                            .rounded(px(15.0))
                            .bg(gpui_kit::linear_gradient(
                                135.0,
                                gpui_kit::linear_color_stop(p.accent_wash, 0.0),
                                gpui_kit::linear_color_stop(p.accent_glow, 1.0),
                            ))
                            .border_1()
                            .border_color(p.accent_luminous.opacity(0.36))
                            .shadow(vec![
                                BoxShadow::new(px(0.0), px(4.0), p.accent_luminous.opacity(0.24))
                                    .blur_radius(px(16.0))
                                    .spread_radius(px(-2.0)),
                                BoxShadow::new(px(0.0), px(1.0), p.accent.opacity(0.16))
                                    .blur_radius(px(3.0)),
                            ])
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(Icons::BookOpenText).size(px(26.0)).text_color(p.accent)),
                    )
                    .child(
                        v_flex()
                            .gap(px(5.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(20.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child("markview"),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(RADIUS_PILL))
                                            .bg(p.accent.opacity(if p.dark { 0.22 } else { 0.14 }))
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.accent)
                                            .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .text_color(p.text_muted)
                                    .child("A quiet, native Markdown workspace — read cleanly, edit in place."),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(spec_chip("Engine", "Rust"))
                    .child(spec_chip("Renderer", "GPUI + gpui-kit"))
                    .child(spec_chip(
                        "Platform",
                        match std::env::consts::OS {
                            "linux" => "Linux",
                            "macos" => "macOS",
                            "windows" => "Windows",
                            other => other,
                        },
                    )),
            );

        vec![
            hero_card.into_any_element(),
            self.card(
                0,
                "Details",
                vec![
                    copy_row,
                    line("License", "MIT".into()),
                    line("Fonts", "Geist and the reading fonts, under the SIL Open Font License.".into()),
                    line("Built with", "GPUI and gpui-kit.".into()),
                ],
                &p,
            )
            .into_any_element(),
        ]
    }
}

impl scrollbar::ScrollRailHost for SettingsDialog {
    fn rail_bar(&mut self) -> &mut ScrollbarState {
        &mut self.rail
    }

    fn rail_scroll(&self) -> Option<ScrollHandle> {
        Some(self.scroll.clone())
    }
}

impl Render for SettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx).clone();
        if self.focus_pending {
            self.focus_pending = false;
            let nav = self.nav_focus[self.section.index()].clone();
            window.on_next_frame(move |window, cx| nav.focus(window, cx));
        }
        self.follow_focus(window, cx);
        self.rail.note_scroll(&self.scroll);

        let section = self.section;
        let mut body = match section {
            Section::Appearance => self.appearance_page(window, cx),
            Section::Reading => self.reading_page(window, cx),
            Section::Writing => self.writing_page(cx),
            Section::Keyboard => self.keyboard_page(cx),
            Section::About => self.about_page(cx),
        };
        // Pages with nothing to focus let the keyboard scroll them instead.
        let scroll_stop = matches!(section, Section::Keyboard | Section::About);

        let frame = self.page_motion.sample(motion::enter(0), p.reduce_motion);
        if frame.is_animating() {
            window.request_animation_frame();
            cx.notify();
        }

        let header_top = self.header_top.clone();
        let header = v_flex()
            .relative()
            .gap(px(4.0))
            .child(
                div()
                    .id("settings-page-title")
                    .role(Role::Heading)
                    .text_size(px(19.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(section.title()),
            )
            .child(div().text_size(px(13.0)).text_color(p.text_muted).child(section.description()))
            .child(canvas(move |bounds, _, _| header_top.set(bounds.top()), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
        let mut children = vec![header.into_any_element()];
        children.append(&mut body);

        let content = v_flex()
            .id("settings-page")
            .track_focus(&tab_stop(&self.content_focus, scroll_stop))
            .when(scroll_stop, |el| el.key_context(SCROLL_CONTEXT))
            .role(Role::TabPanel)
            .aria_label(section.title())
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(px(if is_compact(window) { 14.0 } else { 28.0 }))
            .pt(px(PAGE_PAD_TOP))
            .pb(px(28.0))
            .gap(px(16.0))
            .children(children)
            .on_action(cx.listener(|this, _: &ScrollUp, _, cx| this.scroll_by(-SCROLL_STEP, cx)))
            .on_action(cx.listener(|this, _: &ScrollDown, _, cx| this.scroll_by(SCROLL_STEP, cx)))
            .on_action(cx.listener(|this, _: &ScrollPageUp, _, cx| this.scroll_by(-360.0, cx)))
            .on_action(cx.listener(|this, _: &ScrollPageDown, _, cx| this.scroll_by(360.0, cx)))
            .on_action(cx.listener(|this, _: &ScrollTop, _, cx| this.scroll_by(-1.0e6, cx)))
            .on_action(cx.listener(|this, _: &ScrollBottom, _, cx| this.scroll_by(1.0e6, cx)));
        let content_focused = scroll_stop && self.keyboard_nav && self.content_focus.is_focused(window);
        let height = dialog_size(window).1;

        let close_button = div()
            .absolute()
            .top(px(12.0))
            .right(px(12.0))
            .child(
                Button::new("settings-close")
                    .icon(Icon::new(Icons::X))
                    .ghost()
                    .small()
                    .accessibility_label("Close settings")
                    .tooltip("Close (Esc)")
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            );

        // Clicks inside the dialog hide focus rings; a press of Tab, an
        // arrow key and the like brings them back (see `_keystrokes`). A click that leaves focus
        // on a gpui-kit control (which draws its own ring) hands focus to
        // the page, so nothing stays ringed after the pointer.
        let mine: Vec<FocusHandle> = self
            .nav_focus
            .iter()
            .chain(&self.scheme_focus)
            .chain(&self.accent_focus)
            .chain(&self.layout_focus)
            .chain(&self.size_focus)
            .chain(&self.motion_focus)
            .chain(&self.width_focus)
            .cloned()
            .chain(self.font_selects.iter().map(|s| s.read(cx).focus_handle().clone()))
            .chain([
                self.language_select.read(cx).focus_handle().clone(),
                self.text_stepper.read(cx).focus_handle().clone(),
                self.shortcut_input.read(cx).focus_handle(cx),
            ])
            .collect();
        let root = self.root_focus.clone();
        // Focus goes back to the section's entry, so Tab carries on from there.
        let page = self.nav_focus[self.section.index()].clone();

        h_flex()
            .id("settings-dialog")
            .track_focus(&self.root_focus)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &NextSection, window, cx| this.step_section(1, true, window, cx)))
            .on_action(cx.listener(|this, _: &PrevSection, window, cx| this.step_section(-1, true, window, cx)))
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if this.keyboard_nav {
                    this.keyboard_nav = false;
                    cx.notify();
                }
            }))
            .capture_any_mouse_up(move |_, window, cx| {
                let (mine, root, page) = (mine.clone(), root.clone(), page.clone());
                window.defer(cx, move |window, cx| {
                    if root.contains_focused(window, cx) && !mine.iter().any(|h| h.is_focused(window)) {
                        page.focus(window, cx);
                    }
                });
            })
            .relative()
            .h(px(height))
            .w_full()
            .items_start()
            .rounded(px(RADIUS_DIALOG))
            .bg(p.bg)
            .border_1()
            .border_color(p.border.opacity(0.75))
            .shadow(vec![
                BoxShadow::new(px(0.0), px(20.0), hsla(0.0, 0.0, 0.0, if p.dark { 0.45 } else { 0.16 }))
                    .blur_radius(px(48.0))
                    .spread_radius(px(-8.0)),
                BoxShadow::new(px(0.0), px(4.0), hsla(0.0, 0.0, 0.0, if p.dark { 0.28 } else { 0.08 }))
                    .blur_radius(px(12.0)),
            ])
            .overflow_hidden()
            .when(p.dark, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(RADIUS_DIALOG))
                        .right(px(RADIUS_DIALOG))
                        .h(px(1.0))
                        .bg(specular_rim(&p)),
                )
            })
            .child(self.render_nav(window, cx))
            .child(
                div()
                    .id("settings-page-area")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .rounded_r(px(RADIUS_DIALOG))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if this.rail.set_list_hovered(*hovered) {
                            cx.notify();
                        }
                    }))
                    .child(motion::apply_settle(div().size_full(), frame).child(content))
                    .when(content_focused, |el| {
                        el.child(
                            div()
                                .absolute()
                                .inset(px(3.0))
                                .rounded(px(8.0))
                                .border_2()
                                .border_color(p.accent),
                        )
                    })
                    .child(close_button)
                    .children(scrollbar::rail(self, "settings-scrollbar", &p, cx)),
            )
    }
}

/// The part of the window a dialog can use: the viewport less the shadow
/// margin a client-drawn frame (GNOME on Wayland, say) keeps around it.
/// gpui-kit lays its dialogs out in this area, so the sizes here must too.
fn window_area(window: &Window) -> Size<f32> {
    let pad = gpui_kit::component::window_paddings(window);
    let view = window.viewport_size();
    size(
        f32::from(view.width - pad.left - pad.right),
        f32::from(view.height - pad.top - pad.bottom),
    )
}

/// The dialog's outer size for this window: the preferred size, or all but
/// a thin margin of a smaller window. Never past gpui-kit's own limit, or
/// gpui-kit would scroll the whole dialog (title bar, section list and all)
/// inside its surface instead of letting the page scroll.
fn dialog_size(window: &Window) -> (f32, f32) {
    let area = window_area(window);
    let width = DIALOG_WIDTH.min(area.width - DIALOG_MARGIN * 2.0);
    let height = DIALOG_HEIGHT
        .min(area.height - DIALOG_MARGIN * 2.0)
        .max(DIALOG_MIN_HEIGHT)
        .min(area.height - KIT_MARGIN * 2.0);
    (width.max(0.0), height.max(0.0))
}

/// A dialog too narrow for the labelled section list.
fn is_compact(window: &Window) -> bool {
    dialog_size(window).0 < COMPACT_BELOW
}

// -- Rows and controls -----------------------------------------------------

/// A handle set up as a tab stop or not for this frame. With a tracked
/// handle, GPUI takes the tab order from the handle, not the element; a radio
/// group keeps only its chosen option in the order (arrows move within it).
fn tab_stop(handle: &FocusHandle, stop: bool) -> FocusHandle {
    handle.clone().tab_index(0).tab_stop(stop)
}

/// The visible focus indicator for the controls drawn here: a 2 px ring in
/// the accent, just outside the element, as gpui-kit's own controls show.
fn focus_ring<E: Styled + ParentElement>(element: E, p: &Palette) -> E {
    focus_ring_rounded(element, p, RADIUS_CONTROL + 3.0)
}

fn focus_ring_rounded<E: Styled + ParentElement>(element: E, p: &Palette, radius: f32) -> E {
    element.child(
        div()
            .absolute()
            .top(px(-3.0))
            .left(px(-3.0))
            .right(px(-3.0))
            .bottom(px(-3.0))
            .rounded(px(radius))
            .border_2()
            .border_color(p.accent_luminous)
            .shadow(vec![
                BoxShadow::new(px(0.0), px(0.0), p.accent_glow)
                    .blur_radius(px(8.0))
                    .spread_radius(px(1.0)),
            ]),
    )
}

/// Alpha-composite a translucent wash over an opaque base fill.
fn composite_over(base: Hsla, top: Hsla) -> Hsla {
    let b = Rgba::from(base);
    let t = Rgba::from(top);
    let a = t.a;
    Rgba {
        r: b.r * (1.0 - a) + t.r * a,
        g: b.g * (1.0 - a) + t.g * a,
        b: b.b * (1.0 - a) + t.b * a,
        a: 1.0,
    }
    .into()
}

/// A setting: title and help on the left, the control on the right.
fn row(title: &'static str, help: &'static str, control: impl IntoElement, p: &Palette) -> impl IntoElement {
    // On a narrow page the control wraps under its title instead of
    // squeezing it.
    h_flex()
        .flex_wrap()
        .px(px(18.0))
        .py(px(10.0))
        .min_h(px(52.0))
        .gap_x(px(20.0))
        .gap_y(px(10.0))
        .child(label(title, help, p).flex_1().min_w(px(180.0)))
        .child(div().flex_none().child(control))
}

/// A setting whose control needs the full width, below its title.
fn stacked_row(title: &'static str, help: &'static str, control: impl IntoElement, p: &Palette) -> impl IntoElement {
    v_flex()
        .px(px(18.0))
        .pt(px(10.0))
        .pb(px(12.0))
        .gap(px(8.0))
        .child(label(title, help, p))
        .child(control)
}

fn label(title: &'static str, help: &'static str, p: &Palette) -> Div {
    v_flex()
        .gap(px(3.0))
        .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(title))
        .child(div().text_size(px(12.5)).line_height(px(17.5)).text_color(p.text_muted).child(help))
}

/// A font setting: the picker's id and name, the fonts offered, the
/// default, and the settings field it writes (`None` for the default).
type FontPicker = (
    &'static str,
    &'static str,
    &'static [(&'static str, fonts::Kind)],
    &'static str,
    fn(&mut Settings) -> &mut Option<String>,
);

const FONT_PICKERS: [FontPicker; 3] = [
    ("body-font", "Body font", &fonts::BODY_FONTS, fonts::DEFAULT_BODY_FONT, |s| &mut s.body_font),
    ("heading-font", "Heading font", &fonts::HEADING_FONTS, fonts::DEFAULT_HEADING_FONT, |s| &mut s.heading_font),
    ("code-font", "Code font", &fonts::CODE_FONTS, fonts::DEFAULT_CODE_FONT, |s| &mut s.code_font),
];

/// A font list as the picker shows it: each face named in itself, grouped
/// by kind, the default tagged.
fn font_choices(list: &'static [(&'static str, fonts::Kind)], default: &'static str) -> Vec<select::Choice> {
    list.iter()
        .map(|(name, kind)| select::Choice {
            name: SharedString::from(*name),
            group: Some(SharedString::from(kind.label())),
            family: Some(SharedString::from(*name)),
            tag: (*name == default).then(|| SharedString::from("Default")),
        })
        .collect()
}

/// Spellcheck languages as the picker shows them: system default first,
/// followed by grammar-capable English and any installed Hunspell dictionaries.
fn language_choices(languages: &[markview_markdown::spell::Language], system: &str) -> Vec<select::Choice> {
    let system_name = languages
        .iter()
        .find(|l| l.code == system)
        .map(|l| l.name.clone())
        .unwrap_or_else(|| system.to_string());
    let mut choices = Vec::with_capacity(languages.len() + 1);
    choices.push(select::Choice {
        name: SharedString::from(format!("Same as the system ({system_name})")),
        group: None,
        family: None,
        tag: None,
    });
    for lang in languages {
        choices.push(select::Choice {
            name: SharedString::from(lang.name.clone()),
            group: Some(SharedString::from(if lang.grammar {
                "Spelling and grammar"
            } else {
                "Spelling only"
            })),
            family: None,
            tag: None,
        });
    }
    choices
}

/// Subtle top-edge catchlight in dark mode; crisp border tone in light mode.
fn specular_rim(p: &Palette) -> Hsla {
    if p.dark {
        hsla(0.0, 0.0, 1.0, 0.16)
    } else {
        p.border.opacity(0.75)
    }
}

/// Tactile mechanical-style keycap sequence for the Keyboard shortcuts page:
/// modifiers in muted ink, primary key in full ink, joined by quiet `+`.
fn keycap(ks: &Keystroke, p: &Palette) -> AnyElement {
    let mut parts: Vec<(&str, String)> = Vec::new();
    if ks.modifiers.control {
        parts.push(("mod", "Ctrl".to_string()));
    }
    if ks.modifiers.alt {
        parts.push(("mod", "Alt".to_string()));
    }
    if ks.modifiers.shift {
        parts.push(("mod", "Shift".to_string()));
    }
    if ks.modifiers.platform {
        parts.push(("mod", if cfg!(target_os = "macos") { "Cmd" } else { "Super" }.to_string()));
    }
    let key_label = match ks.key.as_str() {
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        "escape" => "Esc".to_string(),
        "tab" => "Tab".to_string(),
        "enter" => "Enter".to_string(),
        "space" => "Space".to_string(),
        "backspace" => "Backspace".to_string(),
        "pageup" => "PgUp".to_string(),
        "pagedown" => "PgDn".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphabetic() => k.to_ascii_uppercase(),
        k => k.to_string(),
    };
    parts.push(("key", key_label));

    let bevel = if p.dark {
        hsla(0.0, 0.0, 0.0, 0.45)
    } else {
        p.ink(0.18)
    };
    let mut row = h_flex().flex_none().items_center().gap(px(3.0));
    for (ix, (kind, text)) in parts.into_iter().enumerate() {
        if ix > 0 {
            row = row.child(div().text_size(px(10.0)).text_color(p.text_faint).child("+"));
        }
        let is_mod = kind == "mod";
        row = row.child(
            div()
                .relative()
                .overflow_hidden()
                .h(px(22.0))
                .px(px(6.5))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(p.surface_raised)
                .border_1()
                .border_color(p.border.opacity(0.85))
                .font_family(p.font_mono.clone())
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_mod { p.text_muted } else { p.text })
                .child(text)
                .child(div().absolute().left_0().right_0().bottom_0().h(px(2.0)).bg(bevel)),
        );
    }
    row.into_any_element()
}

/// Framed paper specimen nested in a `p.shell_bg` well mirroring the main app
/// shell, so every Reading choice shows its live effect in context.
fn sample(p: &Palette) -> impl IntoElement {
    let code = |text: &'static str| {
        div()
            .px(px(5.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .bg(p.code_wash)
            .text_color(p.code_text)
            .font_family(p.font_mono.clone())
            .text_size(px(p.code_text_size))
            .child(text)
    };
    let min_w = CONTENT_WIDTHS.iter().map(|(w, _)| *w).fold(f32::INFINITY, f32::min);
    let max_w = CONTENT_WIDTHS.iter().map(|(w, _)| *w).fold(0.0_f32, f32::max);
    let width_ratio = if max_w > min_w {
        0.48 + 0.52 * ((p.content_width - min_w) / (max_w - min_w)).clamp(0.0, 1.0)
    } else {
        0.75
    };
    let h_size = p.md_text_size * 1.4;
    let footer_meta = format!("{}  ·  {}  ·  {}", p.font_heading, p.font_body, p.font_mono);

    div()
        .id("reading-sample")
        .role(Role::Figure)
        .aria_label("Sample document preview in the chosen fonts, size, and reading width")
        .p(px(14.0))
        .bg(p.shell_bg)
        .overflow_hidden()
        .child(
            v_flex()
                .relative()
                .w_full()
                .rounded(px(14.0))
                .bg(p.bg)
                .border_1()
                .border_color(if p.dark {
                    specular_rim(p)
                } else {
                    p.border.opacity(0.8)
                })
                .shadow(vec![
                    BoxShadow::new(px(0.0), px(4.0), hsla(0.0, 0.0, 0.0, if p.dark { 0.32 } else { 0.06 }))
                        .blur_radius(px(14.0))
                        .spread_radius(px(-2.0)),
                ])
                .px(px(20.0))
                .py(px(16.0))
                .gap(px(10.0))
                .overflow_hidden()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_faint)
                                .child("DOCUMENT PREVIEW"),
                        )
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(RADIUS_PILL))
                                .bg(p.surface_card)
                                .border_1()
                                .border_color(p.border.opacity(0.65))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_muted)
                                .child(format!("{:.0} px text · {:.0} px col", p.md_text_size, p.content_width)),
                        ),
                )
                .child(
                    div()
                        .font_family(p.font_heading.clone())
                        .text_size(px(h_size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .line_height(px(h_size * 1.24))
                        .child("A quiet place to read"),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .font_family(p.font_body.clone())
                        .text_size(px(p.md_text_size))
                        .line_height(px(p.md_line_height))
                        .text_color(p.text)
                        .child("Markdown opens ready to read, with ")
                        .child(
                            div()
                                .text_color(p.accent)
                                .border_b_1()
                                .border_color(p.accent.opacity(0.45))
                                .child("live typography"),
                        )
                        .child(" and inline code like\u{a0}")
                        .child(code("cargo run"))
                        .child("."),
                )
                .child(
                    div()
                        .border_l_2()
                        .border_color(p.accent)
                        .pl(px(10.0))
                        .py(px(2.0))
                        .font_family(p.font_body.clone())
                        .text_size(px((p.md_text_size - 1.0).max(11.0)))
                        .line_height(px(p.md_line_height * 0.94))
                        .text_color(p.text_muted)
                        .child("Good typography stays out of the way of the words."),
                )
                .child(
                    v_flex()
                        .pt(px(6.0))
                        .gap(px(6.0))
                        .border_t_1()
                        .border_color(p.border.opacity(0.5))
                        .child(
                            div()
                                .w_full()
                                .h(px(4.0))
                                .rounded(px(RADIUS_PILL))
                                .bg(p.surface_raised)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(width_ratio))
                                        .rounded(px(RADIUS_PILL))
                                        .bg(p.accent.opacity(0.78)),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(p.text_faint)
                                .child(footer_meta),
                        ),
                ),
        )
}

fn settings_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("markview").join("settings.json"))
}

/// The desktop's dark preference.
fn system_dark(cx: &App) -> bool {
    matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

// -- Little window previews ------------------------------------------------

/// A shrunken window in one layout: a top bar of little controls over the
/// page, or a sidebar of rows beside it.
fn layout_miniature(layout: Layout, dark: bool, accent: AccentPreset) -> impl IntoElement {
    let theme = preview_palette(dark, accent);
    let line = theme.text.opacity(0.22);
    let strong = theme.text.opacity(0.34);
    let page = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .pt(px(10.0))
        .bg(theme.bg)
        .child(
            div()
                .w(px(80.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(bar(0.55, strong))
                .child(bar(0.95, line))
                .child(bar(0.8, line)),
        );
    match layout {
        Layout::TopBar => div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.bg)
            .child(
                div()
                    .h(px(14.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .px(px(6.0))
                    .child(div().size(px(5.0)).rounded(px(1.5)).bg(line))
                    .child(div().size(px(5.0)).rounded(px(1.5)).bg(line))
                    .child(div().flex_1())
                    .child(div().w(px(24.0)).h(px(4.0)).rounded(px(2.0)).bg(strong))
                    .child(div().flex_1())
                    .child(div().w(px(14.0)).h(px(5.0)).rounded(px(2.0)).bg(theme.accent.opacity(0.6))),
            )
            .child(page)
            .into_any_element(),
        Layout::Sidebar => div()
            .size_full()
            .flex()
            .flex_row()
            .child(
                div()
                    .w(px(46.0))
                    .h_full()
                    .flex_none()
                    .bg(theme.surface)
                    .border_r_1()
                    .border_color(theme.border)
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .px(px(6.0))
                    .pt(px(8.0))
                    .child(bar(0.8, strong))
                    .child(bar(0.6, line))
                    .child(bar(0.9, theme.accent.opacity(0.6)))
                    .child(bar(0.7, line))
                    .child(bar(0.85, line)),
            )
            .child(page)
            .into_any_element(),
    }
}

/// A shrunken window drawn in one appearance: a top strip over a page of
/// text bars.
fn miniature(dark: bool, accent: AccentPreset) -> impl IntoElement {
    let theme = preview_palette(dark, accent);
    let line = theme.text.opacity(0.22);
    let strong = theme.text.opacity(0.34);
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.bg)
        .child(
            div()
                .h(px(12.0))
                .flex_none()
                .bg(theme.surface)
                .border_b_1()
                .border_color(theme.border),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .px(px(12.0))
                .pt(px(9.0))
                .child(bar(0.5, strong))
                .child(bar(0.86, theme.accent.opacity(0.6)))
                .child(bar(0.72, line)),
        )
}

/// The System card's preview: light and dark halves side by side.
fn split_miniature(accent: AccentPreset) -> impl IntoElement {
    div()
        .size_full()
        .flex()
        .flex_row()
        .child(div().w_1_2().h_full().overflow_hidden().child(miniature(false, accent)))
        .child(div().w_1_2().h_full().overflow_hidden().child(miniature(true, accent)))
}

fn bar(fraction: f32, tone: Hsla) -> Div {
    div().h(px(5.0)).w(relative(fraction)).rounded(px(3.0)).bg(tone)
}

/// A palette for previews, independent of the app's current appearance.
fn preview_palette(dark: bool, accent: AccentPreset) -> Palette {
    let appearance = theme::Appearance {
        dark,
        accent,
        ui_font_size: settings::DEFAULT_UI_FONT_SIZE,
        md_text_size: settings::DEFAULT_MD_FONT_SIZE,
        code_font_size: settings::DEFAULT_CODE_FONT_SIZE,
        content_width: settings::DEFAULT_CONTENT_WIDTH,
        math_scale: settings::DEFAULT_MATH_SCALE,
        ..Default::default()
    };
    if dark { Palette::dark(&appearance) } else { Palette::light(&appearance) }
}

/// The languages spelling can be checked in, read once: finding the
/// system's dictionaries lists a few folders, and the dialog draws often.
fn spell_languages() -> Vec<markview_markdown::spell::Language> {
    static LANGUAGES: std::sync::OnceLock<Vec<markview_markdown::spell::Language>> = std::sync::OnceLock::new();
    LANGUAGES.get_or_init(markview_markdown::spell::languages).clone()
}
