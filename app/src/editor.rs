//! The editor: live preview, settings panels, timeline with trim and zoom segments, export.

use crate::export::{self, Format, Quality};
use crate::render::{self, FrameCache, GRADIENTS, RATIOS, SOLIDS};
use crate::theme::*;
use egui::{vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind};
use openloom_core::motion::{self, MotionPreset, MotionTrack, SpringParams};
use openloom_core::project::{auto_zooms, Background, ClickEffect, Project, ZoomSegment};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Background,
    Cursor,
    Animations,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Seek,
    TrimStart,
    TrimEnd,
    ZoomMove(usize, f64),
    ZoomStart(usize),
    ZoomEnd(usize),
}

struct ExportDialog {
    format: Format,
    resolution: usize,
    fps: u32,
    quality: Quality,
    name: String,
    folder: std::path::PathBuf,
}

pub struct Editor {
    project: Project,
    motion: MotionTrack,
    key: String,
    cache: FrameCache,
    tex: Option<egui::TextureHandle>,
    shown: Option<(f64, String, [usize; 2])>,
    t: f64,
    playing: bool,
    last_tick: Instant,
    tab: Tab,
    selected: Option<usize>,
    manual_pick: bool,
    px_per_s: Option<f32>,
    drag: Drag,
    dialog: Option<ExportDialog>,
    job: Option<export::Job>,
    message: Option<String>,
}

fn key_of(p: &Project) -> String {
    let z = serde_json::to_string(&p.zooms).unwrap_or_default();
    let s = serde_json::to_string(&p.settings).unwrap_or_default();
    format!("{s}{z}")
}

fn fmt_time(ms: f64) -> String {
    let ms = ms.max(0.0) as u64;
    format!("{:02}:{:02}.{}", ms / 60_000, ms / 1000 % 60, ms / 100 % 10)
}

impl Editor {
    pub fn new(project: Project) -> Self {
        let motion = motion::compute(&project);
        let key = key_of(&project);
        let t = project.trim_start;
        Editor {
            project,
            motion,
            key,
            cache: FrameCache::default(),
            tex: None,
            shown: None,
            t,
            playing: false,
            last_tick: Instant::now(),
            tab: Tab::Background,
            selected: None,
            manual_pick: false,
            px_per_s: None,
            drag: Drag::None,
            dialog: None,
            job: None,
            message: None,
        }
    }

    pub fn seek(&mut self, ms: f64) {
        self.t = ms.clamp(self.project.trim_start, self.project.trim_end);
    }

    fn save(&mut self) {
        if let Some(folder) = self.project.folder.clone() {
            let _ = self.project.save(&folder);
        }
    }

