import { CHROMA_HOP, fft, type Chroma } from './fingerprint'

// Détection des points de coupe sur l'enregistrement d'une face de vinyle.
// Tout se fait sur une enveloppe d'énergie (dB) à faible résolution.

export interface DetectSettings {
  /** marge gardée avant le début de la musique (s) */
  leadMargin: number
  /** marge gardée après la fin de la musique (s) */
  tailMargin: number
  /** silence laissé avant le début de chaque piste (s) */
  preRoll: number
  /** fenêtre de recherche autour de la coupe attendue (s) */
  searchWindow: number
  /** sensibilité 0..1 du seuil musique / silence (plus haut = coupe plus tôt dans le silence) */
  sensitivity: number
}

export const DEFAULT_SETTINGS: DetectSettings = {
  leadMargin: 0.3,
  tailMargin: 1.0,
  preRoll: 0.4,
  searchWindow: 12,
  sensitivity: 0.4,
}

export interface Envelope {
  /** dB par fenêtre */
  db: Float32Array
  /** durée d'une fenêtre (s) */
  hop: number
}

const HOP = 0.02

export function computeEnvelope(channels: Float32Array[], sampleRate: number): Envelope {
  const win = Math.max(1, Math.round(sampleRate * HOP))
  const n = Math.floor(channels[0].length / win)
  const db = new Float32Array(n)
  for (let w = 0; w < n; w++) {
    let sum = 0
    const s = w * win
    for (const ch of channels) {
      for (let k = s; k < s + win; k++) sum += ch[k] * ch[k]
    }
    const rms = Math.sqrt(sum / (win * channels.length))
    db[w] = 20 * Math.log10(rms + 1e-9)
  }
  return { db: declick(db, 4), hop: win / sampleRate }
}

/** Filtre médian (±r fenêtres) : efface les craquements du vinyle, garde les vrais silences. */
function declick(db: Float32Array, r: number): Float32Array {
  const out = new Float32Array(db.length)
  const buf: number[] = []
  for (let i = 0; i < db.length; i++) {
    buf.length = 0
    for (let k = Math.max(0, i - r); k <= Math.min(db.length - 1, i + r); k++) buf.push(db[k])
    buf.sort((a, b) => a - b)
    out[i] = buf[buf.length >> 1]
  }
  return out
}

/** Moyenne glissante (en puissance) sur `seconds`, résultat en dB. */
export function smooth(env: Envelope, seconds: number): Float32Array {
  const half = Math.max(1, Math.round(seconds / env.hop / 2))
  const n = env.db.length
  const pow = new Float64Array(n + 1)
  for (let i = 0; i < n; i++) pow[i + 1] = pow[i] + Math.pow(10, env.db[i] / 10)
  const out = new Float32Array(n)
  for (let i = 0; i < n; i++) {
    const a = Math.max(0, i - half)
    const b = Math.min(n, i + half + 1)
    out[i] = 10 * Math.log10((pow[b] - pow[a]) / (b - a) + 1e-18)
  }
  return out
}

function percentile(arr: Float32Array, p: number): number {
  const s = Float32Array.from(arr).sort()
  return s[Math.min(s.length - 1, Math.max(0, Math.floor(p * s.length)))]
}

export interface Cut {
  time: number
  /** profondeur du creux en dB par rapport à la musique autour ; faible = coupe douteuse */
  depth: number
  confident: boolean
}

export interface Detection {
  start: number
  end: number
  /** coupes entre pistes (n-1) */
  cuts: Cut[]
  /** toutes les frontières possibles repérées (pour aimanter les retouches) */
  candidates: number[]
}

