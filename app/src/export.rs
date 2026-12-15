//! Renders the edited recording to MP4 (through ffmpeg) or GIF, on a worker thread.

use crate::render;
use openloom_core::project::Project;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Mp4,
    Gif,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    High,
    Medium,
    Low,
}

/// Output heights offered; None keeps the recording's own size.
pub const RESOLUTIONS: &[(&str, Option<u32>)] = &[
    ("360P", Some(360)),
    ("480P", Some(480)),
    ("640P", Some(640)),
    ("720P", Some(720)),
    ("1080P", Some(1080)),
    ("2K", Some(1440)),
    ("4K", Some(2160)),
    ("Original", None),
];
/// Frame rates offered.
pub const FPS: &[u32] = &[24, 30, 60];

#[derive(Clone)]
pub struct Options {
    pub format: Format,
    pub resolution: usize,
    pub fps: u32,
    pub quality: Quality,
    pub path: PathBuf,
}

#[derive(Default)]
pub struct Status {
    pub done: usize,
    pub total: usize,
    pub result: Option<Result<PathBuf, String>>,
}

pub struct Job {
    pub status: Arc<Mutex<Status>>,
    pub cancel: Arc<AtomicBool>,
}

pub fn find_ffmpeg() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = vec![PathBuf::from("ffmpeg")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("ffmpeg.exe"));
        }
    }
    candidates.push(PathBuf::from(r"C:\Program Files\ffmpeg\bin\ffmpeg.exe"));
    candidates.into_iter().find(|c| {
        let mut cmd = Command::new(c);
        cmd.arg("-version").stdout(Stdio::null()).stderr(Stdio::null());
        hide_console(&mut cmd);
        cmd.status().map(|s| s.success()).unwrap_or(false)
    })
}

fn hide_console(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let _ = cmd;
}

pub fn output_size(p: &Project, o: &Options) -> (u32, u32) {
    let h = RESOLUTIONS[o.resolution.min(RESOLUTIONS.len() - 1)]
        .1
        .unwrap_or(p.height);
    let h = if o.format == Format::Gif { h.min(720) } else { h };
    render::canvas_size(p, h)
}

pub fn start(project: Project, o: Options) -> Job {
    let status = Arc::new(Mutex::new(Status::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let (st, cc) = (status.clone(), cancel.clone());
    std::thread::spawn(move || {
        let r = run(&project, &o, &st, &cc);
        if let Ok(mut s) = st.lock() {
            s.result = Some(r);
        }
    });
    Job { status, cancel }
}

fn run(p: &Project, o: &Options, st: &Mutex<Status>, cancel: &AtomicBool) -> Result<PathBuf, String> {
    let motion = openloom_core::motion::compute(p);
    let (w, h) = output_size(p, o);
    let fps = o.fps.max(1);
    let span = (p.trim_end - p.trim_start).max(1.0);
    let total = ((span / 1000.0) * fps as f64).ceil().max(1.0) as usize;
    if let Ok(mut s) = st.lock() {
        s.total = total;
    }
    let mut cache = render::FrameCache::default();
    let frame_at = |i: usize, cache: &mut render::FrameCache| {
        let t = p.trim_start + i as f64 * 1000.0 / fps as f64;
        render::render(p, &motion, cache, t, w, h).ok_or_else(|| "Could not draw a frame".to_string())
    };
    match o.format {
        Format::Mp4 => {
            let ff = find_ffmpeg()
                .ok_or("MP4 export needs ffmpeg, which was not found on this PC. Choose GIF, or install ffmpeg.")?;
            let crf = match o.quality {
                Quality::High => "18",
                Quality::Medium => "23",
                Quality::Low => "28",
            };
            let mut cmd = Command::new(ff);
            cmd.args(["-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s"])
                .arg(format!("{w}x{h}"))
                .args([
                    "-r",
                    &fps.to_string(),
                    "-i",
                    "-",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-tune",
                    "zerolatency",
                    "-crf",
                    crf,
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ])
                .arg(&o.path)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            hide_console(&mut cmd);
            let mut child = cmd.spawn().map_err(|e| format!("Could not start ffmpeg: {e}"))?;
            {
                let stdin = child.stdin.as_mut().ok_or("ffmpeg input closed")?;
                for i in 0..total {
                    if cancel.load(Ordering::Relaxed) {
                        let _ = child.kill();
                        return Err("Export cancelled".into());
                    }
                    let pix = frame_at(i, &mut cache)?;
                    stdin
                        .write_all(pix.data())
                        .map_err(|e| format!("ffmpeg stopped: {e}"))?;
                    if let Ok(mut s) = st.lock() {
                        s.done = i + 1;
                    }
                }
            }
            drop(child.stdin.take());
            let ok = child.wait().map(|s| s.success()).unwrap_or(false);
            if !ok {
                return Err("ffmpeg could not finish the video".into());
            }
        }
        Format::Gif => {
            use image::codecs::gif::{GifEncoder, Repeat};
            let file = std::fs::File::create(&o.path).map_err(|e| format!("Cannot write file: {e}"))?;
            let speed = match o.quality {
                Quality::High => 10,
                Quality::Medium => 20,
                Quality::Low => 30,
            };
            let mut enc = GifEncoder::new_with_speed(std::io::BufWriter::new(file), speed);
            let _ = enc.set_repeat(Repeat::Infinite);
            for i in 0..total {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Export cancelled".into());
                }
                let pix = frame_at(i, &mut cache)?;
                let img = image::RgbaImage::from_raw(w, h, pix.data().to_vec()).ok_or("bad frame")?;
                let frame = image::Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(1000, fps));
                enc.encode_frame(frame).map_err(|e| format!("GIF error: {e}"))?;
                if let Ok(mut s) = st.lock() {
                    s.done = i + 1;
                }
            }
        }
    }
    Ok(o.path.clone())
}
