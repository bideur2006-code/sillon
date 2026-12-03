//! Fenêtre principale.

mod cd;
mod coverpick;
mod cut;
mod editor;
mod i18n;
mod images;
mod search;
mod settings;
mod tags;
mod task;
mod theme;

use eframe::egui::{self, RichText};
use i18n::Lang;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Cut,
    Tags,
    Cd,
}

pub struct App {
    tool: Tool,
    lang: Lang,
    settings: settings::Settings,
    thumbs: images::Thumbnails,
    logo: Option<egui::TextureHandle>,
    cut: cut::Cut,
    tags: tags::Tags,
    cd: cd::Cd,
    /// essais : SILLON_CAPTURE=fichier.png enregistre la fenêtre après SILLON_CAPTURE_DELAI s puis quitte
    capture: Option<(std::time::Instant, PathBuf)>,
}

/// Ouvre un dossier dans l'explorateur de fichiers du système.
pub fn open_folder(path: &Path) {
    let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
    if let Ok(mut child) = std::process::Command::new(program).arg(path).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

pub const LOGO: &[u8] = include_bytes!("../../assets/logo.png");

impl App {
    pub fn new(cc: &eframe::CreationContext, tool: Tool, paths: Vec<PathBuf>) -> Self {
        theme::install(&cc.egui_ctx);
        let settings = settings::Settings::load();
        let lang = match settings.lang.as_deref() {
            Some("fr") => Lang::Fr,
            Some("en") => Lang::En,
            _ => Lang::system(),
        };
        let logo = images::color_image(LOGO, 96)
            .map(|img| cc.egui_ctx.load_texture("logo", img, egui::TextureOptions::LINEAR));
        let mut app = Self {
            tool,
            lang,
            settings,
            thumbs: Default::default(),
            logo,
            cut: Default::default(),
            tags: Default::default(),
            cd: Default::default(),
            capture: std::env::var_os("SILLON_CAPTURE").map(|p| (std::time::Instant::now(), PathBuf::from(p))),
        };
        if !paths.is_empty() {
            app.open(&cc.egui_ctx, paths);
        }
        app
    }

    fn open(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        match self.tool {
            Tool::Cut if self.cut.accepts_drop() => self.cut.add_files(ctx, paths),
            Tool::Tags if self.tags.accepts_drop() => self.tags.open_paths(ctx, paths),
            _ => {}
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui);
        ui.horizontal(|ui| {
            if let Some(logo) = &self.logo {
                ui.add(egui::Image::from_texture(egui::load::SizedTexture::from_handle(logo)).fit_to_exact_size(egui::Vec2::splat(40.0)));
            }
            ui.vertical(|ui| {
                ui.label(RichText::new("Sillon").strong().size(18.0));
                let tagline = match self.tool {
                    Tool::Cut => cut::Cut::tagline(self.lang),
                    Tool::Tags => tags::Tags::tagline(self.lang),
                    Tool::Cd => cd::Cd::tagline(self.lang),
                };
                theme::muted(ui, tagline);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (lang, code) in [(Lang::En, "en"), (Lang::Fr, "fr")] {
                    if ui.selectable_label(self.lang == lang, code.to_uppercase()).clicked() {
                        self.lang = lang;
                        self.settings.lang = Some(code.into());
                        self.settings.save();
                    }
                }
            });
        });
        let lang = self.lang;
        ui.columns(3, |columns| {
            for (column, (tool, text)) in columns.iter_mut().zip([
                (Tool::Cut, lang.t("✂ Découper un vinyle", "✂ Split a record")),
                (Tool::Cd, lang.t("💿 Copier un CD", "💿 Rip a CD")),
                (Tool::Tags, lang.t("♫ Taguer des fichiers", "♫ Tag files")),
            ]) {
                let active = self.tool == tool;
                let mut text = RichText::new(text).size(15.0).strong();
                if !active {
                    text = text.color(p.muted);
                }
                let mut button = egui::Button::new(text).min_size(egui::vec2(column.available_width(), 38.0));
                if active {
                    button = button.fill(p.panel).stroke(egui::Stroke::new(1.5, p.accent));
                }
                if column.add(button).clicked() && !active {
                    self.cut.stop_audio();
                    self.tool = tool;
                }
            }
        });
        ui.add_space(6.0);
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some((start, _)) = &self.capture {
            let delay = std::env::var("SILLON_CAPTURE_DELAI").ok().and_then(|d| d.parse().ok()).unwrap_or(8.0);
            if start.elapsed().as_secs_f64() >= delay {
                let (_, path) = self.capture.take().unwrap_or_else(|| unreachable!());
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |image| {
                    let [w, h] = image.size;
                    let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                    if let Some(img) = ::image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                        let _ = img.save(&path);
                    }
                    std::process::exit(0);
                })));
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        // les deux outils avancent même quand ils ne sont pas affichés
        self.cut.update(ctx, &mut self.settings);
        self.tags.update(ctx, &mut self.settings);
        self.cd.update(ctx, &mut self.settings);
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        // une image glissée remplace une pochette : elle est traitée par l'aperçu
        let audio: Vec<PathBuf> =
            dropped.into_iter().filter(|f| f.is_dir() || sillon::tags::files::is_audio(f)).collect();
        if !audio.is_empty() {
            self.open(ctx, audio);
        }
        // pas de fermeture pendant l'écriture des tags ou la copie d'un CD
        if (self.tags.writing() || self.cd.busy()) && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default_margins().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).id_salt(self.tool as u8).show(ui, |ui| {
                let width = ui.available_width().min(900.0);
                let side = ((ui.available_width() - width) / 2.0).max(0.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(side);
                    ui.vertical(|ui| {
                        ui.set_width(width - 12.0);
                        self.header(ui);
                        match self.tool {
                            Tool::Cut => self.cut.show(ui, self.lang, &mut self.thumbs, &mut self.settings),
                            Tool::Tags => self.tags.show(ui, self.lang, &mut self.thumbs, &mut self.settings),
                            Tool::Cd => self.cd.show(ui, self.lang, &mut self.thumbs, &mut self.settings),
                        }
                        ui.add_space(24.0);
                    });
                });
            });
        });
    }
}