function threshold(sm: Float32Array, sensitivity: number) {
  // Sur une face, le silence ne représente souvent que 1 à 3 % du temps :
  // le plancher est donc le moment le plus calme (enveloppe déjà lissée et sans craquements).
  // Les silences numériques (enregistrement en pause pendant qu'on retourne le disque, bras levé)
  // et leurs bords lissés descendent bien plus bas que le souffle d'un vinyle : on les ignore,
  // sinon le seuil tombe si bas que le souffle du sillon passe pour de la musique.
  let floor = Infinity
  for (const v of sm) if (v > -90 && v < floor) floor = v
  if (!isFinite(floor)) floor = -90
  const loud = percentile(sm, 0.5)
  return { floor, loud, thr: floor + (loud - floor) * sensitivity }
}

/** Début et fin de la musique : on ignore la pose du diamant et le sillon de fin. */
export function findMusicBounds(env: Envelope, s: DetectSettings): { start: number; end: number } {
  const sm = smooth(env, 1.0)
  const { thr } = threshold(sm, s.sensitivity)
  const sustain = Math.round(2 / env.hop)
  const n = sm.length
  let start = 0
  for (let i = 0; i < n; i++) {
    let ok = true
    for (let k = i; k < Math.min(n, i + sustain); k++) if (sm[k] < thr) { ok = false; break }
    if (ok) { start = i; break }
  }
  let end = n - 1
  for (let i = n - 1; i >= 0; i--) {
    let ok = true
    for (let k = i; k > Math.max(-1, i - sustain); k--) if (sm[k] < thr) { ok = false; break }
    if (ok) { end = i; break }
  }
  // Affinage avec l'enveloppe fine : le lissage d'1 s avance le début d'environ 0,5 s,
  // on cherche donc le vrai premier / dernier son au-dessus du seuil dans ±1,5 s.
  const fine = smooth(env, 0.06)
  const r = Math.round(1.5 / env.hop)
  for (let i = Math.max(0, start - r); i <= Math.min(n - 1, start + r); i++) {
    if (fine[i] >= thr) { start = i; break }
  }
  for (let i = Math.min(n - 1, end + r); i >= Math.max(0, end - r); i--) {
    if (fine[i] >= thr) { end = i; break }
  }
  const t0 = Math.max(0, start * env.hop - s.leadMargin)
  const t1 = Math.min(n * env.hop, (end + 1) * env.hop + s.tailMargin)
  return { start: t0, end: t1 }
}

export interface Candidate {
  /** instant de coupe proposé (s) */
  time: number
  /** force de la frontière : creux par rapport au niveau local + remontée brutale */
  score: number
}

/**
 * Frontières possibles entre deux pistes. Une frontière, c'est un moment calme
 * (par rapport au volume local) suivi d'une reprise. Ça couvre les vrais silences,
 * mais aussi le cas « fondu de sortie puis attaque immédiate » sans aucun blanc.
 */
/** Données facultatives qui rendent la détection plus fine */
export interface DetectExtra {
  /** audio mono (pour caler le début de chaque piste à 5 ms près) */
  pcm?: Float32Array
  sr?: number
  /** empreinte musicale (pour repérer les enchaînements sans silence) */
  chroma?: Chroma | null
  /** vitesse mesurée de la platine (durée enregistrée / durée d'origine) */
  speed?: number | null
}

/**
 * « Platitude » du spectre entre 200 Hz et 3,5 kHz : proche de 1 pour un souffle (le sillon
 * vide entre deux morceaux), proche de 0 pour de la musique (des notes).
 */
export function flatness(pcm: Float32Array, sr: number, from: number, to: number): number {
  const N = 512
  const a = Math.max(0, Math.floor(from * sr))
  const b = Math.min(pcm.length - N, Math.floor(to * sr))
  if (b <= a) return 0
  const re = new Float64Array(N)
  const im = new Float64Array(N)
  const k0 = Math.ceil((200 * N) / sr)
  const k1 = Math.floor((3500 * N) / sr)
  let total = 0
  let frames = 0
  for (let s = a; s <= b; s += N) {
    let e = 0
    for (let i = 0; i < N; i++) {
      const w = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / N)
      re[i] = pcm[s + i] * w
      im[i] = 0
      e += pcm[s + i] * pcm[s + i]
    }
    if (e < 1e-10) continue // silence numérique : rien à mesurer
    fft(re, im)
    let logSum = 0
    let sum = 0
    for (let k = k0; k <= k1; k++) {
      const p = re[k] * re[k] + im[k] * im[k] + 1e-20
      logSum += Math.log(p)
      sum += p
    }
    const n = k1 - k0 + 1
    total += Math.exp(logSum / n) / (sum / n)
    frames++
  }
  return frames ? total / frames : 0
}

