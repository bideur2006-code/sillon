// Dans l'appli, TagLib est intégré au code : une page ouverte en fichier local (Electron) ne
// peut pas télécharger de fichier .wasm.
import dataUrl from '../../../node_modules/taglib-wasm/dist/taglib-web.wasm?url&inline'
import { setWasmSource } from './engine'

setWasmSource(async () => {
  const binary = atob(dataUrl.slice(dataUrl.indexOf(',') + 1))
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return bytes
})
