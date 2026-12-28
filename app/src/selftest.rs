//! Developer checks run from the command line, without a window.

use crate::capture::{RecordSettings, Recorder, Target};
use crate::editor::Editor;
use crate::{export, sample};
use openloom_capture::camera::CameraFeed;
use openloom_core::project::{CameraBackground, Project};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Plays the open project once and reports how evenly the preview was drawn.
#[derive(Default)]
pub struct PlayCheck {
    warm_up: u32,
    last: Option<Instant>,
    gaps_ms: Vec<f64>,
}

impl PlayCheck {
    /// Call on every drawn frame; true once the project has played to its end.
    pub fn frame(&mut self, editor: &mut Editor) -> bool {
        const WARM_UP_FRAMES: u32 = 30;
        self.warm_up += 1;
        if self.warm_up < WARM_UP_FRAMES {
            return false;
        }
        if self.warm_up == WARM_UP_FRAMES {
            editor.toggle_play();
        }
        let now = Instant::now();
        if let Some(before) = self.last.replace(now) {
            self.gaps_ms.push((now - before).as_secs_f64() * 1000.0);
        }
        if editor.is_playing() {
            return false;
        }
        self.gaps_ms.sort_by(f64::total_cmp);
        let at = |share: f64| self.gaps_ms[(self.gaps_ms.len() as f64 * share) as usize];
        let average = self.gaps_ms.iter().sum::<f64>() / self.gaps_ms.len() as f64;
        println!(
            "preview: {} frames, {:.1} fps; frame gaps: middle {:.1} ms, 99th percentile {:.1} ms",
            self.gaps_ms.len(),
            1000.0 / average,
            at(0.5),
            at(0.99)
        );
        true
    }
}

/// Export and wait; prints how fast it went.
fn run_export(p: Project, o: export::Options, label: &str) -> bool {
    let t0 = Instant::now();
    let job = export::start(p, o);
    loop {
        let (total, result) = job
            .status
            .lock()
            .map(|s| (s.total, s.result.clone()))
            .unwrap_or((0, Some(Err("export thread stopped".into()))));
        let Some(r) = result else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        let secs = t0.elapsed().as_secs_f64();
        match &r {
            Ok(path) => {
                let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                println!(
                    "ok   {label}: {total} frames in {secs:.1} s = {:.0} fps, {bytes} bytes",
                    total as f64 / secs
                );
            }
            Err(e) => println!("FAIL {label}: {e}"),
        }
        return r.is_ok();
    }
}

fn options(format: export::Format, height: u32, fps: u32, dir: &Path, name: &str) -> export::Options {
    export::Options {
        format,
        resolution: export::RESOLUTIONS
            .iter()
            .position(|r| r.1 == Some(height))
            .unwrap_or(0),
        fps,
        quality: export::Quality::Medium,
        path: dir.join(name),
    }
}

/// Export a saved project at 1080p60.
pub fn export_project(folder: &Path) -> bool {
    let p = match Project::load(folder) {
        Ok(p) => p,
        Err(e) => {
            println!("FAIL open {}: {e}", folder.display());
            return false;
        }
    };
    let dir = std::env::temp_dir();
    let name = format!("open-loom-selftest-{}.mp4", std::process::id());
    let o = options(export::Format::Mp4, 1080, 60, &dir, &name);
    let ok = run_export(p, o, "project 1080p60");
    let _ = std::fs::remove_file(dir.join(name));
    ok
}

/// Export three seconds of the sample as MP4 and GIF.
pub fn export() -> bool {
    let dir = std::env::temp_dir().join("open-loom-selftest-export");
    let _ = std::fs::create_dir_all(&dir);
    let mut ok = true;
    for (format, height, fps, name) in [
        (export::Format::Mp4, 1080, 120, "t.mp4"),
        (export::Format::Gif, 360, 15, "t.gif"),
    ] {
        let mut p = sample::sample_project();
        p.trim_end = 3000.0;
        let o = options(format, height, fps, &dir, name);
        ok &= run_export(p, o, &format!("{name} {height}p{fps}"));
    }
    let _ = std::fs::remove_dir_all(&dir);
    ok
}

fn check_clip(path: &Path, span_ms: f64, fps: f64, size: (u32, u32)) -> bool {
    let mut r = match openloom_media::VideoReader::open(path) {
        Ok(r) => r,
        Err(e) => {
            println!("FAIL open {}: {e}", path.display());
            return false;
        }
    };
    let mut n = 0u32;
    while let Ok(Some(_)) = r.next_frame() {
        n += 1;
    }
    let good = (n as f64 - span_ms / 1000.0 * fps).abs() <= fps / 10.0 && r.size() == size;
    println!(
        "{} {}: {}x{} {n} frames in {span_ms:.0} ms = {:.1} fps",
        if good { "ok  " } else { "FAIL" },
        path.file_name().unwrap_or_default().to_string_lossy(),
        r.size().0,
        r.size().1,
        n as f64 / (span_ms / 1000.0)
    );
    good
}

/// Record the main display for 3 s and check the video; `camera` also records the webcam and
/// exports the result with the room blurred.
pub fn record(keep: bool, camera: bool, fps: u32) -> bool {
    let feed = match camera.then(|| openloom_media::camera::cameras().into_iter().next()) {
        Some(Some(c)) => match CameraFeed::open(&c.id) {
            Ok(f) => Some(Arc::new(f)),
            Err(e) => {
                println!("FAIL camera: {e}");
                return false;
            }
        },
        Some(None) => {
            println!("FAIL no camera");
            return false;
        }
        None => None,
    };
    let settings = RecordSettings {
        fps,
        microphone: None,
        system_audio: true,
        camera: feed,
    };
    let rec = match Recorder::start(Target::Screen, &settings, format!("selftest-{}", std::process::id())) {
        Ok(r) => r,
        Err(e) => {
            println!("FAIL start: {e}");
            return false;
        }
    };
    std::thread::sleep(Duration::from_millis(3000));
    let captured = rec.frames();
    let (mut p, warnings) = match rec.finish() {
        Ok(p) => p,
        Err(e) => {
            println!("FAIL finish: {e}");
            return false;
        }
    };
    let folder = p.folder.clone().unwrap_or_default();
    let mut ok = !p.screen.is_empty() && warnings.is_empty();
    for w in warnings {
        println!("FAIL {w}");
    }
    for (i, c) in p.screen.iter().enumerate() {
        let path = p.clip_path(i).unwrap_or_default();
        ok &= check_clip(&path, c.end_ms - c.start_ms, fps as f64, (p.width, p.height));
    }
    println!("captured {captured} new frames; mouse samples {}", p.mouse.len());
    for a in &p.audio {
        println!("audio {:?} {}: {:.0}..{:.0} ms", a.kind, a.file, a.start_ms, a.end_ms);
    }
    if let Some(c) = &p.camera {
        println!("camera {}: {:.0}..{:.0} ms", c.file, c.start_ms, c.end_ms);
    }
    if camera {
        ok &= p.camera.is_some();
        p.settings.camera.background = CameraBackground::Blur;
    }
    let o = options(export::Format::Mp4, 1080, 60, &folder, "export.mp4");
    ok &= run_export(p.clone(), o, "export 1080p60");
    if keep {
        if let Err(e) = p.save(&folder) {
            println!("FAIL save: {e}");
            return false;
        }
        println!("kept {}", folder.display());
    } else {
        let _ = std::fs::remove_dir_all(folder);
    }
    ok
}
