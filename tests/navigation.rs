//! Headless checks of keyboard navigation through a real (generated) PDF.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Key, Modifiers, RawInput, Rect, ViewportId, ViewportInfo, pos2, vec2};
use lightweight_pdf_viewer::app::{App, Command, Stats};
use lightweight_pdf_viewer::{config::Config, history::History};

/// Writes a PDF of `pages` blank US Letter pages and returns its path.
fn blank_pdf(name: &str, pages: usize) -> PathBuf {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Count {pages} /Kids [{}] >>",
            (0..pages).map(|i| format!("{} 0 R", i + 4)).collect::<Vec<_>>().join(" ")
        ),
        "<< /Length 0 >>\nstream\n\nendstream".to_string(),
    ];
    objects.extend(
        (0..pages).map(|_| "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 3 0 R >>".to_string()),
    );
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).bytes());
    }
    let xref = pdf.len();
    pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        pdf.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    pdf.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).bytes());
    let path = std::env::temp_dir().join(format!("lightweight-pdf-viewer-{}-{name}.pdf", std::process::id()));
    std::fs::write(&path, pdf).unwrap();
    path
}

struct Harness {
    ctx: egui::Context,
    app: App,
    time: f64,
    focused: bool,
}

impl Harness {
    fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let app = App::new(&ctx, Config::default(), History::default(), Vec::new());
        Self { ctx, app, time: 0.0, focused: true }
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        raw.viewports.insert(
            ViewportId::ROOT,
            ViewportInfo { native_pixels_per_point: Some(1.0), focused: Some(self.focused), ..Default::default() },
        );
        let app = &mut self.app;
        let output = self.ctx.run(raw, |ctx| app.ui(ctx));
        for (id, viewport) in output.viewport_output {
            let Some(callback) = viewport.viewport_ui_cb else { continue };
            let mut raw = RawInput {
                viewport_id: id,
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0))),
                time: Some(self.time),
                ..Default::default()
            };
            raw.viewports.insert(
                id,
                ViewportInfo { native_pixels_per_point: Some(1.0), focused: Some(self.focused), ..Default::default() },
            );
            let _ = self.ctx.run(raw, |ctx| callback(ctx));
        }
    }

    fn press(&mut self, key: Key) {
        self.press_with(key, Modifiers::NONE);
    }

    fn press_with(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
        // The scroll lands on the next frame.
        self.frame(vec![]);
    }

    fn wait(&mut self, done: impl Fn(&Stats) -> bool) {
        let start = Instant::now();
        while !done(&self.app.stats()) {
            let s = self.app.stats();
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timed out: rotation {} pages {} ready {} tabs {}",
                s.rotation,
                s.page_count,
                s.ready,
                s.tabs
            );
            self.frame(vec![]);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn jumps_and_rotation_resolve_unseen_pages_of_a_long_mixed_document() {
    let path = blank_pdf("mixed-sizes", 300);
    let mut pdf = lopdf::Document::load(&path).unwrap();
    let pages = pdf.get_pages();
    for (number, width, height) in [(150, 1200, 420), (151, 400, 940), (300, 960, 1200)] {
        let page = pdf.get_object_mut(pages[&number]).unwrap().as_dict_mut().unwrap();
        page.set("MediaBox", vec![0.into(), 0.into(), width.into(), height.into()]);
    }
    pdf.save(&path).unwrap();
    let mut h = Harness::new();
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 300 && s.ready);
    h.press(Key::End);
    h.wait(|s| s.current_page == 299 && s.ready);
    h.app.run(&h.ctx, 0, Command::GoToPage);
    h.frame(vec![]);
    h.frame(vec![Event::Text("150".into())]);
    h.press(Key::Enter);
    h.wait(|s| s.current_page == 149 && s.ready);
    h.press_with(Key::R, Modifiers::COMMAND);
    h.wait(|s| s.rotation == 90 && s.current_page == 149 && s.ready);
    h.press(Key::Home);
    h.wait(|s| s.current_page == 0 && s.ready);
    std::fs::remove_file(path).unwrap();
}

