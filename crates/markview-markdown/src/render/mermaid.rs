//! Isolated native Mermaid adapter. Call only on a background executor.
//!
//! Palette ported from zeron's `crates/ui/src/markdown/mermaid.rs` (MIT,
//! (c) 2026 Wing); diagrams drawn by rusty-mermaid (MIT, base58ed).
use crate::theme::Palette as Theme;
use rusty_mermaid::{Color, Primitive, Scene};
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Mutex;

pub const MAX_SOURCE_BYTES: usize = 16 * 1024;
/// Bounded raster targets for diagram PNG decoding (used by `render/mod.rs`).
pub const MAX_RASTER_WIDTH: u32 = 1024;
pub const MAX_RASTER_HEIGHT: u32 = 1024;
pub const MAX_RASTER_SCALE: f32 = 1.0;
/// Maximum cached Mermaid SVG entries and total byte budget (12 entries / 16 MB).
const MAX_CACHE_ENTRIES: usize = 12;
const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;
// This backend has no cooperative cancellation. Bound inputs and serialize its
// CPU work across previews; UI owners discard results from superseded revisions.
static RENDER_LOCK: Mutex<()> = Mutex::new(());
static SVG_CACHE: Mutex<Option<MermaidCache>> = Mutex::new(None);

struct MermaidCache {
    entries: HashMap<u64, String>,
    order: VecDeque<u64>,
    bytes: usize,
}

impl MermaidCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
        }
    }

    fn get(&mut self, key: u64) -> Option<String> {
        let svg = self.entries.get(&key)?.clone();
        if let Some(pos) = self.order.iter().position(|&k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key);
        Some(svg)
    }

    fn insert(&mut self, key: u64, svg: String) {
        let entry_bytes = svg.len();
        if entry_bytes > MAX_CACHE_BYTES {
            return;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.len());
            if let Some(pos) = self.order.iter().position(|&k| k == key) {
                self.order.remove(pos);
            }
        }
        while self.entries.len() >= MAX_CACHE_ENTRIES
            || self.bytes.saturating_add(entry_bytes) > MAX_CACHE_BYTES
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(old.len());
            }
        }
        self.bytes += entry_bytes;
        self.order.push_back(key);
        self.entries.insert(key, svg);
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.entries.shrink_to_fit();
        self.order.clear();
        self.order.shrink_to_fit();
        self.bytes = 0;
    }
}

/// Clear the bounded Mermaid SVG cache and release its heap capacity.
pub fn clear_mermaid_cache() {
    let mut guard = SVG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cache) = guard.as_mut() {
        cache.clear();
    }
}

/// Compute a clamped `(scale, width_px, height_px)` keeping diagram rasters
/// within `MAX_RASTER_WIDTH x MAX_RASTER_HEIGHT` and `MAX_RASTER_SCALE`.
#[allow(dead_code)]
pub fn bounded_raster_size(width: f32, height: f32) -> (f32, u32, u32) {
    let safe_w = width.max(1.0);
    let safe_h = height.max(1.0);
    let scale = MAX_RASTER_SCALE
        .min(MAX_RASTER_WIDTH as f32 / safe_w)
        .min(MAX_RASTER_HEIGHT as f32 / safe_h);
    let w = (safe_w * scale).ceil().clamp(1.0, MAX_RASTER_WIDTH as f32) as u32;
    let h = (safe_h * scale).ceil().clamp(1.0, MAX_RASTER_HEIGHT as f32) as u32;
    (scale, w, h)
}

fn cache_key(source: &str, palette: &Palette) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    palette.dark.hash(&mut hasher);
    palette.font.hash(&mut hasher);
    source.hash(&mut hasher);
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        palette.canvas,
        palette.edge_label_bg,
        palette.node,
        palette.group,
        palette.text,
        palette.label,
        palette.line,
        palette.border,
        palette.node_border,
        palette.grid,
        palette.accent_line,
        palette.accent_wash,
    )
    .hash(&mut hasher);
    hasher.finish()
}

/// Zeron's diagram style. The canvas is left transparent so the diagram sits
/// on its fence body; `canvas` is that body's opaque approximation, used where
/// the engine needs a solid fill (edge label pills).
#[derive(Clone)]
pub struct Palette {
    dark: bool,
    font: String,
    canvas: Color,
    edge_label_bg: Color,
    node: Color,
    group: Color,
    text: Color,
    label: Color,
    line: Color,
    border: Color,
    node_border: Color,
    grid: Color,
    accent_line: Color,
    accent_wash: Color,
}

