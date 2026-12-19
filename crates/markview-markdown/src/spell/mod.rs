//! markview: spelling and grammar, checked on this computer.
//!
//! English goes through Harper (<https://writewithharper.com>, Apache-2.0),
//! a grammar checker written in Rust that runs offline: it finds misspelled
//! words and a few hundred grammar, punctuation and style problems, each
//! with the edits that fix it. Harper only knows English (American,
//! British, Canadian, Australian and Indian spelling), so any other
//! language is checked for spelling only, with the Hunspell dictionaries
//! the system already has (the ones LibreOffice and Firefox use), read by
//! spellbook (MPL-2.0).
//!
//! Nothing here touches GPUI: [`check`] takes a block's text and returns
//! what is wrong with it, and is meant to run off the main thread. The
//! editor side is `editor::spell`.

pub mod dictionary;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use harper_core::linting::{LintGroup, LintKind, Linter as _, Suggestion};
use harper_core::parsers::PlainEnglish;
use harper_core::spell::FstDictionary;
use harper_core::{Dialect, Document};

/// The language used when the settings name none and the system's own
/// isn't one markview can check.
pub const DEFAULT_LANGUAGE: &str = "en-US";

/// What should be checked, as Settings asks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Options {
    /// A code from [`languages`], such as `en-GB` or `de_DE`.
    pub language: String,
    /// Grammar, punctuation and style as well as spelling. Only English
    /// has a grammar checker.
    pub grammar: bool,
}

impl Options {
    /// A key that changes whenever the result of checking the same text
    /// could change.
    pub fn key(&self, text: &str) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        text.hash(&mut hasher);
        hasher.finish()
    }
}

/// How serious a problem is, which decides its underline: red for
/// spelling, blue for grammar, as in Google Docs and Word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    Spelling,
    Grammar,
}

/// One edit that would fix a problem.
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    /// What the menu shows.
    pub label: String,
    /// What replaces the flagged text.
    pub replacement: String,
}

/// A problem in a block's text.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// UTF-8 byte range in the text that was checked.
    pub range: Range<usize>,
    pub kind: IssueKind,
    /// A short name for the problem's kind ("Spelling", "Grammar", ...).
    pub category: &'static str,
    /// What is wrong, in a sentence.
    pub message: String,
    /// Fixes, best first. Empty for a misspelling checked with Hunspell:
    /// those suggestions take a few milliseconds each, so they are worked
    /// out when the menu opens (see [`suggest`]).
    pub fixes: Vec<Fix>,
}

/// A language the checker offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Language {
    pub code: String,
    pub name: String,
    /// Whether grammar is checked too, not only spelling.
    pub grammar: bool,
}

const ENGLISH: [(&str, &str, Dialect); 5] = [
    ("en-US", "English (United States)", Dialect::American),
    ("en-GB", "English (United Kingdom)", Dialect::British),
    ("en-CA", "English (Canada)", Dialect::Canadian),
    ("en-AU", "English (Australia)", Dialect::Australian),
    ("en-IN", "English (India)", Dialect::Indian),
];

/// Every language that can be checked here: Harper's English, then each
/// Hunspell dictionary installed on the system that isn't English.
pub fn languages() -> Vec<Language> {
    let mut out: Vec<Language> = ENGLISH
        .iter()
        .map(|(code, name, _)| Language { code: code.to_string(), name: name.to_string(), grammar: true })
        .collect();
    let mut found: Vec<Language> = hunspell_dictionaries()
        .into_iter()
        .filter(|(code, _)| !code.starts_with("en"))
        .map(|(code, _)| Language { name: language_name(&code), code, grammar: false })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found.dedup_by(|a, b| a.code == b.code);
    out.extend(found);
    out
}

/// The language to use when Settings names none: the system's, if it can be
/// checked, else American English.
pub fn system_language() -> String {
    let lang = std::env::var("LC_MESSAGES")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var("LANG").ok())
        .unwrap_or_default();
    let code = lang.split(['.', '@']).next().unwrap_or_default();
    resolve_language(code)
}

