# gpui-component, patched for markview

A copy of gpui-component 0.9.0 from crates.io (Apache-2.0, see
LICENSE-APACHE), wired in through `[patch.crates-io]` in the workspace
Cargo.toml. Search for `markview:` to find the edits.

1. `Notification::bare(true)` (2026-11-03): the notification's content draws
   the whole toast card, including its close button, and the notification
   draws no fill, border, padding, icon, message or close button of its own.
   It keeps the stack, auto-hide, the slide and fade, and the shadow they
   ramp. markview's toasts (crates/markview-markdown/src/toast.rs) use it to
   lay out the icon and close button symmetrically and to morph a toast
   between its one-line and expanded layouts.

2. Collapsed toast stack (2026-11-03): the toasts behind the front one peek
   out by 6px instead of Sonner's 14px, so a one-line toast behind shows a
   sliver of its card and not the top half of its text.

3. Popup menus (2026-11-03, `src/menu/popup_menu.rs`, `src/menu/menu_item.rs`):
   every menu (right-click menus, the library menu, dropdown menus) draws one
   accent plate that glides under the highlighted item on a spring, for the
   pointer and the arrow keys alike, instead of each item lighting up on its
   own. Item text turns white by how much of the row the plate covers, so a
   label is never white on the bare surface mid-glide. Disabled items take
   no highlight and fade to 36% ink. The menu fades in and settles 4px over
   140 ms; it has a 10px radius and 5px padding, 28px rows, 13px text and a
   1px separator inset like the text. The plate hangs from a zero-height first
   row so it paints under the items; rows are measured by a canvas pinned to
   their top (`on_prepaint`'s canvas has no top and would measure the row's
   bottom).

4. Switch (2026-11-03, `src/switch.rs`): Apple proportions (40 by 24, 20px
   white knob with a soft two-layer shadow in both modes). On is the accent
   (`theme.ring`), off a 13% wash of ink, and the track crossfades as the
   knob travels on a slightly bouncy spring. Holding the pointer down
   stretches the knob a quarter wider toward where it will go; it lands on
   release. The focus ring shows for keyboard focus only.

5. Tooltips (2026-11-03, `src/tooltip.rs`, `src/kbd.rs`): a compact ink
   capsule in both modes (lifted a step with a hairline in dark mode), 12px
   white text, 7px radius, 6px from the trigger, and the shortcut drawn on
   small separate key caps (`Kbd::keys`). The enter fade and slide is 130 ms.

6. Buttons and inputs (2026-11-03, `src/button/button.rs`,
   `src/input/input.rs`, `src/kbd.rs`): the default rounding follows the
   control's height (8 at 32px, 6 at 24px, 5 at 20px) for buttons and text
   fields alike; filled buttons sit on a soft two-layer shadow. `Kbd` draws
   one raised key cap per key; menus show shortcuts as plain text instead.

7. Ghost buttons that are on (2026-11-04, `src/button/button.rs`): a
   selected ghost button (a mark that is on in the selection toolbar) takes
   an accent tint and accent text, so "on" reads apart from a hover's grey.
