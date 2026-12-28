use openloom_core::motion::{self, MotionPreset};
use openloom_core::project::{auto_zooms, Click, MouseSample, Project, ZoomSegment};

fn project_with_mouse(samples: &[(f64, f32, f32)]) -> Project {
    let mut p = Project::empty("test", 1920, 1080);
    p.mouse = samples.iter().map(|&(t_ms, x, y)| MouseSample { t_ms, x, y }).collect();
    p.trim_end = p.duration();
    p
}

#[test]
fn smoothed_cursor_lags_behind_a_jump_then_arrives() {
    let mut p = project_with_mouse(&[
        (0.0, 0.1, 0.1),
        (1000.0, 0.1, 0.1),
        (1001.0, 0.9, 0.9),
        (3000.0, 0.9, 0.9),
    ]);
    p.settings.cursor_motion = MotionPreset::Smooth;
    let m = motion::compute(&p);
    let (x_soon, _) = m.cursor_at(1050.0);
    assert!(x_soon < 0.5, "cursor jumped instantly to {x_soon}");
    let (x_late, y_late) = m.cursor_at(2900.0);
    assert!((x_late - 0.9).abs() < 0.01 && (y_late - 0.9).abs() < 0.01);
}

#[test]
fn unsmoothed_cursor_follows_the_mouse_exactly() {
    let mut p = project_with_mouse(&[
        (0.0, 0.1, 0.1),
        (1000.0, 0.1, 0.1),
        (1001.0, 0.9, 0.9),
        (2000.0, 0.9, 0.9),
    ]);
    p.settings.smooth_cursor = false;
    let m = motion::compute(&p);
    let (x, _) = m.cursor_at(1050.0);
    assert!((x - 0.9).abs() < 1e-3, "x = {x}");
}

#[test]
fn camera_zooms_in_during_a_segment_and_back_out_after() {
    let mut p = project_with_mouse(&[(0.0, 0.5, 0.5), (6000.0, 0.5, 0.5)]);
    p.zooms = vec![ZoomSegment {
        start_ms: 1000.0,
        end_ms: 3000.0,
        level: 2.0,
        enabled: true,
        manual: None,
    }];
    let m = motion::compute(&p);
    assert!((m.camera_at(500.0).scale - 1.0).abs() < 1e-3);
    assert!(
        (m.camera_at(2900.0).scale - 2.0).abs() < 0.05,
        "scale = {}",
        m.camera_at(2900.0).scale
    );
    assert!((m.camera_at(5900.0).scale - 1.0).abs() < 0.05);
}

#[test]
fn disabled_zoom_segments_are_ignored() {
    let mut p = project_with_mouse(&[(0.0, 0.5, 0.5), (4000.0, 0.5, 0.5)]);
    p.zooms = vec![ZoomSegment {
        start_ms: 0.0,
        end_ms: 4000.0,
        level: 3.0,
        enabled: false,
        manual: None,
    }];
    let m = motion::compute(&p);
    assert!((m.camera_at(3000.0).scale - 1.0).abs() < 1e-3);
}

#[test]
fn zoomed_view_never_leaves_the_frame() {
    // Cursor parked in the top-left corner while zoomed 2x: view centre must stop at 0.25.
    let mut p = project_with_mouse(&[(0.0, 0.0, 0.0), (5000.0, 0.0, 0.0)]);
    p.zooms = vec![ZoomSegment {
        start_ms: 0.0,
        end_ms: 5000.0,
        level: 2.0,
        enabled: true,
        manual: None,
    }];
    let m = motion::compute(&p);
    let c = m.camera_at(4500.0);
    assert!((c.cx - 0.25).abs() < 0.01 && (c.cy - 0.25).abs() < 0.01, "{c:?}");
}

#[test]
fn manual_zoom_holds_its_point() {
    let mut p = project_with_mouse(&[(0.0, 0.1, 0.1), (4000.0, 0.9, 0.9)]);
    p.zooms = vec![ZoomSegment {
        start_ms: 0.0,
        end_ms: 4000.0,
        level: 2.0,
        enabled: true,
        manual: Some((0.6, 0.4)),
    }];
    let m = motion::compute(&p);
    let c = m.camera_at(3500.0);
    assert!((c.cx - 0.6).abs() < 0.01 && (c.cy - 0.4).abs() < 0.01, "{c:?}");
}

fn click(t_ms: f64) -> Click {
    Click {
        t_ms,
        x: 0.5,
        y: 0.5,
        button: 0,
    }
}

#[test]
fn clicks_in_a_burst_make_one_zoom_segment() {
    let segs = auto_zooms(&[click(2000.0), click(3000.0), click(4500.0)], 20_000.0, 2.0);
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0].start_ms, 1400.0);
    assert_eq!(segs[0].end_ms, 6000.0);
    assert_eq!(segs[0].level, 2.0);
}

#[test]
fn clicks_far_apart_make_separate_segments() {
    let segs = auto_zooms(&[click(2000.0), click(10_000.0)], 20_000.0, 2.0);
    assert_eq!(segs.len(), 2);
}

#[test]
fn zoom_segments_stay_inside_the_recording() {
    let segs = auto_zooms(&[click(100.0), click(9_900.0)], 10_000.0, 2.0);
    assert!(segs.iter().all(|s| s.start_ms >= 0.0 && s.end_ms <= 10_000.0));
}

#[test]
fn at_120_fps_every_frame_of_a_move_is_a_new_position() {
    // Mouse events every 8 ms, as the hook delivers them.
    let events: Vec<_> = (0..=125)
        .map(|i| (i as f64 * 8.0, 0.1 + 0.8 * i as f32 / 125.0, 0.5))
        .collect();
    let mut p = project_with_mouse(&events);
    p.settings.smooth_cursor = false;
    let m = motion::compute(&p);
    // A steady 0.8-wide move over one second: each 1/120 s frame advances the same distance.
    let xs: Vec<f32> = (12..108).map(|i| m.cursor_at(i as f64 * 1000.0 / 120.0).0).collect();
    for w in xs.windows(2) {
        assert!((w[1] - w[0] - 0.8 / 120.0).abs() < 2e-4, "uneven step {}", w[1] - w[0]);
    }
}

#[test]
fn a_resting_mouse_stays_put_until_it_really_moves() {
    // The mouse hook only reports movement, so a rest is a long gap between two samples.
    let p = project_with_mouse(&[(0.0, 0.2, 0.2), (3000.0, 0.4, 0.4), (3008.0, 0.41, 0.41)]);
    assert_eq!(p.raw_mouse_at(1500.0), (0.2, 0.2));
    assert_eq!(p.raw_mouse_at(3000.0), (0.4, 0.4));
}
