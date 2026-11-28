//! Décodage (pour l'analyse) et lecture précise d'un passage.

use crate::mp3::Mp3Index;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use rayon::prelude::*;
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::TrackType;
use symphonia::core::io::MediaSourceStream;

pub const ANALYSIS_RATE: u32 = 8000;

/// Son décodé : échantillons entrelacés.
#[derive(Default, Clone)]
pub struct Pcm {
    pub samples: Vec<f32>,
    pub channels: usize,
    pub rate: u32,
}

impl Pcm {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1)
    }

    pub fn mono(&self) -> Vec<f32> {
        match self.channels {
            0 | 1 => self.samples.clone(),
            n => self.samples.chunks_exact(n).map(|f| f.iter().sum::<f32>() / n as f32).collect(),
        }
    }
}

/// Décode un fichier ou un extrait (MP3, AAC/M4A).
pub fn decode(bytes: Vec<u8>, extension: &str) -> Result<Pcm, String> {
    let stream = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(extension);
    let mut format = symphonia::default::get_probe()
        .probe(&hint, stream, Default::default(), Default::default())
        .map_err(|e| e.to_string())?;
    let track = format.default_track(TrackType::Audio).ok_or("aucune piste audio")?;
    let id = track.id;
    let parameters = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or("codec inconnu")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(parameters, &AudioDecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let mut out = Pcm::default();
    let mut buffer: Vec<f32> = Vec::new();
    let mut last_frames = 0;
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                out.rate = decoded.spec().rate();
                out.channels = decoded.spec().channels().count();
                last_frames = decoded.frames();
                buffer.resize(decoded.samples_interleaved(), 0.0);
                decoded.copy_to_slice_interleaved(&mut buffer);
                out.samples.extend_from_slice(&buffer);
            }
            // une trame abîmée devient du silence : les positions restent justes
            Err(Error::DecodeError(_)) => {
                out.samples.extend(std::iter::repeat_n(0.0, last_frames * out.channels));
            }
            Err(_) => break,
        }
    }
    if out.samples.is_empty() || out.rate == 0 {
        return Err("décodage impossible".into());
    }
    Ok(out)
}

/// Décode les trames `range` d'un MP3 : l'échantillon 0 correspond au début de `range.start`.
fn decode_frames(index: &Mp3Index, range: std::ops::Range<usize>) -> Result<Pcm, String> {
    // quelques trames de plus avant : le « réservoir de bits » en dépend
    let first = range.start.saturating_sub(12);
    let mut bytes = Vec::new();
    for &(offset, length) in &index.frames[first..range.end] {
        bytes.extend_from_slice(&index.bytes[offset..offset + length]);
    }
    let mut pcm = decode(bytes, "mp3")?;
    let per_frame = index.first.samples_per_frame as usize * pcm.channels;
    let wanted = range.len() * per_frame;
    // le début décodé en trop est retiré en comptant depuis la fin (robuste si une trame manque)
    let extra = (range.start - first) * per_frame;
    pcm.samples.drain(..extra.min(pcm.samples.len()));
    pcm.samples.resize(wanted, 0.0);
    Ok(pcm)
}

/// Tout le fichier en mono 8 kHz, décodé sur tous les cœurs.
pub fn decode_for_analysis(index: &Mp3Index) -> Result<Vec<f32>, String> {
    let total = index.frames.len();
    let chunk = total.div_ceil(rayon::current_num_threads() * 2).max(400);
    let rate = index.first.sample_rate;
    let parts: Vec<Vec<f32>> = (0..total.div_ceil(chunk))
        .into_par_iter()
        .map(|k| decode_frames(index, k * chunk..((k + 1) * chunk).min(total)).map(|p| p.mono()))
        .collect::<Result<_, _>>()?;
    Ok(resample(&parts.concat(), rate, ANALYSIS_RATE))
}

