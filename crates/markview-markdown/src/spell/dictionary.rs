//! markview: the personal dictionary, the words the reader told markview
//! are spelled right. Kept as plain text, one word per line, in
//! `~/.config/markview/dictionary.txt`, so it can be edited by hand or
//! copied to another computer.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

/// The words, lower-cased, and whether they were read from the file yet.
static WORDS: Mutex<Option<BTreeSet<String>>> = Mutex::new(None);

fn file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("markview").join("dictionary.txt"))
}

fn words() -> MutexGuard<'static, Option<BTreeSet<String>>> {
    let mut guard = WORDS.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        let read = file().and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_default();
        *guard = Some(read.lines().map(normalize).filter(|w| !w.is_empty()).collect());
    }
    guard
}

/// Words are compared without case and without the apostrophe's shape, so
/// "Markview" and "markview", "don’t" and "don't" are the same word.
fn normalize(word: &str) -> String {
    word.trim().replace('’', "'").to_lowercase()
}

fn save(words: &BTreeSet<String>) {
    let Some(path) = file() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut text = words.iter().cloned().collect::<Vec<_>>().join("\n");
    text.push('\n');
    let _ = std::fs::write(path, text);
}

/// Whether `word` is in the personal dictionary.
pub fn contains(word: &str) -> bool {
    let word = normalize(word);
    words().as_ref().is_some_and(|set| set.contains(&word))
}

/// Add a word; `false` if it was there already.
pub fn add(word: &str) -> bool {
    let word = normalize(word);
    if word.is_empty() {
        return false;
    }
    let mut guard = words();
    let set = guard.get_or_insert_with(BTreeSet::new);
    let added = set.insert(word);
    if added {
        save(set);
    }
    added
}

/// Take a word out; `false` if it wasn't there.
pub fn remove(word: &str) -> bool {
    let word = normalize(word);
    let mut guard = words();
    let set = guard.get_or_insert_with(BTreeSet::new);
    let removed = set.remove(&word);
    if removed {
        save(set);
    }
    removed
}

/// Every word, in alphabetical order.
pub fn all() -> Vec<String> {
    words().as_ref().map(|set| set.iter().cloned().collect()).unwrap_or_default()
}

/// Empty the dictionary.
pub fn clear() {
    let mut guard = words();
    let set = guard.get_or_insert_with(BTreeSet::new);
    set.clear();
    save(set);
}
