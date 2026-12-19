//! New files that are not saved to disk yet. markview keeps each one in its
//! own data folder (`~/.local/share/markview/drafts/<id>.md`) and writes it
//! as it changes, so the work survives switching documents, closing the
//! window and quitting. Saving the draft as a file removes it from here.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Draft {
    pub id: String,
    pub text: String,
    pub modified: SystemTime,
}

impl Draft {
    /// What the draft is called in lists: its first line of text.
    pub fn title(&self) -> String {
        title(&self.text)
    }
}

fn dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("markview").join("drafts"))
}

/// A fresh draft id, unique within this run and across runs.
pub fn new_id() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    format!("{millis}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Keep a draft's text. A draft with nothing in it is not kept. An error
/// means the draft is NOT kept, and closing would lose it.
pub fn save(id: &str, text: &str) -> io::Result<()> {
    let dir = dir().ok_or_else(|| io::Error::other("no data folder"))?;
    save_in(&dir, id, text)
}

pub fn load(id: &str) -> Option<String> {
    load_in(&dir()?, id)
}

pub fn remove(id: &str) {
    if let Some(dir) = dir() {
        remove_in(&dir, id);
    }
}

/// Every kept draft, the most recently changed first.
pub fn list() -> Vec<Draft> {
    dir().map(|dir| list_in(&dir)).unwrap_or_default()
}

fn path_in(dir: &Path, id: &str) -> Option<PathBuf> {
    // Ids are ours, but never let one reach outside the folder.
    let safe = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    safe.then(|| dir.join(format!("{id}.md")))
}

fn save_in(dir: &Path, id: &str, text: &str) -> io::Result<()> {
    let path = path_in(dir, id).ok_or_else(|| io::Error::other("not a draft id"))?;
    if text.trim().is_empty() {
        return match std::fs::remove_file(&path) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(dir)?;
    // Never half a draft, whatever happens mid-write.
    crate::fsio::write_atomic(&path, text.as_bytes())
}

fn load_in(dir: &Path, id: &str) -> Option<String> {
    std::fs::read_to_string(path_in(dir, id)?).ok()
}

fn remove_in(dir: &Path, id: &str) {
    if let Some(path) = path_in(dir, id) {
        _ = std::fs::remove_file(path);
    }
}

fn list_in(dir: &Path) -> Vec<Draft> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut drafts: Vec<Draft> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()? != "md" {
                return None;
            }
            let id = path.file_stem()?.to_str()?.to_string();
            path_in(dir, &id)?;
            let text = std::fs::read_to_string(&path).ok()?;
            let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
            Some(Draft { id, text, modified })
        })
        .collect();
    drafts.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.id.cmp(&a.id)));
    drafts
}

/// What a draft is called: its first heading, or its first line of text
/// when it has none, without the Markdown markers.
pub fn title(text: &str) -> String {
    let mut fenced = false;
    let heading = text.lines().find(|line| {
        let line = line.trim_start();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
        }
        !fenced && line.starts_with('#') && {
            let rest = line.trim_start_matches('#');
            rest.starts_with(' ') && !rest.trim().is_empty() && line.len() - rest.len() <= 6
        }
    });
    let line = heading.into_iter().chain(text.lines()).map(clean).find(|line| !line.is_empty()).unwrap_or_default();
    if line.is_empty() {
        return "Untitled".into();
    }
    let mut out: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        out.push('…');
    }
    out
}

/// A line without its block markers and emphasis.
fn clean(line: &str) -> String {
    let line = line.trim().trim_start_matches(['#', '>', '-', '*', '+', ' ']).trim();
    line.replace(['*', '_', '`'], "").trim().to_string()
}

/// A file name for saving a draft: its title, made safe for a file system.
pub fn file_name(text: &str) -> String {
    let title = title(text);
    let stem: String = title
        .trim_end_matches('…')
        .chars()
        .map(|c| if c == '/' || c == '\\' || c.is_control() { '-' } else { c })
        .collect();
    let stem = stem.trim().trim_matches('.');
    if stem.is_empty() { "Untitled.md".into() } else { format!("{stem}.md") }
}

/// "just now", "5 min ago", "3 h ago", "2 days ago".
pub fn ago(when: SystemTime) -> String {
    let secs = SystemTime::now().duration_since(when).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86400 => format!("{} h ago", secs / 3600),
        86400..172800 => "yesterday".into(),
        _ => format!("{} days ago", secs / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("markview-drafts-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn drafts_round_trip_and_list_newest_first() {
        let dir = temp_dir("round-trip");
        _ = save_in(&dir, "1-1-0", "# First\n\nbody");
        std::thread::sleep(std::time::Duration::from_millis(20));
        _ = save_in(&dir, "2-1-0", "Second");
        assert_eq!(load_in(&dir, "1-1-0").as_deref(), Some("# First\n\nbody"));
        let ids: Vec<_> = list_in(&dir).into_iter().map(|d| d.id).collect();
        assert_eq!(ids, ["2-1-0", "1-1-0"]);
        // Changes overwrite in place.
        _ = save_in(&dir, "1-1-0", "# First, again");
        assert_eq!(load_in(&dir, "1-1-0").as_deref(), Some("# First, again"));
        assert_eq!(list_in(&dir).len(), 2);
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_emptied_draft_is_not_kept() {
        let dir = temp_dir("empty");
        _ = save_in(&dir, "1-1-0", "text");
        _ = save_in(&dir, "1-1-0", "  \n");
        assert!(list_in(&dir).is_empty());
        _ = save_in(&dir, "2-1-0", "");
        assert!(list_in(&dir).is_empty());
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removed_drafts_are_gone_and_ids_stay_inside_the_folder() {
        let dir = temp_dir("remove");
        _ = save_in(&dir, "1-1-0", "text");
        remove_in(&dir, "1-1-0");
        assert!(list_in(&dir).is_empty());
        _ = save_in(&dir, "../escape", "text");
        assert!(!dir.parent().unwrap().join("escape.md").exists());
        assert!(load_in(&dir, "../escape").is_none());
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ids_are_unique() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
        assert!(path_in(Path::new("/tmp"), &a).is_some());
    }

    #[test]
    fn titles_and_file_names_come_from_the_first_line() {
        assert_eq!(title("\n\n## Trip **plan**\nmore"), "Trip plan");
        assert_eq!(title("Some notes first\n\n# The *heading*\n"), "The heading");
        assert_eq!(title("```\n# in code\n```\n# Real one"), "Real one");
        assert_eq!(title("#hashtag line"), "hashtag line");
        assert_eq!(title("- [ ] milk"), "[ ] milk");
        assert_eq!(title("   "), "Untitled");
        assert_eq!(file_name("# a/b notes"), "a-b notes.md");
        assert_eq!(file_name(""), "Untitled.md");
        assert_eq!(title(&"x".repeat(80)).chars().count(), 61);
    }
}
