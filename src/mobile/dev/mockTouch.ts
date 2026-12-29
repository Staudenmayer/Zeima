// DEV HARNESS, second part (see mockBackend.ts): what the account, task, absence and setup screens call.
// Query flags: `signedout=1` (sign-in waits for the "browser" until cancelled; `oldserver=1` makes it fail; `signinerror=<code>` is a sign-in that failed before the start),
// `firstrun=1` (no country saved yet).

import type { Absence, AccountStatus } from '@/bindings'

type Args = Record<string, any>
type Handlers = Record<string, (a: Args) => unknown>

export function touchHandlers(ctx: {
  handlers: Handlers
  q: URLSearchParams
  tasks: Args[]
  timer: () => Args
  changed: (...kinds: string[]) => void
  day: (offset: number) => string
}): Handlers {
  const { q, changed } = ctx
  const user = { id: 'u1', email: 'maya@example.com', name: 'Maya Keller' }
  let account: AccountStatus = q.get('signedout') === '1'
    ? { serverUrl: null, signedIn: false, user: null }
    : { serverUrl: 'https://zeima.example.com', signedIn: true, user }
  const failed = q.get('signinerror')
  if (failed) account = { serverUrl: 'https://zeima.example.com', signedIn: false, user: null, signInError: { code: failed, message: 'invalid_grant: code expired', field: null } }
  let jurisdiction = q.get('firstrun') === '1' ? null : { profileId: 'DE', region: null }
  let schedules: Args[] = []
  let requests: Args[] = [
    { id: 'rq1', userId: 'u2', typeId: 'vacation', startDate: ctx.day(30), endDate: ctx.day(34), halfDay: null, status: 'requested', note: 'Family trip', decidedBy: null, decisionNote: '' },
  ]
  const past: Args = { id: 'ab0', userId: 'u1', typeId: 'sick', startDate: ctx.day(-20), endDate: ctx.day(-19), halfDay: null, status: 'approved', note: '', decidedBy: null, decisionNote: '' }
  const list = ctx.handlers.absence_list!
  const org = ctx.handlers.org_request!
  const setStatus = ctx.handlers.task_set_status!
  return {
    task_set_status: (a) => {
      const timer = ctx.timer()
      const running = timer.entry ?? timer.resumeEntry
      if (a.status === 'progress' && timer.status !== 'idle' && running?.taskId !== a.id && !a.onConflict) {
        // As over real IPC: a plain object, which the bindings turn into an error result.
        throw { code: 'timer_conflict', field: null, message: JSON.stringify({ entryId: running.id, activityName: 'Development', projectName: 'Website relaunch', taskId: running.taskId, taskTitle: ctx.tasks.find((t) => t.id === running.taskId)?.title ?? null, paused: timer.status === 'paused' }) }
      }
      return setStatus(a)
    },
    account_status: () => account,
    account_set_server: ({ url }) => (account = { serverUrl: url && !url.includes('://') ? `https://${url}` : url, signedIn: false, user: null }),
    account_sign_in: () => {
      if (q.get('oldserver') === '1') throw { code: 'server_needs_update', message: 'update the server', field: null }
      return account
    },
    account_cancel: () => null,
    account_sign_out: () => (account = { ...account, signedIn: false, user: null }),
    sync_now: () => ctx.handlers.sync_status!({}),
    sync_conflicts: () => [],
    jurisdiction_get: () => jurisdiction,
    jurisdiction_set: (a) => ((jurisdiction = { profileId: a.profileId, region: a.region }), changed('work'), null),
    profile_list: () => [
      { id: 'DE', version: '1', name: { en: 'Germany', de: 'Deutschland' }, defaultLocale: 'de', regions: [{ id: 'BY', name: { en: 'Bavaria', de: 'Bayern' } }] },
      { id: 'AT', version: '1', name: { en: 'Austria', de: 'Österreich' }, defaultLocale: 'de', regions: [] },
    ],
    schedule_list: () => schedules,
    schedule_save: (a) => ((schedules = [{ id: 's1', ...a.input }]), changed('work'), schedules[0]),
    work_settings_set: (a) => (changed('work'), a.settings),
    absence_list: (a) => [...(list(a) as Args[]), ...(past.endDate >= a.from && past.startDate <= a.to ? [past] : [])],
    absence_requests: () => requests,
    absence_decide: (a) => {
      const found = requests.find((r) => r.id === a.id) as Absence | undefined
      requests = requests.filter((r) => r.id !== a.id)
      changed('work')
      return { ...found, status: a.approve ? 'approved' : 'rejected', decisionNote: a.note }
    },
    holiday_list: ({ year }) => [{ date: `${year}-01-01`, name: 'New Year', dayOff: true, customId: null }].filter((h) => h.date >= ctx.day(0)),
    org_request: (a) => {
      const out = org(a) as string
      if (a.path === '/v1/me') {
        const me = JSON.parse(out)
        me.orgs[0].permissions['absence.approve'] = 'group'
        return JSON.stringify(me)
      }
      return out
    },
    data_export_json: () => '/storage/emulated/0/Download/zeima-export.json',
    project_create: ({ input }) => input,
    project_update: (a) => a.input,
    activity_create: ({ input }) => (changed('activity'), input),
    activity_update: (a) => a.input,
  }
}
