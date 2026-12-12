//! Stand-ins for the macOS menu bar, Finder, and title bar integrations on other platforms.

pub mod finder {
    use std::path::PathBuf;

    use eframe::egui;

    pub fn install() {}

    pub fn set_context(_ctx: &egui::Context) {}

    pub fn take() -> Vec<PathBuf> {
        Vec::new()
    }
}

pub mod menu {
    use eframe::egui;

    use crate::app::Command;
    use crate::layout::PageLayout;

    pub fn set_layout(_layout: Option<PageLayout>) {}

    pub fn set_annotating(_on: bool) {}

    pub fn set_unsaved(_unsaved: bool) {}

    pub fn set_tabs(_tabs: usize) {}

    pub fn set_retraceable(_retraceable: (bool, bool)) {}

    pub fn take() -> Vec<Command> {
        Vec::new()
    }

    pub fn install(_ctx: &egui::Context) {}
}

pub mod titlebar {
    pub fn install() {}

    pub fn drag_pointer() -> Option<(eframe::egui::Pos2, bool)> {
        None
    }
}

/// Files picked in an Open dialog.
#[cfg(not(target_os = "linux"))]
pub fn pick_documents() -> Vec<std::path::PathBuf> {
    Vec::new()
}
