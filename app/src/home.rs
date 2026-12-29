//! The start screen: what to record, with which devices, and recent recordings.

use crate::glass;
use crate::theme::*;
use crate::widgets::picker;
use crate::{capture::Target, sample, App, Mode, TITLE};
use egui::{vec2, Align2, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind};
use openloom_core::project;
use std::path::Path;
use std::time::SystemTime;

const SIDE: i8 = 44;
const TILE_GAP: f32 = 16.0;
const TILE_HEIGHT: f32 = 188.0;
/// Tiles two by two are lower, with a small icon beside the title.
const LOW_TILE_HEIGHT: f32 = 98.0;
const BAR_HEIGHT: f32 = 72.0;
const CARD_HEIGHT: f32 = 58.0;
const MOST_CARDS_PER_ROW: f32 = 3.0;
/// Narrower than these, tiles and cards take fewer columns and the bar takes three rows.
const MIN_TILE: f32 = 210.0;
const MIN_CARD: f32 = 230.0;
const MIN_BAR: f32 = 1070.0;
const TALL_BAR_HEIGHT: f32 = 172.0;
const MOST_RECENT: usize = 12;

const MODES: [(Mode, &str, &str); 4] = [
    (Mode::FullScreen, "Full screen", "Everything on your display"),
    (Mode::Custom, "Area", "A part you drag out"),
    (Mode::Window, "Window", "One app, even when covered"),
    (Mode::Camera, "Camera", "Only you"),
];

