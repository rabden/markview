//! A real GitHub README written mostly in HTML (centered header with logo
//! and badges, a feature grid in a `<table>`, a `<dl>` of use cases, an
//! image showcase table): every element lays out as GitHub shows it, none
//! shows its tags as text, and the file saves back byte for byte.

use markview_markdown::edit::markdown::{kinds, parse, serialize};
use markview_markdown::parse::html::fold;
use markview_markdown::parse::parser::{Block, InlineRun, Length, TableAlign};
use markview_markdown::parse::parse_full;

const README: &str = include_str!("fixtures/html-readme.md");

fn text(runs: &[InlineRun]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
}

/// Every paragraph and heading text in `blocks`, however deep.
fn texts(blocks: &[Block], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Paragraph { runs } | Block::Heading { runs, .. } => out.push(text(runs)),
            Block::Aligned { children, .. } | Block::BlockQuote { children } | Block::Details { children, .. } => {
                texts(children, out)
            }
            Block::List { items, .. } => items.iter().for_each(|item| texts(item, out)),
            Block::HtmlTable { rows } => rows.iter().flatten().for_each(|cell| texts(&cell.children, out)),
            Block::Definitions { items } => items.iter().for_each(|item| texts(&item.children, out)),
            Block::Table { header, rows, .. } => {
                out.extend(header.iter().chain(rows.iter().flatten()).map(|cell| text(cell)))
            }
            Block::Html { html } => out.push(html.clone()),
            _ => {}
        }
    }
}

fn blocks() -> Vec<Block> {
    fold(parse_full(README)).blocks.iter().map(|top| top.block.clone()).collect()
}

#[test]
fn no_html_tag_shows_as_text() {
    let blocks = blocks();
    assert!(!blocks.iter().any(|block| matches!(block, Block::Html { .. })));
    let mut all = Vec::new();
    texts(&blocks, &mut all);
    for text in &all {
        for tag in ["<div", "</div", "<td", "</td", "<tr", "<table", "<dl", "<dt", "<dd", "<kbd", "<strong", "<em>", "<img", "<br", "<p ", "</p>", "<span"] {
            assert!(!text.contains(tag), "{tag} shows in {text:?}");
        }
    }
    // Code spans that mention tags keep them: they are code, not HTML.
    assert!(all.iter().any(|text| text.contains("<input>")));
}

#[test]
fn the_header_is_centered_with_logo_title_and_badges() {
    let blocks = blocks();
    let Block::Aligned { align: TableAlign::Center, children } = &blocks[0] else {
        panic!("expected the centered header first, got {:?}", blocks[0]);
    };
    let Block::Paragraph { runs } = &children[0] else { panic!("{:?}", children[0]) };
    let logo = runs[0].style.image.as_ref().expect("logo");
    assert_eq!(logo.source, "./src/assets/hone-logo.png");
    assert_eq!((logo.width, logo.height), (Some(Length::Px(120.0)), Some(Length::Px(120.0))));
    assert!(matches!(&children[1], Block::Heading { level: 1, runs } if text(runs).starts_with("Hone compose")));
    let Block::Paragraph { runs } = &children[2] else { panic!("{:?}", children[2]) };
    let badges: Vec<_> = runs.iter().filter_map(|run| run.style.image.as_ref()).collect();
    assert_eq!(badges.len(), 9);
    assert!(badges.iter().all(|badge| badge.link.as_deref().is_some_and(|link| link.starts_with("https://"))));
    let Block::Paragraph { runs } = &children[3] else { panic!("{:?}", children[3]) };
    assert!(runs.iter().all(|run| run.style.bold));
}

