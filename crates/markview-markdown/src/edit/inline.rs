//! Inline Markdown the block model keeps as source, drawn as what it means.
//!
//! A block's text holds the source of any inline syntax the editor has no
//! mark for (an inline image, `$math$`, a footnote reference, an escape, an
//! entity, an HTML tag), so an edit around it never loses it. Left alone it
//! reads as raw Markdown in the middle of the page. [`scan`] finds each one
//! and says what it stands for; the editor draws it as one inline atom over
//! its source (the input's inline tokens), in Preview and Edit alike. The
//! caret steps over an atom whole and Backspace takes it whole, as Notion
//! treats an inline equation; the file keeps the source as written.
//!
//! [`scan`] also finds the bare URLs GitHub links (autolink literals), which
//! stay plain text in the file and are drawn and followed as links.

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag};

/// What an atom stands for.
#[derive(Clone, Debug, PartialEq)]
pub enum Atom {
    /// `$tex$` (or `$$tex$$` inside a line).
    Math(String),
    /// `![alt](src)` or an inline `<img>`.
    Image { src: String, alt: String },
    /// `[^label]`.
    Footnote(String),
    /// An escape, an entity or an emoji shortcode: drawn as this text.
    Text(String),
    /// `<kbd>…</kbd>`: drawn as a key.
    Keys(String),
    /// An HTML comment or a tag GitHub draws nothing for (`<span>`,
    /// `</span>`, a typed `<br>`…): takes no room.
    Hidden,
}

impl Atom {
    /// The token's id: the kind, which the renderer reads back.
    pub fn id(&self) -> &'static str {
        match self {
            Self::Math(_) => "math",
            Self::Image { .. } => "image",
            Self::Footnote(_) => "footnote",
            Self::Text(_) => "text",
            Self::Keys(_) => "keys",
            Self::Hidden => "hidden",
        }
    }

    /// The token's label: what the renderer draws from. Never empty.
    pub fn label(&self) -> String {
        let label = match self {
            Self::Math(tex) => tex.clone(),
            Self::Image { src, .. } => src.clone(),
            Self::Footnote(label) => label.clone(),
            Self::Text(text) => text.clone(),
            Self::Keys(keys) => keys.clone(),
            Self::Hidden => String::new(),
        };
        // Labels may not hold control characters; a line break in a formula
        // or a key is a space as drawn.
        let label: String = label.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        if label.trim().is_empty() { " ".into() } else { label }
    }
}

/// The inline syntax in one block's text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineSyntax {
    /// Atoms by source range, sorted and apart.
    pub atoms: Vec<(Range<usize>, Atom)>,
    /// Bare URLs, by range, with the address they open.
    pub links: Vec<(Range<usize>, String)>,
}

/// The atoms and bare links in `text`, a block's text. Nothing is found
/// inside `skip` (inline code, whose text is literal), and bare links are
/// not looked for inside `linked` (text already a link).
pub fn scan(text: &str, skip: &[Range<usize>], linked: &[Range<usize>]) -> InlineSyntax {
    let mut out = InlineSyntax::default();
    if text.is_empty() {
        return out;
    }
    let inside = |ranges: &[Range<usize>], r: &Range<usize>| ranges.iter().any(|s| s.start < r.end && r.start < s.end);
    if text.contains(['$', '\\', '&', '<', '[', '!', ':']) {
        for (range, atom) in syntax_atoms(text) {
            if !inside(skip, &range) {
                out.atoms.push((range, atom));
            }
        }
    }
    if text.contains(':') {
        let taken: Vec<Range<usize>> = out.atoms.iter().map(|(r, _)| r.clone()).collect();
        let mut emoji: Vec<(Range<usize>, Atom)> = shortcodes(text)
            .into_iter()
            .filter(|(r, _)| !inside(skip, r) && !inside(&taken, r))
            .collect();
        // Not inside a URL either (`http://host:8080:`).
        let urls = bare_links(text);
        emoji.retain(|(r, _)| !urls.iter().any(|(u, _)| u.start < r.end && r.start < u.end));
        out.atoms.extend(emoji);
        out.atoms.sort_by_key(|(r, _)| r.start);
    }
    if text.contains("://") || text.contains("www.") {
        let taken: Vec<Range<usize>> = out.atoms.iter().map(|(r, _)| r.clone()).collect();
        out.links = bare_links(text)
            .into_iter()
            .filter(|(r, _)| !inside(skip, r) && !inside(linked, r) && !inside(&taken, r))
            .collect();
    }
    out
}

