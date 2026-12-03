//! Découpe d'un vinyle, en cinq étapes : Fichier → Album → Face → Coupes → Export.

use super::coverpick::Cover;
use super::editor::{self, time, Editor};
use super::i18n::Lang;
use super::images::Thumbnails;
use super::search::Search;
use super::settings::Settings;
use super::task::{take, Task};
use super::theme;
use eframe::egui::{self, RichText};
use sillon::audio::{self, Player, ANALYSIS_RATE};
use sillon::detect::{self, compute_envelope, DetectExtra, DetectSettings, Envelope, TrackAnchor};
use sillon::discogs::{self, join_artists, Release};
use sillon::export::{self, AlbumInfo, ExportPart};
use sillon::fingerprint::{chroma, Chroma, CHROMA_HOP};
use sillon::mp3::{index_mp3, Mp3Index};
use sillon::reference::{self, Anchor, RefAlbum};
use sillon::tags::files;
use sillon::tracklist::{build_sides, disc_count, fill_durations, shift_boundary, Side};
use sillon::{cover, http};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    OneSide,
    /// disque entier dans un seul fichier
    OneFile,
    /// disque entier, un fichier par face
    TwoFiles,
}

struct Analysis {
    pcm: Vec<f32>,
    envelope: Envelope,
    chroma: Chroma,
}

enum Loading {
    Indexed(Arc<Mp3Index>),
    Analysed(Arc<Analysis>),
    Failed,
}

struct Recording {
    name: String,
    index: Option<Arc<Mp3Index>>,
    analysis: Option<Arc<Analysis>>,
    failed: bool,
    task: Option<Task<Loading>>,
}

impl Recording {
    fn load(ctx: &egui::Context, path: PathBuf) -> Self {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let task = Task::stream(ctx, move |send| {
            let Some(index) = std::fs::read(&path).ok().and_then(|b| index_mp3(b).ok()).map(Arc::new) else {
                send(Loading::Failed);
                return;
            };
            if !send(Loading::Indexed(index.clone())) {
                return;
            }
            match audio::decode_for_analysis(&index) {
                Ok(pcm) => {
                    let (envelope, fingerprint) =
                        rayon::join(|| compute_envelope(&pcm, ANALYSIS_RATE), || chroma(&pcm, ANALYSIS_RATE));
                    send(Loading::Analysed(Arc::new(Analysis { pcm, envelope, chroma: fingerprint })));
                }
                Err(_) => {
                    send(Loading::Failed);
                }
            }
        });
        Self { name, index: None, analysis: None, failed: false, task: Some(task) }
    }

    fn poll(&mut self) {
        let Some(task) = &self.task else { return };
        let (messages, finished) = task.drain();
        for message in messages {
            match message {
                Loading::Indexed(index) => self.index = Some(index),
                Loading::Analysed(analysis) => self.analysis = Some(analysis),
                Loading::Failed => self.failed = true,
            }
        }
        if finished {
            self.task = None;
        }
    }

    fn duration(&self) -> Option<f64> {
        self.index.as_ref().map(|i| i.duration)
    }
}

/// Morceau d'un fichier correspondant à une face (temps relatifs au début de la face).
struct Slice {
    envelope: Envelope,
    pcm: Vec<f32>,
    chroma: Chroma,
    offset: f64,
    duration: f64,
}

fn slice(analysis: &Analysis, file_duration: f64, from: f64, to: f64) -> Slice {
    let from = ((from / CHROMA_HOP).round() * CHROMA_HOP).max(0.0);
    let to = to.min(file_duration);
    let range = |a: f64, b: f64, len: usize| {
        let b = (b.round().max(0.0) as usize).min(len);
        (a.round().max(0.0) as usize).min(b)..b
    };
    let env = &analysis.envelope;
    let rate = f64::from(ANALYSIS_RATE);
    let frames = range(from / CHROMA_HOP, to / CHROMA_HOP, analysis.chroma.frames());
    Slice {
        envelope: Envelope { db: env.db[range(from / env.hop, to / env.hop, env.db.len())].to_vec(), hop: env.hop },
        pcm: analysis.pcm[range(from * rate, to * rate, analysis.pcm.len())].to_vec(),
        chroma: Chroma {
            data: analysis.chroma.data[frames.clone()].to_vec(),
            energy: analysis.chroma.energy[frames].to_vec(),
        },
        offset: from,
        duration: to - from,
    }
}

enum Compare {
    Album(Arc<RefAlbum>),
    /// durées corrigées et nombre d'extraits à comparer
    Durations(Vec<Option<f64>>, usize),
    Progress(usize),
    Done(Vec<Option<Anchor>>, Option<Vec<u8>>),
    NotFound,
}

#[derive(PartialEq)]
enum RefStatus {
    Idle,
    Searching,
    Done,
    NotFound,
}

struct Part {
    side: Side,
    recording: usize,
    from: f64,
    to: f64,
    slice: Option<Arc<Slice>>,
    start: f64,
    end: f64,
    cuts: Vec<detect::Cut>,
    candidates: Vec<f64>,
    auto: Vec<f64>,
    /// résultat brut de la détection, pour l'expliquer
    report: Option<detect::Detection>,
    anchors: Vec<Option<Anchor>>,
    detected: bool,
    edited: bool,
    pending_anchors: bool,
    selected: usize,
    reference: RefStatus,
    progress: (usize, usize),
    comparing: Option<Task<Compare>>,
    durations: Option<Task<Option<Side>>>,
    note: Option<bool>, // Some(true) : durées trouvées ailleurs ; Some(false) : aucune
    /// change à chaque nouveau découpage : l'éditeur recalcule sa forme d'onde
    key: usize,
}

impl Part {
    /// (début, fin) de chaque piste, relatifs au début de la face
    fn segments(&self) -> Vec<(f64, f64)> {
        if !self.detected {
            return Vec::new();
        }
        let n = self.side.tracks.len();
        (0..n)
            .map(|k| {
                let start = if k == 0 { self.start } else { self.cuts.get(k - 1).map_or(self.end, |c| c.time) };
                let end = if k + 1 == n { self.end } else { self.cuts.get(k).map_or(self.end, |c| c.time) };
                (start, end)
            })
            .collect()
    }

    fn points(&self) -> (Vec<f64>, Vec<bool>) {
        let mut points = vec![self.start];
        let mut confident = vec![true];
        for c in &self.cuts {
            points.push(c.time);
            confident.push(c.confident);
        }
        points.push(self.end);
        confident.push(true);
        (points, confident)
    }

    fn move_point(&mut self, i: usize, t: f64) {
        if i == 0 {
            self.start = t;
        } else if i == self.cuts.len() + 1 {
            self.end = t;
        } else if let Some(cut) = self.cuts.get_mut(i - 1) {
            *cut = detect::Cut { time: t, confident: true };
        }
        self.edited = true;
    }
}

enum Export {
    Progress(usize, usize),
    Done { count: usize, replaced: usize, place: PathBuf },
    Failed(String),
}

enum Destination {
    Folder(PathBuf),
    Zip(PathBuf),
}

pub struct Cut {
    step: usize,
    mode: Mode,
    recordings: Vec<Recording>,
    file_error: Option<String>,
    picking: Option<Task<Vec<PathBuf>>>,
    search: Search,
    release: Option<Release>,
    sides: Vec<Side>,
    album: AlbumInfo,
    cover: Cover,
    default_cover: Option<Task<Option<(Vec<u8>, String)>>>,
    parts: Vec<Part>,
    active: usize,
    split: Option<f64>,
    split_input: String,
    settings: DetectSettings,
    /// album Apple Music, cherché une seule fois pour toutes les faces
    apple_cache: Arc<Mutex<Option<Option<Arc<RefAlbum>>>>>,
    apple: Option<Arc<RefAlbum>>,
    choosing_folder: Option<Task<Option<PathBuf>>>,
    /// enregistrer dans le dossier dès qu'il est choisi
    save_after_choice: bool,
    choosing_zip: Option<Task<Option<PathBuf>>>,
    exporting: Option<Task<Export>>,
    export_progress: (usize, usize),
    export_result: Option<Result<(usize, usize, PathBuf, bool), String>>,
    player: Player,
    audio_error: Option<String>,
    editor: Editor,
    next_key: usize,
}

