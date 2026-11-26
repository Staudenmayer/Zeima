// Every figure on the dashboard preview, derived from the shared timer's entries.
import { computed, type ComputedRef } from 'vue'
import { useTimer, type Timer } from './useTimer'
import { TODAY, DAY_TARGET, OPENING_BALANCE, appBudgetSeed, appCostCenters, type TimeEntry } from '../data/app'

export interface Stat {
  label: string
  value: string
  note: string
  warn?: boolean
}
/** One part of a total: a donut slice or a bar row. */
export interface Slice {
  /** null: no activity, project or tag. */
  id: string | null
  name: string
  color: string
  min: number
  /** Whole percent of the card's total. */
  share: number
}
export interface Breakdown {
  title: string
  total: number
  slices: Slice[]
}
export interface ChartDay {
  iso: string
  label: string
  min: number
  target: number
  /** Bar heights in percent of the chart. */
  h: number
  t: number
}
export interface BudgetRow {
  id: string
  name: string
  color: string
  used: number
  total: number
  pct: number
  tone: 'ok' | 'warn' | 'over'
}
export interface CostCenterRow {
  key: string
  label: string
  min: number
  share: number
}
export interface Dashboard extends Timer {
  stats: ComputedRef<Stat[]>
  breakdowns: ComputedRef<Breakdown[]>
  chart: ComputedRef<{ days: ChartDay[]; hours: number }>
  projects: ComputedRef<(Slice & { bar: number })[]>
  budgets: ComputedRef<BudgetRow[]>
  costCenters: ComputedRef<CostCenterRow[]>
  startProject: (id: string) => void
}

export const fmtHM = (min: number) => `${Math.floor(min / 60)}:${String(min % 60).padStart(2, '0')}`

const date = (iso: string) => new Date(`${iso}T00:00:00Z`)
const format = (options: Intl.DateTimeFormatOptions) => (iso: string) => new Intl.DateTimeFormat('en-US', { ...options, timeZone: 'UTC' }).format(date(iso))
const shortDate = format({ month: 'short', day: 'numeric' })
const weekday = format({ weekday: 'short' })
const isWorkday = (iso: string) => ![0, 6].includes(date(iso).getUTCDay())
// Weeks start on Sunday, like the en-US app.
const thisWeek = Array.from({ length: 7 }, (_, i) => {
  const d = date(TODAY)
  d.setUTCDate(d.getUTCDate() - d.getUTCDay() + i)
  return d.toISOString().slice(0, 10)
})
const sum = (list: { min: number }[]) => list.reduce((a, e) => a + e.min, 0)
const share = (min: number, total: number) => Math.round((min / Math.max(1, total)) * 100)
const NONE = 'var(--muted-foreground)'

