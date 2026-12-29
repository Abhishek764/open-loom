//! Plays through the real speakers. Run with `-- --ignored`.

use openloom_capture::playback::Playback;
use openloom_media::AudioInput;
use std::time::{Duration, Instant};

#[test]
#[ignore = "needs speakers"]
fn sound_starts_and_stops_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("silence.wav");
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    (0..96_000).for_each(|_| w.write_sample(0i16).unwrap());
    w.finalize().unwrap();

    let input = AudioInput {
        path,
        start_ms: 0.0,
        gain: 1.0,
    };
    let playing = Playback::start(vec![input], 200.0, None, 0.0).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let t0 = Instant::now();
    drop(playing);
    assert!(
        t0.elapsed() < Duration::from_millis(200),
        "took {:?} to stop",
        t0.elapsed()
    );
}
