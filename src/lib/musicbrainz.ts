// Recherche sans token : MusicBrainz sert d'index pour retrouver la fiche Discogs
// (relation « discogs » de la release), avec repli sur les données MusicBrainz.

import { getRelease, type DiscogsArtist, type DiscogsTrack, type Release } from './discogs'
import { buildSides, completeDurations, flatten } from './tracklist'

const API = 'https://musicbrainz.org/ws/2'
const CAA = 'https://coverartarchive.org/release'

// MusicBrainz demande 1 requête / seconde maximum
let last = 0
async function throttle() {
  const wait = last + 1100 - Date.now()
  if (wait > 0) await new Promise((r) => setTimeout(r, wait))
  last = Date.now()
}

async function get<T>(path: string): Promise<T> {
  for (let attempt = 0; attempt < 5; attempt++) {
    await throttle()
    let res: Response
    try {
      res = await fetch(API + path, { headers: { Accept: 'application/json' } })
    } catch {
      throw new Error('network')
    }
    if (res.status === 503 || res.status === 429) {
      // serveur occupé : on réessaie un peu plus tard
      await new Promise((r) => setTimeout(r, 1000 * (attempt + 1)))
      continue
    }
    if (!res.ok) throw new Error(res.status === 404 ? 'not-found' : 'network')
    return res.json() as Promise<T>
  }
  throw new Error('rate-limit')
}

interface MbArtistCredit {
  name: string
  joinphrase?: string
}
interface MbMedium {
  format?: string
  position?: number
  'track-count'?: number
  tracks?: {
    number: string
    title: string
    length?: number | null
    'artist-credit'?: MbArtistCredit[]
    recording?: { isrcs?: string[] }
  }[]
}
interface MbRelease {
  id: string
  title: string
  date?: string
  country?: string
  barcode?: string | null
  'artist-credit': MbArtistCredit[]
  media?: MbMedium[]
  'label-info'?: { 'catalog-number'?: string; label?: { name: string } }[]
  relations?: { type: string; url?: { resource: string } }[]
  'cover-art-archive'?: { front: boolean }
  genres?: { name: string; count: number }[]
  'release-group'?: { genres?: { name: string; count: number }[] }
}

export interface MbHit {
  mbid: string
  title: string
  year?: string
  country?: string
  formats: string
  label?: string
  catno?: string
  thumb: string
  trackCount: number
}

const isVinyl = (m: MbMedium) => /vinyl|acetate|flexi/i.test(m.format ?? '')
const credit = (list?: MbArtistCredit[]) => (list ?? []).map((a) => a.name + (a.joinphrase ?? '')).join('').trim()

// le champ format de MusicBrainz est exact : « Vinyl » ne trouve pas « 12" Vinyl »
const VINYL_FORMATS = 'format:(vinyl OR "12\\" vinyl" OR "7\\" vinyl" OR "10\\" vinyl")'