/// The nearest language that can be checked for a code such as `en_GB`,
/// `de_DE` or `fr`.
pub fn resolve_language(code: &str) -> String {
    let dashed = code.replace('_', "-");
    if let Some((code, _, _)) = ENGLISH.iter().find(|(c, _, _)| c.eq_ignore_ascii_case(&dashed)) {
        return code.to_string();
    }
    if dashed.to_ascii_lowercase().starts_with("en") {
        return DEFAULT_LANGUAGE.into();
    }
    let dictionaries = hunspell_dictionaries();
    let underscored = code.replace('-', "_");
    if let Some((found, _)) = dictionaries.iter().find(|(c, _)| c.eq_ignore_ascii_case(&underscored)) {
        return found.clone();
    }
    let lang = underscored.split('_').next().unwrap_or_default().to_ascii_lowercase();
    if !lang.is_empty()
        && let Some((found, _)) = dictionaries.iter().find(|(c, _)| c.split('_').next() == Some(lang.as_str()))
    {
        return found.clone();
    }
    DEFAULT_LANGUAGE.into()
}

/// Folders Hunspell dictionaries are installed in, as Hunspell itself and
/// Enchant look for them.
fn dictionary_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(path) = std::env::var("DICPATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    if let Some(data) = dirs::data_dir() {
        dirs.push(data.join("hunspell"));
    }
    for dir in ["/usr/share/hunspell", "/usr/share/myspell", "/usr/share/myspell/dicts", "/usr/local/share/hunspell"] {
        dirs.push(PathBuf::from(dir));
    }
    dirs
}

/// Installed dictionaries as (code, path to the `.dic`), the first found
/// for each code.
fn hunspell_dictionaries() -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for dir in dictionary_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "dic") || !path.with_extension("aff").is_file() {
                continue;
            }
            let Some(code) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            // hyph_*, th_* and the like are not spelling dictionaries.
            if code.starts_with("hyph") || code.starts_with("th_") || code.contains("med") {
                continue;
            }
            if !out.iter().any(|(c, _)| c == code) {
                out.push((code.to_string(), path));
            }
        }
    }
    out
}

/// A readable name for a dictionary code such as `de_DE` or `pt_BR`.
fn language_name(code: &str) -> String {
    let mut parts = code.splitn(2, ['_', '-']);
    let lang = parts.next().unwrap_or_default();
    let region = parts.next();
    let name = match lang {
        "af" => "Afrikaans",
        "ar" => "Arabic",
        "bg" => "Bulgarian",
        "bn" => "Bengali",
        "ca" => "Catalan",
        "cs" => "Czech",
        "cy" => "Welsh",
        "da" => "Danish",
        "de" => "German",
        "el" => "Greek",
        "eo" => "Esperanto",
        "es" => "Spanish",
        "et" => "Estonian",
        "eu" => "Basque",
        "fa" => "Persian",
        "fi" => "Finnish",
        "fr" => "French",
        "ga" => "Irish",
        "gl" => "Galician",
        "gu" => "Gujarati",
        "he" => "Hebrew",
        "hi" => "Hindi",
        "hr" => "Croatian",
        "hu" => "Hungarian",
        "hy" => "Armenian",
        "id" => "Indonesian",
        "is" => "Icelandic",
        "it" => "Italian",
        "ka" => "Georgian",
        "kk" => "Kazakh",
        "ko" => "Korean",
        "lt" => "Lithuanian",
        "lv" => "Latvian",
        "mk" => "Macedonian",
        "ml" => "Malayalam",
        "mr" => "Marathi",
        "nb" => "Norwegian Bokmål",
        "ne" => "Nepali",
        "nl" => "Dutch",
        "nn" => "Norwegian Nynorsk",
        "pa" => "Punjabi",
        "pl" => "Polish",
        "pt" => "Portuguese",
        "ro" => "Romanian",
        "ru" => "Russian",
        "sk" => "Slovak",
        "sl" => "Slovenian",
        "sq" => "Albanian",
        "sr" => "Serbian",
        "sv" => "Swedish",
        "sw" => "Swahili",
        "ta" => "Tamil",
        "te" => "Telugu",
        "th" => "Thai",
        "tr" => "Turkish",
        "uk" => "Ukrainian",
        "ur" => "Urdu",
        "vi" => "Vietnamese",
        _ => return code.to_string(),
    };
    let region = region.map(|r| match r.to_ascii_uppercase().as_str() {
        "AR" => "Argentina", "AT" => "Austria", "AU" => "Australia", "BE" => "Belgium",
        "BR" => "Brazil", "CA" => "Canada", "CH" => "Switzerland", "CL" => "Chile",
        "CO" => "Colombia", "DE" => "Germany", "DK" => "Denmark", "ES" => "Spain",
        "FR" => "France", "GB" => "United Kingdom", "IE" => "Ireland", "IN" => "India",
        "IT" => "Italy", "LI" => "Liechtenstein", "LU" => "Luxembourg", "MX" => "Mexico",
        "NL" => "Netherlands", "NO" => "Norway", "NZ" => "New Zealand", "PE" => "Peru",
        "PT" => "Portugal", "RU" => "Russia", "SE" => "Sweden", "UA" => "Ukraine",
        "US" => "United States", "VE" => "Venezuela", "ZA" => "South Africa",
        _ => r,
    });
    match region {
        Some(region) => format!("{name} ({region})"),
        None => name.to_string(),
    }
}

