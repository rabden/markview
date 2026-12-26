//! What the document view draws beyond text: the shared chrome every block
//! is dressed in (list markers, checkboxes, toggle chevrons, callouts, the
//! code frame), display math typeset by zatex, Mermaid diagrams drawn by
//! mermaid-rs-renderer on a background thread, and Markdown the block model
//! keeps as source (HTML, footnotes…), drawn from zeron's block parser.
//!
//! There is no second document view: Preview and Edit are the same
//! [`crate::edit::MarkdownEditor`], and these pieces are drawn by its blocks
//! the same way in both modes.

pub mod image;
pub use image::clear_image_cache;
mod math;
pub mod markdown;
pub mod mermaid;
mod selection;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gpui_kit::component::highlighter::SyntaxHighlighter;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, EntityId, HighlightStyle, Image, RenderImage, ImageFormat, ImageSource, ObjectFit, SharedString, Window, div, img, px,
    relative,
};
use crate::parse::parser::{InlineImage, Length, parse_full};

use crate::theme::Palette;
use markdown::{Highlight, RenderOptions};

#[derive(Clone)]
struct Diagram {
    /// markview: decoded here rather than by GPUI's asset cache, which
    /// never lets a picture go; see `release_unshown_diagrams`.
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
}

const MAX_EDITOR_DIAGRAMS: usize = 6;
static DIAGRAM_CACHE_EPOCH: AtomicU64 = AtomicU64::new(0);
static DIAGRAM_TOUCH_GEN: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// Diagrams drawn for the editor's Mermaid blocks, by appearance and
    /// source. `None` while one is being drawn.
    static EDITOR_DIAGRAMS: RefCell<HashMap<(bool, String), Option<Result<Diagram, String>>>> =
        RefCell::new(HashMap::new());
    /// Monotonic touch generation per diagram key for oldest-first eviction.
    static DIAGRAM_ORDER: RefCell<HashMap<(bool, String), u64>> =
        RefCell::new(HashMap::new());
    /// markview: the views that drew each diagram.
    static DIAGRAMS_DRAWN_BY: RefCell<HashMap<(bool, String), HashSet<EntityId>>> =
        RefCell::new(HashMap::new());
}

/// markview: let go of the textures of diagrams dropped from the cache.
fn drop_diagrams(
    dropped: impl IntoIterator<Item = Option<Result<Diagram, String>>>,
    mut window: Option<&mut Window>,
    cx: &mut App,
) {
    for diagram in dropped {
        if let Some(Ok(diagram)) = diagram {
            cx.drop_image(diagram.image, window.as_deref_mut());
        }
    }
}

/// Immediately evict all cached Mermaid raster diagrams and drop their GPU textures.
pub fn clear_diagram_cache(window: Option<&mut Window>, cx: &mut App) {
    DIAGRAM_CACHE_EPOCH.fetch_add(1, Ordering::AcqRel);
    let dropped: Vec<_> = EDITOR_DIAGRAMS.with(|c| {
        let mut map = c.borrow_mut();
        let vals: Vec<_> = map.drain().map(|(_, v)| v).collect();
        map.shrink_to_fit();
        vals
    });
    DIAGRAM_ORDER.with(|c| {
        let mut map = c.borrow_mut();
        map.clear();
        map.shrink_to_fit();
    });
    DIAGRAMS_DRAWN_BY.with(|c| {
        let mut map = c.borrow_mut();
        map.clear();
        map.shrink_to_fit();
    });
    drop_diagrams(dropped, window, cx);
}

/// markview: drop every diagram no open document drew (see
/// [`image::view_closed`]).
pub(crate) fn release_unshown_diagrams(cx: &mut App) {
    let unshown: Vec<(bool, String)> = DIAGRAMS_DRAWN_BY.with(|drawn| {
        let mut drawn = drawn.borrow_mut();
        let mut unshown = Vec::new();
        drawn.retain(|key, views| {
            views.retain(image::view_is_open);
            if views.is_empty() {
                unshown.push(key.clone());
            }
            !views.is_empty()
        });
        unshown
    });
    let dropped: Vec<_> = EDITOR_DIAGRAMS.with(|d| {
        let mut d = d.borrow_mut();
        unshown.iter().filter_map(|key| d.remove(key)).collect()
    });
    DIAGRAM_ORDER.with(|o| {
        let mut o = o.borrow_mut();
        for key in &unshown {
            o.remove(key);
        }
    });
    drop_diagrams(dropped, None, cx);
}