/**
 * Début exact de la piste suivante, à 5 ms près, sur l'audio en pleine résolution :
 * premier instant où le niveau remonte nettement au-dessus du calme qui précède.
 */
export function refineOnset(pcm: Float32Array, sr: number, approx: number): number {
  const step = 0.005
  const w = Math.max(1, Math.round(step * sr))
  const from = Math.max(0, Math.floor((approx - 0.6) * sr))
  const to = Math.min(pcm.length, Math.floor((approx + 0.4) * sr))
  const n = Math.floor((to - from) / w)
  if (n < 20) return approx
  const db = new Float32Array(n)
  for (let k = 0; k < n; k++) {
    let sum = 0
    for (let i = from + k * w; i < from + (k + 1) * w; i++) sum += pcm[i] * pcm[i]
    db[k] = 10 * Math.log10(sum / w + 1e-12)
  }
  const ia = Math.min(n - 1, Math.max(0, Math.round((approx - from / sr) / step)))
  let m = Math.max(0, ia - 100)
  for (let k = Math.max(0, ia - 100); k <= ia; k++) if (db[k] < db[m]) m = k
  let peak = -Infinity
  for (let k = ia; k < Math.min(n, ia + 80); k++) if (db[k] > peak) peak = db[k]
  if (peak - db[m] < 6) return approx
  const thr = db[m] + 0.25 * (peak - db[m])
  for (let k = m; k < n; k++) if (db[k] >= thr) return from / sr + k * step
  return approx
}

/**
 * Changement d'harmonie : on compare les notes jouées dans les 4 s avant et les 4 s après
 * chaque instant (0 = identiques, 1 = complètement différentes). Repère les enchaînements
 * de morceaux sans aucun silence (albums live, albums concept…).
 */
export function harmonicNovelty(ch: Chroma): Float32Array {
  const L = Math.round(4 / CHROMA_HOP)
  const n = ch.frames
  const sorted = Float32Array.from(ch.energy).sort()
  const floor = (sorted[Math.floor(n * 0.5)] ?? 0) * 0.02
  const P = new Float64Array((n + 1) * 12)
  const cnt = new Float64Array(n + 1)
  for (let i = 0; i < n; i++) {
    const ok = ch.energy[i] > floor ? 1 : 0
    cnt[i + 1] = cnt[i] + ok
    for (let c = 0; c < 12; c++) P[(i + 1) * 12 + c] = P[i * 12 + c] + ok * ch.data[i * 12 + c]
  }
  const out = new Float32Array(n)
  for (let i = L; i < n - L; i++) {
    const ca = cnt[i] - cnt[i - L]
    const cb = cnt[i + L] - cnt[i]
    if (ca < L / 2 || cb < L / 2) continue
    let dot = 0
    let na = 0
    let nb = 0
    for (let c = 0; c < 12; c++) {
      const a = P[i * 12 + c] - P[(i - L) * 12 + c]
      const b = P[(i + L) * 12 + c] - P[i * 12 + c]
      dot += a * b
      na += a * a
      nb += b * b
    }
    out[i] = na && nb ? 1 - dot / Math.sqrt(na * nb) : 0
  }
  return out
}

