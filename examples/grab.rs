use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use akef_mosaic::capture::{self, Live, Target};
use akef_mosaic::region::Region;

fn main() {
    let name = std::env::args().nth(1).unwrap_or("Endfield".into());
    let out = std::env::args().nth(2).unwrap_or("grab.png".into());
    let t = capture::list_targets().into_iter().find(|t| matches!(t, Target::Window(..)) && t.label() == name).expect("window not found");
    let slot = Arc::new(Mutex::new(None));
    let live = Live::start(&t, slot.clone()).unwrap();
    let start = Instant::now();
    let mut f = loop {
        if let Some(f) = slot.lock().unwrap().take() { break f; }
        assert!(start.elapsed() < Duration::from_secs(5), "no frame");
        std::thread::sleep(Duration::from_millis(20));
    };
    live.stop();
    let (x, y, w, h) = Region::ENDFIELD.pixels(f.w, f.h);
    for i in 0..w { for yy in [y, y + 1, y + h - 1, y + h - 2] { let p = (yy * f.w + x + i) * 4; f.data[p..p + 4].copy_from_slice(&[255, 220, 0, 255]); } }
    for j in 0..h { for xx in [x, x + 1, x + w - 1, x + w - 2] { let p = ((y + j) * f.w + xx) * 4; f.data[p..p + 4].copy_from_slice(&[255, 220, 0, 255]); } }
    println!("frame {}x{} region {x},{y} {w}x{h}", f.w, f.h);
    image::RgbaImage::from_raw(f.w as u32, f.h as u32, f.data).unwrap().save(out).unwrap();
}
