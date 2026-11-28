//! Lecture et écriture des tags (MP3, FLAC, M4A, Ogg, Opus, WAV). L'audio n'est jamais
//! réencodé : seules les métadonnées changent. Les informations que Sillon ne connaît pas
//! (paroles, commentaires, champs maison…) sont conservées.

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::flac::FlacFile;
use lofty::id3::v2::Id3v2Tag;
use lofty::iff::wav::WavFile;
use lofty::mp4::{Ilst, Mp4File};
use lofty::mpeg::MpegFile;
use lofty::ogg::tag::VorbisComments;
use lofty::ogg::{OggPictureStorage, OpusFile, VorbisFile};
use lofty::picture::{MimeType, Picture, PictureInformation, PictureType};
use lofty::probe::Probe;
use lofty::tag::{ItemKey, MergeTag, SplitTag, Tag, TagType};
use std::io::Cursor;

/// Valeurs à écrire. Une chaîne vide veut dire « ne pas toucher à ce champ ».
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TagValues {
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub date: String,
    pub genre: String,
    pub track: String,
    pub track_total: String,
    pub disc: String,
    pub disc_total: String,
    pub label: String,
    pub catalog_number: String,
    pub barcode: String,
    pub isrc: String,
    pub compilation: String,
    pub mb_release_id: String,
}

type Field = fn(&mut TagValues) -> &mut String;

/// (champ, clé, clé « pour le tri » à retirer quand le champ change)
const TEXT_FIELDS: [(Field, ItemKey, Option<ItemKey>); 12] = [
    (|v| &mut v.title, ItemKey::TrackTitle, Some(ItemKey::TrackTitleSortOrder)),
    (|v| &mut v.artist, ItemKey::TrackArtist, Some(ItemKey::TrackArtistSortOrder)),
    (|v| &mut v.album_artist, ItemKey::AlbumArtist, Some(ItemKey::AlbumArtistSortOrder)),
    (|v| &mut v.album, ItemKey::AlbumTitle, Some(ItemKey::AlbumTitleSortOrder)),
    (|v| &mut v.date, ItemKey::RecordingDate, None),
    (|v| &mut v.genre, ItemKey::Genre, None),
    (|v| &mut v.label, ItemKey::Label, None),
    (|v| &mut v.catalog_number, ItemKey::CatalogNumber, None),
    (|v| &mut v.barcode, ItemKey::Barcode, None),
    (|v| &mut v.isrc, ItemKey::Isrc, None),
    (|v| &mut v.compilation, ItemKey::FlagCompilation, None),
    (|v| &mut v.mb_release_id, ItemKey::MusicBrainzReleaseId, None),
];

const PAIRS: [(Field, Field, ItemKey, ItemKey); 2] = [
    (|v| &mut v.track, |v| &mut v.track_total, ItemKey::TrackNumber, ItemKey::TrackTotal),
    (|v| &mut v.disc, |v| &mut v.disc_total, ItemKey::DiscNumber, ItemKey::DiscTotal),
];

fn text_of(tag: &Tag, key: ItemKey) -> String {
    tag.get_strings(key).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
}

/// « 03/14 » → (« 3 », « 14 »)
fn split_pair(value: &str) -> (String, String) {
    let (a, b) = value.split_once('/').unwrap_or((value, ""));
    let a = a.trim();
    let trimmed = a.trim_start_matches('0');
    (if trimmed.is_empty() { a.to_owned() } else { trimmed.to_owned() }, b.trim().to_owned())
}

pub fn read_values(tag: &Tag) -> TagValues {
    let mut out = TagValues::default();
    for (field, key, _) in TEXT_FIELDS {
        *field(&mut out) = text_of(tag, key);
    }
    // en ID3 (MP3, WAV), le label s'appelle « éditeur » (TPUB)
    if out.label.is_empty() {
        out.label = text_of(tag, ItemKey::Publisher);
    }
    if out.date.is_empty() {
        out.date = text_of(tag, ItemKey::Year);
    }
    for (number, total, key, total_key) in PAIRS {
        let (n, t) = split_pair(&text_of(tag, key));
        *number(&mut out) = n;
        let explicit = text_of(tag, total_key);
        *total(&mut out) = if explicit.is_empty() { t } else { explicit };
    }
    out
}

