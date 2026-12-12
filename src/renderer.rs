//! Background render threads: rasterize pages and read document structure (outline, links)
//! with the [`crate::engine`], and decide what to render next.
//!
//! Each thread takes one page's work at a time from a shared queue, so several threads draw
//! different pages at once (see [`crate::memory::Tuning::render_threads`]). A thread opens
//! its own copy of each document it works on, and keeps at most one per window open:
//! touching another one closes the least recently used, which frees its per-document caches
//! (decoded images, fonts, parsed content streams). CoreGraphics keeps every page it
//! has drawn in that cache until the document is released, so a document is also closed
//! once it has drawn a set number of distinct pages (see [`crate::memory::Tuning::pages_per_open`]), and
//! reopened in a millisecond or two on its next job.
//!
//! The UI replaces the whole render queue every frame with what it currently wants, so
//! work for pages that scrolled out of view is dropped without explicit cancellation.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

use eframe::egui::{self, Color32, Rect, Vec2, vec2};

use crate::engine::{self, Bitmap, Document, Page};
use crate::grey;
use crate::layout::Rotations;
use crate::text_boxes::{Highlight, TextBox};

pub type DocId = u64;

/// Tile edge length in physical pixels. A row of adjacent tiles is drawn at once (see
/// [`render_tiles_current`]), so smaller tiles would not add draws, only textures to upload and track.
pub const TILE: u32 = 512;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    /// Resolve a placeholder before requesting this page's tiles.
    Size {
        doc: DocId,
        page: u32,
    },
    /// `scale` is physical pixels per PDF point, in 1/256 steps (see [`scale_key`]).
    Tile {
        doc: DocId,
        page: u32,
        scale: u32,
        tx: u32,
        ty: u32,
    },
    Thumb {
        doc: DocId,
        page: u32,
        width: u32,
    },
    /// The page's link annotations and text boxes.
    Links {
        doc: DocId,
        page: u32,
    },
}

impl Key {
    pub fn doc(&self) -> DocId {
        match *self {
            Key::Size { doc, .. } | Key::Tile { doc, .. } | Key::Thumb { doc, .. } | Key::Links { doc, .. } => doc,
        }
    }

    fn page(&self) -> u32 {
        match *self {
            Key::Size { page, .. } | Key::Tile { page, .. } | Key::Thumb { page, .. } | Key::Links { page, .. } => page,
        }
    }
}

/// Where a link or outline entry points.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// `y` is the vertical position on the page, 0 = top and 1 = bottom, when specified.
    Page { page: u32, y: Option<f32> },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "the synthetic engine has no links"))]
    Url(String),
}

#[derive(Clone, Debug)]
pub struct Link {
    /// The clickable area as fractions of the displayed page (top-left origin).
    pub rect: Rect,
    pub target: Target,
}

#[derive(Clone, Debug)]
pub struct OutlineEntry {
    pub title: String,
    pub depth: usize,
    pub target: Option<Target>,
}

pub fn scale_key(pixels_per_point: f32) -> u32 {
    (pixels_per_point * 256.0).round().max(1.0) as u32
}

/// Size in physical pixels of a page rendered at `scale` (a [`scale_key`]).
pub fn page_pixels(size: Vec2, scale: u32) -> [u32; 2] {
    let s = scale as f32 / 256.0;
    [(size.x * s).round().max(1.0) as u32, (size.y * s).round().max(1.0) as u32]
}

pub fn thumb_height(size: Vec2, width: u32) -> u32 {
    (width as f32 * size.y / size.x).round().max(1.0) as u32
}

/// A page placed inside a snapshot bitmap, in snapshot pixels.
#[derive(PartialEq, Eq)]
pub struct SnapshotPage {
    pub page: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(PartialEq, Eq)]
pub struct SnapshotJob {
    pub doc: DocId,
    pub size: [u32; 2],
    pub pages: Vec<SnapshotPage>,
}

/// QOI-compressed RGBA viewport image and the exact placement used to draw it.
pub struct Snapshot {
    pub job: Arc<SnapshotJob>,
    pub qoi: Vec<u8>,
}

pub enum Output {
    Opened {
        doc: DocId,
        /// Total count and the measured prefix.
        result: Result<(usize, Vec<Vec2>), String>,
    },
    Size {
        doc: DocId,
        page: u32,
        size: Vec2,
    },
    Image {
        key: Key,
        size: [usize; 2],
        pixels: Pixels,
    },
    Failed(Key),
    /// `None` if the viewport could not be drawn.
    Snapshot {
        job: Arc<SnapshotJob>,
        qoi: Option<Vec<u8>>,
    },
    Links {
        doc: DocId,
        page: u32,
        links: Vec<Link>,
        text_boxes: Vec<TextBox>,
        highlights: Vec<Highlight>,
    },
    Outline {
        doc: DocId,
        entries: Vec<OutlineEntry>,
    },
}

