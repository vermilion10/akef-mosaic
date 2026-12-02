use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::prelude::*;

use crate::img::{Rgba, rot_point, unrot_point};
use crate::stitcher::Keyframe;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Center,
    Median,
}

pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
}

#[derive(Clone, Copy, Default)]
pub struct Layers<'a> {
    pub region: Option<&'a [f32]>,
    pub screen: Option<&'a [f32]>,
    pub edges: bool,
    pub trim: bool,
}

struct Src<'a> {
    img: &'a Rgba,
    rot: u8,
    x: i32,
    y: i32,
    clip: (i32, i32, i32, i32),
    mask: Option<&'a [f32]>,
    mask_at: (i32, i32, usize),
    rx: f32,
    ry: f32,
    rw: f32,
    rh: f32,
}

impl Src<'_> {
    fn x0(&self) -> i32 {
        self.x + self.clip.0
    }

    fn y0(&self) -> i32 {
        self.y + self.clip.1
    }

    fn x1(&self) -> i32 {
        self.x + self.clip.2
    }

    fn y1(&self) -> i32 {
        self.y + self.clip.3
    }

    #[inline]
    fn at(&self, wx: i32, wy: i32) -> Option<(usize, usize, f32)> {
        let (u, v) = (wx - self.x, wy - self.y);
        if u < self.clip.0 || v < self.clip.1 || u >= self.clip.2 || v >= self.clip.3 {
            return None;
        }
        let (sx, sy) = unrot_point(u as usize, v as usize, self.rot, self.img.w, self.img.h);
        let (mx, my, mw) = self.mask_at;
        if self.mask.is_some_and(|m| m[(sy as i32 - my) as usize * mw + (sx as i32 - mx) as usize] < 0.5) {
            return None;
        }
        let dx = (u as f32 - self.rx + 0.5) / self.rw - 0.5;
        let dy = (v as f32 - self.ry + 0.5) / self.rh - 0.5;
        Some((sx, sy, dx * dx + dy * dy))
    }
}

fn source<'a>(k: &'a Keyframe, l: &Layers<'a>) -> Src<'a> {
    let (img, ox, oy) = k.image();
    let (sw, sh) = k.screen_dims();
    let r = k.rot();
    let a = rot_point(ox as usize, oy as usize, r, img.w, img.h);
    let b = rot_point(ox as usize + sw - 1, oy as usize + sh - 1, r, img.w, img.h);
    let (rx, ry) = (a.0.min(b.0) as i32, a.1.min(b.1) as i32);
    let (rw, rh) = (k.w() as i32, k.h() as i32);
    let (cw, ch) = if r % 2 == 1 { (img.h, img.w) } else { (img.w, img.h) };
    let base = |clip, mask, mask_at| Src {
        img,
        rot: r,
        x: k.x - rx,
        y: k.y - ry,
        clip,
        mask,
        mask_at,
        rx: rx as f32,
        ry: ry as f32,
        rw: rw as f32,
        rh: rh as f32,
    };
    match l.screen {
        Some(m) if l.edges && k.has_screen() && m.len() == img.w * img.h => {
            base((0, 0, cw as i32, ch as i32), Some(m), (0, 0, img.w))
        }
        _ => base((rx, ry, rx + rw, ry + rh), l.region, (ox, oy, sw)),
    }
}

pub fn bounds(kfs: &[Arc<Keyframe>]) -> Option<Bounds> {
    let x0 = kfs.iter().map(|k| k.x).min()?;
    let y0 = kfs.iter().map(|k| k.y).min()?;
    let x1 = kfs.iter().map(|k| k.x + k.w() as i32).max()?;
    let y1 = kfs.iter().map(|k| k.y + k.h() as i32).max()?;
    Some(Bounds { x: x0, y: y0, w: (x1 - x0) as usize, h: (y1 - y0) as usize })
}

fn src_bounds(srcs: &[Src]) -> Option<Bounds> {
    let x0 = srcs.iter().map(Src::x0).min()?;
    let y0 = srcs.iter().map(Src::y0).min()?;
    let x1 = srcs.iter().map(Src::x1).max()?;
    let y1 = srcs.iter().map(Src::y1).max()?;
    Some(Bounds { x: x0, y: y0, w: (x1 - x0) as usize, h: (y1 - y0) as usize })
}

#[inline]
fn luma(p: [u8; 4]) -> u32 {
    p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114
}

