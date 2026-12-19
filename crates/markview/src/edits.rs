//! A file's unsaved edits, kept by markview the way a draft is: switching
//! to another file or closing the window never asks to save. The file on
//! disk stays as it was until Save; markview writes the edits to its own
//! data folder (`~/.local/share/markview/edits/`) and puts them back the
//! next time the file opens.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Kept {
    /// The file the edits belong to.
    pub path: PathBuf,
    /// The file's text the edits were made on, to tell whether it changed
    /// on disk since.
    pub base: String,
    /// The edited text.
    pub text: String,
}

fn dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("markview").join("edits"))
}

/// Keep `text` as `path`'s unsaved edits, made on `base`. Text equal to the
/// base is no edit, and drops what was kept. An error means the edits are
/// NOT kept, and closing would lose them.
pub fn keep(path: &Path, base: &str, text: &str) -> io::Result<()> {
    let dir = dir().ok_or_else(|| io::Error::other("no data folder"))?;
    keep_in(&dir, path, base, text)
}

/// The edits kept for `path`, if any.
pub fn load(path: &Path) -> Option<Kept> {
    load_in(&dir()?, path)
}

/// Forget `path`'s edits, after a save or a discard.
pub fn forget(path: &Path) {
    if let Some(dir) = dir() {
        _ = std::fs::remove_file(entry(&dir, path));
    }
}

pub fn has(path: &Path) -> bool {
    dir().is_some_and(|dir| entry(&dir, path).exists())
}

/// Move `from`'s kept edits to `to`, after the file was renamed, so they
/// follow it and never land on another file that later takes the old name.
pub fn rename(from: &Path, to: &Path) {
    if let Some(dir) = dir() {
        rename_in(&dir, from, to);
    }
}

/// Drop kept edits whose file is gone and that nobody touched in `age`. A
/// file on an unplugged drive keeps its edits for that long.
pub fn prune(age: Duration) {
    if let Some(dir) = dir() {
        prune_in(&dir, age);
    }
}

fn rename_in(dir: &Path, from: &Path, to: &Path) {
    let Some(mut kept) = load_in(dir, from) else { return };
    kept.path = to.to_path_buf();
    if keep_in(dir, to, &kept.base, &kept.text).is_ok() {
        _ = std::fs::remove_file(entry(dir, from));
    }
}

fn prune_in(dir: &Path, age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let file = entry.path();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| now.duration_since(t).unwrap_or_default() > age);
        if !old {
            continue;
        }
        let gone = std::fs::read_to_string(&file)
            .ok()
            .and_then(|json| serde_json::from_str::<Kept>(&json).ok())
            .is_none_or(|kept| !kept.path.exists());
        if gone {
            _ = std::fs::remove_file(&file);
        }
    }
}

/// One file per path, named by a hash of it (FNV-1a, stable across runs).
fn entry(dir: &Path, path: &Path) -> PathBuf {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.as_os_str().as_encoded_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    dir.join(format!("{hash:016x}.json"))
}

fn keep_in(dir: &Path, path: &Path, base: &str, text: &str) -> io::Result<()> {
    let file = entry(dir, path);
    if text == base {
        return match std::fs::remove_file(&file) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        };
    }
    let kept = Kept { path: path.to_path_buf(), base: base.to_string(), text: text.to_string() };
    let json = serde_json::to_string(&kept).map_err(io::Error::other)?;
    std::fs::create_dir_all(dir)?;
    // Never half a file, whatever happens mid-write.
    crate::fsio::write_atomic(&file, json.as_bytes())
}

fn load_in(dir: &Path, path: &Path) -> Option<Kept> {
    let json = std::fs::read_to_string(entry(dir, path)).ok()?;
    let kept: Kept = serde_json::from_str(&json).ok()?;
    // A hash collision is all but impossible, but never hand one file's
    // edits to another.
    (kept.path == path).then_some(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("markview-edits-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn edits_round_trip_per_file() {
        let dir = temp_dir("round");
        keep_in(&dir, Path::new("/a/one.md"), "base", "edited").unwrap();
        keep_in(&dir, Path::new("/a/two.md"), "b2", "e2").unwrap();
        let one = load_in(&dir, Path::new("/a/one.md")).unwrap();
        assert_eq!((one.base.as_str(), one.text.as_str()), ("base", "edited"));
        assert_eq!(load_in(&dir, Path::new("/a/two.md")).unwrap().text, "e2");
        assert!(load_in(&dir, Path::new("/a/three.md")).is_none());
    }

    #[test]
    fn text_back_to_the_base_is_not_kept() {
        let dir = temp_dir("clean");
        keep_in(&dir, Path::new("/a/one.md"), "base", "edited").unwrap();
        keep_in(&dir, Path::new("/a/one.md"), "base", "base").unwrap();
        assert!(load_in(&dir, Path::new("/a/one.md")).is_none());
    }

    #[test]
    fn edits_follow_a_renamed_file() {
        let dir = temp_dir("rename");
        keep_in(&dir, Path::new("/a/old.md"), "base", "edited").unwrap();
        rename_in(&dir, Path::new("/a/old.md"), Path::new("/a/new.md"));
        assert!(load_in(&dir, Path::new("/a/old.md")).is_none());
        let kept = load_in(&dir, Path::new("/a/new.md")).unwrap();
        assert_eq!((kept.path.as_path(), kept.text.as_str()), (Path::new("/a/new.md"), "edited"));
    }

    #[test]
    fn a_failure_to_keep_is_reported() {
        // A file where the folder should be: nothing can be written.
        let dir = temp_dir("fail");
        std::fs::write(&dir, "not a folder").unwrap();
        assert!(keep_in(&dir, Path::new("/a/one.md"), "base", "edited").is_err());
        _ = std::fs::remove_file(&dir);
    }
}
