import { ID3Writer } from 'browser-id3-writer'
import JSZip from 'jszip'
import { cutMp3, type Mp3Index } from './mp3'
import type { Side, Track } from './tracklist'

export interface AlbumInfo {
  artist: string
  album: string
  year?: number
  genre?: string
  discs: number
  cover?: ArrayBuffer | null
}

export interface Segment {
  track: Track
  start: number
  end: number
}

/** Remplace les caractères interdits dans un nom de fichier ou de dossier (Windows/macOS/Linux). */
export function sanitize(s: string): string {
  let out = s
    .replace(/[\\/:*?"<>|]/g, '_')
    .replace(/[\u0000-\u001f]/g, '')
    .replace(/\s+/g, ' ')
    .replace(/[. ]+$/, '')
    .trim()
  // noms réservés par Windows (CON, PRN, AUX, NUL, COM1…)
  if (/^(con|prn|aux|nul|com\d|lpt\d)$/i.test(out)) out = `_${out}`
  // limite raisonnable (les chemins Windows trop longs posent problème)
  return out.length > 120 ? out.slice(0, 120).trim() : out
}

/**
 * Nom de fichier = juste le titre du morceau. Artiste, album, disque, face et numéro
 * sont dans les métadonnées (tags ID3). Deux titres identiques → « Titre (2).mp3 ».
 */
/** Dossier de l'album : « Artiste/Album » */
export function albumFolder(album: AlbumInfo): string {
  return `${sanitize(album.artist) || 'Artiste inconnu'}/${sanitize(album.album) || 'Album inconnu'}`
}

/**
 * Noms des fichiers : « 01 - Titre.mp3 », le numéro (sur le disque : A1 = 01… B4 = 07) d'abord
 * pour que les morceaux restent dans l'ordre. Album de plusieurs disques : « 1-01 - Titre.mp3 »,
 * pour que les pistes des disques 1 et 2 ne se marchent pas dessus dans le même dossier.
 */
export function trackFileNames(album: AlbumInfo, sides: Side[], items: { side: Side; track: Track }[]): string[] {
  const seen = new Set<string>()
  return items.map(({ side, track }) => {
    const { n } = trackNumberOnDisc(sides, side, track)
    const num = String(n).padStart(2, '0')
    const prefix = album.discs > 1 ? `${side.disc}-${num}` : num
    let name = `${prefix} - ${sanitize(track.title) || track.position}`
    // même numéro et même titre (cas extrême) : on ajoute (2), (3)…
    let k = 2
    const base = name
    while (seen.has(name.toLowerCase())) name = `${base} (${k++})`
    seen.add(name.toLowerCase())
    return name + '.mp3'
  })
}

/** « Artiste - Album - D1 A.zip » pour une face, « Artiste - Album - D1.zip » pour un disque entier. */
export function zipName(album: AlbumInfo, parts: Side[]): string {
  const disc = parts[0]?.disc ?? 1
  const which = parts.length === 1 ? ` ${parts[0].letter}` : ''
  return sanitize(`${album.artist} - ${album.album} - D${disc}${which}`) + '.zip'
}

/**
 * Numéro de piste dans le disque : toutes les pistes de la face A, puis la B…
 * Comparaison par lettre de face et position (A1, B2…) : les faces manipulées par
 * l'appli sont des copies, une comparaison d'objets donnerait « 0/9 ».
 */
export function trackNumberOnDisc(sides: Side[], side: Side, track: Track): { n: number; total: number } {
  const discSides = sides.filter((s) => s.disc === side.disc)
  let n = 0
  let total = 0
  for (const s of discSides) {
    for (const t of s.tracks) {
      total++
      if (s.letter === side.letter && t.position === track.position) n = total
    }
  }
  if (!n) {
    // face absente de la liste (cas limite) : numéro dans la face
    n = side.tracks.findIndex((t) => t.position === track.position) + 1
    total = Math.max(total, side.tracks.length)
  }
  return { n, total }
}

export function tagMp3(audio: Uint8Array, album: AlbumInfo, sides: Side[], side: Side, track: Track): Blob {
  const buf = audio.buffer.slice(audio.byteOffset, audio.byteOffset + audio.byteLength) as ArrayBuffer
  const w = new ID3Writer(buf)
  const { n, total } = trackNumberOnDisc(sides, side, track)
  w.setFrame('TIT2', track.title)
    .setFrame('TPE1', [track.artist || album.artist])
    .setFrame('TPE2', album.artist)
    .setFrame('TALB', album.album)
    .setFrame('TRCK', `${n}/${total}`)
    .setFrame('TPOS', `${side.disc}/${album.discs}`)
    .setFrame('TMED', 'Vinyl')
  if (album.year) w.setFrame('TYER', album.year)
  if (album.genre) w.setFrame('TCON', [album.genre])
  if (album.cover) w.setFrame('APIC', { type: 3, data: album.cover, description: 'Cover' })
  w.addTag()
  return w.getBlob()
}

/** Une face à exporter : son fichier, sa face et ses pistes (temps absolus dans le fichier). */
export interface ExportPart {
  idx: Mp3Index
  side: Side
  segments: Segment[]
}

/** Un fichier prêt à écrire : chemin relatif (« Artiste/Album/01 - Titre.mp3 ») et contenu. */
export interface OutFile {
  path: string
  data: Blob
}

/** Tous les fichiers de l'export : les pistes découpées et taguées, plus la pochette (cover.jpg). */
export function buildFiles(parts: ExportPart[], album: AlbumInfo, sides: Side[]): OutFile[] {
  const folder = albumFolder(album)
  const all = parts.flatMap((p) => p.segments.map((seg) => ({ p, seg })))
  const names = trackFileNames(
    album,
    sides,
    all.map(({ p, seg }) => ({ side: p.side, track: seg.track })),
  )
  const out: OutFile[] = all.map(({ p, seg }, i) => ({
    path: `${folder}/${names[i]}`,
    data: tagMp3(cutMp3(p.idx, seg.start, seg.end), album, sides, p.side, seg.track),
  }))
  // pochette à côté des morceaux : la plupart des lecteurs l'affichent pour le dossier
  if (album.cover) {
    const head = new Uint8Array(album.cover.slice(0, 4))
    const ext = head[0] === 0x89 && head[1] === 0x50 ? 'png' : 'jpg'
    out.push({ path: `${folder}/cover.${ext}`, data: new Blob([album.cover]) })
  }
  return out
}

/** Le zip reprend exactement le même rangement que le dossier : Artiste/Album/01 - Titre.mp3 */
export async function buildZip(files: OutFile[]): Promise<Blob> {
  const zip = new JSZip()
  for (const f of files) zip.file(f.path, f.data)
  // Les MP3 sont déjà compressés : on les stocke sans recompresser
  return zip.generateAsync({ type: 'blob', compression: 'STORE' })
}

export function download(blob: Blob, name: string) {
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob)
  a.download = name
  document.body.appendChild(a)
  a.click()
  a.remove()
  setTimeout(() => URL.revokeObjectURL(a.href), 10_000)
}
