// Les métadonnées que Sillon sait lire et écrire, et leur traduction vers les « propriétés »
// de TagLib (les mêmes noms pour MP3, FLAC, M4A, Ogg, Opus et WAV).

export type PropertyMap = Record<string, string[] | undefined>

/** Valeurs à écrire. Une chaîne vide veut dire « ne pas toucher à ce champ ». */
export interface TagValues {
  title: string
  artist: string
  albumArtist: string
  album: string
  date: string
  genre: string
  track: string
  trackTotal: string
  disc: string
  discTotal: string
  label: string
  catalogNumber: string
  barcode: string
  isrc: string
  compilation: string
  mbReleaseId: string
}

export const emptyValues = (): TagValues => ({
  title: '',
  artist: '',
  albumArtist: '',
  album: '',
  date: '',
  genre: '',
  track: '',
  trackTotal: '',
  disc: '',
  discTotal: '',
  label: '',
  catalogNumber: '',
  barcode: '',
  isrc: '',
  compilation: '',
  mbReleaseId: '',
})

/** champ Sillon → nom de la propriété TagLib (hors numéros de piste et de disque) */
const KEYS = {
  title: 'title',
  artist: 'artist',
  albumArtist: 'albumArtist',
  album: 'album',
  date: 'date',
  genre: 'genre',
  label: 'label',
  catalogNumber: 'catalogNumber',
  barcode: 'barcode',
  isrc: 'isrc',
  compilation: 'compilation',
  mbReleaseId: 'musicbrainzReleaseId',
} as const

/** Si un nom change, son ancienne version « pour le tri » le contredirait : on la retire. */
const SORT_KEYS: Partial<Record<keyof TagValues, string>> = {
  title: 'titleSort',
  artist: 'artistSort',
  albumArtist: 'albumArtistSort',
  album: 'albumSort',
}

/** « 3/14 » → ['3', '14'] */
function splitPair(value: string | undefined): [string, string] {
  const [a = '', b = ''] = (value ?? '').split('/')
  return [a.trim(), b.trim()]
}

const PAIRS = [
  { n: 'track', total: 'trackTotal', key: 'trackNumber', totalKey: 'totalTracks' },
  { n: 'disc', total: 'discTotal', key: 'discNumber', totalKey: 'totalDiscs' },
] as const

export function readValues(props: PropertyMap): TagValues {
  const out = emptyValues()
  for (const [field, key] of Object.entries(KEYS)) {
    out[field as keyof TagValues] = (props[key] ?? []).filter(Boolean).join(', ')
  }
  for (const p of PAIRS) {
    const [n, total] = splitPair(props[p.key]?.[0])
    out[p.n] = n.replace(/^0+(?=\d)/, '')
    out[p.total] = props[p.totalKey]?.[0] || total
  }
  return out
}

/**
 * Nouvelles propriétés du fichier : tout ce qui existe est gardé (commentaires, paroles,
 * compositeur, ReplayGain…), seuls les champs remplis sont remplacés.
 */
export function mergeProperties(existing: PropertyMap, values: TagValues): PropertyMap {
  const props: PropertyMap = { ...existing }
  const current = readValues(existing)
  for (const [field, key] of Object.entries(KEYS)) {
    const f = field as keyof TagValues
    const v = values[f].trim()
    // valeur identique : on ne touche pas (un champ à plusieurs valeurs reste tel quel)
    if (!v || v === current[f]) continue
    props[key] = [v]
    const sort = SORT_KEYS[f]
    if (sort) delete props[sort]
  }
  for (const p of PAIRS) {
    const n = values[p.n].trim()
    const total = values[p.total].trim()
    if (!n && !total) continue
    const number = n || current[p.n]
    const count = total || current[p.total]
    if (number) props[p.key] = [number]
    if (count) props[p.totalKey] = [count]
  }
  return props
}