/** Échappe un mot pour la syntaxe Lucene de MusicBrainz */
const esc = (w: string) => w.replace(/[+\-&|!(){}[\]^"~*?:\\/]/g, '\\$&')

/** Recherche d'albums ; `vinylOnly` limite aux vinyles (découpe), sinon tous les supports (tags). */
export async function searchVinyl(text: string, vinylOnly = true): Promise<MbHit[]> {
  const words = text
    .toLowerCase()
    .split(/[^\p{L}\p{N}'’]+/u)
    .filter(Boolean)
  if (!words.length) return []
  // chaque mot doit être dans l'artiste OU le titre, et le support doit être un vinyle
  let q = words.map((w) => `(artist:${esc(w)} OR release:${esc(w)})`).join(' AND ')
  if (vinylOnly) q += ' AND ' + VINYL_FORMATS
  const r = await get<{ releases: MbRelease[] }>(`/release/?query=${encodeURIComponent(q)}&fmt=json&limit=60`)
  return r.releases
    .filter((x) => !vinylOnly || x.media?.some(isVinyl))
    .map((x) => {
      const fmts = new Map<string, number>()
      for (const m of x.media ?? []) fmts.set(m.format ?? '?', (fmts.get(m.format ?? '?') ?? 0) + 1)
      return {
        mbid: x.id,
        title: `${credit(x['artist-credit'])} – ${x.title}`,
        year: x.date?.slice(0, 4),
        country: x.country,
        formats: [...fmts].map(([f, n]) => (n > 1 ? `${n}×${f}` : f)).join(', '),
        label: x['label-info']?.[0]?.label?.name,
        catno: x['label-info']?.[0]?.['catalog-number'],
        thumb: `${CAA}/${x.id}/front-250`,
        trackCount: (x.media ?? []).reduce((a, m) => a + (m['track-count'] ?? 0), 0),
      }
    })
}

export interface MbLookup {
  release: Release
  discogsId: number | null
  cover: string | null
}

const toArtists = (list?: MbArtistCredit[]): DiscogsArtist[] =>
  (list ?? []).map((a) => ({ name: a.name, join: (a.joinphrase ?? '').trim() || undefined }))

const fmtLen = (ms?: number | null) => {
  if (!ms) return ''
  const s = Math.round(ms / 1000)
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}

/** Fiche MusicBrainz → lien Discogs + données de repli au format Discogs */
export async function lookupRelease(mbid: string, vinylOnly = true): Promise<MbLookup> {
  const x = await get<MbRelease>(`/release/${mbid}?inc=recordings+artist-credits+url-rels+labels+genres+release-groups+isrcs&fmt=json`)
  const discogs = x.relations?.find((r) => r.type === 'discogs' && /\/release\/\d+/.test(r.url?.resource ?? ''))
  const discogsId = discogs ? Number(discogs.url!.resource.match(/\/release\/(\d+)/)![1]) : null
  const cover = x['cover-art-archive']?.front ? `${CAA}/${x.id}/front-1200` : null

  const media = (x.media ?? []).filter((m) => (vinylOnly && x.media!.some(isVinyl) ? isVinyl(m) : true))
  const albumCredit = credit(x['artist-credit'])
  const tracklist: DiscogsTrack[] = media.flatMap((m, k) =>
    (m.tracks ?? []).map((t) => {
      const trackCredit = credit(t['artist-credit'])
      return {
        // les vinyles sont généralement numérotés A1, B2… ; sinon on laisse l'estimation des faces faire
        position: /^[A-Z]{1,2}\d*$/i.test(t.number) ? t.number : String(t.number),
        type_: 'track' as const,
        title: t.title,
        duration: fmtLen(t.length),
        artists: trackCredit && trackCredit !== albumCredit ? toArtists(t['artist-credit']) : undefined,
        disc: k + 1,
        isrc: t.recording?.isrcs?.[0],
      }
    }),
  )
  const genres = [...(x.genres ?? []), ...(x['release-group']?.genres ?? [])].sort((a, b) => b.count - a.count)
  const release: Release = {
    id: x.id,
    title: x.title,
    year: x.date ? Number(x.date.slice(0, 4)) : undefined,
    artists: toArtists(x['artist-credit']),
    genres: genres.length ? [genres[0].name.replace(/\b\w/g, (c) => c.toUpperCase())] : undefined,
    tracklist,
    uri: `https://musicbrainz.org/release/${x.id}`,
    formats: [{ name: media.some(isVinyl) ? 'Vinyl' : (media[0]?.format ?? ''), qty: String(media.length || 1) }],
    coverCandidates: cover ? [cover] : undefined,
    images: cover ? [{ type: 'primary', uri: cover, uri150: `${CAA}/${x.id}/front-250` }] : undefined,
    source: 'musicbrainz',
    mbid: x.id,
    labels: x['label-info']?.flatMap((l) => (l.label ? [{ name: l.label.name, catno: l['catalog-number'] }] : [])),
    identifiers: x.barcode ? [{ type: 'Barcode', value: x.barcode }] : undefined,
  }
  return { release, discogsId, cover }
}

export function parseMbUrl(input: string): string | null {
  const m = input.match(/musicbrainz\.org\/release\/([0-9a-f-]{36})/i)
  return m ? m[1] : null
}

/**
 * Fiche MusicBrainz → fiche Discogs liée si elle existe (et contient des pistes), sinon données
 * MusicBrainz.
 */
export async function releaseFromMb(mbid: string, vinylOnly = true): Promise<Release> {
  const mb = await lookupRelease(mbid, vinylOnly)
  if (mb.discogsId) {
    try {
      const d = await getRelease(mb.discogsId)
      if (buildSides(d).length) {
        return {
          ...d,
          tracklist: completeDurations(d.tracklist, mb.release.tracklist),
          source: 'discogs',
          coverCandidates: mb.cover ? [mb.cover] : undefined,
          mbid,
          // les codes ISRC viennent de MusicBrainz : repris seulement si les listes se correspondent
          mbTracks: flatten(d.tracklist).length === mb.release.tracklist.length ? mb.release.tracklist : undefined,
        }
      }
    } catch {
      /* repli sur MusicBrainz */
    }
  }
  return mb.release
}
