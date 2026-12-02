use std::cell::RefCell;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

use crate::img::Gray;

thread_local! {
    static PLANNER: RefCell<FftPlanner<f32>> = RefCell::new(FftPlanner::new());
}

#[derive(Clone)]
pub struct Spectrum {
    pub w: usize,
    pub h: usize,
    data: Vec<Complex<f32>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Match {
    pub ox: i32,
    pub oy: i32,
    pub score: f32,
    pub overlap: f32,
}

fn transpose(src: &[Complex<f32>], w: usize, h: usize) -> Vec<Complex<f32>> {
    let mut out = vec![Complex::default(); w * h];
    for y in 0..h {
        for x in 0..w {
            out[x * h + y] = src[y * w + x];
        }
    }
    out
}

fn fft2(buf: &mut Vec<Complex<f32>>, w: usize, h: usize, inverse: bool) {
    PLANNER.with(|p| {
        let mut p = p.borrow_mut();
        let (fw, fh) = if inverse {
            (p.plan_fft_inverse(w), p.plan_fft_inverse(h))
        } else {
            (p.plan_fft_forward(w), p.plan_fft_forward(h))
        };
        fw.process(buf);
        let mut t = transpose(buf, w, h);
        fh.process(&mut t);
        *buf = transpose(&t, h, w);
    });
}

fn tukey(n: usize) -> Vec<f32> {
    let edge = (n as f32 * 0.12).max(1.0);
    (0..n)
        .map(|i| {
            let d = (i as f32 + 0.5).min(n as f32 - i as f32 - 0.5);
            if d >= edge { 1.0 } else { 0.5 - 0.5 * (std::f32::consts::PI * d / edge).cos() }
        })
        .collect()
}

pub fn spectrum(g: &Gray, mask: Option<&[f32]>) -> Spectrum {
    spectrum_sized(g, mask, g.w * 2, g.h * 2)
}

pub fn spectrum_sized(g: &Gray, mask: Option<&[f32]>, pw: usize, ph: usize) -> Spectrum {
    let wt = |i: usize| mask.map_or(1.0, |m| m[i]);
    let total: f32 = (0..g.data.len()).map(wt).sum::<f32>().max(1.0);
    let mean = g.data.iter().enumerate().map(|(i, v)| v * wt(i)).sum::<f32>() / total;
    let (wx, wy) = (tukey(g.w), tukey(g.h));
    let mut buf = vec![Complex::default(); pw * ph];
    for y in 0..g.h {
        for x in 0..g.w {
            let i = y * g.w + x;
            buf[y * pw + x] = Complex::new((g.data[i] - mean) * wt(i) * wx[x] * wy[y], 0.0);
        }
    }
    fft2(&mut buf, pw, ph, false);
    Spectrum { w: pw, h: ph, data: buf }
}

fn unwrap(p: usize, n: usize) -> i32 {
    if p < n / 2 { p as i32 } else { p as i32 - n as i32 }
}

fn correlation(a: &Spectrum, b: &Spectrum) -> Vec<f32> {
    let mut buf: Vec<Complex<f32>> = a
        .data
        .iter()
        .zip(&b.data)
        .map(|(x, y)| {
            let c = x.conj() * y;
            c / (c.norm() + 1e-6)
        })
        .collect();
    fft2(&mut buf, a.w, a.h, true);
    buf.into_iter().map(|c| c.re).collect()
}

fn top_peaks(s: &[f32], w: usize, h: usize, k: usize) -> Vec<(usize, usize, f32)> {
    let floor = s.iter().copied().fold(f32::MIN, f32::max) * 0.15;
    let mut peaks = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let v = s[y * w + x];
            if v < floor {
                continue;
            }
            let mut is_max = true;
            'n: for dy in [h - 1, 0, 1] {
                for dx in [w - 1, 0, 1] {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    if s[((y + dy) % h) * w + (x + dx) % w] > v {
                        is_max = false;
                        break 'n;
                    }
                }
            }
            if is_max {
                peaks.push((x, y, v));
            }
        }
    }
    peaks.sort_by(|a, b| b.2.total_cmp(&a.2));
    peaks.truncate(k);
    peaks
}

