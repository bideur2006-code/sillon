// Choix des fichiers audio (ou d'un dossier) et réécriture sur place.
// - Appli de bureau : fenêtre système, lecture et écriture par le processus principal, qui
//   n'accepte que les fichiers choisis dans cette fenêtre.
// - Navigateur (Chrome/Edge) : File System Access API.

export const AUDIO_EXTENSIONS = ['mp3', 'flac', 'm4a', 'm4b', 'ogg', 'oga', 'opus', 'wav']
export const isAudio = (name: string) =>
  !name.startsWith('.') && AUDIO_EXTENSIONS.includes(name.split('.').pop()!.toLowerCase())

export interface AudioItem {
  id: string
  name: string
  /** dossier affiché : « Album » ou « Album/CD1 » ('' pour des fichiers choisis un à un en navigateur) */
  dir: string
  size: number
  read(): Promise<Uint8Array>
  /** remplace le fichier par ce contenu */
  write(bytes: Uint8Array): Promise<void>
  /** pose une image à côté du fichier, sans jamais écraser ; true si elle a été créée */
  writeCover?(name: string, bytes: Uint8Array): Promise<boolean>
}

export interface DesktopAudio {
  pickAudio(kind: 'files' | 'folder'): Promise<{ id: string; name: string; dir: string; size: number }[] | null>
  readAudio(id: string): Promise<Uint8Array>
  writeAudio(id: string, data: Uint8Array): Promise<void>
  writeCover(id: string, name: string, data: Uint8Array): Promise<boolean>
}

const desktop = () => (window as unknown as { sillon?: Partial<DesktopAudio> }).sillon as DesktopAudio | undefined

interface FileHandle {
  kind: 'file'
  name: string
  getFile(): Promise<File>
  createWritable(): Promise<{ write(d: BufferSource): Promise<void>; close(): Promise<void> }>
}
interface DirHandle {
  kind: 'directory'
  name: string
  values(): AsyncIterable<FileHandle | DirHandle>
  getFileHandle(name: string, o?: { create?: boolean }): Promise<FileHandle>
}
interface Pickers {
  showOpenFilePicker?(o: unknown): Promise<FileHandle[]>
  showDirectoryPicker?(o: unknown): Promise<DirHandle>
}
const pickers = () => window as unknown as Pickers

export const audioAccessSupported = () => !!desktop()?.pickAudio || !!pickers().showOpenFilePicker

async function browserItem(handle: FileHandle, dir: string, parent: DirHandle | null, id: string): Promise<AudioItem> {
  const save = async (h: FileHandle, bytes: Uint8Array) => {
    // le navigateur écrit à part puis remplace le fichier à la fermeture
    const w = await h.createWritable()
    await w.write(bytes as BufferSource)
    await w.close()
  }
  return {
    id,
    name: handle.name,
    dir,
    size: (await handle.getFile()).size,
    read: async () => new Uint8Array(await (await handle.getFile()).arrayBuffer()),
    write: (bytes) => save(handle, bytes),
    writeCover: parent
      ? async (name, bytes) => {
          try {
            await parent.getFileHandle(name)
            return false
          } catch {
            await save(await parent.getFileHandle(name, { create: true }), bytes)
            return true
          }
        }
      : undefined,
  }
}

async function walk(dir: DirHandle, path: string, out: AudioItem[]) {
  for await (const entry of dir.values()) {
    if (entry.kind === 'directory') {
      if (!entry.name.startsWith('.')) await walk(entry, `${path}/${entry.name}`, out)
    } else if (isAudio(entry.name)) {
      out.push(await browserItem(entry, path, dir, `${path}/${entry.name}`))
    }
  }
}

/** null = fenêtre annulée */
export async function pickAudio(kind: 'files' | 'folder'): Promise<AudioItem[] | null> {
  const b = desktop()
  if (b?.pickAudio) {
    const found = await b.pickAudio(kind)
    return (
      found?.map((f) => ({
        ...f,
        read: () => b.readAudio(f.id),
        write: (bytes) => b.writeAudio(f.id, bytes),
        writeCover: (name, bytes) => b.writeCover(f.id, name, bytes),
      })) ?? null
    )
  }
  try {
    if (kind === 'folder') {
      const root = await pickers().showDirectoryPicker!({ id: 'sillon-tags', mode: 'readwrite' })
      const out: AudioItem[] = []
      await walk(root, root.name, out)
      return out
    }
    const handles = await pickers().showOpenFilePicker!({
      multiple: true,
      types: [{ description: 'Audio', accept: { 'audio/*': AUDIO_EXTENSIONS.map((e) => `.${e}`) } }],
    })
    return Promise.all(handles.filter((h) => isAudio(h.name)).map((h, i) => browserItem(h, '', null, `${i}/${h.name}`)))
  } catch (e) {
    if (e instanceof DOMException && e.name === 'AbortError') return null
    throw e
  }
}

export interface Group {
  /** dossier de l'album ('' = fichiers choisis un à un) */
  dir: string
  items: AudioItem[]
}

/** Un groupe par dossier ; les sous-dossiers « CD1 », « Disque 2 »… rejoignent leur album. */
export function groupByFolder(items: AudioItem[]): Group[] {
  const groups = new Map<string, AudioItem[]>()
  for (const item of items) {
    const dir = item.dir.replace(/\/(cd|dis[ck]|disque)[ ._-]*\d+$/i, '')
    const list = groups.get(dir) ?? []
    list.push(item)
    groups.set(dir, list)
  }
  const compare = (a: string, b: string) => a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' })
  return [...groups]
    .map(([dir, list]) => ({
      dir,
      items: list.sort((a, b) => compare(`${a.dir}/${a.name}`, `${b.dir}/${b.name}`)),
    }))
    .sort((a, b) => compare(a.dir, b.dir))
}
