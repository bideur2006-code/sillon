// Empreinte musicale « chroma » : l'énergie des 12 notes (do, do#, ré…) toutes les 0,1 s.
// Elle dépend des notes jouées, pas du timbre : elle reste stable entre la version
// numérique d'un morceau et sa version vinyle (craquements, égalisation, souffle).

export const CHROMA_HOP = 0.1 // secondes par trame
const FFT_SIZE = 1024

export function fft(re: Float64Array, im: Float64Array) {
  const n = re.length
  for (let i = 1, j = 0; i < n; i++) {
    let bit = n >> 1
    for (; j & bit; bit >>= 1) j ^= bit
    j ^= bit
    if (i < j) {
      ;[re[i], re[j]] = [re[j], re[i]]
      ;[im[i], im[j]] = [im[j], im[i]]
    }
  }
  for (let len = 2; len <= n; len <<= 1) {
    const ang = (-2 * Math.PI) / len
    const wr = Math.cos(ang)
    const wi = Math.sin(ang)
    for (let i = 0; i < n; i += len) {
      let cr = 1
      let ci = 0
      for (let k = 0; k < len / 2; k++) {
        const a = i + k
        const b = a + len / 2
        const tr = re[b] * cr - im[b] * ci
        const ti = re[b] * ci + im[b] * cr
        re[b] = re[a] - tr
        im[b] = im[a] - ti
        re[a] += tr
        im[a] += ti
        const ncr = cr * wr - ci * wi
        ci = cr * wi + ci * wr
        cr = ncr
      }
    }
  }
}

export interface Chroma {
  /** trames × 12, chaque trame centrée et normalisée (prête pour une corrélation) */
  data: Float32Array
  frames: number
  /** énergie de chaque trame (0 = silence) */
  energy: Float32Array
}

/** Signal mono → chroma. Le taux d'échantillonnage peut être quelconque (8 kHz suffit). */
export function chroma(x: Float32Array, sampleRate: number): Chroma {
  const hop = Math.round(sampleRate * CHROMA_HOP)
  const frames = Math.max(0, Math.floor((x.length - FFT_SIZE) / hop) + 1)
  const data = new Float32Array(frames * 12)
  const energy = new Float32Array(frames)
  const win = new Float64Array(FFT_SIZE)
  for (let i = 0; i < FFT_SIZE; i++) win[i] = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / FFT_SIZE)
  // note (0..11) de chaque raie entre 80 Hz et 2,5 kHz
  const pc = new Int8Array(FFT_SIZE / 2).fill(-1)
  for (let k = 1; k < FFT_SIZE / 2; k++) {
    const f = (k * sampleRate) / FFT_SIZE
    if (f < 80 || f > 2500) continue
    pc[k] = ((Math.round(12 * Math.log2(f / 440)) % 12) + 12) % 12
  }
  const re = new Float64Array(FFT_SIZE)
  const im = new Float64Array(FFT_SIZE)
  const v = new Float64Array(12)
  for (let fr = 0; fr < frames; fr++) {
    const s = fr * hop
    for (let i = 0; i < FFT_SIZE; i++) {
      re[i] = x[s + i] * win[i]
      im[i] = 0
    }
    fft(re, im)
    v.fill(0)
    let e = 0
    for (let k = 1; k < FFT_SIZE / 2; k++) {
      if (pc[k] < 0) continue
      const p = re[k] * re[k] + im[k] * im[k]
      v[pc[k]] += p
      e += p
    }
    energy[fr] = e
    // compression log puis centrage/normalisation → produit scalaire = corrélation
    let mean = 0
    for (let c = 0; c < 12; c++) {
      v[c] = Math.log(1 + 1e4 * v[c])
      mean += v[c]
    }
    mean /= 12
    let norm = 0
    for (let c = 0; c < 12; c++) {
      v[c] -= mean
      norm += v[c] * v[c]
    }
    norm = Math.sqrt(norm) || 1
    for (let c = 0; c < 12; c++) data[fr * 12 + c] = v[c] / norm
  }
  return { data, frames, energy }
}

