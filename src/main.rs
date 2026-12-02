#![windows_subsystem = "windows"]

mod app;
mod settings;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("akef-mosaic")
            .with_inner_size([1240.0, 720.0])
            .with_min_inner_size([900.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native("akef-mosaic", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
