//! Composes one finished video frame: background, padded rounded recording with
//! shadow, zoom camera, drawn cursor and click effects. Used by preview and export.
#![allow(clippy::field_reassign_with_default)]

use openloom_core::motion::MotionTrack;
use openloom_core::project::{Background, ClickEffect, Crop, Project};
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint,
    Point, Shader, SpreadMode, Stroke, Transform,
};

/// Gradient backgrounds.
pub const GRADIENTS: &[(&str, [u32; 2])] = &[
    ("Ocean", [0x2C67FF, 0x9E62FF]),
    ("Dusk", [0xF727C3, 0x4870FF]),
    ("Mint", [0x17EAD9, 0x6078EA]),
    ("Sunrise", [0xFF8A00, 0xFD4060]),
    ("Lagoon", [0x77E7FD, 0x58FFC1]),
    ("Lemon", [0xFCF792, 0x5CFDC3]),
    ("Candy", [0xF7CDE1, 0x97F7F5]),
    ("Night", [0x102762, 0x16171A]),
    ("Violet", [0xBB28FF, 0x0148FF]),
    ("Ember", [0xFF110D, 0xFF6A00]),
];

/// Solid background colours.
pub const SOLIDS: &[u32] = &[
    0xFFFFFF, 0xF2EFE9, 0xFFD166, 0x06D6A0, 0x118AB2, 0x7B61FF, 0xEF476F, 0x1F2430, 0x0B0C10,
];

/// Canvas ratios: plain ratios, then social-network presets.
pub const RATIOS: &[(&str, Option<(f32, f32)>)] = &[
    ("Auto", None),
    ("16:9", Some((16.0, 9.0))),
    ("1:1", Some((1.0, 1.0))),
    ("4:3", Some((4.0, 3.0))),
    ("9:16", Some((9.0, 16.0))),
    ("YouTube (16:9)", Some((16.0, 9.0))),
    ("YouTube (9:16)", Some((9.0, 16.0))),
    ("TikTok (9:16)", Some((9.0, 16.0))),
    ("X Landscape (16:9)", Some((16.0, 9.0))),
    ("X Square (1:1)", Some((1.0, 1.0))),
    ("LinkedIn Landscape Wide (16:9)", Some((16.0, 9.0))),
    ("LinkedIn Landscape (4:3)", Some((4.0, 3.0))),
    ("LinkedIn Square (1:1)", Some((1.0, 1.0))),
    ("Facebook Horizontal (16:9)", Some((16.0, 9.0))),
    ("Facebook Vertical (4:5)", Some((4.0, 5.0))),
    ("Facebook Square (1:1)", Some((1.0, 1.0))),
    ("Instagram Landscape (16:9)", Some((16.0, 9.0))),
    ("Instagram Story (9:16)", Some((9.0, 16.0))),
    ("Instagram Square (1:1)", Some((1.0, 1.0))),
];

