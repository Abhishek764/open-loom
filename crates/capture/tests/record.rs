//! These tests record the real desktop, so they need an interactive Windows session.
//! Run with `cargo test -p openloom-capture -- --ignored --test-threads=1`.

use openloom_capture::{RecordOptions, ScreenRecording, Source};
use std::time::{Duration, Instant};
use windows_capture::monitor::Monitor;

/// Moves the mouse in a circle so the screen keeps changing while the cursor is captured.
fn wiggle_mouse_for(d: Duration) {
    let t0 = Instant::now();
    while t0.elapsed() < d {
        let a = t0.elapsed().as_secs_f64() * 6.0;
        let (x, y) = (400.0 + 150.0 * a.cos(), 400.0 + 150.0 * a.sin());
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SetCursorPos(x as i32, y as i32) };
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn probe(path: &std::path::Path) -> (u32, u32, u32) {
    let f = std::fs::File::open(path).unwrap();
    let size = f.metadata().unwrap().len();
    let r = mp4::Mp4Reader::read_header(std::io::BufReader::new(f), size).unwrap();
    let track = r
        .tracks()
        .values()
        .find(|t| t.track_type().ok() == Some(mp4::TrackType::Video))
        .unwrap();
    (track.width() as u32, track.height() as u32, track.sample_count())
}

fn options(dir: &std::path::Path) -> RecordOptions {
    let mut o = RecordOptions::new(Source::Primary, dir);
    o.include_cursor = true;
    o
}

#[test]
#[ignore = "needs an interactive desktop"]
fn records_the_primary_monitor_to_a_playable_mp4() {
    let dir = tempfile::tempdir().unwrap();
    let rec = ScreenRecording::start(options(dir.path())).unwrap();
    wiggle_mouse_for(Duration::from_secs(2));
    let result = rec.stop().unwrap();

    let m = Monitor::primary().unwrap();
    let (width, height) = (m.width().unwrap(), m.height().unwrap());
    assert_eq!((result.width, result.height), (width & !1, height & !1));
    assert_eq!(result.segments.len(), 1);
    let (w, h, samples) = probe(&result.segments[0].path);
    assert_eq!((w, h), (result.width, result.height));
    // The encoder writes constant frame rate, repeating frames while the screen is still.
    let expected = result.segments[0].end_ms / 1000.0 * 60.0;
    assert!(
        (samples as f64 - expected).abs() <= 4.0,
        "{samples} frames in file, expected ~{expected:.0}"
    );
    assert!(result.frames >= 40, "only {} frames in 2 s of motion", result.frames);
    assert!(
        (result.duration_ms - 2000.0).abs() < 300.0,
        "duration {}",
        result.duration_ms
    );
}

#[test]
#[ignore = "needs an interactive desktop"]
fn pause_splits_the_recording_and_is_left_out_of_the_duration() {
    let dir = tempfile::tempdir().unwrap();
    let rec = ScreenRecording::start(options(dir.path())).unwrap();
    wiggle_mouse_for(Duration::from_millis(1000));
    rec.pause().unwrap();
    wiggle_mouse_for(Duration::from_millis(1000));
    rec.resume();
    wiggle_mouse_for(Duration::from_millis(1000));
    let result = rec.stop().unwrap();

    assert_eq!(result.segments.len(), 2);
    assert!(
        (result.duration_ms - 2000.0).abs() < 300.0,
        "duration {}",
        result.duration_ms
    );
    let first = &result.segments[0];
    let second = &result.segments[1];
    assert!(second.start_ms >= first.end_ms);
    for s in &result.segments {
        let (_, _, samples) = probe(&s.path);
        let expected = (s.end_ms - s.start_ms) / 1000.0 * 60.0;
        assert!(
            (samples as f64 - expected).abs() <= 4.0,
            "{samples} frames in {}, expected ~{expected:.0}",
            s.path.display()
        );
    }
}
