//! Recording session: screen video from the capture engine, plus mouse, clicks and hotkeys.
//! Also window listing and the still screenshot used by the area picker.

use openloom_capture::audio::{AudioRecorder, AudioSource};
use openloom_capture::camera::CameraFeed;
use openloom_capture::{ClockHandle, RecordOptions, ScreenRecording, Source};
use openloom_core::project::{AudioClip, AudioKind, CameraLayout, Click, Crop, MouseSample, Project, VideoClip};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Hotkey polling period.
pub const HOTKEY_PERIOD_MS: u64 = 15;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Screen,
    Region {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
    Window(isize),
    /// Only the webcam, no screen.
    Camera,
}

#[derive(Clone)]
pub struct WinInfo {
    pub hwnd: isize,
    pub title: String,
    pub w: i32,
    pub h: i32,
}

#[cfg(windows)]
mod sys {
    use super::WinInfo;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub fn screen_rect() -> (i32, i32, i32, i32) {
        unsafe { (0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
    }

    pub fn cursor() -> (i32, i32) {
        let mut p = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    }

    pub fn key_down(vk: i32) -> bool {
        unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
    }

    pub fn window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
        let h = hwnd as HWND;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            if IsWindow(h) == 0 || IsIconic(h) != 0 {
                return None;
            }
            let ok = DwmGetWindowAttribute(
                h,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                &mut r as *mut RECT as *mut _,
                std::mem::size_of::<RECT>() as u32,
            );
            if ok != 0 {
                GetWindowRect(h, &mut r);
            }
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        (w > 8 && h > 8).then_some((r.left, r.top, w, h))
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let list = &mut *(lp as *mut Vec<WinInfo>);
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        let mut cloaked: u32 = 0;
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, &mut cloaked as *mut u32 as *mut _, 4);
        if cloaked != 0 {
            return 1;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), 256);
        if n <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        if title == "Program Manager" {
            return 1;
        }
        if let Some((_, _, w, h)) = window_rect(hwnd as isize) {
            if w >= 120 && h >= 80 {
                list.push(WinInfo {
                    hwnd: hwnd as isize,
                    title,
                    w,
                    h,
                });
            }
        }
        1
    }

    pub fn list_windows() -> Vec<WinInfo> {
        let mut v: Vec<WinInfo> = Vec::new();
        unsafe { EnumWindows(Some(enum_cb), &mut v as *mut _ as LPARAM) };
        v
    }

    /// Grab an area of the screen as RGB, scaled to (ow, oh).
    pub fn grab(x: i32, y: i32, w: i32, h: i32, ow: i32, oh: i32) -> Option<Vec<u8>> {
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }
            let mem = CreateCompatibleDC(screen);
            if mem.is_null() {
                ReleaseDC(std::ptr::null_mut(), screen);
                return None;
            }
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = ow;
            bi.bmiHeader.biHeight = -oh;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(mem);
                ReleaseDC(std::ptr::null_mut(), screen);
                return None;
            }
            let old = SelectObject(mem, bmp as HGDIOBJ);
            let ok = if ow == w && oh == h {
                BitBlt(mem, 0, 0, ow, oh, screen, x, y, SRCCOPY)
            } else {
                SetStretchBltMode(mem, HALFTONE);
                StretchBlt(mem, 0, 0, ow, oh, screen, x, y, w, h, SRCCOPY)
            };
            let mut out = None;
            if ok != 0 {
                let src = std::slice::from_raw_parts(bits as *const u8, (ow * oh * 4) as usize);
                let mut rgb = Vec::with_capacity((ow * oh * 3) as usize);
                for px in src.as_chunks::<4>().0 {
                    rgb.extend_from_slice(&[px[2], px[1], px[0]]);
                }
                out = Some(rgb);
            }
            SelectObject(mem, old);
            DeleteObject(bmp as HGDIOBJ);
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), screen);
            out
        }
    }

    pub type MouseSink = Box<dyn Fn(u8, i32, i32) + Send>;
    static SINK: std::sync::Mutex<Option<MouseSink>> = std::sync::Mutex::new(None);

    unsafe extern "system" fn ll_mouse(
        code: i32,
        wparam: windows_sys::Win32::Foundation::WPARAM,
        lparam: LPARAM,
    ) -> windows_sys::Win32::Foundation::LRESULT {
        if code >= 0 && lparam != 0 {
            let info = &*(lparam as *const MSLLHOOKSTRUCT);
            if let Ok(g) = SINK.lock() {
                if let Some(f) = g.as_ref() {
                    f(super::event_kind(wparam as u32), info.pt.x, info.pt.y);
                }
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    /// Low-level mouse hook (WH_MOUSE_LL).
    /// Runs a message loop on the calling thread until `stop_hook_thread`.
    pub fn run_mouse_hook(sink: MouseSink, thread_id: &std::sync::atomic::AtomicU32) {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        if let Ok(mut g) = SINK.lock() {
            *g = Some(sink);
        }
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            // Make sure this thread has a message queue before anyone posts WM_QUIT.
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            thread_id.store(GetCurrentThreadId(), std::sync::atomic::Ordering::SeqCst);
            let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(ll_mouse), GetModuleHandleW(std::ptr::null()), 0);
            if !hook.is_null() {
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                UnhookWindowsHookEx(hook);
            }
        }
        if let Ok(mut g) = SINK.lock() {
            *g = None;
        }
    }

    pub fn stop_hook_thread(id: u32) {
        if id != 0 {
            unsafe { PostThreadMessageW(id, WM_QUIT, 0, 0) };
        }
    }

    /// Cut a window of ours to a circle.
    pub fn make_round(title: &str) {
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let h = FindWindowW(std::ptr::null(), wide.as_ptr());
            let mut r = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if !h.is_null() && GetWindowRect(h, &mut r) != 0 {
                // The window owns the region from here on.
                SetWindowRgn(h, CreateEllipticRgn(0, 0, r.right - r.left, r.bottom - r.top), 1);
            }
        }
    }

    /// Hide a window of ours from screen capture (Windows 10 2004+).
    pub fn exclude_from_capture(title: &str, on: bool) {
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let h = FindWindowW(std::ptr::null(), wide.as_ptr());
            if !h.is_null() {
                SetWindowDisplayAffinity(h, if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE });
            }
        }
    }
}

