#![cfg_attr(
    all(windows, not(debug_assertions), not(feature = "bench")),
    windows_subsystem = "windows"
)]

#[cfg(not(feature = "dhat-profile"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(feature = "dhat-profile")]
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

mod ai;
#[cfg(feature = "bench")]
mod bench;
mod disks;
mod i18n;
mod ops;
mod scan;
mod theme;
mod ui;

use eframe::NativeOptions;
use ui::app::PRODUCT_NAME;

fn main() -> eframe::Result<()> {
    #[cfg(feature = "dhat-profile")]
    let _profiler = dhat::Profiler::new_heap();

    #[cfg(feature = "bench")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--bench")) {
        if let Err(error) = bench::run() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let options = NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([760.0, 520.0])
            .with_title(PRODUCT_NAME)
            .with_icon(ui::app_icon())
            .with_drag_and_drop(true),
        ..Default::default()
    };

    eframe::run_native(
        PRODUCT_NAME,
        options,
        Box::new(|cc| Ok(Box::new(ui::SpicyApp::new(cc)))),
    )
}
