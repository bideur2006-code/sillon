//! Détection des points de coupe sur l'enregistrement d'une face de vinyle, à partir d'une
//! enveloppe d'énergie (dB) à faible résolution.

use crate::fingerprint::{hann, Chroma, CHROMA_HOP};
use rayon::prelude::*;
use rustfft::{num_complex::Complex, FftPlanner};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DetectSettings {
    /// marge gardée avant le début de la musique (s)
    pub lead_margin: f64,
    /// marge gardée après la fin de la musique (s)
    pub tail_margin: f64,
    /// silence laissé avant le début de chaque piste (s)
    pub pre_roll: f64,
    /// tolérance autour de la coupe attendue (s)
    pub search_window: f64,
    /// seuil musique / silence, 0..1 (plus haut = coupe plus tôt dans le silence)
    pub sensitivity: f64,
}

impl Default for DetectSettings {
    fn default() -> Self {
        Self { lead_margin: 0.3, tail_margin: 1.0, pre_roll: 0.4, search_window: 12.0, sensitivity: 0.4 }
    }
}

#[derive(Clone, Default)]
pub struct Envelope {
    /// dB par fenêtre
    pub db: Vec<f32>,
    /// durée d'une fenêtre (s)
    pub hop: f64,
}

const HOP: f64 = 0.02;

pub fn compute_envelope(x: &[f32], sample_rate: u32) -> Envelope {
    let window = ((f64::from(sample_rate) * HOP).round() as usize).max(1);
    let db: Vec<f32> = x
        .par_chunks_exact(window)
        .map(|chunk| {
            let sum: f64 = chunk.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
            (20.0 * ((sum / window as f64).sqrt() + 1e-9).log10()) as f32
        })
        .collect();
    Envelope { db: declick(&db, 4), hop: window as f64 / f64::from(sample_rate) }
}

/// Filtre médian (±r fenêtres) : efface les craquements du vinyle, garde les vrais silences.
fn declick(db: &[f32], r: usize) -> Vec<f32> {
    (0..db.len())
        .into_par_iter()
        .map_init(Vec::new, |buffer: &mut Vec<f32>, i| {
            buffer.clear();
            buffer.extend_from_slice(&db[i.saturating_sub(r)..(i + r + 1).min(db.len())]);
            let middle = buffer.len() / 2;
            *buffer.select_nth_unstable_by(middle, f32::total_cmp).1
        })
        .collect()
}

/// Moyenne glissante (en puissance) sur `seconds`, résultat en dB.
pub fn smooth(env: &Envelope, seconds: f64) -> Vec<f32> {
    let half = ((seconds / env.hop / 2.0).round() as usize).max(1);
    let n = env.db.len();
    let mut power = Vec::with_capacity(n + 1);
    power.push(0.0f64);
    let mut total = 0.0;
    for &v in &env.db {
        total += 10f64.powf(f64::from(v) / 10.0);
        power.push(total);
    }
    (0..n)
        .map(|i| {
            let a = i.saturating_sub(half);
            let b = (i + half + 1).min(n);
            // la différence de sommes cumulées peut tomber très légèrement sous zéro
            (10.0 * (((power[b] - power[a]) / (b - a) as f64).max(0.0) + 1e-18).log10()) as f32
        })
        .collect()
}

fn threshold(smoothed: &[f32], sensitivity: f64) -> f64 {
    // Le plancher est le moment le plus calme. Les silences numériques (pause pendant qu'on
    // retourne le disque, bras levé) descendent bien plus bas que le souffle d'un vinyle : on les
    // ignore, sinon le souffle du sillon passerait pour de la musique.
    let floor = smoothed.iter().copied().filter(|&v| v > -90.0).reduce(f32::min).unwrap_or(-90.0);
    let mut sorted = smoothed.to_vec();
    sorted.sort_unstable_by(f32::total_cmp);
    let loud = sorted.get(sorted.len() / 2).copied().unwrap_or(-90.0);
    f64::from(floor) + f64::from(loud - floor) * sensitivity
}

#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub start: f64,
    pub end: f64,
    /// instant où la musique s'arrête quand un blanc de fin (sillon fermé) a été retiré
    pub runout: Option<f64>,
}

