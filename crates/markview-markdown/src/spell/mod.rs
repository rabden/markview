//! markview: spelling and grammar, checked on this computer.
//!
//! English goes through a lightweight local neural checker (ELECTRA-small GEC
//! INT8 ONNX via `ort` + compact SymSpell suggestion dictionary), keeping
//! worker RSS well under 80 MiB while catching both misspellings and
//! contextual grammar errors. Other languages use the system's Hunspell
//! dictionaries (the ones LibreOffice and Firefox use), read by spellbook
//! (MPL-2.0).
//!
//! Nothing here touches GPUI: [`check`] takes a block's text and returns
//! what is wrong with it, and is meant to run off the main thread. The
//! editor side is `editor::spell`.

pub mod dictionary;
mod apex;
mod bpe;
mod neural;
mod symspell;
mod wordpiece;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{self, BufRead as _, Write as _};
use std::ops::Range;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The language used when the settings name none and the system's own
/// isn't one markview can check.
pub const DEFAULT_LANGUAGE: &str = "en-US";

/// What should be checked, as Settings asks.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum IssueKind {
    Spelling,
    Grammar,
}

/// One edit that would fix a problem.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fix {
    /// What the menu shows.
    pub label: String,
    /// What replaces the flagged text.
    pub replacement: String,
}

/// A problem in a block's text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    /// UTF-8 byte range in the text that was checked.
    pub range: Range<usize>,
    pub kind: IssueKind,
    /// A short name for the problem's kind ("Spelling", "Grammar", ...).
    pub category: String,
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

const ENGLISH: [(&str, &str); 5] = [
    ("en-US", "English (United States)"),
    ("en-GB", "English (United Kingdom)"),
    ("en-CA", "English (Canada)"),
    ("en-AU", "English (Australia)"),
    ("en-IN", "English (India)"),
];

/// Every language that can be checked here: English (neural), then each
/// Hunspell dictionary installed on the system that isn't English.
pub fn languages() -> Vec<Language> {
    static CACHED: OnceLock<Vec<Language>> = OnceLock::new();
    CACHED
        .get_or_init(|| {
            let mut out: Vec<Language> = ENGLISH
                .iter()
                .map(|(code, name)| Language {
                    code: code.to_string(),
                    name: name.to_string(),
                    grammar: true,
                })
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
        })
        .clone()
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
    if let Some((code, _)) = ENGLISH.iter().find(|(c, _)| c.eq_ignore_ascii_case(&dashed)) {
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
    Apex(Box<apex::NeuroEditApexEngine>),
    Neural(Box<neural::NeuralEngine>),
    Hunspell(spellbook::Dictionary),
    /// The model or dictionary could not be read; nothing is flagged.
    Missing,
}

static ENGINE: Mutex<Option<(String, Engine)>> = Mutex::new(None);

fn load(language: &str) -> Engine {
    if ENGLISH.iter().any(|(code, _)| *code == language) {
        if let Some(engine) = apex::NeuroEditApexEngine::load() {
            return Engine::Apex(Box::new(engine));
        }
        if let Some(engine) = neural::NeuralEngine::load() {
            return Engine::Neural(Box::new(engine));
        }
        // Fallback to system Hunspell English dictionary if neural model files aren't installed.
        let underscored = language.replace('-', "_");
        if let Some((_, dic)) = hunspell_dictionaries()
            .into_iter()
            .find(|(code, _)| code.eq_ignore_ascii_case(&underscored) || code.starts_with("en"))
        {
            let read = |path: PathBuf| std::fs::read(path).map(|bytes| decode(&bytes));
            if let (Ok(aff), Ok(dic)) = (read(dic.with_extension("aff")), read(dic)) {
                if let Ok(dict) = spellbook::Dictionary::new(&aff, &dic) {
                    return Engine::Hunspell(dict);
                }
            }
        }
        return Engine::Missing;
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

fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|b| *b as char).collect(),
    }
}

#[derive(Serialize, Deserialize)]
enum WorkerRequest {
    Check { options: Options, text: String, skip: Vec<Range<usize>> },
    Suggest { language: String, word: String },
    Shutdown,
}

#[derive(Serialize, Deserialize)]
enum WorkerResponse {
    Issues(Vec<Issue>),
    Fixes(Vec<Fix>),
}

struct WorkerClient {
    child: Child,
    stdin: ChildStdin,
    stdout: io::BufReader<ChildStdout>,
}