pub fn ncc(a: &Gray, b: &Gray, ox: i32, oy: i32, ma: Option<&[f32]>, mb: Option<&[f32]>) -> Option<(f32, f32)> {
    let bx0 = 0.max(-ox);
    let bx1 = (b.w as i32).min(a.w as i32 - ox);
    let by0 = 0.max(-oy);
    let by1 = (b.h as i32).min(a.h as i32 - oy);
    let (ow, oh) = (bx1 - bx0, by1 - by0);
    if ow < 8 || oh < 8 {
        return None;
    }
    let area = (ow * oh) as f32;
    let step = ((area / 12000.0).sqrt().floor() as i32).max(1);
    let (mut sa, mut sb, mut saa, mut sbb, mut sab, mut n) = (0f64, 0f64, 0f64, 0f64, 0f64, 0f64);
    let mut y = by0;
    while y < by1 {
        let ra = ((y + oy) as usize) * a.w;
        let rb = (y as usize) * b.w;
        let mut x = bx0;
        while x < bx1 {
            let (ia, ib) = (ra + (x + ox) as usize, rb + x as usize);
            if ma.is_some_and(|m| m[ia] < 0.9) || mb.is_some_and(|m| m[ib] < 0.9) {
                x += step;
                continue;
            }
            let va = a.data[ia] as f64;
            let vb = b.data[ib] as f64;
            sa += va;
            sb += vb;
            saa += va * va;
            sbb += vb * vb;
            sab += va * vb;
            n += 1.0;
            x += step;
        }
        y += step;
    }
    if n < 64.0 {
        return None;
    }
    let cov = sab / n - (sa / n) * (sb / n);
    let va = saa / n - (sa / n).powi(2);
    let vb = sbb / n - (sb / n).powi(2);
    if va < 4.0 || vb < 4.0 {
        return Some((0.0, area / (b.w * b.h) as f32));
    }
    Some(((cov / (va * vb).sqrt()) as f32, area / (b.w * b.h) as f32))
}

pub fn register(
    a: &Gray,
    sa: &Spectrum,
    b: &Gray,
    sb: &Spectrum,
    min_overlap: f32,
    ma: Option<&[f32]>,
    mb: Option<&[f32]>,
) -> Option<Match> {
    let surf = correlation(sa, sb);
    let mut best: Option<Match> = None;
    for (px, py, _) in top_peaks(&surf, sa.w, sa.h, 12) {
        let (ox, oy) = (-unwrap(px, sa.w), -unwrap(py, sa.h));
        let Some((score, overlap)) = ncc(a, b, ox, oy, ma, mb) else { continue };
        if overlap < min_overlap {
            continue;
        }
        if best.is_none_or(|m| score > m.score) {
            best = Some(Match { ox, oy, score, overlap });
        }
    }
    best
}

pub fn refine(
    a: &Gray,
    b: &Gray,
    ox: i32,
    oy: i32,
    radius: i32,
    ma: Option<&[f32]>,
    mb: Option<&[f32]>,
) -> Option<Match> {
    let bx0 = 0.max(-ox);
    let bx1 = (b.w as i32).min(a.w as i32 - ox);
    let by0 = 0.max(-oy);
    let by1 = (b.h as i32).min(a.h as i32 - oy);
    let pw = (bx1 - bx0).min(192);
    let ph = (by1 - by0).min(192);
    if pw < 32 || ph < 32 {
        return None;
    }
    let bx = (bx0 + bx1) / 2 - pw / 2;
    let by = (by0 + by1) / 2 - ph / 2;
    let pb = b.crop(bx as usize, by as usize, pw as usize, ph as usize);
    let pa = a.crop((bx + ox) as usize, (by + oy) as usize, pw as usize, ph as usize);
    let patch_mask = |m: Option<&[f32]>, w: usize, h: usize, x: i32, y: i32| {
        m.map(|m| Gray { w, h, data: m.to_vec() }.crop(x as usize, y as usize, pw as usize, ph as usize).data)
    };
    let pma = patch_mask(ma, a.w, a.h, bx + ox, by + oy);
    let pmb = patch_mask(mb, b.w, b.h, bx, by);
    let (sa, sb) = (spectrum(&pa, pma.as_deref()), spectrum(&pb, pmb.as_deref()));
    let surf = correlation(&sa, &sb);
    let mut best = (0, 0, f32::MIN);
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let x = dx.rem_euclid(sa.w as i32) as usize;
            let y = dy.rem_euclid(sa.h as i32) as usize;
            let v = surf[y * sa.w + x];
            if v > best.2 {
                best = (dx, dy, v);
            }
        }
    }
    let (fx, fy) = (ox - best.0, oy - best.1);
    let (score, overlap) = ncc(a, b, fx, fy, ma, mb)?;
    Some(Match { ox: fx, oy: fy, score, overlap })
}

pub fn coarse_dims(w: usize, h: usize) -> (usize, usize) {
    let s = (w.max(h) as f32 / 288.0).max(1.0);
    (((w as f32 / s).round() as usize).max(16), ((h as f32 / s).round() as usize).max(16))
}
