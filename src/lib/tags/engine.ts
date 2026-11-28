// Lecture et écriture des tags avec TagLib (compilé en WebAssembly) : MP3, FLAC, M4A, Ogg,
// Opus et WAV. L'audio n'est jamais réencodé, seules les métadonnées changent.

import { TagLib } from 'taglib-wasm'
import { mergeProperties, readValues, type PropertyMap, type TagValues } from './values'

export interface AudioInfo {
  values: TagValues
  /** durée en secondes */
  duration: number
  hasCover: boolean
}

let loading: Promise<TagLib> | null = null
let wasmSource: () => Promise<ArrayBuffer | Uint8Array>

/** Indique où prendre le fichier .wasm (différent dans l'appli et dans les tests). */
export function setWasmSource(source: () => Promise<ArrayBuffer | Uint8Array>) {
  wasmSource = source
  loading = null
}

function taglib(): Promise<TagLib> {
  loading ??= wasmSource().then((wasmBinary) => TagLib.initialize({ wasmBinary }))
  return loading
}

export async function readAudio(bytes: Uint8Array): Promise<AudioInfo> {
  const file = await (await taglib()).open(bytes)
  try {
    return {
      values: readValues(file.properties() as PropertyMap),
      duration: file.audioProperties()?.duration ?? 0,
      hasCover: file.getPictures().length > 0,
    }
  } finally {
    file.dispose()
  }
}

export interface WriteResult {
  bytes: Uint8Array
  /** false si le format ne permet pas d'intégrer une pochette (WAV, Opus) */
  coverEmbedded: boolean
}

/**
 * Renvoie une copie du fichier avec les nouveaux tags. La copie est relue avant d'être rendue :
 * si quelque chose cloche, on lève une erreur et l'original n'est pas touché.
 */
export async function writeAudio(bytes: Uint8Array, values: TagValues, cover?: Uint8Array | null): Promise<WriteResult> {
  const lib = await taglib()
  const file = await lib.open(bytes)
  let out: Uint8Array
  let duration: number
  try {
    duration = file.audioProperties()?.duration ?? 0
    file.setProperties(mergeProperties(file.properties() as PropertyMap, values) as never)
    if (cover) {
      // remplace la pochette de face, garde les autres images (dos, livret…)
      const others = file.getPictures().filter((p) => p.type !== 'FrontCover' && p.type !== 'Other')
      const png = cover[0] === 0x89 && cover[1] === 0x50
      file.setPictures([
        { mimeType: png ? 'image/png' : 'image/jpeg', data: cover, type: 'FrontCover', description: 'Cover' },
        ...others,
      ])
    }
    if (!file.save()) throw new Error('écriture des tags impossible')
    out = new Uint8Array(file.getFileBuffer())
  } finally {
    file.dispose()
  }

  const check = await lib.open(out)
  try {
    const written = readValues(check.properties() as PropertyMap)
    for (const f of ['title', 'album', 'track'] as const) {
      const want = values[f].trim()
      if (want && !written[f].includes(want)) throw new Error(`vérification échouée (${f})`)
    }
    if (Math.abs((check.audioProperties()?.duration ?? 0) - duration) > 1) {
      throw new Error('vérification échouée (durée audio)')
    }
    return { bytes: out, coverEmbedded: !cover || check.getPictures().length > 0 }
  } finally {
    check.dispose()
  }
}
