//! Icons: modified Hugeicons (MIT Stroke Rounded @ 1.25 stroke) first,
//! falling back to gpui-kit's default set for any unmapped asset.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

#[path = "custom_icons.rs"]
mod custom_icons;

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

const TRAFFIC_CLOSE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"><path d="M2.95 2.95L9.05 9.05M9.05 2.95L2.95 9.05" stroke="currentColor" stroke-width="2.45" stroke-linecap="round"/></svg>"#;
const TRAFFIC_MINIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"><path d="M2.25 6H9.75" stroke="currentColor" stroke-width="2.45" stroke-linecap="round"/></svg>"#;
const TRAFFIC_MAXIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"><path d="M2.1 3.05C2.1 2.53 2.53 2.1 3.05 2.1H8.15L2.1 8.15V3.05Z" fill="currentColor"/><path d="M9.9 8.95C9.9 9.47 9.47 9.9 8.95 9.9H3.85L9.9 3.85V8.95Z" fill="currentColor"/></svg>"#;
const TRAFFIC_RESTORE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"><path d="M6.25 5.75H1.7L6.25 1.2V5.75Z" fill="currentColor"/><path d="M5.75 6.25H10.3L5.75 10.8V6.25Z" fill="currentColor"/></svg>"#;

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
        if let Some(bytes) = custom_icons::load(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        // The editor names its icons by file, so serve the fallback set if unmapped.
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::AllAssets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        for &p in custom_icons::ALL_ICON_PATHS {
            if p.starts_with(path) {
                paths.push(SharedString::from(p));
            }
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
