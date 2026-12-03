//! Copie de CD audio : table des matières, identifiant MusicBrainz, lecture des pistes.
//!
//! Un CD audio est une suite de secteurs de 2352 octets (1/75 de seconde de son stéréo
//! 16 bits à 44,1 kHz). La table des matières donne le premier secteur de chaque piste.

pub mod drive;
pub mod encode;
pub mod job;

use std::io;

/// Octets d'un secteur audio.
pub const SECTOR_BYTES: usize = 2352;
/// Secteurs par seconde.
pub const SECTORS_PER_SECOND: u32 = 75;
/// Le premier secteur adressable est précédé de 2 secondes de silence (150 secteurs) :
/// MusicBrainz compte les positions depuis ce début.
const LEAD_IN: u32 = 150;
/// Écart entre deux sessions d'un CD « enrichi » (piste de données à la fin).
const SESSION_GAP: u32 = 11_400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocTrack {
    pub number: u8,
    /// premier secteur (adresse logique, 0 = début de la zone de programme)
    pub start: u32,
    /// piste de données (CD-ROM) : elle n'est pas copiée
    pub data: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toc {
    pub tracks: Vec<TocTrack>,
    /// secteur qui suit la dernière piste
    pub leadout: u32,
}

/// Une piste audio à copier : secteurs [start, end).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioTrack {
    pub number: u8,
    pub start: u32,
    pub end: u32,
}

impl AudioTrack {
    pub fn sectors(&self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    pub fn seconds(&self) -> f64 {
        self.sectors() as f64 / SECTORS_PER_SECOND as f64
    }
}

impl Toc {
    /// Pistes suivies uniquement de pistes de données (CD enrichi) : elles ne comptent pas.
    fn trailing_audio(&self) -> (&[TocTrack], u32) {
        let last_audio = self.tracks.iter().rposition(|t| !t.data).map_or(0, |i| i + 1);
        let audio = &self.tracks[..last_audio];
        let leadout = match self.tracks.get(last_audio) {
            // la piste audio s'arrête avant le blanc qui sépare les deux sessions
            Some(data) => data.start.saturating_sub(SESSION_GAP),
            None => self.leadout,
        };
        (audio, leadout)
    }

    /// Les pistes audio, avec la fin de chacune.
    pub fn audio_tracks(&self) -> Vec<AudioTrack> {
        let (tracks, leadout) = self.trailing_audio();
        tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.data)
            .map(|(i, t)| AudioTrack {
                number: t.number,
                start: t.start,
                end: tracks.get(i + 1).map_or(leadout, |n| n.start),
            })
            .collect()
    }

    pub fn seconds(&self) -> f64 {
        self.audio_tracks().iter().map(AudioTrack::seconds).sum()
    }

    /// Identifiant de disque MusicBrainz : SHA-1 de la table des matières, en base 64.
    pub fn disc_id(&self) -> String {
        let (tracks, leadout) = self.trailing_audio();
        let first = tracks.first().map_or(1, |t| t.number);
        let last = tracks.last().map_or(1, |t| t.number);
        let mut text = format!("{first:02X}{last:02X}{:08X}", leadout + LEAD_IN);
        for n in 1..100u8 {
            let offset = tracks.iter().find(|t| t.number == n).map_or(0, |t| t.start + LEAD_IN);
            text += &format!("{offset:08X}");
        }
        let digest = sha1_smol::Sha1::from(text.as_bytes()).digest().bytes();
        base64(&digest).replace('+', ".").replace('/', "_").replace('=', "-")
    }

    /// « 1 12 198592 150 15363 … » (séparé par « + ») : recherche approchée MusicBrainz.
    pub fn mb_toc(&self) -> String {
        let (tracks, leadout) = self.trailing_audio();
        let first = tracks.first().map_or(1, |t| t.number);
        let last = tracks.last().map_or(1, |t| t.number);
        let mut parts = vec![first.to_string(), last.to_string(), (leadout + LEAD_IN).to_string()];
        parts.extend(tracks.iter().map(|t| (t.start + LEAD_IN).to_string()));
        parts.join("+")
    }

