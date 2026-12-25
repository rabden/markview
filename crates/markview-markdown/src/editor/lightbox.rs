//! markview: an image opened large. A click on an image while reading (a
//! single image or one of an image grid) grows it from where it sits on the
//! page to the middle of the window over a dimmed page; a click anywhere or
//! Escape shrinks it back into its place. The picture on the page hides
//! while its large copy is out, so the two read as one image moving.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::{Icon, IconName};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, Context, ElementId, ImageSource, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Resource, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
    anchored, canvas, deferred, div, point, px, size,
};

use super::theme::ActiveEditorTheme as _;
use super::view::NotionEditor;
use crate::parse::parser::Length;

const DURATION: Duration = Duration::from_millis(280);
/// Room kept clear around the large image.
const MARGIN: f32 = 32.0;
/// How far past its own size a small picture is enlarged.
const MAX_UPSCALE: f32 = 2.0;

pub(crate) struct Lightbox {
    source: ImageSource,
    crop: Option<[f32; 4]>,
    /// Where the image sits on the page, in window coordinates.
    from: Bounds<Pixels>,
    opened: Instant,
    closing: Option<Instant>,
}

thread_local! {
    /// The page bounds of the image that is out, so its place on the page
    /// draws nothing meanwhile.
    static OUT: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

impl NotionEditor {
    pub fn open_lightbox(&mut self, source: ImageSource, crop: Option<[f32; 4]>, from: Bounds<Pixels>, cx: &mut Context<Self>) {
        OUT.with(|out| out.set(Some(from)));
        self.lightbox = Some(Lightbox { source, crop, from, opened: Instant::now(), closing: None });
        cx.notify();
    }

    pub fn lightbox_is_open(&self) -> bool {
        self.lightbox.as_ref().is_some_and(|l| l.closing.is_none())
    }

    pub fn close_lightbox(&mut self, cx: &mut Context<Self>) {
        if let Some(lightbox) = self.lightbox.as_mut()
            && lightbox.closing.is_none()
        {
            // Shrink back from wherever the opening got to.
            let shown = progress(lightbox.opened.elapsed());
            let skipped = DURATION.mul_f32(1.0 - shown);
            lightbox.closing = Some(Instant::now() - skipped);
            cx.notify();
        }
    }

    pub(crate) fn render_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let reduce = cx.editor_theme().reduce_motion;
        let lightbox = self.lightbox.as_ref()?;
        let shown = match (lightbox.closing, reduce) {
            (Some(_), true) => 0.0,
            (None, true) => 1.0,
            (Some(at), false) => 1.0 - progress(at.elapsed()),
            (None, false) => progress(lightbox.opened.elapsed()),
        };
        if lightbox.closing.is_some() && shown <= 0.0 {
            self.lightbox = None;
            OUT.with(|out| out.set(None));
            cx.notify();
            return None;
        }
        if shown < 1.0 && shown > 0.0 {
            window.request_animation_frame();
        }
        let t = ease(shown);

        // The room for the picture and its dimming: the window less the
        // shadow margin a client-drawn frame keeps around it. gpui-kit's own
        // backdrop paints the whole surface, margin included, which is how
        // the dim bled out of the window. The settings dialog lays out in
        // this same area, and its scrim is clipped to it, for that reason.
        let viewport = window.viewport_size();
        let pad = gpui_kit::component::window_paddings(window);
        let corners = gpui_kit::component::window_inner_corner_radii(window);
        let area = Bounds::new(
            point(pad.left, pad.top),
            size(
                (viewport.width - pad.left - pad.right).max(px(0.)),
                (viewport.height - pad.top - pad.bottom).max(px(0.)),
            ),
        );
        let (vw, vh) = (f32::from(area.size.width), f32::from(area.size.height));
        let from = lightbox.from;
        let (fw, fh) = (f32::from(from.size.width).max(1.0), f32::from(from.size.height).max(1.0));
        let (nw, nh) = crate::render::image::natural_size(&lightbox.source, window, cx)
            .map(|(w, h)| match lightbox.crop {
                Some([_, _, cw, ch]) => (w * cw, h * ch),
                None => (w, h),
            })
            .unwrap_or((fw, fh));
        let fit = ((vw - MARGIN * 2.0) / nw).min((vh - MARGIN * 2.0) / nh).min(MAX_UPSCALE);
        // Never smaller than on the page.
        let scale = fit.max(fw / nw);
        let (tw, th) = (nw * scale, nh * scale);
        let to = Bounds::new(
            point(area.origin.x + px((vw - tw) / 2.0), area.origin.y + px((vh - th) / 2.0)),
            size(px(tw), px(th)),
        );
        let lerp = |a: Pixels, b: Pixels| a + (b - a) * t;
        let rect = Bounds::new(
            point(lerp(from.origin.x, to.origin.x), lerp(from.origin.y, to.origin.y)),
            size(lerp(from.size.width, to.size.width), lerp(from.size.height, to.size.height)),
        );
        let p = crate::theme::Palette::current(cx);
        let radius = cx.editor_theme().radius * (1.0 - t) + px(crate::theme::RADIUS_CARD) * t;
        let editor = cx.entity().downgrade();
        let close_editor = editor.clone();
        let caption = caption_for(&lightbox.source);
        let picture = crate::render::image::doc_image(
            lightbox.source.clone(),
            Some(Length::Px(f32::from(rect.size.width))),
            Some(Length::Px(f32::from(rect.size.height))),
        )
        .crop(lightbox.crop)
        .radius(radius);

        Some(
            deferred(
                anchored().position_mode(gpui_kit::AnchoredPositionMode::Window).position(area.origin).child(
                    div()
                        .id("lightbox")
                        .occlude()
                        .w(area.size.width)
                        .h(area.size.height)
                        .rounded_tl(corners.top_left)
                        .rounded_tr(corners.top_right)
                        .rounded_bl(corners.bottom_left)
                        .rounded_br(corners.bottom_right)
                        .overflow_hidden()
                        .bg(gpui_kit::black().opacity(0.82 * t))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            _ = editor.update(cx, |editor, cx| editor.close_lightbox(cx));
                        })
                        .child(
                            div()
                                .absolute()
                                .left(rect.origin.x - area.origin.x)
                                .top(rect.origin.y - area.origin.y)
                                .w(rect.size.width)
                                .h(rect.size.height)
                                .when(t > 0.5, |el| el.shadow_lg())
                                .child(picture),
                        )
                        .child(
                            div()
                                .id("lightbox-close")
                                .absolute()
                                .top(p.ui_px(20.))
                                .right(p.ui_px(20.))
                                .w(p.ui_px(36.))
                                .h(p.ui_px(36.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .occlude()
                                .cursor_pointer()
                                .opacity(t)
                                .text_color(gpui_kit::white().opacity(0.92))
                                .hover(|s| s.bg(gpui_kit::white().opacity(0.12)))
                                .on_click(move |_, _, cx| {
                                    _ = close_editor.update(cx, |editor, cx| editor.close_lightbox(cx));
                                })
                                .child(crate::liquid_glass::glass_popover_backdrop(p.ui_f32(18.0), true))
                                .child(
                                    div()
                                        .relative()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(Icon::new(IconName::Close).size(p.ui_px(16.))),
                                ),
                        )
                        .when_some(caption, |el, caption| {
                            el.child(
                                div()
                                    .absolute()
                                    .bottom(p.ui_px(20.))
                                    .left_0()
                                    .right_0()
                                    .flex()
                                    .justify_center()
                                    .child(
                                        div()
                                            .relative()
                                            .flex()
                                            .items_center()
                                            .h(p.ui_px(30.))
                                            .px(p.ui_px(14.))
                                            .rounded_full()
                                            .opacity(t * 0.9)
                                            .text_size(p.ui_px(12.0))
                                            .text_color(gpui_kit::white().opacity(0.88))
                                            .whitespace_nowrap()
                                            .child(crate::liquid_glass::glass_popover_backdrop(p.ui_f32(15.0), true))
                                            .child(
                                                div()
                                                    .relative()
                                                    .max_w(px((vw - MARGIN * 2.0).max(160.0)))
                                                    .truncate()
                                                    .child(caption),
                                            ),
                                    ),
                            )
                        }),
                ),
            )
            .with_priority(super::toolbar::OVERLAY_PRIORITY + 10)
            .into_any_element(),
        )
    }
}