pub fn rgb(c: u32) -> (u8, u8, u8) {
    ((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn color(c: u32, a: f32) -> Color {
    let (r, g, b) = rgb(c);
    Color::from_rgba8(r, g, b, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Canvas aspect (w / h) for the project.
pub fn canvas_aspect(p: &Project) -> f32 {
    match RATIOS.get(p.settings.ratio).and_then(|r| r.1) {
        Some((w, h)) => w / h,
        None => p.width.max(1) as f32 / p.height.max(1) as f32,
    }
}

/// Canvas size fitting a height, with even sides.
pub fn canvas_size(p: &Project, height: u32) -> (u32, u32) {
    let a = canvas_aspect(p);
    let h = height.max(16) & !1;
    let w = ((h as f32 * a).round() as u32).max(16) & !1;
    (w, h)
}

pub fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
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

fn circle(cx: f32, cy: f32, r: f32) -> Option<Path> {
    PathBuilder::from_circle(cx, cy, r.max(0.1))
}

fn solid(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

/// Which picture the cache holds.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Image(usize),
    /// Clip index and the frame's time inside its file.
    Video(usize, f64),
}

/// Decoded-frame cache: one open reader per video clip, plus the last picture.
#[derive(Default)]
pub struct FrameCache {
    shown: Option<Shown>,
    pix: Option<Pixmap>,
    readers: Vec<Option<openloom_media::VideoReader>>,
}

impl FrameCache {
    /// The screen picture at recording time `t`, cropped to the recorded area.
    pub fn frame_at(&mut self, p: &Project, t: f64) -> Option<&Pixmap> {
        if p.screen.is_empty() {
            let image = p.image_at(t);
            if self.shown != Some(Shown::Image(image)) {
                self.pix = p.images.get(image).and_then(|bytes| decode(bytes));
                self.shown = Some(Shown::Image(image));
            }
            return self.pix.as_ref();
        }
        let (clip, local) = p.clip_at(t)?;
        if self.readers.len() < p.screen.len() {
            self.readers.resize_with(p.screen.len(), || None);
        }
        if self.readers[clip].is_none() {
            self.readers[clip] = p
                .clip_path(clip)
                .and_then(|path| openloom_media::VideoReader::open(&path).ok());
        }
        let frame = self.readers[clip].as_mut()?.frame_at(local).ok()??;
        let key = Shown::Video(clip, frame.t_ms);
        if self.shown != Some(key) {
            self.pix = to_pixmap(frame, p.crop);
            self.shown = Some(key);
        }
        self.pix.as_ref()
    }
}

/// Copy a decoded frame (or the cropped part of it) into a pixmap.
fn to_pixmap(f: &openloom_media::VideoFrame, crop: Option<Crop>) -> Option<Pixmap> {
    let (fw, fh) = (f.width as usize, f.height as usize);
    let (x0, y0, w, h) = match crop {
        Some(c) => {
            let x0 = ((c.x * fw as f32).round() as usize).min(fw.saturating_sub(1));
            let y0 = ((c.y * fh as f32).round() as usize).min(fh.saturating_sub(1));
            let w = ((c.w * fw as f32).round() as usize).clamp(1, fw - x0);
            let h = ((c.h * fh as f32).round() as usize).clamp(1, fh - y0);
            (x0, y0, w, h)
        }
        None => (0, 0, fw, fh),
    };
    let mut out = Vec::with_capacity(w * h * 4);
    for y in y0..y0 + h {
        let row = (y * fw + x0) * 4;
        out.extend_from_slice(f.rgba.get(row..row + w * 4)?);
    }
    Pixmap::from_vec(out, tiny_skia::IntSize::from_wh(w as u32, h as u32)?)
}

pub fn decode(bytes: &[u8]) -> Option<Pixmap> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Pixmap::from_vec(img.into_raw(), tiny_skia::IntSize::from_wh(w, h)?)
}

/// Where the recording sits on the canvas.
pub struct Layout {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
}

pub fn layout(p: &Project, cw: f32, ch: f32) -> Layout {
    let s = &p.settings;
    let pad = s.padding * cw.min(ch) * 1.6;
    let aw = (cw - 2.0 * pad).max(8.0);
    let ah = (ch - 2.0 * pad).max(8.0);
    let fa = p.width.max(1) as f32 / p.height.max(1) as f32;
    let (w, h) = if aw / ah > fa { (ah * fa, ah) } else { (aw, aw / fa) };
    Layout {
        x: (cw - w) / 2.0,
        y: (ch - h) / 2.0,
        w,
        h,
        radius: s.roundness * w.min(h),
    }
}

pub fn render(p: &Project, motion: &MotionTrack, cache: &mut FrameCache, t: f64, cw: u32, ch: u32) -> Option<Pixmap> {
    let s = &p.settings;
    let mut out = Pixmap::new(cw, ch)?;
    let (fw, fh) = (cw as f32, ch as f32);

    // 1. Background
    match s.background {
        Background::Gradient(i) => {
            let g = GRADIENTS[i.min(GRADIENTS.len() - 1)].1;
            let shader = LinearGradient::new(
                Point::from_xy(0.0, 0.0),
                Point::from_xy(fw, fh),
                vec![
                    GradientStop::new(0.0, color(g[0], 1.0)),
                    GradientStop::new(1.0, color(g[1], 1.0)),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap_or(Shader::SolidColor(color(g[0], 1.0)));
            let paint = Paint {
                shader,
                anti_alias: true,
                ..Default::default()
            };
            out.fill_rect(
                tiny_skia::Rect::from_xywh(0.0, 0.0, fw, fh)?,
                &paint,
                Transform::identity(),
                None,
            );
        }
        Background::Solid(i) => out.fill(color(SOLIDS[i.min(SOLIDS.len() - 1)], 1.0)),
    }

    let l = layout(p, fw, fh);
    let frame_path = rrect(l.x, l.y, l.w, l.h, l.radius)?;

    // 2. Shadow (strength 0..100)
    if s.shadow > 0.0 && s.padding > 0.0 {
        let spread = 0.035 * fw.min(fh);
        let layers = 14;
        for k in 0..layers {
            let f = k as f32 / layers as f32;
            let e = spread * f;
            let a = s.shadow / 100.0 * 0.07 * (1.0 - f);
            if let Some(sp) = rrect(
                l.x - e,
                l.y - e + spread * 0.35,
                l.w + 2.0 * e,
                l.h + 2.0 * e,
                l.radius + e,
            ) {
                out.fill_path(
                    &sp,
                    &solid(Color::from_rgba(0.0, 0.0, 0.0, a)?),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }

    // 3. Recording, through the zoom camera, clipped to the rounded frame
    let cam = motion.camera_at(t);
    let (iw, ih) = (p.width.max(1) as f32, p.height.max(1) as f32);
    let vw = iw / cam.scale;
    let vh = ih / cam.scale;
    let vx = cam.cx * iw - vw / 2.0;
    let vy = cam.cy * ih - vh / 2.0;
    let sx = l.w / vw;
    let sy = l.h / vh;
    let to_canvas = |nx: f32, ny: f32| (l.x + (nx * iw - vx) * sx, l.y + (ny * ih - vy) * sy);

    let mut mask = Mask::new(cw, ch)?;
    mask.fill_path(&frame_path, FillRule::Winding, true, Transform::identity());
    out.fill_path(
        &frame_path,
        &solid(Color::from_rgba8(22, 23, 26, 255)),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    if let Some(frame) = cache.frame_at(p, t) {
        // Stored images may be smaller than the recorded area (downscaled on capture).
        let kx = iw / frame.width() as f32;
        let ky = ih / frame.height() as f32;
        let tr = Transform::from_row(sx * kx, 0.0, 0.0, sy * ky, l.x - vx * sx, l.y - vy * sy);
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        out.draw_pixmap(0, 0, frame.as_ref(), &paint, tr, Some(&mask));
    }

    // 4. Inset border (insetColor #59FFFFFF)
    if s.inset > 0.0 {
        let wpx = s.inset * l.w.min(l.h);
        if let Some(ip) = rrect(
            l.x + wpx / 2.0,
            l.y + wpx / 2.0,
            l.w - wpx,
            l.h - wpx,
            (l.radius - wpx / 2.0).max(0.0),
        ) {
            let mut st = Stroke::default();
            st.width = wpx;
            out.stroke_path(
                &ip,
                &solid(Color::from_rgba8(255, 255, 255, 0x59)),
                &st,
                Transform::identity(),
                None,
            );
        }
    }

    // 5. Click effects (under the cursor), 600 ms each
    let unit = fh / 1080.0;
    let zoom_k = cam.scale.sqrt();
    const EFFECT_MS: f64 = 600.0;
    if s.click_effect != ClickEffect::None {
        for c in p.clicks.iter().filter(|c| t >= c.t_ms && t - c.t_ms < EFFECT_MS) {
            let k = ((t - c.t_ms) / EFFECT_MS) as f32;
            let (cxn, cyn) = motion.cursor_at(c.t_ms);
            let (x, y) = to_canvas(cxn, cyn);
            draw_effect(
                &mut out,
                s.click_effect,
                x,
                y,
                k,
                unit * zoom_k,
                Some(&mask),
                &frame_path,
                cw,
                ch,
            );
        }
    }

    // 6. Cursor
    if s.cursor_enabled && !p.mouse.is_empty() {
        let a = motion.cursor_alpha_at(t);
        if a > 0.02 {
            let (nx, ny) = motion.cursor_at(t);
            let (x, y) = to_canvas(nx, ny);
            let pressed = p.clicks.iter().any(|c| t >= c.t_ms && t - c.t_ms < 120.0);
            let size = unit * 11.0 * s.cursor_size * zoom_k * if pressed { 0.85 } else { 1.0 };
            draw_cursor(&mut out, x, y, size, a, Some(&mask));
        }
    }
    Some(out)
}

fn draw_cursor(out: &mut Pixmap, x: f32, y: f32, size: f32, alpha: f32, mask: Option<&Mask>) {
    // Arrow outline in 1/18 units.
    let pts = [
        (0.0, 0.0),
        (0.0, 15.5),
        (3.8, 12.0),
        (6.6, 18.0),
        (9.2, 16.9),
        (6.5, 11.0),
        (11.6, 11.0),
    ];
    let k = size / 18.0;
    let build = |dx: f32, dy: f32| {
        let mut pb = PathBuilder::new();
        pb.move_to(x + dx + pts[0].0 * k, y + dy + pts[0].1 * k);
        for &(px, py) in &pts[1..] {
            pb.line_to(x + dx + px * k, y + dy + py * k);
        }
        pb.close();
        pb.finish()
    };
    if let Some(sh) = build(size * 0.06, size * 0.1) {
        out.fill_path(
            &sh,
            &solid(Color::from_rgba(0.0, 0.0, 0.0, 0.3 * alpha).unwrap_or(Color::BLACK)),
            FillRule::Winding,
            Transform::identity(),
            mask,
        );
    }
    if let Some(path) = build(0.0, 0.0) {
        out.fill_path(
            &path,
            &solid(Color::from_rgba(0.06, 0.06, 0.07, alpha).unwrap_or(Color::BLACK)),
            FillRule::Winding,
            Transform::identity(),
            mask,
        );
        let mut st = Stroke::default();
        st.width = (size * 0.09).max(1.0);
        st.line_join = tiny_skia::LineJoin::Round;
        out.stroke_path(
            &path,
            &solid(Color::from_rgba(1.0, 1.0, 1.0, alpha).unwrap_or(Color::WHITE)),
            &st,
            Transform::identity(),
            mask,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_effect(
    out: &mut Pixmap,
    kind: ClickEffect,
    x: f32,
    y: f32,
    k: f32,
    unit: f32,
    mask: Option<&Mask>,
    frame_path: &Path,
    cw: u32,
    ch: u32,
) {
    let fade = 1.0 - k;
    let ease = 1.0 - (1.0 - k).powi(3); // EaseOut = 1 - (1 - t)^3 (AnimationTimingFunction)
    let blue = |a: f32| solid(Color::from_rgba(0.34, 0.52, 1.0, a.clamp(0.0, 1.0)).unwrap_or(Color::WHITE));
    let white = |a: f32| solid(Color::from_rgba(1.0, 1.0, 1.0, a.clamp(0.0, 1.0)).unwrap_or(Color::WHITE));
    let id = Transform::identity();
    match kind {
        ClickEffect::None => {}
        ClickEffect::Default => {
            if let Some(c) = circle(x, y, unit * (10.0 + 26.0 * ease)) {
                out.fill_path(&c, &blue(0.45 * fade), FillRule::Winding, id, mask);
            }
        }
        ClickEffect::Ripple => {
            for (i, delay) in [0.0f32, 0.25].iter().enumerate() {
                let kk = ((k - delay) / (1.0 - delay)).clamp(0.0, 1.0);
                if kk <= 0.0 {
                    continue;
                }
                let e = 1.0 - (1.0 - kk).powi(3);
                if let Some(c) = circle(x, y, unit * (8.0 + 44.0 * e)) {
                    let mut st = Stroke::default();
                    st.width = unit * (4.0 - i as f32);
                    out.stroke_path(&c, &white(0.9 * (1.0 - kk)), &st, id, mask);
                }
            }
        }
        ClickEffect::Ring => {
            if let Some(c) = circle(x, y, unit * (14.0 + 22.0 * ease)) {
                let mut st = Stroke::default();
                st.width = unit * 7.0 * fade + 1.0;
                out.stroke_path(&c, &blue(0.9 * fade), &st, id, mask);
            }
        }
        ClickEffect::Diffusion => {
            for r in 0..4 {
                let rr = unit * (12.0 + 70.0 * ease) * (1.0 - r as f32 * 0.18);
                if let Some(c) = circle(x, y, rr) {
                    out.fill_path(&c, &white(0.12 * fade), FillRule::Winding, id, mask);
                }
            }
        }
        ClickEffect::Spotlight => {
            let hole = unit * (120.0 - 40.0 * ease);
            let mut pb = PathBuilder::new();
            if let Some(r) = tiny_skia::Rect::from_xywh(0.0, 0.0, cw as f32, ch as f32) {
                pb.push_rect(r);
            }
            pb.push_circle(x, y, hole);
            if let Some(path) = pb.finish() {
                let a = 0.45 * (1.0 - (k * 2.0 - 1.0).abs().powi(2));
                let mut m2 = Mask::new(cw, ch);
                if let Some(m2) = m2.as_mut() {
                    m2.fill_path(frame_path, FillRule::Winding, true, id);
                }
                out.fill_path(
                    &path,
                    &solid(Color::from_rgba(0.0, 0.0, 0.0, a).unwrap_or(Color::BLACK)),
                    FillRule::EvenOdd,
                    id,
                    m2.as_ref(),
                );
            }
        }
        ClickEffect::Firework => {
            let cols = [
                0xFF0038FFu32,
                0xFFFF8A00,
                0xFFFFD600,
                0xFF00FFFF,
                0xFFFF00E5,
                0xFFCCFF00,
            ];
            for i in 0..12 {
                let ang = i as f32 / 12.0 * std::f32::consts::TAU;
                let r0 = unit * (6.0 + 30.0 * ease);
                let r1 = r0 + unit * 12.0 * fade;
                let mut pb = PathBuilder::new();
                pb.move_to(x + ang.cos() * r0, y + ang.sin() * r0);
                pb.line_to(x + ang.cos() * r1, y + ang.sin() * r1);
                if let Some(path) = pb.finish() {
                    let c = cols[i % cols.len()];
                    let mut st = Stroke::default();
                    st.width = unit * 3.0;
                    st.line_cap = tiny_skia::LineCap::Round;
                    out.stroke_path(&path, &solid(color(c & 0xFFFFFF, fade)), &st, id, mask);
                }
            }
        }
    }
}
