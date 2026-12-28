import { describe, expect, it } from 'vitest'
import { absenceForm, absenceProblem, absenceInput, canSaveAbsence, splitAbsences, timeError } from './absenceForm'

const fresh = () => absenceForm(null, 'vacation', '2026-03-02')

describe('absence form', () => {
  it('starts as a full day today', () => {
    expect(fresh()).toMatchObject({ typeId: 'vacation', startDate: '2026-03-02', endDate: '2026-03-02', fullDay: true, half: 'none' })
  })
  it('checks times like the desktop dialog', () => {
    const f = { ...fresh(), fullDay: false, startTime: '10:00', endTime: '10:00' }
    expect(timeError(f)).toBe('endAfterStart')
    expect(canSaveAbsence(f)).toBe(false)
    expect(timeError({ ...f, endDate: '2026-03-03', endTime: '00:00' })).toBe('endMidnight')
    expect(canSaveAbsence({ ...f, endTime: '11:00' })).toBe(true)
  })
  it('needs a type and ordered dates', () => {
    expect(canSaveAbsence({ ...fresh(), typeId: '' })).toBe(false)
    expect(canSaveAbsence({ ...fresh(), endDate: '2026-03-01' })).toBe(false)
  })
  it('sends half days only for one full day, times only otherwise', () => {
    expect(absenceInput({ ...fresh(), half: 'am' }).halfDay).toBe('am')
    expect(absenceInput({ ...fresh(), half: 'am', endDate: '2026-03-04' }).halfDay).toBeNull()
    expect(absenceInput({ ...fresh(), half: 'am', fullDay: false })).toMatchObject({ halfDay: null, startTime: '09:00', endTime: '10:00' })
    expect(absenceInput(fresh())).toMatchObject({ startTime: null, endTime: null })
  })
  it('splits into upcoming and past', () => {
    const a = (startDate: string, endDate = startDate) => ({ startDate, endDate })
    const r = splitAbsences([a('2026-04-01'), a('2026-01-01'), a('2026-02-28', '2026-03-02'), a('2026-02-01')], '2026-03-02')
    expect(r.upcoming.map((x) => x.startDate)).toEqual(['2026-02-28', '2026-04-01'])
    expect(r.past.map((x) => x.startDate)).toEqual(['2026-02-01', '2026-01-01'])
  })
})

describe('absenceProblem', () => {
  const form = absenceForm(null, 'vacation', '2026-03-02')
  it('names the field that keeps the form from being saved', () => {
    expect(absenceProblem(form)).toBeNull()
    expect(absenceProblem({ ...form, typeId: '' })).toBe('type')
    expect(absenceProblem({ ...form, endDate: '2026-03-01' })).toBe('dates')
    expect(absenceProblem({ ...form, fullDay: false, startTime: '10:00', endTime: '09:00' })).toBe('times')
  })
})