#[cfg(not(windows))]
mod sys {
    use super::WinInfo;
    pub fn screen_rect() -> (i32, i32, i32, i32) {
        (0, 0, 1920, 1080)
    }
    pub fn cursor() -> (i32, i32) {
        (0, 0)
    }
    pub fn key_down(_vk: i32) -> bool {
        false
    }
    pub fn window_rect(_h: isize) -> Option<(i32, i32, i32, i32)> {
        None
    }
    pub fn list_windows() -> Vec<WinInfo> {
        Vec::new()
    }
    pub fn grab(_x: i32, _y: i32, _w: i32, _h: i32, _ow: i32, _oh: i32) -> Option<Vec<u8>> {
        None
    }
    pub fn exclude_from_capture(_t: &str, _on: bool) {}
    pub fn make_round(_t: &str) {}
    pub type MouseSink = Box<dyn Fn(u8, i32, i32) + Send>;
    pub fn run_mouse_hook(_sink: MouseSink, _id: &std::sync::atomic::AtomicU32) {}
    pub fn stop_hook_thread(_id: u32) {}
}

/// Mouse event kinds from the window message: move 1, left down 2, left up 3,
/// right down 4, right up 5, middle down 6, middle up 7, wheel 8.
pub fn event_kind(msg: u32) -> u8 {
    match msg {
        0x201 => 2,
        0x202 => 3,
        0x204 => 4,
        0x205 => 5,
        0x207 => 6,
        0x208 => 7,
        0x20A => 8,
        _ => 1,
    }
}

pub use sys::{exclude_from_capture, list_windows, make_round};

