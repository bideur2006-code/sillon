// Passerelle entre la page et l'ordinateur : le choix d'un dossier de musique et l'écriture dedans,
// et la réécriture des fichiers audio choisis pour le mode Tags.
const { contextBridge, ipcRenderer } = require('electron')

contextBridge.exposeInMainWorld('sillon', {
  pickFolder: () => ipcRenderer.invoke('sillon:pick-folder'),
  savedFolder: () => ipcRenderer.invoke('sillon:saved-folder'),
  writeFile: (folder, relPath, data) => ipcRenderer.invoke('sillon:write-file', folder, relPath, data),
  exists: (folder, relPath) => ipcRenderer.invoke('sillon:exists', folder, relPath),
  openFolder: (folder, relPath) => ipcRenderer.invoke('sillon:open-folder', folder, relPath),
  // mode Tags
  pickAudio: (kind) => ipcRenderer.invoke('sillon:pick-audio', kind),
  readAudio: (id) => ipcRenderer.invoke('sillon:read-audio', id),
  writeAudio: (id, data) => ipcRenderer.invoke('sillon:write-audio', id, data),
  writeCover: (id, name, data) => ipcRenderer.invoke('sillon:write-cover', id, name, data),
})
