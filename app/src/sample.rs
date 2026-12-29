//! A built-in sample recording (drawn, not captured) so the editor can be tried at once.

use openloom_core::project::{auto_zooms, Click, FrameRef, MouseSample, Project};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Rect, Transform};

const W: u32 = 1600;
const H: u32 = 900;

/// A rounded rectangle path.
fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn rect(p: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: u32) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, 255));
    paint.anti_alias = true;
    if let Some(path) = rrect(x, y, w, h, 6.0) {
        p.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    } else if let Some(r) = Rect::from_xywh(x, y, w, h) {
        p.fill_rect(r, &paint, Transform::identity(), None);
    }
}

/// One "screen" of a made-up dashboard app; `page` changes what is highlighted.
fn draw_page(page: usize) -> Vec<u8> {
    let mut p = Pixmap::new(W, H).expect("pixmap");
    p.fill(Color::from_rgba8(240, 242, 247, 255));
    // title bar + sidebar
    rect(&mut p, 0.0, 0.0, W as f32, 56.0, 0x1B1D21);
    rect(&mut p, 24.0, 18.0, 120.0, 20.0, 0x5685FF);
    rect(&mut p, 0.0, 56.0, 240.0, (H - 56) as f32, 0x242938);
    for i in 0..7 {
        let c = if i == page % 7 { 0x2C67FF } else { 0x30333A };
        rect(&mut p, 20.0, 90.0 + i as f32 * 56.0, 200.0, 40.0, c);
    }
    // cards
    for i in 0..3 {
        let x = 280.0 + i as f32 * 430.0;
        rect(&mut p, x, 90.0, 400.0, 170.0, 0xFFFFFF);
        rect(&mut p, x + 24.0, 114.0, 160.0, 18.0, 0xCCCCCC);
        let accent = [0x2C67FF, 0xF2473F, 0x17B8A6][i];
        rect(&mut p, x + 24.0, 150.0, 90.0 + (page * 30 % 200) as f32, 40.0, accent);
    }
    // chart
    rect(&mut p, 280.0, 290.0, 830.0, 560.0, 0xFFFFFF);
    for i in 0..14 {
        let h = 80.0 + ((i * 37 + page * 53) % 300) as f32;
        rect(
            &mut p,
            320.0 + i as f32 * 55.0,
            810.0 - h,
            34.0,
            h,
            if i % 3 == 0 { 0x5685FF } else { 0xACB9FF },
        );
    }
    // list + button
    rect(&mut p, 1140.0, 290.0, 400.0, 560.0, 0xFFFFFF);
    for i in 0..8 {
        rect(
            &mut p,
            1164.0,
            320.0 + i as f32 * 52.0,
            352.0,
            34.0,
            if i == page { 0xE8EEFF } else { 0xF5F5F5 },
        );
    }
    rect(
        &mut p,
        1300.0,
        760.0,
        200.0,
        56.0,
        if page >= 4 { 0x16171A } else { 0x2C67FF },
    );
    let img = image::RgbaImage::from_raw(W, H, p.data().to_vec()).expect("image");
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut buf = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 85);
    let _ = enc.encode(&rgb, W, H, image::ExtendedColorType::Rgb8);
    buf
}

pub fn sample_project() -> Project {
    let images: Vec<Vec<u8>> = (0..6).map(draw_page).collect();
    // Path: (time ms, x, y, click?)
    let keys: &[(f64, f32, f32, bool)] = &[
        (0.0, 0.50, 0.55, false),
        (1200.0, 0.10, 0.22, false),
        (1700.0, 0.08, 0.22, true),
        (2600.0, 0.08, 0.35, true),
        (4200.0, 0.45, 0.60, false),
        (5600.0, 0.80, 0.42, false),
        (6000.0, 0.82, 0.42, true),
        (6800.0, 0.82, 0.54, true),
        (8800.0, 0.55, 0.30, false),
        (10200.0, 0.86, 0.87, false),
        (10600.0, 0.87, 0.87, true),
        (12500.0, 0.60, 0.60, false),
    ];
    let dur = 13000.0;
    let mut mouse = Vec::new();
    let mut t = 0.0;
    while t <= dur {
        let i = keys.partition_point(|k| k.0 <= t).max(1).min(keys.len() - 1);
        let (a, b) = (keys[i - 1], keys[i]);
        let k = (((t - a.0) / (b.0 - a.0)).clamp(0.0, 1.0)) as f32;
        let e = if k < 0.5 {
            4.0 * k * k * k
        } else {
            1.0 - (-2.0 * k + 2.0).powi(3) / 2.0
        };
        // small hand jitter
        let j = ((t * 0.013).sin() * 0.002) as f32;
        mouse.push(MouseSample {
            t_ms: t,
            x: a.1 + (b.1 - a.1) * e + j,
            y: a.2 + (b.2 - a.2) * e - j,
        });
        t += 8.0;
    }
    let clicks: Vec<Click> = keys
        .iter()
        .filter(|k| k.3)
        .map(|k| Click {
            t_ms: k.0,
            x: k.1,
            y: k.2,
            button: 0,
        })
        .collect();
    let mut frames = Vec::new();
    let mut t = 0.0;
    while t <= dur {
        let page = clicks.iter().filter(|c| c.t_ms <= t).count().min(images.len() - 1);
        frames.push(FrameRef { t_ms: t, image: page });
        t += 50.0;
    }
    let mut p = Project::empty("Sample recording", W, H);
    p.frames = frames;
    p.mouse = mouse;
    p.zooms = auto_zooms(&clicks, dur, 2.0);
    p.clicks = clicks;
    p.trim_end = dur;
    p.images = images;
    p
}
