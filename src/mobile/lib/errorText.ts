// Backend and server errors in the person's words, on phones and tablets. The codes are too coarse for
// this ("server", "oauth", "conflict"), so known fragments of the messages decide.
import { AppError } from '@/lib/ipc'
import i18n from '@/plugins/i18n'

const KNOWN: [RegExp, string][] = [
  // Before "could not reach": the certificate is why.
  [/invalid peer certificate: ?UnknownIssuer/i, 'touch.errors.certificate'],
  [/^could not reach the (server|sign-in service)\b/i, 'touch.errors.unreachable'],
  [/\baccess_denied\b/, 'touch.errors.denied'],
  [/not part of your plan/i, 'sync.syncError.plan'],
  [/^choose an activity$/i, 'activities.required'],
  [/^This task has time entries\./, 'touch.errors.taskHasEntries'],
  [/^This project has time entries\./, 'touch.errors.projectHasEntries'],
  [/^This activity has time entries\./, 'touch.errors.activityHasEntries'],
]

export const errorKey = (message: string): string | null => KNOWN.find(([pattern]) => pattern.test(message))?.[1] ?? null

/** `null`: not known here, so `errorMessage` says it as everywhere. */
export function touchErrorText(err: unknown): string | null {
  if (!(err instanceof Error)) return null
  const key = errorKey(err.message)
  if (key) return i18n.global.t(key)
  // Without the backend's field name (`activityId: …`).
  return err instanceof AppError && err.field ? err.message : null
}

/** What to add under the sync state's own sentence; `''` when that already says it. */
export function syncErrorDetail(message: string, kind: string | null): string {
  const key = errorKey(message)
  if (kind === 'plan' || (kind === 'offline' && key === 'touch.errors.unreachable')) return ''
  return key ? i18n.global.t(key) : message
}
