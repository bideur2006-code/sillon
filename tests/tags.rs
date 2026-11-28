//! Mode Tags : écriture sur de vrais fichiers générés, association et fichiers.

use lofty::config::WriteOptions;
use lofty::id3::v2::Id3v2Tag;
use lofty::tag::{ItemKey, Tag, TagExt, TagType};
use sillon::discogs::Release;
use sillon::tags::album::{album_fields, album_tracks, AlbumTrack};
use sillon::tags::engine::{read_audio, write_audio, TagValues};
use sillon::tags::files::*;
use sillon::tags::matching::*;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn wanted() -> TagValues {
    let s = String::from;
    TagValues {
        title: s("Été œ 日本"),
        artist: s("Artiste"),
        album_artist: s("Artiste de l’album"),
        album: s("Album"),
        date: s("2001"),
        genre: s("House"),
        track: s("3"),
        track_total: s("14"),
        disc: s("1"),
        disc_total: s("2"),
        label: s("Label"),
        catalog_number: s("CAT-1"),
        barcode: s("0724384960650"),
        isrc: s("GBDUW0000053"),
        compilation: s("1"),
        mb_release_id: s("11111111-2222-3333-4444-555555555555"),
    }
}

fn jpeg() -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut out).encode_image(&image::RgbImage::new(32, 32)).unwrap();
    out
}

fn check(extension: &str) {
    let source = fixture(&format!("tag-sample.{extension}"));
    let before = read_audio(&source).unwrap();
    let out = write_audio(&source, &wanted(), Some(&jpeg())).unwrap();
    let after = read_audio(&out.bytes).unwrap();
    assert_eq!(after.values, wanted(), "{extension}");
    assert!((after.duration - before.duration).abs() < 0.2, "{extension}");
    assert!(out.cover_embedded && after.has_cover, "{extension} : pochette absente");
    // une seconde écriture ne duplique rien
    let twice = write_audio(&out.bytes, &wanted(), Some(&jpeg())).unwrap();
    assert_eq!(read_audio(&twice.bytes).unwrap().values, wanted(), "{extension}");
}

#[test]
fn tous_les_champs_mp3() {
    check("mp3");
}
#[test]
fn tous_les_champs_flac() {
    check("flac");
}
#[test]
fn tous_les_champs_m4a() {
    check("m4a");
}
#[test]
fn tous_les_champs_ogg() {
    check("ogg");
}
#[test]
fn tous_les_champs_opus() {
    check("opus");
}
#[test]
fn tous_les_champs_wav() {
    check("wav");
}

#[test]
fn champ_vide_inchange_et_autres_tags_gardes() {
    let mut tag = Tag::new(TagType::Id3v2);
    for (key, value) in [
        (ItemKey::TrackTitle, "Ancien"),
        (ItemKey::AlbumTitle, "Vieil album"),
        (ItemKey::Composer, "Compositeur"),
        (ItemKey::TrackNumber, "5"),
        (ItemKey::TrackTotal, "10"),
        (ItemKey::Comment, "Garde-moi"),
        (ItemKey::UnsyncLyrics, "Paroles"),
    ] {
        tag.insert_text(key, value.into());
    }
    let mut tagged = std::io::Cursor::new(fixture("tag-sample.mp3"));
    Id3v2Tag::from(tag).save_to(&mut tagged, WriteOptions::default()).unwrap();
    let values = TagValues { title: "Nouveau".into(), track: "7".into(), ..Default::default() };
    let out = write_audio(&tagged.into_inner(), &values, None).unwrap();
    let v = read_audio(&out.bytes).unwrap().values;
    assert_eq!([&v.title, &v.album, &v.track, &v.track_total], ["Nouveau", "Vieil album", "7", "10"]);
    let raw = String::from_utf8_lossy(&out.bytes);
    for frame in ["TCOM", "COMM", "USLT"] {
        assert_eq!(raw.matches(frame).count(), 1, "{frame}");
    }
}

#[test]
fn refuse_ce_qui_n_est_pas_audio() {
    assert!(write_audio(&[0; 4000], &wanted(), None).is_err());
    assert!(write_audio(&[], &wanted(), None).is_err());
}

fn release(positions: &[&str], extra: serde_json::Value) -> Release {
    let tracks: Vec<_> = positions
        .iter()
        .enumerate()
        .map(|(i, p)| serde_json::json!({"position": p, "type_": "track", "title": format!("Morceau {}", i + 1), "duration": "3:00"}))
        .collect();
    let mut base = serde_json::json!({"id":1,"title":"Disque","year":2001,"artists":[{"name":"Groupe (2)"}],"tracklist":tracks});
    for (k, v) in extra.as_object().unwrap() {
        base[k] = v.clone();
    }
    serde_json::from_value(base).unwrap()
}

