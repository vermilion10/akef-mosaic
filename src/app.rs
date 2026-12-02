use std::sync::Arc;

use akef_mosaic::capture::{self, Target};
use akef_mosaic::compose::Blend;
use akef_mosaic::region::Region;
use akef_mosaic::stitcher::Track;
use akef_mosaic::worker::{Cmd, HudState, Worker};
use eframe::egui::{
    self, Align2, Color32, ColorImage, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Vec2, pos2, vec2,
};

use crate::settings::Settings;

#[derive(PartialEq)]
enum View {
    Mosaic,
    Region,
}

#[derive(Clone, Copy, Default)]
struct Grab {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
    whole: bool,
}

impl Grab {
    fn any(&self) -> bool {
        self.left || self.right || self.top || self.bottom || self.whole
    }

    fn cursor(&self) -> CursorIcon {
        match (self.left || self.right, self.top || self.bottom) {
            _ if self.whole => CursorIcon::Grab,
            (true, true) if self.left == self.top => CursorIcon::ResizeNwSe,
            (true, true) => CursorIcon::ResizeNeSw,
            (true, false) => CursorIcon::ResizeHorizontal,
            (false, true) => CursorIcon::ResizeVertical,
            _ => CursorIcon::Default,
        }
    }
}

struct Info {
    live: bool,
    track: Track,
    score: f32,
    rot: u8,
    status: String,
    busy: Option<(String, f32)>,
    dims: Option<(usize, usize)>,
    canvas: Option<(usize, usize)>,
    frames: Vec<(i32, i32, usize, usize)>,
    pos: Option<(i32, i32)>,
    preview: Option<(i32, i32, i32, usize, usize)>,
    has_snapshot: bool,
    hud_state: HudState,
}

pub struct App {
    worker: Worker,
    targets: Vec<Target>,
    target: usize,
    settings: Settings,
    view: View,
    zoom: f32,
    pan: Vec2,
    auto_fit: bool,
    outlines: bool,
    tex: Option<TextureHandle>,
    tex_version: u64,
    snap: Option<TextureHandle>,
    snap_version: u64,
    hud_tex: Option<TextureHandle>,
    hud_version: u64,
    suggestion_version: u64,
    show_hud: bool,
    edit: Region,
    grab: Option<Grab>,
    menu_world: Option<(i32, i32)>,
    pinned: bool,
}

