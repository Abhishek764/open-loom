//! Renders the edited recording to MP4 (hardware encoder) or GIF, on a worker thread.

use crate::render;
use openloom_core::project::Project;
use std::path::PathBuf;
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

pub fn output_size(p: &Project, o: &Options) -> (u32, u32) {
    let h = RESOLUTIONS[o.resolution.min(RESOLUTIONS.len() - 1)]
        .1
        .unwrap_or(p.height);
    let h = if o.format == Format::Gif { h.min(720) } else { h };
    let (w, h) = render::canvas_size(p, h);
    // Video encoders need even sizes.
    (w.max(2) & !1, h.max(2) & !1)
}

/// The project's audible tracks, ready to mix; `None` when it has no sound.
fn audio_mix(p: &Project) -> Result<Option<openloom_media::AudioMix>, String> {
    let inputs: Vec<openloom_media::AudioInput> = p
        .audio
        .iter()
        .enumerate()
        .filter(|(_, a)| !a.muted)
        .filter_map(|(i, a)| {
            Some(openloom_media::AudioInput {
                path: p.audio_path(i)?,
                start_ms: a.start_ms,
                gain: a.gain,
            })
        })
        .collect();
    if inputs.is_empty() {
        return Ok(None);
    }
    openloom_media::AudioMix::load(&inputs)
        .map(Some)
        .map_err(|e| format!("Could not read the sound: {e}"))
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
            let bitrate = openloom_media::writer_bitrate(w, h, fps);
            let bitrate = match o.quality {
                Quality::High => bitrate * 3 / 2,
                Quality::Medium => bitrate,
                Quality::Low => bitrate / 2,
            };
            let mut mix = audio_mix(p)?;
            let mut opts = openloom_media::WriterOptions::new(w, h, fps);
            opts.bitrate = Some(bitrate);
            opts.audio = mix.is_some();
            let mut writer = openloom_media::VideoWriter::create(&o.path, opts).map_err(|e| e.to_string())?;
            let mut sound = Vec::new();
            // Sample frames sent so far; whole-number steps keep sound and picture from drifting.
            let rate = openloom_media::MIX_RATE as u64;
            let frames_until = |i: usize| (i as u64 * rate) / fps as u64;
            for i in 0..total {
                if cancel.load(Ordering::Relaxed) {
                    drop(writer);
                    let _ = std::fs::remove_file(&o.path);
                    return Err("Export cancelled".into());
                }
                let pix = frame_at(i, &mut cache)?;
                writer
                    .push_rgba(pix.data(), i as f64 * 1000.0 / fps as f64)
                    .map_err(|e| format!("Encoder stopped: {e}"))?;
                if let Some(mix) = mix.as_mut() {
                    let n = (frames_until(i + 1) - frames_until(i)) as usize;
                    sound.resize(n * 2, 0.0);
                    let from = p.trim_start + frames_until(i) as f64 * 1000.0 / rate as f64;
                    mix.render(from, &mut sound);
                    writer
                        .push_audio(&sound)
                        .map_err(|e| format!("Sound encoder stopped: {e}"))?;
                }
                if let Ok(mut s) = st.lock() {
                    s.done = i + 1;
                }
            }
            writer
                .finish()
                .map_err(|e| format!("Could not finish the video: {e}"))?;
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
