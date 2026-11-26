import { reactive, computed, ref, type ComputedRef } from 'vue'
import { seedEntries, TODAY, type TimeEntry } from '../data/app'

export interface Activity {
  id: string
  name: string
  color: string
}
export interface Project {
  id: string
  name: string
  alias: string
  color: string
}
export interface Tag {
  id: string
  name: string
  color: string
  /** null: usable on every project. */
  projectId: string | null
}
/** What is being tracked, without its timing. Recent entries keep only this. */
export interface TimerContext {
  act: Activity
  proj: Project | null
  tags: Tag[]
}
export interface RunningEntry extends TimerContext {
  note: string
  /** Epoch milliseconds. */
  since: number
}
export interface PausedEntry extends TimerContext {
  note: string
  /** Seconds. */
  elapsed: number
}
export interface TimerState {
  run: RunningEntry | null
  paused: PausedEntry | null
  acts: Activity[]
  projects: Project[]
  tags: Tag[]
  recent: TimerContext[]
  entries: TimeEntry[]
}
export type TimerPatch = Partial<Pick<RunningEntry, 'note' | 'proj' | 'tags'>>
export interface Timer {
  state: TimerState
  seconds: ComputedRef<number>
  clock: ComputedRef<string>
  entry: ComputedRef<RunningEntry | PausedEntry | null>
  start: (act: Activity, proj?: Project | null, tags?: Tag[]) => void
  startNew: (name: string, proj?: Project | null, tags?: Tag[]) => void
  pause: () => void
  resume: () => void
  toggle: () => void
  stop: () => void
  edit: (patch: TimerPatch) => void
}

// Demo timer shared by the header, the app window in the hero and the quick switch panel.
// Mirrors the seed data of the design canvas (Development on Customer Portal, running 2:14:37).
// Finished entries live here too, so the dashboard derives from the same state. In memory only: reload resets.
const A = (id: string, name: string, color: string): Activity => ({ id, name, color })
const P = (id: string, name: string, alias: string, color: string): Project => ({ id, name, alias, color })
const dev = A('dev', 'Development', '#3b82f6')
const portal = P('portal', 'Customer Portal', 'POR', '#22c55e')

const state = reactive<TimerState>({
  run: { act: dev, proj: portal, tags: [], note: '', since: Date.now() - 8077 * 1000 },
  paused: null,
  acts: [dev, A('meet', 'Meetings', '#a855f7'), A('review', 'Code review', '#22c55e'), A('plan', 'Planning', '#f59e0b'), A('research', 'Research', '#06b6d4')],
  projects: [
    P('atlas', 'Atlas Redesign', 'ATL', '#3b82f6'), portal, P('tools', 'Internal Tools', 'INT', '#a855f7'),
    P('admin', 'Admin & Meetings', 'ADM', '#64748b'), P('res', 'Research', 'RES', '#f59e0b'),
  ],
  tags: [
    { id: 't1', name: 'billable', color: '#22c55e', projectId: null },
    { id: 't2', name: 'urgent', color: '#ef4444', projectId: null },
    { id: 't3', name: 'refactor', color: '#06b6d4', projectId: 'atlas' },
  ],
  recent: [],
  entries: seedEntries(),
})

const now = ref(Date.now())
let ticker: ReturnType<typeof setInterval> | null = null
function ensureTicker() {
  if (ticker || typeof window === 'undefined') return
  ticker = setInterval(() => { now.value = Date.now() }, 1000)
}

const pad = (n: number) => String(n).padStart(2, '0')
export const fmtClock = (sec: number) => `${pad(Math.floor(sec / 3600))}:${pad(Math.floor((sec % 3600) / 60))}:${pad(sec % 60)}`

const seconds = computed(() => {
  if (state.run) return Math.max(0, Math.floor((now.value - state.run.since) / 1000))
  if (state.paused) return state.paused.elapsed
  return 0
})
const clock = computed(() => fmtClock(seconds.value))
const entry = computed(() => state.run || state.paused)

export function useTimer(): Timer {
  ensureTicker()
  const sync = () => { now.value = Date.now() }

  // Books the running or paused entry, if any, and clears the timer.
  function stop() {
    sync()
    const e = state.run || state.paused
    if (e) {
      if (seconds.value > 0) state.entries.push({ day: TODAY, projId: e.proj ? e.proj.id : null, actId: e.act.id, tagIds: e.tags.map((t) => t.id), min: Math.floor(seconds.value / 60) })
      state.recent = [{ act: e.act, proj: e.proj, tags: e.tags }].concat(state.recent.filter((r) => r.act.id !== e.act.id || (r.proj && r.proj.id) !== (e.proj && e.proj.id))).slice(0, 5)
    }
    state.run = null
    state.paused = null
  }
  function start(act: Activity, proj?: Project | null, tags?: Tag[]) {
    stop()
    state.run = { act, proj: proj || null, tags: tags || [], note: '', since: now.value }
  }
  function startNew(name: string, proj?: Project | null, tags?: Tag[]) {
    const colors = ['#3b82f6', '#a855f7', '#22c55e', '#f59e0b', '#06b6d4']
    const act = A('a' + (state.acts.length + 1), name, colors[state.acts.length % colors.length])
    state.acts.push(act)
    start(act, proj, tags)
  }
  function pause() {
    if (!state.run) return
    sync()
    state.paused = { act: state.run.act, proj: state.run.proj, tags: state.run.tags, note: state.run.note, elapsed: seconds.value }
    state.run = null
  }
  function resume() {
    if (!state.paused) return
    sync()
    const p = state.paused
    state.run = { act: p.act, proj: p.proj, tags: p.tags, note: p.note, since: now.value - p.elapsed * 1000 }
    state.paused = null
  }
  function toggle() { state.run ? pause() : resume() }
  function edit(patch: TimerPatch) {
    if (!state.run) return
    if (patch.note !== undefined) state.run.note = patch.note
    if (patch.proj !== undefined) state.run.proj = patch.proj
    if (patch.tags !== undefined) state.run.tags = patch.tags
  }
  return { state, seconds, clock, entry, start, startNew, pause, resume, toggle, stop, edit }
}
