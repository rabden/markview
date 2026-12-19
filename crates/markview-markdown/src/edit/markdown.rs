//! Markdown files in and out of the block editor.
//!
//! The editor keeps formatting as marks over plain text, so a file is parsed
//! into blocks on open and written back on save. Two promises hold:
//!
//! - A block you did not touch is written back byte for byte, with the blank
//!   lines, link definitions and anything else that sat before it. Each block
//!   carries its source and a fingerprint of what it parsed to; on save, a
//!   block whose content still matches its fingerprint writes its source.
//! - Inline syntax the editor has no mark for (an inline image, `$math$`, a
//!   footnote reference, an escape) stays in the text as its own source, so
//!   it survives an edit of the block around it.
//!
//! Anything that is not a block the editor knows (HTML, front matter,
//! footnote definitions, a list item holding a code block…) becomes a Raw
//! block holding its exact source.

use std::ops::Range;
use std::path::Path;

use crate::editor::block::{BlockAttrs, BlockContent, types};
use crate::editor::mark::{Mark, MarkKind, MarkList};
use crate::editor::table_content;
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// markview: how deep a list may nest before it is kept as source.
const MAX_LIST_DEPTH: usize = 32;

/// Our own node types, registered beside gpui-notion's.
pub mod kinds {
    pub const RAW: &str = "raw";
    pub const MATH: &str = "math";
    pub const MERMAID: &str = "mermaid";
    /// A table of only images, shown as a grid: see [`super::super::image_grid`].
    pub const IMAGE_GRID: &str = "imageGrid";
}

/// An image block's size and crop, when it has them: saved as an HTML
/// `<img>` (GitHub honours `width` and `height`; `data-crop` is markview's
/// own and other apps ignore it, showing the whole picture).
pub mod image_attrs {
    /// Width in pixels.
    pub const WIDTH: &str = "img.width";
    /// Height in pixels, only when the picture is stretched.
    pub const HEIGHT: &str = "img.height";
    /// The part of the picture shown: `x y w h`, fractions of its size.
    pub const CROP: &str = "img.crop";
    /// The HTML attribute the crop is saved in.
    pub const CROP_ATTRIBUTE: &str = "data-crop";

    /// A crop as written, `x y w h` in fractions, when it is one.
    pub fn parse_crop(value: &str) -> Option<[f32; 4]> {
        let parts: Vec<f32> = value.split_whitespace().filter_map(|p| p.parse().ok()).collect();
        let [x, y, w, h] = parts.as_slice() else { return None };
        let ok = (0.0..1.0).contains(x) && (0.0..1.0).contains(y) && *w > 0.0 && *h > 0.0 && x + w <= 1.0001 && y + h <= 1.0001;
        ok.then_some([*x, *y, *w, *h])
    }

    pub fn write_crop(crop: [f32; 4]) -> String {
        crop.map(|v| format!("{:.4}", v).trim_end_matches('0').trim_end_matches('.').to_string()).join(" ")
    }
}

/// Text between the previous block and this one: blank lines, link
/// definitions, indentation.
const LEAD: &str = "md.lead";
/// The block's own source.
const SOURCE: &str = "md.src";
/// What the block parsed to, to tell an untouched block from an edited one.
const PRINT: &str = "md.fp";
/// Which parsed block this is; a split copies attributes, and only the first
/// block holding an id may reuse its lead and source.
const ID: &str = "md.id";
/// A list item's marker as written (`* `, `3) `, `- [x] `).
const MARKER: &str = "md.marker";
/// A table's column alignment row.
/// Column alignments, `|`-separated, in the attribute the editor keeps in
/// step when columns are added or removed.
const ALIGN: &str = crate::editor::grid::COLUMNS_ATTRIBUTE;
/// The GFM alert kind of a callout (`NOTE`, `TIP`…).
const ALERT: &str = "md.alert";
/// Whatever follows the last block.
const TAIL: &str = "md.tail";
/// An image path as written, when `src` holds it resolved for display.
const HREF: &str = "md.href";
/// The resolved path `src` was set to, to tell whether it changed since.
const RESOLVED: &str = "md.resolved";
/// A code fence's info string as written, when it says more than the
/// language (```` ```rust title="a.rs" ````).
const INFO: &str = "md.info";
/// The fence a math block was written in: `math` for GitHub's
/// ```` ```math ```` fence; `$$` otherwise.
const MATH_FENCE: &str = "md.fence";
/// The table cell text, in gpui-notion's own attribute.
const CELLS: &str = "cells";

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
}

// ------------------------------------------------------------------- parse

/// Parse a Markdown file into editor blocks. Relative image paths are
/// resolved against `base`, the file's folder, so the editor can show them.
pub fn parse_in(source: &str, base: Option<&Path>) -> Vec<BlockContent> {
    let mut blocks = parse(source);
    let Some(base) = base else { return blocks };
    for block in &mut blocks {
        if block.ty.as_ref() == kinds::IMAGE_GRID || block.ty.as_ref() == kinds::RAW {
            // Raw HTML draws its `<img>`s from the file's folder too.
            block.attrs.set_extra(super::image_grid::BASE, base.to_string_lossy().to_string());
            continue;
        }
        let Some(src) = block.attrs.src.clone().filter(|_| block.ty.as_ref() == types::IMAGE) else {
            continue;
        };
        if src.contains("://") || src.starts_with('/') || src.starts_with("data:") {
            continue;
        }
        let resolved = base.join(src.as_ref()).to_string_lossy().to_string();
        block.attrs.set_extra(HREF, src.to_string());
        block.attrs.set_extra(RESOLVED, resolved.clone());
        block.attrs.src = Some(resolved.into());
    }
    blocks
}

/// Parse a Markdown file into editor blocks.
pub fn parse(source: &str) -> Vec<BlockContent> {
    parse_spans(source, true).0
}

/// Where each editor block of `source` starts, in bytes: one entry per
/// block [`parse`] makes, in order. Ties a scroll position in the editor to
/// the same place in the preview.
pub fn block_starts(source: &str) -> Vec<usize> {
    parse_spans(source, false).1
}

/// One heading of a document's outline, as the editor shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    /// Where the heading starts in the source, in bytes.
    pub start: usize,
    /// Its place among the editor's blocks.
    pub block: usize,
}

/// The document's top-level headings: the heading blocks [`parse`] makes
/// that are not inside a list item or a toggle. Read off the same parse as
/// the blocks, so the outline lists exactly the headings the document
/// shows; a second parser with its own options drifts from it.
pub fn outline(source: &str) -> Vec<Heading> {
    let (blocks, starts) = parse_spans(source, false);
    blocks
        .iter()
        .zip(&starts)
        .enumerate()
        .filter(|(_, (block, _))| block.ty.as_ref() == types::HEADING && block.indent == 0)
        .filter(|(_, (block, _))| !block.text.trim().is_empty())
        .map(|(ix, (block, &start))| Heading {
            level: block.attrs.level.max(1),
            text: block.text.clone(),
            start,
            block: ix,
        })
        .collect()
}

/// The blocks of `source` and where each starts. `stamp` keeps on each
/// block what writing it back byte for byte needs (its source, the text
/// before it, a fingerprint); [`block_starts`] only wants the offsets, and
/// skipping that saves most of the work on a long file.
fn parse_spans(source: &str, stamp: bool) -> (Vec<BlockContent>, Vec<usize>) {
    // Front matter only counts at the very top, as on GitHub: pulldown-cmark
    // reads any `---` … `---` pair as a metadata block, so a file of
    // sections between rules came out as every other section in one Raw.
    let front = front_matter_len(source);
    let events: Vec<(Event, Range<usize>)> = Parser::new_ext(&source[front..], options())
        .into_offset_iter()
        .map(|(event, range)| (event, range.start + front..range.end + front))
        .collect();
    let mut parser = BlockParser { src: source, events: &events, ix: 0, out: Vec::new() };
    if front > 0 {
        parser.push_raw(0..front);
    }
    parser.blocks();

    let mut blocks = toggles(html_regions(source, parser.out));
    let mut end = 0;
    let mut n = 0;
    let mut starts = Vec::with_capacity(blocks.len());
    for (block, range) in blocks.iter_mut() {
        if block.ty.as_ref() == CLOSE_DETAILS {
            // The serializer writes the closing tag itself; leave it out of
            // the next block's lead.
            end = range.end;
            continue;
        }
        if stamp {
            let lead = &source[end.min(range.start)..range.start];
            let print = fingerprint(block);
            block.attrs.set_extra(LEAD, lead.to_string());
            block.attrs.set_extra(SOURCE, source[range.clone()].to_string());
            block.attrs.set_extra(PRINT, print);
            block.attrs.set_extra(ID, n.to_string());
        }
        starts.push(range.start);
        n += 1;
        end = range.end;
    }
    let mut blocks: Vec<BlockContent> = blocks
        .into_iter()
        .map(|(block, _)| block)
        .filter(|block| block.ty.as_ref() != CLOSE_DETAILS)
        .collect();
    match blocks.last_mut() {
        Some(last) => last.attrs.set_extra(TAIL, source[end..].to_string()),
        None if !source.trim().is_empty() => {
            // Nothing the parser calls a block (only link definitions, say):
            // keep the file as it is.
            blocks.push(raw(source.trim_end_matches('\n')));
            starts.push(0);
        }
        None => {}
    }
    (blocks, starts)
}

/// The length of the YAML front matter that opens `source`, its closing
/// line included: a `---` first line, up to a line that is `---` or `...`.
/// 0 when the file has none.
fn front_matter_len(source: &str) -> usize {
    let mut lines = source.split_inclusive('\n');
    let Some(first) = lines.next() else { return 0 };
    if first.trim_end() != "---" {
        return 0;
    }
    let mut end = first.len();
    for (n, line) in lines.enumerate() {
        end += line.len();
        let line = line.trim_end();
        if line == "---" || line == "..." {
            // Something between the two lines; `---` `---` is two rules.
            return if n > 0 { end } else { 0 };
        }
    }
    0
}

/// Blocks to paste, from Markdown on the clipboard: parsed like a file,
/// without what ties a parsed block to its place in one, so the pasted
/// blocks never take an existing block's source or spacing.
pub fn paste_blocks(text: &str) -> Vec<BlockContent> {
    // A paragraph pasted across several lines is several lines of text, as
    // Notion takes it, not one paragraph joined by spaces.
    let mut blocks = Vec::new();
    for block in parse(&lines_apart(text)) {
        let source = block.attrs.extra(SOURCE).map(|s| s.to_string()).unwrap_or_default();
        if block.ty.as_ref() == types::PARAGRAPH && source.contains('\n') {
            for line in source.lines().filter(|line| !line.trim().is_empty()) {
                blocks.extend(parse(line.trim_start()));
            }
        } else {
            blocks.push(block);
        }
    }
    for block in &mut blocks {
        for key in [LEAD, SOURCE, PRINT, ID, TAIL] {
            block.attrs.extra.remove(key);
        }
    }
    blocks
}

