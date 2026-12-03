import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import ViteFonts from 'unplugin-fonts/vite';
import VueRouter from 'vue-router/vite';
import tailwindcss from '@tailwindcss/vite'
import process from "node:process";
import path from "node:path";
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [
    VueRouter({}),
    vue(),
    tailwindcss(),
    ViteFonts({
      fontsource: {
        families: [
          {
            name: 'Roboto',
            weights: [100, 300, 400, 500, 700, 900],
            styles: ['normal', 'italic'],
          },
        ],
      },
    }),
  ],
  // Pre-bundle deps that are otherwise discovered late, which makes Vite
  // reload the page during the first `tauri dev` start.
  optimizeDeps: {
    include: ['@unovis/vue', '@unovis/ts', 'vue-router/experimental'],
  },
  // The app's unit tests; server/ and packages/ run their own.
  test: {
    include: ['src/**/*.test.ts'],
  },
  resolve: {
    alias: {
      '@': path.resolve(import.meta.dirname, './src')
    }
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`, plus the Rust build
      //    output (the Cargo workspace puts `target/` at the repo root) and
      //    other folders the frontend never imports. Watching `target/`
      //    exhausts the inotify limit (ENOSPC) during `cargo build`.
      //    `packages/` stays watched: the app uses @zeima/api-contract.
      ignored: [
        "**/src-tauri/**",
        "**/target/**",
        "**/crates/**",
        "**/server/**",
        "**/addons/**",
        "**/website/**",
        "**/deploy/**",
        "**/vendor/**",
        "**/dist/**",
      ],
    },
  },
}));