/// Home lands on the first page; paging down from there must move the current page on.
#[test]
fn paging_down_after_home_updates_the_current_page() {
    let path = blank_pdf("paging", 6);
    let mut h = Harness::new();
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 6);
    h.frame(vec![]);

    h.press(Key::Home);
    assert_eq!(h.app.stats().current_page, 0);
    for _ in 0..4 {
        h.press(Key::PageDown);
    }
    let page = h.app.stats().current_page;
    let _ = std::fs::remove_file(path);
    assert!(page > 0, "still on page {page} after four page-downs");
}

/// Rotating keeps the page at the top of the window, as reopening does, also when turned
/// again before the last turn loaded; the file reopens turned the way it was left.
#[test]
fn rotation_keeps_the_page_and_is_remembered() {
    let path = blank_pdf("rotation", 6);
    let mut h = Harness::new();
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 6);
    h.frame(vec![]);
    // To the top of page 3, which is then both the current page and the one at the top.
    for _ in 0..3 {
        h.press(Key::ArrowRight);
    }
    let page = h.app.stats().current_page;
    assert_eq!(page, 3);

    h.press_with(Key::R, Modifiers::COMMAND);
    h.wait(|s| s.rotation == 90 && s.page_count == 6 && s.ready);
    assert_eq!(h.app.stats().current_page, page);
    h.press_with(Key::L, Modifiers::COMMAND);
    h.press_with(Key::L, Modifiers::COMMAND);
    h.wait(|s| s.rotation == 270 && s.page_count == 6 && s.ready);
    assert_eq!(h.app.stats().current_page, page);

    h.press_with(Key::W, Modifiers::COMMAND);
    h.wait(|s| s.tabs == 0);
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 6 && s.ready);
    let stats = h.app.stats();
    let _ = std::fs::remove_file(path);
    assert_eq!(stats.rotation, 270);
    assert_eq!(stats.current_page, page);
}

/// The right-click menu's "Rotate This Page" turns one page; rotating all turns the rest
/// alike and keeps that page a quarter ahead. Both are remembered.
#[test]
fn single_pages_rotate_alone() {
    let path = blank_pdf("page-rotation", 6);
    let mut h = Harness::new();
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 6);
    h.frame(vec![]);
    for _ in 0..3 {
        h.press(Key::ArrowRight);
    }
    assert_eq!(h.app.stats().current_page, 3);

    h.app.run(&h.ctx, 0, Command::RotatePage { page: 3, clockwise: true });
    h.wait(|s| s.page_count == 6 && s.ready);
    assert_eq!(h.app.stats().rotation, 90);
    h.press(Key::ArrowLeft);
    assert_eq!((h.app.stats().current_page, h.app.stats().rotation), (2, 0));

    h.press_with(Key::R, Modifiers::COMMAND);
    h.wait(|s| s.page_count == 6 && s.ready && s.rotation == 90);
    h.press(Key::ArrowRight);
    assert_eq!((h.app.stats().current_page, h.app.stats().rotation), (3, 180));

    h.press_with(Key::W, Modifiers::COMMAND);
    h.wait(|s| s.tabs == 0);
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 6 && s.ready);
    let stats = h.app.stats();
    let _ = std::fs::remove_file(path);
    assert_eq!((stats.current_page, stats.rotation), (3, 180));
}

