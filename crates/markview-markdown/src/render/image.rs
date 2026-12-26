//! A document image: drawn at the size the document asks for and never
//! wider than its column, with its height always following its width, and
//! an animated GIF playing.
//!
//! GPUI's own `img` gets both wrong for documents. Given a width that is a
//! fraction (`width="100%"`) or capped by `max_w_full`, it keeps the
//! picture's own pixel height, so the box and the picture drawn in it come
//! apart and the picture runs over what follows. And it only animates an
//! image with an element id, by redrawing the window on every display
//! frame. Here the picture is loaded by [`DocImageLoader`], which also knows
//! its size in logical pixels (GPUI draws an SVG at twice its size and keeps
//! that to itself), the box takes the picture's shape, and an animation
//! paints the frame that is due and redraws only when the next one is.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use futures::AsyncReadExt as _;
use gpui_kit::{
    AnyElement, App, Asset, Bounds, Corners, ElementId, EntityId, GlobalElementId, Image, ImageFormat, ImageSource,
    InspectorElementId, LayoutId, Pixels, Point, RenderImage, Resource, SharedString, Size, Task, Window, div, img,
    px, relative,
};

use crate::parse::parser::Length;

/// Browsers draw frames asking for less than this at 100 ms; so do we.
const SHORTEST_FRAME: Duration = Duration::from_millis(20);
const SLOW_FRAME: Duration = Duration::from_millis(100);
/// Cap animated GIF playback at ~15 fps so software rendering CPU stays bounded.
const MIN_FRAME_DELAY: Duration = Duration::from_millis(66);
const MIN_FRAME_DELAY_MS: u32 = 66;

fn frame_delay(data: &RenderImage, ix: usize) -> Duration {
    let delay = Duration::from(data.delay(ix));
    if delay < SHORTEST_FRAME { SLOW_FRAME } else { delay.max(MIN_FRAME_DELAY) }
}

/// Where an animation is in its loop, shared by every place it shows.
#[derive(Default)]
struct Clock {
    started: Cell<Option<Instant>>,
    /// The redraw already asked for, per view showing it.
    timers: RefCell<HashMap<EntityId, (Instant, Task<()>)>>,
}

impl Clock {
    /// The frame of `data` showing at `now`, and when the next one is due.
    fn frame_at(&self, data: &RenderImage, now: Instant) -> (usize, Instant) {
        let started = self.started.get().unwrap_or(now);
        self.started.set(Some(started));
        let count = data.frame_count();
        let total: Duration = (0..count).map(|ix| frame_delay(data, ix)).sum();
        let total = total.as_nanos().max(1);
        let mut into = Duration::from_nanos((now.duration_since(started).as_nanos() % total) as u64);
        for ix in 0..count {
            let delay = frame_delay(data, ix);
            if into < delay {
                return (ix, now + (delay - into));
            }
            into -= delay;
        }
        (0, now + frame_delay(data, 0))
    }

    /// Redraw `view` when the next frame is due, unless that is already
    /// asked for.
    fn schedule(&self, due: Instant, view: EntityId, window: &Window, cx: &App) {
        let mut timers = self.timers.borrow_mut();
        if timers.get(&view).is_some_and(|(at, _)| *at == due) {
            return;
        }
        let wait = due.saturating_duration_since(Instant::now());
        let task = window.spawn(cx, async move |cx| {
            cx.background_executor().timer(wait).await;
            cx.update(move |_, cx| cx.notify(view)).ok();
        });
        timers.insert(view, (due, task));
    }
}

/// Maximum total decoded RGBA bytes kept in the document image cache.
const IMAGE_CACHE_BUDGET_BYTES: usize = 18 * 1024 * 1024;

struct CacheEntry {
    resource: Resource,
    bytes: usize,
    data: Arc<RenderImage>,
    touch_seq: u64,
}

struct LruImageCache {
    /// Oldest (least recently used) at front, newest (most recently used) at back.
    entries: Vec<CacheEntry>,
    total_bytes: usize,
    budget_bytes: usize,
    next_seq: u64,
}

impl Default for LruImageCache {
    fn default() -> Self {
        Self { entries: Vec::new(), total_bytes: 0, budget_bytes: IMAGE_CACHE_BUDGET_BYTES, next_seq: 0 }
    }
}

impl LruImageCache {
    fn bump_seq(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        seq
    }

