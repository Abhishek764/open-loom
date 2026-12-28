//! Where everything sits on the canvas at one moment, ready for the shader.

use bytemuck::{Pod, Zeroable};
use openloom_core::motion::{CameraState, MotionTrack};
use openloom_core::project::{
    Background, CameraBackground, CameraLayout, CameraSettings, CameraShape, ClickEffect, Crop, Project,
};

use crate::style::{canvas_rgb, GRADIENTS, RATIOS, SOLIDS};

/// How long a click effect plays.
const EFFECT_MS: f64 = 600.0;
/// How long the cursor looks pressed after a click.
const PRESS_MS: f64 = 120.0;
const MAX_CLICKS: usize = 8;
/// Motion blur covers the movement of this much time.
const SHUTTER_MS: f64 = 14.0;
const BLUR_SAMPLES: f32 = 12.0;
/// View movement (canvas share) too small to need motion blur.
const BLUR_THRESHOLD: f32 = 0.0008;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Uniforms {
    canvas: [f32; 4],
    bg0: [f32; 4],
    bg1: [f32; 4],
    frame: [f32; 4],
    frame_style: [f32; 4],
    view: [f32; 4],
    view_prev: [f32; 4],
    crop: [f32; 4],
    cursor: [f32; 4],
    effect: [f32; 4],
    clicks: [[f32; 4]; MAX_CLICKS],
    cam: [f32; 4],
    cam_style: [f32; 4],
    cam_fit: [f32; 4],
    cam_bg0: [f32; 4],
    cam_bg1: [f32; 4],
    backdrop_fit: [f32; 4],
}

/// A rounded rectangle on the canvas, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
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
    let h = height.max(16) & !1;
    let w = ((h as f32 * canvas_aspect(p)).round() as u32).max(16) & !1;
    (w, h)
}

/// Where the recording sits on the canvas.
pub fn layout(p: &Project, cw: f32, ch: f32) -> Layout {
    let s = &p.settings;
    let pad = s.padding * cw.min(ch) * 1.6;
    let aw = (cw - 2.0 * pad).max(8.0);
    let ah = (ch - 2.0 * pad).max(8.0);
    let aspect = p.width.max(1) as f32 / p.height.max(1) as f32;
    let (w, h) = if aw / ah > aspect {
        (ah * aspect, ah)
    } else {
        (aw, aw / aspect)
    };
    Layout {
        x: (cw - w) / 2.0,
        y: (ch - h) / 2.0,
        w,
        h,
        radius: s.roundness * w.min(h),
    }
}

/// Where the camera sits on the canvas; `None` when it is hidden.
/// `aspect` is the camera picture's own width / height.
pub fn camera_layout(c: &CameraSettings, aspect: f32, cw: f32, ch: f32) -> Option<Layout> {
    match c.layout {
        CameraLayout::Hidden => None,
        CameraLayout::Full => Some(Layout {
            x: 0.0,
            y: 0.0,
            w: cw,
            h: ch,
            radius: 0.0,
        }),
        CameraLayout::Bubble => {
            let h = c.size * cw.min(ch);
            let (w, radius) = match (&c.background, c.shape) {
                // A cut-out person has no frame around them.
                (CameraBackground::Remove, _) => (h * aspect, 0.0),
                (_, CameraShape::Circle) => (h, h / 2.0),
                (_, CameraShape::Rounded) => (h * 4.0 / 3.0, h * 0.18),
                (_, CameraShape::Square) => (h, h * 0.06),
            };
            // Keep the whole shape on the canvas.
            let place =
                |centre: f32, size: f32, room: f32| (centre * room - size / 2.0).clamp(0.0, (room - size).max(0.0));
            Some(Layout {
                x: place(c.x, w, cw),
                y: place(c.y, h, ch),
                w,
                h,
                radius,
            })
        }
    }
}

/// Share of a picture that shows when it is scaled to cover a box.
fn cover_fit(picture: f32, shape: f32) -> [f32; 2] {
    if picture > shape {
        [shape / picture, 1.0]
    } else {
        [1.0, picture / shape]
    }
}

fn rgba(c: u32) -> [f32; 4] {
    let (r, g, b) = canvas_rgb(c);
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
}

fn gradient(i: usize) -> ([f32; 4], [f32; 4]) {
    let [a, b] = GRADIENTS[i.min(GRADIENTS.len() - 1)].1;
    (rgba(a), rgba(b))
}

fn plain(i: usize) -> ([f32; 4], [f32; 4]) {
    let c = rgba(SOLIDS[i.min(SOLIDS.len() - 1)]);
    (c, c)
}

/// Sizes of the pictures loaded right now.
#[derive(Clone, Copy, Default)]
pub(crate) struct Pictures {
    pub screen: Option<(u32, u32)>,
    pub camera: Option<(u32, u32)>,
    pub has_matte: bool,
    pub backdrop: Option<(u32, u32)>,
}

pub(crate) fn uniforms(p: &Project, m: &MotionTrack, t: f64, size: (u32, u32), pics: Pictures, bgr: bool) -> Uniforms {
    let s = &p.settings;
    let (cw, ch) = (size.0 as f32, size.1 as f32);
    let (bg0, bg1) = match s.background {
        Background::Gradient(i) => gradient(i),
        Background::Solid(i) => plain(i),
    };
    let camera_full = pics.camera.is_some() && s.camera.layout == CameraLayout::Full;
    let mut u = Uniforms {
        canvas: [cw, ch, f32::from(camera_full), f32::from(bgr)],
        bg0,
        bg1,
        ..Default::default()
    };
    recording(&mut u, p, m, t, (cw, ch), pics);
    if let Some((w, h)) = pics.camera {
        camera(&mut u, &s.camera, w as f32 / h.max(1) as f32, (cw, ch), pics);
    }
    u
}

