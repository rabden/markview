# Markview M3 Expressive UI Critique Ledger

Branch: `feat/m3-expressive-neural-ui` (baseline commit `39cf6d2`)
Critique screenshots: `/tmp/m3_critique/` (16 full-res `1280×800` panels + 13 `2×–3×` macro zoom crops)

## Summary

| ID | Priority | Domain | Title | Status |
|---|---|---|---|---|
| SHELL-1 | P0 | Shell & Motion | Inset-sheet corner pinching, missing top margin & bottom clipping | verified (screenshot + 2x/3x macro) |
| SHELL-2 | P1 | Shell & Motion | Homescreen Library rows show raw truncated absolute paths & mixed border language | fixed & compiled (tests pass) |
| SHELL-3 | P1 | Shell & Motion | Connected `Preview / Edit` group has asymmetric radius morph & height mismatch | verified (screenshot + 3x macro) |
| SHELL-4 | P1 | Shell & Motion | Split motion engines, conflated spatial vs. effects springs & instant `HoverLayer` | fixed & compiled (tests pass) |
| SHELL-5 | P2 | Shell & Motion | Top Bar overlays (`Library` card & `Outline` popover) use legacy borders & non-concentric radii | fixed & compiled (tests pass) |
| SET-1 | P0 | Settings & Controls | `Select` popover truncates active choice & has tight row rhythm | fixed & compiled (tests pass) |
| SET-2 | P1 | Settings & Controls | Dialog corner geometry & split top-bar break full-height M3 nav rail | verified (light + dark screenshot) |
| SET-3 | P1 | Settings & Controls | Disabled `Switch` reads as wrong-hue active toggle; dark row separation is low | verified (dark surface separation; Switch compiled) |
| SET-4 | P1 | Settings & Controls | `Reading width` connected group hover regression & `Interface size` clipped at fold | verified (above-the-fold fit in light + dark) |
| SET-5 | P2 | Settings & Controls | Square keyboard focus ring on circular accent swatches & low-contrast active dot | verified (light + dark screenshot) |
| EDIT-1 | P0 | Editor & Typography | Floating selection toolbar overlaps selected text vertically | fixed & compiled (tests pass) |
| EDIT-2 | P1 | Editor & Typography | Active mark disc & button geometry fail inside floating toolbar | fixed & compiled (tests pass) |
| EDIT-3 | P1 | Editor & Typography | Live TeX popover header hierarchy, non-interactive `Done` pill & gutter misalignment | fixed & compiled (tests pass) |
| EDIT-4 | P1 | Editor & Typography | Slash menu spring plate risks double-highlight & `cx.theme()` contrast drift | fixed & compiled (tests pass) |
| EDIT-5 | P2 | Editor & Typography | Asymmetric accent harmonization across Mermaid nodes & table headers | verified (Cobalt Diagrams + Green Tables screenshots) |

## Domain 1 — Shell, Geometry & Motion (`c_0b0383706f649009`)

### `SHELL-1` (P0) — Inset-Sheet Corner Pinching, Missing Top Margin & Bottom Clipping
- **Evidence:** `Welcome to markview.md` presses beside the top-left `22px` corner arc (`macro_sidebar_fab_sheet_light.png`/`_dark.png`). Right-edge `Edit` pill (`14px` radius) sits ~`5px` from top / ~`6px` from right inside `22px` sheet curve (`macro_mode_tabs_light.png`/`_dark.png`). Bottom document block slices off flush against the sheet edge (`macro_sheet_bottom_light.png`).
- **Code:** `crates/markview/src/workspace.rs:2922-2941` (omits `.pt(...)`, applies `.border_1().border_color(p.border.opacity(0.65))`, `RADIUS_SHEET = 22.0`); `crates/markview/src/sidebar.rs:344-358` (`pad_left`, `pr(px(6.))` inside `HEADER_HEIGHT = 38.0` at `workspace.rs:36`); `workspace.rs:1998-2009`.
- **Fix:** Drop the `1px` sheet border (pure tonal separation `p.bg` over `p.shell_bg`). Add uniform outer inset `pt(px(8.)).pr(px(8.)).pb(px(8.))` (and `pl(px(8.))` when collapsed). Raise `HEADER_HEIGHT` to `44–48px` with `px(14.)–px(16.)` horizontal padding for concentric clearance (`R_outer - R_inner = 6–8px`).

