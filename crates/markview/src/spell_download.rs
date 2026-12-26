//! On-demand GitHub Releases downloader for the optional `NeuroEdit-Apex v3`
//! offline AI spelling & grammar pack.
//!
//! Keeps Markview's installer binary small (0 MB bundled model). When a user
//! opts in from Settings → Writing, this module streams the compressed model
//! pack (`neuroedit-apex-v3.tar.gz`) from GitHub Releases, verifies its
//! SHA-256 checksum (when a `.sha256` sidecar is published alongside the
//! asset), extracts allowlisted files into a staging directory, and atomically
//! swaps it into `~/.local/share/markview/models/neuroedit-apex/`.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

use markview_markdown::spell::{self, APEX_OPTIONAL_FILES, APEX_REQUIRED_FILES};

/// Default GitHub Releases URL for the version-pinned `NeuroEdit-Apex v3` pack.
/// Decoupled from app release tags (`models-neuroedit-apex-v3`) so updating
/// Markview does not force users to re-download the model.
pub const DEFAULT_RELEASE_URL: &str =
    "https://github.com/rabden/markview/releases/download/models-neuroedit-apex-v3/neuroedit-apex-v3.tar.gz";

/// Approximate compressed download size shown before the server sends
/// `Content-Length`.
pub const APPROX_DOWNLOAD_MB: u64 = 67;

/// Live state of an in-flight or recently finished model download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadStatus {
    Idle,
    Downloading { downloaded: u64, total: Option<u64> },
    Verifying,
    Extracting,
    Installed,
    Failed(String),
}

impl DownloadStatus {
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Downloading { .. } | Self::Verifying | Self::Extracting)
    }
}

struct SharedDownload {
    status: Mutex<DownloadStatus>,
    cancel: Arc<AtomicBool>,
}

fn shared() -> &'static SharedDownload {
    static STATE: OnceLock<SharedDownload> = OnceLock::new();
    STATE.get_or_init(|| SharedDownload {
        status: Mutex::new(DownloadStatus::Idle),
        cancel: Arc::new(AtomicBool::new(false)),
    })
}

