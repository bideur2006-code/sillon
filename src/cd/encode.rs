//! Encodage des pistes copiées : MP3 (LAME) ou FLAC (sans perte).

use mp3lame_encoder::{Bitrate, Builder, FlushNoGap, InterleavedPcm, Mode, Quality, VbrMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Format {
    /// MP3 à débit constant de 320 kb/s
    #[default]
    Mp3_320,
    /// MP3 à débit variable, meilleure qualité (LAME -V0, ~245 kb/s)
    Mp3V0,
    /// FLAC : copie exacte du CD, fichiers environ deux fois plus gros
    Flac,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Mp3_320, Format::Mp3V0, Format::Flac];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Flac => "flac",
            _ => "mp3",
        }
    }

    /// Nom gardé dans les réglages.
    pub fn code(self) -> &'static str {
        match self {
            Format::Mp3_320 => "mp3-320",
            Format::Mp3V0 => "mp3-v0",
            Format::Flac => "flac",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.code() == code)
    }
}

/// Encode des échantillons stéréo 44,1 kHz entrelacés.
pub fn encode(samples: &[i16], format: Format) -> Result<Vec<u8>, String> {
    match format {
        Format::Flac => flac(samples),
        Format::Mp3_320 => mp3(samples, false),
        Format::Mp3V0 => mp3(samples, true),
    }
}

fn mp3(samples: &[i16], vbr: bool) -> Result<Vec<u8>, String> {
    let error = |e: &dyn std::fmt::Display| format!("encodeur MP3 : {e}");
    let mut builder = Builder::new().ok_or("encodeur MP3 indisponible")?;
    builder.set_num_channels(2).map_err(|e| error(&e))?;
    builder.set_sample_rate(44_100).map_err(|e| error(&e))?;
    builder.set_mode(Mode::JointStereo).map_err(|e| error(&e))?;
    builder.set_quality(Quality::NearBest).map_err(|e| error(&e))?;
    if vbr {
        builder.set_vbr_mode(VbrMode::Mtrh).map_err(|e| error(&e))?;
        builder.set_vbr_quality(Quality::Best).map_err(|e| error(&e))?;
    } else {
        builder.set_vbr_mode(VbrMode::Off).map_err(|e| error(&e))?;
        builder.set_brate(Bitrate::Kbps320).map_err(|e| error(&e))?;
    }
    builder.set_to_write_vbr_tag(true).map_err(|e| error(&e))?;
    let mut encoder = builder.build().map_err(|e| error(&e))?;

    let mut out = Vec::with_capacity(samples.len() / 4 + 8192);
    // par morceaux : le tampon de LAME reste petit
    for chunk in samples.chunks(1152 * 2 * 64) {
        out.reserve(mp3lame_encoder::max_required_buffer_size(chunk.len() / 2));
        encoder.encode_to_vec(InterleavedPcm(chunk), &mut out).map_err(|e| error(&e))?;
    }
    out.reserve(mp3lame_encoder::max_required_buffer_size(1152));
    encoder.flush_to_vec::<FlushNoGap>(&mut out).map_err(|e| error(&e))?;

    // LAME laisse une trame vide au début : on y met l'en-tête « Info/Xing » qui donne
    // la durée exacte et le silence ajouté par l'encodeur (lecture sans blanc entre pistes)
    let mut tag = Vec::with_capacity(encoder.lame_tag_size());
    if encoder.lame_tag_size() > 0 && encoder.lame_tag_encode_to_vec(&mut tag).is_some() && tag.len() <= out.len() {
        out[..tag.len()].copy_from_slice(&tag);
    }
    Ok(out)
}

fn flac(samples: &[i16]) -> Result<Vec<u8>, String> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    let config = flacenc::config::Encoder::default().into_verified().map_err(|e| format!("FLAC : {e:?}"))?;
    let wide: Vec<i32> = samples.iter().map(|&s| i32::from(s)).collect();
    let source = flacenc::source::MemSource::from_samples(&wide, 2, 16, 44_100);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|e| format!("FLAC : {e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| format!("FLAC : {e:?}"))?;
    Ok(sink.as_slice().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f64) -> Vec<i16> {
        let n = (seconds * 44_100.0) as usize;
        (0..n)
            .flat_map(|i| {
                let v = ((i as f64 / 44_100.0 * 440.0 * std::f64::consts::TAU).sin() * 9000.0) as i16;
                [v, v / 2]
            })
            .collect()
    }

    #[test]
    fn mp3_lisible() {
        for format in [Format::Mp3_320, Format::Mp3V0] {
            let bytes = encode(&tone(3.0), format).unwrap();
            // trame MPEG-1 couche III dès le début, suivie de l'en-tête Info/Xing
            assert_eq!(bytes[0], 0xFF);
            assert_eq!(bytes[1] & 0xE0, 0xE0);
            let head = &bytes[..400];
            assert!(head.windows(4).any(|w| w == b"Info" || w == b"Xing"), "{format:?} sans en-tête");
            assert!(head.windows(4).any(|w| w == b"LAME" || w == b"Lavf" || w == b"Lavc"), "{format:?} sans LAME");
        }
    }

    #[test]
    fn flac_lisible() {
        let bytes = encode(&tone(2.0), Format::Flac).unwrap();
        assert_eq!(&bytes[..4], b"fLaC");
    }
}
