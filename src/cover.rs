//! Choix de la pochette : fiche Discogs, Cover Art Archive, Apple Music ou image du PC.

use crate::discogs::Release;
use crate::http;
use image::codecs::jpeg::JpegEncoder;
use image::{imageops::FilterType, DynamicImage, ImageReader, RgbImage};
use std::io::Cursor;

#[derive(Debug, Clone)]
pub struct CoverOption {
    /// d'où vient l'image
    pub source: String,
    /// vignette pour l'affichage
    pub thumb: String,
    /// adresses à essayer pour l'image en grand, dans l'ordre
    pub urls: Vec<String>,
}

fn via_relay(uri: &str) -> Vec<String> {
    let encoded = http::encode(uri);
    vec![
        uri.to_owned(),
        format!("https://wsrv.nl/?url={encoded}&output=jpg&w=1200&h=1200&fit=inside"),
        format!("https://images.weserv.nl/?url={encoded}&output=jpg&w=1200&h=1200&fit=inside"),
    ]
}

pub fn options(release: Option<&Release>, apple_artwork: Option<&str>) -> Vec<CoverOption> {
    let mut out: Vec<CoverOption> = Vec::new();
    if let Some(r) = release {
        for url in &r.cover_candidates {
            out.push(CoverOption {
                source: "Cover Art Archive".into(),
                thumb: url.replace("front-1200", "front-250"),
                urls: vec![url.clone()],
            });
        }
        if !r.from_musicbrainz {
            for (i, picture) in r.images.iter().enumerate() {
                out.push(CoverOption {
                    source: if i == 0 { "Discogs".into() } else { format!("Discogs {}", i + 1) },
                    thumb: picture.uri150.clone(),
                    urls: via_relay(&picture.uri),
                });
            }
        }
    }
    if let Some(url) = apple_artwork {
        out.push(CoverOption {
            source: "Apple Music".into(),
            thumb: url.replace("1000x1000bb", "300x300bb"),
            urls: vec![url.to_owned()],
        });
    }
    out
}

pub fn fetch(urls: &[String]) -> Option<Vec<u8>> {
    urls.iter().filter(|u| !u.is_empty()).find_map(|u| http::bytes(u).ok().filter(|b| b.len() > 1000))
}

/// Pochette par défaut d'une fiche, avec sa source.
pub fn default_for(release: &Release) -> Option<(Vec<u8>, String)> {
    options(Some(release), None)
        .iter()
        .find_map(|o| fetch(&o.urls).and_then(|b| normalize(&b)).map(|b| (b, o.source.clone())))
}

pub fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    reader.limits(limits);
    reader.decode().ok()
}

/// Rend l'image compatible avec tous les lecteurs : JPEG ou PNG, 1600 px au maximum.
pub fn normalize(bytes: &[u8]) -> Option<Vec<u8>> {
    const MAX: u32 = 1600;
    let img = decode(bytes)?;
    let jpeg_or_png = bytes.starts_with(&[0xff, 0xd8]) || bytes.starts_with(&[0x89, b'P']);
    if jpeg_or_png && img.width() <= MAX && img.height() <= MAX {
        return Some(bytes.to_vec());
    }
    let img = if img.width() > MAX || img.height() > MAX { img.resize(MAX, MAX, FilterType::Lanczos3) } else { img };
    // fond blanc si l'image a de la transparence
    let rgba = img.to_rgba8();
    let rgb = RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let p = rgba.get_pixel(x, y);
        let a = u16::from(p[3]);
        image::Rgb([0, 1, 2].map(|c| ((u16::from(p[c]) * a + 255 * (255 - a)) / 255) as u8))
    });
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 92).encode_image(&rgb).ok()?;
    Some(out)
}
