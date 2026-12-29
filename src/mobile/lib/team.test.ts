import { expect, it } from 'vitest'
import { teamRows } from './team'

it('lists everyone, the offline ones last', () => {
  const rows = teamRows(
    [{ id: 'a', name: 'Ann' }, { id: 'b', name: 'Bo' }, { id: 'c', name: 'Cy' }],
    [{ userId: 'c', state: 'online', projectId: 'p', since: 0 }, { userId: 'b', state: 'away', projectId: null, since: 0 }],
  )
  expect(rows.map((r) => [r.id, r.state])).toEqual([['c', 'online'], ['b', 'away'], ['a', 'offline']])
})
