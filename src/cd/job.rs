//! Copie complète : lecture des pistes une à une, encodage et écriture en parallèle.

use super::drive::Drive;
use super::encode::{encode, Format};
use super::{rip_track, AudioTrack};
use crate::export::{album_folder, sanitize, AlbumInfo};
use crate::tags::engine::{write_audio, TagValues};
use crate::tags::files::{create_new, replace_file};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Une piste à copier : ses secteurs, ses tags et son fichier.
#[derive(Debug, Clone)]
pub struct TrackJob {
    pub audio: AudioTrack,
    pub values: TagValues,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// part lue de la piste (0 à 1)
    Reading(usize, f32),
    /// piste lue : secteurs illisibles, secteurs relus
    Read(usize, u32, u32),
    /// fichier écrit (vrai : il remplace un fichier existant) ou erreur
    Written(usize, Result<bool, String>),
    /// la lecture s'est arrêtée (erreur du lecteur)
    Failed(String),
}

/// « Artiste/Album/01 - Titre.mp3 » ; plusieurs disques : « Artiste/Album/2-01 - Titre.mp3 ».
pub fn track_path(
    folder: &Path,
    artist: &str,
    album: &str,
    disc: u32,
    disc_total: u32,
    number: u32,
    title: &str,
    format: Format,
) -> PathBuf {
    let info = AlbumInfo { artist: artist.to_owned(), album: album.to_owned(), ..Default::default() };
    let prefix = if disc_total > 1 { format!("{disc}-{number:02}") } else { format!("{number:02}") };
    let title = sanitize(title);
    let name = if title.is_empty() { format!("{prefix} - Piste {number}") } else { format!("{prefix} - {title}") };
    let mut path = folder.to_path_buf();
    for part in album_folder(&info).split('/') {
        path.push(part);
    }
    path.push(format!("{name}.{}", format.extension()));
    path
}

/// Écrit un fichier ; vrai s'il en remplace un.
fn save(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if create_new(path, bytes)? {
        Ok(false)
    } else {
        replace_file(path, bytes).map(|()| true)
    }
}

/// Copie les pistes. `send` renvoie faux quand l'utilisateur arrête : la lecture s'interrompt,
/// les pistes déjà lues sont tout de même enregistrées.
pub fn run(
    drive: &mut dyn Drive,
    jobs: &[TrackJob],
    format: Format,
    cover: Option<Arc<Vec<u8>>>,
    send: &(dyn Fn(Event) -> bool + Sync),
) {
    std::thread::scope(|scope| {
        for (index, job) in jobs.iter().enumerate() {
            let mut progress = |fraction: f32| send(Event::Reading(index, fraction));
            let Some(ripped) = rip_track(drive, job.audio, &mut progress) else { return };
            let go_on = send(Event::Read(index, ripped.bad_sectors, ripped.retried_sectors));
            let cover = cover.clone();
            // l'encodage se fait pendant que le lecteur lit la piste suivante
            scope.spawn(move || {
                let result = encode(&ripped.samples, format)
                    .and_then(|bytes| write_audio(&bytes, &job.values, cover.as_deref().map(|c| c.as_slice())))
                    .and_then(|written| save(&job.path, &written.bytes).map_err(|e| e.to_string()));
                send(Event::Written(index, result));
            });
            if !go_on {
                return;
            }
        }
    });
}

/// Pochette « cover.jpg » à côté des morceaux.
pub fn save_cover(folder: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    let name = if bytes.starts_with(&[0x89, b'P']) { "cover.png" } else { "cover.jpg" };
    save(&folder.join(name), bytes)
}

#[cfg(test)]
mod tests {
    use super::super::drive::Simulated;
    use super::super::{Toc, TocTrack};
    use super::*;
    use std::sync::Mutex;

    fn small_toc() -> Toc {
        // trois pistes de 2 s, 1 s et 3 s
        Toc {
            tracks: vec![
                TocTrack { number: 1, start: 0, data: false },
                TocTrack { number: 2, start: 150, data: false },
                TocTrack { number: 3, start: 225, data: false },
            ],
            leadout: 450,
        }
    }

    #[test]
    fn chemin_des_pistes() {
        let p = track_path(Path::new("/m"), "AC/DC", "Back in Black", 1, 1, 3, "What Do You Do for Money Honey?", Format::Flac);
        assert_eq!(p, Path::new("/m/AC_DC/Back in Black/03 - What Do You Do for Money Honey_.flac"));
        let p = track_path(Path::new("/m"), "", "", 2, 2, 7, "", Format::Mp3_320);
        assert_eq!(p, Path::new("/m/Artiste inconnu/Album inconnu/2-07 - Piste 7.mp3"));
    }

    #[test]
    fn copie_complete_avec_rayure() {
        let dir = std::env::temp_dir().join(format!("sillon-cd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let toc = small_toc();
        // le secteur 160 (piste 2) est illisible
        let mut drive = Simulated { toc: Some(toc.clone()), scratched: vec![160] };
        let jobs: Vec<TrackJob> = toc
            .audio_tracks()
            .into_iter()
            .enumerate()
            .map(|(i, audio)| TrackJob {
                audio,
                values: TagValues {
                    title: format!("Titre {}", i + 1),
                    album: "Album".into(),
                    track: (i + 1).to_string(),
                    ..Default::default()
                },
                path: track_path(&dir, "Artiste", "Album", 1, 1, i as u32 + 1, &format!("Titre {}", i + 1), Format::Mp3_320),
            })
            .collect();
        let events = Mutex::new(Vec::new());
        run(&mut drive, &jobs, Format::Mp3_320, None, &|e| {
            events.lock().unwrap().push(e);
            true
        });
        let events = events.into_inner().unwrap();
        assert!(events.contains(&Event::Read(1, 1, 25)), "{events:?}");
        for job in &jobs {
            let info = crate::tags::engine::read_path(&job.path).unwrap();
            assert_eq!(info.values.album, "Album");
            let expected = job.audio.seconds();
            assert!((info.duration - expected).abs() < 0.1, "{} : {} au lieu de {expected}", job.path.display(), info.duration);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