impl Default for Cut {
    fn default() -> Self {
        Self {
            step: 1,
            mode: Mode::OneSide,
            recordings: Vec::new(),
            file_error: None,
            picking: None,
            search: Search::default(),
            release: None,
            sides: Vec::new(),
            album: AlbumInfo::default(),
            cover: Cover::default(),
            default_cover: None,
            parts: Vec::new(),
            active: 0,
            split: None,
            split_input: String::new(),
            settings: DetectSettings::default(),
            apple_cache: Arc::default(),
            apple: None,
            choosing_folder: None,
            save_after_choice: false,
            choosing_zip: None,
            exporting: None,
            export_progress: (0, 0),
            export_result: None,
            player: Player::default(),
            audio_error: None,
            editor: Editor::default(),
            next_key: 1,
        }
    }
}

fn query_from_name(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |s| s.0).replace(['_', '.'], " ");
    let mut words: Vec<&str> = stem.split_whitespace().collect();
    // « face A », « disque 2 »… ne font pas partie du nom de l'album
    let mut i = 0;
    while i + 1 < words.len() {
        let (a, b) = (words[i].to_lowercase(), words[i + 1]);
        let side = ["face", "side", "cote", "côté"].contains(&a.as_str()) && b.len() == 1;
        let disc = ["disc", "disque", "cd", "lp"].contains(&a.as_str()) && b.len() == 1;
        if side || disc {
            words.drain(i..i + 2);
        } else {
            i += 1;
        }
    }
    words.join(" ").trim_end_matches(['-', ' ']).to_owned()
}

fn durations_from_other_pressings(mut side: Side, master: u64, release_id: u64) -> Option<Side> {
    for id in discogs::vinyl_versions(master, 12).ok()? {
        if id == release_id {
            continue;
        }
        let other = discogs::release(id).ok()?;
        if fill_durations(&mut side, &build_sides(&other)) {
            return Some(side);
        }
    }
    None
}