/// Full-resolution still of the screen as RGBA (for the area picker).
pub fn screen_still() -> Option<(u32, u32, Vec<u8>)> {
    let (x, y, w, h) = sys::screen_rect();
    let rgb = sys::grab(x, y, w, h, w, h)?;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for p in rgb.as_chunks::<3>().0 {
        rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
    }
    Some((w as u32, h as u32, rgba))
}

/// Screen rectangle being recorded: left, top, width, height in pixels.
pub fn target_rect(t: Target) -> Option<(i32, i32, i32, i32)> {
    match t {
        Target::Screen => Some(sys::screen_rect()),
        Target::Region { x, y, w, h } => Some((x, y, w, h)),
        Target::Window(h) => sys::window_rect(h),
        Target::Camera => Some(sys::screen_rect()),
    }
}

#[derive(Default)]
struct RecData {
    mouse: Vec<MouseSample>,
    clicks: Vec<Click>,
    /// Screen rectangle the mouse is measured against.
    rect: (i32, i32, i32, i32),
}

/// What to record besides the screen.
#[derive(Clone)]
pub struct RecordSettings {
    pub fps: u32,
    /// Microphone to record: `Some(None)` is the default device, `None` records no microphone.
    pub microphone: Option<Option<String>>,
    pub system_audio: bool,
    /// An open webcam to record alongside.
    pub camera: Option<Arc<CameraFeed>>,
}

/// A recording in progress: screen video from the capture engine plus sound, mouse and hotkeys.
pub struct Recorder {
    /// `None` when only the webcam is recorded.
    screen: Option<ScreenRecording>,
    clock: ClockHandle,
    camera: Option<Arc<CameraFeed>>,
    audio: Vec<(AudioKind, AudioRecorder)>,
    /// Problems that did not stop the recording, such as a missing microphone.
    pub warnings: Vec<String>,
    stop: Arc<AtomicBool>,
    data: Arc<Mutex<RecData>>,
    pub hotkey_stop: Arc<AtomicBool>,
    pub hotkey_pause: Arc<AtomicBool>,
    hook_thread: Arc<AtomicU32>,
    threads: Vec<std::thread::JoinHandle<()>>,
    name: String,
    folder: PathBuf,
    size: (u32, u32),
    crop: Option<Crop>,
}

