//! Renders the edited recording to MP4 (hardware encoder) or GIF, on a worker thread.

use crate::pictures;
use openloom_compositor::Compositor;
use openloom_core::cuts::source_at;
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

#[derive(Clone, PartialEq)]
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

/// A file name for the finished video. The name can come from someone else's project, so it must
/// not lead to another folder.
pub fn file_name(name: &str, format: Format) -> String {
    let clean = name.replace(|c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c), "-");
    let name = match clean.trim() {
        "" => "video",
        name => name,
    };
    let ending = match format {
        Format::Mp4 => "mp4",
        Format::Gif => "gif",
    };
    format!("{name}.{ending}")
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

/// The project's music, unless muted.
pub fn music_input(p: &Project) -> Option<openloom_media::AudioInput> {
    let music = p.music.as_ref().filter(|m| !m.muted)?;
    Some(openloom_media::AudioInput {
        path: p.music_path()?,
        start_ms: 0.0,
        gain: music.gain,
    })
}

/// Compose the project's music for the finished video's length, unless it already fits.
pub fn fit_music(p: &Project) -> Result<(), String> {
    const CLOSE_ENOUGH_MS: f64 = 20.0;
    let (Some(input), Some(music)) = (music_input(p), &p.music) else {
        return Ok(());
    };
    let Some(mood) = openloom_music::Mood::named(&music.mood) else {
        return Ok(());
    };
    let path = input.path.clone();
    let length = openloom_media::AudioMix::load(&[input]).map_or(0.0, |m| m.duration_ms());
    if (length - p.output_ms()).abs() < CLOSE_ENOUGH_MS {
        return Ok(());
    }
    openloom_music::compose(&path, mood, p.output_ms() / 1000.0, music.seed)
        .map_err(|e| format!("Could not write the music: {e}"))
}

/// The sound to export; `None` when there is none.
fn soundtrack(p: &Project) -> Result<Option<openloom_media::Soundtrack>, String> {
    let (inputs, music) = (audio_inputs(p), music_input(p));
    if inputs.is_empty() && music.is_none() {
        return Ok(None);
    }
    openloom_media::Soundtrack::load(&inputs, music)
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
    mix: Option<openloom_media::Soundtrack>,
    sound: Vec<f32>,
    fps: u32,
    kept: Vec<(f64, f64)>,
}

impl Mp4 {
    fn create(p: &Project, o: &Options, (w, h): (u32, u32), fps: u32) -> Result<Mp4, String> {
        let bitrate = openloom_media::writer_bitrate(w, h, fps);
        let mix = soundtrack(p)?;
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
            kept: p.kept(),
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
        let at = sound_until(i) as f64 * 1000.0 / rate as f64;
        mix.render(source_at(&self.kept, at), at, &mut self.sound);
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
    if o.format == Format::Mp4 {
        fit_music(p)?;
    }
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

fn compositor(p: &Project) -> Result<Compositor, String> {
    let mut gpu = Compositor::headless().map_err(|e| e.to_string())?;
    if let Some(picture) = pictures::load_backdrop(p, gpu.max_side()) {
        let picture = picture?;
        gpu.set_backdrop(picture.width(), picture.height(), &picture);
    }
    Ok(gpu)
}

/// The recording's pictures at `times`, decoded ahead.
fn frames_at(p: &Project, times: &Arc<[f64]>) -> pictures::Stream {
    let times = times.clone();
    pictures::Stream::new(Arc::new(p.clone()), (0..times.len()).map(move |i| times[i]))
}

/// The edited video's pictures at `times` on the recording clock, `height` pixels high.
pub fn stills(p: &Project, times: &[f64], height: u32) -> Result<Vec<image::RgbImage>, String> {
    let motion = openloom_core::motion::compute(p);
    let (w, h) = openloom_compositor::canvas_size(p, height);
    let mut gpu = compositor(p)?;
    let mut frames = frames_at(p, &times.into());
    let mut out = Vec::new();
    for &t in times {
        frames.next()?.apply(&mut gpu);
        gpu.submit(p, &motion, t, (w, h));
        let read = gpu.receive(|bgra, stride| {
            image::RgbImage::from_fn(w, h, |x, y| {
                let at = y as usize * stride + x as usize * 4;
                image::Rgb([bgra[at + 2], bgra[at + 1], bgra[at]])
            })
        });
        out.push(read.ok_or("nothing was drawn")?.map_err(|e| e.to_string())?);
    }
    Ok(out)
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
    let total = ((p.output_ms() / 1000.0) * fps as f64).ceil().max(1.0) as usize;
    if let Ok(mut s) = st.lock() {
        s.total = total;
    }
    let mut gpu = compositor(p)?;
    let kept = p.kept();
    let times: Arc<[f64]> = (0..total)
        .map(|i| source_at(&kept, i as f64 * 1000.0 / fps as f64))
        .collect();
    let mut frames = frames_at(p, &times);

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
    for &t in times.iter() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Export cancelled".into());
        }
        frames.next()?.apply(&mut gpu);
        gpu.submit(p, &motion, t, size);
        if gpu.is_full() {
            write_next(&mut gpu)?;
        }
    }
    while write_next(&mut gpu)? {}
    sink.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use openloom_core::project::{CameraBackground, CameraLayout, VideoClip};
    use openloom_media::{VideoReader, VideoWriter, WriterOptions};
    use std::path::Path;
    use std::time::Duration;