/// Compare la face avec les extraits Apple Music.
#[allow(clippy::too_many_arguments)]
fn compare(
    send: &super::task::Send<Compare>,
    cache: &Mutex<Option<Option<Arc<RefAlbum>>>>,
    mut side: Side,
    slice: &Slice,
    artist: &str,
    album: &str,
    total_tracks: usize,
    need_cover: bool,
) {
    let apple = {
        let mut cached = cache.lock().unwrap_or_else(|e| e.into_inner());
        match &*cached {
            Some(found) => found.clone(),
            None => match reference::find_apple_album(artist, album, total_tracks) {
                Ok(found) => {
                    let found = found.map(Arc::new);
                    *cached = Some(found.clone());
                    found
                }
                Err(_) => None,
            },
        }
    };
    let Some(apple) = apple else {
        send(Compare::NotFound);
        return;
    };
    if !send(Compare::Album(apple.clone())) {
        return;
    }
    let matches = reference::match_tracks(&side.tracks, &apple.tracks);
    // durées Apple, à la milliseconde, quand elles concordent à 4 s près avec la fiche
    for (track, found) in side.tracks.iter_mut().zip(&matches) {
        if let Some(r) = found.as_ref().filter(|r| r.duration > 0.0) {
            if track.duration.is_none_or(|d| (r.duration - d).abs() <= 4.0) {
                track.duration = Some(r.duration);
            }
        }
    }
    let todo: Vec<(usize, String)> =
        matches.iter().enumerate().filter_map(|(i, m)| m.as_ref()?.preview_url.clone().map(|u| (i, u))).collect();
    send(Compare::Durations(side.tracks.iter().map(|t| t.duration).collect(), todo.len()));
    let mut anchors: Vec<Option<Anchor>> = vec![None; side.tracks.len()];
    let mut done = 0;
    // quatre extraits téléchargés et comparés à la fois
    for group in todo.chunks(4) {
        let found: Vec<(usize, Option<Anchor>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = group
                .iter()
                .map(|(i, url)| {
                    scope.spawn(move || {
                        let preview = http::bytes(url).ok().and_then(|b| audio::decode(b, "m4a").ok());
                        let anchor = preview.and_then(|pcm| {
                            let mono = audio::resample(&pcm.mono(), pcm.rate, ANALYSIS_RATE);
                            reference::anchor(&slice.chroma, &mono, ANALYSIS_RATE)
                        });
                        (*i, anchor)
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (i, anchor) in found {
            anchors[i] = anchor;
            done += 1;
        }
        if !send(Compare::Progress(done)) {
            return;
        }
    }
    let artwork = apple.artwork.clone().filter(|_| need_cover).and_then(|u| cover::fetch(&[u]));
    send(Compare::Done(reference::consistent(&anchors), artwork));
}

/// Écrit un fichier exporté dans le dossier de musique ; vrai s'il en a remplacé un.
fn write_into(folder: &Path, relative: &str, data: &[u8]) -> std::io::Result<bool> {
    let mut target = folder.to_path_buf();
    // les noms sont nettoyés par l'export : jamais de « .. » ni de chemin absolu
    for part in relative.split('/').filter(|p| !p.is_empty() && *p != "." && *p != "..") {
        target.push(part);
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if files::create_new(&target, data)? {
        Ok(false)
    } else {
        files::replace_file(&target, data).map(|()| true)
    }
}

impl Cut {
    pub fn tagline(lang: Lang) -> &'static str {
        match lang {
            Lang::Fr => "Découpe une face de vinyle en pistes nommées, automatiquement.",
            Lang::En => "Splits a vinyl side into named tracks, automatically.",
        }
    }

    pub fn stop_audio(&mut self) {
        self.player.stop();
    }

    fn files_needed(&self) -> usize {
        if self.mode == Mode::TwoFiles {
            2
        } else {
            1
        }
    }

    fn files_ok(&self) -> bool {
        self.recordings.len() == self.files_needed()
    }

    fn all_detected(&self) -> bool {
        !self.parts.is_empty() && self.parts.iter().all(|p| p.detected)
    }

    /// Étape la plus lointaine accessible.
    fn reachable(&self) -> usize {
        if !self.files_ok() {
            1
        } else if self.release.is_none() {
            2
        } else if self.parts.is_empty() {
            3
        } else if !self.all_detected() {
            4
        } else {
            5
        }
    }

    fn reset_parts(&mut self) {
        self.player.stop();
        self.parts.clear();
        self.active = 0;
        self.split = None;
        self.export_result = None;
        self.exporting = None;
    }

    pub fn add_files(&mut self, ctx: &egui::Context, mut paths: Vec<PathBuf>) {
        self.file_error = None;
        paths.sort_by(|a, b| files::natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
        paths.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp3")));
        if paths.is_empty() {
            self.file_error = Some("mp3".into());
            return;
        }
        let needed = self.files_needed();
        let new: Vec<Recording> = paths.into_iter().take(needed).map(|p| Recording::load(ctx, p)).collect();
        if self.search.query.is_empty() && self.release.is_none() {
            self.search.query = query_from_name(&new[0].name);
        }
        if self.mode == Mode::TwoFiles {
            self.recordings.extend(new);
            let excess = self.recordings.len().saturating_sub(2);
            self.recordings.drain(..excess);
        } else {
            self.recordings = new;
        }
        self.reset_parts();
        if self.files_ok() {
            self.step = if self.release.is_some() { 3 } else { 2 };
        }
    }

    pub fn accepts_drop(&self) -> bool {
        self.step == 1
    }

    fn select_release(&mut self, ctx: &egui::Context, release: Release) {
        self.sides = build_sides(&release);
        self.reset_parts();
        self.apple_cache = Arc::default();
        self.apple = None;
        self.album = AlbumInfo {
            artist: join_artists(&release.artists),
            album: release.title.clone(),
            year: release.year.filter(|&y| y > 0).map(|y| y.to_string()).unwrap_or_default(),
            genre: release.styles.first().or(release.genres.first()).cloned().unwrap_or_default(),
            discs: disc_count(&self.sides),
        };
        self.cover = Cover::default();
        let copy = release.clone();
        self.default_cover = Some(Task::run(ctx, move || cover::default_for(&copy)));
        self.release = Some(release);
        self.step = 3;
    }

    fn setup_parts(&mut self, ctx: &egui::Context, chosen: Vec<Side>) {
        self.reset_parts();
        let Some(release) = &self.release else { return };
        let (master, id) = (release.master_id, release.id);
        for (i, side) in chosen.into_iter().enumerate() {
            let recording = if self.mode == Mode::TwoFiles { i } else { 0 };
            let Some(r) = self.recordings.get(recording) else { break };
            let missing = !side.known();
            let durations = master.filter(|_| missing).map(|m| {
                let copy = side.clone();
                Task::run(ctx, move || durations_from_other_pressings(copy, m, id))
            });
            let tracks = side.tracks.len();
            self.parts.push(Part {
                side,
                recording,
                from: 0.0,
                to: r.duration().unwrap_or(f64::MAX),
                slice: None,
                start: 0.0,
                end: 0.0,
                cuts: Vec::new(),
                candidates: Vec::new(),
                auto: Vec::new(),
                report: None,
                anchors: vec![None; tracks],
                detected: false,
                edited: false,
                pending_anchors: false,
                selected: 1,
                reference: RefStatus::Idle,
                progress: (0, 0),
                comparing: None,
                note: (missing && master.is_none()).then_some(false),
                durations,
                key: 0,
            });
        }
        self.step = 4;
    }

    fn apply_split(&mut self, at: f64) {
        let duration = self.recordings.first().and_then(Recording::duration).unwrap_or(0.0);
        let at = at.min(duration - 10.0).max(10.0);
        self.split = Some(at);
        self.split_input = time(at, 0);
        if self.parts.len() < 2 {
            return;
        }
        self.player.stop();
        self.parts[0].to = at;
        self.parts[1].from = at;
        for part in self.parts.iter_mut().take(2) {
            part.slice = None;
            part.detected = false;
            part.edited = false;
            part.anchors.iter_mut().for_each(|a| *a = None);
            part.comparing = None;
            part.reference = RefStatus::Idle;
        }
    }

    fn run_detection(settings: &DetectSettings, part: &mut Part) {
        let Some(slice) = part.slice.clone() else { return };
        let durations: Vec<Option<f64>> = part.side.tracks.iter().map(|t| t.duration).collect();
        let anchors: Vec<Option<TrackAnchor>> =
            part.anchors.iter().map(|a| a.map(|a| TrackAnchor { time: a.time, length: a.length })).collect();
        let extra = DetectExtra {
            pcm: Some((&slice.pcm, ANALYSIS_RATE)),
            chroma: Some(&slice.chroma),
            speed: reference::turntable_speed(&part.anchors),
        };
        let d = detect::detect(&slice.envelope, &durations, settings, &anchors, &extra);
        part.edited = false;
        part.pending_anchors = false;
        part.start = d.bounds.start;
        part.end = d.bounds.end;
        part.auto = std::iter::once(d.bounds.start)
            .chain(d.cuts.iter().map(|c| c.time))
            .chain(std::iter::once(d.bounds.end))
            .collect();
        // on se place sur la première coupe à vérifier (sinon la première entre deux pistes)
        part.selected = d.cuts.iter().position(|c| !c.confident).map_or(1.min(d.cuts.len() + 1), |i| i + 1);
        part.cuts = d.cuts.clone();
        part.candidates = d.candidates.clone();
        part.report = Some(d);
        part.detected = true;
    }

    /// Avance tout ce qui se fait en arrière-plan.
    pub fn update(&mut self, ctx: &egui::Context, settings: &mut Settings) {
        for r in &mut self.recordings {
            r.poll();
            // durée connue après l'indexation
        }
        if let Some(found) = take(&mut self.picking) {
            if !found.is_empty() {
                self.add_files(ctx, found);
            }
        }
        if let Some(Some((bytes, source))) = take(&mut self.default_cover) {
            if self.cover.bytes.is_none() {
                self.cover.set(ctx, Some(bytes), &source);
            }
        }
        self.cover.poll(ctx);

        // un fichier, deux faces : où le disque a été retourné
        if self.mode == Mode::OneFile && self.parts.len() >= 2 && self.split.is_none() {
            if let Some(analysis) = self.recordings.first().and_then(|r| r.analysis.clone()) {
                let lengths: Vec<f64> = self.parts.iter().map(|p| p.side.length()).collect();
                let known = self.parts.iter().all(|p| p.side.known());
                let ratio = (known && lengths[0] + lengths[1] > 0.0).then(|| lengths[0] / (lengths[0] + lengths[1]));
                self.apply_split(detect::find_side_split(&analysis.envelope, &self.settings, ratio));
            }
        }

        let total_tracks: usize = self.parts.iter().map(|p| p.side.tracks.len()).sum();
        let waiting_split = self.mode == Mode::OneFile && self.parts.len() >= 2 && self.split.is_none();
        let mut apple_artwork = None;
        for part in &mut self.parts {
            let recording = &self.recordings[part.recording];
            if part.slice.is_none() && !waiting_split {
                if let (Some(analysis), Some(duration)) = (&recording.analysis, recording.duration()) {
                    part.slice = Some(Arc::new(slice(analysis, duration, part.from, part.to.min(duration))));
                    part.key = self.next_key;
                    self.next_key += 1;
                }
            }
            if let Some(found) = take(&mut part.durations) {
                part.note = Some(found.is_some());
                if let Some(side) = found {
                    part.side = side;
                }
            }
            if let (Some(slice), RefStatus::Idle, None) = (&part.slice, &part.reference, &part.durations) {
                let (slice, side, cache) = (slice.clone(), part.side.clone(), self.apple_cache.clone());
                let (artist, album) = (self.album.artist.clone(), self.album.album.clone());
                let need_cover = self.cover.bytes.is_none();
                part.reference = RefStatus::Searching;
                part.progress = (0, 0);
                part.comparing = Some(Task::stream(ctx, move |send| {
                    compare(send, &cache, side, &slice, &artist, &album, total_tracks, need_cover);
                }));
            }
            if let Some(task) = &part.comparing {
                let (messages, finished) = task.drain();
                for message in messages {
                    match message {
                        Compare::Album(apple) => self.apple = Some(apple),
                        Compare::Durations(durations, total) => {
                            for (track, d) in part.side.tracks.iter_mut().zip(durations) {
                                track.duration = d;
                            }
                            part.progress = (0, total);
                        }
                        Compare::Progress(done) => part.progress.0 = done,
                        Compare::NotFound => part.reference = RefStatus::NotFound,
                        Compare::Done(anchors, artwork) => {
                            part.anchors = anchors;
                            part.reference = RefStatus::Done;
                            apple_artwork = apple_artwork.or(artwork);
                            // recalcul automatique, sauf si des repères ont été retouchés
                            if part.edited {
                                part.pending_anchors = true;
                            } else {
                                part.detected = false;
                            }
                        }
                    }
                }
                if finished {
                    part.comparing = None;
                    if part.reference == RefStatus::Searching {
                        part.reference = RefStatus::NotFound;
                    }
                }
            }
            if part.slice.is_some() && !part.detected && part.durations.is_none() {
                Self::run_detection(&self.settings, part);
            }
        }
        if let Some(bytes) = apple_artwork {
            if self.cover.bytes.is_none() {
                self.cover.set(ctx, cover::normalize(&bytes), "Apple Music");
            }
        }

        if let Some(Some(folder)) = take(&mut self.choosing_folder) {
            settings.folder = Some(folder.clone());
            settings.save();
            if std::mem::take(&mut self.save_after_choice) {
                self.start_export(ctx, Destination::Folder(folder));
            }
        }
        if let Some(Some(path)) = take(&mut self.choosing_zip) {
            self.start_export(ctx, Destination::Zip(path));
        }
        if let Some(task) = &self.exporting {
            let (messages, finished) = task.drain();
            for message in messages {
                match message {
                    Export::Progress(done, total) => self.export_progress = (done, total),
                    Export::Done { count, replaced, place } => {
                        let zip = place.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
                        self.export_result = Some(Ok((count, replaced, place, zip)));
                    }
                    Export::Failed(e) => self.export_result = Some(Err(e)),
                }
            }
            if finished {
                self.exporting = None;
            }
        }
    }

    fn start_export(&mut self, ctx: &egui::Context, destination: Destination) {
        if !self.all_detected() || self.exporting.is_some() {
            return;
        }
        let parts: Vec<(Arc<Mp3Index>, Side, Vec<(f64, f64)>)> = self
            .parts
            .iter()
            .filter_map(|p| {
                let index = self.recordings[p.recording].index.clone()?;
                let offset = p.slice.as_ref().map_or(0.0, |s| s.offset);
                let segments = p.segments().iter().map(|(a, b)| (a + offset, b + offset)).collect();
                Some((index, p.side.clone(), segments))
            })
            .collect();
        let (album, sides, image) = (self.album.clone(), self.sides.clone(), self.cover.bytes.clone());
        self.export_result = None;
        self.export_progress = (0, 0);
        self.exporting = Some(Task::stream(ctx, move |send| {
            let work = || -> Result<(usize, usize, PathBuf), String> {
                let input: Vec<ExportPart> = parts
                    .iter()
                    .map(|(index, side, segments)| ExportPart { index, side, segments: segments.clone() })
                    .collect();
                let out = export::build_files(&input, &album, image.as_ref().map(|c| c.as_slice()), &sides)?;
                let count = out.iter().filter(|f| f.path.ends_with(".mp3")).count();
                match &destination {
                    Destination::Folder(folder) => {
                        let mut replaced = 0;
                        for (i, f) in out.iter().enumerate() {
                            let existed = write_into(folder, &f.path, &f.data).map_err(|e| e.to_string())?;
                            replaced += usize::from(existed && f.path.ends_with(".mp3"));
                            send(Export::Progress(i + 1, out.len()));
                        }
                        Ok((count, replaced, folder.join(export::album_folder(&album))))
                    }
                    Destination::Zip(path) => {
                        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
                        export::write_zip(std::io::BufWriter::new(file), &out)?;
                        Ok((count, 0, path.clone()))
                    }
                }
            };
            match work() {
                Ok((count, replaced, place)) => send(Export::Done { count, replaced, place }),
                Err(e) => send(Export::Failed(e)),
            };
        }));
    }

    // ------------------------------------------------------------------ affichage

    pub fn show(&mut self, ui: &mut egui::Ui, lang: Lang, thumbs: &mut Thumbnails, settings: &mut Settings) {
        let p = theme::palette(ui);
        self.stepper(ui, lang);
        theme::panel(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match self.step {
                1 => self.step_files(ui, lang),
                2 => self.step_album(ui, lang, thumbs),
                3 => self.step_side(ui, lang, thumbs),
                4 => self.step_cuts(ui, lang),
                _ => self.step_export(ui, lang, thumbs, settings),
            }
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(self.step > 1, egui::Button::new(lang.t("← Retour", "← Back"))).clicked() {
                self.step -= 1;
                self.player.stop();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.step < 5 {
                    let enabled = self.step < self.reachable();
                    if ui.add_enabled(enabled, theme::primary(p, lang.t("Continuer →", "Continue →"))).clicked() {
                        self.step += 1;
                        self.player.stop();
                    }
                }
            });
        });
        // l'écoute avance : on redessine pour suivre la tête de lecture
        if self.player.time().is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    fn stepper(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let p = theme::palette(ui);
        let reachable = self.reachable();
        let side_label = if self.mode == Mode::OneSide { lang.t("Face", "Side") } else { lang.t("Disque", "Disc") };
        let labels = [
            lang.t("Fichier", "File"),
            "Album",
            side_label,
            lang.t("Coupes", "Cuts"),
            "Export",
        ];
        ui.horizontal_wrapped(|ui| {
            for (i, label) in labels.iter().enumerate() {
                let n = i + 1;
                let done = n != self.step && (n < reachable || (n == 5 && self.export_result.as_ref().is_some_and(|r| r.is_ok())));
                let mark = if done { "✓".to_owned() } else { n.to_string() };
                let mut text = RichText::new(format!("{mark}  {label}"));
                if n == self.step {
                    text = text.strong().color(p.accent);
                }
                if ui.add_enabled(n <= reachable, egui::Button::new(text).frame(false)).clicked() {
                    self.step = n;
                    self.player.stop();
                }
                if n < 5 {
                    ui.label(RichText::new("—").color(p.line));
                }
            }
        });
    }

    fn step_files(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let p = theme::palette(ui);
        theme::title(
            ui,
            lang.t("Qu’as-tu enregistré ?", "What did you record?"),
            lang.t("Choisis, puis dépose ton ou tes MP3. L’audio reste sur ton ordinateur.", "Choose, then drop your MP3 file(s). Audio stays on your computer."),
        );
        let mut mode = self.mode;
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(mode == Mode::OneSide, lang.t("◐  Une face", "◐  One side")).clicked() {
                mode = Mode::OneSide;
            }
            if ui.selectable_label(mode != Mode::OneSide, lang.t("●  Disque entier", "●  Whole disc")).clicked() && mode == Mode::OneSide {
                mode = Mode::OneFile;
            }
        });
        if mode != Mode::OneSide {
            ui.radio_value(&mut mode, Mode::OneFile, lang.t("Un seul fichier — face A puis face B, à la suite", "One file — side A then side B"));
            ui.radio_value(&mut mode, Mode::TwoFiles, lang.t("Deux fichiers — un par face", "Two files — one per side"));
        }
        if mode != self.mode {
            self.mode = mode;
            if mode != Mode::TwoFiles {
                self.recordings.truncate(1);
            }
            self.reset_parts();
        }

        let mut remove = None;
        for (i, r) in self.recordings.iter().enumerate() {
            theme::card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if self.mode == Mode::TwoFiles { format!("{}", i + 1) } else { "♪".into() }).strong().color(p.accent));
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(RichText::new(&r.name).strong()).truncate());
                        ui.horizontal(|ui| {
                            if let Some(index) = &r.index {
                                let rate = if index.vbr { "VBR".to_owned() } else { format!("{} kbps", index.first.bitrate / 1000) };
                                theme::muted(ui, format!("{} · {} kHz · {rate}", time(index.duration, 0), f64::from(index.first.sample_rate) / 1000.0));
                            }
                            if r.failed {
                                ui.colored_label(p.error, lang.t("Ce fichier n’est pas un MP3 lisible.", "This file is not a readable MP3."));
                            } else if r.analysis.is_none() {
                                ui.spinner();
                            } else {
                                ui.colored_label(p.ok, "✓");
                            }
                        });
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("✕").on_hover_text(lang.t("Retirer ce fichier", "Remove this file")).clicked() {
                            remove = Some(i);
                        }
                    });
                });
            });
        }
        if let Some(i) = remove {
            self.recordings.remove(i);
            self.reset_parts();
        }
        if self.mode == Mode::TwoFiles && self.recordings.len() == 2 && ui.button(lang.t("⇅ Inverser l’ordre", "⇅ Swap order")).clicked() {
            self.recordings.swap(0, 1);
            self.reset_parts();
        }
        if !self.files_ok() {
            ui.add_space(8.0);
            let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 200.0), egui::Sense::click());
            let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());
            let border = if response.hovered() || hovering { p.accent } else { p.line };
            ui.painter().rect(rect, 14, if hovering { p.accent.gamma_multiply(0.12) } else { p.sunken }, egui::Stroke::new(2.0, border), egui::StrokeKind::Inside);
            let text = match self.mode {
                Mode::TwoFiles if self.recordings.is_empty() => lang.t("Glisse tes deux MP3 ici (face A et face B)", "Drop your two MP3s here (side A and side B)"),
                Mode::TwoFiles => lang.t("Glisse le 2e fichier (face suivante)", "Drop the 2nd file (next side)"),
                Mode::OneFile => lang.t("Glisse le MP3 du disque entier", "Drop the MP3 of the whole disc"),
                Mode::OneSide => lang.t("Glisse ton MP3 ici", "Drop your MP3 here"),
            };
            ui.painter().text(rect.center() - egui::vec2(0.0, 14.0), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(18.0), p.fg);
            ui.painter().text(rect.center() + egui::vec2(0.0, 18.0), egui::Align2::CENTER_CENTER, lang.t("ou clique pour choisir", "or click to browse"), egui::FontId::proportional(13.0), p.muted);
            if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && self.picking.is_none() {
                let multiple = self.mode == Mode::TwoFiles;
                self.picking = Some(Task::run(ui.ctx(), move || {
                    let dialog = rfd::FileDialog::new().add_filter("MP3", &["mp3", "MP3"]);
                    if multiple {
                        dialog.pick_files().unwrap_or_default()
                    } else {
                        dialog.pick_file().into_iter().collect()
                    }
                }));
            }
        }
        if self.file_error.is_some() {
            ui.colored_label(p.error, lang.t("Il faut un fichier MP3.", "An MP3 file is required."));
        }
    }

    fn step_album(&mut self, ui: &mut egui::Ui, lang: Lang, thumbs: &mut Thumbnails) {
        theme::title(
            ui,
            lang.t("Quel album ?", "Which album?"),
            lang.t("Tape l’artiste et le titre, puis choisis ton édition vinyle.", "Type the artist and title, then pick your vinyl pressing."),
        );
        if let Some(release) = self.search.show(ui, lang, thumbs, true, None, |_| {}) {
            self.select_release(ui.ctx(), release);
        }
    }

    /// Face (ou disque) dont la durée colle nettement à l'enregistrement.
    fn best<T: Clone>(scored: Vec<(T, f64)>, total: f64) -> Option<T> {
        let mut scored = scored;
        scored.sort_by(|a, b| a.1.total_cmp(&b.1));
        let first = scored.first()?;
        if first.1 > (total * 0.08).max(25.0) || scored.get(1).is_some_and(|s| s.1 - first.1 < 8.0) {
            return None;
        }
        Some(first.0.clone())
    }

    fn step_side(&mut self, ui: &mut egui::Ui, lang: Lang, thumbs: &mut Thumbnails) {
        let p = theme::palette(ui);
        let Some(release) = &self.release else { return };
        let (uri, from_mb, year) = (release.uri.clone(), release.from_musicbrainz, release.year);
        let thumb = release.images.first().map(|i| i.uri150.clone()).unwrap_or_default();
        ui.horizontal(|ui| {
            thumbs.show(ui, &thumb, 70.0, egui::Sense::hover());
            ui.vertical(|ui| {
                let title = if self.mode == Mode::OneSide {
                    lang.t("Quelle face as-tu enregistrée ?", "Which side did you record?")
                } else {
                    lang.t("Quel disque as-tu enregistré ?", "Which disc did you record?")
                };
                ui.heading(RichText::new(title).strong());
                let year = year.filter(|&y| y > 0).map(|y| format!(" ({y})")).unwrap_or_default();
                ui.label(format!("{} — {}{year}", self.album.artist, self.album.album));
                if !uri.is_empty() {
                    ui.hyperlink_to(if from_mb { "Données : MusicBrainz ↗" } else { "Données : Discogs ↗" }, &uri);
                }
            });
        });
        if self.sides.is_empty() {
            ui.colored_label(p.error, lang.t("Cette fiche ne contient aucune piste.", "This release has no tracks."));
            return;
        }
        if from_mb {
            theme::note(ui, lang.t("Pas de fiche Discogs liée à cet album : infos reprises de MusicBrainz.", "No linked Discogs release: details come from MusicBrainz."));
        }
        if self.sides[0].estimated {
            theme::note(ui, lang.t("Discogs ne précise pas les faces : elles ont été estimées. Ajuste avec les flèches si besoin.", "Sides are not listed: they were estimated. Adjust with the arrows if needed."));
        }
        let durations: Vec<Option<f64>> = self.recordings.iter().map(Recording::duration).collect();
        let total: f64 = durations.iter().flatten().sum();
        let discs: Vec<u32> = {
            let mut d: Vec<u32> = self.sides.iter().map(|s| s.disc).collect();
            d.dedup();
            d
        };
        let best_side = (self.mode == Mode::OneSide && total > 0.0)
            .then(|| Self::best(self.sides.iter().enumerate().filter(|(_, s)| s.known()).map(|(i, s)| (i, (s.length() - total).abs())).collect(), total))
            .flatten();
        let best_disc = (self.mode != Mode::OneSide && total > 0.0)
            .then(|| {
                let scored = discs
                    .iter()
                    .filter_map(|&d| {
                        let sides: Vec<&Side> = self.sides.iter().filter(|s| s.disc == d).collect();
                        if sides.len() < 2 || !sides.iter().all(|s| s.known()) {
                            return None;
                        }
                        let diff = if self.mode == Mode::OneFile {
                            (sides.iter().map(|s| s.length()).sum::<f64>() - total).abs()
                        } else {
                            (0..2).map(|k| (sides[k].length() - durations.get(k).copied().flatten().unwrap_or(0.0)).abs()).sum()
                        };
                        Some((d, diff))
                    })
                    .collect();
                Self::best(scored, total)
            })
            .flatten();

        let mut choose: Option<Vec<Side>> = None;
        let mut shift: Option<(usize, bool)> = None;
        let count = self.sides.len();
        for &disc in &discs {
            let indices: Vec<usize> = (0..count).filter(|&i| self.sides[i].disc == disc).collect();
            if self.mode != Mode::OneSide {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} {disc}", lang.t("Disque", "Disc"))).strong().size(17.0));
                    if best_disc == Some(disc) {
                        ui.colored_label(p.ok, lang.t("≈ ton enregistrement", "≈ your recording"));
                    }
                    let enough = self.mode != Mode::TwoFiles || indices.len() >= 2;
                    if ui.add_enabled(enough, theme::primary(p, lang.t("Choisir ce disque", "Choose this disc"))).clicked() {
                        choose = Some(indices.iter().take(2).map(|&i| self.sides[i].clone()).collect());
                    }
                });
            }
            ui.columns(2, |columns| {
                for (k, &i) in indices.iter().enumerate() {
                    let side = &self.sides[i];
                    let ui = &mut columns[k % 2];
                    let mut frame = theme::card(p);
                    if best_side == Some(i) {
                        frame = frame.stroke(egui::Stroke::new(2.0, p.ok));
                    }
                    frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let length = if side.known() { time(side.length(), 0) } else { lang.t("durées inconnues", "unknown durations").to_owned() };
                        let header = format!("{} {} · {} {}   ({} {}, {length})", lang.t("Disque", "Disc"), side.disc, lang.t("Face", "Side"), side.letter, side.tracks.len(), lang.t("pistes", "tracks"));
                        if self.mode == Mode::OneSide {
                            if ui.add(egui::Button::new(RichText::new(header).strong()).wrap()).clicked() {
                                choose = Some(vec![side.clone()]);
                            }
                        } else {
                            ui.strong(header);
                        }
                        if best_side == Some(i) {
                            ui.colored_label(p.ok, lang.t("≈ ton enregistrement", "≈ your recording"));
                        }
                        for track in &side.tracks {
                            ui.add(egui::Label::new(RichText::new(format!("{}  {}", track.position, track.title)).small().color(p.muted)).truncate());
                        }
                        if side.estimated {
                            ui.horizontal(|ui| {
                                if ui.add_enabled(i > 0, egui::Button::new(format!("← {}", side.tracks[0].position))).clicked() {
                                    shift = Some((i - 1, true));
                                }
                                let last = side.tracks.last().map(|t| t.position.clone()).unwrap_or_default();
                                if ui.add_enabled(i + 1 < count, egui::Button::new(format!("{last} →"))).clicked() {
                                    shift = Some((i, false));
                                }
                            });
                        }
                    });
                }
            });
        }
        if let Some((boundary, to_previous)) = shift {
            self.sides = shift_boundary(&self.sides, boundary, to_previous);
        }
        if let Some(sides) = choose {
            self.setup_parts(ui.ctx(), sides);
        }
    }

    fn step_cuts(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let p = theme::palette(ui);
        if self.parts.is_empty() {
            return;
        }
        theme::title(
            ui,
            lang.t("Vérifie les coupes", "Check the cuts"),
            lang.t("Les coupes sont placées automatiquement. Choisis un repère puis ajuste-le dans la loupe si besoin.", "Cuts are placed automatically. Pick a marker, then fine-tune it in the magnifier."),
        );
        if self.all_detected() {
            let doubts: usize = self.parts.iter().map(|p| p.cuts.iter().filter(|c| !c.confident).count()).sum();
            if doubts > 0 {
                ui.colored_label(p.warn, format!("⚠ {doubts} {}", lang.t("coupe(s) à vérifier", "cut(s) to check")));
            } else {
                ui.colored_label(p.ok, lang.t("✓ Toutes les coupes semblent bonnes", "✓ All cuts look good"));
            }
        }
        if self.mode == Mode::OneFile && self.parts.len() > 1 {
            ui.horizontal_wrapped(|ui| match self.split {
                None => theme::busy(ui, lang.t("Recherche du moment où le disque a été retourné…", "Finding where the record was flipped…")),
                Some(at) => {
                    ui.label(format!("{} {}", lang.t("Disque retourné à", "Record flipped at"), time(at, 0)));
                    if ui.button("−10 s").clicked() {
                        self.apply_split(at - 10.0);
                    }
                    if ui.button("+10 s").clicked() {
                        self.apply_split(at + 10.0);
                    }
                    let field = ui.add(egui::TextEdit::singleline(&mut self.split_input).desired_width(60.0));
                    if ui.button(lang.t("Appliquer", "Apply")).clicked() || (field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                        let text = self.split_input.replace(',', ".");
                        if let Some(seconds) = sillon::tracklist::parse_duration(&text) {
                            self.apply_split(seconds);
                        }
                    }
                }
            });
        }
        if self.parts.len() > 1 {
            ui.horizontal(|ui| {
                for i in 0..self.parts.len() {
                    let part = &self.parts[i];
                    let doubts = part.cuts.iter().filter(|c| !c.confident).count();
                    let state = if !part.detected { "…".to_owned() } else if doubts > 0 { format!("⚠ {doubts}") } else { "✓".to_owned() };
                    if ui.selectable_label(self.active == i, format!("{} {}  {state}", lang.t("Face", "Side"), part.side.letter)).clicked() && self.active != i {
                        self.active = i;
                        self.player.stop();
                    }
                }
            });
        }
        self.active = self.active.min(self.parts.len() - 1);
        let active = self.active;
        let speed = reference::turntable_speed(&self.parts[active].anchors);
        let apple = self.apple.clone();
        let mut redo = false;
        {
            let part = &mut self.parts[active];
            if part.durations.is_some() {
                theme::note(ui, lang.t("Durées absentes : recherche dans les autres éditions…", "Durations missing: searching other pressings…"));
            } else if let Some(found) = part.note {
                theme::note(ui, if found { lang.t("Durées reprises d’une autre édition.", "Durations taken from another pressing.") } else { lang.t("Aucune durée trouvée : découpe sur les silences.", "No durations found: splitting on silences.") });
            }
            theme::card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| match part.reference {
                    RefStatus::Idle | RefStatus::Searching => {
                        let progress = if part.progress.1 > 0 { format!(" — {}/{}", part.progress.0, part.progress.1) } else { String::new() };
                        theme::busy(ui, &format!("{}{progress}", lang.t("Comparaison avec les originaux (Apple Music)…", "Comparing with the originals (Apple Music)…")));
                    }
                    RefStatus::Done => {
                        let found = part.anchors.iter().flatten().count();
                        ui.colored_label(p.ok, format!("♫ {found}/{} {}", part.side.tracks.len(), lang.t("pistes reconnues dans ton enregistrement", "tracks recognised in your recording")));
                        if let Some(speed) = speed {
                            ui.label(format!("· {} {:.1} %", lang.t("vitesse de ta platine :", "turntable speed:"), 100.0 / speed))
                                .on_hover_text(lang.t("Mesurée en comparant avec les originaux. 100 % = vitesse parfaite.", "Measured against the originals. 100 % = perfect speed."));
                        }
                        if let Some(apple) = &apple {
                            ui.hyperlink_to(format!("{} ↗", apple.name), &apple.url);
                        }
                        if part.pending_anchors && ui.button(lang.t("Recalculer avec les extraits", "Recompute with the excerpts")).clicked() {
                            redo = true;
                        }
                    }
                    RefStatus::NotFound => {
                        ui.label(lang.t("Album introuvable sur Apple Music : découpe sans comparaison.", "Album not found on Apple Music: cutting without comparison."));
                    }
                });
            });
        }
        if redo {
            Self::run_detection(&self.settings, &mut self.parts[active]);
        }

        let recording = &self.recordings[self.parts[active].recording];
        let index = recording.index.clone();
        if recording.failed {
            ui.colored_label(p.error, lang.t("Ce fichier n’est pas un MP3 lisible.", "This file is not a readable MP3."));
        } else if self.parts[active].slice.is_none() {
            theme::busy(ui, lang.t("Analyse de l’audio…", "Analysing audio…"));
        } else if !self.parts[active].detected {
            theme::busy(ui, lang.t("Recherche des coupes…", "Detecting cuts…"));
        }

        let play_time = self.player.time();
        if let (true, Some(slice), Some(index)) = (self.parts[active].detected, self.parts[active].slice.clone(), index) {
            let part = &mut self.parts[active];
            let (points, confident) = part.points();
            let labels: Vec<String> = part.side.tracks.iter().map(|t| t.position.clone()).collect();
            let mut selected = part.selected;
            let view = editor::View {
                pcm: &slice.pcm,
                sample_rate: f64::from(ANALYSIS_RATE),
                duration: slice.duration,
                points: &points,
                confident: &confident,
                auto: &part.auto,
                labels: &labels,
                anchors: &part.anchors,
                candidates: &part.candidates,
                play_time: play_time.map(|t| t - slice.offset),
                key: part.key,
            };
            let actions = self.editor.show(ui, lang, &view, &mut selected);
            part.selected = selected;
            let mut play = None;
            for action in actions {
                match action {
                    editor::Action::Move(i, t) => {
                        part.move_point(i, t);
                        self.export_result = None;
                    }
                    editor::Action::Validate(i) => {
                        if let Some(c) = i.checked_sub(1).and_then(|k| part.cuts.get_mut(k)) {
                            c.confident = true;
                        }
                    }
                    editor::Action::Play(a, b) => play = Some((a, b)),
                    editor::Action::Stop => self.player.stop(),
                }
            }
            ui.separator();
            let segments = part.segments();
            let anchors = part.anchors.clone();
            let title_width = (ui.available_width() - 330.0).max(140.0);
            for (i, &(a, b)) in segments.iter().enumerate() {
                ui.horizontal(|ui| {
                    let doubtful = i > 0 && part.cuts.get(i - 1).is_some_and(|c| !c.confident);
                    let heard = if anchors.get(i).is_some_and(|a| a.is_some()) { " ♫" } else { "" };
                    let position = format!("{}{heard}", part.side.tracks[i].position);
                    let button = egui::Button::new(RichText::new(position).monospace().strong().color(p.accent))
                        .frame(false)
                        .min_size(egui::vec2(52.0, 0.0));
                    if ui.add(button).clicked() {
                        part.selected = i;
                    }
                    ui.add_sized([title_width, 28.0], egui::TextEdit::singleline(&mut part.side.tracks[i].title));
                    ui.monospace(time(a, 1));
                    let expected = part.side.tracks[i].duration;
                    let text = match expected {
                        Some(d) => format!("{} / {}", time(b - a, 0), time(d, 0)),
                        None => time(b - a, 0),
                    };
                    let off = expected.is_some_and(|d| (b - a - d).abs() > 8.0);
                    ui.label(RichText::new(text).monospace().color(if off { p.warn } else { p.muted }));
                    if ui.button("▶").on_hover_text(lang.t("Écouter la piste", "Play track")).clicked() {
                        play = Some((a, b));
                    }
                    if doubtful {
                        ui.colored_label(p.warn, "⚠");
                    }
                });
            }
            if let Some(report) = &part.report {
                explain(ui, lang, &p, report, &part.side, slice.duration);
            }
            if let Some((a, b)) = play {
                self.audio_error = self.player.play_range(&index, a + slice.offset, b + slice.offset).err();
            }
            if let Some(e) = &self.audio_error {
                ui.colored_label(p.error, format!("{} ({e})", lang.t("Lecture impossible", "Playback failed")));
            }
            if active + 1 < self.parts.len() {
                let next = format!("{} {} →", lang.t("Passer à la face", "Go to side"), self.parts[active + 1].side.letter);
                if ui.button(next).clicked() {
                    self.active += 1;
                    self.player.stop();
                }
            }
        }

        let mut redetect = false;
        ui.collapsing(lang.t("Réglages avancés", "Advanced settings"), |ui| {
            let s = &mut self.settings;
            for (label, value, range) in [
                (lang.t("Marge avant la musique (s)", "Margin before music (s)"), &mut s.lead_margin, 0.0..=5.0),
                (lang.t("Marge après la musique (s)", "Margin after music (s)"), &mut s.tail_margin, 0.0..=10.0),
                (lang.t("Silence avant chaque piste (s)", "Silence before each track (s)"), &mut s.pre_roll, 0.0..=3.0),
                (lang.t("Tolérance de durée (s)", "Duration tolerance (s)"), &mut s.search_window, 2.0..=60.0),
                (lang.t("Seuil silence / musique", "Silence / music threshold"), &mut s.sensitivity, 0.1..=0.8),
            ] {
                ui.add(egui::Slider::new(value, range).text(label));
            }
            if ui.button(lang.t("Relancer la détection", "Run detection again")).clicked() {
                redetect = true;
            }
        });
        if redetect {
            for part in &mut self.parts {
                Self::run_detection(&self.settings, part);
            }
        }
    }

    fn step_export(&mut self, ui: &mut egui::Ui, lang: Lang, thumbs: &mut Thumbnails, settings: &mut Settings) {
        let p = theme::palette(ui);
        if !self.all_detected() {
            theme::busy(ui, lang.t("Recherche des coupes…", "Detecting cuts…"));
            return;
        }
        theme::title(ui, lang.t("Tout est prêt", "All set"), lang.t("Vérifie les informations, puis enregistre les morceaux.", "Check the details, then save the tracks."));
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(170.0);
                self.cover.preview(ui, lang, lang.t("Pas de pochette", "No cover"));
            });
            ui.vertical(|ui| {
                let width = ui.available_width().min(520.0);
                for (label, value) in [
                    (lang.t("Artiste", "Artist"), &mut self.album.artist),
                    ("Album", &mut self.album.album),
                    (lang.t("Année", "Year"), &mut self.album.year),
                    ("Genre", &mut self.album.genre),
                ] {
                    theme::muted(ui, label);
                    ui.add(egui::TextEdit::singleline(value).desired_width(width));
                }
            });
        });
        let apple = self.apple.as_ref().and_then(|a| a.artwork.clone());
        let options = cover::options(self.release.as_ref(), apple.as_deref());
        self.cover.picker(ui, lang, thumbs, &options, lang.t("Retirer la pochette", "Remove cover"));

        let items: Vec<(&Side, &sillon::tracklist::Track)> =
            self.parts.iter().flat_map(|p| p.side.tracks.iter().map(move |t| (&p.side, t))).collect();
        let names = export::track_file_names(&self.album, &self.sides, &items);
        theme::muted(ui, format!("{} {}", names.len(), lang.t("fichiers", "files")));
        theme::card(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(format!("{}/", export::album_folder(&self.album))).strong().monospace());
            for name in &names {
                ui.monospace(format!("   {name}"));
            }
            if self.cover.bytes.is_some() {
                ui.label(RichText::new("   cover.jpg").monospace().color(p.muted));
            }
        });

        let idle = self.exporting.is_none() && self.choosing_folder.is_none() && self.choosing_zip.is_none();
        ui.horizontal_wrapped(|ui| {
            theme::muted(ui, lang.t("Dossier de musique :", "Music folder:"));
            ui.monospace(settings.folder.as_ref().map(|f| f.display().to_string()).unwrap_or_else(|| lang.t("aucun pour l’instant", "none yet").into()));
            if ui.add_enabled(idle, egui::Button::new(lang.t("Choisir…", "Choose…"))).clicked() {
                self.save_after_choice = false;
                self.choose_folder(ui.ctx(), settings);
            }
        });
        theme::muted(ui, lang.t("Les morceaux sont rangés par artiste puis album. Les fichiers du même nom sont remplacés.", "Tracks are filed by artist then album. Files with the same name are replaced."));
        ui.horizontal_wrapped(|ui| {
            let text = if self.exporting.is_some() {
                format!("{} {}/{}", lang.t("Enregistrement…", "Saving…"), self.export_progress.0, self.export_progress.1)
            } else {
                lang.t("✔ Enregistrer dans le dossier", "✔ Save to folder").to_owned()
            };
            if ui.add_enabled(idle, theme::big(p, &text)).clicked() {
                match settings.folder.clone().filter(|f| f.is_dir()) {
                    Some(folder) => self.start_export(ui.ctx(), Destination::Folder(folder)),
                    None => {
                        self.save_after_choice = true;
                        self.choose_folder(ui.ctx(), settings);
                    }
                }
            }
            if ui.add_enabled(idle, egui::Button::new(lang.t("⬇ Enregistrer en zip…", "⬇ Save as zip…"))).clicked() {
                let parts: Vec<&Side> = self.parts.iter().map(|p| &p.side).collect();
                let name = export::zip_name(&self.album, &parts);
                self.choosing_zip = Some(Task::run(ui.ctx(), move || {
                    rfd::FileDialog::new().add_filter("zip", &["zip"]).set_file_name(name).save_file()
                }));
            }
        });
        let mut another = false;
        let mut new_album = false;
        match &self.export_result {
            Some(Ok((count, replaced, place, zip))) => {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(p.ok, format!("✓ {count} {}", lang.t("morceaux enregistrés", "tracks saved")));
                    if *replaced > 0 {
                        theme::muted(ui, format!("({replaced} {})", lang.t("remplacés", "replaced")));
                    }
                    ui.monospace(place.display().to_string());
                    let folder = if *zip { place.parent().unwrap_or(place) } else { place.as_path() };
                    if ui.button(lang.t("Ouvrir le dossier", "Open folder")).clicked() {
                        super::open_folder(folder);
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let text = if self.mode == Mode::OneSide { lang.t("↺ Enregistrer une autre face de cet album", "↺ Record another side") } else { lang.t("↺ Enregistrer un autre disque de cet album", "↺ Record another disc") };
                    another = ui.button(text).clicked();
                    new_album = ui.link(lang.t("Nouvel album", "New album")).clicked();
                });
            }
            Some(Err(e)) => {
                ui.colored_label(p.error, format!("{} ({e})", lang.t("Impossible d’enregistrer", "Could not save")));
            }
            None => {}
        }
        if another || new_album {
            self.recordings.clear();
            self.reset_parts();
            self.step = 1;
        }
        if new_album {
            *self = Self { mode: self.mode, ..Default::default() };
        }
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
}