impl App {
    pub(crate) fn home(&mut self, ctx: &egui::Context) {
        glass::backdrop(ctx, HOME_LIGHT);
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                // Inside the scroll area, so it does not cut the shadows off.
                let margin = egui::Margin::symmetric(SIDE, 28);
                egui::Frame::default()
                    .inner_margin(margin)
                    .show(ui, |ui| self.home_rows(ui));
            });
        });
        self.window_chooser(ctx);
    }

    fn home_rows(&mut self, ui: &mut egui::Ui) {
        self.title_row(ui);
        ui.add_space(38.0);
        ui.label(semibold("What do you want to record?", 34.0));
        let keys = "While recording, Ctrl+Alt+P pauses and Ctrl+Alt+S finishes.";
        ui.label(RichText::new(keys).color(MUTED));
        ui.add_space(20.0);
        let tile = self.mode_tiles(ui);
        ui.add_space(TILE_GAP);
        let button = self.record_bar(ui);
        if tile || button {
            self.start_selected(ui.ctx());
        }
        ui.add_space(26.0);
        self.recent_cards(ui);
    }

    fn open_folder(&mut self, folder: &Path) {
        match project::Project::load(folder) {
            Ok(p) => self.open_editor(p),
            Err(e) => self.toast(format!("Could not open: {e}")),
        }
    }

    fn title_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(&self.logo).fit_to_exact_size(vec2(32.0, 32.0)));
            ui.label(semibold(TITLE, 17.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if quiet_button(ui, "Open project…") {
                    let dialog = rfd::FileDialog::new().set_directory(project::projects_root());
                    if let Some(dir) = dialog.pick_folder() {
                        self.open_folder(&dir);
                    }
                }
                if quiet_button(ui, "Try the sample") {
                    self.open_editor(sample::sample_project());
                }
            });
        });
    }

    /// True when a tile was clicked.
    fn mode_tiles(&mut self, ui: &mut egui::Ui) -> bool {
        let count = MODES.len();
        let fits = |n: usize| (ui.available_width() - TILE_GAP * (n - 1) as f32) / n as f32;
        let columns = if fits(count) < MIN_TILE { 2 } else { count };
        let width = fits(columns);
        let low = columns < count;
        let tile_height = if low { LOW_TILE_HEIGHT } else { TILE_HEIGHT };
        let rows = count.div_ceil(columns) as f32;
        let height = rows * (tile_height + TILE_GAP) - TILE_GAP;
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let mut clicked = false;
        for (i, (mode, label, about)) in MODES.into_iter().enumerate() {
            let corner = area.min
                + vec2(
                    (i % columns) as f32 * (width + TILE_GAP),
                    (i / columns) as f32 * (tile_height + TILE_GAP),
                );
            let r = Rect::from_min_size(corner, vec2(width, tile_height));
            let resp = ui.interact(r, ui.id().with(("mode", i)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
            let p = ui.painter();
            glass::panel(p, r, TILE, HOME_LIGHT);
            let bright = resp.hovered() || resp.has_focus();
            if resp.has_focus() {
                p.rect_stroke(
                    r,
                    CornerRadius::same(26),
                    Stroke::new(2.0_f32, TEXT),
                    StrokeKind::Inside,
                );
            }
            let icon = if low {
                Rect::from_min_size(r.min + vec2(width - 68.0, 20.0), vec2(46.0, 32.0))
            } else {
                Rect::from_min_size(r.min + vec2(24.0, 24.0), vec2(72.0, 50.0))
            };
            mode_icon(p, mode, icon, bright);
            let text = r.left_bottom() + vec2(24.0, -46.0);
            p.text(text, Align2::LEFT_BOTTOM, label, semibold_font(19.0), TEXT);
            p.text(
                text + vec2(0.0, 22.0),
                Align2::LEFT_BOTTOM,
                about,
                FontId::proportional(13.0),
                TEXT,
            );
            if resp.clicked() {
                self.mode = mode;
                clicked = true;
            }
        }
        clicked
    }

    /// Camera, sound and speed on one glass bar; true when REC was pressed.
    fn record_bar(&mut self, ui: &mut egui::Ui) -> bool {
        let wide = ui.available_width() >= MIN_BAR;
        let height = if wide { BAR_HEIGHT } else { TALL_BAR_HEIGHT };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let glass = glass::Glass {
            radius: BAR_HEIGHT / 2.0,
            ..PANE
        };
        glass::panel(ui.painter(), r, glass, HOME_LIGHT);
        let inside = r.shrink2(vec2(28.0, 0.0));
        let line = |top: f32, height: f32| {
            let row = Rect::from_min_size(inside.min + vec2(0.0, top), vec2(inside.width(), height));
            let layout = egui::Layout::left_to_right(egui::Align::Center);
            egui::UiBuilder::new().max_rect(row).layout(layout)
        };
        let button = if wide {
            let mut row = ui.new_child(line(0.0, BAR_HEIGHT));
            self.device_options(&mut row);
            row.add_space(10.0);
            self.speed_options(&mut row);
            Rect::from_min_max(r.max - vec2(138.0, BAR_HEIGHT - 10.0), r.max - vec2(10.0, 10.0))
        } else {
            self.device_options(&mut ui.new_child(line(12.0, 40.0)));
            self.speed_options(&mut ui.new_child(line(54.0, 40.0)));
            Rect::from_min_max(Pos2::new(r.min.x + 10.0, r.max.y - 62.0), r.max - vec2(10.0, 10.0))
        };
        let resp = ui.interact(button, ui.id().with("rec"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Record"));
        let coral = glass::Glass {
            radius: button.height() / 2.0,
            tint: REC.gamma_multiply(0.94),
            reacts: true,
        };
        let p = ui.painter();
        glass::panel(p, button, coral, HOME_LIGHT);
        if resp.has_focus() {
            p.rect_stroke(
                button,
                CornerRadius::same(26),
                Stroke::new(2.0_f32, TEXT),
                StrokeKind::Inside,
            );
        }
        p.circle_filled(button.center() - vec2(27.0, 0.0), 6.5, INK);
        p.text(
            button.center() + vec2(9.0, 0.0),
            Align2::CENTER_CENTER,
            "Record",
            semibold_font(15.0),
            INK,
        );
        resp.clicked()
    }

    fn device_options(&mut self, ui: &mut egui::Ui) {
        let caption = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).color(MUTED));
        caption(ui, "Camera");
        let name = self.camera.as_ref().map_or("Off", |c| c.name.as_str()).to_string();
        let mut chosen = None;
        picker(ui, "camera", 170.0, name, |ui| {
            if ui.selectable_label(self.camera.is_none(), "Off").clicked() {
                chosen = Some(None);
            }
            for c in &self.cameras {
                if ui.selectable_label(self.camera.as_ref() == Some(c), &c.name).clicked() {
                    chosen = Some(Some(c.clone()));
                }
            }
        });
        if let Some(c) = chosen {
            self.choose_camera(c);
        }
        ui.add_space(10.0);
        caption(ui, "Microphone");
        let name = self.mic.clone().unwrap_or_else(|| "Off".into());
        picker(ui, "mic", 170.0, name, |ui| {
            ui.selectable_value(&mut self.mic, None, "Off");
            for m in &self.mics {
                ui.selectable_value(&mut self.mic, Some(m.clone()), m);
            }
        });
    }

    fn speed_options(&mut self, ui: &mut egui::Ui) {
        let caption = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).color(MUTED));
        ui.checkbox(&mut self.system_audio, "System sound");
        ui.add_space(10.0);
        caption(ui, "FPS");
        picker(ui, "fps", 62.0, self.fps.to_string(), |ui| {
            for f in [30u32, 60, 120] {
                ui.selectable_value(&mut self.fps, f, f.to_string());
            }
        });
        ui.add_space(10.0);
        caption(ui, "Countdown");
        picker(ui, "countdown", 62.0, format!("{}s", self.countdown_s), |ui| {
            for s in [0u32, 3, 5] {
                ui.selectable_value(&mut self.countdown_s, s, format!("{s}s"));
            }
        });
    }

    fn recent_cards(&mut self, ui: &mut egui::Ui) {
        ui.label(semibold("Recent", 17.0));
        ui.add_space(4.0);
        if self.recent.is_empty() {
            ui.label(RichText::new("Your recordings will appear here.").color(MUTED));
            return;
        }
        let mut open = None;
        let whole = ui.available_width() + TILE_GAP;
        let columns = (whole / (MIN_CARD + TILE_GAP)).floor().clamp(1.0, MOST_CARDS_PER_ROW);
        let width = whole / columns - TILE_GAP;
        let shown: Vec<_> = self.recent.iter().take(MOST_RECENT).collect();
        for row in shown.chunks(columns as usize) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = TILE_GAP;
                for (name, path, changed) in row {
                    if recent_card(ui, width, name, *changed) {
                        open = Some(path.clone());
                    }
                }
            });
        }
        if let Some(path) = open {
            self.open_folder(&path);
        }
    }

    fn window_chooser(&mut self, ctx: &egui::Context) {
        // Window chooser
        if let Some(list) = self.windows.clone() {
            let mut close = false;
            let mut pick = None;
            egui::Window::new("Choose a window to record")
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
}

fn quiet_button(ui: &mut egui::Ui, text: &str) -> bool {
    let line = ui
        .painter()
        .layout_no_wrap(text.into(), FontId::proportional(14.0), TEXT);
    let (r, resp) = ui.allocate_exact_size(vec2(line.size().x + 32.0, 34.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let glass = glass::Glass {
        radius: 17.0,
        reacts: true,
        ..PANE
    };
    glass::panel(ui.painter(), r, glass, HOME_LIGHT);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            r,
            CornerRadius::same(17),
            Stroke::new(2.0_f32, TEXT),
            StrokeKind::Inside,
        );
    }
    ui.painter().galley(r.center() - line.size() / 2.0, line, TEXT);
    resp.clicked()
}

fn recent_card(ui: &mut egui::Ui, width: f32, name: &str, changed: SystemTime) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(width, CARD_HEIGHT), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let glass = glass::Glass {
        radius: 18.0,
        reacts: true,
        ..PANE
    };
    glass::panel(&p, r, glass, HOME_LIGHT);
    if resp.has_focus() {
        p.rect_stroke(
            r,
            CornerRadius::same(18),
            Stroke::new(2.0_f32, TEXT),
            StrokeKind::Inside,
        );
    }
    let mut line = egui::text::LayoutJob::simple_singleline(name.into(), FontId::proportional(14.0), TEXT);
    line.wrap = egui::text::TextWrapping::truncate_at_width(width - 32.0);
    let line = p.layout_job(line);
    p.galley(r.min + vec2(16.0, 9.0), line, TEXT);
    let age = SystemTime::now().duration_since(changed).unwrap_or_default().as_secs();
    let at = r.left_bottom() + vec2(16.0, -9.0);
    p.text(at, Align2::LEFT_BOTTOM, ago(age), FontId::proportional(12.0), MUTED);
    resp.clicked()
}