impl Recorder {
    /// Start recording `target` into a new project folder named `name`.
    pub fn start(target: Target, settings: &RecordSettings, name: String) -> Result<Recorder, String> {
        let (source, crop_rect) = match target {
            Target::Screen => (Some(Source::Primary), None),
            Target::Window(h) => (Some(Source::Window(h)), None),
            Target::Region { x, y, w, h } => (Some(Source::Primary), Some((x, y, w, h))),
            Target::Camera => (None, None),
        };
        let rect0 = target_rect(target).ok_or("That window or area can't be recorded.")?;
        let folder = openloom_core::project::new_folder(&openloom_core::project::projects_root(), &name)
            .map_err(|e| format!("Could not create the project folder: {e}"))?;
        let screen = match source {
            Some(source) => {
                let mut opts = RecordOptions::new(source, &folder);
                opts.fps = settings.fps;
                Some(ScreenRecording::start(opts).map_err(|e| e.to_string())?)
            }
            None => None,
        };
        let clock = screen.as_ref().map_or_else(ClockHandle::start, ScreenRecording::clock);

        let mut audio = Vec::new();
        let mut warnings = Vec::new();
        let mut camera = None;
        if let Some(feed) = &settings.camera {
            match feed.start_recording(&folder.join("camera.mp4"), clock.clone()) {
                Ok(()) => camera = Some(feed.clone()),
                Err(e) => warnings.push(format!("Camera not recorded: {e}")),
            }
        }
        let size = match (&screen, &camera) {
            (Some(s), _) => s.size(),
            (None, Some(c)) => (c.size().0 & !1, c.size().1 & !1),
            (None, None) => {
                let _ = std::fs::remove_dir_all(&folder);
                return Err(warnings.pop().unwrap_or_else(|| "Choose a camera first.".into()));
            }
        };
        if let Some(device) = &settings.microphone {
            match AudioRecorder::start(
                AudioSource::Microphone,
                device.as_deref(),
                clock.clone(),
                &folder.join("mic.wav"),
            ) {
                Ok(r) => audio.push((AudioKind::Microphone, r)),
                Err(e) => warnings.push(format!("Microphone not recorded: {e}")),
            }
        }
        if settings.system_audio {
            match AudioRecorder::start(AudioSource::System, None, clock.clone(), &folder.join("system.wav")) {
                Ok(r) => audio.push((AudioKind::System, r)),
                Err(e) => warnings.push(format!("System sound not recorded: {e}")),
            }
        }
        let (crop, size) = match crop_rect {
            Some((x, y, w, h)) => {
                let (sx, sy, sw, sh) = sys::screen_rect();
                let c = Crop {
                    x: (x - sx) as f32 / sw.max(1) as f32,
                    y: (y - sy) as f32 / sh.max(1) as f32,
                    w: w as f32 / sw.max(1) as f32,
                    h: h as f32 / sh.max(1) as f32,
                };
                (Some(c), ((w.max(2) as u32) & !1, (h.max(2) as u32) & !1))
            }
            None => (None, size),
        };

        let stop = Arc::new(AtomicBool::new(false));
        let data = Arc::new(Mutex::new(RecData {
            rect: rect0,
            ..Default::default()
        }));
        let hotkey_stop = Arc::new(AtomicBool::new(false));
        let hotkey_pause = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();

        // Windows move and resize: keep the mouse measured against the current rectangle.
        if let Target::Window(_) = target {
            let (stop, data) = (stop.clone(), data.clone());
            threads.push(std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Some(r) = target_rect(target) {
                        if let Ok(mut d) = data.lock() {
                            d.rect = r;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }));
        }

        // Mouse: event-driven low-level hook, stamped on the video clock.
        let hook_thread = Arc::new(AtomicU32::new(0));
        if screen.is_some() {
            let clock = clock.clone();
            let data = data.clone();
            let tid = hook_thread.clone();
            let (cx0, cy0) = sys::cursor();
            if let Ok(mut d) = data.lock() {
                let (x, y) = normalise(d.rect, cx0, cy0);
                d.mouse.push(MouseSample { t_ms: 0.0, x, y });
            }
            threads.push(std::thread::spawn(move || {
                let sink: sys::MouseSink = Box::new(move |kind, cx, cy| {
                    if clock.is_paused() {
                        return;
                    }
                    let t = clock.now_ms();
                    if let Ok(mut d) = data.lock() {
                        let (x, y) = normalise(d.rect, cx, cy);
                        d.mouse.push(MouseSample { t_ms: t, x, y });
                        let inside = (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y);
                        if inside && matches!(kind, 2 | 4 | 6) {
                            d.clicks.push(Click {
                                t_ms: t,
                                x,
                                y,
                                button: kind / 2 - 1,
                            });
                        }
                    }
                });
                sys::run_mouse_hook(sink, &tid);
            }));
        }

        // Hotkeys: Ctrl+Alt+S finish, Ctrl+Alt+P pause.
        {
            let stop = stop.clone();
            let hs = hotkey_stop.clone();
            let hp = hotkey_pause.clone();
            threads.push(std::thread::spawn(move || {
                let mut p_was = false;
                while !stop.load(Ordering::Relaxed) {
                    let ctrl_alt = sys::key_down(0x11) && sys::key_down(0x12);
                    if ctrl_alt && sys::key_down(b'S' as i32) {
                        hs.store(true, Ordering::Relaxed);
                    }
                    let p_now = ctrl_alt && sys::key_down(b'P' as i32);
                    if p_now && !p_was {
                        hp.store(true, Ordering::Relaxed);
                    }
                    p_was = p_now;
                    std::thread::sleep(Duration::from_millis(HOTKEY_PERIOD_MS));
                }
            }));
        }

        Ok(Recorder {
            screen,
            clock,
            camera,
            audio,
            warnings,
            stop,
            data,
            hotkey_stop,
            hotkey_pause,
            hook_thread,
            threads,
            name,
            folder,
            size,
            crop,
        })
    }

