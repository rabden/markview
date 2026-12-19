//! HTML in Markdown, laid out the way GitHub shows it (markview).
//!
//! pulldown-cmark hands raw HTML over as [`Block::Html`] chunks: one per HTML
//! block, with ordinary Markdown blocks between them wherever the author left
//! a blank line (`<td>`, blank line, `### Title`, blank line, `</td>`). [`fold`]
//! reads a run of chunks and the blocks between them as one element tree and
//! turns it into blocks the renderer draws: alignment (`<div align="center">`,
//! `<p align>`, `<center>`), sized images, `<table>` grids, `<details>`
//! toggles, `<dl>` definitions, headings, lists, quotes and `<pre>`, with
//! `<strong>`, `<em>`, `<code>`, `<kbd>`, `<a>`, `<br>` and friends inline.
//! Tags it does not know are transparent: their content shows, the tags
//! don't. The source itself is never touched.

use std::sync::Arc;

use super::parser::{
    Block, BlockTree, Definition, HtmlCell, InlineImage, InlineRun, InlineStyle, Length, TableAlign,
    TopBlock,
};

// ------------------------------------------------------------------- tags

/// One HTML tag as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlTag {
    /// Lowercase element name.
    pub name: String,
    pub closing: bool,
    /// `<br/>`, or an element that never has content (`<img>`, `<hr>`).
    pub void: bool,
    /// Attributes with lowercase names, values unquoted and entity-decoded.
    pub attrs: Vec<(String, String)>,
}

impl HtmlTag {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// Elements that never have content or a closing tag.
fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "source" | "track" | "wbr"
    )
}

/// Elements that lay out as blocks (everything else flows inline).
fn is_block(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "center"
            | "dd"
            | "details"
            | "div"
            | "dl"
            | "dt"
            | "figcaption"
            | "figure"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "ul"
    )
}

/// Parse the tag at the start of `s` (which starts with `<`): the tag and how
/// many bytes it spans. `None` when `s` does not start with a tag.
pub fn parse_tag(s: &str) -> Option<(HtmlTag, usize)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'<') {
        return None;
    }
    let mut at = 1;
    let closing = bytes.get(at) == Some(&b'/');
    if closing {
        at += 1;
    }
    let name_start = at;
    while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'-') {
        at += 1;
    }
    if at == name_start || !bytes[name_start].is_ascii_alphabetic() {
        return None;
    }
    let name = s[name_start..at].to_ascii_lowercase();
    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        match bytes.get(at)? {
            b'>' => {
                at += 1;
                break;
            }
            b'/' if bytes.get(at + 1) == Some(&b'>') => {
                self_closing = true;
                at += 2;
                break;
            }
            b'/' => at += 1,
            _ => {
                let start = at;
                while at < bytes.len() && !bytes[at].is_ascii_whitespace() && !matches!(bytes[at], b'=' | b'>' | b'/') {
                    at += 1;
                }
                if at == start {
                    return None;
                }
                let attr = s[start..at].to_ascii_lowercase();
                while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                    at += 1;
                }
                let mut value = String::new();
                if bytes.get(at) == Some(&b'=') {
                    at += 1;
                    while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                        at += 1;
                    }
                    match bytes.get(at)? {
                        quote @ (b'"' | b'\'') => {
                            let end = s[at + 1..].find(*quote as char)? + at + 1;
                            value = decode_entities(&s[at + 1..end]);
                            at = end + 1;
                        }
                        _ => {
                            let start = at;
                            while at < bytes.len() && !bytes[at].is_ascii_whitespace() && bytes[at] != b'>' {
                                at += 1;
                            }
                            value = decode_entities(&s[start..at]);
                        }
                    }
                }
                attrs.push((attr, value));
            }
        }
    }
    let void = self_closing || is_void(&name);
    Some((HtmlTag { name, closing, void, attrs }, at))
}

