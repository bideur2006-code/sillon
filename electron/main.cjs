// Fenêtre de bureau : charge la version compilée de la page (dist/index.html).
const { app, BrowserWindow, shell, Menu, dialog, ipcMain } = require('electron')
const path = require('node:path')
const fs = require('node:fs/promises')

// ---------- dossier de travail (mémorisé entre deux lancements) ----------
const settingsFile = () => path.join(app.getPath('userData'), 'reglages.json')
async function readSettings() {
  try {
    return JSON.parse(await fs.readFile(settingsFile(), 'utf8'))
  } catch {
    return {}
  }
}
async function writeSettings(s) {
  await fs.mkdir(path.dirname(settingsFile()), { recursive: true })
  await fs.writeFile(settingsFile(), JSON.stringify(s, null, 2))
}

/** Chemin à l'intérieur du dossier choisi, jamais en dehors (pas de « ../ »). */
function inside(folder, relPath) {
  const root = path.resolve(folder)
  const full = path.resolve(root, ...String(relPath).split('/'))
  if (full !== root && !full.startsWith(root + path.sep)) throw new Error('chemin hors du dossier')
  return full
}

ipcMain.handle('sillon:pick-folder', async (e) => {
  const win = BrowserWindow.fromWebContents(e.sender)
  const current = (await readSettings()).folder
  const r = await dialog.showOpenDialog(win, {
    title: 'Dossier de musique',
    defaultPath: current || app.getPath('music'),
    properties: ['openDirectory', 'createDirectory'],
  })
  if (r.canceled || !r.filePaths[0]) return null
  await writeSettings({ ...(await readSettings()), folder: r.filePaths[0] })
  return r.filePaths[0]
})
ipcMain.handle('sillon:saved-folder', async () => {
  const f = (await readSettings()).folder
  if (!f) return null
  try {
    return (await fs.stat(f)).isDirectory() ? f : null
  } catch {
    return null
  }
})
ipcMain.handle('sillon:write-file', async (_e, folder, relPath, data) => {
  const full = inside(folder, relPath)
  await fs.mkdir(path.dirname(full), { recursive: true })
  await fs.writeFile(full, Buffer.from(data))
})
ipcMain.handle('sillon:exists', async (_e, folder, relPath) => {
  try {
    await fs.access(inside(folder, relPath))
    return true
  } catch {
    return false
  }
})
ipcMain.handle('sillon:open-folder', async (_e, folder, relPath) => {
  const target = relPath ? inside(folder, relPath) : folder
  await shell.openPath(target)
})

// ---------- mode Tags : réécriture des fichiers choisis ----------
const AUDIO_EXTENSIONS = ['mp3', 'flac', 'm4a', 'm4b', 'ogg', 'oga', 'opus', 'wav']
const MAX_FILES = 5000
/** identifiant → chemin : la page ne peut lire et réécrire que les fichiers choisis dans la fenêtre */
const audioFiles = new Map()
let nextId = 0

const isAudio = (name) => !name.startsWith('.') && AUDIO_EXTENSIONS.includes(path.extname(name).slice(1).toLowerCase())

async function register(full, dir) {
  const id = String(++nextId)
  audioFiles.set(id, full)
  return { id, name: path.basename(full), dir, size: (await fs.stat(full)).size }
}

/** « Artiste/Album » : le dossier parent aide à deviner la recherche. */
const shownName = (folder) => [path.basename(path.dirname(folder)), path.basename(folder)].filter(Boolean).join('/')

/** Parcourt le dossier et ses sous-dossiers (les raccourcis symboliques sont ignorés). */
async function scan(folder, shown, out) {
  for (const e of await fs.readdir(folder, { withFileTypes: true })) {
    if (out.length >= MAX_FILES) return
    const full = path.join(folder, e.name)
    if (e.isDirectory() && !e.name.startsWith('.')) {
      await scan(full, `${shown}/${e.name}`, out).catch(() => {})
    } else if (e.isFile() && isAudio(e.name)) {
      out.push(await register(full, shown))
    }
  }
}

function audioPath(id) {
  const full = audioFiles.get(String(id))
  if (!full) throw new Error('fichier non autorisé')
  return full
}

ipcMain.handle('sillon:pick-audio', async (e, kind) => {
  const win = BrowserWindow.fromWebContents(e.sender)
  const settings = await readSettings()
  const folder = kind === 'folder'
  const r = await dialog.showOpenDialog(win, {
    title: folder ? 'Dossier à taguer' : 'Fichiers à taguer',
    defaultPath: settings.tagsFolder || settings.folder || app.getPath('music'),
    properties: folder ? ['openDirectory'] : ['openFile', 'multiSelections'],
    filters: folder ? undefined : [{ name: 'Audio', extensions: AUDIO_EXTENSIONS }],
  })
  if (r.canceled || !r.filePaths[0]) return null
  await writeSettings({ ...settings, tagsFolder: folder ? r.filePaths[0] : path.dirname(r.filePaths[0]) })
  audioFiles.clear()
  const out = []
  if (folder) {
    await scan(r.filePaths[0], shownName(r.filePaths[0]), out)
  } else {
    for (const full of r.filePaths.filter((f) => isAudio(path.basename(f)))) {
      out.push(await register(full, shownName(path.dirname(full))))
    }
  }
  return out
})
ipcMain.handle('sillon:read-audio', async (_e, id) => fs.readFile(audioPath(id)))
ipcMain.handle('sillon:write-audio', async (_e, id, data) => {
  const full = audioPath(id)
  const { mode } = await fs.stat(full)
  // écriture dans un fichier à côté puis remplacement d'un coup : jamais de fichier à moitié écrit
  const temp = path.join(path.dirname(full), `.sillon-${process.pid}-${id}.tmp`)
  try {
    await fs.writeFile(temp, Buffer.from(data), { flag: 'wx' })
    await fs.chmod(temp, mode).catch(() => {})
    await fs.rename(temp, full)
  } catch (err) {
    await fs.rm(temp, { force: true })
    throw err
  }
})
ipcMain.handle('sillon:write-cover', async (_e, id, name, data) => {
  if (name !== 'cover.jpg' && name !== 'cover.png') throw new Error('nom non autorisé')
  try {
    await fs.writeFile(path.join(path.dirname(audioPath(id)), name), Buffer.from(data), { flag: 'wx' })
    return true
  } catch (err) {
    if (err.code === 'EEXIST') return false
    throw err
  }
})

function createWindow() {
  const win = new BrowserWindow({
    width: 1100,
    height: 860,
    minWidth: 420,
    minHeight: 500,
    title: 'Sillon',
    icon: path.join(__dirname, '..', 'build', 'icon.png'),
    backgroundColor: '#121110',
    autoHideMenuBar: true,
    webPreferences: {
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      preload: path.join(__dirname, 'preload.cjs'),
    },
  })
  // Les liens « ↗ » (Discogs, Apple Music…) s'ouvrent dans le navigateur habituel
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https?:\/\//.test(url)) shell.openExternal(url)
    return { action: 'deny' }
  })
  win.webContents.on('will-navigate', (e, url) => {
    if (!url.startsWith('file://')) {
      e.preventDefault()
      shell.openExternal(url)
    }
  })
  win.loadFile(path.join(__dirname, '..', 'dist', 'index.html'))
}

Menu.setApplicationMenu(null)
app.whenReady().then(createWindow)
app.on('window-all-closed', () => app.quit())
