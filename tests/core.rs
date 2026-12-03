//! Cœur de la découpe : mêmes cas que les tests de la version précédente.

use sillon::detect::*;
use sillon::discogs::{self, Link, RawTrack, Release};
use sillon::export::*;
use sillon::fingerprint::chroma;
use sillon::mp3::*;
use sillon::musicbrainz;
use sillon::reference::{self, Anchor, RefTrack};
use sillon::tracklist::*;
use std::f64::consts::PI;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn tone_index() -> Mp3Index {
    index_mp3(fixture("tone-gap-tone.mp3")).unwrap()
}

#[test]
fn mp3_indexe_les_trames() {
    let index = tone_index();
    assert!(index.duration > 7.9 && index.duration < 8.2);
    assert!(index.vbr);
}

#[test]
fn mp3_decoupe_sans_reencodage() {
    let out = cut_mp3(&tone_index(), 1.0, 4.0);
    assert!((index_mp3(out.clone()).unwrap().duration - 3.0).abs() < 0.06);
    assert!(parse_header(&out, 0).is_some());
    assert_eq!(&out[36..40], b"Xing");
}

#[test]
fn mp3_reservoir_de_bits() {
    let index = tone_index();
    for t in [0.5, 2.9, 3.4, 4.7] {
        let out = cut_mp3(&index, t, t + 2.0);
        let again = index_mp3(out.clone()).unwrap();
        let o = again.frames[0].0;
        assert_eq!((usize::from(out[o + 4]) << 1) | usize::from(out[o + 5] >> 7), 0);
    }
}

#[test]
fn mp3_refuse_autre_chose() {
    assert!(index_mp3("hello world".repeat(50).into_bytes()).is_err());
}

const SR: u32 = 8000;

/// Générateur pseudo-aléatoire identique à celui des anciens tests (−1..1).
struct Noise(u64);
impl Noise {
    fn next(&mut self) -> f64 {
        self.0 = self.0 * 16807 % 2_147_483_647;
        self.0 as f64 / 2_147_483_647.0 * 2.0 - 1.0
    }
}

fn samples(seconds: f64) -> usize {
    (seconds * f64::from(SR)).round() as usize
}

fn sine(f: f64, t: f64) -> f64 {
    (2.0 * PI * f * t).sin()
}

/// Bruit de vinyle (« n ») et morceaux (« m ») séparés par des silences.
fn synth(parts: &[(char, f64)]) -> Envelope {
    let mut rnd = Noise(7);
    let mut x = Vec::new();
    for &(kind, d) in parts {
        for j in 0..samples(d) {
            x.push(if kind == 'm' {
                (0.3 * sine(220.0, j as f64 / 8000.0) + 0.02 * rnd.next()) as f32
            } else {
                let a = 0.002 * rnd.next();
                (a + if rnd.next() > 0.9995 { 0.3 } else { 0.0 }) as f32
            });
        }
    }
    compute_envelope(&x, SR)
}

fn run(env: &Envelope, durations: &[Option<f64>]) -> Detection {
    detect(env, durations, &DetectSettings::default(), &[], &DetectExtra::default())
}

fn near(value: f64, expected: f64, tolerance: f64) {
    assert!((value - expected).abs() <= tolerance, "{value} au lieu de {expected} ± {tolerance}");
}

fn base_parts() -> Envelope {
    synth(&[('n', 4.0), ('m', 40.0), ('n', 2.0), ('m', 70.0), ('n', 1.5), ('m', 35.0), ('n', 8.0)])
}

#[test]
fn detection_avec_durees_approximatives() {
    let d = run(&base_parts(), &[Some(42.0), Some(69.0), Some(37.0)]);
    assert_eq!(d.cuts.len(), 2);
    near(d.cuts[0].time, 45.5, 0.5);
    near(d.cuts[1].time, 117.0, 0.5);
    assert!(d.cuts.iter().all(|c| c.confident));
    assert!(d.bounds.start > 3.0 && d.bounds.start < 4.0);
    assert!(d.bounds.end > 152.5 && d.bounds.end < 155.0);
}

