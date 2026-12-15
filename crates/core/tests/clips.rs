use openloom_core::project::{Crop, Project, VideoClip};

fn clip(file: &str, start_ms: f64, end_ms: f64) -> VideoClip {
    VideoClip {
        file: file.into(),
        start_ms,
        end_ms,
    }
}

fn project() -> Project {
    let mut p = Project::empty("clips", 1920, 1080);
    p.screen = vec![
        clip("screen-000.mp4", 10.0, 1000.0),
        clip("screen-001.mp4", 1000.0, 2500.0),
    ];
    p
}

#[test]
fn time_maps_into_the_clip_playing_then() {
    let p = project();
    assert_eq!(p.clip_at(500.0), Some((0, 490.0)));
    assert_eq!(p.clip_at(1200.0), Some((1, 200.0)));
}

#[test]
fn before_the_first_frame_the_first_clip_shows_its_start() {
    assert_eq!(project().clip_at(0.0), Some((0, 0.0)));
}

#[test]
fn after_the_end_the_last_clip_holds_its_final_frame() {
    assert_eq!(project().clip_at(9000.0), Some((1, 1500.0)));
}

#[test]
fn duration_covers_the_video_clips() {
    assert_eq!(project().duration(), 2500.0);
}

#[test]
fn a_project_without_video_has_no_clip() {
    assert_eq!(Project::empty("x", 10, 10).clip_at(0.0), None);
}

#[test]
fn video_project_saves_and_loads_without_a_frame_store() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = project();
    p.crop = Some(Crop {
        x: 0.25,
        y: 0.1,
        w: 0.5,
        h: 0.5,
    });
    p.save(dir.path()).unwrap();
    assert!(!dir.path().join("frames.bin").exists());
    let q = Project::load(dir.path()).unwrap();
    assert_eq!(q.screen, p.screen);
    assert_eq!(q.crop, p.crop);
    assert_eq!(q.clip_path(1), Some(dir.path().join("screen-001.mp4")));
}

#[test]
fn audio_tracks_save_and_load_with_their_mix_settings() {
    use openloom_core::project::{AudioClip, AudioKind};
    let dir = tempfile::tempdir().unwrap();
    let mut p = project();
    p.audio = vec![
        AudioClip {
            file: "mic.wav".into(),
            kind: AudioKind::Microphone,
            start_ms: 40.0,
            end_ms: 2450.0,
            gain: 1.0,
            muted: false,
        },
        AudioClip {
            file: "system.wav".into(),
            kind: AudioKind::System,
            start_ms: 700.0,
            end_ms: 2500.0,
            gain: 0.6,
            muted: true,
        },
    ];
    p.save(dir.path()).unwrap();
    let q = Project::load(dir.path()).unwrap();
    assert_eq!(q.audio, p.audio);
    assert_eq!(q.audio_path(1), Some(dir.path().join("system.wav")));
}

#[test]
fn older_projects_without_audio_load_with_none() {
    let dir = tempfile::tempdir().unwrap();
    project().save(dir.path()).unwrap();
    let path = dir.path().join("project.json");
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    json.as_object_mut().unwrap().remove("audio");
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(Project::load(dir.path()).unwrap().audio.is_empty());
}