export function boundaryCandidates(
  env: Envelope,
  bounds: { start: number; end: number },
  s: DetectSettings,
  extra: DetectExtra = {},
): Candidate[] {
  const fine = smooth(env, 0.05)
  const local = smooth(env, 10)
  const hop = env.hop
  const n = fine.length
  const W = Math.round(0.6 / hop) // regard en arrière pour le creux
  const R = Math.round(0.4 / hop) // regard en avant pour la reprise
  const lo = Math.max(W, Math.round((bounds.start + 8) / hop))
  const hi = Math.min(n - R - 1, Math.round((bounds.end - 8) / hop))
  const score = new Float32Array(n)
  for (let i = lo; i <= hi; i++) {
    let mn = Infinity
    for (let k = i - W; k <= i; k++) if (fine[k] < mn) mn = fine[k]
    let after = 0
    for (let k = i + 1; k <= i + R; k++) after += fine[k]
    after /= R
    const dip = local[i] - mn // calme par rapport au morceau autour
    const rise = after - mn // reprise après le calme
    score[i] = Math.max(0, Math.min(dip, rise + 6)) * 0.5 + Math.max(0, Math.min(rise, dip + 6)) * 0.5
  }
  // pics de score (un par zone de ±1,5 s)
  const half = Math.round(1.5 / hop)
  const out: Candidate[] = []
  for (let i = lo; i <= hi; i++) {
    if (score[i] < 6) continue
    let isPeak = true
    for (let k = Math.max(lo, i - half); k <= Math.min(hi, i + half); k++) {
      if (score[k] > score[i] || (score[k] === score[i] && k < i)) {
        isPeak = false
        break
      }
    }
    if (!isPeak) continue
    // zone calme autour du minimum, puis coupe juste avant la reprise
    let m = i - W
    for (let k = i - W; k <= i; k++) if (fine[k] < fine[m]) m = k
    let a = m
    let b = m
    const lim = fine[m] + 3
    while (a > 0 && m - a < 10 / hop && fine[a - 1] <= lim) a--
    while (b < n - 1 && b - m < 10 / hop && fine[b + 1] <= lim) b++
    let onset = (b + 1) * hop
    let sc = score[i]
    if (extra.pcm && extra.sr) {
      onset = refineOnset(extra.pcm, extra.sr, onset)
      // le calme est-il le souffle du sillon vide (pas de notes) ? alors c'est bien un blanc entre deux morceaux.
      // Seulement s'il est vraiment calme : sur un vrai disque, batterie et cymbales ressemblent aussi à un souffle.
      const quietFrom = Math.max(a * hop, onset - 1.2)
      const reallyQuiet = local[m] - fine[m] >= 20
      if (reallyQuiet && onset - quietFrom >= 0.15 && flatness(extra.pcm, extra.sr, quietFrom, onset - 0.03) > 0.3) sc += 6
    }
    // fondu de sortie juste avant : le niveau baisse régulièrement sur plusieurs secondes
    const k6 = Math.round(6 / hop)
    const k2 = Math.round(2 / hop)
    if (m - k6 > 0) {
      let before = 0
      let near = 0
      for (let k = m - k6; k < m - k6 + k2; k++) before += fine[k]
      for (let k = m - k2; k < m; k++) near += fine[k]
      const drop = (before - near) / k2
      if (drop >= 12 && local[m] - fine[m - k6] < 6) sc += 4
    }
    // jamais après le début de la piste suivante : on ne mange pas la première note
    const time = Math.min(Math.max(onset - s.preRoll, a * hop), onset - 0.02)
    out.push({ time, score: sc })
  }
  // enchaînements sans silence : changements d'harmonie marqués
  if (extra.chroma && extra.chroma.frames > 100) {
    const nov = harmonicNovelty(extra.chroma)
    const H = CHROMA_HOP
    const half = Math.round(3 / H)
    const i0 = Math.ceil((bounds.start + 8) / H)
    const i1 = Math.min(nov.length - 1, Math.floor((bounds.end - 8) / H))
    for (let i = i0; i <= i1; i++) {
      if (nov[i] < 0.25) continue
      let isPeak = true
      for (let k = Math.max(i0, i - half); k <= Math.min(i1, i + half); k++) {
        if (nov[k] > nov[i] || (nov[k] === nov[i] && k < i)) {
          isPeak = false
          break
        }
      }
      if (!isPeak) continue
      const t = i * H
      const sc = Math.min(14, (nov[i] - 0.2) * 40)
      // seulement là où aucune frontière n'a été vue (sur un vrai disque, renforcer les
      // frontières existantes avantage aussi des pièges : changements d'accords dans un morceau)
      if (!out.some((c) => Math.abs(c.time - t) < 2)) out.push({ time: t, score: sc })
    }
    out.sort((x, y) => x.time - y.time)
  }
  return out
}

