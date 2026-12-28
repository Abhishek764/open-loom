//! Renders the edited recording to MP4 (hardware encoder) or GIF, on a worker thread.

use crate::pictures;
use openloom_compositor::Compositor;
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
pub const FPS: &[u32] = &[24, 30, 60, 120];
/// GIF players ignore anything faster.
pub const GIF_MAX_FPS: u32 = 30;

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
    let (w, h) = openloom_compositor::canvas_size(p, h);
    // Video encoders need even sizes.
    (w.max(2) & !1, h.max(2) & !1)
}

/// The project's audible tracks.
pub fn audio_inputs(p: &Project) -> Vec<openloom_media::AudioInput> {
    p.audio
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
        .collect()
}

/// The sound to export; `None` when there is none.
fn audio_mix(p: &Project) -> Result<Option<openloom_media::AudioMix>, String> {
    let inputs = audio_inputs(p);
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

/// Takes finished frames, in order: BGRA pixels, top row first, and the bytes per row.
trait Sink {
    fn frame(&mut self, index: usize, bgra: &[u8], stride: usize) -> Result<(), String>;
    fn finish(self: Box<Self>) -> Result<(), String>;
}

struct Mp4 {
    writer: openloom_media::VideoWriter,
    mix: Option<openloom_media::AudioMix>,
    sound: Vec<f32>,
    fps: u32,
    from_ms: f64,
}

impl Mp4 {
    fn create(p: &Project, o: &Options, (w, h): (u32, u32), fps: u32) -> Result<Mp4, String> {
        let bitrate = openloom_media::writer_bitrate(w, h, fps);
        let mix = audio_mix(p)?;
        let mut opts = openloom_media::WriterOptions::new(w, h, fps);
        opts.bitrate = Some(match o.quality {
            Quality::High => bitrate * 3 / 2,
            Quality::Medium => bitrate,
            Quality::Low => bitrate / 2,
        });
        opts.audio = mix.is_some();
        Ok(Mp4 {
            writer: openloom_media::VideoWriter::create(&o.path, opts).map_err(|e| e.to_string())?,
            mix,
            sound: Vec::new(),
            fps,
            from_ms: p.trim_start,
        })
    }
}

impl Sink for Mp4 {
    fn frame(&mut self, i: usize, bgra: &[u8], stride: usize) -> Result<(), String> {
        self.writer
            .push_bgra(bgra, stride, i as f64 * 1000.0 / self.fps as f64)
            .map_err(|e| format!("Encoder stopped: {e}"))?;
        let Some(mix) = self.mix.as_mut() else { return Ok(()) };
        // Whole-number steps keep sound and picture from drifting apart.
        let rate = openloom_media::MIX_RATE as u64;
        let sound_until = |i: usize| (i as u64 * rate) / self.fps as u64;
        let n = (sound_until(i + 1) - sound_until(i)) as usize;
        self.sound.resize(n * 2, 0.0);
        mix.render(
            self.from_ms + sound_until(i) as f64 * 1000.0 / rate as f64,
            &mut self.sound,
        );
        self.writer
            .push_audio(&self.sound)
            .map_err(|e| format!("Sound encoder stopped: {e}"))
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        self.writer
            .finish()
            .map_err(|e| format!("Could not finish the video: {e}"))
    }
}

struct Gif {
    encoder: image::codecs::gif::GifEncoder<std::io::BufWriter<std::fs::File>>,
    size: (u32, u32),
    fps: u32,
}

impl Gif {
    fn create(o: &Options, size: (u32, u32), fps: u32) -> Result<Gif, String> {
        use image::codecs::gif::{GifEncoder, Repeat};
        let file = std::fs::File::create(&o.path).map_err(|e| format!("Cannot write file: {e}"))?;
        let speed = match o.quality {
            Quality::High => 10,
            Quality::Medium => 20,
            Quality::Low => 30,
        };
        let mut encoder = GifEncoder::new_with_speed(std::io::BufWriter::new(file), speed);
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(|e| format!("GIF error: {e}"))?;
        Ok(Gif { encoder, size, fps })
    }
}

impl Sink for Gif {
    fn frame(&mut self, _: usize, bgra: &[u8], stride: usize) -> Result<(), String> {
        let (w, h) = self.size;
        let rgba = bgra
            .chunks(stride)
            .flat_map(|row| row[..w as usize * 4].as_chunks::<4>().0)
            .flat_map(|p| [p[2], p[1], p[0], 255])
            .collect();
        let img = image::RgbaImage::from_raw(w, h, rgba).ok_or("bad frame")?;
        let delay = image::Delay::from_numer_denom_ms(1000, self.fps);
        self.encoder
            .encode_frame(image::Frame::from_parts(img, 0, 0, delay))
            .map_err(|e| format!("GIF error: {e}"))
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        Ok(())
    }
}

/// Frame rate the file will have.
pub fn output_fps(o: &Options) -> u32 {
    match o.format {
        Format::Mp4 => o.fps.max(1),
        Format::Gif => o.fps.clamp(1, GIF_MAX_FPS),
    }
}

fn run(p: &Project, o: &Options, st: &Mutex<Status>, cancel: &AtomicBool) -> Result<PathBuf, String> {
    let size = output_size(p, o);
    let fps = output_fps(o);
    let sink: Box<dyn Sink> = match o.format {
        Format::Mp4 => Box::new(Mp4::create(p, o, size, fps)?),
        Format::Gif => Box::new(Gif::create(o, size, fps)?),
    };
    let done = draw_all(p, size, fps, sink, st, cancel);
    if done.is_err() {
        // Don't leave half a video behind.
        let _ = std::fs::remove_file(&o.path);
    }
    done.map(|()| o.path.clone())
}

fn draw_all(
    p: &Project,
    size: (u32, u32),
    fps: u32,
    mut sink: Box<dyn Sink>,
    st: &Mutex<Status>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let motion = openloom_core::motion::compute(p);
    let span = (p.trim_end - p.trim_start).max(1.0);
    let total = ((span / 1000.0) * fps as f64).ceil().max(1.0) as usize;
    if let Ok(mut s) = st.lock() {
        s.total = total;
    }
    let mut gpu = Compositor::headless().map_err(|e| e.to_string())?;
    if let Some(picture) = pictures::load_backdrop(p, gpu.max_side()) {
        let picture = picture?;
        gpu.set_backdrop(picture.width(), picture.height(), &picture);
    }
    let start = p.trim_start;
    let time = move |i: usize| start + i as f64 * 1000.0 / fps as f64;
    let frames = pictures::Stream::new(Arc::new(p.clone()), (0..total).map(time));

    let mut written = 0;
    let mut write_next = |gpu: &mut Compositor| -> Result<bool, String> {
        let Some(sent) = gpu.receive(|px, stride| sink.frame(written, px, stride)) else {
            return Ok(false);
        };
        sent.map_err(|e| e.to_string())??;
        written += 1;
        if let Ok(mut s) = st.lock() {
            s.done = written;
        }
        Ok(true)
    };
    for i in 0..total {
        if cancel.load(Ordering::Relaxed) {
            return Err("Export cancelled".into());
        }
        frames.next()?.apply(&mut gpu);
        gpu.submit(p, &motion, time(i), size);
        if gpu.is_full() {
            write_next(&mut gpu)?;
        }
    }
    while write_next(&mut gpu)? {}
    sink.finish()
}