/// Blanc de fin de face : après la dernière note, le diamant tourne dans le sillon fermé
/// (grondement, craquement à chaque tour, parfois le bruit du bras qui se lève) jusqu'à l'arrêt de
/// l'enregistrement. Ce bruit peut être plus fort que les silences entre les morceaux : il passait
/// alors pour de la musique, la dernière piste s'allongeait et toutes les coupes se décalaient.
///
/// Méthode : la musique est la dernière zone forte d'au moins 8 s (niveau médian sur 3 s, insensible
/// aux craquements), on mesure le bruit du sillon juste après, puis on suit le fondu final jusqu'à
/// ce qu'il rejoigne ce bruit. Renvoie la fin de la musique si au moins 2 s de blanc la suivent.
pub fn find_runout(env: &Envelope) -> Option<f64> {
    let hop = env.hop;
    let n = env.db.len();
    let frames = |seconds: f64| ((seconds / hop).round() as usize).max(1);
    if n < frames(12.0) {
        return None;
    }
    let slow = declick(&env.db, frames(1.5));
    let quick = declick(&env.db, frames(0.25));
    let mut levels: Vec<f32> = slow.iter().copied().filter(|&v| v > -90.0).collect();
    if levels.is_empty() {
        return None;
    }
    levels.sort_unstable_by(f32::total_cmp);
    let loud = levels[levels.len() * 7 / 10];
    let limit = loud - 18.0;
    // dernière zone forte d'au moins 8 s, en partant de la fin
    let need = frames(8.0);
    let mut count = 0;
    let mut music_end = None;
    for i in (0..n).rev() {
        if slow[i] >= limit {
            count += 1;
            if count >= need {
                music_end = Some(i + count - 1);
                break;
            }
        } else {
            count = 0;
        }
    }
    let m = music_end?;
    // bruit du sillon vide : les 10 s qui suivent (le bras est rarement levé avant)
    let mut tail: Vec<f32> = slow[m + 1..(m + 1 + frames(10.0)).min(n)].iter().copied().filter(|&v| v > -90.0).collect();
    if tail.len() < frames(2.0) {
        return None;
    }
    tail.sort_unstable_by(f32::total_cmp);
    let noise = tail[tail.len() / 2];
    if loud - noise < 15.0 {
        return None; // pas assez calme pour être sûr que ce n'est plus de la musique
    }
    // le fondu final continue tant qu'il dépasse nettement ce bruit
    let end = (m..n).find(|&k| quick[k] < noise + 6.0)?;
    ((n - end) as f64 * hop >= 2.0).then(|| end as f64 * hop)
}