    fn touch_or_insert(&mut self, resource: &Resource, data: &Arc<RenderImage>, bytes: usize) -> Vec<CacheEntry> {
        let seq = self.bump_seq();
        if let Some(pos) = self.entries.iter().position(|e| &e.resource == resource) {
            let mut entry = self.entries.remove(pos);
            entry.touch_seq = seq;
            self.entries.push(entry);
            return Vec::new();
        }
        self.entries.push(CacheEntry { resource: resource.clone(), bytes, data: data.clone(), touch_seq: seq });
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        let mut evicted = Vec::new();
        while self.total_bytes > self.budget_bytes && self.entries.len() > 1 {
            // Never evict the entry just inserted (highest touch_seq at back).
            let Some(oldest_idx) = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| &e.resource != resource)
                .min_by_key(|(_, e)| e.touch_seq)
                .map(|(idx, _)| idx)
            else {
                break;
            };
            let old = self.entries.remove(oldest_idx);
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
            evicted.push(old);
        }
        evicted
    }

    fn remove(&mut self, resource: &Resource) {
        if let Some(pos) = self.entries.iter().position(|e| &e.resource == resource) {
            let old = self.entries.remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
    }

    fn drain(&mut self) -> Vec<CacheEntry> {
        self.total_bytes = 0;
        std::mem::take(&mut self.entries)
    }
}

fn decoded_bytes(data: &RenderImage) -> usize {
    let mut total = 0usize;
    for ix in 0..data.frame_count() {
        let size = data.size(ix);
        let w = size.width.0.max(0) as usize;
        let h = size.height.0.max(0) as usize;
        total = total.saturating_add(w.saturating_mul(h).saturating_mul(4));
    }
    total
}

thread_local! {
    /// Each animated image's clock, by where it came from.
    static CLOCKS: RefCell<HashMap<Resource, Rc<Clock>>> = RefCell::default();
    /// markview: the views that drew each document image. GPUI keeps a
    /// decoded image (and its texture) until it is removed by hand, so a
    /// file closed would otherwise hold its pictures for good.
    static DRAWN_BY: RefCell<HashMap<Resource, HashSet<EntityId>>> = RefCell::default();
    /// markview: the documents open now (their editor views).
    static OPEN_VIEWS: RefCell<HashSet<EntityId>> = RefCell::default();
    /// markview: byte-budgeted LRU cache tracking decoded document images.
    static LRU_CACHE: RefCell<LruImageCache> = RefCell::default();
}

/// Record access to a loaded image and evict least-recently-used entries
/// whenever the cache exceeds [`IMAGE_CACHE_BUDGET_BYTES`].
fn lru_touch_and_evict(resource: &Resource, data: &Arc<RenderImage>, window: &mut Window, cx: &mut App) {
    let bytes = decoded_bytes(data);
    let evicted = LRU_CACHE.with(|cache| cache.borrow_mut().touch_or_insert(resource, data, bytes));
    if !evicted.is_empty() {
        for entry in evicted {
            cx.drop_image(entry.data, Some(window));
            cx.remove_asset::<DocImageLoader>(&entry.resource);
            CLOCKS.with(|clocks| clocks.borrow_mut().remove(&entry.resource));
            DRAWN_BY.with(|drawn| drawn.borrow_mut().remove(&entry.resource));
        }
    }
}

/// markview: immediately drop all cached decoded document images, pending
/// asset states, animated GIF clocks, and drawn-by tracking, then return
/// freed heap pages to the system. Call on document switch (`Ctrl+N`,
/// `Ctrl+K`, sidebar open).
pub fn clear_image_cache(mut window: Option<&mut Window>, cx: &mut App) {
    let cached = LRU_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let entries = cache.drain();
        cache.entries.shrink_to_fit();
        entries
    });
    let drawn: Vec<Resource> = DRAWN_BY.with(|drawn| {
        let mut drawn = drawn.borrow_mut();
        let keys = drawn.drain().map(|(res, _)| res).collect();
        drawn.shrink_to_fit();
        keys
    });
    let clock_keys: Vec<Resource> = CLOCKS.with(|clocks| {
        let mut clocks = clocks.borrow_mut();
        let keys = clocks.drain().map(|(res, _)| res).collect();
        clocks.shrink_to_fit();
        keys
    });
    for entry in cached {
        cx.drop_image(entry.data, window.as_deref_mut());
        cx.remove_asset::<DocImageLoader>(&entry.resource);
    }
    for resource in drawn {
        if let Some(Ok(Loaded { data, .. })) = cx.fetch_asset::<DocImageLoader>(&resource) {
            cx.drop_image(data, window.as_deref_mut());
        }
        cx.remove_asset::<DocImageLoader>(&resource);
    }
    for resource in clock_keys {
        cx.remove_asset::<DocImageLoader>(&resource);
    }
    crate::trim_heap();
}