    /// Returns true when the person wants to go back to the recorder.
    pub fn ui(&mut self, ctx: &egui::Context) -> bool {
        let mut back = false;
        // Clock
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f64() * 1000.0;
        self.last_tick = now;
        if self.playing {
            self.t += dt;
            if self.t >= self.project.trim_end {
                self.t = self.project.trim_end;
                self.playing = false;
            }
        }
        let typing = ctx.wants_keyboard_input();
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::Space)) {
            self.toggle_play();
        }
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
            if let Some(i) = self.selected.take() {
                if i < self.project.zooms.len() {
                    self.project.zooms.remove(i);
                }
            }
        }

        let k = key_of(&self.project);
        if k != self.key {
            self.motion = motion::compute(&self.project);
            self.key = k;
        }

        // Top bar
        egui::TopBottomPanel::top("ed-top")
            .exact_height(50.0)
            .frame(
                egui::Frame::default()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    if ui.button("+ New Recording").clicked() {
                        self.save();
                        back = true;
                    }
                    ui.separator();
                    ui.label(RichText::new(&self.project.name).strong());
                    ui.label(RichText::new(format!("{}×{}", self.project.width, self.project.height)).color(MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let exp = ui.add(
                            egui::Button::new(RichText::new("Export").strong().color(Color32::WHITE))
                                .fill(ACCENT)
                                .min_size(vec2(96.0, 32.0)),
                        );
                        if exp.clicked() && self.job.is_none() {
                            self.open_export_dialog();
                        }
                        if self.project.folder.is_some() && ui.button("Save").clicked() {
                            self.save();
                            self.message = Some("Project saved.".into());
                        }
                    });
                });
            });

        // Settings panel
        egui::SidePanel::right("ed-side")
            .exact_width(330.0)
            .resizable(false)
            .frame(
                egui::Frame::default()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(14, 12)),
            )
            .show(ctx, |ui| {
                if self.selected.is_some() {
                    self.zoom_panel(ui);
                } else {
                    ui.horizontal(|ui| {
                        for (t, label) in [
                            (Tab::Background, "Background"),
                            (Tab::Cursor, "Cursor"),
                            (Tab::Animations, "Animations"),
                        ] {
                            if ui
                                .selectable_label(self.tab == t, RichText::new(label).size(14.0))
                                .clicked()
                            {
                                self.tab = t;
                            }
                        }
                    });
                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                        Tab::Background => self.background_panel(ui),
                        Tab::Cursor => self.cursor_panel(ui),
                        Tab::Animations => self.motion_panel(ui),
                    });
                }
            });

        // Timeline
        egui::TopBottomPanel::bottom("ed-timeline")
            .exact_height(214.0)
            .frame(
                egui::Frame::default()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| self.timeline(ui));

        // Preview
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(BG).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| self.preview(ui));

        self.export_ui(ctx);
        back
    }

    fn toggle_play(&mut self) {
        if !self.playing && self.t >= self.project.trim_end - 1.0 {
            self.t = self.project.trim_start;
        }
        self.playing = !self.playing;
        self.last_tick = Instant::now();
    }

    // ---------------- preview ----------------

    fn preview(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_rect_before_wrap();
        let aspect = render::canvas_aspect(&self.project);
        let (w, h) = if avail.width() / avail.height().max(1.0) > aspect {
            (avail.height() * aspect, avail.height())
        } else {
            (avail.width(), avail.width() / aspect)
        };
        let rect = Rect::from_center_size(avail.center(), vec2(w, h));
        let ppp = ui.ctx().pixels_per_point();
        let px_h = ((h * ppp) as u32).clamp(64, 1080);
        let (cw, ch) = render::canvas_size(&self.project, px_h);
        let want = (self.t, self.key.clone(), [cw as usize, ch as usize]);
        if self.shown.as_ref() != Some(&want) {
            if let Some(pix) = render::render(&self.project, &self.motion, &mut self.cache, self.t, cw, ch) {
                let img = egui::ColorImage::from_rgba_premultiplied([cw as usize, ch as usize], pix.data());
                match &mut self.tex {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => self.tex = Some(ui.ctx().load_texture("preview", img, egui::TextureOptions::LINEAR)),
                }
                self.shown = Some(want);
            }
        }
        let resp = ui.allocate_rect(rect, Sense::click());
        if let Some(t) = &self.tex {
            ui.painter().image(
                t.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        if self.manual_pick {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(4),
                Stroke::new(2.0_f32, ZOOM),
                StrokeKind::Outside,
            );
            ui.painter().text(
                rect.center_top() + vec2(0.0, 18.0),
                Align2::CENTER_CENTER,
                "Click the spot to zoom into",
                FontId::proportional(15.0),
                Color32::WHITE,
            );
            if resp.clicked() {
                if let (Some(pos), Some(i)) = (resp.interact_pointer_pos(), self.selected) {
                    // Map the click back through layout and current camera to the recording.
                    let l = render::layout(&self.project, rect.width(), rect.height());
                    let cam = self.motion.camera_at(self.t);
                    let fx = ((pos.x - rect.min.x - l.x) / l.w).clamp(0.0, 1.0);
                    let fy = ((pos.y - rect.min.y - l.y) / l.h).clamp(0.0, 1.0);
                    let nx = cam.cx + (fx - 0.5) / cam.scale;
                    let ny = cam.cy + (fy - 0.5) / cam.scale;
                    if let Some(z) = self.project.zooms.get_mut(i) {
                        z.manual = Some((nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0)));
                    }
                    self.manual_pick = false;
                }
            }
        }
    }

    // ---------------- side panels ----------------

    fn background_panel(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.project.settings;
        section(ui, "Canvas Size");
        egui::ComboBox::from_id_salt("ratio")
            .width(290.0)
            .selected_text(RATIOS[s.ratio].0)
            .show_ui(ui, |ui| {
                for (i, r) in RATIOS.iter().enumerate() {
                    ui.selectable_value(&mut s.ratio, i, r.0);
                }
            });
        section(ui, "Background");
        ui.label(RichText::new("Gradient").color(MUTED));
        let cur = s.background;
        if let Some(i) = swatches(
            ui,
            GRADIENTS.len(),
            |i| GRADIENTS[i].1,
            |i| cur == Background::Gradient(i),
        ) {
            s.background = Background::Gradient(i);
        }
        ui.label(RichText::new("Color").color(MUTED));
        if let Some(i) = swatches(
            ui,
            SOLIDS.len(),
            |i| [SOLIDS[i], SOLIDS[i]],
            |i| cur == Background::Solid(i),
        ) {
            s.background = Background::Solid(i);
        }
        section(ui, "Style");
        labeled_slider(ui, "Padding", &mut s.padding, 0.0..=0.2, 0.06);
        labeled_slider(ui, "Roundness", &mut s.roundness, 0.0..=0.15, 0.03);
        labeled_slider(ui, "Shadow", &mut s.shadow, 0.0..=100.0, 40.0);
        labeled_slider(ui, "Inset", &mut s.inset, 0.0..=0.05, 0.0);
    }

    fn cursor_panel(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.project.settings;
        ui.checkbox(&mut s.cursor_enabled, "Show cursor");
        section(ui, "Cursor Size");
        labeled_slider(ui, "Size", &mut s.cursor_size, 1.0..=8.0, 2.5);
        section(ui, "Click Effect");
        ui.horizontal_wrapped(|ui| {
            for e in ClickEffect::ALL {
                if ui.selectable_label(s.click_effect == e, e.label()).clicked() {
                    s.click_effect = e;
                }
            }
        });
        section(ui, "Smoothing");
        ui.checkbox(&mut s.smooth_cursor, "Smooth cursor")
            .on_hover_text("Turns shaky mouse movement into a smooth path.");
        ui.add_enabled_ui(s.smooth_cursor, |ui| {
            labeled_slider(ui, "Smoothness", &mut s.cursor_smoothness, 0.0..=1.0, 0.5);
        });
        ui.checkbox(&mut s.hide_idle_cursor, "Hide when idle");
        ui.add_enabled_ui(s.hide_idle_cursor, |ui| {
            labeled_slider(ui, "Idle (s)", &mut s.idle_hide_s, 1.0..=10.0, 2.5);
        });
    }

    fn motion_panel(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.project.settings;
        section(ui, "Cursor Motion");
        preset_row(ui, "cm", &mut s.cursor_motion);
        if s.cursor_motion == MotionPreset::Custom {
            spring_sliders(ui, &mut s.cursor_spring);
        }
        section(ui, "Zoom Motion");
        preset_row(ui, "zm", &mut s.zoom_motion);
        if s.zoom_motion == MotionPreset::Custom {
            spring_sliders(ui, &mut s.zoom_spring);
        }
        ui.add_space(10.0);
        section(ui, "Auto zoom");
        ui.label(RichText::new("Zooms are placed where you clicked. Rebuild them after big trims.").color(MUTED));
        if ui.button("Rebuild auto zooms from clicks").clicked() {
            let d = self.project.duration();
            self.project.zooms = auto_zooms(&self.project.clicks, d, 2.0);
            self.selected = None;
        }
    }

    fn zoom_panel(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.selected else { return };
        if i >= self.project.zooms.len() {
            self.selected = None;
            return;
        }
        let mut close = false;
        let mut delete = false;
        let mut apply_all = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Zoom Settings").size(16.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    close = true;
                }
            });
        });
        ui.separator();
        {
            let z = &mut self.project.zooms[i];
            let mut disabled = !z.enabled;
            ui.checkbox(&mut disabled, "Disable Zoom");
            z.enabled = !disabled;
            section(ui, "Zoom Level");
            ui.horizontal(|ui| {
                ui.add(egui::Slider::new(&mut z.level, 1.0..=4.0).step_by(0.1).suffix("×"));
                if ui.button("Reset").clicked() {
                    z.level = 2.0;
                }
            });
            section(ui, "Zoom Type");
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(z.manual.is_none(), "Auto")
                    .on_hover_text("Follows the cursor")
                    .clicked()
                {
                    z.manual = None;
                    self.manual_pick = false;
                }
                if ui
                    .selectable_label(z.manual.is_some() || self.manual_pick, "Manual Zoom")
                    .clicked()
                {
                    self.manual_pick = true;
                    self.t = (z.start_ms + z.end_ms) / 2.0;
                }
            });
            ui.label(
                RichText::new("You can manually pick the part of your video that will be zoomed in & out.")
                    .color(MUTED)
                    .size(12.0),
            );
            ui.label(RichText::new(format!("{} – {}", fmt_time(z.start_ms), fmt_time(z.end_ms))).color(MUTED));
        }
        ui.add_space(8.0);
        if ui.button("Apply to all zooms").clicked() {
            apply_all = true;
        }
        if ui.button("Delete zoom").clicked() {
            delete = true;
        }
        if apply_all {
            let src = self.project.zooms[i].clone();
            for z in &mut self.project.zooms {
                z.level = src.level;
                z.enabled = src.enabled;
            }
        }
        if delete {
            self.project.zooms.remove(i);
            close = true;
        }
        if close {
            self.selected = None;
            self.manual_pick = false;
        }
    }

    // ---------------- timeline ----------------

    fn timeline(&mut self, ui: &mut egui::Ui) {
        let dur = self.project.duration();
        // Transport
        ui.horizontal(|ui| {
            if ui.button("⏮").on_hover_text("Rewind").clicked() {
                self.t = self.project.trim_start;
            }
            if ui
                .button(if self.playing { "⏸" } else { "▶" })
                .on_hover_text("Play / Pause (Space)")
                .clicked()
            {
                self.toggle_play();
            }
            if ui.button("⏭").on_hover_text("Fast forward").clicked() {
                self.t = self.project.trim_end;
                self.playing = false;
            }
            ui.label(
                RichText::new(format!(
                    "{} / {}",
                    fmt_time(self.t - self.project.trim_start),
                    fmt_time(self.project.trim_end - self.project.trim_start)
                ))
                .monospace(),
            );
            ui.separator();
            if ui.button("+ Add Zoom").clicked() {
                self.add_zoom_at(self.t);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let fit = (ui.available_width() - 40.0).max(100.0) / (dur as f32 / 1000.0);
                let pps = self.px_per_s.unwrap_or(fit);
                if ui.button("Fit").on_hover_text("Fit to screen").clicked() {
                    self.px_per_s = None;
                }
                if ui.button("+").on_hover_text("Zoom in").clicked() {
                    self.px_per_s = Some(pps * 1.5);
                }
                if ui.button("-").on_hover_text("Zoom out").clicked() {
                    self.px_per_s = Some((pps / 1.5).max(fit.min(pps)));
                }
            });
        });
        ui.add_space(4.0);

        let full_w = ui.available_width();
        let fit = (full_w - 16.0) / (dur as f32 / 1000.0);
        let pps = self.px_per_s.unwrap_or(fit).max(fit.min(1.0));
        let content_w = (dur as f32 / 1000.0 * pps + 16.0).max(full_w);
        egui::ScrollArea::horizontal().show(ui, |ui| {
            let (area, resp) = ui.allocate_exact_size(vec2(content_w, 150.0), Sense::click_and_drag());
            let x0 = area.min.x + 8.0;
            let to_x = |ms: f64| x0 + (ms / 1000.0) as f32 * pps;
            let to_ms = |x: f32| (((x - x0) / pps) as f64 * 1000.0).clamp(0.0, dur);
            let ruler = Rect::from_min_size(area.min, vec2(area.width(), 22.0));
            let video = Rect::from_min_size(Pos2::new(area.min.x, ruler.max.y + 6.0), vec2(area.width(), 54.0));
            let zoom = Rect::from_min_size(Pos2::new(area.min.x, video.max.y + 8.0), vec2(area.width(), 42.0));
            let p = ui.painter_at(area);

            // ruler
            let step = [0.5f32, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0]
                .into_iter()
                .find(|s| s * pps >= 70.0)
                .unwrap_or(120.0);
            let mut s = 0.0f32;
            while (s as f64) * 1000.0 <= dur {
                let x = to_x(s as f64 * 1000.0);
                p.line_segment(
                    [Pos2::new(x, ruler.max.y - 6.0), Pos2::new(x, ruler.max.y)],
                    Stroke::new(1.0_f32, MUTED),
                );
                p.text(
                    Pos2::new(x + 3.0, ruler.min.y + 2.0),
                    Align2::LEFT_TOP,
                    fmt_time(s as f64 * 1000.0),
                    FontId::monospace(10.0),
                    MUTED,
                );
                s += step;
            }

            // video clip with trim handles
            let ts = to_x(self.project.trim_start);
            let te = to_x(self.project.trim_end);
            p.rect_filled(
                Rect::from_min_max(Pos2::new(to_x(0.0), video.min.y), Pos2::new(to_x(dur), video.max.y)),
                CornerRadius::same(8),
                Color32::from_rgb(0x24, 0x29, 0x38),
            );
            let clip = Rect::from_min_max(Pos2::new(ts, video.min.y), Pos2::new(te, video.max.y));
            p.rect_filled(clip, CornerRadius::same(8), Color32::from_rgb(0x1E, 0x3F, 0x99));
            p.rect_stroke(
                clip,
                CornerRadius::same(8),
                Stroke::new(1.5_f32, ACCENT_2),
                StrokeKind::Inside,
            );
            p.text(
                clip.left_center() + vec2(14.0, 0.0),
                Align2::LEFT_CENTER,
                format!("Clip  {}", fmt_time(self.project.trim_end - self.project.trim_start)),
                FontId::proportional(13.0),
                TEXT,
            );
            for c in &self.project.clicks {
                let x = to_x(c.t_ms);
                p.circle_filled(Pos2::new(x, video.max.y - 8.0), 2.5, Color32::from_white_alpha(170));
            }
            for x in [ts, te] {
                p.rect_filled(
                    Rect::from_center_size(Pos2::new(x, video.center().y), vec2(8.0, video.height() - 8.0)),
                    CornerRadius::same(3),
                    TEXT,
                );
            }

            // zoom track
            p.rect_filled(zoom, CornerRadius::same(8), Color32::from_rgb(0x20, 0x22, 0x28));
            if self.project.zooms.is_empty() {
                p.text(
                    zoom.center(),
                    Align2::CENTER_CENTER,
                    "Click here to add zoom",
                    FontId::proportional(13.0),
                    MUTED,
                );
            }
            for (i, z) in self.project.zooms.iter().enumerate() {
                let r = Rect::from_min_max(
                    Pos2::new(to_x(z.start_ms), zoom.min.y + 3.0),
                    Pos2::new(to_x(z.end_ms), zoom.max.y - 3.0),
                );
                let sel = self.selected == Some(i);
                let fill = if z.enabled {
                    ZOOM.gamma_multiply(if sel { 1.0 } else { 0.75 })
                } else {
                    WIDGET
                };
                p.rect_filled(r, CornerRadius::same(6), fill);
                if sel {
                    p.rect_stroke(r, CornerRadius::same(6), Stroke::new(2.0_f32, TEXT), StrokeKind::Inside);
                }
                let label = format!(
                    "🔍 {:.1}× {}",
                    z.level,
                    if z.manual.is_some() { "Manual" } else { "Auto" }
                );
                if r.width() > 70.0 {
                    p.text(
                        r.left_center() + vec2(8.0, 0.0),
                        Align2::LEFT_CENTER,
                        label,
                        FontId::proportional(12.0),
                        Color32::WHITE,
                    );
                }
            }

            // playhead
            let px = to_x(self.t);
            p.line_segment(
                [Pos2::new(px, area.min.y), Pos2::new(px, area.max.y)],
                Stroke::new(2.0_f32, Color32::WHITE),
            );
            p.circle_filled(Pos2::new(px, area.min.y + 4.0), 5.0, Color32::WHITE);

            // interaction
            let pointer = resp.interact_pointer_pos();
            if resp.drag_started() || resp.clicked() {
                if let Some(pos) = pointer {
                    self.drag = Drag::Seek;
                    if video.contains(pos) && (pos.x - ts).abs() < 8.0 {
                        self.drag = Drag::TrimStart;
                    } else if video.contains(pos) && (pos.x - te).abs() < 8.0 {
                        self.drag = Drag::TrimEnd;
                    } else if zoom.contains(pos) {
                        let hit = self
                            .project
                            .zooms
                            .iter()
                            .position(|z| pos.x >= to_x(z.start_ms) - 5.0 && pos.x <= to_x(z.end_ms) + 5.0);
                        match hit {
                            Some(i) => {
                                let z = &self.project.zooms[i];
                                self.selected = Some(i);
                                self.drag = if (pos.x - to_x(z.start_ms)).abs() < 7.0 {
                                    Drag::ZoomStart(i)
                                } else if (pos.x - to_x(z.end_ms)).abs() < 7.0 {
                                    Drag::ZoomEnd(i)
                                } else {
                                    Drag::ZoomMove(i, to_ms(pos.x) - z.start_ms)
                                };
                            }
                            None => {
                                if resp.clicked() {
                                    self.add_zoom_at(to_ms(pos.x));
                                }
                                self.drag = Drag::None;
                            }
                        }
                    }
                }
            }
            if let Some(pos) = pointer {
                if resp.dragged() || resp.clicked() || resp.drag_started() {
                    let ms = to_ms(pos.x);
                    match self.drag {
                        Drag::Seek => {
                            self.t = ms.clamp(self.project.trim_start, self.project.trim_end);
                            self.playing = false;
                        }
                        Drag::TrimStart => {
                            self.project.trim_start = ms.min(self.project.trim_end - 500.0).max(0.0);
                            self.t = self.t.max(self.project.trim_start);
                        }
                        Drag::TrimEnd => {
                            self.project.trim_end = ms.max(self.project.trim_start + 500.0).min(dur);
                            self.t = self.t.min(self.project.trim_end);
                        }
                        Drag::ZoomMove(i, grab) => {
                            if let Some(z) = self.project.zooms.get_mut(i) {
                                let len = z.end_ms - z.start_ms;
                                z.start_ms = (ms - grab).clamp(0.0, dur - len);
                                z.end_ms = z.start_ms + len;
                            }
                        }
                        Drag::ZoomStart(i) => {
                            if let Some(z) = self.project.zooms.get_mut(i) {
                                z.start_ms = ms.min(z.end_ms - 300.0);
                            }
                        }
                        Drag::ZoomEnd(i) => {
                            if let Some(z) = self.project.zooms.get_mut(i) {
                                z.end_ms = ms.max(z.start_ms + 300.0);
                            }
                        }
                        Drag::None => {}
                    }
                }
            }
            if resp.drag_stopped() {
                if matches!(self.drag, Drag::ZoomMove(..) | Drag::ZoomStart(_) | Drag::ZoomEnd(_)) {
                    let sel = self
                        .selected
                        .and_then(|i| self.project.zooms.get(i).map(|z| z.start_ms));
                    self.project.zooms.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
                    if let Some(st) = sel {
                        self.selected = self.project.zooms.iter().position(|z| z.start_ms == st);
                    }
                }
                self.drag = Drag::None;
            }
            if self.playing {
                ui.scroll_to_rect(
                    Rect::from_center_size(Pos2::new(px, area.center().y), vec2(60.0, 10.0)),
                    None,
                );
            }
        });
    }

    fn add_zoom_at(&mut self, t: f64) {
        let dur = self.project.duration();
        let start = t.clamp(0.0, (dur - 1000.0).max(0.0));
        let mut end = (start + 3000.0).min(dur);
        if let Some(next) = self
            .project
            .zooms
            .iter()
            .filter(|z| z.start_ms > start)
            .map(|z| z.start_ms)
            .reduce(f64::min)
        {
            end = end.min(next - 50.0);
        }
        if self
            .project
            .zooms
            .iter()
            .any(|z| start >= z.start_ms && start < z.end_ms)
            || end - start < 300.0
        {
            self.message = Some("The current area does not support adding zoom.".into());
            return;
        }
        self.project.zooms.push(ZoomSegment {
            start_ms: start,
            end_ms: end,
            level: 2.0,
            enabled: true,
            manual: None,
        });
        self.project.zooms.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        self.selected = self.project.zooms.iter().position(|z| z.start_ms == start);
    }

    // ---------------- export ----------------

    fn open_export_dialog(&mut self) {
        let folder = std::env::var_os("USERPROFILE")
            .map(|p| std::path::PathBuf::from(p).join("Videos"))
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        self.dialog = Some(ExportDialog {
            format: Format::Mp4,
            resolution: 4,
            fps: 30,
            quality: Quality::High,
            name: self.project.name.clone(),
            folder,
        });
    }

    fn export_ui(&mut self, ctx: &egui::Context) {
        let mut start: Option<export::Options> = None;
        let mut close = false;
        if let Some(d) = self.dialog.as_mut() {
            egui::Window::new("Export Video")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
                .fixed_size(vec2(400.0, 300.0))
                .show(ctx, |ui| {
                    egui::Grid::new("exp")
                        .num_columns(2)
                        .spacing(vec2(14.0, 10.0))
                        .show(ui, |ui| {
                            ui.label("Format");
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut d.format, Format::Mp4, "MP4");
                                ui.selectable_value(&mut d.format, Format::Gif, "GIF");
                            });
                            ui.end_row();
                            ui.label("Resolution");
                            egui::ComboBox::from_id_salt("res")
                                .selected_text(export::RESOLUTIONS[d.resolution].0)
                                .show_ui(ui, |ui| {
                                    for (i, r) in export::RESOLUTIONS.iter().enumerate() {
                                        ui.selectable_value(&mut d.resolution, i, r.0);
                                    }
                                });
                            ui.end_row();
                            ui.label("Frame Rate");
                            egui::ComboBox::from_id_salt("fps")
                                .selected_text(format!("{} fps", d.fps))
                                .show_ui(ui, |ui| {
                                    for f in export::FPS {
                                        ui.selectable_value(&mut d.fps, *f, format!("{f} fps"));
                                    }
                                });
                            ui.end_row();
                            ui.label("Quality");
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut d.quality, Quality::High, "High");
                                ui.selectable_value(&mut d.quality, Quality::Medium, "Medium");
                                ui.selectable_value(&mut d.quality, Quality::Low, "Low");
                            });
                            ui.end_row();
                            ui.label("Name");
                            ui.text_edit_singleline(&mut d.name);
                            ui.end_row();
                            ui.label("Save to");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(d.folder.display().to_string()).color(MUTED))
                                        .truncate(),
                                );
                                if ui.button("…").clicked() {
                                    if let Some(f) = rfd::FileDialog::new().set_directory(&d.folder).pick_folder() {
                                        d.folder = f;
                                    }
                                }
                            });
                            ui.end_row();
                        });
                    let opts = export::Options {
                        format: d.format,
                        resolution: d.resolution,
                        fps: d.fps,
                        quality: d.quality,
                        path: d.folder.join(format!(
                            "{}.{}",
                            if d.name.trim().is_empty() {
                                "video"
                            } else {
                                d.name.trim()
                            },
                            if d.format == Format::Mp4 { "mp4" } else { "gif" }
                        )),
                    };
                    let (w, h) = export::output_size(&self.project, &opts);
                    ui.label(RichText::new(format!("Output size {w}×{h}")).color(MUTED));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(egui::Button::new(RichText::new("Export").color(Color32::WHITE)).fill(ACCENT))
                            .clicked()
                        {
                            start = Some(opts.clone());
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
        }
        if close {
            self.dialog = None;
        }
        if let Some(o) = start {
            self.dialog = None;
            let _ = std::fs::create_dir_all(o.path.parent().unwrap_or(std::path::Path::new(".")));
            self.job = Some(export::start(self.project.clone(), o));
        }

        let mut finished = None;
        if let Some(job) = &self.job {
            let (done, total, result) = job
                .status
                .lock()
                .map(|s| (s.done, s.total, s.result.clone()))
                .unwrap_or((0, 1, None));
            egui::Window::new("Exporting")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
                .show(ctx, |ui| match &result {
                    None => {
                        ui.label("Exporting your video…");
                        ui.add(
                            egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                                .show_percentage()
                                .desired_width(300.0),
                        );
                        if ui.button("Cancel").clicked() {
                            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    Some(Ok(path)) => {
                        ui.label(RichText::new("Export completed").strong());
                        ui.label(RichText::new(path.display().to_string()).color(MUTED));
                        ui.horizontal(|ui| {
                            if ui.button("Open in folder").clicked() {
                                if let Some(dir) = path.parent() {
                                    let _ = std::process::Command::new("explorer").arg(dir).spawn();
                                }
                            }
                            if ui.button("Done").clicked() {
                                finished = Some(());
                            }
                        });
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new("Export failed").strong().color(REC));
                        ui.label(e.as_str());
                        if ui.button("Close").clicked() {
                            finished = Some(());
                        }
                    }
                });
        }
        if finished.is_some() {
            self.job = None;
        }
        if let Some(msg) = self.message.clone() {
            let mut close = false;
            egui::Window::new("Notice")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.label(msg);
                    if ui.button("OK").clicked() {
                        close = true;
                    }
                });
            if close {
                self.message = None;
            }
        }
    }
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).strong().size(14.0));
}

