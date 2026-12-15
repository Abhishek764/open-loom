//! Records the real webcam. Run with `-- --ignored`.

use openloom_capture::camera::CameraFeed;
use openloom_capture::ClockHandle;
use std::time::Duration;

#[test]
#[ignore = "needs a camera"]
fn camera_records_on_the_clock_and_keeps_previewing() {
    let cam = openloom_media::camera::cameras().into_iter().next().expect("no camera");
    let feed = CameraFeed::open(&cam.id).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    assert!(feed.latest().is_some(), "no preview frame");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("camera.mp4");
    let clock = ClockHandle::start();
    feed.start_recording(&path, clock.clone()).unwrap();
    std::thread::sleep(Duration::from_millis(2000));
    let stopped_at = clock.now_ms();
    let track = feed.stop_recording().unwrap();
    assert!(feed.latest().is_some(), "preview stopped with the recording");

    // Webcams drop to ~15 fps in low light; demand at least 10 fps.
    assert!(track.frames >= 20, "{track:?}");
    assert!(
        (track.end_ms - stopped_at).abs() < 150.0,
        "{track:?} stopped at {stopped_at}"
    );
    let r = openloom_media::VideoReader::open(&path).unwrap();
    assert_eq!(r.size(), (track.width, track.height));
    let span = track.end_ms - track.start_ms;
    assert!(
        (r.duration_ms() - span).abs() < 150.0,
        "file {} ms, track {span} ms",
        r.duration_ms()
    );
}
