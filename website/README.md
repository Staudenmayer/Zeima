# Zeima website

Marketing site for Zeima. TypeScript (strict), Vue 3, Vuetify 3, Vite, vue-router (history mode).

```
npm install
npm run dev       # dev server
npm run typecheck # vue-tsc over src/ (tsconfig.json) and vite.config.ts (tsconfig.node.json)
npm run build     # typecheck, then production build into dist/
npm run preview   # serve dist/
```

Routes: `/`, `/talk`, `/contact`, `/docs`, `/self-hosting`, `/changelog`, `/privacy`, `/imprint`, and a 404.
Serve `dist/` with an SPA fallback to `index.html` so deep links work.
Placeholders such as `[COMPANY NAME]` are intentional and must be filled in before launch.