#[test]
fn the_feature_grid_is_three_by_three() {
    let tables: Vec<_> = blocks()
        .into_iter()
        .filter_map(|block| match block {
            Block::HtmlTable { rows } => Some(rows),
            _ => None,
        })
        .collect();
    assert_eq!(tables.len(), 2, "feature grid and showcase");
    let grid = &tables[0];
    assert_eq!(grid.len(), 3);
    assert!(grid.iter().all(|row| row.len() == 3));
    let cell = &grid[0][0];
    assert_eq!(cell.width, Some(Length::Percent(33.0)));
    assert_eq!(cell.align, Some(TableAlign::Center));
    assert!(matches!(&cell.children[0], Block::Heading { level: 3, runs } if text(runs).contains("Improve")));
    // The showcase: two by two, each an image over a caption.
    let showcase = &tables[1];
    assert_eq!(showcase.len(), 2);
    let Block::Paragraph { runs } = &showcase[0][0].children[0] else { panic!() };
    assert_eq!(runs[0].style.image.as_ref().unwrap().width, Some(Length::Percent(100.0)));
    assert!(text(&runs[1..]).contains("Extension Popup"));
}

#[test]
fn use_cases_are_a_definition_list_with_keys() {
    let lists: Vec<_> = blocks()
        .into_iter()
        .filter_map(|block| match block {
            Block::Definitions { items } => Some(items),
            _ => None,
        })
        .collect();
    assert_eq!(lists.len(), 1);
    let items = &lists[0];
    assert_eq!(items.len(), 16);
    assert_eq!(items.iter().filter(|item| item.term).count(), 8);
    let Block::Paragraph { runs } = &items[1].children[0] else { panic!() };
    assert!(runs.iter().any(|run| run.style.code && run.text == "Alt+Shift+D"), "kbd: {runs:?}");
    assert!(runs.iter().any(|run| run.style.italic && run.text == "Improve writing"));
}

#[test]
fn the_custom_actions_line_is_centered_with_its_styles() {
    let found = blocks().into_iter().any(|block| match block {
        Block::Aligned { align: TableAlign::Center, children } => children.iter().any(|child| {
            matches!(child, Block::Paragraph { runs }
                if runs[0].style.bold && text(runs).starts_with("+ 🛠️ Custom Actions")
                    && runs.iter().any(|run| run.style.italic))
        }),
        _ => false,
    });
    assert!(found);
}

#[test]
fn the_editor_keeps_each_html_element_whole_and_saves_it_as_written() {
    let blocks = parse(README);
    assert_eq!(serialize(&blocks), README, "untouched, the file comes back byte for byte");
    let raws: Vec<&str> = blocks.iter().filter(|b| b.ty.as_ref() == kinds::RAW).map(|b| b.text.as_str()).collect();
    // The header, the feature grid, the custom-actions line, the use cases,
    // the demo image, the showcase and the lone `<br>`s.
    assert!(raws.iter().any(|raw| raw.starts_with("<div align=\"center\">") && raw.trim_end().ends_with("</div>")));
    assert!(raws.iter().any(|raw| raw.starts_with("<table>") && raw.contains("Longer") && raw.trim_end().ends_with("</table>")));
    assert!(raws.iter().any(|raw| raw.starts_with("<dl>") && raw.trim_end().ends_with("</dl>")));
    // No element is cut in half.
    for raw in &raws {
        assert!(markview_markdown::parse::html::open_depth(raw) <= 0, "unbalanced raw block: {raw}");
        assert!(!raw.trim_start().starts_with("</"), "a closing tag on its own: {raw}");
    }
    // The Markdown around them is still ordinary blocks.
    assert!(blocks.iter().any(|b| b.text == "🔌 API Providers"));
}

#[test]
fn editing_around_the_html_leaves_it_untouched() {
    let mut blocks = parse(README);
    let at = blocks.iter().position(|b| b.text == "🔌 API Providers").unwrap();
    blocks[at].text = "🔌 Providers".into();
    let saved = serialize(&blocks);
    assert!(saved.contains("## 🔌 Providers"));
    assert_eq!(saved.replace("## 🔌 Providers", "## 🔌 API Providers"), README);
}
