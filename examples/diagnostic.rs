//! Diagnostic de la découpe, sans interface : mêmes étapes que l'appli.
//! cargo run --release --example diagnostic -- <fichier.mp3> <id Discogs ou mbid> <face> [début] [fin]

use sillon::audio::{self, ANALYSIS_RATE};
use sillon::detect::{self, compute_envelope, DetectExtra, DetectSettings, Envelope, TrackAnchor};
use sillon::fingerprint::{chroma, Chroma};
use sillon::reference;
use sillon::tracklist::build_sides;

fn t(s: f64) -> String {
    format!("{}:{:05.2}", (s / 60.0).floor(), s % 60.0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (file, id, letter) = (&args[0], &args[1], &args[2]);
    let release = match id.parse::<u64>() {
        Ok(n) => sillon::discogs::release(n).expect("fiche Discogs"),
        Err(_) => sillon::musicbrainz::release_from_mb(id, true).expect("fiche MusicBrainz"),
    };
    let sides = build_sides(&release);
    let side = sides.iter().find(|s| &s.letter == letter).expect("face").clone();
    println!("{} — {} ({})", release.title, side.letter, release.uri);
    let index = sillon::mp3::index_mp3(std::fs::read(file).unwrap()).unwrap();
    let pcm = audio::decode_for_analysis(&index).unwrap();
    let total = pcm.len() as f64 / ANALYSIS_RATE as f64;
    let from: f64 = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let to: f64 = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(total);
    let pcm = pcm[(from * ANALYSIS_RATE as f64) as usize..((to * ANALYSIS_RATE as f64) as usize).min(pcm.len())].to_vec();
    let env: Envelope = compute_envelope(&pcm, ANALYSIS_RATE);
    let ch: Chroma = chroma(&pcm, ANALYSIS_RATE);
    let mut tracks = side.tracks.clone();
    let artist = sillon::discogs::join_artists(&release.artists);
    let mut anchors: Vec<Option<reference::Anchor>> = vec![None; tracks.len()];
    if let Ok(Some(apple)) = reference::find_apple_album(&artist, &release.title, tracks.len()) {
        println!("Apple Music : {} ({} pistes)", apple.name, apple.tracks.len());
        let m = reference::match_tracks(&tracks, &apple.tracks);
        for (i, (tr, f)) in tracks.iter_mut().zip(&m).enumerate() {
            if let Some(r) = f {
                println!("  {} ↔ {} ({:.1} s, fiche {:?})", tr.title, r.title, r.duration, tr.duration);
                if r.duration > 0.0 && tr.duration.is_none_or(|d| (r.duration - d).abs() <= 4.0) {
                    tr.duration = Some(r.duration);
                }
                if let Some(url) = &r.preview_url {
                    let p = sillon::http::bytes(url).ok().and_then(|b| audio::decode(b, "m4a").ok());
                    anchors[i] = p.and_then(|p| reference::anchor(&ch, &audio::resample(&p.mono(), p.rate, ANALYSIS_RATE), ANALYSIS_RATE));
                }
            } else {
                println!("  {} : pas d'équivalent Apple", tr.title);
            }
        }
    }
    let raw = anchors.clone();
    let anchors = reference::consistent(&anchors);
    for (i, (a, r)) in anchors.iter().zip(&raw).enumerate() {
        println!("  repère {} : retenu {:?} / brut {:?}", tracks[i].title, a.map(|a| (t(a.time), a.speed)), r.map(|a| (t(a.time), a.score, a.speed)));
    }
    let durations: Vec<Option<f64>> = tracks.iter().map(|t| t.duration).collect();
    let ta: Vec<Option<TrackAnchor>> = anchors.iter().map(|a| a.map(|a| TrackAnchor { time: a.time, length: a.length })).collect();
    let extra = DetectExtra { pcm: Some((&pcm, ANALYSIS_RATE)), chroma: Some(&ch), speed: reference::turntable_speed(&anchors) };
    let d = detect::detect(&env, &durations, &DetectSettings::default(), &ta, &extra);
    println!("musique {} → {} (blanc de fin {:?}), échelle {:?}, vitesse {:?}", t(d.bounds.start), t(d.bounds.end), d.bounds.runout.map(t), d.scale, extra.speed);
    for (i, (c, w)) in d.cuts.iter().zip(&d.why).enumerate() {
        println!(
            "coupe {} → {} : {} ({:?}, force {:.2}, attendue {}){}",
            tracks[i].title,
            tracks[i + 1].title,
            t(c.time + from),
            w.source,
            w.score,
            w.expected.map(|e| t(e + from)).unwrap_or_default(),
            if c.confident { "" } else { " À VÉRIFIER" }
        );
    }
    if let Ok(z) = std::env::var("ZOOM") {
        let v: Vec<f64> = z.split(',').map(|x| x.parse().unwrap()).collect();
        zoom(&env, &pcm, v[0] - from, v[1] - from);
    }
    if let Ok(z) = std::env::var("CANDIDATS") {
        let v: Vec<f64> = z.split(',').map(|x| x.parse().unwrap()).collect();
        for c in detect::boundary_candidates(&env, d.bounds, &DetectSettings::default(), &extra) {
            if c.time + from >= v[0] && c.time + from <= v[1] {
                println!("  candidat {} force {:.1}{}", t(c.time + from), c.score, if c.harmonic { " (harmonie)" } else { "" });
            }
        }
    }
    println!("candidats : {}", d.candidates.iter().map(|c| t(c + from)).collect::<Vec<_>>().join(" "));
}

#[allow(dead_code)]
fn zoom(env: &Envelope, pcm: &[f32], a: f64, b: f64) {
    let fine = detect::smooth(env, 0.05);
    let line: Vec<String> = ((a / env.hop) as usize..(b / env.hop) as usize).step_by(2).map(|i| format!("{}:{:.0}", t(i as f64 * env.hop), fine[i])).collect();
    println!("{}", line.join(" "));
    for x in [a, (a + b) / 2.0, b] {
        println!("refine_onset({}) = {}", t(x), t(detect::refine_onset(pcm, ANALYSIS_RATE, x)));
    }
}
