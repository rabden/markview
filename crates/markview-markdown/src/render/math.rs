//! LaTeX math in Markdown: zatex lays formulas out, GPUI paints them.
//!
//! Ported from zeron's `crates/ui/src/markdown/math.rs` (MIT, (c) 2026 Wing).
//!
//! zatex's layout is linear in the font size, so every formula is laid out
//! once in ems and cached by source ([`formula`]); a frame scales it to the
//! element's font size and never lays out again. Glyphs paint natively
//! through GPUI's glyph atlas from the bundled math fonts — the rasterizer
//! and cache body text uses — and rules paint as quads.
//!
//! Inline math reuses the reserved-slot pattern of file-link glyphs: the
//! flattened text holds non-breaking spaces as wide as the formula, copy and
//! selection map the slot back to `$tex$`, and [`MathGlyphs`] paints the
//! formula over it on the line's baseline. Display math is the same kind of
//! one-line text element whose line box is the formula's height, so drags
//! cross it and copy yields `$$tex$$` like any paragraph.
//!
//! Glyphs name their font by index into zatex's fixed bundled table
//! ([`zatex::bundled::font_at`]) whichever face set them, so each font
//! registers and verifies once, when a glyph first needs it, and every face
//! paints through the same ids. Faces nobody uses are never parsed.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, FontId, GlobalElementId, GlyphId, Hsla,
    InspectorElementId, LayoutId, Pixels, Point, SharedString, TextLayout, TextRun, Window, point,
    px, size,
};
use zatex::bundled::Face;
use zatex::{Formula, Item};

use super::markdown::{FlatText, OffsetMap, OriginalText, range_rects};

/// Formulas kept laid out, across faces and styles: enough for every formula
/// on screen plus recent scrollback.
const CACHE_CAPACITY: usize = 4096;

/// Tallest inline formula, in ems of its text: a text element has one line
/// height, so a taller one would open every line of its paragraph.
pub(crate) const MAX_INLINE_EMS: f32 = 12.0;
/// The bytes those formulas may hold (sources plus laid-out items). Most are
/// a few hundred bytes, but a long valid source lays out to thousands of
/// items, so count alone doesn't bound memory.
const CACHE_MAX_BYTES: usize = 8 * 1024 * 1024;

/// The face a slot's spaces are shaped in. An NBSP's advance follows its
/// font, so pinning it to the bundled Geist makes a slot's width a fixed
/// number of ems, whatever the interface font (as composer chips do).
const SLOT_FAMILY: &str = "Geist";
const NBSP: char = '\u{00A0}';

/// Clear space above and below a display formula, inside its line box. With
/// the block gap around it, display math breathes like a short paragraph.
/// It's in the units of the text size, not the formula's: a larger math size
/// grows the formula, not the gap around it.
const DISPLAY_PAD_Y: f32 = 6.0;

/// How a surface sets math: the "Render math", "Math font" and "Math size"
/// settings . Disabled, inline math shows
/// its `$tex$` source as inline code and display math as a `math` code block
/// — the same fallbacks as source zatex can't render.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MathStyle {
    pub enabled: bool,
    pub face: Face,
    /// Percent of the surrounding text size.
    pub size: u16,
}

impl MathStyle {
    /// Formula size per unit of text size.
    pub fn scale(self) -> f32 {
        f32::from(self.size) / 100.0
    }
}

impl Default for MathStyle {
    fn default() -> Self {
        Self {
            enabled: true,
            face: Face::Fira,
            size: 100,
        }
    }
}

/// A formula painted over a reserved run of NBSPs. `range` is in displayed
/// text coordinates; `display` centers the formula in its line box instead
/// of setting it on the text baseline. `scale` is the formula's size per
/// unit of the element's font size ([`MathStyle::scale`]).
#[derive(Clone)]
pub struct MathSlot {
    pub range: Range<usize>,
    pub formula: Arc<Formula>,
    pub display: bool,
    pub scale: f32,
}