#[test]
fn detection_sans_durees() {
    let d = run(&base_parts(), &[None, None, None]);
    near(d.cuts[0].time, 45.5, 0.5);
    near(d.cuts[1].time, 117.0, 0.5);
}

#[test]
fn detection_fondu_puis_attaque_immediate() {
    let mut rnd = Noise(11);
    let mut x = Vec::new();
    for (kind, d) in [("n", 3.0), ("fade", 60.0), ("m", 50.0), ("n", 1.0), ("m", 45.0), ("n", 4.0)] {
        let n = samples(d);
        for j in 0..n {
            let tone = 0.3 * sine(196.0, j as f64 / 8000.0) + 0.02 * rnd.next();
            let gain = if kind == "fade" { ((n - j) as f64 / 48000.0).clamp(0.01, 1.0) } else { 1.0 };
            x.push(if kind == "n" { (0.002 * rnd.next()) as f32 } else { (tone * gain) as f32 });
        }
    }
    let d = run(&compute_envelope(&x, SR), &[Some(70.0), Some(40.0), Some(52.0)]);
    near(d.cuts[0].time, 63.0, 0.6);
    near(d.cuts[1].time, 114.0, 0.6);
}

#[test]
fn detection_face_realiste() {
    let env = synth(&[('n', 4.0), ('m', 306.0), ('n', 2.2), ('m', 262.0), ('n', 7.0)]);
    let d = run(&env, &[Some(308.0), Some(261.0)]);
    near(d.bounds.start, 3.7, 0.1);
    near(d.cuts[0].time, 311.7, 0.5);
    assert!(d.cuts[0].confident);
    near(d.bounds.end, 575.2, 0.1);
}

fn release(json: &str) -> Release {
    serde_json::from_str(json).unwrap()
}

#[test]
fn positions_et_durees() {
    let p = |s: &str| parse_position(s);
    assert_eq!(p("A1"), Some(("A".into(), Some(1))));
    assert_eq!(p("B-3"), Some(("B".into(), Some(3))));
    assert_eq!(p("1-C2"), Some(("C".into(), Some(2))));
    assert_eq!(p("A"), Some(("A".into(), None)));
    assert_eq!(p("AA2"), Some(("AA".into(), Some(2))));
    assert_eq!(p("12"), None);
    assert_eq!(parse_duration("3:32"), Some(212.0));
    assert_eq!(parse_duration("1:02:03"), Some(3723.0));
    assert_eq!(parse_duration(""), None);
}

#[test]
fn vraie_fiche_45_tours() {
    let r: Release = serde_json::from_slice(&fixture("release-249504.json")).unwrap();
    let sides: Vec<_> = build_sides(&r)
        .iter()
        .map(|s| (s.letter.clone(), s.disc, s.tracks[0].position.clone(), s.tracks[0].duration))
        .collect();
    assert_eq!(sides, [("A".into(), 1, "A1".into(), Some(212.0)), ("B".into(), 1, "B1".into(), Some(210.0))]);
}

#[test]
fn double_album_sous_pistes_et_entetes() {
    let r = release(
        r#"{"id":1,"title":"X","artists":[{"name":"Band (2)","join":"&"},{"name":"Other"}],"tracklist":[
        {"position":"","type_":"heading","title":"Disc 1","duration":""},
        {"position":"A1","type_":"track","title":"One","duration":"3:00"},
        {"position":"A2a","type_":"track","title":"Two","duration":"1:00"},
        {"position":"A2b","type_":"track","title":"Three","duration":"2:00"},
        {"position":"B1","type_":"track","title":"Four","duration":""},
        {"position":"C1","type_":"track","title":"Five","duration":""},
        {"position":"D1","type_":"track","title":"Six","duration":"","artists":[{"name":"Guest"}]}]}"#,
    );
    let mut sides = build_sides(&r);
    let shape: Vec<String> = sides
        .iter()
        .map(|s| format!("{}{}:{}", s.disc, s.letter, s.tracks.iter().map(|t| t.position.as_str()).collect::<Vec<_>>().join(",")))
        .collect();
    assert_eq!(shape, ["1A:A1,A2", "1B:B1", "2C:C1", "2D:D1"]);
    assert_eq!((sides[0].tracks[1].title.as_str(), sides[0].tracks[1].duration), ("Two / Three", Some(180.0)));
    assert_eq!(sides[3].tracks[0].artist, "Guest");
    assert_eq!(sides[2].tracks[0].artist, "Band & Other");
    assert_eq!(discogs::join_artists(&r.artists), "Band & Other");
    let mut other = r.clone();
    other.tracklist = vec![RawTrack {
        position: "C1".into(),
        kind: "track".into(),
        title: "Five".into(),
        duration: "4:10".into(),
        ..Default::default()
    }];
    assert!(fill_durations(&mut sides[2], &build_sides(&other)));
    assert_eq!(sides[2].tracks[0].duration, Some(250.0));
}

