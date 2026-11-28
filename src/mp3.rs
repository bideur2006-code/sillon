//! Découpe MP3 sans réencodage : on indexe les trames MPEG audio puis on recopie telles
//! quelles celles qui tombent dans l'intervalle demandé.

/// kbps par index 0..14, par (MPEG1 ou non, couche)
fn bitrate_table(mpeg1: bool, layer: u8) -> &'static [u32; 15] {
    match (mpeg1, layer) {
        (true, 1) => &[0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
        (true, 2) => &[0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
        (true, _) => &[0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
        (false, 1) => &[0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
        (false, _) => &[0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    }
}

fn sample_rates(version_bits: u8) -> [u32; 3] {
    match version_bits {
        3 => [44100, 48000, 32000],
        2 => [22050, 24000, 16000],
        _ => [11025, 12000, 8000],
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FrameHeader {
    /// 3 = MPEG1, 2 = MPEG2, 0 = MPEG2.5
    pub version_bits: u8,
    pub layer: u8,
    pub bitrate: u32,
    pub sample_rate: u32,
    pub channel_mode: u8,
    pub samples_per_frame: u32,
    pub length: usize,
}

pub fn parse_header(b: &[u8], i: usize) -> Option<FrameHeader> {
    let h = b.get(i..i.checked_add(4)?)?;
    if h[0] != 0xff || h[1] & 0xe0 != 0xe0 {
        return None;
    }
    let version_bits = (h[1] >> 3) & 3;
    let layer_bits = (h[1] >> 1) & 3;
    if version_bits == 1 || layer_bits == 0 {
        return None;
    }
    let layer = 4 - layer_bits;
    let bitrate_index = (h[2] >> 4) as usize;
    let rate_index = ((h[2] >> 2) & 3) as usize;
    if bitrate_index == 0 || bitrate_index == 15 || rate_index == 3 {
        return None;
    }
    let padding = u32::from((h[2] >> 1) & 1);
    let bitrate = bitrate_table(version_bits == 3, layer)[bitrate_index] * 1000;
    let sample_rate = sample_rates(version_bits)[rate_index];
    let (samples_per_frame, length) = if layer == 1 {
        (384, (12 * bitrate / sample_rate + padding) * 4)
    } else {
        let spf = if layer == 3 && version_bits != 3 { 576 } else { 1152 };
        (spf, spf / 8 * bitrate / sample_rate + padding)
    };
    Some(FrameHeader {
        version_bits,
        layer,
        bitrate,
        sample_rate,
        channel_mode: h[3] >> 6,
        samples_per_frame,
        length: length as usize,
    })
}

fn side_info_size(h: &FrameHeader) -> usize {
    match (h.version_bits == 3, h.channel_mode == 3) {
        (true, true) => 17,
        (true, false) => 32,
        (false, true) => 9,
        (false, false) => 17,
    }
}

fn is_info_frame(b: &[u8], i: usize, h: &FrameHeader) -> bool {
    let at = |o: usize| b.get(o..o + 4);
    let o = i + 4 + side_info_size(h);
    // « VBRI » (Fraunhofer) : toujours à 32 octets après l'en-tête
    matches!(at(o), Some(b"Xing") | Some(b"Info")) || at(i + 36) == Some(b"VBRI")
}

#[derive(Debug)]
pub struct Mp3Index {
    pub bytes: Vec<u8>,
    /// (position, longueur) de chaque trame audio
    pub frames: Vec<(usize, usize)>,
    pub first: FrameHeader,
    pub frame_duration: f64,
    pub duration: f64,
    pub vbr: bool,
}

fn id3v2_size(b: &[u8]) -> usize {
    if b.len() >= 10 && &b[..3] == b"ID3" {
        let size = b[6..10].iter().fold(0usize, |a, &x| (a << 7) | usize::from(x & 0x7f));
        let footer = if b[5] & 0x10 != 0 { 10 } else { 0 };
        10 + size + footer
    } else {
        0
    }
}

pub fn index_mp3(bytes: Vec<u8>) -> Result<Mp3Index, &'static str> {
    let b = &bytes[..];
    let mut end = b.len();
    // ID3v1 en fin de fichier
    if end >= 128 && &b[end - 128..end - 125] == b"TAG" {
        end -= 128;
    }
    let mut i = id3v2_size(b);
    // plusieurs balises ID3v2 accolées, ça arrive
    while i + 10 < end && &b[i..i + 3] == b"ID3" {
        i += id3v2_size(&b[i..]);
    }

    let mut frames = Vec::new();
    let mut first: Option<FrameHeader> = None;
    let mut first_bitrate = 0;
    let mut vbr = false;
    while i + 4 < end {
        if let Some(h) = parse_header(b, i).filter(|h| h.length > 4) {
            // une trame n'est valide que si la suivante est compatible (ou fin du fichier) :
            // évite les faux synchronismes
            let next = i + h.length;
            let at_end = next + 4 >= end;
            let ok = at_end
                || parse_header(b, next).is_some_and(|n| {
                    n.sample_rate == h.sample_rate && n.version_bits == h.version_bits && n.layer == h.layer
                });
            if ok && first.is_none_or(|f| h.sample_rate == f.sample_rate && h.layer == f.layer) {
                if first.is_none() {
                    first = Some(h);
                    if is_info_frame(b, i, &h) {
                        i = next;
                        continue;
                    }
                }
                if frames.is_empty() {
                    first_bitrate = h.bitrate;
                }
                vbr |= h.bitrate != first_bitrate;
                frames.push((i, h.length.min(end - i)));
                i = next;
                continue;
            }
        }
        i += 1;
    }
    let first = first.filter(|_| !frames.is_empty()).ok_or("not-mp3")?;
    let frame_duration = f64::from(first.samples_per_frame) / f64::from(first.sample_rate);
    let duration = frames.len() as f64 * frame_duration;
    Ok(Mp3Index { bytes, frames, first, frame_duration, duration, vbr })
}

/// Trame « Xing » pour que les lecteurs affichent la bonne durée d'un MP3 à débit variable.
fn xing_frame(h: &FrameHeader, frames: usize, bytes: usize) -> Vec<u8> {
    let table = bitrate_table(h.version_bits == 3, h.layer);
    let side = side_info_size(h);
    let needed = 4 + side + 16;
    for (index, kbps) in table.iter().enumerate().skip(1) {
        let len = (h.samples_per_frame / 8 * kbps * 1000 / h.sample_rate) as usize;
        if len < needed {
            continue;
        }
        let rate_index = sample_rates(h.version_bits).iter().position(|&r| r == h.sample_rate).unwrap_or(0);
        let mut f = vec![0u8; len];
        f[0] = 0xff;
        f[1] = 0xe0 | (h.version_bits << 3) | ((4 - h.layer) << 1) | 1; // pas de CRC
        f[2] = ((index as u8) << 4) | ((rate_index as u8) << 2);
        f[3] = h.channel_mode << 6;
        let o = 4 + side;
        f[o..o + 4].copy_from_slice(b"Xing");
        f[o + 4..o + 8].copy_from_slice(&3u32.to_be_bytes()); // trames + octets
        f[o + 8..o + 12].copy_from_slice(&(frames as u32).to_be_bytes());
        f[o + 12..o + 16].copy_from_slice(&((bytes + len) as u32).to_be_bytes());
        return f;
    }
    Vec::new()
}

/// CRC-16 MPEG (polynôme 0x8005, init 0xffff)
fn crc16(bytes: impl Iterator<Item = u8>) -> u16 {
    let mut crc = 0xffffu16;
    for byte in bytes {
        for bit in (0..8).rev() {
            let top = crc >> 15;
            crc <<= 1;
            if top ^ u16::from((byte >> bit) & 1) != 0 {
                crc ^= 0x8005;
            }
        }
    }
    crc
}

/// Réservoir de bits : la première trame d'un morceau découpé pointe souvent vers des octets de
/// la trame précédente, ce qui produit un « clic ». On rend muettes ces premières trames (side
/// info à zéro → silence numérique) jusqu'à la première qui ne dépend que d'octets présents.
/// Renvoie le nombre de trames rendues muettes.
pub fn fix_reservoir(out: &mut [u8], start: usize) -> usize {
    let mut o = start;
    let mut available = 0usize;
    let mut muted = 0;
    while o + 4 < out.len() && muted < 16 {
        let Some(h) = parse_header(out, o).filter(|h| h.layer == 3) else { break };
        let crc_len = if out[o + 1] & 1 == 1 { 0 } else { 2 };
        let si = o + 4 + crc_len;
        let side = side_info_size(&h);
        if si + side > out.len() {
            break;
        }
        let main_data_begin = if h.version_bits == 3 {
            (usize::from(out[si]) << 1) | usize::from(out[si + 1] >> 7)
        } else {
            usize::from(out[si])
        };
        if main_data_begin <= available {
            break;
        }
        out[si..si + side].fill(0);
        if crc_len != 0 {
            let crc = crc16(out[o + 2..o + 4].iter().chain(&out[si..si + side]).copied());
            out[o + 4..o + 6].copy_from_slice(&crc.to_be_bytes());
        }
        available += h.length.saturating_sub(4 + crc_len + side);
        o += h.length;
        muted += 1;
    }
    muted
}

/// Octets MP3 (sans tag) des trames dont le début est dans [start, end[.
pub fn cut_mp3(index: &Mp3Index, start: f64, end: f64) -> Vec<u8> {
    let a = (start / index.frame_duration).round().max(0.0) as usize;
    let z = ((end / index.frame_duration).round().max(0.0) as usize).min(index.frames.len());
    if z <= a {
        return Vec::new();
    }
    let selected = &index.frames[a..z];
    let size: usize = selected.iter().map(|f| f.1).sum();
    let mut out = if index.vbr { xing_frame(&index.first, z - a, size) } else { Vec::new() };
    let audio_start = out.len();
    out.reserve_exact(size);
    for &(offset, length) in selected {
        out.extend_from_slice(&index.bytes[offset..offset + length]);
    }
    fix_reservoir(&mut out, audio_start);
    out
}