// ------------------------------------------------------------------ engine

enum Engine {
    Harper { linter: LintGroup, dictionary: Arc<FstDictionary> },
    Hunspell(spellbook::Dictionary),
    /// The dictionary could not be read; nothing is flagged.
    Missing,
}

/// The loaded engine and the language it was loaded for. Loading Harper
/// takes about half a second, so it is kept between checks; a `Mutex`
/// because checks run on the background executor.
static ENGINE: Mutex<Option<(String, Engine)>> = Mutex::new(None);

fn load(language: &str) -> Engine {
    if let Some((_, _, dialect)) = ENGLISH.iter().find(|(code, _, _)| *code == language) {
        let dictionary = FstDictionary::curated();
        let linter = LintGroup::new_curated(dictionary.clone(), *dialect);
        return Engine::Harper { linter, dictionary };
    }
    let Some((_, dic)) = hunspell_dictionaries().into_iter().find(|(code, _)| code == language) else {
        return Engine::Missing;
    };
    let read = |path: PathBuf| std::fs::read(path).map(|bytes| decode(&bytes));
    match (read(dic.with_extension("aff")), read(dic)) {
        (Ok(aff), Ok(dic)) => spellbook::Dictionary::new(&aff, &dic).map(Engine::Hunspell).unwrap_or(Engine::Missing),
        _ => Engine::Missing,
    }
}

/// Hunspell files name their encoding in the `.aff`'s `SET` line; older
/// ones are in ISO 8859-1 and similar. spellbook reads UTF-8, so anything
/// else is widened byte for byte (exact for Latin-1, close for the rest).
fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|b| *b as char).collect(),
    }
}

/// Load the engine for `language` ahead of the first check, so the first
/// underline doesn't wait for it. Blocking; call it off the main thread.
pub fn warm(language: &str) {
    let mut engine = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if engine.as_ref().is_none_or(|(loaded, _)| loaded != language) {
        *engine = Some((language.to_string(), load(language)));
    }
}

/// What is wrong with `text`. Problems overlapping `skip` (code, links,
/// formulas and other source that isn't prose) are left out. The personal
/// dictionary is not consulted here, so a word added to it or taken out
/// shows without checking again (see [`dictionary::contains`]). Blocking;
/// call it off the main thread.
pub fn check(options: &Options, text: &str, skip: &[Range<usize>]) -> Vec<Issue> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let mut guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_none_or(|(loaded, _)| *loaded != options.language) {
        *guard = Some((options.language.clone(), load(&options.language)));
    }
    let Some((_, engine)) = guard.as_mut() else { return Vec::new() };
    let mut issues = match engine {
        Engine::Harper { linter, dictionary } => harper_issues(linter, dictionary, options.grammar, text),
        Engine::Hunspell(dictionary) => hunspell_issues(dictionary, text),
        Engine::Missing => Vec::new(),
    };
    drop(guard);
    issues.retain(|issue| !skip.iter().any(|s| s.start < issue.range.end && issue.range.start < s.end));
    issues
}

/// Spelling suggestions for one word, for a language without built-in
/// ones (Hunspell's take a few milliseconds a word).
pub fn suggest(language: &str, word: &str) -> Vec<Fix> {
    let mut guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((loaded, Engine::Hunspell(dictionary))) = guard.as_mut() else { return Vec::new() };
    if loaded != language {
        return Vec::new();
    }
    let mut out = Vec::new();
    dictionary.suggest(word, &mut out);
    out.into_iter()
        .take(6)
        .map(|word| Fix { label: word.clone(), replacement: word })
        .collect()
}

