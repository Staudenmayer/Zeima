// DEV HARNESS: the touch UI in a plain browser, with a mocked Tauri backend.
//
//   bunx vite --port 5199 --strictPort      (any free port)
//   open http://localhost:5199/?touch=1     (phone below 600 px width, tablet from there)
//
// The same command names as the real backend answer with sample data around today; changes are
// kept in memory until the page reloads. Query flags: `org=1` starts in the organization's
// workspace, `running=1` / `paused=1` with a timer, `empty=1` without entries. Dark mode:
// `localStorage['vueuse-color-scheme'] = 'dark'`. `?touch=1` is remembered for the tab.
// A command without a mock warns in the console and answers with `null`; add it to `handlers`.
// Never part of a production build (main.ts imports this only in dev).

import { emit } from '@tauri-apps/api/event'
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks'
import { HOUR, MINUTE, addDays, startOfDay, startOfMonth, startOfWeek, toDateInput } from '@/lib/time'
import { touchHandlers } from './mockTouch'

type Args = Record<string, any>
const q = new URLSearchParams(window.location.search)
let seq = 0
const id = (p: string) => `${p}-${++seq}`
const stamp = { workspaceId: 'w-personal', createdAt: 0, updatedAt: 0 }

const project = (pid: string, name: string, color: string, extra: Args = {}) => ({
  ...stamp, id: pid, name, alias: null, color, parentId: null, client: null, budgetMinutes: null, budgetPeriod: 'total',
  budgetWarnPct: 90, billableDefault: false, status: 'active', costCenterId: null, visibility: 'org', managerId: null, memberIds: [], ...extra,
})
const projects = [
  project('p1', 'Website relaunch', '#2563eb', { budgetMinutes: 6000, billableDefault: true }),
  project('p2', 'Mobile app', '#15803d', { budgetMinutes: 2400 }),
  project('p3', 'Internal', '#b45309'),
  project('p4', 'Customer support', '#7e22ce', { budgetMinutes: 600, budgetPeriod: 'monthly' }),
]
const activities = [
  ['a1', 'Development', '#2563eb'], ['a2', 'Design', '#be123c'], ['a3', 'Meeting', '#b45309'], ['a4', 'Review', '#15803d'], ['a5', 'Support', '#7e22ce'],
].map(([aid, name, color]) => ({ ...stamp, id: aid, name, color, archived: false }))

const task = (title: string, projectId: string, status: string) => ({
  ...stamp, id: id('t'), userId: 'u1', title, projectId, activityId: 'a1', status, dueDate: null, estimateMinutes: null,
  assigneeIds: ['u1'], tagIds: [], note: '', completedAt: status === 'done' ? Date.now() - HOUR : null, trackedSecs: 3600, archived: false,
})
const tasks = [
  task('Fix timesheet drag on touch', 'p2', 'progress'), task('Header refactor', 'p1', 'progress'), task('Pricing page copy', 'p1', 'todo'),
  task('Quarterly planning', 'p3', 'todo'), task('Onboarding emails', 'p4', 'done'), task('Release notes 2.4', 'p2', 'paused'),
]

const entry = (startAt: number, endAt: number | null, activityId: string | null, projectId: string | null, note = '', taskId: string | null = null) => ({
  ...stamp, id: id('e'), userId: 'u1', activityId, projectId, startAt, endAt, tz: 'Europe/Berlin', note, billable: false, source: 'manual',
  sourceRef: null, locked: false, tagIds: [] as string[], costCenterId: null, taskId, addonFields: {},
})
type Entry = ReturnType<typeof entry>