fn color(color: gpui_kit::Hsla, background: gpui_kit::Hsla) -> Color {
    let mut c = color.to_rgb();
    let bg = background.to_rgb();
    c.r = c.r * c.a + bg.r * (1.0 - c.a);
    c.g = c.g * c.a + bg.g * (1.0 - c.a);
    c.b = c.b * c.a + bg.b * (1.0 - c.a);
    let channel = |v: f32| (v * 255.0).round() as u8;
    Color::rgb(channel(c.r), channel(c.g), channel(c.b))
}

impl Palette {
    pub fn from_theme(theme: &Theme) -> Self {
        let dark = theme.dark;
        let canvas = Self::plate(theme);
        // Nodes are cards lifted off the fence: white in light, one ink step
        // up in dark, where the panel is already the deepest plane.
        let node = if dark {
            canvas.blend(theme.ink(0.06))
        } else {
            theme.bg
        };
        Self {
            dark,
            // The engine measures text in a monospace advance; a mono face
            // keeps labels inside the boxes it sizes.
            font: theme.font_mono.to_string(),
            canvas: color(canvas, theme.bg),
            edge_label_bg: color(canvas, theme.bg),
            node: color(node, canvas),
            group: color(theme.ink(0.03), canvas),
            text: color(theme.text, node),
            label: color(theme.text_muted, canvas),
            line: color(theme.text_muted.opacity(if dark { 0.80 } else { 0.75 }), canvas),
            border: color(theme.border_strong, canvas),
            node_border: color(theme.border_strong.blend(theme.accent.opacity(0.18)), canvas),
            grid: color(theme.border, canvas),
            accent_line: color(theme.accent.opacity(if dark { 0.78 } else { 0.6 }), canvas),
            accent_wash: color(theme.accent.opacity(if dark { 0.18 } else { 0.12 }), node),
        }
    }

    /// The fence body, an ink wash over the panel (see `code_block_frame`).
    /// Also the fill behind a diagram shown off its fence, as in the lightbox.
    pub fn plate(theme: &Theme) -> gpui_kit::Hsla {
        theme.bg.blend(theme.ink(0.035))
    }

    fn engine_theme(&self) -> rusty_mermaid::Theme {
        let mut theme = if self.dark {
            rusty_mermaid::Theme::dark()
        } else {
            rusty_mermaid::Theme::light()
        };
        theme.node_fill = self.node;
        theme.node_stroke = self.border;
        theme.node_text = self.text;
        theme.edge_stroke = self.line;
        theme.edge_label_text = self.label;
        theme.edge_label_bg = self.edge_label_bg;
        theme.start_fill = self.text;
        theme.end_inner_fill = self.accent_line;
        theme.composite_fill = self.group;
        theme.composite_stroke = self.border;
        theme.composite_label = self.label;
        theme.note_fill = self.accent_wash;
        theme.note_stroke = self.accent_line;
        theme.note_text = self.text;
        theme.subgraph_fill = self.group;
        theme.subgraph_stroke = self.border;
        theme.subgraph_label = self.label;
        theme.divider_stroke = self.border;
        theme.region_stroke = self.border;
        theme.lifeline_stroke = self.border;
        theme.activation_fill = self.accent_wash;
        theme.activation_stroke = self.accent_line;
        theme.grid_stroke = self.grid;
        theme.muted_text = self.label;
        theme.face_fill = self.node;
        theme.detail_stroke = self.line;
        // White leaves the canvas out of the SVG: the fence shows through.
        theme.background = Color::WHITE;
        theme
    }
}

