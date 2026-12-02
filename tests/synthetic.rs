use std::path::PathBuf;

use akef_mosaic::compose::{self, Blend, Layers};
use akef_mosaic::hud::{self, HudModel};
use akef_mosaic::img::Rgba;
use akef_mosaic::region::Region;
use akef_mosaic::stitcher::{Mask, Params, Push, Screen, Stitcher};

const VW: usize = 960;
const VH: usize = 540;

fn world() -> Option<Rgba> {
    let path = std::env::var("AIC_TEST_WORLD").ok().map(PathBuf::from)?;
    let img = image::open(path).ok()?.to_rgba8();
    Some(Rgba { w: img.width() as usize, h: img.height() as usize, data: img.into_raw() })
}

fn view(w: &Rgba, x: usize, y: usize) -> Rgba {
    let mut f = w.crop(x, y, VW, VH);
    let mut paint = |x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 4]| {
        for yy in y0..y1 {
            for xx in x0..x1 {
                let i = (yy * VW + xx) * 4;
                f.data[i..i + 4].copy_from_slice(&c);
            }
        }
    };
    paint(0, 0, VW, 60, [20, 30, 40, 255]);
    paint(0, 440, VW, VH, [30, 30, 30, 255]);
    paint(0, 120, 200, 220, [200, 200, 210, 255]);
    paint(820, 150, VW, 420, [60, 70, 90, 255]);
    for yy in 230..300 {
        for xx in 10..240 {
            let i = (yy * VW + xx) * 4;
            for c in 0..3 {
                f.data[i + c] = ((f.data[i + c] as u32 * 25 + 230 * 75) / 100) as u8;
            }
        }
    }
    f
}

fn path(w: &Rgba) -> Vec<(usize, usize)> {
    let (mx, my) = (w.w - VW, w.h - VH);
    let mut out = Vec::new();
    let mut y = 0;
    let mut forward = true;
    while y <= my {
        let xs: Vec<usize> = (0..=mx).step_by(9).collect();
        let xs: Vec<usize> = if forward { xs } else { xs.into_iter().rev().collect() };
        out.extend(xs.into_iter().map(|x| (x, y)));
        if y == my {
            break;
        }
        let ny = (y + 120).min(my);
        let x = out.last().unwrap().0;
        out.extend((y + 7..ny).step_by(7).map(|yy| (x, yy)));
        y = ny;
        forward = !forward;
    }
    out
}

fn region() -> Region {
    Region { x0: 220.0 / VW as f32, y0: 70.0 / VH as f32, x1: 810.0 / VW as f32, y1: 430.0 / VH as f32 }
}

#[test]
fn live_sweep_matches_ground_truth() {
    let Some(w) = world() else {
        eprintln!("AIC_TEST_WORLD not set; skipping");
        return;
    };
    let r = region();
    let mut st = Stitcher::new(Params::default());
    let mut truth = Vec::new();
    let steps = path(&w);
    for &(x, y) in &steps {
        let f = view(&w, x, y);
        let (rx, ry, rw, rh) = r.pixels(f.w, f.h);
        if st.push_frame(f.crop(rx, ry, rw, rh), None).unwrap() == Push::Added {
            truth.push((x as i32, y as i32));
        }
    }
    assert!(st.kfs.len() >= 4, "too few keyframes: {}", st.kfs.len());
    let (x0, y0) = truth[0];
    let mut worst = 0;
    for (k, &(tx, ty)) in st.kfs.iter().zip(&truth) {
        worst = worst.max((k.x - (tx - x0)).abs()).max((k.y - (ty - y0)).abs());
    }
    eprintln!("frames {} keyframes {} worst error {worst}px", steps.len(), st.kfs.len());
    assert!(worst <= 1, "max placement error {worst}px");

    let (img, _) = compose::compose(&st.kfs, Blend::Center, Layers::default(), &|_| {}).unwrap();
    let out = std::env::temp_dir().join("akef_mosaic_live.png");
    compose::save(&img, &out).unwrap();
    eprintln!("mosaic {}x{} -> {}", img.w, img.h, out.display());
}

