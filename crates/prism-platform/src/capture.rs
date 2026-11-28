//! Screen capture.
//!
//! Backed by `xcap`, which uses the fastest native path on each OS:
//! DXGI Desktop Duplication on Windows and ScreenCaptureKit on macOS. Both
//! only deliver a frame when the screen actually changed, so an idle desktop
//! costs (almost) nothing to stream.
//!
//! xcap recorders cannot be torn down (stopping one parks its thread), so a
//! single owner thread keeps at most one recorder per display for the life of
//! the process and pauses/resumes it between sessions.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use prism_proto::DisplayInfo;

/// Display rectangle in the coordinate space used for input injection:
/// physical pixels of the virtual desktop on Windows, points of the global
/// display space on macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DisplayRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A captured frame: tightly packed RGBA pixels.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn monitors() -> Result<Vec<xcap::Monitor>> {
    let mut list = xcap::Monitor::all().map_err(|e| anyhow!("listing displays: {e}"))?;
    // Primary first, then left-to-right, so index 0 is always a sensible default.
    list.sort_by_key(|m| (!m.is_primary().unwrap_or(false), m.x().unwrap_or(0), m.y().unwrap_or(0)));
    Ok(list)
}

fn rect_of(m: &xcap::Monitor) -> DisplayRect {
    DisplayRect {
        x: m.x().unwrap_or(0),
        y: m.y().unwrap_or(0),
        width: m.width().unwrap_or(0),
        height: m.height().unwrap_or(0),
    }
}

/// Lists the displays that can be streamed.
pub fn displays() -> Result<Vec<(DisplayInfo, DisplayRect)>> {
    Ok(monitors()?
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let rect = rect_of(m);
            let name = m
                .friendly_name()
                .ok()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| m.name().ok())
                .unwrap_or_else(|| format!("Display {}", i + 1));
            (
                DisplayInfo { index: i as u32, name, width: rect.width, height: rect.height, primary: m.is_primary().unwrap_or(false) },
                rect,
            )
        })
        .collect())
}

type FrameRx = Arc<Mutex<Receiver<xcap::Frame>>>;

enum Cmd {
    Acquire { display: u32, reply: mpsc::Sender<Result<(FrameRx, DisplayRect)>> },
    Release { display: u32, broken: bool },
}

struct Entry {
    recorder: xcap::VideoRecorder,
    rx: FrameRx,
    rect: DisplayRect,
    users: usize,
}

fn owner() -> &'static mpsc::Sender<Cmd> {
    static OWNER: OnceLock<mpsc::Sender<Cmd>> = OnceLock::new();
    OWNER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Cmd>();
        std::thread::Builder::new()
            .name("prism-capture-owner".into())
            .spawn(move || owner_loop(rx))
            .expect("spawn capture owner");
        tx
    })
}

fn owner_loop(rx: Receiver<Cmd>) {
    let mut entries: HashMap<u32, Entry> = HashMap::new();
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::Acquire { display, reply } => {
                let result = (|| -> Result<(FrameRx, DisplayRect)> {
                    if !entries.contains_key(&display) {
                        let list = monitors()?;
                        let monitor = list.get(display as usize).ok_or_else(|| anyhow!("display {display} not found"))?;
                        let options = xcap::VideoRecorderOptions::default()
                            .fps(60)
                            // The viewer draws its own cursor; a captured one would lag behind it.
                            .captures_cursor(false)
                            .excludes_own_windows(true);
                        let (recorder, frames) = monitor
                            .video_recorder_with_options(options)
                            .map_err(|e| anyhow!("starting screen capture: {e} (is screen-recording permission granted?)"))?;
                        entries.insert(display, Entry { recorder, rx: Arc::new(Mutex::new(frames)), rect: rect_of(monitor), users: 0 });
                    }
                    let entry = entries.get_mut(&display).expect("inserted above");
                    entry.recorder.start().map_err(|e| anyhow!("resuming capture: {e}"))?;
                    entry.users += 1;
                    Ok((entry.rx.clone(), entry.rect))
                })();
                let _ = reply.send(result);
            }
            Cmd::Release { display, broken } => {
                if broken {
                    // The recorder thread has exited; dropping the entry lets
                    // the next session build a fresh one.
                    if let Some(e) = entries.remove(&display) {
                        let _ = e.recorder.stop();
                    }
                } else if let Some(e) = entries.get_mut(&display) {
                    e.users = e.users.saturating_sub(1);
                    if e.users == 0 {
                        let _ = e.recorder.stop();
                    }
                }
            }
        }
    }
}

pub enum NextFrame {
    Frame(Frame),
    /// Nothing changed on screen within the timeout.
    Idle,
}

/// A running capture of one display.
pub struct Capture {
    rx: FrameRx,
    pub rect: DisplayRect,
    pub display: u32,
    min_interval: Duration,
    last: Option<Instant>,
    broken: bool,
}

impl Capture {
    pub fn start(display: u32, fps: u32) -> Result<Self> {
        let count = monitors()?.len() as u32;
        let display = if display < count { display } else { 0 };
        let (reply, rx) = mpsc::channel();
        owner().send(Cmd::Acquire { display, reply }).map_err(|_| anyhow!("capture thread is gone"))?;
        let (frames, rect) = rx.recv().map_err(|_| anyhow!("capture thread is gone"))??;
        // Drop anything left over from a previous session.
        if let Ok(guard) = frames.lock() {
            while guard.try_recv().is_ok() {}
        }
        Ok(Self {
            rx: frames,
            rect,
            display,
            min_interval: Duration::from_secs_f64(1.0 / fps.clamp(1, 120) as f64) - Duration::from_millis(1),
            last: None,
            broken: false,
        })
    }

    /// Waits up to `timeout` for the next changed frame, keeping only the
    /// newest one if several queued up, and enforcing the frame-rate cap.
    pub fn next(&mut self, timeout: Duration) -> Result<NextFrame> {
        let guard = self.rx.lock().map_err(|_| anyhow!("capture poisoned"))?;
        let deadline = Instant::now() + timeout;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            let mut frame = match guard.recv_timeout(wait) {
                Ok(f) => f,
                Err(RecvTimeoutError::Timeout) => return Ok(NextFrame::Idle),
                Err(RecvTimeoutError::Disconnected) => {
                    self.broken = true;
                    return Err(anyhow!("capture stopped (display changed or access lost)"));
                }
            };
            while let Ok(newer) = guard.try_recv() {
                frame = newer;
            }
            let now = Instant::now();
            if let Some(last) = self.last {
                if now.duration_since(last) < self.min_interval {
                    continue;
                }
            }
            self.last = Some(now);
            return Ok(NextFrame::Frame(Frame { width: frame.width, height: frame.height, rgba: frame.raw }));
        }
    }

    /// Grabs the current screen contents even if nothing changed. Used so a
    /// newly connected viewer gets a picture of a completely static desktop.
    pub fn snapshot(&self) -> Result<Frame> {
        let list = monitors()?;
        let monitor = list.get(self.display as usize).ok_or_else(|| anyhow!("display gone"))?;
        let img = monitor.capture_image().map_err(|e| anyhow!("snapshot: {e}"))?;
        let (width, height) = (img.width(), img.height());
        Ok(Frame { width, height, rgba: img.into_raw() })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = owner().send(Cmd::Release { display: self.display, broken: self.broken });
    }
}