    /// Page MusicBrainz pour ajouter ce CD (quand il n'y est pas encore).
    pub fn submit_url(&self) -> String {
        format!(
            "https://musicbrainz.org/cdtoc/attach?id={}&tracks={}&toc={}",
            self.disc_id(),
            self.trailing_audio().0.len(),
            self.mb_toc().replace('+', "%20")
        )
    }
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Ce qui sait lire des secteurs audio : un vrai lecteur, ou un faux pour les essais.
pub trait SectorReader {
    /// Lit `count` secteurs à partir de `lba` dans `buffer` (count × 2352 octets).
    fn read_sectors(&mut self, lba: u32, count: u32, buffer: &mut [u8]) -> io::Result<()>;
    /// Nombre maximal de secteurs par lecture.
    fn max_sectors(&self) -> u32 {
        25
    }
}

/// Résultat de la lecture d'une piste.
pub struct RippedTrack {
    /// échantillons stéréo entrelacés (gauche, droite, …)
    pub samples: Vec<i16>,
    /// secteurs restés illisibles malgré les nouvelles tentatives (remplacés par du silence)
    pub bad_sectors: u32,
    /// secteurs qu'il a fallu relire (rayures légères)
    pub retried_sectors: u32,
}

const ATTEMPTS: u32 = 5;

/// Lit une piste. `progress` reçoit la part lue (0 à 1) et renvoie faux pour tout arrêter.
/// Une lecture ratée est retentée, puis secteur par secteur : un secteur vraiment illisible
/// devient un silence et il est compté.
pub fn rip_track(
    reader: &mut dyn SectorReader,
    track: AudioTrack,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Option<RippedTrack> {
    let total = track.sectors();
    let step = reader.max_sectors().max(1);
    let mut bytes = vec![0u8; total as usize * SECTOR_BYTES];
    let (mut bad, mut retried) = (0, 0);
    let mut done = 0;
    while done < total {
        let count = step.min(total - done);
        let at = done as usize * SECTOR_BYTES;
        let chunk = &mut bytes[at..at + count as usize * SECTOR_BYTES];
        if !(0..ATTEMPTS).any(|_| reader.read_sectors(track.start + done, count, chunk).is_ok()) {
            // secteur par secteur pour ne perdre que ce qui est vraiment illisible
            for k in 0..count {
                let one = &mut chunk[k as usize * SECTOR_BYTES..(k as usize + 1) * SECTOR_BYTES];
                retried += 1;
                if !(0..ATTEMPTS).any(|_| reader.read_sectors(track.start + done + k, 1, one).is_ok()) {
                    one.fill(0);
                    bad += 1;
                }
            }
        }
        done += count;
        if !progress(done as f32 / total.max(1) as f32) {
            return None;
        }
    }
    // l'audio des CD est en 16 bits « petit-boutiste »
    let samples = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    Some(RippedTrack { samples, bad_sectors: bad, retried_sectors: retried })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Table du disque 2 de « Saturday Sessions » (identifiant connu de MusicBrainz).
    pub fn saturday_sessions() -> Toc {
        let offsets = [
            150, 14026, 26562, 42056, 59530, 80433, 97163, 110918, 126612, 139963, 165879, 181799, 194133, 209245,
            229221, 242664, 257677, 268373, 286175, 301158, 317643, 339424,
        ];
        Toc {
            tracks: offsets
                .iter()
                .enumerate()
                .map(|(i, &o)| TocTrack { number: i as u8 + 1, start: o - LEAD_IN, data: false })
                .collect(),
            leadout: 349_450 - LEAD_IN,
        }
    }

    #[test]
    fn identifiant_musicbrainz() {
        assert_eq!(saturday_sessions().disc_id(), "arIS30RPWowvwNEqsqdDnZzDGhk-");
        assert!(saturday_sessions().mb_toc().starts_with("1+22+349450+150+14026+"));
    }

    #[test]
    fn cd_enrichi() {
        let mut toc = saturday_sessions();
        let data_start = toc.leadout + SESSION_GAP;
        toc.tracks.push(TocTrack { number: 23, start: data_start, data: true });
        toc.leadout = data_start + 30_000;
        // la piste de données ne change ni l'identifiant ni la fin de la dernière piste audio
        assert_eq!(toc.disc_id(), "arIS30RPWowvwNEqsqdDnZzDGhk-");
        let audio = toc.audio_tracks();
        assert_eq!(audio.len(), 22);
        assert_eq!(audio[21].end, 349_450 - LEAD_IN);
    }

    #[test]
    fn base64_standard() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }
}
