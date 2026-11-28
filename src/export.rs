//! Fichiers exportés après découpe : « Artiste/Album/01 - Titre.mp3 » + cover, tags ID3.

use crate::mp3::{cut_mp3, Mp3Index};
use crate::tracklist::{Side, Track};
use lofty::config::WriteOptions;
use lofty::id3::v2::Id3v2Tag;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::{ItemKey, Tag, TagExt, TagType};
use std::collections::HashSet;
use std::io::{self, Cursor, Write};

#[derive(Debug, Clone, Default)]
pub struct AlbumInfo {
    pub artist: String,
    pub album: String,
    pub year: String,
    pub genre: String,
    pub discs: u32,
}

/// Remplace les caractères interdits dans un nom de fichier (Windows, macOS, Linux).
pub fn sanitize(s: &str) -> String {
    let replaced: String = s
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .filter(|&c| c as u32 >= 32 || c.is_whitespace())
        .collect();
    let mut out = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    out = out.trim_end_matches(['.', ' ']).to_owned();
    // noms réservés par Windows
    let lower = out.to_ascii_lowercase();
    let reserved = ["con", "prn", "aux", "nul"].contains(&lower.as_str())
        || ["com", "lpt"].iter().any(|p| {
            lower.strip_prefix(p).is_some_and(|r| r.len() == 1 && r.chars().all(|c| c.is_ascii_digit()))
        });
    if reserved {
        out.insert(0, '_');
    }
    // les chemins trop longs posent problème sous Windows
    if out.chars().count() > 120 {
        out = out.chars().take(120).collect::<String>().trim().to_owned();
    }
    out
}

fn or_default(value: String, default: &str) -> String {
    if value.is_empty() {
        default.to_owned()
    } else {
        value
    }
}

/// « Artiste/Album »
pub fn album_folder(album: &AlbumInfo) -> String {
    format!(
        "{}/{}",
        or_default(sanitize(&album.artist), "Artiste inconnu"),
        or_default(sanitize(&album.album), "Album inconnu")
    )
}

/// Numéro de piste dans le disque : toutes les pistes de la face A, puis la B…
pub fn track_number_on_disc(sides: &[Side], side: &Side, track: &Track) -> (u32, u32) {
    let (mut number, mut total) = (0, 0);
    for s in sides.iter().filter(|s| s.disc == side.disc) {
        for t in &s.tracks {
            total += 1;
            if s.letter == side.letter && t.position == track.position {
                number = total;
            }
        }
    }
    if number == 0 {
        number = side.tracks.iter().position(|t| t.position == track.position).map_or(1, |i| i as u32 + 1);
        total = total.max(side.tracks.len() as u32);
    }
    (number, total)
}

/// « 01 - Titre.mp3 » (numéro sur tout le disque) ; plusieurs disques : « 1-01 - Titre.mp3 ».
pub fn track_file_names(album: &AlbumInfo, sides: &[Side], items: &[(&Side, &Track)]) -> Vec<String> {
    let mut seen = HashSet::new();
    items
        .iter()
        .map(|(side, track)| {
            let (n, _) = track_number_on_disc(sides, side, track);
            let prefix = if album.discs > 1 { format!("{}-{n:02}", side.disc) } else { format!("{n:02}") };
            let base = format!("{prefix} - {}", or_default(sanitize(&track.title), &track.position));
            let mut name = base.clone();
            let mut k = 2;
            while !seen.insert(name.to_lowercase()) {
                name = format!("{base} ({k})");
                k += 1;
            }
            name + ".mp3"
        })
        .collect()
}

/// « Artiste - Album - D1 A.zip » pour une face, « Artiste - Album - D1.zip » pour un disque.
pub fn zip_name(album: &AlbumInfo, parts: &[&Side]) -> String {
    let disc = parts.first().map_or(1, |s| s.disc);
    let which = if parts.len() == 1 { format!(" {}", parts[0].letter) } else { String::new() };
    sanitize(&format!("{} - {} - D{disc}{which}", album.artist, album.album)) + ".zip"
}