impl WorkerClient {
    fn spawn() -> io::Result<Self> {
        let exe = std::env::current_exe()?;
        let mut child = Command::new(exe)
            .arg("--spell-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "missing worker stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "missing worker stdout"))?;
        Ok(Self { child, stdin, stdout: io::BufReader::new(stdout) })
    }

    fn request(&mut self, req: &WorkerRequest) -> io::Result<WorkerResponse> {
        serde_json::to_writer(&mut self.stdin, req)?;
        self.stdin.write_all(b"\n")?;
        self.stdin.flush()?;
        loop {
            let mut line = String::new();
            let n = self.stdout.read_line(&mut line)?;
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "spell worker exited"));
            }
            if !line.starts_with('{') {
                // Skip any stray stdout output from native libraries so IPC never desyncs.
                continue;
            }
            return serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e));
        }
    }

    fn shutdown(mut self) {
        let _ = serde_json::to_writer(&mut self.stdin, &WorkerRequest::Shutdown);
        let _ = self.stdin.write_all(b"\n");
        let _ = self.stdin.flush();
        drop(self.stdin);
        let deadline = Instant::now() + Duration::from_millis(200);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Parent-side handle to the lazily spawned `--spell-worker` subprocess.
static WORKER: Mutex<Option<WorkerClient>> = Mutex::new(None);

fn call_worker(req: &WorkerRequest) -> Option<WorkerResponse> {
    let mut guard = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..2 {
        if guard.is_none() {
            *guard = Some(WorkerClient::spawn().ok()?);
        }
        let Some(client) = guard.as_mut() else { continue };
        match client.request(req) {
            Ok(resp) => return Some(resp),
            Err(_) => {
                if let Some(dead) = guard.take() {
                    dead.shutdown();
                }
            }
        }
    }
    None
}

/// Run the out-of-process spellcheck worker reading newline-delimited JSON
/// requests from stdin and writing responses to stdout.
pub fn run_worker() {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn prctl(option: i32, ...) -> i32;
        }
        const PR_SET_PDEATHSIG: i32 = 1;
        const SIGTERM: i32 = 15;
        // SAFETY: valid prctl call requesting SIGTERM if the parent dies.
        unsafe {
            let _ = prctl(PR_SET_PDEATHSIG, SIGTERM, 0, 0, 0);
        }
    }

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<WorkerRequest>(&line) else { continue };
        let resp = match req {
            WorkerRequest::Check { options, text, skip } => {
                WorkerResponse::Issues(check_local(&options, &text, &skip))
            }
            WorkerRequest::Suggest { language, word } => {
                WorkerResponse::Fixes(suggest_local(&language, &word))
            }
            WorkerRequest::Shutdown => break,
        };
        if serde_json::to_writer(&mut out, &resp).is_err()
            || out.write_all(b"\n").is_err()
            || out.flush().is_err()
        {
            break;
        }
    }
}

/// No-op: the out-of-process worker loads strictly on demand in Edit mode.
pub fn warm(_language: &str) {}

/// Stop the `--spell-worker` subprocess (if running), reap it cleanly, and
/// return freed heap pages to the OS on Linux. Safe to call when unloaded.
pub fn unload() {
    let mut guard = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let worker = guard.take();
    drop(guard);
    let mut unloaded = false;
    if let Some(worker) = worker {
        worker.shutdown();
        unloaded = true;
    }
    #[cfg(test)]
    {
        let mut engine_guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
        if engine_guard.take().is_some() {
            unloaded = true;
        }
    }
    if unloaded {
        crate::trim_heap();
    }
}

/// Required filenames inside an installed `neuroedit-apex` model directory.
pub const APEX_REQUIRED_FILES: &[&str] = &[
    "neuroedit_apex.onnx",
    "neuroedit_apex.onnx.data",
    "tokenizer.json",
    "config.json",
    "verb-form-vocab.txt",
    "en_freq_82k.txt",
];

/// Optional files that enhance ranking when present in `neuroedit-apex`.
pub const APEX_OPTIONAL_FILES: &[&str] = &["en_bigram_243k.txt"];

/// User-writable directory where optional AI grammar model packs are installed
/// (e.g. `~/.local/share/markview/models/neuroedit-apex`).
pub fn apex_install_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("markview").join("models").join("neuroedit-apex"))
}

/// Active directory containing a complete `NeuroEdit-Apex v3` model pack, if any.
pub fn apex_model_dir() -> Option<PathBuf> {
    apex::find_apex_model_dir()
}

/// Whether `NeuroEdit-Apex v3` is currently installed and ready for use.
pub fn is_apex_installed() -> bool {
    apex::find_apex_model_dir().is_some()
}

/// Whether the installed `NeuroEdit-Apex v3` model lives in the user's writable
/// data folder and can be removed from Settings to reclaim disk space.
pub fn is_apex_removable() -> bool {
    match (apex::find_apex_model_dir(), apex_install_dir()) {
        (Some(active), Some(user_dir)) => active == user_dir,
        _ => false,
    }
}

