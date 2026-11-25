// Seed data for the website's dashboard preview. Website-only demo data, held in memory.
// All durations are whole minutes, so every sum on the dashboard adds up exactly.
// The demo "today" is fixed at Thursday, 12 November 2026.
export interface TimeEntry {
  /** ISO date. */
  day: string
  projId: string | null
  actId: string
  tagIds: string[]
  /** Whole minutes. */
  min: number
}
export interface BudgetSeed {
  projId: string
  totalMin: number
  priorMin: number
  /** Share of the budget from which the bar turns amber. */
  warnPct: number
}
export interface CostCenter {
  code: string
  name: string
  /** null stands for entries without a project. */
  projIds: (string | null)[]
}
export interface AppNavItem {
  title: string
  /** SVG path data. */
  d: string
}
// The five entries of the sidebar; icon paths in the Lucide style.
const navRows: [title: string, d: string][] = [
  ['Dashboard', 'M3 3h7v9H3zM14 3h7v5h-7zM14 12h7v9h-7zM3 16h7v5H3z'],
  ['Timesheet', 'M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M12 6v6l4 2'],
  ['Catalog', 'M8.3 10a.7.7 0 0 1-.6-1.1l3.7-6a.7.7 0 0 1 1.2 0l3.7 6a.7.7 0 0 1-.6 1.1zM3 15a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1zM14 17.5a3.5 3.5 0 1 0 7 0a3.5 3.5 0 1 0-7 0'],
  ['Reports', 'M3 3v16a2 2 0 0 0 2 2h16M18 17V9M13 17V5M8 17v-3'],
  ['Absences', 'M13 8c0-2.76-2.46-5-5.5-5S2 5.24 2 8h2l1-1 1 1h4M13 7.14A5.82 5.82 0 0 1 16.5 6c3.04 0 5.5 2.24 5.5 5h-3l-1-1-1 1h-3M5.89 9.71c-2.15 2.15-2.3 5.47-.35 7.43l4.24-4.25.7-.7.71-.71 2.12-2.12c-1.95-1.96-5.27-1.8-7.42.35M11 22l2-14 4 14'],
]
export const appNav: AppNavItem[] = navRows.map(([title, d]) => ({ title, d }))

export const TODAY = '2026-11-12'
export const DAY_TARGET = 8 * 60
export const OPENING_BALANCE = 259 // flexitime carried from 1 Jan to 31 Oct 2026

// [project id, activity id, minutes, tag id]; the running timer is today's fifth entry.
const days: Record<string, [projId: string, actId: string, min: number, tagId?: string][]> = {
  '2026-11-02': [['atlas', 'dev', 180], ['portal', 'dev', 150, 't1'], ['tools', 'review', 100, 't2'], ['admin', 'meet', 60]],
  '2026-11-03': [['atlas', 'dev', 200], ['portal', 'dev', 120, 't1'], ['admin', 'meet', 45], ['atlas', 'review', 100, 't3']],
  '2026-11-04': [['atlas', 'dev', 190], ['portal', 'dev', 150, 't1'], ['tools', 'dev', 120], ['res', 'research', 50]],
  '2026-11-05': [['atlas', 'dev', 210], ['portal', 'review', 130, 't1'], ['admin', 'plan', 60], ['tools', 'dev', 85]],
  '2026-11-06': [['atlas', 'dev', 180], ['portal', 'dev', 110, 't1'], ['tools', 'dev', 90], ['res', 'research', 60]],
  '2026-11-09': [['atlas', 'dev', 120], ['atlas', 'review', 90, 't3'], ['portal', 'dev', 120, 't1'], ['tools', 'dev', 70], ['admin', 'meet', 45], ['atlas', 'plan', 29]],
  '2026-11-10': [['atlas', 'dev', 130], ['atlas', 'dev', 80], ['portal', 'dev', 144, 't1'], ['tools', 'review', 90, 't2'], ['admin', 'meet', 30], ['res', 'research', 30]],
  '2026-11-11': [['atlas', 'dev', 123], ['atlas', 'review', 110, 't3'], ['portal', 'dev', 147, 't1'], ['tools', 'dev', 60], ['admin', 'meet', 30], ['res', 'research', 16]],
  [TODAY]: [['atlas', 'dev', 120], ['admin', 'meet', 30], ['tools', 'review', 60, 't2'], ['atlas', 'dev', 58]],
}
export const seedEntries = (): TimeEntry[] => Object.entries(days).flatMap(([day, list]) => list.map(([projId, actId, min, tagId]) => ({ day, projId, actId, tagIds: tagId ? [tagId] : [], min })))

// priorMin: time booked on the project before November.
export const appBudgetSeed: BudgetSeed[] = [
  { projId: 'portal', totalMin: 60 * 60, priorMin: 2275, warnPct: 80 },
  { projId: 'atlas', totalMin: 160 * 60, priorMin: 4830, warnPct: 80 },
  { projId: 'tools', totalMin: 80 * 60, priorMin: 60, warnPct: 80 },
]

export const appCostCenters: CostCenter[] = [
  { code: 'CC-1040', name: 'Product development', projIds: ['atlas', 'portal'] },
  { code: 'CC-2010', name: 'Operations', projIds: ['admin'] },
  { code: 'CC-3000', name: 'Internal', projIds: ['tools', 'res'] },
]