/// Replace character references (`&amp;`, `&#169;`, `&#x1F600;`, the common
/// named ones) with the characters they stand for.
pub fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest[1..].find(';').filter(|&end| end <= 32).and_then(|end| {
            let name = &rest[1..1 + end];
            let ch = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                "copy" => Some('©'),
                "reg" => Some('®'),
                "trade" => Some('™'),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                "hellip" => Some('…'),
                "middot" => Some('·'),
                "bull" => Some('•'),
                "rarr" => Some('→'),
                "larr" => Some('←'),
                "times" => Some('×'),
                "ensp" => Some('\u{2002}'),
                "emsp" => Some('\u{2003}'),
                "thinsp" => Some('\u{2009}'),
                _ => match name.strip_prefix('#') {
                    Some(number) => {
                        let code = match number.strip_prefix(['x', 'X']) {
                            Some(hex) if !hex.is_empty() && hex.len() <= 8 => u32::from_str_radix(hex, 16).ok()?,
                            Some(_) => return None,
                            None if !number.is_empty() && number.len() <= 10 && number.bytes().all(|b| b.is_ascii_digit()) => {
                                number.parse().ok()?
                            }
                            None => return None,
                        };
                        // HTML: NUL, surrogates and out-of-range codes read
                        // as the replacement character.
                        Some(char::from_u32(code).filter(|&c| c != '\0').unwrap_or('\u{FFFD}'))
                    }
                    None => named_entity(name),
                },
            }?;
            Some((ch, end + 2))
        });
        match decoded {
            Some((ch, len)) => {
                out.push(ch);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The named entities READMEs use beyond the common ones above.
fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "laquo" => '«',
        "raquo" => '»',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201C}',
        "rdquo" => '\u{201D}',
        "sbquo" => '\u{201A}',
        "bdquo" => '\u{201E}',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "sect" => '§',
        "para" => '¶',
        "deg" => '°',
        "plusmn" => '±',
        "micro" => 'µ',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        "sup1" => '¹',
        "sup2" => '²',
        "sup3" => '³',
        "divide" => '÷',
        "minus" => '−',
        "ne" => '≠',
        "le" => '≤',
        "ge" => '≥',
        "asymp" => '≈',
        "infin" => '∞',
        "uarr" => '↑',
        "darr" => '↓',
        "harr" => '↔',
        "rArr" => '⇒',
        "lArr" => '⇐',
        "hArr" => '⇔',
        "hearts" => '♥',
        "spades" => '♠',
        "clubs" => '♣',
        "diams" => '♦',
        "star" => '☆',
        "check" | "checkmark" => '✓',
        "cross" => '✗',
        "dagger" => '†',
        "Dagger" => '‡',
        "permil" => '‰',
        "prime" => '′',
        "Prime" => '″',
        "iexcl" => '¡',
        "iquest" => '¿',
        "shy" => '\u{AD}',
        "zwj" => '\u{200D}',
        "zwnj" => '\u{200C}',
        "lrm" => '\u{200E}',
        "rlm" => '\u{200F}',
        "num" => '#',
        "excl" => '!',
        "dollar" => '$',
        "percnt" => '%',
        "lpar" => '(',
        "rpar" => ')',
        "ast" => '*',
        "plus" => '+',
        "comma" => ',',
        "period" => '.',
        "sol" => '/',
        "colon" => ':',
        "semi" => ';',
        "equals" => '=',
        "quest" => '?',
        "commat" => '@',
        "lsqb" | "lbrack" => '[',
        "rsqb" | "rbrack" => ']',
        "bsol" => '\\',
        "lowbar" => '_',
        "grave" => '`',
        "lcub" | "lbrace" => '{',
        "rcub" | "rbrace" => '}',
        "verbar" | "vert" => '|',
        "tilde" => '˜',
        "Agrave" => 'À',
        "Aacute" => 'Á',
        "Auml" => 'Ä',
        "Aring" => 'Å',
        "AElig" => 'Æ',
        "Ccedil" => 'Ç',
        "Eacute" => 'É',
        "Ntilde" => 'Ñ',
        "Ouml" => 'Ö',
        "Oslash" => 'Ø',
        "Uuml" => 'Ü',
        "szlig" => 'ß',
        "agrave" => 'à',
        "aacute" => 'á',
        "acirc" => 'â',
        "auml" => 'ä',
        "aring" => 'å',
        "aelig" => 'æ',
        "ccedil" => 'ç',
        "egrave" => 'è',
        "eacute" => 'é',
        "ecirc" => 'ê',
        "euml" => 'ë',
        "iacute" => 'í',
        "iuml" => 'ï',
        "ntilde" => 'ñ',
        "oacute" => 'ó',
        "ocirc" => 'ô',
        "ouml" => 'ö',
        "oslash" => 'ø',
        "uacute" => 'ú',
        "uuml" => 'ü',
        "yuml" => 'ÿ',
        "alpha" => 'α',
        "beta" => 'β',
        "gamma" => 'γ',
        "delta" => 'δ',
        "epsilon" => 'ε',
        "lambda" => 'λ',
        "mu" => 'μ',
        "pi" => 'π',
        "sigma" => 'σ',
        "omega" => 'ω',
        "Delta" => 'Δ',
        "Sigma" => 'Σ',
        "Omega" => 'Ω',
        _ => return None,
    })
}

// ----------------------------------------------------------------- tokens

#[derive(Debug, Clone)]
enum Token {
    Open(HtmlTag),
    Close(String),
    Text(String),
    /// A Markdown block that sat between HTML chunks.
    Block(Block),
}

/// Split one HTML chunk into tags and the text between them. Comments are
/// dropped; a `<` that starts no tag is text.
fn tokenize(html: &str, out: &mut Vec<Token>) {
    let mut text = String::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
            continue;
        }
        match parse_tag(rest) {
            Some((tag, len)) => {
                if !text.is_empty() {
                    out.push(Token::Text(std::mem::take(&mut text)));
                }
                rest = &rest[len..];
                if tag.closing {
                    out.push(Token::Close(tag.name));
                } else {
                    out.push(Token::Open(tag));
                }
            }
            None => {
                text.push('<');
                rest = &rest[1..];
            }
        }
    }
    text.push_str(rest);
    if !text.is_empty() {
        out.push(Token::Text(text));
    }
}

