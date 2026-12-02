use std::collections::HashMap;
use std::sync::Arc;

use rayon::prelude::*;

use crate::img::{Gray, Rgba, rot_point};
use crate::register::{self, Match, Spectrum};

pub struct Screen {
    pub rgba: Rgba,
    pub ox: i32,
    pub oy: i32,
}

pub struct Keyframe {
    pub id: u64,
    pub x: i32,
    pub y: i32,
    w: usize,
    h: usize,
    sw: usize,
    sh: usize,
    img: Rgba,
    ox: i32,
    oy: i32,
    full: bool,
    rot: u8,
    coarse: Gray,
}

impl Keyframe {
    pub fn w(&self) -> usize {
        self.w
    }

    pub fn h(&self) -> usize {
        self.h
    }

    pub fn image(&self) -> (&Rgba, i32, i32) {
        (&self.img, self.ox, self.oy)
    }

    pub fn screen_dims(&self) -> (usize, usize) {
        (self.sw, self.sh)
    }

    pub fn rot(&self) -> u8 {
        self.rot
    }

    pub fn has_screen(&self) -> bool {
        self.full
    }

    fn gray(&self) -> Gray {
        self.img.crop(self.ox as usize, self.oy as usize, self.sw, self.sh).to_gray().rot(self.rot)
    }
}

pub struct Prepared {
    region: Rgba,
    screen: Option<Screen>,
    gray: Gray,
    coarse: Gray,
}

struct View {
    r: u8,
    coarse: Gray,
    spec: Spectrum,
}

pub struct Mask {
    pub full: Vec<f32>,
    pub screen: Option<Vec<f32>>,
    full_rot: [Vec<f32>; 4],
    coarse_rot: [Vec<f32>; 4],
    turn_rot: Option<[Gray; 4]>,
}

impl Mask {
    pub fn new(full: Vec<f32>, w: usize, h: usize) -> Self {
        let (cw, ch) = register::coarse_dims(w, h);
        let fg = Gray { w, h, data: full.clone() };
        let cg = fg.resize_area(cw, ch);
        let full_rot = std::array::from_fn(|r| fg.rot(r as u8).data);
        let coarse_rot = std::array::from_fn(|r| cg.rot(r as u8).data);
        Self { full, screen: None, full_rot, coarse_rot, turn_rot: None }
    }

    pub fn with_screen(mut self, screen: Vec<f32>, w: usize, h: usize) -> Self {
        let small = Gray { w, h, data: screen.clone() }.resize_area((w / TURN_SCALE).max(1), (h / TURN_SCALE).max(1));
        self.turn_rot = Some(std::array::from_fn(|r| small.rot(r as u8)));
        self.screen = Some(screen);
        self
    }
}

const TURN_SCALE: usize = 2;

fn small_screen(s: &Screen) -> Gray {
    let g = s.rgba.to_gray();
    g.resize_area((g.w / TURN_SCALE).max(1), (g.h / TURN_SCALE).max(1))
}

fn center_square(g: &Gray) -> Gray {
    let side = g.w.min(g.h);
    g.crop((g.w - side) / 2, (g.h - side) / 2, side, side)
}

fn prepare(region: Rgba, screen: Option<Screen>) -> Prepared {
    let gray = region.to_gray();
    let (cw, ch) = register::coarse_dims(gray.w, gray.h);
    let coarse = gray.resize_area(cw, ch);
    Prepared { region, screen, gray, coarse }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub spacing: f32,
    pub min_score: f32,
}

