use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::img::Rgba;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn probe(path: &Path) -> Result<(usize, usize), String> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0"])
        .arg(path)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|_| "ffprobe was not found. Install FFmpeg and add it to PATH to import videos.".to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut it = text.trim().split(',').map(|v| v.trim().parse::<usize>());
    match (it.next(), it.next()) {
        (Some(Ok(w)), Some(Ok(h))) if w > 0 && h > 0 => Ok((w, h)),
        _ => Err(format!("Could not read the video size: {}", String::from_utf8_lossy(&out.stderr).trim())),
    }
}

pub fn decode(path: &Path, fps: u32, mut f: impl FnMut(Rgba, usize) -> bool) -> Result<usize, String> {
    let (w, h) = probe(path)?;
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-vf", &format!("fps={fps}"), "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "ffmpeg was not found. Install FFmpeg and add it to PATH to import videos.".to_string())?;
    let mut stdout = child.stdout.take().unwrap();
    let mut n = 0;
    loop {
        let mut data = vec![0u8; w * h * 4];
        if stdout.read_exact(&mut data).is_err() {
            break;
        }
        n += 1;
        if !f(Rgba { w, h, data }, n) {
            let _ = child.kill();
            break;
        }
    }
    let _ = child.wait();
    Ok(n)
}
