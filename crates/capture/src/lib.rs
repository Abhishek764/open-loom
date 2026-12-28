//! High frame-rate screen capture for Open Loom.
//!
//! Frames come from Windows.Graphics.Capture as GPU textures and go straight to the
//! Media Foundation hardware encoder, so the CPU never touches pixels. Each pause
//! closes the current file and resume opens the next one (`screen-000.mp4`,
//! `screen-001.mp4`, …), so paused time never shows up as a frozen picture.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::encoder::{
    AudioSettingsBuilder, ContainerSettingsBuilder, VideoEncoder, VideoSettingsBuilder, VideoSettingsSubType,
};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
    SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

pub mod audio;
pub mod camera;
pub mod playback;

/// What to record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The main display.
    Primary,
    /// Monitor by index in [`monitors`] order (0 = first).
    Monitor(usize),
    /// Top-level window by its HWND.
    Window(isize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
}

#[derive(Clone, Debug)]
pub struct RecordOptions {
    pub source: Source,
    /// Highest frame rate to record. Frames only arrive when the screen changes.
    pub fps: u32,
    /// Bits per second; `None` picks one from the size and frame rate.
    pub bitrate: Option<u32>,
    pub codec: Codec,
    /// Folder that receives `screen-NNN.mp4` files.
    pub folder: PathBuf,
    /// Bake the system cursor into the video. Off by default: the editor draws its own.
    pub include_cursor: bool,
}

impl RecordOptions {
    pub fn new(source: Source, folder: impl Into<PathBuf>) -> RecordOptions {
        RecordOptions {
            source,
            fps: 60,
            bitrate: None,
            codec: Codec::H264,
            folder: folder.into(),
            include_cursor: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub refresh_rate: u32,
}

/// Monitors in the order [`Source::Monitor`] uses.
pub fn monitors() -> Vec<MonitorInfo> {
    Monitor::enumerate()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(index, m)| MonitorInfo {
            index,
            name: m.name().unwrap_or_else(|_| format!("Display {}", index + 1)),
            width: m.width().unwrap_or(0),
            height: m.height().unwrap_or(0),
            refresh_rate: m.refresh_rate().unwrap_or(60),
        })
        .collect()
}

#[derive(Debug)]
pub enum CaptureError {
    NoSuchMonitor(usize),
    BadWindow,
    Start(String),
    Encoder(String),
    Io(std::io::Error),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::NoSuchMonitor(i) => write!(f, "display {} is not connected", i + 1),
            CaptureError::BadWindow => write!(f, "that window can no longer be recorded"),
            CaptureError::Start(e) => write!(f, "could not start screen capture: {e}"),
            CaptureError::Encoder(e) => write!(f, "video encoder failed: {e}"),
            CaptureError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for CaptureError {}

/// One recorded file and where it sits on the recording clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub path: PathBuf,
    /// Recording-clock time of the segment's first frame, in milliseconds.
    pub start_ms: f64,
    /// Recording-clock time when the segment closed.
    pub end_ms: f64,
    pub frames: u64,
}

#[derive(Clone, Debug)]
pub struct RecordingResult {
    pub width: u32,
    pub height: u32,
    pub segments: Vec<Segment>,
    /// Time recorded, pauses excluded, in milliseconds.
    pub duration_ms: f64,
    pub frames: u64,
}

/// Recording clock that stops while paused.
#[derive(Debug)]
pub struct Clock {
    started: Instant,
    paused_total: Duration,
    paused_at: Option<Instant>,
}

impl Clock {
    pub fn start() -> Clock {
        Clock {
            started: Instant::now(),
            paused_total: Duration::ZERO,
            paused_at: None,
        }
    }
    /// A clock that reads 0 until [`Clock::resume`].
    pub fn frozen() -> Clock {
        let now = Instant::now();
        Clock {
            started: now,
            paused_total: Duration::ZERO,
            paused_at: Some(now),
        }
    }
    pub fn now_ms(&self) -> f64 {
        let end = self.paused_at.unwrap_or_else(Instant::now);
        end.duration_since(self.started)
            .saturating_sub(self.paused_total)
            .as_secs_f64()
            * 1000.0
    }
    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }
    pub fn pause(&mut self) {
        if self.paused_at.is_none() {
            self.paused_at = Some(Instant::now());
        }
    }
    pub fn resume(&mut self) {
        if let Some(at) = self.paused_at.take() {
            self.paused_total += at.elapsed();
        }
    }
}

struct Shared {
    clock: Mutex<Clock>,
    frames: AtomicU64,
    stopping: AtomicBool,
    /// False while the capture is still starting up; frames then land at time 0.
    live: AtomicBool,
}

impl Shared {
    fn now_ms(&self) -> f64 {
        self.clock.lock().map(|c| c.now_ms()).unwrap_or(0.0)
    }
    fn is_paused(&self) -> bool {
        self.clock.lock().map(|c| c.is_paused()).unwrap_or(false)
    }
}

