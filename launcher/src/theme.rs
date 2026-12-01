//! VIREON's look: a near-black body, cyan and violet accents, and a logo drawn in code (the
//! repository carries no images).

use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, RichText, Sense, Stroke, StrokeKind, TextStyle, Vec2, pos2, vec2};

pub struct C;
impl C {
    pub const BG: Color32 = Color32::from_rgb(0x0B, 0x0D, 0x12);
    pub const PANEL: Color32 = Color32::from_rgb(0x10, 0x13, 0x1A);
    pub const FIELD: Color32 = Color32::from_rgb(0x17, 0x1B, 0x24);
    pub const FIELD_HOVER: Color32 = Color32::from_rgb(0x1E, 0x23, 0x2E);
    pub const LINE: Color32 = Color32::from_rgb(0x27, 0x2D, 0x3A);
    pub const TEXT: Color32 = Color32::from_rgb(0xE8, 0xEB, 0xF2);
    pub const TEXT_SOFT: Color32 = Color32::from_rgb(0xB9, 0xC0, 0xCF);
    pub const DIM: Color32 = Color32::from_rgb(0x82, 0x8B, 0x9E);
    pub const CYAN: Color32 = Color32::from_rgb(0x36, 0xD6, 0xF5);
    pub const VIOLET: Color32 = Color32::from_rgb(0x8A, 0x5C, 0xF6);
    pub const GOOD: Color32 = Color32::from_rgb(0x3D, 0xDC, 0x97);
    pub const WARN: Color32 = Color32::from_rgb(0xFF, 0xB5, 0x47);
    pub const BAD: Color32 = Color32::from_rgb(0xFF, 0x5C, 0x7A);
}

pub fn apply(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.5));
    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.spacing.button_padding = vec2(12.0, 6.0);
    style.spacing.interact_size.y = 28.0;
    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = C::BG;
    v.window_fill = C::PANEL;
    v.extreme_bg_color = C::FIELD;
    v.faint_bg_color = Color32::from_rgb(0x13, 0x17, 0x1F);
    v.override_text_color = Some(C::TEXT);
    v.hyperlink_color = C::CYAN;
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x36, 0xD6, 0xF5, 0x55);
    v.selection.stroke = Stroke::new(1.0_f32, C::CYAN);
    let r = CornerRadius::same(6);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, C::LINE);
    v.widgets.inactive.bg_fill = C::FIELD;
    v.widgets.inactive.weak_bg_fill = C::FIELD;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, C::LINE);
    v.widgets.hovered.bg_fill = C::FIELD_HOVER;
    v.widgets.hovered.weak_bg_fill = C::FIELD_HOVER;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, C::CYAN.gamma_multiply(0.6));
    v.widgets.active.bg_fill = C::FIELD_HOVER;
    v.widgets.active.weak_bg_fill = C::FIELD_HOVER;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, C::CYAN);
    v.widgets.open.weak_bg_fill = C::FIELD_HOVER;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, C::CYAN);
    ctx.set_style(style);
}

pub fn panel_frame(x: i8, y: i8) -> egui::Frame {
    egui::Frame::new().fill(C::PANEL).inner_margin(Margin::symmetric(x, y))
}

pub fn body_frame() -> egui::Frame {
    egui::Frame::new().fill(C::BG).inner_margin(Margin::symmetric(16, 10))
}

/// The mark: a rounded tile with a cyan-to-violet edge, a "V" of two strokes and a node where
/// they meet (one memory, two processors).
pub fn logo(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(14), Color32::from_rgb(0x14, 0x18, 0x22));
    // A two-tone edge: violet underneath, cyan over the top-left half.
    p.rect_stroke(rect.shrink(1.0), CornerRadius::same(13), Stroke::new(2.0_f32, C::VIOLET), StrokeKind::Inside);
    let c = rect.center();
    let s = size / 58.0;
    let left = pos2(c.x - 15.0 * s, c.y - 13.0 * s);
    let right = pos2(c.x + 15.0 * s, c.y - 13.0 * s);
    let bottom = pos2(c.x, c.y + 14.0 * s);
    p.line_segment([left, bottom], Stroke::new(5.0 * s, C::CYAN));
    p.line_segment([right, bottom], Stroke::new(5.0 * s, C::VIOLET));
    p.circle_filled(bottom, 4.5 * s, C::TEXT);
    p.circle_filled(left, 3.0 * s, C::CYAN);
    p.circle_filled(right, 3.0 * s, C::VIOLET);
    p.line_segment([pos2(c.x - 8.0 * s, c.y - 19.0 * s), pos2(c.x + 8.0 * s, c.y - 19.0 * s)], Stroke::new(1.5 * s, C::DIM));
}