#[test]
fn shuffled_screenshots_are_placed() {
    let Some(w) = world() else { return };
    let r = region();
    let mut shots = Vec::new();
    let mut truth = Vec::new();
    for y in (0..=w.h - VH).step_by(220) {
        for x in (0..=w.w - VW).step_by(330) {
            truth.push((x as i32, y as i32));
            shots.push(view(&w, x, y));
        }
    }
    let order: Vec<usize> = (0..shots.len()).rev().collect();
    let regions: Vec<(Rgba, Option<Screen>)> = order
        .iter()
        .map(|&i| {
            let (rx, ry, rw, rh) = r.pixels(VW, VH);
            (shots[i].crop(rx, ry, rw, rh), None)
        })
        .collect();
    let mut st = Stitcher::new(Params::default());
    let failed = st.place_images(regions, &|_, _| {}).unwrap();
    assert_eq!(failed, 0, "{failed} of {} screenshots not placed", order.len());
    let k0 = &st.kfs[0];
    let t0 = truth[order[0]];
    for k in &st.kfs {
        let found = order.iter().any(|&i| (truth[i].0 - t0.0, truth[i].1 - t0.1) == (k.x - k0.x, k.y - k0.y));
        assert!(found, "keyframe at {},{} matches no screenshot position", k.x, k.y);
    }
    let (img, _) = compose::compose(&st.kfs, Blend::Median, Layers::default(), &|_| {}).unwrap();
    compose::save(&img, &std::env::temp_dir().join("akef_mosaic_shots.png")).unwrap();
}

fn learn_hud(w: &Rgba) -> HudModel {
    let mut model = HudModel::default();
    for (x, y) in path(w).into_iter().step_by(6).take(40) {
        model.observe(hud::small_gray(&view(w, x, y)), hud::MIN_PAIRS, None);
    }
    model
}

#[test]
fn hud_mask_covers_overlays() {
    let Some(w) = world() else { return };
    let model = learn_hud(&w);
    let m = model.mask().expect("mask not learned");
    let frac = |x0: usize, y0: usize, x1: usize, y1: usize| {
        let (sx, sy) = (m.w as f32 / VW as f32, m.h as f32 / VH as f32);
        let (mut n, mut hud) = (0, 0);
        for y in (y0 as f32 * sy) as usize..(y1 as f32 * sy) as usize {
            for x in (x0 as f32 * sx) as usize..(x1 as f32 * sx) as usize {
                n += 1;
                hud += m.hud[y * m.w + x] as usize;
            }
        }
        hud as f32 / n as f32
    };
    let (top, translucent, right) = (frac(0, 0, VW, 60), frac(10, 230, 240, 300), frac(820, 150, VW, 420));
    let map = frac(300, 100, 780, 400);
    eprintln!("hud coverage: top {top:.2} translucent {translucent:.2} right {right:.2} map {map:.2}");
    assert!(top > 0.95 && translucent > 0.9 && right > 0.95, "HUD not masked");
    assert!(map < 0.05, "map area masked as HUD");
    let r = m.suggest_region().unwrap();
    assert!(r.y0 >= 60.0 / VH as f32 - 0.01 && r.y1 <= 440.0 / VH as f32 + 0.01 && r.x1 <= 820.0 / VW as f32 + 0.01);
}

#[test]
fn full_frame_with_learned_mask() {
    let Some(w) = world() else { return };
    let model = learn_hud(&w);
    let full = Region { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 };
    let weights = model.mask().unwrap().weights(full, VW, VH);
    let mut st = Stitcher::new(Params::default());
    st.set_mask(Some(Mask::new(weights, VW, VH)));
    let mut truth = Vec::new();
    for (x, y) in path(&w) {
        if st.push_frame(view(&w, x, y), None).unwrap() == Push::Added {
            truth.push((x as i32, y as i32));
        }
    }
    let (x0, y0) = truth[0];
    let worst = st.kfs.iter().zip(&truth).map(|(k, &(tx, ty))| (k.x - (tx - x0)).abs().max((k.y - (ty - y0)).abs())).max().unwrap();
    eprintln!("full-frame keyframes {} worst error {worst}px", st.kfs.len());
    assert!(worst <= 1, "max placement error {worst}px");
    let weights = st.mask.as_ref().map(|m| m.full.clone());
    let layers = Layers { region: weights.as_deref(), ..Default::default() };
    let (img, _) = compose::compose(&st.kfs, Blend::Center, layers, &|_| {}).unwrap();
    let hud_px = img.data.chunks_exact(4).filter(|p| p[..3] == [20, 30, 40] || p[..3] == [60, 70, 90] || p[..3] == [30, 30, 30]).count();
    eprintln!("HUD-colored pixels in export: {hud_px}");
    compose::save(&img, &std::env::temp_dir().join("akef_mosaic_full.png")).unwrap();
    assert!(hud_px < 200, "{hud_px} HUD pixels leaked into the export");
}

