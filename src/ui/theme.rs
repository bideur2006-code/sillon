//! Couleurs et styles (clair ou sombre selon le système).

use eframe::egui::{self, Color32, CornerRadius, FontId, Frame, Margin, RichText, Stroke, TextStyle};

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub sunken: Color32,
    pub fg: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub accent: Color32,
    pub accent_fg: Color32,
    pub warn: Color32,
    pub error: Color32,
    pub ok: Color32,
    pub wave: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const LIGHT: Palette = Palette {
    bg: rgb(0xf6f4f0),
    panel: rgb(0xffffff),
    sunken: rgb(0xf1eee8),
    fg: rgb(0x191714),
    muted: rgb(0x6c665f),
    line: rgb(0xe0dad0),
    accent: rgb(0xe8590c),
    accent_fg: rgb(0xffffff),
    warn: rgb(0xb45309),
    error: rgb(0xc92a2a),
    ok: rgb(0x2b8a3e),
    wave: rgb(0xb8b0a4),
};

pub const DARK: Palette = Palette {
    bg: rgb(0x121110),
    panel: rgb(0x1b1a18),
    sunken: rgb(0x262422),
    fg: rgb(0xf1ede6),
    muted: rgb(0xa49e95),
    line: rgb(0x37332f),
    accent: rgb(0xff7a2e),
    accent_fg: rgb(0x1a0c03),
    warn: rgb(0xfbbf24),
    error: rgb(0xff8787),
    ok: rgb(0x69db7c),
    wave: rgb(0x5a554f),
};

pub fn palette(ui: &egui::Ui) -> Palette {
    if ui.visuals().dark_mode {
        DARK
    } else {
        LIGHT
    }
}

pub fn install(ctx: &egui::Context) {
    for (theme, p) in [(egui::Theme::Light, LIGHT), (egui::Theme::Dark, DARK)] {
        let mut style = (*ctx.style_of(theme)).clone();
        let v = &mut style.visuals;
        v.panel_fill = p.bg;
        v.window_fill = p.panel;
        v.extreme_bg_color = p.panel;
        v.faint_bg_color = p.sunken;
        v.override_text_color = None;
        v.hyperlink_color = p.accent;
        v.selection.bg_fill = p.accent.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.5, p.accent);
        let radius = CornerRadius::same(8);
        for (widget, fill, border) in [
            (&mut v.widgets.noninteractive, p.panel, p.line),
            (&mut v.widgets.inactive, p.sunken, p.line),
            (&mut v.widgets.hovered, p.sunken, p.fg),
            (&mut v.widgets.active, p.sunken, p.accent),
            (&mut v.widgets.open, p.sunken, p.line),
        ] {
            widget.corner_radius = radius;
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = Stroke::new(1.0, border);
            widget.fg_stroke.color = p.fg;
        }
        v.widgets.noninteractive.fg_stroke.color = p.fg;
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        style.text_styles = [
            (TextStyle::Heading, FontId::proportional(22.0)),
            (TextStyle::Body, FontId::proportional(14.5)),
            (TextStyle::Button, FontId::proportional(14.5)),
            (TextStyle::Small, FontId::proportional(12.5)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        ctx.set_style_of(theme, style);
    }
}

pub fn panel(p: Palette) -> Frame {
    Frame::new().fill(p.panel).corner_radius(14).inner_margin(Margin::same(22)).stroke(Stroke::new(1.0, p.line))
}

pub fn card(p: Palette) -> Frame {
    Frame::new().fill(p.sunken).corner_radius(10).inner_margin(Margin::same(10))
}

pub fn primary(p: Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).strong().color(p.accent_fg)).fill(p.accent)
}

pub fn big(p: Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).strong().size(16.0).color(p.accent_fg))
        .fill(p.accent)
        .min_size(egui::vec2(0.0, 42.0))
}

pub fn note(ui: &mut egui::Ui, text: &str) {
    let p = palette(ui);
    Frame::new().fill(p.warn.gamma_multiply(0.15)).corner_radius(8).inner_margin(Margin::symmetric(12, 8)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            ui.label(text);
        },
    );
}

pub fn muted(ui: &mut egui::Ui, text: impl Into<String>) {
    let color = palette(ui).muted;
    ui.label(RichText::new(text).small().color(color));
}

pub fn title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.heading(RichText::new(title).strong());
    if !subtitle.is_empty() {
        let color = palette(ui).muted;
        ui.label(RichText::new(subtitle).color(color));
    }
    ui.add_space(8.0);
}

pub fn busy(ui: &mut egui::Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(text);
    });
}