fn is_png(data: &[u8]) -> bool {
    data.starts_with(&[0x89, b'P'])
}

pub fn tag_mp3(
    audio: Vec<u8>,
    album: &AlbumInfo,
    cover: Option<&[u8]>,
    sides: &[Side],
    side: &Side,
    track: &Track,
) -> Result<Vec<u8>, String> {
    let (number, total) = track_number_on_disc(sides, side, track);
    let mut tag = Tag::new(TagType::Id3v2);
    let artist = if track.artist.is_empty() { &album.artist } else { &track.artist };
    for (key, value) in [
        (ItemKey::TrackTitle, track.title.clone()),
        (ItemKey::TrackArtist, artist.clone()),
        (ItemKey::AlbumArtist, album.artist.clone()),
        (ItemKey::AlbumTitle, album.album.clone()),
        (ItemKey::TrackNumber, number.to_string()),
        (ItemKey::TrackTotal, total.to_string()),
        (ItemKey::DiscNumber, side.disc.to_string()),
        (ItemKey::DiscTotal, album.discs.to_string()),
        (ItemKey::OriginalMediaType, "Vinyl".to_owned()),
        (ItemKey::RecordingDate, album.year.clone()),
        (ItemKey::Genre, album.genre.clone()),
    ] {
        if !value.is_empty() {
            tag.insert_text(key, value);
        }
    }
    if let Some(data) = cover {
        tag.push_picture(
            Picture::unchecked(data.to_vec())
                .pic_type(PictureType::CoverFront)
                .mime_type(if is_png(data) { MimeType::Png } else { MimeType::Jpeg })
                .description("Cover")
                .build(),
        );
    }
    // ID3v2.3 : lu partout, y compris par l'explorateur Windows
    let mut options = WriteOptions::default();
    options.use_id3v23(true);
    let mut out = Cursor::new(audio);
    Id3v2Tag::from(tag).save_to(&mut out, options).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Une face à exporter : son fichier, sa face et les temps (début, fin) de chaque piste.
pub struct ExportPart<'a> {
    pub index: &'a Mp3Index,
    pub side: &'a Side,
    pub segments: Vec<(f64, f64)>,
}

/// Un fichier prêt à écrire : chemin relatif et contenu.
pub struct OutFile {
    pub path: String,
    pub data: Vec<u8>,
}

pub fn build_files(
    parts: &[ExportPart],
    album: &AlbumInfo,
    cover: Option<&[u8]>,
    sides: &[Side],
) -> Result<Vec<OutFile>, String> {
    use rayon::prelude::*;
    let folder = album_folder(album);
    let all: Vec<(&ExportPart, &Track, (f64, f64))> = parts
        .iter()
        .flat_map(|p| p.side.tracks.iter().zip(&p.segments).map(move |(t, &s)| (p, t, s)))
        .collect();
    let items: Vec<(&Side, &Track)> = all.iter().map(|(p, t, _)| (p.side, *t)).collect();
    let names = track_file_names(album, sides, &items);
    // les pistes sont découpées et taguées en parallèle
    let mut out = all
        .par_iter()
        .zip(names.par_iter())
        .map(|((part, track, (start, end)), name)| {
            let audio = cut_mp3(part.index, *start, *end);
            Ok(OutFile {
                path: format!("{folder}/{name}"),
                data: tag_mp3(audio, album, cover, sides, part.side, track)?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    // pochette à côté des morceaux : la plupart des lecteurs l'affichent pour le dossier
    if let Some(data) = cover {
        let extension = if is_png(data) { "png" } else { "jpg" };
        out.push(OutFile { path: format!("{folder}/cover.{extension}"), data: data.to_vec() });
    }
    Ok(out)
}

/// Le zip reprend le même rangement. Les MP3 sont déjà compressés : stockés tels quels.
pub fn write_zip<W: Write + io::Seek>(writer: W, files: &[OutFile]) -> Result<(), String> {
    let mut zip = zip::ZipWriter::new(writer);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for f in files {
        zip.start_file(f.path.as_str(), options).map_err(|e| e.to_string())?;
        zip.write_all(&f.data).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}