struct Flags {
    opts: RecordOptions,
    width: u32,
    height: u32,
    shared: Arc<Shared>,
}

/// Lives on the capture thread; receives frames and feeds the encoder.
struct Handler {
    opts: RecordOptions,
    width: u32,
    height: u32,
    shared: Arc<Shared>,
    encoder: Option<VideoEncoder>,
    /// Segment being written. Its encoder is opened ahead of time (that takes a few hundred
    /// milliseconds); `start_ms` is set when the first frame arrives.
    current: Option<Segment>,
    done: Vec<Segment>,
}

fn default_bitrate(w: u32, h: u32, fps: u32) -> u32 {
    // About 0.1 bit per pixel per frame, clamped to a sane range for screen content.
    let bits = w as f64 * h as f64 * fps.max(1) as f64 * 0.1;
    bits.clamp(4_000_000.0, 80_000_000.0) as u32
}

fn segment_path(folder: &Path, index: usize) -> PathBuf {
    folder.join(format!("screen-{index:03}.mp4"))
}

impl Handler {
    fn open_segment(&mut self) -> Result<(), CaptureError> {
        let path = segment_path(&self.opts.folder, self.done.len());
        let codec = match self.opts.codec {
            Codec::H264 => VideoSettingsSubType::H264,
            Codec::Hevc => VideoSettingsSubType::HEVC,
        };
        let bitrate = self
            .opts
            .bitrate
            .unwrap_or_else(|| default_bitrate(self.width, self.height, self.opts.fps));
        let enc = VideoEncoder::new(
            VideoSettingsBuilder::new(self.width, self.height)
                .sub_type(codec)
                .frame_rate(self.opts.fps)
                .bitrate(bitrate),
            AudioSettingsBuilder::default().disabled(true),
            ContainerSettingsBuilder::default(),
            &path,
        )
        .map_err(|e| CaptureError::Encoder(e.to_string()))?;
        self.encoder = Some(enc);
        self.current = Some(Segment {
            path,
            start_ms: 0.0,
            end_ms: 0.0,
            frames: 0,
        });
        Ok(())
    }

    fn close_segment(&mut self) -> Result<(), CaptureError> {
        let finished = self.encoder.take().map(|enc| enc.finish());
        if let Some(mut seg) = self.current.take() {
            if seg.frames == 0 {
                // No frame ever arrived: the file holds no video.
                let _ = std::fs::remove_file(&seg.path);
            } else {
                seg.end_ms = self.shared.now_ms();
                self.done.push(seg);
            }
        }
        match finished {
            Some(Err(e)) => Err(CaptureError::Encoder(e.to_string())),
            _ => Ok(()),
        }
    }
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = Flags;
    type Error = CaptureError;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        let f = ctx.flags;
        let mut h = Handler {
            opts: f.opts,
            width: f.width,
            height: f.height,
            shared: f.shared,
            encoder: None,
            current: None,
            done: Vec::new(),
        };
        h.open_segment()?;
        Ok(h)
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _control: InternalCaptureControl) -> Result<(), Self::Error> {
        let starting = !self.shared.live.load(Ordering::Relaxed);
        if self.shared.stopping.load(Ordering::Relaxed) || (self.shared.is_paused() && !starting) {
            return Ok(());
        }
        let (Some(enc), Some(seg)) = (self.encoder.as_mut(), self.current.as_mut()) else {
            return Ok(());
        };
        if seg.frames == 0 {
            seg.start_ms = self.shared.now_ms();
        }
        enc.send_frame(frame)
            .map_err(|e| CaptureError::Encoder(e.to_string()))?;
        seg.frames += 1;
        self.shared.frames.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        self.close_segment()
    }
}

/// Read-only view of a recording's clock, for stamping mouse, keyboard and audio events.
#[derive(Clone)]
pub struct ClockHandle(Arc<Shared>);

impl ClockHandle {
    /// A running clock not tied to a screen recording (audio-only takes, tests).
    pub fn start() -> ClockHandle {
        ClockHandle(Arc::new(Shared {
            clock: Mutex::new(Clock::start()),
            frames: AtomicU64::new(0),
            stopping: AtomicBool::new(false),
            live: AtomicBool::new(true),
        }))
    }

    pub fn now_ms(&self) -> f64 {
        self.0.now_ms()
    }
    pub fn is_paused(&self) -> bool {
        self.0.is_paused()
    }
    /// Stop or restart the clock.
    pub fn set_paused(&self, pause: bool) {
        if let Ok(mut c) = self.0.clock.lock() {
            if pause {
                c.pause();
            } else {
                c.resume();
            }
        }
    }
}

/// A recording in progress. Dropping it without [`ScreenRecording::stop`] abandons the files.
pub struct ScreenRecording {
    control: Option<CaptureControl<Handler, CaptureError>>,
    shared: Arc<Shared>,
    width: u32,
    height: u32,
}