/// Début et fin de la musique : on ignore la pose du diamant et le sillon de fin.
pub fn find_music_bounds(env: &Envelope, s: &DetectSettings) -> Bounds {
    let sm = smooth(env, 1.0);
    let thr = threshold(&sm, s.sensitivity);
    let n = sm.len();
    if n == 0 {
        return Bounds { start: 0.0, end: 0.0, runout: None };
    }
    let above = |v: f32| f64::from(v) >= thr;
    let sustain = ((2.0 / env.hop).round() as usize).max(1);
    let mut start = (0..n).find(|&i| sm[i..(i + sustain).min(n)].iter().all(|&v| above(v))).unwrap_or(0);
    let mut end = (0..n)
        .rev()
        .find(|&i| sm[(i + 1).saturating_sub(sustain)..=i].iter().all(|&v| above(v)))
        .unwrap_or(n - 1);
    // affinage : le lissage d'1 s avance le début d'environ 0,5 s
    let fine = smooth(env, 0.06);
    let r = (1.5 / env.hop).round() as usize;
    if let Some(i) = (start.saturating_sub(r)..=(start + r).min(n - 1)).find(|&i| above(fine[i])) {
        start = i;
    }
    if let Some(i) = (end.saturating_sub(r)..=(end + r).min(n - 1)).rev().find(|&i| above(fine[i])) {
        end = i;
    }
    let mut music_end = (end + 1) as f64 * env.hop;
    // le blanc de fin ne fait que raccourcir : s'il est sous le seuil, il était déjà ignoré
    let runout = find_runout(env).filter(|&t| t < music_end - 0.5 && t > start as f64 * env.hop + 5.0);
    if let Some(t) = runout {
        music_end = t;
    }
    Bounds {
        start: (start as f64 * env.hop - s.lead_margin).max(0.0),
        end: (music_end + s.tail_margin).min(n as f64 * env.hop),
        runout,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    /// instant de coupe proposé (s)
    pub time: f64,
    /// force de la frontière
    pub score: f64,
    /// trouvée par un changement d'harmonie (enchaînement sans silence)
    pub harmonic: bool,
}

/// Données facultatives qui rendent la détection plus fine.
#[derive(Clone, Copy, Default)]
pub struct DetectExtra<'a> {
    /// audio mono et son taux : cale le début de chaque piste à 5 ms près
    pub pcm: Option<(&'a [f32], u32)>,
    /// empreinte musicale : repère les enchaînements sans silence
    pub chroma: Option<&'a Chroma>,
    /// vitesse mesurée de la platine (durée enregistrée / durée d'origine)
    pub speed: Option<f64>,
}

/// « Platitude » du spectre (200 Hz – 3,5 kHz) : proche de 1 pour un souffle (sillon vide),
/// proche de 0 pour de la musique.
pub fn flatness(pcm: &[f32], sr: u32, from: f64, to: f64) -> f64 {
    const N: usize = 512;
    if pcm.len() < N {
        return 0.0;
    }
    let a = (from * f64::from(sr)).floor().max(0.0) as usize;
    let b = ((to * f64::from(sr)).floor().max(0.0) as usize).min(pcm.len() - N);
    if b <= a {
        return 0.0;
    }
    let window = hann(N);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N);
    let mut buffer = vec![Complex::default(); N];
    let k0 = (200 * N).div_ceil(sr as usize);
    let k1 = (3500 * N / sr as usize).min(N / 2);
    let mut total = 0.0;
    let mut frames = 0;
    for s in (a..=b).step_by(N) {
        let samples = &pcm[s..s + N];
        let energy: f64 = samples.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
        if energy < 1e-10 {
            continue; // silence numérique : rien à mesurer
        }
        for ((o, &v), &w) in buffer.iter_mut().zip(samples).zip(&window) {
            *o = Complex::new(v * w, 0.0);
        }
        fft.process(&mut buffer);
        let (mut log_sum, mut sum) = (0.0, 0.0);
        for bin in &buffer[k0..=k1] {
            let p = f64::from(bin.norm_sqr()) + 1e-20;
            log_sum += p.ln();
            sum += p;
        }
        let count = (k1 - k0 + 1) as f64;
        total += (log_sum / count).exp() / (sum / count);
        frames += 1;
    }
    if frames > 0 {
        total / f64::from(frames)
    } else {
        0.0
    }
}

/// Début exact de la piste suivante, à 5 ms près, sur l'audio en pleine résolution.
pub fn refine_onset(pcm: &[f32], sr: u32, approx: f64) -> f64 {
    const STEP: f64 = 0.005;
    let rate = f64::from(sr);
    let w = ((STEP * rate).round() as usize).max(1);
    let from = ((approx - 0.6) * rate).floor().max(0.0) as usize;
    let to = (((approx + 0.4) * rate).floor().max(0.0) as usize).min(pcm.len());
    let n = to.saturating_sub(from) / w;
    if n < 20 {
        return approx;
    }
    let db: Vec<f64> = (0..n)
        .map(|k| {
            let sum: f64 =
                pcm[from + k * w..from + (k + 1) * w].iter().map(|&v| f64::from(v) * f64::from(v)).sum();
            10.0 * (sum / w as f64 + 1e-12).log10()
        })
        .collect();
    let ia = (((approx - from as f64 / rate) / STEP).round().max(0.0) as usize).min(n - 1);
    // le moment le plus calme juste avant (le premier en cas d'égalité)
    let m = (ia.saturating_sub(100)..=ia).min_by(|&a, &b| db[a].total_cmp(&db[b])).unwrap_or(ia);
    let peak = db[ia..(ia + 80).min(n)].iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if peak - db[m] < 6.0 {
        return approx;
    }
    let thr = db[m] + 0.25 * (peak - db[m]);
    (m..n).find(|&k| db[k] >= thr).map_or(approx, |k| from as f64 / rate + k as f64 * STEP)
}

