//! Vignettes téléchargées en arrière-plan et affichage des images.

use super::task::{take, Task};
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use sillon::cover;
use std::collections::HashMap;

enum State {
    Waiting,
    Loading(Option<Task<Option<ColorImage>>>),
    Ready(TextureHandle),
    Failed,
}

#[derive(Default)]
pub struct Thumbnails {
    map: HashMap<String, State>,
}

/// Image réduite à `max` pixels, prête pour la carte graphique.
pub fn color_image(bytes: &[u8], max: u32) -> Option<ColorImage> {
    let img = cover::decode(bytes)?;
    let img = if img.width() > max || img.height() > max { img.thumbnail(max, max) } else { img };
    let rgba = img.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

const PARALLEL: usize = 6;

impl Thumbnails {
    /// Dessine la vignette de cette adresse dans un carré (gris tant qu'elle n'est pas là).
    pub fn show(&mut self, ui: &mut egui::Ui, url: &str, size: f32, sense: egui::Sense) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(size), sense);
        if !ui.is_rect_visible(rect) {
            return response;
        }
        ui.painter().rect_filled(rect, 6, ui.visuals().widgets.noninteractive.bg_stroke.color);
        if url.is_empty() {
            return response;
        }
        let loading = self.map.values().filter(|s| matches!(s, State::Loading(_))).count();
        let state = self.map.entry(url.to_owned()).or_insert(State::Waiting);
        match state {
            State::Waiting if loading < PARALLEL => {
                let url = url.to_owned();
                *state = State::Loading(Some(Task::run(ui.ctx(), move || {
                    cover::fetch(&[url]).and_then(|b| color_image(&b, 300))
                })));
            }
            State::Loading(task) => {
                let result = take(task);
                if task.is_none() {
                    *state = match result.flatten() {
                        Some(img) => State::Ready(ui.ctx().load_texture(url, img, TextureOptions::LINEAR)),
                        None => State::Failed,
                    };
                }
            }
            State::Ready(texture) => {
                egui::Image::from_texture(egui::load::SizedTexture::from_handle(texture))
                    .corner_radius(6)
                    .paint_at(ui, rect);
            }
            State::Waiting | State::Failed => {}
        }
        response
    }
}
