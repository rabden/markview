//! One markview per desktop session. The first markview listens on a socket
//! in `$XDG_RUNTIME_DIR`; a later start sends it what to open and exits.
//! Every window then lives in one process, so a file open in one window is
//! focused rather than opened a second time, and only one process writes
//! the settings, kept edits and drafts.
//!
//! `MARKVIEW_NEW_INSTANCE=1` starts an independent markview (for tests).

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::App;

use crate::workspace::{self, Opening};

pub enum HandOver {
    /// A running markview took the openings; this process is done.
    Done,
    /// This is the first markview: open the windows here, and serve later
    /// starts on the listener if there is one.
    Serve(Option<UnixListener>),
}

fn socket_path() -> Option<PathBuf> {
    if std::env::var_os("MARKVIEW_NEW_INSTANCE").is_some_and(|v| v == "1") {
        return None;
    }
    Some(dirs::runtime_dir()?.join("markview.sock"))
}

/// Give `openings` to a running markview, or become the one that runs.
pub fn hand_over(openings: &[Opening]) -> HandOver {
    let Some(path) = socket_path() else { return HandOver::Serve(None) };
    if let Ok(stream) = UnixStream::connect(&path) {
        match send(stream, openings) {
            Ok(()) => return HandOver::Done,
            // It did not answer: run on our own, without taking its socket.
            Err(err) => {
                eprintln!("markview: the running markview did not answer ({err}); opening here");
                return HandOver::Serve(None);
            }
        }
    }
    // Nobody listens: a socket left by a markview that crashed goes.
    _ = std::fs::remove_file(&path);
    match UnixListener::bind(&path) {
        Ok(listener) => HandOver::Serve(Some(listener)),
        Err(err) => {
            eprintln!("markview: could not listen on {}: {err}", path.display());
            HandOver::Serve(None)
        }
    }
}

fn send(mut stream: UnixStream, openings: &[Opening]) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    stream.write_all(&encode(openings))?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    if answer.trim() == "ok" {
        Ok(())
    } else {
        Err(std::io::Error::other("no answer"))
    }
}

/// Listen for later starts and open what they send, in this process.
pub fn serve(listener: UnixListener, cx: &mut App) {
    let (sender, mut receiver) = mpsc::unbounded::<Vec<Opening>>();
    let _ = listener.set_nonblocking(true);
    let bg = cx.background_executor().clone();
    cx.background_executor()
        .spawn(async move {
            loop {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        _ = stream.set_nonblocking(false);
                        _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let mut bytes = Vec::new();
                        if std::io::Read::by_ref(&mut stream)
                            .take(1 << 20)
                            .read_to_end(&mut bytes)
                            .is_err()
                        {
                            continue;
                        }
                        let openings = decode(&bytes);
                        if sender.unbounded_send(openings).is_err() {
                            break;
                        }
                        _ = stream.write_all(b"ok\n");
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        bg.timer(Duration::from_millis(150)).await;
                    }
                    Err(_) => {
                        bg.timer(Duration::from_millis(500)).await;
                    }
                }
            }
        })
        .detach();
    cx.spawn(async move |cx| {
        while let Some(openings) = receiver.next().await {
            cx.update(|cx| {
                for opening in openings {
                    workspace::open_window(opening, cx);
                }
            });
        }
    })
    .detach();
}

/// One opening per line: `welcome`, `new`, `settings`, or `file ` and the
/// path's bytes in hex (any byte can be in a Linux path, newlines too).
fn encode(openings: &[Opening]) -> Vec<u8> {
    let mut out = Vec::new();
    for opening in openings {
        match opening {
            Opening::Welcome => out.extend_from_slice(b"welcome\n"),
            Opening::New => out.extend_from_slice(b"new\n"),
            Opening::Settings => out.extend_from_slice(b"settings\n"),
            Opening::File(path) => {
                out.extend_from_slice(b"file ");
                for byte in path.as_os_str().as_bytes() {
                    out.extend_from_slice(format!("{byte:02x}").as_bytes());
                }
                out.push(b'\n');
            }
        }
    }
    out
}

fn decode(bytes: &[u8]) -> Vec<Opening> {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .filter_map(|line| match line {
            "welcome" => Some(Opening::Welcome),
            "new" => Some(Opening::New),
            "settings" => Some(Opening::Settings),
            _ => {
                let hex = line.strip_prefix("file ")?;
                let bytes: Option<Vec<u8>> = (0..hex.len())
                    .step_by(2)
                    .map(|i| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
                    .collect();
                Some(Opening::File(PathBuf::from(std::ffi::OsString::from_vec(bytes?))))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openings_round_trip_with_any_path_bytes() {
        let odd = PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/a\nb\xff.md".to_vec()));
        let sent = [Opening::Welcome, Opening::New, Opening::Settings, Opening::File(odd.clone())];
        let got = decode(&encode(&sent));
        assert_eq!(got.len(), 4);
        assert!(matches!(&got[3], Opening::File(path) if *path == odd));
        assert!(matches!(got[1], Opening::New));
    }
}
