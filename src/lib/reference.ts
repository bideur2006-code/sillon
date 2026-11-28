// Audio de référence : extraits de 30 s et durées exactes des morceaux, via l'API publique
// iTunes / Apple Music (gratuite, sans compte, autorise les appels depuis une page web).

import { chroma, locate, type Chroma } from './fingerprint'
import type { Track } from './tracklist'

export interface RefTrack {
  title: string
  durationMs: number
  previewUrl?: string
}

export interface RefAlbum {
  name: string
  artist: string
  url: string
  /** pochette 1000×1000 (les images Apple autorisent le CORS) */
  artwork?: string
  tracks: RefTrack[]
}

/** Texte comparable : minuscules, sans accents, sans « (Remastered) », « [Live] »… */
export function normalize(s: string): string {
  return s
    .toLowerCase()
    .normalize('NFD')
    .replace(/[̀-ͯ]/g, '')
    .replace(/\(.*?\)|\[.*?\]/g, ' ')
    .replace(/\b(remaster(ed)?|\d{4} remaster|mono|stereo|version|edit)\b/g, ' ')
    .replace(/&/g, ' and ')
    .replace(/[^a-z0-9]+/g, ' ')
    .trim()
}

export function similarity(a: string, b: string): number {
  const A = new Set(normalize(a).split(' ').filter(Boolean))
  const B = new Set(normalize(b).split(' ').filter(Boolean))
  if (!A.size || !B.size) return 0
  let inter = 0
  for (const w of A) if (B.has(w)) inter++
  return inter / (A.size + B.size - inter)
}

interface ItunesAlbum {
  collectionId: number
  collectionName: string
  artistName: string
  trackCount: number
  collectionViewUrl: string
  artworkUrl100?: string
}
interface ItunesSong {
  wrapperType: string
  kind?: string
  trackName: string
  trackTimeMillis: number
  previewUrl?: string
  discNumber: number
  trackNumber: number
}

async function itunes<T>(path: string): Promise<T> {
  const r = await fetch(`https://itunes.apple.com/${path}`)
  if (!r.ok) throw new Error('network')
  return r.json() as Promise<T>
}

export async function findAppleAlbum(artist: string, album: string, minTracks: number): Promise<RefAlbum | null> {
  const term = encodeURIComponent(`${artist} ${album}`.replace(/\s+/g, ' ').trim())
  let best: { a: ItunesAlbum; score: number } | null = null
  for (const country of ['FR', 'US']) {
    const r = await itunes<{ results: ItunesAlbum[] }>(`search?term=${term}&entity=album&limit=25&country=${country}`)
    for (const a of r.results) {
      const score = similarity(a.collectionName, album) * 2 + similarity(a.artistName, artist) - (a.trackCount < minTracks ? 1 : 0)
      if (!best || score > best.score) best = { a, score }
    }
    if (best && best.score >= 2) break
  }
  if (!best || best.score < 1.2) return null
  const songs = await itunes<{ results: ItunesSong[] }>(`lookup?id=${best.a.collectionId}&entity=song&limit=200`)
  const tracks = songs.results
    .filter((s) => s.wrapperType === 'track' && s.kind === 'song')
    .sort((x, y) => x.discNumber - y.discNumber || x.trackNumber - y.trackNumber)
    .map((s) => ({ title: s.trackName, durationMs: s.trackTimeMillis, previewUrl: s.previewUrl }))
  return {
    name: best.a.collectionName,
    artist: best.a.artistName,
    url: best.a.collectionViewUrl,
    artwork: best.a.artworkUrl100?.replace(/\d+x\d+bb/, '1000x1000bb'),
    tracks,
  }
}