pub enum Pixels {
    /// Uniform paper, margins, and fills need only one color.
    Solid(Color32),
    /// Premultiplied, in the layout egui uploads, so taking them in on the UI thread doesn't
    /// copy them.
    Rgba(Vec<Color32>),
    /// A tile without colour, one byte a pixel (see [`crate::grey`]).
    Grey(Vec<u8>),
}

impl Pixels {
    fn tile(rgba: Vec<Color32>) -> Self {
        Self::compact(rgba.chunks(TILE as usize), rgba.len()).unwrap_or(Pixels::Rgba(rgba))
    }

    fn from_strip(strip: &[Color32], stride: usize, x: usize, width: usize) -> Self {
        let rows = strip.chunks_exact(stride).map(|row| &row[x..x + width]);
        let len = rows.len() * width;
        Self::compact(rows.clone(), len).unwrap_or_else(|| {
            let mut rgba = Vec::with_capacity(len);
            for row in rows {
                rgba.extend_from_slice(row);
            }
            Pixels::Rgba(rgba)
        })
    }

    // Test uniformity one row at a time so text pages can stop at the first line.
    // The bitwise fold lets LLVM compare many pixels per instruction.
    fn compact<'a>(rows: impl Iterator<Item = &'a [Color32]> + Clone, len: usize) -> Option<Self> {
        let &color = rows.clone().next()?.first()?;
        if rows.clone().all(|row| row.iter().fold(true, |same, &p| same & (p == color))) {
            return Some(Self::Solid(color));
        }
        grey::grey_rows(rows, len).map(Self::Grey)
    }
}

impl Output {
    pub fn doc(&self) -> DocId {
        match self {
            Self::Snapshot { job, .. } => job.doc,
            Self::Opened { doc, .. } | Self::Size { doc, .. } | Self::Links { doc, .. } | Self::Outline { doc, .. } => {
                *doc
            }
            Self::Image { key, .. } | Self::Failed(key) => key.doc(),
        }
    }

    /// The queued key this output answers, if any.
    fn key(&self) -> Option<Key> {
        match *self {
            Output::Image { key, .. } | Output::Failed(key) => Some(key),
            Output::Size { doc, page, .. } => Some(Key::Size { doc, page }),
            Output::Links { doc, page, .. } => Some(Key::Links { doc, page }),
            _ => None,
        }
    }
}

enum Control {
    Open(DocId),
    Snapshot(Arc<SnapshotJob>),
    Outline(DocId),
}

impl Control {
    fn doc(&self) -> DocId {
        match self {
            Control::Open(doc) | Control::Outline(doc) => *doc,
            Control::Snapshot(job) => job.doc,
        }
    }
}

enum Work {
    Control(Control),
    Render(Vec<Key>),
}

impl Work {
    fn doc(&self) -> DocId {
        match self {
            Work::Control(c) => c.doc(),
            Work::Render(batch) => batch[0].doc(),
        }
    }

    /// The pages this job parses, or `None` if it may parse any number of them.
    fn pages(&self) -> Option<Vec<u32>> {
        match self {
            // Reading every page size, or resolving outline destinations.
            Work::Control(Control::Open(_) | Control::Outline(_)) => None,
            Work::Control(Control::Snapshot(job)) => Some(job.pages.iter().map(|p| p.page).collect()),
            Work::Render(batch) => Some(vec![batch[0].page()]),
        }
    }
}

#[derive(Default)]
struct Queue {
    /// The current window of each document, including work already in flight.
    viewports: HashMap<DocId, egui::ViewportId>,
    control: VecDeque<Control>,
    /// What to render next: what the UI wants, less what is in flight or done.
    wanted: VecDeque<Key>,
    /// Everything the UI wanted in its latest frame, in flight or not. A batch skips keys
    /// that have left it, such as tiles of a tab switched away from mid-page.
    current: HashSet<Key>,
    /// Scratch membership for results awaiting UI delivery.
    finished: HashSet<Key>,
    /// Keys being worked on by any thread.
    busy: HashSet<Key>,
    done: Vec<Output>,
    /// Each document's file, and how its pages are turned.
    paths: HashMap<DocId, (PathBuf, Rotations)>,
    /// How many documents may be open at once: one for each window showing one.
    open_limit: usize,
}

impl Queue {
    /// Queues `job`, dropping a snapshot of the same tab still waiting: only the latest is of
    /// use. Snapshots go before tiles, so flipping quickly between tabs would otherwise pile
    /// up one per switch, each a full viewport render, and hold back the tiles of the tab
    /// shown (a second of them after 40 flips between two dense documents).
    fn queue_snapshot(&mut self, job: Arc<SnapshotJob>) {
        self.control.retain(|c| !matches!(c, Control::Snapshot(queued) if queued.doc == job.doc));
        self.control.push_back(Control::Snapshot(job));
    }
}

pub struct Renderer {
    shared: Arc<(Mutex<Queue>, Condvar)>,
}

