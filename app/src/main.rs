#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod editor;
mod export;
mod render;
mod sample;
mod theme;

use capture::{RecordSettings, Recorder, Target, WinInfo};
use egui::{vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind};
use openloom_core::project;
use std::path::PathBuf;
use std::time::{Instant, SystemTime};
use theme::*;

pub const TITLE: &str = "Open Loom";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    FullScreen,
    Custom,
    Window,
}

enum Screen {
    Home,
    PickArea,
    Countdown { target: Target, until: Instant },
    Recording,
    Editor,
}

struct AreaPick {
    tex: egui::TextureHandle,
    img_w: u32,
    img_h: u32,
    drag_from: Option<Pos2>,
    sel: Option<Rect>,
}

struct App {
    screen: Screen,
    mode: Mode,
    countdown_s: u32,
    /// Highest frame rate to record.
    fps: u32,
    /// Microphones found on this PC.
    mics: Vec<String>,
    /// Chosen microphone; `None` records none.
    mic: Option<String>,
    system_audio: bool,
    windows: Option<Vec<WinInfo>>,
    area: Option<AreaPick>,
    recorder: Option<Recorder>,
    editor: Option<editor::Editor>,
    saved_geom: Option<(egui::Vec2, Pos2)>,
    recent: Vec<(String, PathBuf, SystemTime)>,
    toast: Option<(String, Instant)>,
    shot: Option<PathBuf>,
    shot_requested: bool,
    frames: u64,
    pending_bar: bool,
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        shot: Option<PathBuf>,
        open_sample: bool,
        open: Option<PathBuf>,
        seek_ms: Option<f64>,
    ) -> Self {
        theme::apply(&cc.egui_ctx);
        let mut app = App {
            screen: Screen::Home,
            mode: Mode::FullScreen,
            countdown_s: 3,
            fps: 60,
            mics: Vec::new(),
            mic: None,
            system_audio: true,
            windows: None,
            area: None,
            recorder: None,
            editor: None,
            saved_geom: None,
            recent: project::list_projects(),
            toast: None,
            shot,
            shot_requested: false,
            frames: 0,
            pending_bar: false,
        };
        app.mics = openloom_capture::audio::microphones()
            .into_iter()
            .map(|d| d.name)
            .collect();
        app.mic = app.mics.first().cloned();
        if let Some(folder) = open {
            match project::Project::load(&folder) {
                Ok(p) => app.open_editor(p),
                Err(e) => app.toast(format!("Could not open: {e}")),
            }
        }
        if open_sample {
            app.open_editor(sample::sample_project());
            if let (Some(ms), Some(ed)) = (seek_ms, app.editor.as_mut()) {
                ed.seek(ms);
            }
        }
        app
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn open_editor(&mut self, p: project::Project) {
        self.editor = Some(editor::Editor::new(p));
        self.screen = Screen::Editor;
    }

    // ---------- window shape changes ----------

    fn save_geom(&mut self, ctx: &egui::Context) {
        let (size, pos) = ctx.input(|i| {
            let vp = i.viewport();
            (
                vp.inner_rect.map(|r| r.size()).unwrap_or(vec2(1180.0, 760.0)),
                vp.outer_rect.map(|r| r.min).unwrap_or(Pos2::new(80.0, 60.0)),
            )
        });
        self.saved_geom = Some((size, pos));
    }

    fn restore_geom(&mut self, ctx: &egui::Context) {
        capture::exclude_from_capture(TITLE, false);
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
        if let Some((size, pos)) = self.saved_geom.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// Shrink the window into the small always-on-top recording bar (hidden from capture).
    fn enter_bar_mode(&mut self, ctx: &egui::Context) {
        if self.saved_geom.is_none() {
            self.save_geom(ctx);
        }
        let mon = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
        let size = vec2(380.0, 52.0);
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(Pos2::new(
            (mon.x - size.x) / 2.0,
            12.0,
        )));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        self.pending_bar = true;
    }

    fn begin(&mut self, ctx: &egui::Context, target: Target) {
        self.enter_bar_mode(ctx);
        self.screen = Screen::Countdown {
            target,
            until: Instant::now() + std::time::Duration::from_secs(self.countdown_s as u64),
        };
    }

    fn start_selected(&mut self, ctx: &egui::Context) {
        match self.mode {
            Mode::FullScreen => self.begin(ctx, Target::Screen),
            Mode::Window => self.windows = Some(capture::list_windows()),
            Mode::Custom => self.start_area_pick(ctx),
        }
    }

    fn start_area_pick(&mut self, ctx: &egui::Context) {
        let Some((w, h, rgba)) = capture::screen_still() else {
            self.toast("Could not read the screen.");
            return;
        };
        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
        let tex = ctx.load_texture("area-still", img, egui::TextureOptions::LINEAR);
        self.area = Some(AreaPick {
            tex,
            img_w: w,
            img_h: h,
            drag_from: None,
            sel: None,
        });
        self.save_geom(ctx);
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        self.screen = Screen::PickArea;
    }

    fn stop_recording(&mut self, ctx: &egui::Context) {
        if let Some(rec) = self.recorder.take() {
            self.restore_geom(ctx);
            match rec.finish() {
                Ok(p) if !p.screen.is_empty() => {
                    if let Some(folder) = p.folder.clone() {
                        if let Err(e) = p.save(&folder) {
                            self.toast(format!("Could not save the project: {e}"));
                        }
                    }
                    self.recent = project::list_projects();
                    self.open_editor(p);
                }
                Ok(p) => {
                    if let Some(folder) = p.folder {
                        let _ = std::fs::remove_dir_all(folder);
                    }
                    self.screen = Screen::Home;
                    self.toast("Nothing was recorded.");
                }
                Err(e) => {
                    self.screen = Screen::Home;
                    self.toast(format!("Recording failed: {e}"));
                }
            }
        }
    }

    // ---------- screens ----------

    fn home(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(BG).inner_margin(egui::Margin::same(28)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                    logo(ui.painter(), r.center(), 14.0);
                    ui.label(RichText::new(TITLE).size(20.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Open project…").clicked() {
                            if let Some(dir) = rfd::FileDialog::new()
                                .set_directory(project::projects_root())
                                .pick_folder()
                            {
                                match project::Project::load(&dir) {
                                    Ok(p) => self.open_editor(p),
                                    Err(e) => self.toast(format!("Could not open: {e}")),
                                }
                            }
                        }
                        if ui.button("Try the sample recording").clicked() {
                            self.open_editor(sample::sample_project());
                        }
                    });
                });
                ui.add_space(26.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("What do you want to record?").size(22.0).strong());
                    ui.label(RichText::new("Pick a source, then press REC.").color(MUTED));
                });
                ui.add_space(22.0);

                // Mode tiles
                let tile = vec2(220.0, 170.0);
                let gap = 26.0;
                let total = tile.x * 3.0 + gap * 2.0;
                let start_x = ui.max_rect().center().x - total / 2.0;
                let top = ui.cursor().min.y;
                let mut clicked = None;
                for (i, (m, label)) in [
                    (Mode::FullScreen, "Full Screen"),
                    (Mode::Custom, "Custom"),
                    (Mode::Window, "Window"),
                ]
                .into_iter()
                .enumerate()
                {
                    let r = Rect::from_min_size(Pos2::new(start_x + i as f32 * (tile.x + gap), top), tile);
                    let resp = ui.interact(r, ui.id().with(("mode", i)), Sense::click());
                    let sel = self.mode == m;
                    let fill = if resp.hovered() { WIDGET } else { CARD };
                    let p = ui.painter();
                    p.rect_filled(r, CornerRadius::same(14), fill);
                    p.rect_stroke(
                        r,
                        CornerRadius::same(14),
                        Stroke::new(if sel { 2.0_f32 } else { 1.0 }, if sel { ACCENT } else { WIDGET }),
                        StrokeKind::Inside,
                    );
                    mode_icon(
                        p,
                        m,
                        Rect::from_center_size(r.center() - vec2(0.0, 18.0), vec2(96.0, 64.0)),
                        sel,
                    );
                    p.text(
                        r.center_bottom() - vec2(0.0, 28.0),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(17.0),
                        TEXT,
                    );
                    if resp.clicked() {
                        self.mode = m;
                        clicked = Some(m);
                    }
                }
                ui.allocate_space(vec2(ui.available_width(), tile.y + 26.0));
                if clicked.is_some() {
                    self.start_selected(ctx);
                }

                // Sources row
                ui.vertical_centered(|ui| {
                    egui::Frame::default()
                        .fill(PANEL)
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(18, 12))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                source_chip(ui, "Camera", "None");
                                ui.label(RichText::new("Microphone").color(MUTED));
                                egui::ComboBox::from_id_salt("mic")
                                    .width(180.0)
                                    .selected_text(self.mic.clone().unwrap_or_else(|| "Off".into()))
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut self.mic, None, "Off");
                                        for m in self.mics.clone() {
                                            ui.selectable_value(&mut self.mic, Some(m.clone()), m);
                                        }
                                    });
                                ui.checkbox(&mut self.system_audio, "System sound");
                                ui.separator();
                                ui.label(RichText::new("FPS").color(MUTED));
                                egui::ComboBox::from_id_salt("fps")
                                    .width(56.0)
                                    .selected_text(self.fps.to_string())
                                    .show_ui(ui, |ui| {
                                        for f in [30u32, 60, 120] {
                                            ui.selectable_value(&mut self.fps, f, f.to_string());
                                        }
                                    });
                                ui.separator();
                                ui.label(RichText::new("Countdown").color(MUTED));
                                egui::ComboBox::from_id_salt("countdown")
                                    .width(64.0)
                                    .selected_text(format!("{}s", self.countdown_s))
                                    .show_ui(ui, |ui| {
                                        for s in [0u32, 3, 5] {
                                            ui.selectable_value(&mut self.countdown_s, s, format!("{s}s"));
                                        }
                                    });
                            });
                        });
                    ui.add_space(18.0);
                    let rec = ui.add_sized(
                        vec2(150.0, 48.0),
                        egui::Button::new(RichText::new("     REC").size(18.0).strong().color(Color32::WHITE))
                            .fill(ACCENT)
                            .corner_radius(CornerRadius::same(24)),
                    );
                    ui.painter()
                        .circle_filled(rec.rect.center() - vec2(26.0, 0.0), 7.0, REC);
                    ui.painter().circle_stroke(
                        rec.rect.center() - vec2(26.0, 0.0),
                        7.0,
                        Stroke::new(1.5_f32, Color32::WHITE),
                    );
                    if rec.clicked() {
                        self.start_selected(ctx);
                    }
                    ui.label(
                        RichText::new("While recording: Ctrl+Alt+P pause / resume · Ctrl+Alt+S finish")
                            .color(MUTED)
                            .size(12.0),
                    );
                });

                ui.add_space(18.0);
                ui.label(RichText::new("Recent recordings").strong());
                if self.recent.is_empty() {
                    ui.label(RichText::new("Your recordings will appear here.").color(MUTED));
                }
                let mut open = None;
                egui::ScrollArea::vertical()
                    .max_height(ui.available_height())
                    .show(ui, |ui| {
                        for (name, path, _) in self.recent.iter().take(12) {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("▶").color(ACCENT_2));
                                if ui.link(name).clicked() {
                                    open = Some(path.clone());
                                }
                            });
                        }
                    });
                if let Some(path) = open {
                    match project::Project::load(&path) {
                        Ok(p) => self.open_editor(p),
                        Err(e) => self.toast(format!("Could not open: {e}")),
                    }
                }
            });

        // Window chooser
        if let Some(list) = self.windows.clone() {
            let mut close = false;
            let mut pick = None;
            egui::Window::new("Select a window to record")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
                .fixed_size(vec2(460.0, 380.0))
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        if list.is_empty() {
                            ui.label(RichText::new("No windows found.").color(MUTED));
                        }
                        for w in &list {
                            let txt = format!("{}   ({}×{})", w.title, w.w, w.h);
                            if ui
                                .add_sized(
                                    vec2(430.0, 28.0),
                                    egui::Button::new(txt).wrap_mode(egui::TextWrapMode::Truncate),
                                )
                                .clicked()
                            {
                                pick = Some(w.hwnd);
                            }
                        }
                    });
                    ui.add_space(6.0);
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            if let Some(h) = pick {
                self.windows = None;
                self.begin(ctx, Target::Window(h));
            } else if close {
                self.windows = None;
            }
        }
    }

    fn pick_area(&mut self, ctx: &egui::Context) {
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut go: Option<Target> = None;
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let Some(a) = self.area.as_mut() else { return };
            let full = ui.max_rect();
            let resp = ui.allocate_rect(full, Sense::click_and_drag());
            let p = ui.painter();
            p.image(
                a.tex.id(),
                full,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            if resp.drag_started() {
                a.drag_from = resp.interact_pointer_pos();
            }
            if let (Some(from), Some(now)) = (a.drag_from, resp.interact_pointer_pos()) {
                if resp.dragged() {
                    a.sel = Some(Rect::from_two_pos(from, now));
                }
            }
            if resp.drag_stopped() {
                a.drag_from = None;
            }
            let dim = Color32::from_black_alpha(140);
            match a.sel {
                Some(s) => {
                    for r in [
                        Rect::from_min_max(full.min, Pos2::new(full.max.x, s.min.y)),
                        Rect::from_min_max(Pos2::new(full.min.x, s.max.y), full.max),
                        Rect::from_min_max(Pos2::new(full.min.x, s.min.y), Pos2::new(s.min.x, s.max.y)),
                        Rect::from_min_max(Pos2::new(s.max.x, s.min.y), Pos2::new(full.max.x, s.max.y)),
                    ] {
                        p.rect_filled(r, CornerRadius::ZERO, dim);
                    }
                    p.rect_stroke(s, CornerRadius::ZERO, Stroke::new(2.0_f32, ACCENT), StrokeKind::Outside);
                    let kx = a.img_w as f32 / full.width();
                    let ky = a.img_h as f32 / full.height();
                    let (pw, ph) = ((s.width() * kx) as i32, (s.height() * ky) as i32);
                    p.text(
                        s.left_top() - vec2(0.0, 6.0),
                        Align2::LEFT_BOTTOM,
                        format!("{pw} × {ph}"),
                        FontId::proportional(14.0),
                        Color32::WHITE,
                    );
                    if s.width() > 40.0 && s.height() > 30.0 && a.drag_from.is_none() {
                        let br = Rect::from_min_size(
                            Pos2::new(s.max.x - 230.0, (s.max.y + 8.0).min(full.max.y - 40.0)),
                            vec2(230.0, 34.0),
                        );
                        let ui_btn = ui.put(
                            br,
                            egui::Button::new(RichText::new("Start recording").color(Color32::WHITE)).fill(ACCENT),
                        );
                        if ui_btn.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            go = Some(Target::Region {
                                x: ((s.min.x - full.min.x) * kx) as i32,
                                y: ((s.min.y - full.min.y) * ky) as i32,
                                w: pw.max(16),
                                h: ph.max(16),
                            });
                        }
                    }
                }
                None => {
                    p.rect_filled(full, CornerRadius::ZERO, dim);
                    p.text(
                        full.center(),
                        Align2::CENTER_CENTER,
                        "Drag to select the area to record  ·  Esc to cancel",
                        FontId::proportional(22.0),
                        Color32::WHITE,
                    );
                }
            }
            if resp.secondary_clicked() {
                cancel = true;
            }
        });
        if let Some(t) = go {
            self.area = None;
            self.begin(ctx, t);
        } else if cancel {
            self.area = None;
            self.restore_geom(ctx);
            self.screen = Screen::Home;
        }
    }

    fn bar(&mut self, ctx: &egui::Context) {
        let mut stop = false;
        let mut restart = false;
        let mut cancel = false;
        let counting = match self.screen {
            Screen::Countdown { until, .. } => Some(until.saturating_duration_since(Instant::now())),
            _ => None,
        };
        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    if let Some(left) = counting {
                        ui.label(
                            RichText::new(format!("Recording starts in {}", left.as_secs() + 1))
                                .size(16.0)
                                .strong(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Cancel").clicked() {
                                cancel = true;
                            }
                        });
                        return;
                    }
                    let Some(rec) = self.recorder.as_ref() else {
                        return;
                    };
                    let paused = rec.is_paused();
                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                    let blink = (ctx.input(|i| i.time) * 2.0) as i64 % 2 == 0;
                    ui.painter().circle_filled(
                        r.center(),
                        6.0,
                        if paused || blink { REC } else { REC.gamma_multiply(0.4) },
                    );
                    let ms = rec.elapsed_ms() as u64;
                    ui.label(
                        RichText::new(format!(
                            "{:02}:{:02}:{:02}",
                            ms / 3_600_000,
                            ms / 60_000 % 60,
                            ms / 1000 % 60
                        ))
                        .monospace()
                        .size(16.0),
                    );
                    if ui.button(if paused { "Resume" } else { "Pause" }).clicked() {
                        rec.set_paused(!paused);
                    }
                    if ui.button("Restart").clicked() {
                        restart = true;
                    }
                    if ui
                        .add(egui::Button::new(RichText::new("■ Stop").color(Color32::WHITE)).fill(REC))
                        .clicked()
                    {
                        stop = true;
                    }
                });
            });
        if let Some(rec) = self.recorder.as_ref() {
            if rec.hotkey_stop.swap(false, std::sync::atomic::Ordering::Relaxed) {
                stop = true;
            }
            if rec.hotkey_pause.swap(false, std::sync::atomic::Ordering::Relaxed) {
                rec.set_paused(!rec.is_paused());
            }
        }
        if cancel {
            self.restore_geom(ctx);
            self.screen = Screen::Home;
            return;
        }
        if let Screen::Countdown { target, .. } = self.screen {
            if counting.map(|d| d.is_zero()).unwrap_or(false) {
                let settings = RecordSettings {
                    fps: self.fps,
                    microphone: self.mic.clone().map(Some),
                    system_audio: self.system_audio,
                };
                match Recorder::start(target, &settings, recording_name()) {
                    Ok(r) => {
                        for w in &r.warnings {
                            self.toast(w.clone());
                        }
                        self.recorder = Some(r);
                        self.screen = Screen::Recording;
                    }
                    Err(e) => {
                        self.restore_geom(ctx);
                        self.screen = Screen::Home;
                        self.toast(e);
                    }
                }
            }
        }
        if restart {
            if let Some(rec) = self.recorder.take() {
                rec.discard();
            }
            self.restore_geom(ctx);
            self.screen = Screen::Home;
            self.start_selected(ctx);
        } else if stop {
            self.stop_recording(ctx);
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        [0.086, 0.09, 0.10, 1.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        if self.pending_bar {
            // The bar exists now; keep it out of the recording.
            capture::exclude_from_capture(TITLE, true);
            self.pending_bar = false;
        }
        match self.screen {
            Screen::Home => self.home(ctx),
            Screen::PickArea => self.pick_area(ctx),
            Screen::Countdown { .. } | Screen::Recording => self.bar(ctx),
            Screen::Editor => {
                let mut back = false;
                if let Some(ed) = self.editor.as_mut() {
                    back = ed.ui(ctx);
                }
                if back {
                    self.editor = None;
                    self.recent = project::list_projects();
                    self.screen = Screen::Home;
                }
            }
        }
        if let Some((msg, at)) = &self.toast {
            if at.elapsed().as_secs_f32() < 4.0 {
                egui::Area::new(egui::Id::new("toast"))
                    .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
                    .show(ctx, |ui| {
                        egui::Frame::default()
                            .fill(WIDGET)
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(14, 8))
                            .show(ui, |ui| {
                                ui.label(msg.as_str());
                            });
                    });
            } else {
                self.toast = None;
            }
        }

        // --screenshot: draw ~120 frames, save the picture, quit.
        if let Some(path) = self.shot.clone() {
            if self.frames >= 120 && !self.shot_requested {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
                self.shot_requested = true;
            }
            let img = ctx.input(|i| {
                i.raw.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(img) = img {
                let [w, h] = img.size;
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = image::save_buffer(&path, img.as_raw(), w as u32, h as u32, image::ColorType::Rgba8);
                std::process::exit(0);
            }
        }
        ctx.request_repaint();
    }
}

fn logo(p: &egui::Painter, c: Pos2, r: f32) {
    p.circle_stroke(c, r, Stroke::new(3.0_f32, ACCENT));
    p.circle_stroke(c, r * 0.55, Stroke::new(2.5_f32, ZOOM));
    p.circle_filled(c, r * 0.2, ACCENT_2);
}

fn source_chip(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(RichText::new(label).color(MUTED));
    ui.add_enabled(false, egui::Button::new(value))
        .on_disabled_hover_text("Not in this version yet.");
}

fn mode_icon(p: &egui::Painter, m: Mode, r: Rect, sel: bool) {
    let c = if sel { ACCENT_2 } else { TEXT };
    let st = Stroke::new(2.5_f32, c);
    match m {
        Mode::FullScreen => {
            let s = Rect::from_min_size(r.min, vec2(r.width(), r.height() - 12.0));
            p.rect_stroke(s, CornerRadius::same(6), st, StrokeKind::Inside);
            p.line_segment(
                [Pos2::new(r.center().x, s.max.y), Pos2::new(r.center().x, r.max.y - 2.0)],
                st,
            );
            p.line_segment(
                [
                    Pos2::new(r.center().x - 18.0, r.max.y - 1.0),
                    Pos2::new(r.center().x + 18.0, r.max.y - 1.0),
                ],
                st,
            );
            for (a, b) in [
                (s.left_top(), vec2(1.0, 1.0)),
                (s.right_top(), vec2(-1.0, 1.0)),
                (s.left_bottom(), vec2(1.0, -1.0)),
                (s.right_bottom(), vec2(-1.0, -1.0)),
            ] {
                let o = a + b * 10.0;
                p.line_segment([o, o + vec2(b.x * 10.0, 0.0)], Stroke::new(2.0_f32, c));
                p.line_segment([o, o + vec2(0.0, b.y * 10.0)], Stroke::new(2.0_f32, c));
            }
        }
        Mode::Custom => {
            let s = r.shrink(4.0);
            let dash = 8.0;
            let edges = [
                (s.left_top(), s.right_top()),
                (s.right_top(), s.right_bottom()),
                (s.right_bottom(), s.left_bottom()),
                (s.left_bottom(), s.left_top()),
            ];
            for (a, b) in edges {
                let len = (b - a).length();
                let dir = (b - a) / len;
                let mut d = 0.0;
                while d < len {
                    p.line_segment([a + dir * d, a + dir * (d + dash).min(len)], st);
                    d += dash * 2.0;
                }
            }
            p.circle_filled(s.center(), 6.0, c);
        }
        Mode::Window => {
            p.rect_stroke(r, CornerRadius::same(6), st, StrokeKind::Inside);
            p.line_segment(
                [Pos2::new(r.min.x, r.min.y + 14.0), Pos2::new(r.max.x, r.min.y + 14.0)],
                st,
            );
            for i in 0..3 {
                p.circle_filled(Pos2::new(r.min.x + 10.0 + i as f32 * 9.0, r.min.y + 7.5), 2.5, c);
            }
        }
    }
}

/// "Recording 2026-12-15 10.42.07" in UTC.
fn recording_name() -> String {
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "Recording {y}-{m:02}-{d:02} {:02}.{:02}.{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn selftest_record(keep: bool) -> bool {
    let name = format!("selftest-{}", std::process::id());
    let settings = RecordSettings {
        fps: 60,
        microphone: None,
        system_audio: true,
    };
    let rec = match Recorder::start(Target::Screen, &settings, name) {
        Ok(r) => r,
        Err(e) => {
            println!("FAIL start: {e}");
            return false;
        }
    };
    std::thread::sleep(std::time::Duration::from_millis(3000));
    let captured = rec.frames();
    let p = match rec.finish() {
        Ok(p) => p,
        Err(e) => {
            println!("FAIL finish: {e}");
            return false;
        }
    };
    let folder = p.folder.clone().unwrap_or_default();
    let mut ok = !p.screen.is_empty();
    for i in 0..p.screen.len() {
        let path = p.clip_path(i).unwrap_or_default();
        match openloom_media::VideoReader::open(&path) {
            Ok(mut r) => {
                let mut n = 0u32;
                while let Ok(Some(_)) = r.next_frame() {
                    n += 1;
                }
                let c = &p.screen[i];
                let expected = (c.end_ms - c.start_ms) / 1000.0 * 60.0;
                let fps = n as f64 / ((c.end_ms - c.start_ms) / 1000.0);
                let good = (n as f64 - expected).abs() <= 6.0 && r.size() == (p.width, p.height);
                ok &= good;
                println!(
                    "{} {}: {}x{} {n} frames in {:.0} ms = {fps:.1} fps",
                    if good { "ok  " } else { "FAIL" },
                    c.file,
                    r.size().0,
                    r.size().1,
                    c.end_ms - c.start_ms
                );
            }
            Err(e) => {
                ok = false;
                println!("FAIL open {}: {e}", path.display());
            }
        }
    }
    println!("captured {captured} new frames; mouse samples {}", p.mouse.len());
    for a in &p.audio {
        println!("audio {:?} {}: {:.0}..{:.0} ms", a.kind, a.file, a.start_ms, a.end_ms);
    }
    if keep {
        if let Err(e) = p.save(&folder) {
            println!("FAIL save: {e}");
            return false;
        }
        println!("kept {}", folder.display());
    } else {
        let _ = std::fs::remove_dir_all(folder);
    }
    ok
}

fn window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../../assets/icon-256.png"))
        .ok()?
        .to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    // Installer and updater hooks: handles --veloapp-* arguments and exits when it does.
    velopack::VelopackApp::build().run();

    // Real pixels for capture and cursor positions on scaled displays.
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    let args: Vec<String> = std::env::args().collect();
    let shot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let open_sample = args.iter().any(|a| a == "--open-sample");
    let open = args
        .iter()
        .position(|a| a == "--open")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let seek_ms = args
        .iter()
        .position(|a| a == "--seek")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<f64>().ok());

    // Developer check: record the screen for 2 s without a window, save, and report.
    if args.iter().any(|a| a == "--selftest-export") {
        let dir = std::env::temp_dir().join("open-loom-selftest-export");
        let _ = std::fs::create_dir_all(&dir);
        for (fmt, ext) in [(export::Format::Mp4, "mp4"), (export::Format::Gif, "gif")] {
            let mut p = sample::sample_project();
            p.trim_end = 3000.0;
            let job = export::start(
                p,
                export::Options {
                    format: fmt,
                    resolution: 3,
                    fps: 15,
                    quality: export::Quality::Medium,
                    path: dir.join(format!("t.{ext}")),
                },
            );
            let t0 = Instant::now();
            loop {
                let r = job.status.lock().ok().and_then(|s| s.result.clone());
                if let Some(r) = r {
                    let size = r
                        .as_ref()
                        .ok()
                        .and_then(|p| std::fs::metadata(p).ok())
                        .map(|m| m.len())
                        .unwrap_or(0);
                    println!(
                        "{ext}: {:?} bytes={size} secs={:.1}",
                        r.map(|_| "ok"),
                        t0.elapsed().as_secs_f32()
                    );
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(());
    }
    // Developer check: record the main display for 3 s at 60 fps and verify the video file.
    if args.iter().any(|a| a == "--selftest-record") {
        let ok = selftest_record(args.iter().any(|a| a == "--keep"));
        std::process::exit(if ok { 0 } else { 1 });
    }

    let mut vp = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([360.0, 52.0]);
    if let Some(icon) = window_icon() {
        vp = vp.with_icon(std::sync::Arc::new(icon));
    }
    if shot.is_some() {
        vp = vp.with_active(false);
        #[cfg(windows)]
        {
            vp = vp.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let options = eframe::NativeOptions {
        viewport: vp,
        run_and_return: false,
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, shot, open_sample, open, seek_ms)))),
    )
}
