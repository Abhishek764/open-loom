//! Records real audio devices; needs speakers/headphones. Run with `-- --ignored`.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use openloom_capture::audio::{AudioRecorder, AudioSource};
use openloom_capture::ClockHandle;
use std::time::Duration;

fn play_tone_for(d: Duration) {
    let dev = cpal::default_host().default_output_device().expect("no speakers");
    let cfg: cpal::StreamConfig = dev.default_output_config().unwrap().config();
    let (rate, ch) = (cfg.sample_rate as f32, cfg.channels as usize);
    let mut n = 0f32;
    let stream = dev
        .build_output_stream::<f32, _, _>(
            cfg,
            move |out, _| {
                for frame in out.chunks_mut(ch) {
                    let v = (n * 440.0 * std::f32::consts::TAU / rate).sin() * 0.05;
                    frame.iter_mut().for_each(|s| *s = v);
                    n += 1.0;
                }
            },
            |e| eprintln!("{e}"),
            None,
        )
        .unwrap();
    stream.play().unwrap();
    std::thread::sleep(d);
}

#[test]
#[ignore = "needs an audio output device"]
fn system_sound_is_recorded_on_the_clock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("system.wav");
    let clock = ClockHandle::start();
    let rec = AudioRecorder::start(AudioSource::System, None, clock.clone(), &path).unwrap();
    play_tone_for(Duration::from_millis(1500));
    let stopped_at = clock.now_ms();
    let track = rec.stop().unwrap();

    let mut r = hound::WavReader::open(&path).unwrap();
    let samples: Vec<f32> = r.samples::<f32>().map(|s| s.unwrap()).collect();
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt();
    assert!(rms > 0.01, "no tone in the recording (rms {rms})");
    // The file ends where the clock was when recording stopped.
    assert!(
        (track.start_ms + track.duration_ms - stopped_at).abs() < 100.0,
        "{track:?} stopped at {stopped_at}"
    );
}