/// Laid-out formulas by face, style (`display`) and source, evicted least
/// recently used first once over either bound.
struct FormulaCache {
    entries: HashMap<(Face, bool), HashMap<Arc<str>, CachedFormula>>,
    /// Each entry's key by last use, so eviction pops the oldest without
    /// scanning.
    order: std::collections::BTreeMap<u64, (Face, bool, Arc<str>)>,
    bytes: usize,
    tick: u64,
    capacity: usize,
    max_bytes: usize,
}

struct CachedFormula {
    formula: Option<Arc<Formula>>,
    used: u64,
    bytes: usize,
}

impl FormulaCache {
    fn new(capacity: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: Default::default(),
            bytes: 0,
            tick: 0,
            capacity,
            max_bytes,
        }
    }

    /// zatex's options for `display`, sized in ems.
    fn options(display: bool) -> zatex::Options {
        if display {
            zatex::Options::display(1.0)
        } else {
            zatex::Options::inline(1.0)
        }
    }

    /// The cached result for `tex`, marked used: `Some(None)` for a cached
    /// error, `None` when it isn't cached yet.
    fn lookup(&mut self, tex: &str, display: bool, face: Face) -> Option<Option<Arc<Formula>>> {
        self.tick += 1;
        let tick = self.tick;
        let entry = self.entries.get_mut(&(face, display))?.get_mut(tex)?;
        if let Some(key) = self.order.remove(&entry.used) {
            self.order.insert(tick, key);
        }
        entry.used = tick;
        Some(entry.formula.clone())
    }

    /// Caches `formula` (laid out from `tex`, or `None` for an error) and
    /// returns what's now cached. Should another lookup have laid `tex` out
    /// meanwhile, the entry already there wins, so every caller shares one
    /// layout.
    fn insert(
        &mut self,
        tex: &str,
        display: bool,
        face: Face,
        formula: Option<Arc<Formula>>,
    ) -> Option<Arc<Formula>> {
        if let Some(cached) = self.lookup(tex, display, face) {
            return cached;
        }
        let tick = self.tick;
        let key: Arc<str> = tex.into();
        let bytes = key.len()
            + formula.as_ref().map_or(0, |formula| {
                formula.items.len() * std::mem::size_of::<Item>()
            });
        self.entries.entry((face, display)).or_default().insert(
            key.clone(),
            CachedFormula {
                formula: formula.clone(),
                used: tick,
                bytes,
            },
        );
        self.order.insert(tick, (face, display, key));
        self.bytes += bytes;
        while self.order.len() > self.capacity || self.bytes > self.max_bytes {
            let Some((_, (face, display, key))) = self.order.pop_first() else {
                break;
            };
            if let Some(entry) = self
                .entries
                .get_mut(&(face, display))
                .and_then(|entries| entries.remove(&key))
            {
                self.bytes -= entry.bytes;
            }
        }
        formula
    }

    /// [`Self::lookup`], laying `tex` out and caching it on a miss. Tests use
    /// this; [`formula`] does the same without holding the cache through the
    /// layout.
    #[cfg(test)]
    fn get(&mut self, tex: &str, display: bool, face: Face) -> Option<Arc<Formula>> {
        let options = Self::options(display);
        if tex.len() > options.max_bytes {
            return None;
        }
        if let Some(cached) = self.lookup(tex, display, face) {
            return cached;
        }
        let laid = lay_out(tex, face, &options);
        self.insert(tex, display, face, laid)
    }
}

/// `tex` laid out in `face`, or `None` on any error.
fn lay_out(tex: &str, face: Face, options: &zatex::Options) -> Option<Arc<Formula>> {
    zatex::bundled::layout(tex, face, options)
        .ok()
        .map(Arc::new)
}

