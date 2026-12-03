//! Mode CD : lire un CD audio → retrouver l'album → vérifier → copier en MP3 ou FLAC.

use super::coverpick::Cover;
use super::editor::time;
use super::i18n::Lang;
use super::images::Thumbnails;
use super::search::Search;
use super::settings::Settings;
use super::task::{take, Task};
use super::theme;
use eframe::egui::{self, RichText};
use sillon::cd::drive::{self, DriveInfo};
use sillon::cd::encode::Format;
use sillon::cd::job::{self, Event, TrackJob};
use sillon::cd::{AudioTrack, Toc};
use sillon::cover;
use sillon::discogs::Release;
use sillon::export::{album_folder, AlbumInfo};
use sillon::http::NetError;
use sillon::musicbrainz::{self, DiscMatch};
use sillon::tags::album::{album_fields, album_tracks, AlbumFields};
use sillon::tags::engine::TagValues;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[derive(Default, PartialEq, Clone, Copy)]
enum Stage {
    #[default]
    Drive,
    Album,
    Review,
    Copy,
}

struct Row {
    audio: AudioTrack,
    include: bool,
    title: String,
    artist: String,
    isrc: String,
}

#[derive(Clone, PartialEq)]
enum State {
    Waiting,
    Reading(f32),
    Encoding { bad: u32, retried: u32 },
    Done { bad: u32, retried: u32, replaced: bool },
    Failed(String),
}

struct Copying {
    task: Option<Task<Event>>,
    jobs: Vec<TrackJob>,
    states: Vec<State>,
    folder: PathBuf,
    started: Instant,
    error: Option<String>,
    stopped: bool,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Cd {
    stage: Stage,
    drives: Vec<DriveInfo>,
    drive: String,
    listed: bool,
    listing: Option<Task<Vec<DriveInfo>>>,
    reading: Option<Task<Result<Toc, String>>>,
    read_error: Option<String>,
    toc: Option<Toc>,
    lookup: Option<Task<Result<Vec<DiscMatch>, NetError>>>,
    matches: Vec<DiscMatch>,
    lookup_error: Option<String>,
    search: Search,
    searching: bool,
    release: Option<Release>,
    fields: AlbumFields,
    disc: String,
    rows: Vec<Row>,
    cover: Cover,
    default_cover: Option<Task<Option<(Vec<u8>, String)>>>,
    choosing_folder: Option<Task<Option<PathBuf>>>,
    copy_after_choice: bool,
    copying: Option<Copying>,
    ejecting: Option<Task<Result<(), String>>>,
    eject_error: Option<String>,
}

fn read_error(lang: Lang, e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::NotFound => lang.t("Pas de CD dans le lecteur (ou tiroir ouvert).", "No CD in the drive (or tray open).").into(),
        K::WouldBlock => lang.t("Le lecteur n’est pas encore prêt : attends quelques secondes et réessaie.", "The drive is not ready yet: wait a few seconds and try again.").into(),
        K::PermissionDenied => lang.t("Accès au lecteur refusé par le système.", "The system denied access to the drive.").into(),
        _ => format!("{} ({e})", lang.t("Impossible de lire ce CD. Est-ce bien un CD audio ?", "Could not read this CD. Is it an audio CD?")),
    }
}

