// Découpe MP3 sans réencodage : on indexe les trames MPEG audio puis on
// recopie telles quelles celles qui tombent dans l'intervalle demandé.

const BITRATES: Record<string, number[]> = {
  // [version][layer] -> kbps par index 0..15
  'V1L1': [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448, -1],
  'V1L2': [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, -1],
  'V1L3': [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, -1],
  'V2L1': [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256, -1],
  'V2L2': [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, -1],
  'V2L3': [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, -1],
}

const SAMPLE_RATES: Record<number, number[]> = {
  3: [44100, 48000, 32000], // MPEG1
  2: [22050, 24000, 16000], // MPEG2
  0: [11025, 12000, 8000], // MPEG2.5
}

export interface FrameHeader {
  /** 3 = MPEG1, 2 = MPEG2, 0 = MPEG2.5 */
  versionBits: number
  layer: number
  bitrate: number
  sampleRate: number
  padding: number
  channelMode: number
  samplesPerFrame: number
  length: number
}

export function parseHeader(b: Uint8Array, i: number): FrameHeader | null {
  if (i + 4 > b.length) return null
  if (b[i] !== 0xff || (b[i + 1] & 0xe0) !== 0xe0) return null
  const versionBits = (b[i + 1] >> 3) & 3
  const layerBits = (b[i + 1] >> 1) & 3
  if (versionBits === 1 || layerBits === 0) return null
  const layer = 4 - layerBits
  const bitrateIdx = (b[i + 2] >> 4) & 15
  const srIdx = (b[i + 2] >> 2) & 3
  if (bitrateIdx === 0 || bitrateIdx === 15 || srIdx === 3) return null
  const padding = (b[i + 2] >> 1) & 1
  const channelMode = (b[i + 3] >> 6) & 3
  const v = versionBits === 3 ? 'V1' : 'V2'
  const bitrate = BITRATES[`${v}L${layer}`][bitrateIdx] * 1000
  const sampleRate = SAMPLE_RATES[versionBits][srIdx]
  let samplesPerFrame: number
  let length: number
  if (layer === 1) {
    samplesPerFrame = 384
    length = (Math.floor((12 * bitrate) / sampleRate) + padding) * 4
  } else {
    samplesPerFrame = layer === 3 && versionBits !== 3 ? 576 : 1152
    const coef = samplesPerFrame / 8
    length = Math.floor((coef * bitrate) / sampleRate) + padding
  }
  return { versionBits, layer, bitrate, sampleRate, padding, channelMode, samplesPerFrame, length }
}

function sideInfoSize(h: FrameHeader): number {
  const mono = h.channelMode === 3
  if (h.versionBits === 3) return mono ? 17 : 32
  return mono ? 9 : 17
}

function isInfoFrame(b: Uint8Array, i: number, h: FrameHeader): boolean {
  const o = i + 4 + sideInfoSize(h)
  const tag = String.fromCharCode(b[o], b[o + 1], b[o + 2], b[o + 3])
  if (tag === 'Xing' || tag === 'Info') return true
  // En-tête VBRI (Fraunhofer) : toujours à 32 octets après l'en-tête
  const v = i + 36
  return String.fromCharCode(b[v], b[v + 1], b[v + 2], b[v + 3]) === 'VBRI'
}

export interface Mp3Index {
  bytes: Uint8Array
  /** offset de chaque trame audio */
  offsets: Uint32Array
  lengths: Uint32Array
  first: FrameHeader
  frameDuration: number
  duration: number
  vbr: boolean
}

function id3v2Size(b: Uint8Array): number {
  if (b.length >= 10 && b[0] === 0x49 && b[1] === 0x44 && b[2] === 0x33) {
    const size = ((b[6] & 0x7f) << 21) | ((b[7] & 0x7f) << 14) | ((b[8] & 0x7f) << 7) | (b[9] & 0x7f)
    const footer = b[5] & 0x10 ? 10 : 0
    return 10 + size + footer
  }
  return 0
}

export function indexMp3(buffer: ArrayBuffer): Mp3Index {
  const b = new Uint8Array(buffer)
  let end = b.length
  // ID3v1 en fin de fichier
  if (end >= 128 && b[end - 128] === 0x54 && b[end - 127] === 0x41 && b[end - 126] === 0x47) end -= 128

  let i = id3v2Size(b)
  // Plusieurs balises ID3v2 accolées, ça arrive
  while (i + 10 < end && b[i] === 0x49 && b[i + 1] === 0x44 && b[i + 2] === 0x33) {
    i += id3v2Size(b.subarray(i))
  }

  const offsets: number[] = []
  const lengths: number[] = []
  let first: FrameHeader | null = null
  let bitrates = new Set<number>()

  while (i < end - 4) {
    const h = parseHeader(b, i)
    // Une trame n'est valide que si la suivante est aussi une trame compatible
    // (ou si on est à la fin du fichier) : évite les faux synchronismes.
    if (h && h.length > 4) {
      const next = i + h.length
      const nh = next < end - 4 ? parseHeader(b, next) : null
      const ok =
        next >= end - 4 ||
        (nh !== null && nh.sampleRate === h.sampleRate && nh.versionBits === h.versionBits && nh.layer === h.layer)
      if (ok && (!first || (h.sampleRate === first.sampleRate && h.layer === first.layer))) {
        if (!first) {
          first = h
          if (isInfoFrame(b, i, h)) {
            i = next
            continue
          }
        }
        offsets.push(i)
        lengths.push(Math.min(h.length, end - i))
        bitrates.add(h.bitrate)
        i = next
        continue
      }
    }
    i++
  }
  if (!first || offsets.length === 0) throw new Error('not-mp3')
  const frameDuration = first.samplesPerFrame / first.sampleRate
  return {
    bytes: b,
    offsets: Uint32Array.from(offsets),
    lengths: Uint32Array.from(lengths),
    first,
    frameDuration,
    duration: offsets.length * frameDuration,
    vbr: bitrates.size > 1,
  }
}