/// Total disk footprint in bytes of the installed `NeuroEdit-Apex v3` model pack.
pub fn apex_installed_bytes() -> u64 {
    let Some(dir) = apex::find_apex_model_dir() else { return 0 };
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// Unload the spell worker (releasing mmap handles) and delete the user-installed
/// `NeuroEdit-Apex v3` model pack.
pub fn remove_apex_model() -> io::Result<()> {
    unload();
    let Some(dir) = apex_install_dir() else {
        return Ok(());
    };
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

fn check_local(options: &Options, text: &str, skip: &[Range<usize>]) -> Vec<Issue> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let mut guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_none_or(|(loaded, _)| *loaded != options.language) {
        *guard = None;
        *guard = Some((options.language.clone(), load(&options.language)));
    }
    let Some((_, engine)) = guard.as_mut() else { return Vec::new() };
    let mut issues = match engine {
        Engine::Apex(apex) => apex.check(options.grammar, text),
        Engine::Neural(neural) => neural.check(options.grammar, text),
        Engine::Hunspell(dictionary) => hunspell_issues(dictionary, text),
        Engine::Missing => Vec::new(),
    };
    drop(guard);
    issues.retain(|issue| !skip.iter().any(|s| s.start < issue.range.end && issue.range.start < s.end));
    issues
}

fn suggest_local(language: &str, word: &str) -> Vec<Fix> {
    let mut guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((loaded, engine)) = guard.as_mut() else { return Vec::new() };
    if loaded != language {
        return Vec::new();
    }
    match engine {
        Engine::Apex(apex) => apex.suggest(word),
        Engine::Neural(neural) => neural.suggest(word),
        Engine::Hunspell(dictionary) => {
            let mut out = Vec::new();
            dictionary.suggest(word, &mut out);
            out.into_iter()
                .take(6)
                .map(|word| Fix { label: word.clone(), replacement: word })
                .collect()
        }
        Engine::Missing => Vec::new(),
    }
}

/// What is wrong with `text`. Problems overlapping `skip` (code, links,
/// formulas and other source that isn't prose) are left out.
pub fn check(options: &Options, text: &str, skip: &[Range<usize>]) -> Vec<Issue> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    #[cfg(test)]
    {
        return check_local(options, text, skip);
    }
    #[cfg(not(test))]
    {
        let req = WorkerRequest::Check {
            options: options.clone(),
            text: text.to_string(),
            skip: skip.to_vec(),
        };
        match call_worker(&req) {
            Some(WorkerResponse::Issues(issues)) => issues,
            _ => Vec::new(),
        }
    }
}

/// Spelling suggestions for one word.
pub fn suggest(language: &str, word: &str) -> Vec<Fix> {
    #[cfg(test)]
    {
        return suggest_local(language, word);
    }
    #[cfg(not(test))]
    {
        let req = WorkerRequest::Suggest {
            language: language.to_string(),
            word: word.to_string(),
        };
        match call_worker(&req) {
            Some(WorkerResponse::Fixes(fixes)) => fixes,
            _ => Vec::new(),
        }
    }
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
            category: "Spelling".to_string(),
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
        let fixes = if speling.fixes.is_empty() {
            suggest("en-US", "speling")
        } else {
            speling.fixes.clone()
        };
        assert!(fixes.iter().any(|f| f.replacement == "spelling"), "{fixes:?}");
    }

    #[test]
    fn grammar_is_flagged_and_can_be_turned_off() {
        if !is_apex_installed() {
            return;
        }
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
    fn apex_v3_fixes_homophones_grammar_and_preserves_clean_tech() {
        if !is_apex_installed() {
            return;
        }
        let opts = english();

        let s0 = "This is a tset of the editor.";
        let i0 = check(&opts, s0, &[]);
        println!("s0 issues: {i0:?}");
        assert!(i0.iter().any(|i| &s0[i.range.clone()] == "tset"), "tset should be flagged: {i0:?}");

        let s1 = "Your going to love this book when you read it.";
        let i1 = check(&opts, s1, &[]);
        println!("s1 issues: {i1:?}");
        assert!(i1.iter().any(|i| i.fixes.iter().any(|f| f.replacement == "You're")), "{i1:?}");

        let s2 = "The new policy will have a huge affect on our budget.";
        let i2 = check(&opts, s2, &[]);
        println!("s2 issues: {i2:?}");
        assert!(i2.iter().any(|i| i.fixes.iter().any(|f| f.replacement == "effect")), "{i2:?}");

        let s3 = "He is much more taller than his younger brother.";
        let i3 = check(&opts, s3, &[]);
        println!("s3 issues: {i3:?}");
        assert!(i3.iter().any(|i| i.fixes.iter().any(|f| f.replacement.is_empty())), "{i3:?}");

        let s4 = "If I would have known earlier, I would help you.";
        let i4 = check(&opts, s4, &[]);
        println!("s4 issues: {i4:?}");
        assert!(i4.iter().any(|i| i.fixes.iter().any(|f| f.replacement.contains("had"))), "{i4:?}");

        let s5 = "Their going to bring they're dog to there friend's house.";
        let i5 = check(&opts, s5, &[]);
        println!("s5 issues: {i5:?}");
        assert!(i5.iter().any(|i| i.fixes.iter().any(|f| f.replacement == "They're")), "{i5:?}");

        let clean = "Kubernetes pods automatically restart when their liveness probe fails.";
        let ic = check(&opts, clean, &[]);
        println!("clean issues: {ic:?}");
        assert!(ic.is_empty(), "clean technical sentence must have 0 issues: {ic:?}");
    }
}
