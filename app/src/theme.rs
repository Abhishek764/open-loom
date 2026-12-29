//! Colours, type and glass. The palette is ink, bone, coral for recording and amber for zooms.

use crate::glass::{self, Glass};
use egui::{Color32, CornerRadius, FontData, FontFamily, FontId, Margin, Painter, Rect, RichText, Stroke, Visuals};
use std::sync::Arc;

pub const INK: Color32 = Color32::from_rgb(0x12, 0x14, 0x15);
pub const POPUP: Color32 = Color32::from_rgb(0x1D, 0x20, 0x21);
pub const TEXT: Color32 = Color32::from_rgb(0xFF, 0xF6, 0xEA);
pub const MUTED: Color32 = Color32::from_rgb(0xB9, 0xB3, 0xAA);
pub const REC: Color32 = Color32::from_rgb(0xF2, 0x47, 0x3F);
pub const ZOOM: Color32 = Color32::from_rgb(0xFF, 0xB0, 0x67);

/// Fills for controls that sit on glass. They only lighten it.
pub const WIDGET: Color32 = Color32::from_rgba_premultiplied(24, 23, 22, 24);
pub const HOVER: Color32 = Color32::from_rgba_premultiplied(44, 42, 40, 44);
pub const CHOSEN: Color32 = Color32::from_rgba_premultiplied(66, 63, 60, 66);

/// Brightness of the backdrop on the start screen and in the editor, where the video leads.
pub const HOME_LIGHT: f32 = 0.95;
pub const EDITOR_LIGHT: f32 = 0.72;

/// Space between the editor's panels.
pub const GAP: i8 = 10;

const SEMIBOLD: &str = "semibold";

/// Dark enough for text on top of any part of the backdrop.
pub const PANE: Glass = Glass {
    radius: 22.0,
    tint: Color32::from_rgba_premultiplied(14, 15, 15, 168),
    reacts: false,
};
pub const TILE: Glass = Glass {
    radius: 26.0,
    tint: Color32::from_rgba_premultiplied(8, 8, 8, 92),
    reacts: true,
};

pub fn semibold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(semibold_font(size))
}

pub fn semibold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// The main action of a screen: bone with ink on it.
pub fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(semibold(text, 14.0).color(INK)).fill(TEXT)
}

/// Draw glass behind an egui panel's contents, `GAP` inside the panel's edges.
/// Call first in the panel; `margin` is its inner margin.
pub fn pane(ui: &egui::Ui, margin: Margin, sides: Margin) {
    let rect: Rect = ui.max_rect() + margin - sides;
    // Panels clip to their own edges, which would cut the shadow.
    let painter: Painter = ui.ctx().layer_painter(egui::LayerId::background());
    glass::panel(&painter, rect, PANE, EDITOR_LIGHT);
}

/// Segoe UI sits low in its line; this centres it in buttons.
const CENTRED: egui::FontTweak = egui::FontTweak {
    scale: 1.0,
    y_offset_factor: -0.06,
    y_offset: 0.0,
    baseline_offset_factor: 0.0,
};

/// Segoe UI comes with Windows. egui's own fonts stay as the fallback.
fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let folder = std::env::var_os("WINDIR").map_or_else(|| "C:\\Windows".into(), std::path::PathBuf::from);
    let builtin = fonts.families[&FontFamily::Proportional].clone();
    for (family, file) in [
        (FontFamily::Proportional, "segoeui.ttf"),
        (FontFamily::Name(SEMIBOLD.into()), "seguisb.ttf"),
    ] {
        let mut names = builtin.clone();
        if let Ok(bytes) = std::fs::read(folder.join("Fonts").join(file)) {
            fonts
                .font_data
                .insert(file.into(), Arc::new(FontData::from_owned(bytes).tweak(CENTRED)));
            names.insert(0, file.into());
        }
        fonts.families.insert(family, names);
    }
    fonts
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    let mut v = Visuals::dark();
    v.window_fill = POPUP;
    v.panel_fill = INK;
    v.extreme_bg_color = Color32::from_black_alpha(90);
    v.faint_bg_color = WIDGET;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = CHOSEN;
    v.selection.stroke = Stroke::new(1.0_f32, TEXT);
    v.hyperlink_color = TEXT;
    v.window_corner_radius = CornerRadius::same(20);
    v.menu_corner_radius = CornerRadius::same(12);
    v.window_stroke = Stroke::new(1.0_f32, HOVER);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    for (w, fill) in [
        (&mut v.widgets.noninteractive, Color32::TRANSPARENT),
        (&mut v.widgets.inactive, WIDGET),
        (&mut v.widgets.hovered, HOVER),
        (&mut v.widgets.active, CHOSEN),
        (&mut v.widgets.open, HOVER),
    ] {
        w.corner_radius = CornerRadius::same(9);
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::NONE;
        w.expansion = 0.0;
    }
    // Window title bars take this fill.
    v.widgets.open.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, HOVER);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, WIDGET);
    v.widgets.inactive.fg_stroke = Stroke::new(1.5_f32, TEXT);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, TEXT);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 7.0);
        s.spacing.button_padding = egui::vec2(12.0, 5.0);
        s.spacing.slider_width = 96.0;
        s.spacing.window_margin = Margin::same(20);
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
        s.text_styles
            .insert(egui::TextStyle::Button, FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Heading, semibold_font(17.0));
    });
}