fn category(kind: LintKind) -> &'static str {
    match kind {
        LintKind::Spelling => "Spelling",
        LintKind::Typo => "Typo",
        LintKind::Agreement | LintKind::Grammar | LintKind::BoundaryError => "Grammar",
        LintKind::Capitalization => "Capitalization",
        LintKind::Punctuation | LintKind::Formatting => "Punctuation",
        LintKind::Eggcorn | LintKind::Malapropism | LintKind::WordChoice => "Word choice",
        LintKind::Redundancy | LintKind::Repetition => "Repetition",
        LintKind::Readability | LintKind::Enhancement | LintKind::Style => "Style",
        LintKind::Regionalism | LintKind::Nonstandard | LintKind::Usage => "Usage",
        _ => "Grammar",
    }
}

fn harper_issues(linter: &mut LintGroup, dictionary: &Arc<FstDictionary>, grammar: bool, text: &str) -> Vec<Issue> {
    let document = Document::new(text, &PlainEnglish, dictionary.as_ref());
    let mut lints = linter.lint(&document);
    if !grammar {
        lints.retain(|lint| lint.lint_kind == LintKind::Spelling);
    }
    // Harper's rules can flag the same words twice ("teh" is a misspelling
    // and a typo for "the"); a misspelling wins, then the higher priority.
    lints.sort_by_key(|lint| (lint.lint_kind != LintKind::Spelling, lint.priority, lint.span.start));

    // Harper counts in chars; the editor in UTF-8 bytes.
    let mut byte_at: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    byte_at.push(text.len());
    let chars: Vec<char> = text.chars().collect();

    let mut taken: Vec<Range<usize>> = Vec::new();
    let mut out = Vec::new();
    for lint in lints {
        let (start, end) = (lint.span.start.min(chars.len()), lint.span.end.min(chars.len()));
        if start >= end {
            continue;
        }
        let range = byte_at[start]..byte_at[end];
        if taken.iter().any(|t| t.start < range.end && range.start < t.end) {
            continue;
        }
        taken.push(range.clone());
        let flagged: String = chars[start..end].iter().collect();
        let mut fixes: Vec<Fix> = Vec::new();
        for suggestion in &lint.suggestions {
            let (label, replacement) = match suggestion {
                Suggestion::ReplaceWith(with) => {
                    let with: String = with.iter().collect();
                    (with.trim().to_string(), with)
                }
                Suggestion::InsertAfter(add) => {
                    let joined = format!("{flagged}{}", add.iter().collect::<String>());
                    (joined.trim().to_string(), joined)
                }
                Suggestion::Remove => (format!("Remove “{}”", flagged.trim()), String::new()),
            };
            if label.is_empty() && !replacement.is_empty() {
                continue;
            }
            if !fixes.iter().any(|f| f.replacement == replacement) && replacement != flagged {
                fixes.push(Fix { label, replacement });
            }
        }
        fixes.truncate(6);
        out.push(Issue {
            range,
            kind: if lint.lint_kind == LintKind::Spelling { IssueKind::Spelling } else { IssueKind::Grammar },
            category: category(lint.lint_kind),
            message: if lint.lint_kind == LintKind::Spelling {
                format!("“{}” may be misspelled.", flagged.trim())
            } else {
                plain_message(&lint.message)
            },
            fixes,
        });
    }
    out.sort_by_key(|issue| issue.range.start);
    out
}

/// Harper writes its messages in Markdown; the menu shows plain text.
fn plain_message(message: &str) -> String {
    message.replace('`', "“").replace("**", "")
        // Backticks come in pairs; close every second quote.
        .split('“')
        .enumerate()
        .map(|(ix, part)| if ix == 0 { part.to_string() } else if ix % 2 == 1 { format!("“{part}") } else { format!("”{part}") })
        .collect()
}

