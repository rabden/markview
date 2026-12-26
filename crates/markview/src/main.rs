//! markview: a quick Markdown viewer with a Notion-style editor.
//!
//! `markview FILE...` opens each file in its own window, `markview --new`
//! starts a new file, and `markview` alone shows the welcome screen.

mod appearance;
mod assets;
mod drafts;
mod edits;
mod frame_stats;
mod fsio;
mod hover;
mod instance;
mod liquid_glass;
#[allow(dead_code)] // vendored from zeron; not every helper is used yet
mod motion;
mod select;
mod settings;
mod spell_download;
mod stepper;
mod theme;
mod web;
mod workspace;

use std::path::PathBuf;

// markview's Markdown: the parser, the look and the one document view
// both modes show.
use markview_markdown::{edit, scrollbar};

use workspace::Opening;

const USAGE: &str = "Usage: markview [--new] [--settings] [--] [FILE...]

Opens Markdown files in preview mode. Ctrl+E switches to the editor.
A markview that is already running opens them instead.

Options:
  -n, --new      start a new Markdown file
  -s, --settings start on the welcome screen with the Appearance dialog open
  -h, --help     show this help
  -V, --version  show the version
  --             everything after is a file, even if it starts with -";

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn mallopt(param: i32, value: i32) -> i32;
    fn malloc_trim(pad: usize) -> i32;
}

/// Tune glibc heap retention so freed pages return promptly to the OS.
#[cfg(target_os = "linux")]
fn tune_glibc_allocator() {
    const M_TRIM_THRESHOLD: i32 = -1;
    const M_ARENA_MAX: i32 = -8;
    // SAFETY: valid glibc mallopt parameters called single-threaded at startup.
    unsafe {
        let _ = mallopt(M_ARENA_MAX, 2);
        let _ = mallopt(M_TRIM_THRESHOLD, 128 * 1024);
    }
}

