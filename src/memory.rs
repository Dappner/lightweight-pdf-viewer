//! Memory presets: how much the app keeps around to make scrolling and going back fast.
//!
//! Chosen with `"memory"` in the config file. Measured with `benches/session.rs` on five
//! 700–1400 page textbooks at 2× (headless, so GPU textures are excluded): after scrolling a
//! whole book, the process used ~400 MB before these presets and ~30 MB with `balanced`.

use serde::{Deserialize, Serialize};

/// The latest memory pressure reported by the operating system.
#[derive(Copy, Eq, PartialEq, Debug, Clone)]
pub enum Pressure {
    Normal,
    Warning,
    Critical,
}

/// Receives native pressure changes, including while the UI is idle.
/// Other platforms currently always report normal pressure.
pub struct PressureMonitor {
    #[cfg(target_os = "macos")]
    state: std::sync::Arc<pressure::State>,
    #[cfg(target_os = "macos")]
    source: std::sync::Arc<dispatch2::DispatchRetained<dispatch2::DispatchSource>>,
}

impl PressureMonitor {
    pub fn new(ctx: &eframe::egui::Context) -> Self {
        #[cfg(target_os = "macos")]
        {
            pressure::monitor(ctx)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = ctx;
            Self {}
        }
    }

    pub fn level(&self) -> Pressure {
        #[cfg(target_os = "macos")]
        {
            self.state.level()
        }
        #[cfg(not(target_os = "macos"))]
        {
            Pressure::Normal
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for PressureMonitor {
    fn drop(&mut self) {
        self.source.cancel();
    }
}

#[cfg(any(target_os = "macos", test))]
mod pressure {
    use super::Pressure;
    use eframe::egui::{Context, ViewportId};
    use std::sync::atomic::{AtomicU8, Ordering};

    pub(super) struct State {
        level: AtomicU8,
        ctx: Context,
    }

    impl State {
        fn new(ctx: &Context) -> Self {
            Self { level: AtomicU8::new(0), ctx: ctx.clone() }
        }

        pub(super) fn level(&self) -> Pressure {
            match self.level.load(Ordering::Relaxed) {
                2 => Pressure::Critical,
                1 => Pressure::Warning,
                _ => Pressure::Normal,
            }
        }

        fn update(&self, flags: usize) {
            // Events may be coalesced: the most severe reported level wins.
            let level = if flags & 4 != 0 {
                2
            } else if flags & 2 != 0 {
                1
            } else if flags & 1 != 0 {
                0
            } else {
                return;
            };
            if self.level.swap(level, Ordering::Relaxed) != level {
                self.ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn monitor(ctx: &Context) -> super::PressureMonitor {
        use dispatch2::{DispatchObject, DispatchSource};
        use std::sync::Arc;

        let state = Arc::new(State::new(ctx));
        // SAFETY: the static is libdispatch's memory-pressure source type; this type
        // requires handle 0 and accepts precisely the normal/warning/critical mask.
        let source = Arc::new(unsafe {
            DispatchSource::new(
                std::ptr::addr_of!(dispatch2::_dispatch_source_type_memorypressure).cast_mut(),
                0,
                1 | 2 | 4,
                None,
            )
        });
        let weak_source = Arc::downgrade(&source);
        let weak_state = Arc::downgrade(&state);
        let handler = block2::RcBlock::new(move || {
            if let (Some(source), Some(state)) = (weak_source.upgrade(), weak_state.upgrade()) {
                state.update(source.data());
            }
        });
        // SAFETY: libdispatch copies the block. Its captures are thread-safe weak
        // references, and upgrading keeps both objects alive throughout the callback.
        // Neither capture owns the source, so the handler cannot form a retain cycle.
        unsafe { source.set_event_handler_with_block(block2::RcBlock::as_ptr(&handler)) };
        source.activate();
        super::PressureMonitor { state, source }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[cfg(target_os = "macos")]
        #[test]
        fn dropping_monitor_releases_source_and_state() {
            let monitor = super::super::PressureMonitor::new(&Context::default());
            let source = std::sync::Arc::downgrade(&monitor.source);
            let state = std::sync::Arc::downgrade(&monitor.state);
            drop(monitor);
            assert!(source.upgrade().is_none());
            assert!(state.upgrade().is_none());
        }

        #[test]
        fn transitions_and_coalesced_events() {
            let state = State::new(&Context::default());
            assert_eq!(state.level(), Pressure::Normal);
            for (flags, expected) in
                [(2, Pressure::Warning), (7, Pressure::Critical), (0, Pressure::Critical), (1, Pressure::Normal)]
            {
                state.update(flags);
                assert_eq!(state.level(), expected);
            }
        }

        #[test]
        fn changes_wake_root_viewport() {
            use std::sync::{Arc, Mutex};
            let ctx = Context::default();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let received = requests.clone();
            ctx.set_request_repaint_callback(move |request| received.lock().unwrap().push(request.viewport_id));
            // Consume egui's initial repaint requests so this models an idle UI.
            for _ in 0..3 {
                let _ = ctx.run(Default::default(), |_| {});
            }
            requests.lock().unwrap().clear();
            let state = State::new(&ctx);
            state.update(2);
            assert_eq!(*requests.lock().unwrap(), [ViewportId::ROOT]);
        }

        #[test]
        fn repeated_levels_and_empty_events_do_not_repaint() {
            let ctx = Context::default();
            ctx.set_request_repaint_callback(|_| panic!("unchanged pressure requested repaint"));
            let state = State::new(&ctx);
            state.update(0);
            state.update(1);
            assert_eq!(state.level(), Pressure::Normal);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Memory {
    /// Keeps only what is on screen; pages you return to are redrawn.
    Low,
    #[default]
    Balanced,
    /// Keeps more rendered and parsed pages, at several times the memory.
    Fast,
}

pub struct Tuning {
    /// GPU budget for rendered tiles and thumbnails, shared by every tab. Tiles on screen are
    /// never evicted, so a budget below what the window shows only stops older tiles being kept.
    pub texture_budget: usize,
    /// Old zoom levels eligible for reuse within the texture budget.
    pub zoom_history: usize,
    /// Distinct pages a render thread draws before reopening the document. CoreGraphics
    /// keeps every page it has drawn parsed (~0.3 MB each for a textbook) until the document
    /// is closed; reopening takes a millisecond or two.
    pub pages_per_open: usize,
    /// Render threads, each drawing a different page at once. Each keeps its own copy of the
    /// documents it draws, and so of CoreGraphics' caches for them: a second thread made
    /// scrolling sharp ~40% sooner for up to ~13 MB more peak footprint (`benches/session.rs`).
    pub render_threads: usize,
    /// Screen heights rendered ahead, above and below the visible area.
    pub prefetch: f32,
    /// Makes the allocator hand freed memory back to macOS promptly (see [`relaunch`]).
    pub space_efficient_malloc: bool,
}

const MB: usize = 1024 * 1024;

impl Memory {
    pub fn tuning(self) -> Tuning {
        match self {
            Memory::Low => Tuning {
                zoom_history: 0,
                texture_budget: if cfg!(target_os = "linux") { 8 * MB } else { 16 * MB },
                pages_per_open: 16,
                render_threads: 1,
                prefetch: 0.25,
                space_efficient_malloc: true,
            },
            Memory::Balanced => Tuning {
                zoom_history: 1,
                texture_budget: if cfg!(target_os = "linux") { 24 * MB } else { 48 * MB },
                pages_per_open: 32,
                render_threads: 1,
                prefetch: 0.5,
                space_efficient_malloc: true,
            },
            Memory::Fast => Tuning {
                zoom_history: 2,
                texture_budget: 128 * MB,
                pages_per_open: 256,
                render_threads: 3,
                prefetch: 1.0,
                space_efficient_malloc: false,
            },
        }
    }
}

/// Where the process's memory goes, in bytes, as macOS counts it.
#[derive(Clone, Copy, Default, Debug)]
pub struct Usage {
    /// The whole footprint, the "Memory" column in Activity Monitor. On Apple Silicon it
    /// includes GPU memory, which is system memory.
    pub footprint: u64,
    /// Memory allocated with `malloc`: CoreGraphics' parsed pages and fonts, text, egui.
    pub heap: u64,
    /// Memory the graphics driver allocated for the app: textures and buffers.
    pub graphics: u64,
}

#[cfg(target_os = "macos")]
pub fn usage() -> Option<Usage> {
    // SAFETY: each call fills a struct of the kind it is given, of the size it is told.
    unsafe {
        let mut vm: TaskVmInfo = std::mem::zeroed();
        let mut count = (size_of::<TaskVmInfo>() / size_of::<libc::natural_t>()) as libc::mach_msg_type_number_t;
        let ok = libc::task_info(mach_task_self_, TASK_VM_INFO, &mut vm as *mut _ as libc::task_info_t, &mut count);
        if ok != libc::KERN_SUCCESS {
            return None;
        }
        let mut heap: libc::malloc_statistics_t = std::mem::zeroed();
        // A null zone sums every zone.
        libc::malloc_zone_statistics(std::ptr::null_mut(), &mut heap);
        Some(Usage {
            footprint: vm.phys_footprint,
            heap: heap.size_in_use as u64,
            graphics: vm.ledger_tag_graphics_footprint.max(0) as u64,
        })
    }
}

#[cfg(not(target_os = "macos"))]
pub fn usage() -> Option<Usage> {
    None
}

#[cfg(target_os = "macos")]
const TASK_VM_INFO: libc::task_flavor_t = 22;

// The port for this process, which `mach_task_self()` returns in C. libc's binding is
// deprecated in favour of the `mach2` crate, which is a lot of crate for one static.
#[cfg(target_os = "macos")]
unsafe extern "C" {
    static mach_task_self_: libc::mach_port_t;
}

/// `task_vm_info` from `<mach/task_info.h>` up to its revision 3 fields; `task_info` fills
/// only as much as it is told is there.
#[cfg(target_os = "macos")]
#[repr(C)]
struct TaskVmInfo {
    virtual_size: u64,
    region_count: i32,
    page_size: i32,
    /// `resident_size` to `compressed_lifetime`.
    sizes: [u64; 16],
    phys_footprint: u64,
    min_address: u64,
    max_address: u64,
    /// `ledger_phys_footprint_peak` to `ledger_tag_media_nofootprint_compressed`.
    ledgers: [i64; 13],
    ledger_tag_graphics_footprint: i64,
    /// `ledger_tag_graphics_footprint_compressed` to `ledger_tag_neural_nofootprint_compressed`.
    more_ledgers: [i64; 7],
}

const SPACE_EFFICIENT: &str = "MallocSpaceEfficient";

/// Restarts the process if `MallocSpaceEfficient=1` is not set as the preset wants. Without
/// it the system allocator keeps memory freed after rendering (half of it, after a long
/// session) counted against the app. It only reads the setting at launch, so this must run
/// first thing in `main`.
///
/// The app bundle's `LSEnvironment` sets it, so launching from Finder or the Dock with the
/// default presets needs no restart; `fast` restarts to clear it. Launching the binary
/// directly (`cargo run`) restarts to set it. A restart costs about 5 ms.
pub fn relaunch(memory: Memory) {
    use std::os::unix::process::CommandExt;

    let wanted = memory.tuning().space_efficient_malloc;
    if std::env::var_os(SPACE_EFFICIENT).is_some_and(|v| v == "1") == wanted {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let mut args = std::env::args_os();
    let mut command = std::process::Command::new(exe);
    if let Some(arg0) = args.next() {
        command.arg0(arg0);
    }
    if wanted {
        command.env(SPACE_EFFICIENT, "1");
    } else {
        command.env_remove(SPACE_EFFICIENT);
    }
    // `exec` only returns on failure, in which case the app runs on as it is.
    let _ = command.args(args).exec();
}