/// Words that aren't in a Hunspell dictionary. Numbers, words with digits,
/// ALL-CAPS acronyms and camelCase names are left alone, as in LibreOffice.
fn hunspell_issues(dictionary: &spellbook::Dictionary, text: &str) -> Vec<Issue> {
    let mut out = Vec::new();
    for range in words(text) {
        let word = &text[range.clone()];
        let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
        if letters.len() < 2
            || word.chars().any(|c| c.is_numeric())
            || letters.iter().all(|c| c.is_uppercase())
            || letters.iter().skip(1).any(|c| c.is_uppercase())
        {
            continue;
        }
        if dictionary.check(word) {
            continue;
        }
        out.push(Issue {
            range,
            kind: IssueKind::Spelling,
            category: "Spelling",
            message: format!("“{word}” isn't in the dictionary."),
            fixes: Vec::new(),
        });
    }
    out
}

/// Byte ranges of the words in `text`: runs of letters and marks, with
/// apostrophes inside a word (don't, l'homme) kept.
pub fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let letter = c.is_alphabetic() || c.is_numeric() || is_mark(c);
        let joiner = matches!(c, '\'' | '’')
            && start.is_some()
            && chars.peek().is_some_and(|(_, next)| next.is_alphabetic());
        match (letter || joiner, start) {
            (true, None) => start = Some(at),
            (false, Some(s)) => {
                out.push(s..at);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push(s..text.len());
    }
    out
}

fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x0900..=0x0DFF | 0x1AB0..=0x1AFF | 0x20D0..=0x20FF)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn english() -> Options {
        Options { language: "en-US".into(), grammar: true }
    }

    #[test]
    fn misspellings_are_flagged_with_fixes() {
        let text = "This is a tset of the speling checker.";
        let issues = check(&english(), text, &[]);
        let words: Vec<&str> = issues.iter().map(|i| &text[i.range.clone()]).collect();
        assert!(words.contains(&"tset"), "{issues:?}");
        assert!(words.contains(&"speling"), "{issues:?}");
        let speling = issues.iter().find(|i| &text[i.range.clone()] == "speling").unwrap();
        assert_eq!(speling.kind, IssueKind::Spelling);
        assert_eq!(speling.fixes[0].replacement, "spelling");
    }

    #[test]
    fn grammar_is_flagged_and_can_be_turned_off() {
        let text = "This is an test.";
        let issues = check(&english(), text, &[]);
        assert!(issues.iter().any(|i| i.kind == IssueKind::Grammar && &text[i.range.clone()] == "an"), "{issues:?}");
        let spelling_only = Options { grammar: false, ..english() };
        assert!(check(&spelling_only, text, &[]).is_empty());
    }

    #[test]
    fn ranges_are_bytes_and_skipped_ranges_stay_quiet() {
        let text = "Café crème: the wrod is here.";
        let issues = check(&english(), text, &[]);
        let wrod = issues.iter().find(|i| &text[i.range.clone()] == "wrod").expect("wrod flagged");
        let start = wrod.range.start;
        assert!(check(&english(), text, &[start..start + 4]).iter().all(|i| i.range.start != start));
    }

    #[test]
    fn words_split_on_punctuation_and_keep_apostrophes() {
        let text = "don't stop—l’homme, 42 ok";
        let got: Vec<&str> = words(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(got, ["don't", "stop", "l’homme", "42", "ok"]);
    }

    #[test]
    fn language_codes_resolve() {
        assert_eq!(resolve_language("en_GB"), "en-GB");
        assert_eq!(resolve_language("en_NZ"), "en-US");
        assert_eq!(resolve_language("C"), "en-US");
    }

    #[test]
    fn other_languages_use_system_dictionaries() {
        // Only where the system has the German dictionary (hunspell-de).
        if !languages().iter().any(|l| l.code == "de_DE") {
            return;
        }
        let options = Options { language: "de_DE".into(), grammar: true };
        let text = "Das Haus ist schoen und groß.";
        let issues = check(&options, text, &[]);
        assert_eq!(issues.iter().map(|i| &text[i.range.clone()]).collect::<Vec<_>>(), ["schoen"]);
        assert!(suggest("de_DE", "schoen").iter().any(|f| f.replacement == "schön"));
        assert_eq!(language_name("de_DE"), "German (Germany)");
    }

    #[test]
    fn plain_messages_drop_markdown() {
        assert_eq!(plain_message("Did you mean `the`?"), "Did you mean “the”?");
    }
}
