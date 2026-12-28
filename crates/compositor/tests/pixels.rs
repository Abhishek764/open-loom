//! Draws small frames on the GPU (or Windows' software renderer) and checks the pixels.

use openloom_compositor::{camera_layout, Compositor, SOLIDS};
use openloom_core::motion;
use openloom_core::project::{Background, CameraBackground, CameraLayout, Crop, MouseSample, Project};

const W: u32 = 320;
const H: u32 = 180;
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];
/// Index of 0x0B0C10 in the solid backgrounds.
const NEAR_BLACK: usize = 8;

struct Shot(Vec<[u8; 3]>);

impl Shot {
    /// RGB at a spot given as shares of the canvas.
    fn at(&self, x: f32, y: f32) -> [u8; 3] {
        self.0[(y * H as f32) as usize * W as usize + (x * W as f32) as usize]
    }
}

fn is(got: [u8; 3], want: [u8; 4]) -> bool {
    got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 6)
}

fn plain(w: u32, h: u32, c: [u8; 4]) -> Vec<u8> {
    c.repeat((w * h) as usize)
}

/// Left half one colour, right half another.
fn halves(w: u32, h: u32, l: [u8; 4], r: [u8; 4]) -> Vec<u8> {
    (0..h)
        .flat_map(|_| (0..w).flat_map(|x| if x < w / 2 { l } else { r }))
        .collect()
}

fn project() -> Project {
    let mut p = Project::empty("pixels", W, H);
    p.settings.background = Background::Solid(NEAR_BLACK);
    p.settings.shadow = 0.0;
    p.settings.camera.shadow = 0.0;
    p.settings.camera.mirror = false;
    p.trim_end = 1000.0;
    p
}

fn shoot(c: &mut Compositor, p: &Project) -> Shot {
    c.submit(p, &motion::compute(p), 500.0, (W, H));
    let px = c
        .receive(|bytes, row| {
            bytes
                .chunks(row)
                .flat_map(|r| {
                    r[..W as usize * 4]
                        .chunks(4)
                        .map(|b| [b[2], b[1], b[0]])
                        .collect::<Vec<_>>()
                })
                .collect()
        })
        .unwrap()
        .unwrap();
    Shot(px)
}

/// Red screen, and a camera that is green on its left half and blue on its right.
fn with_camera() -> Compositor {
    let mut c = Compositor::headless().unwrap();
    c.set_screen(W, H, &plain(W, H, RED));
    c.set_camera(64, 36, &halves(64, 36, GREEN, BLUE));
    c
}

#[test]
fn the_recording_sits_on_the_background() {
    let mut c = Compositor::headless().unwrap();
    c.set_screen(W, H, &plain(W, H, RED));
    let s = shoot(&mut c, &project());
    assert!(is(s.at(0.5, 0.5), RED), "{:?}", s.at(0.5, 0.5));
    let bg = SOLIDS[NEAR_BLACK];
    assert!(is(s.at(0.01, 0.01), [(bg >> 16) as u8, (bg >> 8) as u8, bg as u8, 255]));
}

#[test]
fn only_the_cropped_area_shows() {
    let mut c = Compositor::headless().unwrap();
    c.set_screen(W, H, &halves(W, H, RED, GREEN));
    let mut p = project();
    p.crop = Some(Crop {
        x: 0.5,
        y: 0.0,
        w: 0.5,
        h: 1.0,
    });
    let s = shoot(&mut c, &p);
    assert!(is(s.at(0.2, 0.5), GREEN) && is(s.at(0.8, 0.5), GREEN));
}

#[test]
fn the_cursor_is_drawn_where_the_mouse_was() {
    let mut c = Compositor::headless().unwrap();
    c.set_screen(W, H, &plain(W, H, RED));
    let mut p = project();
    p.settings.cursor_size = 8.0;
    p.mouse = vec![MouseSample {
        t_ms: 0.0,
        x: 0.5,
        y: 0.5,
    }];
    let s = shoot(&mut c, &p);
    assert!(!is(s.at(0.51, 0.54), RED), "no arrow below the tip");
    assert!(is(s.at(0.4, 0.4), RED));
}

