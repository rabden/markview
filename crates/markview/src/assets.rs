//! Icons: gpui-kit's default set plus the few extra ones markview draws.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        BookOpenText, Check, ChevronDown, ChevronRight, ChevronsUpDown, Clock, Copy, Eye, FileCode, FilePen, FilePlus, FileText,
        FolderOpen, GripVertical, Hash, Library, Minus, RotateCcw, PanelTop, PanelLeftClose, PanelLeftOpen, Pin, Plus, Info, Keyboard, Palette, Sparkles, SpellCheck, Type, Undo2, Search, Heading1, Heading2, Heading3, List, ListOrdered,
        ListTodo, ListTree, Moon, PanelLeft, Pencil, Pilcrow, Play, Save, Settings, SquareCode,
        Sun, SunMoon, Table, TextQuote, TriangleAlert, Video, X,
    ]
);

/// The full Lucide catalog; a name renders once it is listed above.
pub use gpui_kit::assets::IconName as Icons;


const TRAFFIC_CLOSE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"><path d="M3.15 3.15L8.85 8.85M8.85 3.15L3.15 8.85" stroke="currentColor" stroke-width="1.95" stroke-linecap="round"/></svg>"#;
const TRAFFIC_MINIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"><path d="M2.55 6H9.45" stroke="currentColor" stroke-width="1.95" stroke-linecap="round"/></svg>"#;
const TRAFFIC_MAXIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"><path d="M2.5 3.45C2.5 2.93 2.93 2.5 3.45 2.5H7.85L2.5 7.85V3.45Z" fill="currentColor"/><path d="M9.5 8.55C9.5 9.07 9.07 9.5 8.55 9.5H4.15L9.5 4.15V8.55Z" fill="currentColor"/></svg>"#;
const TRAFFIC_RESTORE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"><path d="M6.25 5.75H2.2L6.25 1.7V5.75Z" fill="currentColor"/><path d="M5.75 6.25H9.8L5.75 10.3V6.25Z" fill="currentColor"/></svg>"#;

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "icons/traffic-close.svg" => return Ok(Some(Cow::Borrowed(TRAFFIC_CLOSE_SVG))),
            "icons/traffic-minimize.svg" => return Ok(Some(Cow::Borrowed(TRAFFIC_MINIMIZE_SVG))),
            "icons/traffic-maximize.svg" => return Ok(Some(Cow::Borrowed(TRAFFIC_MAXIMIZE_SVG))),
            "icons/traffic-restore.svg" => return Ok(Some(Cow::Borrowed(TRAFFIC_RESTORE_SVG))),
            _ => {}
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        // The editor names its Lucide icons by file, so serve the whole set.
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::AllAssets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