/// markview: whether `view` shows a document now.
pub(crate) fn view_is_open(view: &EntityId) -> bool {
    OPEN_VIEWS.with(|views| views.borrow().contains(view))
}

/// markview: `view` shows a document; images it draws are kept while it is
/// open.
pub fn view_opened(view: EntityId) {
    OPEN_VIEWS.with(|views| views.borrow_mut().insert(view));
}

/// markview: `view`'s document closed. A moment later, once whatever
/// replaced it has drawn, every image no open document drew is let go, and
/// the heap that freed goes back to the system.
pub fn view_closed(view: EntityId, cx: &mut App) {
    OPEN_VIEWS.with(|views| views.borrow_mut().remove(&view));
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(2)).await;
        cx.update(|cx| {
            release_unshown(cx);
            super::release_unshown_diagrams(cx);
            crate::trim_heap();
        });
    })
    .detach();
}

fn note_drawn(resource: &Resource, view: EntityId) {
    DRAWN_BY.with(|drawn| {
        let mut drawn = drawn.borrow_mut();
        match drawn.get_mut(resource) {
            Some(views) => {
                views.insert(view);
            }
            None => {
                drawn.insert(resource.clone(), HashSet::from([view]));
            }
        }
    });
}

/// Drop every image no open document drew: its decoded frames and its
/// texture on every window.
fn release_unshown(cx: &mut App) {
    let open = OPEN_VIEWS.with(|views| views.borrow().clone());
    let unshown: Vec<Resource> = DRAWN_BY.with(|drawn| {
        let mut drawn = drawn.borrow_mut();
        let mut unshown = Vec::new();
        drawn.retain(|resource, views| {
            views.retain(|view| open.contains(view));
            if views.is_empty() {
                unshown.push(resource.clone());
            }
            !views.is_empty()
        });
        unshown
    });
    for resource in unshown {
        LRU_CACHE.with(|cache| cache.borrow_mut().remove(&resource));
        // Only what has loaded is fetched: anything drawn was asked for.
        if let Some(Ok(Loaded { data, .. })) = cx.fetch_asset::<DocImageLoader>(&resource) {
            cx.drop_image(data, None);
        }
        cx.remove_asset::<DocImageLoader>(&resource);
        CLOCKS.with(|clocks| clocks.borrow_mut().remove(&resource));
    }
}

/// A document image, decoded, with how many of its pixels make one logical
/// pixel.
#[derive(Clone)]
pub struct Loaded {
    data: Arc<RenderImage>,
    density: f32,
}

/// Loads a document image: a file, a URL (through the app's HTTP client) or
/// a bundled asset, decoded the way GPUI decodes one.
pub enum DocImageLoader {}

impl Asset for DocImageLoader {
    type Source = Resource;
    type Output = Result<Loaded, SharedString>;

    fn load(source: Resource, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let client = cx.http_client();
        let svg_renderer = cx.svg_renderer();
        let assets = cx.asset_source().clone();
        async move {
            let bytes = match &source {
                Resource::Path(path) => std::fs::read(path.as_ref()).map_err(|error| error.to_string())?,
                Resource::Uri(uri) if is_data_uri(uri.as_ref()) => {
                    data_uri_bytes(uri.as_ref()).ok_or_else(|| SharedString::from("unreadable data: URI"))?
                }
                Resource::Uri(uri) => {
                    let mut response = client
                        .get(uri.as_ref(), ().into(), true)
                        .await
                        .map_err(|error| format!("{uri}: {error}"))?;
                    let mut body = Vec::new();
                    response.body_mut().read_to_end(&mut body).await.map_err(|error| error.to_string())?;
                    if !response.status().is_success() {
                        return Err(format!("{uri}: {}", response.status()).into());
                    }
                    body
                }
                Resource::Embedded(path) => match assets.load(path) {
                    Ok(Some(data)) => data.to_vec(),
                    _ => return Err(format!("{path}: not found").into()),
                },
            };
            let format = format_of(&bytes).ok_or_else(|| SharedString::from("not an image"))?;
            let (format, bytes, density) = bounded(format, bytes)?;
            let data = Image::from_bytes(format, bytes).to_image_data(svg_renderer).map_err(|error| error.to_string())?;
            if data.frame_count() == 0 {
                return Err("no frames".into());
            }
            Ok(Loaded { data, density })
        }
    }
}

/// The most pixels one picture may decode to: 8192 × 8192, 256 MB as RGBA.
/// A few hundred bytes of SVG or a small PNG can declare far more.
const MAX_PIXELS: f64 = 8192.0 * 8192.0;

