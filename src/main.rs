use std::path::PathBuf;

use eframe::egui;
use lightweight_pdf_viewer::app::{self, App};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use lightweight_pdf_viewer::memory;
use lightweight_pdf_viewer::{config::Config, finder, grey, history::History, menu, titlebar};

fn main() -> eframe::Result {
    let config = Config::load();
    #[cfg(target_os = "macos")]
    memory::relaunch(config.memory);
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    finder::install();
    // The main window reopens where the first saved window was.
    let main_window = match config.windows.first().and_then(|w| w.frame).filter(|_| config.restore_tabs) {
        Some([x, y, w, h]) => app::window_at(egui::pos2(x, y), egui::vec2(w, h)),
        None => app::window_builder(),
    };
    let wgpu_options = egui_wgpu::WgpuConfiguration {
        // Two drawables instead of three. Each is a full-window buffer (28 MB for a
        // near-full-screen window on a 14" MacBook Pro), and frames here are cheap to draw.
        desired_maximum_frame_latency: Some(1),
        ..Default::default()
    };
    #[cfg(target_os = "linux")]
    let wgpu_options = linux_wgpu_options(wgpu_options, config.memory);
    let options = eframe::NativeOptions {
        viewport: main_window,
        renderer: eframe::Renderer::Wgpu,
        wgpu_options,
        ..Default::default()
    };
    let dithering = options.dithering;
    eframe::run_native(
        "Lightweight PDF",
        options,
        Box::new(move |cc| {
            grey::install(cc.wgpu_render_state.as_ref().expect("wgpu renderer"), dithering);
            menu::install(&cc.egui_ctx);
            titlebar::install();
            Ok(Box::new(App::new(&cc.egui_ctx, config, History::load(), files)))
        }),
    )
}

#[cfg(target_os = "linux")]
fn linux_wgpu_options(
    mut options: egui_wgpu::WgpuConfiguration,
    memory: memory::Memory,
) -> egui_wgpu::WgpuConfiguration {
    if memory != memory::Memory::Fast
        && let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup
    {
        // wgpu's Vulkan performance allocator starts its free list with 128 MiB blocks.
        // The memory-focused allocator starts with 8 MiB blocks and grows as needed.
        let default_descriptor = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut descriptor = default_descriptor(adapter);
            descriptor.memory_hints = wgpu::MemoryHints::MemoryUsage;
            descriptor
        });
    }
    options
}
