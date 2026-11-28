// Fichiers chargés et découpage en faces.

import type { Mp3Index } from './mp3'
import type { Envelope } from './detect'
import type { Chroma } from './fingerprint'
import { CHROMA_HOP } from './fingerprint'
import { ANALYSIS_RATE, OffsetPlayer, type Player } from './audio'

/** Une face, deux faces dans un seul fichier, ou une face par fichier. */
export type Mode = 'side' | 'disc1' | 'disc2'

/**
 * Un fichier audio chargé. Classe (et non objet simple) pour que Svelte ne transforme pas
 * ses gros tableaux en objets réactifs.
 */
export class Recording {
  pcm: Float32Array | null = null
  env: Envelope | null = null
  chroma: Chroma | null = null
  error = false
  constructor(
    public name: string,
    public url: string,
    public mp3: Mp3Index,
    public player: Player,
  ) {}
  get ready() {
    return !!(this.pcm && this.env && this.chroma)
  }
}

/** Morceau d'un fichier correspondant à une face (temps relatifs au début de la face). */
export class PartView {
  constructor(
    public env: Envelope,
    public pcm: Float32Array,
    public chroma: Chroma,
    /** début de la face dans le fichier (s) */
    public offset: number,
    public duration: number,
    public player: OffsetPlayer,
  ) {}
}

/** Découpe l'analyse d'un fichier entre `from` et `to` (alignés sur 0,1 s). */
export function sliceRecording(rec: Recording, from: number, to: number): PartView {
  const env = rec.env!
  const pcm = rec.pcm!
  const ch = rec.chroma!
  from = Math.max(0, Math.round(from / CHROMA_HOP) * CHROMA_HOP)
  to = Math.min(rec.mp3.duration, to)
  const e0 = Math.round(from / env.hop)
  const e1 = Math.min(env.db.length, Math.round(to / env.hop))
  const s0 = Math.round(from * ANALYSIS_RATE)
  const s1 = Math.min(pcm.length, Math.round(to * ANALYSIS_RATE))
  const c0 = Math.min(ch.frames, Math.round(from / CHROMA_HOP))
  const c1 = Math.min(ch.frames, Math.round(to / CHROMA_HOP))
  return new PartView(
    { db: env.db.subarray(e0, e1), hop: env.hop },
    pcm.subarray(s0, s1),
    { data: ch.data.subarray(c0 * 12, c1 * 12), frames: c1 - c0, energy: ch.energy.subarray(c0, c1) },
    from,
    to - from,
    new OffsetPlayer(rec.player, from),
  )
}

/** Tri « naturel » des noms de fichiers (face 2 avant face 10). */
export const naturalSort = (a: string, b: string) => a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' })