    const RED: [u8; 4] = [220, 30, 30, 255];
    const GREEN: [u8; 4] = [30, 200, 40, 255];

    fn write_clip(folder: &Path, file: &str, (w, h): (u32, u32), colour: [u8; 4]) -> VideoClip {
        let mut out = VideoWriter::create(&folder.join(file), WriterOptions::new(w, h, 30)).unwrap();
        let picture = colour.repeat((w * h) as usize);
        for i in 0..15 {
            out.push_rgba(&picture, i as f64 * 1000.0 / 30.0).unwrap();
        }
        out.finish().unwrap();
        VideoClip {
            file: file.into(),
            start_ms: 0.0,
            end_ms: 500.0,
        }
    }

    /// Half a second of a red screen with an empty green room in the middle of it.
    fn project(folder: &Path) -> Project {
        let mut p = Project::empty("export", 640, 360);
        p.folder = Some(folder.to_path_buf());
        p.screen = vec![write_clip(folder, "screen.mp4", (640, 360), RED)];
        p.camera = Some(write_clip(folder, "camera.mp4", (320, 180), GREEN));
        p.trim_end = 500.0;
        let c = &mut p.settings.camera;
        (c.x, c.y, c.size) = (0.5, 0.5, 0.4);
        p
    }

    /// Export and return the colour in the middle of the last frame, and the frame count.
    fn middle_of_export(p: &Project, fps: u32) -> ([u8; 3], usize) {
        let path = p.folder.clone().unwrap().join("out.mp4");
        let job = start(
            p.clone(),
            Options {
                format: Format::Mp4,
                resolution: RESOLUTIONS.iter().position(|r| r.1 == Some(720)).unwrap(),
                fps,
                quality: Quality::Medium,
                path: path.clone(),
            },
        );
        while job.status.lock().unwrap().result.is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        job.status.lock().unwrap().result.clone().unwrap().unwrap();
        let mut reader = VideoReader::open(&path).unwrap();
        let (mut last, mut count) = (None, 0);
        while let Some(f) = reader.next_frame().unwrap() {
            last = Some(f);
            count += 1;
        }
        let f = last.unwrap();
        let at = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
        ([f.rgba[at], f.rgba[at + 1], f.rgba[at + 2]], count)
    }

    fn is(got: [u8; 3], want: [u8; 4]) -> bool {
        got.iter().zip(want).all(|(a, b)| a.abs_diff(b) < 25)
    }

