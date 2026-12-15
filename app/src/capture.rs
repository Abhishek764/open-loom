//! Screen, window and area capture plus mouse tracking (Windows GDI).

use openloom_core::project::{Click, FrameRef, MouseSample, Project, Settings};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Capture rate of the GDI fallback grabber.
pub const CAPTURE_FPS: u32 = 30;
/// The frame clock restarts when it falls more than this many frames behind.
pub const CATCH_UP_FRAMES: u32 = 4;
/// Hotkey polling period.
pub const HOTKEY_PERIOD_MS: u64 = 15;
/// Stored frames are at most this wide.
pub const MAX_STORE_WIDTH: u32 = 1920;
pub const JPEG_QUALITY: u8 = 82;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Screen,
    Region { x: i32, y: i32, w: i32, h: i32 },
    Window(isize),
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

pub use sys::{exclude_from_capture, list_windows};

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

fn target_rect(t: Target) -> Option<(i32, i32, i32, i32)> {
    match t {
        Target::Screen => Some(sys::screen_rect()),
        Target::Region { x, y, w, h } => Some((x, y, w, h)),
        Target::Window(h) => sys::window_rect(h),
    }
}

struct Clock {
    started: Instant,
    paused_total: Duration,
    paused_at: Option<Instant>,
}

impl Clock {
    fn now_ms(&self) -> f64 {
        let end = self.paused_at.unwrap_or_else(Instant::now);
        (end.duration_since(self.started).saturating_sub(self.paused_total)).as_secs_f64() * 1000.0
    }
}

#[derive(Default)]
struct RecData {
    frames: Vec<FrameRef>,
    images: Vec<Vec<u8>>,
    mouse: Vec<MouseSample>,
    clicks: Vec<Click>,
    rect: (i32, i32, i32, i32),
}

pub struct Recorder {
    stop: Arc<AtomicBool>,
    clock: Arc<Mutex<Clock>>,
    data: Arc<Mutex<RecData>>,
    pub hotkey_stop: Arc<AtomicBool>,
    pub hotkey_pause: Arc<AtomicBool>,
    hook_thread: Arc<AtomicU32>,
    threads: Vec<std::thread::JoinHandle<()>>,
    store_w: u32,
    store_h: u32,
    rec_w: u32,
    rec_h: u32,
}

impl Recorder {
    pub fn start(target: Target) -> Option<Recorder> {
        let (_, _, w0, h0) = target_rect(target)?;
        let rec_w = (w0.max(16) as u32) & !1;
        let rec_h = (h0.max(16) as u32) & !1;
        let k = (MAX_STORE_WIDTH as f32 / rec_w as f32).min(1.0);
        let store_w = ((rec_w as f32 * k) as u32).max(16) & !1;
        let store_h = ((rec_h as f32 * k) as u32).max(16) & !1;

        let stop = Arc::new(AtomicBool::new(false));
        let clock = Arc::new(Mutex::new(Clock {
            started: Instant::now(),
            paused_total: Duration::ZERO,
            paused_at: None,
        }));
        let data = Arc::new(Mutex::new(RecData {
            rect: (0, 0, w0, h0),
            ..Default::default()
        }));
        let hotkey_stop = Arc::new(AtomicBool::new(false));
        let hotkey_pause = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();

        // Encoders
        let (tx, rx) = mpsc::sync_channel::<(usize, Vec<u8>)>(6);
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..3 {
            let rx = rx.clone();
            let data = data.clone();
            threads.push(std::thread::spawn(move || loop {
                let msg = { rx.lock().ok().and_then(|r| r.recv().ok()) };
                let Some((idx, rgb)) = msg else { break };
                let mut buf = Vec::new();
                let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, JPEG_QUALITY);
                if enc
                    .encode(&rgb, store_w, store_h, image::ExtendedColorType::Rgb8)
                    .is_ok()
                {
                    if let Ok(mut d) = data.lock() {
                        if d.images.len() <= idx {
                            d.images.resize(idx + 1, Vec::new());
                        }
                        d.images[idx] = buf;
                    }
                }
            }));
        }

