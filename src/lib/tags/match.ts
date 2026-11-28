// Associe chaque fichier à une piste de l'album, à partir du titre (tags ou nom du fichier),
// de la durée et du numéro. L'association est choisie globalement : une piste = un fichier.

import type { AlbumTrack } from './album'

export interface FileClues {
  /** nom du fichier avec extension */
  name: string
  title: string
  duration: number
  track: string
  disc: string
}

export interface Match {
  /** indice de la piste, -1 si aucune ne convient */
  track: number
  sure: boolean
}

export function normalize(s: string): string {
  return s
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/&/g, ' and ')
    .replace(/\b(feat|ft|featuring)\b\.?[^()[\]]*/g, ' ')
    .replace(/[^\p{L}\p{N}]+/gu, ' ')
    .trim()
}

function bigrams(s: string): Map<string, number> {
  const out = new Map<string, number>()
  const flat = ` ${s} `
  for (let i = 0; i < flat.length - 1; i++) {
    const g = flat.slice(i, i + 2)
    out.set(g, (out.get(g) ?? 0) + 1)
  }
  return out
}

/** Ressemblance de deux textes, de 0 à 1. */
export function similarity(a: string, b: string): number {
  const x = normalize(a)
  const y = normalize(b)
  if (!x || !y) return 0
  if (x === y) return 1
  const gx = bigrams(x)
  const gy = bigrams(y)
  let common = 0
  for (const [g, n] of gx) common += Math.min(n, gy.get(g) ?? 0)
  return (2 * common) / (x.length + 1 + y.length + 1)
}

/** « 1-03 - Titre.flac » → { disc: 1, track: 3 } ; « A2 Titre » n'est pas un numéro. */
export function numberFromName(name: string): { disc: number | null; track: number | null } {
  const base = name.replace(/\.[^.]+$/, '')
  const pair = base.match(/^\s*(\d)\s*[-.]\s*(\d{2})(?=[\s._-]|$)/)
  if (pair) return { disc: Number(pair[1]), track: Number(pair[2]) }
  const one = base.match(/^\s*(?:track|piste)?\s*(\d{1,2})(?=[\s._)-]|$)/i)
  return { disc: null, track: one ? Number(one[1]) : null }
}

/** Titres possibles tirés d'un nom de fichier : « 03 - Artiste - Titre » → entier, sans numéro, fin. */
export function titlesFromName(name: string): string[] {
  const base = name.replace(/\.[^.]+$/, '').replace(/_/g, ' ')
  const bare = base.replace(/^\s*(?:\d[-.])?\d{1,3}\s*[-.)]?\s+/, '')
  const parts = bare.split(/\s+-\s+/)
  return [...new Set([base, bare, parts[parts.length - 1]])]
}

const isGeneric = (s: string) => /^(|(track|piste|titre|audio|rec|unknown|sans titre)? ?[\d ]*)$/.test(normalize(s))

export function score(file: FileClues, track: AlbumTrack): { score: number; sure: boolean } {
  const titles = [file.title, ...titlesFromName(file.name)].filter((x) => x && !isGeneric(x))
  const title = titles.length ? Math.max(...titles.map((x) => similarity(x, track.title))) : null

  const gap = file.duration && track.duration ? Math.abs(file.duration - track.duration) : null
  const duration = gap === null ? null : Math.max(0, 1 - Math.max(0, gap - 2) / 20)

  const fromName = numberFromName(file.name)
  const n = Number(file.track) || fromName.track
  const d = Number(file.disc) || fromName.disc
  const number = n ? (n === track.number && (!d || d === track.disc) ? 1 : 0) : null

  let sum = 0
  let weight = 0
  for (const [value, w] of [
    [title, 0.6],
    [duration, 0.25],
    [number, 0.15],
  ] as const) {
    if (value === null) continue
    sum += value * w
    weight += w
  }
  const total = weight ? sum / weight : 0
  const sure =
    total >= 0.75 && ((title !== null && title >= 0.8) || (duration !== null && duration >= 0.9 && number === 1))
  return { score: total, sure }
}

/** Algorithme hongrois : pour chaque ligne, la colonne qui maximise le total. */
export function assign(weights: number[][]): number[] {
  const rows = weights.length
  const cols = weights[0]?.length ?? 0
  const n = Math.max(rows, cols)
  const cost = (i: number, j: number) => -(weights[i]?.[j] ?? 0)
  const u = new Array(n + 1).fill(0)
  const v = new Array(n + 1).fill(0)
  const owner = new Array(n + 1).fill(0)
  const way = new Array(n + 1).fill(0)
  for (let i = 1; i <= n; i++) {
    owner[0] = i
    let j0 = 0
    const min = new Array(n + 1).fill(Infinity)
    const used = new Array(n + 1).fill(false)
    do {
      used[j0] = true
      const i0 = owner[j0]
      let delta = Infinity
      let j1 = 0
      for (let j = 1; j <= n; j++) {
        if (used[j]) continue
        const c = cost(i0 - 1, j - 1) - u[i0] - v[j]
        if (c < min[j]) {
          min[j] = c
          way[j] = j0
        }
        if (min[j] < delta) {
          delta = min[j]
          j1 = j
        }
      }
      for (let j = 0; j <= n; j++) {
        if (used[j]) {
          u[owner[j]] += delta
          v[j] -= delta
        } else min[j] -= delta
      }
      j0 = j1
    } while (owner[j0] !== 0)
    do {
      const j1 = way[j0]
      owner[j0] = owner[j1]
      j0 = j1
    } while (j0)
  }
  const out = new Array(rows).fill(-1)
  for (let j = 1; j <= n; j++) {
    const i = owner[j] - 1
    if (i >= 0 && i < rows && j - 1 < cols) out[i] = j - 1
  }
  return out
}

/** En dessous de ce score, on préfère ne rien proposer. */
const MINIMUM = 0.45

export function matchFiles(files: FileClues[], tracks: AlbumTrack[]): Match[] {
  const scores = files.map((f) => tracks.map((t) => score(f, t)))
  const weights = scores.map((row, i) =>
    // le très petit bonus départage les égalités en suivant l'ordre des fichiers
    row.map((s, j) => (s.score >= MINIMUM ? s.score + 0.001 / (1 + Math.abs(i - j)) : 0)),
  )
  return assign(weights).map((j, i) =>
    j >= 0 && weights[i][j] > 0 ? { track: j, sure: scores[i][j].sure } : { track: -1, sure: false },
  )
}
