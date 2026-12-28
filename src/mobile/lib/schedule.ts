import type { DayPlan, WorkSchedule } from '@/bindings'

/** The schedule that applies on `date` (`YYYY-MM-DD`): the latest one begun by then, else the first one. */
export function scheduleOn(schedules: WorkSchedule[], date: string): WorkSchedule | null {
  const sorted = [...schedules].sort((a, b) => a.validFrom.localeCompare(b.validFrom))
  return sorted.filter((s) => s.validFrom <= date).pop() ?? sorted[0] ?? null
}

/** Target hours Monday to Sunday; Monday to Friday of 8 hours without a schedule. */
export const scheduleHours = (schedule: WorkSchedule | null): number[] =>
  Array.from({ length: 7 }, (_, i) => (schedule ? (schedule.days[i]?.targetMinutes ?? 0) / 60 : i < 5 ? 8 : 0))

export const validHours = (hours: unknown): hours is number => typeof hours === 'number' && hours >= 0 && hours <= 24

/** The days to store; core hours of `previous` are kept. */
export const scheduleDays = (hours: number[], previous: DayPlan[] = []): DayPlan[] =>
  hours.map((h, i) => ({
    targetMinutes: Math.round(h * 60),
    coreStart: previous[i]?.coreStart ?? null,
    coreEnd: previous[i]?.coreEnd ?? null,
  }))