#[test]
fn faces_estimees() {
    let durations = ["7:00", "5:28", "5:25", "4:27", "5:36", "3:37", "5:03", "5:42", "5:47", "6:06", "3:16", "2:46", "3:41", "3:39"];
    let tracks: Vec<_> = durations
        .iter()
        .enumerate()
        .map(|(i, d)| serde_json::json!({"position": (i + 1).to_string(), "type_": "track", "title": format!("T{}", i + 1), "duration": d}))
        .collect();
    let r = release(
        &serde_json::json!({"id":3,"title":"Profound Sounds","artists":[{"name":"Josh Wink"}],"formats":[{"name":"Vinyl","qty":"2"}],"tracklist":tracks}).to_string(),
    );
    let sides = build_sides(&r);
    assert_eq!(sides.iter().map(|s| (s.letter.as_str(), s.disc)).collect::<Vec<_>>(), [("A", 1), ("B", 1), ("C", 2), ("D", 2)]);
    assert!(sides.iter().all(|s| s.estimated));
    let titles: Vec<String> = sides.iter().flat_map(|s| s.tracks.iter().map(|t| t.title.clone())).collect();
    assert_eq!(titles, (1..=14).map(|i| format!("T{i}")).collect::<Vec<_>>());
    let lengths: Vec<f64> = sides.iter().map(Side::length).collect();
    assert!(lengths.iter().cloned().fold(0.0, f64::max) - lengths.iter().cloned().fold(f64::MAX, f64::min) < 400.0);
    assert_eq!(sides[1].tracks[0].position, "B1");
    let moved = shift_boundary(&sides, 0, false);
    assert_eq!(moved[1].tracks[0].title, sides[0].tracks.last().unwrap().title);
    assert_eq!(moved[0].tracks.len(), sides[0].tracks.len() - 1);
    let back = shift_boundary(&moved, 0, true);
    assert_eq!(back[0].tracks.len(), sides[0].tracks.len());
}

#[test]
fn adresses_discogs_et_musicbrainz() {
    let u = discogs::parse_url;
    assert_eq!(u("https://www.discogs.com/release/249504-Rick-Astley-Never-Gonna-Give-You-Up"), Some(Link::Release(249504)));
    assert_eq!(u("https://www.discogs.com/fr/master/96559-Rick-Astley"), Some(Link::Master(96559)));
    assert_eq!(u("https://www.discogs.com/Rick-Astley/release/249504"), Some(Link::Release(249504)));
    assert_eq!(u("[r249504]"), Some(Link::Release(249504)));
    assert_eq!(u("n’importe quoi"), None);
    assert_eq!(
        musicbrainz::parse_url("https://musicbrainz.org/release/ac7518c6-b630-4761-99c7-6a94cc35a594"),
        Some("ac7518c6-b630-4761-99c7-6a94cc35a594".into())
    );
}

fn track(position: &str, title: &str, duration: f64) -> Track {
    Track { position: position.into(), title: title.into(), artist: "A".into(), duration: Some(duration) }
}

fn side(letter: &str, disc: u32, tracks: Vec<Track>) -> Side {
    Side { letter: letter.into(), disc, tracks, estimated: false }
}

