import { svelte } from '@sveltejs/vite-plugin-svelte'
import { defineConfig } from 'vite'

// https://vite.dev/config/
export default defineConfig({
  // chemins relatifs : la page doit aussi marcher ouverte en fichier local (application de bureau)
  base: './',
  plugins: [svelte()],
})