/// Current snapshot of the downloader state.
pub fn status() -> DownloadStatus {
    shared()
        .status
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn set_status(next: DownloadStatus) {
    *shared().status.lock().unwrap_or_else(|e| e.into_inner()) = next;
}

/// Request cancellation of an active download.
pub fn cancel_download() {
    shared().cancel.store(true, Ordering::SeqCst);
}

/// Reset a `Failed` or `Installed` status back to `Idle` (e.g. after Remove).
pub fn reset_status() {
    let mut guard = shared().status.lock().unwrap_or_else(|e| e.into_inner());
    if !guard.is_busy() {
        *guard = DownloadStatus::Idle;
    }
}

/// Effective release URL (respects `MARKVIEW_APEX_MODEL_URL` for mirrors/tests).
pub fn release_url() -> String {
    std::env::var("MARKVIEW_APEX_MODEL_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_RELEASE_URL.to_string())
}

/// Start downloading and installing `NeuroEdit-Apex v3` on a background OS
/// thread. No-op if a download is already running.
pub fn start_download() {
    let state = shared();
    {
        let mut guard = state.status.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_busy() {
            return;
        }
        *guard = DownloadStatus::Downloading { downloaded: 0, total: None };
    }
    state.cancel.store(false, Ordering::SeqCst);
    let cancel = Arc::clone(&state.cancel);
    let url = release_url();

    std::thread::Builder::new()
        .name("markview-model-dl".into())
        .spawn(move || {
            match download_and_install(&url, &cancel) {
                Ok(()) => set_status(DownloadStatus::Installed),
                Err(DownloadError::Cancelled) => set_status(DownloadStatus::Idle),
                Err(DownloadError::Message(msg)) => set_status(DownloadStatus::Failed(msg)),
            }
        })
        .ok();
}

enum DownloadError {
    Cancelled,
    Message(String),
}

impl From<io::Error> for DownloadError {
    fn from(e: io::Error) -> Self {
        Self::Message(e.to_string())
    }
}

fn download_and_install(url: &str, cancel: &AtomicBool) -> Result<(), DownloadError> {
    let install_dir = spell::apex_install_dir()
        .ok_or_else(|| DownloadError::Message("Could not locate user data folder.".into()))?;
    let models_root = install_dir
        .parent()
        .ok_or_else(|| DownloadError::Message("Invalid model install path.".into()))?;
    fs::create_dir_all(models_root)?;

    let archive_part = models_root.join("neuroedit-apex-v3.tar.gz.part");
    let staging_dir = models_root.join("neuroedit-apex.staging");

    let _ = fs::remove_file(&archive_part);
    let _ = fs::remove_dir_all(&staging_dir);

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .user_agent(concat!("markview/", env!("CARGO_PKG_VERSION")))
        .build();

    // 1. Fetch optional SHA-256 sidecar (`<url>.sha256`) if published.
    let expected_sha256 = fetch_optional_sha256(&agent, &format!("{url}.sha256"));

    if cancel.load(Ordering::SeqCst) {
        return Err(DownloadError::Cancelled);
    }

    // 2. Stream archive to disk while computing SHA-256.
    let response = agent.get(url).call().map_err(|err| match err {
        ureq::Error::Status(404, _) => DownloadError::Message(
            "Model release asset not found on GitHub Releases yet.".into(),
        ),
        ureq::Error::Status(code, _) => {
            DownloadError::Message(format!("Download failed (HTTP {code})."))
        }
        ureq::Error::Transport(_) => {
            DownloadError::Message("Could not reach GitHub Releases. Check your connection.".into())
        }
    })?;

    let total = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok());
    set_status(DownloadStatus::Downloading { downloaded: 0, total });

    let mut reader = response.into_reader();
    let mut out = File::create(&archive_part)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut downloaded: u64 = 0;

    loop {
        if cancel.load(Ordering::SeqCst) {
            drop(out);
            let _ = fs::remove_file(&archive_part);
            return Err(DownloadError::Cancelled);
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        downloaded += n as u64;
        set_status(DownloadStatus::Downloading { downloaded, total });
    }
    out.flush()?;
    drop(out);

    // 3. Verify SHA-256 if sidecar was present.
    set_status(DownloadStatus::Verifying);
    let actual_sha256 = hex_lower(&hasher.finalize());
    if let Some(expected) = expected_sha256 {
        if actual_sha256 != expected {
            let _ = fs::remove_file(&archive_part);
            return Err(DownloadError::Message(
                "Downloaded model failed integrity check (SHA-256 mismatch).".into(),
            ));
        }
    }

    if cancel.load(Ordering::SeqCst) {
        let _ = fs::remove_file(&archive_part);
        return Err(DownloadError::Cancelled);
    }

    // 4. Extract allowlisted files into staging directory.
    set_status(DownloadStatus::Extracting);
    if let Err(err) = extract_apex_tar_gz(&archive_part, &staging_dir) {
        let _ = fs::remove_file(&archive_part);
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(DownloadError::Message(format!("Failed to unpack model: {err}")));
    }
    let _ = fs::remove_file(&archive_part);

    // 5. Verify all required files exist and are non-empty.
    for req in APEX_REQUIRED_FILES {
        let path = staging_dir.join(req);
        let ok = fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() > 0);
        if !ok {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(DownloadError::Message(format!(
                "Model pack is missing required file `{req}`."
            )));
        }
    }

    // 6. Unload any running spell worker and atomically swap staging -> install_dir.
    spell::unload();
    let backup_dir = models_root.join("neuroedit-apex.old");
    let _ = fs::remove_dir_all(&backup_dir);
    let had_existing = install_dir.exists();
    if had_existing {
        fs::rename(&install_dir, &backup_dir)?;
    }
    if let Err(err) = fs::rename(&staging_dir, &install_dir) {
        if had_existing {
            let _ = fs::rename(&backup_dir, &install_dir);
        }
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(DownloadError::Message(format!("Could not finalize install: {err}")));
    }
    let _ = fs::remove_dir_all(&backup_dir);

    Ok(())
}

fn fetch_optional_sha256(agent: &ureq::Agent, url: &str) -> Option<String> {
    let resp = agent.get(url).timeout(Duration::from_secs(6)).call().ok()?;
    if resp.status() != 200 {
        return None;
    }
    let body = resp.into_string().ok()?;
    let token = body.split_whitespace().next()?.trim().to_ascii_lowercase();
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token)
    } else {
        None
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn is_allowed_model_file(name: &str) -> bool {
    APEX_REQUIRED_FILES.contains(&name) || APEX_OPTIONAL_FILES.contains(&name)
}

/// Safe pure-Rust POSIX ustar `.tar.gz` extractor that flattens only allowlisted
/// model filenames into `dest_dir`, blocking path traversal and symlinks.
pub(crate) fn extract_apex_tar_gz(archive: &Path, dest_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dest_dir)?;
    let file = File::open(archive)?;
    let mut gz = GzDecoder::new(file);
    let mut header = [0u8; 512];

    loop {
        match read_exact_or_eof(&mut gz, &mut header)? {
            false => break,
            true => {}
        }
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let size = parse_tar_octal(&header[124..136])?;
        let typeflag = header[156];
        let raw_name = parse_tar_str(&header[0..100]);
        let prefix = parse_tar_str(&header[345..500]);
        let full_name = if prefix.is_empty() {
            raw_name
        } else {
            format!("{prefix}/{raw_name}")
        };

        let is_regular = typeflag == 0 || typeflag == b'0';
        let clean_basename = Path::new(&full_name)
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_string);

        let should_extract = is_regular
            && !full_name.contains("..")
            && clean_basename
                .as_deref()
                .is_some_and(is_allowed_model_file);

        if should_extract {
            let basename = clean_basename.unwrap();
            let mut out = File::create(dest_dir.join(basename))?;
            copy_exact(&mut gz, &mut out, size)?;
            out.flush()?;
        } else {
            skip_exact(&mut gz, size)?;
        }

        let pad = (512 - (size % 512)) % 512;
        if pad > 0 {
            skip_exact(&mut gz, pad)?;
        }
    }
    Ok(())
}