/// The process-wide formula cache.
fn cache() -> std::sync::MutexGuard<'static, FormulaCache> {
    static CACHE: LazyLock<Mutex<FormulaCache>> =
        LazyLock::new(|| Mutex::new(FormulaCache::new(CACHE_CAPACITY, CACHE_MAX_BYTES)));
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `tex` laid out in `face` in ems (1.0 = the surrounding font size), or
/// `None` when zatex can't render it faithfully — the caller shows the
/// source instead. Errors are cached like formulas, so a malformed formula
/// isn't re-parsed every frame either.
///
/// The cache is only held to look up and to insert, never through a layout,
/// so one slow formula doesn't stall every other lookup (and the window)
/// behind it. Two threads missing on the same source may both lay it out;
/// the first to insert wins and both return its layout.
pub(crate) fn formula(tex: &str, display: bool, face: Face) -> Option<Arc<Formula>> {
    formula_with(tex, display, face, lay_out)
}

/// [`formula`] laying out with `lay_out`.
fn formula_with(
    tex: &str,
    display: bool,
    face: Face,
    lay_out: impl FnOnce(&str, Face, &zatex::Options) -> Option<Arc<Formula>>,
) -> Option<Arc<Formula>> {
    let options = FormulaCache::options(display);
    // zatex refuses these without parsing; keeping the key would hold the
    // whole oversized source for nothing.
    if tex.len() > options.max_bytes {
        return None;
    }
    if let Some(cached) = cache().lookup(tex, display, face) {
        return cached;
    }
    let laid = lay_out(tex, face, &options);
    cache().insert(tex, display, face, laid)
}

/// The advance of Geist's NBSP in ems: the unit a slot is measured in.
fn nbsp_em() -> f32 {
    static NBSP_EM: OnceLock<f32> = OnceLock::new();
    *NBSP_EM.get_or_init(|| {
        crate::theme::bundled_fonts()
            .next()
            .and_then(|data| ttf_parser::Face::parse(data, 0).ok())
            .and_then(|face| {
                let advance = face.glyph_hor_advance(face.glyph_index(NBSP)?)?;
                Some(f32::from(advance) / f32::from(face.units_per_em()))
            })
            // Geist's own value, should the bundled face ever fail to parse.
            .unwrap_or(0.25)
    })
}

/// How many fonts glyphs can name ([`zatex::bundled::FONTS`]).
const FONTS: usize = zatex::bundled::FONTS as usize;

/// The horizontal extent `formula` paints over, in ems from its origin: its
/// advance box widened to everything it paints (zatex's `left`/`right`
/// cover every glyph's ink and rule), so negative space or an overhang never
/// paints past its slot. O(1), as it's asked every frame per formula.
pub(crate) fn span(formula: &Formula) -> Range<f32> {
    formula.left.min(formula.width).min(0.0)..formula.right.max(formula.width).max(0.0)
}

/// The widest (and tallest) a formula may set, in ems of the surrounding
/// text, math size included. zatex already refuses formulas wider than
/// [`zatex::Options::max_width`] (2000 em, so 4000 at the largest math size);
/// this is the second line of defence, so a slot never grows into
/// a string GPUI shapes every frame on surfaces that don't cache layout. At
/// Geist's quarter-em NBSP it's at most ~32K spaces (64 KB).
const MAX_SLOT_EMS: f32 = 8192.0;

/// The NBSPs that reserve room for `formula` set at `scale`: whole spaces
/// covering all it paints, rounded up so it never overlaps its neighbors; it
/// centers in the slack. NBSPs are word characters to GPUI's wrapper, so a
/// slot only splits across rows when it (with any text glued to it) is wider
/// than the column.
///
/// `None` when the formula is too big to set (past [`MAX_SLOT_EMS`], or with
/// a non-finite extent): the caller shows its source instead, as for one
/// zatex can't render.
pub(crate) fn slot_text(formula: &Formula, scale: f32) -> Option<String> {
    let span = span(formula);
    // `span` skips a NaN advance (`min`/`max` ignore NaN), so check it here.
    let width = if formula.width.is_finite() {
        (span.end - span.start) * scale
    } else {
        f32::NAN
    };
    let height = formula.height() * scale;
    // NaN fails every comparison, so it's rejected too.
    let fits = |ems: f32| (0.0..=MAX_SLOT_EMS).contains(&ems);
    if !(fits(width) && fits(height.abs())) {
        return None;
    }
    let count = (width / nbsp_em()).ceil().max(1.0) as usize;
    Some(std::iter::repeat_n(NBSP, count).collect())
}