/// A blank line between pasted lines Markdown would otherwise run together
/// (a paragraph's lines, a line lazily continuing a list item or a quote),
/// so each line arrives as its own block. Fenced code and math, tables,
/// HTML, indented continuations and setext underlines are left as they are.
fn lines_apart(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut fence: Option<&str> = None;
    let mut previous: Option<&str> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        let opens = ["```", "~~~", "$$"].into_iter().find(|f| trimmed.starts_with(f));
        let apart = fence.is_none()
            && previous.is_some_and(|p| {
                let p = p.trim_start();
                !p.is_empty() && !p.starts_with('|') && !p.starts_with('<') && opens.is_none()
            })
            && !trimmed.is_empty()
            && !line.starts_with([' ', '\t'])
            && !trimmed.starts_with(['|', '<'])
            && !trimmed.chars().all(|c| c == '-' || c == '=');
        if apart {
            out.push('\n');
        }
        match (fence, opens) {
            (None, Some(f)) => fence = Some(f),
            (Some(f), _) if trimmed.starts_with(f) && previous.is_some() => fence = None,
            _ => {}
        }
        // A one-line `$$ … $$` opens and closes at once.
        if fence == Some("$$") && trimmed.len() > 2 && trimmed[2..].contains("$$") {
            fence = None;
        }
        out.push_str(line);
        out.push('\n');
        previous = Some(line);
    }
    out
}

/// Blocks as Markdown for the clipboard: as they are written in the file
/// when untouched, without the spacing around them.
pub fn copy_markdown(blocks: &[BlockContent]) -> String {
    let mut blocks = blocks.to_vec();
    if let Some(first) = blocks.first_mut() {
        first.attrs.extra.remove(LEAD);
    }
    if let Some(last) = blocks.last_mut() {
        last.attrs.extra.remove(TAIL);
    }
    serialize(&blocks).trim_matches('\n').to_string()
}

/// Take each HTML element written across several blocks (`<div
/// align="center">`, blank line, Markdown, blank line, `</div>`; a `<table>`
/// whose cells hold Markdown) into one Raw block holding its exact source,
/// so it reads as GitHub lays it out and saves as written. An element that
/// never closes, and a details element the editor makes a toggle of, stay
/// as they were.
fn html_regions(source: &str, blocks: Vec<(BlockContent, Range<usize>)>) -> Vec<(BlockContent, Range<usize>)> {
    let html = |block: &BlockContent| block.ty.as_ref() == kinds::RAW && block.text.trim_start().starts_with('<');
    let mut out = Vec::with_capacity(blocks.len());
    let mut ix = 0;
    while ix < blocks.len() {
        let (block, range) = &blocks[ix];
        if html(block) && details_opening(&block.text).is_none() {
            let mut depth = crate::parse::html::open_depth(&block.text);
            let mut end = ix + 1;
            while depth > 0 && end < blocks.len() {
                if html(&blocks[end].0) {
                    depth += crate::parse::html::open_depth(&blocks[end].0.text);
                }
                end += 1;
            }
            if depth <= 0 && end > ix + 1 {
                let range = range.start..blocks[end - 1].1.end;
                out.push((raw(&source[range.clone()]), range));
                ix = end;
                continue;
            }
        }
        out.push(blocks[ix].clone());
        ix += 1;
    }
    out
}

/// A `</details>` that closes a toggle, only while parsing.
const CLOSE_DETAILS: &str = "md.close-details";

/// Turn `<details><summary>…</summary>` … `</details>` into gpui-notion's
/// toggle: the summary is the toggle's text, and the blocks between the tags
/// become its children, one indent deeper. A details element written any
/// other way (content on the summary's lines, say) stays raw HTML.
fn toggles(blocks: Vec<(BlockContent, Range<usize>)>) -> Vec<(BlockContent, Range<usize>)> {
    let mut depth = 0;
    let mut out = Vec::with_capacity(blocks.len());
    for (mut block, range) in blocks {
        if block.ty.as_ref() == kinds::RAW {
            if let Some((summary, open)) = details_opening(&block.text) {
                let mut attrs = BlockAttrs::default();
                attrs.collapsed = !open;
                out.push((
                    BlockContent::new(types::TOGGLE, summary).with_attrs(attrs).with_indent(depth),
                    range,
                ));
                depth += 1;
                continue;
            }
            if depth > 0 && block.text.trim().eq_ignore_ascii_case("</details>") {
                depth -= 1;
                out.push((BlockContent::new(CLOSE_DETAILS, ""), range));
                continue;
            }
        }
        block.indent += depth;
        out.push((block, range));
    }
    out
}

/// The summary and `open` flag of an HTML block that is exactly a details
/// opening: `<details>` (or `<details open>`) and one `<summary>` line.
fn details_opening(html: &str) -> Option<(String, bool)> {
    let rest = html.trim();
    let rest = rest.strip_prefix("<details")?;
    let (open, rest) = match rest.strip_prefix(" open>") {
        Some(rest) => (true, rest),
        None => (false, rest.strip_prefix('>')?),
    };
    let rest = rest.trim_start().strip_prefix("<summary>")?;
    let (summary, rest) = rest.split_once("</summary>")?;
    (rest.trim().is_empty() && !summary.contains('\n')).then(|| (summary.trim().to_string(), open))
}

/// An image block from HTML that is one `<img>` tag and nothing else, with
/// no attributes but `src`, `alt`, a pixel `width` and `height`, and
/// `data-crop`. Anything more stays HTML, as written.
fn html_image(html: &str) -> Option<BlockContent> {
    let html = html.trim();
    let (tag, used) = crate::parse::html::parse_tag(html)?;
    if tag.name != "img" || tag.closing || used != html.len() {
        return None;
    }
    let mut attrs = BlockAttrs::default();
    for (name, value) in &tag.attrs {
        match name.as_str() {
            "src" => attrs.src = Some(value.clone().into()),
            "alt" => attrs.alt = (!value.is_empty()).then(|| value.clone().into()),
            "width" | "height" => {
                let px: u32 = value.trim().trim_end_matches("px").parse().ok().filter(|v| *v > 0)?;
                let key = if name == "width" { image_attrs::WIDTH } else { image_attrs::HEIGHT };
                attrs.set_extra(key, px.to_string());
            }
            image_attrs::CROP_ATTRIBUTE => {
                let crop = image_attrs::parse_crop(value)?;
                attrs.set_extra(image_attrs::CROP, image_attrs::write_crop(crop));
            }
            _ => return None,
        }
    }
    attrs.src.as_ref()?;
    Some(BlockContent::new(types::IMAGE, "").with_attrs(attrs))
}

/// Text for a double-quoted HTML attribute.
fn attr_text(value: &str) -> String {
    value.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

fn raw(text: &str) -> BlockContent {
    BlockContent::new(kinds::RAW, text.to_string())
}

struct BlockParser<'a> {
    src: &'a str,
    events: &'a [(Event<'a>, Range<usize>)],
    ix: usize,
    out: Vec<(BlockContent, Range<usize>)>,
}