fn read_exact_or_eof<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<bool> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = r.read(&mut buf[filled..])?;
        if n == 0 {
            return if filled == 0 {
                Ok(false)
            } else {
                Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated tar header"))
            };
        }
        filled += n;
    }
    Ok(true)
}

fn parse_tar_str(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_string()
}

fn parse_tar_octal(slice: &[u8]) -> io::Result<u64> {
    // Handle GNU base-256 big-endian sizes (high bit set) as well as standard octal.
    if slice.first().is_some_and(|&b| b & 0x80 != 0) {
        let mut val: u64 = 0;
        for &b in &slice[1..] {
            val = (val << 8) | u64::from(b);
        }
        return Ok(val);
    }
    let s = parse_tar_str(slice);
    if s.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(s.trim_matches(|c: char| c == ' ' || c == '\0'), 8)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("invalid tar size: {e}")))
}

fn copy_exact<R: Read, W: Write>(r: &mut R, w: &mut W, mut remaining: u64) -> io::Result<()> {
    let mut buf = [0u8; 64 * 1024];
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        let n = r.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated tar entry"));
        }
        w.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    Ok(())
}

fn skip_exact<R: Read>(r: &mut R, mut remaining: u64) -> io::Result<()> {
    let mut buf = [0u8; 32 * 1024];
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        let n = r.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated tar padding"));
        }
        remaining -= n as u64;
    }
    Ok(())
}

/// Format a byte count cleanly as MB (e.g. `54.8 MB`).
pub fn format_mb(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 100.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    fn write_tar_entry<W: Write>(w: &mut W, name: &str, data: &[u8]) {
        let mut hdr = [0u8; 512];
        hdr[..name.len()].copy_from_slice(name.as_bytes());
        hdr[100..108].copy_from_slice(b"0000644\0");
        hdr[108..116].copy_from_slice(b"0000000\0");
        hdr[116..124].copy_from_slice(b"0000000\0");
        let size_oct = format!("{:011o}\0", data.len());
        hdr[124..136].copy_from_slice(size_oct.as_bytes());
        hdr[136..148].copy_from_slice(b"00000000000\0");
        hdr[148..156].copy_from_slice(b"        ");
        hdr[156] = b'0';
        hdr[257..263].copy_from_slice(b"ustar\0");
        hdr[263..265].copy_from_slice(b"00");
        let sum: u32 = hdr.iter().map(|&b| u32::from(b)).sum();
        let chk = format!("{sum:06o}\0 ");
        hdr[148..156].copy_from_slice(chk.as_bytes());
        w.write_all(&hdr).unwrap();
        w.write_all(data).unwrap();
        let pad = (512 - (data.len() % 512)) % 512;
        if pad > 0 {
            w.write_all(&vec![0u8; pad]).unwrap();
        }
    }

    #[test]
    fn extracts_allowlisted_files_and_blocks_traversal() {
        let tmp = std::env::temp_dir().join(format!("mv_tar_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let archive = tmp.join("pack.tar.gz");
        let dest = tmp.join("out");

        {
            let f = File::create(&archive).unwrap();
            let mut gz = GzEncoder::new(f, Compression::fast());
            write_tar_entry(&mut gz, "neuroedit-apex/config.json", b"{\"ok\":true}");
            write_tar_entry(&mut gz, "../evil.txt", b"blocked");
            write_tar_entry(&mut gz, "neuroedit-apex/unexpected.sh", b"ignored");
            gz.write_all(&[0u8; 1024]).unwrap();
            gz.finish().unwrap();
        }

        extract_apex_tar_gz(&archive, &dest).unwrap();
        assert_eq!(fs::read_to_string(dest.join("config.json")).unwrap(), "{\"ok\":true}");
        assert!(!dest.join("unexpected.sh").exists());
        assert!(!tmp.join("evil.txt").exists());
        let _ = fs::remove_dir_all(&tmp);
    }
}
