use crate::img::{Gray, Rgba};
use crate::region::Region;

pub const MASK_W: usize = 1920;

#[derive(Clone)]
pub struct HudMask {
    pub w: usize,
    pub h: usize,
    pub hud: Vec<bool>,
}

impl HudMask {
    pub fn weights(&self, region: Region, fw: usize, fh: usize) -> Vec<f32> {
        let (x0, y0, rw, rh) = region.pixels(fw, fh);
        let sx = self.w as f32 / fw as f32;
        let sy = self.h as f32 / fh as f32;
        let at = |x: i32, y: i32| -> f32 {
            let x = x.clamp(0, self.w as i32 - 1) as usize;
            let y = y.clamp(0, self.h as i32 - 1) as usize;
            if self.hud[y * self.w + x] { 0.0 } else { 1.0 }
        };
        let mut out = vec![0f32; rw * rh];
        for y in 0..rh {
            let my = (y0 + y) as f32 * sy - 0.5;
            let (iy, fy) = (my.floor() as i32, my - my.floor());
            for x in 0..rw {
                let mx = (x0 + x) as f32 * sx - 0.5;
                let (ix, fx) = (mx.floor() as i32, mx - mx.floor());
                let top = at(ix, iy) * (1.0 - fx) + at(ix + 1, iy) * fx;
                let bot = at(ix, iy + 1) * (1.0 - fx) + at(ix + 1, iy + 1) * fx;
                out[y * rw + x] = top * (1.0 - fy) + bot * fy;
            }
        }
        out
    }

    pub fn coverage(&self) -> f32 {
        self.hud.iter().filter(|&&h| h).count() as f32 / self.hud.len() as f32
    }

    pub fn suggest_region(&self) -> Option<Region> {
        let cell = (self.w / 80).max(1);
        let (cw, ch) = (self.w / cell, self.h / cell);
        let mut good = vec![false; cw * ch];
        for cy in 0..ch {
            for cx in 0..cw {
                let mut n = 0;
                for y in cy * cell..(cy + 1) * cell {
                    for x in cx * cell..(cx + 1) * cell {
                        n += self.hud[y * self.w + x] as usize;
                    }
                }
                good[cy * cw + cx] = n * 4 < cell * cell;
            }
        }
        let (x0, y0, x1, y1) = largest_rect(&good, cw, ch)?;
        let half = cell as f32 * 0.5;
        Some(
            Region {
                x0: ((x0 * cell) as f32 + half) / self.w as f32,
                y0: ((y0 * cell) as f32 + half) / self.h as f32,
                x1: ((x1 * cell) as f32 - half) / self.w as f32,
                y1: ((y1 * cell) as f32 - half) / self.h as f32,
            }
            .normalized(),
        )
    }
}

pub struct HudModel {
    w: usize,
    h: usize,
    prev: Option<Gray>,
    changed: Vec<u16>,
    motion: Vec<f32>,
    moved: Vec<f32>,
    still: Vec<f32>,
    compensated: Vec<u16>,
    pairs: u32,
    mask: Option<HudMask>,
    pub version: u64,
}

pub const MIN_PAIRS: u32 = 6;
const FREEZE_PAIRS: u32 = 120;

pub fn small_gray(f: &Rgba) -> Gray {
    let g = f.to_gray();
    let w = MASK_W.min(g.w);
    g.resize_area(w, (g.h * w / g.w).max(1))
}

impl Default for HudModel {
    fn default() -> Self {
        Self {
            w: 0,
            h: 0,
            prev: None,
            changed: Vec::new(),
            motion: Vec::new(),
            moved: Vec::new(),
            still: Vec::new(),
            compensated: Vec::new(),
            pairs: 0,
            mask: None,
            version: 0,
        }
    }
}

impl HudModel {
    pub fn reset(&mut self) {
        let v = self.version + 1;
        *self = Self::default();
        self.version = v;
    }

    pub fn mask(&self) -> Option<&HudMask> {
        self.mask.as_ref()
    }

