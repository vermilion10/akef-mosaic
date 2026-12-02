use std::sync::Arc;
use std::time::{Duration, Instant};
use akef_mosaic::capture::{self, Target};
use akef_mosaic::compose::Blend;
use akef_mosaic::region::Region;
use akef_mosaic::stitcher::Params;
use akef_mosaic::worker::{Cmd, Worker};

fn main() {
    let name = std::env::args().nth(1).unwrap();
    let secs: u64 = std::env::args().nth(2).unwrap().parse().unwrap();
    let out = std::env::args().nth(3).unwrap();
    let t = capture::list_targets().into_iter().find(|t| matches!(t, Target::Window(..)) && t.label() == name).expect("window");
    let w = Worker::spawn(Region::ENDFIELD, Params::default(), true, true, Arc::new(|| {}));
    w.send(Cmd::StartLive(t));
    let start = Instant::now();
    let mut lost = 0;
    while start.elapsed() < Duration::from_secs(secs) {
        std::thread::sleep(Duration::from_millis(500));
        let s = w.shared.lock().unwrap();
        if s.track == akef_mosaic::stitcher::Track::Lost { lost += 1; }
        println!("{:>4.1}s {:?} hud {:?} score {:.2} frames {} canvas {:?} | {}", start.elapsed().as_secs_f32(), s.track, matches!(s.hud_state, akef_mosaic::worker::HudState::Active), s.score, s.frames.len(), s.canvas, s.status);
    }
    w.send(Cmd::StopLive);
    w.send(Cmd::SuggestRegion);
    w.send(Cmd::Export(out.into(), Blend::Median, true));
    std::thread::sleep(Duration::from_millis(500));
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let s = w.shared.lock().unwrap();
        if s.busy.is_none() && s.status.starts_with("Saved") { println!("{} | lost samples {lost} | hud {:?}", s.status, s.suggestion); break; }
    }
}