#[test]
fn numeros_de_disque_et_de_piste() {
    let numbers = |p: &[&str]| {
        album_tracks(&release(p, serde_json::json!({})))
            .iter()
            .map(|t| format!("{}-{}/{}", t.disc, t.number, t.track_total))
            .collect::<Vec<_>>()
    };
    assert_eq!(numbers(&["A1", "A2", "B1", "C1", "D1"]), ["1-1/3", "1-2/3", "1-3/3", "2-1/2", "2-2/2"]);
    assert_eq!(numbers(&["1-1", "1-2", "2-1"]), ["1-1/2", "1-2/2", "2-1/1"]);
    assert_eq!(numbers(&["1", "2", "1"]), ["1-1/2", "1-2/2", "2-1/1"]);
    assert_eq!(numbers(&["CD1-01", "CD2-01"]), ["1-1/1", "2-1/1"]);
}

#[test]
fn champs_communs_de_l_album() {
    let r = release(
        &["1"],
        serde_json::json!({"artists":[{"name":"Various"}],"labels":[{"name":"Label (3)","catno":"none"}],
            "identifiers":[{"type":"Barcode","value":"7 24384 96065 0"}],"styles":["House"]}),
    );
    let f = album_fields(&r, &album_tracks(&r));
    assert_eq!(
        [&f.album_artist, &f.compilation, &f.label, &f.catalog_number, &f.barcode, &f.genre, &f.disc_total, &f.date],
        ["Various Artists", "1", "Label", "", "724384960650", "House", "1", "2001"]
    );
}

fn tracks() -> Vec<AlbumTrack> {
    [("One More Time", 320.0), ("Aerodynamic", 212.0), ("Digital Love", 301.0), ("Harder, Better, Faster, Stronger", 224.0)]
        .iter()
        .enumerate()
        .map(|(i, (title, d))| AlbumTrack {
            disc: 1,
            number: i as u32 + 1,
            track_total: 4,
            title: (*title).into(),
            artist: "G".into(),
            duration: Some(*d),
            isrc: String::new(),
        })
        .collect()
}

fn clue(name: &str, duration: f64) -> Clues {
    Clues { name: name.into(), duration, ..Default::default() }
}

#[test]
fn association_dans_le_desordre() {
    let m = match_files(
        &[clue("Groupe - Digital Love.mp3", 300.0), clue("01 one_more_time.flac", 321.0), clue("harder better faster stronger.mp3", 0.0)],
        &tracks(),
    );
    assert_eq!(m.iter().map(|x| x.track).collect::<Vec<_>>(), [Some(2), Some(0), Some(3)]);
    assert!(m.iter().all(|x| x.sure));
}

#[test]
fn association_par_duree_et_numero() {
    let m = match_files(&[clue("Track 02.wav", 212.0), clue("Track 01.wav", 320.0)], &tracks());
    assert_eq!(m.iter().map(|x| x.track).collect::<Vec<_>>(), [Some(1), Some(0)]);
    assert!(m[0].sure);
}

#[test]
fn association_prudente() {
    assert_eq!(match_files(&[clue("03.mp3", 0.0)], &tracks()), [Match { track: Some(2), sure: false }]);
    assert_eq!(match_files(&[clue("Bohemian Rhapsody.mp3", 355.0)], &tracks())[0].track, None);
    let m = match_files(&[clue("Aerodynamic.mp3", 212.0), clue("Aerodynamic (copie).mp3", 212.0)], &tracks());
    assert_ne!(m[0].track, m[1].track);
}

#[test]
fn utilitaires_d_association() {
    assert_eq!(assign(&[vec![0.9, 0.8], vec![0.9, 0.1]]), [Some(1), Some(0)]);
    assert_eq!(number_from_name("2-05 Titre.mp3"), (Some(2), Some(5)));
    assert_eq!(number_from_name("1999.mp3"), (None, None));
    assert_eq!(similarity("Été Indien", "ete indien"), 1.0);
    assert_eq!(similarity("Song (feat. X)", "Song"), 1.0);
}

#[test]
fn formats_et_dossiers() {
    let kept: Vec<bool> = ["a.MP3", "b.flac", "c.jpg", "._d.mp3"].iter().map(|n| is_audio(Path::new(n))).collect();
    assert_eq!(kept, [true, true, false, false]);
    let files: Vec<PathBuf> =
        ["M/Album/CD2/01.mp3", "M/Album/CD1/01.mp3", "M/Autre/10.mp3", "M/Autre/2.mp3"].iter().map(PathBuf::from).collect();
    let groups = group_by_folder(&files);
    assert_eq!(groups.iter().map(|g| g.folder.clone()).collect::<Vec<_>>(), [PathBuf::from("M/Album"), PathBuf::from("M/Autre")]);
    assert_eq!(groups[0].files[0], PathBuf::from("M/Album/CD1/01.mp3"));
    assert_eq!(groups[1].files[0], PathBuf::from("M/Autre/2.mp3"));
}

#[test]
fn remplacement_sur_et_sans_ecrasement() {
    let dir = std::env::temp_dir().join(format!("sillon-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.mp3");
    std::fs::write(&file, b"ancien").unwrap();
    replace_file(&file, b"nouveau").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"nouveau");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "fichier temporaire oublié");
    assert!(!create_new(&file, b"x").unwrap());
    assert_eq!(std::fs::read(&file).unwrap(), b"nouveau");
    assert_eq!(scan(&dir), std::slice::from_ref(&file));
    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}
