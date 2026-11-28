import type { DiscogsTrack, Release } from './discogs'
import { joinArtists } from './discogs'

export interface Track {
  /** position normalisée : « A1 », « B3 »… */
  position: string
  side: string
  numberOnSide: number
  title: string
  artist: string
  /** secondes, null si inconnue */
  duration: number | null
}

export interface Side {
  letter: string
  disc: number
  tracks: Track[]
  /** faces devinées : la fiche Discogs numérote 1, 2, 3… sans lettres */
  estimated?: boolean
}

export function parseDuration(d: string | undefined): number | null {
  if (!d) return null
  const parts = d.trim().split(':').map(Number)
  if (!parts.length || parts.some((p) => Number.isNaN(p))) return null
  const s = parts.reduce((acc, p) => acc * 60 + p, 0)
  return s > 0 ? s : null
}

/** « A1 », « A-1 », « A », « 1-A1 », « A1a », « AA2 » (face AA) → { side, n } */
export function parsePosition(pos: string): { side: string; n: number | null } | null {
  const m = pos.trim().toUpperCase().match(/^(?:\d+\s*[-.]\s*)?([A-Z])(\1)?\s*[-.]?\s*(\d+)?/)
  if (!m) return null
  return { side: m[1] + (m[2] ?? ''), n: m[3] ? Number(m[3]) : null }
}

/** Liste plate des pistes : un « index » (morceau à sous-parties) compte pour une piste. */
export function flatten(list: DiscogsTrack[]): DiscogsTrack[] {
  const out: DiscogsTrack[] = []
  for (const t of list) {
    if (t.type_ === 'heading') continue
    if (t.type_ === 'index') {
      const subs = t.sub_tracks ?? []
      const durs = subs.map((s) => parseDuration(s.duration))
      const total = durs.every((d) => d !== null) ? durs.reduce((a, b) => a! + b!, 0) : null
      const pos = t.position || subs[0]?.position || ''
      out.push({ ...t, type_: 'track', position: pos, duration: t.duration || (total ? `${Math.floor(total / 60)}:${total % 60}` : '') })
      continue
    }
    // Sous-pistes « A1a, A1b » sans index : on les fusionne dans A1
    const prev = out[out.length - 1]
    const m = t.position.match(/^(.*\d)([a-z])$/i)
    if (prev && m && prev.position.replace(/[a-z]$/i, '') === m[1]) {
      const a = parseDuration(prev.duration)
      const b = parseDuration(t.duration)
      prev.title = `${prev.title} / ${t.title}`
      prev.position = m[1]
      prev.duration = a !== null && b !== null ? `${Math.floor((a + b) / 60)}:${(a + b) % 60}` : ''
      continue
    }
    out.push({ ...t })
  }
  return out
}

/** Nombre de faces d'après le format Discogs (« 2 × Vinyl » → 4 faces). */
export function sideCount(release: Release): number {
  const vinyl = release.formats?.filter((f) => /vinyl|acetate|lathe|flexi/i.test(f.name)) ?? []
  const discs = vinyl.reduce((a, f) => a + (Number(f.qty) || 1), 0)
  return Math.max(2, discs * 2)
}

/**
 * Découpe une liste de pistes en `count` faces consécutives aussi équilibrées que possible
 * (en durée si connue, sinon en nombre de pistes) — c'est ainsi qu'un disque est gravé.
 */
export function splitIntoSides(tracks: Track[], count: number): Track[][] {
  count = Math.min(count, tracks.length)
  const w = tracks.map((t) => t.duration ?? 1)
  const known = tracks.every((t) => t.duration !== null)
  const weights = known ? w : tracks.map(() => 1)
  const total = weights.reduce((a, b) => a + b, 0)
  const target = total / count
  const n = tracks.length
  const pre = [0]
  for (const x of weights) pre.push(pre[pre.length - 1] + x)
  // dp[k][i] = coût minimal pour mettre les i premières pistes sur k faces
  const dp = Array.from({ length: count + 1 }, () => new Array(n + 1).fill(Infinity))
  const prev = Array.from({ length: count + 1 }, () => new Array(n + 1).fill(0))
  dp[0][0] = 0
  for (let k = 1; k <= count; k++) {
    for (let i = k; i <= n; i++) {
      for (let j = k - 1; j < i; j++) {
        const c = dp[k - 1][j] + (pre[i] - pre[j] - target) ** 2
        if (c < dp[k][i]) {
          dp[k][i] = c
          prev[k][i] = j
        }
      }
    }
  }
  const cuts: number[] = []
  let i = n
  for (let k = count; k > 0; k--) {
    cuts.unshift(prev[k][i])
    i = prev[k][i]
  }
  cuts.push(n)
  return cuts.slice(0, -1).map((a, k) => tracks.slice(a, cuts[k + 1]))
}

