export interface Doc {
  title: string
  body: string
  /** Internal route. */
  to: string
}
export interface DocGroup {
  id: string
  title: string
}
export interface DocSection extends DocGroup {
  intro: string
  docs: Doc[]
}
export interface DocShortcut {
  label: string
  note: string
  keys: string
}

export const docSections: DocSection[] = [
  { id: 'use', title: 'Use the app', intro: 'Day-to-day tracking and the rules behind your work time.', docs: [
    { title: 'Country profiles', body: 'Legal limits, breaks, vacation and public holidays per country and region. Best-effort defaults, not legal advice.', to: '/docs/country-profiles' },
    { title: 'Work time and flexitime', body: 'How schedules, auto-pause, absences and your balance are calculated.', to: '/docs/work-time' },
    { title: 'Reports and exports', body: 'Dashboard, cost centers and CSV, XLSX and PDF export.', to: '/docs/reports' },
  ] },
  { id: 'server', title: 'Run a server', intro: 'For teams: sync, organizations, presence and approvals. Cloud by default, self-hosted when you need it.', docs: [
    { title: 'Self-hosting guide', body: 'Choose Docker Compose, Kubernetes or an air-gapped install, and get to the first sign-in.', to: '/self-hosting' },
    { title: 'Running a Zeima server', body: 'The admin guide: registration, first day, settings, people, database logins and backups.', to: '/docs/admin-guide' },
    { title: 'Kubernetes with Helm', body: 'Install the chart, run more than one API replica, use your own database.', to: '/docs/helm' },
    { title: 'Installing without internet', body: 'Build a bundle on a connected machine, install it in a closed network.', to: '/docs/airgap' },
    { title: 'Upgrading', body: 'Back up, update, apply the realm, check, and roll back.', to: '/docs/upgrading' },
    { title: 'Keycloak: realm and sign-in', body: 'Single sign-on per organization, SCIM provisioning, LDAP and Active Directory.', to: '/docs/keycloak' },
  ] },
  { id: 'extend', title: 'Extend Zeima', intro: 'Addons are sandboxed WASM modules that declare the permissions they need.', docs: [
    { title: 'Writing addons', body: 'Quick start with an export format, then the manifest, hooks, host API, settings and limits.', to: '/docs/addons' },
  ] },
  { id: 'inside', title: 'Under the hood', intro: 'For the curious and for your security review.', docs: [
    { title: 'Product and technical spec', body: 'Goals, editions, architecture, data model, sync, permissions and privacy.', to: '/docs/spec' },
    { title: 'Architecture decisions', body: 'Why SQLite owned by Rust, Fastify with OpenAPI, Keycloak, and WASM addons.', to: '/docs/architecture-decisions' },
  ] },
]

export const docGroups: DocGroup[] = [{ id: 'start', title: 'Start here' }].concat(docSections.map((s) => ({ id: s.id, title: s.title })))

export const docShortcuts: DocShortcut[] = [
  { label: 'Show or hide the window', note: '', keys: 'Ctrl+Shift+T' },
  { label: 'Quick switch', note: 'Activity, @project, #tag', keys: 'Ctrl+Shift+Space' },
  { label: 'Pause or resume', note: '', keys: 'Ctrl+Shift+P' },
]
