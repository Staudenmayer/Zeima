import { describe, expect, it } from 'vitest'
import { removeTemplate, templatesFromRecent, upsertTemplate } from './templates'

const a = { id: '1', activityId: 'a', projectId: null }

describe('templates', () => {
  it('adds, replaces and removes', () => {
    const list = upsertTemplate(upsertTemplate([], a), { ...a, id: '2' })
    expect(upsertTemplate(list, { ...a, projectId: 'p' }).map((t) => t.projectId)).toEqual(['p', null])
    expect(removeTemplate(list, '1').map((t) => t.id)).toEqual(['2'])
  })

  it('suggests each recent activity and project once', () => {
    const recent = [{ activityId: 'a', projectId: 'p' }, { activityId: 'a', projectId: 'p' }, { activityId: 'a', projectId: null }]
    expect(templatesFromRecent(recent)).toHaveLength(2)
    expect(templatesFromRecent(recent, 1)).toHaveLength(1)
  })
})
