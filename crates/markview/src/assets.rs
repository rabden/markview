//! Icons: gpui-kit's default set plus the few extra ones markview draws.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        BookOpenText, Check, ChevronDown, ChevronRight, ChevronsUpDown, Clock, Copy, Eye, FileCode, FilePen, FilePlus, FileText,
        FolderOpen, GripVertical, Hash, Library, Maximize2, Minimize2, Minus, RotateCcw, PanelTop, PanelLeftClose, PanelLeftOpen, Pin, Plus, Info, Keyboard, Palette, Sparkles, SpellCheck, Type, Undo2, Search, Heading1, Heading2, Heading3, List, ListOrdered,
        ListTodo, ListTree, Moon, PanelLeft, Pencil, Pilcrow, Play, Save, Settings, SquareCode,
        Sun, SunMoon, Table, TextQuote, TriangleAlert, Video, X,
    ]
);

/// The full Lucide catalog; a name renders once it is listed above.
pub use gpui_kit::assets::IconName as Icons;

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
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
