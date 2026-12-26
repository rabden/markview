use crate::ThemeStyled as _;
use crate::actions::{Cancel, Confirm, SelectDown, SelectUp};
use crate::actions::{SelectLeft, SelectRight};
use crate::menu::menu_item::MenuItemElement;
use crate::scroll::ScrollableElement;
use crate::{ActiveTheme, ElementExt, Icon, IconName, Sizable as _, h_flex, v_flex};
use crate::{Side, Size, kbd::Kbd};
use gpui::{
    Action, Anchor, AnyElement, App, AppContext, Bounds, Context, DismissEvent, Edges, Entity,
    EventEmitter, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyBinding,
    ParentElement, Pixels, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, WeakEntity, Window, anchored, deferred, div, prelude::FluentBuilder, px, rems,
};
use gpui::{ClickEvent, Half, MouseDownEvent, OwnedMenuItem, Point, Subscription};
use gpui_base::TestSupportExt as _;

use std::collections::HashSet;
use std::rc::Rc;

const CONTEXT: &str = "PopupMenu";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Confirm { secondary: false }, Some(CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
        KeyBinding::new("up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("right", SelectRight, Some(CONTEXT)),
    ]);
}

/// An menu item in a popup menu.
pub enum PopupMenuItem {
    /// A menu separator item.
    Separator,
    /// A non-interactive label item.
    Label(SharedString),
    /// A standard menu item.
    Item {
        icon: Option<Icon>,
        label: SharedString,
        disabled: bool,
        checked: bool,
        is_link: bool,
        action: Option<Box<dyn Action>>,
        // For link item
        handler: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    },
    /// A menu item with custom element render.
    ElementItem {
        icon: Option<Icon>,
        disabled: bool,
        checked: bool,
        action: Option<Box<dyn Action>>,
        render: Box<dyn Fn(&mut Window, &mut App) -> AnyElement + 'static>,
        handler: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    },
    /// A submenu item that opens another popup menu.
    Submenu {
        icon: Option<Icon>,
        label: SharedString,
        disabled: bool,
        menu: Entity<PopupMenu>,
    },
}

impl FluentBuilder for PopupMenuItem {}
impl PopupMenuItem {
    /// Create a new menu item with the given label.
    #[inline]
    pub fn new(label: impl Into<SharedString>) -> Self {
        PopupMenuItem::Item {
            icon: None,
            label: label.into(),
            disabled: false,
            checked: false,
            action: None,
            is_link: false,
            handler: None,
        }
    }

    /// Create a new menu item with custom element render.
    #[inline]
    pub fn element<F, E>(builder: F) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        PopupMenuItem::ElementItem {
            icon: None,
            disabled: false,
            checked: false,
            action: None,
            render: Box::new(move |window, cx| builder(window, cx).into_any_element()),
            handler: None,
        }
    }

    /// Create a new submenu item that opens another popup menu.
    #[inline]
    pub fn submenu(label: impl Into<SharedString>, menu: Entity<PopupMenu>) -> Self {
        PopupMenuItem::Submenu {
            icon: None,
            label: label.into(),
            disabled: false,
            menu,
        }
    }

    /// Create a separator menu item.
    #[inline]
    pub fn separator() -> Self {
        PopupMenuItem::Separator
    }

    /// Creates a label menu item.
    #[inline]
    pub fn label(label: impl Into<SharedString>) -> Self {
        PopupMenuItem::Label(label.into())
    }

    /// Set the icon for the menu item.
    ///
    /// Only works for [`PopupMenuItem::Item`], [`PopupMenuItem::ElementItem`] and [`PopupMenuItem::Submenu`].
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        match &mut self {
            PopupMenuItem::Item { icon: i, .. } => {
                *i = Some(icon.into());
            }
            PopupMenuItem::ElementItem { icon: i, .. } => {
                *i = Some(icon.into());
            }
            PopupMenuItem::Submenu { icon: i, .. } => {
                *i = Some(icon.into());
            }
            _ => {}
        }
        self
    }

    /// Set the action for the menu item.
    ///
    /// Only works for [`PopupMenuItem::Item`] and [`PopupMenuItem::ElementItem`].
    pub fn action(mut self, action: Box<dyn Action>) -> Self {
        match &mut self {
            PopupMenuItem::Item { action: a, .. } => {
                *a = Some(action);
            }
            PopupMenuItem::ElementItem { action: a, .. } => {
                *a = Some(action);
            }
            _ => {}
        }
        self
    }

    /// Set the disabled state for the menu item.
    ///
    /// Only works for [`PopupMenuItem::Item`], [`PopupMenuItem::ElementItem`] and [`PopupMenuItem::Submenu`].
    pub fn disabled(mut self, disabled: bool) -> Self {
        match &mut self {
            PopupMenuItem::Item { disabled: d, .. } => {
                *d = disabled;
            }
            PopupMenuItem::ElementItem { disabled: d, .. } => {
                *d = disabled;
            }
            PopupMenuItem::Submenu { disabled: d, .. } => {
                *d = disabled;
            }
            _ => {}
        }
        self
    }

    /// Set checked state for the menu item.
    ///
    /// NOTE: If `check_side` is [`Side::Left`], the icon will replace with a check icon.
    pub fn checked(mut self, checked: bool) -> Self {
        match &mut self {
            PopupMenuItem::Item { checked: c, .. } => {
                *c = checked;
            }
            PopupMenuItem::ElementItem { checked: c, .. } => {
                *c = checked;
            }
            _ => {}
        }
        self
    }

    /// Add a click handler for the menu item.
    ///
    /// Only works for [`PopupMenuItem::Item`] and [`PopupMenuItem::ElementItem`].
    pub fn on_click<F>(mut self, handler: F) -> Self
    where
        F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    {
        match &mut self {
            PopupMenuItem::Item { handler: h, .. } => {
                *h = Some(Rc::new(handler));
            }
            PopupMenuItem::ElementItem { handler: h, .. } => {
                *h = Some(Rc::new(handler));
            }
            _ => {}
        }
        self
    }

    /// Create a link menu item.
    #[inline]
    pub fn link(label: impl Into<SharedString>, href: impl Into<String>) -> Self {
        let href = href.into();
        PopupMenuItem::Item {
            icon: None,
            label: label.into(),
            disabled: false,
            checked: false,
            action: None,
            is_link: true,
            handler: Some(Rc::new(move |_, _, cx| cx.open_url(&href))),
        }
    }

    #[inline]
    fn is_clickable(&self) -> bool {
        !matches!(self, PopupMenuItem::Separator)
            && matches!(
                self,
                PopupMenuItem::Item {
                    disabled: false,
                    ..
                } | PopupMenuItem::ElementItem {
                    disabled: false,
                    ..
                } | PopupMenuItem::Submenu {
                    disabled: false,
                    ..
                }
            )
    }

    #[inline]
    fn is_separator(&self) -> bool {
        matches!(self, PopupMenuItem::Separator)
    }

    fn has_left_icon(&self, check_side: Side) -> bool {
        match self {
            PopupMenuItem::Item { icon, checked, .. } => {
                icon.is_some() || (check_side.is_left() && *checked)
            }
            PopupMenuItem::ElementItem { icon, checked, .. } => {
                icon.is_some() || (check_side.is_left() && *checked)
            }
            PopupMenuItem::Submenu { icon, .. } => icon.is_some(),
            _ => false,
        }
    }

    #[inline]
    fn is_checked(&self) -> bool {
        match self {
            PopupMenuItem::Item { checked, .. } => *checked,
            PopupMenuItem::ElementItem { checked, .. } => *checked,
            _ => false,
        }
    }

    fn a11y_label(&self) -> Option<SharedString> {
        match self {
            PopupMenuItem::Item { label, .. }
            | PopupMenuItem::Label(label)
            | PopupMenuItem::Submenu { label, .. } => Some(label.clone()),
            PopupMenuItem::Separator | PopupMenuItem::ElementItem { .. } => None,
        }
    }
}