/** Associe chaque piste de la face au morceau Apple du même titre. */
export function matchTracks(side: Track[], ref: RefTrack[]): (RefTrack | null)[] {
  const pairs: { i: number; j: number; s: number }[] = []
  side.forEach((t, i) => ref.forEach((r, j) => pairs.push({ i, j, s: similarity(t.title, r.title) })))
  pairs.sort((a, b) => b.s - a.s)
  const out: (RefTrack | null)[] = side.map(() => null)
  const used = new Set<number>()
  for (const p of pairs) {
    if (p.s < 0.5) break
    if (out[p.i] || used.has(p.j)) continue
    out[p.i] = ref[p.j]
    used.add(p.j)
  }
  return out
}

/** Télécharge un extrait et le décode en mono 8 kHz. */
export async function loadPreview(url: string): Promise<Float32Array> {
  const buf = await (await fetch(url)).arrayBuffer()
  const ctx = new OfflineAudioContext(1, 8000 * 40, 8000)
  const audio = await ctx.decodeAudioData(buf)
  const out = new Float32Array(audio.length)
  for (let c = 0; c < audio.numberOfChannels; c++) {
    const d = audio.getChannelData(c)
    for (let i = 0; i < d.length; i++) out[i] += d[i] / audio.numberOfChannels
  }
  return out
}

export interface Anchor {
  /** début de l'extrait dans l'enregistrement (s) */
  time: number
  /** durée de l'extrait dans l'enregistrement (s) */
  length: number
  score: number
  /** vitesse relative de la platine mesurée sur cet extrait (durée enregistrée / durée d'origine) */
  speed: number
}

/** Seuils validés : extrait présent ≥ 0,54 / netteté ≥ 0,13 ; absent ≤ 0,33 / ≤ 0,04. */
export const MIN_SCORE = 0.4
export const MIN_MARGIN = 0.08

export async function anchorTracks(
  rec: Chroma,
  refs: (RefTrack | null)[],
  onProgress?: (done: number, total: number) => void,
): Promise<(Anchor | null)[]> {
  const out: (Anchor | null)[] = refs.map(() => null)
  const todo = refs.map((r, i) => ({ r, i })).filter((x) => x.r?.previewUrl)
  let done = 0
  for (const { r, i } of todo) {
    try {
      const pcm = await loadPreview(r!.previewUrl!)
      const m = locate(rec, chroma(pcm, 8000))
      if (m && m.score >= MIN_SCORE && m.margin >= MIN_MARGIN) {
        out[i] = { time: m.time, length: (pcm.length / 8000) * m.speed, score: m.score, speed: m.speed }
      }
    } catch {
      /* extrait indisponible : on continue sans */
    }
    onProgress?.(++done, todo.length)
    await new Promise((r) => setTimeout(r)) // laisse respirer l'interface
  }
  return consistent(out)
}

/**
 * Les extraits doivent apparaître dans l'ordre des pistes sans se chevaucher.
 * On garde d'abord les plus sûrs et on écarte ceux qui les contredisent.
 */
/** Vitesse de la platine : médiane des mesures sur les extraits reconnus (null si aucun). */
export function turntableSpeed(anchors: (Anchor | null)[]): number | null {
  const v = anchors.filter((a): a is Anchor => !!a).map((a) => a.speed).sort((a, b) => a - b)
  if (!v.length) return null
  return v[Math.floor(v.length / 2)]
}

export function consistent(anchors: (Anchor | null)[]): (Anchor | null)[] {
  const kept: (Anchor | null)[] = anchors.map(() => null)
  const order = anchors
    .map((a, i) => ({ a, i }))
    .filter((x) => x.a)
    .sort((x, y) => y.a!.score - x.a!.score)
  for (const { a, i } of order) {
    let ok = true
    for (let j = 0; j < kept.length && ok; j++) {
      const b = kept[j]
      if (!b) continue
      if (j < i && b.time + b.length * 0.9 > a!.time) ok = false
      if (j > i && a!.time + a!.length * 0.9 > b.time) ok = false
    }
    if (ok) kept[i] = a
  }
  return kept
}