/// Volet « Comment la découpe a été faite » : chaque étape de la détection avec ses chiffres.
fn explain(ui: &mut egui::Ui, lang: Lang, p: &theme::Palette, d: &detect::Detection, side: &Side, duration: f64) {
    let id = ui.make_persistent_id("explication-decoupe");
    egui::CollapsingHeader::new(lang.t("Comment la découpe a été faite", "How the cuts were made")).id_salt(id).show(
        ui,
        |ui| {
            let step = |ui: &mut egui::Ui, n: usize, text: String| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{n}.")).strong().color(p.accent));
                    ui.label(text);
                });
            };
            let b = d.bounds;
            step(
                ui,
                1,
                format!(
                    "{} {} → {}.",
                    lang.t(
                        "Début et fin de la musique : on ignore la pose du diamant et le bruit de fin (lissage sur 1 s, seuil entre le moment le plus calme et le volume moyen). Musique gardée",
                        "Start and end of the music: needle drop and end noise are skipped (1 s smoothing, threshold between the quietest moment and the average level). Music kept",
                    ),
                    time(b.start, 1),
                    time(b.end, 1)
                ),
            );
            match b.runout {
                Some(t) => step(
                    ui,
                    2,
                    format!(
                        "{} {} {} {} {}",
                        lang.t("Blanc de fin (sillon fermé) repéré : la musique s’arrête à", "Run-out groove found: the music stops at"),
                        time(t, 1),
                        lang.t(", les", ", the following"),
                        time(duration - t, 0),
                        lang.t(
                            "suivantes (grondement, craquement à chaque tour, bras levé) sont ignorées et ne faussent plus les durées.",
                            "(rumble, a click every turn, arm lift) are ignored and no longer skew the durations.",
                        )
                    ),
                ),
                None => step(
                    ui,
                    2,
                    lang.t(
                        "Pas de blanc de fin bruyant après la dernière note (ou déjà sous le seuil).",
                        "No noisy run-out after the last note (or already below the threshold).",
                    )
                    .to_string(),
                ),
            }
            step(
                ui,
                3,
                format!(
                    "{} {} {} {}",
                    d.candidates.len(),
                    lang.t(
                        "frontières possibles : un moment calme par rapport aux 10 s autour, suivi d’une reprise ; bonus pour le souffle du sillon vide et les fondus de sortie. Dont",
                        "possible boundaries: a quiet moment compared to the surrounding 10 s, followed by a restart; bonus for empty-groove hiss and fade-outs. Including",
                    ),
                    d.harmonic,
                    lang.t("par changement d’harmonie (enchaînements sans silence).", "from a change of harmony (gapless transitions)."),
                ),
            );
            match d.scale {
                Some(scale) => step(
                    ui,
                    4,
                    format!(
                        "{} ×{scale:.3}{}",
                        lang.t(
                            "Durées de la fiche mises à l’échelle de l’enregistrement",
                            "Release durations scaled to the recording",
                        ),
                        lang.t(
                            ", puis choix global : la combinaison de frontières qui colle le mieux aux durées (une erreur ne décale pas les suivantes).",
                            ", then a global choice: the combination of boundaries that best fits the durations (one mistake does not shift the others).",
                        )
                    ),
                ),
                None => step(
                    ui,
                    4,
                    lang.t(
                        "Pas de durées sur la fiche : on garde les frontières les plus marquées (au moins 15 s d’écart).",
                        "No durations on the release: the strongest boundaries are kept (at least 15 s apart).",
                    )
                    .to_string(),
                ),
            }
            step(
                ui,
                5,
                lang.t(
                    "Chaque coupe est calée 5 ms avant la première note, moins le silence gardé avant la piste. Détail :",
                    "Each cut is placed 5 ms before the first note, minus the silence kept before the track. Details:",
                )
                .to_string(),
            );
            egui::Grid::new(id.with("grille")).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
                for h in [
                    lang.t("Coupe", "Cut"),
                    lang.t("Posée à", "Placed at"),
                    lang.t("Attendue à", "Expected at"),
                    lang.t("Trouvée par", "Found by"),
                    lang.t("Force", "Strength"),
                    lang.t("État", "Status"),
                ] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (k, (cut, why)) in d.cuts.iter().zip(&d.why).enumerate() {
                    let name = |i: usize| side.tracks.get(i).map_or(String::new(), |t| t.position.clone());
                    ui.monospace(format!("{} → {}", name(k), name(k + 1)));
                    ui.monospace(time(cut.time, 1));
                    ui.monospace(why.expected.map_or("—".to_string(), |e| time(e, 1)));
                    ui.label(match why.source {
                        detect::CutSource::Silence => lang.t("silence + reprise", "silence + restart"),
                        detect::CutSource::Harmony => lang.t("harmonie", "harmony"),
                        detect::CutSource::Expected => lang.t("durée seule", "duration only"),
                    });
                    ui.monospace(format!("{:.0}", why.score));
                    if cut.confident {
                        ui.colored_label(p.muted, lang.t("sûre", "confident"));
                    } else {
                        ui.colored_label(p.warn, lang.t("⚠ à vérifier", "⚠ check"));
                    }
                    ui.end_row();
                }
            });
            ui.label(
                RichText::new(lang.t(
                    "Sûre = force ≥ 14 et durée cohérente, ou encadrée par deux extraits Apple Music retrouvés.",
                    "Confident = strength ≥ 14 and consistent length, or bracketed by two matched Apple Music previews.",
                ))
                .small()
                .color(p.muted),
            );
        },
    );
}