/// How many elements an HTML chunk leaves open (negative: closes more than
/// it opens). Void and self-closed elements count for nothing, and so do the
/// elements HTML closes for you (`<p>`, `<li>`, `<td>`…) when they stay open.
pub fn open_depth(html: &str) -> isize {
    let mut tokens = Vec::new();
    tokenize(html, &mut tokens);
    let mut depth = 0isize;
    for token in tokens {
        match token {
            Token::Open(tag) if !tag.void && !optional_end(&tag.name) => depth += 1,
            Token::Close(name) if !is_void(&name) && !optional_end(&name) => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// Elements whose closing tag HTML lets an author leave out.
fn optional_end(name: &str) -> bool {
    matches!(name, "p" | "li" | "dt" | "dd" | "tr" | "td" | "th" | "thead" | "tbody" | "tfoot" | "option")
}

// ------------------------------------------------------------------- tree

#[derive(Debug, Clone)]
enum Node {
    Text(String),
    Element(Element),
    Block(Block),
}

#[derive(Debug, Clone)]
struct Element {
    tag: HtmlTag,
    children: Vec<Node>,
}

/// Build the element tree, closing what HTML closes implicitly (a new `<td>`
/// ends the cell before it, a new `<tr>` the row) and anything left open at
/// the end.
fn build(tokens: Vec<Token>) -> Vec<Node> {
    let mut stack: Vec<Element> = vec![Element {
        tag: HtmlTag { name: String::new(), closing: false, void: false, attrs: Vec::new() },
        children: Vec::new(),
    }];
    fn pop(stack: &mut Vec<Element>) {
        let element = stack.pop().expect("root stays");
        stack.last_mut().expect("root stays").children.push(Node::Element(element));
    }
    fn close_to(stack: &mut Vec<Element>, at: usize) {
        while stack.len() > at {
            pop(stack);
        }
    }
    /// The open element named one of `names`, searching no further out
    /// than an element named one of `fences`.
    fn find(stack: &[Element], names: &[&str], fences: &[&str]) -> Option<usize> {
        for (ix, element) in stack.iter().enumerate().skip(1).rev() {
            if names.contains(&element.tag.name.as_str()) {
                return Some(ix);
            }
            if fences.contains(&element.tag.name.as_str()) {
                return None;
            }
        }
        None
    }
    for token in tokens {
        match token {
            Token::Text(text) => stack.last_mut().unwrap().children.push(Node::Text(text)),
            Token::Block(block) => stack.last_mut().unwrap().children.push(Node::Block(block)),
            Token::Open(tag) => {
                let implied: Option<usize> = match tag.name.as_str() {
                    "td" | "th" => find(&stack, &["td", "th"], &["tr", "table"]),
                    "tr" => find(&stack, &["tr"], &["table"]),
                    "thead" | "tbody" | "tfoot" => find(&stack, &["thead", "tbody", "tfoot"], &["table"]),
                    "li" => find(&stack, &["li"], &["ul", "ol"]),
                    "dt" | "dd" => find(&stack, &["dt", "dd"], &["dl"]),
                    name if is_block(name) => find(&stack, &["p"], &["div", "td", "th", "li", "dd", "blockquote", "details"]),
                    _ => None,
                };
                if let Some(at) = implied {
                    close_to(&mut stack, at);
                }
                if tag.void {
                    stack.last_mut().unwrap().children.push(Node::Element(Element { tag, children: Vec::new() }));
                } else {
                    stack.push(Element { tag, children: Vec::new() });
                }
            }
            Token::Close(name) => {
                // A stray closing tag closes nothing.
                if let Some(at) = stack.iter().skip(1).rposition(|e| e.tag.name == name) {
                    close_to(&mut stack, at + 1);
                }
            }
        }
    }
    close_to(&mut stack, 1);
    stack.pop().unwrap().children
}

// ------------------------------------------------------------- conversion

/// Turn a run of HTML chunks and the Markdown blocks between them into blocks.
fn convert(tokens: Vec<Token>, key: usize) -> Vec<Block> {
    let nodes = build(tokens);
    let mut out = Vec::new();
    Converter { key }.blocks(&nodes, &InlineStyle::default(), false, &mut out);
    out
}

struct Converter {
    /// Source offset of the region, for the details elements in it.
    key: usize,
}

/// Whether a node holds anything that lays out as a block.
fn has_blocks(node: &Node) -> bool {
    match node {
        Node::Text(_) => false,
        Node::Block(_) => true,
        Node::Element(element) => is_block(&element.tag.name) || element.children.iter().any(has_blocks),
    }
}

fn align_of(tag: &HtmlTag) -> Option<TableAlign> {
    let value = tag.attr("align").map(str::to_ascii_lowercase).or_else(|| {
        // `style="text-align: center"`.
        let style = tag.attr("style")?.to_ascii_lowercase();
        let at = style.find("text-align")?;
        let value = style[at..].split_once(':')?.1;
        Some(value.split(';').next()?.trim().to_string())
    })?;
    match value.as_str() {
        "center" | "middle" => Some(TableAlign::Center),
        "right" | "end" => Some(TableAlign::Right),
        "left" | "start" | "justify" => Some(TableAlign::Left),
        _ => None,
    }
}

/// A width or height attribute: `120`, `120px` or `50%`.
pub fn length(value: &str) -> Option<Length> {
    let value = value.trim();
    // Rust reads `inf`, `NaN` and `1e30` as numbers; HTML sizes are plain
    // decimals, and a huge one would reach layout.
    let number = |text: &str| -> Option<f32> {
        let text = text.trim();
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return None;
        }
        text.parse::<f32>().ok().filter(|n| n.is_finite())
    };
    if let Some(percent) = value.strip_suffix('%') {
        let percent = number(percent)?;
        return (percent > 0.0).then_some(Length::Percent(percent.min(100.0)));
    }
    let pixels = number(value.strip_suffix("px").unwrap_or(value))?;
    (pixels > 0.0).then_some(Length::Px(pixels.min(MAX_PX)))
}

/// The largest pixel size an attribute may ask for.
pub const MAX_PX: f32 = 10_000.0;

/// An `<img>` as an image run, with the size its attributes ask for.
pub fn image_run(tag: &HtmlTag, style: &InlineStyle) -> Option<InlineRun> {
    let source = tag.attr("src")?.trim().to_string();
    if source.is_empty() {
        return None;
    }
    let alt = tag.attr("alt").unwrap_or_default().to_string();
    let mut style = style.clone();
    style.image = Some(InlineImage {
        source: source.clone(),
        alt: alt.clone(),
        title: tag.attr("title").unwrap_or_default().to_string(),
        link: style.link.clone(),
        width: tag.attr("width").and_then(length),
        height: tag.attr("height").and_then(length),
    });
    if style.link.is_none() {
        style.link = Some(source);
    }
    Some(InlineRun { text: alt, style })
}

/// How an inline element styles the text inside it. `None`: not a styling
/// element (its content reads plainly).
pub fn styled(tag: &HtmlTag, style: &InlineStyle) -> Option<InlineStyle> {
    let mut style = style.clone();
    match tag.name.as_str() {
        "strong" | "b" => style.bold = true,
        "em" | "i" | "cite" | "dfn" | "var" => style.italic = true,
        "code" | "kbd" | "samp" | "tt" => style.code = true,
        "s" | "del" | "strike" => style.strikethrough = true,
        "mark" => style.highlight = true,
        "u" | "ins" => style.underline = true,
        "a" => style.link = Some(tag.attr("href")?.to_string()),
        _ => return None,
    }
    Some(style)
}

impl Converter {
    /// Blocks for a container's children. Inline content between blocks
    /// gathers into paragraphs.
    fn blocks(&self, nodes: &[Node], style: &InlineStyle, pre: bool, out: &mut Vec<Block>) {
        let mut runs: Vec<InlineRun> = Vec::new();
        for node in nodes {
            if has_blocks(node) {
                flush(&mut runs, out);
                match node {
                    Node::Block(block) => out.push(block.clone()),
                    Node::Element(element) => self.block(element, style, out),
                    Node::Text(_) => {}
                }
            } else {
                self.inline(node, style, pre, &mut runs);
            }
        }
        flush(&mut runs, out);
    }

    /// One block-level element (or an inline one holding blocks).
    fn block(&self, element: &Element, style: &InlineStyle, out: &mut Vec<Block>) {
        let tag = &element.tag;
        let children = &element.children;
        let mut inner = Vec::new();
        let block = match tag.name.as_str() {
            "hr" => Some(Block::Rule),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = tag.name[1..].parse().unwrap_or(1);
                let runs = self.runs(children, style);
                Some(Block::Heading { level, runs })
            }
            "pre" => {
                let mut code = String::new();
                text_of(children, &mut code);
                let code = decode_entities(code.strip_prefix('\n').unwrap_or(&code));
                let code = code.trim_end_matches('\n').to_string();
                Some(Block::CodeBlock { language: None, code })
            }
            "blockquote" => {
                self.blocks(children, style, false, &mut inner);
                Some(Block::BlockQuote { children: std::mem::take(&mut inner) })
            }
            "ul" | "ol" => {
                let ordered_start = (tag.name == "ol")
                    .then(|| tag.attr("start").and_then(|s| s.trim().parse().ok()).unwrap_or(1));
                let mut items = Vec::new();
                for child in children {
                    match child {
                        Node::Element(li) if li.tag.name == "li" => {
                            let mut item = Vec::new();
                            self.blocks(&li.children, style, false, &mut item);
                            items.push(item);
                        }
                        Node::Text(text) if text.trim().is_empty() => {}
                        other => {
                            let mut item = Vec::new();
                            self.blocks(std::slice::from_ref(other), style, false, &mut item);
                            if !item.is_empty() {
                                items.push(item);
                            }
                        }
                    }
                }
                Some(Block::List { ordered_start, items })
            }
            "table" => Some(self.table(element, style)),
            "dl" => {
                let mut items = Vec::new();
                for child in children {
                    match child {
                        Node::Element(item) if matches!(item.tag.name.as_str(), "dt" | "dd") => {
                            let mut blocks = Vec::new();
                            self.blocks(&item.children, style, false, &mut blocks);
                            items.push(Definition { term: item.tag.name == "dt", children: blocks });
                        }
                        Node::Text(text) if text.trim().is_empty() => {}
                        other => {
                            let mut blocks = Vec::new();
                            self.blocks(std::slice::from_ref(other), style, false, &mut blocks);
                            if !blocks.is_empty() {
                                items.push(Definition { term: false, children: blocks });
                            }
                        }
                    }
                }
                Some(Block::Definitions { items })
            }
            "details" => {
                let mut summary = Vec::new();
                let mut rest = Vec::new();
                for child in children {
                    match child {
                        Node::Element(s) if s.tag.name == "summary" && summary.is_empty() => {
                            summary = self.runs(&s.children, style);
                        }
                        other => rest.push(other.clone()),
                    }
                }
                if summary.is_empty() {
                    summary.push(InlineRun { text: "Details".into(), style: InlineStyle::default() });
                }
                self.blocks(&rest, style, false, &mut inner);
                Some(Block::Details {
                    summary,
                    open: tag.attr("open").is_some(),
                    key: self.key,
                    children: std::mem::take(&mut inner),
                })
            }
            _ => {
                // div, p, center, section…, and inline elements holding
                // blocks: their content, styled by the element.
                let style = styled(tag, style).unwrap_or_else(|| style.clone());
                self.blocks(children, &style, false, &mut inner);
                None
            }
        };
        let blocks = match block {
            Some(block) => vec![block],
            None => inner,
        };
        let align = if tag.name == "center" { Some(TableAlign::Center) } else { align_of(tag) };
        match align {
            Some(align) if !blocks.is_empty() && !matches!(tag.name.as_str(), "table") => {
                out.push(Block::Aligned { align, children: blocks })
            }
            _ => out.extend(blocks),
        }
    }

    fn table(&self, element: &Element, style: &InlineStyle) -> Block {
        let mut rows = Vec::new();
        let mut loose = Vec::new();
        self.rows(&element.children, style, false, &mut rows, &mut loose);
        Block::HtmlTable { rows }
    }

    /// Collect `<tr>` rows, looking through `<thead>`/`<tbody>`/`<tfoot>`.
    fn rows(&self, nodes: &[Node], style: &InlineStyle, head: bool, rows: &mut Vec<Vec<HtmlCell>>, loose: &mut Vec<Node>) {
        for node in nodes {
            let Node::Element(element) = node else { continue };
            match element.tag.name.as_str() {
                "thead" => self.rows(&element.children, style, true, rows, loose),
                "tbody" | "tfoot" => self.rows(&element.children, style, false, rows, loose),
                "tr" => {
                    let row_align = align_of(&element.tag);
                    let mut cells = Vec::new();
                    for cell in &element.children {
                        let Node::Element(cell) = cell else { continue };
                        if !matches!(cell.tag.name.as_str(), "td" | "th") {
                            continue;
                        }
                        let header = head || cell.tag.name == "th";
                        let mut style = style.clone();
                        if header {
                            style.bold = true;
                        }
                        let mut children = Vec::new();
                        self.blocks(&cell.children, &style, false, &mut children);
                        cells.push(HtmlCell {
                            header,
                            align: align_of(&cell.tag).or(row_align).or(header.then_some(TableAlign::Center)),
                            width: cell.tag.attr("width").and_then(length),
                            colspan: cell.tag.attr("colspan").and_then(|s| s.trim().parse().ok()).unwrap_or(1).clamp(1, 64),
                            children,
                        });
                    }
                    rows.push(cells);
                }
                _ => loose.push(node.clone()),
            }
        }
    }

    /// The inline runs of an element's content (a heading's, a summary's).
    fn runs(&self, nodes: &[Node], style: &InlineStyle) -> Vec<InlineRun> {
        let mut runs = Vec::new();
        for node in nodes {
            match node {
                Node::Block(Block::Paragraph { runs: inner } | Block::Heading { runs: inner, .. }) => {
                    runs.extend(inner.iter().cloned())
                }
                Node::Block(_) => {}
                node => self.inline(node, style, false, &mut runs),
            }
        }
        finish(runs)
    }

    fn inline(&self, node: &Node, style: &InlineStyle, pre: bool, runs: &mut Vec<InlineRun>) {
        match node {
            Node::Text(text) => {
                let text = decode_entities(text);
                let text = if pre { text } else { collapse(&text) };
                if !text.is_empty() {
                    runs.push(InlineRun { text, style: style.clone() });
                }
            }
            Node::Block(_) => {}
            Node::Element(element) => match element.tag.name.as_str() {
                "br" => runs.push(InlineRun { text: "\n".into(), style: style.clone() }),
                "img" => runs.extend(image_run(&element.tag, style)),
                // `<picture>`'s fallback `<img>` is what shows.
                "source" | "input" | "wbr" | "script" | "style" | "template" => {}
                _ => {
                    let inner = styled(&element.tag, style).unwrap_or_else(|| style.clone());
                    let pre = pre || matches!(element.tag.name.as_str(), "code" | "kbd" | "samp");
                    for child in &element.children {
                        self.inline(child, &inner, pre, runs);
                    }
                }
            },
        }
    }
}

/// All the text under `nodes`, as written (for `<pre>`).
fn text_of(nodes: &[Node], out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(text),
            Node::Element(element) if element.tag.name == "br" => out.push('\n'),
            Node::Element(element) => text_of(&element.children, out),
            Node::Block(_) => {}
        }
    }
}