impl Renderer {
    /// `threads` and `pages_per_open`: see [`crate::memory::Tuning`].
    pub fn spawn(ctx: egui::Context, threads: usize, pages_per_open: usize) -> Self {
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        for _ in 0..threads.max(1) {
            let (shared, ctx) = (shared.clone(), ctx.clone());
            std::thread::Builder::new()
                .name("pdf-render".into())
                // TODO(perf): on AC power (M1 Pro) QoS makes no difference, even background
                // (`render_spike`); QOS_CLASS_USER_INITIATED may still matter on battery.
                .spawn(move || worker(&shared, &ctx, pages_per_open))
                .expect("spawn render thread");
        }
        Self { shared }
    }

    fn with_queue(&self, f: impl FnOnce(&mut Queue)) {
        let (lock, cvar) = &*self.shared;
        f(&mut lock.lock().unwrap());
        cvar.notify_all();
    }

    pub fn open(&self, doc: DocId, path: PathBuf, rotations: Rotations, viewport: egui::ViewportId) {
        self.with_queue(|q| {
            q.viewports.insert(doc, viewport);
            q.paths.insert(doc, (path, rotations));
            q.control.push_back(Control::Open(doc));
        });
    }

    /// Drops the document; the worker closes it if it is open.
    pub fn forget(&self, doc: DocId) {
        self.with_queue(|q| {
            q.viewports.remove(&doc);
            q.paths.remove(&doc);
            q.wanted.retain(|k| k.doc() != doc);
            q.current.retain(|k| k.doc() != doc);
        });
    }

    pub fn set_viewport(&self, doc: DocId, viewport: egui::ViewportId) {
        self.shared.0.lock().unwrap().viewports.insert(doc, viewport);
    }

    /// Lets `limit` documents stay open at once, one for each window.
    pub fn set_open_limit(&self, limit: usize) {
        self.shared.0.lock().unwrap().open_limit = limit;
    }

    /// Renders a snapshot of a tab's viewport, replacing one of the same tab still queued.
    pub fn snapshot(&self, job: Arc<SnapshotJob>) {
        self.with_queue(|q| q.queue_snapshot(job));
    }

    /// Reads the document outline. Resolving entries to pages parses those pages, so this is
    /// only requested when the outline is shown.
    pub fn outline(&self, doc: DocId) {
        self.with_queue(|q| q.control.push_back(Control::Outline(doc)));
    }

    pub fn take_done(&self) -> Vec<Output> {
        std::mem::take(&mut self.shared.0.lock().unwrap().done)
    }

    /// Replaces the render queue. Keys already in flight, or finished but not yet taken,
    /// are skipped so nothing is rendered twice.
    pub fn set_wanted(&self, wanted: &[Key]) {
        let (lock, cvar) = &*self.shared;
        let mut q = lock.lock().unwrap();
        let Queue { current, finished, busy, done, wanted: queued, .. } = &mut *q;
        current.clear();
        finished.clear();
        finished.extend(done.iter().filter_map(Output::key));
        queued.clear();
        for key in wanted {
            // Both the sidebar and the canvas can request the same page size. Keep all
            // requested keys current, including those already in flight or delivered.
            if current.insert(*key) && !busy.contains(key) && !finished.contains(key) {
                queued.push_back(*key);
            }
        }
        let wake = !queued.is_empty();
        drop(q);
        // An idle UI frame must not wake the workers and extend their buffer lifetime.
        if wake {
            cvar.notify_all();
        }
    }
}

/// A document the worker has open, and the pages it has parsed since opening.
struct OpenDoc {
    id: DocId,
    doc: Document,
    pages: HashSet<u32>,
}

