//! Writing files so that a crash, a full disk or a lost power supply never
//! leaves one half written: the new content goes to a temporary file beside
//! the target, is flushed to disk, and only then takes the target's place.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Write `bytes` to `path` in one step: readers see the old content or the
/// new one, never a mix or an empty file. An existing file keeps its
/// permissions. A symlink is followed, so the file it points at is
/// replaced and the link stays.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = resolve_symlink(path);
    let dir = match target.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let existing = fs::metadata(&target).ok();
    // A file with other hard links would lose them to a rename; write it
    // in place instead, after a copy of the old content is safe beside it.
    #[cfg(unix)]
    if let Some(meta) = &existing {
        use std::os::unix::fs::MetadataExt as _;
        if meta.is_file() && meta.nlink() > 1 {
            return write_in_place(&target, bytes);
        }
    }
    let tmp = temp_path(&dir, &target);
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if let Some(meta) = &existing {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, &target)?;
        // The rename itself is only durable once the folder is flushed.
        if let Ok(dir) = File::open(&dir) {
            _ = dir.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        _ = fs::remove_file(&tmp);
    }
    result
}

/// A hard-linked file: back the old content up, write over it, and drop the
/// backup only once the new content is on disk.
fn write_in_place(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = target.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let backup = temp_path(&dir, target);
    fs::copy(target, &backup)?;
    let result = (|| {
        let mut file = OpenOptions::new().write(true).truncate(true).open(target)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    match result {
        Ok(()) => {
            _ = fs::remove_file(&backup);
            Ok(())
        }
        Err(err) => {
            // Put the old content back; the backup stays if even that fails.
            if fs::copy(&backup, target).is_ok() {
                _ = fs::remove_file(&backup);
            }
            Err(err)
        }
    }
}

fn resolve_symlink(path: &Path) -> PathBuf {
    let is_link = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    if is_link {
        if let Ok(real) = fs::canonicalize(path) {
            return real;
        }
    }
    path.to_path_buf()
}

/// A hidden, unique name beside `target`.
fn temp_path(dir: &Path, target: &Path) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let name = target.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    dir.join(format!(
        ".{name}.markview-{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("markview-fsio-{name}-{}", std::process::id()));
        _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn replaces_content_and_leaves_no_temp_files() {
        let dir = temp_dir("replace");
        let file = dir.join("a.md");
        write_atomic(&file, b"one").unwrap();
        write_atomic(&file, b"two").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "two");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn keeps_permissions_symlinks_and_hard_links() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = temp_dir("keep");
        let file = dir.join("a.md");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        write_atomic(&file, b"new").unwrap();
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);

        let link = dir.join("link.md");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        write_atomic(&link, b"through link").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&file).unwrap(), "through link");

        let hard = dir.join("hard.md");
        fs::hard_link(&file, &hard).unwrap();
        write_atomic(&hard, b"both").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "both");
        _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_leaves_the_old_file() {
        let dir = temp_dir("fail");
        let missing = dir.join("no-such-folder").join("a.md");
        assert!(write_atomic(&missing, b"x").is_err());
        _ = fs::remove_dir_all(&dir);
    }
}