impl<'a> BlockParser<'a> {
    /// The index of the event that closes the one at `start`.
    fn close_of(&self, start: usize) -> usize {
        let mut depth = 0usize;
        for (ix, (event, _)) in self.events.iter().enumerate().skip(start) {
            match event {
                Event::Start(_) => depth += 1,
                Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        return ix;
                    }
                }
                _ => {}
            }
        }
        self.events.len() - 1
    }

    /// A block's source range, without the line break that ends it.
    fn trimmed(&self, range: &Range<usize>) -> Range<usize> {
        let text = &self.src[range.clone()];
        range.start..range.start + text.trim_end_matches(['\n', '\r']).len()
    }

    fn push(&mut self, block: BlockContent, range: Range<usize>) {
        let range = self.trimmed(&range);
        self.out.push((block, range));
    }

    fn push_raw(&mut self, range: Range<usize>) {
        let range = self.trimmed(&range);
        let text = self.src[range.clone()].to_string();
        // A lone `<img>` with only a size (and markview's crop) is an image
        // block, so a resized image stays one.
        let block = html_image(&text).unwrap_or_else(|| raw(&text));
        self.out.push((block, range));
    }

    fn blocks(&mut self) {
        while self.ix < self.events.len() {
            let (event, range) = self.events[self.ix].clone();
            match event {
                Event::Start(tag) => {
                    let close = self.close_of(self.ix);
                    self.block(tag, range, close);
                    self.ix = close + 1;
                }
                Event::Rule => {
                    self.push(BlockContent::new(types::HORIZONTAL_RULE, ""), range);
                    self.ix += 1;
                }
                Event::DisplayMath(math) => {
                    self.push(BlockContent::new(kinds::MATH, math.trim().to_string()), range);
                    self.ix += 1;
                }
                _ => {
                    // Loose top-level HTML and the like.
                    self.push_raw(range);
                    self.ix += 1;
                }
            }
        }
    }

    fn block(&mut self, tag: Tag<'a>, range: Range<usize>, close: usize) {
        let inner = self.ix + 1..close;
        match tag {
            Tag::Paragraph => self.paragraph(range, inner),
            Tag::Heading { level, .. } => {
                let (text, marks) = inline(self.src, &self.events[inner]);
                let attrs = BlockAttrs::level(level as u8);
                self.push(BlockContent::new(types::HEADING, text).with_attrs(attrs).with_marks(marks), range);
            }
            Tag::BlockQuote(kind) => self.quote(kind, range, inner),
            Tag::CodeBlock(kind) => {
                let mut text = String::new();
                for (event, _) in &self.events[inner] {
                    if let Event::Text(t) = event {
                        text.push_str(t);
                    }
                }
                if text.ends_with('\n') {
                    text.pop();
                }
                let info = match kind {
                    CodeBlockKind::Fenced(info) => info.trim().to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                // markview: `rust,no_run` and `{.python}` name their language too.
                let language = info
                    .split(|c: char| c.is_whitespace() || c == ',' || c == '{' || c == '}')
                    .map(|word| word.trim_start_matches('.'))
                    .find(|word| !word.is_empty())
                    .unwrap_or("")
                    .to_string();
                let block = if language.eq_ignore_ascii_case("mermaid") {
                    BlockContent::new(kinds::MERMAID, text)
                } else if language.eq_ignore_ascii_case("math") {
                    // GitHub's display math fence.
                    let mut attrs = BlockAttrs::default();
                    attrs.set_extra(MATH_FENCE, "math");
                    BlockContent::new(kinds::MATH, text.trim().to_string()).with_attrs(attrs)
                } else {
                    let mut attrs = if language.is_empty() { BlockAttrs::default() } else { BlockAttrs::language(language.clone()) };
                    if info != language {
                        attrs.set_extra(INFO, info);
                    }
                    BlockContent::new(types::CODE_BLOCK, text).with_attrs(attrs)
                };
                self.push(block, range);
            }
            Tag::List(start) => {
                let mark = self.out.len();
                if self.list(start, 0, self.ix, close).is_none() {
                    // Something in it the editor cannot hold: keep the list
                    // whole, as source.
                    self.out.truncate(mark);
                    self.push_raw(range);
                }
            }
            Tag::Table(aligns) => self.table(aligns, range, inner),
            _ => self.push_raw(range),
        }
    }

    fn paragraph(&mut self, range: Range<usize>, inner: Range<usize>) {
        let events = &self.events[inner];
        let solid: Vec<&(Event, Range<usize>)> = events
            .iter()
            .filter(|(e, _)| !matches!(e, Event::SoftBreak) && !matches!(e, Event::Text(t) if t.trim().is_empty()))
            .collect();
        // `$$ … $$` on its own.
        if let [(Event::DisplayMath(math), _)] = solid.as_slice() {
            self.push(BlockContent::new(kinds::MATH, math.trim().to_string()), range);
            return;
        }
        // `\[ … \]` on its own: LaTeX's display math, common in answers
        // copied from chat assistants. Written back as `$$` once edited.
        let source = self.src[self.trimmed(&range)].trim();
        if let Some(tex) = source.strip_prefix("\\[").and_then(|s| s.strip_suffix("\\]"))
            && !tex.trim().is_empty()
        {
            self.push(BlockContent::new(kinds::MATH, tex.trim().to_string()), range);
            return;
        }
        // An image on its own line is an image block.
        if let Some((Event::Start(Tag::Image { dest_url, .. }), _)) = events.first() {
            let close = self.close_of(self.ix + 1);
            if close + 1 == self.ix + 1 + events.len() {
                let alt: String = events[1..events.len() - 1]
                    .iter()
                    .filter_map(|(e, _)| match e {
                        Event::Text(t) | Event::Code(t) => Some(t.to_string()),
                        _ => None,
                    })
                    .collect();
                let attrs = BlockAttrs {
                    src: Some(dest_url.to_string().into()),
                    alt: (!alt.is_empty()).then(|| alt.into()),
                    ..Default::default()
                };
                self.push(BlockContent::new(types::IMAGE, "").with_attrs(attrs), range);
                return;
            }
        }
        // Only images (badges, linked or not, or HTML `<img>`s): the editor
        // has no inline image, so it reads as source drawn as GitHub shows it.
        if images_only(events) {
            self.push_raw(range);
            return;
        }
        let (text, marks) = inline(self.src, events);
        self.push(BlockContent::paragraph(text).with_marks(marks), range);
    }

    fn quote(&mut self, kind: Option<BlockQuoteKind>, range: Range<usize>, inner: Range<usize>) {
        // A quote the editor can hold is a run of paragraphs.
        let mut paragraphs = Vec::new();
        let mut ix = inner.start;
        while ix < inner.end {
            match &self.events[ix].0 {
                Event::Start(Tag::Paragraph) => {
                    let close = self.close_of(ix);
                    paragraphs.push(ix + 1..close);
                    ix = close + 1;
                }
                _ => return self.push_raw(range),
            }
        }
        let mut text = String::new();
        let mut marks = Vec::new();
        for (n, para) in paragraphs.into_iter().enumerate() {
            if n > 0 {
                text.push_str("\n\n");
            }
            let (t, m) = inline(self.src, &self.events[para]);
            let shift = text.len();
            marks.extend(m.iter().map(|mark| Mark::new(mark.kind.clone(), mark.range.start + shift..mark.range.end + shift)));
            text.push_str(&t);
        }
        let marks = MarkList::from_marks(marks);
        let block = match kind {
            Some(kind) => {
                let (name, emoji) = alert(kind);
                let mut attrs = BlockAttrs { emoji: Some(emoji.into()), ..Default::default() };
                attrs.set_extra(ALERT, name);
                BlockContent::new(types::CALLOUT, text).with_attrs(attrs)
            }
            None => BlockContent::new(types::BLOCKQUOTE, text),
        };
        self.push(block.with_marks(marks), range);
    }

    /// The list whose `Start` is at `open` and `End` at `close`, as one block
    /// per item. An item's first paragraph is its text; whatever else it
    /// holds (more paragraphs, code, a quote, a table, nested lists) follows
    /// it as blocks one indent deeper, in order. `None` when the list holds
    /// something that is not an item.
    fn list(&mut self, start: Option<u64>, depth: usize, open: usize, close: usize) -> Option<()> {
        // markview: a line of thousands of `- ` nests that deep; past this
        // the list stays Raw source (whose parser caps nesting the same way)
        // instead of recursing until the stack runs out.
        if depth >= MAX_LIST_DEPTH {
            return None;
        }
        let mut ix = open + 1;
        let mut first = true;
        while ix < close {
            let (event, item_range) = self.events[ix].clone();
            if !matches!(event, Event::Start(Tag::Item)) {
                return None;
            }
            let item_close = self.close_of(ix);
            let mut checked = None;
            let mut text_events: Option<Range<usize>> = None;
            let mut children: Vec<Child> = Vec::new();
            let mut j = ix + 1;
            while j < item_close {
                let fresh = text_events.is_none() && children.is_empty();
                match &self.events[j].0 {
                    Event::TaskListMarker(done) => {
                        checked = Some(*done);
                        j += 1;
                    }
                    Event::Start(Tag::Paragraph) => {
                        let c = self.close_of(j);
                        if fresh {
                            text_events = Some(j + 1..c);
                        } else {
                            children.push(Child::Block(j, c));
                        }
                        j = c + 1;
                    }
                    Event::Start(tag) if !is_inline(tag) => {
                        let c = self.close_of(j);
                        children.push(Child::Block(j, c));
                        j = c + 1;
                    }
                    Event::Rule | Event::Html(_) | Event::DisplayMath(_) if !fresh || matches!(self.events[j].0, Event::Rule | Event::Html(_)) => {
                        children.push(Child::Leaf(j));
                        j += 1;
                    }
                    _ => {
                        // Tight item: the text sits right in the item, up to
                        // the first block inside it.
                        let begin = j;
                        while j < item_close {
                            match &self.events[j].0 {
                                Event::Start(tag) if is_inline(tag) => j = self.close_of(j) + 1,
                                Event::Start(_) | Event::TaskListMarker(_) | Event::Rule | Event::Html(_) => break,
                                _ => j += 1,
                            }
                        }
                        if fresh {
                            text_events = Some(begin..j);
                        } else {
                            children.push(Child::Run(begin, j));
                        }
                    }
                }
            }

            // The item's own source runs up to the first block inside it.
            let first_child = children.first().map(|child| self.events[child.start()].1.start);
            let own_end = first_child.unwrap_or(item_range.end);
            // Without the blank lines and indentation before what follows,
            // which are that block's lead.
            let own_end = item_range.start + self.src[item_range.start..own_end].trim_end().len();
            let own = item_range.start..own_end;
            let text_events = text_events.unwrap_or(ix + 1..ix + 1);
            let text_start = self.events.get(text_events.start).filter(|_| !text_events.is_empty()).map(|(_, r)| r.start);
            let marker = match text_start {
                Some(at) if at >= own.start && at <= own.end => self.src[own.start..at].to_string(),
                _ => self.src[self.trimmed(&own)].trim_end().to_string() + " ",
            };
            let (text, marks) = inline(self.src, &self.events[text_events]);
            let ty = match (checked, start) {
                (Some(_), _) => types::TASK_LIST,
                (None, Some(_)) => types::ORDERED_LIST,
                (None, None) => types::BULLET_LIST,
            };
            let mut attrs = BlockAttrs { checked: checked.unwrap_or(false), ..Default::default() };
            if first && let Some(n) = start && n != 1 {
                attrs.start = Some(n as usize);
            }
            attrs.set_extra(MARKER, marker);
            let block = BlockContent::new(ty, text).with_attrs(attrs).with_marks(marks).with_indent(depth);
            self.push(block, own);

            for child in children {
                match child {
                    Child::Block(open, close) => match self.events[open].0.clone() {
                        Event::Start(Tag::List(s)) => self.list(s, depth + 1, open, close)?,
                        Event::Start(tag) => {
                            let mark = self.out.len();
                            let range = self.events[open].1.clone();
                            self.ix = open;
                            self.block(tag, range, close);
                            self.nest(mark, depth + 1);
                        }
                        _ => return None,
                    },
                    Child::Leaf(at) => {
                        let mark = self.out.len();
                        let (event, range) = self.events[at].clone();
                        match event {
                            Event::Rule => self.push(BlockContent::new(types::HORIZONTAL_RULE, ""), range),
                            Event::DisplayMath(math) => self.push(BlockContent::new(kinds::MATH, math.trim().to_string()), range),
                            _ => self.push_raw(range),
                        }
                        self.nest(mark, depth + 1);
                    }
                    Child::Run(begin, end) => {
                        let range = self.events[begin].1.start..self.events[end - 1].1.end;
                        let (text, marks) = inline(self.src, &self.events[begin..end]);
                        let mark = self.out.len();
                        self.push(BlockContent::paragraph(text).with_marks(marks), range);
                        self.nest(mark, depth + 1);
                    }
                }
            }
            first = false;
            ix = item_close + 1;
        }
        Some(())
    }

    /// Put the blocks pushed since `mark` inside a list item, at `depth`. A
    /// block kept as source drops the indentation its lines had inside the
    /// item; it is put back when it is written out.
    fn nest(&mut self, mark: usize, depth: usize) {
        for (block, range) in &mut self.out[mark..] {
            block.indent += depth;
            if block.ty.as_ref() == kinds::RAW {
                let line_start = self.src[..range.start].rfind('\n').map_or(0, |n| n + 1);
                let column = self.src[line_start..range.start].chars().count();
                block.text = dedent(&block.text, column);
            }
        }
    }

    fn table(&mut self, aligns: Vec<Alignment>, range: Range<usize>, inner: Range<usize>) {
        // Nothing but images: an image grid.
        if let Some((images, columns)) = super::image_grid::table_images(&self.events[inner.clone()]) {
            let attrs = super::image_grid::grid_attrs(&images, columns);
            self.push(BlockContent::new(kinds::IMAGE_GRID, "").with_attrs(attrs), range);
            return;
        }
        let mut rows: Vec<Vec<String>> = Vec::new();
        for (event, cell) in &self.events[inner] {
            match event {
                Event::Start(Tag::TableHead) | Event::Start(Tag::TableRow) => rows.push(Vec::new()),
                Event::Start(Tag::TableCell) => {
                    if let Some(row) = rows.last_mut() {
                        row.push(self.src[cell.clone()].trim().trim_matches('|').trim().to_string());
                    }
                }
                _ => {}
            }
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        for row in &mut rows {
            row.resize(columns, String::new());
        }
        let views: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
        let slices: Vec<&[&str]> = views.iter().map(Vec::as_slice).collect();
        let mut block = table_content(&slices);
        let align = aligns
            .iter()
            .map(|a| match a {
                Alignment::None => "---",
                Alignment::Left => ":---",
                Alignment::Center => ":---:",
                Alignment::Right => "---:",
            })
            .collect::<Vec<_>>()
            .join("|");
        block.attrs.set_extra(ALIGN, align);
        self.push(block, range);
    }
}

/// Something inside a list item after its text, by event index.
enum Child {
    /// A block from its `Start` to its `End`.
    Block(usize, usize),
    /// A block that is one event (a rule, HTML, display math).
    Leaf(usize),
    /// Loose inline events, as a tight item holds its text.
    Run(usize, usize),
}

impl Child {
    fn start(&self) -> usize {
        match self {
            Self::Block(start, _) | Self::Run(start, _) | Self::Leaf(start) => *start,
        }
    }
}

/// `text` with up to `column` spaces taken off the start of every line but
/// the first.
fn dedent(text: &str, column: usize) -> String {
    let mut out = String::with_capacity(text.len());
    for (n, line) in text.split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
            let spaces = line.len() - line.trim_start_matches(' ').len();
            out.push_str(&line[spaces.min(column)..]);
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Whether a paragraph holds images and nothing else but the links around
/// them and the spaces between them.
fn images_only(events: &[(Event, Range<usize>)]) -> bool {
    let mut images = 0;
    let mut depth = 0;
    for (event, _) in events {
        match event {
            Event::Start(Tag::Image { .. }) => {
                depth += 1;
                images += 1;
            }
            Event::End(TagEnd::Image) => depth -= 1,
            _ if depth > 0 => {}
            Event::Start(Tag::Link { .. }) | Event::End(TagEnd::Link) | Event::SoftBreak | Event::HardBreak => {}
            Event::Text(text) if text.trim().is_empty() => {}
            Event::InlineHtml(html) => match crate::parse::html::parse_tag(html.trim()) {
                Some((tag, _)) if tag.name == "img" => images += 1,
                Some((tag, _)) if matches!(tag.name.as_str(), "br" | "a") => {}
                _ => return false,
            },
            _ => return false,
        }
    }
    images > 0
}

fn is_inline(tag: &Tag) -> bool {
    matches!(tag, Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. })
}

/// A NOTE alert's attributes, for a block turned into a callout.
pub fn note_callout_attrs() -> BlockAttrs {
    let (name, emoji) = alert(BlockQuoteKind::Note);
    let mut attrs = BlockAttrs { emoji: Some(emoji.into()), ..Default::default() };
    attrs.set_extra(ALERT, name);
    attrs
}

fn alert(kind: BlockQuoteKind) -> (&'static str, &'static str) {
    match kind {
        BlockQuoteKind::Note => ("NOTE", "ℹ️"),
        BlockQuoteKind::Tip => ("TIP", "💡"),
        BlockQuoteKind::Important => ("IMPORTANT", "❗"),
        BlockQuoteKind::Warning => ("WARNING", "⚠️"),
        BlockQuoteKind::Caution => ("CAUTION", "🛑"),
    }
}

/// Text and marks of a run of inline events. Plain text is taken from the
/// source as written, so escapes, entities and syntax the editor has no mark
/// for come back out unchanged.
fn inline(src: &str, events: &[(Event, Range<usize>)]) -> (String, MarkList) {
    let mut text = String::new();
    let mut marks = Vec::new();
    let mut open: Vec<(MarkKind, usize)> = Vec::new();
    let close = |open: &mut Vec<(MarkKind, usize)>, marks: &mut Vec<Mark>, len: usize, kind: &dyn Fn(&MarkKind) -> bool| {
        if let Some(at) = open.iter().rposition(|(k, _)| kind(k)) {
            let (k, start) = open.remove(at);
            if start < len {
                marks.push(Mark::new(k, start..len));
            }
        }
    };

    let mut ix = 0;
    let mut last_end = events.first().map_or(0, |(_, r)| r.start);
    while ix < events.len() {
        let (event, range) = &events[ix];
        match event {
            Event::Text(_) => {
                // An escape's backslash sits just outside the text event.
                let start = if range.start > 0 && src.as_bytes()[range.start - 1] == b'\\' && range.start - 1 >= last_end {
                    range.start - 1
                } else {
                    range.start
                };
                text.push_str(&src[start..range.end]);
            }
            Event::Code(code) => {
                let start = text.len();
                text.push_str(code);
                marks.push(Mark::new(MarkKind::Code, start..text.len()));
            }
            // A soft break is a space, as Markdown reads it: the source's own
            // line wrapping is not the page's. Unedited blocks are still
            // written back as they were.
            Event::SoftBreak => text.push(' '),
            Event::HardBreak => text.push('\n'),
            Event::Start(Tag::Emphasis) => open.push((MarkKind::Italic, text.len())),
            Event::Start(Tag::Strong) => open.push((MarkKind::Bold, text.len())),
            Event::Start(Tag::Strikethrough) => open.push((MarkKind::Strike, text.len())),
            Event::Start(Tag::Link { dest_url, .. }) => {
                open.push((MarkKind::Link(dest_url.to_string().into()), text.len()))
            }
            Event::End(TagEnd::Emphasis) => close(&mut open, &mut marks, text.len(), &|k| *k == MarkKind::Italic),
            Event::End(TagEnd::Strong) => close(&mut open, &mut marks, text.len(), &|k| *k == MarkKind::Bold),
            Event::End(TagEnd::Strikethrough) => close(&mut open, &mut marks, text.len(), &|k| *k == MarkKind::Strike),
            Event::End(TagEnd::Link) => {
                close(&mut open, &mut marks, text.len(), &|k| matches!(k, MarkKind::Link(_)))
            }
            Event::Start(Tag::Image { .. }) => {
                // Kept as written: `![alt](src)` stays in the text.
                let mut depth = 0;
                let mut end = ix;
                for (j, (e, _)) in events.iter().enumerate().skip(ix) {
                    match e {
                        Event::Start(_) => depth += 1,
                        Event::End(_) => {
                            depth -= 1;
                            if depth == 0 {
                                end = j;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                text.push_str(&src[range.clone()]);
                ix = end;
            }
            // A line break written as HTML is a line break, as a hard break
            // is; an edited block writes it back as one.
            Event::InlineHtml(html) if is_br(html) => text.push('\n'),
            // A link written as HTML: a link mark, written back in
            // Markdown's spelling once edited.
            Event::InlineHtml(html) if html_link(html).is_some() => {
                open.push((MarkKind::Link(html_link(html).unwrap_or_default().into()), text.len()))
            }
            Event::InlineHtml(html) if html.trim().eq_ignore_ascii_case("</a>") && open.iter().any(|(k, _)| matches!(k, MarkKind::Link(_))) => {
                close(&mut open, &mut marks, text.len(), &|k| matches!(k, MarkKind::Link(_)))
            }
            Event::InlineHtml(html) => match html.trim().to_ascii_lowercase().as_str() {
                // HTML spellings of marks the editor has; an edited block
                // writes them back in Markdown's.
                "<strong>" | "<b>" => open.push((MarkKind::Bold, text.len())),
                "<em>" | "<i>" => open.push((MarkKind::Italic, text.len())),
                "<s>" | "<del>" => open.push((MarkKind::Strike, text.len())),
                "</strong>" | "</b>" => close(&mut open, &mut marks, text.len(), &|k| *k == MarkKind::Bold),
                "</em>" | "</i>" => close(&mut open, &mut marks, text.len(), &|k| *k == MarkKind::Italic),
                "</s>" | "</del>" => close(&mut open, &mut marks, text.len(), &|k| *k == MarkKind::Strike),
                "<u>" => open.push((MarkKind::Underline, text.len())),
                "<mark>" => open.push((MarkKind::Highlight(None), text.len())),
                "<sup>" => open.push((MarkKind::Superscript, text.len())),
                "<sub>" => open.push((MarkKind::Subscript, text.len())),
                "</u>" => close(&mut open, &mut marks, text.len(), &|k| *k == MarkKind::Underline),
                "</mark>" => close(&mut open, &mut marks, text.len(), &|k| matches!(k, MarkKind::Highlight(_))),
                "</sup>" => close(&mut open, &mut marks, text.len(), &|k| *k == MarkKind::Superscript),
                "</sub>" => close(&mut open, &mut marks, text.len(), &|k| *k == MarkKind::Subscript),
                _ => text.push_str(&src[range.clone()]),
            },
            _ => text.push_str(&src[range.clone()]),
        }
        last_end = last_end.max(events[ix].1.end);
        ix += 1;
    }
    (text, MarkList::from_marks(marks))
}

/// Whether an inline HTML chunk is a `<br>`.
fn is_br(html: &str) -> bool {
    crate::parse::html::parse_tag(html.trim()).is_some_and(|(tag, used)| tag.name == "br" && !tag.closing && used == html.trim().len())
}

/// The `href` of an inline HTML chunk that is exactly an `<a href="…">`
/// opening tag with no other attributes that matter.
fn html_link(html: &str) -> Option<String> {
    let (tag, used) = crate::parse::html::parse_tag(html.trim())?;
    if tag.name != "a" || tag.closing || used != html.trim().len() {
        return None;
    }
    let href = tag.attrs.iter().find(|(n, _)| n == "href").map(|(_, v)| v.clone())?;
    let plain = tag.attrs.iter().all(|(n, _)| matches!(n.as_str(), "href" | "title" | "target" | "rel"));
    (plain && !href.is_empty()).then_some(href)
}

/// A table cell's source as text and marks, read the way a paragraph is.
pub fn decode_cell(source: &str) -> (String, MarkList) {
    let events: Vec<(Event, Range<usize>)> = Parser::new_ext(source, options()).into_offset_iter().collect();
    match events.as_slice() {
        [(Event::Start(Tag::Paragraph), _), inner @ .., (Event::End(TagEnd::Paragraph), _)] => inline(source, inner),
        _ => (source.to_string(), MarkList::new()),
    }
}

/// A table cell's text and marks written back as Markdown.
pub fn encode_cell(text: &str, marks: &MarkList) -> String {
    // A table row is one line: a line break in a cell is a `<br>`.
    inline_markdown(text, marks).replace('\n', "<br>")
}

// --------------------------------------------------------------- serialize

/// Write the editor's blocks back as Markdown.
pub fn serialize(blocks: &[BlockContent]) -> String {
    let mut out = String::new();
    let mut used_ids = std::collections::HashSet::new();
    let mut tail = None;
    // Width of the marker at each list depth, for indenting deeper items.
    let mut widths: Vec<usize> = Vec::new();
    // Number of the next item at each ordered depth.
    let mut numbers: Vec<usize> = Vec::new();
    let mut prev_listy = false;
    // Whether the block before was a list item or a block inside one, so a
    // numbered list carries on past a block inside one of its items.
    let mut list_open = false;
    // The editor keeps an empty paragraph at the end to type into; it is not
    // part of the file.
    let end = blocks
        .iter()
        .rposition(|block| !(block.ty.as_ref() == types::PARAGRAPH && block.text.is_empty()))
        .map_or(0, |ix| ix + 1);

    // Indents of the toggles still open; their children sit inside
    // `<details>` and are written as if at the top level.
    let mut open_toggles: Vec<usize> = Vec::new();

    for block in &blocks[..end] {
        while open_toggles.last().is_some_and(|indent| *indent >= block.indent) {
            open_toggles.pop();
            out.push_str("\n\n</details>");
            widths.clear();
            numbers.clear();
            prev_listy = false;
            list_open = false;
        }
        let offset = open_toggles.last().map_or(0, |indent| indent + 1);
        let owned;
        let block = if offset > 0 {
            let mut relative = block.clone();
            relative.indent -= offset;
            owned = relative;
            &owned
        } else {
            block
        };
        let attrs = &block.attrs;
        let fresh = attrs.extra(ID).is_some_and(|id| used_ids.insert(id.to_string()));
        if let Some(t) = attrs.extra(TAIL) {
            tail = Some(t.to_string());
        }
        let untouched = fresh && attrs.extra(PRINT).is_some_and(|p| **p == fingerprint(block));

        let listy = is_list(block);
        // A block that is not an item, nested under one: written at the
        // column of that item's text.
        let inside_item = !listy && block.indent > 0 && !widths.is_empty();
        if listy {
            widths.truncate(block.indent + 1);
            numbers.truncate(block.indent + 1);
            while widths.len() <= block.indent {
                widths.push(2);
                numbers.push(0);
            }
        } else if inside_item {
            widths.truncate(block.indent);
            numbers.truncate(block.indent);
        } else {
            widths.clear();
            numbers.clear();
        }
        let depth = if listy { block.indent } else if inside_item { widths.len() } else { 0 };
        let indent: String = widths[..depth]
            .iter()
            .map(|w| " ".repeat(*w))
            .collect();

        // Number this item, carrying on from the item before at its depth.
        let number = if block.ty.as_ref() == types::ORDERED_LIST || ordered_task(block) {
            let continues = list_open && numbers[block.indent] > 0;
            let n = match (attrs.start, continues) {
                (Some(start), false) => start,
                (_, true) => numbers[block.indent] + 1,
                (None, false) => 1,
            };
            numbers[block.indent] = n;
            n
        } else {
            0
        };

        let lead = match attrs.extra(LEAD).filter(|_| fresh) {
            Some(lead) if untouched => lead.to_string(),
            Some(lead) => {
                // Keep the blank lines and definitions, redo the indentation.
                let kept = lead.trim_end_matches([' ', '\t']);
                if out.is_empty() || kept.ends_with('\n') || kept.is_empty() {
                    format!("{kept}{indent}")
                } else {
                    format!("{kept}\n{indent}")
                }
            }
            None if out.is_empty() => indent.clone(),
            None => {
                let tight = listy && prev_listy;
                format!("{}{indent}", if tight { "\n" } else { "\n\n" })
            }
        };
        out.push_str(&lead);

        if untouched {
            out.push_str(attrs.extra(SOURCE).map(|s| s.as_ref()).unwrap_or(""));
        } else {
            let (mut text, width) = block_markdown(block, &indent, number);
            if listy {
                widths[block.indent] = width;
            }
            if inside_item {
                // Every line but the first (which the lead indents) at the
                // item's text column; blank lines stay blank.
                text = text
                    .split('\n')
                    .enumerate()
                    .map(|(n, line)| if n == 0 || line.is_empty() { line.to_string() } else { format!("{indent}{line}") })
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            out.push_str(&text);
        }
        if untouched && listy {
            widths[block.indent] = attrs.extra(MARKER).map_or(2, |m| marker_width(m));
        }
        if block.ty.as_ref() == types::TOGGLE {
            open_toggles.push(block.indent + offset);
        }
        prev_listy = listy;
        list_open = listy || inside_item;
    }
    for _ in open_toggles {
        out.push_str("\n\n</details>");
    }

    match tail {
        Some(tail) => out.push_str(&tail),
        None if !out.is_empty() && !out.ends_with('\n') => out.push('\n'),
        None => {}
    }
    out
}

/// Columns from the start of a list marker to its text: what a nested item
/// is indented by. A task's checkbox does not count.
fn marker_width(marker: &str) -> usize {
    let marker = marker.trim_start();
    match marker.find(char::is_whitespace) {
        Some(at) => at + 1,
        None => marker.len() + 1,
    }
}

/// A to-do item numbered rather than bulleted (`1. [ ] …`).
fn ordered_task(block: &BlockContent) -> bool {
    block.ty.as_ref() == types::TASK_LIST
        && block.attrs.extra(MARKER).is_some_and(|m| m.trim_start().starts_with(|c: char| c.is_ascii_digit()))
}

fn is_list(block: &BlockContent) -> bool {
    matches!(block.ty.as_ref(), types::BULLET_LIST | types::ORDERED_LIST | types::TASK_LIST)
}

/// One edited block's Markdown, and for a list item the width of its marker.
fn block_markdown(block: &BlockContent, indent: &str, number: usize) -> (String, usize) {
    let attrs = &block.attrs;
    let text = || hard_breaks(&inline_markdown(&block.text, &block.marks));
    let lines = |prefix: &str, body: String| {
        body.lines().collect::<Vec<_>>().join(&format!("\n{prefix}"))
    };
    let fence = |lang: &str| {
        let mut ticks = 3;
        while block.text.contains(&"`".repeat(ticks)) {
            ticks += 1;
        }
        let fence = "`".repeat(ticks);
        format!("{fence}{lang}\n{}\n{fence}", block.text)
    };
    let written_marker = attrs.extra(MARKER).map(|m| m.to_string());
    match block.ty.as_ref() {
        types::HEADING => (format!("{} {}", "#".repeat(attrs.level.clamp(1, 6) as usize), text().replace('\n', " ")), 0),
        types::BULLET_LIST | types::TASK_LIST | types::ORDERED_LIST => {
            let bullet = written_marker
                .as_deref()
                .and_then(|m| m.trim_start().chars().next())
                .filter(|c| matches!(c, '-' | '*' | '+'))
                .unwrap_or('-');
            let checkbox = if attrs.checked { "x" } else { " " };
            let marker = match block.ty.as_ref() {
                types::TASK_LIST if ordered_task(block) => {
                    let delim = written_marker.as_deref().filter(|m| m.contains(')')).map_or('.', |_| ')');
                    format!("{number}{delim} [{checkbox}] ")
                }
                types::TASK_LIST => format!("{bullet} [{checkbox}] "),
                types::ORDERED_LIST => {
                    let delim = written_marker.as_deref().filter(|m| m.contains(')')).map_or('.', |_| ')');
                    format!("{number}{delim} ")
                }
                _ => format!("{bullet} "),
            };
            // What a nested line lines up with: the text after the marker,
            // the checkbox not counted.
            let width = if block.ty.as_ref() == types::TASK_LIST { marker.len() - 4 } else { marker.len() };
            let pad = " ".repeat(indent.len() + width);
            let body = lines(&pad, text());
            (format!("{marker}{body}"), width)
        }
        types::BLOCKQUOTE => (quote_lines(&text()), 0),
        types::CALLOUT => {
            let kind = attrs.extra(ALERT).map(|k| k.to_string()).unwrap_or_else(|| "NOTE".into());
            (format!("> [!{kind}]\n{}", quote_lines(&text())), 0)
        }
        types::CODE_BLOCK => {
            let language = attrs.language.as_deref().unwrap_or("");
            // The rest of the info string stays while the language does.
            let info = attrs
                .extra(INFO)
                .filter(|info| info.split_whitespace().next() == Some(language))
                .map(|info| info.to_string());
            (fence(info.as_deref().unwrap_or(language)), 0)
        }
        kinds::MERMAID => (fence("mermaid"), 0),
        kinds::MATH if attrs.extra(MATH_FENCE).is_some_and(|f| f.as_ref() == "math") => (fence("math"), 0),
        kinds::MATH => (format!("$$\n{}\n$$", block.text.trim()), 0),
        kinds::RAW => (block.text.clone(), 0),
        types::HORIZONTAL_RULE => ("---".into(), 0),
        types::IMAGE => {
            let alt = attrs.alt.as_deref().unwrap_or("");
            let src = match (attrs.extra(HREF), attrs.extra(RESOLVED)) {
                (Some(href), Some(resolved)) if attrs.src.as_ref() == Some(resolved) => href.as_ref(),
                _ => attrs.src.as_deref().unwrap_or(""),
            };
            let (width, height, crop) =
                (attrs.extra(image_attrs::WIDTH), attrs.extra(image_attrs::HEIGHT), attrs.extra(image_attrs::CROP));
            if width.is_some() || height.is_some() || crop.is_some() {
                let mut html = format!("<img src=\"{}\" alt=\"{}\"", attr_text(src), attr_text(alt));
                for (name, value) in [("width", width), ("height", height), (image_attrs::CROP_ATTRIBUTE, crop)] {
                    if let Some(value) = value {
                        html.push_str(&format!(" {name}=\"{}\"", attr_text(value)));
                    }
                }
                html.push('>');
                return (html, 0);
            }
            let src = if src.contains(' ') { format!("<{src}>") } else { src.to_string() };
            (format!("![{alt}]({src})"), 0)
        }
        types::TABLE => (table_markdown(attrs), 0),
        kinds::IMAGE_GRID => (super::image_grid::grid_markdown(attrs), 0),
        types::TOGGLE => (
            format!(
                "<details{}>\n<summary>{}</summary>",
                if attrs.collapsed { "" } else { " open" },
                text().replace('\n', " ")
            ),
            0,
        ),
        _ => (text(), 0),
    }
}

/// A line break typed inside a block (Shift+Enter) is a hard break, written
/// with a backslash so it stays one; a blank line between a quote's
/// paragraphs stays as it is.
fn hard_breaks(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.char_indices() {
        if c == '\n'
            && (i == 0 || bytes[i - 1] != b'\n')
            && bytes.get(i + 1).is_some_and(|b| *b != b'\n')
            && !out.ends_with('\\')
        {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn quote_lines(body: &str) -> String {
    body.split('\n')
        .map(|line| if line.is_empty() { ">".to_string() } else { format!("> {line}") })
        .collect::<Vec<_>>()
        .join("\n")
}

fn table_markdown(attrs: &BlockAttrs) -> String {
    let stored = attrs.extra(CELLS).map(|c| c.to_string()).unwrap_or_default();
    let rows: Vec<Vec<String>> = stored
        .split('\u{1e}')
        .map(|row| row.split('\u{1f}').map(escape_pipes).collect())
        .collect();
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    // A column the editor added has an empty alignment: plain.
    let mut align: Vec<String> = attrs
        .extra(ALIGN)
        .map(|a| a.split('|').map(|a| if a.is_empty() { "---" } else { a }.to_string()).collect())
        .unwrap_or_default();
    align.resize(columns, "---".into());
    let row = |cells: &[String]| {
        let mut cells = cells.to_vec();
        cells.resize(columns, String::new());
        format!("| {} |", cells.join(" | "))
    };
    let mut out = vec![row(rows.first().map(Vec::as_slice).unwrap_or(&[]))];
    out.push(format!("| {} |", align.join(" | ")));
    for r in rows.iter().skip(1) {
        out.push(row(r));
    }
    out.join("\n")
}

fn escape_pipes(cell: &str) -> String {
    let mut out = String::new();
    let mut prev = '\0';
    for c in cell.chars() {
        if c == '|' && prev != '\\' {
            out.push('\\');
        }
        if c == '\n' {
            out.push(' ');
        } else {
            out.push(c);
        }
        prev = c;
    }
    out
}

/// Text with its marks as Markdown. Marks Markdown has no syntax for (text
/// colour, mentions, comments) are left off.
pub fn inline_markdown(text: &str, marks: &MarkList) -> String {
    let marks: Vec<&Mark> = marks.iter().filter(|m| syntax(&m.kind).is_some() && !m.range.is_empty()).collect();
    let mut cuts: Vec<usize> = vec![0, text.len()];
    for mark in &marks {
        cuts.push(mark.range.start.min(text.len()));
        cuts.push(mark.range.end.min(text.len()));
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut out = String::new();
    let mut stack: Vec<&Mark> = Vec::new();
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let segment = &text[start..end];
        let mut active: Vec<&Mark> = marks.iter().copied().filter(|m| m.range.start <= start && m.range.end >= end).collect();
        // Longest first, so the outer delimiter stays open longest; code is
        // innermost because nothing can open inside it.
        active.sort_by_key(|m| (matches!(m.kind, MarkKind::Code), std::cmp::Reverse(m.range.end), m.range.start));

        // Close down to the deepest mark still active.
        let keep = stack.iter().take_while(|m| active.iter().any(|a| std::ptr::eq(*a, **m))).count();
        while stack.len() > keep {
            let mark = stack.pop().unwrap();
            close_mark(&mut out, mark);
        }
        let code = active.iter().find(|m| matches!(m.kind, MarkKind::Code));
        let opening: Vec<&Mark> = active.iter().copied().filter(|a| !stack.iter().any(|s| std::ptr::eq(*s, *a))).collect();
        for mark in opening {
            if matches!(mark.kind, MarkKind::Code) {
                continue;
            }
            // Delimiters hug the text, not the spaces around it.
            let lead = segment.len() - segment.trim_start().len();
            if lead > 0 && stack.len() == keep {
                out.push_str(&segment[..lead]);
            }
            out.push_str(syntax(&mark.kind).unwrap().0);
            stack.push(mark);
        }
        let body = if stack.len() > keep && segment.len() != segment.trim_start().len() {
            segment.trim_start()
        } else {
            segment
        };
        match code {
            Some(_) => {
                let mut ticks = 1;
                while body.contains(&"`".repeat(ticks)) {
                    ticks += 1;
                }
                let fence = "`".repeat(ticks);
                let pad = if body.starts_with('`') || body.ends_with('`') { " " } else { "" };
                out.push_str(&format!("{fence}{pad}{body}{pad}{fence}"));
            }
            None => out.push_str(body),
        }
    }
    while let Some(mark) = stack.pop() {
        close_mark(&mut out, mark);
    }
    out
}

fn close_mark(out: &mut String, mark: &Mark) {
    let trailing = out.len() - out.trim_end_matches(' ').len();
    let spaces = out.split_off(out.len() - trailing);
    match &mark.kind {
        MarkKind::Link(url) => {
            // A link whose text is its address is an autolink, `<url>`.
            let opener = format!("[{url}");
            let autolink = (url.contains("://") || url.starts_with("mailto:")) && !url.contains([' ', '<', '>']);
            if autolink && out.ends_with(&opener) {
                out.truncate(out.len() - opener.len());
                out.push_str(&format!("<{url}>"));
            } else {
                let url = if url.contains(' ') { format!("<{url}>") } else { url.to_string() };
                out.push_str(&format!("]({url})"));
            }
        }
        kind => out.push_str(syntax(kind).unwrap().1),
    }
    out.push_str(&spaces);
}

fn syntax(kind: &MarkKind) -> Option<(&'static str, &'static str)> {
    Some(match kind {
        MarkKind::Bold => ("**", "**"),
        MarkKind::Italic => ("*", "*"),
        MarkKind::Strike => ("~~", "~~"),
        MarkKind::Code => ("`", "`"),
        MarkKind::Underline => ("<u>", "</u>"),
        MarkKind::Highlight(_) => ("<mark>", "</mark>"),
        MarkKind::Superscript => ("<sup>", "</sup>"),
        MarkKind::Subscript => ("<sub>", "</sub>"),
        MarkKind::Link(_) => ("[", "]"),
        _ => return None,
    })
}

/// What a block holds, independent of our bookkeeping attributes.
fn fingerprint(block: &BlockContent) -> String {
    let attrs = &block.attrs;
    let mut extra: Vec<(&str, &str)> = attrs
        .extra
        .iter()
        .filter(|(k, _)| !k.starts_with("md."))
        .map(|(k, v)| (k.as_ref(), v.as_ref()))
        .collect();
    extra.sort();
    let marks: Vec<String> = block
        .marks
        .iter()
        .filter(|m| syntax(&m.kind).is_some())
        .map(|m| format!("{:?}", m))
        .collect();
    format!(
        "{}|{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{:?}|{}",
        block.ty,
        attrs.level,
        attrs.checked,
        attrs.collapsed,
        attrs.start,
        attrs.language,
        match (attrs.extra(HREF), attrs.extra(RESOLVED)) {
            (Some(href), Some(resolved)) if attrs.src.as_ref() == Some(resolved) => Some(href.clone()),
            _ => attrs.src.clone(),
        },
        attrs.alt,
        extra,
        block.indent,
        marks,
        block.text,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sections between rules stay separate blocks; only the top of the
    /// file can be front matter.
    #[test]
    fn rules_around_sections_are_not_front_matter() {
        let src = "Intro\n\n---\n## One\nText one\n\n---\n## Two\nText two\n\n---\n## Three\n\n---\n";
        let kinds: Vec<String> = parse(src).iter().map(|b| b.ty.to_string()).collect();
        assert!(!kinds.iter().any(|k| k == kinds::RAW), "{kinds:?}");
        assert_eq!(kinds.iter().filter(|k| *k == types::HEADING).count(), 3);
        assert_eq!(serialize(&parse(src)), src);
    }

    /// The outline lists every heading block the document shows, however
    /// headings and rules alternate: rules with and without a blank line
    /// after them (a `---` with text right below it is what a YAML-aware
    /// parser opens a metadata block at), an odd or even number of them,
    /// headings back to back and setext headings. Front matter at the top
    /// is still not a heading.
    #[test]
    fn the_outline_has_every_heading_between_rules() {
        let mut src = String::from("---\ntitle: Outbox\n---\n\n# Outbox\n\nIntro\n\n---\n\n");
        for n in 1..=11 {
            src.push_str(&format!("## {n}. Section\nSTATUS: pending\n\nBody {n}\n\n---\n"));
            if n % 3 == 0 {
                src.push_str("### Back to back\n## Right after\n\nSetext\n------\n\n---\n");
            }
        }
        src.push_str("## Last, with no rule after it\n");
        let blocks = parse(&src);
        let shown: Vec<(u8, String)> = blocks
            .iter()
            .filter(|b| b.ty.as_ref() == types::HEADING)
            .map(|b| (b.attrs.level, b.text.clone()))
            .collect();
        let headings = outline(&src);
        let listed: Vec<(u8, String)> = headings.iter().map(|h| (h.level, h.text.clone())).collect();
        assert_eq!(listed, shown);
        assert_eq!(listed.len(), 1 + 11 + 3 * 3 + 1, "{listed:#?}");
        assert!(listed.iter().all(|(_, text)| text != "title: Outbox"));
        // Each entry points at its block and at its line in the source.
        let starts = block_starts(&src);
        for heading in &headings {
            assert_eq!(blocks[heading.block].text, heading.text);
            assert_eq!(starts[heading.block], heading.start);
            assert!(src[heading.start..].starts_with('#') || heading.text == "Setext", "{heading:?}");
        }
    }

    /// Headings inside list items are part of the item, not the outline.
    #[test]
    fn the_outline_leaves_out_headings_inside_lists() {
        let src = "# Top\n\n- item\n\n  ## Inside\n\n## After\n";
        let listed: Vec<String> = outline(src).into_iter().map(|h| h.text).collect();
        assert_eq!(listed, ["Top", "After"]);
    }

    #[test]
    fn copied_blocks_paste_back_as_the_same_blocks() {
        let src = "# Title\n\nSome **bold** text.\n\n```rust\nfn main() {}\n```\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n- one\n- two\n";
        let blocks = parse(src);
        let copied = copy_markdown(&blocks[1..]);
        assert!(copied.starts_with("Some **bold** text."), "{copied}");
        let pasted = paste_blocks(&copied);
        let kinds: Vec<&str> = pasted.iter().map(|b| b.ty.as_ref()).collect();
        assert_eq!(kinds, [types::PARAGRAPH, types::CODE_BLOCK, types::TABLE, types::BULLET_LIST, types::BULLET_LIST]);
        assert!(pasted.iter().all(|b| b.attrs.extra(ID).is_none() && b.attrs.extra(SOURCE).is_none()));
        // Plain lines stay lines.
        let lines: Vec<String> = paste_blocks("one\ntwo\nthree").into_iter().map(|b| b.text).collect();
        assert_eq!(lines, ["one", "two", "three"]);
    }

    #[test]
    fn a_sized_image_is_an_image_block_saved_as_html() {
        let src = "<img src=\"a b.png\" alt=\"Cat\" width=\"320\" data-crop=\"0.1 0 0.8 1\">\n";
        let blocks = parse(src);
        assert_eq!(blocks[0].ty.as_ref(), types::IMAGE);
        assert_eq!(blocks[0].attrs.extra(image_attrs::WIDTH).map(|w| w.as_ref()), Some("320"));
        assert_eq!(serialize(&blocks), src);
        // Resized: written again with the new size.
        let mut blocks = blocks;
        blocks[0].attrs.set_extra(image_attrs::WIDTH, "200");
        blocks[0].attrs.set_extra(image_attrs::HEIGHT, "90");
        assert_eq!(serialize(&blocks), "<img src=\"a b.png\" alt=\"Cat\" width=\"200\" height=\"90\" data-crop=\"0.1 0 0.8 1\">\n");
        // Anything else an `<img>` says keeps it HTML.
        assert_eq!(parse("<img src=\"a.png\" align=\"right\">\n")[0].ty.as_ref(), kinds::RAW);
        // A plain image stays Markdown until it is sized.
        let mut plain = parse("![x](a.png)\n");
        assert_eq!(serialize(&plain), "![x](a.png)\n");
        plain[0].attrs.set_extra(image_attrs::WIDTH, "100");
        assert_eq!(serialize(&plain), "<img src=\"a.png\" alt=\"x\" width=\"100\">\n");
    }

    #[test]
    fn front_matter_at_the_top_is_kept_whole() {
        let src = "---\ntitle: x\ntags: [a]\n---\n\n# Head\n\nBody\n";
        let blocks = parse(src);
        assert_eq!(blocks[0].ty.as_ref(), kinds::RAW);
        assert_eq!(blocks[0].text, "---\ntitle: x\ntags: [a]\n---");
        assert_eq!(blocks[1].ty.as_ref(), types::HEADING);
        assert_eq!(serialize(&blocks), src);
        assert_eq!(block_starts(src)[1], src.find("# Head").unwrap());
    }

    /// One start per block, at the block's first byte, so a place in the
    /// editor maps to the same place in the preview.
    #[test]
    fn block_starts_line_up_with_blocks() {
        let source = "# Title\n\nA paragraph.\n\n- one\n- two\n\n> quote\n";
        let blocks = parse(source);
        let starts = block_starts(source);
        assert_eq!(blocks.len(), starts.len());
        assert_eq!(&source[starts[0]..starts[0] + 7], "# Title");
        assert_eq!(&source[starts[1]..starts[1] + 1], "A");
        assert_eq!(&source[starts[2]..starts[2] + 5], "- one");
        assert_eq!(&source[starts[3]..starts[3] + 5], "- two");
        assert_eq!(&source[starts[4]..starts[4] + 1], ">");
    }

    fn round_trip(md: &str) {
        let blocks = parse(md);
        assert_eq!(serialize(&blocks), md, "blocks: {blocks:#?}");
    }

    /// Strip our bookkeeping, as if every block had been edited.
    fn edited(md: &str) -> String {
        let mut blocks = parse(md);
        for block in &mut blocks {
            block.attrs.extra.retain(|k, _| !k.starts_with("md.") || k.as_ref() == ALIGN || k.as_ref() == ALERT || k.as_ref() == MARKER);
        }
        serialize(&blocks)
    }

    #[test]
    fn untouched_files_come_back_byte_for_byte() {
        round_trip("# Title\n\nSome *text* and **bold**.\n");
        round_trip("Para one\ncontinued.\n\n\n- a\n- b\n  - nested\n    - deeper\n- c\n\n1. one\n2. two\n");
        round_trip("---\ntitle: front matter\n---\n\n# Heading\n");
        round_trip("> quote\n> more\n\n> [!TIP]\n> Use it.\n");
        round_trip("```rust\nfn main() {}\n```\n\n$$\n\\int x\\,dx\n$$\n");
        round_trip("| a | b |\n|:--|--:|\n| 1 | 2 |\n");
        round_trip("Text[^1] and [ref].\n\n[ref]: https://example.com\n[^1]: A note.\n");
        round_trip("<div>html</div>\n\n![img](a.png)\n\n- [ ] todo\n- [x] done\n");
        round_trip("no trailing newline");
        round_trip("* star\n* list\n\n3) paren\n4) list\n");
    }

    #[test]
    fn blocks_take_the_right_types() {
        let blocks = parse("# H\n\n- a\n  - b\n\n1. x\n\n- [x] t\n\n> q\n\n```mermaid\ngraph TD\n```\n\n$$\nx\n$$\n\n---\n\n![a](b.png)\n\n| a |\n|---|\n| 1 |\n\n<div>raw</div>\n");
        let kinds: Vec<(&str, usize)> = blocks.iter().map(|b| (b.ty.as_ref(), b.indent)).collect();
        assert_eq!(
            kinds,
            vec![
                (types::HEADING, 0),
                (types::BULLET_LIST, 0),
                (types::BULLET_LIST, 1),
                (types::ORDERED_LIST, 0),
                (types::TASK_LIST, 0),
                (types::BLOCKQUOTE, 0),
                (kinds::MERMAID, 0),
                (kinds::MATH, 0),
                (types::HORIZONTAL_RULE, 0),
                (types::IMAGE, 0),
                (types::TABLE, 0),
                (kinds::RAW, 0),
            ]
        );
        assert!(blocks[4].attrs.checked);
    }

    #[test]
    fn inline_marks_hide_their_syntax() {
        let blocks = parse("A **bold** *it* ~~s~~ `c` [l](u) <u>under</u> <mark>hi</mark>\n");
        let b = &blocks[0];
        assert_eq!(b.text, "A bold it s c l under hi");
        let kinds: Vec<_> = b.marks.iter().map(|m| (m.kind.clone(), &b.text[m.range.clone()])).collect();
        assert!(kinds.contains(&(MarkKind::Bold, "bold")));
        assert!(kinds.contains(&(MarkKind::Italic, "it")));
        assert!(kinds.contains(&(MarkKind::Strike, "s")));
        assert!(kinds.contains(&(MarkKind::Code, "c")));
        assert!(kinds.contains(&(MarkKind::Link("u".into()), "l")));
        assert!(kinds.contains(&(MarkKind::Underline, "under")));
        assert!(kinds.contains(&(MarkKind::Highlight(None), "hi")));
    }

    #[test]
    fn syntax_without_a_mark_stays_as_text() {
        let blocks = parse("See ![i](x.png) and $e^x$ and \\*literal\\*.\n");
        assert_eq!(blocks[0].text, "See ![i](x.png) and $e^x$ and \\*literal\\*.");
    }

    #[test]
    fn table_cells_read_their_marks_and_write_them_back() {
        let (text, marks) = decode_cell("`Ctrl+O` opens **files** \\| here");
        assert_eq!(text, "Ctrl+O opens files \\| here");
        let kinds: Vec<_> = marks.iter().map(|m| (m.kind.clone(), &text[m.range.clone()])).collect();
        assert!(kinds.contains(&(MarkKind::Code, "Ctrl+O")));
        assert!(kinds.contains(&(MarkKind::Bold, "files")));
        assert_eq!(encode_cell(&text, &marks), "`Ctrl+O` opens **files** \\| here");
        // A table nobody edited is written back as it was.
        let table = "| `a` | __b__ |\n|---|---|\n| 1 | 2 |\n";
        assert_eq!(serialize(&parse(table)), table);
    }

    #[test]
    fn soft_breaks_are_spaces_and_hard_breaks_survive_an_edit() {
        let blocks = parse("one\ntwo\\\nthree\n");
        assert_eq!(blocks[0].text, "one two\nthree");
        assert_eq!(edited("one\ntwo\\\nthree\n"), "one two\\\nthree\n");
        assert_eq!(edited("- a\n  b\\\n  c\n"), "- a b\\\n  c\n");
    }

    #[test]
    fn edited_blocks_are_rewritten_as_markdown() {
        assert_eq!(edited("A **bold** *it* `c` [l](u)\n"), "A **bold** *it* `c` [l](u)\n");
        assert_eq!(edited("# H\n\n- a\n  - b\n- c\n"), "# H\n\n- a\n  - b\n- c\n");
        assert_eq!(edited("1. a\n2. b\n"), "1. a\n2. b\n");
        assert_eq!(edited("- [ ] a\n- [x] b\n"), "- [ ] a\n- [x] b\n");
        // A soft break reads as a space, so an edited quote is one line.
        assert_eq!(edited("> a\n> b\n"), "> a b\n");
        assert_eq!(edited("> [!WARNING]\n> careful\n"), "> [!WARNING]\n> careful\n");
        assert_eq!(edited("```rust\nx\n```\n"), "```rust\nx\n```\n");
        assert_eq!(edited("| a | b |\n|:--|--:|\n| 1 | 2 |\n"), "| a | b |\n| :--- | ---: |\n| 1 | 2 |\n");
    }

    #[test]
    fn an_edit_rewrites_only_its_block() {
        let md = "# Keep   this\n\nEdit *me*.\n\n* keep\n* list\n";
        let mut blocks = parse(md);
        blocks[1].text = "Edited me.".into();
        blocks[1].marks = MarkList::new();
        assert_eq!(serialize(&blocks), "# Keep   this\n\nEdited me.\n\n* keep\n* list\n");
    }

    #[test]
    fn new_and_split_blocks_get_fresh_separators() {
        let mut blocks = parse("- a\n- b\n");
        let copy = blocks[1].clone();
        blocks.insert(2, BlockContent { text: "c".into(), ..copy });
        blocks.push(BlockContent::paragraph("after"));
        assert_eq!(serialize(&blocks), "- a\n- b\n- c\n\nafter\n");
    }

    #[test]
    fn relative_images_resolve_for_display_and_save_as_written() {
        let md = "![a](img/x.png)\n";
        let mut blocks = parse_in(md, Some(Path::new("/docs")));
        assert_eq!(blocks[0].attrs.src.as_deref(), Some("/docs/img/x.png"));
        assert_eq!(serialize(&blocks), md);
        blocks[0].attrs.alt = Some("b".into());
        assert_eq!(serialize(&blocks), "![b](img/x.png)\n");
    }

    #[test]
    fn indenting_an_item_moves_it_under_the_one_above() {
        let mut blocks = parse("- a\n- b\n");
        blocks[1].indent = 1;
        assert_eq!(serialize(&blocks), "- a\n  - b\n");
    }

    #[test]
    fn removing_a_column_takes_its_alignment_with_it() {
        let mut blocks = parse("| a | b | c |\n| :--- | :---: | ---: |\n| 1 | 2 | 3 |\n");
        let table = &mut blocks[0];
        // What the editor does to a table's attributes when column 1 goes.
        table.attrs.set_extra("cells", "a\u{1f}c\u{1e}1\u{1f}3");
        table.attrs.set_extra(ALIGN, ":---|---:");
        assert_eq!(serialize(&blocks), "| a | c |\n| :--- | ---: |\n| 1 | 3 |\n");
    }

    #[test]
    fn the_editors_trailing_paragraph_is_not_saved() {
        let source = "# Title\n\n---\n";
        let mut blocks = parse(source);
        blocks.push(BlockContent::paragraph(""));
        assert_eq!(serialize(&blocks), source);
    }

    #[test]
    fn details_become_a_toggle_holding_the_blocks_inside() {
        let source = "Intro\n\n<details>\n<summary>More</summary>\n\nHidden text\n\n- one\n- two\n\n</details>\n\nAfter\n";
        let blocks = parse(source);
        let kinds: Vec<(&str, &str, usize)> =
            blocks.iter().map(|b| (b.ty.as_ref(), b.text.as_str(), b.indent)).collect();
        assert_eq!(
            kinds,
            [
                (types::PARAGRAPH, "Intro", 0),
                (types::TOGGLE, "More", 0),
                (types::PARAGRAPH, "Hidden text", 1),
                (types::BULLET_LIST, "one", 1),
                (types::BULLET_LIST, "two", 1),
                (types::PARAGRAPH, "After", 0),
            ]
        );
        assert!(blocks[1].attrs.collapsed);
        // Untouched, it writes back byte for byte.
        assert_eq!(serialize(&blocks), source);
    }

    #[test]
    fn an_html_element_across_blocks_is_one_raw_block_saved_as_written() {
        let source = "Intro\n\n<div align=\"center\">\n  <img src=\"logo.png\" width=\"64\" />\n\n  # Title\n\n  Some **bold** text\n</div>\n\n<table>\n<tr>\n<td>\n\n### Cell\n\n</td>\n</tr>\n</table>\n\nAfter\n";
        let blocks = parse(source);
        let kinds: Vec<&str> = blocks.iter().map(|b| b.ty.as_ref()).collect();
        assert_eq!(kinds, [types::PARAGRAPH, kinds::RAW, kinds::RAW, types::PARAGRAPH]);
        assert!(blocks[1].text.starts_with("<div") && blocks[1].text.ends_with("</div>"));
        assert!(blocks[2].text.starts_with("<table>") && blocks[2].text.ends_with("</table>"));
        assert_eq!(serialize(&blocks), source);
        // An element that never closes keeps its blocks as they were.
        let kinds: Vec<String> =
            parse("<div>\nopen\n\n# Heading\n").iter().map(|b| b.ty.to_string()).collect();
        assert_eq!(kinds, [kinds::RAW, types::HEADING]);
    }

    #[test]
    fn a_paragraph_of_badges_reads_as_source_drawn_as_images() {
        let source = "[![A](https://img.shields.io/a.svg)](https://a.dev)\n[![B](https://img.shields.io/b.svg)](https://b.dev)\n\nText with ![inline](x.png) image\n";
        let blocks = parse(source);
        assert_eq!(blocks[0].ty.as_ref(), kinds::RAW);
        assert_eq!(blocks[1].ty.as_ref(), types::PARAGRAPH);
        assert_eq!(serialize(&blocks), source);
    }

    #[test]
    fn html_bold_and_italic_read_as_marks() {
        let blocks = parse("Plain <strong>bold</strong> and <em>it</em> and <kbd>K</kbd>\n");
        assert_eq!(blocks[0].text, "Plain bold and it and <kbd>K</kbd>");
        let kinds: Vec<MarkKind> = blocks[0].marks.iter().map(|m| m.kind.clone()).collect();
        assert_eq!(kinds, [MarkKind::Bold, MarkKind::Italic]);
        round_trip("Plain <strong>bold</strong> and <em>it</em>\n");
    }

    #[test]
    fn a_toggle_made_in_the_editor_saves_as_details() {
        let mut toggle = BlockContent::new(types::TOGGLE, "Summary".to_string());
        toggle.attrs.collapsed = false;
        let blocks = vec![
            toggle,
            BlockContent::paragraph("Inside").with_indent(1),
            BlockContent::new(types::BULLET_LIST, "item".to_string()).with_indent(1),
            BlockContent::new(types::BULLET_LIST, "deeper".to_string()).with_indent(2),
            BlockContent::paragraph("Outside"),
        ];
        let saved = serialize(&blocks);
        assert_eq!(
            saved,
            "<details open>\n<summary>Summary</summary>\n\nInside\n\n- item\n  - deeper\n\n</details>\n\nOutside\n"
        );
        let again: Vec<(String, usize)> =
            parse(&saved).into_iter().map(|b| (b.text, b.indent)).collect();
        assert_eq!(
            again,
            [
                ("Summary".to_string(), 0),
                ("Inside".to_string(), 1),
                ("item".to_string(), 1),
                ("deeper".to_string(), 2),
                ("Outside".to_string(), 0),
            ]
        );
    }

    #[test]
    fn details_with_content_on_the_summary_lines_stay_raw() {
        let source = "<details><summary>x</summary>\nbody\n</details>\n";
        let blocks = parse(source);
        assert_eq!(blocks[0].ty.as_ref(), kinds::RAW);
        assert_eq!(serialize(&blocks), source);
    }

    #[test]
    fn marks_round_trip_through_markdown() {
        for md in ["**bold *both* bold**", "a `x` b", "[link **bold**](http://x)", "<u>u</u> <mark>m</mark>", "~~gone~~ x"] {
            let b = &parse(md)[0];
            let again = &parse(&inline_markdown(&b.text, &b.marks))[0];
            assert_eq!(again.text, b.text, "{md}");
            assert_eq!(again.marks, b.marks, "{md}");
        }
    }

    /// Every file under `$MARKVIEW_MD_CORPUS` survives parse and serialize
    /// unchanged, and again after every block is marked edited it still
    /// parses to the same blocks.
    /// Every block rewritten from what it holds, its bookkeeping kept, as
    /// after an edit that changed nothing.
    fn rewritten(md: &str) -> String {
        let mut blocks = parse(md);
        for block in &mut blocks {
            block.attrs.set_extra(PRINT, "edited");
        }
        serialize(&blocks)
    }

    #[test]
    fn a_fence_keeps_its_info_string_while_its_language_stays() {
        let src = "```rust title=\"a.rs\"\nfn main() {}\n```\n";
        assert_eq!(rewritten(src), src);
        let mut blocks = parse(src);
        blocks[0].attrs.language = Some("toml".into());
        assert_eq!(serialize(&blocks), "```toml\nfn main() {}\n```\n");
    }

    #[test]
    fn math_fences_and_latex_brackets_are_math_blocks() {
        let blocks = parse("```math\nx^2\n```\n\n\\[\n\\int f\n\\]\n");
        assert_eq!(blocks[0].ty.as_ref(), kinds::MATH);
        assert_eq!(blocks[0].text, "x^2");
        assert_eq!(blocks[1].ty.as_ref(), kinds::MATH);
        assert_eq!(blocks[1].text, "\\int f");
        // GitHub's fence stays a fence; brackets become `$$` once edited.
        assert_eq!(rewritten("```math\nx^2\n```\n"), "```math\nx^2\n```\n");
        assert_eq!(rewritten("\\[ a \\]\n"), "$$\na\n$$\n");
        round_trip("\\[\n\\int f\n\\]\n");
    }

    #[test]
    fn html_breaks_and_links_read_as_markdown() {
        let blocks = parse("one<br>two <a href=\"https://x.io\">site</a>\n");
        assert_eq!(blocks[0].text, "one\ntwo site");
        assert!(blocks[0].marks.iter().any(|m| m.kind == MarkKind::Link("https://x.io".into()) && m.range == (8..12)));
        assert_eq!(rewritten("one<br>two <a href=\"https://x.io\">site</a>\n"), "one\\\ntwo [site](https://x.io)\n");
        // In a table cell a line break stays a `<br>`: a row is one line.
        let (text, marks) = decode_cell("a<br>b");
        assert_eq!(text, "a\nb");
        assert_eq!(encode_cell(&text, &marks), "a<br>b");
    }

    #[test]
    fn autolinks_stay_autolinks() {
        assert_eq!(rewritten("see <https://x.io/a>\n"), "see <https://x.io/a>\n");
        assert_eq!(rewritten("[site](https://x.io)\n"), "[site](https://x.io)\n");
    }

    #[test]
    fn numbered_tasks_stay_numbered() {
        let src = "1. [ ] one\n2. [x] two\n";
        assert_eq!(parse(src)[0].ty.as_ref(), types::TASK_LIST);
        assert_eq!(rewritten(src), src);
        assert_eq!(rewritten("- [ ] a\n- [x] b\n"), "- [ ] a\n- [x] b\n");
    }

    #[test]
    fn list_items_hold_code_paragraphs_and_more() {
        let src = "1. Install it:\n\n   ```sh\n   cargo install markview\n   ```\n\n2. Run it.\n\n   It opens the last file.\n\n   > a quote\n3. Done\n";
        let blocks = parse(src);
        let kinds: Vec<(&str, usize)> = blocks.iter().map(|b| (b.ty.as_ref(), b.indent)).collect();
        assert_eq!(
            kinds,
            [
                (types::ORDERED_LIST, 0),
                (types::CODE_BLOCK, 1),
                (types::ORDERED_LIST, 0),
                (types::PARAGRAPH, 1),
                (types::BLOCKQUOTE, 1),
                (types::ORDERED_LIST, 0),
            ]
        );
        assert_eq!(blocks[1].text, "cargo install markview");
        assert_eq!(serialize(&blocks), src);
        // Rewritten from what the blocks hold, it reads back the same.
        let again = rewritten(src);
        assert_eq!(again, "1. Install it:\n\n   ```sh\n   cargo install markview\n   ```\n\n2. Run it.\n\n   It opens the last file.\n\n   > a quote\n3. Done\n");
        let reread: Vec<(String, usize, String)> = parse(&again).into_iter().map(|b| (b.ty.to_string(), b.indent, b.text)).collect();
        let first: Vec<(String, usize, String)> = blocks.into_iter().map(|b| (b.ty.to_string(), b.indent, b.text)).collect();
        assert_eq!(reread, first);
    }

    #[test]
    fn a_block_nested_under_an_item_keeps_the_numbering_going() {
        let mut blocks = parse("1. one\n2. two\n");
        let mut code = BlockContent::new(types::CODE_BLOCK, "x = 1\ny = 2").with_indent(1);
        code.attrs.language = Some("py".into());
        blocks.insert(1, code);
        assert_eq!(serialize(&blocks), "1. one\n\n   ```py\n   x = 1\n   y = 2\n   ```\n2. two\n");
        let reread = parse(&serialize(&blocks));
        assert_eq!(reread.len(), 3);
        assert_eq!((reread[1].ty.as_ref(), reread[1].indent), (types::CODE_BLOCK, 1));
        assert_eq!(reread[2].text, "two");
    }

    #[test]
    fn html_inside_an_item_reads_without_the_items_indentation() {
        let src = "- item\n\n  <details>\n  <summary>More</summary>\n  text\n  </details>\n";
        let blocks = parse(src);
        assert_eq!(blocks[1].indent, 1);
        assert!(!blocks[1].text.contains("\n  "), "{:?}", blocks[1].text);
        assert_eq!(serialize(&blocks), src);
    }

    #[test]
    fn corpus_round_trips() {
        let Ok(root) = std::env::var("MARKVIEW_MD_CORPUS") else { return };
        let dump = std::env::var("MARKVIEW_MD_DUMP").ok();
        let mut files = Vec::new();
        let mut dirs = vec![std::path::PathBuf::from(root)];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() && !path.ends_with("target") && !path.ends_with(".git") {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "md") {
                    files.push(path);
                }
            }
        }
        let mut failures = Vec::new();
        for path in &files {
            let md = std::fs::read_to_string(path).unwrap();
            let blocks = parse(&md);
            if serialize(&blocks) != md {
                failures.push(format!("untouched: {}", path.display()));
                continue;
            }
            let again = edited(&md);
            if dump.as_deref().is_some_and(|d| path.ends_with(d)) {
                std::fs::write("/tmp/claude-0/-home-claude/a774f259-4479-529b-9721-96fd0927d140/scratchpad/dump.md", &again).unwrap();
            }
            let strip = |blocks: Vec<BlockContent>| -> Vec<(String, String, usize, Vec<String>)> {
                blocks
                    .into_iter()
                    .map(|b| (b.ty.to_string(), b.text, b.indent, b.marks.iter().map(|m| format!("{m:?}")).collect()))
                    .collect()
            };
            let (a, b) = (strip(parse(&again)), strip(parse(&md)));
            if a != b {
                let at = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
                failures.push(format!("edited: {}\n  got  {:?}\n  want {:?}", path.display(), a.get(at), b.get(at)));
            }
        }
        eprintln!("{} files", files.len());
        assert!(failures.is_empty(), "{failures:#?}");
    }
}