function sampleEntries(): Entry[] {
  if (q.get('empty') === '1') return []
  const now = Date.now()
  const today = startOfDay(now)
  const at = (day: number, h: number, m = 0) => day + h * HOUR + m * MINUTE
  const out: Entry[] = []
  // Today: three blocks that end before now, however early it is.
  const plan: [number, number, string, string, string][] = [
    [0, 105, 'a1', 'p1', 'Header refactor'], [120, 45, 'a3', 'p3', 'Stand-up and sync'], [180, 60, 'a4', 'p2', ''],
  ]
  const first = Math.max(today, Math.min(at(today, 8, 30), now - 4 * HOUR))
  const scale = Math.min(1, Math.max(0.01, (now - first) / (4 * HOUR)))
  for (const [from, len, a, p, note] of plan) {
    const s = first + Math.round(from * scale) * MINUTE
    out.push(entry(s, s + Math.round(len * scale) * MINUTE, a, p, note, a === 'a4' ? tasks[0]!.id : null))
  }
  // The weekdays of the last three weeks.
  for (let i = 1; i <= 21; i++) {
    const day = addDays(today, -i)
    if ([0, 6].includes(new Date(day + 12 * HOUR).getDay())) continue
    out.push(entry(at(day, 8, 30), at(day, 12), 'a1', i % 2 ? 'p1' : 'p2'))
    out.push(entry(at(day, 12, 45), at(day, 16, 30 - (i % 4) * 15), ['a2', 'a3', 'a4', 'a5'][i % 4]!, ['p1', 'p2', 'p3', 'p4'][i % 4]!))
  }
  return out
}
let entries = sampleEntries()

let timer: Args = { status: 'idle' }
if (q.get('running') === '1' || q.get('paused') === '1') {
  const e = entry(Date.now() - 42 * MINUTE, null, 'a1', 'p1', '', tasks[1]!.id)
  entries.push(e)
  timer = { status: 'running', entry: e }
}

let orgActive = q.get('org') === '1'
const workspaces = () => [
  { id: 'w-personal', kind: 'personal', name: 'Personal', orgId: null, active: !orgActive },
  { id: 'w-org', kind: 'org', name: 'Acme GmbH', orgId: 'o1', active: orgActive },
]
let settings: Args = { locale: q.get('lang'), durationFormat: 'hm' }

const changed = (...kinds: string[]) => void emit('data-changed', { kinds })
const setTimer = (next: Args) => {
  timer = next
  void emit('timer-changed', next)
  changed('entry')
  return next
}
function stopRunning() {
  if (timer.status === 'running') timer.entry.endAt = Math.max(Date.now(), timer.entry.startAt + MINUTE)
}
if (q.get('paused') === '1') {
  const e = timer.entry
  e.endAt = Date.now()
  timer = { status: 'paused', pause: { id: 'pause', startAt: e.endAt, endAt: null, kind: 'manual' }, resumeEntry: e }
}

const tags: Args[] = [
  { ...stamp, id: 'g1', name: 'Billable review', color: '#0e7490', projectId: null, groupName: null },
  { ...stamp, id: 'g2', name: 'Urgent', color: '#be123c', projectId: null, groupName: null },
]
const inDays = (offset: number, h: number, m = 0) => addDays(startOfDay(Date.now()), offset) + h * HOUR + m * MINUTE
const meeting = (mid: string, title: string, startAt: number, minutes: number, extra: Args = {}): Args => ({
  ...stamp, id: mid, userId: 'u2', title, startAt, endAt: startAt + minutes * MINUTE, tz: 'Europe/Berlin', location: 'Room Berlin', roomId: 'r1',
  onlineUrl: 'https://meet.example.com/x', projectId: 'p3', activityId: 'a3', tagIds: [], billable: false, costCenterId: null, note: '',
  rrule: null, attendeeIds: ['u1', 'u3'], cancelled: false, ...extra,
})
const meetings: Args[] = [meeting('m1', 'Sprint planning', inDays(0, 14), 60), meeting('m2', 'Design review with the customer', inDays(0, 14, 30), 45, { userId: 'u1', attendeeIds: ['u2'] })]

// `extra=1`: the awkward cases of the timesheet, today.
if (q.get('extra') === '1') {
  entries.push(
    entry(inDays(-1, 22, 30), inDays(0, 1, 15), 'a5', 'p4', 'Night deployment'),
    entry(inDays(0, 6), inDays(0, 7), 'a1', 'p2', 'Early fix'),
    entry(inDays(0, 9), inDays(0, 10, 30), 'a2', 'p4', 'Overlapping design'),
    entry(inDays(0, 21), inDays(0, 21, 15), 'a4', 'p1', 'Late look'),
  )
}

