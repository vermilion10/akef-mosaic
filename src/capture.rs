use std::error::Error;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
    SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use crate::img::Rgba;

pub type Slot = Arc<Mutex<Option<Rgba>>>;
type BoxErr = Box<dyn Error + Send + Sync>;

pub struct Handler {
    slot: Slot,
    hwnd: Option<isize>,
    buf: Vec<u8>,
}

fn client_crop(hwnd: isize, fw: u32, fh: u32) -> Option<(u32, u32, u32, u32)> {
    let hwnd = HWND(hwnd as *mut _);
    let mut bounds = RECT::default();
    let mut client = RECT::default();
    let mut origin = POINT::default();
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut bounds as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .ok()?;
        GetClientRect(hwnd, &mut client).ok()?;
        ClientToScreen(hwnd, &mut origin).ok().ok()?;
    }
    let x = (origin.x - bounds.left).clamp(0, fw as i32 - 1) as u32;
    let y = (origin.y - bounds.top).clamp(0, fh as i32 - 1) as u32;
    let w = (client.right - client.left).max(1) as u32;
    let h = (client.bottom - client.top).max(1) as u32;
    Some((x, y, (x + w).min(fw), (y + h).min(fh)))
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = (Slot, Option<isize>);
    type Error = BoxErr;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { slot: ctx.flags.0, hwnd: ctx.flags.1, buf: Vec::new() })
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _: InternalCaptureControl) -> Result<(), Self::Error> {
        let (fw, fh) = (frame.width(), frame.height());
        let crop = self.hwnd.and_then(|h| client_crop(h, fw, fh)).filter(|c| c.2 > c.0 + 16 && c.3 > c.1 + 16);
        let fb = match crop {
            Some((x0, y0, x1, y1)) if (x1 - x0, y1 - y0) != (fw, fh) => frame.buffer_crop(x0, y0, x1, y1)?,
            _ => frame.buffer()?,
        };
        let (w, h) = (fb.width() as usize, fb.height() as usize);
        let data = fb.as_nopadding_buffer(&mut self.buf).to_vec();
        *self.slot.lock().unwrap() = Some(Rgba { w, h, data });
        Ok(())
    }
}

#[derive(Clone)]
pub enum Target {
    Window(Window, String),
    PrimaryMonitor,
}

impl Target {
    pub fn label(&self) -> String {
        match self {
            Target::Window(_, t) => t.clone(),
            Target::PrimaryMonitor => "Primary monitor".into(),
        }
    }
}

pub fn list_targets() -> Vec<Target> {
    let mut out: Vec<Target> = Window::enumerate()
        .unwrap_or_default()
        .into_iter()
        .filter(|w| w.is_valid())
        .filter_map(|w| {
            let t = w.title().ok()?;
            (!t.trim().is_empty()).then_some(Target::Window(w, t))
        })
        .collect();
    out.sort_by_key(|t| !t.label().to_lowercase().contains("endfield"));
    out.push(Target::PrimaryMonitor);
    out
}

pub struct Live {
    control: CaptureControl<Handler, BoxErr>,
}

impl Live {
    pub fn start(target: &Target, slot: Slot) -> Result<Live, String> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let attempt = |border| match target {
            Target::Window(w, _) => {
                let hwnd = Some(w.as_raw_hwnd() as isize);
                Handler::start_free_threaded(settings(*w, border, (slot.clone(), hwnd)))
            }
            Target::PrimaryMonitor => {
                let m = Monitor::primary().map_err(|e| e.to_string());
                match m {
                    Ok(m) => Handler::start_free_threaded(settings(m, border, (slot.clone(), None))),
                    Err(e) => return Err(e),
                }
            }
        }
        .map_err(|e| e.to_string());
        let control = attempt(DrawBorderSettings::WithoutBorder).or_else(|_| attempt(DrawBorderSettings::Default))?;
        Ok(Live { control })
    }

    pub fn is_finished(&self) -> bool {
        self.control.is_finished()
    }

    pub fn stop(self) {
        let _ = self.control.stop();
    }
}

fn settings<T>(item: T, border: DrawBorderSettings, flags: (Slot, Option<isize>)) -> Settings<(Slot, Option<isize>), T>
where
    T: TryInto<windows_capture::settings::GraphicsCaptureItemType>,
{
    Settings::new(
        item,
        CursorCaptureSettings::WithoutCursor,
        border,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Custom(Duration::from_millis(33)),
        DirtyRegionSettings::Default,
        ColorFormat::Rgba8,
        flags,
    )
}