/// Rééchantillonnage mono par sinus cardinal fenêtré (filtre anti-repliement).
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    const ZEROS: f64 = 10.0; // lobes de chaque côté
    const PHASES: usize = 256;
    let step = f64::from(from) / f64::from(to);
    let cutoff = (1.0 / step).min(1.0) * 0.95;
    let half = (ZEROS / cutoff).ceil() as usize;
    // noyau précalculé pour `PHASES` positions entre deux échantillons
    let table: Vec<Vec<f32>> = (0..=PHASES)
        .map(|p| {
            let fraction = p as f64 / PHASES as f64;
            let mut taps: Vec<f64> = (0..2 * half)
                .map(|k| {
                    let t = k as f64 - (half as f64 - 1.0) - fraction;
                    let a = std::f64::consts::PI * t * cutoff;
                    let sinc = if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                    let w = 0.5 + 0.5 * (std::f64::consts::PI * (t / half as f64).clamp(-1.0, 1.0)).cos();
                    sinc * w
                })
                .collect();
            let sum: f64 = taps.iter().sum();
            taps.iter_mut().for_each(|v| *v /= sum);
            taps.into_iter().map(|v| v as f32).collect()
        })
        .collect();
    let length = (x.len() as f64 / step).floor() as usize;
    (0..length)
        .into_par_iter()
        .with_min_len(4096)
        .map(|n| {
            let position = n as f64 * step;
            let base = position.floor();
            let taps = &table[((position - base) * PHASES as f64).round() as usize];
            let start = base as isize - (half as isize - 1);
            if start >= 0 && start as usize + taps.len() <= x.len() {
                x[start as usize..start as usize + taps.len()].iter().zip(taps).map(|(a, b)| a * b).sum()
            } else {
                taps.iter()
                    .enumerate()
                    .filter_map(|(k, t)| usize::try_from(start + k as isize).ok().and_then(|i| x.get(i)).map(|v| v * t))
                    .sum()
            }
        })
        .collect()
}

/// Lecture d'un passage en qualité d'origine, à l'échantillon près.
#[derive(Default)]
pub struct Player {
    current: Option<Playing>,
}

struct Playing {
    _stream: cpal::Stream,
    /// images audio déjà envoyées à la carte son
    position: Arc<AtomicU64>,
    total: u64,
    rate: u32,
    from: f64,
}

impl Player {
    pub fn stop(&mut self) {
        self.current = None;
    }

    /// Position de lecture dans l'enregistrement (s), ou None à l'arrêt.
    pub fn time(&mut self) -> Option<f64> {
        let p = self.current.as_ref()?;
        let done = p.position.load(Ordering::Relaxed);
        if done >= p.total {
            self.current = None;
            return None;
        }
        Some(p.from + done as f64 / f64::from(p.rate))
    }

    pub fn play_range(&mut self, index: &Mp3Index, a: f64, b: f64) -> Result<(), String> {
        self.stop();
        let fd = index.frame_duration;
        let a = a.max(0.0);
        let b = b.min(index.duration);
        if b <= a {
            return Ok(());
        }
        let first = (a / fd).floor() as usize;
        let last = ((b / fd).ceil() as usize).min(index.frames.len());
        if last <= first {
            return Ok(());
        }
        let pcm = decode_frames(index, first..last)?;

        let device = cpal::default_host().default_output_device().ok_or("aucune sortie audio")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let (out_rate, out_channels) = (config.sample_rate, usize::from(config.channels));

        // passage exact, converti au format de la carte son
        let skip = ((a - first as f64 * fd) * f64::from(pcm.rate)).round() as usize;
        let keep = ((b - a) * f64::from(pcm.rate)).round() as usize;
        let channels: Vec<Vec<f32>> = (0..pcm.channels)
            .map(|c| {
                let one: Vec<f32> =
                    pcm.samples.iter().skip(skip * pcm.channels + c).step_by(pcm.channels).take(keep).copied().collect();
                resample(&one, pcm.rate, out_rate)
            })
            .collect();
        let total = channels.first().map_or(0, Vec::len);
        let mut data = Vec::with_capacity(total * out_channels);
        for i in 0..total {
            data.extend((0..out_channels).map(|c| channels[c.min(channels.len() - 1)][i]));
        }

        let position = Arc::new(AtomicU64::new(0));
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, config, data, position.clone()),
            SampleFormat::I16 => build::<i16>(&device, config, data, position.clone()),
            SampleFormat::I32 => build::<i32>(&device, config, data, position.clone()),
            SampleFormat::U16 => build::<u16>(&device, config, data, position.clone()),
            SampleFormat::U8 => build::<u8>(&device, config, data, position.clone()),
            other => Err(format!("format audio non géré : {other}")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        self.current = Some(Playing { _stream: stream, position, total: total as u64, rate: out_rate, from: a });
        Ok(())
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    data: Vec<f32>,
    position: Arc<AtomicU64>,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels).max(1);
    let mut cursor = 0usize;
    device
        .build_output_stream(
            config,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                for sample in out.iter_mut() {
                    *sample = T::from_sample(data.get(cursor).copied().unwrap_or(0.0));
                    cursor += 1;
                }
                position.store((cursor / channels) as u64, Ordering::Relaxed);
            },
            |e| eprintln!("audio : {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}