pub struct PopupMenu {
    pub(crate) focus_handle: FocusHandle,
    pub(crate) menu_items: Vec<PopupMenuItem>,
    /// The focus handle of Entity to handle actions.
    pub(crate) action_context: Option<FocusHandle>,
    /// The focus to restore on dismiss. Unlike `action_context`, this does not
    /// change where actions are dispatched: they still bubble from the menu's
    /// own focus path (through the trigger element's ancestors).
    pub(crate) previous_focus_handle: Option<FocusHandle>,
    /// A focus handle on the trigger's dispatch path, so shortcut hints can
    /// resolve against the key contexts the menu's actions bubble through on
    /// the very frame the menu opens. GPUI looks a handle up in the previously
    /// rendered frame, and the trigger was in it when the menu was not yet.
    pub(crate) trigger_focus_handle: Option<FocusHandle>,
    selected_index: Option<usize>,
    /// markview: the gliding highlight. Where each item was laid out last
    /// frame (top and height, in the item list's content), when the menu
    /// first drew, and the plate's springs.
    item_spans: Rc<std::cell::RefCell<Vec<Option<(f32, f32)>>>>,
    /// The plate as drawn this frame (top, height, alpha), for item text.
    plate_now: (f32, f32, f32),
    list_top: Rc<std::cell::Cell<f32>>,
    opened_at: Option<std::time::Instant>,
    plate_y: MenuSpring,
    plate_h: MenuSpring,
    plate_alpha: MenuSpring,
    min_width: Option<Pixels>,
    max_width: Option<Pixels>,
    max_height: Option<Pixels>,
    bounds: Bounds<Pixels>,
    size: Size,
    check_side: Side,
    /// Indexes of the items added as options that can be checked, so an
    /// unchecked one reports its state rather than reading as a command.
    checkable: HashSet<usize>,

    /// The parent menu of this menu, if this is a submenu
    parent_menu: Option<WeakEntity<Self>>,
    scrollable: bool,
    external_link_icon: bool,
    scroll_handle: ScrollHandle,
    // This will update on render
    submenu_anchor: (Anchor, Pixels),

    /// Paint priority for this menu layer. The top-level menu starts at 1 and
    /// each nested submenu increments it, so deeper levels are always drawn on
    /// top of shallower ones. This fixes background content (e.g. the
    /// underlying list) bleeding through multi-level submenus, which happens
    /// when nested `anchored` popovers share the same paint order.
    ///
    /// The top-level menu relies on its container (e.g. `Popover`,
    /// `ContextMenu`) to `deferred`-draw it, and each submenu is deferred once
    /// in `render_item` with `priority + 1`. Keeping a single deferred layer
    /// per level matters because GPUI caps nested deferred depth (see
    /// `prepaint_deferred_draws`).
    ///
    /// Deferring is also what lets a submenu open from a `scrollable` menu:
    /// GPUI paints a deferred draw at the window level with no inherited
    /// content mask, so the items container's `overflow_y_scroll` clip never
    /// reaches it, while the scroll offset is still baked into its anchor.
    priority: usize,
    /// Index of the currently open submenu (opened on click / Right / Enter, never on hover).
    open_submenu_index: Option<usize>,
    /// Stacked submenu back header label (when rendered in unzoid/liquid-glass stack presentation).
    stack_back_label: Option<SharedString>,
    /// Stacked submenu back header icon.
    stack_back_icon: Option<Icon>,
    /// Parent menu width mirrored onto stacked submenu so it aligns 1:1 over parent.
    stack_parent_width: Option<Pixels>,

    _subscriptions: Vec<Subscription>,
}

