#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assist;
mod bubble;
mod capture;
mod editor;
mod export;
mod glass;
mod home;
mod mcp;
mod pictures;
mod sample;
mod selftest;
mod theme;
mod widgets;

use capture::{RecordSettings, Recorder, Target, WinInfo};
use eframe::egui_wgpu::RenderState;
use egui::{vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind};
use glass::Glass;
use openloom_capture::camera::CameraFeed;
use openloom_core::project;
use openloom_media::camera::CameraInfo;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};
use theme::*;

pub const TITLE: &str = "Open Loom";

const SHOT_AFTER: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    FullScreen,
    Custom,
    Window,
    Camera,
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
    cameras: Vec<CameraInfo>,
    /// Chosen camera; `None` records none.
    camera: Option<CameraInfo>,
    /// The chosen camera, open and previewing.
    feed: Option<Arc<CameraFeed>>,
    /// A camera being opened in the background.
    opening: Option<mpsc::Receiver<Result<CameraFeed, String>>>,
    bubble: bubble::Bubble,
    /// Screen rectangle of the current recording.
    area_px: Option<(i32, i32, i32, i32)>,
    logo: egui::TextureHandle,
    gpu: RenderState,
    windows: Option<Vec<WinInfo>>,
    area: Option<AreaPick>,
    recorder: Option<Recorder>,
    editor: Option<editor::Editor>,
    saved_geom: Option<(egui::Vec2, Pos2)>,
    recent: Vec<(String, PathBuf, SystemTime)>,
    toast: Option<(String, Instant)>,
    shot: Option<PathBuf>,
    shot_requested: bool,
    started: Instant,
    pending_bar: bool,
    play_check: Option<selftest::PlayCheck>,
    record_check: Option<RecordCheck>,
}

/// Progress of `--record`.
struct RecordCheck {
    length_ms: f64,
    started: bool,
}