/// [`scan`] as the editor asks for it: one inline token per atom, over
/// its source, and the bare links, for a block's text and marks.
pub fn atom_scan(text: &str, marks: &crate::editor::MarkList) -> crate::editor::atoms::AtomScan {
    let (code, linked) = crate::editor::atoms::code_and_link_ranges(marks);
    let found = scan(text, &code, &linked);
    crate::editor::atoms::AtomScan {
        tokens: found
            .atoms
            .into_iter()
            .map(|(range, atom)| {
                let token = gpui_kit::component::input::InlineToken::new(atom.id(), text[range.clone()].to_string())
                    .with_label(atom.label());
                (range, token)
            })
            .collect(),
        links: found.links.into_iter().map(|(range, url)| (range, url.into())).collect(),
    }
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
}

/// Atoms from the inline events of `text` read as Markdown.
fn syntax_atoms(text: &str) -> Vec<(Range<usize>, Atom)> {
    let events: Vec<(Event, Range<usize>)> = Parser::new_ext(text, options()).into_offset_iter().collect();
    let mut atoms: Vec<(Range<usize>, Atom)> = Vec::new();
    let mut ix = 0;
    while ix < events.len() {
        let (event, range) = &events[ix];
        match event {
            Event::InlineMath(tex) | Event::DisplayMath(tex) if !tex.trim().is_empty() => {
                atoms.push((range.clone(), Atom::Math(tex.trim().to_string())));
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let close = close_of(&events, ix);
                let alt: String = events[ix + 1..close]
                    .iter()
                    .filter_map(|(e, _)| match e {
                        Event::Text(t) | Event::Code(t) => Some(t.to_string()),
                        _ => None,
                    })
                    .collect();
                let end = events[close].1.end.max(range.end);
                atoms.push((range.start..end, Atom::Image { src: dest_url.to_string(), alt }));
                ix = close + 1;
                continue;
            }
            Event::FootnoteReference(label) => {
                atoms.push((range.clone(), Atom::Footnote(label.to_string())));
            }
            Event::Text(t) => {
                let source = &text[range.clone()];
                let escaped = range.start > 0 && text.as_bytes()[range.start - 1] == b'\\';
                // An escape's backslash sits just before its text event,
                // which runs on past the escaped character.
                if escaped && let Some(c) = source.chars().next().filter(|c| c.is_ascii_punctuation()) {
                    let end = range.start + c.len_utf8();
                    atoms.push((range.start - 1..end, Atom::Text(c.to_string())));
                } else if source != t.as_ref() && source.starts_with('&') {
                    atoms.push((range.clone(), Atom::Text(t.to_string())));
                }
            }
            Event::InlineHtml(html) | Event::Html(html) => {
                let html = html.as_ref();
                if html.starts_with("<!--") {
                    atoms.push((range.clone(), Atom::Hidden));
                } else if let Some((tag, _)) = crate::parse::html::parse_tag(html.trim()) {
                    match tag.name.as_str() {
                        "kbd" if !tag.closing => {
                            // Up to its closing tag, the keys between.
                            let close = events[ix + 1..].iter().position(|(e, _)| {
                                matches!(e, Event::InlineHtml(h) if h.trim().eq_ignore_ascii_case("</kbd>"))
                            });
                            if let Some(close) = close.map(|c| ix + 1 + c) {
                                let end = events[close].1.end;
                                let keys = text[range.end..events[close].1.start].trim().to_string();
                                atoms.push((range.start..end, Atom::Keys(keys)));
                                ix = close + 1;
                                continue;
                            }
                        }
                        "img" if !tag.closing => {
                            let attr = |name: &str| {
                                tag.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap_or_default()
                            };
                            let src = attr("src");
                            if !src.is_empty() {
                                atoms.push((range.clone(), Atom::Image { src, alt: attr("alt") }));
                            }
                        }
                        // Read as marks when the file is opened; typed in
                        // later, they stay text until it is opened again.
                        "b" | "strong" | "i" | "em" | "u" | "s" | "del" | "mark" | "sup" | "sub" | "code" => {}
                        _ => atoms.push((range.clone(), Atom::Hidden)),
                    }
                }
            }
            _ => {}
        }
        ix += 1;
    }
    // `\( … \)`: LaTeX's inline math, which Markdown reads as two escaped
    // brackets. Common in answers copied from chat assistants.
    for (range, tex) in latex_inline(text) {
        atoms.retain(|(r, _)| !(r.start < range.end && range.start < r.end));
        atoms.push((range, Atom::Math(tex)));
    }
    // Footnote references pulldown-cmark leaves as text (no definition in
    // this block's text, which is all it sees).
    for (range, label) in footnote_refs(text) {
        if !atoms.iter().any(|(r, _)| r.start < range.end && range.start < r.end) {
            atoms.push((range, Atom::Footnote(label)));
        }
    }
    atoms.sort_by_key(|(r, _)| r.start);
    atoms.dedup_by(|b, a| b.0.start < a.0.end);
    atoms
}