export interface Match {
  /** début de l'extrait dans l'enregistrement (s) */
  time: number
  /**
   * vitesse relative de la platine : durée dans l'enregistrement / durée d'origine
   * (0,99 = la platine tourne 1 % trop vite)
   */
  speed: number
  /** corrélation moyenne au meilleur endroit (−1..1) */
  score: number
  /** netteté : écart entre le meilleur endroit et le 2e meilleur (ailleurs) */
  margin: number
}

/**
 * Cherche où l'extrait `ref` est joué dans `rec`, entre `fromSec` et `toSec`.
 * Corrélation des chromas trame à trame (sur les trames non silencieuses de l'extrait).
 */
export function locate(rec: Chroma, ref: Chroma, fromSec = 0, toSec = Infinity): Match | null {
  const m = ref.frames
  if (m < 50 || rec.frames < m) return null
  // trames utiles de l'extrait (on ignore ses silences)
  const sorted = Float32Array.from(ref.energy).sort()
  const floor = sorted[Math.floor(sorted.length * 0.5)] * 0.01
  const idx: number[] = []
  for (let j = 0; j < m; j++) if (ref.energy[j] > floor) idx.push(j)
  if (idx.length < 50) return null
  const lo = Math.max(0, Math.floor(fromSec / CHROMA_HOP))
  const hi = Math.min(rec.frames - m, Math.ceil(toSec / CHROMA_HOP))
  if (hi <= lo) return null
  const scores = new Float32Array(hi - lo + 1)
  const R = rec.data
  const P = ref.data
  for (let o = lo; o <= hi; o++) {
    let sum = 0
    for (const j of idx) {
      const a = (o + j) * 12
      const b = j * 12
      sum +=
        R[a] * P[b] + R[a + 1] * P[b + 1] + R[a + 2] * P[b + 2] + R[a + 3] * P[b + 3] +
        R[a + 4] * P[b + 4] + R[a + 5] * P[b + 5] + R[a + 6] * P[b + 6] + R[a + 7] * P[b + 7] +
        R[a + 8] * P[b + 8] + R[a + 9] * P[b + 9] + R[a + 10] * P[b + 10] + R[a + 11] * P[b + 11]
    }
    scores[o - lo] = sum / idx.length
  }
  let best = 0
  for (let i = 1; i < scores.length; i++) if (scores[i] > scores[best]) best = i
  // 2e meilleur endroit, à plus de 10 s du premier
  const excl = Math.round(10 / CHROMA_HOP)
  let second = -1
  for (let i = 0; i < scores.length; i++) {
    if (Math.abs(i - best) <= excl) continue
    if (second < 0 || scores[i] > scores[second]) second = i
  }
  // Vitesse de la platine : on rejoue la comparaison en étirant l'extrait de −4 % à +4 %
  // autour du meilleur endroit, et on garde l'étirement qui colle le mieux.
  const o0 = best + lo
  let bestSpeed = 1
  let bestScore = scores[best]
  let bestO = o0
  const tryAt = (speed: number) => {
    let top = -Infinity
    let topO = o0
    for (let o = Math.max(0, o0 - 10); o <= Math.min(rec.frames - 1, o0 + 10); o++) {
      let sum = 0
      let used = 0
      for (const j of idx) {
        const r = o + Math.round(j * speed)
        if (r >= rec.frames) break
        const a = r * 12
        const b = j * 12
        let d = 0
        for (let c = 0; c < 12; c++) d += R[a + c] * P[b + c]
        sum += d
        used++
      }
      if (used > idx.length * 0.9 && sum / used > top) {
        top = sum / used
        topO = o
      }
    }
    return { top, topO }
  }
  for (let sp = 0.96; sp <= 1.0401; sp += 0.005) {
    const { top, topO } = tryAt(sp)
    if (top > bestScore + 1e-4) {
      bestScore = top
      bestSpeed = sp
      bestO = topO
    }
  }
  return {
    time: bestO * CHROMA_HOP,
    speed: bestSpeed,
    score: Math.max(scores[best], bestScore),
    margin: second < 0 ? scores[best] : scores[best] - scores[second],
  }
}
