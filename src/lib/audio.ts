// Décodage pour l'analyse (mono 8 kHz) et lecture précise d'un passage.

import { cutMp3, type Mp3Index } from './mp3'

export const ANALYSIS_RATE = 8000

/** Décode tout le fichier en mono 8 kHz (assez pour l'analyse, ~4 Mo par minute). */
export async function decodeForAnalysis(bytes: ArrayBuffer, duration: number): Promise<Float32Array> {
  const ctx = new OfflineAudioContext(1, Math.ceil((duration + 2) * ANALYSIS_RATE), ANALYSIS_RATE)
  const buf = await ctx.decodeAudioData(bytes.slice(0))
  if (buf.numberOfChannels === 1) return buf.getChannelData(0)
  const out = new Float32Array(buf.length)
  for (let c = 0; c < buf.numberOfChannels; c++) {
    const d = buf.getChannelData(c)
    for (let i = 0; i < d.length; i++) out[i] += d[i] / buf.numberOfChannels
  }
  return out
}

/** Ce dont l'éditeur des coupes a besoin pour écouter. */
export interface PlayerLike {
  readonly playing: boolean
  readonly time: number | null
  playRange(a: number, b: number): Promise<void> | void
  stop(): void
}

/**
 * Lecteur d'une face qui commence plus loin dans le fichier (un fichier = deux faces) :
 * les temps sont relatifs au début de la face.
 */
export class OffsetPlayer implements PlayerLike {
  constructor(
    private inner: Player,
    private offset: number,
  ) {}
  get playing() {
    return this.inner.playing
  }
  get time() {
    const t = this.inner.time
    return t === null ? null : t - this.offset
  }
  playRange(a: number, b: number) {
    return this.inner.playRange(a + this.offset, b + this.offset)
  }
  stop() {
    this.inner.stop()
  }
}

/**
 * Lecteur précis : pour un passage court (≤ 45 s), on extrait les trames MP3 concernées,
 * on les décode en qualité d'origine et on les joue à l'échantillon près.
 * Pour un passage long (une piste entière), on passe par un lecteur audio classique.
 */
export class Player implements PlayerLike {
  private ctx: AudioContext | null = null
  private src: AudioBufferSourceNode | null = null
  private el: HTMLAudioElement
  private startedAt = 0
  private from = 0
  private to = 0
  private mode: 'none' | 'buffer' | 'element' = 'none'
  private token = 0
  onstop: (() => void) | null = null

  constructor(
    url: string,
    private idx: Mp3Index,
  ) {
    this.el = new Audio(url)
    this.el.preload = 'auto'
    this.el.addEventListener('timeupdate', () => {
      if (this.mode === 'element' && this.el.currentTime >= this.to) this.stop()
    })
    this.el.addEventListener('ended', () => this.mode === 'element' && this.stop())
  }

  get playing() {
    return this.mode !== 'none'
  }

  /** Position de lecture dans l'enregistrement (s), ou null à l'arrêt. */
  get time(): number | null {
    if (this.mode === 'buffer' && this.ctx) return Math.min(this.to, this.from + this.ctx.currentTime - this.startedAt)
    if (this.mode === 'element') return this.el.currentTime
    return null
  }

  async playRange(a: number, b: number) {
    this.stop()
    const token = ++this.token
    a = Math.max(0, a)
    b = Math.min(this.idx.duration, b)
    if (b <= a) return
    if (b - a <= 45) {
      this.ctx ??= new AudioContext()
      if (this.ctx.state === 'suspended') await this.ctx.resume()
      // 0,6 s de marge avant : les premières trames d'un extrait sont rendues muettes (réservoir de bits)
      const pre = Math.min(0.6, a)
      const fd = this.idx.frameDuration
      const chunkStart = Math.round((a - pre) / fd) * fd
      const bytes = cutMp3(this.idx, a - pre, b + 0.1)
      const buf = await this.ctx.decodeAudioData(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer)
      if (token !== this.token) return
      const src = this.ctx.createBufferSource()
      src.buffer = buf
      src.connect(this.ctx.destination)
      src.onended = () => {
        if (this.src === src) this.stop()
      }
      const offset = Math.max(0, a - chunkStart)
      src.start(0, offset, b - a)
      this.src = src
      this.startedAt = this.ctx.currentTime
      this.from = a
      this.to = b
      this.mode = 'buffer'
    } else {
      this.el.currentTime = a
      this.from = a
      this.to = b
      this.mode = 'element'
      await this.el.play()
    }
  }

  stop() {
    this.token++
    if (this.src) {
      const s = this.src
      this.src = null
      try {
        s.stop()
      } catch {
        /* déjà arrêté */
      }
    }
    if (this.mode === 'element') this.el.pause()
    const was = this.mode
    this.mode = 'none'
    if (was !== 'none') this.onstop?.()
  }

  destroy() {
    this.stop()
    this.el.src = ''
    void this.ctx?.close()
  }
}