/// Maximum decoded width/height for static raster images in document rendering.
/// A 3840 × 2160 4K PNG (~33 MB RGBA) decodes to 1600 × 900 (~5.7 MB RGBA)
/// while preserving logical size via `density`.
const MAX_IMAGE_SIDE: u32 = 768;

/// The most pixels an animation's frames may decode to together: GPUI
/// keeps every frame, each a whole canvas, so 128 M pixels is 512 MB.
const MAX_ANIMATION_PIXELS: f64 = 128.0 * 1024.0 * 1024.0;

/// Maximum decoded side for animated GIF frames.
const GIF_MAX_SIDE: u32 = 800;

/// Maximum number of frames retained per animated GIF.
const MAX_GIF_FRAMES: usize = 12;

/// Maximum total decoded RGBA bytes retained per animated GIF.
const MAX_GIF_BYTES: usize = 8 * 1024 * 1024;

/// An SVG too large to draw at its size is drawn this long on its long side.
const SVG_MAX_SIDE: f32 = 768.0;

/// The picture as it will be decoded, and how many of its pixels make one
/// logical pixel. A raster picture past [`MAX_PIXELS`] is refused; oversized
/// static images are downscaled to [`MAX_IMAGE_SIDE`]; oversized SVGs are
/// rasterized smaller to a PNG that keeps their logical size; animated GIFs
/// are capped to [`GIF_MAX_SIDE`], [`MAX_GIF_FRAMES`], and [`MAX_GIF_BYTES`].
fn bounded(format: ImageFormat, bytes: Vec<u8>) -> Result<(ImageFormat, Vec<u8>, f32), SharedString> {
    // Serialize full-resolution decode + downscale so concurrent gallery loads
    // never hold multiple full-res RGBA buffers in memory simultaneously.
    static DECODE_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _decode_guard = DECODE_GATE.lock().unwrap_or_else(|e| e.into_inner());
    if format == ImageFormat::Svg {
        let factor = gpui_kit::SMOOTH_SVG_SCALE_FACTOR;
        let tree = resvg::usvg::Tree::from_data(&bytes, &super::svg_options()).map_err(|error| error.to_string())?;
        let (width, height) = (tree.size().width(), tree.size().height());
        if !(width.is_finite() && height.is_finite()) || width <= 0.0 || height <= 0.0 {
            return Err("an SVG with no size".into());
        }
        let scaled_max = (width * factor).max(height * factor);
        if (width * factor) as f64 * (height * factor) as f64 <= MAX_PIXELS && scaled_max <= SVG_MAX_SIDE {
            return Ok((format, bytes, factor));
        }
        let scale = SVG_MAX_SIDE / width.max(height);
        let (w, h) = ((width * scale).ceil().max(1.0) as u32, (height * scale).ceil().max(1.0) as u32);
        let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).ok_or_else(|| SharedString::from("SVG too large"))?;
        resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
        let png = pixmap.encode_png().map_err(|error| error.to_string())?;
        return Ok((ImageFormat::Png, png, scale));
    }
    if format == ImageFormat::Gif
        && let Some((width, height, frames)) = gif_frames(&bytes)
    {
        if width == 0 || height == 0 || width as f64 * height as f64 > MAX_PIXELS {
            return Err(format!("image too large ({width} × {height})").into());
        }
        if width as f64 * height as f64 * frames as f64 > MAX_ANIMATION_PIXELS {
            // GPUI decodes every frame up front: an animation this long would
            // take more memory than any picture may. It shows still (downscaled).
            let first =
                image::load_from_memory_with_format(&bytes, image::ImageFormat::Gif).map_err(|error| error.to_string())?;
            let orig_w = first.width().max(1);
            let (out, density) = if first.width() > MAX_IMAGE_SIDE || first.height() > MAX_IMAGE_SIDE {
                let resized = first.resize(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE, image::imageops::FilterType::Triangle);
                let density = resized.width() as f32 / orig_w as f32;
                (resized, density)
            } else {
                (first, 1.0)
            };
            let mut png = Vec::new();
            out.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .map_err(|error| error.to_string())?;
            return Ok((ImageFormat::Png, png, density));
        }
        if frames > 1 {
            return bound_gif(bytes, width, height, frames as usize);
        }
    }
    let size = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok());
    if let Some((width, height)) = size {
        if width as f64 * height as f64 > MAX_PIXELS {
            return Err(format!("image too large ({width} × {height})").into());
        }
        if width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
            let decoded = image::load_from_memory(&bytes).map_err(|error| error.to_string())?;
            let resized = decoded.resize(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE, image::imageops::FilterType::Triangle);
            let density = resized.width() as f32 / width.max(1) as f32;
            let mut png = Vec::new();
            resized
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .map_err(|error| error.to_string())?;
            return Ok((ImageFormat::Png, png, density));
        }
    }
    Ok((format, bytes, 1.0))
}