#[test]
fn nommage_des_fichiers() {
    let a = side("A", 1, vec![track("A1", "One More Time", 1.0), track("A2", "Who? / What: \"Live\"", 1.0)]);
    let b = side("B", 1, vec![track("B1", "Superheroes", 1.0), track("B2", "", 1.0)]);
    let c = side("C", 2, vec![track("C1", "Encore", 1.0)]);
    let sides = [a.clone(), b.clone(), c.clone()];
    let mut album = AlbumInfo { artist: "AC/DC".into(), album: "Live.".into(), discs: 1, ..Default::default() };
    fn items(s: &Side) -> Vec<(&Side, &Track)> {
        s.tracks.iter().map(|t| (s, t)).collect()
    }
    assert_eq!(track_file_names(&album, &sides, &items(&b)), ["03 - Superheroes.mp3", "04 - B2.mp3"]);
    assert_eq!(track_file_names(&album, &sides, &items(&a)), ["01 - One More Time.mp3", "02 - Who_ _ What_ _Live_.mp3"]);
    album.discs = 2;
    assert_eq!(
        track_file_names(&album, &sides, &[(&a, &a.tracks[0]), (&c, &c.tracks[0])]),
        ["1-01 - One More Time.mp3", "2-01 - Encore.mp3"]
    );
    assert_eq!(album_folder(&album), "AC_DC/Live");
    assert_eq!(album_folder(&AlbumInfo { album: "CON".into(), ..Default::default() }), "Artiste inconnu/_CON");
    assert_eq!(sanitize("  a   b. "), "a b");
    assert_eq!(zip_name(&album, &[&a]), "AC_DC - Live. - D1 A.zip");
    // numéro juste même avec des copies des faces
    let copy = b.clone();
    assert_eq!(track_number_on_disc(&sides, &copy, &copy.tracks[1]), (4, 4));
}

#[test]
fn export_decoupe_et_tague() {
    let index = tone_index();
    let a = side("A", 1, vec![track("A1", "Un", 3.0), track("A2", "Deux", 3.0)]);
    let album = AlbumInfo { artist: "Art".into(), album: "Alb".into(), year: "2001".into(), genre: "House".into(), discs: 1 };
    let cover = [&[0xff, 0xd8, 0xff, 0xe0][..], &[0; 200], &[0xff, 0xd9]].concat();
    let sides = [a.clone()];
    let part = ExportPart { index: &index, side: &a, segments: vec![(0.0, 3.0), (3.0, 7.0)] };
    let files = build_files(&[part], &album, Some(&cover), &sides).unwrap();
    assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["Art/Alb/01 - Un.mp3", "Art/Alb/02 - Deux.mp3", "Art/Alb/cover.jpg"]);
    assert_eq!(&files[0].data[..4], b"ID3\x03"); // ID3v2.3
    let info = sillon::tags::engine::read_audio(&files[1].data).unwrap();
    let v = &info.values;
    assert_eq!([&v.title, &v.artist, &v.album, &v.track, &v.track_total, &v.disc, &v.date], ["Deux", "A", "Alb", "2", "2", "1", "2001"]);
    assert!(info.has_cover);
    near(info.duration, 4.0, 0.2);
    let mut zip = Vec::new();
    write_zip(std::io::Cursor::new(&mut zip), &files).unwrap();
    assert_eq!(&zip[..2], b"PK");
}

#[test]
fn musicbrainz_fiche_vinyle_et_recherche() {
    let found = musicbrainz::parse_lookup(&fixture("mb-discovery.json"), true).unwrap();
    assert_eq!(found.discogs_id, Some(2879));
    assert!(found.release.cover_candidates[0].contains("coverartarchive.org/release/ac7518c6"));
    assert!(found.release.cover_candidates[0].ends_with("front-1200"));
    let sides = build_sides(&found.release);
    let shape: Vec<String> = sides.iter().map(|s| format!("{}{}{}", s.disc, s.letter, s.tracks.len())).collect();
    assert_eq!(shape, ["1A3", "1B4", "2C4", "2D3"]);
    let first = &sides[0].tracks[0];
    assert_eq!((first.position.as_str(), first.title.as_str(), first.duration), ("A1", "One More Time", Some(320.0)));
    assert_eq!(discogs::join_artists(&found.release.artists), "Daft Punk");
    let empty = |p: &str, t: &str| RawTrack { position: p.into(), kind: "track".into(), title: t.into(), ..Default::default() };
    let completed = complete_durations(&[empty("A1", "One More Time"), empty("D3", "Too Long")], &found.release.tracklist);
    assert_eq!(completed.iter().map(|t| t.duration.as_str()).collect::<Vec<_>>(), ["5:20", "9:59"]);
    assert_eq!(
        musicbrainz::search_query("Daft Punk: Discovery", true).unwrap(),
        r#"(artist:daft OR release:daft) AND (artist:punk OR release:punk) AND (artist:discovery OR release:discovery) AND format:(vinyl OR "12\" vinyl" OR "7\" vinyl" OR "10\" vinyl")"#
    );
}