/// Changement d'harmonie entre les 4 s avant et les 4 s après chaque instant (0 = identiques,
/// 1 = complètement différentes).
pub fn harmonic_novelty(ch: &Chroma) -> Vec<f32> {
    let span = (4.0 / CHROMA_HOP).round() as usize;
    let n = ch.frames();
    let mut sorted = ch.energy.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    let floor = sorted.get(n / 2).copied().unwrap_or(0.0) * 0.02;
    let mut sums = vec![[0f64; 12]; n + 1];
    let mut counts = vec![0usize; n + 1];
    for i in 0..n {
        let ok = ch.energy[i] > floor;
        counts[i + 1] = counts[i] + usize::from(ok);
        let mut next = sums[i];
        if ok {
            for (s, &v) in next.iter_mut().zip(&ch.data[i]) {
                *s += f64::from(v);
            }
        }
        sums[i + 1] = next;
    }
    let mut out = vec![0f32; n];
    for i in span..n.saturating_sub(span) {
        if (counts[i] - counts[i - span]) * 2 < span || (counts[i + span] - counts[i]) * 2 < span {
            continue;
        }
        let (mut dot, mut na, mut nb) = (0.0, 0.0, 0.0);
        for c in 0..12 {
            let a = sums[i][c] - sums[i - span][c];
            let b = sums[i + span][c] - sums[i][c];
            dot += a * b;
            na += a * a;
            nb += b * b;
        }
        if na != 0.0 && nb != 0.0 {
            out[i] = (1.0 - dot / (na * nb).sqrt()) as f32;
        }
    }
    out
}

/// Vrai si `i` est le maximum de sa zone (±half), le premier en cas d'égalité.
fn is_peak(score: &[f32], i: usize, lo: usize, hi: usize, half: usize) -> bool {
    (lo.max(i.saturating_sub(half))..=hi.min(i + half)).all(|k| !(score[k] > score[i] || (score[k] == score[i] && k < i)))
}