/// Downscale oversized animated GIF frames to [`GIF_MAX_SIDE`] and subsample
/// evenly so at most [`MAX_GIF_FRAMES`] frames and [`MAX_GIF_BYTES`] RGBA bytes
/// are retained. Clamps frame delays to at least [`MIN_FRAME_DELAY_MS`].
fn bound_gif(bytes: Vec<u8>, width: u32, height: u32, total_frames: usize) -> Result<(ImageFormat, Vec<u8>, f32), SharedString> {
    use image::AnimationDecoder as _;

    let max_side = width.max(height);
    let (target_w, target_h) = if max_side > GIF_MAX_SIDE {
        let scale = GIF_MAX_SIDE as f64 / max_side as f64;
        (
            (width as f64 * scale).round().max(1.0) as u32,
            (height as f64 * scale).round().max(1.0) as u32,
        )
    } else {
        (width, height)
    };
    let frame_bytes = (target_w as usize).saturating_mul(target_h as usize).saturating_mul(4);
    let max_by_bytes = (MAX_GIF_BYTES / frame_bytes.max(1)).max(1);
    let keep_frames = MAX_GIF_FRAMES.min(max_by_bytes);

    // Small GIFs already within all caps pass through unchanged; `frame_delay()`
    // still enforces the 66 ms minimum playback interval.
    if max_side <= GIF_MAX_SIDE && total_frames <= keep_frames {
        return Ok((ImageFormat::Gif, bytes, 1.0));
    }

    let density = target_w as f32 / width.max(1) as f32;
    let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&bytes))
        .map_err(|error| error.to_string())?;
    let mut kept = Vec::with_capacity(keep_frames);
    let mut accum_delay_ms: u32 = 0;
    let mut selected_count: usize = 0;
    let mut ix: usize = 0;

    for frame_result in decoder.into_frames() {
        let frame = frame_result.map_err(|error| error.to_string())?;
        let (num, den) = frame.delay().numer_denom_ms();
        let raw_ms = if den == 0 { 100 } else { num / den };
        let delay_ms = if raw_ms < SHORTEST_FRAME.as_millis() as u32 {
            SLOW_FRAME.as_millis() as u32
        } else {
            raw_ms
        };
        accum_delay_ms = accum_delay_ms.saturating_add(delay_ms);

        let should_keep = if total_frames <= keep_frames {
            true
        } else {
            selected_count < keep_frames && ix == (selected_count * total_frames) / keep_frames
        };
        if should_keep {
            let clamped_ms = accum_delay_ms.max(MIN_FRAME_DELAY_MS);
            accum_delay_ms = 0;
            let buf = if frame.buffer().width() != target_w || frame.buffer().height() != target_h {
                image::imageops::resize(frame.buffer(), target_w, target_h, image::imageops::FilterType::Triangle)
            } else {
                frame.buffer().clone()
            };
            kept.push(image::Frame::from_parts(buf, 0, 0, image::Delay::from_numer_denom_ms(clamped_ms, 1)));
            selected_count += 1;
        }
        ix += 1;
    }

    if kept.is_empty() {
        return Err("no GIF frames".into());
    }
    if kept.len() == 1 {
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(kept.remove(0).into_buffer())
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|error| error.to_string())?;
        return Ok((ImageFormat::Png, png, density));
    }

    let mut gif_out = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif_out);
        encoder.set_repeat(image::codecs::gif::Repeat::Infinite).map_err(|error| error.to_string())?;
        encoder.encode_frames(kept).map_err(|error| error.to_string())?;
    }
    Ok((ImageFormat::Gif, gif_out, density))
}

/// A GIF's canvas size and how many frames it holds, read from its block
/// structure without decoding any. `None` if it isn't a GIF as expected.
fn gif_frames(bytes: &[u8]) -> Option<(u32, u32, u32)> {
    if bytes.len() < 13 || !bytes.starts_with(b"GIF8") {
        return None;
    }
    let width = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
    let height = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
    let table = |packed: u8| if packed & 0x80 != 0 { 3usize << ((packed & 7) + 1) } else { 0 };
    let mut at = 13 + table(bytes[10]);
    // Past a run of sub-blocks (length byte, data), through its 0 ender.
    let skip_blocks = |mut at: usize| -> Option<usize> {
        loop {
            let len = *bytes.get(at)? as usize;
            at += 1;
            if len == 0 {
                return Some(at);
            }
            at += len;
        }
    };
    let mut frames = 0u32;
    loop {
        match *bytes.get(at)? {
            0x21 => at = skip_blocks(at + 2)?,
            0x2C => {
                let packed = *bytes.get(at + 9)?;
                at = skip_blocks(at + 10 + table(packed) + 1)?;
                frames += 1;
            }
            0x3B => break,
            _ => break,
        }
    }
    Some((width, height, frames.max(1)))
}

