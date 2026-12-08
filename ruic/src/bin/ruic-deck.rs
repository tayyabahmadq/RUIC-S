//! Native Rust Control Deck — the desktop frontend of RUIC.
//!
//! This replaces Electron entirely: no Node, no webview, no HTML/CSS/JS at
//! runtime. The same event vocabulary and pipeline drive the UI as drive the
//! CLI, so both entry points stay consistent.

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([900.0, 620.0])
            .with_title("RUIC — Control Deck (Rust)"),
        ..Default::default()
    };
    eframe::run_native(
        "RUIC Control Deck",
        options,
        Box::new(|_cc| Ok(Box::new(ruic::gui::DeckApp::new()))),
    )
}