/// HTML whitespace: any run of spaces, tabs and line breaks reads as one space.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for ch in text.chars() {
        if ch.is_ascii_whitespace() {
            space = true;
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(ch);
        }
    }
    if space {
        out.push(' ');
    }
    out
}

fn is_text(run: &InlineRun) -> bool {
    run.style.image.is_none() && !run.style.math && run.style.task.is_none()
}

/// Tidy a paragraph's runs the way a browser lays them out: no space at the
/// start or end of a line, one space between words across runs.
fn finish(runs: Vec<InlineRun>) -> Vec<InlineRun> {
    let mut out: Vec<InlineRun> = Vec::with_capacity(runs.len());
    // Whether the text so far ends at a line start or a space.
    let mut at_break = true;
    for mut run in runs {
        if is_text(&run) && !run.style.code {
            if run.text == "\n" {
                if let Some(last) = out.last_mut().filter(|last| is_text(last) && last.text != "\n") {
                    last.text.truncate(last.text.trim_end_matches(' ').len());
                }
                out.retain(|r| !r.text.is_empty());
                at_break = true;
                out.push(run);
                continue;
            }
            if at_break {
                run.text = run.text.trim_start_matches(' ').to_string();
            }
            if run.text.is_empty() {
                continue;
            }
            at_break = run.text.ends_with(' ');
        } else {
            at_break = false;
        }
        match out.last_mut() {
            Some(last) if last.style == run.style && is_text(&run) && is_text(last) && last.text != "\n" => {
                last.text.push_str(&run.text)
            }
            _ => out.push(run),
        }
    }
    // Trailing spaces and line breaks.
    while let Some(last) = out.last_mut() {
        if !is_text(last) || last.style.code {
            break;
        }
        last.text.truncate(last.text.trim_end_matches([' ', '\n']).len());
        if !last.text.is_empty() {
            break;
        }
        out.pop();
    }
    // Leading line breaks.
    while out.first().is_some_and(|first| is_text(first) && first.text == "\n") {
        out.remove(0);
    }
    out
}

