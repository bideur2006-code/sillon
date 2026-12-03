//! Mode Tags : choisir des fichiers ou un dossier → retrouver l'album → vérifier → écrire.

use super::coverpick::Cover;
use super::editor::time;
use super::i18n::Lang;
use super::images::Thumbnails;
use super::search::Search;
use super::settings::Settings;
use super::task::{take, Task};
use super::theme;
use eframe::egui::{self, RichText};
use rayon::prelude::*;
use sillon::cover;
use sillon::discogs::Release;
use sillon::tags::album::{album_fields, album_tracks, AlbumFields, AlbumTrack};
use sillon::tags::engine::{self, AudioInfo, TagValues};
use sillon::tags::files::{self, Group};
use sillon::tags::matching::{self, match_files, number_from_name, titles_from_name};
use sillon::text;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

type Loaded = Result<Arc<AudioInfo>, LoadError>;

#[derive(Clone, Copy)]
enum LoadError {
    Empty,
    Unreadable,
}

struct Album {
    group: Group,
    /// nom d'album commun, quand un même dossier en contient plusieurs
    sub: Option<String>,
    done: bool,
}

struct Row {
    path: PathBuf,
    info: Result<Arc<AudioInfo>, LoadError>,
    include: bool,
    /// indice dans les pistes de l'album
    matched: Option<usize>,
    sure: bool,
    title: String,
    artist: String,
    track: String,
    track_total: String,
    disc: String,
    isrc: String,
    status: Option<Result<(), String>>,
}

enum Reading {
    Progress(usize),
    Done(HashMap<PathBuf, Loaded>),
}

enum Writing {
    Row(usize, Result<(Arc<AudioInfo>, bool), String>),
    Covers(usize),
}

#[derive(Default, Clone, Copy)]
struct Summary {
    ok: usize,
    failed: usize,
    not_embedded: usize,
    covers: usize,
}

#[derive(Default, PartialEq)]
enum Stage {
    #[default]
    Pick,
    Groups,
    Album,
    Review,
}

#[derive(Default)]
pub struct Tags {
    stage: Stage,
    albums: Vec<Album>,
    current: usize,
    cache: HashMap<PathBuf, Loaded>,
    picking: Option<Task<(Vec<PathBuf>, Option<PathBuf>)>>,
    reading: Option<(usize, usize, Task<Reading>)>,
    progress: usize,
    pick_error: bool,
    rows: Vec<Row>,
    search: Search,
    release: Option<Release>,
    tracks: Vec<AlbumTrack>,
    fields: AlbumFields,
    cover: Cover,
    default_cover: Option<Task<Option<(Vec<u8>, String)>>>,
    apple: Option<Task<Option<String>>>,
    apple_artwork: Option<String>,
    save_cover_file: bool,
    confirming: bool,
    writing: Option<(usize, usize, Task<Writing>)>,
    summary: Option<Summary>,
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// « Artiste/Album » : les deux derniers dossiers
fn folder_name(folder: &Path) -> String {
    let mut parts: Vec<String> = folder
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    parts.split_off(parts.len().saturating_sub(2)).join("/")
}

fn most_common(values: impl Iterator<Item = String>) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for v in values.filter(|v| !v.is_empty()) {
        match counts.iter_mut().find(|c| c.0 == v) {
            Some(c) => c.1 += 1,
            None => counts.push((v, 1)),
        }
    }
    let mut best: Option<(String, usize)> = None;
    for c in counts {
        if best.as_ref().is_none_or(|b| c.1 > b.1) {
            best = Some(c);
        }
    }
    best.map(|b| b.0).unwrap_or_default()
}

impl Row {
    /// Valeurs d'un fichier d'après ses tags, complétées par son nom.
    fn restore(&mut self) {
        let name = file_name(&self.path);
        let values = self.info.as_ref().map(|i| i.values.clone()).unwrap_or_default();
        let (disc, track) = number_from_name(&name);
        let or = |a: String, b: Option<u32>| if a.is_empty() { b.map(|n| n.to_string()).unwrap_or_default() } else { a };
        self.title = if values.title.is_empty() { titles_from_name(&name).pop().unwrap_or_default() } else { values.title };
        self.artist = values.artist;
        self.track = or(values.track, track);
        self.disc = or(values.disc, disc);
        self.track_total.clear();
        self.isrc.clear();
    }

