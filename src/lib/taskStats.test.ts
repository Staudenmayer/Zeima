import { describe, expect, it } from 'vitest'
import type { TaskItem } from '@/bindings'
import { taskStats } from '@/lib/taskStats'
import { addDays, startOfWeek, toDateInput } from '@/lib/time'

const now = new Date(2026, 5, 10, 12, 0, 0).getTime() // Wednesday
const weekStart = startOfWeek(now)
const day = (n: number) => toDateInput(addDays(now, n))

let n = 0
const task = (p: Partial<TaskItem>): TaskItem =>
  ({
    id: `t${n++}`, title: 'x', projectId: null, activityId: null, status: 'todo', dueDate: null, estimateMinutes: null,
    assigneeIds: [], tagIds: [], note: '', completedAt: null, trackedSecs: 0, archived: false, ...p,
  }) as TaskItem

describe('taskStats', () => {
  it('excludes archived tasks from open counts', () => {
    const s = taskStats([task({}), task({ archived: true, status: 'done' }), task({ status: 'progress', archived: true })], now, weekStart)
    expect(s.open).toBe(1)
    expect(s.byStatus.todo).toBe(1)
    expect(s.byStatus.progress).toBe(0)
  })

  it('counts overdue and due soon separately, ignoring done', () => {
    const s = taskStats(
      [
        task({ dueDate: day(-1) }),
        task({ dueDate: day(-1), status: 'done' }),
        task({ dueDate: day(0) }),
        task({ dueDate: day(7) }),
        task({ dueDate: day(8) }),
      ],
      now,
      weekStart,
    )
    expect(s.overdue).toBe(1)
    expect(s.dueSoon).toBe(2)
  })

  it('counts completions within the week only', () => {
    const s = taskStats(
      [
        task({ status: 'done', completedAt: weekStart }),
        task({ status: 'done', completedAt: weekStart - 1 }),
        task({ status: 'done', completedAt: addDays(weekStart, 7) }),
        task({ status: 'done', completedAt: now, archived: true }),
        task({ status: 'done', completedAt: null }),
      ],
      now,
      weekStart,
    )
    expect(s.doneThisWeek).toBe(2)
  })

  it('sums tracked seconds over open tasks only', () => {
    const s = taskStats(
      [task({ trackedSecs: 7200 }), task({ trackedSecs: 1800, status: 'done' }), task({ trackedSecs: 9999 })],
      now,
      weekStart,
    )
    expect(s.trackedOpenSecs).toBe(7200 + 9999)
  })

  it('handles no tasks', () => {
    const s = taskStats([], now, weekStart)
    expect(s.open).toBe(0)
  })
})
