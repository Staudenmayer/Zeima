import { expect, it } from 'vitest'
import type { TimeEntry } from '@/bindings'
import { fromInputs, presetRange, toDateInput } from '@/lib/time'
import { dayBars, entriesByDay, percent, reportRange, shiftAnchor } from './report'

const now = fromInputs('2026-11-13', '14:00')

it('takes the same ranges as the desktop presets', () => {
  expect(reportRange('week', now)).toEqual(presetRange('thisWeek', now))
  expect(reportRange('month', now)).toEqual(presetRange('thisMonth', now))
  expect(reportRange('week', shiftAnchor('week', now, -1))).toEqual(presetRange('lastWeek', now))
  expect(reportRange('month', shiftAnchor('month', now, -1))).toEqual(presetRange('lastMonth', now))
})

it('gives every day a bar and groups entries newest first', () => {
  const range = reportRange('month', now)
  const bars = dayBars([{ key: '2026-11-02', ms: 5, billableMs: 0, entryCount: 1, children: [] }], range)
  expect([bars.length, bars[1].ms, bars[0].ms]).toEqual([30, 5, 0])
  const e = (d: string, t: string) => ({ startAt: fromInputs(d, t) }) as TimeEntry
  const groups = entriesByDay([e('2026-11-02', '10:00'), e('2026-11-03', '09:00'), e('2026-10-31', '23:00')], range)
  expect(groups.map((g) => toDateInput(g.day))).toEqual(['2026-11-03', '2026-11-02', '2026-11-01'])
  expect([percent(1, 3), percent(1, 0)]).toEqual([33, 0])
})