/**
 * Choix global des coupes : parmi toutes les frontières possibles, la combinaison
 * qui maximise (force des frontières) − (écart aux durées attendues).
 * Une erreur sur une coupe ne décale plus toutes les suivantes.
 */
/** Repère sûr dans une piste : un extrait de l'original retrouvé dans l'enregistrement. */
export interface TrackAnchor {
  time: number
  length: number
}

export function cutsFromDurations(
  env: Envelope,
  bounds: { start: number; end: number },
  durations: number[],
  s: DetectSettings,
  anchors: (TrackAnchor | null)[] = [],
  extra: DetectExtra = {},
): Cut[] {
  const N = durations.length
  if (N <= 1) return []
  const cands = boundaryCandidates(env, bounds, s, extra)
  const total = durations.reduce((x, y) => x + y, 0)
  // vitesse de la platine mesurée sur les extraits : plus juste qu'une simple règle de trois
  const scale = extra.speed ?? (bounds.end - bounds.start) / total
  const L = durations.map((d) => d * scale)
  const sigma = L.map((l) => (extra.speed ? Math.max(2.5, 0.025 * l) : Math.max(s.searchWindow / 3, 0.04 * l)))
  const pen = (len: number, k: number) => 3 * ((len - L[k]) / sigma[k]) ** 2
  // Repères : la coupe k (fin de la piste k) tombe après l'extrait de la piste k
  // et avant celui de la piste k+1. Violer un repère coûte très cher.
  const anchorPen = (t: number, k: number) => {
    let p = 0
    const a = anchors[k]
    const b = anchors[k + 1]
    if (a && t < a.time + a.length - 1) p += 200 + 20 * (a.time + a.length - 1 - t)
    if (b && t > b.time + 1) p += 200 + 20 * (t - b.time - 1)
    return p
  }
  const C = cands.length
  const NEG = -1e18
  // f[k][c] : meilleur total avec la coupe k (fin de la piste k) sur le candidat c
  const f: Float64Array[] = []
  const from: Int32Array[] = []
  for (let k = 0; k < N - 1; k++) {
    const fk = new Float64Array(C).fill(NEG)
    const bk = new Int32Array(C).fill(-1)
    for (let c = 0; c < C; c++) {
      const t = cands[c].time
      if (k === 0) {
        if (t - bounds.start > 5) fk[c] = cands[c].score - pen(t - bounds.start, 0) - anchorPen(t, 0)
        continue
      }
      let best = NEG
      let arg = -1
      for (let p = 0; p < c; p++) {
        const prev = f[k - 1][p]
        if (prev === NEG || t - cands[p].time < 5) continue
        const v = prev - pen(t - cands[p].time, k)
        if (v > best) {
          best = v
          arg = p
        }
      }
      if (arg >= 0) {
        fk[c] = best + cands[c].score - anchorPen(t, k)
        bk[c] = arg
      }
    }
    f.push(fk)
    from.push(bk)
  }
  // dernière piste : de la dernière coupe jusqu'à la fin
  let bestEnd = NEG
  let last = -1
  for (let c = 0; c < C; c++) {
    const v = f[N - 2][c]
    if (v === NEG || bounds.end - cands[c].time < 5) continue
    const total = v - pen(bounds.end - cands[c].time, N - 1)
    if (total > bestEnd) {
      bestEnd = total
      last = c
    }
  }
  if (last < 0) {
    // pas assez de frontières détectées : positions attendues, toutes à vérifier
    let acc = bounds.start
    return L.slice(0, -1).map((l) => ({ time: (acc += l), depth: 0, confident: false }))
  }
  const chosen: number[] = []
  for (let k = N - 2, c = last; k >= 0; k--) {
    chosen.unshift(c)
    c = from[k][c]
  }
  return chosen.map((c, k) => {
    const prevT = k === 0 ? bounds.start : cands[chosen[k - 1]].time
    const len = cands[c].time - prevT
    const okLen = Math.abs(len - L[k]) < 2.5 * sigma[k]
    // encadrée par les extraits des deux pistes voisines : la coupe ne peut être qu'ici
    const bracketed = !!anchors[k] && !!anchors[k + 1] && anchorPen(cands[c].time, k) === 0
    return { time: cands[c].time, depth: cands[c].score, confident: (cands[c].score >= 14 && okLen) || (bracketed && cands[c].score >= 8) }
  })
}