#[test]
fn thin_text_is_masked() {
    let Some(w) = world() else { return };
    let text = |x: usize, y: usize| (40..360).contains(&x) && (640..668).contains(&y) && x % 9 < 2;
    let frame = |vx: usize, vy: usize| {
        let v = view(&w, vx, vy);
        let mut big = Rgba::new(VW * 2, VH * 2);
        for y in 0..VH * 2 {
            for x in 0..VW * 2 {
                let i = (y * VW * 2 + x) * 4;
                let p = if text(x, y) { [250, 220, 90, 255] } else { v.px(x / 2, y / 2) };
                big.data[i..i + 4].copy_from_slice(&p);
            }
        }
        big
    };
    let mut model = HudModel::default();
    for (x, y) in path(&w).into_iter().step_by(6).take(30) {
        model.observe(hud::small_gray(&frame(x, y)), hud::MIN_PAIRS, None);
    }
    let m = model.mask().unwrap();
    let s = m.w as f32 / (VW * 2) as f32;
    let (mut n, mut hit) = (0, 0);
    for y in 640..668 {
        for x in 40..360 {
            if text(x, y) {
                n += 1;
                hit += m.hud[(y as f32 * s) as usize * m.w + (x as f32 * s) as usize] as usize;
            }
        }
    }
    eprintln!("thin text masked: {:.2}", hit as f32 / n as f32);
    assert!(hit * 10 >= n * 9, "only {hit}/{n} text pixels masked");
}

#[test]
fn edges_fill_from_whole_screen() {
    let Some(w) = world() else { return };
    let model = learn_hud(&w);
    let hud = model.mask().unwrap();
    let r = region();
    let (rx, ry, rw, rh) = r.pixels(VW, VH);
    let full = Region { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 };
    let mut st = Stitcher::new(Params::default());
    st.set_mask(Some(Mask::new(hud.weights(r, VW, VH), rw, rh).with_screen(hud.weights(full, VW, VH), VW, VH)));
    for (x, y) in path(&w) {
        let f = view(&w, x, y);
        let region = f.crop(rx, ry, rw, rh);
        st.push_frame(region, Some(Screen { rgba: f, ox: rx as i32, oy: ry as i32 })).unwrap();
    }
    let m = st.mask.clone().unwrap();
    let plain = Layers { region: Some(&m.full), screen: m.screen.as_deref(), edges: false, trim: false };
    let edges = Layers { edges: true, ..plain };
    let (a, _) = compose::compose(&st.kfs, Blend::Center, plain, &|_| {}).unwrap();
    let (b, _) = compose::compose(&st.kfs, Blend::Center, edges, &|_| {}).unwrap();
    let hud_px = b.data.chunks_exact(4).filter(|p| p[..3] == [20, 30, 40] || p[..3] == [60, 70, 90] || p[..3] == [30, 30, 30]).count();
    eprintln!("region only {}x{}, with edges {}x{}, HUD-colored pixels {hud_px}", a.w, a.h, b.w, b.h);
    compose::save(&b, &std::env::temp_dir().join("akef_mosaic_edges.png")).unwrap();
    assert!(b.w + 8 >= w.w && b.h > a.h, "edges did not extend the mosaic");
    assert!(hud_px < 300, "{hud_px} HUD pixels leaked into the export");
}