/// Whether an image source is a `data:` URI.
pub fn is_data_uri(src: &str) -> bool {
    src.trim_start().get(..5).is_some_and(|head| head.eq_ignore_ascii_case("data:"))
}

/// The bytes a `data:` URI holds: base64 when it says so, else its
/// percent-decoded text (`data:image/svg+xml,%3Csvg…`).
pub fn data_uri_bytes(uri: &str) -> Option<Vec<u8>> {
    let rest = uri.trim().get(5..)?;
    let (meta, payload) = rest.split_once(',')?;
    if meta.split(';').any(|part| part.trim().eq_ignore_ascii_case("base64")) {
        base64_decode(payload)
    } else {
        Some(super::percent_decode_bytes(payload))
    }
}

/// Standard or URL-safe base64, whitespace and `%XX`-escaped padding
/// allowed. `None` on any other character.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let text = super::percent_decode_bytes(text);
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut acc = 0u32;
    let mut bits = 0;
    for &byte in &text {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        acc = acc << 6 | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn format_of(bytes: &[u8]) -> Option<ImageFormat> {
    use image::ImageFormat as F;
    match image::guess_format(bytes) {
        Ok(F::Png) => Some(ImageFormat::Png),
        Ok(F::Jpeg) => Some(ImageFormat::Jpeg),
        Ok(F::WebP) => Some(ImageFormat::Webp),
        Ok(F::Gif) => Some(ImageFormat::Gif),
        Ok(F::Bmp) => Some(ImageFormat::Bmp),
        Ok(F::Tiff) => Some(ImageFormat::Tiff),
        Ok(F::Ico) => Some(ImageFormat::Ico),
        Ok(F::Pnm) => Some(ImageFormat::Pnm),
        Ok(_) => None,
        Err(_) => {
            let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
            head.contains("<svg").then_some(ImageFormat::Svg)
        }
    }
}

/// The picture's own size in logical pixels, once it has loaded.
pub fn natural_size(source: &ImageSource, window: &mut Window, cx: &mut App) -> Option<(f32, f32)> {
    let ImageSource::Resource(resource) = source else { return None };
    note_drawn(resource, window.current_view());
    match window.use_asset::<DocImageLoader>(resource, cx)? {
        Ok(Loaded { data, density }) => {
            lru_touch_and_evict(resource, &data, window, cx);
            let size = data.size(0);
            Some((size.width.0 as f32 / density, size.height.0 as f32 / density))
        }
        Err(_) => None,
    }
}

/// [`natural_size`] outside drawing, from what has already loaded.
pub fn loaded_size(source: &ImageSource, cx: &mut App) -> Option<(f32, f32)> {
    let ImageSource::Resource(resource) = source else { return None };
    match cx.fetch_asset::<DocImageLoader>(resource)? {
        Ok(Loaded { data, density }) => {
            let size = data.size(0);
            Some((size.width.0 as f32 / density, size.height.0 as f32 / density))
        }
        Err(_) => None,
    }
}

/// How many frames a loaded picture has: more than one is an animation.
pub fn loaded_frames(source: &ImageSource, cx: &mut App) -> Option<usize> {
    let ImageSource::Resource(resource) = source else { return None };
    match cx.fetch_asset::<DocImageLoader>(resource)? {
        Ok(Loaded { data, .. }) => Some(data.frame_count()),
        Err(_) => None,
    }
}

/// An image at `width` × `height` (either may be left to the picture), no
/// wider than its container.
pub struct DocImage {
    source: ImageSource,
    width: Option<Length>,
    height: Option<Length>,
    radius: Pixels,
    fallback: Option<Rc<dyn Fn() -> AnyElement>>,
    /// markview: the part of the picture shown, `x y w h` in fractions.
    crop: Option<[f32; 4]>,
}

pub fn doc_image(source: ImageSource, width: Option<Length>, height: Option<Length>) -> DocImage {
    DocImage { source, width, height, radius: px(0.), fallback: None, crop: None }
}

/// A picture to paint directly onto the frame's bounds: its frames, the one
/// showing, the next redraw to ask for (for animations), and its crop.
struct Playing {
    data: Arc<RenderImage>,
    frame: usize,
    next: Option<(Rc<Clock>, Instant)>,
    crop: Option<[f32; 4]>,
}

/// Where a picture stands.
enum Picture {
    Loading,
    Failed,
    Ready { data: Arc<RenderImage>, width: f32, height: f32 },
}

impl DocImage {
    /// What shows in place of an image that can't be had.
    pub fn fallback(mut self, fallback: impl Fn() -> AnyElement + 'static) -> Self {
        self.fallback = Some(Rc::new(fallback));
        self
    }

    /// Show only part of the picture: `x y w h`, fractions of its size.
    pub fn crop(mut self, crop: Option<[f32; 4]>) -> Self {
        self.crop = crop.filter(|c| *c != [0.0, 0.0, 1.0, 1.0]);
        self
    }

    /// Corner rounding.
    pub fn radius(mut self, radius: Pixels) -> Self {
        self.radius = radius;
        self
    }

    fn picture(&self, window: &mut Window, cx: &mut App) -> Picture {
        let ImageSource::Resource(resource) = &self.source else {
            return Picture::Failed;
        };
        note_drawn(resource, window.current_view());
        match window.use_asset::<DocImageLoader>(resource, cx) {
            None => Picture::Loading,
            Some(Err(_)) => Picture::Failed,
            Some(Ok(Loaded { data, density })) => {
                lru_touch_and_evict(resource, &data, window, cx);
                let size = data.size(0);
                let (width, height) = (size.width.0 as f32 / density, size.height.0 as f32 / density);
                if width > 0.0 && height > 0.0 { Picture::Ready { data, width, height } } else { Picture::Failed }
            }
        }
    }
}

impl IntoElement for DocImage {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

pub struct DocImageState {
    child: AnyElement,
    playing: Option<Playing>,
}

impl Element for DocImage {
    type RequestLayoutState = DocImageState;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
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
    ) -> (LayoutId, DocImageState) {
        let picture = match &self.source {
            ImageSource::Resource(_) => self.picture(window, cx),
            // Already decoded: GPUI's own element sizes it.
            _ => {
                let mut picture = img(self.source.clone()).max_w_full().rounded(self.radius);
                if let Some(Length::Px(width)) = self.width {
                    picture = picture.w(px(width));
                }
                let mut state = DocImageState { child: picture.into_any_element(), playing: None };
                return (state.child.request_layout(window, cx), state);
            }
        };
        let (child, playing) = match picture {
            Picture::Ready { data, width: w, height: h } => {
                // A box that keeps the picture's shape at whatever width it
                // ends up, the picture filling it. Cropped, the shape and
                // the size are the shown part's.
                let crop = self.crop.filter(|_| data.frame_count() == 1);
                let (w, h) = match crop {
                    Some([_, _, cw, ch]) => (w * cw, h * ch),
                    None => (w, h),
                };
                let ratio = w / h;
                let frame = div().flex_none().max_w_full();
                let frame = match (self.width, self.height) {
                    // markview: stretched, it keeps the stretched shape
                    // when the column is narrower than its width, rather
                    // than squeezing sideways only.
                    (Some(Length::Px(width)), Some(Length::Px(height))) => {
                        frame
                            .w(px(width))
                            .h(px(height))
                            .aspect_ratio(width / height.max(1.0))
                            .overflow_hidden()
                    }
                    (Some(Length::Percent(percent)), Some(Length::Px(height))) => {
                        frame.w(relative(percent / 100.0)).h(px(height))
                    }
                    (Some(Length::Px(width)), _) => frame.w(px(width)).aspect_ratio(ratio),
                    (Some(Length::Percent(percent)), _) => frame.w(relative(percent / 100.0)).aspect_ratio(ratio),
                    (None, Some(Length::Px(height))) => frame.w(px(height * ratio)).aspect_ratio(ratio),
                    (None, _) => frame.w(px(w)).aspect_ratio(ratio),
                };
                if data.frame_count() > 1 && let ImageSource::Resource(resource) = &self.source {
                    // Painted frame by frame below.
                    let clock = CLOCKS.with(|clocks| clocks.borrow_mut().entry(resource.clone()).or_default().clone());
                    let (frame_ix, due) = clock.frame_at(&data, Instant::now());
                    // Held still while motion is turned down. It plays on in
                    // a window in the background, as in a browser: a frame
                    // costs one redraw, a few times a second.
                    let moving = !cx.reduce_motion();
                    let playing = Playing { data, frame: frame_ix, next: moving.then_some((clock, due)), crop: None };
                    (frame.into_any_element(), Some(playing))
                } else {
                    // Paint directly onto the frame's resolved bounds instead of
                    // nesting a GPUI `img`, whose `request_layout` forces
                    // `style.aspect_ratio` to the natural ratio when unset —
                    // causing vertical inward stretches to clip instead of
                    // squeezing and outward stretches to fight the frame height.
                    let playing = Playing { data, frame: 0, next: None, crop };
                    (frame.overflow_hidden().rounded(self.radius).into_any_element(), Some(playing))
                }
            }
            Picture::Failed => match &self.fallback {
                Some(fallback) => (fallback(), None),
                None => (div().into_any_element(), None),
            },
            // Room for it if its size is given, else nothing yet.
            Picture::Loading => {
                let mut room = div().flex_none().max_w_full();
                match self.width {
                    Some(Length::Px(width)) => room = room.w(px(width)),
                    Some(Length::Percent(percent)) => room = room.w(relative(percent / 100.0)),
                    None => {}
                }
                if let Some(Length::Px(height)) = self.height {
                    room = room.h(px(height));
                }
                (room.into_any_element(), None)
            }
        };
        let mut state = DocImageState { child, playing };
        (state.child.request_layout(window, cx), state)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut DocImageState,
        window: &mut Window,
        cx: &mut App,
    ) {
        state.child.prepaint(window, cx);
        if let Some(Playing { next: Some((clock, due)), .. }) = &state.playing {
            clock.schedule(*due, window.current_view(), window, cx);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut DocImageState,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        state.child.paint(window, cx);
        if let Some(playing) = &state.playing {
            let image_bounds = match playing.crop {
                Some([x, y, cw, ch]) => Bounds {
                    origin: Point {
                        x: bounds.origin.x - bounds.size.width * (x / cw),
                        y: bounds.origin.y - bounds.size.height * (y / ch),
                    },
                    size: Size {
                        width: bounds.size.width / cw,
                        height: bounds.size.height / ch,
                    },
                },
                None => bounds,
            };
            window
                .paint_image(bounds, image_bounds, Corners::all(self.radius), playing.data.clone(), playing.frame, false)
                .ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_told_by_their_bytes() {
        assert_eq!(format_of(b"GIF89a\x01\x00"), Some(ImageFormat::Gif));
        assert_eq!(format_of(b"\x89PNG\r\n\x1a\n...."), Some(ImageFormat::Png));
        // Badges: SVG with or without an XML declaration.
        assert_eq!(format_of(br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"/>"#), Some(ImageFormat::Svg));
        assert_eq!(format_of(br#"<svg width="90" height="20"></svg>"#), Some(ImageFormat::Svg));
        // A page an image host sent instead (a bot check, a 404 page).
        assert_eq!(format_of(b"<!doctype html><html><body>Not found</body></html>"), None);
    }
}

#[cfg(test)]
mod bound_tests {
    use super::*;

    /// A GIF of `frames` 1×1 frames on a `w`×`h` canvas.
    fn gif(w: u16, h: u16, frames: usize) -> Vec<u8> {
        let mut out = b"GIF89a".to_vec();
        out.extend(w.to_le_bytes());
        out.extend(h.to_le_bytes());
        out.extend([0x80, 0, 0]); // a 2-color global table
        out.extend([0, 0, 0, 255, 255, 255]);
        for _ in 0..frames {
            out.extend([0x21, 0xF9, 4, 0, 10, 0, 0, 0]); // graphic control
            out.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
            out.extend([2, 2, 0x4C, 0x01, 0]);
        }
        out.push(0x3B);
        out
    }

    #[test]
    fn gif_frames_are_counted_from_the_block_structure() {
        assert_eq!(gif_frames(&gif(10, 20, 3)), Some((10, 20, 3)));
        assert_eq!(gif_frames(b"not a gif at all"), None);
    }

    #[test]
    fn an_animation_past_the_budget_shows_still() {
        let bytes = gif(4000, 4000, 9);
        let (format, _, _) = bounded(ImageFormat::Gif, bytes).expect("a still frame");
        assert_eq!(format, ImageFormat::Png);
        let small = gif(10, 10, 3);
        assert_eq!(bounded(ImageFormat::Gif, small).unwrap().0, ImageFormat::Gif);
    }

    #[test]
    fn a_huge_svg_is_drawn_smaller() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="60000" height="30000"><rect width="10" height="10"/></svg>"#;
        let (format, png, density) = bounded(ImageFormat::Svg, svg.to_vec()).expect("drawn");
        assert_eq!(format, ImageFormat::Png);
        assert!(density < 0.1, "{density}");
        assert!(png.len() < 10 * 1024 * 1024);
        let small = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="20"/>"#;
        assert_eq!(bounded(ImageFormat::Svg, small.to_vec()).unwrap().0, ImageFormat::Svg);
    }
}