impl Default for Params {
    fn default() -> Self {
        Self { spacing: 0.25, min_score: 0.7 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    Idle,
    Tracking,
    Lost,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Push {
    Added,
    Tracked,
    Missed,
}

pub struct Stitcher {
    pub kfs: Vec<Arc<Keyframe>>,
    pub mask: Option<Arc<Mask>>,
    specs: HashMap<u64, Spectrum>,
    pub params: Params,
    pub pos: Option<(i32, i32)>,
    pub rot: u8,
    pub track: Track,
    pub last_score: f32,
    pub version: u64,
    dims: Option<(usize, usize)>,
    pad: usize,
    miss: u32,
    relock: Option<((i32, i32, u8), u32)>,
    next_id: u64,
    layout: Option<(usize, usize, i32, i32)>,
    last_center: Option<(i32, i32)>,
    last_view: Option<(Gray, u8, (i32, i32))>,
    tracked: u32,
}

const MAX_MISSES: u32 = 8;

impl Stitcher {
    pub fn new(params: Params) -> Self {
        Self {
            kfs: Vec::new(),
            mask: None,
            specs: HashMap::new(),
            params,
            pos: None,
            rot: 0,
            track: Track::Idle,
            last_score: 0.0,
            version: 0,
            dims: None,
            pad: 0,
            miss: 0,
            relock: None,
            next_id: 0,
            layout: None,
            last_center: None,
            last_view: None,
            tracked: 0,
        }
    }

    pub fn dims(&self) -> Option<(usize, usize)> {
        self.dims
    }

    pub fn view_dims(&self) -> Option<(usize, usize)> {
        self.dims.map(|(w, h)| if self.rot % 2 == 1 { (h, w) } else { (w, h) })
    }

    pub fn clear(&mut self) {
        let params = self.params;
        let version = self.version + 1;
        let mask = self.mask.take();
        *self = Self::new(params);
        self.version = version;
        self.mask = mask;
    }

    fn coarse_mask(&self, r: u8) -> Option<&[f32]> {
        self.mask.as_ref().map(|m| m.coarse_rot[r as usize].as_slice())
    }

    fn full_mask(&self, r: u8) -> Option<&[f32]> {
        self.mask.as_ref().map(|m| m.full_rot[r as usize].as_slice())
    }

    fn spectrum(&self, coarse: &Gray, r: u8) -> Spectrum {
        register::spectrum_sized(coarse, self.coarse_mask(r), self.pad, self.pad)
    }

    fn view(&self, p: &Prepared, r: u8) -> View {
        let coarse = p.coarse.rot(r);
        let spec = self.spectrum(&coarse, r);
        View { r, coarse, spec }
    }

    pub fn set_mask(&mut self, mask: Option<Mask>) {
        let mask = mask.map(Arc::new);
        if let (Some(m), Some((w, h))) = (&mask, self.dims)
            && m.full.len() != w * h
        {
            return;
        }
        self.mask = mask;
        let specs: HashMap<u64, Spectrum> =
            self.kfs.par_iter().map(|k| (k.id, self.spectrum(&k.coarse, k.rot))).collect();
        self.specs = specs;
        self.version += 1;
    }

    pub fn touch(&mut self) {
        self.version += 1;
    }

    fn add(&mut self, p: Prepared, v: View, x: i32, y: i32) {
        self.next_id += 1;
        self.specs.insert(self.next_id, v.spec);
        let (sw, sh) = (p.region.w, p.region.h);
        let (w, h) = if v.r % 2 == 1 { (sh, sw) } else { (sw, sh) };
        let (img, ox, oy, full) = match p.screen {
            Some(s) => (s.rgba, s.ox, s.oy, true),
            None => (p.region, 0, 0, false),
        };
        self.kfs.push(Arc::new(Keyframe {
            id: self.next_id,
            x,
            y,
            w,
            h,
            sw,
            sh,
            img,
            ox,
            oy,
            full,
            rot: v.r,
            coarse: v.coarse,
        }));
        self.version += 1;
    }

    pub fn undo(&mut self) {
        if self.kfs.pop().is_some() {
            self.version += 1;
            if self.kfs.is_empty() {
                self.clear();
            }
        }
    }

    pub fn remove_at(&mut self, wx: i32, wy: i32) {
        let hit = self
            .kfs
            .iter()
            .enumerate()
            .filter(|(_, k)| wx >= k.x && wy >= k.y && wx < k.x + k.w() as i32 && wy < k.y + k.h() as i32)
            .min_by_key(|(_, k)| center_dist2(k, wx, wy))
            .map(|(i, _)| i);
        if let Some(i) = hit {
            self.kfs.remove(i);
            self.version += 1;
            if self.kfs.is_empty() {
                self.clear();
            }
        }
    }

    fn check_dims(&mut self, w: usize, h: usize) -> Result<(), String> {
        match self.dims {
            Some(d) if d != (w, h) && !self.kfs.is_empty() => {
                Err(format!("Frame size changed from {}x{} to {w}x{h}. Clear the capture to continue.", d.0, d.1))
            }
            _ => {
                if self.mask.as_ref().is_some_and(|m| m.full.len() != w * h) {
                    self.mask = None;
                }
                if self.dims != Some((w, h)) {
                    let (cw, ch) = register::coarse_dims(w, h);
                    self.pad = 2 * cw.max(ch);
                }
                self.dims = Some((w, h));
                Ok(())
            }
        }
    }

    fn to_full(&self, k: &Keyframe, m: &Match) -> (i32, i32) {
        let sx = k.w as f32 / k.coarse.w as f32;
        let sy = k.h as f32 / k.coarse.h as f32;
        ((m.ox as f32 * sx).round() as i32, (m.oy as f32 * sy).round() as i32)
    }

    fn placed(&self, i: usize, m: &Match) -> (i32, i32) {
        let k = &self.kfs[i];
        let (ox, oy) = self.to_full(k, m);
        (k.x + ox, k.y + oy)
    }

    fn frame_dims(&self, r: u8) -> (usize, usize) {
        let (w, h) = self.dims.unwrap_or((1, 1));
        if r % 2 == 1 { (h, w) } else { (w, h) }
    }

    fn screen_center(&self, x: i32, y: i32, r: u8) -> Option<(i32, i32)> {
        let (sw, sh, ox, oy) = self.layout?;
        let (rw, rh) = self.dims?;
        let a = rot_point(ox as usize, oy as usize, r, sw, sh);
        let b = rot_point(ox as usize + rw - 1, oy as usize + rh - 1, r, sw, sh);
        let (rx, ry) = (a.0.min(b.0) as i32, a.1.min(b.1) as i32);
        let (cw, ch) = if r % 2 == 1 { (sh, sw) } else { (sw, sh) };
        Some((x - rx + cw as i32 / 2, y - ry + ch as i32 / 2))
    }

    fn from_center(&self, c: (i32, i32), r: u8) -> Option<(i32, i32)> {
        let (sw, sh, ox, oy) = self.layout?;
        let (rw, rh) = self.dims?;
        let a = rot_point(ox as usize, oy as usize, r, sw, sh);
        let b = rot_point(ox as usize + rw - 1, oy as usize + rh - 1, r, sw, sh);
        let (rx, ry) = (a.0.min(b.0) as i32, a.1.min(b.1) as i32);
        let (cw, ch) = if r % 2 == 1 { (sh, sw) } else { (sw, sh) };
        Some((c.0 + rx - cw as i32 / 2, c.1 + ry - ch as i32 / 2))
    }

    fn detect_turn(&self, cur: &Gray) -> Option<(u8, (i32, i32), f32)> {
        let (last, lr, lc) = self.last_view.as_ref()?;
        if (cur.w, cur.h) != (last.w, last.h) {
            return None;
        }
        let side = last.w.min(last.h);
        let cs = side.min(256);
        let masks = self.mask.as_ref().and_then(|m| m.turn_rot.as_ref());
        let square = |g: &Gray| center_square(g);
        let mask_sq = |d: usize| masks.map(|m| square(&m[d]));
        let a = square(last);
        let ma = mask_sq(0);
        let ac = a.resize_area(cs, cs);
        let mac = ma.as_ref().map(|m| m.resize_area(cs, cs).data);
        let sa = register::spectrum(&ac, mac.as_deref());
        let tries: Vec<(u8, Option<Match>, Gray, Option<Gray>)> = (0..4u8)
            .into_par_iter()
            .map(|d| {
                let b = square(&cur.rot(d));
                let mb = mask_sq(d as usize);
                let bc = b.resize_area(cs, cs);
                let mbc = mb.as_ref().map(|m| m.resize_area(cs, cs).data);
                let sb = register::spectrum(&bc, mbc.as_deref());
                let m = register::register(&ac, &sa, &bc, &sb, 0.72, mac.as_deref(), mbc.as_deref());
                (d, m, b, mb)
            })
            .collect();
        let score = |t: &(u8, Option<Match>, Gray, Option<Gray>)| t.1.map_or(0.0, |m| m.score);
        let mut order: Vec<usize> = (0..4).collect();
        order.sort_by(|&x, &y| score(&tries[y]).total_cmp(&score(&tries[x])));
        let best = &tries[order[0]];
        let (d, best_score, second) = (best.0, score(best), score(&tries[order[1]]));
        if d == 0 || best_score < 0.45 || best_score - second < 0.12 {
            return None;
        }
        let m = best.1?;
        let s = side as f32 / cs as f32;
        let (ox, oy) = ((m.ox as f32 * s).round() as i32, (m.oy as f32 * s).round() as i32);
        let (ox, oy) = match register::refine(
            &a,
            &best.2,
            ox,
            oy,
            4,
            ma.as_ref().map(|g| g.data.as_slice()),
            best.3.as_ref().map(|g| g.data.as_slice()),
        ) {
            Some(r) => (r.ox, r.oy),
            None => (ox, oy),
        };
        let (dx, dy) = crate::img::rot_vec(ox * TURN_SCALE as i32, oy * TURN_SCALE as i32, *lr);
        Some(((lr + d) % 4, (lc.0 + dx, lc.1 + dy), best_score))
    }

    fn novelty(&self, x: i32, y: i32, r: u8) -> f32 {
        let (w, h) = self.frame_dims(r);
        let (cx, cy) = (x + w as i32 / 2, y + h as i32 / 2);
        self.kfs
            .iter()
            .filter(|k| k.rot == r)
            .map(|k| {
                let dx = (k.x + k.w as i32 / 2 - cx).abs() as f32 / w.min(k.w) as f32;
                let dy = (k.y + k.h as i32 / 2 - cy).abs() as f32 / h.min(k.h) as f32;
                dx.max(dy)
            })
            .fold(f32::MAX, f32::min)
    }

    fn try_ref(&self, i: usize, v: &View, min_overlap: f32) -> Option<(usize, u8, Match)> {
        let k = &self.kfs[i];
        let (ma, mb) = (self.coarse_mask(k.rot), self.coarse_mask(v.r));
        register::register(&k.coarse, &self.specs[&k.id], &v.coarse, &v.spec, min_overlap, ma, mb).map(|m| (i, v.r, m))
    }

    pub fn push_frame(&mut self, region: Rgba, screen: Option<Screen>) -> Result<Push, String> {
        self.check_dims(region.w, region.h)?;
        if let Some(s) = &screen {
            self.layout = Some((s.rgba.w, s.rgba.h, s.ox, s.oy));
        }
        let p = prepare(region, screen);
        if self.kfs.is_empty() {
            let v = self.view(&p, 0);
            self.rot = 0;
            self.add(p, v, 0, 0);
            self.pos = Some((0, 0));
            self.track = Track::Tracking;
            self.last_score = 1.0;
            return Ok(Push::Added);
        }
        let cur = self.view(&p, self.rot);
        let (fw, fh) = self.frame_dims(self.rot);
        let nearest = |n: usize, x: i32, y: i32| {
            let mut idx: Vec<usize> = (0..self.kfs.len()).collect();
            idx.sort_by_key(|&i| center_dist2(&self.kfs[i], x + fw as i32 / 2, y + fh as i32 / 2));
            idx.truncate(n);
            idx
        };
        let tracking_refs = |x: i32, y: i32| {
            let mut idx: Vec<usize> = (0..self.kfs.len()).collect();
            idx.sort_by_key(|&i| center_dist2(&self.kfs[i], x + fw as i32 / 2, y + fh as i32 / 2));
            let (mut same, other): (Vec<usize>, Vec<usize>) =
                idx.into_iter().partition(|&i| self.kfs[i].rot == self.rot);
            same.truncate(3);
            let extra = if same.is_empty() { 3 } else { 2 };
            same.extend(other.into_iter().take(extra));
            same
        };
        let accept = |(i, _, m): &(usize, u8, Match)| {
            if m.score >= self.params.min_score {
                return true;
            }
            let Some((px, py)) = self.pos else { return false };
            let (x, y) = self.placed(*i, m);
            let near = ((x - px).abs() as f32) < 0.1 * fw as f32 && ((y - py).abs() as f32) < 0.1 * fh as f32;
            near && m.score >= self.params.min_score - 0.15
        };

        let mut found = None;
        if let Some((x, y)) = self.pos {
            let refs = tracking_refs(x, y);
            found = self.try_ref(refs[0], &cur, 0.15).filter(accept);
            if found.is_none() {
                found = refs
                    .par_iter()
                    .filter_map(|&i| self.try_ref(i, &cur, 0.15))
                    .max_by(|a, b| a.2.score.total_cmp(&b.2.score))
                    .filter(accept);
            }
        }

        if found.is_none()
            && let Some(cur_small) = p.screen.as_ref().map(small_screen)
            && let Some((r, c, score)) = self.detect_turn(&cur_small)
            && let Some((x, y)) = self.from_center(c, r)
        {
            let v = self.view(&p, r);
            self.rot = r;
            self.miss = 0;
            self.relock = None;
            self.track = Track::Tracking;
            self.last_score = score;
            self.pos = Some((x, y));
            self.last_center = Some(c);
            self.last_view = Some((cur_small, r, c));
            if self.novelty(x, y, r) < self.params.spacing {
                return Ok(Push::Tracked);
            }
            self.add(p, v, x, y);
            return Ok(Push::Added);
        }

        let mut relock = None;
        let mut searched = None;
        if found.is_none() {
            let refs = match self.pos {
                Some((x, y)) => nearest(6, x, y),
                None => (0..self.kfs.len()).collect(),
            };
            let mut views: Vec<View> = (0..4u8).filter(|&r| r != self.rot).map(|r| self.view(&p, r)).collect();
            if self.pos.is_none() {
                views.push(self.view(&p, self.rot));
            }
            let this = &*self;
            let all: Vec<(usize, u8, Match)> = refs
                .par_iter()
                .flat_map_iter(|&i| views.iter().filter_map(move |v| this.try_ref(i, v, 0.25)))
                .collect();
            let best = all.iter().copied().max_by(|a, b| a.2.score.total_cmp(&b.2.score));
            searched = best.map(|b| b.2.score);
            let ambiguous = best.is_some_and(|(bi, br, bm)| {
                let (bx, by) = self.placed(bi, &bm);
                all.iter().any(|&(i, r, m)| {
                    let (x, y) = self.placed(i, &m);
                    m.score >= bm.score - 0.05
                        && (r != br || (x - bx).abs() as f32 > 0.1 * fw as f32 || (y - by).abs() as f32 > 0.1 * fh as f32)
                })
            });
            let bar = |r: u8| self.params.min_score + if r == self.rot { 0.1 } else { 0.05 };
            let candidate = best.filter(|&(i, r, m)| {
                !ambiguous && m.score >= bar(r) && {
                    let (x, y) = self.placed(i, &m);
                    let v = views.iter().find(|v| v.r == r).unwrap();
                    self.consistent(v, x, y, self.kfs[i].id, self.params.min_score - 0.2)
                }
            });
            if let Some((i, r, m)) = candidate {
                let (x, y) = self.placed(i, &m);
                let same = self.relock.is_some_and(|((px, py, pr), _)| {
                    pr == r && ((px - x).abs() as f32) < 0.3 * fw as f32 && ((py - y).abs() as f32) < 0.3 * fh as f32
                });
                let count = if same { self.relock.unwrap().1 + 1 } else { 1 };
                relock = Some(((x, y, r), count));
                if count >= 3 {
                    let v = views.into_iter().find(|v| v.r == r).unwrap();
                    return Ok(self.accept_match(p, v, i, m));
                }
            }
        }

        let Some((i, _, m)) = found else {
            self.relock = relock;
            self.miss += 1;
            self.last_score = searched.unwrap_or(0.0);
            if self.miss >= MAX_MISSES {
                self.pos = None;
                self.track = Track::Lost;
            }
            return Ok(Push::Missed);
        };
        Ok(self.accept_match(p, cur, i, m))
    }

    fn accept_match(&mut self, p: Prepared, v: View, i: usize, m: Match) -> Push {
        self.tracked += 1;
        let refresh = self.tracked % 3 == 0 || self.last_view.as_ref().is_none_or(|l| l.1 != v.r);
        let small = if refresh { p.screen.as_ref().map(small_screen) } else { None };
        self.miss = 0;
        self.relock = None;
        self.track = Track::Tracking;
        self.last_score = m.score;
        self.rot = v.r;
        let k = self.kfs[i].clone();
        let (ox, oy) = self.to_full(&k, &m);
        let (x, y) = (k.x + ox, k.y + oy);
        self.pos = Some((x, y));
        self.last_center = self.screen_center(x, y, v.r).or(self.last_center);
        if let (Some(g), Some(c)) = (small, self.last_center) {
            self.last_view = Some((g, v.r, c));
        }
        if self.novelty(x, y, v.r) < self.params.spacing {
            return Push::Tracked;
        }
        let pg = p.gray.rot(v.r);
        let refined = register::refine(&k.gray(), &pg, ox, oy, 6, self.full_mask(k.rot), self.full_mask(v.r));
        let (refine_bar, agree_bar) = if k.rot != v.r {
            (0.4, 0.35)
        } else {
            (self.params.min_score - 0.15, self.params.min_score - 0.2)
        };
        match refined {
            Some(r) if r.score >= refine_bar && self.consistent(&v, k.x + r.ox, k.y + r.oy, k.id, agree_bar) => {
                let (x, y) = (k.x + r.ox, k.y + r.oy);
                self.pos = Some((x, y));
                self.last_center = self.screen_center(x, y, v.r).or(self.last_center);
                self.add(p, v, x, y);
                Push::Added
            }
            _ => Push::Tracked,
        }
    }

    fn consistent(&self, v: &View, x: i32, y: i32, skip: u64, bar: f32) -> bool {
        let (w, h) = self.frame_dims(v.r);
        let (w, h) = (w as i32, h as i32);
        let sx = w as f32 / v.coarse.w as f32;
        let sy = h as f32 / v.coarse.h as f32;
        self.kfs.iter().filter(|k| k.id != skip && k.rot == v.r).all(|k| {
            let ow = ((x + w).min(k.x + k.w as i32) - x.max(k.x)).max(0);
            let oh = ((y + h).min(k.y + k.h as i32) - y.max(k.y)).max(0);
            if ((ow * oh) as f32) < 0.25 * (w * h) as f32 {
                return true;
            }
            let ox = ((x - k.x) as f32 / sx).round() as i32;
            let oy = ((y - k.y) as f32 / sy).round() as i32;
            register::ncc(&k.coarse, &v.coarse, ox, oy, self.coarse_mask(k.rot), self.coarse_mask(v.r))
                .is_none_or(|(score, _)| score >= bar)
        })
    }

    pub fn place_images(
        &mut self,
        regions: Vec<(Rgba, Option<Screen>)>,
        progress: &dyn Fn(usize, usize),
    ) -> Result<usize, String> {
        for (r, _) in &regions {
            self.check_dims(r.w, r.h)?;
        }
        let total = regions.len();
        let prepared: Vec<Prepared> = regions.into_par_iter().map(|(r, s)| prepare(r, s)).collect();
        let mut pending: Vec<Option<(Prepared, View)>> = prepared
            .into_iter()
            .map(|p| {
                let v = self.view(&p, 0);
                Some((p, v))
            })
            .collect();
        if self.kfs.is_empty() {
            if let Some((p, v)) = pending.first_mut().and_then(Option::take) {
                self.add(p, v, 0, 0);
            }
        }
        let mut cache: HashMap<(usize, u64), Option<Match>> = HashMap::new();
        let mut placed = total - pending.iter().filter(|p| p.is_some()).count();
        progress(placed, total);
        loop {
            let todo: Vec<(usize, usize)> = pending
                .iter()
                .enumerate()
                .filter(|(_, p)| p.is_some())
                .flat_map(|(u, _)| (0..self.kfs.len()).map(move |k| (u, k)))
                .filter(|&(u, k)| !cache.contains_key(&(u, self.kfs[k].id)))
                .collect();
            let found: Vec<((usize, u64), Option<Match>)> = todo
                .par_iter()
                .map(|&(u, k)| {
                    let v = &pending[u].as_ref().unwrap().1;
                    ((u, self.kfs[k].id), self.try_ref(k, v, 0.08).map(|t| t.2))
                })
                .collect();
            cache.extend(found);
            let best = cache
                .iter()
                .filter(|((u, _), m)| pending[*u].is_some() && m.is_some_and(|m| m.score >= self.params.min_score))
                .max_by(|a, b| a.1.unwrap().score.total_cmp(&b.1.unwrap().score))
                .map(|(&key, m)| (key, m.unwrap()));
            let Some(((u, kid), m)) = best else { break };
            let k = self.kfs.iter().find(|k| k.id == kid).unwrap().clone();
            let (ox, oy) = self.to_full(&k, &m);
            let (p, v) = pending[u].as_ref().unwrap();
            let refined = register::refine(&k.gray(), &p.gray, ox, oy, 6, self.full_mask(k.rot), self.full_mask(0));
            let (ox, oy) = match refined {
                Some(r) if r.score >= self.params.min_score => (r.ox, r.oy),
                _ => (ox, oy),
            };
            if !self.consistent(v, k.x + ox, k.y + oy, k.id, self.params.min_score - 0.2) {
                cache.insert((u, kid), None);
                continue;
            }
            let (p, v) = pending[u].take().unwrap();
            self.add(p, v, k.x + ox, k.y + oy);
            placed += 1;
            progress(placed, total);
        }
        self.pos = self.kfs.last().map(|k| (k.x, k.y));
        Ok(pending.iter().filter(|p| p.is_some()).count())
    }
}

fn center_dist2(k: &Keyframe, x: i32, y: i32) -> i64 {
    let dx = (k.x + k.w() as i32 / 2 - x) as i64;
    let dy = (k.y + k.h() as i32 / 2 - y) as i64;
    dx * dx + dy * dy
}
