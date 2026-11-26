import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import vuetify from 'vite-plugin-vuetify'

export default defineConfig({
  plugins: [vue(), vuetify({ autoImport: true })],
  // The documentation pages import markdown from the repository's docs/ folder.
  server: { fs: { allow: ['..'] } },
})
