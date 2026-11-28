//! Empreinte musicale « chroma » : l'énergie des 12 notes toutes les 0,1 s. Elle dépend des notes
//! jouées, pas du timbre : elle reste stable entre la version numérique d'un morceau et sa
//! version vinyle (craquements, égalisation, souffle).

use rayon::prelude::*;
use rustfft::{num_complex::Complex, FftPlanner};

/// secondes par trame
pub const CHROMA_HOP: f64 = 0.1;
const FFT_SIZE: usize = 1024;

#[derive(Clone, Default)]
pub struct Chroma {
    /// une trame = 12 notes, centrée et normalisée (prête pour une corrélation)
    pub data: Vec<[f32; 12]>,
    /// énergie de chaque trame (0 = silence)
    pub energy: Vec<f32>,
}

impl Chroma {
    pub fn frames(&self) -> usize {
        self.data.len()
    }
}

pub fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()) as f32).collect()
}

/// Signal mono → chroma. Le taux d'échantillonnage peut être quelconque (8 kHz suffit).
pub fn chroma(x: &[f32], sample_rate: u32) -> Chroma {
    let hop = (f64::from(sample_rate) * CHROMA_HOP).round() as usize;
    if x.len() < FFT_SIZE || hop == 0 {
        return Chroma::default();
    }
    let frames = (x.len() - FFT_SIZE) / hop + 1;
    let window = hann(FFT_SIZE);
    // note (0..11) de chaque raie entre 80 Hz et 2,5 kHz
    let notes: Vec<(usize, usize)> = (1..FFT_SIZE / 2)
        .filter_map(|k| {
            let f = k as f64 * f64::from(sample_rate) / FFT_SIZE as f64;
            (80.0..=2500.0)
                .contains(&f)
                .then(|| (k, ((12.0 * (f / 440.0).log2()).round() as i64).rem_euclid(12) as usize))
        })
        .collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);

    let (data, energy): (Vec<[f32; 12]>, Vec<f32>) = (0..frames)
        .into_par_iter()
        .map_init(
            || (vec![Complex::default(); FFT_SIZE], vec![Complex::default(); fft.get_inplace_scratch_len()]),
            |(buffer, scratch), frame| {
                let samples = &x[frame * hop..frame * hop + FFT_SIZE];
                for ((b, &s), &w) in buffer.iter_mut().zip(samples).zip(&window) {
                    *b = Complex::new(s * w, 0.0);
                }
                fft.process_with_scratch(buffer, scratch);
                let mut v = [0f32; 12];
                let mut energy = 0f32;
                for &(k, note) in &notes {
                    let p = buffer[k].norm_sqr();
                    v[note] += p;
                    energy += p;
                }
                // compression log puis centrage/normalisation → produit scalaire = corrélation
                for c in &mut v {
                    *c = (1e4 * *c).ln_1p();
                }
                let mean = v.iter().sum::<f32>() / 12.0;
                let mut norm = 0.0;
                for c in &mut v {
                    *c -= mean;
                    norm += *c * *c;
                }
                let norm = if norm > 0.0 { norm.sqrt() } else { 1.0 };
                for c in &mut v {
                    *c /= norm;
                }
                (v, energy)
            },
        )
        .unzip();
    Chroma { data, energy }
}

#[derive(Debug, Clone, Copy)]
pub struct Located {
    /// début de l'extrait dans l'enregistrement (s)
    pub time: f64,
    /// durée dans l'enregistrement / durée d'origine (0,99 = platine 1 % trop rapide)
    pub speed: f64,
    /// corrélation moyenne au meilleur endroit (−1..1)
    pub score: f64,
    /// écart entre le meilleur endroit et le 2e meilleur (ailleurs)
    pub margin: f64,
}

#[inline]
fn dot(a: &[f32; 12], b: &[f32; 12]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Cherche où l'extrait `reference` est joué dans `recording`.
pub fn locate(recording: &Chroma, reference: &Chroma) -> Option<Located> {
    let m = reference.frames();
    if m < 50 || recording.frames() < m {
        return None;
    }
    // trames utiles de l'extrait (on ignore ses silences)
    let mut sorted = reference.energy.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    let floor = sorted[sorted.len() / 2] * 0.01;
    let useful: Vec<usize> = (0..m).filter(|&j| reference.energy[j] > floor).collect();
    if useful.len() < 50 {
        return None;
    }
    let last = recording.frames() - m;
    if last == 0 {
        return None;
    }
    let scores: Vec<f32> = (0..=last)
        .into_par_iter()
        .map(|o| {
            useful.iter().map(|&j| dot(&recording.data[o + j], &reference.data[j])).sum::<f32>() / useful.len() as f32
        })
        .collect();
    let mut best = 0;
    for (i, &s) in scores.iter().enumerate() {
        if s > scores[best] {
            best = i;
        }
    }
    // 2e meilleur endroit, à plus de 10 s du premier
    let excluded = (10.0 / CHROMA_HOP).round() as usize;
    let second = scores
        .iter()
        .enumerate()
        .filter(|(i, _)| i.abs_diff(best) > excluded)
        .map(|(_, &s)| s)
        .reduce(f32::max);

    // vitesse de la platine : on étire l'extrait de −4 % à +4 % autour du meilleur endroit
    let mut best_speed = 1.0;
    let mut best_score = scores[best];
    let mut best_offset = best;
    for step in 0..=16 {
        let speed = 0.96 + 0.005 * f64::from(step);
        let mut top = f32::NEG_INFINITY;
        let mut top_offset = best;
        for o in best.saturating_sub(10)..=(best + 10).min(recording.frames() - 1) {
            let mut sum = 0.0;
            let mut used = 0usize;
            for &j in &useful {
                let r = o + (j as f64 * speed).round() as usize;
                let Some(frame) = recording.data.get(r) else { break };
                sum += dot(frame, &reference.data[j]);
                used += 1;
            }
            if used as f64 > useful.len() as f64 * 0.9 && sum / used as f32 > top {
                top = sum / used as f32;
                top_offset = o;
            }
        }
        if top > best_score + 1e-4 {
            best_score = top;
            best_speed = speed;
            best_offset = top_offset;
        }
    }
    Some(Located {
        time: best_offset as f64 * CHROMA_HOP,
        speed: best_speed,
        score: f64::from(scores[best].max(best_score)),
        margin: f64::from(second.map_or(scores[best], |s| scores[best] - s)),
    })
}