#[test]
fn titres_associes_malgre_remaster_et_accents() {
    let side = [track("A1", "One More Time", 320.0), track("A2", "Aérodynamic", 212.0), track("A3", "Titre inconnu", 300.0)];
    let r = |t: &str| RefTrack { title: t.into(), duration: 300.0, preview_url: None };
    let found = reference::match_tracks(&side, &[r("Aerodynamic (2001 Remaster)"), r("One More Time"), r("Digital Love")]);
    let titles: Vec<Option<String>> = found.into_iter().map(|r| r.map(|r| r.title)).collect();
    assert_eq!(titles, [Some("One More Time".into()), Some("Aerodynamic (2001 Remaster)".into()), None]);
}

#[test]
fn extrait_dans_le_desordre_ecarte() {
    let a = |time: f64, score: f64| Some(Anchor { time, length: 30.0, score, speed: 1.0 });
    let kept = reference::consistent(&[a(100.0, 0.7), a(40.0, 0.45), a(400.0, 0.6)]);
    assert_eq!(kept.iter().map(|x| x.map(|x| x.time)).collect::<Vec<_>>(), [Some(100.0), None, Some(400.0)]);
}

#[test]
fn reperes_empechent_une_mauvaise_coupe() {
    let env = synth(&[('n', 2.0), ('m', 48.0), ('n', 1.5), ('m', 30.0), ('n', 1.5), ('m', 60.0), ('n', 3.0)]);
    let durations = [Some(50.0), Some(92.0)];
    near(run(&env, &durations).cuts[0].time, 51.1, 1.0);
    let anchors = [Some(TrackAnchor { time: 52.0, length: 28.0 }), Some(TrackAnchor { time: 90.0, length: 30.0 })];
    let with = detect(&env, &durations, &DetectSettings::default(), &anchors, &DetectExtra::default());
    near(with.cuts[0].time, 82.6, 1.0);
    assert!(with.cuts[0].confident);
}

fn build(parts: &mut [Part]) -> Vec<f32> {
    let mut x = Vec::new();
    for (d, f) in parts.iter_mut() {
        for j in 0..samples(*d) {
            x.push(f(j as f64 / 8000.0, *d) as f32);
        }
    }
    x
}

thread_local!(static SEED: std::cell::Cell<u64> = const { std::cell::Cell::new(21) });
fn rnd() -> f64 {
    SEED.with(|s| {
        s.set(s.get() * 16807 % 2_147_483_647);
        s.get() as f64 / 2_147_483_647.0 * 2.0 - 1.0
    })
}
fn chord(freqs: [f64; 3], amp: f64, noise: f64, t: f64) -> f64 {
    freqs.iter().map(|&f| amp * sine(f, t)).sum::<f64>() + noise * rnd()
}
type Part = (f64, Box<dyn FnMut(f64, f64) -> f64>);
fn part(d: f64, f: impl FnMut(f64, f64) -> f64 + 'static) -> Part {
    (d, Box::new(f))
}
fn hiss(d: f64, amp: f64) -> Part {
    part(d, move |_, _| amp * rnd())
}