fn worker(shared: &(Mutex<Queue>, Condvar), ctx: &egui::Context, pages_per_open: usize) {
    // Least recently used first.
    let mut open: Vec<OpenDoc> = Vec::new();
    // Reuse the raster buffer across rows and consecutive frames of a scroll.
    let mut strip = Vec::new();

    loop {
        let (lock, cvar) = shared;
        let (work, (path, rotations), limit) = {
            let mut q = lock.lock().unwrap();
            loop {
                open.retain(|o| q.paths.contains_key(&o.id));
                if let Some(c) = q.control.pop_front() {
                    match q.paths.get(&c.doc()) {
                        Some(path) => break (Work::Control(c), path.clone(), q.open_limit.max(1)),
                        None => continue,
                    }
                }
                if !q.wanted.is_empty() {
                    // Batch every queued job for the same page so it is only looked up once.
                    let Some(first) = q.wanted.pop_front() else { continue };
                    let mut batch = vec![first];
                    q.wanted.retain(|k| {
                        let same = k.doc() == first.doc() && k.page() == first.page();
                        if same {
                            batch.push(*k);
                        }
                        !same
                    });
                    if let Some(path) = q.paths.get(&first.doc()).cloned() {
                        q.busy.extend(batch.iter().copied());
                        break (Work::Render(batch), path, q.open_limit.max(1));
                    }
                }
                if strip.is_empty() {
                    q = cvar.wait(q).unwrap();
                } else {
                    let (guard, timeout) = cvar.wait_timeout(q, std::time::Duration::from_millis(50)).unwrap();
                    q = guard;
                    if timeout.timed_out() {
                        strip = Vec::new();
                    }
                }
            }
        };

        let out = Delivery { shared, ctx };
        let doc_id = work.doc();
        let pages = work.pages();
        // CoreGraphics may autorelease internally; drain per job so nothing piles up on
        // this long-lived thread.
        engine::autoreleasepool(|| {
            let current = match open.iter().position(|o| o.id == doc_id) {
                Some(i) => Ok(open.remove(i)),
                None => {
                    // Close documents over the limit before opening another.
                    let excess = (open.len() + 1).saturating_sub(limit);
                    open.drain(..excess);
                    engine::open_document(&path, &rotations).map(|doc| OpenDoc {
                        id: doc_id,
                        doc,
                        pages: HashSet::new(),
                    })
                }
            };
            // Opening a one-page document touches only page zero. Keep it for the first
            // render: images decode eagerly, so dropping it here would decode them twice.
            let pages = if matches!(&work, Work::Control(Control::Open(_)))
                && current.as_ref().is_ok_and(|o| o.doc.page_count() == 1)
            {
                Some(vec![0])
            } else {
                pages
            };
            match (&current, work) {
                (Ok(o), work) => run(&o.doc, doc_id, work, &out, &mut strip),
                (Err(err), Work::Control(Control::Open(doc))) => {
                    out.send(Output::Opened { doc, result: Err(err.clone()) })
                }
                (Err(_), Work::Control(Control::Snapshot(job))) => out.send(Output::Snapshot { job, qoi: None }),
                (Err(_), Work::Control(Control::Outline(doc))) => out.send(Output::Outline { doc, entries: vec![] }),
                (Err(_), Work::Render(batch)) => batch.into_iter().for_each(|key| out.send(Output::Failed(key))),
            }
            if let Ok(mut o) = current {
                o.pages.extend(pages.iter().flatten());
                if pages.is_some() && o.pages.len() <= pages_per_open {
                    open.push(o);
                }
            }
        });
    }
}

/// Hands the render thread's outputs to the UI as each is made, so a page's visible tiles
/// don't wait for the rest of its batch.
struct Delivery<'a> {
    shared: &'a (Mutex<Queue>, Condvar),
    ctx: &'a egui::Context,
}

impl Queue {
    // A request that comes back after cancellation must be free to queue
    // immediately. A later batch cleanup could erase a new worker's claim.
    fn keep_or_cancel(&mut self, key: &Key) -> bool {
        if self.current.contains(key) {
            return true;
        }
        self.busy.remove(key);
        false
    }
}

impl Delivery<'_> {
    fn send(&self, output: Output) {
        self.send_all(output.doc(), [output]);
    }

    /// A row is ready all at once. Publish it under one lock and wake its window once.
    fn send_all(&self, doc: DocId, outputs: impl IntoIterator<Item = Output>) {
        let mut q = self.shared.0.lock().unwrap();
        let viewport = q.viewports.get(&doc).copied();
        for output in outputs {
            debug_assert_eq!(output.doc(), doc);
            if let Some(key) = output.key() {
                q.busy.remove(&key);
            }
            q.done.push(output);
        }
        drop(q);
        if let Some(viewport) = viewport {
            self.ctx.request_repaint_of(viewport);
        }
    }

    /// Sample a whole drawn row under one lock, before copying or converting its tiles.
    fn retain_wanted(&self, run: &mut Vec<Key>) {
        let mut q = self.shared.0.lock().unwrap();
        run.retain(|key| q.keep_or_cancel(key));
    }

    /// Whether the UI still wants `key`; a batch skips it otherwise.
    fn wanted(&self, key: &Key) -> bool {
        self.shared.0.lock().unwrap().current.contains(key)
    }
}

fn run(doc: &Document, doc_id: DocId, work: Work, out: &Delivery, strip: &mut Vec<Color32>) {
    match work {
        Work::Control(Control::Open(_)) => {
            // CoreGraphics can walk the page tree from the start for each lookup.
            // Poppler already has all sizes. Keep exact fit-to-width for short PDFs.
            let count = doc.page_count();
            let initial = if cfg!(target_os = "macos") && count > 128 { 8 } else { count };
            let sizes = (0..initial).map(|i| doc.page(i).map_or(vec2(612.0, 792.0), |p| p.size())).collect();
            out.send(Output::Opened { doc: doc_id, result: Ok((count as usize, sizes)) });
        }
        Work::Control(Control::Snapshot(job)) => {
            out.send(Output::Snapshot { qoi: render_snapshot(doc, &job), job });
        }
        Work::Control(Control::Outline(_)) => out.send(Output::Outline { doc: doc_id, entries: doc.outline() }),
        Work::Render(batch) => {
            let Some(page) = doc.page(batch[0].page()) else {
                return batch.into_iter().for_each(|key| out.send(Output::Failed(key)));
            };
            let mut keys = batch.into_iter().peekable();
            while let Some(key) = keys.next() {
                // A peeked key may have become obsolete while drawing the previous strip.
                if !out.shared.0.lock().unwrap().keep_or_cancel(&key) {
                    continue;
                }
                match key {
                    Key::Size { doc, page: index } => out.send(Output::Size { doc, page: index, size: page.size() }),
                    Key::Links { doc: d, page: p } => out.send(Output::Links {
                        doc: d,
                        page: p,
                        links: page.links(),
                        text_boxes: page.text_boxes(),
                        highlights: page.highlights(),
                    }),
                    Key::Thumb { width, .. } => {
                        out.send(render_thumb(&page, key, width).unwrap_or(Output::Failed(key)))
                    }
                    Key::Tile { .. } => {
                        // The view lists tiles row by row, left to right.
                        let mut run = vec![key];
                        while let Some(next) = keys.next_if(|k| next_in_row(run[run.len() - 1], *k) && out.wanted(k)) {
                            run.push(next);
                        }
                        match render_tiles_current(&page, &mut run, strip, |run| out.retain_wanted(run)) {
                            Some(tiles) if tiles.is_empty() => {}
                            Some(tiles) => out.send_all(doc_id, tiles),
                            None => out.send_all(doc_id, run.into_iter().map(Output::Failed)),
                        }
                    }
                }
            }
        }
    }
}