#[test]
fn a_round_camera_bubble_floats_over_the_screen() {
    let mut c = with_camera();
    let mut p = project();
    (p.settings.camera.x, p.settings.camera.y, p.settings.camera.size) = (0.5, 0.5, 0.5);
    let s = shoot(&mut c, &p);
    assert!(is(s.at(0.45, 0.5), GREEN) && is(s.at(0.55, 0.5), BLUE));
    assert!(
        is(s.at(0.5 - 0.13, 0.5 - 0.23), RED),
        "the circle's corner must stay clear"
    );
}

#[test]
fn mirroring_swaps_left_and_right() {
    let mut c = with_camera();
    let mut p = project();
    (p.settings.camera.x, p.settings.camera.y, p.settings.camera.size) = (0.5, 0.5, 0.5);
    p.settings.camera.mirror = true;
    let s = shoot(&mut c, &p);
    assert!(is(s.at(0.45, 0.5), BLUE) && is(s.at(0.55, 0.5), GREEN));
}

#[test]
fn a_hidden_camera_is_not_drawn_and_a_full_one_covers_everything() {
    let mut c = with_camera();
    let mut p = project();
    p.settings.camera.layout = CameraLayout::Hidden;
    assert!(is(shoot(&mut c, &p).at(0.12, 0.8), RED));
    p.settings.camera.layout = CameraLayout::Full;
    let s = shoot(&mut c, &p);
    assert!(is(s.at(0.01, 0.01), GREEN) && is(s.at(0.99, 0.99), BLUE));
}

/// The person is the left half of the camera picture.
fn person_on_the_left() -> (Compositor, Project) {
    let mut c = with_camera();
    let matte: Vec<u8> = (0..36)
        .flat_map(|_| (0..64).map(|x| if x < 32 { 255 } else { 0 }))
        .collect();
    c.set_matte(64, 36, &matte);
    let mut p = project();
    p.settings.camera.layout = CameraLayout::Full;
    (c, p)
}

#[test]
fn removing_the_background_leaves_the_person_on_the_video() {
    let (mut c, mut p) = person_on_the_left();
    p.settings.camera.layout = CameraLayout::Bubble;
    (p.settings.camera.x, p.settings.camera.y, p.settings.camera.size) = (0.5, 0.5, 0.5);
    p.settings.camera.background = CameraBackground::Remove;
    let s = shoot(&mut c, &p);
    assert!(is(s.at(0.4, 0.5), GREEN), "the person is missing");
    assert!(is(s.at(0.6, 0.5), RED), "the room is still there");
}

#[test]
fn the_room_can_be_replaced_with_a_picture_or_blurred() {
    let (mut c, mut p) = person_on_the_left();
    c.set_backdrop(8, 8, &plain(8, 8, YELLOW));
    c.set_room(8, 8, &plain(8, 8, RED));
    p.settings.camera.background = CameraBackground::Image("x.png".into());
    let s = shoot(&mut c, &p);
    assert!(is(s.at(0.2, 0.5), GREEN) && is(s.at(0.8, 0.5), YELLOW));
    p.settings.camera.background = CameraBackground::Blur;
    let s = shoot(&mut c, &p);
    assert!(is(s.at(0.2, 0.5), GREEN) && is(s.at(0.8, 0.5), RED));
}

#[test]
fn a_bubble_dragged_off_the_edge_stays_on_the_canvas() {
    let mut p = project();
    (p.settings.camera.x, p.settings.camera.y) = (1.4, -0.3);
    let l = camera_layout(&p.settings.camera, 16.0 / 9.0, 1920.0, 1080.0).unwrap();
    assert!(l.x + l.w <= 1920.0 && l.y >= 0.0, "{l:?}");
}

#[test]
fn frames_come_back_in_the_order_they_were_submitted() {
    let mut c = Compositor::headless().unwrap();
    let p = project();
    let m = motion::compute(&p);
    let mut greens = Vec::new();
    let centre = |b: &[u8], row: usize| b[row * (H as usize / 2) + W as usize / 2 * 4 + 1];
    for i in 0..8u8 {
        c.set_screen(4, 4, &plain(4, 4, [0, i * 30, 0, 255]));
        c.submit(&p, &m, i as f64, (W, H));
        if c.is_full() {
            greens.push(c.receive(centre).unwrap().unwrap());
        }
    }
    while let Some(g) = c.receive(centre) {
        greens.push(g.unwrap());
    }
    assert_eq!(greens, [0, 30, 60, 90, 120, 150, 180, 210]);
}