    fn assign(&mut self, tracks: &[AlbumTrack], index: Option<usize>) {
        self.matched = index;
        self.include = index.is_some();
        self.sure = true;
        self.status = None;
        match index.and_then(|i| tracks.get(i)) {
            Some(t) => {
                self.title = t.title.clone();
                self.artist = t.artist.clone();
                self.track = t.number.to_string();
                self.track_total = t.track_total.to_string();
                self.disc = t.disc.to_string();
                self.isrc = t.isrc.clone();
            }
            None => self.restore(),
        }
    }

    fn values(&self, f: &AlbumFields) -> TagValues {
        TagValues {
            title: self.title.clone(),
            artist: self.artist.clone(),
            album_artist: f.album_artist.clone(),
            album: f.album.clone(),
            date: f.date.clone(),
            genre: f.genre.clone(),
            track: self.track.clone(),
            track_total: self.track_total.clone(),
            disc: self.disc.clone(),
            disc_total: if self.disc.is_empty() && f.disc_total.is_empty() { String::new() } else { f.disc_total.clone() },
            label: f.label.clone(),
            catalog_number: f.catalog_number.clone(),
            barcode: f.barcode.clone(),
            isrc: self.isrc.clone(),
            compilation: f.compilation.clone(),
            mb_release_id: f.mb_release_id.clone(),
        }
    }
}

