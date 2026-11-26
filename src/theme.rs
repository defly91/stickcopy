//! Tema scuro, widget disegnati a mano (pill, barra, icona chiavetta).

use eframe::egui::{
    self, Color32, CornerRadius, FontId, Frame, Margin, Response, RichText, Sense, Stroke, Ui, Vec2,
};

pub const BG: Color32 = Color32::from_rgb(0x0e, 0x11, 0x15);
pub const PANEL: Color32 = Color32::from_rgb(0x15, 0x19, 0x20);
pub const CARD: Color32 = Color32::from_rgb(0x1d, 0x23, 0x2c);
pub const CARD_SOFT: Color32 = Color32::from_rgb(0x26, 0x2e, 0x3a);
pub const LINE: Color32 = Color32::from_rgb(0x2d, 0x36, 0x44);
pub const TEXT: Color32 = Color32::from_rgb(0xe9, 0xed, 0xf3);
pub const DIM: Color32 = Color32::from_rgb(0x88, 0x93, 0xa4);
pub const ACCENT: Color32 = Color32::from_rgb(0x33, 0xd1, 0xa4);
pub const OK: Color32 = Color32::from_rgb(0x3f, 0xc9, 0x84);
pub const WARN: Color32 = Color32::from_rgb(0xf0, 0xa8, 0x3c);
pub const ERR: Color32 = Color32::from_rgb(0xef, 0x5f, 0x5f);
pub const INFO: Color32 = Color32::from_rgb(0x5b, 0x9d, 0xf2);
pub const INK: Color32 = Color32::from_rgb(0x08, 0x0c, 0x10);

pub fn apply(ctx: &egui::Context) {
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    let mut v = egui::Visuals::dark();

    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.extreme_bg_color = Color32::from_rgb(0x0a, 0x0d, 0x11);
    v.faint_bg_color = CARD;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.window_stroke = Stroke::new(1.0, LINE);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(10);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = CARD;
    w.noninteractive.weak_bg_fill = CARD;
    w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = CornerRadius::same(10);

    w.inactive.bg_fill = CARD_SOFT;
    w.inactive.weak_bg_fill = CARD_SOFT;
    w.inactive.bg_stroke = Stroke::new(1.0, LINE);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = CornerRadius::same(9);

    w.hovered.bg_fill = Color32::from_rgb(0x31, 0x3b, 0x49);
    w.hovered.weak_bg_fill = Color32::from_rgb(0x31, 0x3b, 0x49);
    w.hovered.bg_stroke = Stroke::new(1.0, ACCENT.gamma_multiply(0.6));
    w.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    w.hovered.corner_radius = CornerRadius::same(9);

    w.active.bg_fill = Color32::from_rgb(0x3a, 0x46, 0x56);
    w.active.weak_bg_fill = Color32::from_rgb(0x3a, 0x46, 0x56);
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    w.active.corner_radius = CornerRadius::same(9);

    w.open.bg_fill = CARD_SOFT;
    w.open.weak_bg_fill = CARD_SOFT;
    w.open.bg_stroke = Stroke::new(1.0, LINE);
    w.open.fg_stroke = Stroke::new(1.0, TEXT);
    w.open.corner_radius = CornerRadius::same(9);

    style.visuals = v;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 7.0);
    style.spacing.interact_size.y = 28.0;

    use egui::{FontFamily::Proportional, FontId as F, TextStyle};
    style.text_styles = [
        (TextStyle::Small, F::new(11.5, Proportional)),
        (TextStyle::Body, F::new(14.0, Proportional)),
        (TextStyle::Button, F::new(14.0, Proportional)),
        (TextStyle::Heading, F::new(19.0, Proportional)),
        (TextStyle::Monospace, F::new(13.0, egui::FontFamily::Monospace)),
    ]
    .into();

    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_style_of(egui::Theme::Dark, style);
}

pub fn card_frame(fill: Color32, border: Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(14))
}

/// Etichetta compatta colorata (stato).
pub fn pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(11.5), fg);
    let size = galley.size() + Vec2::new(16.0, 6.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(9), bg);
    ui.painter().galley(
        rect.center() - galley.size() / 2.0,
        galley,
        fg,
    );
}

/// Barra di avanzamento sottile.
pub fn bar(ui: &mut Ui, frac: f32, color: Color32, height: f32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let r = CornerRadius::same((height / 2.0).round().clamp(1.0, 255.0) as u8);
    ui.painter().rect_filled(rect, r, CARD_SOFT);
    let f = frac.clamp(0.0, 1.0);
    if f > 0.001 {
        let mut fill = rect;
        fill.set_width((rect.width() * f).max(height));
        ui.painter().rect_filled(fill, r, color);
    }
}

/// Icona di una chiavetta USB, colorata in base allo stato.
pub fn usb_glyph(ui: &mut Ui, body: Color32, plug: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(26.0, 42.0), Sense::hover());
    let p = ui.painter();
    let cx = rect.center().x;
    // connettore
    let plug_rect = egui::Rect::from_min_size(
        egui::pos2(cx - 5.0, rect.top()),
        Vec2::new(10.0, 12.0),
    );
    p.rect_filled(plug_rect, CornerRadius::same(2), plug);
    p.rect_filled(
        egui::Rect::from_min_size(egui::pos2(cx - 2.5, rect.top() + 3.0), Vec2::new(5.0, 5.0)),
        CornerRadius::same(1),
        body.gamma_multiply(0.55),
    );
    // corpo
    let body_rect = egui::Rect::from_min_size(
        egui::pos2(cx - 11.0, rect.top() + 11.0),
        Vec2::new(22.0, rect.height() - 11.0),
    );
    p.rect_filled(body_rect, CornerRadius::same(4), body);
    // dettaglio: striscia chiara in alto sul corpo
    p.rect_filled(
        egui::Rect::from_min_size(
            egui::pos2(body_rect.left() + 4.0, body_rect.top() + 6.0),
            Vec2::new(14.0, 3.0),
        ),
        CornerRadius::same(1),
        body.gamma_multiply(0.4),
    );
    resp
}

/// Bottone pieno, grande: usato per le azioni principali.
pub fn solid_button(ui: &mut Ui, size: Vec2, label: &str, fill: Color32, ink: Color32) -> Response {
    let btn = egui::Button::new(RichText::new(label).color(ink).size(14.0).strong())
        .fill(fill)
        .stroke(Stroke::new(1.0, fill.gamma_multiply(1.25)))
        .corner_radius(CornerRadius::same(10));
    ui.add_sized(size, btn)
}

pub fn ghost_button(ui: &mut Ui, size: Vec2, label: &str, fg: Color32) -> Response {
    let btn = egui::Button::new(RichText::new(label).color(fg).size(13.0))
        .fill(CARD_SOFT)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(9));
    ui.add_sized(size, btn)
}
