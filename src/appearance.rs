use eframe::egui::{
    self, Color32, FontFamily, FontId, RichText, Stroke, TextStyle, Theme, ThemePreference, Ui,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    Auto,
    Light,
    Dark,
}

impl Appearance {
    pub fn apply(self, ctx: &egui::Context) {
        ctx.set_theme(match self {
            Self::Auto => ThemePreference::System,
            Self::Light => ThemePreference::Light,
            Self::Dark => ThemePreference::Dark,
        });
    }

    pub fn picker(&mut self, ui: &mut Ui) -> bool {
        let old = *self;
        ui.horizontal(|ui| {
            ui.label(crate::i18n::t("Тема"));
            ui.selectable_value(self, Self::Auto, crate::i18n::t("Как в Windows"));
            ui.selectable_value(self, Self::Light, crate::i18n::t("Светлая"));
            ui.selectable_value(self, Self::Dark, crate::i18n::t("Тёмная"));
        });
        if old != *self {
            self.apply(ui.ctx());
            return true;
        }
        false
    }
}

pub fn install(ctx: &egui::Context) {
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        let mut fonts = egui::FontDefinitions::default();
        fonts
            .font_data
            .insert("Segoe".into(), egui::FontData::from_owned(bytes).into());
        fonts
            .families
            .get_mut(&FontFamily::Proportional)
            .unwrap()
            .insert(0, "Segoe".into());
        // фолбэки: эмодзи и символы — без них в Segoe UI этих глифов нет, рисуются квадраты
        for (name, path) in [
            ("SegoeEmoji", r"C:\Windows\Fonts\seguiemj.ttf"),
            ("SegoeSym", r"C:\Windows\Fonts\seguisym.ttf"),
        ] {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert(name.into(), egui::FontData::from_owned(bytes).into());
                for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                    fonts
                        .families
                        .get_mut(&fam)
                        .unwrap()
                        .push(name.into());
                }
            }
        }
        ctx.set_fonts(fonts);
    }
    for theme in [Theme::Dark, Theme::Light] {
        ctx.style_mut_of(theme, |style| {
            let color = |dark, light| {
                Color32::from_hex(if theme == Theme::Dark { dark } else { light }).unwrap()
            };
            let v = &mut style.visuals;
            v.panel_fill = color("#14191e", "#f1f5f7");
            v.window_fill = color("#20282f", "#ffffff");
            v.extreme_bg_color = color("#101418", "#edf3f6");
            v.faint_bg_color = color("#20282f", "#ffffff");
            v.hyperlink_color = color("#67ddc5", "#007263");
            v.selection.bg_fill = color("#23594f", "#c3eee5");
            v.selection.stroke = Stroke::new(1.5_f32, color("#edfffc", "#064e46"));
            v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, color("#344149", "#d7e1e6"));
            v.widgets.inactive.bg_stroke = Stroke::new(1_f32, color("#50606a", "#b2c4ce"));
            v.widgets.noninteractive.fg_stroke.color = color("#e3eaf0", "#1a2a35");
            v.widgets.inactive.weak_bg_fill = color("#2c3740", "#e2ebef");
            v.widgets.inactive.fg_stroke.color = color("#e3eaf0", "#243848");
            v.widgets.hovered.weak_bg_fill = color("#36524f", "#cfe9e5");
            v.widgets.hovered.bg_stroke = Stroke::new(1_f32, v.hyperlink_color);
            style.spacing.item_spacing = egui::vec2(10., 8.);
            style.spacing.button_padding = egui::vec2(12., 6.);
            style.spacing.interact_size.y = 30.;
            for (kind, size) in [
                (TextStyle::Heading, 23.),
                (TextStyle::Body, 16.),
                (TextStyle::Button, 15.),
                (TextStyle::Small, 13.),
            ] {
                style.text_styles.insert(kind, FontId::proportional(size));
            }
        });
    }
}

pub fn card(ui: &Ui) -> egui::Frame {
    egui::Frame::new()
        .fill(ui.visuals().window_fill)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(12)
        .inner_margin(16)
}

pub fn field(ui: &mut Ui, label: &str) {
    ui.add_sized(
        [168., 30.],
        egui::Label::new(label).halign(egui::Align::Min),
    );
}

pub fn primary(label: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(RichText::new(label.into()).color(Color32::WHITE))
        .fill(Color32::from_rgb(0, 112, 98))
        .corner_radius(8)
}

pub fn access(ctx: &egui::Context, height: f32, content: impl FnOnce(&mut Ui)) {
    egui::CentralPanel::default().show(ctx, |ui| {
        ui.add_space(((ui.available_height() - height) / 2.).max(0.));
        ui.vertical_centered(|ui| {
            card(ui).inner_margin(28).show(ui, |ui| {
                ui.set_width(360.);
                ui.add_space(4.);
                brand_mark(ui);
                ui.add_space(4.);
                ui.label(RichText::new("Resh Voice").size(21.).strong());
                ui.separator();
                content(ui);
            });
        });
    });
}

pub fn brand_mark(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(36., 36.), egui::Sense::hover());
    ui.painter().rect_filled(rect, 10., Color32::from_rgb(0, 119, 104));
    for (i, h) in [4., 10., 7., 12., 4.].into_iter().enumerate() {
        let p = rect.center() + egui::vec2(i as f32 * 5. - 10., 0.);
        ui.painter().line_segment([p-egui::vec2(0., h), p+egui::vec2(0., h)], Stroke::new(2.5_f32, Color32::WHITE));
    }
}

pub fn brand(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(36., 36.), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 10., Color32::from_rgb(0, 119, 104));
    for (i, h) in [4., 10., 7., 12., 4.].into_iter().enumerate() {
        let p = rect.center() + egui::vec2(i as f32 * 5. - 10., 0.);
        ui.painter().line_segment(
            [p - egui::vec2(0., h), p + egui::vec2(0., h)],
            Stroke::new(2.5_f32, Color32::WHITE),
        );
    }
    ui.label(RichText::new("Resh Voice").size(21.).strong());
}