const UV: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
const GREEN: Color32 = Color32::from_rgb(90, 210, 120);
const RED: Color32 = Color32::from_rgb(235, 90, 80);
const YELLOW: Color32 = Color32::from_rgb(250, 205, 70);

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        let settings = Settings::load();
        let ctx = cc.egui_ctx.clone();
        let worker =
            Worker::spawn(
            settings.region,
            settings.params,
            settings.auto_mask,
            settings.edges,
            Arc::new(move || ctx.request_repaint()),
        );
        Self {
            worker,
            targets: capture::list_targets(),
            target: 0,
            edit: settings.region,
            settings,
            view: View::Mosaic,
            zoom: 1.0,
            pan: Vec2::ZERO,
            auto_fit: true,
            outlines: false,
            tex: None,
            tex_version: 0,
            snap: None,
            snap_version: 0,
            hud_tex: None,
            hud_version: 0,
            suggestion_version: 0,
            show_hud: true,
            grab: None,
            menu_world: None,
            pinned: false,
        }
    }

    fn sync(&mut self, ctx: &egui::Context) -> Info {
        let s = self.worker.shared.lock().unwrap();
        let preview = (s.preview_version != self.tex_version).then(|| {
            s.preview.as_ref().map(|p| (p.w, p.h, p.rgba.clone()))
        });
        self.tex_version = s.preview_version;
        let wants_snap = self.view == View::Region || self.snap.is_none();
        let snapshot = (wants_snap && s.snapshot_version != self.snap_version).then(|| s.snapshot.clone()).flatten();
        if snapshot.is_some() {
            self.snap_version = s.snapshot_version;
        }
        let hud = (s.hud_version != self.hud_version).then(|| s.hud_mask.clone());
        self.hud_version = s.hud_version;
        let suggestion = (s.suggestion_version != self.suggestion_version).then_some(s.suggestion).flatten();
        self.suggestion_version = s.suggestion_version;
        let info = Info {
            live: s.live,
            track: s.track,
            score: s.score,
            rot: s.rot,
            status: s.status.clone(),
            busy: s.busy.clone(),
            dims: s.dims,
            canvas: s.canvas,
            frames: s.frames.clone(),
            pos: s.pos,
            preview: s.preview.as_ref().map(|p| (p.x, p.y, p.scale, p.w, p.h)),
            has_snapshot: s.snapshot.is_some(),
            hud_state: s.hud_state,
        };
        drop(s);

        let opts = TextureOptions::LINEAR;
        match preview {
            Some(Some((w, h, rgba))) => {
                let img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                match &mut self.tex {
                    Some(t) => t.set(img, opts),
                    None => self.tex = Some(ctx.load_texture("mosaic", img, opts)),
                }
            }
            Some(None) => self.tex = None,
            None => {}
        }
        if let Some(f) = snapshot {
            let img = ColorImage::from_rgba_unmultiplied([f.w, f.h], &f.data);
            match &mut self.snap {
                Some(t) => t.set(img, opts),
                None => self.snap = Some(ctx.load_texture("snapshot", img, opts)),
            }
        }
        match hud {
            Some(Some(mask)) => {
                let rgba: Vec<u8> =
                    mask.hud.iter().flat_map(|&m| if m { [255, 40, 40, 120] } else { [0; 4] }).collect();
                let img = ColorImage::from_rgba_unmultiplied([mask.w, mask.h], &rgba);
                self.hud_tex = Some(ctx.load_texture("hud", img, TextureOptions::NEAREST));
            }
            Some(None) => self.hud_tex = None,
            None => {}
        }
        if let Some(r) = suggestion {
            self.edit = r;
            self.view = View::Region;
        }
        info
    }

    fn controls(&mut self, ui: &mut egui::Ui, info: &Info) {
        ui.add_space(6.0);
        ui.heading("Live capture");
        let label = self.targets.get(self.target).map_or("No windows found".into(), Target::label);
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("target").width(190.0).truncate().selected_text(label).show_ui(ui, |ui| {
                for (i, t) in self.targets.iter().enumerate() {
                    ui.selectable_value(&mut self.target, i, t.label());
                }
            });
            if ui.button("Refresh").on_hover_text("Refresh the window list").clicked() {
                self.targets = capture::list_targets();
                self.target = 0;
            }
        });
        if info.live {
            if ui.add_sized([ui.available_width(), 30.0], egui::Button::new("Stop capture")).clicked() {
                self.worker.send(Cmd::StopLive);
            }
        } else {
            let start = egui::Button::new("Start capture");
            let ok = !self.targets.is_empty();
            if ui.add_enabled_ui(ok, |ui| ui.add_sized([ui.available_width(), 30.0], start)).inner.clicked() {
                self.worker.send(Cmd::StartLive(self.targets[self.target].clone()));
            }
        }
        ui.checkbox(&mut self.pinned, "Pinned preview window")
            .on_hover_text("A small always-on-top window with the mosaic, so you can watch progress while the game has focus.");
        ui.label(
            egui::RichText::new("Enter the top view, then pan slowly with the keyboard or mouse. Do not zoom while capturing.")
                .small()
                .weak(),
        );

        ui.separator();
        ui.heading("Import");
        ui.horizontal(|ui| {
            if ui.button("Screenshots…").clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                    .pick_files()
            {
                self.worker.send(Cmd::ImportImages(paths));
            }
            if ui.button("Screen recording…").on_hover_text("Requires FFmpeg on PATH").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Video", &["mp4", "mkv", "mov", "webm", "avi"])
                    .pick_file()
            {
                self.worker.send(Cmd::ImportVideo(path));
            }
        });

        ui.separator();
        ui.heading("Capture region");
        let r = self.settings.region;
        ui.label(format!(
            "x {:.0}–{:.0}%   y {:.0}–{:.0}%",
            r.x0 * 100.0,
            r.x1 * 100.0,
            r.y0 * 100.0,
            r.y1 * 100.0
        ));
        ui.label(egui::RichText::new("Only this part of each frame is used.").small().weak());
        if ui.button("Edit region…").clicked() {
            self.edit = self.settings.region;
            self.view = View::Region;
        }
        ui.add_space(4.0);
        if ui
            .checkbox(&mut self.settings.auto_mask, "Hide HUD automatically")
            .on_hover_text("Learns which pixels stay fixed on screen while the map moves, and leaves them out of matching and the export.")
            .changed()
        {
            self.worker.send(Cmd::SetAutoMask(self.settings.auto_mask));
            self.settings.save();
        }
        let hud_text = match info.hud_state {
            HudState::Off => "Off".to_string(),
            HudState::Learning(n) => format!("Learning, keep panning ({n}/{})", akef_mosaic::hud::MIN_PAIRS),
            HudState::Active => "Active".to_string(),
        };
        ui.label(egui::RichText::new(format!("HUD mask: {hud_text}")).small().weak());
        let edges = egui::Checkbox::new(&mut self.settings.edges, "Fill edges from the whole screen");
        if ui
            .add_enabled(self.settings.auto_mask, edges)
            .on_hover_text("Where nothing else covers the map, use pixels outside the region that are not HUD. Recovers base edges the camera cannot center on.")
            .changed()
        {
            self.worker.send(Cmd::SetEdges(self.settings.edges));
            self.settings.save();
        }

        ui.separator();
        ui.heading("Matching");
        let mut p = self.settings.params;
        ui.add(egui::Slider::new(&mut p.spacing, 0.1..=0.5).text("Frame spacing").fixed_decimals(2))
            .on_hover_text("How far the view must move before a new frame is kept. Lower keeps more frames.");
        ui.add(egui::Slider::new(&mut p.min_score, 0.5..=0.95).text("Match threshold").fixed_decimals(2))
            .on_hover_text("Minimum similarity for two frames to be joined. Raise it if frames land in the wrong place.");
        if p != self.settings.params {
            self.settings.params = p;
            self.worker.send(Cmd::SetParams(p));
            self.settings.save();
        }

        ui.separator();
        ui.heading("Export");
        let before = self.settings.blend;
        ui.radio_value(&mut self.settings.blend, Blend::Center, "Seamless")
            .on_hover_text("Each pixel comes from the frame where it was closest to the center.");
        ui.radio_value(&mut self.settings.blend, Blend::Median, "Clean")
            .on_hover_text("Median of overlapping frames. Removes tooltips, popups and moving units where 3+ frames overlap.");
        if ui
            .checkbox(&mut self.settings.trim, "Trim ragged edges")
            .on_hover_text("Cuts outer rows and columns that are mostly empty, so the image ends in a clean rectangle.")
            .changed()
            || before != self.settings.blend
        {
            self.settings.save();
        }
        let can_export = !info.frames.is_empty() && info.busy.is_none();
        if ui
            .add_enabled(can_export, egui::Button::new("Export image…").min_size(vec2(ui.available_width(), 30.0)))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("PNG", &["png"])
                .add_filter("JPEG", &["jpg"])
                .add_filter("WebP (lossless)", &["webp"])
                .set_file_name("aic.png")
                .save_file()
        {
            self.worker.send(Cmd::Export(path, self.settings.blend, self.settings.trim));
        }

        ui.separator();
        ui.heading("Frames");
        ui.horizontal(|ui| {
            if ui.add_enabled(!info.frames.is_empty(), egui::Button::new("Undo last")).clicked() {
                self.worker.send(Cmd::Undo);
            }
            if ui.add_enabled(!info.frames.is_empty(), egui::Button::new("Clear all")).clicked() {
                self.worker.send(Cmd::Clear);
            }
        });
        ui.checkbox(&mut self.outlines, "Show frame outlines");
        ui.checkbox(&mut self.auto_fit, "Keep whole mosaic in view");
        ui.label(egui::RichText::new("Right-click a spot in the mosaic to remove a bad frame.").small().weak());

        ui.separator();
        egui::CollapsingHeader::new("Tips").show(ui, |ui| {
            ui.label("• Toggle Simple View (F2) to hide building labels if you want a cleaner map.");
            ui.label("• Collapse the bottom toolbar to free up more of the screen.");
            ui.label("• Keep about half a screen of overlap between moves; slow, steady panning works best.");
            ui.label("• If tracking is lost, pan back over an area that is already captured.");
            ui.label("• Use the Clean export to remove the hover tooltip and other temporary popups.");
            ui.label("• If the HUD layout changes (window resized, different UI scale), press Relearn HUD in the region editor.");
        });
    }

    fn status_bar(&self, ui: &mut egui::Ui, info: &Info) {
        ui.horizontal(|ui| {
            let (text, color) = match info.track {
                Track::Idle => ("Idle", Color32::GRAY),
                Track::Tracking => ("Tracking", GREEN),
                Track::Lost => ("Lost: pan back over a captured area", RED),
            };
            ui.colored_label(color, text);
            if info.track != Track::Idle {
                ui.label(format!("match {:.2}", info.score));
            }
            if info.rot != 0 {
                ui.label(format!("view turned {}°", info.rot as u32 * 90))
                    .on_hover_text("The camera was rotated with the game's rotate key; frames are turned back upright.");
            }
            ui.separator();
            ui.label(format!("{} frames", info.frames.len()));
            if let Some((w, h)) = info.canvas {
                ui.label(format!("{w} × {h} px"));
            }
            if let Some((w, h)) = info.dims {
                ui.label(egui::RichText::new(format!("(region {w} × {h})")).weak());
            }
            ui.separator();
            if let Some((msg, p)) = &info.busy {
                ui.add(egui::ProgressBar::new(*p).desired_width(180.0).text(msg.as_str()));
            } else {
                ui.label(&info.status);
            }
        });
    }

    fn mosaic(&mut self, ui: &mut egui::Ui, info: &Info) {
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = resp.rect;
        painter.rect_filled(rect, 0.0, Color32::from_gray(16));
        let (Some(tex), Some((px, py, ps, pw, ph))) = (&self.tex, info.preview) else {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Start a live capture or import screenshots to build the mosaic",
                FontId::proportional(16.0),
                Color32::GRAY,
            );
            return;
        };
        let x0 = info.frames.iter().map(|f| f.0).min().unwrap_or(0) as f32;
        let y0 = info.frames.iter().map(|f| f.1).min().unwrap_or(0) as f32;
        let x1 = info.frames.iter().map(|f| f.0 + f.2 as i32).max().unwrap_or(1) as f32;
        let y1 = info.frames.iter().map(|f| f.1 + f.3 as i32).max().unwrap_or(1) as f32;
        if self.auto_fit || resp.double_clicked() {
            self.auto_fit = true;
            self.zoom = ((rect.width() - 40.0) / (x1 - x0)).min((rect.height() - 40.0) / (y1 - y0)).clamp(0.01, 4.0);
            self.pan = rect.size() / 2.0 - vec2((x0 + x1) / 2.0, (y0 + y1) / 2.0) * self.zoom;
        }
        if resp.dragged_by(egui::PointerButton::Primary) || resp.dragged_by(egui::PointerButton::Middle) {
            self.pan += resp.drag_delta();
            self.auto_fit = false;
        }
        if let Some(mouse) = resp.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                let world = (mouse - rect.min - self.pan) / self.zoom;
                self.zoom = (self.zoom * (scroll * 0.0025).exp()).clamp(0.01, 8.0);
                self.pan = mouse - rect.min - world * self.zoom;
                self.auto_fit = false;
            }
        }
        let origin = rect.min + self.pan;
        let to_screen = |x: f32, y: f32| origin + vec2(x, y) * self.zoom;
        let painter = painter.with_clip_rect(rect);
        let img = Rect::from_min_max(
            to_screen(px as f32, py as f32),
            to_screen((px + pw as i32 * ps) as f32, (py + ph as i32 * ps) as f32),
        );
        painter.image(tex.id(), img, UV, Color32::WHITE);
        if self.outlines {
            for &(fx, fy, fw, fh) in &info.frames {
                let r = Rect::from_min_max(
                    to_screen(fx as f32, fy as f32),
                    to_screen((fx + fw as i32) as f32, (fy + fh as i32) as f32),
                );
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_white_alpha(50)), StrokeKind::Inside);
            }
        }
        if let (Some((x, y)), Some((w, h))) = (info.pos, info.dims) {
            let r = Rect::from_min_max(to_screen(x as f32, y as f32), to_screen((x + w as i32) as f32, (y + h as i32) as f32));
            let c = if info.track == Track::Tracking { GREEN } else { RED };
            painter.rect_stroke(r, 0.0, Stroke::new(2.0, c), StrokeKind::Outside);
        }
        if resp.secondary_clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let w = (p - origin) / self.zoom;
            self.menu_world = Some((w.x as i32, w.y as i32));
        }
        resp.context_menu(|ui| {
            if ui.button("Remove frame here").clicked() {
                if let Some((x, y)) = self.menu_world {
                    self.worker.send(Cmd::RemoveAt(x, y));
                }
                ui.close();
            }
            if ui.button("Fit to view").clicked() {
                self.auto_fit = true;
                ui.close();
            }
        });
    }

    fn region_editor(&mut self, ui: &mut egui::Ui, info: &Info) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Apply").clicked() {
                self.settings.region = self.edit.normalized();
                self.worker.send(Cmd::SetRegion(self.settings.region));
                self.settings.save();
                self.view = View::Mosaic;
            }
            if ui.button("Cancel").clicked() {
                self.view = View::Mosaic;
            }
            ui.separator();
            if ui.button("Endfield preset").clicked() {
                self.edit = Region::ENDFIELD;
            }
            if ui
                .button("Fit to HUD")
                .on_hover_text("Sets the region to the largest area free of the learned HUD.")
                .clicked()
            {
                self.worker.send(Cmd::SuggestRegion);
            }
            if ui.button("Relearn HUD").on_hover_text("Forgets the learned HUD mask and learns it again.").clicked() {
                self.worker.send(Cmd::ResetHud);
            }
            if self.hud_tex.is_some() {
                ui.checkbox(&mut self.show_hud, "Show learned HUD");
            }
            ui.separator();
            for (name, v) in [
                ("left", &mut self.edit.x0),
                ("top", &mut self.edit.y0),
                ("right", &mut self.edit.x1),
                ("bottom", &mut self.edit.y1),
            ] {
                let mut pct = *v * 100.0;
                ui.label(name);
                if ui.add(egui::DragValue::new(&mut pct).range(0.0..=100.0).speed(0.2).suffix("%").fixed_decimals(1)).changed() {
                    *v = pct / 100.0;
                }
            }
        });
        if !info.frames.is_empty() {
            ui.colored_label(YELLOW, "Applying a different region clears the current mosaic.");
        }
        ui.add_space(4.0);

        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::drag());
        let area = resp.rect;
        painter.rect_filled(area, 0.0, Color32::from_gray(16));
        let Some(tex) = &self.snap else {
            let msg = if info.has_snapshot { "Loading frame…" } else { "Start a capture or import screenshots to see a frame here" };
            painter.text(area.center(), Align2::CENTER_CENTER, msg, FontId::proportional(16.0), Color32::GRAY);
            return;
        };
        let [tw, th] = tex.resolution();
        let scale = ((area.width() - 20.0) / tw as f32).min((area.height() - 20.0) / th as f32);
        let img = Rect::from_center_size(area.center(), vec2(tw as f32, th as f32) * scale);
        painter.image(tex.id(), img, UV, Color32::WHITE);
        if self.show_hud
            && let Some(h) = &self.hud_tex
        {
            painter.image(h.id(), img, UV, Color32::WHITE);
        }

        let e = self.edit;
        let to = |x: f32, y: f32| pos2(img.left() + x * img.width(), img.top() + y * img.height());
        let r = Rect::from_min_max(to(e.x0.min(e.x1), e.y0.min(e.y1)), to(e.x0.max(e.x1), e.y0.max(e.y1)));
        let dim = Color32::from_black_alpha(150);
        painter.rect_filled(Rect::from_min_max(img.min, pos2(img.right(), r.top())), 0.0, dim);
        painter.rect_filled(Rect::from_min_max(pos2(img.left(), r.bottom()), img.max), 0.0, dim);
        painter.rect_filled(Rect::from_min_max(pos2(img.left(), r.top()), pos2(r.left(), r.bottom())), 0.0, dim);
        painter.rect_filled(Rect::from_min_max(pos2(r.right(), r.top()), pos2(img.right(), r.bottom())), 0.0, dim);
        painter.rect_stroke(r, 0.0, Stroke::new(2.0, YELLOW), StrokeKind::Outside);
        for p in [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom(), r.center_top(), r.center_bottom(), r.left_center(), r.right_center()] {
            painter.rect_filled(Rect::from_center_size(p, vec2(8.0, 8.0)), 1.0, YELLOW);
        }

        let hover = resp.hover_pos().map(|p| hit(r, p)).unwrap_or_default();
        if let Some(g) = self.grab.or(Some(hover).filter(Grab::any)) {
            ui.ctx().set_cursor_icon(if self.grab.is_some() && g.whole { CursorIcon::Grabbing } else { g.cursor() });
        }
        if resp.drag_started() {
            self.grab = resp.interact_pointer_pos().map(|p| hit(r, p)).filter(Grab::any);
        }
        if let Some(g) = self.grab
            && resp.dragged()
        {
            let d = resp.drag_delta() / img.size();
            let ed = &mut self.edit;
            if g.whole {
                let dx = d.x.clamp(-ed.x0, 1.0 - ed.x1);
                let dy = d.y.clamp(-ed.y0, 1.0 - ed.y1);
                ed.x0 += dx;
                ed.x1 += dx;
                ed.y0 += dy;
                ed.y1 += dy;
            }
            if g.left {
                ed.x0 = (ed.x0 + d.x).clamp(0.0, 1.0);
            }
            if g.right {
                ed.x1 = (ed.x1 + d.x).clamp(0.0, 1.0);
            }
            if g.top {
                ed.y0 = (ed.y0 + d.y).clamp(0.0, 1.0);
            }
            if g.bottom {
                ed.y1 = (ed.y1 + d.y).clamp(0.0, 1.0);
            }
        }
        if resp.drag_stopped() {
            self.grab = None;
            self.edit = self.edit.normalized();
        }
    }
}