/// Remplace seulement les champs remplis et différents ; tout le reste est gardé.
pub fn merge_values(tag: &mut Tag, values: &TagValues) {
    let mut current = read_values(tag);
    let mut wanted = values.clone();
    for (field, key, sort) in TEXT_FIELDS {
        let new = field(&mut wanted).trim().to_owned();
        if new.is_empty() || new == *field(&mut current) {
            continue; // un champ à plusieurs valeurs identiques reste tel quel
        }
        let key = if key == ItemKey::Label && tag.tag_type() == TagType::Id3v2 { ItemKey::Publisher } else { key };
        if key == ItemKey::RecordingDate {
            tag.remove_key(ItemKey::Year);
        }
        tag.remove_key(key);
        tag.insert_text(key, new);
        if let Some(sort) = sort {
            tag.remove_key(sort);
        }
    }
    for (number, total, key, total_key) in PAIRS {
        let n = number(&mut wanted).trim().to_owned();
        let t = total(&mut wanted).trim().to_owned();
        if n.is_empty() && t.is_empty() {
            continue;
        }
        let n = if n.is_empty() { number(&mut current).clone() } else { n };
        let t = if t.is_empty() { total(&mut current).clone() } else { t };
        for (key, value) in [(key, n), (total_key, t)] {
            if !value.is_empty() {
                tag.remove_key(key);
                tag.insert_text(key, value);
            }
        }
    }
}

enum Container {
    Mpeg(Box<MpegFile>),
    Flac(Box<FlacFile>),
    Mp4(Box<Mp4File>),
    Vorbis(Box<VorbisFile>),
    Opus(Box<OpusFile>),
    Wav(Box<WavFile>),
}

type Error = String;

fn message<E: std::fmt::Display>(e: E) -> Error {
    e.to_string()
}

fn open(bytes: &[u8]) -> Result<Container, Error> {
    let kind = Probe::new(Cursor::new(bytes))
        .guess_file_type()
        .map_err(message)?
        .file_type()
        .ok_or("format non reconnu")?;
    let reader = &mut Cursor::new(bytes);
    let options = ParseOptions::new();
    Ok(match kind {
        FileType::Mpeg => Container::Mpeg(Box::new(MpegFile::read_from(reader, options).map_err(message)?)),
        FileType::Flac => Container::Flac(Box::new(FlacFile::read_from(reader, options).map_err(message)?)),
        FileType::Mp4 => Container::Mp4(Box::new(Mp4File::read_from(reader, options).map_err(message)?)),
        FileType::Vorbis => Container::Vorbis(Box::new(VorbisFile::read_from(reader, options).map_err(message)?)),
        FileType::Opus => Container::Opus(Box::new(OpusFile::read_from(reader, options).map_err(message)?)),
        FileType::Wav => Container::Wav(Box::new(WavFile::read_from(reader, options).map_err(message)?)),
        _ => return Err("format non pris en charge".into()),
    })
}

#[derive(Debug, Clone)]
pub struct AudioInfo {
    pub values: TagValues,
    /// durée en secondes
    pub duration: f64,
    pub has_cover: bool,
}

pub fn read_audio(bytes: &[u8]) -> Result<AudioInfo, Error> {
    read_from(Cursor::new(bytes))
}

/// Lit seulement les métadonnées d'un fichier, sans charger tout le son en mémoire.
pub fn read_path(path: &std::path::Path) -> Result<AudioInfo, Error> {
    read_from(std::io::BufReader::new(std::fs::File::open(path).map_err(message)?))
}

fn read_from<R: std::io::Read + std::io::Seek>(mut reader: R) -> Result<AudioInfo, Error> {
    // vue générique de tous les tags : le principal d'abord, les autres complètent
    let probe = Probe::new(&mut reader).guess_file_type().map_err(message)?;
    let kind = probe.file_type();
    let file = probe.read().map_err(message)?;
    let mut values = file.primary_tag().map(read_values).unwrap_or_default();
    for tag in file.tags() {
        let mut other = read_values(tag);
        let fields = TEXT_FIELDS.iter().map(|f| f.0).chain(PAIRS.iter().flat_map(|p| [p.0, p.1]));
        for field in fields {
            if field(&mut values).is_empty() {
                *field(&mut values) = std::mem::take(field(&mut other));
            }
        }
    }
    let mut has_cover = file.tags().iter().any(|t| !t.pictures().is_empty());
    // en FLAC, les images sont rangées à part des tags
    if kind == Some(FileType::Flac) && !has_cover {
        reader.rewind().map_err(message)?;
        let flac = FlacFile::read_from(&mut reader, ParseOptions::new()).map_err(message)?;
        has_cover = !flac.pictures().is_empty();
    }
    Ok(AudioInfo { values, duration: file.properties().duration().as_secs_f64(), has_cover })
}

fn cover_picture(data: &[u8]) -> Picture {
    let png = data.starts_with(&[0x89, b'P']);
    Picture::unchecked(data.to_vec())
        .pic_type(PictureType::CoverFront)
        .mime_type(if png { MimeType::Png } else { MimeType::Jpeg })
        .description("Cover")
        .build()
}

/// Applique les valeurs (et la pochette de face) à la vue générique d'un tag.
fn edit(tag: &mut Tag, values: &TagValues, cover: Option<&[u8]>) {
    merge_values(tag, values);
    if let Some(data) = cover {
        // remplace la pochette de face, garde les autres images (dos, livret…)
        tag.remove_picture_type(PictureType::CoverFront);
        tag.remove_picture_type(PictureType::Other);
        tag.push_picture(cover_picture(data));
    }
}

