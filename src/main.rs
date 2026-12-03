//! Sillon — découpe de vinyles et métadonnées audio.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod ui;

use eframe::egui;
use std::path::PathBuf;

const HELP: &str = "Sillon — découpe de vinyles et métadonnées audio

Utilisation : sillon [--tags | --cd] [fichiers ou dossiers…]
  --tags      ouvre le mode Tags
  --cd        ouvre la copie de CD
  --version   affiche la version";

fn main() -> eframe::Result {
    let mut tool = ui::Tool::Cut;
    let mut paths = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match argument.to_str() {
            Some("--tags") => tool = ui::Tool::Tags,
            Some("--cd") => tool = ui::Tool::Cd,
            Some("--version" | "-V") => {
                println!("Sillon {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--help" | "-h") => {
                println!("{HELP}");
                return Ok(());
            }
            _ => paths.push(PathBuf::from(argument)),
        }
    }
    // un dossier donné au lancement : c'est le mode Tags
    if paths.iter().any(|p| p.is_dir()) {
        tool = ui::Tool::Tags;
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Sillon")
        .with_app_id("sillon")
        .with_inner_size([1000.0, 860.0])
        .with_min_inner_size([620.0, 500.0]);
    if let Ok(image) = image::load_from_memory(ui::LOGO) {
        let rgba = image.resize(256, 256, image::imageops::FilterType::Lanczos3).to_rgba8();
        let (width, height) = rgba.dimensions();
        viewport = viewport.with_icon(egui::IconData { rgba: rgba.into_raw(), width, height });
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("Sillon", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, tool, paths)))))
}