/// Losing focus on every window must not reclaim pages visible on another monitor.
#[test]
fn unfocused_windows_keep_rendered_pages_under_every_memory_preset() {
    use lightweight_pdf_viewer::memory::Memory;

    for memory in [Memory::Low, Memory::Balanced, Memory::Fast] {
        let path = blank_pdf(&format!("unfocused-{memory:?}"), 2);
        let mut h = Harness::new();
        h.app.run(&h.ctx, 0, Command::SetMemory(memory));
        h.app.open(&h.ctx, path.clone());
        h.wait(|s| s.ready);
        let second = blank_pdf(&format!("unfocused-second-{memory:?}"), 2);
        h.app.open(&h.ctx, second.clone());
        h.app.run(&h.ctx, 0, Command::MoveTabToNewWindow);
        h.wait(|s| s.windows == 2 && s.windows_ready);
        h.focused = false;
        h.frame(vec![]);
        h.time += 60.0;
        for _ in 0..30 {
            h.frame(vec![]);
            let stats = h.app.stats();
            assert!(stats.windows_ready, "{memory:?} reclaimed an unfocused window's pages");
            assert!(stats.texture_bytes > 0);
            assert!(!stats.snapshot_shown, "{memory:?} replaced visible pages with a snapshot");
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(second);
    }
}

/// Jumps record where they began: ⌘[ goes back there and ⌘] forward again, and Go to Page
/// is a jump like any other.
#[test]
fn back_and_forward_retrace_jumps() {
    let path = blank_pdf("retrace", 9);
    let mut h = Harness::new();
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 9);
    h.frame(vec![]);
    h.press(Key::ArrowRight);
    assert_eq!(h.app.stats().current_page, 1);
    // Stepping a page isn't a jump.
    assert_eq!(h.app.stats().retraceable, (false, false));

    h.press(Key::End);
    assert_eq!((h.app.stats().current_page, h.app.stats().retraceable), (8, (true, false)));

    h.app.run(&h.ctx, 0, Command::GoToPage);
    h.frame(vec![]);
    h.frame(vec![Event::Text("4".into())]);
    h.press(Key::Enter);
    assert_eq!(h.app.stats().current_page, 3);

    h.press_with(Key::OpenBracket, Modifiers::COMMAND);
    assert_eq!((h.app.stats().current_page, h.app.stats().retraceable), (8, (true, true)));
    h.press_with(Key::OpenBracket, Modifiers::COMMAND);
    assert_eq!((h.app.stats().current_page, h.app.stats().retraceable), (1, (false, true)));
    h.press_with(Key::OpenBracket, Modifiers::COMMAND);
    assert_eq!(h.app.stats().current_page, 1, "went back past the first place");

    h.press_with(Key::CloseBracket, Modifiers::COMMAND);
    h.press_with(Key::CloseBracket, Modifiers::COMMAND);
    assert_eq!((h.app.stats().current_page, h.app.stats().retraceable), (3, (true, false)));

    // A new jump leaves nothing to go forward to.
    h.press_with(Key::OpenBracket, Modifiers::COMMAND);
    h.press(Key::Home);
    let stats = h.app.stats();
    let _ = std::fs::remove_file(path);
    assert_eq!((stats.current_page, stats.retraceable), (0, (true, false)));
}

/// The Go to Page dialog takes the keys while it's open, and Escape closes it.
#[test]
fn go_to_page_takes_the_keyboard_until_dismissed() {
    let path = blank_pdf("go-to", 9);
    let mut h = Harness::new();
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 9);
    h.frame(vec![]);

    h.press_with(Key::G, Modifiers::COMMAND | Modifiers::ALT);
    h.frame(vec![]);
    // Typed into the dialog, not taken as paging down.
    h.press(Key::Space);
    h.press(Key::End);
    assert_eq!(h.app.stats().current_page, 0);
    h.press(Key::Escape);
    h.press(Key::End);
    assert_eq!(h.app.stats().current_page, 8, "the dialog kept the keyboard after Escape");

    // A number past the end goes to the last page.
    h.press(Key::Home);
    h.press_with(Key::G, Modifiers::COMMAND | Modifiers::ALT);
    h.frame(vec![]);
    h.frame(vec![Event::Text("500".into())]);
    h.press(Key::Enter);
    let page = h.app.stats().current_page;
    let _ = std::fs::remove_file(path);
    assert_eq!(page, 8);
}

