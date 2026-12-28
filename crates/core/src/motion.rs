//! Spring-driven cursor and camera (zoom) motion, precomputed on a fixed time step.
//!
//! Springs are described by how they feel rather than by raw physics constants:
//! `response` is roughly how long a move takes (seconds) and `damping_ratio` says
//! whether it overshoots (< 1), lands exactly (= 1) or creeps in (> 1).

use crate::project::Project;
use serde::{Deserialize, Serialize};

/// Precompute step for the motion track, in milliseconds (one 120 fps frame).
/// Times between steps are interpolated, so any frame rate plays evenly.
pub const STEP_MS: f64 = 1000.0 / 120.0;
/// Longest integration step. Larger steps are split so fast springs stay stable.
const MAX_SUBSTEP_S: f32 = 0.004;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringParams {
    /// Seconds a move roughly takes.
    pub response: f32,
    /// 1.0 lands without overshoot; below 1 bounces, above 1 is sluggish.
    pub damping_ratio: f32,
}

impl SpringParams {
    /// Stiffness for a unit mass.
    pub fn stiffness(self) -> f32 {
        let w = std::f32::consts::TAU / self.response.max(0.01);
        w * w
    }
    /// Damping coefficient for a unit mass.
    pub fn damping(self) -> f32 {
        2.0 * self.damping_ratio.max(0.0) * std::f32::consts::TAU / self.response.max(0.01)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotionPreset {
    Gentle,
    Smooth,
    Snappy,
    Rapid,
    Custom,
}

impl MotionPreset {
    pub const ALL: [MotionPreset; 5] = [
        MotionPreset::Gentle,
        MotionPreset::Smooth,
        MotionPreset::Snappy,
        MotionPreset::Rapid,
        MotionPreset::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MotionPreset::Gentle => "Gentle",
            MotionPreset::Smooth => "Smooth",
            MotionPreset::Snappy => "Snappy",
            MotionPreset::Rapid => "Rapid",
            MotionPreset::Custom => "Custom",
        }
    }

    /// The spring for this preset; `custom` is used only by [`MotionPreset::Custom`].
    pub fn spring(self, custom: SpringParams) -> SpringParams {
        match self {
            MotionPreset::Gentle => SpringParams {
                response: 0.9,
                damping_ratio: 1.0,
            },
            MotionPreset::Smooth => SpringParams {
                response: 0.6,
                damping_ratio: 0.95,
            },
            MotionPreset::Snappy => SpringParams {
                response: 0.32,
                damping_ratio: 0.9,
            },
            MotionPreset::Rapid => SpringParams {
                response: 0.15,
                damping_ratio: 1.0,
            },
            MotionPreset::Custom => custom,
        }
    }
}

/// One-dimensional damped spring with unit mass.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
}

impl Spring {
    pub fn at(x: f32) -> Spring {
        Spring { x, v: 0.0 }
    }

