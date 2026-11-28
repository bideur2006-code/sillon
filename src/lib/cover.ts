// Choix de la pochette : images de la fiche Discogs, Cover Art Archive, Apple Music,
// ou une image du PC. Toutes passent par normalizeImage() pour rester compatibles
// avec les lecteurs (JPEG/PNG, 1600 px maximum).

import type { Release } from './discogs'

export interface CoverOption {
  key: string
  /** d'où vient l'image : « Discogs », « Apple Music »… */
  source: string
  /** vignette pour l'affichage (pas besoin de CORS pour un <img>) */
  thumb: string
  /** adresses à essayer pour récupérer l'image en grand (dans l'ordre) */
  urls: string[]
}

const viaProxy = (uri: string) => [
  `https://wsrv.nl/?url=${encodeURIComponent(uri)}&output=jpg&w=1200&h=1200&fit=inside`,
  `https://images.weserv.nl/?url=${encodeURIComponent(uri)}&output=jpg&w=1200&h=1200&fit=inside`,
  uri,
]

export function coverOptions(release: Release | null, appleArtwork?: string | null): CoverOption[] {
  const out: CoverOption[] = []
  const seen = new Set<string>()
  const add = (o: CoverOption) => {
    if (seen.has(o.urls[0])) return
    seen.add(o.urls[0])
    out.push(o)
  }
  for (const u of release?.coverCandidates ?? []) {
    add({ key: u, source: 'Cover Art Archive', thumb: u.replace(/front-\d+$/, 'front-250'), urls: [u] })
  }
  if (release?.source !== 'musicbrainz') {
    release?.images?.forEach((img, i) =>
      add({ key: `d${i}`, source: i === 0 ? 'Discogs' : `Discogs ${i + 1}`, thumb: img.uri150, urls: viaProxy(img.uri) }),
    )
  }
  if (appleArtwork) {
    add({ key: 'apple', source: 'Apple Music', thumb: appleArtwork.replace(/\d+x\d+bb/, '300x300bb'), urls: [appleArtwork] })
  }
  return out
}

export async function fetchImage(urls: string[]): Promise<ArrayBuffer | null> {
  for (const url of urls) {
    try {
      const r = await fetch(url, { signal: AbortSignal.timeout(12_000) })
      if (!r.ok) continue
      const bytes = await r.arrayBuffer()
      if (bytes.byteLength > 1000) return bytes
    } catch {
      /* adresse suivante */
    }
  }
  return null
}

function isJpegOrPng(b: Uint8Array) {
  return (b[0] === 0xff && b[1] === 0xd8) || (b[0] === 0x89 && b[1] === 0x50 && b[2] === 0x4e && b[3] === 0x47)
}

/**
 * Rend l'image compatible avec tous les lecteurs : JPEG ou PNG, 1600 px maximum.
 * Les autres formats (WebP, HEIC lisible par le navigateur, BMP…) sont convertis en JPEG.
 */
export async function normalizeImage(bytes: ArrayBuffer): Promise<ArrayBuffer> {
  const head = new Uint8Array(bytes.slice(0, 8))
  const bmp = await createImageBitmap(new Blob([bytes]))
  const max = 1600
  if (isJpegOrPng(head) && bmp.width <= max && bmp.height <= max) {
    bmp.close()
    return bytes
  }
  const scale = Math.min(1, max / Math.max(bmp.width, bmp.height))
  const w = Math.round(bmp.width * scale)
  const h = Math.round(bmp.height * scale)
  const canvas = document.createElement('canvas')
  canvas.width = w
  canvas.height = h
  const ctx = canvas.getContext('2d')!
  ctx.fillStyle = '#fff' // fond blanc si l'image a de la transparence
  ctx.fillRect(0, 0, w, h)
  ctx.drawImage(bmp, 0, 0, w, h)
  bmp.close()
  const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, 'image/jpeg', 0.92))
  if (!blob) throw new Error('image')
  return blob.arrayBuffer()
}