const TURNED: f32 = 100.0;

fn sample(list: &[&Src], wx: i32, wy: i32, blend: Blend, buf: &mut Vec<([u8; 4], f32)>) -> [u8; 4] {
    buf.clear();
    for s in list {
        if let Some((lx, ly, d)) = s.at(wx, wy) {
            buf.push((s.img.px(lx, ly), if s.rot == 0 { d } else { d + TURNED }));
        }
    }
    if buf.iter().any(|b| b.1 < TURNED) {
        buf.retain(|b| b.1 < TURNED);
    }
    if buf.is_empty() {
        return [0; 4];
    }
    if blend == Blend::Median && buf.len() >= 3 {
        buf.sort_by_key(|s| luma(s.0));
        let mut p = buf[buf.len() / 2].0;
        p[3] = 255;
        return p;
    }
    let mut p = buf.iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0;
    p[3] = 255;
    p
}

pub fn compose(
    kfs: &[Arc<Keyframe>],
    blend: Blend,
    layers: Layers,
    progress: &(dyn Fn(f32) + Sync),
) -> Option<(Rgba, Bounds)> {
    let srcs: Vec<Src> = kfs.iter().map(|k| source(k, &layers)).collect();
    let b = src_bounds(&srcs)?;
    let mut out = Rgba::new(b.w, b.h);
    const BAND: usize = 128;
    let bands = b.h.div_ceil(BAND);
    let done = AtomicUsize::new(0);
    out.data.par_chunks_mut(b.w * 4 * BAND).enumerate().for_each(|(bi, chunk)| {
        let rows = chunk.len() / (b.w * 4);
        let wy0 = b.y + (bi * BAND) as i32;
        let mut buf = Vec::new();
        for tx in (0..b.w).step_by(BAND) {
            let tw = BAND.min(b.w - tx);
            let wx0 = b.x + tx as i32;
            let list: Vec<&Src> = srcs
                .iter()
                .filter(|s| s.x0() < wx0 + tw as i32 && s.y0() < wy0 + rows as i32 && s.x1() > wx0 && s.y1() > wy0)
                .collect();
            if list.is_empty() {
                continue;
            }
            for r in 0..rows {
                for c in 0..tw {
                    let p = sample(&list, wx0 + c as i32, wy0 + r as i32, blend, &mut buf);
                    let i = (r * b.w + tx + c) * 4;
                    chunk[i..i + 4].copy_from_slice(&p);
                }
            }
        }
        progress((done.fetch_add(1, Ordering::Relaxed) + 1) as f32 / bands as f32);
    });
    let (out, b) = trim(out, b);
    Some(if layers.trim { trim_ragged(out, b, 0.85) } else { (out, b) })
}

fn trim_ragged(img: Rgba, b: Bounds, min: f32) -> (Rgba, Bounds) {
    let (w, h) = (img.w, img.h);
    let mut sat = vec![0u32; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0u32;
        for x in 0..w {
            row += (img.data[(y * w + x) * 4 + 3] != 0) as u32;
            sat[(y + 1) * (w + 1) + x + 1] = sat[y * (w + 1) + x + 1] + row;
        }
    }
    let area = |x0: usize, y0: usize, x1: usize, y1: usize| {
        sat[y1 * (w + 1) + x1] + sat[y0 * (w + 1) + x0] - sat[y0 * (w + 1) + x1] - sat[y1 * (w + 1) + x0]
    };
    let (mut x0, mut y0, mut x1, mut y1) = (0, 0, w, h);
    while x1 - x0 > 16 && y1 - y0 > 16 {
        let (cw, ch) = ((x1 - x0) as f32, (y1 - y0) as f32);
        let edges = [
            area(x0, y0, x1, y0 + 1) as f32 / cw,
            area(x0, y1 - 1, x1, y1) as f32 / cw,
            area(x0, y0, x0 + 1, y1) as f32 / ch,
            area(x1 - 1, y0, x1, y1) as f32 / ch,
        ];
        let (worst, &cov) = edges.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        if cov >= min {
            break;
        }
        match worst {
            0 => y0 += 1,
            1 => y1 -= 1,
            2 => x0 += 1,
            _ => x1 -= 1,
        }
    }
    let out = img.crop(x0, y0, x1 - x0, y1 - y0);
    let nb = Bounds { x: b.x + x0 as i32, y: b.y + y0 as i32, w: out.w, h: out.h };
    (out, nb)
}

