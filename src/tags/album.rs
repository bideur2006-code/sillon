//! Fiche d'album → liste de pistes à plat et champs communs à l'album.

use crate::discogs::{clean_artist, join_artists, RawTrack, Release};
use crate::tracklist::{build_sides, flatten, parse_duration};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct AlbumTrack {
    pub disc: u32,
    pub number: u32,
    pub track_total: u32,
    pub title: String,
    pub artist: String,
    pub duration: Option<f64>,
    pub isrc: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AlbumFields {
    pub album_artist: String,
    pub album: String,
    pub date: String,
    pub genre: String,
    pub label: String,
    pub catalog_number: String,
    pub barcode: String,
    pub disc_total: String,
    pub compilation: String,
    pub mb_release_id: String,
}

/// « 2-05 », « CD1.3 » → (disque, piste)
fn disc_pair(position: &str) -> Option<(&str, &str)> {
    let mut s = position.trim();
    for prefix in ["CD", "DVD", "BD"] {
        if s.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix)) {
            s = s[prefix.len()..].trim_start();
        }
    }
    let at = s.find(|c: char| !c.is_ascii_digit()).filter(|&i| i > 0)?;
    let rest = s[at..].trim_start().strip_prefix(['-', '.', ':'])?.trim_start();
    rest.starts_with(|c: char| c.is_ascii_digit()).then(|| (&s[..at], rest))
}

/// Position de vinyle ou de cassette : « A1 », « AA2 », « B »
fn is_lettered(position: &str) -> bool {
    let s = position.trim();
    let letters = s.chars().take_while(char::is_ascii_alphabetic).count();
    (1..=2).contains(&letters) && {
        let rest = s[letters..].trim_start().trim_start_matches(['-', '.']).trim_start();
        rest.len() <= 2 && rest.chars().all(|c| c.is_ascii_digit())
    }
}

/// Numéros de disque et de piste. Trois écritures : vinyle « A1…B4 » (numéro continu sur le
/// disque), « 2-05 » (disque-piste), ou suite 1, 2, 3… (un retour à 1 = disque suivant).
pub fn album_tracks(release: &Release) -> Vec<AlbumTrack> {
    let album_artist = join_artists(&release.artists);
    let list: Vec<RawTrack> = flatten(&release.tracklist).into_iter().filter(|t| !t.title.is_empty()).collect();
    let make = |t: &RawTrack, i: usize, disc: u32, number: u32| AlbumTrack {
        disc,
        number,
        track_total: 0,
        title: t.title.clone(),
        artist: Some(join_artists(&t.artists)).filter(|a| !a.is_empty()).unwrap_or_else(|| album_artist.clone()),
        duration: parse_duration(&t.duration),
        isrc: if t.isrc.is_empty() {
            release.mb_tracks.get(i).map(|m| m.isrc.clone()).unwrap_or_default()
        } else {
            t.isrc.clone()
        },
    };
    let mut counts: BTreeMap<u32, u32> = BTreeMap::new();
    let mut next = |disc: u32| {
        let n = counts.entry(disc).or_default();
        *n += 1;
        *n
    };
    let mut out: Vec<AlbumTrack> = if list.iter().all(|t| t.disc.is_some()) {
        list.iter()
            .enumerate()
            .map(|(i, t)| {
                let disc = t.disc.unwrap_or(1);
                make(t, i, disc, next(disc))
            })
            .collect()
    } else if list.iter().all(|t| is_lettered(&t.position)) {
        build_sides(release)
            .into_iter()
            .flat_map(|side| side.tracks.into_iter().map(move |t| (side.disc, t)))
            .map(|(disc, t)| AlbumTrack {
                disc,
                number: next(disc),
                track_total: 0,
                title: t.title,
                artist: t.artist,
                duration: t.duration,
                isrc: String::new(),
            })
            .collect()
    } else {
        let mut disc = 1;
        let mut previous = 0u32;
        let mut previous_disc = "";
        list.iter()
            .enumerate()
            .map(|(i, t)| {
                if let Some((d, _)) = disc_pair(&t.position) {
                    if !previous_disc.is_empty() && d != previous_disc {
                        disc += 1;
                    }
                    previous_disc = d;
                } else if let Ok(plain) = t.position.trim().parse::<u32>() {
                    if plain > 0 {
                        if plain <= previous {
                            disc += 1;
                        }
                        previous = plain;
                    }
                }
                make(t, i, disc, next(disc))
            })
            .collect()
    };
    for t in &mut out {
        t.track_total = counts[&t.disc];
    }
    out
}

pub fn album_fields(release: &Release, tracks: &[AlbumTrack]) -> AlbumFields {
    let mut album_artist = join_artists(&release.artists);
    let various = ["various", "various artists"].contains(&album_artist.to_lowercase().as_str());
    if various {
        album_artist = "Various Artists".into();
    }
    let label = release.labels.first();
    let catalog = label.map(|l| l.catno.clone()).unwrap_or_default();
    AlbumFields {
        album_artist,
        album: release.title.clone(),
        date: release.year.filter(|&y| y > 0).map(|y| y.to_string()).unwrap_or_default(),
        genre: release.styles.first().or(release.genres.first()).cloned().unwrap_or_default(),
        label: label.map(|l| clean_artist(&l.name)).unwrap_or_default(),
        catalog_number: if ["none", "[none]"].contains(&catalog.to_lowercase().as_str()) { String::new() } else { catalog },
        barcode: release
            .identifiers
            .iter()
            .find(|i| i.kind == "Barcode")
            .map(|i| i.value.chars().filter(char::is_ascii_digit).collect())
            .unwrap_or_default(),
        disc_total: tracks.iter().map(|t| t.disc).max().unwrap_or(1).to_string(),
        compilation: if various { "1".into() } else { String::new() },
        mb_release_id: release.mbid.clone(),
    }
}