/// Frontières possibles entre deux pistes : un moment calme (par rapport au volume local) suivi
/// d'une reprise. Couvre les vrais silences et le « fondu puis attaque immédiate ».
pub fn boundary_candidates(env: &Envelope, bounds: Bounds, s: &DetectSettings, extra: &DetectExtra) -> Vec<Candidate> {
    let fine = smooth(env, 0.05);
    let local = smooth(env, 10.0);
    let hop = env.hop;
    let n = fine.len();
    let back = (0.6 / hop).round() as usize;
    let ahead = (0.4 / hop).round() as usize;
    let lo = back.max(((bounds.start + 8.0) / hop).round().max(0.0) as usize);
    let hi = (n as i64 - ahead as i64 - 1).min(((bounds.end - 8.0) / hop).round() as i64);
    let mut out: Vec<Candidate> = Vec::new();
    if hi >= lo as i64 {
        let hi = hi as usize;
        let mut score = vec![0f32; n];
        for i in lo..=hi {
            let min = fine[i - back..=i].iter().copied().fold(f32::INFINITY, f32::min);
            let after = fine[i + 1..=i + ahead].iter().map(|&v| f64::from(v)).sum::<f64>() / ahead as f64;
            let dip = f64::from(local[i] - min); // calme par rapport au morceau autour
            let rise = after - f64::from(min); // reprise après le calme
            score[i] = (dip.min(rise + 6.0).max(0.0) * 0.5 + rise.min(dip + 6.0).max(0.0) * 0.5) as f32;
        }
        let half = (1.5 / hop).round() as usize;
        let reach = 10.0 / hop;
        for i in lo..=hi {
            if score[i] < 6.0 || !is_peak(&score, i, lo, hi, half) {
                continue;
            }
            // zones calmes (à 3 dB du minimum) : la plus longue est le vrai blanc entre deux
            // pistes ; les petits trous entre les premiers coups de la piste suivante ne
            // comptent pas (sinon la coupe tombe après sa première note)
            // zones calmes jusqu'à 3 s en arrière : le vrai blanc peut précéder les premiers coups
            // brefs de la piste suivante (séparés de petits trous parfois plus calmes que le
            // souffle du sillon). La plus longue l'emporte, si rien de long ne la sépare de i.
            let start = i.saturating_sub(back + (3.0 / hop).round() as usize);
            let floor = fine[i - back..=i].iter().copied().fold(f32::INFINITY, f32::min);
            // « calme » : proche du minimum, ou franchement sous le niveau de la musique
            let limit = (fine[start..=i].iter().copied().fold(f32::INFINITY, f32::min).max(floor - 12.0) + 6.0)
                .max(local[i] - 30.0);
            let zone_at = |k: usize| {
                let (mut za, mut zb) = (k, k);
                while za > 0 && ((k - za) as f64) < reach && fine[za - 1] <= limit {
                    za -= 1;
                }
                while zb < n - 1 && ((zb - k) as f64) < reach && fine[zb + 1] <= limit {
                    zb += 1;
                }
                (za, zb)
            };
            let max_burst = (0.6 / hop).round() as usize;
            let mut zones: Vec<(usize, usize)> = Vec::new();
            let mut k = start;
            while k <= i {
                if fine[k] <= limit {
                    let z = zone_at(k);
                    zones.push(z);
                    k = z.1 + 1;
                } else {
                    k += 1;
                }
            }
            // la zone la plus proche de i qui contient le minimum local
            let near_i = zones.iter().copied().rev().find(|z| z.1 + back >= i).unwrap_or((i, i));
            let (mut a, mut b) = near_i;
            for &(za, zb) in &zones {
                if zb - za <= b - a || zb >= near_i.0 {
                    continue;
                }
                // entre cette zone et celle de i : seulement des coups brefs
                let mut run = 0;
                let mut ok = true;
                for &v in &fine[zb + 1..near_i.0] {
                    run = if v > limit { run + 1 } else { 0 };
                    if run > max_burst {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    (a, b) = (za, zb);
                }
            }
            let m = (a..=b).min_by(|&x, &y| fine[x].total_cmp(&fine[y])).unwrap_or(a);
            // le souffle du blanc varie de quelques dB : le blanc dure tant qu'on reste bien
            // en dessous de la musique
            let still_quiet = (floor + 8.0).min(local[m] - 15.0).max(limit);
            while b < n - 1 && fine[b + 1] <= still_quiet {
                b += 1;
            }
            let mut onset = (b + 1) as f64 * hop;
            // un blanc très court (moins d'un tiers de seconde) ressemble au trou entre deux
            // coups de batterie : il compte beaucoup moins qu'un vrai blanc
            let quiet = (b - a + 1) as f64 * hop;
            let short = ((quiet - 0.08) / 0.32).clamp(0.3, 1.0);
            let mut total = f64::from(score[i]) * short;
            if let Some((pcm, sr)) = extra.pcm {
                onset = refine_onset(pcm, sr, onset);
                // le calme est-il le souffle du sillon vide ? Seulement s'il est vraiment calme :
                // sur un vrai disque, batterie et cymbales ressemblent aussi à un souffle
                let quiet_from = (a as f64 * hop).max(onset - 1.2);
                if local[m] - fine[m] >= 20.0
                    && onset - quiet_from >= 0.15
                    && flatness(pcm, sr, quiet_from, onset - 0.03) > 0.3
                {
                    total += 6.0;
                }
            }
            // fondu de sortie juste avant : le niveau baisse pendant plusieurs secondes
            let k6 = (6.0 / hop).round() as usize;
            let k2 = (2.0 / hop).round() as usize;
            if m > k6 {
                let sum = |r: std::ops::Range<usize>| fine[r].iter().map(|&v| f64::from(v)).sum::<f64>();
                let drop = (sum(m - k6..m - k6 + k2) - sum(m - k2..m)) / k2 as f64;
                if drop >= 12.0 && local[m] - fine[m - k6] < 6.0 {
                    total += 4.0;
                }
            }
            // jamais après le début de la piste suivante : on ne mange pas la première note
            let time = (onset - s.pre_roll).max(a as f64 * hop).min(onset - 0.02);
            out.push(Candidate { time, score: total, harmonic: false });
        }
    }
    // fin nette suivie d'un début très doux (la piste suivante commence en sourdine) :
    // pas de reprise juste après le calme, mais le niveau reste nettement plus bas
    {
        let k2 = (2.0 / hop).round() as usize;
        let lo2 = lo.max(k2);
        let hi2 = (n as i64 - k2 as i64 - 1).min(((bounds.end - 8.0) / hop).round() as i64);
        if hi2 > lo2 as i64 {
            let hi2 = hi2 as usize;
            let mut prefix = vec![0f64; n + 1];
            for (j, &v) in fine.iter().enumerate() {
                prefix[j + 1] = prefix[j] + f64::from(v);
            }
            let mean = |a: usize, b: usize| (prefix[b] - prefix[a]) / (b - a) as f64;
            let mut drop = vec![0f32; n];
            for i in lo2..=hi2 {
                drop[i] = (mean(i - k2, i) - mean(i, i + k2)) as f32;
            }
            let half = (3.0 / hop).round() as usize;
            let k03 = (0.3 / hop).round() as usize;
            for i in lo2..=hi2 {
                if f64::from(drop[i]) < 10.0 || !is_peak(&drop, i, lo2, hi2, half) {
                    continue;
                }
                // niveau du morceau qui finit : sa moyenne sur 10 s (les trous entre les coups
                // de batterie font baisser la moyenne des 2 dernières secondes)
                let before = mean(i - k2, i).max(f64::from(local[i - k2]));
                let d = before - mean(i, i + k2);
                if d < 14.0 {
                    continue;
                }
                // le calme qui suit doit durer : aucun retour au niveau d'avant
                let loudest_after = fine[i + k03..i + k2].iter().copied().fold(f32::NEG_INFINITY, f32::max);
                if f64::from(loudest_after) > before - 6.0 {
                    continue;
                }
                // la coupe suit le dernier moment fort
                let last_loud = (i.saturating_sub(k2)..i + k2).rev().find(|&k| f64::from(fine[k]) >= before - 6.0);
                let Some(last_loud) = last_loud else { continue };
                let time = (last_loud + 1) as f64 * hop + 0.05;
                if out.iter().any(|c| (c.time - time).abs() < 1.5) {
                    continue;
                }
                out.push(Candidate { time, score: ((d - 8.0) * 1.5).min(20.0), harmonic: false });
            }
            out.sort_by(|x, y| x.time.total_cmp(&y.time));
        }
    }
    // enchaînements sans silence : changements d'harmonie marqués
    if let Some(chroma) = extra.chroma.filter(|c| c.frames() > 100) {
        let novelty = harmonic_novelty(chroma);
        let half = (3.0 / CHROMA_HOP).round() as usize;
        let i0 = ((bounds.start + 8.0) / CHROMA_HOP).ceil().max(0.0) as usize;
        let i1 = (novelty.len() as i64 - 1).min(((bounds.end - 8.0) / CHROMA_HOP).floor() as i64);
        if i1 >= i0 as i64 {
            let i1 = i1 as usize;
            for i in i0..=i1 {
                if novelty[i] < 0.25 || !is_peak(&novelty, i, i0, i1, half) {
                    continue;
                }
                let time = i as f64 * CHROMA_HOP;
                // seulement là où rien n'a été vu : renforcer les frontières existantes
                // avantagerait aussi les changements d'accords dans un morceau
                if !out.iter().any(|c| (c.time - time).abs() < 2.0) {
                    out.push(Candidate {
                        time,
                        score: ((f64::from(novelty[i]) - 0.2) * 40.0).min(14.0),
                        harmonic: true,
                    });
                }
            }
            out.sort_by(|x, y| x.time.total_cmp(&y.time));
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
pub struct Cut {
    pub time: f64,
    pub confident: bool,
}

/// Repère sûr dans une piste : un extrait de l'original retrouvé dans l'enregistrement.
#[derive(Clone, Copy, Debug)]
pub struct TrackAnchor {
    pub time: f64,
    pub length: f64,
}

/// Durée enregistrée / durée d'origine : la vitesse mesurée de la platine, sinon la longueur de
/// la musique divisée par la somme des durées.
fn duration_scale(bounds: Bounds, durations: &[f64], speed: Option<f64>) -> f64 {
    let total: f64 = durations.iter().sum();
    speed.unwrap_or(if total > 0.0 { (bounds.end - bounds.start) / total } else { 1.0 })
}

/// Choix global des coupes : la combinaison de frontières qui maximise (force) − (écart aux
/// durées attendues). Une erreur sur une coupe ne décale plus les suivantes.
fn cuts_from_durations(
    candidates: &[Candidate],
    bounds: Bounds,
    durations: &[f64],
    s: &DetectSettings,
    anchors: &[Option<TrackAnchor>],
    speed: Option<f64>,
) -> Vec<Cut> {
    let count = durations.len();
    if count <= 1 {
        return Vec::new();
    }
    let scale = duration_scale(bounds, durations, speed);
    let lengths: Vec<f64> = durations.iter().map(|d| d * scale).collect();
    let sigma: Vec<f64> = lengths
        .iter()
        .map(|l| if speed.is_some() { (0.025 * l).max(2.5) } else { (s.search_window / 3.0).max(0.04 * l) })
        .collect();
    let penalty = |len: f64, k: usize| 3.0 * ((len - lengths[k]) / sigma[k]).powi(2);
    // la coupe k tombe après l'extrait de la piste k et avant celui de la piste k+1
    let anchor_penalty = |t: f64, k: usize| {
        let mut p = 0.0;
        if let Some(a) = anchors.get(k).copied().flatten() {
            if t < a.time + a.length - 1.0 {
                p += 200.0 + 20.0 * (a.time + a.length - 1.0 - t);
            }
        }
        if let Some(b) = anchors.get(k + 1).copied().flatten() {
            if t > b.time + 1.0 {
                p += 200.0 + 20.0 * (t - b.time - 1.0);
            }
        }
        p
    };
    const NONE: f64 = f64::NEG_INFINITY;
    let c = candidates.len();
    let mut best = vec![vec![NONE; c]; count - 1];
    let mut from = vec![vec![0usize; c]; count - 1];
    for k in 0..count - 1 {
        for i in 0..c {
            let t = candidates[i].time;
            if k == 0 {
                if t - bounds.start > 5.0 {
                    best[0][i] = candidates[i].score - penalty(t - bounds.start, 0) - anchor_penalty(t, 0);
                }
                continue;
            }
            let mut top = NONE;
            let mut arg = None;
            for p in 0..i {
                let previous = best[k - 1][p];
                if previous == NONE || t - candidates[p].time < 5.0 {
                    continue;
                }
                let v = previous - penalty(t - candidates[p].time, k);
                if v > top {
                    top = v;
                    arg = Some(p);
                }
            }
            if let Some(p) = arg {
                best[k][i] = top + candidates[i].score - anchor_penalty(t, k);
                from[k][i] = p;
            }
        }
    }
    // dernière piste : de la dernière coupe jusqu'à la fin
    let mut top = NONE;
    let mut last = None;
    for i in 0..c {
        let v = best[count - 2][i];
        if v == NONE || bounds.end - candidates[i].time < 5.0 {
            continue;
        }
        let v = v - penalty(bounds.end - candidates[i].time, count - 1);
        if v > top {
            top = v;
            last = Some(i);
        }
    }
    let Some(mut current) = last else {
        // pas assez de frontières : positions attendues, toutes à vérifier
        let mut at = bounds.start;
        return lengths[..count - 1]
            .iter()
            .map(|l| {
                at += l;
                Cut { time: at, confident: false }
            })
            .collect();
    };
    let mut chosen = vec![0; count - 1];
    for k in (0..count - 1).rev() {
        chosen[k] = current;
        current = from[k][current];
    }
    chosen
        .iter()
        .enumerate()
        .map(|(k, &i)| {
            let candidate = candidates[i];
            let previous = if k == 0 { bounds.start } else { candidates[chosen[k - 1]].time };
            let length_ok = (candidate.time - previous - lengths[k]).abs() < 2.5 * sigma[k];
            // encadrée par les extraits des deux pistes voisines
            let has = |j: usize| anchors.get(j).copied().flatten().is_some();
            let bracketed = has(k) && has(k + 1) && anchor_penalty(candidate.time, k) == 0.0;
            Cut {
                time: candidate.time,
                confident: (candidate.score >= 14.0 && length_ok) || (bracketed && candidate.score >= 8.0),
            }
        })
        .collect()
}

/// Coupes sans durées : les n-1 frontières les plus marquées (au moins 15 s d'écart).
fn cuts_from_count(candidates: &[Candidate], count: usize) -> Vec<Cut> {
    if count <= 1 {
        return Vec::new();
    }
    let mut sorted = candidates.to_vec();
    sorted.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut chosen: Vec<Candidate> = Vec::new();
    for c in sorted {
        if chosen.iter().all(|x| (x.time - c.time).abs() >= 15.0) {
            chosen.push(c);
        }
        if chosen.len() == count - 1 {
            break;
        }
    }
    chosen.sort_by(|a, b| a.time.total_cmp(&b.time));
    chosen.into_iter().map(|c| Cut { time: c.time, confident: c.score >= 14.0 }).collect()
}

/// D'où vient une coupe (pour expliquer la découpe).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CutSource {
    /// un calme suivi d'une reprise
    Silence,
    /// un changement d'harmonie, sans silence
    Harmony,
    /// aucune frontière convenable : position calculée à partir des durées
    Expected,
}

#[derive(Clone, Copy, Debug)]
pub struct CutInfo {
    pub source: CutSource,
    pub score: f64,
    /// instant attendu d'après les durées de la fiche (mises à l'échelle)
    pub expected: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Detection {
    pub bounds: Bounds,
    /// coupes entre pistes (n-1)
    pub cuts: Vec<Cut>,
    /// frontières repérées (pour aimanter les retouches)
    pub candidates: Vec<f64>,
    /// explication de chaque coupe, dans le même ordre que `cuts`
    pub why: Vec<CutInfo>,
    /// frontières trouvées par l'harmonie (parmi `candidates`)
    pub harmonic: usize,
    /// échelle appliquée aux durées de la fiche (None : pas de durées)
    pub scale: Option<f64>,
}

pub fn detect(
    env: &Envelope,
    durations: &[Option<f64>],
    s: &DetectSettings,
    anchors: &[Option<TrackAnchor>],
    extra: &DetectExtra,
) -> Detection {
    let bounds = find_music_bounds(env, s);
    let candidates = boundary_candidates(env, bounds, s, extra);
    let known: Option<Vec<f64>> = durations.iter().map(|d| d.filter(|&d| d > 0.0)).collect();
    let (cuts, scale, expected) = match &known {
        Some(d) => {
            let scale = duration_scale(bounds, d, extra.speed);
            let mut at = bounds.start;
            let expected: Vec<f64> = d.iter().map(|l| {
                at += l * scale;
                at
            })
            .collect();
            (cuts_from_durations(&candidates, bounds, d, s, anchors, extra.speed), Some(scale), expected)
        }
        None => (cuts_from_count(&candidates, durations.len()), None, Vec::new()),
    };
    let why = cuts
        .iter()
        .enumerate()
        .map(|(k, cut)| {
            let found = candidates.iter().find(|c| c.time == cut.time);
            CutInfo {
                source: match found {
                    Some(c) if c.harmonic => CutSource::Harmony,
                    Some(_) => CutSource::Silence,
                    None => CutSource::Expected,
                },
                score: found.map_or(0.0, |c| c.score),
                expected: expected.get(k).copied(),
            }
        })
        .collect();
    Detection {
        bounds,
        cuts,
        candidates: candidates.iter().map(|c| c.time).collect(),
        why,
        harmonic: candidates.iter().filter(|c| c.harmonic).count(),
        scale,
    }
}

/// Un seul fichier pour les deux faces : instant où le disque a été retourné (le plus long
/// passage sans musique près de l'endroit attendu).
pub fn find_side_split(env: &Envelope, s: &DetectSettings, expected_ratio: Option<f64>) -> f64 {
    let sm = smooth(env, 1.0);
    let thr = threshold(&sm, s.sensitivity);
    let hop = env.hop;
    let n = sm.len();
    let total = n as f64 * hop;
    let expected = expected_ratio.unwrap_or(0.5) * total;
    let mut best: Option<(f64, f64, f64)> = None; // (instant, note, longueur)
    let mut i = 0;
    while i < n {
        if f64::from(sm[i]) >= thr {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n && f64::from(sm[j]) < thr {
            j += 1;
        }
        let (t0, t1) = (i as f64 * hop, j as f64 * hop);
        i = j;
        if t0 < total * 0.15 || t1 > total * 0.85 {
            continue;
        }
        let length = t1 - t0;
        let score = length - ((t0 + t1) / 2.0 - expected).abs() * 0.05;
        if best.is_none_or(|b| score > b.1) {
            best = Some(((t0 + t1) / 2.0, score, length));
        }
    }
    if let Some((time, _, length)) = best {
        if length >= 1.5 {
            return (time * 10.0).round() / 10.0;
        }
    }
    // pas de vrai blanc : le moment le plus calme autour de l'endroit attendu
    let low = (((expected - 90.0).max(0.0) / hop).round() as usize).min(n.saturating_sub(1));
    let high = n.min(((expected + 90.0) / hop).round() as usize);
    let m = (low..high).min_by(|&a, &b| sm[a].total_cmp(&sm[b])).unwrap_or(low);
    (m as f64 * hop * 10.0).round() / 10.0
}
