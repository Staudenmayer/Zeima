export interface TitledText {
  title: string
  body: string
}
export interface IconText extends TitledText {
  /** SVG path data. */
  d: string
}
export interface Shortcut {
  label: string
  keys: string
}
export interface WeekDay {
  day: string
  v: string
  h: string
  bg: string
}
export interface Report {
  ext: string
  name: string
  note: string
}
export interface Teammate {
  initial: string
  name: string
  doing: string
  where: string
  chipBg: string
  chipFg: string
}
export interface Plan {
  name: string
  tag: string
  for: string
  price: string
  unit?: string
  cta: string
  to?: string
  href?: string
  items: string[]
}
export interface Question {
  q: string
  a: string
}
export type OsId = 'windows' | 'macos' | 'linux'
export interface Os {
  id: OsId
  label: string
}

export const version = '1.0.0-alpha.6'

export const promises: IconText[] = [
  { d: 'M22 12H2M5.5 5.1 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.5-6.9A2 2 0 0 0 16.7 4H7.3a2 2 0 0 0-1.8 1.1zM6 16h.01M10 16h.01', title: 'Local first', body: 'Your data stays in SQLite on your machine.' },
  { d: 'M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z', title: 'Never surveillance', body: 'No screenshots. No keystrokes. Ever.' },
  { d: 'M12 6v6l4 2M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0z', title: 'Free never expires', body: 'A lapsed plan drops to Free and keeps your data.' },
  { d: 'M3 5h18M3 12h18M3 19h18', title: 'English and Deutsch', body: 'Work-time rules for your country profile.' },
]

export const shortcuts: Shortcut[] = [
  { label: 'Quick switch', keys: 'Ctrl+Shift+Space' },
  { label: 'Show or hide the window', keys: 'Ctrl+Shift+T' },
  { label: 'Pause or resume', keys: 'Ctrl+Shift+P' },
]

const weekRows = [
  { day: 'Mon', v: '8:02', h: '100%', c: 0 },
  { day: 'Tue', v: '8:31', h: '100%', c: 0 },
  { day: 'Wed', v: '7:20', h: '86%', c: 1 },
  { day: 'Thu', v: '8:24', h: '100%', c: 0 },
  { day: 'Fri', v: '6:42', h: '78%', c: 2 },
]
export const week: WeekDay[] = weekRows.map((d) => ({ day: d.day, v: d.v, h: d.h, bg: d.c === 2 ? '#93c5fd' : 'var(--blue)' }))

export const weekChips = ['Over 10 h daily max', 'Auto-pause', 'Vacation', 'Public holidays']

export const reports: Report[] = [
  { ext: 'CSV', name: 'Entries per project', note: 'For spreadsheets' },
  { ext: 'XLSX', name: 'Monthly timesheet', note: 'For finance' },
  { ext: 'PDF', name: 'Billable hours', note: 'For clients' },
]

export const features: IconText[] = [
  { d: 'M10 2h4M12 14l3-3M12 22a8 8 0 1 0 0-16 8 8 0 0 0 0 16z', title: 'Lives in the tray', body: 'Start, stop and switch from the tray icon or a global shortcut. The window stays out of your way.' },
  { d: 'M8 2v4M16 2v4M3 10h18M5 4h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z', title: 'Calendar import', body: 'Read your personal calendar through ICS and turn meetings into entries in one click.' },
  { d: 'M21 8 12 3 3 8v8l9 5 9-5zM3.3 7.5 12 12.5l8.7-5M12 22V12.5', title: 'Sandboxed addons', body: 'Extend tracking, reports and exports with WASM addons that only get the permissions they declare.' },
  { d: 'M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8M21 3v5h-5M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16M8 16H3v5', title: 'Backup and sync', body: 'Encrypted backup and multi-device sync with Pro, for when one laptop is not enough.' },
]

export const people: Teammate[] = [
  { initial: 'A', name: 'Ada', doing: 'Development · Customer Portal', where: 'Office', chipBg: 'var(--tint)', chipFg: 'var(--blue)' },
  { initial: 'L', name: 'Linus', doing: 'Support · Inbox', where: 'Home office', chipBg: 'var(--bg2)', chipFg: 'var(--fg)' },
  { initial: 'G', name: 'Grace', doing: 'Meetings · Sprint planning', where: 'Office', chipBg: 'var(--tint)', chipFg: 'var(--blue)' },
  { initial: 'K', name: 'Katherine', doing: 'Vacation until Friday', where: 'Away', chipBg: 'var(--bg2)', chipFg: 'var(--warn)' },
]

export const orgFeatures: TitledText[] = [
  { title: 'Organizations and roles', body: 'Users, groups and permissions, with shared projects, cost centers and tags.' },
  { title: 'Presence and location', body: 'See who is online and who works from the office or from home.' },
  { title: 'Absence approvals', body: 'Requests, approvals and balances in one table your HR team already understands.' },
  { title: 'Meetings that sync', body: 'Schedule with attendees and keep everyone’s timesheets in step.' },
  { title: 'Single sign-on', body: 'Entra ID, Google Workspace, SAML and LDAP through Keycloak, as an Enterprise add-on.' },
  { title: 'Exports for payroll', body: 'Clean data for payroll and accounting systems. System-specific exports ship as addons.' },
]

export const plans: Plan[] = [
  { name: 'Free', tag: 'Local', for: 'For one person on one machine.', price: '€0', unit: 'forever', cta: 'Download', to: '/#download',
    items: ['Timer, projects, tags and manual entries', 'Work hours, auto-pause, absences and holidays', 'Dashboard, reports and CSV, XLSX, PDF export', 'Cost centers and personal calendar import', 'Local addons'] },
  { name: 'Pro', tag: 'Personal sync', for: 'For one person on several devices.', price: '€20', unit: 'per month', cta: 'Get Pro', href: '#',
    items: ['Everything in Free', 'Encrypted backup', 'Multi-device sync', 'Hosted for you'] },
  { name: 'Team', tag: 'Organizations', for: 'For companies that need to see the whole picture.', price: 'Individual', cta: 'Talk to us', to: '/talk',
    items: ['Everything in Pro', 'Organization, users, groups and roles', 'Shared projects, cost centers and tags', 'Presence, work location and approvals', 'Cloud or self-hosted, SSO as an add-on'] },
]

export const faq: Question[] = [
  { q: 'Do I need an account?', a: 'No. The Free edition runs fully offline for one person. You only sign in when you add sync or join an organization.' },
  { q: 'Where is my data stored?', a: 'In a SQLite database in the app data folder on your machine. You can see the exact path under Settings, About.' },
  { q: 'What happens if I stop paying?', a: 'Your account drops back to Free. Local data stays readable and editable. Only sync and organization features stop.' },
  { q: 'Does Zeima monitor what I do?', a: 'No. It records the activities you choose to start, and nothing else. Screenshots and keystroke logging are explicitly out of scope.' },
  { q: 'Can our company host it?', a: 'Yes. The Team edition runs in our cloud or on your servers, with an offline license file for air-gapped setups.' },
]

export const osList: Os[] = [
  { id: 'windows', label: 'Windows' },
  { id: 'macos', label: 'macOS' },
  { id: 'linux', label: 'Linux' },
]