/// The mark with a ring turning around it, for the loading screen (`t`: seconds).
pub fn loading_mark(ui: &mut egui::Ui, size: f32, t: f64) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let c = rect.center();
    let p = ui.painter();
    let r = size * 0.5 - 3.0;
    p.circle_stroke(c, r, Stroke::new(2.0_f32, C::LINE));
    // Two arcs, cyan and violet, a half turn apart.
    for (offset, colour) in [(0.0_f32, C::CYAN), (std::f32::consts::PI, C::VIOLET)] {
        let start = t as f32 * 2.4 + offset;
        let points: Vec<egui::Pos2> =
            (0..=24).map(|i| start + i as f32 / 24.0 * 1.6).map(|a| c + vec2(a.cos(), a.sin()) * r).collect();
        p.add(egui::Shape::line(points, Stroke::new(3.0_f32, colour)));
    }
    let inner = egui::Rect::from_center_size(c, Vec2::splat(size * 0.56));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    logo(&mut child, size * 0.56);
}

/// A bar `width` wide: filled to `progress`, or a band sweeping across when it is not known.
pub fn progress_bar(ui: &mut egui::Ui, width: f32, progress: Option<f32>, t: f64) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 8.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), C::FIELD);
    let fill = |a: f32, b: f32| egui::Rect::from_min_max(egui::pos2(rect.left() + a * width, rect.top()), egui::pos2(rect.left() + b * width, rect.bottom()));
    match progress {
        Some(f) => {
            let f = f.clamp(0.0, 1.0);
            p.rect_filled(fill(0.0, f * 0.5), CornerRadius::same(4), C::CYAN);
            p.rect_filled(fill(f * 0.5, f), CornerRadius::same(4), C::VIOLET);
        }
        None => {
            let x = ((t * 0.6).fract() as f32) * 1.3 - 0.3;
            p.rect_filled(fill(x.max(0.0), (x + 0.3).min(1.0)), CornerRadius::same(4), C::CYAN);
        }
    }
}

pub fn accent_rule(ui: &mut egui::Ui) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 2.0), Sense::hover());
    let half = rect.width() / 2.0;
    let p = ui.painter();
    p.rect_filled(egui::Rect::from_min_size(rect.min, vec2(half, 2.0)), CornerRadius::ZERO, C::CYAN);
    p.rect_filled(egui::Rect::from_min_size(rect.min + vec2(half, 0.0), vec2(half, 2.0)), CornerRadius::ZERO, C::VIOLET);
}

pub fn chip(ui: &mut egui::Ui, text: &str, colour: Color32) -> egui::Response {
    // Painted by hand so that a parent layout cannot stretch it.
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(10.5), colour);
    let size = galley.size() + vec2(16.0, 6.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), colour.gamma_multiply(0.14));
    p.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0_f32, colour.gamma_multiply(0.7)), StrokeKind::Inside);
    p.galley(rect.min + vec2(8.0, 3.0), galley, colour);
    resp
}

pub fn tab(ui: &mut egui::Ui, text: &str, on: bool) -> egui::Response {
    let colour = if on { C::TEXT } else { C::DIM };
    let r = ui.add(egui::Button::new(RichText::new(text).size(12.5).strong().color(colour)).frame(false).min_size(vec2(0.0, 28.0)));
    if on {
        let y = r.rect.bottom() + 1.0;
        ui.painter().line_segment([pos2(r.rect.left(), y), pos2(r.rect.right(), y)], Stroke::new(2.0_f32, C::CYAN));
    }
    ui.add_space(10.0);
    r
}

pub fn section(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).size(11.0).strong().color(C::VIOLET));
    ui.add_space(2.0);
}

pub fn note(ui: &mut egui::Ui, text: &str, colour: Color32) {
    ui.label(RichText::new(text).size(12.0).color(colour));
}

pub fn card(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(C::PANEL)
        .stroke(Stroke::new(1.0_f32, C::LINE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

pub fn preset_card(ui: &mut egui::Ui, title: &str, blurb: &str, on: bool) -> egui::Response {
    let stroke = if on { Stroke::new(1.5_f32, C::CYAN) } else { Stroke::new(1.0_f32, C::LINE) };
    let fill = if on { Color32::from_rgb(0x12, 0x1F, 0x29) } else { C::PANEL };
    let inner = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(154.0);
            ui.set_min_height(104.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(title).strong().size(15.0).color(if on { C::CYAN } else { C::TEXT }));
                ui.label(RichText::new(blurb).size(11.0).color(C::TEXT_SOFT));
            });
        });
    ui.interact(inner.response.rect, ui.id().with(title), Sense::click())
}

pub fn combo(ui: &mut egui::Ui, id: &str, width: f32, current: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::ComboBox::from_id_salt(id).selected_text(current).width(width.clamp(200.0, 360.0)).show_ui(ui, body);
}

pub fn small_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).size(13.0)).min_size(vec2(84.0, 28.0)))
}

pub fn wide_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).size(13.5)).min_size(vec2(110.0, 40.0)))
}

pub fn accent_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).size(14.0).strong().color(C::TEXT))
        .fill(Color32::from_rgb(0x1A, 0x2B, 0x38))
        .stroke(Stroke::new(1.0_f32, C::CYAN))
        .corner_radius(CornerRadius::same(6))
        .min_size(vec2(200.0, 34.0))
}

pub fn play_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).size(18.0).strong().color(Color32::from_rgb(0x05, 0x10, 0x16)))
        .fill(C::CYAN)
        .stroke(Stroke::new(1.0_f32, C::CYAN))
        .corner_radius(CornerRadius::same(8))
        .min_size(vec2(210.0, 44.0))
}