/** Construit une trame « Xing » pour que les lecteurs affichent la bonne durée d'un VBR. */
function buildXingFrame(h: FrameHeader, frames: number, bytes: number): Uint8Array {
  // Bitrate le plus bas qui laisse la place à l'en-tête Xing (frames + bytes)
  const v = h.versionBits === 3 ? 'V1' : 'V2'
  const table = BITRATES[`${v}L${h.layer}`]
  const side = sideInfoSize(h)
  const needed = 4 + side + 4 + 4 + 4 + 4
  for (let idx = 1; idx < 15; idx++) {
    const br = table[idx] * 1000
    const coef = h.samplesPerFrame / 8
    const len = Math.floor((coef * br) / h.sampleRate)
    if (len < needed) continue
    const f = new Uint8Array(len)
    f[0] = 0xff
    f[1] = 0xe0 | (h.versionBits << 3) | ((4 - h.layer) << 1) | 1 // pas de CRC
    f[2] = (idx << 4) | (SAMPLE_RATES[h.versionBits].indexOf(h.sampleRate) << 2)
    f[3] = h.channelMode << 6
    let o = 4 + side
    f.set([0x58, 0x69, 0x6e, 0x67], o) // "Xing"
    const dv = new DataView(f.buffer)
    dv.setUint32(o + 4, 0x3) // flags : frames + bytes
    dv.setUint32(o + 8, frames)
    dv.setUint32(o + 12, bytes + len)
    return f
  }
  return new Uint8Array(0)
}

/** CRC-16 MPEG (polynôme 0x8005, init 0xffff) */
function crc16(bytes: Uint8Array): number {
  let crc = 0xffff
  for (const byte of bytes) {
    for (let bit = 7; bit >= 0; bit--) {
      const top = (crc >> 15) & 1
      crc = (crc << 1) & 0xffff
      if (top ^ ((byte >> bit) & 1)) crc ^= 0x8005
    }
  }
  return crc
}

/**
 * Réservoir de bits : la première trame d'un morceau découpé pointe souvent vers des
 * octets de la trame précédente (qui appartient au morceau d'avant). Un décodeur
 * produit alors un « clic ». On rend muettes ces premières trames (side info à zéro),
 * ce qui les décode en silence numérique, jusqu'à la première trame qui ne dépend que
 * d'octets présents dans le fichier. Comme la coupe tombe dans un silence, c'est inaudible.
 * Renvoie le nombre de trames rendues muettes.
 */
export function fixReservoir(out: Uint8Array, start: number): number {
  let o = start
  let available = 0
  let muted = 0
  while (o < out.length - 4 && muted < 16) {
    const h = parseHeader(out, o)
    if (!h || h.layer !== 3) break
    const crcLen = out[o + 1] & 1 ? 0 : 2
    const si = o + 4 + crcLen
    const mdb = h.versionBits === 3 ? (out[si] << 1) | (out[si + 1] >> 7) : out[si]
    if (mdb <= available) break
    const side = sideInfoSize(h)
    out.fill(0, si, si + side)
    if (crcLen) {
      const crc = crc16(Uint8Array.from([out[o + 2], out[o + 3], ...out.subarray(si, si + side)]))
      out[o + 4] = crc >> 8
      out[o + 5] = crc & 0xff
    }
    available += h.length - 4 - crcLen - side
    o += h.length
    muted++
  }
  return muted
}

/** Renvoie les octets MP3 (sans tag) des trames dont le début est dans [start, end[. */
export function cutMp3(idx: Mp3Index, start: number, end: number): Uint8Array {
  const a = Math.max(0, Math.round(start / idx.frameDuration))
  const z = Math.min(idx.offsets.length, Math.round(end / idx.frameDuration))
  if (z <= a) return new Uint8Array(0)
  let size = 0
  for (let k = a; k < z; k++) size += idx.lengths[k]
  const xing = idx.vbr ? buildXingFrame(idx.first, z - a, size) : new Uint8Array(0)
  const out = new Uint8Array(xing.length + size)
  out.set(xing, 0)
  let o = xing.length
  for (let k = a; k < z; k++) {
    out.set(idx.bytes.subarray(idx.offsets[k], idx.offsets[k] + idx.lengths[k]), o)
    o += idx.lengths[k]
  }
  fixReservoir(out, xing.length)
  return out
}