thread_local! {
    /// Raw blocks' sources, parsed and laid out, so a frame that draws one
    /// again does not parse it again.
    static FOLDED: RefCell<HashMap<u64, Rc<crate::parse::BlockTree>>> = RefCell::new(HashMap::new());
}

/// `source` parsed, with its HTML laid out; cached by content.
fn folded(source: &str) -> Rc<crate::parse::BlockTree> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    let key = hasher.finish();
    if let Some(tree) = FOLDED.with(|cache| cache.borrow().get(&key).cloned()) {
        return tree;
    }
    let tree = Rc::new(crate::parse::parser::group_details(parse_full(source)));
    FOLDED.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 512 {
            cache.clear();
        }
        cache.insert(key, tree.clone());
    });
    tree
}

/// Math as the appearance settings ask: whether it renders at all, and at
/// what percent of the text around it.
pub fn math_style(theme: &Palette) -> math::MathStyle {
    math::MathStyle {
        enabled: theme.math_enabled,
        size: theme.math_scale,
        ..Default::default()
    }
}

/// What a math or Mermaid block's source renders to, drawn by the preview's
/// own renderer so the editor shows exactly what Preview will.
pub(crate) fn render_for_editor(
    kind: &str,
    source: &str,
    context: &crate::edit::blocks::RenderContext,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let theme = Palette::of(cx).clone();
    match kind {
        crate::edit::markdown::kinds::MATH => {
            let mut opts = RenderOptions::new("editor-math".into(), 0);
            opts.math = math::MathStyle { enabled: true, size: theme.math_scale, ..Default::default() };
            let id = {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                source.hash(&mut hasher);
                hasher.finish() as usize
            };
            Some(div().w_full().py(px(12.)).child(markdown::render_math_block(source, id, &opts, &theme)).into_any_element())
        }
        crate::edit::markdown::kinds::MERMAID => {
            let key = (theme.dark, source.to_string());
            let view = window.current_view();
            let touch_gen = DIAGRAM_TOUCH_GEN.fetch_add(1, Ordering::Relaxed);
            DIAGRAM_ORDER.with(|order| {
                order.borrow_mut().insert(key.clone(), touch_gen);
            });
            DIAGRAMS_DRAWN_BY.with(|drawn| {
                let mut drawn = drawn.borrow_mut();
                match drawn.get_mut(&key) {
                    Some(views) => {
                        views.insert(view);
                    }
                    None => {
                        drawn.insert(key.clone(), HashSet::from([view]));
                    }
                }
            });
            let cached = EDITOR_DIAGRAMS.with(|d| d.borrow().get(&key).cloned());
            match cached {
                Some(Some(Ok(diagram))) => Some(diagram_element(&diagram, &theme)),
                Some(Some(Err(error))) => Some(
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(12.))
                        .text_color(theme.danger)
                        .child(SharedString::from(error))
                        .into_any_element(),
                ),
                Some(None) => None,
                None => {
                    let dropped: Vec<_> = EDITOR_DIAGRAMS.with(|d| {
                        let mut d = d.borrow_mut();
                        let mut dropped = Vec::new();
                        let mut evicted_keys = Vec::new();
                        if d.len() >= MAX_EDITOR_DIAGRAMS {
                            let shown: HashSet<(bool, String)> =
                                DIAGRAMS_DRAWN_BY.with(|drawn| drawn.borrow().keys().cloned().collect());
                            let gone: Vec<_> = d.keys().filter(|k| !shown.contains(*k)).cloned().collect();
                            for k in gone {
                                if let Some(val) = d.remove(&k) {
                                    dropped.push(val);
                                    evicted_keys.push(k);
                                }
                            }
                        }
                        while d.len() >= MAX_EDITOR_DIAGRAMS {
                            let oldest_key = DIAGRAM_ORDER.with(|order| {
                                let order = order.borrow();
                                d.keys()
                                    .filter(|k| *k != &key)
                                    .min_by_key(|k| order.get(*k).copied().unwrap_or(0))
                                    .cloned()
                            });
                            let Some(oldest_key) = oldest_key else {
                                break;
                            };
                            if let Some(val) = d.remove(&oldest_key) {
                                dropped.push(val);
                                evicted_keys.push(oldest_key);
                            }
                        }
                        if !evicted_keys.is_empty() {
                            DIAGRAM_ORDER.with(|order| {
                                let mut order = order.borrow_mut();
                                for k in &evicted_keys {
                                    order.remove(k);
                                }
                            });
                            DIAGRAMS_DRAWN_BY.with(|drawn| {
                                let mut drawn = drawn.borrow_mut();
                                for k in &evicted_keys {
                                    drawn.remove(k);
                                }
                            });
                        }
                        d.insert(key.clone(), None);
                        dropped
                    });
                    drop_diagrams(dropped, Some(window), cx);
                    let palette = mermaid::Palette::from_theme(&theme);
                    let svg_renderer = cx.svg_renderer();
                    let epoch = DIAGRAM_CACHE_EPOCH.load(Ordering::Acquire);
                    let job = cx
                        .background_executor()
                        .spawn(async move { draw_diagram(&key.1, &palette, svg_renderer) });
                    let key2 = (theme.dark, source.to_string());
                    cx.spawn(async move |cx| {
                        let result = job.await;
                        if DIAGRAM_CACHE_EPOCH.load(Ordering::Acquire) != epoch {
                            if let Ok(diagram) = result {
                                let _ = cx.update(|cx| {
                                    cx.drop_image(diagram.image, None);
                                });
                            }
                            return;
                        }
                        EDITOR_DIAGRAMS.with(|d| d.borrow_mut().insert(key2, Some(result)));
                        let _ = cx.update(|cx| cx.refresh_windows());
                    })
                    .detach();
                    None
                }
            }
        }
        crate::edit::markdown::kinds::RAW => {
            // Markdown the block editor has no block for (HTML, footnotes, a
            // list item holding code…), drawn by the same renderer.
            let tree = folded(source);
            if tree.blocks.is_empty() {
                return None;
            }
            let mut opts = RenderOptions::new("editor-raw".into(), 0);
            opts.math = math_style(&theme);
            // Links follow on a click while reading; while editing a click
            // opens the block's source instead.
            if !context.editable {
                opts.link = Some(Rc::new(|url: &str, _: &mut Window, cx: &mut App| {
                    // Only web pages and mail go to the system: any other
                    // scheme could start a program from a click.
                    if is_web_link(url) {
                        cx.open_url(url);
                    }
                }));
            }
            let base = context.base.clone();
            let link = opts.link.clone();
            opts.image = Some(Rc::new(move |image: &InlineImage, id: SharedString, theme: &Palette| {
                image_element(image, id, base.as_deref(), link.clone(), theme)
            }));
            let syntax = theme.syntax.clone();
            opts.highlight = Some(Rc::new(move |language: Option<&str>, code: &str| {
                let language = language?;
                Some(highlighted(language, code, &syntax))
            }));
            let id = {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                source.hash(&mut hasher);
                (hasher.finish() % 1_000_000) as usize
            };
            Some(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(theme.md_text_size * markdown::BLOCK_GAP_EMS))
                    .children(tree.blocks.iter().enumerate().map(|(i, top)| {
                        markdown::render_block(&top.block, id * 10 + i, &opts, &theme, window)
                    }))
                    .into_any_element(),
            )
        }
        _ => None,
    }
}