fn overview(ui: &mut egui::Ui, tex: Option<&TextureHandle>, info: &Info) {
    let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::hover());
    let rect = resp.rect;
    painter.rect_filled(rect, 0.0, Color32::from_gray(16));
    let (text, color) = match info.track {
        Track::Idle => ("Idle".to_string(), Color32::GRAY),
        Track::Tracking => (format!("Tracking, {} frames", info.frames.len()), GREEN),
        Track::Lost => ("Lost: pan back over a captured area".to_string(), RED),
    };
    if let (Some(tex), Some((px, py, ps, pw, ph))) = (tex, info.preview) {
        let mut bounds: Vec<(i32, i32, usize, usize)> = info.frames.clone();
        if let (Some((x, y)), Some((w, h))) = (info.pos, info.dims) {
            bounds.push((x, y, w, h));
        }
        let x0 = bounds.iter().map(|f| f.0).min().unwrap_or(0) as f32;
        let y0 = bounds.iter().map(|f| f.1).min().unwrap_or(0) as f32;
        let x1 = bounds.iter().map(|f| f.0 + f.2 as i32).max().unwrap_or(1) as f32;
        let y1 = bounds.iter().map(|f| f.1 + f.3 as i32).max().unwrap_or(1) as f32;
        let zoom = ((rect.width() - 16.0) / (x1 - x0)).min((rect.height() - 34.0) / (y1 - y0)).max(0.001);
        let origin = rect.center() + vec2(0.0, 9.0) - vec2((x0 + x1) / 2.0, (y0 + y1) / 2.0) * zoom;
        let to_screen = |x: f32, y: f32| origin + vec2(x, y) * zoom;
        let img = Rect::from_min_max(
            to_screen(px as f32, py as f32),
            to_screen((px + pw as i32 * ps) as f32, (py + ph as i32 * ps) as f32),
        );
        let painter = painter.with_clip_rect(rect);
        painter.image(tex.id(), img, UV, Color32::WHITE);
        if let (Some((x, y)), Some((w, h))) = (info.pos, info.dims) {
            let r = Rect::from_min_max(to_screen(x as f32, y as f32), to_screen((x + w as i32) as f32, (y + h as i32) as f32));
            let c = if info.track == Track::Tracking { GREEN } else { RED };
            painter.rect_stroke(r, 0.0, Stroke::new(2.0, c), StrokeKind::Outside);
        }
    }
    painter.text(rect.left_top() + vec2(8.0, 6.0), Align2::LEFT_TOP, text, FontId::proportional(13.0), color);
}

