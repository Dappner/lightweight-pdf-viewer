//! User settings and paths for the app's persistent files.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::annotate;
use crate::memory::Memory;
use crate::search_index::{self, Limits, Store};
use crate::sidebar;
use crate::text_boxes;

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub sidebar_width: f32,
    /// Reopen the last session's windows and tabs at launch.
    pub restore_tabs: bool,
    /// The windows open when the app last changed them, the main one first.
    pub windows: Vec<SavedWindow>,
    /// How much to keep in memory to make scrolling and going back fast.
    pub memory: Memory,
    /// How much searched text to keep on disk, so searching a document again is fast.
    pub search_cache: Limits,
    /// What annotate mode's new highlights and text boxes look like.
    pub annotate: annotate::Style,
    /// Where searched text is saved; `None` doesn't save it (tests, benchmarks).
    #[serde(skip)]
    pub search_cache_dir: Option<PathBuf>,
    /// Where text boxes not yet saved into their PDFs are kept; `None` keeps them in memory
    /// only (tests, benchmarks).
    #[serde(skip)]
    pub text_boxes_dir: Option<PathBuf>,
    /// Where the settings are saved; `None` keeps them in memory only (tests, benchmarks).
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sidebar_width: sidebar::DEFAULT_WIDTH,
            restore_tabs: true,
            windows: Vec::new(),
            memory: Memory::default(),
            search_cache: Limits::default(),
            annotate: annotate::Style::default(),
            search_cache_dir: None,
            text_boxes_dir: None,
            path: None,
        }
    }
}

/// A window's tabs, active tab, sidebar visibility, and position.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWindow {
    pub tabs: Vec<PathBuf>,
    pub active: usize,
    /// Whether the sidebar is expanded in this window.
    pub sidebar: bool,
    /// Screen position of the window's top-left corner and the size of its content, in points.
    pub frame: Option<[f32; 4]>,
}

impl Default for SavedWindow {
    fn default() -> Self {
        Self { tabs: Vec::new(), active: 0, sidebar: true, frame: None }
    }
}

impl Config {
    /// Loads the user's settings.
    pub fn load() -> Self {
        #[cfg(target_os = "linux")]
        let path = xdg_dir("XDG_CONFIG_HOME", ".config").map(|dir| dir.join("config.json"));
        #[cfg(not(target_os = "linux"))]
        let path = support_file("config.json");
        let mut config = path.map_or_else(Self::default, Self::load_from);
        config.search_cache_dir = search_index::user_dir();
        config.text_boxes_dir = text_boxes::dir();
        config
    }

    /// Where searches save page text, unless that's turned off.
    pub fn search_store(&self) -> Option<Store> {
        let dir = self.search_cache_dir.clone()?;
        (self.search_cache.max_mb > 0).then_some(Store { dir, limits: self.search_cache })
    }

    /// Loads settings saved at `path`, falling back to defaults if the file is missing or invalid.
    pub fn load_from(path: PathBuf) -> Self {
        let mut config: Self = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                // Keep the unreadable file; the next save() would otherwise overwrite it for good.
                let _ = std::fs::copy(&path, path.with_extension("json.bad"));
                Self::default()
            }),
            Err(_) => Self::default(),
        };
        config.sidebar_width = sidebar::clamp_width(config.sidebar_width);
        config.path = Some(path);
        config
    }

    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        let Ok(json) = serde_json::to_vec_pretty(self) else { return };
        write_atomically(path, &json);
    }
}

/// A file in the user's application state directory.
pub(crate) fn support_file(name: &str) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    let dir = xdg_dir("XDG_STATE_HOME", ".local/state")?;
    #[cfg(not(target_os = "linux"))]
    let dir = PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/Lightweight PDF");
    Some(dir.join(name))
}

#[cfg(target_os = "linux")]
pub(crate) fn xdg_dir(variable: &str, fallback: &str) -> Option<PathBuf> {
    let base = std::env::var_os(variable).map(PathBuf::from).filter(|path| path.is_absolute()).or_else(|| {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        home.is_absolute().then(|| home.join(fallback))
    })?;
    Some(base.join("lightweight-pdf-viewer"))
}

/// Writes through a temporary file and a rename, so a crash never leaves a half-written file.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> bool {
    if let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_err()
    {
        return false;
    }
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, bytes).is_ok() && std::fs::rename(&temp, path).is_ok()
}
