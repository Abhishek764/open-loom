use openloom_media::{VideoReader, VideoWriter, WriterOptions};

const W: u32 = 320;
const H: u32 = 240;
const FPS: u32 = 30;

/// Frame i: first second has a red top half and blue bottom half; second second is all green.
fn frame(i: u32) -> Vec<u8> {
    let mut px = vec![0u8; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let c = if i < FPS {
                if y < H / 2 {
                    [230, 20, 20, 255]
                } else {
                    [20, 20, 230, 255]
                }
            } else {
                [20, 200, 40, 255]
            };
            let o = ((y * W + x) * 4) as usize;
            px[o..o + 4].copy_from_slice(&c);
        }
    }
    px
}

fn write_sample(path: &std::path::Path) {
    let mut w = VideoWriter::create(path, WriterOptions::new(W, H, FPS)).unwrap();
    for i in 0..FPS * 2 {
        w.push_rgba(&frame(i), i as f64 * 1000.0 / FPS as f64).unwrap();
    }
    w.finish().unwrap();
}

fn pixel(f: &openloom_media::VideoFrame, x: u32, y: u32) -> [u8; 3] {
    let o = ((y * f.width + x) * 4) as usize;
    [f.rgba[o], f.rgba[o + 1], f.rgba[o + 2]]
}

fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (*x as i32 - y as i32).abs() < 40)
}

#[test]
fn written_video_reads_back_with_its_size_and_length() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.mp4");
    write_sample(&path);
    let r = VideoReader::open(&path).unwrap();
    assert_eq!(r.size(), (W, H));
    assert!((r.duration_ms() - 2000.0).abs() < 60.0, "duration {}", r.duration_ms());
}

#[test]
fn frames_decode_upright_with_the_right_colours() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.mp4");
    write_sample(&path);
    let mut r = VideoReader::open(&path).unwrap();
    let f = r.frame_at(500.0).unwrap().expect("frame at 0.5 s");
    assert!(
        close(pixel(f, W / 2, 10), [230, 20, 20]),
        "top {:?}",
        pixel(f, W / 2, 10)
    );
    assert!(
        close(pixel(f, W / 2, H - 10), [20, 20, 230]),
        "bottom {:?}",
        pixel(f, W / 2, H - 10)
    );
}

#[test]
fn seeking_forward_and_back_returns_the_right_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.mp4");
    write_sample(&path);
    let mut r = VideoReader::open(&path).unwrap();
    let late = r.frame_at(1500.0).unwrap().unwrap();
    assert!(close(pixel(late, 10, 10), [20, 200, 40]), "{:?}", pixel(late, 10, 10));
    let early = r.frame_at(200.0).unwrap().unwrap();
    assert!(close(pixel(early, 10, 10), [230, 20, 20]), "{:?}", pixel(early, 10, 10));
}

#[test]
fn reading_in_order_yields_every_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.mp4");
    write_sample(&path);
    let mut r = VideoReader::open(&path).unwrap();
    let mut n: i32 = 0;
    let mut last_t = -1.0;
    while let Some(f) = r.next_frame().unwrap() {
        assert!(f.t_ms > last_t, "timestamps go backwards");
        last_t = f.t_ms;
        n += 1;
    }
    assert!((n - 60).abs() <= 1, "{n} frames");
}

#[test]
fn sizes_that_are_not_a_multiple_of_16_decode_at_their_real_size() {
    // H.264 stores 180 rows as 192; the reader must hand back the 180 that were written.
    let (w, h) = (320u32, 180u32);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("odd.mp4");
    let mut wr = VideoWriter::create(&path, WriterOptions::new(w, h, 30)).unwrap();
    let mut px = vec![0u8; (w * h * 4) as usize];
    for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let y = i as u32 / w;
        *p = if y >= h - 20 {
            [250, 250, 250, 255]
        } else {
            [10, 10, 10, 255]
        };
    }
    for i in 0..10 {
        wr.push_rgba(&px, i as f64 * 33.3).unwrap();
    }
    wr.finish().unwrap();
    let mut r = VideoReader::open(&path).unwrap();
    assert_eq!(r.size(), (w, h));
    let f = r.frame_at(100.0).unwrap().unwrap();
    assert_eq!((f.width, f.height), (w, h));
    assert_eq!(f.rgba.len(), (w * h * 4) as usize);
    // Bottom band is white: rows were not shifted by padding.
    assert!(
        close(pixel(f, w / 2, h - 5), [250, 250, 250]),
        "{:?}",
        pixel(f, w / 2, h - 5)
    );
    assert!(
        close(pixel(f, w / 2, h - 30), [10, 10, 10]),
        "{:?}",
        pixel(f, w / 2, h - 30)
    );
}

#[test]
#[ignore = "needs a camera"]
fn the_first_camera_delivers_frames() {
    let cams = openloom_media::camera::cameras();
    let cam = cams.first().expect("no camera connected");
    let mut c = openloom_media::camera::CameraReader::open(&cam.id, 720, 30).unwrap();
    let (w, h) = c.size();
    let f = c.read().unwrap();
    assert_eq!((f.width, f.height), (w, h));
    let t0 = std::time::Instant::now();
    let mut n = 0;
    while t0.elapsed().as_secs_f64() < 1.0 {
        c.read().unwrap();
        n += 1;
    }
    eprintln!(
        "{} {}x{} @ {:.0} fps nominal, {n} frames in 1 s",
        cam.name,
        w,
        h,
        c.fps()
    );
    assert!(n >= 10, "{n} frames in a second");
}

/// Small and large videos use different colour formulas; both must come back unchanged.
#[test]
fn colours_survive_at_every_size() {
    let colours = [
        [200, 60, 40, 255],
        [40, 180, 70, 255],
        [50, 70, 210, 255],
        [128, 128, 128, 255],
    ];
    let dir = tempfile::tempdir().unwrap();
    for (w, h) in [(322u32, 242u32), (1280, 720), (1920, 1080)] {
        let path = dir.path().join(format!("{h}.mp4"));
        // Four vertical bars.
        let row: Vec<u8> = (0..w).flat_map(|x| colours[(x * 4 / w) as usize]).collect();
        let px = row.repeat(h as usize);
        let mut out = VideoWriter::create(&path, WriterOptions::new(w, h, FPS)).unwrap();
        (0..5).for_each(|i| out.push_rgba(&px, i as f64 * 1000.0 / FPS as f64).unwrap());
        out.finish().unwrap();

        let f = VideoReader::open(&path).unwrap().next_frame().unwrap().unwrap();
        assert_eq!((f.width, f.height), (w, h));
        for (i, want) in colours.iter().enumerate() {
            for y in [2, h - 3] {
                let got = pixel(&f, (w * (2 * i as u32 + 1)) / 8, y);
                let off = got.iter().zip(want).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(off <= 8, "{w}x{h} bar {i} row {y}: {got:?} instead of {want:?}");
            }
        }
    }
}