    pub fn elapsed_ms(&self) -> f64 {
        self.clock.now_ms()
    }

    pub fn frames(&self) -> u64 {
        self.screen.as_ref().map_or(0, ScreenRecording::frames)
    }

    pub fn is_paused(&self) -> bool {
        self.clock.is_paused()
    }

    pub fn set_paused(&self, pause: bool) {
        match &self.screen {
            Some(s) if pause => {
                let _ = s.pause();
            }
            _ => self.clock.set_paused(pause),
        }
    }

    fn stop_threads(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // End the hook's message loop; retry until its thread has a queue and exits.
        for _ in 0..200 {
            sys::stop_hook_thread(self.hook_thread.load(Ordering::SeqCst));
            if self.threads.iter().all(|t| t.is_finished()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }

    /// Stop and build the project, plus any warnings. Its folder already holds the video files.
    pub fn finish(mut self) -> Result<(Project, Vec<String>), String> {
        self.stop_threads();
        // The clock stops first so every track ends at the same moment.
        self.clock.set_paused(true);
        let stopped_ms = self.clock.now_ms();
        let camera = self.camera.take().map(|c| c.stop_recording());
        let segments = match self.screen.take() {
            Some(s) => s.stop().map_err(|e| e.to_string())?.segments,
            None => Vec::new(),
        };
        let mut audio = Vec::new();
        for (kind, rec) in std::mem::take(&mut self.audio) {
            if let Ok(t) = rec.stop() {
                if t.duration_ms > 0.0 {
                    audio.push(AudioClip {
                        file: file_name(&t.path),
                        kind,
                        start_ms: t.start_ms,
                        end_ms: t.start_ms + t.duration_ms,
                        gain: 1.0,
                        muted: false,
                    });
                }
            }
        }
        let d = std::mem::take(&mut *self.data.lock().unwrap_or_else(|e| e.into_inner()));
        let mut p = Project::empty(self.name, self.size.0, self.size.1);
        p.screen = segments
            .iter()
            .map(|s| VideoClip {
                file: file_name(&s.path),
                start_ms: s.start_ms,
                end_ms: s.end_ms,
            })
            .collect();
        match camera {
            Some(Ok(track)) => {
                p.camera = Some(VideoClip {
                    file: file_name(&track.path),
                    start_ms: track.start_ms,
                    end_ms: track.end_ms,
                });
            }
            Some(Err(e)) => self.warnings.push(format!("Camera not recorded: {e}")),
            None => {}
        }
        if p.screen.is_empty() {
            p.settings.camera.layout = CameraLayout::Full;
        }
        p.crop = self.crop;
        p.audio = audio;
        p.mouse = d.mouse;
        p.clicks = d.clicks;
        p.folder = Some(self.folder);
        let dur = p.duration().max(stopped_ms);
        p.trim_end = dur;
        p.zooms = openloom_core::project::auto_zooms(&p.clicks, dur, 2.0);
        Ok((p, self.warnings))
    }

    /// Stop and delete everything recorded.
    pub fn discard(mut self) {
        self.stop_threads();
        let folder = self.folder.clone();
        if let Some(c) = self.camera.take() {
            let _ = c.stop_recording();
        }
        if let Some(s) = self.screen.take() {
            let _ = s.stop();
        }
        for (_, rec) in std::mem::take(&mut self.audio) {
            let _ = rec.stop();
        }
        let _ = std::fs::remove_dir_all(folder);
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn normalise(rect: (i32, i32, i32, i32), cx: i32, cy: i32) -> (f32, f32) {
    let (rx, ry, rw, rh) = rect;
    let x = ((cx - rx) as f32 / rw.max(1) as f32).clamp(-0.05, 1.05);
    let y = ((cy - ry) as f32 / rh.max(1) as f32).clamp(-0.05, 1.05);
    (x, y)
}
