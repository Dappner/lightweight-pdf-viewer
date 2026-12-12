//! The PDF engine: opens documents, reads their structure and rasterizes pages for the render
//! thread, and reads their text for search. CoreGraphics and PDFKit on macOS, Poppler on Linux,
//! and a synthetic stand-in on other platforms.

// Only the macOS engine saves annotations.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    PreviewMayResize,
}

#[cfg(target_os = "macos")]
mod coregraphics;
#[cfg(any(target_os = "macos", test))]
mod preview;
#[cfg(target_os = "macos")]
pub use coregraphics::{Bitmap, Document, Page, TextDocument, TextPage, autoreleasepool, print, save_annotations};

#[cfg(target_os = "linux")]
mod poppler;
#[cfg(target_os = "linux")]
pub use poppler::{Bitmap, Document, Page, autoreleasepool};

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod synthetic;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub use synthetic::{Bitmap, Document, Page, autoreleasepool};

#[cfg(not(target_os = "macos"))]
mod unsupported;
#[cfg(not(target_os = "macos"))]
pub use unsupported::{TextDocument, TextPage, print, save_annotations};

pub fn open_document(path: &std::path::Path, rotations: &crate::layout::Rotations) -> Result<Document, String> {
    #[cfg(target_os = "linux")]
    return Document::open(path, rotations);

    #[cfg(not(target_os = "linux"))]
    Document::open(path, rotations).ok_or_else(|| format!("Could not open {}", path.display()))
}
