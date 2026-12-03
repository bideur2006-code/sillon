//! Fiches d'albums au format Discogs (les fiches MusicBrainz sont converties vers ce format).

use crate::http::{self, NetError};
use serde::{Deserialize, Deserializer};

const API: &str = "https://api.discogs.com";

fn null_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Artist {
    #[serde(deserialize_with = "null_default")]
    pub name: String,
    #[serde(deserialize_with = "null_default")]
    pub anv: String,
    #[serde(deserialize_with = "null_default")]
    pub join: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RawTrack {
    #[serde(deserialize_with = "null_default")]
    pub position: String,
    /// « track », « heading » ou « index »
    #[serde(rename = "type_", deserialize_with = "null_default")]
    pub kind: String,
    #[serde(deserialize_with = "null_default")]
    pub title: String,
    #[serde(deserialize_with = "null_default")]
    pub duration: String,
    #[serde(deserialize_with = "null_default")]
    pub artists: Vec<Artist>,
    #[serde(deserialize_with = "null_default")]
    pub sub_tracks: Vec<RawTrack>,
    /// numéro du disque quand la source le donne (MusicBrainz)
    pub disc: Option<u32>,
    #[serde(deserialize_with = "null_default")]
    pub isrc: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Picture {
    #[serde(rename = "type", deserialize_with = "null_default")]
    pub kind: String,
    #[serde(deserialize_with = "null_default")]
    pub uri: String,
    #[serde(deserialize_with = "null_default")]
    pub uri150: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Format {
    #[serde(deserialize_with = "null_default")]
    pub name: String,
    #[serde(deserialize_with = "null_default")]
    pub qty: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Label {
    #[serde(deserialize_with = "null_default")]
    pub name: String,
    #[serde(deserialize_with = "null_default")]
    pub catno: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Identifier {
    #[serde(rename = "type", deserialize_with = "null_default")]
    pub kind: String,
    #[serde(deserialize_with = "null_default")]
    pub value: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Release {
    /// identifiant Discogs (0 pour une fiche MusicBrainz)
    pub id: u64,
    #[serde(deserialize_with = "null_default")]
    pub title: String,
    pub year: Option<u32>,
    #[serde(deserialize_with = "null_default")]
    pub artists: Vec<Artist>,
    #[serde(deserialize_with = "null_default")]
    pub genres: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub styles: Vec<String>,
    pub master_id: Option<u64>,
    #[serde(deserialize_with = "null_default")]
    pub tracklist: Vec<RawTrack>,
    #[serde(deserialize_with = "null_default")]
    pub images: Vec<Picture>,
    #[serde(deserialize_with = "null_default")]
    pub uri: String,
    #[serde(deserialize_with = "null_default")]
    pub formats: Vec<Format>,
    #[serde(deserialize_with = "null_default")]
    pub labels: Vec<Label>,
    #[serde(deserialize_with = "null_default")]
    pub identifiers: Vec<Identifier>,
    /// vrai : les données viennent de MusicBrainz
    #[serde(skip)]
    pub from_musicbrainz: bool,
    /// pochettes à essayer en premier (Cover Art Archive)
    #[serde(skip)]
    pub cover_candidates: Vec<String>,
    /// identifiant de la fiche MusicBrainz passée par la recherche
    #[serde(skip)]
    pub mbid: String,
    /// pistes MusicBrainz (même ordre) pour compléter une fiche Discogs avec les codes ISRC
    #[serde(skip)]
    pub mb_tracks: Vec<RawTrack>,
}

static SAVED_TOKEN: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// Token personnel enregistré dans les réglages (vide : aucun).
pub fn set_token(token: Option<&str>) {
    let value = token.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    *SAVED_TOKEN.write().unwrap_or_else(|e| e.into_inner()) = value;
}

/// Token personnel facultatif : variable d'environnement SILLON_DISCOGS_TOKEN, sinon réglages.
/// Depuis fin 2026, l'API Discogs refuse toute requête sans token.
fn token() -> Option<String> {
    std::env::var("SILLON_DISCOGS_TOKEN")
        .ok()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .or_else(|| SAVED_TOKEN.read().unwrap_or_else(|e| e.into_inner()).clone())
}

/// Vérifie un token : renvoie le nom du compte Discogs.
pub fn check_token(token: &str) -> Result<String, NetError> {
    #[derive(Deserialize)]
    struct Identity {
        username: String,
    }
    let auth = format!("Discogs token={}", token.trim());
    http::json::<Identity>(&format!("{API}/oauth/identity"), Some(&auth)).map(|i| i.username)
}

// clé de l'application Discogs, ajoutée seulement aux paquets des releases (voir build.rs)
include!(concat!(env!("OUT_DIR"), "/discogs_app.rs"));

fn unscramble(data: &[u8]) -> String {
    data.iter().enumerate().map(|(i, b)| char::from(b ^ (0xA5u8.wrapping_add((i as u8).wrapping_mul(31))))).collect()
}

/// En-tête d'identification : token personnel en priorité, sinon la clé de l'application.
fn authorization() -> Option<String> {
    if let Some(t) = token() {
        return Some(format!("Discogs token={t}"));
    }
    APP.map(|(key, secret)| format!("Discogs key={}, secret={}", unscramble(key), unscramble(secret)))
}

/// Vrai si Discogs peut être interrogé (token personnel ou clé de l'application).
pub fn has_token() -> bool {
    authorization().is_some()
}

/// Vrai si ce programme contient la clé de l'application Discogs.
pub fn has_app_key() -> bool {
    APP.is_some()
}

fn get<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, NetError> {
    http::json(&format!("{API}{path}"), authorization().as_deref())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SearchResult {
    pub id: u64,
    pub title: String,
    #[serde(deserialize_with = "null_default")]
    pub year: String,
    #[serde(deserialize_with = "null_default")]
    pub country: String,
    #[serde(deserialize_with = "null_default")]
    pub format: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub label: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub catno: String,
    #[serde(deserialize_with = "null_default")]
    pub thumb: String,
}

pub fn search(query: &str, vinyl_only: bool) -> Result<Vec<SearchResult>, NetError> {
    #[derive(Deserialize)]
    struct Page {
        results: Vec<SearchResult>,
    }
    let format = if vinyl_only { "&format=Vinyl" } else { "" };
    get::<Page>(&format!("/database/search?q={}&type=release&per_page=40{format}", http::encode(query)))
        .map(|p| p.results)
}

pub fn release(id: u64) -> Result<Release, NetError> {
    get(&format!("/releases/{id}"))
}

/// Pour un « master » : son édition principale.
pub fn release_from_master(id: u64) -> Result<Release, NetError> {
    #[derive(Deserialize)]
    struct Master {
        main_release: u64,
    }
    release(get::<Master>(&format!("/masters/{id}"))?.main_release)
}

/// Autres éditions vinyle du même album (pour récupérer des durées manquantes).
pub fn vinyl_versions(master_id: u64, max: usize) -> Result<Vec<u64>, NetError> {
    #[derive(Deserialize)]
    struct Version {
        id: u64,
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        major_formats: Option<Vec<String>>,
    }
    #[derive(Deserialize)]
    struct Page {
        versions: Vec<Version>,
    }
    let page: Page = get(&format!("/masters/{master_id}/versions?per_page=100"))?;
    let is_vinyl = |v: &Version| {
        let list = v.major_formats.clone().unwrap_or_else(|| v.format.clone().into_iter().collect());
        list.iter().any(|f| {
            let f = f.to_lowercase();
            f.contains("vinyl") || f.contains("lp")
        })
    };
    let (mut vinyl, rest): (Vec<Version>, Vec<Version>) = page.versions.into_iter().partition(is_vinyl);
    vinyl.extend(rest);
    Ok(vinyl.into_iter().take(max).map(|v| v.id).collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Release(u64),
    Master(u64),
}

fn leading_number(s: &str) -> Option<u64> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    s[..end].parse().ok()
}

/// Accepte une adresse Discogs (release ou master) ou un identifiant « [r123] ».
pub fn parse_url(input: &str) -> Option<Link> {
    let s = input.trim();
    let lower = s.to_ascii_lowercase();
    if let Some(at) = lower.find("discogs.com/") {
        let mut parts = lower[at + "discogs.com/".len()..].split('/').peekable();
        while let Some(part) = parts.next() {
            if part == "release" || part == "master" {
                let id = leading_number(parts.peek()?)?;
                return Some(if part == "release" { Link::Release(id) } else { Link::Master(id) });
            }
        }
        return None;
    }
    let digits = lower.trim_start_matches('[').trim_end_matches(']').trim_start_matches('r');
    (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
        .then(|| digits.parse().ok().map(Link::Release))
        .flatten()
}

/// Nom d'artiste sans le suffixe de désambiguïsation « (2) ».
pub fn clean_artist(name: &str) -> String {
    let n = name.trim();
    if let Some(open) = n.rfind('(') {
        let inside = &n[open + 1..];
        if inside.ends_with(')') && inside.len() > 1 && inside[..inside.len() - 1].chars().all(|c| c.is_ascii_digit()) {
            return n[..open].trim().to_owned();
        }
    }
    n.to_owned()
}

pub fn join_artists(list: &[Artist]) -> String {
    let mut out = String::new();
    for (i, a) in list.iter().enumerate() {
        out += &clean_artist(if a.anv.is_empty() { &a.name } else { &a.anv });
        if i + 1 < list.len() {
            match a.join.trim() {
                "" | "," => out += ", ",
                j => {
                    out += " ";
                    out += j;
                    out += " ";
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests_cle {
    #[test]
    fn cle_brouillee_relue() {
        let scramble = |s: &str| -> Vec<u8> {
            s.bytes().enumerate().map(|(i, b)| b ^ (0xA5u8.wrapping_add((i as u8).wrapping_mul(31)))).collect()
        };
        let long = "x".repeat(300);
        for s in ["abcKEY123", "SecretAvecChiffres0987", long.as_str()] {
            assert_eq!(super::unscramble(&scramble(s)), s);
        }
    }
}
