import 'vuetify/styles'
import { createVuetify, type ThemeDefinition } from 'vuetify'

export type ThemeName = 'light' | 'dark'

const light: ThemeDefinition = {
  dark: false,
  colors: {
    background: '#ffffff',
    surface: '#ffffff',
    primary: '#2563eb',
    'on-primary': '#ffffff',
    secondary: '#475569',
    'on-background': '#0f172a',
    'on-surface': '#0f172a',
    bg2: '#f4f7fb',
    border: '#dbe3ee',
    muted: '#475569',
    tint: '#eaf1ff',
  },
}
const dark: ThemeDefinition = {
  dark: true,
  colors: {
    background: '#0b1220',
    surface: '#131e35',
    primary: '#2563eb',
    'on-primary': '#ffffff',
    secondary: '#a5b2c6',
    'on-background': '#f8fafc',
    'on-surface': '#f8fafc',
    bg2: '#101a2e',
    border: '#243049',
    muted: '#a5b2c6',
    tint: '#14264d',
  },
}

export function readStoredTheme(): ThemeName {
  try {
    const t = localStorage.getItem('zeima-theme')
    if (t === 'light' || t === 'dark') return t
  } catch {}
  try {
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
  } catch {}
  return 'light'
}

export default createVuetify({
  theme: {
    defaultTheme: readStoredTheme(),
    themes: { light, dark },
  },
  defaults: {
    VBtn: { style: 'text-transform:none;letter-spacing:0' },
  },
})