/// The font a slot shapes in (see [`SLOT_FAMILY`]).
pub(crate) fn slot_font() -> gpui_kit::Font {
    gpui_kit::font(SLOT_FAMILY)
}

/// The line height, in the same units as `size`, that keeps a text
/// element's inline formulas inside their line boxes. GPUI sets a line's
/// baseline `(ascent - descent) / 2` below the box's middle, taking ascent
/// and descent as the maxima over the fonts of that line's runs, so a
/// formula fits when the box's half-height covers its ascent above that
/// point and its descent below it. The line height is the element's, so a
/// tall formula (fraction, stacked scripts) opens every line of its
/// paragraph; paragraphs without one keep their rhythm.
pub(crate) fn line_height(flat: &FlatText, line_height: f32, size: f32, window: &Window) -> f32 {
    let text_system = window.text_system();
    line_height_with(flat, line_height, size, |font| {
        let id = text_system.resolve_font(font);
        (
            f32::from(text_system.ascent(id, px(1.0))),
            -f32::from(text_system.descent(id, px(1.0))),
        )
    })
}

/// [`line_height`] with font metrics (ascent, descent in ems) from `metrics`.
fn line_height_with(
    flat: &FlatText,
    line_height: f32,
    size: f32,
    mut metrics: impl FnMut(&gpui_kit::Font) -> (f32, f32),
) -> f32 {
    if flat.math.iter().all(|slot| slot.display) {
        return line_height;
    }
    let mut half = 0.0f32;
    // One forward pass over lines, inline slots (by position) and runs:
    // hard-broken lines of formulas must not cost lines × slots per render.
    let mut slots: Vec<&MathSlot> = flat.math.iter().filter(|slot| !slot.display).collect();
    slots.sort_by_key(|slot| slot.range.start);
    let mut next_slot = 0;
    let (mut first_run, mut first_run_at) = (0, 0);
    let mut start = 0;
    for line in flat.text.split('\n') {
        let range = start..start + line.len();
        start = range.end + 1;
        while next_slot < slots.len() && slots[next_slot].range.start < range.start {
            next_slot += 1;
        }
        let begin = next_slot;
        while next_slot < slots.len() && range.contains(&slots[next_slot].range.start) {
            next_slot += 1;
        }
        let line_slots = &slots[begin..next_slot];
        if line_slots.is_empty() {
            continue;
        }
        while first_run < flat.runs.len() && first_run_at + flat.runs[first_run].len <= range.start
        {
            first_run_at += flat.runs[first_run].len;
            first_run += 1;
        }
        let (mut ascent, mut descent) = (0.0f32, 0.0f32);
        let mut at = first_run_at;
        for run in &flat.runs[first_run..] {
            if at >= range.end {
                break;
            }
            let run_range = at..at + run.len;
            at = run_range.end;
            if run_range.end > range.start {
                let (run_ascent, run_descent) = metrics(&run.font);
                ascent = ascent.max(run_ascent);
                descent = descent.max(run_descent);
            }
        }
        let lift = (ascent - descent) / 2.0;
        for slot in line_slots {
            let (ascent, descent) = (
                slot.formula.ascent * slot.scale,
                slot.formula.descent * slot.scale,
            );
            half = half.max((ascent - lift).max(descent + lift));
        }
    }
    line_height.max((2.0 * half * size).ceil())
}