    pub fn pairs(&self) -> u32 {
        self.pairs
    }

    pub fn observe(&mut self, g: Gray, min_pairs: u32, shift: Option<(i32, i32)>) -> bool {
        if (g.w, g.h) != (self.w, self.h) {
            self.reset();
            self.w = g.w;
            self.h = g.h;
            self.changed = vec![0; g.w * g.h];
            self.motion = vec![0.0; g.w * g.h];
            self.moved = vec![0.0; g.w * g.h];
            self.still = vec![0.0; g.w * g.h];
            self.compensated = vec![0; g.w * g.h];
        }
        let Some(prev) = self.prev.replace(g) else { return false };
        if self.pairs >= FREEZE_PAIRS {
            return false;
        }
        let cur = self.prev.as_ref().unwrap();
        let diff: Vec<f32> = cur.data.iter().zip(&prev.data).map(|(a, b)| (a - b).abs()).collect();
        let mean = diff.iter().sum::<f32>() / diff.len() as f32;
        if mean < 4.0 {
            return false;
        }
        let limit = (median(&diff) * 0.35).max(6.0);
        for ((c, m), d) in self.changed.iter_mut().zip(self.motion.iter_mut()).zip(&diff) {
            *c += (*d > limit) as u16;
            *m += d;
        }
        if let Some((dx, dy)) = shift.filter(|&(dx, dy)| self.mask.is_some() && dx.abs() + dy.abs() >= 3) {
            let known = self.mask.as_ref().map(|m| m.hud.as_slice());
            compensate(&mut self.moved, &mut self.still, &mut self.compensated, known, cur, &prev, &diff, dx, dy);
        }
        self.pairs += 1;
        if self.pairs < min_pairs || (self.mask.is_some() && self.pairs % 4 != 0) {
            return false;
        }
        self.rebuild()
    }

    fn rebuild(&mut self) -> bool {
        let need = (self.pairs as f32 * 0.25).max(1.0);
        let (w, h) = (self.w, self.h);
        let motion = box_blur(&self.motion, w, h, 4);
        let dull = median(&motion) * 0.45;
        let base: Vec<bool> =
            (0..w * h).map(|i| (self.changed[i] as f32) < need || motion[i] < dull).collect();
        let ratios: Vec<f32> = (0..w * h)
            .step_by(7)
            .filter(|&i| !base[i] && self.compensated[i] >= 8 && self.still[i] > 0.0)
            .map(|i| self.moved[i] / self.still[i])
            .collect();
        let bar = if ratios.len() > 100 { (median(&ratios) * 3.0).max(0.35) } else { f32::MAX };
        let voted: Vec<bool> = (0..w * h)
            .map(|i| {
                let n = self.compensated[i] as f32;
                !base[i] && n >= 8.0 && self.moved[i] > 4.0 * n && self.moved[i] > bar * self.still[i]
            })
            .collect();
        let use_votes = voted.iter().filter(|&&v| v).count() * 100 <= w * h * 15;
        let raw: Vec<bool> = (0..w * h).map(|i| base[i] || (use_votes && voted[i])).collect();
        let raw = drop_specks(raw, w, h, (w * h / 60_000).max(6));
        let inv: Vec<bool> = raw.iter().map(|&v| !v).collect();
        let raw: Vec<bool> = drop_specks(inv, w, h, (w * h / 20_000).max(20)).iter().map(|&v| !v).collect();
        let r = (w / 400).max(2);
        let closed = erode(&dilate(&raw, w, h, r), w, h, r);
        let hud = dilate(&closed, w, h, 2);
        if hud.iter().filter(|&&v| v).count() * 10 > w * h * 7 {
            return false;
        }
        let changed = match &self.mask {
            Some(m) => m.hud.iter().zip(&hud).filter(|(a, b)| a != b).count() * 400 > hud.len(),
            None => true,
        };
        if changed {
            self.mask = Some(HudMask { w, h, hud });
            self.version += 1;
        }
        changed
    }
}

