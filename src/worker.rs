use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rayon::prelude::*;

use crate::capture::{Live, Slot, Target};
use crate::compose::{self, Blend, Layers, Preview};
use crate::hud::{self, HudMask, HudModel};
use crate::img::{Gray, Rgba, unrot_vec};
use crate::region::Region;
use crate::stitcher::{Mask, Params, Push, Screen, Stitcher, Track};
use crate::video;

pub enum Cmd {
    StartLive(Target),
    StopLive,
    ImportImages(Vec<PathBuf>),
    ImportVideo(PathBuf),
    SetRegion(Region),
    SetParams(Params),
    SetAutoMask(bool),
    SetEdges(bool),
    ResetHud,
    Undo,
    RemoveAt(i32, i32),
    Clear,
    Export(PathBuf, Blend, bool),
    SuggestRegion,
    Feed(Rgba),
}

pub struct PreviewImage {
    pub x: i32,
    pub y: i32,
    pub scale: i32,
    pub w: usize,
    pub h: usize,
    pub rgba: Arc<Vec<u8>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HudState {
    Off,
    Learning(u32),
    Active,
}

pub struct Shared {
    pub preview: Option<PreviewImage>,
    pub preview_version: u64,
    pub frames: Vec<(i32, i32, usize, usize)>,
    pub pos: Option<(i32, i32)>,
    pub dims: Option<(usize, usize)>,
    pub canvas: Option<(usize, usize)>,
    pub track: Track,
    pub score: f32,
    pub rot: u8,
    pub live: bool,
    pub status: String,
    pub busy: Option<(String, f32)>,
    pub snapshot: Option<Arc<Rgba>>,
    pub snapshot_version: u64,
    pub hud_mask: Option<Arc<HudMask>>,
    pub hud_version: u64,
    pub hud_state: HudState,
    pub suggestion: Option<Region>,
    pub suggestion_version: u64,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            preview: None,
            preview_version: 0,
            frames: Vec::new(),
            pos: None,
            dims: None,
            canvas: None,
            track: Track::Idle,
            score: 0.0,
            rot: 0,
            live: false,
            status: "Ready".into(),
            busy: None,
            snapshot: None,
            snapshot_version: 0,
            hud_mask: None,
            hud_version: 0,
            hud_state: HudState::Learning(0),
            suggestion: None,
            suggestion_version: 0,
        }
    }
}

pub type Repaint = Arc<dyn Fn() + Send + Sync>;

pub struct Worker {
    tx: Sender<Cmd>,
    pub shared: Arc<Mutex<Shared>>,
}

