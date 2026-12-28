//! The round live-camera window that floats over the desktop while recording. It is hidden from
//! the screen recording, because the camera is recorded as its own track.

use crate::capture;
use egui::{vec2, Color32, Pos2, Rect, Sense, ViewportBuilder, ViewportCommand, ViewportId};
use openloom_capture::camera::CameraFeed;

const TITLE: &str = "Open Loom Camera";
/// Diameters a double-click cycles through.
const SIZES: [f32; 3] = [180.0, 260.0, 360.0];
const EDGE_GAP: f32 = 40.0;
/// Room for the taskbar.
const BOTTOM_GAP: f32 = 80.0;

/// Where the bubble is on the desktop, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub centre: (f32, f32),
    pub diameter: f32,
}

#[derive(Default)]
pub struct Bubble {
    texture: Option<egui::TextureHandle>,
    shown_frame: Option<f64>,
    size: usize,
    /// Window size the round shape was last cut for.
    cut_for: Option<egui::Vec2>,
    pub spot: Option<Spot>,
}

impl Bubble {
    /// Show the window for this pass. Skipping a pass closes it; call [`Bubble::closed`] then.
    pub fn show(&mut self, ctx: &egui::Context, feed: &CameraFeed) {
        let d = SIZES[self.size];
        let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
        let mut builder = ViewportBuilder::default()
            .with_title(TITLE)
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_active(false)
            .with_always_on_top()
            .with_inner_size([d, d]);
        if self.cut_for.is_none() {
            builder = builder.with_position(Pos2::new(EDGE_GAP, monitor.y - d - BOTTOM_GAP));
        }
        ctx.show_viewport_immediate(ViewportId::from_hash_of(TITLE), builder, |ctx, _| {
            self.window(ctx, feed)
        });
    }

    /// Forget the closed window, so the next one is set up afresh.
    pub fn closed(&mut self) {
        self.cut_for = None;
    }

    fn window(&mut self, ctx: &egui::Context, feed: &CameraFeed) {
        if let Some(f) = feed.latest().filter(|f| self.shown_frame != Some(f.t_ms)) {
            self.shown_frame = Some(f.t_ms);
            let img = egui::ColorImage::from_rgba_unmultiplied([f.width as usize, f.height as usize], &f.rgba);
            match &mut self.texture {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => self.texture = Some(ctx.load_texture("bubble", img, egui::TextureOptions::LINEAR)),
            }
        }
        let size = ctx.screen_rect().size();
        if self.cut_for != Some(size) {
            self.cut_for = Some(size);
            capture::make_round(TITLE);
            capture::exclude_from_capture(TITLE, true);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(Color32::BLACK))
            .show(ctx, |ui| {
                let r = ui.max_rect();
                let resp = ui
                    .interact(r, ui.id().with("drag"), Sense::click_and_drag())
                    .on_hover_cursor(egui::CursorIcon::Grab);
                if let Some(t) = &self.texture {
                    // The middle square, mirrored: people expect to see themselves as in a mirror.
                    let [w, h] = t.size();
                    let k = (h as f32 / w.max(1) as f32).min(1.0) / 2.0;
                    let uv = Rect::from_min_max(Pos2::new(0.5 + k, 0.0), Pos2::new(0.5 - k, 1.0));
                    ui.painter().image(t.id(), r, uv, Color32::WHITE);
                }
                if resp.double_clicked() {
                    self.size = (self.size + 1) % SIZES.len();
                } else if resp.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
            });
        let ppp = ctx.pixels_per_point();
        if let Some(r) = ctx.input(|i| i.viewport().outer_rect) {
            self.spot = Some(Spot {
                centre: (r.center().x * ppp, r.center().y * ppp),
                diameter: r.height() * ppp,
            });
        }
    }
}

/// Place the recorded camera where its bubble floated over the recorded area.
/// `None` when the bubble was outside it.
pub fn place(spot: Spot, area: (i32, i32, i32, i32)) -> Option<(f32, f32, f32)> {
    let (x, y, w, h) = (area.0 as f32, area.1 as f32, area.2.max(1) as f32, area.3.max(1) as f32);
    let (cx, cy) = ((spot.centre.0 - x) / w, (spot.centre.1 - y) / h);
    let inside = (0.0..=1.0).contains(&cx) && (0.0..=1.0).contains(&cy);
    inside.then(|| (cx, cy, (spot.diameter / w.min(h)).clamp(0.1, 0.6)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPOT: Spot = Spot {
        centre: (300.0, 900.0),
        diameter: 270.0,
    };

    #[test]
    fn the_camera_lands_where_its_bubble_was() {
        let (x, y, size) = place(SPOT, (0, 0, 1920, 1080)).unwrap();
        assert!((x - 0.15625).abs() < 1e-4 && (y - 0.8333).abs() < 1e-3 && (size - 0.25).abs() < 1e-4);
    }

    #[test]
    fn a_bubble_outside_the_recorded_area_does_not_count() {
        assert_eq!(place(SPOT, (800, 0, 640, 480)), None);
    }
}