fn flush(runs: &mut Vec<InlineRun>, out: &mut Vec<Block>) {
    let runs = finish(std::mem::take(runs));
    if !runs.is_empty() {
        out.push(Block::Paragraph { runs });
    }
}

// ------------------------------------------------------------------- fold

/// Lay out the raw HTML in `blocks` (one container's children): each HTML
/// element, from its opening chunk through the chunk that closes it and the
/// Markdown between, becomes the blocks it shows as. An element that never
/// closes takes in only its own chunk. Nested containers are folded too.
pub fn fold_blocks(blocks: Vec<Block>, key: usize) -> Vec<Block> {
    let spans: Vec<(usize, Block)> = blocks.into_iter().map(|block| (key, block)).collect();
    fold_spans(spans).into_iter().map(|(_, _, block)| block).collect()
}

/// Fold a sequence of `(source offset, block)`: the result holds each new
/// block with the index range of the input blocks it came from.
fn fold_spans(blocks: Vec<(usize, Block)>) -> Vec<(std::ops::Range<usize>, usize, Block)> {
    let mut out = Vec::new();
    let mut ix = 0;
    while ix < blocks.len() {
        let (key, block) = &blocks[ix];
        let Block::Html { html } = block else {
            out.push((ix..ix + 1, *key, nested(block.clone(), *key)));
            ix += 1;
            continue;
        };
        // Find the chunk that closes what this one opens.
        let mut depth = open_depth(html);
        let mut end = ix + 1;
        if depth > 0 {
            let mut at = ix + 1;
            while at < blocks.len() && depth > 0 {
                if let Block::Html { html } = &blocks[at].1 {
                    depth += open_depth(html);
                }
                at += 1;
            }
            if depth <= 0 {
                end = at;
            }
        }
        let mut tokens = Vec::new();
        for (_, block) in &blocks[ix..end] {
            match block {
                Block::Html { html } => tokenize(html, &mut tokens),
                other => tokens.push(Token::Block(nested(other.clone(), *key))),
            }
        }
        for block in convert(tokens, *key) {
            out.push((ix..end, *key, block));
        }
        ix = end;
    }
    out
}