fn close_of(events: &[(Event, Range<usize>)], open: usize) -> usize {
    let mut depth = 0usize;
    for (ix, (event, _)) in events.iter().enumerate().skip(open) {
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
    events.len() - 1
}

/// `\(tex\)` runs, on one line.
fn latex_inline(text: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("\\(").map(|a| a + from) {
        let escaped = at > 0 && text.as_bytes()[at - 1] == b'\\';
        let Some(end) = text[at + 2..].find("\\)").map(|e| e + at + 2) else { break };
        let tex = &text[at + 2..end];
        if !escaped && !tex.trim().is_empty() && !tex.contains('\n') {
            out.push((at..end + 2, tex.trim().to_string()));
        }
        from = end + 2;
    }
    out
}

/// `[^label]` not followed by `:` (which would make it a definition).
fn footnote_refs(text: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("[^").map(|a| a + from) {
        let rest = &text[at + 2..];
        let Some(end) = rest.find(']') else { break };
        let label = &rest[..end];
        let close = at + 2 + end + 1;
        let escaped = at > 0 && text.as_bytes()[at - 1] == b'\\';
        if !label.is_empty() && !label.contains(char::is_whitespace) && !label.contains('[') && !escaped
            && !text[close..].starts_with(':')
        {
            out.push((at..close, label.to_string()));
        }
        from = close;
    }
    out
}

/// `:shortcode:`s GitHub draws as emoji.
fn shortcodes(text: &str) -> Vec<(Range<usize>, Atom)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b':' {
            at += 1;
            continue;
        }
        let name_len = bytes[at + 1..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-'))
            .count();
        let end = at + 1 + name_len;
        if name_len > 0 && bytes.get(end) == Some(&b':') {
            // Not glued to a word on the left (`a:b:` is not a shortcode).
            let free = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
            if free && let Some(emoji) = emojis::get_by_shortcode(&text[at + 1..end]) {
                out.push((at..end + 1, Atom::Text(emoji.as_str().to_string())));
                at = end + 1;
                continue;
            }
        }
        at += 1;
    }
    out
}

