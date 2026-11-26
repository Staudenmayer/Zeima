/// <reference types="vite/client" />
import 'vue-router'

declare module 'vue-router' {
  interface RouteMeta {
    /** Page title, shown as "<title> | Zeima". */
    title?: string
  }
}