/// A file rewritten on disk (by LaTeX, say) is shown as it now is, on the page it was on.
#[test]
fn a_file_changed_on_disk_reloads_where_it_was() {
    let path = blank_pdf("reload", 6);
    let mut h = Harness::new();
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 6 && s.ready);
    for _ in 0..3 {
        h.press(Key::ArrowRight);
    }
    h.press(Key::End);
    h.press_with(Key::OpenBracket, Modifiers::COMMAND);
    assert_eq!(h.app.stats().current_page, 3);

    assert_eq!(blank_pdf("reload", 12), path);
    h.wait(|s| s.page_count == 12 && s.ready);
    let stats = h.app.stats();
    assert_eq!(stats.current_page, 3);
    assert_eq!(stats.retraceable, (false, true), "reloading forgot where Forward goes");

    // The page it was on is gone: it lands on the last one there is.
    blank_pdf("reload", 2);
    h.wait(|s| s.page_count == 2 && s.ready);
    let page = h.app.stats().current_page;

    // A tab whose file changed while it was in the background shows it as it now is.
    let other = blank_pdf("reload-other", 2);
    h.app.open(&h.ctx, other.clone());
    h.wait(|s| s.tabs == 2 && s.page_count == 2 && s.ready);
    blank_pdf("reload", 7);
    h.press_with(Key::Num1, Modifiers::COMMAND);
    h.wait(|s| s.active == 0 && s.page_count == 7 && s.ready);
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(other);
    assert_eq!(page, 1);
}

#[test]
fn a_recent_zoom_can_be_sharp_immediately_but_expires() {
    let path = blank_pdf("zoom-revisit", 4);
    let mut h = Harness::new();
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 4 && s.ready);
    h.press_with(Key::Equals, Modifiers::COMMAND);
    assert!(!h.app.stats().ready, "a new scale should still coalesce repeated commands");
    h.wait(|s| s.ready);
    h.press_with(Key::Minus, Modifiers::COMMAND);
    assert!(h.app.stats().ready, "previous scale should already be sharp");
    h.press_with(Key::Equals, Modifiers::COMMAND);
    assert!(h.app.stats().ready, "both scales should be reusable");
    h.time += 4.;
    h.frame(vec![]);
    h.press_with(Key::Minus, Modifiers::COMMAND);
    assert!(!h.app.stats().ready, "old tiles should expire after a pause");
    h.wait(|s| s.ready);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn low_memory_skips_zoom_reuse() {
    let path = blank_pdf("low-zoom-revisit", 4);
    let mut h = Harness::new();
    h.app.run(&h.ctx, 0, Command::SetMemory(lightweight_pdf_viewer::memory::Memory::Low));
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 4 && s.ready);
    h.press_with(Key::Equals, Modifiers::COMMAND);
    h.wait(|s| s.ready);
    h.press_with(Key::Minus, Modifiers::COMMAND);
    assert!(!h.app.stats().ready);
    h.wait(|s| s.ready);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn fast_reuses_a_third_level_until_the_preset_shrinks() {
    use lightweight_pdf_viewer::memory::Memory;
    let path = blank_pdf("three-zoom-levels", 4);
    let mut h = Harness::new();
    h.app.run(&h.ctx, 0, Command::SetMemory(Memory::Fast));
    h.app.open(&h.ctx, path.clone());
    h.wait(|s| s.page_count == 4 && s.ready);
    for _ in 0..2 {
        h.press_with(Key::Equals, Modifiers::COMMAND);
        h.wait(|s| s.ready);
    }
    for key in [Key::Minus, Key::Minus, Key::Equals, Key::Equals] {
        h.press_with(key, Modifiers::COMMAND);
        assert!(h.app.stats().ready, "Fast should reuse all three loaded levels");
    }
    h.app.run(&h.ctx, 0, Command::SetMemory(Memory::Balanced));
    h.frame(vec![]);
    h.press_with(Key::Minus, Modifiers::COMMAND);
    assert!(h.app.stats().ready);
    h.press_with(Key::Minus, Modifiers::COMMAND);
    assert!(!h.app.stats().ready, "Balanced should have dropped the oldest scale");
    h.wait(|s| s.ready);
    std::fs::remove_file(path).unwrap();
}