    /// Advance by `dt` seconds towards `target` (semi-implicit Euler, sub-stepped).
    pub fn step(&mut self, target: f32, p: SpringParams, dt: f32) {
        let (k, c) = (p.stiffness(), p.damping());
        let n = (dt / MAX_SUBSTEP_S).ceil().max(1.0) as usize;
        let h = dt / n as f32;
        for _ in 0..n {
            let a = -k * (self.x - target) - c * self.v;
            self.v += a * h;
            self.x += self.v * h;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraState {
    /// Zoom factor (1 = whole frame).
    pub scale: f32,
    /// Centre of the view, normalised.
    pub cx: f32,
    pub cy: f32,
    /// How fast the view moves (normalised units per second); drives motion blur.
    pub speed: f32,
}

pub struct MotionTrack {
    pub cursor: Vec<(f32, f32)>,
    pub camera: Vec<CameraState>,
    pub cursor_alpha: Vec<f32>,
}

impl MotionTrack {
    /// The two steps around time `t` and how far between them it lies.
    fn around(&self, t: f64) -> (usize, usize, f32) {
        let last = self.cursor.len().saturating_sub(1);
        let pos = (t / STEP_MS).clamp(0.0, last as f64);
        let i = pos as usize;
        (i, (i + 1).min(last), (pos - i as f64) as f32)
    }
    pub fn cursor_at(&self, t: f64) -> (f32, f32) {
        let (i, j, k) = self.around(t);
        match (self.cursor.get(i), self.cursor.get(j)) {
            (Some(a), Some(b)) => (lerp(a.0, b.0, k), lerp(a.1, b.1, k)),
            _ => (0.5, 0.5),
        }
    }
    pub fn camera_at(&self, t: f64) -> CameraState {
        let (i, j, k) = self.around(t);
        match (self.camera.get(i), self.camera.get(j)) {
            (Some(a), Some(b)) => CameraState {
                scale: lerp(a.scale, b.scale, k),
                cx: lerp(a.cx, b.cx, k),
                cy: lerp(a.cy, b.cy, k),
                speed: lerp(a.speed, b.speed, k),
            },
            _ => CameraState {
                scale: 1.0,
                cx: 0.5,
                cy: 0.5,
                speed: 0.0,
            },
        }
    }
    pub fn cursor_alpha_at(&self, t: f64) -> f32 {
        let (i, j, k) = self.around(t);
        match (self.cursor_alpha.get(i), self.cursor_alpha.get(j)) {
            (Some(a), Some(b)) => lerp(*a, *b, k),
            _ => 1.0,
        }
    }
}

fn lerp(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

/// Keep the zoomed view inside the frame.
pub fn clamp_center(c: f32, scale: f32) -> f32 {
    let half = 0.5 / scale.max(1.0);
    c.clamp(half, 1.0 - half)
}

/// Part of the zoomed view's half-size the cursor may roam before the camera follows.
const FOLLOW_FREE_ZONE: f32 = 0.55;

/// Time constant of the idle cursor's fade, in seconds.
const CURSOR_FADE_S: f32 = 0.075;

pub fn compute(project: &Project) -> MotionTrack {
    let s = &project.settings;
    let dur = project.duration();
    let n = (dur / STEP_MS).ceil() as usize + 2;
    let dt = (STEP_MS / 1000.0) as f32;
    let base = s.cursor_motion.spring(s.cursor_spring);
    // Smoothness 0..1 stretches the cursor spring from 0.4x to 2x its response.
    let cursor_p = SpringParams {
        response: base.response * (0.4 + 1.6 * s.cursor_smoothness.clamp(0.0, 1.0)),
        ..base
    };
    let zoom_p = s.zoom_motion.spring(s.zoom_spring);

    let mut cursor = Vec::with_capacity(n);
    let mut camera = Vec::with_capacity(n);
    let mut cursor_alpha = Vec::with_capacity(n);

    let (mx0, my0) = project.raw_mouse_at(0.0);
    let (mut sx, mut sy) = (Spring::at(mx0), Spring::at(my0));
    let (mut zs, mut zx, mut zy) = (Spring::at(1.0), Spring::at(0.5), Spring::at(0.5));
    let mut follow = (0.5f32, 0.5f32);
    let mut last_move_t = 0.0f64;
    let mut last_raw = (mx0, my0);
    let mut alpha = 1.0f32;

    for i in 0..n {
        let t = i as f64 * STEP_MS;
        let raw = project.raw_mouse_at(t);
        if (raw.0 - last_raw.0).abs() > 1e-4 || (raw.1 - last_raw.1).abs() > 1e-4 {
            last_move_t = t;
        }
        last_raw = raw;
        let pos = if s.smooth_cursor {
            sx.step(raw.0, cursor_p, dt);
            sy.step(raw.1, cursor_p, dt);
            (sx.x, sy.x)
        } else {
            sx = Spring::at(raw.0);
            sy = Spring::at(raw.1);
            raw
        };
        cursor.push(pos);

        let idle = s.hide_idle_cursor && (t - last_move_t) / 1000.0 > s.idle_hide_s as f64;
        let target_a = if idle { 0.0 } else { 1.0 };
        alpha += (target_a - alpha) * (1.0 - (-dt / CURSOR_FADE_S).exp());
        cursor_alpha.push(alpha);

        let seg = project
            .zooms
            .iter()
            .find(|z| z.enabled && t >= z.start_ms && t < z.end_ms);
        let (ts, tx, ty) = match seg {
            Some(z) => {
                let level = z.level.max(1.0);
                match z.manual {
                    Some((mx, my)) => (level, mx, my),
                    None => {
                        let free = 0.5 / level * FOLLOW_FREE_ZONE;
                        if (pos.0 - follow.0).abs() > free {
                            follow.0 = pos.0 - free * (pos.0 - follow.0).signum();
                        }
                        if (pos.1 - follow.1).abs() > free {
                            follow.1 = pos.1 - free * (pos.1 - follow.1).signum();
                        }
                        if zs.x < 1.05 {
                            follow = pos;
                        }
                        (level, follow.0, follow.1)
                    }
                }
            }
            None => {
                follow = pos;
                (1.0, 0.5, 0.5)
            }
        };
        let tx = clamp_center(tx, ts);
        let ty = clamp_center(ty, ts);
        let (px, py) = (zx.x, zy.x);
        zs.step(ts, zoom_p, dt);
        zx.step(tx, zoom_p, dt);
        zy.step(ty, zoom_p, dt);
        let scale = zs.x.max(1.0);
        let speed = (((zx.x - px).powi(2) + (zy.x - py).powi(2)).sqrt() / dt) + zs.v.abs() * 0.2;
        camera.push(CameraState {
            scale,
            cx: clamp_center(zx.x, scale),
            cy: clamp_center(zy.x, scale),
            speed,
        });
    }
    MotionTrack {
        cursor,
        camera,
        cursor_alpha,
    }
}
