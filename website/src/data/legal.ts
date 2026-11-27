export interface SummaryCard {
  /** SVG path data. */
  d: string
  title: string
  body: string
}
export interface PrivacySection {
  id: string
  title: string
  paras: string[]
}
export interface ImprintRow {
  k: string
  v: string
}

export const privacySummary: SummaryCard[] = [
  { d: 'M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z', title: 'No spying', body: 'No screenshots, no keystroke logging, no app or URL tracking. Idle detection only reads how many seconds since the last input.' },
  { d: 'M22 12H2M5.5 5.1 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.5-6.9A2 2 0 0 0 16.7 4H7.3a2 2 0 0 0-1.8 1.1zM6 16h.01M10 16h.01', title: 'Local first', body: 'Your entries live in a SQLite database on your own machine. The free app needs no account and no network.' },
  { d: 'M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7-10-7-10-7zM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z', title: 'Visibility is explicit', body: 'In an organization, what managers and admins can see is set by roles and policy, and documented in the app.' },
]

export const privacySections: PrivacySection[] = [
  { id: 'who', title: 'Who is responsible', paras: ['[COMPANY NAME], [ADDRESS], is responsible for the processing described here. Contact: [PRIVACY EMAIL].', '[DATA PROTECTION OFFICER, if you have one.]'] },
  { id: 'app', title: 'The app on your device', paras: ['Zeima stores your activities, projects, tags, entries and settings in a local SQLite database in the app data folder. You can see its location under Settings, About. Secrets such as sign-in tokens are kept in your operating system’s keychain, never in the database.', 'The app does not record screenshots, keystrokes, window titles or visited addresses. To pause tracking when you are away it reads only the time since your last input, and whether the screen is locked.'] },
  { id: 'sync', title: 'Sync and organizations', paras: ['Sync is optional and only starts when you sign in to a server. Then your changes are copied to that server so your devices stay in step. In an organization, the server is run by [ZEIMA CLOUD or YOUR EMPLOYER if self-hosted].', 'Managers can see project-level detail of the time of their group members: projects, tags, cost centers, notes and individual entries, not only totals. Organizations that need less can switch the policy to totals only or hide notes. Showing your current project to colleagues is opt-in per person. Edits to other people’s entries and balances are written to an audit log.', 'When a member leaves or is removed, they lose access and the organization’s data is removed from their devices. The server keeps the organization’s records, including their time entries and pauses, for auditing, also after their account is deleted. Their name and email remain in the server’s copy of the user list. The organization running the server decides how long records are kept, as its legal obligations require.'] },
  { id: 'web', title: 'This website', paras: ['[DESCRIBE what the site logs, any analytics or cookies, and the legal basis. If there are none, say so.]', 'Contact and sales forms: we use the details you send only to reply. [RETENTION PERIOD].'] },
  { id: 'processors', title: 'Who else handles data', paras: ['[LIST hosting, email and payment providers, where they are located and what they receive. Payments are handled by a merchant of record, which does not receive your time entries.]'] },
  { id: 'rights', title: 'Your rights', paras: ['You can ask us to access, correct, export or delete your data, to restrict or object to processing, and to complain to your data protection authority. Write to [PRIVACY EMAIL].', 'Time records you made in an organization are kept for auditing after you are removed from it, also after your account is deleted, and your name and email remain in the server’s copy of the user list. The organization running the server decides how long records are kept, as its legal obligations require.', 'Data in the free local app is already in your hands: copy or delete the database file at any time.'] },
]

export const imprintRows: ImprintRow[] = [
  { k: 'Provider', v: '[COMPANY NAME AND LEGAL FORM]' },
  { k: 'Address', v: '[STREET AND NUMBER]\n[POSTCODE AND CITY]\n[COUNTRY]' },
  { k: 'Represented by', v: '[MANAGING DIRECTOR OR OWNER]' },
  { k: 'Contact', v: '[EMAIL]\n[PHONE]' },
  { k: 'Commercial register', v: '[REGISTER COURT AND NUMBER]' },
  { k: 'VAT ID', v: '[VAT ID]' },
  { k: 'Responsible for content', v: '[NAME AND ADDRESS]' },
  { k: 'Dispute resolution', v: '[STATEMENT ON CONSUMER ARBITRATION, if required for your country]' },
]