fn labeled_slider(ui: &mut egui::Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, reset: f32) {
    ui.horizontal(|ui| {
        ui.add_sized(vec2(66.0, 18.0), egui::Label::new(RichText::new(label).color(MUTED)));
        ui.add(egui::Slider::new(v, range).show_value(true));
        if ui.small_button("Reset").on_hover_text("Reset").clicked() {
            *v = reset;
        }
    });
}

fn swatches(
    ui: &mut egui::Ui,
    n: usize,
    colors: impl Fn(usize) -> [u32; 2],
    is_sel: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for i in 0..n {
            let (r, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
            let [a, b] = colors(i);
            let (ar, ag, ab) = render::rgb(a);
            let (br, bg, bb) = render::rgb(b);
            let ca = Color32::from_rgb(ar, ag, ab);
            let cb = Color32::from_rgb(br, bg, bb);
            let p = ui.painter();
            // two-tone diagonal swatch
            p.rect_filled(r, CornerRadius::same(8), ca);
            let tri = vec![r.right_top(), r.right_bottom(), r.left_bottom()];
            p.add(egui::Shape::convex_polygon(tri, cb.gamma_multiply(0.85), Stroke::NONE));
            p.rect_stroke(
                r,
                CornerRadius::same(8),
                Stroke::new(
                    if is_sel(i) { 2.5_f32 } else { 1.0 },
                    if is_sel(i) { TEXT } else { WIDGET },
                ),
                StrokeKind::Inside,
            );
            if resp.clicked() {
                picked = Some(i);
            }
        }
    });
    picked
}

fn preset_row(ui: &mut egui::Ui, id: &str, v: &mut MotionPreset) {
    ui.push_id(id, |ui| {
        ui.horizontal_wrapped(|ui| {
            for p in MotionPreset::ALL {
                if ui.selectable_label(*v == p, p.label()).clicked() {
                    *v = p;
                }
            }
        });
    });
}

fn spring_sliders(ui: &mut egui::Ui, s: &mut SpringParams) {
    labeled_slider(ui, "Duration (s)", &mut s.response, 0.05..=2.0, 0.5);
    labeled_slider(ui, "Bounce", &mut s.damping_ratio, 0.3..=1.5, 1.0);
}