/// What the command line asked for.
struct Launch {
    shot: Option<PathBuf>,
    open_sample: bool,
    open: Option<PathBuf>,
    seek_ms: Option<f64>,
    /// Turn the first camera on.
    camera: bool,
    /// Play the opened project, print how smoothly it went, quit.
    play: bool,
    /// Record the screen for this long through the normal screens, report, quit.
    record_ms: Option<f64>,
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        Launch {
            shot,
            open_sample,
            open,
            seek_ms,
            camera,
            play,
            record_ms,
        }: Launch,
    ) -> Result<Self, String> {
        theme::apply(&cc.egui_ctx);
        let gpu = cc.wgpu_render_state.clone().ok_or("no graphics adapter found")?;
        glass::install(&gpu);
        let mut app = App {
            screen: Screen::Home,
            mode: Mode::FullScreen,
            countdown_s: 3,
            fps: 60,
            mics: Vec::new(),
            mic: None,
            system_audio: true,
            cameras: openloom_media::camera::cameras(),
            camera: None,
            feed: None,
            opening: None,
            bubble: bubble::Bubble::default(),
            area_px: None,
            logo: logo(&cc.egui_ctx),
            gpu,
            windows: None,
            area: None,
            recorder: None,
            editor: None,
            saved_geom: None,
            recent: project::list_projects(),
            toast: None,
            shot,
            shot_requested: false,
            started: Instant::now(),
            pending_bar: false,
            play_check: play.then(selftest::PlayCheck::default),
            record_check: record_ms.map(|length_ms| RecordCheck {
                length_ms,
                started: false,
            }),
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
        }
        if let (Some(ms), Some(ed)) = (seek_ms, app.editor.as_mut()) {
            ed.seek(ms);
        }
        if camera {
            app.choose_camera(app.cameras.first().cloned());
        }
        Ok(app)
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn open_editor(&mut self, p: project::Project) {
        self.editor = Some(editor::Editor::new(p, self.gpu.clone()));
        self.screen = Screen::Editor;
    }

    // ---------- camera ----------

    /// Open the chosen camera without holding up the window (it can take a second).
    fn choose_camera(&mut self, camera: Option<CameraInfo>) {
        self.feed = None;
        self.opening = None;
        self.camera = camera;
        let Some(id) = self.camera.as_ref().map(|c| c.id.clone()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.opening = Some(rx);
        std::thread::spawn(move || tx.send(CameraFeed::open(&id)));
    }

    fn poll_camera(&mut self) {
        if let Some(r) = self.opening.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.opening = None;
            match r {
                Ok(f) => self.feed = Some(Arc::new(f)),
                Err(e) => {
                    self.camera = None;
                    self.toast(format!("Could not open the camera: {e}"));
                }
            }
        }
        if let Some(e) = self.feed.as_ref().and_then(|f| f.error()) {
            self.toast(format!("The camera stopped: {e}"));
            if self.recorder.is_none() {
                self.choose_camera(None);
            }
        }
    }

    /// The camera floats over the desktop from the moment it is chosen until recording ends.
    fn show_bubble(&mut self, ctx: &egui::Context) {
        let wanted = matches!(self.screen, Screen::Home | Screen::Countdown { .. } | Screen::Recording);
        match self.feed.clone().filter(|_| wanted) {
            Some(feed) => self.bubble.show(ctx, &feed),
            None => self.bubble.closed(),
        }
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
            until: Instant::now() + Duration::from_secs(self.countdown_s as u64),
        };
    }

    fn start_selected(&mut self, ctx: &egui::Context) {
        match self.mode {
            Mode::FullScreen => self.begin(ctx, Target::Screen),
            Mode::Window => self.windows = Some(capture::list_windows()),
            Mode::Custom => self.start_area_pick(ctx),
            Mode::Camera => {
                if self.camera.is_none() {
                    self.choose_camera(self.cameras.first().cloned());
                }
                if self.camera.is_some() {
                    self.begin(ctx, Target::Camera);
                } else {
                    self.toast("No camera found.");
                }
            }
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
                Ok((mut p, warnings)) if !p.screen.is_empty() || p.camera.is_some() => {
                    for w in warnings {
                        self.toast(w);
                    }
                    let spot = self.bubble.spot.zip(self.area_px);
                    if let Some((x, y, size)) = spot.and_then(|(s, area)| bubble::place(s, area)) {
                        let c = &mut p.settings.camera;
                        (c.x, c.y, c.size) = (x, y, size);
                    }
                    // Let go of the camera so its light turns off while editing.
                    self.choose_camera(None);
                    if let Some(folder) = p.folder.clone() {
                        if let Err(e) = p.save(&folder) {
                            self.toast(format!("Could not save the project: {e}"));
                        }
                    }
                    self.recent = project::list_projects();
                    self.open_editor(p);
                }
                Ok((p, _)) => {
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

    /// Drive a recording from start to editor, the way a person would.
    fn run_record_check(&mut self, ctx: &egui::Context) {
        const SETTLE: Duration = Duration::from_secs(1);
        let Some(check) = &mut self.record_check else { return };
        match self.screen {
            Screen::Home if check.started => {
                let why = self.toast.as_ref().map_or("no reason given", |(m, _)| m.as_str());
                println!("FAIL recording: {why}");
                std::process::exit(1);
            }
            Screen::Home if self.opening.is_none() && self.started.elapsed() > SETTLE => {
                check.started = true;
                self.begin(ctx, Target::Screen);
            }
            Screen::Recording => {
                let done = check.length_ms;
                if self.recorder.as_ref().is_some_and(|r| r.elapsed_ms() >= done) {
                    self.stop_recording(ctx);
                }
            }
            Screen::Editor => {
                self.record_check = None;
                if let Some(p) = self.recent.first() {
                    println!("ok   recorded, saved and opened {p:?}");
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            _ => {}
        }
    }

    /// Redraw only as often as something moves, to leave the processor to the recording.
    fn schedule_repaint(&self, ctx: &egui::Context) {
        const CAMERA_FRAME: Duration = Duration::from_millis(16);
        const CLOCK_TICK: Duration = Duration::from_millis(50);
        const IDLE: Duration = Duration::from_millis(500);
        let playing = self.editor.as_ref().is_some_and(|e| e.is_moving());
        if self.shot.is_some() || (matches!(self.screen, Screen::Editor) && playing) {
            ctx.request_repaint();
        } else if self.feed.is_some() {
            ctx.request_repaint_after(CAMERA_FRAME);
        } else if self.opening.is_some() || matches!(self.screen, Screen::Countdown { .. } | Screen::Recording) {
            ctx.request_repaint_after(CLOCK_TICK);
        } else {
            ctx.request_repaint_after(IDLE);
        }
    }

    // ---------- screens ----------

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
                    p.rect_stroke(s, CornerRadius::ZERO, Stroke::new(2.0_f32, TEXT), StrokeKind::Outside);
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
                        let ui_btn = ui.put(br, primary("Start recording").corner_radius(CornerRadius::same(17)));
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
            .frame(egui::Frame::default().inner_margin(egui::Margin::symmetric(16, 8)))
            .show(ctx, |ui| {
                glass::backdrop(ctx, HOME_LIGHT);
                let whole = Glass { radius: 0.0, ..PANE };
                // The rim falls outside the window.
                glass::panel(ui.painter(), ctx.screen_rect().expand(30.0), whole, HOME_LIGHT);
                ui.horizontal_centered(|ui| {
                    if let Some(left) = counting {
                        ui.label(semibold(format!("Recording starts in {}", left.as_secs() + 1), 16.0));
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
            // A camera that is still starting up holds the recording back rather than being left out.
            if self.opening.is_none() && counting.map(|d| d.is_zero()).unwrap_or(false) {
                self.area_px = capture::target_rect(target);
                let settings = RecordSettings {
                    fps: self.fps,
                    microphone: self.mic.clone().map(Some),
                    system_audio: self.system_audio,
                    camera: self.feed.clone(),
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
        INK.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let (Some(check), Some(editor)) = (&mut self.play_check, &mut self.editor) {
            if check.frame(editor) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.poll_camera();
        self.run_record_check(ctx);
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
        self.show_bubble(ctx);
        if let Some((msg, at)) = &self.toast {
            if at.elapsed().as_secs_f32() < 4.0 {
                egui::Area::new(egui::Id::new("toast"))
                    .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
                    .show(ctx, |ui| {
                        egui::Frame::default()
                            .fill(POPUP)
                            .corner_radius(CornerRadius::same(18))
                            .inner_margin(egui::Margin::symmetric(18, 10))
                            .show(ui, |ui| {
                                ui.label(msg.as_str());
                            });
                    });
            } else {
                self.toast = None;
            }
        }

        // --screenshot: give videos time to open, save the picture, quit. Counting frames is not
        // enough: a covered window draws them without waiting for the display.
        if let Some(path) = self.shot.clone() {
            if self.started.elapsed() > SHOT_AFTER && !self.shot_requested {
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
        self.schedule_repaint(ctx);
    }
}

fn logo(ctx: &egui::Context) -> egui::TextureHandle {
    let img = window_icon()
        .map(|i| egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba))
        .unwrap_or_else(|| egui::ColorImage::new([1, 1], REC));
    ctx.load_texture("logo", img, egui::TextureOptions::LINEAR)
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

/// Draw with DirectX 12 or Vulkan only. eframe would also load the OpenGL driver just to ask
/// what it can do, and Intel's sometimes crashes when the app closes.
fn graphics() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    let mut setup = WgpuSetupCreateNew::default();
    setup.instance_descriptor.backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
    WgpuConfiguration {
        wgpu_setup: WgpuSetup::CreateNew(setup),
        ..Default::default()
    }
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

    let has = |flag: &str| args.iter().any(|a| a == flag);
    if has("--mcp") {
        let (input, output) = (std::io::stdin().lock(), std::io::stdout().lock());
        let served = mcp::serve(input, output, &mut assist::Editor::default());
        std::process::exit(if served.is_ok() { 0 } else { 1 });
    }
    if has("--selftest-export") {
        let ok = match &open {
            Some(folder) => selftest::export_project(folder),
            None => selftest::export(),
        };
        std::process::exit(if ok { 0 } else { 1 });
    }
    if has("--selftest-record") {
        let fps = if has("--120") { 120 } else { 60 };
        let ok = selftest::record(has("--keep"), has("--camera"), fps);
        std::process::exit(if ok { 0 } else { 1 });
    }

    let launch = Launch {
        shot,
        open_sample,
        open,
        seek_ms,
        camera: has("--camera"),
        play: has("--play"),
        record_ms: args
            .iter()
            .position(|a| a == "--record")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<f64>().ok())
            .map(|seconds| seconds * 1000.0),
    };
    let mut vp = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([360.0, 52.0]);
    if let Some(icon) = window_icon() {
        vp = vp.with_icon(std::sync::Arc::new(icon));
    }
    if launch.shot.is_some() {
        vp = vp.with_active(false);
        #[cfg(windows)]
        {
            vp = vp.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let options = eframe::NativeOptions {
        viewport: vp,
        run_and_return: false,
        wgpu_options: graphics(),
        ..Default::default()
    };
    eframe::run_native(TITLE, options, Box::new(move |cc| Ok(Box::new(App::new(cc, launch)?))))
}