impl ScreenRecording {
    pub fn start(opts: RecordOptions) -> Result<ScreenRecording, CaptureError> {
        std::fs::create_dir_all(&opts.folder).map_err(CaptureError::Io)?;
        let shared = Arc::new(Shared {
            clock: Mutex::new(Clock::frozen()),
            frames: AtomicU64::new(0),
            stopping: AtomicBool::new(false),
            live: AtomicBool::new(false),
        });
        let cursor = if opts.include_cursor {
            CursorCaptureSettings::WithCursor
        } else {
            CursorCaptureSettings::WithoutCursor
        };
        let interval = MinimumUpdateIntervalSettings::Custom(Duration::from_secs_f64(1.0 / opts.fps.max(1) as f64));
        macro_rules! go {
            ($item:expr, $w:expr, $h:expr) => {{
                // Encoders want even sizes.
                let (width, height) = (($w as u32).max(2) & !1, ($h as u32).max(2) & !1);
                let flags = Flags {
                    opts: opts.clone(),
                    width,
                    height,
                    shared: shared.clone(),
                };
                let settings = Settings::new(
                    $item,
                    cursor,
                    DrawBorderSettings::WithoutBorder,
                    SecondaryWindowSettings::Include,
                    interval,
                    DirtyRegionSettings::Default,
                    ColorFormat::Bgra8,
                    flags,
                );
                let control =
                    Handler::start_free_threaded(settings).map_err(|e| CaptureError::Start(format!("{e:?}")))?;
                (control, width, height)
            }};
        }
        let (control, width, height) = match opts.source {
            Source::Primary => {
                let m = Monitor::primary().map_err(|_| CaptureError::NoSuchMonitor(0))?;
                let (w, h) = (m.width().unwrap_or(0), m.height().unwrap_or(0));
                go!(m, w, h)
            }
            Source::Monitor(i) => {
                let m = Monitor::from_index(i + 1).map_err(|_| CaptureError::NoSuchMonitor(i))?;
                let (w, h) = (m.width().unwrap_or(0), m.height().unwrap_or(0));
                go!(m, w, h)
            }
            Source::Window(hwnd) => {
                let win = Window::from_raw_hwnd(hwnd as *mut std::ffi::c_void);
                if !win.is_valid() {
                    return Err(CaptureError::BadWindow);
                }
                let (w, h) = (win.width().unwrap_or(0), win.height().unwrap_or(0));
                go!(win, w, h)
            }
        };
        // Capture and encoder are ready: time starts now.
        if let Ok(mut c) = shared.clock.lock() {
            c.resume();
        }
        shared.live.store(true, Ordering::Relaxed);
        Ok(ScreenRecording {
            control: Some(control),
            shared,
            width,
            height,
        })
    }

    /// Size of the recorded video in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Recording-clock time in milliseconds; stands still while paused.
    pub fn elapsed_ms(&self) -> f64 {
        self.shared.now_ms()
    }

    pub fn frames(&self) -> u64 {
        self.shared.frames.load(Ordering::Relaxed)
    }

    pub fn is_paused(&self) -> bool {
        self.shared.is_paused()
    }

    /// Clock shared with other tracks (mouse, audio) so every sample lines up.
    pub fn now_ms(&self) -> f64 {
        self.shared.now_ms()
    }

    /// A handle other threads can read the recording clock from.
    pub fn clock(&self) -> ClockHandle {
        ClockHandle(self.shared.clone())
    }

    pub fn pause(&self) -> Result<(), CaptureError> {
        if self.is_paused() {
            return Ok(());
        }
        if let Ok(mut c) = self.shared.clock.lock() {
            c.pause();
        }
        if let Some(control) = &self.control {
            // Open the next file now, while paused, so resuming is instant.
            let handler = control.callback();
            let mut h = handler.lock();
            h.close_segment()?;
            h.open_segment()?;
        }
        Ok(())
    }

    pub fn resume(&self) {
        self.clock().set_paused(false);
    }

    /// Stop capturing and finish every file.
    pub fn stop(mut self) -> Result<RecordingResult, CaptureError> {
        self.shared.stopping.store(true, Ordering::Relaxed);
        // Freeze the clock so the last segment ends at the moment stop was pressed.
        if let Ok(mut c) = self.shared.clock.lock() {
            c.pause();
        }
        let duration_ms = self.shared.now_ms();
        let control = self.control.take().expect("recording already stopped");
        let handler = control.callback();
        // Halting can report an error when the capture item already closed; the files are what matter.
        let _ = control.stop();
        let mut h = handler.lock();
        h.close_segment()?;
        let segments = std::mem::take(&mut h.done);
        let frames = segments.iter().map(|s| s.frames).sum();
        Ok(RecordingResult {
            width: self.width,
            height: self.height,
            segments,
            duration_ms,
            frames,
        })
    }
}

impl Drop for ScreenRecording {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            self.shared.stopping.store(true, Ordering::Relaxed);
            let _ = control.stop();
        }
    }
}
