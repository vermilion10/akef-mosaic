use std::sync::Arc;
use std::time::Duration;

use akef_mosaic::compose::Blend;
use akef_mosaic::img::Rgba;
use akef_mosaic::region::Region;
use akef_mosaic::stitcher::Params;
use akef_mosaic::worker::{Cmd, Worker};

fn main() {
    let mut args = std::env::args().skip(1);
    let (dir, out) = (args.next().unwrap(), args.next().unwrap());
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
    files.sort();
    let w = Worker::spawn(Region::ENDFIELD, Params::default(), true, true, Arc::new(|| {}));
    let mut lost = 0;
    for (i, p) in files.iter().enumerate() {
        let img = image::open(p).unwrap().to_rgba8();
        w.send(Cmd::Feed(Rgba { w: img.width() as usize, h: img.height() as usize, data: img.into_raw() }));
        if i % 10 == 9 {
            std::thread::sleep(Duration::from_millis(300));
            let s = w.shared.lock().unwrap();
            if s.track == akef_mosaic::stitcher::Track::Lost { lost += 1; }
            let cov = s.hud_mask.as_ref().map(|m| m.coverage());
            println!("{:4} {:?} rot {} score {:.2} frames {} hud {:?}", i + 1, s.track, s.rot, s.score, s.frames.len(), cov.map(|c| (c * 100.0).round()));
        }
    }
    std::thread::sleep(Duration::from_secs(2));
    if let Some(m) = w.shared.lock().unwrap().hud_mask.clone() {
        let px: Vec<u8> = m.hud.iter().map(|&h| if h { 255 } else { 0 }).collect();
        image::GrayImage::from_raw(m.w as u32, m.h as u32, px).unwrap().save(format!("{out}.mask.png")).unwrap();
    }
    w.send(Cmd::Export(out.clone().into(), Blend::Center, true));
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let s = w.shared.lock().unwrap();
        if s.busy.is_none() && (s.status.starts_with("Saved") || s.status.starts_with("Could not")) {
            println!("{} | lost checks {lost}", s.status);
            break;
        }
    }
}