#[test]
fn fading_text_is_masked_with_motion() {
    let Some(w) = world() else { return };
    let text = |x: usize, y: usize| {
        (40..360).contains(&x) && (320..334).contains(&y) && ((x / 2).wrapping_mul(2654435761) >> 13) % 3 == 0
    };
    let run = |with_shift: bool, fade: bool| {
        let mut model = HudModel::default();
        let mut prev: Option<(usize, usize)> = None;
        for (t, (x, y)) in path(&w).into_iter().step_by(6).take(80).enumerate() {
            let alpha = if fade { 0.25 + 0.75 * ((t as f32 * 0.9).sin().abs()) } else { 0.3 };
            let mut f = view(&w, x, y);
            for yy in 320..334 {
                for xx in 40..360 {
                    if text(xx, yy) {
                        let i = (yy * VW + xx) * 4;
                        for (c, v) in [250f32, 220.0, 90.0].iter().enumerate() {
                            f.data[i + c] = (f.data[i + c] as f32 * (1.0 - alpha) + v * alpha) as u8;
                        }
                    }
                }
            }
            let shift = prev.filter(|_| with_shift).map(|(px, py)| (x as i32 - px as i32, y as i32 - py as i32));
            model.observe(hud::small_gray(&f), hud::MIN_PAIRS, shift);
            prev = Some((x, y));
        }
        let m = model.mask().unwrap().clone();
        let (mut n, mut hit) = (0, 0);
        for y in 320..334 {
            for x in 40..360 {
                if text(x, y) {
                    n += 1;
                    hit += m.hud[y * m.w + x] as usize;
                }
            }
        }
        let map = (100..400).flat_map(|y| (300..780).map(move |x| (x, y))).filter(|&(x, y)| m.hud[y * m.w + x]).count();
        (hit as f32 / n as f32, map as f32 / (300.0 * 480.0))
    };
    let (without, _) = run(false, true);
    let (fading, map) = run(true, true);
    let (faint, map2) = run(true, false);
    eprintln!("fading text masked: {without:.2} without motion, {fading:.2} with motion; faint text {faint:.2}; map masked {map:.3} {map2:.3}");
    assert!(fading >= 0.9 && faint >= 0.9, "fading {fading:.2}, faint {faint:.2}");
    assert!(map < 0.02 && map2 < 0.02, "map area masked: {map:.3} {map2:.3}");
}

fn turned_view(w: &Rgba, cx: usize, cy: usize) -> Rgba {
    let mut f = Rgba::new(VW, VH);
    for y in 0..VH {
        for x in 0..VW {
            let p = w.px(cx + VH - 1 - y, cy + x);
            f.data[(y * VW + x) * 4..(y * VW + x) * 4 + 4].copy_from_slice(&p);
        }
    }
    let mut paint = |x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 4]| {
        for yy in y0..y1 {
            for xx in x0..x1 {
                let i = (yy * VW + xx) * 4;
                f.data[i..i + 4].copy_from_slice(&c);
            }
        }
    };
    paint(0, 0, VW, 60, [20, 30, 40, 255]);
    paint(0, 440, VW, VH, [30, 30, 30, 255]);
    f
}

#[test]
fn rotation_is_tracked() {
    let Some(w) = world() else { return };
    let r = region();
    let (rx, ry, rw, rh) = r.pixels(VW, VH);
    let mut st = Stitcher::new(Params::default());
    let mut truth = Vec::new();
    let vy = 400;
    let mut last = (0, vy);
    for x in (0..=700).step_by(9) {
        let f = view(&w, x, vy);
        if st.push_frame(f.crop(rx, ry, rw, rh), None).unwrap() == Push::Added {
            truth.push(((x + rx) as i32, (vy + ry) as i32));
        }
        last = (x, vy);
    }
    let before = st.kfs.len();
    let (cx0, cy0) = (last.0 + 210, last.1 - 210);
    let mut turned = 0;
    for step in 0..120 {
        let (cx, cy) = (cx0 - step * 4, cy0 + step * 6);
        if cy + VW > w.h || cx + VH > w.w {
            break;
        }
        let f = turned_view(&w, cx, cy);
        if st.push_frame(f.crop(rx, ry, rw, rh), None).unwrap() == Push::Added {
            let tx = cx + VH - 1 - (ry + rh - 1);
            truth.push((tx as i32, (cy + rx) as i32));
            turned += 1;
        }
    }
    let (t0, k0) = (truth[0], (st.kfs[0].x, st.kfs[0].y));
    let worst = st
        .kfs
        .iter()
        .zip(&truth)
        .map(|(k, &(tx, ty))| ((k.x - k0.0) - (tx - t0.0)).abs().max(((k.y - k0.1) - (ty - t0.1)).abs()))
        .max()
        .unwrap();
    eprintln!("keyframes before turn {before}, after turn {turned}, rot {}, worst error {worst}px", st.rot);
    assert!(st.rot % 2 == 1, "turn not detected");
    assert!(turned >= 3, "only {turned} keyframes after the turn");
    assert!(worst <= 2, "max placement error {worst}px");
    let (img, _) = compose::compose(&st.kfs, Blend::Center, Layers::default(), &|_| {}).unwrap();
    compose::save(&img, &std::env::temp_dir().join("akef_mosaic_turned.png")).unwrap();
}
