//! The editor: live preview, settings panels, timeline with trim and zoom segments, export.

use crate::export::{self, Format, Quality};
use crate::glass;
use crate::pictures::{self, Live};
use crate::theme::*;
use crate::widgets::{labeled_slider, swatches};
use eframe::egui_wgpu::{wgpu, RenderState};
use egui::{vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind};
use openloom_capture::playback::Playback;
use openloom_compositor::{self as compositor, Compositor, GRADIENTS, RATIOS, SOLIDS};
use openloom_core::motion::{self, MotionPreset, MotionTrack, SpringParams};
use openloom_core::project::{
    auto_zooms, AudioKind, Background, CameraBackground, CameraLayout, CameraShape, ClickEffect, Project, ZoomSegment,
};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Background,
    Camera,
    Cursor,
    Animations,
    Sound,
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

/// How long the preview keeps redrawing after the last change, so late pictures appear.
const SETTLE_MS: f32 = 400.0;
/// Closer to a cut than this counts as past it.
const CUT_TOLERANCE_MS: f64 = 1.0;
/// Highest preview, in pixels.
const MAX_PREVIEW: u32 = 1440;

pub struct Editor {
    project: Project,
    /// Copy of the project the decoder reads, renewed when settings change.
    shared: Arc<Project>,
    motion: MotionTrack,
    key: String,
    gpu: RenderState,
    compositor: Compositor,
    live: Option<Live>,
    tex: Option<egui::TextureId>,
    /// Time, settings and size of the picture on show.
    shown: Option<(f64, String, (u32, u32))>,
    changed_at: Instant,
    /// Background picture loaded into the compositor.
    backdrop: Option<String>,
    moving_camera: Option<egui::Vec2>,
    sound: Option<Playback>,
    /// Reading problems already shown.
    reported: Vec<String>,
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

impl Drop for Editor {
    fn drop(&mut self) {
        if let Some(id) = self.tex.take() {
            self.gpu.renderer.write().free_texture(&id);
        }
    }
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
    pub fn new(project: Project, gpu: RenderState) -> Self {
        let motion = motion::compute(&project);
        let key = key_of(&project);
        let t = project.trim_start;
        Editor {
            shared: Arc::new(project.clone()),
            tab: if project.camera.is_some() {
                Tab::Camera
            } else {
                Tab::Background
            },
            project,
            motion,
            key,
            compositor: Compositor::new(gpu.device.clone(), gpu.queue.clone()),
            gpu,
            live: None,
            tex: None,
            shown: None,
            changed_at: Instant::now(),
            backdrop: None,
            moving_camera: None,
            sound: None,
            reported: Vec::new(),
            t,
            playing: false,
            last_tick: Instant::now(),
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

    /// Save the project; returns false (with a message) when that failed.
    fn save(&mut self) -> bool {
        let Some(folder) = self.project.folder.clone() else {
            return true;
        };
        match self.project.save(&folder) {
            Ok(()) => true,
            Err(e) => {
                self.message = Some(format!("Could not save the project: {e}"));
                false
            }
        }
    }

    /// True while the preview needs redrawing on every screen refresh.
    pub fn is_moving(&self) -> bool {
        self.playing || self.job.is_some() || self.changed_at.elapsed().as_secs_f32() * 1000.0 < SETTLE_MS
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
            self.skip_cuts();
            if self.t >= self.project.trim_end {
                self.t = self.project.trim_end;
                self.playing = false;
            }
        }
        if !self.playing {
            self.sound = None;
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
            self.shared = Arc::new(self.project.clone());
            self.key = k;
        }

        // Each panel's inner margin holds the gap around its glass and the space inside it.
        const EDGE: egui::Margin = egui::Margin::same(GAP);
        const TOP: egui::Margin = egui::Margin {
            left: 26,
            right: 20,
            top: GAP + 8,
            bottom: 8,
        };
        const SIDE: egui::Margin = egui::Margin {
            left: 20,
            right: GAP + 18,
            top: GAP + 16,
            bottom: GAP + 14,
        };
        const TIMELINE: egui::Margin = egui::Margin {
            left: GAP + 16,
            right: 18,
            top: 14,
            bottom: GAP + 10,
        };
        glass::backdrop(ctx, EDITOR_LIGHT);

        // Top bar
        egui::TopBottomPanel::top("ed-top")
            .exact_height(66.0)
            .show_separator_line(false)
            .frame(egui::Frame::default().inner_margin(TOP))
            .show(ctx, |ui| {
                pane(ui, TOP, egui::Margin { bottom: 0, ..EDGE });
                ui.horizontal_centered(|ui| {
                    if ui.button("+ New Recording").clicked() {
                        back = self.save();
                    }
                    ui.separator();
                    ui.label(semibold(&self.project.name, 14.0));
                    ui.label(RichText::new(format!("{}×{}", self.project.width, self.project.height)).color(MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let exp = ui.add(
                            primary("Export")
                                .corner_radius(CornerRadius::same(17))
                                .min_size(vec2(96.0, 34.0)),
                        );
                        if exp.clicked() && self.job.is_none() {
                            self.open_export_dialog();
                        }
                        if self.project.folder.is_some() && ui.button("Save").clicked() && self.save() {
                            self.message = Some("Project saved.".into());
                        }
                    });
                });
            });

        // Settings panel
        egui::SidePanel::right("ed-side")
            .exact_width(350.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::default().inner_margin(SIDE))
            .show(ctx, |ui| {
                pane(ui, SIDE, egui::Margin { left: 0, ..EDGE });
                if self.selected.is_some() {
                    self.zoom_panel(ui);
                } else {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().button_padding.x = 6.0;
                        ui.spacing_mut().item_spacing.x = 3.0;
                        for (t, label) in [
                            (Tab::Background, "Canvas"),
                            (Tab::Camera, "Camera"),
                            (Tab::Cursor, "Cursor"),
                            (Tab::Animations, "Motion"),
                            (Tab::Sound, "Sound"),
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
                        Tab::Camera => self.camera_panel(ui),
                        Tab::Cursor => self.cursor_panel(ui),
                        Tab::Animations => self.motion_panel(ui),
                        Tab::Sound => self.sound_panel(ui),
                    });
                }
            });

        // Timeline
        egui::TopBottomPanel::bottom("ed-timeline")
            .exact_height(232.0)
            .show_separator_line(false)
            .frame(egui::Frame::default().inner_margin(TIMELINE))
            .show(ctx, |ui| {
                pane(ui, TIMELINE, egui::Margin { top: 0, ..EDGE });
                self.timeline(ui);
            });

        // Preview
        egui::CentralPanel::default()
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(GAP, GAP)))
            .show(ctx, |ui| self.preview(ui));