impl Worker {
    pub fn spawn(region: Region, params: Params, auto_mask: bool, edges: bool, repaint: Repaint) -> Self {
        let (tx, rx) = channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let s = shared.clone();
        std::thread::spawn(move || State::new(region, params, auto_mask, edges, s, repaint).run(rx));
        Self { tx, shared }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

const SNAPSHOT_W: usize = 1600;

struct State {
    stitcher: Stitcher,
    region: Region,
    preview: Preview,
    preview_seen: u64,
    shared: Arc<Mutex<Shared>>,
    repaint: Repaint,
    live: Option<Live>,
    slot: Slot,
    hud: HudModel,
    hud_seen: u64,
    auto_mask: bool,
    edges: bool,
    frame_dims: Option<(usize, usize)>,
    last_sample: Option<Instant>,
    last_snapshot: Option<Instant>,
    last_frame: Instant,
    warned: bool,
    live_label: String,
    sample_pos: Option<(i32, i32)>,
    sample_rot: u8,
}

impl State {
    fn new(
        region: Region,
        params: Params,
        auto_mask: bool,
        edges: bool,
        shared: Arc<Mutex<Shared>>,
        repaint: Repaint,
    ) -> Self {
        Self {
            stitcher: Stitcher::new(params),
            region,
            preview: Preview::empty(),
            preview_seen: 0,
            shared,
            repaint,
            live: None,
            slot: Arc::new(Mutex::new(None)),
            hud: HudModel::default(),
            hud_seen: 0,
            auto_mask,
            edges,
            frame_dims: None,
            last_sample: None,
            last_snapshot: None,
            last_frame: Instant::now(),
            warned: false,
            live_label: String::new(),
            sample_pos: None,
            sample_rot: 0,
        }
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        loop {
            match rx.recv_timeout(Duration::from_millis(8)) {
                Ok(cmd) => self.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let frame = self.slot.lock().unwrap().take();
            if let Some(f) = frame {
                self.last_frame = Instant::now();
                if self.warned {
                    self.warned = false;
                    self.set_status(format!("Capturing {}", self.live_label));
                }
                self.feed(f);
                self.publish();
            } else if self.live.is_some() && !self.warned && self.last_frame.elapsed() > Duration::from_secs(5) {
                self.warned = true;
                self.set_status("No new frames for a few seconds. If the game window is minimized, restore it.");
                self.publish();
            }
            if self.live.as_ref().is_some_and(Live::is_finished) {
                self.live = None;
                self.set_status("Capture ended (the window was closed or minimized).");
                self.publish();
            }
        }
        if let Some(l) = self.live.take() {
            l.stop();
        }
    }

    fn set_status(&self, s: impl Into<String>) {
        self.shared.lock().unwrap().status = s.into();
    }

    fn set_busy(&self, b: Option<(String, f32)>) {
        self.shared.lock().unwrap().busy = b;
        (self.repaint)();
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::StartLive(t) => {
                if let Some(l) = self.live.take() {
                    l.stop();
                }
                match Live::start(&t, self.slot.clone()) {
                    Ok(l) => {
                        self.live = Some(l);
                        self.last_frame = Instant::now();
                        self.warned = false;
                        self.live_label = t.label();
                        self.sample_pos = None;
                        self.set_status(format!("Capturing {}", t.label()));
                    }
                    Err(e) => self.set_status(format!("Could not start capture: {e}")),
                }
            }
            Cmd::StopLive => {
                if let Some(l) = self.live.take() {
                    l.stop();
                }
                self.set_status("Capture stopped");
            }
            Cmd::ImportImages(paths) => self.import_images(paths),
            Cmd::ImportVideo(path) => self.import_video(path),
            Cmd::SetRegion(r) => {
                if r != self.region {
                    self.region = r;
                    if !self.stitcher.kfs.is_empty() {
                        self.stitcher.clear();
                        self.set_status("Capture region changed; the mosaic was cleared.");
                    }
                    self.apply_mask();
                }
            }
            Cmd::SetParams(p) => self.stitcher.params = p,
            Cmd::SetAutoMask(on) => {
                self.auto_mask = on;
                self.apply_mask();
            }
            Cmd::SetEdges(on) => {
                self.edges = on;
                self.stitcher.touch();
            }
            Cmd::ResetHud => {
                self.hud.reset();
                self.apply_mask();
                self.set_status("HUD mask cleared. Pan around to learn it again.");
            }
            Cmd::Undo => self.stitcher.undo(),
            Cmd::RemoveAt(x, y) => self.stitcher.remove_at(x, y),
            Cmd::Clear => {
                self.stitcher.clear();
                self.set_status("Cleared");
            }
            Cmd::Export(path, blend, trim) => self.export(path, blend, trim),
            Cmd::Feed(f) => {
                let g = self.sample(&f, true);
                let res = self.push(f);
                if let Some(g) = g {
                    self.learn(g, hud::MIN_PAIRS, matches!(res, Ok(Push::Added | Push::Tracked)));
                }
            }
            Cmd::SuggestRegion => match self.hud.mask().and_then(HudMask::suggest_region) {
                Some(r) => {
                    let mut s = self.shared.lock().unwrap();
                    s.suggestion = Some(r);
                    s.suggestion_version += 1;
                    s.status = "Suggested the largest HUD-free area. Check it and press Apply.".into();
                }
                None => self.set_status("The HUD has not been learned yet. Pan around the base for a few seconds first."),
            },
        }
        self.publish();
    }

    fn mask_weights(&self) -> Option<&[f32]> {
        self.stitcher.mask.as_ref().map(|m| m.full.as_slice())
    }

    fn apply_mask(&mut self) {
        let mask = match (self.auto_mask, self.hud.mask(), self.frame_dims) {
            (true, Some(m), Some((fw, fh))) => {
                let (_, _, rw, rh) = self.region.pixels(fw, fh);
                let screen = m.weights(Region { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }, fw, fh);
                Some(Mask::new(m.weights(self.region, fw, fh), rw, rh).with_screen(screen, fw, fh))
            }
            _ => None,
        };
        self.stitcher.set_mask(mask);
        self.hud_seen = self.hud.version;
    }

    fn sample(&mut self, f: &Rgba, force: bool) -> Option<Gray> {
        if self.frame_dims != Some((f.w, f.h)) {
            self.frame_dims = Some((f.w, f.h));
            self.apply_mask();
        }
        let due = self.last_sample.is_none_or(|t| t.elapsed() >= Duration::from_millis(150));
        let g = (due || force).then(|| {
            self.last_sample = Some(Instant::now());
            hud::small_gray(f)
        });
        let snap_due = self.last_snapshot.is_none_or(|t| t.elapsed() >= Duration::from_millis(400));
        if snap_due || force {
            self.last_snapshot = Some(Instant::now());
            let mut s = self.shared.lock().unwrap();
            s.snapshot = Some(Arc::new(f.downscale_to_width(SNAPSHOT_W)));
            s.snapshot_version += 1;
        }
        g
    }

    fn learn(&mut self, g: Gray, min_pairs: u32, placed: bool) {
        let fw = self.frame_dims.map_or(g.w, |d| d.0);
        let scale = g.w as f32 / fw as f32;
        let pos = if placed { self.stitcher.pos } else { None };
        let rot = self.stitcher.rot;
        let shift = match (pos, self.sample_pos) {
            (Some(a), Some(b)) if rot == self.sample_rot => {
                let (dx, dy) = unrot_vec(a.0 - b.0, a.1 - b.1, rot);
                Some(((dx as f32 * scale).round() as i32, (dy as f32 * scale).round() as i32))
            }
            _ => None,
        };
        self.sample_pos = pos;
        self.sample_rot = rot;
        self.hud.observe(g, min_pairs, shift);
        if self.hud.version != self.hud_seen {
            self.apply_mask();
        }
    }

    fn split(&self, f: Rgba) -> (Rgba, Option<Screen>) {
        let (x, y, w, h) = self.region.pixels(f.w, f.h);
        let region = f.crop(x, y, w, h);
        (region, Some(Screen { rgba: f, ox: x as i32, oy: y as i32 }))
    }

    fn push(&mut self, f: Rgba) -> Result<Push, String> {
        let (region, screen) = self.split(f);
        let res = self.stitcher.push_frame(region, screen);
        if let Ok(Push::Added) = res {
            let mask = self.stitcher.mask.clone();
            self.preview.add(&self.stitcher.kfs, layers(&mask, self.edges));
            self.preview_seen = self.stitcher.version;
        }
        res
    }

    fn feed(&mut self, f: Rgba) {
        let g = self.sample(&f, false);
        let res = self.push(f);
        if let Err(e) = &res {
            self.set_status(e.clone());
        }
        if let Some(g) = g {
            self.learn(g, hud::MIN_PAIRS, matches!(res, Ok(Push::Added | Push::Tracked)));
        }
    }

    fn import_images(&mut self, paths: Vec<PathBuf>) {
        let total = paths.len();
        self.set_busy(Some((format!("Loading {total} images"), 0.0)));
        let loaded: Vec<Result<Rgba, String>> = paths
            .par_iter()
            .map(|p| {
                let img = image::open(p).map_err(|e| format!("{}: {e}", p.display()))?.to_rgba8();
                Ok(Rgba { w: img.width() as usize, h: img.height() as usize, data: img.into_raw() })
            })
            .collect();
        let (imgs, errors): (Vec<_>, Vec<_>) = loaded.into_iter().partition(Result::is_ok);
        let imgs: Vec<Rgba> = imgs.into_iter().map(Result::unwrap).collect();
        for img in &imgs {
            if let Some(g) = self.sample(img, true) {
                self.learn(g, 2, false);
            }
        }
        let regions: Vec<(Rgba, Option<Screen>)> = imgs.into_iter().map(|f| self.split(f)).collect();
        let shared = self.shared.clone();
        let repaint = self.repaint.clone();
        let progress = move |done: usize, total: usize| {
            shared.lock().unwrap().busy = Some((format!("Matching images {done}/{total}"), done as f32 / total as f32));
            repaint();
        };
        let n = regions.len();
        let res = self.stitcher.place_images(regions, &progress);
        let mask = self.stitcher.mask.clone();
        self.preview.rebuild(&self.stitcher.kfs, layers(&mask, self.edges));
        self.preview_seen = self.stitcher.version;
        self.set_busy(None);
        let mut msg = match res {
            Ok(0) => format!("Placed all {n} images."),
            Ok(f) => format!(
                "Placed {} of {n} images. {f} had too little overlap with the rest or are from a different view.",
                n - f
            ),
            Err(e) => e,
        };
        if !errors.is_empty() {
            msg += &format!(" {} files could not be read.", errors.len());
        }
        self.set_status(msg);
    }

    fn import_video(&mut self, path: PathBuf) {
        self.set_busy(Some(("Decoding video".into(), 0.0)));
        let mut added = 0;
        let res = video::decode(&path, 15, |f, n| {
            let g = self.sample(&f, true);
            let res = self.push(f);
            if let Some(g) = g {
                self.learn(g, hud::MIN_PAIRS, matches!(res, Ok(Push::Added | Push::Tracked)));
            }
            match res {
                Ok(Push::Added) => added += 1,
                Ok(_) => {}
                Err(e) => {
                    self.set_status(e);
                    return false;
                }
            }
            self.shared.lock().unwrap().busy = Some((format!("Video frame {n}, {added} keyframes"), 0.0));
            self.publish();
            true
        });
        self.set_busy(None);
        match res {
            Ok(n) => self.set_status(format!("Processed {n} video frames, added {added} keyframes.")),
            Err(e) => self.set_status(e),
        }
    }

    fn export(&mut self, path: PathBuf, blend: Blend, trim: bool) {
        let kfs = self.stitcher.kfs.clone();
        if kfs.is_empty() {
            self.set_status("Nothing to export yet.");
            return;
        }
        let mask = self.stitcher.mask.clone();
        let edges = self.edges;
        let shared = self.shared.clone();
        let repaint = self.repaint.clone();
        std::thread::spawn(move || {
            let report = |s: &str, p: f32| {
                shared.lock().unwrap().busy = Some((s.to_string(), p));
                repaint();
            };
            report("Composing", 0.0);
            let progress = |p: f32| report("Composing", p);
            let layers = Layers { trim, ..layers(&mask, edges) };
            let msg = match compose::compose(&kfs, blend, layers, &progress) {
                Some((img, _)) => {
                    report("Saving", 1.0);
                    match compose::save(&img, &path) {
                        Ok(()) => format!("Saved {}x{} to {}", img.w, img.h, path.display()),
                        Err(e) => format!("Could not save: {e}"),
                    }
                }
                None => "Nothing to export yet.".into(),
            };
            let mut s = shared.lock().unwrap();
            s.busy = None;
            s.status = msg;
            drop(s);
            repaint();
        });
    }

    fn publish(&mut self) {
        if self.preview_seen != self.stitcher.version {
            let mask = self.stitcher.mask.clone();
            self.preview.rebuild(&self.stitcher.kfs, layers(&mask, self.edges));
            self.preview_seen = self.stitcher.version;
        }
        let hud_state = if !self.auto_mask {
            HudState::Off
        } else if self.mask_weights().is_some() {
            HudState::Active
        } else {
            HudState::Learning(self.hud.pairs())
        };
        let mut s = self.shared.lock().unwrap();
        if s.preview_version != self.stitcher.version {
            s.preview_version = self.stitcher.version;
            s.preview = (self.preview.w > 0).then(|| PreviewImage {
                x: self.preview.x,
                y: self.preview.y,
                scale: self.preview.scale,
                w: self.preview.w,
                h: self.preview.h,
                rgba: Arc::new(self.preview.rgba.clone()),
            });
            s.frames = self.stitcher.kfs.iter().map(|k| (k.x, k.y, k.w(), k.h())).collect();
            s.canvas = compose::bounds(&self.stitcher.kfs).map(|b| (b.w, b.h));
        }
        if s.hud_version != self.hud.version {
            s.hud_version = self.hud.version;
            s.hud_mask = self.hud.mask().cloned().map(Arc::new);
        }
        s.hud_state = hud_state;
        s.pos = self.stitcher.pos;
        s.dims = self.stitcher.view_dims();
        s.rot = self.stitcher.rot;
        s.track = self.stitcher.track;
        s.score = self.stitcher.last_score;
        s.live = self.live.is_some();
        drop(s);
        (self.repaint)();
    }
}

fn layers(mask: &Option<Arc<Mask>>, edges: bool) -> Layers<'_> {
    Layers {
        region: mask.as_ref().map(|m| m.full.as_slice()),
        screen: mask.as_ref().and_then(|m| m.screen.as_deref()),
        edges,
        trim: false,
    }
}
