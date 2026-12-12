//! Notices when the file of a tab on screen changes on disk, so the tab can show it as it
//! now is: a PDF rebuilt by LaTeX or Typst, exported again, or saved from another app.
//!
//! One thread looks at the files of the tabs showing, once every [`INTERVAL`]: a `stat` each,
//! and no redraw unless one changed. With no tab showing it sleeps until one is. Background
//! tabs aren't watched; one that changed is caught when it is shown again.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, ViewportId};

use crate::renderer::DocId;

const INTERVAL: Duration = Duration::from_secs(1);
/// A changed file is taken to be whole once it has looked the same this long, so a PDF still
/// being written isn't opened half done.
const SETTLED: Duration = Duration::from_secs(1);
/// The same for a file last written longer ago than [`SETTLED`], as one that changed while
/// its tab was in the background mostly is: it has only to look the same twice. Once isn't
/// enough, as a file being replaced can be seen emptied but not yet dated anew.
const SETTLED_OLD: Duration = Duration::from_millis(150);

/// What tells one version of a file from the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stamp {
    modified: SystemTime,
    len: u64,
}

/// `path` as it is on disk now; `None` if it can't be read or is empty.
pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    // An empty file is one about to be written.
    (meta.len() > 0).then_some(Stamp { modified: meta.modified().ok()?, len: meta.len() })
}

/// A tab showing: its file, the version of it the tab shows, and the window to redraw.
#[derive(Clone, PartialEq)]
pub struct Watched {
    pub doc: DocId,
    pub path: PathBuf,
    pub stamp: Option<Stamp>,
    pub viewport: ViewportId,
}

#[derive(Default)]
struct State {
    files: Vec<Watched>,
    /// A newer version of each file that may still be changing, and when it was first seen.
    seen: Vec<(DocId, Stamp, Instant)>,
    changed: Vec<DocId>,
    closed: bool,
}

pub struct Watcher {
    shared: Arc<(Mutex<State>, Condvar)>,
}

impl Watcher {
    pub fn spawn(ctx: egui::Context) -> Self {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let thread = shared.clone();
        // Without the thread nothing reloads by itself, which the app can do without.
        let _ = std::thread::Builder::new().name("watch".into()).spawn(move || watch(&thread, &ctx));
        Self { shared }
    }

    /// Sets the tabs to watch, and looks at them right away. Call only when they change.
    pub fn set(&self, files: Vec<Watched>) {
        let (lock, wake) = &*self.shared;
        let state = &mut *lock.lock().unwrap();
        // What was found out about a tab holds only for the version it showed then.
        let same = |doc: DocId| files.iter().any(|f| f.doc == doc && state.files.contains(f));
        let seen = state.seen.iter().copied().filter(|(doc, ..)| same(*doc)).collect();
        let changed = state.changed.iter().copied().filter(|doc| same(*doc)).collect();
        (state.seen, state.changed, state.files) = (seen, changed, files);
        wake.notify_all();
    }

    /// The tabs whose files have changed since the version they show.
    pub fn changed(&self) -> Vec<DocId> {
        self.shared.0.lock().unwrap().changed.clone()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        lock.lock().unwrap().closed = true;
        wake.notify_all();
    }
}

fn watch(shared: &(Mutex<State>, Condvar), ctx: &egui::Context) {
    let (lock, wake) = shared;
    let mut state = lock.lock().unwrap();
    loop {
        while state.files.is_empty() && !state.closed {
            state = wake.wait(state).unwrap();
        }
        if state.closed {
            return;
        }
        let files = state.files.clone();
        drop(state);
        // Unlocked: a file on a volume that has gone away can take long to answer.
        let now: Vec<Option<Stamp>> = files.iter().map(|f| stamp(&f.path)).collect();
        let time = SystemTime::now();

        let mut repaint = Vec::new();
        let mut wait = INTERVAL;
        state = lock.lock().unwrap();
        if state.closed {
            return;
        }
        // Set anew meanwhile: these answers are for other versions.
        if state.files != files {
            continue;
        }
        for (file, now) in files.iter().zip(now) {
            let first = state.seen.iter().find(|(doc, ..)| *doc == file.doc).copied();
            state.seen.retain(|(doc, ..)| *doc != file.doc);
            // A missing file is left alone: apps save by replacing the file, and rendering
            // says so if it is gone for good.
            let Some(now) = now.filter(|now| Some(*now) != file.stamp) else { continue };
            // How long it has looked as it does now.
            let since = first.filter(|(_, stamp, _)| *stamp == now).map_or_else(Instant::now, |(.., at)| at);
            let old = time.duration_since(now.modified).is_ok_and(|age| age >= SETTLED);
            let needed = if old { SETTLED_OLD } else { SETTLED };
            let settled = since.elapsed() >= needed;
            if !settled {
                state.seen.push((file.doc, now, since));
                wait = wait.min(needed);
            } else if !state.changed.contains(&file.doc) {
                state.changed.push(file.doc);
                repaint.push(file.viewport);
            }
        }
        if !repaint.is_empty() {
            // Unlocked, as the other workers ask for repaints.
            drop(state);
            for viewport in repaint {
                ctx.request_repaint_of(viewport);
            }
            state = lock.lock().unwrap();
            if state.files != files || state.closed {
                continue;
            }
        }
        state = wake.wait_timeout(state, wait).unwrap().0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(watcher: &Watcher, changed: &[DocId]) {
        let start = std::time::Instant::now();
        while watcher.changed() != changed {
            assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {changed:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn reports_a_file_once_it_changes_and_until_it_is_shown_anew() {
        let path = std::env::temp_dir().join(format!("lightweight-pdf-watch-{}.pdf", std::process::id()));
        std::fs::write(&path, b"one").unwrap();
        let watcher = Watcher::spawn(egui::Context::default());
        let watched = |doc| Watched { doc, path: path.clone(), stamp: stamp(&path), viewport: ViewportId::ROOT };
        watcher.set(vec![watched(7)]);
        std::thread::sleep(Duration::from_millis(50));
        assert!(watcher.changed().is_empty());

        std::fs::write(&path, b"three").unwrap();
        wait_for(&watcher, &[7]);
        // The tab reopens the file as a new document, showing the new version.
        watcher.set(vec![watched(8)]);
        assert!(watcher.changed().is_empty());
        let first = stamp(&path);

        // A file just written may still be growing: looking again early doesn't make it whole.
        std::fs::write(&path, b"growing").unwrap();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(400) {
            // Another window's tab changes; this one's stays as it was told.
            let stamp = stamp(&path);
            let file = Watched { doc: 8, path: path.clone(), stamp: first, viewport: ViewportId::ROOT };
            assert_ne!(stamp, first);
            watcher.set(vec![file.clone(), Watched { doc: 20, path: "/nonexistent/a.pdf".into(), ..file.clone() }]);
            watcher.set(vec![file.clone(), Watched { doc: 21, path: "/nonexistent/b.pdf".into(), ..file }]);
            assert!(watcher.changed().is_empty(), "reported {:?} after writing", start.elapsed());
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::remove_file(&path).unwrap();

        // A file that was missing counts as changed once it is there.
        watcher.set(vec![watched(9)]);
        std::thread::sleep(Duration::from_millis(50));
        assert!(watcher.changed().is_empty());
        std::fs::write(&path, b"back").unwrap();
        wait_for(&watcher, &[9]);
        let _ = std::fs::remove_file(path);
    }
}