        self.export_ui(ctx);
        back
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn toggle_play(&mut self) {
        if !self.playing && self.t >= self.project.trim_end - 1.0 {
            self.t = self.project.trim_start;
        }
        self.playing = !self.playing;
        self.sound = None;
        if self.playing {
            self.start_sound();
        }
        self.last_tick = Instant::now();
    }

    /// Jump over the part being played when the finished video leaves it out.
    fn skip_cuts(&mut self) {
        let next = self.project.source_at(self.project.output_at(self.t));
        if next > self.t + CUT_TOLERANCE_MS {
            self.t = next;
            self.sound = None;
            self.start_sound();
        }
    }

    fn start_sound(&mut self) {
        let inputs = export::audio_inputs(&self.project);
        let music = export::music_input(&self.project);
        if inputs.is_empty() && music.is_none() {
            return;
        }
        match Playback::start(inputs, self.t, music, self.project.output_at(self.t)) {
            Ok(p) => self.sound = Some(p),
            Err(e) => self.message = Some(format!("Could not play the sound: {e}")),
        }
    }

    // ---------------- preview ----------------

    fn preview(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_rect_before_wrap();
        let aspect = compositor::canvas_aspect(&self.project);
        let (w, h) = if avail.width() / avail.height().max(1.0) > aspect {
            (avail.height() * aspect, avail.height())
        } else {
            (avail.width(), avail.width() / aspect)
        };
        let rect = Rect::from_center_size(avail.center(), vec2(w, h));
        let ppp = ui.ctx().pixels_per_point();
        let px_h = ((h * ppp) as u32).clamp(64, MAX_PREVIEW);
        let size = compositor::canvas_size(&self.project, px_h);
        self.draw_preview(ui.ctx(), size);
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        if let Some(id) = self.tex {
            ui.painter().image(
                id,
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        if !self.manual_pick {
            self.drag_camera(ui, rect, &resp);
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
                    let l = compositor::layout(&self.project, rect.width(), rect.height());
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

    /// Bring the preview picture up to date for the current time and settings.
    fn draw_preview(&mut self, ctx: &egui::Context, size: (u32, u32)) {
        self.load_backdrop();
        let live = self.live.get_or_insert_with(|| {
            let ctx = ctx.clone();
            Live::new(move || ctx.request_repaint())
        });
        let want = (self.t, self.key.clone(), size);
        let changed = self.shown.as_ref() != Some(&want);
        if changed {
            live.want(&self.shared, self.t);
            self.changed_at = Instant::now();
        }
        if let Some(e) = live.problem().filter(|e| !self.reported.contains(e)) {
            self.reported.push(e.clone());
            self.message = Some(e);
        }
        let update = live.take();
        if let Some(u) = &update {
            u.apply(&mut self.compositor);
        }
        if !changed && update.is_none() {
            return;
        }
        if let Some(view) = self.compositor.draw(&self.project, &self.motion, self.t, size) {
            let (device, filter) = (&self.gpu.device, wgpu::FilterMode::Linear);
            let mut renderer = self.gpu.renderer.write();
            match self.tex {
                Some(id) => renderer.update_egui_texture_from_wgpu_texture(device, &view, filter, id),
                None => self.tex = Some(renderer.register_native_texture(device, &view, filter)),
            }
        }
        self.shown = Some(want);
    }

    fn load_backdrop(&mut self) {
        let CameraBackground::Image(file) = &self.project.settings.camera.background else {
            return;
        };
        if self.backdrop.as_ref() == Some(file) {
            return;
        }
        self.backdrop = Some(file.clone());
        self.shown = None;
        match pictures::load_backdrop(&self.project, self.compositor.max_side()) {
            Some(Ok(img)) => self.compositor.set_backdrop(img.width(), img.height(), &img),
            Some(Err(e)) => self.message = Some(e),
            None => {}
        }
    }

    /// Drag the camera bubble around the preview.
    fn drag_camera(&mut self, ui: &egui::Ui, rect: Rect, resp: &egui::Response) {
        let c = &self.project.settings.camera;
        let Some((w, h)) = self
            .compositor
            .camera_size()
            .filter(|_| c.layout == CameraLayout::Bubble)
        else {
            return;
        };
        let aspect = w as f32 / h.max(1) as f32;
        let Some(l) = compositor::camera_layout(c, aspect, rect.width(), rect.height()) else {
            return;
        };
        let bubble = Rect::from_min_size(rect.min + vec2(l.x, l.y), vec2(l.w, l.h));
        if resp.drag_started() {
            let from = ui.input(|i| i.pointer.press_origin());
            self.moving_camera = from.filter(|p| bubble.contains(*p)).map(|p| p - bubble.center());
        }
        if resp.drag_stopped() {
            self.moving_camera = None;
        }
        if let (Some(grab), Some(pos)) = (self.moving_camera, resp.interact_pointer_pos()) {
            let centre = pos - grab - rect.min;
            let c = &mut self.project.settings.camera;
            c.x = (centre.x / rect.width()).clamp(0.0, 1.0);
            c.y = (centre.y / rect.height()).clamp(0.0, 1.0);
        }
        if self.moving_camera.is_some() || resp.hover_pos().is_some_and(|p| bubble.contains(p)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
    }

    // ---------------- side panels ----------------

    fn camera_panel(&mut self, ui: &mut egui::Ui) {
        if self.project.camera.is_none() {
            ui.add_space(8.0);
            ui.label(
                RichText::new("This recording has no camera. Choose one on the start screen before recording.")
                    .color(MUTED),
            );
            return;
        }
        let has_screen = !self.project.screen.is_empty();
        let c = &mut self.project.settings.camera;
        if has_screen {
            section(ui, "Layout");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut c.layout, CameraLayout::Bubble, "Bubble");
                ui.selectable_value(&mut c.layout, CameraLayout::Full, "Full camera");
                ui.selectable_value(&mut c.layout, CameraLayout::Hidden, "Hidden");
            });
        }
        if c.layout == CameraLayout::Hidden {
            return;
        }
        ui.checkbox(&mut c.mirror, "Mirror");
        let mut pick_file = false;
        section(ui, "Behind you");
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut c.background, CameraBackground::Original, "My room");
            ui.selectable_value(&mut c.background, CameraBackground::Blur, "Blur");
            ui.selectable_value(&mut c.background, CameraBackground::Remove, "Cut out")
                .on_hover_text("Only you, standing on the video");
            let is_image = matches!(c.background, CameraBackground::Image(_));
            pick_file = ui.selectable_label(is_image, "Picture…").clicked();
        });
        if c.background == CameraBackground::Blur {
            labeled_slider(ui, "Blur", &mut c.blur, 0.0..=1.0, 0.6);
        }
        let current = c.background.clone();
        let picked = swatches(
            ui,
            GRADIENTS.len(),
            |i| GRADIENTS[i].1,
            |i| current == CameraBackground::Gradient(i),
        );
        if let Some(i) = picked {
            c.background = CameraBackground::Gradient(i);
        }
        let picked = swatches(
            ui,
            SOLIDS.len(),
            |i| [SOLIDS[i]; 2],
            |i| current == CameraBackground::Solid(i),
        );
        if let Some(i) = picked {
            c.background = CameraBackground::Solid(i);
        }
        if c.layout == CameraLayout::Bubble {
            section(ui, "Bubble");
            if c.background != CameraBackground::Remove {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut c.shape, CameraShape::Circle, "Circle");
                    ui.selectable_value(&mut c.shape, CameraShape::Rounded, "Rounded");
                    ui.selectable_value(&mut c.shape, CameraShape::Square, "Square");
                });
                labeled_slider(ui, "Shadow", &mut c.shadow, 0.0..=100.0, 50.0);
            }
            labeled_slider(ui, "Size", &mut c.size, 0.1..=1.0, 0.28);
            ui.label(
                RichText::new("Drag the camera in the preview to move it.")
                    .color(MUTED)
                    .size(12.0),
            );
        }
        if pick_file {
            self.pick_backdrop();
        }
    }

    /// Choose a background picture and keep a copy in the project folder.
    fn pick_backdrop(&mut self) {
        let Some(from) = rfd::FileDialog::new()
            .add_filter("Pictures", &["png", "jpg", "jpeg"])
            .pick_file()
        else {
            return;
        };
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        let file = match &self.project.folder {
            Some(folder) => {
                let copy = format!("backdrop-{name}");
                if let Err(e) = std::fs::copy(&from, folder.join(&copy)) {
                    self.message = Some(format!("Could not copy the picture: {e}"));
                    return;
                }
                copy
            }
            None => from.to_string_lossy().into_owned(),
        };
        self.backdrop = None;
        self.project.settings.camera.background = CameraBackground::Image(file);
    }

    fn sound_panel(&mut self, ui: &mut egui::Ui) {
        if self.project.audio.is_empty() && self.project.music.is_none() {
            ui.add_space(8.0);
            ui.label(RichText::new("This recording has no sound.").color(MUTED));
        }
        let mut changed = false;
        if let Some(m) = &mut self.project.music {
            section(ui, "Music");
            changed |= volume(ui, &mut m.gain, &mut m.muted);
        }
        for a in &mut self.project.audio {
            section(
                ui,
                match a.kind {
                    AudioKind::Microphone => "Microphone",
                    AudioKind::System => "System sound",
                },
            );
            changed |= volume(ui, &mut a.gain, &mut a.muted);
        }
        if changed && self.playing {
            self.sound = None;
            self.start_sound();
        }
    }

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
        ui.checkbox(&mut s.motion_blur, "Motion blur")
            .on_hover_text("Softens fast zooms and pans, like a film camera.");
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
            ui.label(semibold("Zoom", 16.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("×").clicked() {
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
                    fmt_time(self.project.output_at(self.t)),
                    fmt_time(self.project.output_ms())
                ))
                .monospace(),
            );
            ui.separator();
            if ui.button("+ Add Zoom").clicked() {
                self.add_zoom_at(self.t);
            }
            if !self.project.cuts.is_empty()
                && ui
                    .button("Undo cuts")
                    .on_hover_text("Bring back the darkened parts")
                    .clicked()
            {
                self.project.cuts.clear();
                self.playing = false;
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
                WIDGET,
            );
            let clip = Rect::from_min_max(Pos2::new(ts, video.min.y), Pos2::new(te, video.max.y));
            p.rect_filled(clip, CornerRadius::same(8), CHOSEN);
            p.rect_stroke(
                clip,
                CornerRadius::same(8),
                Stroke::new(1.0_f32, MUTED),
                StrokeKind::Inside,
            );
            p.text(
                clip.left_center() + vec2(14.0, 0.0),
                Align2::LEFT_CENTER,
                format!("Clip  {}", fmt_time(self.project.trim_end - self.project.trim_start)),
                FontId::proportional(13.0),
                TEXT,
            );
            for c in &self.project.cuts {
                let (a, b) = (
                    c.start_ms.max(self.project.trim_start),
                    c.end_ms.min(self.project.trim_end),
                );
                if b > a {
                    let gone = Rect::from_min_max(Pos2::new(to_x(a), video.min.y), Pos2::new(to_x(b), video.max.y));
                    p.rect_filled(gone, CornerRadius::ZERO, INK.gamma_multiply(0.8));
                }
            }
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
            p.rect_filled(zoom, CornerRadius::same(8), WIDGET);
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
                        semibold_font(12.0),
                        if z.enabled { INK } else { TEXT },
                    );
                }
            }

            // playhead
            let px = to_x(self.t);
            p.line_segment(
                [Pos2::new(px, area.min.y), Pos2::new(px, area.max.y)],
                Stroke::new(2.0_f32, REC),
            );
            p.circle_filled(Pos2::new(px, area.min.y + 5.0), 5.0, REC);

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
        // Not Videos: Windows can block unsigned apps from writing there.
        let folder = std::env::var_os("USERPROFILE")
            .map(|p| std::path::PathBuf::from(p).join("Downloads"))
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        self.dialog = Some(ExportDialog {
            format: Format::Mp4,
            resolution: 4,
            fps: 60,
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
                    ui.label(
                        RichText::new(format!("Output {w}×{h} at {} fps", export::output_fps(&opts))).color(MUTED),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.add(primary("Export")).clicked() {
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

/// Mute and volume of one track; true when either changed.
fn volume(ui: &mut egui::Ui, gain: &mut f32, muted: &mut bool) -> bool {
    let before = (*gain, *muted);
    ui.checkbox(muted, "Mute");
    ui.add_enabled_ui(!*muted, |ui| labeled_slider(ui, "Volume", gain, 0.0..=2.0, 1.0));
    before != (*gain, *muted)
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(semibold(title, 14.0));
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
