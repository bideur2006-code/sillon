//! Choix de la pochette : images en ligne ou image du PC (aussi par glisser-déposer).

use super::i18n::Lang;
use super::images::{color_image, Thumbnails};
use super::task::{take, Task};
use super::theme;
use eframe::egui::{self, TextureHandle, TextureOptions};
use sillon::cover::{self, CoverOption};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Default)]
pub struct Cover {
    pub bytes: Option<Arc<Vec<u8>>>,
    source: String,
    texture: Option<TextureHandle>,
    open: bool,
    loading: Option<Task<Result<(Vec<u8>, String), bool>>>,
    error: bool,
}

const PREVIEW: f32 = 168.0;

impl Cover {
    pub fn set(&mut self, ctx: &egui::Context, bytes: Option<Vec<u8>>, source: &str) {
        self.texture = bytes
            .as_deref()
            .and_then(|b| color_image(b, 400))
            .map(|img| ctx.load_texture("pochette", img, TextureOptions::LINEAR));
        self.bytes = bytes.map(Arc::new);
        self.source = source.to_owned();
        self.error = false;
    }

    /// Prépare une image du PC (convertie en JPEG de 1600 px au maximum).
    fn from_file(&mut self, ctx: &egui::Context, path: PathBuf) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.error = false;
        self.loading = Some(Task::run(ctx, move || {
            std::fs::read(path).ok().and_then(|b| cover::normalize(&b)).map(|b| (b, name)).ok_or(true)
        }));
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        match take(&mut self.loading) {
            Some(Ok((bytes, source))) => {
                self.set(ctx, Some(bytes), &source);
                self.open = false;
            }
            Some(Err(false)) => {} // fenêtre annulée
            Some(Err(true)) => self.error = true,
            None => {}
        }
    }

    /// Colonne : aperçu et bouton « Changer ».
    pub fn preview(&mut self, ui: &mut egui::Ui, lang: Lang, empty: &str) {
        let p = theme::palette(ui);
        let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(PREVIEW), egui::Sense::click());
        match &self.texture {
            Some(texture) => egui::Image::from_texture(egui::load::SizedTexture::from_handle(texture))
                .corner_radius(10)
                .paint_at(ui, rect),
            None => {
                ui.painter().rect_filled(rect, 10, p.sunken);
                let galley = ui.painter().layout(empty.to_owned(), egui::FontId::proportional(13.0), p.muted, PREVIEW - 20.0);
                ui.painter().galley(rect.center() - galley.size() / 2.0, galley, p.muted);
            }
        }
        if response.hovered() {
            // une image glissée sur l'aperçu remplace la pochette
            if let Some(file) = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())) {
                self.from_file(ui.ctx(), file);
            }
        }
        if !self.source.is_empty() {
            theme::muted(ui, self.source.chars().take(26).collect::<String>());
        }
        if ui.button(lang.t("Changer la pochette", "Change cover")).clicked() || response.clicked() {
            self.open = !self.open;
            self.error = false;
        }
    }

    /// Grille des pochettes proposées (sur toute la largeur), si elle est ouverte.
    pub fn picker(
        &mut self,
        ui: &mut egui::Ui,
        lang: Lang,
        thumbs: &mut Thumbnails,
        options: &[CoverOption],
        remove_label: &str,
    ) {
        if !self.open {
            return;
        }
        theme::card(theme::palette(ui)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong(lang.t("Choisis une pochette", "Pick a cover"));
            ui.horizontal_wrapped(|ui| {
                for option in options {
                    ui.vertical(|ui| {
                        ui.set_width(112.0);
                        let response = thumbs.show(ui, &option.thumb, 112.0, egui::Sense::click());
                        theme::muted(ui, option.source.clone());
                        if response.clicked() && self.loading.is_none() {
                            let (urls, source) = (option.urls.clone(), option.source.clone());
                            self.error = false;
                            self.loading = Some(Task::run(ui.ctx(), move || {
                                cover::fetch(&urls)
                                    .and_then(|b| cover::normalize(&b))
                                    .map(|b| (b, source))
                                    .ok_or(true)
                            }));
                        }
                    });
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button(lang.t("Image du PC…", "Image from PC…")).clicked() && self.loading.is_none() {
                    self.loading = Some(Task::run(ui.ctx(), || {
                        let path = rfd::FileDialog::new()
                            .add_filter("Images", &["jpg", "jpeg", "png", "webp", "bmp", "gif"])
                            .pick_file()
                            .ok_or(false)?;
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        std::fs::read(path).ok().and_then(|b| cover::normalize(&b)).map(|b| (b, name)).ok_or(true)
                    }));
                }
                if self.bytes.is_some() && ui.link(remove_label).clicked() {
                    self.set(ui.ctx(), None, "");
                    self.open = false;
                }
            });
            if self.loading.is_some() {
                theme::busy(ui, lang.t("Chargement…", "Loading…"));
            }
            if self.error {
                let color = theme::palette(ui).error;
                ui.colored_label(color, lang.t("Image illisible ou indisponible, essaie-en une autre.", "Could not load this image, try another one."));
            }
        });
    }
}
