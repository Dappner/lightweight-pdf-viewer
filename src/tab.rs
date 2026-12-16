use eframe::egui::ahash::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{Rect, TextureHandle, Vec2};

use crate::history::Place;
use crate::jumps::Jumps;
use crate::layout::{DocLayout, Rotations};
use crate::renderer::{DocId, Link, OutlineEntry, Snapshot, SnapshotJob};
use crate::search::Search;
use crate::text_boxes::TextBoxes;
use crate::text_layers::TextLayers;
use crate::watch::{self, Stamp};

pub enum DocState {
    Loading,
    Failed(String),
    Ready(DocLayout),
}

pub struct Tab {
    pub id: DocId,
    pub path: PathBuf,
    /// How the pages are turned, saved per file in the history.
    pub rotations: Rotations,
    pub title: String,
    pub doc: DocState,
    pub view: View,
    /// Compressed viewport image taken when the tab went to the background.
    pub snapshot: Option<Snapshot>,
    pub pending_snapshot: Option<Arc<SnapshotJob>>,
    /// Decoded snapshot, shown right after switching back until sharp tiles are ready.
    pub snapshot_texture: Option<TextureHandle>,
    /// Link annotations per page, loaded as pages become visible; cleared in the background.
    pub links: HashMap<u32, Vec<Link>>,
    /// Loaded the first time the outline is shown.
    pub outline: Option<Vec<OutlineEntry>>,
    pub outline_requested: bool,
    /// Where the file was left last time, applied once it loads.
    pub restore: Option<Place>,
    /// The find bar's search, while it is open.
    pub search: Option<Search>,
    /// Page text read for selecting, and the selection.
    pub text: TextLayers,
    /// Text boxes on the pages, and edits to them not yet saved into the file.
    pub text_boxes: TextBoxes,
    /// The places jumped away from, which Back and Forward return to.
    pub jumps: Jumps,
    /// The file as it was on disk when the tab last opened it; `None` if it wasn't there.
    pub stamp: Option<Stamp>,
    /// The file as it has since become, opening anew. The tab shows the old document until
    /// the new one has loaded, so reloading doesn't blank the window.
    pub reload: Option<Reload>,
    /// The search started over because the file was reloaded: its first match is found
    /// again, but the pages stay where they are rather than scroll to it.
    pub quiet_find: bool,
}

/// A tab's file, changed on disk, opening anew.
#[derive(Clone, Copy)]
pub struct Reload {
    /// The document it opens as.
    pub doc: DocId,
    /// The file as it was on disk when this began.
    pub stamp: Option<Stamp>,
}

/// Scroll and zoom state of a tab. Survives while the tab is in the background.
pub struct View {
    /// Points per PDF point. Zero until the first layout fits the page width.
    pub zoom: f32,
    /// Zoom that tiles are rendered at; follows `zoom` once it stops changing.
    pub render_zoom: f32,
    /// Previous render zoom, whose tiles are drawn while the new ones are rendering.
    pub prev_render_zoom: Option<f32>,
    /// Previous physical scales, newest first, with individual eviction deadlines.
    pub(crate) recent_scales: Vec<(u32, f64)>,
    pub render_zoom_at: f64,
    pub offset: Vec2,
    pub pending_offset: Option<Vec2>,
    pub(crate) scroll_direction: std::cmp::Ordering,
    /// Screen rect of the page canvas in the last frame.
    pub viewport: Rect,
    /// The page being read: the one last navigated to until you scroll, and otherwise the
    /// one taking up the most of the viewport.
    pub current_page: usize,
    /// The page last navigated to (thumbnail, outline, link, arrow keys), which stays current
    /// until you scroll. Short pages can leave several on screen, the one navigated to at the top.
    pub landed_page: Option<usize>,
    /// Page the sidebar last scrolled to.
    pub sidebar_page: Option<usize>,
    /// Cached thumbnail geometry, checked against the document id and sidebar width.
    pub(crate) thumbnail_layout: Option<crate::sidebar::ThumbnailLayout>,
}

impl Tab {
    /// `text_boxes_dir`: see [`crate::config::Config::text_boxes_dir`].
    pub fn new(
        id: DocId,
        path: PathBuf,
        rotations: Rotations,
        restore: Option<Place>,
        text_boxes_dir: Option<&std::path::Path>,
    ) -> Self {
        let title =
            path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        Self {
            id,
            path: path.clone(),
            rotations: rotations.clone(),
            title,
            doc: DocState::Loading,
            view: View::default(),
            snapshot: None,
            pending_snapshot: None,
            snapshot_texture: None,
            links: HashMap::default(),
            outline: None,
            outline_requested: false,
            restore,
            search: None,
            text: TextLayers::new(path.clone(), rotations),
            text_boxes: TextBoxes::load(&path, text_boxes_dir),
            jumps: Jumps::default(),
            stamp: watch::stamp(&path),
            reload: None,
            quiet_find: false,
        }
    }
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 0.0,
            render_zoom: 0.0,
            prev_render_zoom: None,
            recent_scales: Vec::new(),
            render_zoom_at: 0.0,
            offset: Vec2::ZERO,
            pending_offset: None,
            scroll_direction: std::cmp::Ordering::Equal,
            viewport: Rect::NOTHING,
            current_page: 0,
            landed_page: None,
            sidebar_page: None,
            thumbnail_layout: None,
        }
    }
}