impl PopupMenu {
    pub(crate) fn new(cx: &mut App) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            action_context: None,
            previous_focus_handle: None,
            trigger_focus_handle: None,
            parent_menu: None,
            menu_items: Vec::new(),
            selected_index: None,
            item_spans: Rc::new(std::cell::RefCell::new(Vec::new())),
            plate_now: (0., 0., 0.),
            list_top: Rc::new(std::cell::Cell::new(0.)),
            opened_at: None,
            plate_y: MenuSpring::new(0.),
            plate_h: MenuSpring::new(0.),
            plate_alpha: MenuSpring::new(0.),
            min_width: None,
            max_width: None,
            max_height: None,
            check_side: Side::Left,
            checkable: HashSet::new(),
            bounds: Bounds::default(),
            scrollable: false,
            scroll_handle: ScrollHandle::default(),
            external_link_icon: true,
            size: Size::default(),
            submenu_anchor: (Anchor::TopLeft, Pixels::ZERO),
            priority: gpui_base::POPUP_PRIORITY,
            open_submenu_index: None,
            stack_back_label: None,
            stack_back_icon: None,
            stack_parent_width: None,
            _subscriptions: vec![],
        }
    }

    pub fn build(
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(Self, &mut Window, &mut Context<PopupMenu>) -> Self,
    ) -> Entity<Self> {
        cx.new(|cx| f(Self::new(cx), window, cx))
    }

    /// Set the focus handle of Entity to handle actions.
    ///
    /// When the menu is dismissed or before an action is triggered, the focus will be returned to this handle.
    ///
    /// Then the action will be dispatched to this handle.
    /// Submenus without their own action context use the nearest parent's
    /// explicit context for actions and shortcut hints.
    pub fn action_context(mut self, handle: FocusHandle) -> Self {
        self.action_context = Some(handle);
        self
    }

    pub(crate) fn set_action_context(
        &mut self,
        action_context: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        self.action_context = action_context.clone();

        for item in &self.menu_items {
            if let PopupMenuItem::Submenu { menu, .. } = item {
                menu.update(cx, |menu, cx| {
                    menu.set_action_context(action_context.clone(), cx);
                });
            }
        }
    }

    /// Set the focus to restore when the menu is dismissed, without changing
    /// where actions are dispatched.
    pub(crate) fn set_previous_focus(
        &mut self,
        handle: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        self.previous_focus_handle = handle.clone();

        for item in &self.menu_items {
            if let PopupMenuItem::Submenu { menu, .. } = item {
                menu.update(cx, |menu, cx| {
                    menu.set_previous_focus(handle.clone(), cx);
                });
            }
        }
    }

    /// Set the focus handle on the trigger's dispatch path that shortcut hints
    /// resolve against, without changing focus or where actions are dispatched.
    pub(crate) fn set_trigger_focus(
        &mut self,
        handle: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        self.trigger_focus_handle = handle.clone();

        for item in &self.menu_items {
            if let PopupMenuItem::Submenu { menu, .. } = item {
                menu.update(cx, |menu, cx| {
                    menu.set_trigger_focus(handle.clone(), cx);
                });
            }
        }
    }

    /// Set min width of the popup menu, default is 120px
    pub fn min_w(mut self, width: impl Into<Pixels>) -> Self {
        self.min_width = Some(width.into());
        self
    }

    /// Set max width of the popup menu, default is 500px
    pub fn max_w(mut self, width: impl Into<Pixels>) -> Self {
        self.max_width = Some(width.into());
        self
    }

    /// Set max height of the popup menu, default is half of the window height
    pub fn max_h(mut self, height: impl Into<Pixels>) -> Self {
        self.max_height = Some(height.into());
        self
    }

    /// Set the menu to be scrollable to show vertical scrollbar.
    pub fn scrollable(mut self, scrollable: bool) -> Self {
        self.scrollable = scrollable;
        self
    }

    /// Set the side to show check icon, default is `Side::Left`.
    pub fn check_side(mut self, side: Side) -> Self {
        self.check_side = side;
        self
    }

    /// Set the menu to show external link icon, default is true.
    pub fn external_link_icon(mut self, visible: bool) -> Self {
        self.external_link_icon = visible;
        self
    }

    /// Add Menu Item
    pub fn menu(self, label: impl Into<SharedString>, action: Box<dyn Action>) -> Self {
        self.menu_with_disabled(label, action, false)
    }

    /// Add Menu Item with enable state
    pub fn menu_with_enable(
        mut self,
        label: impl Into<SharedString>,
        action: Box<dyn Action>,
        enable: bool,
    ) -> Self {
        self.add_menu_item(label, None, action, !enable, false);
        self
    }

    /// Add Menu Item with disabled state
    pub fn menu_with_disabled(
        mut self,
        label: impl Into<SharedString>,
        action: Box<dyn Action>,
        disabled: bool,
    ) -> Self {
        self.add_menu_item(label, None, action, disabled, false);
        self
    }

    /// Add label
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.menu_items.push(PopupMenuItem::label(label.into()));
        self
    }

    /// Add Menu to open link
    pub fn link(self, label: impl Into<SharedString>, href: impl Into<String>) -> Self {
        self.link_with_disabled(label, href, false)
    }

    /// Add Menu to open link with disabled state
    pub fn link_with_disabled(
        mut self,
        label: impl Into<SharedString>,
        href: impl Into<String>,
        disabled: bool,
    ) -> Self {
        let href = href.into();
        self.menu_items
            .push(PopupMenuItem::link(label, href).disabled(disabled));
        self
    }

    /// Add Menu to open link
    pub fn link_with_icon(
        self,
        label: impl Into<SharedString>,
        icon: impl Into<Icon>,
        href: impl Into<String>,
    ) -> Self {
        self.link_with_icon_and_disabled(label, icon, href, false)
    }

    /// Add Menu to open link with icon and disabled state
    fn link_with_icon_and_disabled(
        mut self,
        label: impl Into<SharedString>,
        icon: impl Into<Icon>,
        href: impl Into<String>,
        disabled: bool,
    ) -> Self {
        let href = href.into();
        self.menu_items.push(
            PopupMenuItem::link(label, href)
                .icon(icon)
                .disabled(disabled),
        );
        self
    }

    /// Add Menu Item with Icon.
    pub fn menu_with_icon(
        self,
        label: impl Into<SharedString>,
        icon: impl Into<Icon>,
        action: Box<dyn Action>,
    ) -> Self {
        self.menu_with_icon_and_disabled(label, icon, action, false)
    }

    /// Add Menu Item with Icon and disabled state
    pub fn menu_with_icon_and_disabled(
        mut self,
        label: impl Into<SharedString>,
        icon: impl Into<Icon>,
        action: Box<dyn Action>,
        disabled: bool,
    ) -> Self {
        self.add_menu_item(label, Some(icon.into()), action, disabled, false);
        self
    }

    /// Add Menu Item with check icon
    pub fn menu_with_check(
        self,
        label: impl Into<SharedString>,
        checked: bool,
        action: Box<dyn Action>,
    ) -> Self {
        self.menu_with_check_and_disabled(label, checked, action, false)
    }

    /// Add Menu Item with check icon and disabled state
    pub fn menu_with_check_and_disabled(
        mut self,
        label: impl Into<SharedString>,
        checked: bool,
        action: Box<dyn Action>,
        disabled: bool,
    ) -> Self {
        self.checkable.insert(self.menu_items.len());
        self.add_menu_item(label, None, action, disabled, checked);
        self
    }

    /// Add Menu Item with custom element render.
    pub fn menu_element<F, E>(self, action: Box<dyn Action>, builder: F) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_element_with_check(false, action, builder)
    }

    /// Add Menu Item with custom element render with disabled state.
    pub fn menu_element_with_disabled<F, E>(
        self,
        action: Box<dyn Action>,
        disabled: bool,
        builder: F,
    ) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_element_with_check_and_disabled(false, action, disabled, builder)
    }

    /// Add Menu Item with custom element render with icon.
    pub fn menu_element_with_icon<F, E>(
        self,
        icon: impl Into<Icon>,
        action: Box<dyn Action>,
        builder: F,
    ) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_element_with_icon_and_disabled(icon, action, false, builder)
    }

    /// Add Menu Item with custom element render with check state
    pub fn menu_element_with_check<F, E>(
        self,
        checked: bool,
        action: Box<dyn Action>,
        builder: F,
    ) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_element_with_check_and_disabled(checked, action, false, builder)
    }

    /// Add Menu Item with custom element render with icon and disabled state
    fn menu_element_with_icon_and_disabled<F, E>(
        mut self,
        icon: impl Into<Icon>,
        action: Box<dyn Action>,
        disabled: bool,
        builder: F,
    ) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.menu_items.push(
            PopupMenuItem::element(builder)
                .action(action)
                .icon(icon)
                .disabled(disabled),
        );
        self
    }

    /// Add Menu Item with custom element render with check state and disabled state
    fn menu_element_with_check_and_disabled<F, E>(
        mut self,
        checked: bool,
        action: Box<dyn Action>,
        disabled: bool,
        builder: F,
    ) -> Self
    where
        F: Fn(&mut Window, &mut App) -> E + 'static,
        E: IntoElement,
    {
        self.checkable.insert(self.menu_items.len());
        self.menu_items.push(
            PopupMenuItem::element(builder)
                .action(action)
                .checked(checked)
                .disabled(disabled),
        );
        self
    }

    /// Add a separator Menu Item
    pub fn separator(mut self) -> Self {
        if self.menu_items.is_empty() {
            return self;
        }

        if let Some(PopupMenuItem::Separator) = self.menu_items.last() {
            return self;
        }

        self.menu_items.push(PopupMenuItem::separator());
        self
    }

    /// Add a Submenu
    pub fn submenu(
        self,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        self.submenu_with_icon(None, label, window, cx, f)
    }

    /// Add a Submenu item with icon
    pub fn submenu_with_icon(
        mut self,
        icon: Option<Icon>,
        label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        let submenu = PopupMenu::build(window, cx, f);
        let parent_menu = cx.entity().downgrade();
        let parent_priority = self.priority;
        submenu.update(cx, |view, _| {
            view.parent_menu = Some(parent_menu);
            view.priority = parent_priority + 1;
        });

        self.menu_items.push(
            PopupMenuItem::submenu(label, submenu).when_some(icon, |this, icon| this.icon(icon)),
        );
        self
    }

    /// Add menu item.
    pub fn item(mut self, item: impl Into<PopupMenuItem>) -> Self {
        let item: PopupMenuItem = item.into();
        self.menu_items.push(item);
        self
    }

    /// Replace all menu items by re-running a builder on this menu, keeping its
    /// identity (focus, parent menu, layer priority).
    ///
    /// For menus whose content arrives asynchronously after the menu is shown,
    /// e.g. swapping a "loading…" placeholder for the loaded items:
    ///
    /// ```ignore
    /// cx.spawn_in(window, async move |menu, cx| {
    ///     let items = fetch_items().await;
    ///     _ = menu.update_in(cx, |menu, window, cx| {
    ///         menu.rebuild(window, cx, |menu, _, _| {
    ///             items.into_iter().fold(menu, |menu, item| {
    ///                 menu.menu(item.label, Box::new(item.action))
    ///             })
    ///         });
    ///     });
    /// })
    /// .detach();
    /// ```
    pub fn rebuild(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(Self, &mut Window, &mut Context<Self>) -> Self,
    ) {
        let mut menu = std::mem::replace(self, Self::new(cx));
        menu.menu_items.clear();
        menu.selected_index = None;
        *self = f(menu, window, cx);
        cx.notify();
    }

    fn add_menu_item(
        &mut self,
        label: impl Into<SharedString>,
        icon: Option<Icon>,
        action: Box<dyn Action>,
        disabled: bool,
        checked: bool,
    ) -> &mut Self {
        self.menu_items.push(
            PopupMenuItem::new(label)
                .when_some(icon, |item, icon| item.icon(icon))
                .disabled(disabled)
                .checked(checked)
                .action(action),
        );
        self
    }

    pub(super) fn with_menu_items<I>(
        mut self,
        items: impl IntoIterator<Item = I>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self
    where
        I: Into<OwnedMenuItem>,
    {
        for item in items {
            match item.into() {
                OwnedMenuItem::Action {
                    name,
                    action,
                    checked,
                    disabled,
                    ..
                } => {
                    // Every application menu action has a check state, so an
                    // unchecked one is not known to be an option.
                    self = self.item(
                        PopupMenuItem::new(name)
                            .action(action.boxed_clone())
                            .disabled(disabled)
                            .checked(checked),
                    )
                }
                OwnedMenuItem::Separator => {
                    self = self.separator();
                }
                OwnedMenuItem::Submenu(submenu) => {
                    self = self.submenu(submenu.name, window, cx, move |menu, window, cx| {
                        menu.with_menu_items(submenu.items.clone(), window, cx)
                    })
                }
                OwnedMenuItem::SystemMenu(_) => {}
            }
        }

        if self.menu_items.len() > 20 {
            self.scrollable = true;
        }

        self
    }

    pub(crate) fn active_submenu(&self) -> Option<Entity<PopupMenu>> {
        if let Some(ix) = self.open_submenu_index {
            if let Some(item) = self.menu_items.get(ix) {
                return match item {
                    PopupMenuItem::Submenu { menu, .. } => Some(menu.clone()),
                    _ => None,
                };
            }
        }

        None
    }

    pub fn is_empty(&self) -> bool {
        self.menu_items.is_empty()
    }

    fn clickable_menu_items(&self) -> impl Iterator<Item = (usize, &PopupMenuItem)> {
        self.menu_items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.is_clickable())
    }

    fn on_click(
        &mut self,
        ix: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.prevent_default();
        self.selected_index = Some(ix);
        self.activate(event, window, cx);
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.activate(&ClickEvent::default(), window, cx);
    }

    fn activate(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected_index {
            Some(index) => {
                let item = self.menu_items.get(index);
                if !item.is_some_and(PopupMenuItem::is_clickable) {
                    return;
                }
                match item {
                    Some(PopupMenuItem::Item {
                        handler, action, ..
                    }) => {
                        if let Some(handler) = handler {
                            handler(event, window, cx);
                        } else if let Some(action) = action.as_ref() {
                            self.dispatch_confirm_action(action, window, cx);
                        }

                        self.dismiss(&Cancel, window, cx)
                    }
                    Some(PopupMenuItem::ElementItem {
                        handler, action, ..
                    }) => {
                        if let Some(handler) = handler {
                            handler(event, window, cx);
                        } else if let Some(action) = action.as_ref() {
                            self.dispatch_confirm_action(action, window, cx);
                        }
                        self.dismiss(&Cancel, window, cx)
                    }
                    Some(PopupMenuItem::Submenu {
                        disabled: false, ..
                    }) => {
                        self.open_submenu_index = Some(index);
                        self._select_submenu(window, cx);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn dispatch_confirm_action(
        &self,
        action: &Box<dyn Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(context) = self.resolved_action_context(cx) {
            context.focus(window, cx);
        }

        window.dispatch_action(action.boxed_clone(), cx);
    }

    fn resolved_action_context(&self, cx: &App) -> Option<FocusHandle> {
        self.action_context.clone().or_else(|| {
            let parent = self.parent_menu.as_ref()?.upgrade()?;
            parent.read(cx).resolved_action_context(cx)
        })
    }

    fn set_selected_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.selected_index != Some(ix) {
            self.selected_index = Some(ix);
            self.scroll_handle.scroll_to_item(ix);
            cx.notify();
        }
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let ix = self.selected_index.unwrap_or(0);

        if let Some((prev_ix, _)) = self
            .menu_items
            .iter()
            .enumerate()
            .rev()
            .find(|(i, item)| *i < ix && item.is_clickable())
        {
            self.set_selected_index(prev_ix, cx);
            return;
        }

        let last_clickable_ix = self.clickable_menu_items().last().map(|(ix, _)| ix);
        if let Some(ix) = last_clickable_ix {
            self.set_selected_index(ix, cx);
        }
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(ix) = self.selected_index else {
            let first_clickable_ix = self.clickable_menu_items().next().map(|(ix, _)| ix);
            if let Some(ix) = first_clickable_ix {
                self.set_selected_index(ix, cx);
            }
            return;
        };

        if let Some((next_ix, _)) = self
            .menu_items
            .iter()
            .enumerate()
            .find(|(i, item)| *i > ix && item.is_clickable())
        {
            self.set_selected_index(next_ix, cx);
            return;
        }

        let first_clickable_ix = self.clickable_menu_items().next().map(|(ix, _)| ix);
        if let Some(ix) = first_clickable_ix {
            self.set_selected_index(ix, cx);
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        let handled = if matches!(self.submenu_anchor.0, Anchor::TopLeft | Anchor::BottomLeft) {
            self._unselect_submenu(window, cx)
        } else {
            self._select_submenu(window, cx)
        };

        if self.parent_side(cx).is_left() {
            self._focus_parent_menu(window, cx);
        }

        if handled {
            return;
        }

        // For parent AppMenuBar to handle.
        if self.parent_menu.is_none() {
            cx.propagate();
        }
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        let handled = if matches!(self.submenu_anchor.0, Anchor::TopLeft | Anchor::BottomLeft) {
            self._select_submenu(window, cx)
        } else {
            self._unselect_submenu(window, cx)
        };

        if self.parent_side(cx).is_right() {
            self._focus_parent_menu(window, cx);
        }

        if handled {
            return;
        }

        // For parent AppMenuBar to handle.
        if self.parent_menu.is_none() {
            cx.propagate();
        }
    }

    fn _select_submenu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.open_submenu_index.is_none() {
            if let Some(ix) = self.selected_index {
                if matches!(self.menu_items.get(ix), Some(PopupMenuItem::Submenu { disabled: false, .. })) {
                    self.open_submenu_index = Some(ix);
                }
            }
        }
        if let Some(active_submenu) = self.active_submenu() {
            // Focus the submenu, so that can be handle the action.
            active_submenu.update(cx, |view, cx| {
                let first_clickable_ix = view.clickable_menu_items().next().map(|(ix, _)| ix);
                if let Some(ix) = first_clickable_ix {
                    view.set_selected_index(ix, cx);
                } else {
                    view.selected_index = None;
                    cx.notify();
                }
                view.focus_handle.focus(window, cx);
            });
            cx.notify();
            return true;
        }

        return false;
    }

    fn _unselect_submenu(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(active_submenu) = self.active_submenu() {
            self.open_submenu_index = None;
            active_submenu.update(cx, |view, cx| {
                view.selected_index = None;
                view.open_submenu_index = None;
                view.opened_at = None;
                cx.notify();
            });
            cx.notify();
            return true;
        }

        return false;
    }

    fn _focus_parent_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(parent) = self.parent_menu.as_ref() else {
            return;
        };
        let Some(parent) = parent.upgrade() else {
            return;
        };

        self.selected_index = None;
        self.open_submenu_index = None;
        self.opened_at = None;
        parent.update(cx, |view, cx| {
            view.open_submenu_index = None;
            view.focus_handle.focus(window, cx);
            cx.notify();
        });
    }

    fn parent_side(&self, cx: &App) -> Side {
        let Some(parent) = self.parent_menu.as_ref() else {
            return Side::Left;
        };

        let Some(parent) = parent.upgrade() else {
            return Side::Left;
        };

        match parent.read(cx).submenu_anchor.0 {
            Anchor::TopLeft | Anchor::BottomLeft => Side::Left,
            Anchor::TopRight | Anchor::BottomRight => Side::Right,
            // Center anchors are not used for submenu positioning, but we must cover them.
            _ => Side::Left,
        }
    }

    /// Dismiss the menu and the entire parent chain.
    ///
    /// The submenu is closed together with its parent, same as macOS menus.
    fn dismiss(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_index = None;
        self.open_submenu_index = None;
        cx.emit(DismissEvent);

        // Focus back to the previous focused handle, unless the item's click
        // handler has already moved focus elsewhere (e.g. opened a dialog and
        // focused its input) -- stealing focus back would break that.
        let focus_moved_away =
            window.focused(cx).is_some() && !self.focus_handle.contains_focused(window, cx);
        if !focus_moved_away {
            if let Some(handle) = self
                .previous_focus_handle
                .as_ref()
                .or(self.action_context.as_ref())
            {
                window.focus(handle, cx);
            }
        }

        let Some(parent_menu) = self.parent_menu.clone() else {
            return;
        };

        // Dismiss parent menu, when this menu is dismissed
        _ = parent_menu.update(cx, |view, cx| {
            view.dismiss(&Cancel, window, cx);
        });
    }

    fn handle_dismiss(
        &mut self,
        position: &Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // If clicking inside the parent menu while a stacked submenu is open, close just the submenu and return to parent.
        if let Some(parent) = self.parent_menu.as_ref() {
            if let Some(parent) = parent.upgrade() {
                if parent.read(cx).bounds.contains(position) {
                    self._focus_parent_menu(window, cx);
                    return;
                }
            }
        }

        // Do not dismiss, if there have an active submenu, the click may be
        // inside the submenu, let the submenu to handle it.
        //
        // Otherwise the submenu will be dismissed before its item's `on_click`.
        if self.active_submenu().is_some() {
            return;
        }

        self.dismiss(&Cancel, window, cx);
    }

    fn on_mouse_down_out(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_dismiss(&e.position, window, cx);
    }

    fn render_key_binding(
        &self,
        action: Option<Box<dyn Action>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Kbd> {
        let action = action?;

        // Each handle names a dispatch path GPUI can resolve in the previously
        // rendered frame: the explicit action target, the trigger the menu
        // opened from (already rendered when the menu first draws), the focus
        // the menu interrupted, then the menu's own path once it has been
        // rendered. A binding registered without a key context applies on
        // every path, so it is the last resort rather than the window's
        // leftover context stack, which only holds the path of whatever
        // element happened to paint last.
        let action_context = self.resolved_action_context(cx);
        [
            action_context.as_ref(),
            self.trigger_focus_handle.as_ref(),
            self.previous_focus_handle.as_ref(),
            Some(&self.focus_handle),
        ]
        .into_iter()
        .flatten()
        .find_map(|handle| Kbd::binding_for_action_in(action.as_ref(), handle, window))
        .or_else(|| Kbd::global_binding_for_action(action.as_ref(), window))
        .map(|this| {
            this.p_0()
                .flex_nowrap()
                .border_0()
                .bg(gpui::transparent_white())
        })
    }

    fn render_icon(
        has_icon: bool,
        checked: bool,
        icon: Option<Icon>,
        scale: f32,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if !has_icon {
            return None;
        }

        let icon = if let Some(icon) = icon {
            icon.clone()
        } else if checked {
            Icon::new(IconName::Check)
        } else {
            Icon::empty()
        };

        let icon_size = Size::Size(px(f32::from(window.rem_size()) * 0.75 * scale));
        Some(icon.with_size(icon_size))
    }

    /// markview: the share (0 to 1) of item `ix` the plate covers, times the
    /// plate's opacity.
    fn lit(&self, ix: usize) -> f32 {
        let (top, height, alpha) = self.plate_now;
        let Some(Some((y, h))) = self.item_spans.borrow().get(ix).copied() else {
            return 0.;
        };
        if h <= 0. || alpha <= 0. {
            return 0.;
        }
        let overlap = ((top + height).min(y + h) - top.max(y)).max(0.);
        (overlap / h).clamp(0., 1.) * alpha.clamp(0., 1.)
    }

    #[inline]
    fn max_width(&self) -> Pixels {
        self.max_width.unwrap_or(px(500.))
    }

    /// Calculate the anchor corner and left offset for child submenu
    fn update_submenu_menu_anchor(&mut self, window: &Window, cx: &App) {
        let bounds = self.bounds;
        // Open the submenu on the left only when, placed at this menu's right
        // edge, it would run past the window's. Its width is the one it was
        // last drawn at, or this menu's own until it has been drawn.
        let submenu_width = self
            .selected_index
            .and_then(|ix| match self.menu_items.get(ix) {
                Some(PopupMenuItem::Submenu { menu, .. }) => Some(menu.read(cx).bounds.size.width),
                _ => None,
            })
            .filter(|width| *width > Pixels::ZERO)
            .unwrap_or(bounds.size.width);
        let (anchor, left) = if bounds.right() + submenu_width > window.viewport_size().width {
            (Anchor::TopRight, -px(16.))
        } else {
            (Anchor::TopLeft, bounds.size.width - px(8.))
        };

        let is_bottom_pos =
            bounds.origin.y + bounds.size.height > window.viewport_size().height - px(12.);
        self.submenu_anchor = if is_bottom_pos {
            (anchor.other_side_along(gpui::Axis::Vertical), left)
        } else {
            (anchor, left)
        };
    }

    fn render_item(
        &self,
        ix: usize,
        item: &PopupMenuItem,
        options: RenderOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MenuItemElement {
        let scale = (f32::from(cx.theme().font_size) / 14.0).clamp(0.75, 1.5);
        let icon_size = Size::Size(px(f32::from(window.rem_size()) * 0.75 * scale));
        let has_left_icon = options.has_left_icon;
        let is_left_check = options.check_side.is_left() && item.is_checked();
        let right_check_icon = if options.check_side.is_right() && item.is_checked() {
            Some(Icon::new(IconName::Check).with_size(icon_size))
        } else {
            None
        };

        let selected = self.selected_index == Some(ix);
        let dark = cx.theme().mode.is_dark();
        let ink = cx.theme().popover_foreground;
        let hint = cx.theme().muted_foreground;
        let glass_hover = if dark {
            gpui::hsla(0., 0., 1., 0.08)
        } else {
            gpui::hsla(0., 0., 0., 0.08)
        };
        const EDGE_PADDING: Pixels = px(4.);
        let inner_padding: Pixels = px(8. * scale);

        let is_submenu = matches!(item, PopupMenuItem::Submenu { .. });

        // markview: 28px rows and 13px text (scaled by Interface Size),
        // rounded to sit inside the menu's 5px padding.
        let (item_height, radius) = match self.size {
            Size::Small => (px(22. * scale), options.radius.half()),
            _ => (px(28. * scale), options.radius),
        };

        let this = MenuItemElement::new(ix)
            .relative()
            .text_size(px(13. * scale))
            .py_0()
            .px(inner_padding)
            .rounded(radius)
            .items_center()
            .selected(selected)
            .when(selected && item.is_clickable(), |this| this.bg(glass_hover))
            .text_color(ink)
            .on_hover(cx.listener(move |this, hovered, window, cx| {
                if *hovered {
                    // Pointing elsewhere closes the open submenu; take back
                    // the focus the keyboard may have moved into it.
                    if this.selected_index != Some(ix)
                        && this.active_submenu().is_some_and(|submenu| {
                            submenu.focus_handle(cx).contains_focused(window, cx)
                        })
                    {
                        this.focus_handle.focus(window, cx);
                    }
                    this.selected_index = Some(ix);
                } else if !is_submenu
                    && this.selected_index == Some(ix)
                    // A key press ends hover under a still pointer; keep the
                    // highlight so the next arrow key moves on from this item.
                    && !window.last_input_was_keyboard()
                {
                    // TODO: Better handle the submenu unselection when hover out
                    this.selected_index = None;
                }

                cx.notify();
            }))
            .when_some(item.a11y_label(), |this, label| this.aria_label(label))
            .checked(
                (item.is_checked() || self.checkable.contains(&ix)).then(|| item.is_checked()),
            );

        match item {
            // unzoid/liquid-glass: 0.75px separator at 12% ink opacity.
            PopupMenuItem::Separator => this
                .h(px(9. * scale))
                .py_0()
                .px(px(8. * scale))
                .child(div().flex_1().h(px(0.75)).bg(ink.opacity(0.12)))
                .disabled(true),
            PopupMenuItem::Label(label) => this
                .disabled(true)
                .cursor_default()
                .text_size(px(12. * scale))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(ink.opacity(0.73))
                .child(
                    h_flex()
                        .cursor_default()
                        .items_center()
                        .gap_x_1()
                        .children(Self::render_icon(has_left_icon, false, None, scale, window, cx))
                        .child(div().flex_1().child(label.clone())),
                ),
            PopupMenuItem::ElementItem {
                render,
                icon,
                disabled,
                ..
            } => this
                .when(!disabled, |this| {
                    this.on_click(cx.listener(move |this, event, window, cx| {
                        this.on_click(ix, event, window, cx)
                    }))
                })
                .disabled(*disabled)
                .child(
                    h_flex()
                        .flex_1()
                        .min_h(item_height)
                        .items_center()
                        .gap_x_1()
                        .children(Self::render_icon(
                            has_left_icon,
                            is_left_check,
                            icon.clone(),
                            scale,
                            window,
                            cx,
                        ))
                        .child((render)(window, cx))
                        .children(right_check_icon.map(|icon| icon.ml_3())),
                ),
            PopupMenuItem::Item {
                icon,
                label,
                action,
                disabled,
                is_link,
                ..
            } => {
                let show_link_icon = *is_link && self.external_link_icon;
                let action = action.as_ref().map(|action| action.boxed_clone());
                // markview: shortcuts in menus are plain text, as on macOS,
                // not key caps.
                let key = self.render_key_binding(action, window, cx).map(|key| {
                    div()
                        .flex_shrink_0()
                        .text_size(px(12. * scale))
                        .text_color(hint)
                        .child(key.appearance(false))
                });

                this.when(!disabled, |this| {
                    this.on_click(cx.listener(move |this, event, window, cx| {
                        this.on_click(ix, event, window, cx)
                    }))
                })
                .disabled(*disabled)
                .h(item_height)
                .gap_x_1()
                .children(Self::render_icon(
                    has_left_icon,
                    is_left_check,
                    icon.clone(),
                    scale,
                    window,
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .justify_between()
                        .when(!show_link_icon, |this| this.child(label.clone()))
                        .children(right_check_icon)
                        .when(show_link_icon, |this| {
                            this.child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .gap_1p5()
                                    .child(label.clone())
                                    .child(
                                        Icon::new(IconName::ExternalLink)
                                            .with_size(icon_size)
                                            .text_color(cx.theme().muted_foreground),
                                    ),
                            )
                        })
                        .children(key),
                )
            }
            PopupMenuItem::Submenu {
                icon,
                label,
                disabled,
                ..
            } => {
                let is_open_sub = self.open_submenu_index == Some(ix);
                this.when(!disabled, |this| {
                    this.on_click(cx.listener(move |this, event, window, cx| {
                        this.on_click(ix, event, window, cx)
                    }))
                })
                .selected(selected)
                .disabled(*disabled)
                .items_start()
                .child(
                    h_flex()
                        .min_h(item_height)
                        .size_full()
                        .items_center()
                        .gap_x_1()
                        // unzoid/liquid-glass presentation="stack": source row hides while stacked submenu covers it.
                        .when(is_open_sub, |this| this.opacity(0.0))
                        .children(Self::render_icon(
                            has_left_icon,
                            false,
                            icon.clone(),
                            scale,
                            window,
                            cx,
                        ))
                        .child(
                            h_flex()
                                .flex_1()
                                .gap_2()
                                .items_center()
                                .justify_between()
                                .child(label.clone())
                                .child(
                                    Icon::new(IconName::ChevronRight)
                                        .with_size(icon_size)
                                        .text_color(hint),
                                ),
                        ),
                )
            }
        }
    }
}

impl FluentBuilder for PopupMenu {}
impl EventEmitter<DismissEvent> for PopupMenu {}
impl Focusable for PopupMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[derive(Clone, Copy)]
struct RenderOptions {
    has_left_icon: bool,
    check_side: Side,
    radius: Pixels,
}


/// Exact 1:1 unzoid/liquid-glass floating menu backdrop with drop-morph / accordion scale support.
struct PopupMenuGlassBackdrop {
    radius: f32,
    dark: bool,
    opacity: f32,
    blur_factor: f32,
    scale_x: f32,
    scale_y: f32,
    anchor_top: bool,
}

impl IntoElement for PopupMenuGlassBackdrop {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for PopupMenuGlassBackdrop {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.position = gpui::Position::Absolute;
        style.inset = gpui::Edges::all(px(0.0).into());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let base_w = bounds.size.width.as_f32().max(0.0);
        let base_h = bounds.size.height.as_f32().max(0.0);
        if base_w < 1.0 || base_h < 1.0 || self.opacity <= 0.005 {
            return;
        }
        let sx = self.scale_x.clamp(0.2, 1.15);
        let sy = self.scale_y.clamp(0.15, 1.15);
        let w = (base_w * sx).max(2.0);
        let h = (base_h * sy).max(2.0);
        let x = bounds.origin.x.as_f32() + (base_w - w) * 0.5;
        let y = if self.anchor_top {
            bounds.origin.y.as_f32()
        } else {
            bounds.origin.y.as_f32() + (base_h - h) * 0.5
        };
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let half = [w * 0.5, h * 0.5];
        let min_half = half[0].min(half[1]);
        let r = self.radius.clamp(0.0, min_half);

        let max_depth = min_half * 0.98;
        let k = (max_depth / 26.0).min(1.0);
        let inner_height = 26.0 * k;
        let inner_amount = 34.0 * k.max(0.35);
        let outer_amount = 4.0 * k;
        let outer_height = 5.0 * k;
        // Exact unzoid/liquid-glass floating shadow: blur 48 -> sigma 24, y: 8, pure black (tint 0)
        let shadow_radius = 24.0_f32;
        let shadow_y = 8.0_f32;
        let grow = shadow_radius * 2.5 + shadow_y.abs() + 3.0;

        let (face_lo, face_hi) = if self.dark { (0.09, 0.44) } else { (0.68, 1.0) };
        let darkness = if self.dark { 1.0 } else { 0.0 };

        let want = r * 1.35;
        let room = (min_half - r).max(0.0) / (want - r).max(0.01);
        let rk = room.clamp(0.0, 1.0);
        let rr = (r.min(min_half) + (want - r.min(min_half)) * rk).max(0.01);
        let power = 2.0 + (2.83 - 2.0) * rk;

        let padded_bounds = Bounds {
            origin: gpui::point(px(x - grow), px(y - grow)),
            size: gpui::size(px(w + grow * 2.0), px(h + grow * 2.0)),
        };

        let surface_tint = if self.dark {
            [0.14, 0.14, 0.17, 0.74]
        } else {
            [0.97, 0.97, 0.985, 0.78]
        };
        let glass = gpui::LiquidGlass {
            shapes: vec![gpui::LiquidGlassShape {
                center: [cx, cy],
                half,
                radius: [rr, rr],
                power,
                tint_a: surface_tint[3],
                tint: surface_tint,
            }],
            tint: [0.0, 0.0, darkness, 0.0],
            fuse: 0.0,
            inner_amount: (inner_height * 1.15).min(24.0),
            inner_height: (w.min(h) * 0.22).min(18.0).max(2.0),
            outer_amount: 0.0,
            outer_height: 1.0,
            dispersion: 0.04,
            blur: 12.0 * self.blur_factor.clamp(0.0, 1.0),
            magnify: 1.0,
            opacity: self.opacity.clamp(0.0, 1.0),
            face_lo,
            face_hi,
            saturation: if self.dark { 1.25 } else { 1.2 },
            light_bend: 0.0,
            rim: if self.dark { 0.24 } else { 0.19 },
            rim_width: 0.85,
            dark_edge: if self.dark { 0.42 } else { 0.36 },
            light_spill: 0.08,
            inner_glow: if self.dark { 0.05 } else { 0.06 },
            inner_shadow: 0.019,
            brightness: 0.0,
            rim_base: 0.34,
            pinch: 0.0,
            pinch_width: 0.0,
            origin: [cx, cy],
            shadow: if self.dark { 0.18 } else { 0.12 },
            shadow_radius,
            shadow_y,
            shadow_tint: 0.0,
            glow_pos: [cx, cy],
            glow: 0.0,
            glow_radius: (w.max(h) * 0.5).clamp(22.0, 70.0),
            dark: self.dark,
            ..gpui::LiquidGlass::default()
        };

        window.paint_liquid_glass(padded_bounds, glass);
    }
}

impl Render for PopupMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_submenu_menu_anchor(window, cx);

        // Submenus attached via the public `item()` + `PopupMenuItem::submenu()`
        // path (from contexts that only have the menu value, e.g. a table
        // delegate's `context_menu`) have no parent wired at construction time.
        // Wire them here so the dismiss chain, click-outside checks and keyboard
        // navigation treat them the same as `submenu()`-built children.
        let parent = cx.entity().downgrade();
        let parent_priority = self.priority;
        let parent_width = (self.bounds.size.width > px(0.)).then_some(self.bounds.size.width);
        for (ix, item) in self.menu_items.iter().enumerate() {
            if let PopupMenuItem::Submenu { icon, label, menu, .. } = item {
                let is_open = self.open_submenu_index == Some(ix);
                let needs_parent = menu.read(cx).parent_menu.is_none();
                let needs_stack = menu.read(cx).stack_back_label.as_ref() != Some(label)
                    || menu.read(cx).stack_parent_width != parent_width
                    || (!is_open && menu.read(cx).opened_at.is_some());
                if needs_parent || needs_stack {
                    menu.update(cx, |menu, _| {
                        if menu.parent_menu.is_none() {
                            menu.parent_menu = Some(parent.clone());
                            menu.priority = parent_priority + 50;
                        }
                        menu.priority = self.priority.max(200) + 50;
                        menu.stack_back_label = Some(label.clone());
                        menu.stack_back_icon = icon.clone();
                        menu.stack_parent_width = parent_width;
                        // Reset animation timer when closed so reopening replays accordion unroll.
                        if !is_open {
                            menu.opened_at = None;
                        }
                    });
                }
            }
        }

        let view = cx.entity().clone();
        let items_count = self.menu_items.len();

        let viewport = window.viewport_size();
        let is_stacked_submenu = self.parent_menu.is_some() && self.stack_back_label.is_some();
        let viewport_max_h = (viewport.height - px(24.)).max(px(160.));
        let max_height = if is_stacked_submenu {
            self.max_height
                .map(|h| h.min(viewport_max_h))
                .unwrap_or(viewport_max_h)
        } else {
            self.max_height.unwrap_or_else(|| {
                let window_half_height = viewport.height * 0.5;
                window_half_height.min(px(450.))
            })
        };

        let has_left_icon = self
            .menu_items
            .iter()
            .any(|item| item.has_left_icon(self.check_side));

        let max_width = self.max_width();

        // unzoid/liquid-glass menu motion:
        // Root menu: EJECT (0.75/0.35) + KICK (1.0/0.14, retargets at 0.07s) + BLUR_IN (1.0/0.21).
        // Stacked submenu: accordion unroll spring (0.86/0.40) scaling Y 0.28->1.0, X 0.96->1.0.
        let has_active_submenu = self.active_submenu().is_some();
        let opened_at = *self.opened_at.get_or_insert_with(std::time::Instant::now);
        let elapsed = opened_at.elapsed().as_secs_f32();
        let (appear, blur_factor, scale_x, scale_y, y_offset, animating_open) = if is_stacked_submenu {
            let unroll = lg_spring_eval(elapsed, 0.86, 0.40);
            let alpha = (unroll * 2.5).clamp(0.0, 1.0);
            let sy = (0.28 + 0.72 * unroll).max(0.15);
            let sx = 0.96 + 0.04 * unroll;
            (alpha, alpha, sx, sy, 0.0_f32, elapsed < 0.65)
        } else {
            let eject = lg_spring_eval(elapsed, 0.75, 0.35);
            let blur_in = lg_spring_eval(elapsed, 1.0, 0.21).clamp(0.0, 1.0);
            // KICK (1.0 / 0.14) pushes slightly downward then retargets to 0 at 0.07s
            let kick = if elapsed < 0.07 {
                lg_spring_eval(elapsed, 1.0, 0.14)
            } else {
                let peak = lg_spring_eval(0.07, 1.0, 0.14);
                peak * (1.0 - lg_spring_eval(elapsed - 0.07, 1.0, 0.14)).clamp(0.0, 1.0)
            };
            let sy = (0.86 + 0.14 * eject).max(0.5);
            let sx = (0.94 + 0.06 * eject).max(0.7);
            let dy = -6.0 * (1.0 - eject) + 3.0 * kick;
            (blur_in, blur_in, sx, sy, dy, elapsed < 0.75)
        };
        // Parent recedes to 0.96875 scale & 0.50 content opacity when a stacked submenu is open.
        let (final_sx, final_sy, content_opacity) = if has_active_submenu {
            (scale_x * 0.96875, scale_y * 0.96875, appear * 0.50)
        } else {
            (scale_x, scale_y, appear)
        };

        let span = self
            .selected_index
            .and_then(|ix| self.item_spans.borrow().get(ix).copied().flatten())
            .filter(|_| {
                self.selected_index
                    .and_then(|ix| self.menu_items.get(ix))
                    .is_some_and(|item| item.is_clickable())
            });
        let (plate_y, plate_h, plate_alpha) = match span {
            Some((top, height)) => {
                if self.plate_alpha.value < 0.05 {
                    self.plate_y.snap(top);
                    self.plate_h.snap(height);
                }
                (self.plate_y.step(top), self.plate_h.step(height), self.plate_alpha.step(1.))
            }
            None => (self.plate_y.value, self.plate_h.value, self.plate_alpha.step(0.)),
        };
        if animating_open || self.plate_y.moving() || self.plate_h.moving() || self.plate_alpha.moving() {
            window.request_animation_frame();
            cx.notify();
        }
        self.plate_now = (plate_y, plate_h, plate_alpha);
        // The plate hangs from a zero-height first row, so it paints before
        // (under) every item; item spans are measured from that row.
        let _ = (plate_y, plate_h, plate_alpha);
        let plate = div()
            .flex_none()
            .relative()
            .w_full()
            .h(px(0.))
            .on_prepaint({
                let list_top = self.list_top.clone();
                move |bounds, _, _| list_top.set(bounds.origin.y.as_f32())
            });

        let scale = (f32::from(cx.theme().font_size) / 14.0).clamp(0.75, 1.5);
        let icon_size = Size::Size(px(f32::from(window.rem_size()) * 0.75 * scale));

        let effective_scrollable = if is_stacked_submenu {
            let row_h = match self.size {
                Size::Small => 22.0 * scale,
                _ => 28.0 * scale,
            };
            let est_items_h: f32 = self
                .menu_items
                .iter()
                .enumerate()
                .filter(|(ix, item)| !(*ix + 1 == items_count && item.is_separator()))
                .map(|(_, item)| if item.is_separator() { 9.0 * scale } else { row_h })
                .sum();
            let header_h = row_h + 6.75 * scale;
            let est_h = est_items_h + header_h + MENU_PAD * 2.0;
            self.scrollable || est_h > f32::from(max_height) + 1.0
        } else {
            self.scrollable
        };

        let options = RenderOptions {
            has_left_icon,
            check_side: self.check_side,
            radius: px(MENU_RADIUS - MENU_PAD),
        };

        v_flex()
            .id("popup-menu")
            .test_support()
            .role(Role::Menu)
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::dismiss))
            .on_mouse_down_out(cx.listener(Self::on_mouse_down_out))
            .rounded(px(MENU_RADIUS))
            .text_color(cx.theme().popover_foreground)
            .relative()
            .occlude()
            .mt(px(y_offset))
            .child(PopupMenuGlassBackdrop {
                radius: MENU_RADIUS,
                dark: cx.theme().mode.is_dark(),
                opacity: appear,
                blur_factor,
                scale_x: final_sx,
                scale_y: final_sy,
                anchor_top: is_stacked_submenu,
            })
            .child(
                // Keep the scroll viewport inset away from the rounded glass top/bottom
                // corner arcs because GPUI's overflow clipping is rectangular.
                v_flex()
                    .when(effective_scrollable, |this| this.py(px(MENU_SCROLL_INSET_Y)))
                    .child(
                        v_flex()
                            .id("items")
                            .when(!effective_scrollable, |this| this.p(px(MENU_PAD)))
                            .when(effective_scrollable, |this| this.px(px(MENU_PAD)))
                            .opacity(content_opacity)
                            .min_w(rems(8.))
                            .when_some(self.stack_parent_width, |this, w| this.min_w(w))
                            .when_some(self.min_width, |this, min_width| this.min_w(min_width))
                            .max_w(max_width)
                            .when(effective_scrollable, |this| {
                                let scroll_h =
                                    (max_height - px(MENU_SCROLL_INSET_Y * 2.)).max(px(0.));
                                this.when(is_stacked_submenu, |this| {
                                    this.h(scroll_h.max(px(40.)))
                                })
                                .max_h(scroll_h)
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll_handle)
                            })
                    .when(is_stacked_submenu, |this| {
                        let back_label = self.stack_back_label.clone().unwrap_or_default();
                        let back_icon = self.stack_back_icon.clone();
                        let ink = cx.theme().popover_foreground;
                        let hint = cx.theme().muted_foreground;
                        let dark = cx.theme().mode.is_dark();
                        let hover_bg = if dark {
                            gpui::hsla(0., 0., 1., 0.08)
                        } else {
                            gpui::hsla(0., 0., 0., 0.08)
                        };
                        let back_h = match self.size {
                            Size::Small => px(22. * scale),
                            _ => px(28. * scale),
                        };
                        this.child(
                            h_flex()
                                .id("submenu-stack-back")
                                .h(back_h)
                                .px(px(10. * scale))
                                .rounded(px(MENU_RADIUS - MENU_PAD))
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .cursor_pointer()
                                .text_size(px(13. * scale))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(ink)
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.select_left(&SelectLeft, window, cx);
                                }))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_x_1()
                                        .when_some(back_icon, |row, icon| row.child(icon.with_size(icon_size)))
                                        .child(back_label),
                                )
                                .child(
                                    Icon::new(IconName::ChevronDown)
                                        .with_size(icon_size)
                                        .text_color(hint),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .px(px(8. * scale))
                                .py(px(3. * scale))
                                .child(div().w_full().h(px(0.75)).bg(ink.opacity(0.12))),
                        )
                    })
                    .child(plate)
                    .children(
                        self.menu_items
                            .iter()
                            .enumerate()
                            // Ignore last separator
                            .filter(|(ix, item)| !(*ix + 1 == items_count && item.is_separator()))
                            .map(|(ix, item)| {
                                let spans = self.item_spans.clone();
                                let list_top = self.list_top.clone();
                                // Measured by a pinned canvas (`on_prepaint`'s
                                // own canvas has no top, so it would sit
                                // below the item).
                                let measure = gpui::canvas(
                                    move |bounds, _, _| {
                                        let top = bounds.origin.y.as_f32() - list_top.get();
                                        let mut spans = spans.borrow_mut();
                                        if spans.len() <= ix {
                                            spans.resize(ix + 1, None);
                                        }
                                        spans[ix] = Some((top, bounds.size.height.as_f32()));
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full();
                                div()
                                    .relative()
                                    .w_full()
                                    .flex_none()
                                    .child(self.render_item(ix, item, options, window, cx))
                                    .child(measure)
                            }),
                    )
                    .on_prepaint(move |bounds, _, cx| {
                        view.update(cx, |menu, cx| {
                            let width_changed = menu.bounds.size.width != bounds.size.width;
                            menu.bounds = bounds;
                            if width_changed {
                                if let Some(parent) = menu
                                    .parent_menu
                                    .as_ref()
                                    .and_then(|parent| parent.upgrade())
                                {
                                    parent.update(cx, |_, cx| cx.notify());
                                }
                            }
                        });
                    }),
                    ),
            )
            .when(effective_scrollable, |this| {
                this.vertical_scrollbar(&self.scroll_handle)
            })
            .when_some(self.open_submenu_index, |this, open_ix| {
                let Some(PopupMenuItem::Submenu { menu, .. }) = self.menu_items.get(open_ix) else {
                    return this;
                };
                let row_top = self
                    .item_spans
                    .borrow()
                    .get(open_ix)
                    .copied()
                    .flatten()
                    .map(|(top, _)| top)
                    .unwrap_or(0.0);
                let win_h = f32::from(viewport.height);
                let win_w = f32::from(viewport.width);
                let margin = 12.0_f32;
                let parent_top = f32::from(self.bounds.origin.y)
                    - if effective_scrollable {
                        MENU_SCROLL_INSET_Y
                    } else {
                        0.0
                    };
                let parent_left = f32::from(self.bounds.origin.x);
                let parent_w = f32::from(self.bounds.size.width);

                let (raw_sub_h, sub_measured_w, cur_sub_max_h) = {
                    let sub_ref = menu.read(cx);
                    let row_h = match sub_ref.size {
                        Size::Small => 22.0 * scale,
                        _ => 28.0 * scale,
                    };
                    let sub_items_count = sub_ref.menu_items.len();
                    let est_items_h: f32 = sub_ref
                        .menu_items
                        .iter()
                        .enumerate()
                        .filter(|(ix, item)| !(*ix + 1 == sub_items_count && item.is_separator()))
                        .map(|(_, item)| if item.is_separator() { 9.0 * scale } else { row_h })
                        .sum();
                    let header_h = row_h + 6.75 * scale;
                    let est_sub_h = est_items_h + header_h + MENU_PAD * 2.0;
                    let measured_sub_h = f32::from(sub_ref.bounds.size.height);
                    let raw_h = if measured_sub_h > 0.0 && !sub_ref.scrollable {
                        measured_sub_h
                    } else {
                        est_sub_h
                    };
                    (
                        raw_h,
                        f32::from(sub_ref.bounds.size.width),
                        sub_ref.max_height,
                    )
                };

                let max_sub_h = (win_h - margin * 2.0).max(160.0);
                let clamped_sub_h = raw_sub_h.min(max_sub_h);
                let clamped_top = if self.bounds.size.height > px(0.) {
                    let min_local_top = margin - parent_top;
                    let max_local_top =
                        (win_h - margin - parent_top - clamped_sub_h).max(min_local_top);
                    row_top.clamp(min_local_top, max_local_top)
                } else {
                    row_top.max(0.0)
                };
                let avail_sub_h = if self.bounds.size.height > px(0.) {
                    (win_h - margin - (parent_top + clamped_top))
                        .min(max_sub_h)
                        .max(160.0)
                } else {
                    max_sub_h
                };
                let target_max_h = Some(px(avail_sub_h));
                if cur_sub_max_h != target_max_h {
                    menu.update(cx, |sub, _| {
                        sub.max_height = target_max_h;
                    });
                }

                let est_sub_w = sub_measured_w.max(parent_w);
                let clamped_left = if parent_w > 0.0 {
                    let min_local_left = margin - parent_left;
                    let max_local_left =
                        (win_w - margin - parent_left - est_sub_w).max(min_local_left);
                    0.0_f32.clamp(min_local_left, max_local_left)
                } else {
                    0.0
                };

                // Render stacked submenu directly as the last absolute child of popup-menu
                // so it paints strictly ON TOP of the parent menu's glass backdrop and dimmed items
                // without nested deferred() round/anchoring issues.
                this.child(
                    div()
                        .id("submenu")
                        .test_support()
                        .absolute()
                        .left(px(clamped_left))
                        .top(px(clamped_top))
                        .max_h(px(avail_sub_h))
                        .occlude()
                        .child(menu.clone()),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn custom_menu_item_preserves_mouse_event(cx: &mut gpui::TestAppContext) {
        use gpui::{Modifiers, MouseButton, MouseUpEvent};
        use std::cell::RefCell;

        cx.update(crate::init);
        let events = Rc::new(RefCell::new(Vec::new()));
        let (_, cx) = cx.add_window_view({
            let events = events.clone();
            move |_, cx| {
                PopupMenu::new(cx).item(
                    PopupMenuItem::element(|_, _| {
                        div()
                            .debug_selector(|| "custom-menu-content".into())
                            .w(px(100.))
                            .h(px(20.))
                            .child("Custom")
                    })
                    .on_click(move |event, _, _| events.borrow_mut().push(event.clone())),
                )
            }
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let position = cx.debug_bounds("custom-menu-content").unwrap().center();
        let modifiers = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        cx.simulate_mouse_down(position, MouseButton::Left, modifiers);
        cx.simulate_event(MouseUpEvent {
            position,
            button: MouseButton::Left,
            modifiers,
            click_count: 2,
        });
        cx.run_until_parked();
        let events = events.borrow();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].mouse_position(), Some(position));
        assert_eq!(events[0].modifiers(), modifiers);
        let ClickEvent::Mouse(event) = &events[0] else {
            panic!("expected the original mouse click");
        };
        assert_eq!(event.up.click_count, 2);
    }

    #[gpui::test]
    fn popup_menu_item_a11y_label_uses_visible_label(cx: &mut gpui::TestAppContext) {
        let submenu = cx.update(|cx| cx.new(|cx| PopupMenu::new(cx)));

        assert_eq!(PopupMenuItem::new("Open").a11y_label(), Some("Open".into()));
        assert_eq!(
            PopupMenuItem::link("Docs", "https://example.com").a11y_label(),
            Some("Docs".into())
        );
        assert_eq!(
            PopupMenuItem::label("Recent files").a11y_label(),
            Some("Recent files".into())
        );
        assert_eq!(
            PopupMenuItem::submenu("More", submenu).a11y_label(),
            Some("More".into())
        );
        assert_eq!(PopupMenuItem::separator().a11y_label(), None);
        assert_eq!(PopupMenuItem::element(|_, _| div()).a11y_label(), None);
    }
}

/// Unified menu corner radius (18px, matching slash menu RADIUS_CARD) and inner padding (6px).
const MENU_RADIUS: f32 = 18.;
const MENU_PAD: f32 = 6.;
/// Vertical inset for the scroll viewport so rectangularly clipped rows clear
/// the outer rounded glass corner at x = MENU_PAD (y ≈ 4.58px).
const MENU_SCROLL_INSET_Y: f32 = 6.;

/// Exact closed-form damped harmonic oscillator from unzoid/liquid-glass.
/// Maps (elapsed_secs, damping_ratio, response) -> progress in [0, ~1+overshoot].
fn lg_spring_eval(t: f32, damping_ratio: f32, response: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    let omega = std::f32::consts::TAU / response.max(0.01);
    let zeta = damping_ratio.max(0.01);
    if (zeta - 1.0).abs() < 1e-4 {
        let e = (-omega * t).exp();
        1.0 - e * (1.0 + omega * t)
    } else if zeta < 1.0 {
        let wd = omega * (1.0 - zeta * zeta).sqrt();
        let e = (-zeta * omega * t).exp();
        1.0 - e * ((wd * t).cos() + (zeta * omega / wd) * (wd * t).sin())
    } else {
        let s = (zeta * zeta - 1.0).sqrt();
        let r1 = -omega * (zeta - s);
        let r2 = -omega * (zeta + s);
        1.0 - (r2 * (r1 * t).exp() - r1 * (r2 * t).exp()) / (r2 - r1)
    }
}

/// markview: a small damped spring, stepped by wall-clock time each frame.
struct MenuSpring {
    value: f32,
    velocity: f32,
    target: f32,
    last: Option<std::time::Instant>,
}

impl MenuSpring {
    const STIFFNESS: f32 = 900.;
    const DAMPING_RATIO: f32 = 0.9;

    fn new(value: f32) -> Self {
        Self { value, velocity: 0., target: value, last: None }
    }

    fn snap(&mut self, value: f32) {
        *self = Self::new(value);
    }

    fn moving(&self) -> bool {
        self.last.is_some()
    }

    fn step(&mut self, target: f32) -> f32 {
        let now = std::time::Instant::now();
        if target != self.target {
            self.target = target;
            self.last.get_or_insert(now);
        }
        let Some(last) = self.last else { return self.value };
        let mut dt = now.duration_since(last).as_secs_f32().min(1. / 30.);
        self.last = Some(now);
        let damping = 2. * Self::STIFFNESS.sqrt() * Self::DAMPING_RATIO;
        while dt > 0. {
            let h = dt.min(1. / 240.);
            let accel = Self::STIFFNESS * (self.target - self.value) - damping * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            dt -= h;
        }
        if (self.target - self.value).abs() < 0.05 && self.velocity.abs() < 0.5 {
            self.snap(self.target);
        }
        self.value
    }
}

/// markview: blend two colours, `t` = 0 gives `a`, 1 gives `b`.
fn mix(a: gpui::Hsla, b: gpui::Hsla, t: f32) -> gpui::Hsla {
    let (a, b) = (gpui::Rgba::from(a), gpui::Rgba::from(b));
    let l = |x: f32, y: f32| x + (y - x) * t;
    gpui::Hsla::from(gpui::Rgba { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: l(a.a, b.a) })
}
