import { DISCOGS_TOKEN } from '../config'

const API = 'https://api.discogs.com'

export class DiscogsError extends Error {
  constructor(public code: 'rate-limit' | 'not-found' | 'auth' | 'network' | 'no-token', msg?: string) {
    super(msg ?? code)
  }
}

export const hasToken = () => DISCOGS_TOKEN.trim().length > 0

async function get<T>(path: string): Promise<T> {
  const headers: Record<string, string> = {}
  if (hasToken()) headers.Authorization = `Discogs token=${DISCOGS_TOKEN.trim()}`
  let res: Response
  try {
    res = await fetch(path.startsWith('http') ? path : API + path, { headers })
  } catch {
    throw new DiscogsError('network')
  }
  if (res.status === 429) throw new DiscogsError('rate-limit')
  if (res.status === 404) throw new DiscogsError('not-found')
  if (res.status === 401 || res.status === 403) throw new DiscogsError('auth')
  if (!res.ok) throw new DiscogsError('network', `HTTP ${res.status}`)
  return res.json() as Promise<T>
}

export interface SearchResult {
  id: number
  type: 'release' | 'master'
  title: string
  year?: string
  country?: string
  format?: string[]
  label?: string[]
  catno?: string
  thumb?: string
}

export async function search(query: string, vinylOnly = true): Promise<SearchResult[]> {
  if (!hasToken()) throw new DiscogsError('no-token')
  const q = new URLSearchParams({ q: query, type: 'release', per_page: '40' })
  if (vinylOnly) q.set('format', 'Vinyl')
  const r = await get<{ results: SearchResult[] }>(`/database/search?${q}`)
  return r.results
}

export interface DiscogsArtist { name: string; anv?: string; join?: string }

export interface DiscogsTrack {
  position: string
  type_: 'track' | 'heading' | 'index'
  title: string
  duration: string
  artists?: DiscogsArtist[]
  sub_tracks?: DiscogsTrack[]
  /** numéro du disque quand la source le donne (MusicBrainz) */
  disc?: number
  isrc?: string
}

export interface Release {
  id: number | string
  title: string
  year?: number
  artists: DiscogsArtist[]
  genres?: string[]
  styles?: string[]
  master_id?: number
  tracklist: DiscogsTrack[]
  images?: { type: 'primary' | 'secondary'; uri: string; uri150: string }[]
  uri?: string
  formats?: { name: string; qty: string; descriptions?: string[] }[]
  /** pochettes à essayer en premier (ex. Cover Art Archive, qui autorise le CORS) */
  coverCandidates?: string[]
  source?: 'discogs' | 'musicbrainz'
  labels?: { name: string; catno?: string }[]
  identifiers?: { type: string; value: string }[]
  /** identifiant de la fiche MusicBrainz passée par la recherche */
  mbid?: string
  /** pistes MusicBrainz (même ordre) pour compléter une fiche Discogs avec les codes ISRC */
  mbTracks?: DiscogsTrack[]
}

export const getRelease = (id: number) => get<Release>(`/releases/${id}`)

/** Accepte une URL Discogs (release ou master) ou un identifiant numérique. */
export function parseDiscogsUrl(input: string): { type: 'release' | 'master'; id: number } | null {
  const s = input.trim()
  const m = s.match(/discogs\.com\/(?:[a-z]{2}\/)?(?:[^/]+\/)?(release|master)\/(\d+)/i)
  if (m) return { type: m[1].toLowerCase() as 'release' | 'master', id: Number(m[2]) }
  const r = s.match(/^\[?r?(\d+)\]?$/i)
  if (r) return { type: 'release', id: Number(r[1]) }
  return null
}

/** Pour un master : édition principale. */
export async function releaseFromMaster(id: number): Promise<Release> {
  const m = await get<{ main_release: number }>(`/masters/${id}`)
  return getRelease(m.main_release)
}

/** Autres éditions vinyle du même album (pour récupérer des durées manquantes). */
export async function vinylVersions(masterId: number, max = 12): Promise<number[]> {
  const r = await get<{ versions: { id: number; format?: string; major_formats?: string[] }[] }>(
    `/masters/${masterId}/versions?per_page=100`,
  )
  const vinyl = r.versions.filter((v) => (v.major_formats ?? [v.format ?? '']).some((f) => /vinyl|lp/i.test(f)))
  const rest = r.versions.filter((v) => !vinyl.includes(v))
  return [...vinyl, ...rest].slice(0, max).map((v) => v.id)
}

/** Nom d'artiste sans le suffixe de désambiguïsation « (2) ». */
export const cleanArtist = (n: string) => n.replace(/\s*\(\d+\)$/, '').trim()

export function joinArtists(list?: DiscogsArtist[]): string {
  if (!list?.length) return ''
  let out = ''
  list.forEach((a, i) => {
    out += cleanArtist(a.anv || a.name)
    if (i < list.length - 1) {
      const j = (a.join || ',').trim()
      out += j === ',' ? ', ' : ` ${j} `
    }
  })
  return out
}

/** Pochette en octets, via le relais d'images wsrv.nl (i.discogs.com n'autorise pas le CORS). */
export async function fetchCover(release: Release): Promise<{ bytes: ArrayBuffer; url: string } | null> {
  const img = release.images?.find((i) => i.type === 'primary') ?? release.images?.[0]
  const candidates = [...(release.coverCandidates ?? [])]
  if (img) {
    const enc = encodeURIComponent(img.uri)
    candidates.push(
      `https://wsrv.nl/?url=${enc}&output=jpg&w=1000&h=1000&fit=inside`,
      `https://images.weserv.nl/?url=${enc}&output=jpg&w=1000&h=1000&fit=inside`,
      // au cas où Discogs autoriserait un jour le CORS sur ses images
      img.uri,
    )
  }
  for (const url of candidates) {
    try {
      const r = await fetch(url, { signal: AbortSignal.timeout(10_000) })
      if (!r.ok) continue
      const bytes = await r.arrayBuffer()
      if (bytes.byteLength > 1000) return { bytes, url }
    } catch {
      /* source suivante */
    }
  }
  return null
}
