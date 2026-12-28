use openloom_media::{AudioInput, AudioMix, VideoWriter, WriterOptions, MIX_RATE};

fn write_wav(path: &std::path::Path, rate: u32, channels: u16, seconds: f32, value: f32) {
    let spec = hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..(rate as f32 * seconds) as usize * channels as usize {
        w.write_sample(value).unwrap();
    }
    w.finalize().unwrap();
}

fn render(mix: &mut AudioMix, from_ms: f64, ms: f64) -> Vec<f32> {
    let frames = (ms / 1000.0 * MIX_RATE as f64) as usize;
    let mut out = vec![0.0; frames * 2];
    mix.render(from_ms, &mut out);
    out
}

#[test]
fn a_clip_is_silent_before_it_starts_and_audible_after() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("mic.wav");
    write_wav(&wav, 48_000, 1, 1.0, 0.5);
    let mut mix = AudioMix::load(&[AudioInput {
        path: wav,
        start_ms: 500.0,
        gain: 1.0,
    }])
    .unwrap();
    let before = render(&mut mix, 100.0, 100.0);
    assert!(before.iter().all(|s| *s == 0.0));
    let during = render(&mut mix, 700.0, 100.0);
    assert!(
        during.iter().all(|s| (*s - 0.5).abs() < 1e-3),
        "mono clip plays on both channels"
    );
    let after = render(&mut mix, 1600.0, 100.0);
    assert!(after.iter().all(|s| *s == 0.0));
}

#[test]
fn clips_at_other_rates_are_resampled_to_the_mix_rate() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("sys.wav");
    write_wav(&wav, 44_100, 2, 2.0, 0.25);
    let mut mix = AudioMix::load(&[AudioInput {
        path: wav,
        start_ms: 0.0,
        gain: 1.0,
    }])
    .unwrap();
    assert!((mix.duration_ms() - 2000.0).abs() < 5.0, "{}", mix.duration_ms());
    let s = render(&mut mix, 1900.0, 50.0);
    assert!(s.iter().all(|v| (*v - 0.25).abs() < 1e-3));
}

#[test]
fn overlapping_clips_add_up_with_their_gains_and_never_clip() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
    write_wav(&a, 48_000, 2, 1.0, 0.3);
    write_wav(&b, 48_000, 2, 1.0, 0.9);
    let mut mix = AudioMix::load(&[
        AudioInput {
            path: a.clone(),
            start_ms: 0.0,
            gain: 1.0,
        },
        AudioInput {
            path: b.clone(),
            start_ms: 0.0,
            gain: 0.5,
        },
    ])
    .unwrap();
    let s = render(&mut mix, 200.0, 10.0);
    assert!(s.iter().all(|v| (*v - 0.75).abs() < 1e-3), "{}", s[0]);
    let mut loud = AudioMix::load(&[
        AudioInput {
            path: b.clone(),
            start_ms: 0.0,
            gain: 1.0,
        },
        AudioInput {
            path: b,
            start_ms: 0.0,
            gain: 1.0,
        },
    ])
    .unwrap();
    assert!(render(&mut loud, 200.0, 10.0).iter().all(|v| *v <= 1.0));
}

#[test]
fn mp4_with_audio_has_a_sound_track_as_long_as_the_picture() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("av.mp4");
    let mut opts = WriterOptions::new(320, 240, 30);
    opts.audio = true;
    let mut w = VideoWriter::create(&path, opts).unwrap();
    let frame = vec![128u8; 320 * 240 * 4];
    let per_frame = (MIX_RATE / 30) as usize * 2;
    for i in 0..60 {
        w.push_rgba(&frame, i as f64 * 1000.0 / 30.0).unwrap();
        w.push_audio(&vec![0.1; per_frame]).unwrap();
    }
    w.finish().unwrap();
    let f = std::fs::File::open(&path).unwrap();
    let size = f.metadata().unwrap().len();
    let r = mp4::Mp4Reader::read_header(std::io::BufReader::new(f), size).unwrap();
    let audio = r
        .tracks()
        .values()
        .find(|t| t.track_type().ok() == Some(mp4::TrackType::Audio))
        .expect("audio track");
    let secs = audio.duration().as_secs_f64();
    assert!((secs - 2.0).abs() < 0.1, "audio lasts {secs} s");
}

#[test]
fn a_mix_can_be_made_at_the_speakers_own_rate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.wav");
    write_wav(&path, 48_000, 1, 1.0, 0.5);
    let input = AudioInput {
        path,
        start_ms: 500.0,
        gain: 1.0,
    };
    let mut mix = AudioMix::load(&[input]).unwrap().at_rate(44_100);
    // One second from 0: silent for the first half, then the clip.
    let mut out = vec![0.0; 44_100 * 2];
    mix.render(0.0, &mut out);
    assert_eq!(out[22_000 * 2], 0.0);
    assert!((out[22_200 * 2] - 0.5).abs() < 0.01, "{}", out[22_200 * 2]);
}
