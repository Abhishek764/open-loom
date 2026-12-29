use openloom_music::{compose, Mood, RATE};

fn song(mood: Mood, seconds: f64, seed: u64) -> Vec<[f32; 2]> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.wav");
    compose(&path, mood, seconds, seed).unwrap();
    let mut r = hound::WavReader::open(&path).unwrap();
    assert_eq!((r.spec().sample_rate, r.spec().channels), (RATE, 2));
    let all: Vec<f32> = r.samples::<i16>().map(|s| s.unwrap() as f32 / 32_768.0).collect();
    all.as_chunks::<2>().0.to_vec()
}

fn rms(s: &[[f32; 2]]) -> f32 {
    (s.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>() / (2 * s.len()) as f32).sqrt()
}

#[test]
fn a_song_is_exactly_as_long_as_asked() {
    for seconds in [0.4, 3.0, 17.25, 61.0] {
        assert_eq!(
            song(Mood::Calm, seconds, 1).len(),
            (seconds * RATE as f64).round() as usize
        );
    }
}

#[test]
fn every_mood_is_audible_never_clips_and_ends_in_silence() {
    for mood in Mood::ALL {
        let s = song(mood, 40.0, 7);
        let peak = s.iter().flatten().fold(0.0f32, |a, b| a.max(b.abs()));
        let second = RATE as usize;
        assert!(peak < 0.99, "{mood:?} peaks at {peak}");
        for (i, part) in s.chunks(second * 4).enumerate().take(9) {
            assert!((0.015..0.4).contains(&rms(part)), "{mood:?} part {i}: {}", rms(part));
        }
        assert!(rms(&s[s.len() - second / 20..]) < 0.003, "{mood:?} does not fade out");
        let mean = s.iter().map(|f| f[0]).sum::<f32>() / s.len() as f32;
        assert!(mean.abs() < 0.005, "{mood:?} is off centre by {mean}");
    }
}

#[test]
fn a_seed_always_gives_the_same_song_and_another_seed_a_new_one() {
    let first = song(Mood::Upbeat, 12.0, 3);
    assert!(first == song(Mood::Upbeat, 12.0, 3));
    assert!(first != song(Mood::Upbeat, 12.0, 4));
}

#[test]
fn moods_are_found_by_name() {
    assert_eq!(Mood::named("upbeat"), Some(Mood::Upbeat));
    assert_eq!(Mood::named("polka"), None);
}