/// Fold the HTML inside a block's own children (a quote's, a list item's).
fn nested(block: Block, key: usize) -> Block {
    match block {
        Block::BlockQuote { children } => Block::BlockQuote { children: fold_blocks(children, key) },
        Block::List { ordered_start, items } => Block::List {
            ordered_start,
            items: items.into_iter().map(|item| fold_blocks(item, key)).collect(),
        },
        other => other,
    }
}

/// Lay out a document's raw HTML (see [`fold_blocks`]). A top-level block
/// made from several source blocks spans all of their source.
pub fn fold(tree: BlockTree) -> BlockTree {
    if !tree.blocks.iter().any(|top| contains_html(&top.block)) {
        return tree;
    }
    let tops = tree.blocks;
    let spans: Vec<(usize, Block)> = tops.iter().map(|top| (top.range.start, top.block.clone())).collect();
    let mut blocks = Vec::new();
    for (range, _, block) in fold_spans(spans) {
        let source = tops[range.start].range.start..tops[range.end - 1].range.end;
        if range.len() == 1 && tops[range.start].block == block {
            blocks.push(tops[range.start].clone());
        } else {
            blocks.push(Arc::new(TopBlock { range: source, block }));
        }
    }
    BlockTree { blocks }
}

fn contains_html(block: &Block) -> bool {
    match block {
        Block::Html { .. } => true,
        Block::BlockQuote { children } => children.iter().any(contains_html),
        Block::List { items, .. } => items.iter().flatten().any(contains_html),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parser::parse_full;

    fn folded(source: &str) -> Vec<Block> {
        fold(parse_full(source)).blocks.iter().map(|top| top.block.clone()).collect()
    }

    fn text(runs: &[InlineRun]) -> String {
        runs.iter().map(|run| run.text.as_str()).collect()
    }

    #[test]
    fn tags_parse_with_their_attributes() {
        let (tag, len) = parse_tag("<img src=\"a.png\" alt='A &amp; B' width=120 />rest").unwrap();
        assert_eq!(tag.name, "img");
        assert!(tag.void && !tag.closing);
        assert_eq!(tag.attr("src"), Some("a.png"));
        assert_eq!(tag.attr("alt"), Some("A & B"));
        assert_eq!(tag.attr("width"), Some("120"));
        assert_eq!(len, "<img src=\"a.png\" alt='A &amp; B' width=120 />".len());
        let (tag, _) = parse_tag("</TD>").unwrap();
        assert!(tag.closing);
        assert_eq!(tag.name, "td");
        assert!(parse_tag("< not a tag").is_none());
        assert!(parse_tag("<3 hearts").is_none());
    }

    #[test]
    fn entities_decode() {
        assert_eq!(decode_entities("a &amp; b &lt;c&gt; &#169; &#x1F600; &bogus; &"), "a & b <c> © 😀 &bogus; &");
        assert_eq!(decode_entities("&hearts; &check; &euro; &laquo;x&raquo;"), "♥ ✓ € «x»");
        assert_eq!(decode_entities("&#0; &#xD800; &#x110000; &#x; &#;"), "\u{FFFD} \u{FFFD} \u{FFFD} &#x; &#;");
    }

    #[test]
    fn sizes_are_plain_finite_numbers() {
        assert_eq!(length("120"), Some(Length::Px(120.0)));
        assert_eq!(length("120px"), Some(Length::Px(120.0)));
        assert_eq!(length("50%"), Some(Length::Percent(50.0)));
        assert_eq!(length("99999999"), Some(Length::Px(MAX_PX)));
        for bad in ["inf", "NaN", "1e30", "-5", "0", "", "infinity%"] {
            assert_eq!(length(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_centered_div_holds_the_markdown_between_its_tags() {
        let source = "<div align=\"center\">\n  <img src=\"logo.png\" alt=\"Logo\" width=\"120\" height=\"120\" />\n\n  # Title\n\n  [![Badge](https://img.shields.io/x.svg)](https://x.dev)\n  [![Two](https://img.shields.io/y.svg)](https://y.dev)\n\n  **Bold line.**\n</div>\n\nafter\n";
        let blocks = folded(source);
        assert_eq!(blocks.len(), 2, "{blocks:#?}");
        let Block::Aligned { align: TableAlign::Center, children } = &blocks[0] else {
            panic!("expected a centered block, got {:?}", blocks[0]);
        };
        // Logo, heading, badges, bold line.
        assert_eq!(children.len(), 4, "{children:#?}");
        let Block::Paragraph { runs } = &children[0] else { panic!() };
        let image = runs[0].style.image.as_ref().unwrap();
        assert_eq!(image.source, "logo.png");
        assert_eq!(image.width, Some(Length::Px(120.0)));
        assert_eq!(image.height, Some(Length::Px(120.0)));
        assert!(matches!(&children[1], Block::Heading { level: 1, runs } if text(runs) == "Title"));
        let Block::Paragraph { runs } = &children[2] else { panic!() };
        let badges: Vec<_> = runs.iter().filter_map(|run| run.style.image.as_ref()).collect();
        assert_eq!(badges.len(), 2);
        assert_eq!(badges[0].link.as_deref(), Some("https://x.dev"));
        let Block::Paragraph { runs } = &children[3] else { panic!() };
        assert!(runs[0].style.bold);
        assert!(matches!(&blocks[1], Block::Paragraph { runs } if text(runs) == "after"));
    }

    #[test]
    fn a_table_of_cells_holding_markdown_becomes_a_grid() {
        let source = "<table>\n<tr>\n<td width=\"33%\" align=\"center\">\n\n### One\nFirst cell.\n\n</td>\n<td width=\"33%\" align=\"center\">\n\n### Two\nSecond cell.\n\n</td>\n</tr>\n<tr>\n<td>\n\n### Three\n\n</td>\n</tr>\n</table>\n";
        let blocks = folded(source);
        assert_eq!(blocks.len(), 1, "{blocks:#?}");
        let Block::HtmlTable { rows } = &blocks[0] else { panic!("{:?}", blocks[0]) };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 2);
        assert_eq!(rows[1].len(), 1);
        let cell = &rows[0][1];
        assert_eq!(cell.width, Some(Length::Percent(33.0)));
        assert_eq!(cell.align, Some(TableAlign::Center));
        assert!(matches!(&cell.children[0], Block::Heading { level: 3, runs } if text(runs) == "Two"));
        assert!(matches!(&cell.children[1], Block::Paragraph { runs } if text(runs) == "Second cell."));
    }

    #[test]
    fn inline_html_in_one_chunk_keeps_its_styles() {
        let source = "<p align=\"center\">\n  <strong>+ Custom</strong> — the real power. <em>Open.</em>\n</p>\n";
        let blocks = folded(source);
        let Block::Aligned { align: TableAlign::Center, children } = &blocks[0] else { panic!("{blocks:?}") };
        let Block::Paragraph { runs } = &children[0] else { panic!() };
        assert_eq!(text(runs), "+ Custom — the real power. Open.");
        assert!(runs[0].style.bold);
        assert!(runs.last().unwrap().style.italic);
    }

    #[test]
    fn definition_lists_keep_terms_and_descriptions() {
        let source = "<dl>\n  <dt><strong>Email</strong></dt>\n  <dd>Press <kbd>Alt+Shift+D</kbd>, pick <em>Improve</em>.</dd>\n\n  <dt>Second</dt>\n  <dd>More <code>{{input}}</code>.</dd>\n</dl>\n";
        let blocks = folded(source);
        assert_eq!(blocks.len(), 1, "{blocks:#?}");
        let Block::Definitions { items } = &blocks[0] else { panic!("{:?}", blocks[0]) };
        assert_eq!(items.len(), 4);
        assert!(items[0].term && !items[1].term);
        let Block::Paragraph { runs } = &items[1].children[0] else { panic!() };
        assert_eq!(text(runs), "Press Alt+Shift+D, pick Improve.");
        assert!(runs.iter().any(|run| run.style.code && run.text == "Alt+Shift+D"));
        assert!(runs.iter().any(|run| run.style.italic && run.text == "Improve"));
    }

    #[test]
    fn details_in_html_become_toggles() {
        let blocks = folded("<details open><summary>More <b>here</b></summary>\n\nInside.\n\n</details>\n");
        let Block::Details { summary, open, children, .. } = &blocks[0] else { panic!("{blocks:?}") };
        assert!(*open);
        assert_eq!(text(summary), "More here");
        assert_eq!(children.len(), 1);
    }

    #[test]
    fn showcase_cells_stack_an_image_and_a_caption() {
        let source = "<table>\n  <tr>\n    <td width=\"50%\" align=\"center\">\n      <img src=\"a.png\" alt=\"A\" width=\"100%\" />\n      <br><br>\n      <strong>Popup</strong><br>\n      <span style=\"color:#888;\">Settings</span>\n    </td>\n  </tr>\n</table>\n";
        let blocks = folded(source);
        let Block::HtmlTable { rows } = &blocks[0] else { panic!("{blocks:?}") };
        let Block::Paragraph { runs } = &rows[0][0].children[0] else { panic!() };
        assert_eq!(runs[0].style.image.as_ref().unwrap().width, Some(Length::Percent(100.0)));
        let rest: String = runs[1..].iter().map(|run| run.text.as_str()).collect();
        assert_eq!(rest, "\n\nPopup\nSettings");
    }

    #[test]
    fn an_unclosed_element_takes_only_its_own_chunk() {
        let blocks = folded("<div align=\"center\">\nTitle\n\nplain paragraph\n");
        assert_eq!(blocks.len(), 2, "{blocks:#?}");
        assert!(matches!(&blocks[0], Block::Aligned { .. }));
        assert!(matches!(&blocks[1], Block::Paragraph { .. }));
    }

    #[test]
    fn folded_blocks_span_their_whole_source() {
        let source = "a\n\n<div align=\"center\">\n\n# T\n\n</div>\n\nb\n";
        let tree = fold(parse_full(source));
        assert_eq!(tree.len(), 3);
        assert_eq!(&source[tree.blocks[1].range.clone()].trim_end(), &"<div align=\"center\">\n\n# T\n\n</div>");
    }

    #[test]
    fn unknown_tags_show_their_content_and_comments_vanish() {
        let blocks = folded("<section><!-- hidden --><foo>Shown</foo> text</section>\n");
        let Block::Paragraph { runs } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!(text(runs), "Shown text");
    }

    #[test]
    fn lists_quotes_and_pre_in_html() {
        let blocks = folded("<ul>\n<li>One</li>\n<li>Two <b>bold</b></li>\n</ul>\n");
        let Block::List { ordered_start: None, items } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!(items.len(), 2);
        let blocks = folded("<pre>\nfn main() {\n    x &lt; y\n}\n</pre>\n");
        let Block::CodeBlock { code, .. } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!(code, "fn main() {\n    x < y\n}");
        let blocks = folded("<blockquote>\nQuoted\n</blockquote>\n");
        assert!(matches!(&blocks[0], Block::BlockQuote { .. }));
    }
}