/// Whether a link may be handed to the system's opener: a web page or a
/// mail address, nothing else.
pub fn is_web_link(url: &str) -> bool {
    let url = url.trim_start();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| url.get(..scheme.len()).is_some_and(|head| head.eq_ignore_ascii_case(scheme)))
}

/// `%XX` escapes decoded, as a link's path is written. Text that isn't a
/// valid escape stays as it is, and so does the whole input when decoding
/// would not give UTF-8.
pub fn percent_decode(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('%') {
        return text.into();
    }
    match String::from_utf8(percent_decode_bytes(text)) {
        Ok(decoded) => decoded.into(),
        Err(_) => text.into(),
    }
}

/// [`percent_decode`] as bytes, which needn't be UTF-8.
pub fn percent_decode_bytes(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
        match (bytes[at], bytes.get(at + 1).copied().and_then(hex), bytes.get(at + 2).copied().and_then(hex)) {
            (b'%', Some(high), Some(low)) => {
                out.push(high << 4 | low);
                at += 3;
            }
            (byte, _, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    out
}

/// The local file a link or image source names, if it names one: a
/// `file://` URL (empty host or `localhost`) or a path, with its `?query`
/// and `#fragment` dropped and its escapes decoded, a relative one against
/// `base`. `None` for a URL of any other scheme.
pub fn local_path(src: &str, base: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let src = src.trim();
    let rest = match src.get(..7) {
        Some(head) if head.eq_ignore_ascii_case("file://") => {
            let rest = &src[7..];
            let host_end = rest.find('/').unwrap_or(rest.len());
            let host = &rest[..host_end];
            if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) {
                return None;
            }
            &rest[host_end..]
        }
        _ if src.contains("://") || has_scheme(src) => return None,
        _ => src,
    };
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    if rest.is_empty() {
        return None;
    }
    let path = std::path::PathBuf::from(percent_decode(rest).into_owned());
    Some(match base {
        Some(base) if path.is_relative() => base.join(path),
        _ => path,
    })
}

/// Whether `src` opens with a URL scheme without `//` (`data:`, `mailto:`,
/// `javascript:`): letters, then digits, `+`, `-` or `.`, then `:`. A
/// one-letter scheme is a Windows drive, not a scheme.
fn has_scheme(src: &str) -> bool {
    let Some(colon) = src.find(':') else { return false };
    let scheme = &src[..colon];
    scheme.len() > 1
        && scheme.as_bytes()[0].is_ascii_alphabetic()
        && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

/// Where an image's file is, for drawing it: a web URL as it is, a
/// `data:` URI decoded, and a path or `file://` URL as a file, a relative
/// one against the document's folder.
fn image_source(src: &str, base: Option<&str>) -> ImageSource {
    let src = src.trim();
    if image::is_data_uri(src) {
        // Decoded by `image::DocImageLoader`, which knows `data:`.
        return ImageSource::Resource(gpui_kit::Resource::Uri(src.to_string().into()));
    }
    match local_path(src, base.map(std::path::Path::new)) {
        Some(path) => path.into(),
        None if src.contains("://") => src.to_string().into(),
        None => std::path::PathBuf::new().into(),
    }
}

/// An image in a block kept as source (an HTML `<img>`, a badge), at the
/// size it asks for, never wider than the room there is. One that cannot be
/// loaded shows its alt text. A linked image follows its link on a click.
fn image_element(
    image: &InlineImage,
    id: SharedString,
    base: Option<&str>,
    link: Option<Rc<dyn Fn(&str, &mut Window, &mut App)>>,
    theme: &Palette,
) -> AnyElement {
    let alt: SharedString = if image.alt.is_empty() { image.source.clone().into() } else { image.alt.clone().into() };
    // An image that can't be had (offline, a missing file, a site that
    // turns away apps) reads as a chip with its alt text, the size of a
    // badge, so a row of badges keeps its shape.
    let (muted, fill, edge) = (theme.text_muted, theme.hairline(0.05), theme.hairline(0.14));
    let element = image::doc_image(image_source(&image.source, base), image.width, image.height).fallback(move || {
        div()
            .h(px(22.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(7.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .text_size(px(12.0))
            .text_color(muted)
            .child(
                gpui_kit::component::Icon::new(gpui_kit::assets::IconName::ImageOff)
                    .size(px(12.0))
                    .text_color(muted),
            )
            .child(div().truncate().child(alt.clone()))
            .into_any_element()
    });
    let wrap = div().id(id).flex_none().max_w_full().child(element);
    // A percentage is of the row the image sits in.
    let wrap = match image.width {
        Some(Length::Percent(percent)) => wrap.w(relative(percent / 100.0)),
        _ => wrap,
    };
    match (link, image.link.clone().filter(|target| *target != image.source)) {
        (Some(follow), Some(target)) => wrap
            .cursor_pointer()
            .on_click(move |_, window, cx| follow(&target, window, cx))
            .into_any_element(),
        _ => wrap.into_any_element(),
    }
}

/// Draw a diagram to a 2x PNG. Runs on a background thread.
fn draw_diagram(
    source: &str,
    palette: &mermaid::Palette,
    svg_renderer: gpui_kit::SvgRenderer,
) -> Result<Diagram, String> {
    let svg = mermaid::render(source, palette)?;
    let tree = resvg::usvg::Tree::from_str(&svg, &svg_options()).map_err(|e| e.to_string())?;
    let (width, height) = (tree.size().width(), tree.size().height());
    // Keep the raster bounded whatever the diagram's size.
    let (scale, w, h) = mermaid::bounded_raster_size(width, height);
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(w, h).ok_or_else(|| "Diagram is too large".to_string())?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let png = pixmap.encode_png().map_err(|e| e.to_string())?;
    Ok(Diagram {
        image: Image::from_bytes(ImageFormat::Png, png).to_image_data(svg_renderer).map_err(|e| e.to_string())?,
        width,
        height,
    })
}

/// SVG text resolves against Geist first, then the system's fonts.
fn svg_options() -> resvg::usvg::Options<'static> {
    static FONTS: std::sync::OnceLock<Arc<resvg::usvg::fontdb::Database>> =
        std::sync::OnceLock::new();
    let fontdb = FONTS
        .get_or_init(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            // Bundled faces first: a character Geist lacks (an emoji) is
            // looked for in the order faces were added.
            // markview: the faces are read where they sit in the binary;
            // `load_font_data` would copy all of them (~16 MB) to the heap.
            for face in crate::theme::core_ui_fonts() {
                db.load_font_source(resvg::usvg::fontdb::Source::Binary(Arc::new(face)));
            }
            // Bundled Geist Sans/Mono fonts cover Mermaid diagrams without loading all system fonts (~60+ MB).
            db.set_sans_serif_family(crate::theme::FONT_SANS);
            db.set_serif_family(crate::theme::FONT_SANS);
            db.set_monospace_family(crate::theme::FONT_MONO);
            Arc::new(db)
        })
        .clone();
    resvg::usvg::Options {
        fontdb,
        ..Default::default()
    }
}

fn diagram_element(diagram: &Diagram, _theme: &Palette) -> AnyElement {
    div()
        .w_full()
        .p(px(12.0))
        .flex()
        .justify_center()
        .child(
            img(ImageSource::Render(diagram.image.clone()))
                .w_full()
                .max_w(px(diagram.width))
                .max_h(px(560.0))
                .aspect_ratio(diagram.width / diagram.height.max(1.0))
                .object_fit(ObjectFit::Contain),
        )
        .into_any_element()
}

/// Resolves gpui-kit's tree-sitter capture names to zeron's syntax colors.
struct SyntaxColors(crate::theme::SyntaxPalette);

impl gpui_kit::base::input::HighlightStyleResolver for SyntaxColors {
    fn style(&self, name: &str) -> Option<HighlightStyle> {
        self.0.capture(name).map(|color| HighlightStyle {
            color: Some(color),
            ..Default::default()
        })
    }
}

thread_local! {
    /// Code in raw blocks, highlighted, by language, colors and code.
    static HIGHLIGHTED: RefCell<HashMap<u64, Highlight>> = RefCell::new(HashMap::new());
}

/// [`highlight_lines`], cached: tree-sitter is too slow to run every frame.
fn highlighted(language: &str, code: &str, syntax: &crate::theme::SyntaxPalette) -> Highlight {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (language, code, format!("{:?}", syntax.capture("keyword"))).hash(&mut hasher);
    let key = hasher.finish();
    if let Some(lines) = HIGHLIGHTED.with(|cache| cache.borrow().get(&key).cloned()) {
        return lines;
    }
    let lines: Highlight = Rc::new(highlight_lines(language, code, syntax));
    HIGHLIGHTED.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(key, lines.clone());
    });
    lines
}

/// Per-line colored spans for `code` in `language`.
fn highlight_lines(
    language: &str,
    code: &str,
    syntax: &crate::theme::SyntaxPalette,
) -> Vec<Vec<(Range<usize>, gpui_kit::Hsla)>> {
    let mut highlighter = SyntaxHighlighter::new(language);
    let rope = ropey::Rope::from_str(code);
    highlighter.update(None, &rope, None);
    let styles = highlighter.styles(&(0..code.len()), &SyntaxColors(syntax.clone()));
    let mut starts = vec![0];
    starts.extend(code.match_indices('\n').map(|(at, _)| at + 1));
    let mut lines = vec![Vec::new(); starts.len()];
    for (range, style) in styles {
        let Some(color) = style.color else { continue };
        let mut line = starts.partition_point(|&start| start <= range.start) - 1;
        let mut at = range.start;
        while at < range.end && line < starts.len() {
            let line_start = starts[line];
            let line_end = starts
                .get(line + 1)
                .map_or(code.len(), |next| next - 1);
            let end = range.end.min(line_end);
            if at < end {
                lines[line].push((at - line_start..end - line_start, color));
            }
            line += 1;
            at = starts.get(line).copied().unwrap_or(code.len());
        }
    }
    lines
}

/// markview: an inline atom of a block's text (see
/// [`crate::editor::atoms`] and [`crate::edit::inline`]), drawn in the text
/// style of the line it sits in, one line tall.
pub(crate) fn atom_element(
    token: &gpui_kit::component::input::InlineTokenContext,
    env: &crate::editor::atoms::AtomEnv,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = Palette::of(cx).clone();
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let color = style.color;
    let line = token.line_height();
    let label = token.token().label().clone();
    let element = match token.token().id().as_ref() {
        "math" => inline_formula(&label, font_size, line, color, &theme)
            .unwrap_or_else(|| atom_source(token, &theme)),
        "image" => {
            let source = image_source(&label, env.base.as_deref());
            let height = (line * 0.9).floor();
            let width = match image::natural_size(&source, window, cx) {
                Some((w, h)) if h > 0.0 => {
                    // Never larger than the picture is.
                    let height = height.min(px(h));
                    (height * (w / h), height)
                }
                _ => (height, height),
            };
            div()
                .h(line)
                .flex()
                .items_center()
                .child(
                    image::doc_image(source, Some(Length::Px(f32::from(width.0))), Some(Length::Px(f32::from(width.1))))
                        .radius(px(2.))
                        .fallback({
                            let muted = theme.surface_raised;
                            move || div().size_full().rounded(px(2.)).bg(muted).into_any_element()
                        }),
                )
                .into_any_element()
        }
        "footnote" => div()
            .h(line)
            .pl(px(1.))
            .text_size(font_size * 0.72)
            .line_height(font_size * 0.9)
            .text_color(theme.accent)
            .child(label)
            .into_any_element(),
        "keys" => div()
            .h(line)
            .flex()
            .items_center()
            .child(
                div()
                    .px(px(5.))
                    .rounded(px(4.))
                    .border_1()
                    .border_b_2()
                    .border_color(theme.border_strong)
                    .bg(theme.surface_raised)
                    .font_family(theme.font_mono.clone())
                    .text_size(font_size * 0.8)
                    .line_height(font_size * 1.3)
                    .text_color(color)
                    .child(label),
            )
            .into_any_element(),
        "hidden" => div().w(px(0.)).h(line).into_any_element(),
        // An escape, an entity, an emoji: the text it stands for.
        _ => div().h(line).flex().items_center().text_color(color).child(label).into_any_element(),
    };
    if token.is_selected() {
        div().relative().child(element).child(div().absolute().inset_0().bg(theme.selection)).into_any_element()
    } else {
        element
    }
}

/// An atom that cannot be drawn (a formula zatex refuses): its source, as
/// inline code is drawn.
fn atom_source(token: &gpui_kit::component::input::InlineTokenContext, theme: &Palette) -> AnyElement {
    div()
        .h(token.line_height())
        .flex()
        .items_center()
        .font_family(theme.font_mono.clone())
        .text_color(theme.danger)
        .child(token.token().text().clone())
        .into_any_element()
}

/// Inline math one line tall: typeset at the math size, shrunk to fit the
/// line when it is taller (a fraction, stacked scripts), on the text's
/// baseline otherwise.
fn inline_formula(tex: &str, font_size: gpui_kit::Pixels, line: gpui_kit::Pixels, color: gpui_kit::Hsla, theme: &Palette) -> Option<AnyElement> {
    let style = math_style(theme);
    let formula = math::formula(tex, false, style.face)?;
    let extent = math::span(&formula);
    // Math reads small beside text at the same size; set a little larger,
    // as KaTeX does.
    let mut size = font_size * style.scale() * 1.12;
    let tall = f32::from(size) * formula.height();
    if tall > f32::from(line) * 0.96 {
        size = size * (f32::from(line) * 0.96 / tall);
    }
    let width = px(f32::from(size) * (extent.end - extent.start)).ceil() + px(2.);
    let shift = -extent.start;
    Some(
        gpui_kit::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let scale = f32::from(size);
                let ascent = scale * formula.ascent;
                let height = scale * formula.height();
                // Centered in the line when it fills most of it, otherwise
                // on about where the text's baseline sits.
                let baseline = if height > f32::from(line) * 0.7 {
                    bounds.origin.y + (line - px(height)) / 2. + px(ascent)
                } else {
                    bounds.origin.y + line / 2. + font_size * 0.32
                };
                let origin = gpui_kit::point(bounds.origin.x + px(1. + scale * shift), baseline);
                math::paint_formula(&formula, origin, size, color, window, cx);
            },
        )
        .w(width)
        .h(line)
        .into_any_element(),
    )
}