export function useDashboard(): Dashboard {
  const timer = useTimer()
  const { state, seconds, entry } = timer

  const currentMin = computed(() => Math.floor(seconds.value / 60))
  // Finished entries plus the running or paused one.
  const entries = computed<TimeEntry[]>(() => {
    const e = entry.value
    if (!e) return state.entries
    return state.entries.concat({ day: TODAY, projId: e.proj ? e.proj.id : null, actId: e.act.id, tagIds: e.tags.map((t) => t.id), min: currentMin.value })
  })
  const week = computed(() => entries.value.filter((e) => thisWeek.includes(e.day)))
  const month = computed(() => entries.value.filter((e) => e.day.startsWith(TODAY.slice(0, 7))))
  const project = (id: string) => state.projects.find((p) => p.id === id)

  const stats = computed<Stat[]>(() => {
    const today = entries.value.filter((e) => e.day === TODAY)
    const target = new Set(entries.value.map((e) => e.day)).size * DAY_TARGET
    const balance = OPENING_BALANCE + sum(entries.value) - target
    const count = today.length === 0 ? 'no entries' : today.length === 1 ? '1 entry' : `${today.length} entries`
    return [
      { label: `Today · ${shortDate(TODAY)}`, value: `${fmtHM(sum(today))} h`, note: `of ${fmtHM(DAY_TARGET)} h · ${count}` },
      { label: 'Flexitime balance', value: `${balance < 0 ? '−' : '+'}${fmtHM(Math.abs(balance))} h`, note: 'since January 1, 2026', warn: balance < 0 },
      { label: 'This week', value: `${fmtHM(sum(week.value))} h`, note: `${shortDate(thisWeek[0])} – ${shortDate(thisWeek[6])}` },
    ]
  })

  // Groups entries by the keys of each entry, largest first.
  function group(list: TimeEntry[], keys: (e: TimeEntry) => (string | null)[], look: (id: string | null) => { name: string; color: string }): Slice[] {
    const totals = new Map<string | null, number>()
    for (const e of list) {
      if (e.min <= 0) continue
      for (const k of keys(e)) totals.set(k, (totals.get(k) ?? 0) + e.min)
    }
    const all = [...totals.values()].reduce((a, b) => a + b, 0)
    return [...totals].map(([id, min]) => ({ id, ...look(id), min, share: share(min, all) })).sort((a, b) => b.min - a.min)
  }
  const named = (list: { id: string; name: string; color: string }[], none: string, prefix = '') => (id: string | null) => {
    const hit = list.find((x) => x.id === id)
    return hit ? { name: prefix + hit.name, color: hit.color } : { name: none, color: NONE }
  }

  const byProject = computed(() => group(week.value, (e) => [e.projId], named(state.projects, 'No project')))
  // As in the app, an entry with several tags counts in full for each of them.
  const breakdowns = computed<Breakdown[]>(() => [
    { title: 'Activities', slices: group(week.value, (e) => [e.actId], named(state.acts, 'No activity')) },
    { title: 'Projects', slices: byProject.value },
    { title: 'Tags', slices: group(week.value, (e) => (e.tagIds.length ? e.tagIds : [null]), named(state.tags, 'Untagged', '#')) },
  ].map((b) => ({ ...b, total: sum(b.slices) })))

  const projects = computed(() => {
    const max = Math.max(1, ...byProject.value.map((r) => r.min))
    return byProject.value.map((r) => ({ ...r, bar: (r.min / max) * 100 }))
  })

  const chart = computed(() => {
    const list = thisWeek.map((iso) => ({ iso, label: weekday(iso), min: sum(entries.value.filter((e) => e.day === iso)), target: isWorkday(iso) ? DAY_TARGET : 0 }))
    // One gridline per hour, up to the tallest bar.
    const hours = Math.max(1, ...list.map((d) => Math.ceil(Math.max(d.min, d.target) / 60)))
    return { hours, days: list.map((d) => ({ ...d, h: (d.min / (hours * 60)) * 100, t: (d.target / (hours * 60)) * 100 })) }
  })

  const budgets = computed<BudgetRow[]>(() => appBudgetSeed.map((b): BudgetRow => {
    const p = project(b.projId)! // every budget seed names a seeded project
    const used = b.priorMin + sum(entries.value.filter((e) => e.projId === b.projId))
    const pct = (used / b.totalMin) * 100
    return { id: p.id, name: p.name, color: p.color, used, total: b.totalMin, pct, tone: pct >= 100 ? 'over' : pct >= b.warnPct ? 'warn' : 'ok' }
  }).sort((a, b) => b.pct - a.pct))

  const costCenters = computed<CostCenterRow[]>(() => {
    const centerOf = (e: TimeEntry) => appCostCenters.find((c) => c.projIds.includes(e.projId))?.code ?? null
    return group(month.value, (e) => [centerOf(e)], (code) => {
      const c = appCostCenters.find((x) => x.code === code)
      return { name: c ? `${c.code} · ${c.name}` : 'No cost center', color: NONE }
    }).map((r) => ({ key: r.id ?? 'none', label: r.name, min: r.min, share: r.share }))
  })

  // Starts a project with the activity last used on it; on the current project it pauses or resumes.
  function startProject(id: string) {
    const e = entry.value
    if (e && e.proj && e.proj.id === id) return timer.toggle()
    const last = [...state.entries].reverse().find((x) => x.projId === id)
    const act = state.acts.find((a) => last && a.id === last.actId) || state.acts[0]
    timer.start(act, project(id))
  }
  return { ...timer, stats, breakdowns, chart, projects, budgets, costCenters, startProject }
}
