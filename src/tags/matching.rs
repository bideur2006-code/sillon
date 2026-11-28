//! Associe chaque fichier à une piste de l'album, à partir du titre (tags ou nom du fichier),
//! de la durée et du numéro. Le choix est global : une piste = un fichier.

use super::album::AlbumTrack;
use crate::text;
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct Clues {
    /// nom du fichier avec extension
    pub name: String,
    pub title: String,
    pub duration: f64,
    pub track: String,
    pub disc: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Match {
    pub track: Option<usize>,
    pub sure: bool,
}

pub fn normalize(s: &str) -> String {
    let folded = text::fold(s).replace('&', " and ");
    // « feat. X » ne distingue pas un titre
    let mut kept = String::new();
    let mut featuring = false;
    for token in folded.split_inclusive(|c: char| !c.is_alphanumeric()) {
        let word = token.trim_end_matches(|c: char| !c.is_alphanumeric());
        if ["feat", "ft", "featuring"].contains(&word) {
            featuring = true;
        }
        if !featuring {
            kept += token;
        } else if token.contains([')', ']', '(', '[']) {
            featuring = false;
            kept.push(' ');
        }
    }
    text::words(&kept)
}

fn bigrams(s: &str) -> HashMap<(char, char), usize> {
    let flat: Vec<char> = std::iter::once(' ').chain(s.chars()).chain(std::iter::once(' ')).collect();
    let mut out = HashMap::new();
    for w in flat.windows(2) {
        *out.entry((w[0], w[1])).or_default() += 1;
    }
    out
}

/// Ressemblance de deux textes, de 0 à 1.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (x, y) = (normalize(a), normalize(b));
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    if x == y {
        return 1.0;
    }
    let (gx, gy) = (bigrams(&x), bigrams(&y));
    let common: usize = gx.iter().map(|(g, &n)| n.min(gy.get(g).copied().unwrap_or(0))).sum();
    (2 * common) as f64 / (x.chars().count() + y.chars().count() + 2) as f64
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

fn digits(s: &str) -> usize {
    s.chars().take_while(char::is_ascii_digit).count()
}

/// « 1-03 - Titre.flac » → (disque 1, piste 3)
pub fn number_from_name(name: &str) -> (Option<u32>, Option<u32>) {
    let base = stem(name).trim_start();
    let ends = |rest: &str| rest.chars().next().is_none_or(|c| c.is_whitespace() || "._)-".contains(c));
    if digits(base) == 1 {
        if let Some(rest) = base[1..].trim_start().strip_prefix(['-', '.']) {
            let rest = rest.trim_start();
            if digits(rest) == 2 && ends(&rest[2..]) {
                return (base[..1].parse().ok(), rest[..2].parse().ok());
            }
        }
    }
    let lower = base.to_ascii_lowercase();
    let skip = ["track", "piste"].iter().find(|p| lower.starts_with(**p)).map_or(0, |p| p.len());
    let rest = base[skip..].trim_start();
    let n = digits(rest);
    if (1..=2).contains(&n) && ends(&rest[n..]) {
        return (None, rest[..n].parse().ok());
    }
    (None, None)
}

/// Titres possibles tirés d'un nom de fichier : entier, sans numéro, dernière partie.
pub fn titles_from_name(name: &str) -> Vec<String> {
    let base = stem(name).replace('_', " ");
    let mut bare = base.trim_start();
    let n = digits(bare);
    if (1..=3).contains(&n) {
        let mut rest = &bare[n..];
        // « 1-03 »
        if let Some(r) = rest.strip_prefix(['-', '.']) {
            if digits(r) > 0 {
                rest = &r[digits(r)..];
            }
        }
        let trimmed = rest.trim_start().trim_start_matches(['-', '.', ')']);
        if trimmed.starts_with(char::is_whitespace) || (rest.starts_with(char::is_whitespace) && !trimmed.is_empty()) {
            bare = trimmed.trim_start();
        }
    }
    let last = bare.rsplit(" - ").next().unwrap_or(bare);
    let mut out: Vec<String> = Vec::new();
    for title in [base.as_str(), bare, last] {
        let title = title.trim().to_owned();
        if !out.contains(&title) {
            out.push(title);
        }
    }
    out
}

fn is_generic(s: &str) -> bool {
    let n = normalize(s);
    let rest = ["track", "piste", "titre", "audio", "rec", "unknown", "sans titre"]
        .iter()
        .find_map(|p| n.strip_prefix(p))
        .unwrap_or(&n);
    rest.chars().all(|c| c.is_ascii_digit() || c == ' ')
}

pub fn score(file: &Clues, track: &AlbumTrack) -> (f64, bool) {
    let mut titles = vec![file.title.clone()];
    titles.extend(titles_from_name(&file.name));
    let title = titles
        .iter()
        .filter(|t| !t.is_empty() && !is_generic(t))
        .map(|t| similarity(t, &track.title))
        .reduce(f64::max);
    let duration = track
        .duration
        .filter(|_| file.duration > 0.0)
        .map(|d| (1.0 - ((file.duration - d).abs() - 2.0).max(0.0) / 20.0).max(0.0));
    let (name_disc, name_track) = number_from_name(&file.name);
    let n = file.track.parse::<u32>().ok().filter(|&n| n > 0).or(name_track);
    let d = file.disc.parse::<u32>().ok().filter(|&d| d > 0).or(name_disc);
    let number =
        n.map(|n| if n == track.number && d.is_none_or(|d| d == track.disc) { 1.0 } else { 0.0 });

    let (mut sum, mut weight) = (0.0, 0.0);
    for (value, w) in [(title, 0.6), (duration, 0.25), (number, 0.15)] {
        if let Some(v) = value {
            sum += v * w;
            weight += w;
        }
    }
    let total = if weight > 0.0 { sum / weight } else { 0.0 };
    let sure = total >= 0.75
        && (title.is_some_and(|t| t >= 0.8) || (duration.is_some_and(|d| d >= 0.9) && number == Some(1.0)));
    (total, sure)
}

/// Algorithme hongrois : pour chaque ligne, la colonne qui maximise le total.
pub fn assign(weights: &[Vec<f64>]) -> Vec<Option<usize>> {
    let rows = weights.len();
    let cols = weights.first().map_or(0, Vec::len);
    let n = rows.max(cols);
    let cost = |i: usize, j: usize| -weights.get(i).and_then(|r| r.get(j)).copied().unwrap_or(0.0);
    let mut u = vec![0.0; n + 1];
    let mut v = vec![0.0; n + 1];
    let mut owner = vec![0usize; n + 1];
    let mut way = vec![0usize; n + 1];
    for i in 1..=n {
        owner[0] = i;
        let mut j0 = 0;
        let mut min = vec![f64::INFINITY; n + 1];
        let mut used = vec![false; n + 1];
        loop {
            used[j0] = true;
            let i0 = owner[j0];
            let mut delta = f64::INFINITY;
            let mut j1 = 0;
            for j in 1..=n {
                if used[j] {
                    continue;
                }
                let c = cost(i0 - 1, j - 1) - u[i0] - v[j];
                if c < min[j] {
                    min[j] = c;
                    way[j] = j0;
                }
                if min[j] < delta {
                    delta = min[j];
                    j1 = j;
                }
            }
            for j in 0..=n {
                if used[j] {
                    u[owner[j]] += delta;
                    v[j] -= delta;
                } else {
                    min[j] -= delta;
                }
            }
            j0 = j1;
            if owner[j0] == 0 {
                break;
            }
        }
        while j0 != 0 {
            let j1 = way[j0];
            owner[j0] = owner[j1];
            j0 = j1;
        }
    }
    let mut out = vec![None; rows];
    for j in 1..=n {
        if owner[j] >= 1 && owner[j] <= rows && j <= cols {
            out[owner[j] - 1] = Some(j - 1);
        }
    }
    out
}

/// En dessous de ce score, on préfère ne rien proposer.
const MINIMUM: f64 = 0.45;

pub fn match_files(files: &[Clues], tracks: &[AlbumTrack]) -> Vec<Match> {
    let scores: Vec<Vec<(f64, bool)>> = files.iter().map(|f| tracks.iter().map(|t| score(f, t)).collect()).collect();
    // le très petit bonus départage les égalités en suivant l'ordre des fichiers
    let weights: Vec<Vec<f64>> = scores
        .iter()
        .enumerate()
        .map(|(i, row)| {
            row.iter()
                .enumerate()
                .map(|(j, s)| if s.0 >= MINIMUM { s.0 + 0.001 / (1.0 + i.abs_diff(j) as f64) } else { 0.0 })
                .collect()
        })
        .collect();
    let chosen = assign(&weights);
    (0..files.len())
        .map(|i| match chosen.get(i).copied().flatten() {
            Some(j) if weights[i][j] > 0.0 => Match { track: Some(j), sure: scores[i][j].1 },
            _ => Match { track: None, sure: false },
        })
        .collect()
}