/// Whether `next` is the tile right of `prev`, at the same scale.
fn next_in_row(prev: Key, next: Key) -> bool {
    matches!(
        (prev, next),
        (Key::Tile { scale: s0, tx: x0, ty: y0, .. }, Key::Tile { scale: s1, tx: x1, ty: y1, .. })
            if s0 == s1 && y0 == y1 && x1 == x0 + 1
    )
}

/// Renders a run of adjacent tiles in a row (see [`next_in_row`]) with one draw, sliced into
/// tiles. CoreGraphics walks the whole page's content however small the clip, so a draw per
/// tile cost 1.6-2.8x as much per page (`cargo bench --bench render_spike`).
#[cfg(test)]
fn render_tiles(page: &Page, run: &[Key], strip: &mut Vec<Color32>) -> Option<Vec<Output>> {
    render_tiles_current(page, &mut run.to_vec(), strip, |_| {})
}

fn render_tiles_current(
    page: &Page,
    run: &mut Vec<Key>,
    strip: &mut Vec<Color32>,
    after_draw: impl FnOnce(&mut Vec<Key>),
) -> Option<Vec<Output>> {
    let (Key::Tile { scale, tx, ty, .. }, Some(&Key::Tile { tx: last, .. })) = (run[0], run.last()) else {
        return None;
    };
    let page_px = page_pixels(page.size(), scale);
    let origin = [tx * TILE, ty * TILE];
    let w = ((last + 1) * TILE).min(page_px[0]).checked_sub(origin[0])?;
    let h = TILE.min(page_px[1].checked_sub(origin[1])?);
    let len = (w * h) as usize;
    // A single tile may become the texture itself. Never transfer a wider strip's
    // allocation to it, even if the visible slice would fit.
    let mut single = Vec::new();
    let single_tile = run.len() == 1;
    let strip = if single_tile { &mut single } else { strip };
    if strip.len() < len {
        // Release the previous allocation before requesting a larger one.
        drop(std::mem::take(strip));
        *strip = bytemuck::allocation::zeroed_vec(len);
    }
    // Every pixel lies inside the page. All engines paint the entire clip, including
    // the white background, so a reused strip does not need clearing.
    Bitmap::new(bytemuck::cast_slice_mut(&mut strip[..len]), w, h)?.draw(
        page,
        [page_px[0] as f64, page_px[1] as f64],
        [-(origin[0] as f64), -(origin[1] as f64)],
    )?;
    after_draw(run);
    let [w, h] = [w as usize, h as usize];
    if single_tile && let [key] = *run.as_slice() {
        return Some(vec![Output::Image { key, size: [w, h], pixels: Pixels::tile(single) }]);
    }
    let tile = TILE as usize;
    let tiles = run.iter().map(|&key| {
        let Key::Tile { tx: tile_x, .. } = key else { unreachable!() };
        let x = (tile_x - tx) as usize * tile;
        let tw = tile.min(w - x);
        let pixels = Pixels::from_strip(&strip[..len], w, x, tw);
        Output::Image { key, size: [tw, h], pixels }
    });
    Some(tiles.collect())
}

fn render_thumb(page: &Page, key: Key, width: u32) -> Option<Output> {
    let h = thumb_height(page.size(), width);
    let mut pixels: Vec<Color32> = bytemuck::allocation::zeroed_vec((width * h) as usize);
    Bitmap::new(bytemuck::cast_slice_mut(&mut pixels), width, h)?.draw(page, [width as f64, h as f64], [0.0, 0.0])?;
    Some(Output::Image { key, size: [width as usize, h as usize], pixels: Pixels::tile(pixels) })
}