#[allow(clippy::too_many_arguments)]
fn compensate(
    moved: &mut [f32],
    still: &mut [f32],
    count: &mut [u16],
    known: Option<&[bool]>,
    cur: &Gray,
    prev: &Gray,
    diff: &[f32],
    dx: i32,
    dy: i32,
) {
    let (w, h) = (cur.w as i32, cur.h as i32);
    for y in 0..h {
        let py = y + dy;
        if py < 0 || py >= h {
            continue;
        }
        for x in 0..w {
            let px = x + dx;
            if px < 0 || px >= w {
                continue;
            }
            let (i, j) = ((y * w + x) as usize, (py * w + px) as usize);
            if known.is_some_and(|k| k[j] && !k[i]) {
                continue;
            }
            moved[i] += (cur.data[i] - prev.data[j]).abs();
            still[i] += diff[i];
            count[i] += 1;
        }
    }
}

fn dilate(m: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    let mut tmp = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            tmp[y * w + x] = (x.saturating_sub(r)..(x + r + 1).min(w)).any(|xx| m[y * w + xx]);
        }
    }
    let mut out = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = (y.saturating_sub(r)..(y + r + 1).min(h)).any(|yy| tmp[yy * w + x]);
        }
    }
    out
}

fn erode(m: &[bool], w: usize, h: usize, r: usize) -> Vec<bool> {
    let inv: Vec<bool> = m.iter().map(|&v| !v).collect();
    dilate(&inv, w, h, r).into_iter().map(|v| !v).collect()
}

fn drop_specks(mut m: Vec<bool>, w: usize, h: usize, min: usize) -> Vec<bool> {
    let mut seen = vec![false; w * h];
    let mut stack = Vec::new();
    let mut blob = Vec::new();
    for start in 0..w * h {
        if !m[start] || seen[start] {
            continue;
        }
        blob.clear();
        stack.push(start);
        seen[start] = true;
        while let Some(i) = stack.pop() {
            blob.push(i);
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if m[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        if blob.len() < min {
            for &i in &blob {
                m[i] = false;
            }
        }
    }
    m
}

fn box_blur(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut tmp = vec![0f32; w * h];
    for y in 0..h {
        let row = &v[y * w..(y + 1) * w];
        let mut acc: f32 = row[..r.min(w)].iter().sum();
        for x in 0..w {
            if x + r < w {
                acc += row[x + r];
            }
            if x > r {
                acc -= row[x - r - 1];
            }
            let n = (x + r).min(w - 1) - x.saturating_sub(r) + 1;
            tmp[y * w + x] = acc / n as f32;
        }
    }
    let mut out = vec![0f32; w * h];
    for x in 0..w {
        let mut acc: f32 = (0..r.min(h)).map(|y| tmp[y * w + x]).sum();
        for y in 0..h {
            if y + r < h {
                acc += tmp[(y + r) * w + x];
            }
            if y > r {
                acc -= tmp[(y - r - 1) * w + x];
            }
            let n = (y + r).min(h - 1) - y.saturating_sub(r) + 1;
            out[y * w + x] = acc / n as f32;
        }
    }
    out
}

fn median(v: &[f32]) -> f32 {
    let mut v = v.to_vec();
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

fn largest_rect(good: &[bool], w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
    let mut heights = vec![0usize; w];
    let mut best = (0usize, (0, 0, 0, 0));
    for y in 0..h {
        for x in 0..w {
            heights[x] = if good[y * w + x] { heights[x] + 1 } else { 0 };
        }
        let mut stack: Vec<usize> = Vec::new();
        for x in 0..=w {
            let cur = if x < w { heights[x] } else { 0 };
            while let Some(&top) = stack.last() {
                if heights[top] < cur {
                    break;
                }
                stack.pop();
                let left = stack.last().map_or(0, |&l| l + 1);
                let area = heights[top] * (x - left);
                if area > best.0 {
                    best = (area, (left, y + 1 - heights[top], x, y + 1));
                }
            }
            stack.push(x);
        }
    }
    (best.0 > 0).then_some(best.1)
}