fn recording(u: &mut Uniforms, p: &Project, m: &MotionTrack, t: f64, (cw, ch): (f32, f32), pics: Pictures) {
    let s = &p.settings;
    let l = layout(p, cw, ch);
    let view = m.camera_at(t);
    let crop = p.crop.unwrap_or(Crop {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    });
    u.frame = [l.x, l.y, l.w, l.h];
    let shadow = if s.padding > 0.0 { s.shadow / 100.0 * 0.6 } else { 0.0 };
    u.frame_style = [l.radius, shadow, 0.045 * cw.min(ch), s.inset * l.w.min(l.h)];
    let shown_px = pics.screen.map_or(1.0, |(w, _)| w as f32 * crop.w);
    u.view = [view.cx, view.cy, view.scale, shown_px / (l.w * view.scale).max(1.0)];
    let before = m.camera_at((t - SHUTTER_MS).max(0.0));
    let samples = if s.motion_blur && moved(view, before) {
        BLUR_SAMPLES
    } else {
        1.0
    };
    u.view_prev = [before.cx, before.cy, before.scale, samples];
    u.crop = [crop.x, crop.y, crop.w, crop.h];

    let to_canvas = |(nx, ny): (f32, f32)| {
        [
            l.x + ((nx - view.cx) * view.scale + 0.5) * l.w,
            l.y + ((ny - view.cy) * view.scale + 0.5) * l.h,
        ]
    };
    let unit = ch / 1080.0;
    let zoom_k = view.scale.sqrt();
    let mut count = 0;
    if s.click_effect != ClickEffect::None {
        for c in p
            .clicks
            .iter()
            .filter(|c| t >= c.t_ms && t - c.t_ms < EFFECT_MS)
            .take(MAX_CLICKS)
        {
            let [x, y] = to_canvas(m.cursor_at(c.t_ms));
            u.clicks[count] = [x, y, ((t - c.t_ms) / EFFECT_MS) as f32, 0.0];
            count += 1;
        }
    }
    u.effect = [s.click_effect as u32 as f32, count as f32, unit * zoom_k, 0.0];
    if s.cursor_enabled && !p.mouse.is_empty() {
        let [x, y] = to_canvas(m.cursor_at(t));
        let size = unit * 11.0 * s.cursor_size * zoom_k * press_scale(p, t);
        u.cursor = [x, y, size, m.cursor_alpha_at(t)];
    }
}

fn moved(a: CameraState, b: CameraState) -> bool {
    (a.cx - b.cx).abs() + (a.cy - b.cy).abs() + (a.scale - b.scale).abs() > BLUR_THRESHOLD
}

/// The cursor dips to 85 % and eases back when a button is pressed.
fn press_scale(p: &Project, t: f64) -> f32 {
    let i = p.clicks.partition_point(|c| c.t_ms <= t);
    let Some(last) = i.checked_sub(1).and_then(|i| p.clicks.get(i)) else {
        return 1.0;
    };
    let k = ((t - last.t_ms) / (PRESS_MS * 2.0)).clamp(0.0, 1.0) as f32;
    1.0 - 0.15 * (k * std::f32::consts::PI).sin()
}

fn camera(u: &mut Uniforms, c: &CameraSettings, aspect: f32, (cw, ch): (f32, f32), pics: Pictures) {
    let Some(l) = camera_layout(c, aspect, cw, ch) else {
        return;
    };
    let (mode, (bg0, bg1)) = match &c.background {
        // Until the person has been found, show the plain picture rather than a wrong cut-out.
        _ if !pics.has_matte => (0.0, plain(0)),
        CameraBackground::Original => (0.0, plain(0)),
        CameraBackground::Blur => (1.0, plain(0)),
        CameraBackground::Remove => (2.0, plain(0)),
        CameraBackground::Gradient(i) => (3.0, gradient(*i)),
        CameraBackground::Solid(i) => (3.0, plain(*i)),
        CameraBackground::Image(_) if pics.backdrop.is_some() => (4.0, plain(0)),
        CameraBackground::Image(_) => (3.0, gradient(0)),
    };
    let framed = c.layout == CameraLayout::Bubble && c.background != CameraBackground::Remove;
    let shadow = if framed { c.shadow / 100.0 * 0.6 } else { 0.0 };
    let shape = l.w / l.h;
    let fit = cover_fit(aspect, shape);
    u.cam = [l.x + l.w / 2.0, l.y + l.h / 2.0, l.w / 2.0, l.h / 2.0];
    u.cam_style = [l.radius, shadow, f32::from(c.mirror), mode];
    u.cam_fit = [fit[0], fit[1], c.blur.clamp(0.0, 1.0), 1.0];
    u.cam_bg0 = bg0;
    u.cam_bg1 = bg1;
    if let Some((w, h)) = pics.backdrop {
        let f = cover_fit(w as f32 / h.max(1) as f32, shape);
        u.backdrop_fit = [f[0], f[1], 0.0, 0.0];
    }
}