fn hit(r: Rect, p: Pos2) -> Grab {
    let tol = 9.0;
    let in_y = p.y > r.top() - tol && p.y < r.bottom() + tol;
    let in_x = p.x > r.left() - tol && p.x < r.right() + tol;
    let mut g = Grab {
        left: in_y && (p.x - r.left()).abs() < tol,
        right: in_y && (p.x - r.right()).abs() < tol,
        top: in_x && (p.y - r.top()).abs() < tol,
        bottom: in_x && (p.y - r.bottom()).abs() < tol,
        whole: false,
    };
    if !g.any() && r.contains(p) {
        g.whole = true;
    }
    g
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let info = self.sync(&ctx);
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z)) {
            self.worker.send(Cmd::Undo);
        }
        egui::Panel::left("controls").resizable(false).default_size(300.0).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.controls(ui, &info));
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.add_space(3.0);
            self.status_bar(ui, &info);
            ui.add_space(1.0);
        });
        if self.pinned {
            let builder = egui::ViewportBuilder::default()
                .with_title("akef-mosaic preview")
                .with_inner_size([440.0, 300.0])
                .with_min_inner_size([200.0, 140.0])
                .with_always_on_top();
            let tex = self.tex.clone();
            let closed = ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("pinned"), builder, |ui, _| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| overview(ui, tex.as_ref(), &info));
                ui.ctx().input(|i| i.viewport().close_requested())
            });
            if closed {
                self.pinned = false;
            }
        }
        egui::CentralPanel::default().show(ui, |ui| match self.view {
            View::Mosaic => self.mosaic(ui, &info),
            View::Region => self.region_editor(ui, &info),
        });
    }
}