#[test]
fn enchainement_sans_silence_par_harmonie() {
    let c = |t| chord([261.6, 329.6, 392.0], 0.12, 0.003, t);
    let f = |t| chord([370.0, 466.2, 554.4], 0.12, 0.003, t);
    let x = build(&mut [
        hiss(2.0, 0.002),
        part(40.0, move |t, _| c(t)),
        part(3.0, move |t, _| c(t) * (1.0 - t / 3.0) + f(t) * (t / 3.0)),
        part(40.0, move |t, _| f(t)),
        hiss(3.0, 0.002),
    ]);
    let env = compute_envelope(&x, SR);
    let fingerprint = chroma(&x, SR);
    let extra = DetectExtra { pcm: Some((&x, SR)), chroma: Some(&fingerprint), speed: None };
    let without = run(&env, &[None, None]);
    let with = detect(&env, &[None, None], &DetectSettings::default(), &[], &extra);
    assert!(without.cuts.is_empty() || (without.cuts[0].time - 43.5).abs() > 3.0);
    near(with.cuts[0].time, 43.5, 2.5);
}

#[test]
fn souffle_du_sillon_contre_passage_calme() {
    let music = |t| chord([220.0, 277.0, 330.0], 0.12, 0.003, t);
    let x = build(&mut [
        hiss(2.0, 0.004),
        part(30.0, move |t, _| music(t)),
        part(2.0, |t, _| chord([220.0, 277.0, 330.0], 0.0012, 0.0002, t)),
        part(30.0, move |t, _| music(t)),
        hiss(2.0, 0.004),
        part(50.0, move |t, _| music(t)),
        hiss(3.0, 0.004),
    ]);
    let env = compute_envelope(&x, SR);
    let extra = DetectExtra { pcm: Some((&x, SR)), ..Default::default() };
    let fine = detect(&env, &[None, None], &DetectSettings::default(), &[], &extra);
    assert!(run(&env, &[None, None]).cuts[0].time < 40.0);
    assert!(fine.cuts[0].time > 64.0 && fine.cuts[0].time < 66.1, "{}", fine.cuts[0].time);
}

#[test]
fn la_premiere_note_n_est_jamais_coupee() {
    let music = |t| chord([196.0, 247.0, 294.0], 0.12, 0.003, t);
    let x = build(&mut [
        hiss(2.0, 0.002),
        part(40.0, move |t, d| music(t) * ((d - t) / 5.0).clamp(0.005, 1.0)),
        part(40.0, move |t, _| music(t)),
        hiss(3.0, 0.002),
    ]);
    let env = compute_envelope(&x, SR);
    let extra = DetectExtra { pcm: Some((&x, SR)), ..Default::default() };
    let d = detect(&env, &[Some(40.0), Some(40.0)], &DetectSettings::default(), &[], &extra);
    assert!(d.cuts[0].time < 42.0 && d.cuts[0].time > 41.6, "{}", d.cuts[0].time);
}

#[test]
fn vitesse_de_la_platine() {
    let env = synth(&[('n', 2.0), ('m', 103.0), ('n', 1.0), ('m', 51.5), ('n', 1.0), ('m', 77.25), ('n', 3.0)]);
    let extra = DetectExtra { speed: Some(1.03), ..Default::default() };
    let d = detect(&env, &[Some(100.0), Some(50.0), Some(75.0)], &DetectSettings::default(), &[], &extra);
    near(d.cuts[0].time, 105.6, 0.6);
    near(d.cuts[1].time, 158.1, 0.6);
}