/// GFM autolink literals: `http://`, `https://` and `www.` addresses in
/// running text, without the punctuation that ends a sentence around them.
pub fn bare_links(text: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let scheme = ["https://", "http://", "www."].into_iter().find(|s| rest.get(..s.len()).is_some_and(|head| head.eq_ignore_ascii_case(s)));
        let starts_word = at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || matches!(bytes[at - 1], b'/' | b'.' | b'@'));
        let Some(scheme) = scheme.filter(|_| starts_word) else {
            at += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let len = rest.find(|c: char| c.is_whitespace() || c == '<').unwrap_or(rest.len());
        let mut end = len;
        // Trailing punctuation is the sentence's, and a closing bracket only
        // belongs to the link when it opened one inside it.
        loop {
            let link = &rest[..end];
            let Some(last) = link.chars().last() else { break };
            let drop = match last {
                '?' | '!' | '.' | ',' | ':' | '*' | '_' | '~' | '\'' | '"' | ';' => true,
                ')' => link.matches(')').count() > link.matches('(').count(),
                ']' => link.matches(']').count() > link.matches('[').count(),
                _ => false,
            };
            if !drop {
                break;
            }
            end -= last.len_utf8();
        }
        let link = &rest[..end];
        // Something after the scheme, with a dot in its host.
        let host = link[scheme.len()..].split(['/', '?', '#']).next().unwrap_or("");
        if host.len() > 0 && (scheme != "www." || host.contains('.')) && (scheme == "www." || host.contains('.') || host.starts_with("localhost")) {
            let url = if scheme == "www." { format!("http://{link}") } else { link.to_string() };
            out.push((at..at + end, url));
        }
        at += len.max(1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atoms(text: &str) -> Vec<(&str, Atom)> {
        scan(text, &[], &[]).atoms.into_iter().map(|(r, a)| (&text[r], a)).collect()
    }

    #[test]
    fn math_images_and_footnotes_are_atoms() {
        let found = atoms("Euler: $e^{i\\pi}+1=0$, see ![logo](a.png) and[^1].");
        assert_eq!(found[0], ("$e^{i\\pi}+1=0$", Atom::Math("e^{i\\pi}+1=0".into())));
        assert_eq!(found[1], ("![logo](a.png)", Atom::Image { src: "a.png".into(), alt: "logo".into() }));
        assert_eq!(found[2], ("[^1]", Atom::Footnote("1".into())));
        assert_eq!(found.len(), 3);
    }

    #[test]
    fn bare_links_look_past_characters_wider_than_a_byte() {
        // "§" ends where "https://" would: the scan must not cut through it.
        let text = "Section§ 4, Aufgabe§ 7, see https://example.com.";
        let links = bare_links(text);
        assert_eq!(links.len(), 1, "{links:?}");
        assert_eq!(&text[links[0].0.clone()], "https://example.com");
    }

    #[test]
    fn escapes_and_entities_draw_as_their_character() {
        let found = atoms(r"\*not italic\* &copy; 2026 &amp; a\\b");
        let texts: Vec<(&str, Atom)> = found;
        assert!(texts.contains(&("\\*", Atom::Text("*".into()))), "{texts:?}");
        assert!(texts.contains(&("&copy;", Atom::Text("©".into()))), "{texts:?}");
        assert!(texts.contains(&("&amp;", Atom::Text("&".into()))), "{texts:?}");
        assert!(texts.contains(&("\\\\", Atom::Text("\\".into()))), "{texts:?}");
        // A backslash before a letter is not an escape.
        assert!(atoms(r"C:\Users\me").is_empty());
    }

    #[test]
    fn inline_html_keys_comments_and_unknown_tags() {
        let found = atoms("Press <kbd>Ctrl</kbd>+<kbd>S</kbd> <!-- todo --> <span title=\"x\">ok</span>");
        assert_eq!(found[0], ("<kbd>Ctrl</kbd>", Atom::Keys("Ctrl".into())));
        assert_eq!(found[1], ("<kbd>S</kbd>", Atom::Keys("S".into())));
        assert_eq!(found[2], ("<!-- todo -->", Atom::Hidden));
        assert_eq!(found[3], ("<span title=\"x\">", Atom::Hidden));
        assert_eq!(found[4], ("</span>", Atom::Hidden));
        let img = atoms("a <img src=\"b.png\" alt=\"B\" width=\"20\"> c");
        assert_eq!(img[0].1, Atom::Image { src: "b.png".into(), alt: "B".into() });
    }

    #[test]
    fn latex_parentheses_are_inline_math() {
        let found = atoms(r"Area \(\pi r^2\) here");
        assert_eq!(found, vec![(r"\(\pi r^2\)", Atom::Math(r"\pi r^2".into()))]);
    }

    #[test]
    fn nothing_inside_inline_code() {
        let text = "use $x$ and :rocket: here";
        let code = [4..7, 12..20];
        assert!(scan(text, &code, &[]).atoms.is_empty());
        assert_eq!(atoms(text).len(), 2);
    }

    #[test]
    fn emoji_shortcodes() {
        let found = atoms("Ship it :rocket: :not_a_real_one: a:b:");
        assert_eq!(found, vec![(":rocket:", Atom::Text("🚀".into()))]);
    }

    #[test]
    fn bare_urls_without_trailing_punctuation() {
        let text = "See https://example.com/a_(b). Or www.rust-lang.org, (http://x.io/y) and https://x";
        let links: Vec<(&str, String)> = scan(text, &[], &[]).links.into_iter().map(|(r, u)| (&text[r], u)).collect();
        assert_eq!(
            links,
            vec![
                ("https://example.com/a_(b)", "https://example.com/a_(b)".into()),
                ("www.rust-lang.org", "http://www.rust-lang.org".into()),
                ("http://x.io/y", "http://x.io/y".into()),
            ]
        );
        // Already a link: not again.
        assert!(scan("https://a.io", &[], &[0..12]).links.is_empty());
    }
}
