use eframe::egui::{self, Color32, ColorImage, Rect, TextureOptions, pos2, vec2};

struct Fake {
    tex: egui::TextureHandle,
    size: egui::Vec2,
    t: f64,
}

impl eframe::App for Fake {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let dt = ui.input(|i| i.stable_dt) as f64;
        self.t += dt;
        let rect = ui.max_rect();
        let (mx, my) = ((self.size.x - rect.width()).max(0.0), (self.size.y - rect.height()).max(0.0));
        let rows = 4.0;
        let row_time = 6.0;
        let cycle = self.t % (rows * row_time);
        let row = (cycle / row_time).floor();
        let f = ((cycle % row_time) / row_time) as f32;
        let fx = if row as i32 % 2 == 0 { f } else { 1.0 - f };
        let fy = ((row as f32) + (f * 3.0 - 2.0).clamp(0.0, 1.0)) / rows as f32;
        let off = vec2(fx * mx, fy.min(1.0) * my);
        let p = ui.painter();
        p.image(
            self.tex.id(),
            Rect::from_min_size(rect.min - off, self.size),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let (w, h) = (rect.width(), rect.height());
        p.rect_filled(Rect::from_min_size(rect.min, vec2(w, h * 0.11)), 0.0, Color32::from_rgb(20, 30, 40));
        p.rect_filled(Rect::from_min_size(rect.min + vec2(0.0, h * 0.77), vec2(w, h * 0.23)), 0.0, Color32::from_rgb(30, 30, 30));
        p.rect_filled(Rect::from_min_size(rect.min + vec2(20.0, h * 0.25), vec2(w * 0.2, h * 0.12)), 4.0, Color32::from_rgba_unmultiplied(220, 220, 230, 200));
        p.rect_filled(Rect::from_min_size(rect.min + vec2(w * 0.86, h * 0.3), vec2(w * 0.14, h * 0.4)), 0.0, Color32::from_rgb(60, 70, 90));
        ui.ctx().request_repaint();
    }
}

fn main() -> eframe::Result {
    let path = std::env::args().nth(1).expect("usage: fakegame <image>");
    let img = image::open(path).unwrap().to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Endfield Test").with_inner_size([960.0, 540.0]).with_resizable(false),
        ..Default::default()
    };
    eframe::run_native(
        "Endfield Test",
        opts,
        Box::new(move |cc| {
            let tex = cc.egui_ctx.load_texture("world", ColorImage::from_rgba_unmultiplied(size, &img), TextureOptions::NEAREST);
            Ok(Box::new(Fake { tex, size: vec2(size[0] as f32, size[1] as f32), t: 0.0 }))
        }),
    )
}
