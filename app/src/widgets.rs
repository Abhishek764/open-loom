//! Small controls shared by the screens.

use crate::theme::*;
use egui::{vec2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, StrokeKind};
use openloom_compositor as compositor;

const ROW_H: f32 = 26.0;
const SWATCH: f32 = 40.0;
const SWATCH_RADIUS: f32 = 8.0;

/// A drop-down exactly `width` wide; a longer text is cut with an ellipsis.
pub fn picker(ui: &mut egui::Ui, id: &str, width: f32, text: String, list: impl FnOnce(&mut egui::Ui)) {
    let row = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(vec2(width, ROW_H), row, |ui| {
        // The box is laid out from this height; the default is less than it needs and sets it off centre.
        ui.spacing_mut().interact_size.y = ROW_H;
        egui::ComboBox::from_id_salt(id)
            .width(width)
            .truncate()
            .selected_text(text)
            .show_ui(ui, list);
    });
}

pub fn labeled_slider(ui: &mut egui::Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, reset: f32) {
    let span = range.end() - range.start();
    let decimals = if span <= 5.0 { 2 } else { 0 };
    let row = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), ROW_H), row, |ui| {
        ui.allocate_ui_with_layout(vec2(72.0, ROW_H), row, |ui| {
            ui.set_min_width(72.0);
            ui.label(RichText::new(label).color(MUTED));
        });
        ui.add(egui::Slider::new(v, range.clone()).show_value(false));
        let value = egui::DragValue::new(v)
            .range(range)
            .speed(span / 200.0)
            .fixed_decimals(decimals);
        ui.add_sized(vec2(48.0, 22.0), value);
        if ui.small_button("Reset").clicked() {
            *v = reset;
        }
    });
}

/// Rows of two-tone colour tiles; returns the one clicked.
pub fn swatches(
    ui: &mut egui::Ui,
    n: usize,
    colors: impl Fn(usize) -> [u32; 2],
    is_sel: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for i in 0..n {
            let (r, resp) = ui.allocate_exact_size(vec2(SWATCH, SWATCH), Sense::click());
            let [a, b] = colors(i).map(|c| {
                let (r, g, b) = compositor::canvas_rgb(c);
                Color32::from_rgb(r, g, b)
            });
            let radius = CornerRadius::same(SWATCH_RADIUS as u8);
            let p = ui.painter();
            p.rect_filled(r, radius, a);
            if a != b {
                p.add(egui::Shape::convex_polygon(lower_half(r), b, Stroke::NONE));
            }
            let (width, colour) = if is_sel(i) { (2.5_f32, TEXT) } else { (1.0, WIDGET) };
            p.rect_stroke(r, radius, Stroke::new(width, colour), StrokeKind::Inside);
            if resp.clicked() {
                picked = Some(i);
            }
        }
    });
    picked
}

/// The part of a rounded tile below its rising diagonal, following the rounded corners.
fn lower_half(r: Rect) -> Vec<Pos2> {
    use std::f32::consts::FRAC_PI_4;
    let inner = r.shrink(SWATCH_RADIUS);
    // From the middle of the top right corner, clockwise to the middle of the bottom left one.
    let arc = |centre: Pos2, from: i32, to: i32| {
        (from..=to).map(move |i| {
            let a = i as f32 / 4.0 * FRAC_PI_4;
            centre + SWATCH_RADIUS * vec2(a.cos(), a.sin())
        })
    };
    arc(inner.right_top(), -4, 0)
        .chain(arc(inner.right_bottom(), 0, 8))
        .chain(arc(inner.left_bottom(), 8, 12))
        .collect()
}