fn edit_id3(tag: Id3v2Tag, values: &TagValues, cover: Option<&[u8]>) -> Id3v2Tag {
    let (rest, mut generic) = tag.split_tag();
    edit(&mut generic, values, cover);
    rest.merge_tag(generic)
}

fn edit_vorbis(tag: VorbisComments, values: &TagValues, cover: Option<&[u8]>) -> VorbisComments {
    let (rest, mut generic) = tag.split_tag();
    edit(&mut generic, values, cover);
    rest.merge_tag(generic)
}

fn edit_ilst(tag: Ilst, values: &TagValues, cover: Option<&[u8]>) -> Ilst {
    let (rest, mut generic) = tag.split_tag();
    edit(&mut generic, values, cover);
    rest.merge_tag(generic)
}

fn save(file: &impl AudioFile, original: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Cursor::new(original.to_vec());
    file.save_to(&mut out, WriteOptions::default()).map_err(message)?;
    Ok(out.into_inner())
}

pub struct Written {
    pub bytes: Vec<u8>,
    /// faux si le format ne permet pas d'intégrer une pochette
    pub cover_embedded: bool,
}

/// Renvoie une copie du fichier avec les nouveaux tags. La copie est relue avant d'être rendue :
/// si quelque chose cloche, c'est une erreur et l'original n'est pas touché.
pub fn write_audio(original: &[u8], values: &TagValues, cover: Option<&[u8]>) -> Result<Written, Error> {
    let before = read_audio(original)?;
    let mut bytes = match open(original)? {
        Container::Mpeg(mut file) => {
            let mut id3 = file.remove_id3v2().unwrap_or_default();
            // un fichier qui n'a qu'un vieux tag ID3v1 : ses informations sont reprises
            if let Some(old) = file.id3v1() {
                let (_, old) = old.clone().split_tag();
                let (rest, mut generic) = id3.split_tag();
                for item in old.items() {
                    if generic.get_string(item.key()).is_none() {
                        generic.insert_unchecked(item.clone());
                    }
                }
                id3 = rest.merge_tag(generic);
            }
            file.set_id3v2(edit_id3(id3, values, cover));
            file.remove_id3v1();
            let mut out = save(file.as_ref(), original)?;
            // l'ancien ID3v1 (128 octets à la fin) contredirait les nouveaux tags
            if out.len() > 128 && &out[out.len() - 128..out.len() - 125] == b"TAG" {
                out.truncate(out.len() - 128);
            }
            out
        }
        Container::Flac(mut file) => {
            let comments = file.remove_vorbis_comments().unwrap_or_default();
            file.set_vorbis_comments(edit_vorbis(comments, values, None));
            if let Some(data) = cover {
                file.remove_picture_type(PictureType::CoverFront);
                file.remove_picture_type(PictureType::Other);
                file.insert_picture(cover_picture(data), Some(PictureInformation::default())).map_err(message)?;
            }
            save(file.as_ref(), original)?
        }
        Container::Mp4(mut file) => {
            let ilst = file.remove_ilst().unwrap_or_default();
            file.set_ilst(edit_ilst(ilst, values, cover));
            save(file.as_ref(), original)?
        }
        Container::Vorbis(mut file) => {
            let comments = std::mem::take(file.vorbis_comments_mut());
            *file.vorbis_comments_mut() = edit_vorbis(comments, values, cover);
            save(file.as_ref(), original)?
        }
        Container::Opus(mut file) => {
            let comments = std::mem::take(file.vorbis_comments_mut());
            *file.vorbis_comments_mut() = edit_vorbis(comments, values, cover);
            save(file.as_ref(), original)?
        }
        Container::Wav(mut file) => {
            let id3 = file.remove_id3v2().unwrap_or_default();
            file.set_id3v2(edit_id3(id3, values, cover));
            // la liste « INFO » des vieux WAV doit rester d'accord avec les nouveaux tags
            if let Some(info) = file.remove_riff_info() {
                let (rest, mut generic) = info.split_tag();
                merge_values(&mut generic, values);
                file.set_riff_info(rest.merge_tag(generic));
            }
            save(file.as_ref(), original)?
        }
    };
    bytes.shrink_to_fit();

    let after = read_audio(&bytes).map_err(|e| format!("vérification échouée : {e}"))?;
    for (name, want, got) in [
        ("titre", &values.title, &after.values.title),
        ("album", &values.album, &after.values.album),
        ("piste", &values.track, &after.values.track),
    ] {
        if !want.trim().is_empty() && !got.contains(want.trim()) {
            return Err(format!("vérification échouée ({name})"));
        }
    }
    if (after.duration - before.duration).abs() > 1.0 {
        return Err("vérification échouée (durée audio)".into());
    }
    Ok(Written { cover_embedded: cover.is_none() || after.has_cover, bytes })
}
