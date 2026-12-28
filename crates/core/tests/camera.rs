use openloom_core::project::{CameraBackground, CameraLayout, CameraShape, Project, VideoClip};

fn project_with_camera() -> Project {
    let mut p = Project::empty("cam", 1920, 1080);
    p.camera = Some(VideoClip {
        file: "camera.mp4".into(),
        start_ms: 200.0,
        end_ms: 5000.0,
    });
    p
}

#[test]
fn camera_time_follows_the_recording_clock() {
    let p = project_with_camera();
    assert_eq!(p.camera_time_at(1200.0), Some(1000.0));
    assert_eq!(
        p.camera_time_at(0.0),
        Some(0.0),
        "the first frame shows until the camera starts"
    );
    assert_eq!(p.camera_time_at(9000.0), Some(4800.0), "the last frame stays up");
    assert_eq!(Project::empty("x", 10, 10).camera_time_at(5.0), None);
}

#[test]
fn a_camera_only_recording_has_the_cameras_length() {
    assert_eq!(project_with_camera().duration(), 5000.0);
}

#[test]
fn camera_track_and_its_look_save_and_load() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = project_with_camera();
    let c = &mut p.settings.camera;
    c.layout = CameraLayout::Full;
    c.shape = CameraShape::Rounded;
    c.background = CameraBackground::Image("beach.jpg".into());
    c.mirror = false;
    p.save(dir.path()).unwrap();
    let q = Project::load(dir.path()).unwrap();
    assert_eq!(q.camera, p.camera);
    assert_eq!(q.settings, p.settings);
    assert_eq!(q.camera_path(), Some(dir.path().join("camera.mp4")));
}

#[test]
fn projects_made_before_cameras_still_load() {
    let dir = tempfile::tempdir().unwrap();
    project_with_camera().save(dir.path()).unwrap();
    let path = dir.path().join("project.json");
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    json.as_object_mut().unwrap().remove("camera");
    json["settings"].as_object_mut().unwrap().remove("camera");
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    let p = Project::load(dir.path()).unwrap();
    assert_eq!(p.camera, None);
    assert_eq!(p.settings.camera.layout, CameraLayout::Bubble);
}
