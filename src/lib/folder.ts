// Dossier de travail : on y écrit directement Artiste/Album/01 - Titre.mp3 (plus besoin de zip).
// - Appli de bureau (Electron) : fenêtre système + écriture par le processus principal.
// - Navigateur (Chrome/Edge) : File System Access API, dossier mémorisé dans IndexedDB.

/** Fonctions exposées par l'appli de bureau (electron/preload.cjs) */
interface DesktopBridge {
  pickFolder(): Promise<string | null>
  savedFolder(): Promise<string | null>
  writeFile(folder: string, relPath: string, data: Uint8Array): Promise<void>
  exists(folder: string, relPath: string): Promise<boolean>
  openFolder(folder: string, relPath?: string): Promise<void>
}

declare global {
  interface Window {
    sillon?: DesktopBridge
    showDirectoryPicker?: (opts?: { id?: string; mode?: 'read' | 'readwrite'; startIn?: string }) => Promise<FileSystemDirectoryHandle>
  }
}

type PermState = 'granted' | 'denied' | 'prompt'
interface PermHandle {
  queryPermission?(o: { mode: 'readwrite' }): Promise<PermState>
  requestPermission?(o: { mode: 'readwrite' }): Promise<PermState>
}

export interface Folder {
  /** chemin (bureau) ou nom du dossier (navigateur) */
  label: string
  write(relPath: string, data: Blob): Promise<void>
  exists(relPath: string): Promise<boolean>
  /** ouvre le dossier dans l'explorateur de fichiers (appli de bureau seulement) */
  open?: (relPath?: string) => Promise<void>
  /** à appeler sur un clic avant d'écrire (le navigateur redemande parfois l'autorisation) */
  ensureAccess(): Promise<boolean>
}

export const folderSupported = () => !!window.sillon || typeof window.showDirectoryPicker === 'function'

// ---------- appli de bureau ----------
function desktopFolder(path: string): Folder {
  const b = window.sillon!
  return {
    label: path,
    async write(rel, data) {
      await b.writeFile(path, rel, new Uint8Array(await data.arrayBuffer()))
    },
    exists: (rel) => b.exists(path, rel),
    open: (rel) => b.openFolder(path, rel),
    ensureAccess: async () => true,
  }
}

// ---------- navigateur ----------
const DB = 'sillon'
const STORE = 'kv'
function idb<T>(op: (s: IDBObjectStore) => IDBRequest): Promise<T | undefined> {
  return new Promise((resolve) => {
    try {
      const open = indexedDB.open(DB, 1)
      open.onupgradeneeded = () => open.result.createObjectStore(STORE)
      open.onerror = () => resolve(undefined)
      open.onsuccess = () => {
        const tx = open.result.transaction(STORE, 'readwrite')
        const req = op(tx.objectStore(STORE))
        req.onsuccess = () => resolve(req.result as T)
        req.onerror = () => resolve(undefined)
      }
    } catch {
      resolve(undefined)
    }
  })
}

async function dirFor(root: FileSystemDirectoryHandle, relPath: string, create: boolean) {
  const parts = relPath.split('/').filter(Boolean)
  const file = parts.pop()!
  let dir = root
  for (const p of parts) dir = await dir.getDirectoryHandle(p, { create })
  return { dir, file }
}

function browserFolder(handle: FileSystemDirectoryHandle): Folder {
  const h = handle as FileSystemDirectoryHandle & PermHandle
  return {
    label: handle.name,
    async write(rel, data) {
      const { dir, file } = await dirFor(handle, rel, true)
      const fh = await dir.getFileHandle(file, { create: true })
      const w = await fh.createWritable()
      await w.write(data)
      await w.close()
    },
    async exists(rel) {
      try {
        const { dir, file } = await dirFor(handle, rel, false)
        await dir.getFileHandle(file)
        return true
      } catch {
        return false
      }
    },
    async ensureAccess() {
      if (!h.queryPermission) return true
      if ((await h.queryPermission({ mode: 'readwrite' })) === 'granted') return true
      return (await h.requestPermission?.({ mode: 'readwrite' })) === 'granted'
    },
  }
}

/** Fait choisir un dossier à l'utilisateur (et le mémorise). */
export async function pickFolder(): Promise<Folder | null> {
  if (window.sillon) {
    const p = await window.sillon.pickFolder()
    return p ? desktopFolder(p) : null
  }
  if (window.showDirectoryPicker) {
    try {
      const handle = await window.showDirectoryPicker({ id: 'sillon-musique', mode: 'readwrite', startIn: 'music' })
      await idb((s) => s.put(handle, 'folder'))
      return browserFolder(handle)
    } catch {
      return null // fenêtre annulée
    }
  }
  return null
}

/** Dossier choisi lors d'une session précédente, s'il y en a un. */
export async function savedFolder(): Promise<Folder | null> {
  if (window.sillon) {
    const p = await window.sillon.savedFolder()
    return p ? desktopFolder(p) : null
  }
  if (window.showDirectoryPicker) {
    const handle = await idb<FileSystemDirectoryHandle>((s) => s.get('folder'))
    return handle ? browserFolder(handle) : null
  }
  return null
}