fn trim(img: Rgba, b: Bounds) -> (Rgba, Bounds) {
    let covered = |x: usize, y: usize| img.data[(y * img.w + x) * 4 + 3] != 0;
    let rows: Vec<usize> = (0..img.h).filter(|&y| (0..img.w).any(|x| covered(x, y))).collect();
    let cols: Vec<usize> = (0..img.w).filter(|&x| (0..img.h).any(|y| covered(x, y))).collect();
    let (Some(&y0), Some(&y1), Some(&x0), Some(&x1)) = (rows.first(), rows.last(), cols.first(), cols.last()) else {
        return (img, b);
    };
    let out = img.crop(x0, y0, x1 + 1 - x0, y1 + 1 - y0);
    let nb = Bounds { x: b.x + x0 as i32, y: b.y + y0 as i32, w: out.w, h: out.h };
    (out, nb)
}

pub fn save(img: &Rgba, path: &Path) -> Result<(), String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("png").to_ascii_lowercase();
    let (w, h) = (img.w as u32, img.h as u32);
    let res = if ext == "jpg" || ext == "jpeg" {
        let rgb: Vec<u8> = img.data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        image::RgbImage::from_raw(w, h, rgb).unwrap().save(path)
    } else {
        image::RgbaImage::from_raw(w, h, img.data.clone()).unwrap().save(path)
    };
    res.map_err(|e| e.to_string())
}

pub struct Preview {
    pub x: i32,
    pub y: i32,
    pub scale: i32,
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    dist: Vec<f32>,
}

const PREVIEW_MAX: usize = 4096;

impl Preview {
    pub fn empty() -> Self {
        Self { x: 0, y: 0, scale: 4, w: 0, h: 0, rgba: Vec::new(), dist: Vec::new() }
    }

    pub fn rebuild(&mut self, kfs: &[Arc<Keyframe>], layers: Layers) {
        let srcs: Vec<Src> = kfs.iter().map(|k| source(k, &layers)).collect();
        let Some(b) = src_bounds(&srcs) else {
            *self = Self::empty();
            return;
        };
        let (mw, mh) = (srcs[0].x1() - srcs[0].x0(), srcs[0].y1() - srcs[0].y0());
        let (x0, y0) = (b.x - mw, b.y - mh);
        let (fw, fh) = (b.w as i32 + 2 * mw, b.h as i32 + 2 * mh);
        let scale = 4.max((fw.max(fh) as usize).div_ceil(PREVIEW_MAX) as i32);
        self.x = x0;
        self.y = y0;
        self.scale = scale;
        self.w = (fw / scale) as usize + 1;
        self.h = (fh / scale) as usize + 1;
        self.rgba = vec![0; self.w * self.h * 4];
        self.dist = vec![f32::MAX; self.w * self.h];
        for s in &srcs {
            self.draw(s);
        }
    }

    pub fn add(&mut self, kfs: &[Arc<Keyframe>], layers: Layers) {
        let Some(k) = kfs.last() else { return };
        let s = source(k, &layers);
        let fits = self.w > 0
            && s.x0() >= self.x
            && s.y0() >= self.y
            && s.x1() <= self.x + self.w as i32 * self.scale
            && s.y1() <= self.y + self.h as i32 * self.scale;
        if fits {
            self.draw(&s);
        } else {
            self.rebuild(kfs, layers);
        }
    }

    fn draw(&mut self, s: &Src) {
        let sc = self.scale;
        let px0 = (s.x0() - self.x).div_euclid(sc).max(0);
        let py0 = (s.y0() - self.y).div_euclid(sc).max(0);
        let px1 = ((s.x1() - self.x) / sc + 1).min(self.w as i32);
        let py1 = ((s.y1() - self.y) / sc + 1).min(self.h as i32);
        for py in py0..py1 {
            for px in px0..px1 {
                let Some((lx, ly, d)) = s.at(self.x + px * sc, self.y + py * sc) else { continue };
                let d = if s.rot == 0 { d } else { d + TURNED };
                let i = py as usize * self.w + px as usize;
                if d < self.dist[i] {
                    self.dist[i] = d;
                    let mut p = s.img.px(lx, ly);
                    p[3] = 255;
                    self.rgba[i * 4..i * 4 + 4].copy_from_slice(&p);
                }
            }
        }
    }
}