/// Ask glibc to return freed top-of-heap pages to the OS (no-op on non-Linux).
#[allow(dead_code)]
pub fn trim_process_memory() {
    #[cfg(target_os = "linux")]
    // SAFETY: malloc_trim(0) is thread-safe in glibc.
    unsafe {
        let _ = malloc_trim(0);
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--spell-worker") {
        markview_markdown::spell::run_worker();
        return;
    }
    // Cap software renderer / worker pools before any threads, GPUI, or Mesa init.
    // SAFETY: called at the very start of main() before any threads are spawned.
    unsafe {
        if std::env::var_os("LP_NUM_THREADS").is_none() {
            std::env::set_var("LP_NUM_THREADS", "1");
        }
        if std::env::var_os("MESA_SHADER_CACHE_DISABLE").is_none() {
            std::env::set_var("MESA_SHADER_CACHE_DISABLE", "true");
        }
        if std::env::var_os("MESA_GLSL_CACHE_DISABLE").is_none() {
            std::env::set_var("MESA_GLSL_CACHE_DISABLE", "true");
        }
        if std::env::var_os("BLOCKING_MAX_THREADS").is_none() {
            std::env::set_var("BLOCKING_MAX_THREADS", "1");
        }
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
            std::env::set_var("RAYON_NUM_THREADS", "2");
        }
    }
    #[cfg(target_os = "linux")]
    tune_glibc_allocator();

    let openings = match parse_args(std::env::args_os().skip(1)) {
        Ok(Args::Open(openings)) => openings,
        Ok(Args::Help) => {
            println!("{USAGE}");
            return;
        }
        Ok(Args::Version) => {
            println!("markview {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Err(flag) => {
            eprintln!("markview: unknown option {flag}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    // Relative paths mean the folder markview was started in; a running
    // markview elsewhere must get them whole.
    let openings: Vec<Opening> = openings
        .into_iter()
        .map(|opening| match opening {
            Opening::File(path) if path.is_relative() => Opening::File(
                std::env::current_dir().map(|dir| dir.join(&path)).unwrap_or(path),
            ),
            other => other,
        })
        .collect();

    // One markview for the whole desktop: a second start hands its files
    // to the first, so a file is never open in two places at once.
    let listener = match instance::hand_over(&openings) {
        instance::HandOver::Done => return,
        instance::HandOver::Serve(listener) => listener,
    };

    gpui_kit::application().with_assets(assets::AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        // Remote images (badges, logos) load like a browser's.
        cx.set_http_client(web::ImageFetcher::new());
        theme::load_fonts(cx);
        workspace::bind_keys(cx);
        appearance::init(cx);
        select::init(cx);
        stepper::init(cx);
        let settings = settings::Settings::load();
        let system_dark = if settings.dark.is_some() { false } else { theme::detect_system_dark(cx) };
        // The editor first, so applying the appearance can dress it too.
        markview_markdown::editor::init(cx);
        // Markdown has nowhere to keep comments, mentions or text colors.
        markview_markdown::editor::Features {
            comments: false,
            mentions: false,
            text_colors: false,
            // `<mark>` keeps a highlight but not its colour.
            highlight_colors: false,
        }
        .set(cx);
        edit::blocks::init(cx);
        workspace::bind_editor_keys(cx);
        theme::apply_settings(&settings, system_dark, cx.reduce_motion(), cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        // Kept edits of files gone for a month go; an unplugged drive's stay
        // until then.
        cx.background_executor()
            .spawn(async { edits::prune(std::time::Duration::from_secs(30 * 24 * 3600)) })
            .detach();
        for opening in openings {
            workspace::open_window(opening, cx);
        }
        // Return transient startup and shader-compilation heap pages to the OS
        // once the first frame has settled.
        let trim_timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(800));
        cx.background_executor()
            .spawn(async move {
                trim_timer.await;
                crate::trim_process_memory();
            })
            .detach();
        if let Some(listener) = listener {
            instance::serve(listener, cx);
        }
    });
}

enum Args {
    Open(Vec<Opening>),
    Help,
    Version,
}

/// The command line: options, then files. Anything after `--` is a file. An
/// unknown option is an error rather than a file name.
fn parse_args(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Args, String> {
    let mut openings = Vec::new();
    let mut files_only = false;
    for arg in args {
        let text = arg.to_string_lossy();
        if !files_only {
            match text.as_ref() {
                "-h" | "--help" => return Ok(Args::Help),
                "-V" | "--version" => return Ok(Args::Version),
                "-n" | "--new" => {
                    openings.push(Opening::New);
                    continue;
                }
                "-s" | "--settings" => {
                    openings.push(Opening::Settings);
                    continue;
                }
                "--" => {
                    files_only = true;
                    continue;
                }
                flag if flag.starts_with('-') && flag != "-" => return Err(flag.to_string()),
                _ => {}
            }
        }
        // File managers pass file:// URIs for %U.
        let path = file_uri_path(&arg).unwrap_or_else(|| PathBuf::from(&arg));
        openings.push(Opening::File(path));
    }
    if openings.is_empty() {
        openings.push(Opening::Welcome);
    }
    Ok(Args::Open(openings))
}

/// The path of a `file://` URI (`file:///a/b`, `file://localhost/a/b`),
/// percent-decoded byte by byte so names in any encoding come through.
fn file_uri_path(arg: &std::ffi::OsStr) -> Option<PathBuf> {
    use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
    let rest = arg.as_bytes().strip_prefix(b"file://")?;
    let rest = rest.strip_prefix(b"localhost").unwrap_or(rest);
    if !rest.starts_with(b"/") {
        // A file on another host: not something markview can open.
        return None;
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(percent_decode(rest))))
}

/// `%XX` escapes to their bytes; anything else as it is.
pub fn percent_decode(bytes: &[u8]) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(hi << 4 | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn files(args: &[&str]) -> Vec<PathBuf> {
        match parse_args(args.iter().map(OsString::from)).unwrap() {
            Args::Open(openings) => openings
                .into_iter()
                .filter_map(|o| match o {
                    Opening::File(path) => Some(path),
                    _ => None,
                })
                .collect(),
            _ => panic!("not an open"),
        }
    }

    #[test]
    fn file_uris_decode_byte_by_byte() {
        assert_eq!(files(&["file:///tmp/my%20notes.md"]), [PathBuf::from("/tmp/my notes.md")]);
        assert_eq!(files(&["file://localhost/tmp/a.md"]), [PathBuf::from("/tmp/a.md")]);
        // A multi-byte character right after % used to panic.
        assert_eq!(files(&["file:///tmp/%\u{20ac}.md"]), [PathBuf::from("/tmp/%\u{20ac}.md")]);
        assert_eq!(files(&["file:///tmp/caf%C3%A9.md"]), [PathBuf::from("/tmp/caf\u{e9}.md")]);
        assert_eq!(percent_decode(b"100%"), b"100%");
    }

    #[test]
    fn options_end_at_double_dash_and_unknown_ones_are_errors() {
        assert_eq!(files(&["--", "-n", "--settings"]), [PathBuf::from("-n"), PathBuf::from("--settings")]);
        assert!(matches!(parse_args([OsString::from("--frobnicate")]), Err(flag) if flag == "--frobnicate"));
        assert_eq!(files(&["a.md", "--", "b.md"]), [PathBuf::from("a.md"), PathBuf::from("b.md")]);
    }
}