#[test]
fn disque_entier_retournement() {
    let mut r = Noise(5);
    let mut x = Vec::new();
    let mut add = |d: f64, f: &mut dyn FnMut(f64, &mut Noise) -> f64| {
        for j in 0..samples(d) {
            x.push(f(j as f64 / 8000.0, &mut r) as f32);
        }
    };
    let music = |freq: f64| move |t: f64, r: &mut Noise| 0.3 * sine(freq, t) + 0.02 * r.next();
    add(3.0, &mut |_, r| 0.002 * r.next());
    add(180.0, &mut music(220.0));
    add(1.5, &mut |_, r| 0.002 * r.next());
    add(200.0, &mut music(330.0));
    add(7.0, &mut |t, r| 0.003 * r.next() + if t % 1.8 < 0.004 { 0.4 } else { 0.0 });
    add(3.0, &mut |_, _| 0.0);
    add(0.05, &mut |_, r| 0.6 * r.next());
    add(4.0, &mut |_, r| 0.003 * r.next());
    add(150.0, &mut music(262.0));
    add(1.5, &mut |_, r| 0.002 * r.next());
    add(160.0, &mut music(196.0));
    add(5.0, &mut |_, r| 0.003 * r.next());
    let env = compute_envelope(&x, SR);
    let at = find_side_split(&env, &DetectSettings::default(), Some(380.0 / 690.0));
    assert!(at > 384.5 && at < 399.05, "{at}");
    let first = Envelope { db: env.db[..(at / env.hop).round() as usize].to_vec(), hop: env.hop };
    let d = run(&first, &[Some(180.0), Some(200.0)]);
    near(d.cuts[0].time, 184.1, 0.6);
    assert!(d.bounds.end < 386.5);
}

#[test]
fn silence_numerique_ignore() {
    let mut env = synth(&[('n', 3.0), ('m', 120.0), ('n', 1.5), ('m', 100.0), ('n', 8.0)]);
    let zeros = (4.0 / env.hop).round() as usize;
    env.db.extend(std::iter::repeat_n(-180.0, zeros));
    let d = run(&env, &[Some(120.0), Some(100.0)]);
    near(d.bounds.start, 2.7, 0.3);
    assert!(d.bounds.end < 226.0);
}

#[test]
fn decodage_pour_l_analyse() {
    let index = tone_index();
    let pcm = sillon::audio::decode_for_analysis(&index).unwrap();
    near(pcm.len() as f64 / 8000.0, index.duration, 0.05);
    // son, blanc, son : l'enveloppe doit montrer le creux au milieu
    let env = compute_envelope(&pcm, 8000);
    let level = |a: f64, b: f64| {
        let slice = &env.db[(a / env.hop) as usize..(b / env.hop) as usize];
        slice.iter().map(|&v| f64::from(v)).sum::<f64>() / slice.len() as f64
    };
    assert!(level(0.5, 2.0) - level(3.4, 3.8) > 20.0, "{} {}", level(0.5, 2.0), level(3.4, 3.8));
}

#[test]
fn reechantillonnage() {
    let tone = |f: f64, rate: u32| -> Vec<f32> { (0..rate).map(|i| sine(f, f64::from(i) / f64::from(rate)) as f32).collect() };
    let rms = |x: &[f32]| (x[200..x.len() - 200].iter().map(|&v| f64::from(v * v)).sum::<f64>() / (x.len() - 400) as f64).sqrt();
    let low = sillon::audio::resample(&tone(440.0, 44100), 44100, 8000);
    assert_eq!(low.len(), 8000);
    near(rms(&low), std::f64::consts::FRAC_1_SQRT_2, 0.01);
    // au-delà de 4 kHz le son doit disparaître au lieu de se replier
    assert!(rms(&sillon::audio::resample(&tone(7000.0, 44100), 44100, 8000)) < 0.02);
}

/// Sillon fermé après la dernière note : grondement plus fort que les silences entre les pistes,
/// craquement à chaque tour (45 tours : 1,33 s), puis le bras qui se lève et le bruit du préampli.
fn face_avec_blanc_de_fin(fade: bool) -> Vec<f32> {
    let mut r = Noise(9);
    let mut x = Vec::new();
    let mut add = |d: f64, f: &mut dyn FnMut(f64, f64, &mut Noise) -> f64| {
        for j in 0..samples(d) {
            x.push(f(j as f64 / 8000.0, d, &mut r) as f32);
        }
    };
    let music = |freq: f64| move |t: f64, _: f64, r: &mut Noise| 0.3 * sine(freq, t) + 0.02 * r.next();
    add(2.0, &mut |_, _, r| 0.002 * r.next());
    add(150.0, &mut music(220.0));
    add(1.5, &mut |_, _, r| 0.002 * r.next());
    add(180.0, &mut music(330.0));
    add(1.5, &mut |_, _, r| 0.002 * r.next());
    add(160.0, &mut |t, d, r| {
        let gain = if fade { ((d - t) / 8.0).clamp(0.0, 1.0) } else { 1.0 };
        (0.3 * sine(262.0, t) + 0.02 * r.next()) * gain
    });
    add(90.0, &mut |t, _, r| 0.03 * sine(31.0, t) + 0.004 * r.next() + if t % 1.333 < 0.004 { 0.4 } else { 0.0 });
    add(0.2, &mut |_, _, r| 0.5 * r.next());
    add(5.0, &mut |_, _, r| 0.0003 * r.next());
    x
}