const inRange = (e: Entry, from: number, to: number) => e.startAt < to && (e.endAt ?? Date.now()) > from
const total = (list: Entry[]) => list.reduce((s, e) => s + (e.endAt ?? Date.now()) - e.startAt, 0)
function byKey(list: Entry[], key: (e: Entry) => string | null) {
  const map = new Map<string | null, number>()
  for (const e of list) map.set(key(e), (map.get(key(e)) ?? 0) + (e.endAt ?? Date.now()) - e.startAt)
  return [...map]
}
function workDays(from: string, to: string) {
  const out = []
  for (let d = startOfDay(Date.parse(`${from}T12:00`)); toDateInput(d) <= to; d = addDays(d, 1)) {
    const net = total(entries.filter((e) => toDateInput(e.startAt) === toDateInput(d)))
    const target = [0, 6].includes(new Date(d + 12 * HOUR).getDay()) ? 0 : 8 * HOUR
    out.push({
      date: toDateInput(d), workedMs: net, breakTakenMs: 0, breakRequiredMs: 0, breakDeductedMs: 0, netMs: net, targetMs: target,
      deltaMs: net - target, adjustmentMs: 0, firstStart: null, lastEnd: null, holiday: null, absenceTypeIds: [], warnings: [],
    })
  }
  return out
}

const absenceTypes = [
  ['vacation', '#0e7490'], ['sick', '#be123c'], ['comp_time', '#7e22ce'], ['training', '#b45309'],
].map(([key, color]) => ({ id: key, key, name: key, color, reducesTarget: true, affectsVacation: key === 'vacation' }))
const day = (offset: number) => toDateInput(addDays(Date.now(), offset))
let absences = [
  { id: 'ab1', userId: 'u1', typeId: 'vacation', startDate: day(10), endDate: day(14), halfDay: null, status: 'approved', note: '', decidedBy: null, decisionNote: '' },
  { id: 'ab2', userId: 'u1', typeId: 'training', startDate: day(24), endDate: day(24), halfDay: null, status: 'requested', note: '', decidedBy: null, decisionNote: '' },
]
if (q.get('extra') === '1') {
  absences.push(
    { id: 'ab3', userId: 'u1', typeId: 'sick', startDate: day(-1), endDate: day(-1), halfDay: 'pm' as any, status: 'approved', note: '', decidedBy: null, decisionNote: '' },
    { id: 'ab4', userId: 'u1', typeId: 'training', startDate: day(0), endDate: day(0), halfDay: null, startTime: '16:00', endTime: '17:30', status: 'requested', note: '', decidedBy: null, decisionNote: '' } as any,
  )
}

function save<T extends { id: string }>(list: T[], key: string | null, value: Args): T {
  const found = list.find((x) => x.id === key)
  if (found) return Object.assign(found, value)
  const next = { ...stamp, id: id('n'), ...value } as unknown as T
  list.push(next)
  return next
}

