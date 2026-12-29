use openloom_core::cuts::{find_idle, Cut, Sound};
use openloom_core::project::{Click, MouseSample, Project};

fn cut(start_ms: f64, end_ms: f64) -> Cut {
    Cut { start_ms, end_ms }
}

/// Ten seconds, trimmed to 1..9 s, without 3..5 s.
fn project() -> Project {
    let mut p = Project::empty("cuts", 1920, 1080);
    (p.trim_start, p.trim_end) = (1000.0, 9000.0);
    p.cuts = vec![cut(3000.0, 5000.0)];
    p
}

#[test]
fn the_finished_video_skips_what_was_cut() {
    let p = project();
    assert_eq!(p.output_ms(), 6000.0);
    assert_eq!(p.source_at(0.0), 1000.0);
    assert_eq!(p.source_at(1999.0), 2999.0);
    assert_eq!(p.source_at(2000.0), 5000.0);
    assert_eq!(p.source_at(6000.0), 9000.0);
}

#[test]
fn recording_time_maps_back_to_the_finished_video() {
    let p = project();
    assert_eq!(p.output_at(2500.0), 1500.0);
    assert_eq!(p.output_at(4000.0), 2000.0, "inside the cut");
    assert_eq!(p.output_at(6000.0), 3000.0);
}

#[test]
fn overlapping_unsorted_and_outlying_cuts_count_once() {
    let mut p = project();
    p.cuts = vec![
        cut(4000.0, 6000.0),
        cut(3000.0, 5000.0),
        cut(0.0, 2000.0),
        cut(20_000.0, 30_000.0),
    ];
    assert_eq!(p.kept(), vec![(2000.0, 3000.0), (6000.0, 9000.0)]);
}

#[test]
fn cutting_everything_keeps_the_trimmed_recording() {
    let mut p = project();
    p.cuts = vec![cut(0.0, 10_000.0)];
    assert_eq!(p.kept(), vec![(1000.0, 9000.0)]);
}

#[test]
fn projects_saved_before_cuts_existed_still_open() {
    let dir = tempfile::tempdir().unwrap();
    project().save(dir.path()).unwrap();
    let path = dir.path().join("project.json");
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    json.as_object_mut().unwrap().remove("cuts");
    json.as_object_mut().unwrap().remove("music");
    std::fs::write(&path, json.to_string()).unwrap();
    let p = Project::load(dir.path()).unwrap();
    assert!(p.cuts.is_empty() && p.music.is_none());
}

/// Loudness every 100 ms for ten seconds: speech where `talking` says so, else faint hiss.
fn sound(talking: impl Fn(f64) -> bool) -> Sound {
    Sound {
        step_ms: 100.0,
        levels: (0..100)
            .map(|i| if talking(i as f64 / 10.0) { 0.1 } else { 0.002 })
            .collect(),
    }
}

fn recording() -> Project {
    let mut p = Project::empty("idle", 1920, 1080);
    p.mouse = vec![MouseSample {
        t_ms: 10_000.0,
        x: 0.5,
        y: 0.5,
    }];
    p.trim_end = 10_000.0;
    p
}

#[test]
fn long_pauses_without_speech_or_mouse_are_idle() {
    let idle = find_idle(&recording(), &[sound(|s| s < 3.0 || s >= 7.0)]);
    assert_eq!(idle, vec![cut(3400.0, 6600.0)], "0.4 s of air stays on each side");
}

#[test]
fn a_click_keeps_a_silent_stretch() {
    let mut p = recording();
    p.clicks = vec![Click {
        t_ms: 5000.0,
        x: 0.5,
        y: 0.5,
        button: 0,
    }];
    let idle = find_idle(&p, &[sound(|s| s < 3.5 || s >= 6.5)]);
    assert!(idle.is_empty(), "{idle:?}");
}

#[test]
fn a_recording_where_nothing_happens_is_left_alone() {
    let mut p = recording();
    p.mouse.clear();
    p.screen = vec![openloom_core::project::VideoClip {
        file: "a".into(),
        start_ms: 0.0,
        end_ms: 10_000.0,
    }];
    assert!(find_idle(&p, &[]).is_empty());
}