### `SHELL-2` (P1) — Homescreen Library Rows Show Raw Truncated Absolute Paths & Mixed Border Language
- **Evidence:** All 6 Library rows waste ~60% width on `/working_dir/c_eadd5b5df48caaf0...` (`macro_home_hero_light.png`/`_dark.png`). Hero pill dock uses `1px` hairline border + shadow vs borderless tonal Library stack below.
- **Code:** `crates/markview/src/workspace.rs:2483-2520`, `:2764-2772` (`short_dir` only collapses `dirs::home_dir()`), `:2418-2423`.
- **Fix:** Show only concise parent directory (last 1–2 path segments, right-aligned in `p.text_faint`, full path in hover tooltip). Remove `1px` border on hero pill dock.

### `SHELL-3` (P1) — Connected `Preview / Edit` Group Has Asymmetric Radius Morph & Height Mismatch
- **Evidence:** Inactive `Edit` segment's `6px` inner corner pinches against active `14px` pill across `3px` gap (`macro_mode_tabs_light.png`/`_dark.png`). `28px` group sits shorter than adjacent `~32–34px` circular buttons (`macro_topbar_library_dark.png`).
- **Code:** `crates/markview/src/workspace.rs:1882-1889` (`HEIGHT = 28.0`, `PILL_MORPH = 14.0`), `:1935` (`inner_r`), `:1949-1955` (`.when(chosen, |el| el.rounded(px(RADIUS_PILL)))` snaps incoming tab immediately).
- **Fix:** Remove `.when(chosen, ...)` so both tabs interpolate inner corner smoothly via `inner_r`. Bump inner radius to `8px` and align `HEIGHT` to `32px`.