const handlers: Record<string, (a: Args) => unknown> = {
  app_info: () => ({
    version: 'dev', deviceId: 'd', workspaceId: orgActive ? 'w-org' : 'w-personal', userId: 'u1', dataDir: '/', defaultTz: Intl.DateTimeFormat().resolvedOptions().timeZone,
    systemTz: 'UTC', systemLocale: navigator.language, pendingChanges: 0,
    systemFormats: { date: 'auto', time: 'h24', number: 'point', weekStart: 'monday' },
    formats: { date: 'auto', time: settings.timeFormat === 'h12' ? 'h12' : 'h24', number: 'point', weekStart: 'monday' },
  }),
  settings_get: () => settings,
  settings_set: (a) => ((settings = a.settings), changed('settings'), settings),
  project_list: () => projects,
  project_recent: () => projects.slice(0, 3),
  activity_list: () => activities,
  activity_recent: () => [['a1', 'p1'], ['a4', 'p2'], ['a3', 'p3'], ['a5', 'p4']].map(([activityId, projectId]) => ({ activityId, projectId, tagIds: [] })),
  tag_list: () => tags,
  tag_create: ({ input }) => (tags.push({ ...stamp, id: id('g'), ...input }), changed('tag'), tags[tags.length - 1]),
  task_list: () => tasks,
  task_create: (a) => (tasks.unshift({ ...task(a.input.title, a.input.projectId, a.input.status), ...a.input }), changed('task'), tasks[0]),
  task_update: (a) => (Object.assign(tasks.find((t) => t.id === a.id)!, a.input), changed('task'), tasks.find((t) => t.id === a.id)),
  task_set_status: (a) => (Object.assign(tasks.find((t) => t.id === a.id)!, { status: a.status }), changed('task'), tasks.find((t) => t.id === a.id)),
  task_delete: (a) => (tasks.splice(tasks.findIndex((t) => t.id === a.id), 1), changed('task'), null),
  cost_center_list: () => [{ ...stamp, id: 'c1', code: '4100', name: 'Marketing', parentId: null, active: true, validFrom: null, validTo: null }],
  cost_center_assignment_list: () => [],
  timer_state: () => timer,
  timer_start: ({ start }) => {
    stopRunning()
    const e = { ...entry(Date.now(), null, start.activityId, start.projectId, start.note, start.taskId), tagIds: start.tagIds }
    entries.push(e)
    return setTimer({ status: 'running', entry: e })
  },
  timer_stop: () => (stopRunning(), setTimer({ status: 'idle' })),
  timer_pause: () => {
    stopRunning()
    return setTimer({ status: 'paused', pause: { id: 'pause', startAt: Date.now(), endAt: null, kind: 'manual' }, resumeEntry: timer.entry })
  },
  timer_resume: () => {
    const last = timer.resumeEntry as Entry
    const e = entry(Date.now(), null, last.activityId, last.projectId, last.note, last.taskId)
    entries.push(e)
    return setTimer({ status: 'running', entry: e })
  },
  entry_list: ({ range }) => entries.filter((e) => inRange(e, range.from, range.to)).map((e) => ({ ...e })),
  entry_create: ({ input }) => {
    const e = { ...entry(input.startAt, input.endAt, input.activityId, input.projectId), ...input, tz: input.tz ?? 'UTC', billable: !!input.billable, addonFields: input.addonFields ?? {} }
    entries.push(e)
    changed('entry')
    return e
  },
  entry_update: (a) => {
    const e = entries.find((x) => x.id === a.id)!
    Object.assign(e, a.input, { tz: e.tz, addonFields: a.input.addonFields ?? e.addonFields })
    changed('entry')
    return e
  },
  entry_delete: (a) => {
    entries = entries.filter((e) => e.id !== a.id)
    if (timer.entry?.id === a.id) return setTimer({ status: 'idle' }), null
    changed('entry')
    return null
  },
  summaries: ({ ranges }) =>
    ranges.map((range: { from: number; to: number }) => {
      const list = entries.filter((e) => inRange(e, range.from, range.to))
      return { range, totalMs: total(list), entryCount: list.length, byProject: byKey(list, (e) => e.projectId).map(([projectId, ms]) => ({ projectId, ms })) }
    }),
  report: ({ query }) => {
    const list = entries.filter((e) => inRange(e, query.range.from, query.range.to))
    const group = query.groupBy[0]
    const key = (e: Entry) =>
      group === 'project' ? e.projectId : group === 'activity' ? e.activityId : group === 'day' ? toDateInput(e.startAt) : group === 'costCenter' ? 'c1' : null
    const rows = byKey(list, key).map(([k, ms]) => ({ key: k, ms, billableMs: 0, entryCount: 1, children: [] }))
    return { totalMs: total(list), billableMs: 0, entryCount: list.length, rows, entries: list }
  },
  budget_list: () =>
    projects.filter((p) => p.budgetMinutes).map((p) => ({
      projectId: p.id, period: p.budgetPeriod, periodStart: null, budgetMs: p.budgetMinutes! * MINUTE, warnPct: p.budgetWarnPct,
      usedMs: total(entries.filter((e) => e.projectId === p.id && (p.budgetPeriod !== 'monthly' || e.startAt >= startOfMonth(Date.now())))),
    })),
  work_days: (a) => workDays(a.from, a.to),
  balance: () => ({ untilYesterdayMs: 4.9 * HOUR, todayMs: 0, since: `${new Date().getFullYear()}-01-01` }),
  holiday_list: () => (q.get('extra') === '1' ? [{ date: toDateInput(inDays(1, 12)), name: 'Company day off', dayOff: true }] : []),
  profile_list: () => [],
  profile_suggest: () => null,
  profile_summary: () => ({ id: 'DE', version: '1', region: null, name: 'Germany', regionName: null, maxDailyMinutes: 600, maxWeeklyMinutes: null, minDailyRestMinutes: null, standardWeeklyMinutes: 2400, vacationDays: 30, breaks: [] }),
  jurisdiction_get: () => ({ profileId: 'DE', region: null }),
  work_settings_get: () => ({ vacationDaysPerYear: 30, deductBreaks: false, autoPause: {} }),
  schedule_list: () => [],
  adjustment_list: () => [],
  vacation_summary: ({ year }) => ({ year, entitlementDays: 30, usedDays: 12, plannedDays: 5, remainingDays: 13 }),
  absence_type_list: () => absenceTypes,
  absence_list: ({ from, to }) => absences.filter((a) => a.startDate <= to && a.endDate >= from),
  absence_list_others: () => [],
  absence_list_rejected_others: () => [],
  absence_save: (a) => {
    const saved = save(absences, a.id, { userId: 'u1', status: orgActive ? 'requested' : 'approved', decidedBy: null, decisionNote: '', ...a.input })
    changed('work')
    return saved
  },
  absence_delete: (a) => ((absences = absences.filter((x) => x.id !== a.id)), changed('work'), null),
  account_status: () => ({ serverUrl: 'https://zeima.example.com', signedIn: true, user: { id: 'u1', email: 'maya@example.com', name: 'Maya Keller' } }),
  sync_status: () => ({ pending: 0, lastSyncedAt: startOfWeek(Date.now()), lastError: null, lastErrorKind: null, syncing: false, conflicts: 0, joinChoice: false }),
  plan_status: () => ({ plan: 'team', status: 'valid', features: [], expiresAt: null }),
  billing_plans: () => [],
  workspace_list: () => workspaces(),
  workspace_switch: (a) => ((orgActive = a.id === 'w-org'), changed('project', 'activity', 'entry', 'task', 'settings', 'work'), null),
  org_request: (a) => {
    const path = a.path as string
    if (path === '/v1/me') return JSON.stringify({ id: 'u1', email: 'maya@example.com', name: 'Maya Keller', avatar: null, orgs: [{ id: 'o1', role: 'member', permissions: { 'project.read': 'org' } }] })
    if (path.endsWith('/presence')) return JSON.stringify([{ userId: 'u1', state: 'online', projectId: 'p1', since: Date.now() }, { userId: 'u2', state: 'in_meeting', projectId: 'p2', since: Date.now() }])
    if (path.endsWith('/people')) return JSON.stringify([{ id: 'u1', name: 'Maya Keller', avatar: null }, { id: 'u2', name: 'Jonas Weber', avatar: null }, { id: 'u3', name: 'Lea Braun', avatar: null }])
    return '[]'
  },
  meetings_list: ({ from, to }) =>
    meetings
      .filter((m) => toDateInput(m.startAt) >= from && toDateInput(m.startAt) <= to)
      .map((m) => ({ meeting: m, startAt: m.startAt, endAt: m.endAt, responses: [], myStatus: m.myStatus ?? null, seriesStatus: m.myStatus ?? null, myDateAnswer: false })),
  meeting_create: ({ input }) => {
    const m = { ...stamp, id: id('m'), userId: 'u1', cancelled: false, ...input }
    meetings.push(m)
    changed('timeline')
    return m
  },
  meeting_update: (a) => (Object.assign(meetings.find((m) => m.id === a.id)!, a.input), changed('timeline'), meetings.find((m) => m.id === a.id)),
  meeting_respond: (a) => ((meetings.find((m) => m.id === a.id)!.myStatus = a.status), changed('timeline'), null),
  meeting_respond_clear: () => null,
  rooms_list: () => [{ id: 'r1', name: 'Room Berlin', capacity: 8 }],
  report_export: ({ format }) => `/home/maya/Downloads/report.${format === 'xlsx' ? 'xlsx' : 'csv'}`,
}

Object.assign(handlers, touchHandlers({ handlers: { ...handlers }, q, tasks, timer: () => timer, changed, day }))

const copy = <T>(v: T): T => JSON.parse(JSON.stringify(v)) as T

export function installMockBackend() {
  mockWindows('main')
  mockIPC(
    (cmd, args) => {
      const handler = handlers[cmd]
      if (handler) {
        // As over real IPC: a copy, never the mock's own objects.
        const result = handler(copy(args ?? {}) as Args)
        return result === undefined ? null : copy(result)
      }
      console.warn(`mock backend: no handler for ${cmd}`)
      return null
    },
    { shouldMockEvents: true },
  )
}
