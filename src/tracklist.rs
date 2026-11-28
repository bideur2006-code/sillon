//! Pistes d'un album rangées par faces et par disques.

use crate::discogs::{join_artists, RawTrack, Release};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// position normalisée : « A1 », « B3 »…
    pub position: String,
    pub title: String,
    pub artist: String,
    /// secondes, None si inconnue
    pub duration: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Side {
    pub letter: String,
    pub disc: u32,
    pub tracks: Vec<Track>,
    /// faces devinées : la fiche numérote 1, 2, 3… sans lettres
    pub estimated: bool,
}

impl Side {
    pub fn known(&self) -> bool {
        self.tracks.iter().all(|t| t.duration.is_some())
    }
    pub fn length(&self) -> f64 {
        self.tracks.iter().filter_map(|t| t.duration).sum()
    }
}

pub fn parse_duration(d: &str) -> Option<f64> {
    if d.trim().is_empty() {
        return None;
    }
    let mut seconds = 0.0;
    for part in d.trim().split(':') {
        let v: f64 = if part.trim().is_empty() { 0.0 } else { part.trim().parse().ok()? };
        seconds = seconds * 60.0 + v;
    }
    (seconds > 0.0).then_some(seconds)
}

fn format_duration(seconds: f64) -> String {
    let s = seconds.round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// « A1 », « A-1 », « A », « 1-A1 », « A1a », « AA2 » (face AA) → (face, numéro)
pub fn parse_position(position: &str) -> Option<(String, Option<u32>)> {
    let upper = position.trim().to_ascii_uppercase();
    let mut s = upper.as_str();
    // préfixe « 1- » ou « 2. »
    let digits = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 {
        let rest = s[digits..].trim_start();
        s = rest.strip_prefix(['-', '.'])?.trim_start();
    }
    let mut chars = s.chars();
    let letter = chars.next().filter(char::is_ascii_uppercase)?;
    let mut side = letter.to_string();
    s = &s[1..];
    if s.starts_with(letter) {
        side.push(letter);
        s = &s[1..];
    }
    s = s.trim_start();
    if let Some(rest) = s.strip_prefix(['-', '.']) {
        s = rest.trim_start();
    }
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    Some((side, s[..end].parse().ok()))
}

/// « A1a » → (« A1 », vrai) si la position désigne une sous-piste.
fn sub_track_base(position: &str) -> Option<&str> {
    let last = position.chars().last()?;
    if !last.is_ascii_alphabetic() {
        return None;
    }
    let base = &position[..position.len() - 1];
    base.chars().last()?.is_ascii_digit().then_some(base)
}

/// Liste plate des pistes : un « index » (morceau à sous-parties) compte pour une piste.
pub fn flatten(list: &[RawTrack]) -> Vec<RawTrack> {
    let mut out: Vec<RawTrack> = Vec::new();
    for t in list {
        match t.kind.as_str() {
            "heading" => continue,
            "index" => {
                let durations: Option<Vec<f64>> = t.sub_tracks.iter().map(|s| parse_duration(&s.duration)).collect();
                let mut merged = t.clone();
                merged.kind = "track".into();
                if merged.position.is_empty() {
                    merged.position = t.sub_tracks.first().map(|s| s.position.clone()).unwrap_or_default();
                }
                if merged.duration.is_empty() {
                    if let Some(total) = durations.map(|d| d.iter().sum::<f64>()).filter(|&s| s > 0.0) {
                        merged.duration = format_duration(total);
                    }
                }
                out.push(merged);
                continue;
            }
            _ => {}
        }
        // sous-pistes « A1a, A1b » sans index : fusionnées dans A1
        if let (Some(previous), Some(base)) = (out.last_mut(), sub_track_base(&t.position)) {
            let previous_base = sub_track_base(&previous.position).unwrap_or(&previous.position);
            if previous_base == base {
                let total = parse_duration(&previous.duration).zip(parse_duration(&t.duration));
                previous.title = format!("{} / {}", previous.title, t.title);
                previous.position = base.to_owned();
                previous.duration = total.map(|(a, b)| format_duration(a + b)).unwrap_or_default();
                continue;
            }
        }
        out.push(t.clone());
    }
    out
}

/// Nombre de faces d'après le format (« 2 × Vinyl » → 4 faces).
fn side_count(release: &Release) -> usize {
    let discs: usize = release
        .formats
        .iter()
        .filter(|f| {
            let n = f.name.to_lowercase();
            ["vinyl", "acetate", "lathe", "flexi"].iter().any(|v| n.contains(v))
        })
        .map(|f| f.qty.parse().ok().filter(|&q| q > 0).unwrap_or(1))
        .sum();
    (discs * 2).max(2)
}

/// Découpe une liste de pistes en `count` faces consécutives aussi équilibrées que possible
/// (en durée si connue, sinon en nombre) — c'est ainsi qu'un disque est gravé.
fn split_into_sides(tracks: &[Track], count: usize) -> Vec<Vec<Track>> {
    let n = tracks.len();
    let count = count.min(n);
    let known = tracks.iter().all(|t| t.duration.is_some());
    let mut prefix = vec![0.0];
    for t in tracks {
        let weight = if known { t.duration.unwrap_or(1.0) } else { 1.0 };
        prefix.push(prefix[prefix.len() - 1] + weight);
    }
    let target = prefix[n] / count as f64;
    let mut cost = vec![vec![f64::INFINITY; n + 1]; count + 1];
    let mut from = vec![vec![0usize; n + 1]; count + 1];
    cost[0][0] = 0.0;
    for k in 1..=count {
        for i in k..=n {
            for j in k - 1..i {
                let c = cost[k - 1][j] + (prefix[i] - prefix[j] - target).powi(2);
                if c < cost[k][i] {
                    cost[k][i] = c;
                    from[k][i] = j;
                }
            }
        }
    }
    let mut limits = vec![n];
    let mut i = n;
    for k in (1..=count).rev() {
        i = from[k][i];
        limits.push(i);
    }
    limits.reverse();
    limits.windows(2).map(|w| tracks[w[0]..w[1]].to_vec()).collect()
}

fn sides_from_groups(groups: Vec<Vec<Track>>) -> Vec<Side> {
    groups
        .into_iter()
        .enumerate()
        .map(|(i, mut tracks)| {
            let letter = if i < 26 { char::from(b'A' + i as u8).to_string() } else { format!("S{}", i + 1) };
            for (k, t) in tracks.iter_mut().enumerate() {
                t.position = format!("{letter}{}", k + 1);
            }
            Side { letter, disc: i as u32 / 2 + 1, tracks, estimated: true }
        })
        .collect()
}

/// Faces estimées : déplace une piste à travers la frontière entre la face `b` et `b + 1`.
/// `to_previous` : la première piste de b+1 passe sur b ; sinon la dernière de b passe sur b+1.
pub fn shift_boundary(sides: &[Side], b: usize, to_previous: bool) -> Vec<Side> {
    let mut groups: Vec<Vec<Track>> = sides.iter().map(|s| s.tracks.clone()).collect();
    let source = if to_previous { b + 1 } else { b };
    if groups.get(b + 1).is_none() || groups[source].len() <= 1 {
        return sides.to_vec();
    }
    if to_previous {
        let t = groups[b + 1].remove(0);
        groups[b].push(t);
    } else if let Some(t) = groups[b].pop() {
        groups[b + 1].insert(0, t);
    }
    sides_from_groups(groups)
}

pub fn build_sides(release: &Release) -> Vec<Side> {
    let album_artist = join_artists(&release.artists);
    let mut by_side: BTreeMap<String, Vec<(u32, Track)>> = BTreeMap::new();
    let mut all = Vec::new();
    for t in flatten(&release.tracklist) {
        let artist = Some(join_artists(&t.artists)).filter(|a| !a.is_empty()).unwrap_or_else(|| album_artist.clone());
        let track = Track {
            position: t.position.clone(),
            title: t.title.clone(),
            artist,
            duration: parse_duration(&t.duration),
        };
        all.push(track.clone());
        if let Some((side, number)) = parse_position(&t.position) {
            let list = by_side.entry(side.clone()).or_default();
            let n = number.unwrap_or(list.len() as u32 + 1);
            list.push((n, Track { position: format!("{side}{n}"), ..track }));
        }
    }
    if by_side.is_empty() {
        if all.is_empty() {
            return Vec::new();
        }
        return sides_from_groups(split_into_sides(&all, side_count(release)));
    }
    by_side
        .into_iter()
        .enumerate()
        .map(|(i, (letter, tracks))| Side {
            letter,
            disc: i as u32 / 2 + 1,
            tracks: tracks.into_iter().map(|(_, t)| t).collect(),
            estimated: false,
        })
        .collect()
}

pub fn disc_count(sides: &[Side]) -> u32 {
    sides.iter().map(|s| s.disc).max().unwrap_or(1).max(1)
}

/// Complète les durées absentes avec une autre source, piste par piste quand les positions
/// (A1, B2…) correspondent.
pub fn complete_durations(target: &[RawTrack], source: &[RawTrack]) -> Vec<RawTrack> {
    let key = |p: &str| parse_position(p).map(|(s, n)| format!("{s}{}", n.unwrap_or(1)));
    let known: BTreeMap<String, &str> = source
        .iter()
        .filter(|t| parse_duration(&t.duration).is_some())
        .filter_map(|t| key(&t.position).map(|k| (k, t.duration.as_str())))
        .collect();
    target
        .iter()
        .map(|t| {
            let mut t = t.clone();
            if t.kind == "track" && parse_duration(&t.duration).is_none() {
                if let Some(d) = key(&t.position).and_then(|k| known.get(&k)) {
                    t.duration = (*d).to_owned();
                }
            }
            t
        })
        .collect()
}

/// Complète les durées manquantes d'une face avec celles d'une autre édition.
pub fn fill_durations(target: &mut Side, other: &[Side]) -> bool {
    let Some(o) = other.iter().find(|s| s.letter == target.letter) else { return false };
    if o.tracks.len() != target.tracks.len() || !o.known() {
        return false;
    }
    for (t, source) in target.tracks.iter_mut().zip(&o.tracks) {
        t.duration = t.duration.or(source.duration);
    }
    true
}