#[cfg(test)]
mod source_tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn only_web_and_mail_links_reach_the_system() {
        for url in ["https://x.dev", "HTTP://x.dev", "mailto:a@b.c", "  https://x.dev"] {
            assert!(is_web_link(url), "{url}");
        }
        for url in ["vscode://file/x", "smb://host/share", "file:///bin/sh", "javascript:alert(1)", "steam://run/1", "/usr/bin/xterm", "a.sh"] {
            assert!(!is_web_link(url), "{url}");
        }
    }

    #[test]
    fn local_paths_are_decoded_and_resolved() {
        let base = Some(Path::new("/docs"));
        assert_eq!(local_path("my%20photo.png", base), Some(PathBuf::from("/docs/my photo.png")));
        assert_eq!(local_path("a.png?raw=true#top", base), Some(PathBuf::from("/docs/a.png")));
        assert_eq!(local_path("file:///home/a%20b.png", base), Some(PathBuf::from("/home/a b.png")));
        assert_eq!(local_path("file://localhost/home/a.png", base), Some(PathBuf::from("/home/a.png")));
        assert_eq!(local_path("FILE:///x.png", None), Some(PathBuf::from("/x.png")));
        assert_eq!(local_path("file://server/x.png", base), None);
        assert_eq!(local_path("https://x.dev/a.png", base), None);
        assert_eq!(local_path("data:image/png;base64,AAAA", base), None);
        assert_eq!(local_path("javascript:x", base), None);
        assert_eq!(local_path("bad%zzescape%.png", None), Some(PathBuf::from("bad%zzescape%.png")));
        assert_eq!(local_path("%FF.png", None), Some(PathBuf::from("%FF.png")));
    }

    #[test]
    fn data_uris_decode() {
        assert_eq!(image::data_uri_bytes("data:image/png;base64,aGk="), Some(b"hi".to_vec()));
        assert_eq!(image::data_uri_bytes("data:image/png;base64,aG\n k"), Some(b"hi".to_vec()));
        assert_eq!(image::data_uri_bytes("data:image/svg+xml,%3Csvg%3E"), Some(b"<svg>".to_vec()));
        assert_eq!(image::data_uri_bytes("data:image/png;base64,a!b"), None);
        assert_eq!(image::data_uri_bytes("data:nocomma"), None);
        assert!(image::is_data_uri(" DATA:image/png;base64,"));
    }
}