        // Frame grabber
        {
            let stop = stop.clone();
            let clock = clock.clone();
            let data = data.clone();
            threads.push(std::thread::spawn(move || {
                let period = Duration::from_secs_f64(1.0 / CAPTURE_FPS as f64);
                let mut next_index = 0usize;
                let mut last_sig: Option<u64> = None;
                let mut next = Instant::now();
                while !stop.load(Ordering::Relaxed) {
                    let paused = clock.lock().map(|c| c.paused_at.is_some()).unwrap_or(false);
                    if !paused {
                        if let Some(r) = target_rect(target) {
                            if let Ok(mut d) = data.lock() {
                                d.rect = r;
                            }
                            let t = clock.lock().map(|c| c.now_ms()).unwrap_or(0.0);
                            if let Some(rgb) = sys::grab(r.0, r.1, r.2, r.3, store_w as i32, store_h as i32) {
                                let sig = signature(&rgb);
                                let image = if last_sig == Some(sig) && next_index > 0 {
                                    next_index - 1
                                } else {
                                    let idx = next_index;
                                    next_index += 1;
                                    if tx.send((idx, rgb)).is_err() {
                                        break;
                                    }
                                    idx
                                };
                                last_sig = Some(sig);
                                if let Ok(mut d) = data.lock() {
                                    d.frames.push(FrameRef { t_ms: t, image });
                                }
                            }
                        }
                    }
                    // Fixed deadlines: wait for the next slot; when far behind, restart from now.
                    next += period;
                    let now = Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    } else if now - next > period * CATCH_UP_FRAMES {
                        next = now;
                    }
                }
                drop(tx);
            }));
        }

        // Mouse: event-driven low-level hook.
        // Every event is kept with its kind; button-down events become clicks.
        let hook_thread = Arc::new(AtomicU32::new(0));
        {
            let clock = clock.clone();
            let data = data.clone();
            let tid = hook_thread.clone();
            // First sample at the starting cursor position.
            let (cx0, cy0) = sys::cursor();
            if let Ok(mut d) = data.lock() {
                let (rx, ry, rw, rh) = d.rect;
                let x = (cx0 - rx) as f32 / rw.max(1) as f32;
                let y = (cy0 - ry) as f32 / rh.max(1) as f32;
                d.mouse.push(MouseSample {
                    t_ms: 0.0,
                    x: x.clamp(-0.05, 1.05),
                    y: y.clamp(-0.05, 1.05),
                });
            }
            threads.push(std::thread::spawn(move || {
                let sink: sys::MouseSink = Box::new(move |kind, cx, cy| {
                    let (paused, t) = clock
                        .lock()
                        .map(|c| (c.paused_at.is_some(), c.now_ms()))
                        .unwrap_or((true, 0.0));
                    if paused {
                        return;
                    }
                    if let Ok(mut d) = data.lock() {
                        let (rx, ry, rw, rh) = d.rect;
                        let x = ((cx - rx) as f32 / rw.max(1) as f32).clamp(-0.05, 1.05);
                        let y = ((cy - ry) as f32 / rh.max(1) as f32).clamp(-0.05, 1.05);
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

        Some(Recorder {
            stop,
            clock,
            data,
            hotkey_stop,
            hotkey_pause,
            hook_thread,
            threads,
            store_w,
            store_h,
            rec_w,
            rec_h,
        })
    }

    pub fn elapsed_ms(&self) -> f64 {
        self.clock.lock().map(|c| c.now_ms()).unwrap_or(0.0)
    }

    pub fn is_paused(&self) -> bool {
        self.clock.lock().map(|c| c.paused_at.is_some()).unwrap_or(false)
    }

    pub fn set_paused(&self, pause: bool) {
        if let Ok(mut c) = self.clock.lock() {
            match (pause, c.paused_at) {
                (true, None) => c.paused_at = Some(Instant::now()),
                (false, Some(at)) => {
                    c.paused_total += at.elapsed();
                    c.paused_at = None;
                }
                _ => {}
            }
        }
    }

    pub fn finish(mut self, name: String) -> Project {
        self.stop.store(true, Ordering::Relaxed);
        // End the hook's message loop; retry until its thread has a queue and exits.
        for _ in 0..200 {
            let id = self.hook_thread.load(Ordering::SeqCst);
            sys::stop_hook_thread(id);
            if self.threads.iter().all(|t| t.is_finished()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
        let d = std::mem::take(&mut *self.data.lock().unwrap_or_else(|e| e.into_inner()));
        let _ = (self.store_w, self.store_h);
        let mut p = Project {
            name,
            width: self.rec_w,
            height: self.rec_h,
            frames: d.frames,
            mouse: d.mouse,
            clicks: d.clicks,
            zooms: Vec::new(),
            trim_start: 0.0,
            trim_end: 0.0,
            settings: Settings::default(),
            images: d.images,
            folder: None,
        };
        // Drop frames whose picture failed to encode.
        let images = &p.images;
        p.frames
            .retain(|f| images.get(f.image).map(|b| !b.is_empty()).unwrap_or(false));
        let dur = p.duration();
        p.trim_end = dur;
        p.zooms = openloom_core::project::auto_zooms(&p.clicks, dur, 2.0);
        p
    }
}

fn signature(rgb: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let step = (rgb.len() / 40_000).max(1);
    let mut i = 0;
    while i < rgb.len() {
        h ^= rgb[i] as u64;
        h = h.wrapping_mul(0x1000_0000_01b3);
        i += step;
    }
    h ^ rgb.len() as u64
}
