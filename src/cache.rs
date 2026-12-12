//! GPU texture cache shared by all tabs, bounded by a byte budget.
//!
//! Entries a window used in its latest frame are never evicted, however long ago that frame
//! was (a window only draws when something in it changes), nor are tiles a window is still
//! waiting for: any window's frame can take in another window's tiles, which that window
//! only draws on its next frame. Everything else is evicted least-recently-used first once
//! the budget is exceeded.

use eframe::egui::ahash::{HashMap, HashSet};

use crate::grey::{Image, Texture};
use crate::renderer::{DocId, Key};

struct Entry {
    texture: Texture,
    bytes: usize,
    last_used: u64,
    /// The latest frame of each window that used this entry, as (window, frame).
    used_by: Vec<(u64, u64)>,
}

pub struct TextureCache {
    entries: HashMap<Key, Entry>,
    bytes: usize,
    budget: usize,
    frame: u64,
    /// The window drawing now, by serial.
    window: u64,
    previous_frame: u64,
    changed: bool,
    trim_at: Option<f64>,
    /// The latest frame of each open window, as (window serial, frame). An entry that window
    /// used in that frame is what it shows. A handful of windows at most, so a list.
    latest: Vec<(u64, u64)>,
}

impl TextureCache {
    /// Minimum budget charge for a tile represented entirely by its cache entry.
    pub const ENTRY_BYTES: usize = size_of::<(Key, Entry)>();