pub fn render(source: &str, palette: &Palette) -> Result<String, String> {
    if source.len() > MAX_SOURCE_BYTES
        || source.lines().count() > 256
        || source
            .split(|c: char| c.is_whitespace() || matches!(c, ';' | '>' | '{' | '}'))
            .count()
            > 2048
    {
        return Err("Diagram exceeds preview complexity limit".into());
    }
    let key = cache_key(source, palette);
    {
        let mut guard = SVG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(svg) = guard.as_mut().and_then(|c| c.get(key)) {
            return Ok(svg);
        }
    }
    let _guard = RENDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let result = std::panic::catch_unwind(|| {
        let theme = palette.engine_theme();
        let raw_scene = rusty_mermaid::render(source, &theme).map_err(|e| e.to_string())?;
        let scene = restyle(&raw_scene, palette);
        // Release the unstyled scene immediately before building SVG output.
        drop(raw_scene);
        let svg = rusty_mermaid::svg::SvgRenderer::with_theme(&theme).render_themed(&scene, &theme);
        drop(scene);
        drop(theme);
        if svg.len() > 2 * 1024 * 1024 {
            return Err("Diagram output exceeds preview size limit".into());
        }
        Ok(svg)
    })
    .unwrap_or_else(|_| Err("Diagram could not be rendered".into()));
    if let Ok(ref svg) = result {
        let mut guard = SVG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        guard.get_or_insert_with(MermaidCache::new).insert(key, svg.clone());
    }
    result
}

/// Finishing touches the engine's theme cannot express: the reading font,
/// softer node corners and decisions in the accent. Only shapes still in the
/// palette's own colors change, so explicit `style`/`classDef` colors survive.
fn restyle(scene: &Scene, palette: &Palette) -> Scene {
    let mut out = Scene::new(scene.width, scene.height);
    for element in scene.elements() {
        let primitive = restyle_primitive(element.primitive.clone(), palette);
        match element.id.clone() {
            Some(id) => out.push_identified(primitive, id),
            None => out.push(primitive),
        }
    }
    for binding in scene.edge_bindings() {
        out.push_edge_binding(binding.clone());
    }
    out
}

fn restyle_primitive(primitive: Primitive, palette: &Palette) -> Primitive {
    let plain = |style: &rusty_mermaid::Style| {
        style.fill == Some(palette.node) && style.stroke == Some(palette.border)
    };
    match primitive {
        Primitive::Text {
            position,
            content,
            anchor,
            mut style,
        } => {
            style.font_family = palette.font.clone();
            Primitive::Text {
                position,
                content,
                anchor,
                style,
            }
        }
        Primitive::Rect {
            bbox,
            rx,
            ry,
            mut style,
        } if rx == 0.0 && ry == 0.0 && plain(&style) => {
            style.stroke = Some(palette.node_border);
            Primitive::Rect {
                bbox,
                rx: 8.0,
                ry: 8.0,
                style,
            }
        }
        Primitive::Polygon { points, mut style } if plain(&style) && is_diamond(&points) => {
            style.fill = Some(palette.accent_wash);
            style.stroke = Some(palette.accent_line);
            Primitive::Polygon { points, style }
        }
        Primitive::Group {
            transform,
            children,
        } => Primitive::Group {
            transform,
            children: children
                .into_iter()
                .map(|child| restyle_primitive(child, palette))
                .collect(),
        },
        other => other,
    }
}

