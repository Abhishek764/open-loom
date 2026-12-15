use openloom_capture::audio::AudioTimeline;

const RATE: u32 = 48_000;

fn buffer(ms: f64, ch: u16) -> Vec<f32> {
    vec![0.5; (ms / 1000.0 * RATE as f64) as usize * ch as usize]
}

#[test]
fn first_buffer_sets_the_start_time() {
    let mut tl = AudioTimeline::new(RATE, 2);
    tl.push(110.0, &buffer(10.0, 2));
    assert!((tl.start_ms().unwrap() - 100.0).abs() < 0.01);
}

#[test]
fn steady_audio_is_written_as_is() {
    let mut tl = AudioTimeline::new(RATE, 2);
    let mut out = 0;
    for i in 1..=300 {
        let b = buffer(10.0, 2);
        out += tl.push(i as f64 * 10.0, &b).len();
    }
    assert_eq!(out, 300 * 480 * 2);
}

#[test]
fn small_scheduling_jitter_adds_no_silence() {
    let mut tl = AudioTimeline::new(RATE, 1);
    tl.push(10.0, &buffer(10.0, 1));
    let out = tl.push(45.0, &buffer(10.0, 1)); // callback 25 ms late
    assert_eq!(out.len(), 480);
}

#[test]
fn a_gap_in_the_stream_is_filled_with_silence() {
    // System audio sends nothing while no app plays sound; the file must stay on the clock.
    let mut tl = AudioTimeline::new(RATE, 2);
    tl.push(10.0, &buffer(10.0, 2));
    let out = tl.push(1020.0, &buffer(10.0, 2));
    let silence = out.len() - 480 * 2;
    let silence_ms = silence as f64 / 2.0 / RATE as f64 * 1000.0;
    assert!((silence_ms - 1000.0).abs() < 1.0, "{silence_ms} ms of silence");
    assert!(out[..silence].iter().all(|s| *s == 0.0));
    assert!(out[silence..].iter().all(|s| *s == 0.5));
    assert!((tl.written_ms() - 1020.0).abs() < 1.0);
}
