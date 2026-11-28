//! Audio de référence : extraits de 30 s et durées exactes, via l'API publique iTunes /
//! Apple Music (gratuite, sans compte).

use crate::fingerprint::{chroma, locate, Chroma};
use crate::http::{self, NetError};
use crate::text;
use crate::tracklist::Track;
use serde::Deserialize;
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct RefTrack {
    pub title: String,
    pub duration: f64,
    pub preview_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RefAlbum {
    pub name: String,
    pub url: String,
    /// pochette 1000×1000
    pub artwork: Option<String>,
    pub tracks: Vec<RefTrack>,
}

/// Texte comparable : sans accents, sans « (Remastered) », « [Live] »…
fn normalized_words(s: &str) -> HashSet<String> {
    let cleaned = text::words(&text::strip_brackets(&text::fold(s).replace('&', " and ")));
    cleaned
        .split(' ')
        .filter(|w| !w.is_empty() && !["remaster", "remastered", "mono", "stereo", "version", "edit"].contains(w))
        .map(str::to_owned)
        .collect()
}

pub fn similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (normalized_words(a), normalized_words(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let common = a.intersection(&b).count();
    common as f64 / (a.len() + b.len() - common) as f64
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Album {
    collection_id: u64,
    collection_name: String,
    artist_name: String,
    #[serde(default)]
    track_count: usize,
    #[serde(default)]
    collection_view_url: String,
    artwork_url100: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Song {
    wrapper_type: String,
    kind: Option<String>,
    track_name: Option<String>,
    track_time_millis: Option<f64>,
    preview_url: Option<String>,
    disc_number: u32,
    track_number: u32,
}

#[derive(Deserialize)]
struct Page<T> {
    results: Vec<T>,
}

pub fn find_apple_album(artist: &str, album: &str, min_tracks: usize) -> Result<Option<RefAlbum>, NetError> {
    let term = http::encode(&format!("{artist} {album}").split_whitespace().collect::<Vec<_>>().join(" "));
    let mut best: Option<(Album, f64)> = None;
    for country in ["FR", "US"] {
        let page: Page<Album> =
            http::json(&format!("https://itunes.apple.com/search?term={term}&entity=album&limit=25&country={country}"), None)?;
        for a in page.results {
            let score = similarity(&a.collection_name, album) * 2.0 + similarity(&a.artist_name, artist)
                - if a.track_count < min_tracks { 1.0 } else { 0.0 };
            if best.as_ref().is_none_or(|b| score > b.1) {
                best = Some((a, score));
            }
        }
        if best.as_ref().is_some_and(|b| b.1 >= 2.0) {
            break;
        }
    }
    let Some((found, _)) = best.filter(|b| b.1 >= 1.2) else { return Ok(None) };
    let page: Page<Song> = http::json(
        &format!("https://itunes.apple.com/lookup?id={}&entity=song&limit=200", found.collection_id),
        None,
    )?;
    let mut songs: Vec<Song> = page
        .results
        .into_iter()
        .filter(|s| s.wrapper_type == "track" && s.kind.as_deref() == Some("song"))
        .collect();
    songs.sort_by_key(|s| (s.disc_number, s.track_number));
    Ok(Some(RefAlbum {
        name: found.collection_name,
        url: found.collection_view_url,
        artwork: found.artwork_url100.map(|u| u.replace("100x100bb", "1000x1000bb")),
        tracks: songs
            .into_iter()
            .map(|s| RefTrack {
                title: s.track_name.unwrap_or_default(),
                duration: s.track_time_millis.unwrap_or(0.0) / 1000.0,
                preview_url: s.preview_url,
            })
            .collect(),
    }))
}

/// Associe chaque piste de la face au morceau Apple du même titre.
pub fn match_tracks(side: &[Track], reference: &[RefTrack]) -> Vec<Option<RefTrack>> {
    let mut pairs: Vec<(usize, usize, f64)> = Vec::new();
    for (i, t) in side.iter().enumerate() {
        for (j, r) in reference.iter().enumerate() {
            pairs.push((i, j, similarity(&t.title, &r.title)));
        }
    }
    pairs.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut out: Vec<Option<RefTrack>> = vec![None; side.len()];
    let mut used = HashSet::new();
    for (i, j, score) in pairs {
        if score < 0.5 {
            break;
        }
        if out[i].is_none() && used.insert(j) {
            out[i] = Some(reference[j].clone());
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub struct Anchor {
    /// début de l'extrait dans l'enregistrement (s)
    pub time: f64,
    /// durée de l'extrait dans l'enregistrement (s)
    pub length: f64,
    pub score: f64,
    /// durée enregistrée / durée d'origine
    pub speed: f64,
}

/// Seuils validés : extrait présent ≥ 0,54 / netteté ≥ 0,13 ; absent ≤ 0,33 / ≤ 0,04.
const MIN_SCORE: f64 = 0.4;
const MIN_MARGIN: f64 = 0.08;

/// Cherche un extrait (mono) dans l'enregistrement.
pub fn anchor(recording: &Chroma, preview: &[f32], sample_rate: u32) -> Option<Anchor> {
    let found = locate(recording, &chroma(preview, sample_rate))?;
    (found.score >= MIN_SCORE && found.margin >= MIN_MARGIN).then(|| Anchor {
        time: found.time,
        length: preview.len() as f64 / f64::from(sample_rate) * found.speed,
        score: found.score,
        speed: found.speed,
    })
}

/// Vitesse de la platine : médiane des mesures sur les extraits reconnus.
pub fn turntable_speed(anchors: &[Option<Anchor>]) -> Option<f64> {
    let mut speeds: Vec<f64> = anchors.iter().flatten().map(|a| a.speed).collect();
    speeds.sort_by(f64::total_cmp);
    speeds.get(speeds.len() / 2).copied()
}

/// Les extraits doivent apparaître dans l'ordre des pistes sans se chevaucher : on garde les
/// plus sûrs et on écarte ceux qui les contredisent.
pub fn consistent(anchors: &[Option<Anchor>]) -> Vec<Option<Anchor>> {
    let mut kept: Vec<Option<Anchor>> = vec![None; anchors.len()];
    let mut order: Vec<(usize, Anchor)> = anchors.iter().enumerate().filter_map(|(i, a)| a.map(|a| (i, a))).collect();
    order.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
    for (i, a) in order {
        let ok = kept.iter().enumerate().all(|(j, b)| {
            b.is_none_or(|b| {
                !((j < i && b.time + b.length * 0.9 > a.time) || (j > i && a.time + a.length * 0.9 > b.time))
            })
        });
        if ok {
            kept[i] = Some(a);
        }
    }
    kept
}