#[test]
fn blanc_de_fin_ignore() {
    let env = compute_envelope(&face_avec_blanc_de_fin(false), SR);
    let d = run(&env, &[Some(150.0), Some(180.0), Some(160.0)]);
    let runout = d.bounds.runout.expect("blanc de fin non repéré");
    near(runout, 495.0, 0.3);
    near(d.bounds.end, 496.0, 0.3);
    near(d.cuts[0].time, 153.1, 0.6);
    near(d.cuts[1].time, 334.6, 0.6);
    assert!(d.cuts.iter().all(|c| c.confident));
    near(d.scale.unwrap(), 1.0, 0.01);
}

#[test]
fn blanc_de_fin_apres_un_fondu() {
    let env = compute_envelope(&face_avec_blanc_de_fin(true), SR);
    let d = run(&env, &[Some(150.0), Some(180.0), Some(160.0)]);
    // le fondu est gardé jusqu'à ce qu'il se perde dans le bruit du sillon
    let runout = d.bounds.runout.expect("blanc de fin non repéré");
    assert!(runout > 492.0 && runout < 495.3, "{runout}");
}

#[test]
fn pas_de_blanc_de_fin_sans_bruit() {
    let d = run(&base_parts(), &[Some(42.0), Some(69.0), Some(37.0)]);
    assert!(d.bounds.runout.is_none());
}

/// Morceau rythmé : coups de 0,3 s séparés de trous presque silencieux de 0,15 s.
fn beats(d: f64, freqs: [f64; 3]) -> Part {
    part(d, move |t, _| if t % 0.45 < 0.3 { chord(freqs, 0.12, 0.003, t) } else { 0.002 * rnd() })
}

#[test]
fn trous_de_batterie_ne_sont_pas_des_blancs() {
    // la piste suivante commence par des coups brefs séparés de grands trous
    let x = build(&mut [
        hiss(2.0, 0.002),
        beats(40.0, [220.0, 277.0, 330.0]),
        hiss(1.0, 0.002),
        // deux secondes de coups secs, puis le morceau
        part(40.0, |t, _| if t > 2.0 || t % 0.45 < 0.12 { chord([196.0, 247.0, 294.0], 0.15, 0.003, t) } else { 0.001 * rnd() }),
        hiss(3.0, 0.002),
    ]);
    let env = compute_envelope(&x, SR);
    let extra = DetectExtra { pcm: Some((&x, SR)), ..Default::default() };
    let d = detect(&env, &[Some(40.0), Some(40.0)], &DetectSettings::default(), &[], &extra);
    // dans le blanc (42 → 43 s), jamais après le premier coup de la piste suivante
    assert!(d.cuts[0].time > 41.9 && d.cuts[0].time < 43.0, "{}", d.cuts[0].time);
}

#[test]
fn piste_suivante_qui_commence_en_sourdine() {
    // fin nette, puis un début très doux qui monte lentement : pas de « reprise »
    let x = build(&mut [
        hiss(2.0, 0.002),
        beats(40.0, [220.0, 277.0, 330.0]),
        part(46.0, |t, _| chord([262.0, 330.0, 392.0], 0.12, 0.002, t) * (0.02 + 0.98 * ((t - 8.0) / 8.0).clamp(0.0, 1.0))),
        hiss(3.0, 0.002),
    ]);
    let env = compute_envelope(&x, SR);
    let extra = DetectExtra { pcm: Some((&x, SR)), ..Default::default() };
    let d = detect(&env, &[Some(40.0), Some(46.0)], &DetectSettings::default(), &[], &extra);
    near(d.cuts[0].time, 42.0, 0.6);
}