/// The line box a display formula set at `scale` sits centered in, in the
/// units of `size`.
pub(crate) fn display_line_height(
    formula: &Formula,
    scale: f32,
    size: f32,
    line_height: f32,
) -> f32 {
    line_height.max((formula.height() * scale * size + 2.0 * DISPLAY_PAD_Y).ceil())
}

/// A display formula as one line of text: its slot shows the formula, and
/// copy and selection read the source as `$$tex$$`. `None` when the formula
/// is too big to set ([`slot_text`]).
pub(crate) fn display_flat(
    tex: &str,
    formula: Arc<Formula>,
    scale: f32,
    color: Hsla,
) -> Option<FlatText> {
    let text = slot_text(&formula, scale)?;
    let source = format!("$${tex}$$");
    let range = 0..text.len();
    Some(FlatText {
        original: Some(OriginalText {
            offsets: OffsetMap {
                omissions: vec![(0..source.len(), range.clone())],
            },
            text: source.into(),
        }),
        runs: vec![TextRun {
            len: text.len(),
            font: slot_font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }],
        text: text.into(),
        links: Vec::new(),
        code_ranges: Vec::new(),
        math: vec![MathSlot {
            range,
            formula,
            display: true,
            scale,
        }],
    })
}

/// The paint color of the text run covering byte `at`.
pub(crate) fn color_at(runs: &[TextRun], at: usize) -> Option<Hsla> {
    let mut end = 0;
    runs.iter().find_map(|run| {
        end += run.len;
        (at < end).then_some(run.color)
    })
}

/// The bundled math fonts' GPUI ids, by glyph font index: `None` until a
/// glyph first needs the font, then what [`register`] made of it. A font
/// that fails verification stays `Some(None)` and its glyphs paint as
/// outlines from the bundled data, never through some other copy of the
/// family whose glyph ids might differ.
#[derive(Default)]
struct MathFonts([Option<Option<FontId>>; FONTS]);

impl gpui_kit::Global for MathFonts {}