/// A rhombus: top, right, bottom and left corners in that order.
fn is_diamond(points: &[rusty_mermaid::Point]) -> bool {
    let [top, right, bottom, left] = points else {
        return false;
    };
    (top.x - bottom.x).abs() < 0.05
        && (left.y - right.y).abs() < 0.05
        && left.x < top.x
        && top.x < right.x
        && top.y < left.y
        && left.y < bottom.y
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> Palette {
        Palette::from_theme(&Theme::light(&Default::default()))
    }

    fn rects(svg: &str) -> Vec<&str> {
        svg.split('<').filter(|tag| tag.starts_with("rect ")).collect()
    }

    fn area(tag: &str) -> (f32, f32, f32, f32) {
        let get = |name: &str| -> f32 {
            let at = tag.find(&format!(" {name}=\"")).unwrap() + name.len() + 3;
            tag[at..].split('"').next().unwrap().parse().unwrap()
        };
        (get("x"), get("y"), get("width"), get("height"))
    }

    #[test]
    fn edge_labels_stay_off_the_boxes() {
        let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/html-readme.md")).unwrap();
        let flow: String = source
            .lines()
            .skip_while(|line| !line.starts_with("```mermaid"))
            .skip(1)
            .take_while(|line| !line.starts_with("```"))
            .map(|line| format!("{line}\n"))
            .collect();
        let svg = render(&flow, &light()).expect("renders");
        // Label pills are the hairline-stroked rectangles.
        let (labels, boxes): (Vec<&str>, Vec<&str>) = rects(&svg).into_iter().partition(|t| t.contains("stroke-width=\"0.5\""));
        assert!(!labels.is_empty() && !boxes.is_empty());
        for label in labels.iter().map(|t| area(t)) {
            for b in boxes.iter().map(|t| area(t)) {
                let apart = label.0 + label.2 <= b.0 || b.0 + b.2 <= label.0 || label.1 + label.3 <= b.1 || b.1 + b.3 <= label.1;
                assert!(apart, "label {label:?} over box {b:?}");
            }
        }
    }

    #[test]
    fn the_dark_styled_flow_renders_light_labels() {
        let source = "graph TD\n    A[Trigger] --> B[Menu]\n    style A fill:#1e1e2e,stroke:#cba6f7\n";
        let svg = render(source, &light()).expect("renders");
        let label = svg.split("<text ").find(|t| t.contains(">Trigger<")).expect("the label");
        assert!(label.contains("fill=\"#ffffff\""), "the label takes a light color: {label}");
    }

    #[test]
    fn boxes_round_and_decisions_take_the_accent() {
        let palette = light();
        let svg = render("flowchart TD\n  A[Start] --> B{Ok?}\n  B --> C[Done]\n  style C fill:#fde68a\n", &palette).expect("renders");
        let node = format!("fill=\"{}\" stroke=\"{}\"", palette.node, palette.node_border);
        let start = rects(&svg).into_iter().find(|t| t.contains(&node)).expect("a plain box");
        assert!(start.contains("rx=\"8\""), "{start}");
        let styled = rects(&svg).into_iter().find(|t| t.contains("#fde68a")).expect("the styled box");
        assert!(styled.contains("fill=\"#fde68a\""));
        let decision = svg.split("<polygon ").nth(1).expect("the decision");
        assert!(decision.contains(&format!("fill=\"{}\"", palette.accent_wash)), "{decision}");
        assert!(svg.contains(&format!("font-family=\"{}\"", palette.font)));
        assert!(!svg.contains("width=\"100%\""), "no canvas: the fence shows through");
    }

    #[test]
    fn every_diagram_type_renders_in_both_appearances() {
        let sources = [
            "flowchart LR\n  A --> B",
            "sequenceDiagram\n  Alice->>Bob: Hi\n  Bob-->>Alice: Hello",
            "classDiagram\n  Animal <|-- Dog\n  Animal : +eat()",
            "stateDiagram-v2\n  [*] --> Still\n  Still --> [*]",
            "erDiagram\n  CUSTOMER ||--o{ ORDER : places",
            "requirementDiagram\n  requirement r1 {\n    id: 1\n    text: works\n  }",
            "pie title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85",
            "xychart-beta\n  x-axis [a, b, c]\n  bar [1, 3, 2]",
            "gantt\n  title Plan\n  dateFormat YYYY-MM-DD\n  section A\n  Task : a1, 2026-01-01, 3d",
            "radar-beta\n  axis A, B, C\n  curve c1{1, 2, 3}",
            "quadrantChart\n  x-axis Low --> High\n  y-axis Low --> High\n  A: [0.3, 0.6]",
            "sankey-beta\n  A,B,10\n  A,C,5",
            "mindmap\n  root\n    a\n    b",
            "treemap-beta\n  \"Root\"\n    \"A\": 10\n    \"B\": 20",
            "timeline\n  2025 : one\n  2026 : two",
            "journey\n  title Day\n  section Work\n    Code: 5: Me",
            "kanban\n  todo[Todo]\n    a[Write]",
            "gitGraph\n  commit\n  branch dev\n  commit",
            "C4Context\n  Person(u, \"User\")\n  System(s, \"System\")\n  Rel(u, s, \"Uses\")",
            "architecture-beta\n  service a(server)[A]\n  service b(database)[B]\n  a:R -- L:b",
            "packet-beta\n  0-15: \"Source\"\n  16-31: \"Dest\"",
            "block-beta\n  columns 2\n  a b",
        ];
        let dark = Palette::from_theme(&Theme::dark(&Default::default()));
        for palette in [light(), dark] {
            for source in sources {
                let svg = render(source, &palette).unwrap_or_else(|e| panic!("{source}: {e}"));
                resvg::usvg::Tree::from_str(&svg, &Default::default()).unwrap_or_else(|e| panic!("{source}: {e}"));
            }
        }
    }

    #[test]
    fn oversized_and_broken_sources_are_errors() {
        assert!(render(&"A".repeat(MAX_SOURCE_BYTES + 1), &light()).is_err());
        assert!(render("notadiagram", &light()).is_err());
    }
}