### `SHELL-4` (P1) — Split Motion Engines, Conflated Spatial vs. Effects Springs & Instant `HoverLayer`
- **Code:** `crates/markview-markdown/src/spring.rs:21-29` (`340.0, 0.72`); `workspace.rs:647-648` (`outline_reveal`: `620.0, 0.86`; `mode_thumb`: `520.0, 0.8`, clamped at `:1932`); `outline.rs:147-154`; `motion.rs:58-72` (`drawer()` 240ms bounce 0.0 vs `spring()` 320ms bounce 0.15 on both geometry and opacity at `workspace.rs:2229`); `hover.rs:53-99` (`HoverLayer` teleports with zero interpolation). Reduced motion snaps properly in both engines.
- **Fix:** Separate spatial (`bounce: 0.15–0.20`, geometry only, don't pre-clamp overshoot) vs effects (`bounce: 0.0`, `150–200ms`, opacity/color) motion. Add `y`/height spring + opacity fade to `HoverLayer`.

### `SHELL-5` (P2) — Top Bar Overlays (`Library` Card & `Outline` Popover) Use Legacy Borders & Non-Concentric Radii
- **Evidence:** `16_topbar_overlays_dark.png` & `macro_topbar_library_dark.png`: `32px` pill rows (`R=16px`) inside `18px` bordered box with `6px` padding (`18-6=12px` effective radius). Close `X` tighter than left icons.
- **Code:** `workspace.rs:2258-2267`, `:2280-2285`, `:1604-1605`; `outline.rs:159-167`, `:260-269`.
- **Fix:** Remove `1px` border on both `recents-card` and `outline-panel`, upgrade to `RADIUS_SHEET` (`22px`) with `8px` inner padding (`22-8=14px`), and align `recents-card` header right padding to `pr(px(8.))`.

## Domain 2 — Settings & Controls (`c_dfcf9c1592e70f66`)

### `SET-1` (P0) — `Select` Popover Truncates Active Choice & Has Tight Row Rhythm
- **Evidence:** `08_settings_writing_select_dark.png` & `macro_settings_select_dark.png`: active first row truncates to `Same as the system (Engli...`. `Spelling and grammar` header (`11px`) sits tight above `28px` rows.
- **Code:** `crates/markview/src/select.rs:414` (fixed `235px` popover width), `:641` (fixed `200.0` trigger), `:527` (`.truncate()`), `:53-54` (`ROW_HEIGHT = 28.0`, `HEADER_HEIGHT = 26.0`); `appearance.rs:1943`.
- **Fix:** Dynamically measure widest shaped `Choice.name` (+ `tag` + `NAME_X` + padding), clamped to viewport margin, and bump `ROW_HEIGHT` to `34.0–36.0` with proportional header spacing.

### `SET-2` (P1) — Dialog Corner Geometry & Split Top-Bar Break Full-Height M3 Nav Rail
- **Evidence:** `05_settings_appearance_light.png` & `08_settings_writing_select_dark.png`: full-width `top_bar` in `p.bg` caps the top of the `p.shell_bg` nav rail before the `28px` top-left corner; outer `gpui-kit` dialog wrapper uses `theme.radius_lg = 18px` around `RADIUS_DIALOG = 28px`.
- **Code:** `crates/markview/src/appearance.rs:451-467`, `:1686-1709`, `:1787-1802`; `crates/markview-markdown/src/theme.rs:37,39,475`.
- **Fix:** Clear outer `gpui-kit` dialog surface border/bg (or match `RADIUS_DIALOG = 28.0`). Move `Settings` title header into `render_nav` so `p.shell_bg` rail runs continuously top-to-bottom.

### `SET-3` (P1) — Disabled `Switch` Reads as Wrong-Hue Active Toggle; Dark Row Separation Is Low
- **Evidence:** `08_settings_writing_select_dark.png`: disabled `Check grammar` renders muted steel-blue pill while `Check spelling` is off (clashes with violet accent). Dark `surface_card` (`#191b20`) on `bg` (`#131417`) is very subtle.
- **Code:** `appearance.rs:1385-1387`; `theme.rs:315,325-327`, `:490` (`c.primary = p.solid`).
- **Fix:** Lift dark `surface_card` to `#1d1f26`–`#1f2128` and `surface_raised` to `#282b33`. Style `Switch` checked state with `p.accent` and dim/desaturate disabled `Switch` / row.

### `SET-4` (P1) — `Reading width` Connected Group Hover Regression & `Interface size` Clipped at Fold
- **Evidence:** `05_settings_appearance_light.png`: `Interface size` row bisected at bottom of `720px` default dialog. Unselected segment hover drops solidity (`element_hover` replaces `surface_raised`).
- **Code:** `appearance.rs:847-969` (`:918`, `:924`), `:1254-1256`.
- **Fix:** Composite hover wash over `p.surface_raised` instead of replacing it. Slightly tighten miniature card height (`h(64)` → `h(54)`) or vertical padding on `Appearance` so `Interface size` fits cleanly above the fold.

### `SET-5` (P2) — Square Keyboard Focus Ring on Circular Accent Swatches & Low-Contrast Active Dot
- **Code:** `appearance.rs:1147,1161,1185` (`focus_ring(el, &p)` uses `RADIUS_CONTROL + 3.0 = 15px` rounded rect; dot is hardcoded `white()`).
- **Fix:** Use `focus_ring_rounded(el, &p, RADIUS_PILL)` on circular swatches and luminance-aware `p.on_accent` for the inner selected dot.

## Domain 3 — Editor Floating Chrome & Typography (`c_aef971159fd2a7b9`)

### `EDIT-1` (P0) — Floating Selection Toolbar Overlaps Selected Text Vertically
- **Evidence:** `09_editor_toolbar_light.png`, `10_editor_toolbar_dark.png`, `macro_toolbar_light.png`, `macro_toolbar_dark.png`: pill toolbar sits directly on top of `"a Notion-style editor the moment"`, obscuring x-height and ascenders.
- **Code:** `crates/markview-markdown/src/editor/toolbar.rs:175-176` (`Positioner::corner(Anchor::BottomLeft, position).margin(...)`), `:206-224` (`toolbar_anchor` returns `bounds.origin + Point::new(px(0.), -cx.editor_theme().rems(0.5))`).
- **Fix:** Fix conflicting `.margin(...)` / anchor math so toolbar clears `bounds.top()` by `10–12px` (and flips cleanly to `Anchor::TopLeft` below `bounds.bottom()` near viewport top).

### `EDIT-2` (P1) — Active Mark Disc & Button Geometry Fail Inside Floating Toolbar
- **Evidence:** `macro_toolbar_light.png` / `_dark.png`: no circular active disc visible around `B` inside the `primary_container` pill; all glyphs appear uniform outline/hollow.
- **Code:** `toolbar.rs:238-245`, `:591-604` (`toolbar_pill_wrap` wraps `gpui_kit` `Button::ghost().small()` which overrides foreground/bg internally). `editor/ui.rs:106-122` (`toolbar_button` unused).
- **Fix:** Replace `Button::ghost()` inside `mark_button`, `render_link_button`, `render_color_menu` with direct interactive circular disc elements (`size(px(28.))`, `rounded(px(RADIUS_PILL))`) owning their own `bg` (`p.accent`/`p.on_accent` dark, `p.bg`/`p.accent` light) and `hover` states. Equalize left/right pill padding (`pl(px(10.))` / `pr(px(8.))`).

### `EDIT-3` (P1) — Live TeX Popover Header Hierarchy, Non-Interactive `Done` Pill & Gutter Misalignment
- **Evidence:** `12_editor_tex_dark.png` & `macro_tex_popover_dark.png`: `Done` looks like a primary button but is a static `div` with no `on_click`; `Esc` competes as a pill; gutter `+` and `⋮⋮` float above the equation midline.
- **Code:** `crates/markview-markdown/src/edit/blocks.rs:132-194` (`source_block`), `crates/markview-markdown/src/editor/gutter.rs:84-93`.
- **Fix:** Wire `on_click` + `cursor_pointer()` + hover/press state on `"Done"` pill; style `"Esc"` as a subtle bordered keycap (`rounded(px(6.))`, `border_1()`); add faint header bottom divider/tighter gap; center gutter handles against rendered equation when editing source blocks.

### `EDIT-4` (P1) — Slash Menu Spring Plate Risks Double-Highlight & `cx.theme()` Contrast Drift
- **Code:** `crates/markview-markdown/src/editor/slash.rs:389-424,467-490,517-529,559-586`; `editor/ui.rs:85-103`.
- **Fix:** Replace `ui::menu_row`'s `secondary_container.opacity(0.55)` hover wash inside the spring-plate slash menu with a subtle `p.ink(0.05)` (or move `menu.selected` on hover). Replace `cx.theme().muted_foreground`/`foreground` with `p.text_muted`/`p.text`. Add `mt(rems(0.125))` above divider and soften border opacity to `0.35`.

### `EDIT-5` (P2) — Asymmetric Accent Harmonization Across Mermaid Nodes & Table Headers
- **Evidence:** `13_cobalt_diagrams_dark.png` (only decision diamond tinted, rectangles neutral gray), `15_green_tables_light.png` (table headers flat neutral gray next to tinted green inline code).
- **Code:** `crates/markview-markdown/src/render/mermaid.rs:44-70,188-192`; `crates/markview-markdown/src/edit/mod.rs:262` (`table_header_background = p.ink(0.03)`).
- **Fix:** Tint `table_header_background` with `p.accent.opacity(if p.dark { 0.09 } else { 0.06 })`. Give plain Mermaid rectangle strokes a whisper of accent (`theme.border_strong.blend(theme.accent.opacity(0.18))`).


---

# Round 2 Deep Design Audit Ledger (`272c235` baseline)

Independent captures, 3×–4× macro cutouts, and `reduce_motion=False` animation GIFs/filmstrips in `audit_r2/{shell,settings,editor}/`.

| ID | Priority | Domain | Title | Status |
|---|---|---|---|---|
| R2-SHELL-1 | P0 | Shell & Motion | Inset sheet corners destroyed (90° top corners + jagged bottom overhang) | verified |
| R2-SHELL-2 | P0 | Shell & Motion | `HoverLayer` wash completely invisible on sidebar library rows | verified |
| R2-SHELL-3 | P1 | Shell & Motion | Mismatched radii on adjacent `New file` (`RADIUS_CARD`) vs `Open` (`RADIUS_PILL`) | verified |
| R2-SHELL-4 | P1 | Shell & Motion | Docked sidebar breakpoint (`680px`) cramps narrow windows vs `roomy()` (`820px`) | verified |
| R2-SHELL-5 | P2 | Shell & Motion | Redundant `short_dir` + silent overflow on TopBar homescreen; `Edit` tooltip overlaps `mode-tabs` | verified |
| R2-SET-1 | P1 | Settings & Controls | Unclipped 90° square top-left corner on Settings dialog nav rail | verified |
| R2-SET-2 | P1 | Settings & Controls | Disabled dependent `Check grammar` switch appears visually ON (brighter than parent OFF) | verified |
| R2-SET-3 | P1 | Settings & Controls | `Appearance` tab slices `Motion` row in half above the fold at `720px` | verified |
| R2-SET-4 | P1 | Settings & Controls | Double-alpha ghosting during `Select` open + missing separator before first group | verified |
| R2-SET-5 | P2 | Settings & Controls | Desynchronized nav text color jump ahead of spring-sliding `nav_plate` pill | verified |
| R2-EDIT-1 | P1 | Editor & Typography | Weak selection highlight wash, delayed toolbar `POP_IN`, & active-`B` disc asymmetry | verified |
| R2-EDIT-2 | P1 | Editor & Typography | Slash menu frame-0 plate delay, gutter `+` focus handoff, & tight group header spacing | verified |
| R2-EDIT-3 | P1 | Editor & Typography | Live TeX popover lacks active equation focus frame & detached centered-block gutter | verified |
| R2-EDIT-4 | P2 | Editor & Typography | Table cell toolbar occludes row above, crowded top-left gutter, & faint header divider | verified |
| R2-EDIT-5 | P2 | Editor & Typography | Mermaid edge label pills look patched (`self.canvas` sticker vs `theme.bg`) | verified |
