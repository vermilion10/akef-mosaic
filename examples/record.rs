use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akef_mosaic::capture::{self, Live, Target};

fn main() {
    let mut args = std::env::args().skip(1);
    let (name, secs, dir) = (args.next().unwrap(), args.next().unwrap().parse::<u64>().unwrap(), args.next().unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let t = capture::list_targets().into_iter().find(|t| matches!(t, Target::Window(..)) && t.label() == name).expect("window");
    let slot = Arc::new(Mutex::new(None));
    let live = Live::start(&t, slot.clone()).unwrap();
    let (tx, rx) = channel::<(usize, akef_mosaic::img::Rgba)>();
    let saver = std::thread::spawn(move || {
        for (i, f) in rx {
            let rgb: Vec<u8> = f.data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            image::RgbImage::from_raw(f.w as u32, f.h as u32, rgb).unwrap().save(format!("{dir}/f{i:05}.png")).unwrap();
        }
    });
    let start = Instant::now();
    let mut n = 0;
    while start.elapsed() < Duration::from_secs(secs) {
        let next = start + Duration::from_millis(200 * (n as u64 + 1));
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        if let Some(f) = slot.lock().unwrap().clone() {
            tx.send((n, f)).unwrap();
            n += 1;
        }
    }
    live.stop();
    drop(tx);
    saver.join().unwrap();
    println!("saved {n} frames");
}
