// When people are busy, from what the server knows: meetings they organize
// or accepted (or have not answered), and absences that were approved.
// Only times are returned, never what they are for.

import { and, eq, inArray } from 'drizzle-orm'
import { type Db, schema } from '../db/index.ts'
import { flatten, HHMM } from '../sync/schema.ts'
import { occurrences } from './occurrences.ts'
import { startOfDay, wallTime } from './zones.ts'

export interface Busy {
  from: number
  to: number
  kind: 'meeting' | 'absence'
}

type Fields = Record<string, { v: unknown; h: string }>
const value = (f: Fields, k: string) => f[k]?.v

const nextDay = (date: string) => new Date(Date.parse(`${date}T00:00:00Z`) + 86_400_000).toISOString().slice(0, 10)

/** Busy times of `userIds` within `[from, to)`; `tz` is the zone absence days are read in. */
export async function freeBusy(db: Db, workspaceId: string, userIds: readonly string[], from: number, to: number, tz: string): Promise<Record<string, Busy[]>> {
  const wanted = new Set(userIds)
  const out: Record<string, Busy[]> = Object.fromEntries(userIds.map((u) => [u, []]))
  const rows = await db
    .select({ table: schema.syncRow.tableName, rowId: schema.syncRow.rowId, fields: schema.syncRow.fields, deleted: schema.syncRow.deleted })
    .from(schema.syncRow)
    .where(and(eq(schema.syncRow.workspaceId, workspaceId), inArray(schema.syncRow.tableName, ['meeting', 'meeting_response', 'absence'])))
  const live = rows.filter((r) => r.deleted === null)
  // What each person answered: to the whole series (`meeting|user`) and to single dates (`meeting|user|start`).
  const answers = new Map<string, unknown>()
  for (const r of live) {
    if (r.table !== 'meeting_response') continue
    const f = r.fields as Fields
    const at = value(f, 'occurrenceAt')
    answers.set(`${String(value(f, 'meetingId'))}|${String(value(f, 'userId'))}${typeof at === 'number' ? `|${at}` : ''}`, value(f, 'status'))
  }
  /** Declined for this date: the date's own answer counts, else the series'. */
  const declinedAt = (meetingId: string, user: string, start: number) => (answers.get(`${meetingId}|${user}|${start}`) ?? answers.get(`${meetingId}|${user}`)) === 'declined'
  for (const r of live) {
    const f = r.fields as Fields
    if (r.table === 'meeting' && value(f, 'cancelled') !== true) {
      const organizer = String(value(f, 'userId'))
      const attendees = Array.isArray(value(f, 'attendeeIds')) ? (value(f, 'attendeeIds') as string[]) : []
      const people = [organizer, ...attendees].filter((u) => wanted.has(u))
      if (people.length === 0) continue
      const times = occurrences(Number(value(f, 'startAt')), Number(value(f, 'endAt')), String(value(f, 'tz') ?? 'UTC'), (value(f, 'rrule') as string | null) ?? null, from, to)
      for (const u of people) for (const [s, e] of times) if (!declinedAt(r.rowId, u, s)) out[u]!.push({ from: s, to: e, kind: 'meeting' })
    } else if (r.table === 'absence' && value(f, 'status') === 'approved') {
      // Dates and times travel as group fields (`span`, `clock`).
      const a = flatten('absence', f)
      const user = String(a.userId)
      if (!wanted.has(user)) continue
      const start = String(a.startDate)
      const end = String(a.endDate)
      // Timed only with both times and no half day, in order on a single day (`Absence::times` in the app).
      const [first, last] = [a.startTime, a.endTime].map((t) => (typeof t === 'string' && HHMM.test(t) ? t : null))
      const timed = first && last && !a.halfDay && (start < end || first < last)
      let s: number
      let e: number
      try {
        s = timed ? wallTime(start, first, tz) : startOfDay(start, tz)
        e = timed ? wallTime(end, last, tz) : startOfDay(nextDay(end), tz)
      } catch {
        continue
      }
      if (s < to && e > from) out[user]!.push({ from: s, to: e, kind: 'absence' })
    }
  }
  for (const list of Object.values(out)) list.sort((a, b) => a.from - b.from)
  return out
}