impl MathFonts {
    /// `font`'s id, registered through `register` the first time it's asked
    /// for. `None` paints outlines.
    fn id(
        &mut self,
        font: u8,
        register: impl FnOnce(&'static zatex::MathFont) -> Option<FontId>,
    ) -> Option<FontId> {
        *self
            .0
            .get_mut(usize::from(font))?
            .get_or_insert_with(|| register(zatex::bundled::font_at(font)))
    }
}

/// Registers `font` with the text system and resolves it by family; `None`
/// unless what resolves is the bundled bytes (see [`is_bundled_face`]).
fn register(
    text_system: &gpui_kit::WindowTextSystem,
    font: &'static zatex::MathFont,
) -> Option<FontId> {
    if let Err(error) = text_system.add_fonts(vec![Cow::Borrowed(font.data())]) {
        eprintln!("markview: failed to register a bundled math font: {error}");
    }
    let family = family_name(font.data())?;
    let id = text_system.resolve_font(&gpui_kit::font(family.clone()));
    let bundled = is_bundled_face(text_system, id, &family, font.data());
    if !bundled {
        eprintln!("markview: math font {family} resolved to another copy; painting outlines");
    }
    bundled.then_some(id)
}

fn math_font_id(font: u8, window: &Window, cx: &mut App) -> Option<FontId> {
    cx.default_global::<MathFonts>()
        .id(font, |data| register(window.text_system(), data))
}

/// Whether `id` shapes like `data`: a spread of the face's characters, laid
/// out in `family`, must come back in `id` with the glyph ids `data` maps
/// them to. A system copy of another version (macOS ships STIX Two Math)
/// renumbers glyphs, which this catches.
fn is_bundled_face(
    text_system: &gpui_kit::WindowTextSystem,
    id: FontId,
    family: &str,
    data: &[u8],
) -> bool {
    let Ok(face) = ttf_parser::Face::parse(data, 0) else {
        return false;
    };
    let mut chars = Vec::new();
    if let Some(cmap) = face.tables().cmap {
        for subtable in cmap.subtables {
            if subtable.is_unicode() {
                subtable.codepoints(|code| chars.extend(char::from_u32(code)));
            }
        }
    }
    // Latin, Greek, arrows and operators: what math sets, and what shapes
    // one glyph per character. (Some faces carry Indic marks, which reorder
    // and combine.)
    chars.retain(|c| {
        c.is_ascii_alphanumeric()
            || ('\u{0391}'..='\u{03C9}').contains(c)
            || ('\u{2190}'..='\u{22FF}').contains(c)
    });
    chars.sort_unstable();
    chars.dedup();
    if chars.is_empty() {
        return false;
    }
    let step = chars.len().div_ceil(32);
    // Spaced apart, so no ligature or contextual form can stand in.
    let text: String = chars.iter().step_by(step).flat_map(|&c| [c, ' ']).collect();
    let run = TextRun {
        len: text.len(),
        font: gpui_kit::font(family.to_owned()),
        color: gpui_kit::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = text_system.layout_line(&text, px(16.0), &[run], None);
    let mut checked = 0;
    for run in &line.runs {
        for glyph in &run.glyphs {
            let Some(c) = text[glyph.index..].chars().next() else {
                return false;
            };
            if c == ' ' {
                continue;
            }
            let expected = face.glyph_index(c).map(|glyph| u32::from(glyph.0));
            if run.font_id != id || expected != Some(glyph.id.0) {
                return false;
            }
            checked += 1;
        }
    }
    checked > 0
}

/// The family name a text system selects `data` by.
fn family_name(data: &[u8]) -> Option<String> {
    let face = ttf_parser::Face::parse(data, 0).ok()?;
    let names = face.names();
    [
        ttf_parser::name_id::TYPOGRAPHIC_FAMILY,
        ttf_parser::name_id::FAMILY,
    ]
    .into_iter()
    .find_map(|id| {
        names
            .into_iter()
            .filter(|name| name.name_id == id && name.is_unicode())
            .find_map(|name| name.to_string())
    })
}

/// Paint `formula` with its baseline's left end at `origin`, scaled from
/// ems to `font_size`.
pub(crate) fn paint_formula(
    formula: &Formula,
    origin: Point<Pixels>,
    font_size: Pixels,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let scale = f32::from(font_size);
    // Glyphs of a face the text system can't vouch for, as filled outlines.
    let mut outlines: Option<OutlineSink> = None;
    // Thin rules (fraction bars) keep at least one device pixel; a quad
    // snapped to zero height would vanish.
    let min_rule = 1.0 / window.scale_factor();
    for item in &formula.items {
        match *item {
            Item::Glyph {
                font,
                glyph,
                x,
                y,
                size,
            } => {
                let at = point(origin.x + px(x * scale), origin.y + px(y * scale));
                if let Some(font_id) = math_font_id(font, window, cx) {
                    window
                        .paint_glyph(
                            at,
                            font_id,
                            GlyphId(u32::from(glyph)),
                            px(size * scale),
                            color,
                        )
                        .ok();
                } else {
                    let sink = outlines.get_or_insert_with(OutlineSink::default);
                    zatex::bundled::font_at(font).outline(
                        glyph,
                        size * scale,
                        at.x.into(),
                        at.y.into(),
                        sink,
                    );
                }
            }
            Item::Rule {
                x,
                y,
                width,
                height,
            } => window.paint_quad(gpui_kit::fill(
                Bounds::new(
                    point(origin.x + px(x * scale), origin.y + px(y * scale)),
                    size(px(width * scale), px((height * scale).max(min_rule))),
                ),
                color,
            )),
        }
    }
    if let Some(sink) = outlines
        && let Ok(path) = sink.0.build()
    {
        window.paint_path(path, color);
    }
}

/// Glyph outlines into one path, filled non-zero as fonts are drawn.
struct OutlineSink(gpui_kit::PathBuilder);

impl Default for OutlineSink {
    fn default() -> Self {
        Self(gpui_kit::PathBuilder::fill().with_style(gpui_kit::PathStyle::Fill(
            gpui_kit::FillOptions::default().with_fill_rule(gpui_kit::FillRule::NonZero),
        )))
    }
}

impl zatex::PathSink for OutlineSink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(point(px(x), px(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(point(px(x), px(y)));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.curve_to(point(px(x), px(y)), point(px(x1), px(y1)));
    }
    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_bezier_to(
            point(px(x), px(y)),
            point(px(x1), px(y1)),
            point(px(x2), px(y2)),
        );
    }
    fn close(&mut self) {
        self.0.close();
    }
}

/// Paints each slot's formula over the shaped text: centered in the slot's
/// reserved width, on its line's baseline (inline) or centered in the line
/// box (display). The NBSPs underneath keep layout, selection and copy.
pub(crate) struct MathGlyphs {
    pub id: SharedString,
    pub child: AnyElement,
    pub layout: TextLayout,
    /// Each slot with the paint color of the run it replaces (veil included).
    pub slots: Vec<(MathSlot, Hsla)>,
}

impl gpui_kit::IntoElement for MathGlyphs {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

/// One formula placed for paint: its baseline origin, font size and color.
type Placed = (Arc<Formula>, Point<Pixels>, Pixels, Hsla);

impl Element for MathGlyphs {
    type RequestLayoutState = ();
    type PrepaintState = Vec<Placed>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone().into())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Placed> {
        self.child.prepaint(window, cx);
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        let line_height = self.layout.line_height();
        let mut placed = Vec::with_capacity(self.slots.len());
        for (slot, color) in &self.slots {
            // The row holding the slot's start. A slot only splits when it's
            // wider than its column (see `slot_text`); the formula then sets
            // from the slot's start and runs on past the row's end, never
            // back over the text before it.
            let rects = range_rects(&self.layout, &slot.range, 0.0, 0.0);
            let Some(&rect) = rects.first() else {
                continue;
            };
            let Some(line) = self.layout.line_layout_for_index(slot.range.start) else {
                continue;
            };
            let formula = &slot.formula;
            // What it paints, not its advance (negative space can shrink
            // that below zero).
            let span = span(formula);
            let mut math_size = font_size * slot.scale;
            // Wider than the room from its slot to the element's edge (a
            // slot that wrapped, a column narrower than the formula): shrink
            // it to fit, as nothing beside a formula may be painted over.
            let room = f32::from(bounds.origin.x + bounds.size.width - rect.origin.x);
            // No room left on its row (a slot past the element's edge):
            // nothing it painted could stay inside, so it isn't painted.
            if room <= 0.0 {
                continue;
            }
            let wide = f32::from(math_size) * (span.end - span.start);
            if wide > room {
                math_size *= room / wide;
            }
            let baseline = if slot.display {
                rect.origin.y
                    + (line_height - math_size * formula.height()) / 2.0
                    + math_size * formula.ascent
            } else {
                // GPUI's own baseline for this row (see `line_height`).
                let line = &line.unwrapped_layout;
                rect.origin.y + (line_height - line.ascent - line.descent) / 2.0 + line.ascent
            };
            // Centered in the slot's slack by what it paints.
            let scale = f32::from(math_size);
            // Never past the room left: centering in a slot wider than the
            // row can't push the formula over the element's edge.
            let painted = scale * (span.end - span.start);
            let slack = if rects.len() == 1 {
                ((f32::from(rect.size.width) - painted).max(0.0) / 2.0)
                    .min((room - painted).max(0.0))
            } else {
                0.0
            };
            let x = rect.origin.x + px(slack - scale * span.start);
            placed.push((formula.clone(), point(x, baseline), math_size, *color));
        }
        placed
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        placed: &mut Vec<Placed>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        for (formula, origin, font_size, color) in placed.iter() {
            paint_formula(formula, *origin, *font_size, *color, window, cx);
        }
    }
}

