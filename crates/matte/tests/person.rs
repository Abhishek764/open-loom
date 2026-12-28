use openloom_matte::{Matte, Segmenter, SIDE};

/// NASA portrait of Eileen Collins (public domain).
fn portrait() -> (u32, u32, Vec<u8>) {
    let img = image::load_from_memory(include_bytes!("astronaut.png"))
        .unwrap()
        .to_rgba8();
    (img.width(), img.height(), img.into_raw())
}

fn at(m: &Matte, x: f32, y: f32) -> u8 {
    m.person[(y * SIDE as f32) as usize * SIDE + (x * SIDE as f32) as usize]
}

#[test]
fn the_person_is_kept_and_the_room_is_not() {
    let (w, h, px) = portrait();
    let m = Segmenter::new().unwrap().find(w, h, &px).unwrap();
    for (x, y, what) in [(0.44, 0.22, "face"), (0.45, 0.75, "chest")] {
        assert!(at(&m, x, y) > 200, "{what}: {}", at(&m, x, y));
    }
    for (x, y, what) in [(0.95, 0.05, "top right"), (0.75, 0.2, "shuttle model")] {
        assert!(at(&m, x, y) < 60, "{what}: {}", at(&m, x, y));
    }
}

#[test]
fn an_empty_room_has_nobody_in_it() {
    let m = Segmenter::new()
        .unwrap()
        .find(64, 36, &[90, 110, 100, 255].repeat(64 * 36))
        .unwrap();
    let people = m.person.iter().filter(|v| **v > 128).count();
    assert!(people < SIDE * SIDE / 50, "{people} pixels marked as a person");
    // The room picture keeps the room's colour.
    assert!(m
        .room
        .rgba
        .chunks(4)
        .all(|p| p[0].abs_diff(90) < 4 && p[1].abs_diff(110) < 4));
}

#[test]
fn frames_with_the_wrong_size_are_refused() {
    assert!(Segmenter::new().unwrap().find(64, 36, &[0; 10]).is_err());
}

#[test]
#[ignore = "speed check; run with --release"]
fn keeps_up_with_a_30_fps_camera() {
    let (w, h, px) = portrait();
    let mut s = Segmenter::new().unwrap();
    s.find(w, h, &px).unwrap();
    let t0 = std::time::Instant::now();
    for _ in 0..60 {
        s.find(w, h, &px).unwrap();
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0 / 60.0;
    println!("{ms:.1} ms per frame");
    assert!(ms < 33.0, "{ms:.1} ms per frame");
}