    pub fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::default(),
            bytes: 0,
            budget,
            frame: 0,
            window: 0,
            previous_frame: 0,
            changed: false,
            trim_at: None,
            latest: Vec::new(),
        }
    }

    /// Starts a frame of the window with this serial, replacing what it last showed.
    pub fn begin_frame(&mut self, window: u64) {
        self.frame += 1;
        self.window = window;
        self.previous_frame = match self.latest.iter_mut().find(|(w, _)| *w == window) {
            Some(latest) => std::mem::replace(&mut latest.1, self.frame),
            None => {
                self.latest.push((window, self.frame));
                0
            }
        };
    }

    /// Stops protecting what a closed window showed.
    pub fn forget_window(&mut self, window: u64) {
        self.latest.retain(|(w, _)| *w != window);
        for e in self.entries.values_mut() {
            e.used_by.retain(|(w, _)| *w != window);
        }
    }

    pub fn set_budget(&mut self, budget: usize) {
        self.changed |= self.budget != budget;
        self.budget = budget;
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    /// Returns the texture and marks it as shown by the window drawing now.
    pub fn get(&mut self, key: &Key) -> Option<Image> {
        let entry = self.entries.get_mut(key)?;
        entry.last_used = self.frame;
        // One hash lookup per tile per frame: what a window shows is recorded on the entry
        // rather than in a set per window.
        match entry.used_by.iter_mut().find(|(w, _)| *w == self.window) {
            Some(used) => {
                self.changed |= used.1 != self.previous_frame && used.1 != self.frame;
                used.1 = self.frame;
            }
            None => {
                self.changed = true;
                entry.used_by.push((self.window, self.frame));
            }
        }
        Some(entry.texture.image())
    }

    pub fn contains(&self, key: &Key) -> bool {
        self.entries.contains_key(key)
    }

    /// Returns the texture without protecting it from eviction.
    pub fn peek(&self, key: &Key) -> Option<Image> {
        self.entries.get(key).map(|e| e.texture.image())
    }

    pub fn insert(&mut self, key: Key, texture: Texture, bytes: usize) {
        self.changed = true;
        let entry = Entry { texture, bytes, last_used: self.frame, used_by: Vec::new() };
        self.bytes += bytes;
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= old.bytes;
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Key) -> bool) {
        let bytes = &mut self.bytes;
        self.entries.retain(|k, e| {
            let kept = keep(k);
            if !kept {
                *bytes -= e.bytes;
            }
            kept
        });
    }

    pub fn evict_doc(&mut self, doc: DocId) {
        self.retain(|k| k.doc() != doc);
    }

    /// After five seconds without using a new tile, trim once. Redrawing the
    /// same viewport (caret, mouse motion) shouldn't keep old pages resident.
    /// Return the next wakeup and the target for this frame only.
    pub fn idle_target(&mut self, now: f64, enabled: bool) -> (Option<f64>, usize) {
        let changed = std::mem::take(&mut self.changed);
        if !enabled || self.bytes <= self.budget / 2 {
            self.trim_at = None;
        } else if changed {
            self.trim_at = Some(now + 5.0);
        }
        if let Some(deadline) = self.trim_at {
            if now >= deadline {
                self.trim_at = None;
                return (None, self.budget / 2);
            }
            return (Some(deadline - now), self.budget);
        }
        (None, self.budget)
    }

    /// Evicts down to the budget, sparing what each window showed in its latest frame and
    /// the `awaited` keys it asked for then; returns the documents that lost entries.
    pub fn trim(&mut self, target: usize, awaited: &HashSet<Key>) -> Vec<DocId> {
        let mut evicted = Vec::new();
        if self.bytes <= target {
            return evicted;
        }
        // Pairs from frames a window has since redrawn no longer protect anything.
        let latest = &self.latest;
        let mut candidates: Vec<(u64, Key)> = Vec::new();
        for (k, e) in self.entries.iter_mut() {
            e.used_by.retain(|used| latest.contains(used));
            if e.used_by.is_empty() && !awaited.contains(k) {
                candidates.push((e.last_used, *k));
            }
        }
        candidates.sort_unstable_by_key(|(used, _)| *used);
        for (_, key) in candidates {
            if self.bytes <= target {
                break;
            }
            if let Some(e) = self.entries.remove(&key) {
                self.bytes -= e.bytes;
                evicted.push(key.doc());
            }
        }
        evicted
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{ColorImage, Context, TextureOptions};

    use super::*;

    fn tile(doc: DocId, page: u32) -> Key {
        Key::Tile { doc, page, scale: 100, tx: 0, ty: 0 }
    }

    fn insert(cache: &mut TextureCache, ctx: &Context, key: Key) {
        let texture = ctx.load_texture("t", ColorImage::filled([1, 1], Default::default()), TextureOptions::LINEAR);
        cache.insert(key, Texture::Egui(texture), 1);
    }

    #[test]
    fn idle_trim_protects_both_windows_and_pending_tiles_then_allows_growth() {
        let ctx = Context::default();
        let mut cache = TextureCache::new(6);
        cache.begin_frame(1);
        for p in 0..5 {
            insert(&mut cache, &ctx, tile(1, p));
        }
        cache.get(&tile(1, 4));
        cache.begin_frame(2);
        insert(&mut cache, &ctx, tile(2, 0));
        cache.get(&tile(2, 0));
        assert_eq!(cache.idle_target(0.0, true), (Some(5.0), 6));
        cache.begin_frame(1);
        cache.get(&tile(1, 4));
        assert_eq!(cache.idle_target(4.0, true), (Some(1.0), 6));
        cache.begin_frame(1);
        cache.get(&tile(1, 3));
        assert_eq!(cache.idle_target(4.5, true), (Some(5.0), 6));
        let (delay, target) = cache.idle_target(9.5, true);
        assert_eq!((delay, target), (None, 3));
        cache.trim(target, &HashSet::from_iter([tile(1, 0)]));
        assert_eq!(cache.bytes(), 3);
        for key in [tile(1, 0), tile(1, 3), tile(2, 0)] {
            assert!(cache.contains(&key));
        }
        assert_eq!(cache.idle_target(10.0, true), (None, 6));
        insert(&mut cache, &ctx, tile(1, 1));
        assert_eq!(cache.idle_target(11.0, true), (Some(5.0), 6));
        assert_eq!(cache.idle_target(17.0, false), (None, 6));
    }

    /// A window that stops drawing keeps what it shows, but no longer stops other windows'
    /// old tiles from being evicted.
    #[test]
    fn idle_window_protects_only_what_it_shows() {
        let ctx = Context::default();
        let mut cache = TextureCache::new(3);
        cache.begin_frame(1);
        insert(&mut cache, &ctx, tile(1, 0));
        cache.get(&tile(1, 0));

        // Window 2 scrolls through ten pages while window 1 draws nothing.
        for page in 0..10 {
            cache.begin_frame(2);
            insert(&mut cache, &ctx, tile(2, page));
            cache.get(&tile(2, page));
            cache.trim(cache.budget(), &HashSet::default());
            assert!(cache.bytes() <= 3, "{} bytes over a budget of 3 at page {page}", cache.bytes());
        }
        assert!(cache.contains(&tile(1, 0)), "idle window's tile was evicted");
        assert!(cache.contains(&tile(2, 9)), "visible tile was evicted");

        cache.forget_window(1);
        cache.set_budget(1);
        cache.trim(cache.budget(), &HashSet::default());
        assert!(!cache.contains(&tile(1, 0)), "closed window's tile is still protected");
        assert!(cache.contains(&tile(2, 9)));
    }

    /// A tile rendered for a window arrives during another window's frame, which trims the
    /// cache before the window it's for draws again.
    #[test]
    fn awaited_tile_survives_until_drawn() {
        let ctx = Context::default();
        let mut cache = TextureCache::new(1);
        // Window 2 shows a tile and waits for another; window 1's tile fills the budget.
        cache.begin_frame(2);
        insert(&mut cache, &ctx, tile(2, 0));
        cache.get(&tile(2, 0));
        let awaited = HashSet::from_iter([tile(2, 1)]);
        cache.begin_frame(1);
        insert(&mut cache, &ctx, tile(1, 0));
        cache.get(&tile(1, 0));

        // The awaited tile arrives during window 1's frame.
        insert(&mut cache, &ctx, tile(2, 1));
        cache.trim(cache.budget(), &awaited);
        assert!(cache.contains(&tile(2, 1)), "awaited tile was evicted before its window drew it");

        // Window 2 draws it; its request is no longer outstanding.
        cache.begin_frame(2);
        cache.get(&tile(2, 1));
        cache.trim(cache.budget(), &HashSet::default());
        assert!(cache.contains(&tile(2, 1)));
        assert!(!cache.contains(&tile(2, 0)), "tile window 2 no longer shows was kept");
    }
}
