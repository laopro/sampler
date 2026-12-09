mod app;
mod audio;
mod demucs;
mod gestures;
mod home;
mod model;
mod panels;
mod timeline;

fn main() -> eframe::Result {
    if std::env::args().nth(1).as_deref() == Some("--mcp") {
        app::mcp::run_bridge();
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Sampler")
            .with_app_id("sampler")
            .with_inner_size([1360.0, 820.0])
            .with_min_inner_size([900.0, 560.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("Sampler", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