/// "5 minutes ago" from an age in seconds.
fn ago(seconds: u64) -> String {
    let (n, unit) = match seconds {
        0..60 => return "just now".into(),
        60..3_600 => (seconds / 60, "minute"),
        3_600..86_400 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

fn mode_icon(p: &egui::Painter, m: Mode, r: Rect, sel: bool) {
    let c = if sel { TEXT } else { TEXT.gamma_multiply(0.82) };
    let st = Stroke::new(2.0_f32, c);
    // Drawn for a height of 50.
    let k = r.height() / 50.0;
    let corner = CornerRadius::same((6.0 * k).round() as u8);
    match m {
        Mode::FullScreen => {
            let s = Rect::from_min_size(r.min, vec2(r.width(), r.height() - 12.0 * k));
            p.rect_stroke(s, corner, st, StrokeKind::Inside);
            p.line_segment(
                [Pos2::new(r.center().x, s.max.y), Pos2::new(r.center().x, r.max.y - 2.0)],
                st,
            );
            p.line_segment(
                [
                    Pos2::new(r.center().x - 18.0 * k, r.max.y - 1.0),
                    Pos2::new(r.center().x + 18.0 * k, r.max.y - 1.0),
                ],
                st,
            );
            for (a, b) in [
                (s.left_top(), vec2(1.0, 1.0)),
                (s.right_top(), vec2(-1.0, 1.0)),
                (s.left_bottom(), vec2(1.0, -1.0)),
                (s.right_bottom(), vec2(-1.0, -1.0)),
            ] {
                let o = a + b * 10.0 * k;
                p.line_segment([o, o + vec2(b.x * 10.0 * k, 0.0)], Stroke::new(2.0_f32, c));
                p.line_segment([o, o + vec2(0.0, b.y * 10.0 * k)], Stroke::new(2.0_f32, c));
            }
        }
        Mode::Custom => {
            let s = r.shrink(4.0 * k);
            let dash = 8.0 * k;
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
            p.circle_filled(s.center(), 6.0 * k, c);
        }
        Mode::Camera => {
            // Head and shoulders in a round bubble.
            let c0 = r.left_center() + vec2(r.height() / 2.0, 0.0);
            p.circle_stroke(c0, r.height() / 2.0, st);
            p.circle_stroke(c0 - vec2(0.0, 6.0 * k), 7.0 * k, st);
            let shoulder = |i: i32| {
                let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
                c0 + vec2(13.0 * a.cos(), 17.0 + 11.0 * a.sin()) * k
            };
            p.add(egui::Shape::line((0..=12).map(shoulder).collect(), st));
        }
        Mode::Window => {
            p.rect_stroke(r, corner, st, StrokeKind::Inside);
            p.line_segment(
                [
                    Pos2::new(r.min.x, r.min.y + 14.0 * k),
                    Pos2::new(r.max.x, r.min.y + 14.0 * k),
                ],
                st,
            );
            for i in 0..3 {
                p.circle_filled(r.min + vec2(10.0 + i as f32 * 9.0, 7.5) * k, 2.5 * k, c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ago;

    #[test]
    fn ages_read_naturally() {
        assert_eq!(ago(20), "just now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(7_300), "2 hours ago");
        assert_eq!(ago(90_000), "1 day ago");
    }
}