// TODO(perf): the QOI encode runs on the render thread, delaying tiles for the tab just
// switched to by its duration: ~1.9 ms for a 1512x945 snapshot (measured on x86 Linux;
// likely less on M-series). Low priority; if it shows in the "cycle all tabs" numbers,
// encode on a short-lived thread instead.
fn render_snapshot(doc: &Document, job: &SnapshotJob) -> Option<Vec<u8>> {
    let [w, h] = job.size;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    {
        let bitmap = Bitmap::new(&mut rgba, w, h)?;
        for p in &job.pages {
            let Some(page) = doc.page(p.page) else { continue };
            bitmap.draw(&page, [p.width as f64, p.height as f64], [p.x as f64, p.y as f64])?;
        }
    }
    let mut qoi = qoi::encode_to_vec(&rgba, w, h).ok()?;
    // The encoder allocates for the worst case (5 bytes a pixel, more than uncompressed);
    // snapshots are kept for as long as their tab is in the background.
    qoi.shrink_to_fit();
    Some(qoi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_draw_cancellation_releases_only_cancelled_claims() {
        let shared = (Mutex::new(Queue::default()), Condvar::new());
        let ctx = egui::Context::default();
        let out = Delivery { shared: &shared, ctx: &ctx };
        let keys = [0, 1, 2].map(|tx| Key::Tile { doc: 1, page: 0, scale: 256, tx, ty: 0 });
        {
            let mut q = shared.0.lock().unwrap();
            q.busy.extend(keys);
            q.current.insert(keys[1]);
        }
        let mut run = keys.to_vec();
        out.retain_wanted(&mut run);
        assert_eq!(run, [keys[1]]);
        {
            let mut q = shared.0.lock().unwrap();
            assert_eq!(q.busy.len(), 1);
            assert!(q.busy.contains(&keys[1]));
            assert!(q.busy.insert(keys[0]), "a cancelled tile can be requested again");
        }
        out.send_all(1, run.into_iter().map(Output::Failed));
        let q = shared.0.lock().unwrap();
        assert!(q.busy.contains(&keys[0]));
        assert!(!q.busy.contains(&keys[1]));
        assert!(!q.busy.contains(&keys[2]));
        assert_eq!(q.done.len(), 1);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn post_draw_cancellation_skips_tiles_and_preserves_strip_offsets() {
        let path = std::env::temp_dir().join(format!("lightweight-pdf-cancel-{}.png", std::process::id()));
        let mut rgba = vec![255; 1536 * 4];
        rgba[512 * 4..1024 * 4].as_chunks_mut::<4>().0.fill([255, 0, 0, 255]);
        write_png(path.to_str().unwrap(), &rgba, 1536, 1);
        let doc = Document::open(&path, &Rotations::default()).unwrap();
        std::fs::remove_file(path).unwrap();
        let page = doc.page(0).unwrap();
        let keys = [0, 1, 2].map(|tx| Key::Tile { doc: 1, page: 0, scale: 256, tx, ty: 0 });
        let mut strip = Vec::new();
        let tiles = render_tiles_current(&page, &mut keys.to_vec(), &mut strip, |run| {
            assert_eq!(run.len(), 3);
            run.retain(|key| *key == keys[1]);
        })
        .unwrap();
        assert!(
            matches!(tiles.as_slice(), [Output::Image { key, pixels: Pixels::Solid(Color32::RED), .. }] if *key == keys[1])
        );
        for mut run in [vec![keys[0]], keys.to_vec()] {
            let tiles = render_tiles_current(&page, &mut run, &mut strip, Vec::clear).unwrap();
            assert!(tiles.is_empty());
        }
    }

    #[test]
    fn wanted_queue_reuses_storage_and_replaces_stale_work() {
        let renderer = Renderer { shared: Arc::new((Mutex::new(Queue::default()), Condvar::new())) };
        let key = |page| Key::Thumb { doc: 1, page, width: 100 };
        {
            let mut q = renderer.shared.0.lock().unwrap();
            q.busy.insert(key(1));
            q.done.push(Output::Failed(key(2)));
        }
        renderer.set_wanted(&[key(0), key(1), key(2), key(0), key(3)]);
        let capacity = {
            let q = renderer.shared.0.lock().unwrap();
            assert_eq!(q.wanted.iter().copied().collect::<Vec<_>>(), [key(0), key(3)]);
            assert_eq!(q.current.len(), 4);
            q.wanted.capacity()
        };
        renderer.set_wanted(&[key(3), key(0)]);
        {
            let q = renderer.shared.0.lock().unwrap();
            assert_eq!(q.wanted.iter().copied().collect::<Vec<_>>(), [key(3), key(0)]);
            assert!(!q.current.contains(&key(1)));
            assert_eq!(q.wanted.capacity(), capacity);
        }
        renderer.set_wanted(&[]);
        let q = renderer.shared.0.lock().unwrap();
        assert!(q.current.is_empty());
        assert!(q.wanted.is_empty());
        assert_eq!(q.wanted.capacity(), capacity);
        assert!(q.busy.contains(&key(1)));
    }

    #[test]
    fn in_flight_results_wake_only_the_documents_current_window() {
        let ctx = egui::Context::default();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        ctx.set_request_repaint_callback(move |info| captured.lock().unwrap().push(info.viewport_id));
        let renderer = Renderer { shared: Arc::new((Mutex::new(Queue::default()), Condvar::new())) };
        let first = egui::ViewportId::from_hash_of("first");
        let second = egui::ViewportId::from_hash_of("second");
        renderer.open(1, "unused.pdf".into(), Rotations::default(), first);
        let delivery = Delivery { shared: &renderer.shared, ctx: &ctx };
        let result = || Output::Failed(Key::Thumb { doc: 1, page: 0, width: 100 });
        delivery.send(result());
        // A job started in the first window finishes after its tab was detached.
        renderer.set_viewport(1, second);
        delivery.send_all(1, [result(), result()]);
        assert_eq!(renderer.take_done().len(), 3);
        renderer.forget(1);
        delivery.send(result());
        assert_eq!(*requests.lock().unwrap(), [first, second]);
    }

    fn rgba(pixels: Pixels, size: [usize; 2]) -> Vec<Color32> {
        match pixels {
            Pixels::Solid(color) => vec![color; size[0] * size[1]],
            Pixels::Rgba(p) => p,
            Pixels::Grey(p) => p.into_iter().map(Color32::from_gray).collect(),
        }
    }

    #[test]
    fn strip_tiles_preserve_pixels_across_vector_and_row_boundaries() {
        for width in [1, 15, 16, 17, 31, 32, 33, 511, 512] {
            let stride = width + 5;
            let mut strip = vec![Color32::RED; stride * 3];
            let tile = |strip: &[Color32]| Pixels::from_strip(strip, stride, 3, width);
            for row in strip.chunks_exact_mut(stride) {
                row[3..3 + width].fill(Color32::BLUE);
            }
            assert!(matches!(tile(&strip), Pixels::Solid(Color32::BLUE)));
            let mut expected: Vec<_> = (0..width * 3).map(|i| Color32::from_gray(i as u8)).collect();
            for (row, src) in strip.chunks_exact_mut(stride).zip(expected.chunks_exact(width)) {
                row[3..3 + width].copy_from_slice(src);
            }
            let Pixels::Grey(bytes) = tile(&strip) else { panic!("expected grey") };
            assert_eq!(bytes, expected.iter().map(Color32::r).collect::<Vec<_>>());
            for odd in [Color32::RED, Color32::from_rgba_premultiplied(1, 1, 1, 254)] {
                strip[2 * stride + 3 + width - 1] = odd;
                *expected.last_mut().unwrap() = odd;
                let Pixels::Rgba(pixels) = tile(&strip) else { panic!("expected RGBA") };
                assert_eq!(pixels, expected);
            }
        }
    }

    fn write_png(path: &str, rgba: &[u8], w: u32, h: u32) {
        let mut enc = png::Encoder::new(std::fs::File::create(path).unwrap(), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.write_header().unwrap().write_image_data(rgba).unwrap();
    }

    #[test]
    fn a_tab_has_at_most_one_snapshot_queued() {
        let job = |doc| Arc::new(SnapshotJob { doc, size: [1, 1], pages: vec![] });
        let mut q = Queue::default();
        q.control.push_back(Control::Open(1));
        // Flipping between two tabs: each switch snapshots the one left.
        for _ in 0..20 {
            q.queue_snapshot(job(1));
            q.queue_snapshot(job(2));
        }
        q.control.push_back(Control::Outline(1));
        let queued: Vec<_> = q
            .control
            .iter()
            .map(|c| match c {
                Control::Open(_) => "open",
                Control::Snapshot(job) if job.doc == 1 => "snapshot 1",
                Control::Snapshot(_) => "snapshot 2",
                Control::Outline(_) => "outline",
            })
            .collect();
        assert_eq!(queued, ["open", "snapshot 1", "snapshot 2", "outline"]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn recycled_strip_is_fully_painted_even_under_transparent_images() {
        let path = std::env::temp_dir().join(format!("lightweight-pdf-strip-{}.png", std::process::id()));
        write_png(path.to_str().unwrap(), &[0; 513 * 3 * 4], 513, 3);
        let doc = Document::open(&path, &Rotations::default()).unwrap();
        std::fs::remove_file(path).unwrap();
        let page = doc.page(0).unwrap();
        let row = [0, 1].map(|tx| Key::Tile { doc: 1, page: 0, scale: scale_key(1.0), tx, ty: 0 });
        let mut strip = vec![Color32::RED; 1024 * 4];
        let ptr = strip.as_ptr();
        let tiles = render_tiles(&page, &row, &mut strip).unwrap();
        assert_eq!(strip.as_ptr(), ptr);
        assert_eq!(tiles.len(), 2);
        for tile in tiles {
            assert!(matches!(tile, Output::Image { pixels: Pixels::Solid(Color32::WHITE), .. }));
        }
    }

    /// An already opened image supplies its first render without reopening its file.
    #[cfg(target_os = "macos")]
    #[test]
    fn opened_image_is_kept_for_its_first_render() {
        let path = std::env::temp_dir().join(format!("lightweight-pdf-kept-image-{}.png", std::process::id()));
        write_png(path.to_str().unwrap(), &[255, 0, 0, 255].repeat(16 * 16), 16, 16);
        let renderer = Renderer::spawn(egui::Context::default(), 1, 32);
        renderer.open(1, path.clone(), Rotations::default(), egui::ViewportId::ROOT);
        let wait = |renderer: &Renderer| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let outputs = renderer.take_done();
                if !outputs.is_empty() {
                    return outputs;
                }
                assert!(std::time::Instant::now() < deadline, "render worker timed out");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        assert!(matches!(&wait(&renderer)[0], Output::Opened { result: Ok(_), .. }));
        // The decode is now independent of the original file. Reopening would fail.
        std::fs::remove_file(path).unwrap();
        renderer.set_wanted(&[Key::Tile { doc: 1, page: 0, scale: 256, tx: 0, ty: 0 }]);
        assert!(matches!(&wait(&renderer)[0], Output::Image { .. }));
    }

    /// Headless render check: `RENDER_TEST_PDF=<pdf> RENDER_TEST_OUT=<dir> cargo test`.
    #[test]
    fn renders_tiles_thumbs_and_snapshots() {
        let (Ok(pdf), Ok(out)) = (std::env::var("RENDER_TEST_PDF"), std::env::var("RENDER_TEST_OUT")) else {
            return;
        };
        let document = Document::open(std::path::Path::new(&pdf), &Rotations::default()).expect("open");
        let entries = document.outline();
        println!("outline: {} entries", entries.len());
        for e in entries.iter().take(4) {
            println!("  {}{} -> {:?}", "  ".repeat(e.depth), e.title, e.target);
        }
        let with_links = (0..document.page_count().min(60)).find_map(|p| {
            let links = document.page(p)?.links();
            (!links.is_empty()).then_some((p, links))
        });
        if let Some((p, links)) = with_links {
            println!("page {} has {} links, e.g. {:?}", p + 1, links.len(), links[0]);
            assert!(
                links.iter().all(|l| l.rect.min.x >= -0.01 && l.rect.max.y <= 1.01),
                "link rects should be page fractions"
            );
        }
        let page = document.page(1).expect("page");
        println!("page size {:?}", page.size());

        let tile = |scale, tx, ty| Key::Tile { doc: 0, page: 1, scale: scale_key(scale), tx, ty };
        let row = [tile(2.0, 0, 1), tile(2.0, 1, 1), tile(2.0, 2, 1)];
        let mut images = render_tiles(&page, &[tile(0.8, 0, 0)], &mut Vec::new()).expect("render tile");
        // Poison a larger recycled buffer to catch stale pixels and incorrect slicing.
        let mut scratch = vec![Color32::RED; 4 * TILE as usize * TILE as usize];
        images.extend(render_tiles(&page, &row, &mut scratch).expect("render row"));
        images.push(render_thumb(&page, Key::Thumb { doc: 0, page: 1, width: 108 }, 108).expect("render thumb"));
        for image in images {
            let Output::Image { key, size, pixels } = image else { panic!("not an image") };
            let pixels = rgba(pixels, size);
            if row.contains(&key)
                && let Some(Output::Image { pixels: alone, .. }) =
                    render_tiles(&page, &[key], &mut Vec::new()).and_then(|t| t.into_iter().next())
            {
                let alone = rgba(alone, size);
                // Image resampling rounds differently by a level, and a lone tile's clip can
                // shade a few edge pixels, so allow that much.
                let off = pixels.iter().zip(&alone).filter(|(a, b)| (0..4).any(|i| a[i].abs_diff(b[i]) > 1)).count();
                assert!(
                    off * 10_000 <= pixels.len(),
                    "{key:?}: {off} pixels differ between its row and it drawn alone"
                );
            }
            let rgba: &[u8] = bytemuck::cast_slice(&pixels);
            let name = match key {
                Key::Tile { scale, tx, ty, .. } => format!("tile_{scale}_{tx}_{ty}"),
                Key::Size { .. } | Key::Thumb { .. } | Key::Links { .. } => "thumb".into(),
            };
            write_png(&format!("{out}/{name}.png"), rgba, size[0] as u32, size[1] as u32);
        }

        let job = SnapshotJob {
            doc: 0,
            size: [700, 500],
            pages: vec![
                SnapshotPage { page: 0, x: 20, y: -200, width: 576, height: 432 },
                SnapshotPage { page: 1, x: 20, y: 244, width: 576, height: 432 },
            ],
        };
        let size = job.size;
        let Some(qoi) = render_snapshot(&document, &job) else { panic!("snapshot") };
        let (_, rgba) = qoi::decode_to_vec(&qoi).unwrap();
        println!("snapshot qoi {} KB (raw {} KB)", qoi.len() / 1024, rgba.len() / 1024);
        write_png(&format!("{out}/snapshot.png"), &rgba, size[0], size[1]);
    }
}
