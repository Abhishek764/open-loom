use openloom_core::project::{new_folder, Click, FrameRef, MouseSample, Project, ZoomSegment};

fn sample() -> Project {
    let mut p = Project::empty("Demo take", 1280, 720);
    p.frames = vec![FrameRef { t_ms: 0.0, image: 0 }, FrameRef { t_ms: 33.0, image: 1 }];
    p.images = vec![vec![1, 2, 3], vec![4, 5, 6, 7]];
    p.mouse = vec![MouseSample {
        t_ms: 0.0,
        x: 0.2,
        y: 0.3,
    }];
    p.clicks = vec![Click {
        t_ms: 10.0,
        x: 0.2,
        y: 0.3,
        button: 1,
    }];
    p.zooms = vec![ZoomSegment {
        start_ms: 0.0,
        end_ms: 33.0,
        level: 1.5,
        enabled: true,
        manual: Some((0.4, 0.6)),
    }];
    p.settings.padding = 0.12;
    p.trim_end = 33.0;
    p
}

#[test]
fn saved_project_loads_back_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let p = sample();
    p.save(dir.path()).unwrap();
    let q = Project::load(dir.path()).unwrap();
    assert_eq!(q.name, "Demo take");
    assert_eq!((q.width, q.height), (1280, 720));
    assert_eq!(q.images, p.images);
    assert_eq!(q.frames.len(), 2);
    assert_eq!(q.clicks[0].button, 1);
    assert_eq!(q.zooms[0].manual, Some((0.4, 0.6)));
    assert_eq!(q.settings, p.settings);
    assert_eq!(q.folder.as_deref(), Some(dir.path()));
}

#[test]
fn settings_missing_from_an_older_file_get_defaults() {
    let dir = tempfile::tempdir().unwrap();
    sample().save(dir.path()).unwrap();
    let path = dir.path().join("project.json");
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    json["settings"].as_object_mut().unwrap().remove("cursor_smoothness");
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    let q = Project::load(dir.path()).unwrap();
    assert_eq!(q.settings.cursor_smoothness, 0.5);
    assert_eq!(q.settings.padding, 0.12);
}

#[test]
fn truncated_frame_store_is_an_error_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    sample().save(dir.path()).unwrap();
    let bin = dir.path().join("frames.bin");
    let bytes = std::fs::read(&bin).unwrap();
    std::fs::write(&bin, &bytes[..bytes.len() - 2]).unwrap();
    assert!(Project::load(dir.path()).is_err());
}

#[test]
fn two_recordings_with_the_same_name_get_their_own_folders() {
    let root = tempfile::tempdir().unwrap();
    let projects = root.path().join("Projects");
    let first = new_folder(&projects, "Recording 1").unwrap();
    let second = new_folder(&projects, "Recording 1").unwrap();
    assert_eq!(first, projects.join("Recording 1"));
    assert_eq!(second, projects.join("Recording 1 (2)"));
    assert!(first.is_dir() && second.is_dir());
}

#[test]
fn a_recording_cannot_point_at_files_outside_its_folder() {
    use openloom_core::project::{Music, VideoClip};
    let outside = [
        "../song.wav",
        "C:\\Users\\me\\notes.txt",
        "C:notes.txt",
        "\\\\server\\share\\song.wav",
        "/etc/passwd",
        "sub/song.wav",
        "..",
        "",
    ];
    for file in outside {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::empty("Shared", 640, 360);
        p.music = Some(Music {
            file: file.into(),
            mood: "calm".into(),
            seed: 1,
            gain: 1.0,
            muted: false,
        });
        p.save(dir.path()).unwrap();
        assert!(Project::load(dir.path()).is_err(), "music {file:?}");

        p.music = None;
        p.camera = Some(VideoClip {
            file: file.into(),
            start_ms: 0.0,
            end_ms: 1.0,
        });
        p.save(dir.path()).unwrap();
        assert!(Project::load(dir.path()).is_err(), "camera {file:?}");
    }
}