impl Tags {
    pub fn tagline(lang: Lang) -> &'static str {
        match lang {
            Lang::Fr => "Remet les bonnes métadonnées dans tes fichiers audio.",
            Lang::En => "Puts the right metadata into your audio files.",
        }
    }

    fn busy(&self) -> bool {
        self.writing.is_some() || self.reading.is_some()
    }

    pub fn accepts_drop(&self) -> bool {
        !self.busy()
    }

    /// Ouvre des fichiers et des dossiers (glisser-déposer, ligne de commande, fenêtre).
    pub fn open_paths(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if self.busy() {
            return;
        }
        self.picking = Some(Task::run(ctx, move || {
            let mut out = Vec::new();
            for path in paths {
                if path.is_dir() {
                    out.extend(files::scan(&path));
                } else if path.is_file() && files::is_audio(&path) {
                    out.push(path);
                }
            }
            out.sort();
            out.dedup();
            (out, None)
        }));
    }

    fn pick(&mut self, ctx: &egui::Context, folder: bool, settings: &Settings) {
        let start = settings.tags_folder.clone().or_else(|| settings.folder.clone()).or_else(dirs::audio_dir);
        self.pick_error = false;
        self.picking = Some(Task::run(ctx, move || {
            let mut dialog = rfd::FileDialog::new();
            if let Some(start) = start {
                dialog = dialog.set_directory(start);
            }
            if folder {
                match dialog.pick_folder() {
                    Some(dir) => (files::scan(&dir), Some(dir)),
                    None => (Vec::new(), Some(PathBuf::new())),
                }
            } else {
                match dialog.add_filter("Audio", &files::AUDIO_EXTENSIONS).pick_files() {
                    Some(found) => {
                        let parent = found.first().and_then(|f| f.parent()).map(Path::to_path_buf);
                        (found.into_iter().filter(|f| files::is_audio(f)).collect(), parent)
                    }
                    None => (Vec::new(), Some(PathBuf::new())),
                }
            }
        }));
    }

    fn load(&mut self, ctx: &egui::Context, index: usize) {
        let wanted: Vec<PathBuf> =
            self.albums[index].group.files.iter().filter(|f| !self.cache.contains_key(*f)).cloned().collect();
        let total = wanted.len();
        self.progress = 0;
        self.reading = Some((index, total, Task::stream(ctx, move |send| {
            let done = std::sync::atomic::AtomicUsize::new(0);
            // plusieurs fichiers lus en même temps, métadonnées seulement
            let found: HashMap<PathBuf, Loaded> = wanted
                .par_iter()
                .map(|path| {
                    let result = match std::fs::metadata(path) {
                        Ok(m) if m.len() == 0 => Err(LoadError::Empty),
                        _ => engine::read_path(path).map(Arc::new).map_err(|_| LoadError::Unreadable),
                    };
                    let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    send(Reading::Progress(n));
                    (path.clone(), result)
                })
                .collect();
            send(Reading::Done(found));
        })));
    }

    fn opened(&mut self, index: usize) {
        // un dossier « fourre-tout » avec plusieurs albums : on les traite un par un
        if self.albums[index].sub.is_none() {
            let mut by_album: Vec<(String, String, Vec<PathBuf>)> = Vec::new();
            for path in &self.albums[index].group.files {
                let name = match self.cache.get(path) {
                    Some(Ok(info)) => info.values.album.clone(),
                    _ => String::new(),
                };
                let key = matching::normalize(&name);
                match by_album.iter_mut().find(|a| a.0 == key) {
                    Some(a) => a.2.push(path.clone()),
                    None => by_album.push((key, name, vec![path.clone()])),
                }
            }
            if by_album.iter().filter(|a| !a.0.is_empty()).count() > 1 {
                let folder = self.albums[index].group.folder.clone();
                let split = by_album.into_iter().map(|(_, name, found)| Album {
                    group: Group { folder: folder.clone(), files: found },
                    sub: Some(name),
                    done: false,
                });
                self.albums.splice(index..=index, split);
                self.stage = Stage::Groups;
                return;
            }
        }
        self.current = index;
        self.rows = self.albums[index]
            .group
            .files
            .iter()
            .map(|path| {
                let mut row = Row {
                    path: path.clone(),
                    info: self.cache.get(path).cloned().unwrap_or(Err(LoadError::Unreadable)),
                    include: false,
                    matched: None,
                    sure: false,
                    title: String::new(),
                    artist: String::new(),
                    track: String::new(),
                    track_total: String::new(),
                    disc: String::new(),
                    isrc: String::new(),
                    status: None,
                };
                row.restore();
                row
            })
            .collect();
        let query = self.guess_query();
        self.search.reset(query);
        self.release = None;
        self.cover = Cover::default();
        self.default_cover = None;
        self.apple = None;
        self.apple_artwork = None;
        self.summary = None;
        self.confirming = false;
        self.save_cover_file = true;
        self.stage = Stage::Album;
    }

    /// Recherche proposée : artiste et album des tags, sinon les noms de dossiers.
    fn guess_query(&self) -> String {
        let values = || self.rows.iter().filter_map(|r| r.info.as_ref().ok()).map(|i| &i.values);
        let artist = most_common(values().map(|v| if v.album_artist.is_empty() { v.artist.clone() } else { v.album_artist.clone() }));
        let album = most_common(values().map(|v| v.album.clone()));
        let folders = folder_name(&self.albums[self.current].group.folder);
        let raw = if !album.is_empty() {
            format!("{artist} {album}")
        } else if self.rows.len() > 1 && !folders.is_empty() {
            folders
        } else {
            format!("{artist} {}", self.rows.first().map(|r| r.title.as_str()).unwrap_or_default())
        };
        text::strip_brackets(&raw)
            .replace(['_', '.', '-', '/'], " ")
            .split_whitespace()
            .filter(|w| !["various", "artists", "musique", "music", "home"].contains(&w.to_lowercase().as_str()))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn select_release(&mut self, ctx: &egui::Context, release: Release) {
        let tracks = album_tracks(&release);
        if tracks.is_empty() {
            return;
        }
        self.fields = album_fields(&release, &tracks);
        let readable: Vec<usize> = (0..self.rows.len()).filter(|&i| self.rows[i].info.is_ok()).collect();
        let clues: Vec<matching::Clues> = readable
            .iter()
            .filter_map(|&i| {
                let row = &self.rows[i];
                let info = row.info.as_ref().ok()?;
                Some(matching::Clues {
                    name: file_name(&row.path),
                    title: info.values.title.clone(),
                    duration: info.duration,
                    track: info.values.track.clone(),
                    disc: info.values.disc.clone(),
                })
            })
            .collect();
        for (&i, found) in readable.iter().zip(match_files(&clues, &tracks)) {
            self.rows[i].assign(&tracks, found.track);
            self.rows[i].sure = found.sure;
        }
        self.cover = Cover::default();
        let copy = release.clone();
        self.default_cover = Some(Task::run(ctx, move || cover::default_for(&copy)));
        let (artist, album, count) = (self.fields.album_artist.clone(), self.fields.album.clone(), tracks.len());
        self.apple_artwork = None;
        self.apple = Some(Task::run(ctx, move || {
            sillon::reference::find_apple_album(&artist, &album, count).ok().flatten().and_then(|a| a.artwork)
        }));
        self.tracks = tracks;
        self.release = Some(release);
        self.summary = None;
        self.stage = Stage::Review;
    }

    /// Sans fiche en ligne : on part des tags actuels. Les champs d'album ne sont remplis que
    /// s'ils sont communs à tous les fichiers.
    fn manual(&mut self) {
        self.release = None;
        self.tracks.clear();
        self.cover = Cover::default();
        self.default_cover = None;
        self.apple = None;
        self.apple_artwork = None;
        let values: Vec<TagValues> = self.rows.iter().filter_map(|r| r.info.as_ref().ok()).map(|i| i.values.clone()).collect();
        let common = |get: fn(&TagValues) -> &String| {
            let first = values.first().map(get).cloned().unwrap_or_default();
            if values.iter().all(|v| *get(v) == first) {
                first
            } else {
                String::new()
            }
        };
        self.fields = AlbumFields {
            album_artist: common(|v| &v.album_artist),
            album: common(|v| &v.album),
            date: common(|v| &v.date),
            genre: common(|v| &v.genre),
            label: common(|v| &v.label),
            catalog_number: common(|v| &v.catalog_number),
            barcode: common(|v| &v.barcode),
            disc_total: common(|v| &v.disc_total),
            compilation: common(|v| &v.compilation),
            mb_release_id: common(|v| &v.mb_release_id),
        };
        for row in &mut self.rows {
            row.include = row.info.is_ok();
            row.matched = None;
            row.sure = false;
            row.status = None;
            row.restore();
        }
        self.summary = None;
        self.stage = Stage::Review;
    }

    fn duplicates(&self) -> HashSet<usize> {
        let mut seen = HashSet::new();
        self.rows.iter().filter(|r| r.include).filter_map(|r| r.matched).filter(|&m| !seen.insert(m)).collect()
    }

    fn write(&mut self, ctx: &egui::Context) {
        let todo: Vec<(usize, PathBuf, TagValues)> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.include && r.info.is_ok())
            .map(|(i, r)| (i, r.path.clone(), r.values(&self.fields)))
            .collect();
        if todo.is_empty() || !self.duplicates().is_empty() || self.writing.is_some() {
            return;
        }
        self.confirming = false;
        self.summary = Some(Summary::default());
        self.progress = 0;
        let image = self.cover.bytes.clone();
        let cover_file = self.save_cover_file;
        let total = todo.len();
        self.writing = Some((self.current, total, Task::stream(ctx, move |send| {
            let mut folders = HashSet::new();
            let mut covers = 0;
            // un fichier à la fois : rien d'autre n'est touché en cas d'arrêt
            for (i, path, values) in todo {
                let result = (|| -> Result<(Arc<AudioInfo>, bool), String> {
                    let original = std::fs::read(&path).map_err(|e| e.to_string())?;
                    let out = engine::write_audio(&original, &values, image.as_ref().map(|c| c.as_slice()))?;
                    files::replace_file(&path, &out.bytes).map_err(|e| e.to_string())?;
                    let info = engine::read_audio(&out.bytes)?;
                    Ok((Arc::new(info), out.cover_embedded))
                })();
                if let (true, Ok(_), Some(data), Some(folder)) = (cover_file, &result, &image, path.parent()) {
                    if folders.insert(folder.to_path_buf()) {
                        let name = if data.starts_with(&[0x89, b'P']) { "cover.png" } else { "cover.jpg" };
                        covers += usize::from(files::create_new(&folder.join(name), data).unwrap_or(false));
                    }
                }
                // l'écriture continue même si la fenêtre ne suit plus
                send(Writing::Row(i, result));
            }
            send(Writing::Covers(covers));
        })));
    }

    pub fn update(&mut self, ctx: &egui::Context, settings: &mut Settings) {
        if let Some((found, folder)) = take(&mut self.picking) {
            let cancelled = folder.as_ref().is_some_and(|f| f.as_os_str().is_empty());
            if !cancelled {
                if let Some(folder) = folder {
                    settings.tags_folder = Some(folder);
                    settings.save();
                }
                if found.is_empty() {
                    self.pick_error = true;
                } else {
                    self.pick_error = false;
                    self.cache.clear();
                    self.albums = files::group_by_folder(&found)
                        .into_iter()
                        .map(|group| Album { group, sub: None, done: false })
                        .collect();
                    if self.albums.len() == 1 {
                        self.stage = Stage::Groups;
                        self.load(ctx, 0);
                    } else {
                        self.stage = Stage::Groups;
                    }
                }
            }
        }
        if let Some((index, total, task)) = self.reading.take() {
            let (messages, finished) = task.drain();
            let mut loaded = false;
            for message in messages {
                match message {
                    Reading::Progress(n) => self.progress = self.progress.max(n),
                    Reading::Done(found) => {
                        self.cache.extend(found);
                        loaded = true;
                    }
                }
            }
            if loaded {
                self.opened(index);
            } else if !finished {
                self.reading = Some((index, total, task));
            }
        }
        if let Some(Some((bytes, source))) = take(&mut self.default_cover) {
            if self.cover.bytes.is_none() {
                self.cover.set(ctx, Some(bytes), &source);
            }
        }
        if let Some(artwork) = take(&mut self.apple) {
            self.apple_artwork = artwork;
        }
        self.cover.poll(ctx);
        if let Some((index, total, task)) = self.writing.take() {
            let (messages, finished) = task.drain();
            let summary = self.summary.get_or_insert_with(Summary::default);
            for message in messages {
                match message {
                    Writing::Row(i, result) => {
                        self.progress += 1;
                        let Some(row) = self.rows.get_mut(i) else { continue };
                        match result {
                            Ok((info, embedded)) => {
                                summary.ok += 1;
                                summary.not_embedded += usize::from(!embedded);
                                self.cache.insert(row.path.clone(), Ok(info.clone()));
                                row.info = Ok(info);
                                row.status = Some(Ok(()));
                            }
                            Err(e) => {
                                summary.failed += 1;
                                row.status = Some(Err(e));
                            }
                        }
                    }
                    Writing::Covers(n) => summary.covers = n,
                }
            }
            if finished {
                if summary.failed == 0 {
                    if let Some(a) = self.albums.get_mut(index) {
                        a.done = true;
                    }
                }
            } else {
                self.writing = Some((index, total, task));
            }
        }
    }

    pub fn writing(&self) -> bool {
        self.writing.is_some()
    }

    fn album_name(&self, i: usize, lang: Lang) -> String {
        let a = &self.albums[i];
        let mut name = folder_name(&a.group.folder);
        if let Some(sub) = &a.sub {
            name += " · ";
            name += if sub.is_empty() { lang.t("sans nom d’album", "no album name") } else { sub };
        }
        name
    }

    pub fn show(&mut self, ui: &mut egui::Ui, lang: Lang, thumbs: &mut Thumbnails, settings: &mut Settings) {
        let p = theme::palette(ui);
        let writing = self.writing.is_some();
        if self.stage != Stage::Pick {
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!writing, egui::Button::new(lang.t("↺ Autres fichiers", "↺ Other files"))).clicked() {
                    *self = Self::default();
                }
                if self.albums.len() > 1 && self.stage != Stage::Groups {
                    let text = format!("☰ {} ({})", lang.t("Liste des albums", "Album list"), self.albums.len());
                    if ui.add_enabled(!writing, egui::Button::new(text)).clicked() {
                        self.stage = Stage::Groups;
                    }
                }
                if self.stage == Stage::Review && ui.add_enabled(!writing, egui::Button::new(lang.t("◉ Changer d’album", "◉ Change album"))).clicked() {
                    self.stage = Stage::Album;
                }
            });
        }
        theme::panel(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some((_, total, _)) = &self.reading {
                theme::busy(ui, &format!("{} {}/{total}", lang.t("Lecture des tags…", "Reading tags…"), self.progress));
                return;
            }
            match self.stage {
                Stage::Pick => self.pick_view(ui, lang, settings),
                Stage::Groups => self.groups_view(ui, lang),
                Stage::Album => self.album_view(ui, lang, thumbs),
                Stage::Review => self.review_view(ui, lang, thumbs),
            }
        });
    }

    fn pick_view(&mut self, ui: &mut egui::Ui, lang: Lang, settings: &mut Settings) {
        let p = theme::palette(ui);
        theme::title(
            ui,
            lang.t("Quels fichiers veux-tu taguer ?", "Which files do you want to tag?"),
            lang.t("Les fichiers sont modifiés sur place, le son n’est pas réencodé. Pour un premier essai, travaille sur une copie.", "Files are modified in place, audio is not re-encoded. For a first try, work on a copy."),
        );
        ui.columns(2, |columns| {
            for (column, (folder, icon, title, subtitle)) in columns.iter_mut().zip([
                (false, "♪", lang.t("Des fichiers", "Files"), lang.t("un ou plusieurs morceaux", "one or several tracks")),
                (true, "♪♪", lang.t("Un dossier", "A folder"), lang.t("un album ou une collection, sous-dossiers compris", "an album or a collection, subfolders included")),
            ]) {
                let text = format!("{icon}  {title}\n{subtitle}");
                let button = egui::Button::new(RichText::new(text).size(15.0)).wrap().min_size(egui::vec2(column.available_width(), 84.0));
                if column.add_enabled(self.picking.is_none(), button).clicked() {
                    self.pick(column.ctx(), folder, settings);
                }
            }
        });
        theme::muted(ui, lang.t("Tu peux aussi glisser des fichiers ou des dossiers dans la fenêtre.", "You can also drop files or folders onto the window."));
        theme::muted(ui, "MP3 · FLAC · M4A · OGG · Opus · WAV");
        if self.picking.is_some() {
            theme::busy(ui, lang.t("Recherche des fichiers…", "Looking for files…"));
        }
        if self.pick_error {
            ui.colored_label(p.error, lang.t("Aucun fichier audio trouvé.", "No audio file found."));
        }
    }

    fn groups_view(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let p = theme::palette(ui);
        theme::title(ui, lang.t("Un album à la fois", "One album at a time"), lang.t("Ouvre les albums l’un après l’autre.", "Open the albums one after the other."));
        let mut open = None;
        let row_height = 52.0;
        egui::ScrollArea::vertical().id_salt("albums").max_height(520.0).auto_shrink([false, true]).show_rows(
            ui,
            row_height,
            self.albums.len(),
            |ui, range| {
                for i in range {
                    theme::card(p).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.colored_label(if self.albums[i].done { p.ok } else { p.accent }, if self.albums[i].done { "✓" } else { "♪" });
                            ui.vertical(|ui| {
                                ui.add(egui::Label::new(RichText::new(self.album_name(i, lang)).strong()).truncate());
                                let n = self.albums[i].group.files.len();
                                theme::muted(ui, format!("{n} {}", lang.t(if n > 1 { "fichiers" } else { "fichier" }, if n > 1 { "files" } else { "file" })));
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let text = if self.albums[i].done { lang.t("Rouvrir", "Reopen") } else { lang.t("Ouvrir", "Open") };
                                if ui.button(text).clicked() {
                                    open = Some(i);
                                }
                            });
                        });
                    });
                }
            },
        );
        if let Some(i) = open {
            self.load(ui.ctx(), i);
        }
    }

    fn album_view(&mut self, ui: &mut egui::Ui, lang: Lang, thumbs: &mut Thumbnails) {
        let count = self.rows.len();
        let subtitle = format!("{} — {count} {}", self.album_name(self.current, lang), lang.t("fichier(s)", "file(s)"));
        theme::title(ui, lang.t("Quel album ?", "Which album?"), &subtitle);
        let mut manual = false;
        let found = self.search.show(ui, lang, thumbs, false, Some(count), |ui| {
            if ui.link(lang.t("✎ Remplir à la main", "✎ Fill in by hand")).clicked() {
                manual = true;
            }
        });
        if let Some(release) = found {
            self.select_release(ui.ctx(), release);
        } else if manual {
            self.manual();
        }
    }

    fn review_view(&mut self, ui: &mut egui::Ui, lang: Lang, thumbs: &mut Thumbnails) {
        let p = theme::palette(ui);
        let writing = self.writing.is_some();
        let selected = self.rows.iter().filter(|r| r.include && r.info.is_ok()).count();
        let doubtful = self.rows.iter().filter(|r| r.include && r.matched.is_some() && !r.sure).count();
        theme::title(ui, lang.t("Vérifie les tags", "Check the tags"), lang.t("Rien n’est modifié tant que tu n’as pas validé en bas de page.", "Nothing changes until you confirm at the bottom of the page."));
        if let Some(release) = &self.release {
            ui.horizontal(|ui| {
                if doubtful > 0 {
                    ui.colored_label(p.warn, format!("⚠ {doubtful} {}", lang.t("à vérifier", "to check")));
                } else {
                    ui.colored_label(p.ok, format!("✓ {selected}/{} {}", self.rows.len(), lang.t("fichiers reconnus", "files matched")));
                }
                if !release.uri.is_empty() {
                    ui.hyperlink_to(if release.from_musicbrainz { "Données : MusicBrainz ↗" } else { "Données : Discogs ↗" }, &release.uri);
                }
            });
        }
        ui.add_enabled_ui(!writing, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(170.0);
                    self.cover.preview(ui, lang, lang.t("Pochette des fichiers inchangée", "File covers unchanged"));
                });
                ui.vertical(|ui| {
                    let f = &mut self.fields;
                    let half = ((ui.available_width() - 12.0) / 2.0).clamp(120.0, 300.0);
                    egui::Grid::new("album").num_columns(2).min_col_width(half).spacing([12.0, 4.0]).show(ui, |ui| {
                        let pair = |ui: &mut egui::Ui, a: (&str, &mut String), b: (&str, &mut String)| {
                            theme::muted(ui, a.0);
                            theme::muted(ui, b.0);
                            ui.end_row();
                            ui.add(egui::TextEdit::singleline(a.1).desired_width(half));
                            ui.add(egui::TextEdit::singleline(b.1).desired_width(half));
                            ui.end_row();
                        };
                        pair(ui, (lang.t("Artiste de l’album", "Album artist"), &mut f.album_artist), ("Album", &mut f.album));
                        pair(ui, (lang.t("Année", "Year"), &mut f.date), ("Genre", &mut f.genre));
                        pair(ui, ("Label", &mut f.label), (lang.t("Référence (catalogue)", "Catalogue number"), &mut f.catalog_number));
                        pair(ui, (lang.t("Code-barres", "Barcode"), &mut f.barcode), (lang.t("Nombre de disques", "Number of discs"), &mut f.disc_total));
                    });
                    let mut compilation = f.compilation == "1";
                    if ui.checkbox(&mut compilation, lang.t("Compilation (plusieurs artistes)", "Compilation (various artists)")).changed() {
                        f.compilation = if compilation { "1".into() } else { String::new() };
                    }
                });
            });
            let options = cover::options(self.release.as_ref(), self.apple_artwork.as_deref());
            self.cover.picker(ui, lang, thumbs, &options, lang.t("Ne pas toucher à la pochette", "Leave the cover alone"));
            if self.cover.bytes.is_some() {
                ui.checkbox(&mut self.save_cover_file, lang.t("Poser aussi l’image (cover) dans le dossier, sans écraser une image existante", "Also save the cover image in the folder, without replacing an existing one"));
            }
            theme::note(ui, lang.t("Un champ vide ne change rien : le fichier garde ce qu’il avait. Les commentaires, paroles et autres tags sont conservés.", "An empty field changes nothing. Comments, lyrics and other tags are preserved."));
        });

        let duplicates = self.duplicates();
        let multi_disc = self.fields.disc_total.parse::<u32>().is_ok_and(|d| d > 1);
        let labels: Vec<String> = self
            .tracks
            .iter()
            .map(|t| {
                let disc = if multi_disc { format!("{}-", t.disc) } else { String::new() };
                let duration = t.duration.map(|d| time(d, 0)).unwrap_or_else(|| "—".into());
                format!("{disc}{:02} · {} ({duration})", t.number, t.title)
            })
            .collect();
        let online = self.release.is_some();
        for (i, row) in self.rows.iter_mut().enumerate() {
            let warn = row.include && row.matched.is_some_and(|m| !row.sure || duplicates.contains(&m));
            let mut frame = theme::card(p);
            if warn {
                frame = frame.stroke(egui::Stroke::new(1.5, p.warn));
            }
            ui.push_id(i, |ui| {
                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    // hors de l'écran : seulement la place, pour rester rapide avec des centaines de fichiers
                    ui.add_enabled_ui(!writing, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.add_enabled_ui(row.info.is_ok(), |ui| {
                                ui.checkbox(&mut row.include, RichText::new(file_name(&row.path)).monospace());
                            });
                            match (&row.status, &row.info) {
                                (Some(Ok(())), _) => {
                                    ui.colored_label(p.ok, lang.t("✓ Écrit", "✓ Written"));
                                }
                                (Some(Err(e)), _) => {
                                    ui.colored_label(p.error, format!("✕ {e}"));
                                }
                                (None, Err(LoadError::Empty)) => {
                                    ui.colored_label(p.error, lang.t("Fichier vide (0 octet)", "Empty file (0 bytes)"));
                                }
                                (None, Err(LoadError::Unreadable)) => {
                                    ui.colored_label(p.error, lang.t("Fichier illisible", "Unreadable file"));
                                }
                                _ if row.include && row.matched.is_some_and(|m| duplicates.contains(&m)) => {
                                    ui.colored_label(p.warn, lang.t("Même piste deux fois", "Same track twice"));
                                }
                                _ if warn => {
                                    ui.colored_label(p.warn, lang.t("⚠ À vérifier", "⚠ Check"));
                                }
                                _ if online && row.matched.is_none() => {
                                    theme::muted(ui, lang.t("Non reconnu : choisis la piste", "Not recognised: pick the track"));
                                }
                                _ => {}
                            }
                        });
                        let Ok(info) = row.info.clone() else { return };
                        let v = &info.values;
                        let title = if v.title.is_empty() { lang.t("sans titre", "no title") } else { &v.title };
                        let now = [v.track.as_str(), title, v.artist.as_str(), v.album.as_str()]
                            .iter()
                            .filter(|s| !s.is_empty())
                            .copied()
                            .collect::<Vec<_>>()
                            .join(" · ");
                        let image = if info.has_cover { lang.t(" · avec pochette", " · has cover") } else { "" };
                        theme::muted(ui, format!("{} : {now} · {}{image}", lang.t("Actuellement", "Currently"), time(info.duration, 0)));
                        if online {
                            let current = row.matched.and_then(|m| labels.get(m)).cloned().unwrap_or_else(|| lang.t("— Aucune piste (ne pas toucher) —", "— No track (leave alone) —").into());
                            let mut chosen = row.matched;
                            egui::ComboBox::from_id_salt("piste").width(ui.available_width().min(520.0)).selected_text(current).show_ui(ui, |ui| {
                                ui.selectable_value(&mut chosen, None, lang.t("— Aucune piste (ne pas toucher) —", "— No track (leave alone) —"));
                                for (k, label) in labels.iter().enumerate() {
                                    ui.selectable_value(&mut chosen, Some(k), label);
                                }
                            });
                            if chosen != row.matched {
                                row.assign(&self.tracks, chosen);
                            }
                        }
                        if row.include {
                            let wide = (ui.available_width() - 150.0).max(200.0);
                            ui.horizontal(|ui| {
                                for (label, value, width) in [
                                    (lang.t("Disque", "Disc"), &mut row.disc, 38.0),
                                    (lang.t("Piste", "Track"), &mut row.track, 38.0),
                                    (lang.t("Titre", "Title"), &mut row.title, wide * 0.58),
                                    (lang.t("Artiste", "Artist"), &mut row.artist, wide * 0.38),
                                ] {
                                    ui.vertical(|ui| {
                                        theme::muted(ui, label);
                                        ui.add(egui::TextEdit::singleline(value).desired_width(width));
                                    });
                                }
                            });
                        }
                    });
                });
            });
        }
        if online {
            let missing: Vec<&String> = labels
                .iter()
                .enumerate()
                .filter(|(k, _)| !self.rows.iter().any(|r| r.include && r.matched == Some(*k)))
                .map(|(_, l)| l)
                .collect();
            if !missing.is_empty() {
                ui.collapsing(format!("{} {}", missing.len(), lang.t("piste(s) de l’album sans fichier", "album track(s) without a file")), |ui| {
                    for m in missing {
                        theme::muted(ui, m.clone());
                    }
                });
            }
        }

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if let Some((_, total, _)) = &self.writing {
                theme::busy(ui, &format!("{} {}/{total}", lang.t("Écriture…", "Writing…"), self.progress));
            } else if self.confirming {
                ui.label(lang.t("Les anciens tags remplacés ne pourront pas être récupérés.", "Replaced tags cannot be recovered."));
                if ui.add(theme::big(p, &format!("{} ({selected})", lang.t("Confirmer", "Confirm")))).clicked() {
                    self.write(ui.ctx());
                }
                if ui.button(lang.t("Annuler", "Cancel")).clicked() {
                    self.confirming = false;
                }
            } else {
                let text = format!("♫ {} ({selected})", lang.t("Écrire les tags", "Write tags"));
                if ui.add_enabled(selected > 0 && duplicates.is_empty(), theme::big(p, &text)).clicked() {
                    self.confirming = true;
                }
            }
        });
        if !duplicates.is_empty() {
            ui.colored_label(p.error, lang.t("Deux fichiers cochés pointent vers la même piste : corrige ou décoche l’un des deux.", "Two ticked files point to the same track: fix or untick one."));
        }
        if let (Some(s), false) = (self.summary, self.writing.is_some()) {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(p.ok, format!("✓ {} {}", s.ok, lang.t("fichier(s) mis à jour", "file(s) updated")));
                if s.failed > 0 {
                    ui.colored_label(p.error, format!("{} {}", s.failed, lang.t("en échec (laissés tels quels)", "failed (left untouched)")));
                }
                if s.covers > 0 {
                    theme::muted(ui, format!("+ {} × cover", s.covers));
                }
                if self.albums.len() > 1 && ui.button(lang.t("Album suivant →", "Next album →")).clicked() {
                    self.stage = Stage::Groups;
                }
            });
            if s.not_embedded > 0 {
                theme::note(ui, &format!("{} {}", s.not_embedded, lang.t("fichier(s) : la pochette n’a pas pu être intégrée.", "file(s): the cover could not be embedded.")));
            }
        }
    }
}
