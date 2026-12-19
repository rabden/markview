//! markview: which files an image block accepts.
//!
//! The image card's file dialog lists only the image formats below, and a
//! file picked or dropped onto the card is checked before the block points
//! at it, so a text file renamed `.png` or a PDF can't end up in the
//! document as a broken image.

use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Extensions the image card accepts. Every one renders in markview (GPUI
/// decodes the rasters, resvg draws SVG) and in the usual Markdown viewers,
/// GitHub included. GPUI decodes a few more (EXR, HDR, QOI, TGA…), left
/// out because a browser shows none of them.
pub const IMAGE_EXTENSIONS: &[&str] =
    &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "tif", "tiff"];

/// MIME types for the same formats, for the file dialog's filter.
const IMAGE_MIME_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/svg+xml",
    "image/bmp",
    "image/vnd.microsoft.icon",
    "image/x-icon",
    "image/tiff",
];

/// An SVG bigger than this is not read to check it.
const MAX_SVG_BYTES: u64 = 32 * 1024 * 1024;

/// Why a file can't go in an image block, phrased for a notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected(pub String);

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// "PNG, JPG, GIF, WebP, SVG, BMP, ICO or TIFF", for messages.
pub fn supported_formats() -> &'static str {
    "PNG, JPG, GIF, WebP, SVG, BMP, ICO or TIFF"
}

/// Check that `path` is an image file markview can show: a supported
/// extension, and contents that really are that kind of image.
pub fn check_image_file(path: &Path) -> Result<(), Rejected> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    let reject = |why: &str| Err(Rejected(format!("Can't add {name}: {why}")));

    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        return reject(&format!("choose a {} image.", supported_formats()));
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return reject("it is not a file."),
        Err(err) => return reject(&format!("{err}.")),
    }

    if extension == "svg" {
        return match read_svg(path) {
            Ok(()) => Ok(()),
            Err(why) => reject(&why),
        };
    }

    let reader = match image::ImageReader::open(path).and_then(|r| r.with_guessed_format()) {
        Ok(reader) => reader,
        Err(err) => return reject(&format!("{err}.")),
    };
    use image::ImageFormat as F;
    match reader.format() {
        Some(F::Png | F::Jpeg | F::Gif | F::WebP | F::Bmp | F::Ico | F::Tiff) => {}
        _ => return reject("the file is not a supported image, whatever its name says."),
    }
    // Reading the header catches a truncated or corrupt file.
    match reader.into_dimensions() {
        Ok((w, h)) if w > 0 && h > 0 => Ok(()),
        Ok(_) => reject("the image is empty."),
        Err(_) => reject("the image is damaged or can't be read."),
    }
}

fn read_svg(path: &Path) -> Result<(), String> {
    let file = std::fs::File::open(path).map_err(|err| format!("{err}."))?;
    let mut data = Vec::new();
    file.take(MAX_SVG_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|err| format!("{err}."))?;
    if data.len() as u64 > MAX_SVG_BYTES {
        return Err("the SVG is too large.".into());
    }
    resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default())
        .map(|_| ())
        .map_err(|_| "the file is not a valid SVG image.".into())
}

/// Open the system file dialog listing only supported images. `Ok(None)`
/// means the user cancelled. `Err` means the dialog couldn't open with a
/// filter, and the caller falls back to GPUI's unfiltered dialog (whose
/// pick is still checked).
pub async fn pick_image_path() -> anyhow::Result<Option<PathBuf>> {
    Ok(pick_image_paths(false).await?.and_then(|paths| paths.into_iter().next()))
}

/// The same dialog, taking several images at once when `multiple` (an
/// image grid adds them all). An empty pick is `Ok(None)`.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub async fn pick_image_paths(multiple: bool) -> anyhow::Result<Option<Vec<PathBuf>>> {
    use ashpd::desktop::file_chooser::{FileFilter, SelectedFiles};

    let mut filter = FileFilter::new("Images");
    for mime in IMAGE_MIME_TYPES {
        filter = filter.mimetype(mime);
    }
    // Globs too, for portals that match names rather than sniffed types.
    for ext in IMAGE_EXTENSIONS {
        filter = filter
            .glob(&format!("*.{ext}"))
            .glob(&format!("*.{}", ext.to_ascii_uppercase()));
    }

    let request = SelectedFiles::open_file()
        .title(if multiple { "Choose images" } else { "Choose image" })
        .accept_label(if multiple { "Add images" } else { "Choose image" })
        .modal(true)
        .multiple(multiple)
        .filter(filter.clone())
        .current_filter(filter)
        .send()
        .await?;
    match request.response() {
        Ok(files) => {
            let paths: Vec<PathBuf> =
                files.uris().iter().filter_map(|uri| file_uri_to_path(uri.as_str())).collect();
            Ok((!paths.is_empty()).then_some(paths))
        }
        Err(ashpd::Error::Response(_)) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
pub async fn pick_image_paths(_multiple: bool) -> anyhow::Result<Option<Vec<PathBuf>>> {
    anyhow::bail!("no filtered file dialog on this platform")
}

/// `file:///home/me/a%20b.png` → `/home/me/a b.png`.
fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // Skip an authority ("localhost") if there is one.
    let rest = &rest[rest.find('/')?..];
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt as _;
        Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
    }
    #[cfg(not(unix))]
    {
        Some(PathBuf::from(String::from_utf8(out).ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_file_uris() {
        assert_eq!(
            file_uri_to_path("file:///home/me/a%20b.png"),
            Some(PathBuf::from("/home/me/a b.png"))
        );
        assert_eq!(
            file_uri_to_path("file://localhost/tmp/x.svg"),
            Some(PathBuf::from("/tmp/x.svg"))
        );
        assert_eq!(file_uri_to_path("https://example.com/x.png"), None);
    }

    // A 1×1 transparent PNG.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
        0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
        0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78,
        0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
        0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn file(dir: &Path, name: &str, data: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, data).unwrap();
        path
    }

    #[test]
    fn accepts_only_real_images() {
        let dir = std::env::temp_dir().join(format!("markview-image-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        assert_eq!(check_image_file(&file(&dir, "dot.png", PNG)), Ok(()));
        // The extension is matched in any case.
        assert_eq!(check_image_file(&file(&dir, "DOT.PNG", PNG)), Ok(()));
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4"/></svg>"#;
        assert_eq!(check_image_file(&file(&dir, "box.svg", svg)), Ok(()));

        // Not an image extension, even with image contents.
        assert!(check_image_file(&file(&dir, "notes.txt", PNG)).is_err());
        assert!(check_image_file(&file(&dir, "doc.pdf", b"%PDF-1.7")).is_err());
        // An image extension on something else.
        assert!(check_image_file(&file(&dir, "fake.png", b"just some text")).is_err());
        assert!(check_image_file(&file(&dir, "fake.svg", b"not svg at all")).is_err());
        // A PNG cut short.
        assert!(check_image_file(&file(&dir, "cut.png", &PNG[..20])).is_err());
        // A folder named like an image, and a missing file.
        std::fs::create_dir_all(dir.join("folder.png")).unwrap();
        assert!(check_image_file(&dir.join("folder.png")).is_err());
        assert!(check_image_file(&dir.join("missing.png")).is_err());

        let message = check_image_file(&dir.join("notes.txt")).unwrap_err().to_string();
        assert!(message.starts_with("Can't add notes.txt"), "{message}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
