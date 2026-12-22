//! markview's Markdown: one parser, one look and one document view. Preview
//! and Edit are the same view; Edit only turns on its editing tools.
//!
//! - [`parse`]: the block-level Markdown model over pulldown-cmark.
//! - [`theme`]: the palette and typography the document is drawn in.
//! - [`editor`]: the block document: its blocks, how each is drawn, and the
//!   editing engine (from gpui-notion), which is off while reading.
//! - [`render`]: what blocks draw beyond text: list markers, checkboxes,
//!   callouts, the code frame, math, diagrams, Markdown kept as source.
//! - [`edit`]: the document view wired to Markdown files.

pub mod edit;
pub mod editor;
pub mod fonts;
pub mod liquid_glass;
pub mod parse;
pub mod render;
pub mod scrollbar;
pub mod spell;
pub mod spring;
pub mod theme;
pub mod toast;

pub use editor::NotionEditor;

/// markview: hand the heap glibc keeps after a big free back to the system.
/// A closed document frees tens of megabytes at once; glibc's malloc holds
/// on to most of it otherwise, and the app looks as if it never let go.
pub fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        // SAFETY: malloc_trim only returns free pages; it takes the
        // allocator's own locks.
        unsafe {
            malloc_trim(0);
        }
    }
}