    #[test]
    fn a_video_name_cannot_lead_to_another_folder() {
        let name = |n| file_name(n, Format::Mp4);
        assert_eq!(name(" Weekly update "), "Weekly update.mp4");
        assert_eq!(name(r"..\..\Startup\run"), "..-..-Startup-run.mp4");
        assert_eq!(name(r"C:\notes"), "C--notes.mp4");
        assert_eq!(name("Demo: part 1/2"), "Demo- part 1-2.mp4");
        assert_eq!(file_name("  ", Format::Gif), "video.gif");
    }

    #[test]
    fn the_camera_is_in_the_exported_video() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = project(dir.path());
        let (colour, frames) = middle_of_export(&p, 120);
        assert!(is(colour, GREEN), "{colour:?}");
        assert_eq!(frames, 60, "half a second at 120 fps");

        p.settings.camera.layout = CameraLayout::Hidden;
        let (colour, _) = middle_of_export(&p, 30);
        assert!(is(colour, RED), "{colour:?}");
    }

    #[test]
    fn cutting_out_the_room_leaves_the_recording_visible_behind() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = project(dir.path());
        p.settings.camera.background = CameraBackground::Remove;
        let (colour, _) = middle_of_export(&p, 30);
        assert!(is(colour, RED), "{colour:?}");
    }

    /// A second of silence or tone in a WAV file, 48 kHz mono.
    fn write_sound(path: &Path, seconds: f64, at: impl Fn(f64) -> f32) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..(seconds * 48_000.0) as usize {
            w.write_sample((at(i as f64 / 48_000.0) * 32_000.0) as i16).unwrap();
        }
        w.finalize().unwrap();
    }

    #[test]
    fn cut_time_is_missing_from_the_exported_video() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = project(dir.path());
        p.cuts = vec![openloom_core::cuts::Cut {
            start_ms: 100.0,
            end_ms: 300.0,
        }];
        let (_, frames) = middle_of_export(&p, 30);
        assert_eq!(frames, 9, "300 ms at 30 fps");
    }

    #[test]
    fn music_reaches_the_exported_video() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = project(dir.path());
        write_sound(&dir.path().join("music.wav"), 0.5, |t| {
            (t * 440.0 * std::f64::consts::TAU).sin() as f32 * 0.5
        });
        p.music = Some(openloom_core::project::Music {
            file: "music.wav".into(),
            mood: "calm".into(),
            seed: 1,
            gain: 1.0,
            muted: false,
        });
        middle_of_export(&p, 30);
        let bytes = std::fs::read(dir.path().join("out.mp4")).unwrap();
        assert!(bytes.windows(4).any(|w| w == b"mp4a"), "no sound track");
    }

    #[test]
    fn music_is_composed_again_when_the_length_changed() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = project(dir.path());
        let path = dir.path().join("music.wav");
        openloom_music::compose(&path, openloom_music::Mood::Calm, 9.0, 1).unwrap();
        p.music = Some(openloom_core::project::Music {
            file: "music.wav".into(),
            mood: "calm".into(),
            seed: 1,
            gain: 1.0,
            muted: false,
        });
        middle_of_export(&p, 30);
        assert_eq!(
            hound::WavReader::open(&path).unwrap().duration(),
            24_000,
            "half a second"
        );
    }

    #[test]
    fn a_missing_video_is_reported_and_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = project(dir.path());
        p.screen[0].file = "gone.mp4".into();
        let path = dir.path().join("out.mp4");
        let options = Options {
            format: Format::Mp4,
            resolution: 0,
            fps: 30,
            quality: Quality::Medium,
            path: path.clone(),
        };
        let result = run(&p, &options, &Mutex::new(Status::default()), &AtomicBool::new(false));
        assert!(result.unwrap_err().contains("could not be read"));
        assert!(!path.exists());
    }
}
