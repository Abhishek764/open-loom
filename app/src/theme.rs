//! Dark theme with a violet accent.

use egui::{Color32, CornerRadius, Stroke, Visuals};

pub const BG: Color32 = Color32::from_rgb(0x0F, 0x11, 0x15);
pub const PANEL: Color32 = Color32::from_rgb(0x15, 0x18, 0x21);
pub const CARD: Color32 = Color32::from_rgb(0x1C, 0x20, 0x30);
pub const WIDGET: Color32 = Color32::from_rgb(0x26, 0x2B, 0x3A);
pub const HOVER: Color32 = Color32::from_rgb(0x31, 0x37, 0x48);
pub const ACCENT: Color32 = Color32::from_rgb(0x6C, 0x5C, 0xE7);
pub const ACCENT_2: Color32 = Color32::from_rgb(0x8E, 0x7C, 0xFF);
pub const ZOOM: Color32 = Color32::from_rgb(0x00, 0xC2, 0xA8);
pub const TEXT: Color32 = Color32::from_rgb(0xEE, 0xF0, 0xF5);
pub const MUTED: Color32 = Color32::from_rgb(0x8A, 0x90, 0xA2);
pub const REC: Color32 = Color32::from_rgb(0xFF, 0x4D, 0x5E);

pub fn apply(ctx: &egui::Context) {
    let mut v = Visuals::dark();
    v.window_fill = PANEL;
    v.panel_fill = BG;
    v.extreme_bg_color = Color32::from_rgb(0x0F, 0x0F, 0x0F);
    v.faint_bg_color = CARD;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0_f32, TEXT);
    v.hyperlink_color = ACCENT_2;
    v.window_corner_radius = CornerRadius::same(10);
    v.window_stroke = Stroke::new(1.0_f32, WIDGET);
    for (w, fill) in [
        (&mut v.widgets.noninteractive, PANEL),
        (&mut v.widgets.inactive, WIDGET),
        (&mut v.widgets.hovered, HOVER),
        (&mut v.widgets.active, ACCENT),
        (&mut v.widgets.open, WIDGET),
    ] {
        w.corner_radius = CornerRadius::same(6);
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0x2B, 0x2B, 0x2B));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 7.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.slider_width = 96.0;
    });
}
