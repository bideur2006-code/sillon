//! Recherche sans compte : MusicBrainz sert d'index pour retrouver la fiche Discogs liée,
//! avec repli sur les données MusicBrainz.

use crate::discogs::{self, Artist, Format, Identifier, Label, Picture, RawTrack, Release};
use crate::http::{self, NetError};
use crate::tracklist::{build_sides, complete_durations, flatten};
use serde::Deserialize;
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

const API: &str = "https://musicbrainz.org/ws/2";
const CAA: &str = "https://coverartarchive.org/release";
const VINYL_FORMATS: &str = r#"format:(vinyl OR "12\" vinyl" OR "7\" vinyl" OR "10\" vinyl")"#;

/// MusicBrainz demande au plus une requête par seconde.
fn get<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, NetError> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    for attempt in 1..=5u64 {
        {
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(t) = *last {
                sleep(Duration::from_millis(1100).saturating_sub(t.elapsed()));
            }
            *last = Some(Instant::now());
        }
        match http::json(&format!("{API}{path}"), None) {
            Err(NetError::RateLimit) => sleep(Duration::from_secs(attempt)),
            result => return result,
        }
    }
    Err(NetError::RateLimit)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Credit {
    name: String,
    joinphrase: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Recording {
    isrcs: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
struct MbTrack {
    number: Option<String>,
    title: String,
    length: Option<f64>,
    artist_credit: Option<Vec<Credit>>,
    recording: Option<Recording>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
struct Medium {
    format: Option<String>,
    discs: Option<Vec<DiscRef>>,
    track_count: Option<u32>,
    tracks: Option<Vec<MbTrack>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DiscRef {
    id: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Named {
    name: String,
    count: i64,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
struct LabelInfo {
    catalog_number: Option<String>,
    label: Option<Named>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Url {
    resource: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Relation {
    #[serde(rename = "type")]
    kind: String,
    url: Option<Url>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CoverArt {
    front: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Group {
    genres: Option<Vec<Named>>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
struct MbRelease {
    id: String,
    title: String,
    date: Option<String>,
    country: Option<String>,
    barcode: Option<String>,
    artist_credit: Vec<Credit>,
    media: Vec<Medium>,
    label_info: Option<Vec<LabelInfo>>,
    relations: Option<Vec<Relation>>,
    cover_art_archive: Option<CoverArt>,
    genres: Option<Vec<Named>>,
    release_group: Option<Group>,
}

fn is_vinyl(m: &Medium) -> bool {
    let f = m.format.as_deref().unwrap_or("").to_lowercase();
    ["vinyl", "acetate", "flexi"].iter().any(|v| f.contains(v))
}

fn credit(list: &[Credit]) -> String {
    let joined: String = list.iter().map(|a| a.name.clone() + a.joinphrase.as_deref().unwrap_or("")).collect();
    joined.trim().to_owned()
}

fn artists(list: &[Credit]) -> Vec<Artist> {
    list.iter()
        .map(|a| Artist {
            name: a.name.clone(),
            anv: String::new(),
            join: a.joinphrase.as_deref().unwrap_or("").trim().to_owned(),
        })
        .collect()
}

fn year(date: &Option<String>) -> Option<u32> {
    date.as_deref()?.get(..4)?.parse().ok()
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub mbid: String,
    pub title: String,
    /// année · pays · supports
    pub details: String,
    /// label · référence
    pub label: String,
    pub thumb: String,
    pub track_count: u32,
}

/// Requête de recherche : chaque mot doit être dans l'artiste ou dans le titre.
pub fn search_query(text: &str, vinyl_only: bool) -> Option<String> {
    let words: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’'))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect();
    if words.is_empty() {
        return None;
    }
    let mut query =
        words.iter().map(|w| format!("(artist:{w} OR release:{w})")).collect::<Vec<_>>().join(" AND ");
    if vinyl_only {
        query += " AND ";
        query += VINYL_FORMATS;
    }
    Some(query)
}

fn dotted(parts: &[Option<String>]) -> String {
    parts.iter().flatten().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(" · ")
}

/// Recherche d'albums ; `vinyl_only` limite aux vinyles (découpe), sinon tous les supports.
pub fn search(text: &str, vinyl_only: bool) -> Result<Vec<Hit>, NetError> {
    #[derive(Deserialize)]
    struct Page {
        releases: Vec<MbRelease>,
    }
    let Some(query) = search_query(text, vinyl_only) else { return Ok(Vec::new()) };
    let page: Page = get(&format!("/release/?query={}&fmt=json&limit=60", http::encode(&query)))?;
    Ok(page
        .releases
        .into_iter()
        .filter(|x| !vinyl_only || x.media.iter().any(is_vinyl))
        .map(|x| {
            let mut formats: Vec<(String, u32)> = Vec::new();
            for m in &x.media {
                let name = m.format.clone().unwrap_or_else(|| "?".into());
                match formats.iter_mut().find(|f| f.0 == name) {
                    Some(f) => f.1 += 1,
                    None => formats.push((name, 1)),
                }
            }
            let formats = formats
                .iter()
                .map(|(f, n)| if *n > 1 { format!("{n}×{f}") } else { f.clone() })
                .collect::<Vec<_>>()
                .join(", ");
            let label = x.label_info.as_ref().and_then(|l| l.first());
            Hit {
                title: format!("{} – {}", credit(&x.artist_credit), x.title),
                details: dotted(&[year(&x.date).map(|y| y.to_string()), x.country.clone(), Some(formats)]),
                label: dotted(&[
                    label.and_then(|l| l.label.as_ref()).map(|l| l.name.clone()),
                    label.and_then(|l| l.catalog_number.clone()),
                ]),
                thumb: format!("{CAA}/{}/front-250", x.id),
                track_count: x.media.iter().filter_map(|m| m.track_count).sum(),
                mbid: x.id,
            }
        })
        .collect())
}

pub struct Lookup {
    pub release: Release,
    pub discogs_id: Option<u64>,
}

/// Fiche MusicBrainz → lien Discogs + données au format Discogs.
pub fn parse_lookup(json: &[u8], vinyl_only: bool) -> Result<Lookup, NetError> {
    let x: MbRelease = serde_json::from_slice(json).map_err(|_| NetError::Network)?;
    Ok(convert(x, vinyl_only))
}

fn convert(x: MbRelease, vinyl_only: bool) -> Lookup {
    let discogs_id = x
        .relations
        .iter()
        .flatten()
        .filter(|r| r.kind == "discogs")
        .filter_map(|r| r.url.as_ref())
        .find_map(|u| match discogs::parse_url(&u.resource) {
            Some(discogs::Link::Release(id)) => Some(id),
            _ => None,
        });
    let cover = x.cover_art_archive.as_ref().filter(|c| c.front).map(|_| format!("{CAA}/{}/front-1200", x.id));

    let any_vinyl = x.media.iter().any(is_vinyl);
    let media: Vec<&Medium> = x.media.iter().filter(|m| !(vinyl_only && any_vinyl) || is_vinyl(m)).collect();
    let album_credit = credit(&x.artist_credit);
    let mut tracklist = Vec::new();
    for (k, medium) in media.iter().enumerate() {
        for t in medium.tracks.iter().flatten() {
            let list = t.artist_credit.as_deref().unwrap_or(&[]);
            let track_credit = credit(list);
            tracklist.push(RawTrack {
                position: t.number.clone().unwrap_or_default(),
                kind: "track".into(),
                title: t.title.clone(),
                duration: t
                    .length
                    .filter(|&l| l > 0.0)
                    .map(|ms| {
                        let s = (ms / 1000.0).round() as u64;
                        format!("{}:{:02}", s / 60, s % 60)
                    })
                    .unwrap_or_default(),
                artists: if !track_credit.is_empty() && track_credit != album_credit { artists(list) } else { Vec::new() },
                disc: Some(k as u32 + 1),
                isrc: t.recording.as_ref().and_then(|r| r.isrcs.as_ref()?.first().cloned()).unwrap_or_default(),
                ..Default::default()
            });
        }
    }
    let mut genres: Vec<&Named> =
        x.genres.iter().flatten().chain(x.release_group.iter().flat_map(|g| g.genres.iter().flatten())).collect();
    genres.sort_by_key(|g| -g.count);
    let capitalize = |s: &str| {
        s.split(' ')
            .map(|w| {
                let mut c = w.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let release = Release {
        title: x.title.clone(),
        year: year(&x.date),
        artists: artists(&x.artist_credit),
        genres: genres.first().map(|g| vec![capitalize(&g.name)]).unwrap_or_default(),
        tracklist,
        uri: format!("https://musicbrainz.org/release/{}", x.id),
        formats: vec![Format {
            name: if media.iter().any(|m| is_vinyl(m)) {
                "Vinyl".into()
            } else {
                media.first().and_then(|m| m.format.clone()).unwrap_or_default()
            },
            qty: media.len().max(1).to_string(),
        }],
        cover_candidates: cover.iter().cloned().collect(),
        images: cover
            .iter()
            .map(|c| Picture { kind: "primary".into(), uri: c.clone(), uri150: format!("{CAA}/{}/front-250", x.id) })
            .collect(),
        labels: x
            .label_info
            .iter()
            .flatten()
            .filter_map(|l| {
                l.label.as_ref().map(|n| Label {
                    name: n.name.clone(),
                    catno: l.catalog_number.clone().unwrap_or_default(),
                })
            })
            .collect(),
        identifiers: x
            .barcode
            .iter()
            .filter(|b| !b.is_empty())
            .map(|b| Identifier { kind: "Barcode".into(), value: b.clone() })
            .collect(),
        mbid: x.id.clone(),
        from_musicbrainz: true,
        ..Default::default()
    };
    Lookup { release, discogs_id }
}

pub fn lookup(mbid: &str, vinyl_only: bool) -> Result<Lookup, NetError> {
    let x: MbRelease = get(&format!(
        "/release/{}?inc=recordings+artist-credits+url-rels+labels+genres+release-groups+isrcs&fmt=json",
        http::encode(mbid)
    ))?;
    Ok(convert(x, vinyl_only))
}

/// Fiche MusicBrainz → fiche Discogs liée si elle existe (et contient des pistes), sinon les
/// données MusicBrainz.
pub fn release_from_mb(mbid: &str, vinyl_only: bool) -> Result<Release, NetError> {
    let found = lookup(mbid, vinyl_only)?;
    if let Some(id) = found.discogs_id {
        if let Ok(mut d) = discogs::release(id) {
            if !build_sides(&d).is_empty() {
                d.tracklist = complete_durations(&d.tracklist, &found.release.tracklist);
                d.cover_candidates = found.release.cover_candidates.clone();
                d.mbid = mbid.to_owned();
                // les codes ISRC viennent de MusicBrainz : repris si les listes se correspondent
                if flatten(&d.tracklist).len() == found.release.tracklist.len() {
                    d.mb_tracks = found.release.tracklist;
                }
                return Ok(d);
            }
        }
    }
    Ok(found.release)
}

/// « …musicbrainz.org/release/<uuid> » → uuid
pub fn parse_url(input: &str) -> Option<String> {
    let lower = input.to_ascii_lowercase();
    let at = lower.find("musicbrainz.org/release/")? + "musicbrainz.org/release/".len();
    let id = lower.get(at..at + 36)?;
    id.chars().all(|c| c.is_ascii_hexdigit() || c == '-').then(|| id.to_owned())
}

/// Fiche trouvée pour un CD : `disc` est le numéro du disque dans la fiche (1, 2…).
#[derive(Debug, Clone)]
pub struct DiscMatch {
    pub release: Release,
    pub disc: u32,
    pub disc_total: u32,
    /// vrai : l'identifiant du disque est enregistré sur la fiche (pas seulement la durée)
    pub exact: bool,
    pub hit: Hit,
}

/// Fiches d'un CD d'après son identifiant ; sinon recherche approchée par durées des pistes.
pub fn disc_lookup(disc_id: &str, toc: &str, track_count: usize) -> Result<Vec<DiscMatch>, NetError> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Page {
        releases: Vec<MbRelease>,
    }
    let page: Page = match get(&format!(
        "/discid/{}?toc={}&inc=artist-credits+recordings+labels+release-groups+isrcs+genres&fmt=json",
        http::encode(disc_id),
        toc
    )) {
        Err(NetError::NotFound) => Page::default(),
        other => other?,
    };
    let mut out: Vec<DiscMatch> = page
        .releases
        .into_iter()
        .filter_map(|x| {
            let exact = x.media.iter().position(|m| m.discs.iter().flatten().any(|d| d.id == disc_id));
            let index = exact.or_else(|| {
                x.media.iter().position(|m| m.track_count.or(m.tracks.as_ref().map(|t| t.len() as u32)) == Some(track_count as u32))
            })?;
            let disc_total = x.media.len() as u32;
            let label = x.label_info.as_ref().and_then(|l| l.first());
            let hit = Hit {
                mbid: x.id.clone(),
                title: format!("{} – {}", credit(&x.artist_credit), x.title),
                details: dotted(&[
                    year(&x.date).map(|y| y.to_string()),
                    x.country.clone(),
                    x.media.get(index).and_then(|m| m.format.clone()),
                ]),
                label: dotted(&[
                    label.and_then(|l| l.label.as_ref()).map(|l| l.name.clone()),
                    label.and_then(|l| l.catalog_number.clone()),
                ]),
                thumb: if x.cover_art_archive.as_ref().is_some_and(|c| c.front) {
                    format!("{CAA}/{}/front-250", x.id)
                } else {
                    String::new()
                },
                track_count: x.media.get(index).and_then(|m| m.track_count).unwrap_or(0),
            };
            Some(DiscMatch { release: convert(x, false).release, disc: index as u32 + 1, disc_total, exact: exact.is_some(), hit })
        })
        .collect();
    // les fiches qui portent l'identifiant du disque d'abord
    out.sort_by_key(|m| !m.exact);
    Ok(out)
}

/// Sans token Discogs : un lien Discogs est converti en fiche MusicBrainz grâce aux liens
/// que MusicBrainz enregistre vers Discogs.
pub fn release_from_discogs_link(link: &discogs::Link, vinyl_only: bool) -> Result<Release, NetError> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Target {
        id: String,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct UrlRelation {
        release: Option<Target>,
        release_group: Option<Target>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct UrlEntity {
        relations: Vec<UrlRelation>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Releases {
        releases: Vec<MbRelease>,
    }
    let (url, inc) = match link {
        discogs::Link::Release(id) => (format!("https://www.discogs.com/release/{id}"), "release-rels"),
        discogs::Link::Master(id) => (format!("https://www.discogs.com/master/{id}"), "release-group-rels"),
    };
    let entity: UrlEntity = get(&format!("/url?resource={}&inc={inc}&fmt=json", http::encode(&url)))?;
    if let Some(r) = entity.relations.iter().find_map(|r| r.release.as_ref()) {
        return Ok(lookup(&r.id, vinyl_only)?.release);
    }
    let group = entity.relations.iter().find_map(|r| r.release_group.as_ref()).ok_or(NetError::NotFound)?;
    // un « master » : une édition du groupe, vinyle de préférence
    let page: Releases = get(&format!("/release?release-group={}&inc=media&limit=100&fmt=json", http::encode(&group.id)))?;
    let chosen = page
        .releases
        .iter()
        .find(|x| !vinyl_only || x.media.iter().any(is_vinyl))
        .or(page.releases.first())
        .ok_or(NetError::NotFound)?;
    Ok(lookup(&chosen.id, vinyl_only)?.release)
}