/// Best-effort filename extracted from a lightbox image source for the caption pill.
fn caption_for(source: &ImageSource) -> Option<String> {
    let ImageSource::Resource(resource) = source else {
        return None;
    };
    let raw = match resource {
        Resource::Path(path) => path.file_name()?.to_string_lossy().into_owned(),
        Resource::Uri(uri) => {
            let s = uri.as_ref();
            if s.starts_with("data:") {
                return None;
            }
            let without_query = s.split(['?', '#']).next().unwrap_or(s);
            without_query.rsplit('/').next()?.to_string()
        }
        Resource::Embedded(path) => path.as_ref().rsplit('/').next()?.to_string(),
    };
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// How far an opening that started `elapsed` ago has got, 0 to 1.
fn progress(elapsed: Duration) -> f32 {
    (elapsed.as_secs_f32() / DURATION.as_secs_f32()).clamp(0.0, 1.0)
}

/// Ease out, quickly away and gently in.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// An image on the page that opens large on a click: `content` draws it,
/// `source` is what the large view shows. While its large copy is out, its
/// place on the page stays empty.
pub fn zoomable(
    id: impl Into<ElementId>,
    content: AnyElement,
    source: ImageSource,
    crop: Option<[f32; 4]>,
    editor: WeakEntity<NotionEditor>,
) -> AnyElement {
    let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
    let seen = bounds.clone();
    div()
        .id(id)
        .relative()
        .cursor_pointer()
        .child(content)
        .child(
            canvas(
                move |b, _, _| {
                    seen.set(Some(b));
                },
                move |b, _, window, cx| {
                    // The large copy stands in for this one while it is
                    // out: the page shows through where it was.
                    let out = OUT.with(Cell::get).is_some_and(|out| {
                        (out.origin.x - b.origin.x).abs() < px(1.)
                            && (out.origin.y - b.origin.y).abs() < px(1.)
                            && (out.size.width - b.size.width).abs() < px(1.)
                    });
                    if out {
                        use gpui_kit::component::ActiveTheme as _;
                        window.paint_quad(gpui_kit::fill(b, cx.theme().background));
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .on_click(move |_, _, cx: &mut App| {
            let Some(from) = bounds.get() else { return };
            let source = source.clone();
            _ = editor.update(cx, |editor, cx| editor.open_lightbox(source, crop, from, cx));
        })
        .into_any_element()
}
