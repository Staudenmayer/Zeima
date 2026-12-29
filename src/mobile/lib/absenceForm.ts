import type { Absence, AbsenceInput, HalfDay } from '@/bindings'
import { absenceTimes } from '@/lib/absenceItems'

// The absence form, with the rules of components/time/AbsenceDialog.vue.

export interface AbsenceForm {
  typeId: string
  startDate: string
  endDate: string
  half: 'none' | HalfDay
  fullDay: boolean
  startTime: string
  endTime: string
  note: string
}

export const DEFAULT_TIMES = { start: '09:00', end: '10:00' }

export function absenceForm(a: Absence | null, typeId: string, today: string): AbsenceForm {
  const times = a ? absenceTimes(a) : null
  return {
    typeId: a?.typeId ?? typeId,
    startDate: a?.startDate ?? today,
    endDate: a?.endDate ?? today,
    half: a?.halfDay ?? 'none',
    fullDay: !times,
    startTime: times?.start ?? DEFAULT_TIMES.start,
    endTime: times?.end ?? DEFAULT_TIMES.end,
    note: a?.note ?? '',
  }
}

/** The i18n key under `absences.errors` of what is wrong with the times, or `null`. */
export function timeError(f: AbsenceForm): 'endAfterStart' | 'endMidnight' | null {
  if (f.fullDay || !f.startTime || !f.endTime) return null
  if (f.startDate === f.endDate) return f.endTime <= f.startTime ? 'endAfterStart' : null
  return f.endTime === '00:00' ? 'endMidnight' : null
}

export type AbsenceProblem = 'type' | 'dates' | 'times'

/** The field that keeps the form from being saved, or `null`. */
export function absenceProblem(f: AbsenceForm): AbsenceProblem | null {
  if (!f.typeId) return 'type'
  if (!f.startDate || !f.endDate || f.endDate < f.startDate) return 'dates'
  if (!f.fullDay && (!f.startTime || !f.endTime || timeError(f))) return 'times'
  return null
}

export const canSaveAbsence = (f: AbsenceForm) => !absenceProblem(f)

export function absenceInput(f: AbsenceForm): AbsenceInput {
  return {
    typeId: f.typeId,
    startDate: f.startDate,
    endDate: f.endDate,
    halfDay: f.fullDay && f.startDate === f.endDate && f.half !== 'none' ? f.half : null,
    startTime: f.fullDay ? null : f.startTime,
    endTime: f.fullDay ? null : f.endTime,
    note: f.note,
  }
}

/** Upcoming (not over, soonest first) and past (latest first). */
export function splitAbsences<T extends { startDate: string; endDate: string }>(list: T[], today: string) {
  return {
    upcoming: list.filter((a) => a.endDate >= today).sort((a, b) => a.startDate.localeCompare(b.startDate)),
    past: list.filter((a) => a.endDate < today).sort((a, b) => b.startDate.localeCompare(a.startDate)),
  }
}