const LETTERS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'

function sidesFromGroups(groups: Track[][], estimated: boolean): Side[] {
  return groups.map((g, i) => {
    const letter = LETTERS[i] ?? `S${i + 1}`
    return {
      letter,
      disc: Math.floor(i / 2) + 1,
      estimated,
      tracks: g.map((t, k) => ({ ...t, side: letter, numberOnSide: k + 1, position: `${letter}${k + 1}` })),
    }
  })
}

/** Faces estimées : déplace une piste à travers la frontière entre la face `b` et `b + 1`. */
export function shiftBoundary(sides: Side[], b: number, dir: -1 | 1): Side[] {
  const groups = sides.map((s) => [...s.tracks])
  if (dir === -1) {
    // la dernière piste de la face b passe sur la face b+1
    if (groups[b].length <= 1) return sides
    groups[b + 1].unshift(groups[b].pop()!)
  } else {
    if (groups[b + 1].length <= 1) return sides
    groups[b].push(groups[b + 1].shift()!)
  }
  return sidesFromGroups(groups, true)
}

export function buildSides(release: Release): Side[] {
  const albumArtist = joinArtists(release.artists)
  const map = new Map<string, Track[]>()
  const all: Track[] = []
  for (const t of flatten(release.tracklist)) {
    all.push({
      position: t.position,
      side: '',
      numberOnSide: 0,
      title: t.title,
      artist: joinArtists(t.artists) || albumArtist,
      duration: parseDuration(t.duration),
    })
    const p = parsePosition(t.position)
    if (!p) continue
    const list = map.get(p.side) ?? []
    const n = p.n ?? list.length + 1
    list.push({
      position: `${p.side}${n}`,
      side: p.side,
      numberOnSide: n,
      title: t.title,
      artist: joinArtists(t.artists) || albumArtist,
      duration: parseDuration(t.duration),
    })
    map.set(p.side, list)
  }
  if (map.size === 0) {
    if (!all.length) return []
    return sidesFromGroups(splitIntoSides(all, sideCount(release)), true)
  }
  const letters = [...map.keys()].sort()
  return letters.map((letter, i) => ({ letter, disc: Math.floor(i / 2) + 1, tracks: map.get(letter)! }))
}

export const discCount = (sides: Side[]) => Math.max(1, ...sides.map((s) => s.disc))

/**
 * Complète les durées absentes d'une tracklist Discogs avec une autre source (ex. MusicBrainz),
 * piste par piste quand les positions (A1, B2…) correspondent.
 */
export function completeDurations(target: DiscogsTrack[], source: DiscogsTrack[]): DiscogsTrack[] {
  const key = (pos: string) => {
    const p = parsePosition(pos)
    return p ? `${p.side}${p.n ?? 1}` : null
  }
  const byPos = new Map<string, string>()
  for (const t of source) {
    const k = key(t.position)
    if (k && parseDuration(t.duration) !== null) byPos.set(k, t.duration)
  }
  return target.map((t) => {
    if (t.type_ !== 'track' || parseDuration(t.duration) !== null) return t
    const k = key(t.position)
    const d = k ? byPos.get(k) : undefined
    return d ? { ...t, duration: d } : t
  })
}

/** Complète les durées manquantes d'une face avec celles d'une autre édition. */
export function fillDurations(target: Side, other: Side[]): boolean {
  const o = other.find((s) => s.letter === target.letter)
  if (!o || o.tracks.length !== target.tracks.length) return false
  if (o.tracks.some((t) => t.duration === null)) return false
  target.tracks.forEach((t, i) => {
    if (t.duration === null) t.duration = o.tracks[i].duration
  })
  return true
}