impl Cd {
    pub fn tagline(lang: Lang) -> &'static str {
        match lang {
            Lang::Fr => "Copie tes CD audio en MP3 ou FLAC, bien nommés et tagués.",
            Lang::En => "Rips your audio CDs to MP3 or FLAC, properly named and tagged.",
        }
    }

    /// Une copie est en cours : la fenêtre ne doit pas se fermer.
    pub fn busy(&self) -> bool {
        self.copying.as_ref().is_some_and(|c| c.task.is_some())
    }

    fn refresh_drives(&mut self, ctx: &egui::Context) {
        if self.listing.is_none() {
            self.listing = Some(Task::run(ctx, drive::list));
        }
    }

    fn read_disc(&mut self, ctx: &egui::Context, lang: Lang) {
        let path = self.drive.clone();
        self.read_error = None;
        self.reading = Some(Task::run(ctx, move || {
            drive::open(&path).and_then(|mut d| d.toc()).map_err(|e| read_error(lang, &e))
        }));
    }

    fn start_lookup(&mut self, ctx: &egui::Context) {
        let Some(toc) = &self.toc else { return };
        let (id, text, count) = (toc.disc_id(), toc.mb_toc(), toc.audio_tracks().len());
        self.matches.clear();
        self.lookup_error = None;
        self.lookup = Some(Task::run(ctx, move || musicbrainz::disc_lookup(&id, &text, count)));
    }

    /// Fiche choisie : pistes du bon disque, champs de l'album, pochette.
    fn apply(&mut self, ctx: &egui::Context, release: Release, disc: Option<u32>) {
        let Some(toc) = &self.toc else { return };
        let audio = toc.audio_tracks();
        let tracks = album_tracks(&release);
        let mut fields = album_fields(&release, &tracks);
        let disc = disc.unwrap_or_else(|| {
            // sans identifiant : le disque qui a autant de pistes que le CD
            let total = tracks.iter().map(|t| t.disc).max().unwrap_or(1);
            (1..=total).find(|&d| tracks.iter().filter(|t| t.disc == d).count() == audio.len()).unwrap_or(1)
        });
        let on_disc: Vec<_> = tracks.iter().filter(|t| t.disc == disc).collect();
        self.rows = audio
            .iter()
            .enumerate()
            .map(|(i, &a)| {
                let t = on_disc.get(i);
                Row {
                    audio: a,
                    include: true,
                    title: t.map(|t| t.title.clone()).unwrap_or_default(),
                    artist: t.map(|t| t.artist.clone()).filter(|x| *x != fields.album_artist).unwrap_or_default(),
                    isrc: t.map(|t| t.isrc.clone()).unwrap_or_default(),
                }
            })
            .collect();
        if fields.disc_total.is_empty() {
            fields.disc_total = "1".into();
        }
        self.fields = fields;
        self.disc = disc.to_string();
        self.cover = Cover::default();
        let copy = release.clone();
        self.default_cover = Some(Task::run(ctx, move || cover::default_for(&copy)));
        self.release = Some(release);
        self.stage = Stage::Review;
    }

    fn manual(&mut self) {
        let Some(toc) = &self.toc else { return };
        self.rows = toc
            .audio_tracks()
            .into_iter()
            .map(|a| Row { audio: a, include: true, title: String::new(), artist: String::new(), isrc: String::new() })
            .collect();
        self.fields = AlbumFields { disc_total: "1".into(), ..Default::default() };
        self.disc = "1".into();
        self.release = None;
        self.cover = Cover::default();
        self.stage = Stage::Review;
    }

    pub fn update(&mut self, ctx: &egui::Context, settings: &mut Settings) {
        if !self.listed {
            self.listed = true;
            self.refresh_drives(ctx);
        }
        if let Some(list) = take(&mut self.listing) {
            if !list.iter().any(|d| d.path == self.drive) {
                let remembered = settings.cd_drive.clone().filter(|p| list.iter().any(|d| &d.path == p));
                self.drive = remembered.or_else(|| list.first().map(|d| d.path.clone())).unwrap_or_default();
            }
            // essais : SILLON_CD_SIMULE=auto lit tout de suite le CD du lecteur simulé
            if std::env::var("SILLON_CD_SIMULE").is_ok_and(|v| v.contains("auto")) && self.stage == Stage::Drive {
                self.drive = drive::SIMULATED.into();
                self.drives = list;
                self.read_disc(ctx, Lang::system());
                return;
            }
            self.drives = list;
        }
        match take(&mut self.reading) {
            Some(Ok(toc)) => {
                if toc.audio_tracks().is_empty() {
                    self.read_error = Some("Ce disque ne contient aucune piste audio. / This disc has no audio track.".into());
                } else {
                    settings.cd_drive = Some(self.drive.clone());
                    settings.save();
                    self.toc = Some(toc);
                    self.searching = false;
                    self.stage = Stage::Album;
                    self.start_lookup(ctx);
                }
            }
            Some(Err(e)) => self.read_error = Some(e),
            None => {}
        }
        match take(&mut self.lookup) {
            Some(Ok(found)) => {
                // un seul résultat exact : il est pris directement
                let exact: Vec<&DiscMatch> = found.iter().filter(|m| m.exact).collect();
                if exact.len() == 1 && self.stage == Stage::Album {
                    let m = exact[0].clone();
                    self.matches = found;
                    self.apply(ctx, m.release, Some(m.disc));
                } else {
                    self.searching = found.is_empty();
                    self.matches = found;
                }
            }
            Some(Err(e)) => {
                self.lookup_error = Some(format!("{e:?}"));
                self.searching = true;
            }
            None => {}
        }
        if self.stage == Stage::Review && self.copying.is_none() && std::env::var("SILLON_CD_SIMULE").is_ok_and(|v| v.contains("copie")) {
            self.start_copy(ctx, settings);
        }
        if let Some(Some((bytes, source))) = take(&mut self.default_cover) {
            if self.cover.bytes.is_none() {
                self.cover.set(ctx, Some(bytes), &source);
            }
        }
        self.cover.poll(ctx);
        if let Some(Some(folder)) = take(&mut self.choosing_folder) {
            settings.folder = Some(folder.clone());
            settings.save();
            if std::mem::take(&mut self.copy_after_choice) {
                self.start_copy(ctx, settings);
            }
        }
        if let Some(result) = take(&mut self.ejecting) {
            self.eject_error = result.err();
        }
        if let Some(c) = &mut self.copying {
            if let Some(task) = &c.task {
                let (events, finished) = task.drain();
                for event in events {
                    match event {
                        Event::Reading(i, f) => c.states[i] = State::Reading(f),
                        Event::Read(i, bad, retried) => c.states[i] = State::Encoding { bad, retried },
                        Event::Written(i, Ok(replaced)) => {
                            let (bad, retried) = match c.states[i] {
                                State::Encoding { bad, retried } => (bad, retried),
                                _ => (0, 0),
                            };
                            c.states[i] = State::Done { bad, retried, replaced };
                        }
                        Event::Written(i, Err(e)) => c.states[i] = State::Failed(e),
                        Event::Failed(e) => c.error = Some(e),
                    }
                }
                if finished {
                    c.task = None;
                }
            }
        }
    }

    fn start_copy(&mut self, ctx: &egui::Context, settings: &mut Settings) {
        let Some(folder) = settings.folder.clone().filter(|f| f.is_dir()) else {
            self.copy_after_choice = true;
            self.choose_folder(ctx, settings);
            return;
        };
        let format = settings.cd_format.as_deref().and_then(Format::from_code).unwrap_or_default();
        let f = &self.fields;
        let disc: u32 = self.disc.trim().parse().unwrap_or(1).max(1);
        let disc_total: u32 = f.disc_total.trim().parse().unwrap_or(1).max(disc);
        let total = self.rows.len();
        let jobs: Vec<TrackJob> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.include)
            .map(|(i, r)| {
                let number = i as u32 + 1;
                let title = if r.title.trim().is_empty() { format!("Piste {number}") } else { r.title.trim().to_owned() };
                TrackJob {
                    audio: r.audio,
                    path: job::track_path(&folder, &f.album_artist, &f.album, disc, disc_total, number, &title, format),
                    values: TagValues {
                        title,
                        artist: if r.artist.trim().is_empty() { f.album_artist.clone() } else { r.artist.trim().to_owned() },
                        album_artist: f.album_artist.clone(),
                        album: f.album.clone(),
                        date: f.date.clone(),
                        genre: f.genre.clone(),
                        track: number.to_string(),
                        track_total: total.to_string(),
                        disc: disc.to_string(),
                        disc_total: disc_total.to_string(),
                        label: f.label.clone(),
                        catalog_number: f.catalog_number.clone(),
                        barcode: f.barcode.clone(),
                        isrc: r.isrc.clone(),
                        compilation: f.compilation.clone(),
                        mb_release_id: f.mb_release_id.clone(),
                    },
                }
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        let album_dir = jobs[0].path.parent().map(PathBuf::from).unwrap_or_else(|| folder.clone());
        let cover = self.cover.bytes.clone();
        let path = self.drive.clone();
        let work = jobs.clone();
        let dir = album_dir.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let task = Task::stream(ctx, move |send| {
            let mut drive = match drive::open(&path) {
                Ok(d) => d,
                Err(e) => {
                    send(Event::Failed(e.to_string()));
                    return;
                }
            };
            if let Some(bytes) = &cover {
                let _ = std::fs::create_dir_all(&dir).and_then(|()| job::save_cover(&dir, bytes));
            }
            // « Arrêter » interrompt la lecture ; les pistes déjà lues sont tout de même enregistrées
            job::run(drive.as_mut(), &work, format, cover, &|e| send(e) && !stop_flag.load(Ordering::Relaxed));
        });
        self.copying = Some(Copying {
            task: Some(task),
            states: vec![State::Waiting; jobs.len()],
            jobs,
            folder: album_dir,
            started: Instant::now(),
            error: None,
            stopped: false,
            stop,
        });
        self.stage = Stage::Copy;
    }

    fn choose_folder(&mut self, ctx: &egui::Context, settings: &Settings) {
        let start = settings.folder.clone().or_else(dirs::audio_dir);
        self.choosing_folder = Some(Task::run(ctx, move || {
            let mut dialog = rfd::FileDialog::new();
            if let Some(start) = start {
                dialog = dialog.set_directory(start);
            }
            dialog.pick_folder()
        }));
    }

    fn eject(&mut self, ctx: &egui::Context) {
        let path = self.drive.clone();
        self.eject_error = None;
        self.ejecting = Some(Task::run(ctx, move || drive::open(&path).and_then(|mut d| d.eject()).map_err(|e| e.to_string())));
    }

    pub fn show(&mut self, ui: &mut egui::Ui, lang: Lang, thumbs: &mut Thumbnails, settings: &mut Settings) {
        let p = theme::palette(ui);
        if matches!(self.stage, Stage::Album | Stage::Review) {
            ui.horizontal_wrapped(|ui| {
                if ui.button(lang.t("↺ Autre CD", "↺ Another CD")).clicked() {
                    self.reset();
                }
                if self.stage == Stage::Review && ui.button(lang.t("◉ Changer d’album", "◉ Change album")).clicked() {
                    self.stage = Stage::Album;
                }
            });
        }
        theme::panel(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match self.stage {
                Stage::Drive => self.drive_view(ui, lang),
                Stage::Album => self.album_view(ui, lang, thumbs),
                Stage::Review => self.review_view(ui, lang, thumbs, settings),
                Stage::Copy => self.copy_view(ui, lang),
            }
        });
    }

    fn reset(&mut self) {
        let drives = std::mem::take(&mut self.drives);
        let drive = std::mem::take(&mut self.drive);
        let ejecting = self.ejecting.take();
        *self = Self { drives, drive, ejecting, listed: true, ..Default::default() };
    }

    fn drive_view(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let p = theme::palette(ui);
        theme::title(
            ui,
            lang.t("Copier un CD", "Rip a CD"),
            lang.t("Mets un CD audio dans le lecteur. Sillon le reconnaît sur MusicBrainz puis copie chaque piste, bien nommée et taguée, avec la pochette.", "Put an audio CD in the drive. Sillon looks it up on MusicBrainz, then copies every track, properly named and tagged, with the cover."),
        );
        if self.drives.is_empty() {
            if self.listing.is_some() {
                theme::busy(ui, lang.t("Recherche des lecteurs…", "Looking for drives…"));
            } else {
                theme::note(ui, lang.t("Aucun lecteur de CD trouvé. Branche ton lecteur (USB ou interne) puis clique sur « Actualiser ».", "No CD drive found. Plug in your drive (USB or internal), then click “Refresh”."));
            }
        }
        ui.horizontal_wrapped(|ui| {
            if !self.drives.is_empty() {
                theme::muted(ui, lang.t("Lecteur :", "Drive:"));
                let current = self.drives.iter().find(|d| d.path == self.drive).map(|d| d.name.clone()).unwrap_or_default();
                egui::ComboBox::from_id_salt("lecteur").selected_text(current).width(320.0).show_ui(ui, |ui| {
                    for d in &self.drives {
                        ui.selectable_value(&mut self.drive, d.path.clone(), &d.name);
                    }
                });
            }
            if ui.add_enabled(self.listing.is_none(), egui::Button::new(lang.t("⟳ Actualiser", "⟳ Refresh"))).clicked() {
                self.refresh_drives(ui.ctx());
            }
        });
        ui.add_space(6.0);
        let ready = !self.drive.is_empty() && self.reading.is_none();
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(ready, theme::big(p, lang.t("💿 Lire le CD", "💿 Read the CD"))).clicked() {
                self.read_disc(ui.ctx(), lang);
            }
            if !self.drive.is_empty() && ui.add_enabled(self.ejecting.is_none(), egui::Button::new(lang.t("⏏ Éjecter", "⏏ Eject"))).clicked() {
                self.eject(ui.ctx());
            }
        });
        if self.reading.is_some() {
            theme::busy(ui, lang.t("Lecture de la table des matières…", "Reading the table of contents…"));
        }
        if let Some(e) = &self.read_error {
            ui.colored_label(p.error, e);
        }
        if let Some(e) = &self.eject_error {
            ui.colored_label(p.error, format!("{} ({e})", lang.t("Éjection impossible", "Could not eject")));
        }
    }

    fn disc_summary(&self, ui: &mut egui::Ui, lang: Lang) {
        let Some(toc) = &self.toc else { return };
        let n = toc.audio_tracks().len();
        theme::muted(ui, format!("💿 {n} {} · {} · {} {}", lang.t("pistes", "tracks"), time(toc.seconds(), 0), lang.t("identifiant", "disc ID"), toc.disc_id()));
    }

    fn album_view(&mut self, ui: &mut egui::Ui, lang: Lang, thumbs: &mut Thumbnails) {
        let p = theme::palette(ui);
        theme::title(ui, lang.t("Quel album ?", "Which album?"), "");
        self.disc_summary(ui, lang);
        if self.lookup.is_some() {
            theme::busy(ui, lang.t("Recherche du CD sur MusicBrainz…", "Looking up the CD on MusicBrainz…"));
            return;
        }
        if let Some(e) = &self.lookup_error {
            ui.colored_label(p.error, format!("{} ({e})", lang.t("MusicBrainz ne répond pas : cherche l’album ou remplis à la main.", "MusicBrainz is not answering: search for the album or fill it in by hand.")));
        }
        let mut chosen = None;
        if !self.matches.is_empty() {
            theme::muted(ui, lang.t("Ces éditions correspondent à ton CD. Choisis la bonne (pays, année, label) :", "These releases match your CD. Pick the right one (country, year, label):"));
        }
        for (i, m) in self.matches.iter().enumerate() {
            let response = ui
                .push_id(("edition", i), |ui| {
                    theme::card(p)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                thumbs.show(ui, &m.hit.thumb, 58.0, egui::Sense::hover());
                                ui.vertical(|ui| {
                                    ui.add(egui::Label::new(RichText::new(&m.hit.title).strong()).truncate());
                                    theme::muted(ui, m.hit.details.clone());
                                    let mut line = m.hit.label.clone();
                                    if m.disc_total > 1 {
                                        if !line.is_empty() {
                                            line += " · ";
                                        }
                                        line += &format!("{} {} / {}", lang.t("disque", "disc"), m.disc, m.disc_total);
                                    }
                                    ui.horizontal(|ui| {
                                        if m.exact {
                                            ui.label(RichText::new(lang.t("✓ ce CD exact", "✓ this exact CD")).small().color(p.ok));
                                        } else {
                                            ui.label(RichText::new(lang.t("≈ durées proches", "≈ similar lengths")).small().color(p.warn));
                                        }
                                        theme::muted(ui, line);
                                    });
                                });
                            });
                        })
                        .response
                })
                .inner;
            let click = ui.interact(response.rect, ui.scope_id().with(("edition-clic", i)), egui::Sense::click());
            if click.hovered() {
                ui.painter().rect_stroke(response.rect, 10, egui::Stroke::new(1.5, p.accent), egui::StrokeKind::Inside);
            }
            if click.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                chosen = Some((m.release.clone(), m.disc));
            }
        }
        if let Some((release, disc)) = chosen {
            self.apply(ui.ctx(), release, Some(disc));
            return;
        }
        let has_exact = self.matches.iter().any(|m| m.exact);
        if self.matches.is_empty() && self.lookup_error.is_none() {
            theme::note(ui, lang.t("Ce CD n’est pas encore dans MusicBrainz. Cherche l’album par son nom, ou remplis à la main.", "This CD is not in MusicBrainz yet. Search the album by name, or fill it in by hand."));
        }
        ui.horizontal_wrapped(|ui| {
            if !self.searching && ui.link(lang.t("Ce n’est aucun de ceux-là : chercher l’album", "None of these: search for the album")).clicked() {
                self.searching = true;
            }
            if !has_exact {
                if let Some(toc) = &self.toc {
                    ui.hyperlink_to(lang.t("Ajouter ce CD à MusicBrainz ↗", "Add this CD to MusicBrainz ↗"), toc.submit_url());
                }
            }
        });
        if self.searching {
            ui.add_space(6.0);
            let count = self.rows_count();
            let mut manual = false;
            let found = self.search.show(ui, lang, thumbs, false, Some(count), |ui| {
                if ui.link(lang.t("✎ Remplir à la main", "✎ Fill in by hand")).clicked() {
                    manual = true;
                }
            });
            if let Some(release) = found {
                self.apply(ui.ctx(), release, None);
            } else if manual {
                self.manual();
            }
        } else if ui.link(lang.t("✎ Remplir à la main", "✎ Fill in by hand")).clicked() {
            self.manual();
        }
    }

    fn rows_count(&self) -> usize {
        self.toc.as_ref().map_or(0, |t| t.audio_tracks().len())
    }

    fn review_view(&mut self, ui: &mut egui::Ui, lang: Lang, thumbs: &mut Thumbnails, settings: &mut Settings) {
        let p = theme::palette(ui);
        theme::title(ui, lang.t("Vérifie avant de copier", "Check before ripping"), lang.t("Tout se modifie : les noms des fichiers et les tags suivent.", "Everything is editable: file names and tags follow."));
        ui.horizontal_wrapped(|ui| {
            self.disc_summary(ui, lang);
            if let Some(release) = &self.release {
                if !release.uri.is_empty() {
                    ui.hyperlink_to(if release.from_musicbrainz { "Données : MusicBrainz ↗" } else { "Données : Discogs ↗" }, &release.uri);
                }
            }
        });
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(170.0);
                self.cover.preview(ui, lang, lang.t("Pas de pochette", "No cover"));
            });
            ui.vertical(|ui| {
                let f = &mut self.fields;
                let half = ((ui.available_width() - 12.0) / 2.0).clamp(120.0, 300.0);
                egui::Grid::new("cd-album").num_columns(2).min_col_width(half).spacing([12.0, 4.0]).show(ui, |ui| {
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
                    pair(ui, (lang.t("Disque n°", "Disc no."), &mut self.disc), (lang.t("Nombre de disques", "Number of discs"), &mut f.disc_total));
                });
                let mut compilation = f.compilation == "1";
                if ui.checkbox(&mut compilation, lang.t("Compilation (plusieurs artistes)", "Compilation (various artists)")).changed() {
                    f.compilation = if compilation { "1".into() } else { String::new() };
                }
            });
        });
        let options = cover::options(self.release.as_ref(), None);
        self.cover.picker(ui, lang, thumbs, &options, lang.t("Sans pochette", "No cover"));

        ui.add_space(8.0);
        ui.strong(lang.t("Pistes", "Tracks"));
        theme::muted(ui, lang.t("Décoche une piste pour ne pas la copier. L’artiste n’est à remplir que s’il diffère de celui de l’album.", "Untick a track to skip it. Only fill in the artist if it differs from the album artist."));
        // case, numéro, titre, artiste, durée
        let wide = (ui.available_width() - 150.0).max(240.0);
        for (i, row) in self.rows.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.checkbox(&mut row.include, "");
                ui.add_sized([24.0, 20.0], egui::Label::new(format!("{:02}", i + 1)));
                ui.add_enabled(
                    row.include,
                    egui::TextEdit::singleline(&mut row.title).hint_text(format!("Piste {}", i + 1)).desired_width(wide * 0.6),
                );
                ui.add_enabled(
                    row.include,
                    egui::TextEdit::singleline(&mut row.artist).hint_text(lang.t("artiste", "artist")).desired_width(wide * 0.4 - 16.0),
                );
                theme::muted(ui, time(row.audio.seconds(), 0));
            });
        }

        ui.add_space(10.0);
        ui.strong("Format");
        let mut format = settings.cd_format.as_deref().and_then(Format::from_code).unwrap_or_default();
        let before = format;
        ui.horizontal_wrapped(|ui| {
            for (f, text) in [
                (Format::Mp3_320, "MP3 320 kb/s"),
                (Format::Mp3V0, lang.t("MP3 VBR V0 (variable)", "MP3 VBR V0 (variable)")),
                (Format::Flac, lang.t("FLAC (sans perte)", "FLAC (lossless)")),
            ] {
                ui.radio_value(&mut format, f, text);
            }
        });
        theme::muted(ui, match format {
            Format::Mp3_320 => lang.t("Lu partout (voiture, téléphone, vieux lecteurs). ~2,4 Mo par minute.", "Plays everywhere (car, phone, old players). ~2.4 MB per minute."),
            Format::Mp3V0 => lang.t("Même qualité à l’oreille que 320, fichiers un peu plus petits. ~1,8 Mo par minute.", "Same audible quality as 320, slightly smaller files. ~1.8 MB per minute."),
            Format::Flac => lang.t("Copie exacte du CD, rien n’est perdu. ~5 Mo par minute.", "Exact copy of the CD, nothing lost. ~5 MB per minute."),
        });
        if format != before {
            settings.cd_format = Some(format.code().into());
            settings.save();
        }

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            theme::muted(ui, lang.t("Dossier de musique :", "Music folder:"));
            ui.monospace(settings.folder.as_ref().map(|f| f.display().to_string()).unwrap_or_else(|| lang.t("aucun pour l’instant", "none yet").into()));
            if ui.add_enabled(self.choosing_folder.is_none(), egui::Button::new(lang.t("Choisir…", "Choose…"))).clicked() {
                self.copy_after_choice = false;
                self.choose_folder(ui.ctx(), settings);
            }
        });
        let info = AlbumInfo { artist: self.fields.album_artist.clone(), album: self.fields.album.clone(), ..Default::default() };
        theme::muted(ui, format!("{} {}/01 - …{}", lang.t("Rangement :", "Layout:"), album_folder(&info), format!(".{}", format.extension())));
        let count = self.rows.iter().filter(|r| r.include).count();
        let text = format!("💿 {} ({count} {})", lang.t("Copier le CD", "Rip the CD"), lang.t("pistes", "tracks"));
        if ui.add_enabled(count > 0 && self.choosing_folder.is_none(), theme::big(p, &text)).clicked() {
            self.start_copy(ui.ctx(), settings);
        }
        theme::muted(ui, lang.t("Les fichiers du même nom sont remplacés.", "Files with the same name are replaced."));
    }

    fn copy_view(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let p = theme::palette(ui);
        let Some(c) = &mut self.copying else { return };
        let running = c.task.is_some();
        let n = c.jobs.len();
        let done = c.states.iter().filter(|s| matches!(s, State::Done { .. } | State::Failed(_))).count();
        let read: f32 = c
            .states
            .iter()
            .zip(&c.jobs)
            .map(|(s, j)| {
                let part = match s {
                    State::Waiting => 0.0,
                    State::Reading(f) => *f,
                    _ => 1.0,
                };
                part * j.audio.sectors() as f32
            })
            .sum();
        let sectors: f32 = c.jobs.iter().map(|j| j.audio.sectors() as f32).sum();
        let title = if running { lang.t("Copie en cours…", "Ripping…") } else if c.stopped { lang.t("Copie arrêtée", "Ripping stopped") } else { lang.t("Copie terminée", "Ripping finished") };
        theme::title(ui, title, &c.folder.display().to_string());
        let fraction = if sectors > 0.0 { read / sectors } else { 0.0 };
        let elapsed = c.started.elapsed().as_secs_f32();
        let speed = if elapsed > 1.0 { read / 75.0 / elapsed } else { 0.0 };
        let mut text = format!("{done}/{n} {}", lang.t("pistes", "tracks"));
        if running && speed > 0.0 {
            text += &format!(" · {speed:.1}×");
            if fraction > 0.02 {
                let left = elapsed / fraction * (1.0 - fraction);
                text += &format!(" · {} {}", lang.t("reste environ", "about"), time(left as f64, 0));
                if lang == Lang::En {
                    text += " left";
                }
            }
        }
        ui.add(egui::ProgressBar::new(fraction).text(text));
        if let Some(e) = &c.error {
            ui.colored_label(p.error, format!("{} ({e})", lang.t("Le lecteur a refusé la lecture", "The drive refused to read")));
        }
        let title_width = (ui.available_width() * 0.5).max(200.0);
        for (j, s) in c.jobs.iter().zip(&c.states) {
            ui.horizontal(|ui| {
                ui.add_sized([24.0, 20.0], egui::Label::new(format!("{:02}", j.values.track.parse::<u32>().unwrap_or(0))));
                ui.allocate_ui_with_layout(egui::vec2(title_width, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_width(title_width);
                    ui.add(egui::Label::new(&j.values.title).truncate());
                });
                match s {
                    State::Waiting => theme::muted(ui, if running { lang.t("en attente", "waiting") } else { lang.t("non copiée", "not ripped") }),
                    State::Reading(f) => {
                        ui.add(egui::ProgressBar::new(*f).desired_width(160.0).show_percentage());
                    }
                    State::Encoding { .. } => theme::busy(ui, lang.t("encodage…", "encoding…")),
                    State::Done { bad, retried, replaced } => {
                        ui.horizontal(|ui| {
                            if *bad > 0 {
                                ui.colored_label(p.warn, format!("⚠ {bad} {}", lang.t("secteurs illisibles (rayure : un petit silence)", "unreadable sectors (scratch: a short silence)")));
                            } else {
                                ui.colored_label(p.ok, "✓");
                                if *retried > 0 {
                                    theme::muted(ui, lang.t("relue (petite rayure)", "re-read (small scratch)"));
                                }
                            }
                            if *replaced {
                                theme::muted(ui, lang.t("remplacée", "replaced"));
                            }
                        });
                    }
                    State::Failed(e) => {
                        ui.colored_label(p.error, format!("✗ {e}"));
                    }
                }
            });
        }
        ui.add_space(8.0);
        let mut again = false;
        ui.horizontal_wrapped(|ui| {
            if running {
                if ui.add_enabled(!c.stopped, egui::Button::new(lang.t("■ Arrêter", "■ Stop"))).clicked() {
                    c.stop.store(true, Ordering::Relaxed);
                    c.stopped = true;
                }
                if c.stopped {
                    theme::busy(ui, lang.t("Arrêt : enregistrement des pistes déjà lues…", "Stopping: saving the tracks already read…"));
                }
            } else {
                if ui.button(lang.t("Ouvrir le dossier", "Open folder")).clicked() {
                    super::open_folder(&c.folder);
                }
                again = ui.add(theme::primary(p, lang.t("⏏ Éjecter et copier un autre CD", "⏏ Eject and rip another CD"))).clicked();
            }
        });
        if again {
            self.eject(ui.ctx());
            self.reset();
        }
    }
}