/** Coupes sans durées : les n-1 frontières les plus marquées (au moins 15 s d'écart). */
export function cutsFromCount(
  env: Envelope,
  bounds: { start: number; end: number },
  count: number,
  s: DetectSettings,
  extra: DetectExtra = {},
): Cut[] {
  if (count <= 1) return []
  const cands = boundaryCandidates(env, bounds, s, extra).sort((a, b) => b.score - a.score)
  const chosen: Candidate[] = []
  for (const c of cands) {
    if (chosen.every((x) => Math.abs(x.time - c.time) >= 15)) chosen.push(c)
    if (chosen.length === count - 1) break
  }
  return chosen
    .sort((a, b) => a.time - b.time)
    .map((c) => ({ time: c.time, depth: c.score, confident: c.score >= 14 }))
}

export function detect(
  env: Envelope,
  durations: (number | null)[],
  s: DetectSettings,
  anchors: (TrackAnchor | null)[] = [],
  extra: DetectExtra = {},
): Detection {
  const bounds = findMusicBounds(env, s)
  const known = durations.every((d) => d !== null && d > 0)
  const cuts = known
    ? cutsFromDurations(env, bounds, durations as number[], s, anchors, extra)
    : cutsFromCount(env, bounds, durations.length, s, extra)
  const candidates = boundaryCandidates(env, bounds, s, extra).map((c) => c.time)
  return { ...bounds, cuts, candidates }
}

/**
 * Un seul fichier pour les deux faces : instant où le disque a été retourné.
 * C'est le plus long passage sans musique (sillon de fin, bras levé, sillon d'entrée)
 * situé vers l'endroit attendu (d'après les durées des deux faces).
 * @param expectRatio part de la face 1 dans la durée totale (null = au milieu)
 */
export function findSideSplit(env: Envelope, s: DetectSettings, expectRatio: number | null): number {
  const sm = smooth(env, 1.0)
  const { thr } = threshold(sm, s.sensitivity)
  const hop = env.hop
  const n = sm.length
  const total = n * hop
  const E = (expectRatio ?? 0.5) * total
  let best: { t: number; score: number; len: number } | null = null
  let i = 0
  while (i < n) {
    if (sm[i] >= thr) {
      i++
      continue
    }
    let j = i
    while (j < n && sm[j] < thr) j++
    const t0 = i * hop
    const t1 = j * hop
    i = j
    if (t0 < total * 0.15 || t1 > total * 0.85) continue
    const len = t1 - t0
    const score = len - Math.abs((t0 + t1) / 2 - E) * 0.05
    if (!best || score > best.score) best = { t: (t0 + t1) / 2, score, len }
  }
  if (best && best.len >= 1.5) return Math.round(best.t * 10) / 10
  // pas de vrai blanc : le moment le plus calme autour de l'endroit attendu
  let m = Math.round(Math.max(0, E - 90) / hop)
  for (let k = m; k < Math.min(n, Math.round((E + 90) / hop)); k++) if (sm[k] < sm[m]) m = k
  return Math.round(m * hop * 10) / 10
}

