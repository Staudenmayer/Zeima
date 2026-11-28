// Ids of the rows of an organization workspace that every device names by itself: a person's work settings and
// schedules, the country selection, built-in absence types. The id says which workspace and whose row it is, so two
// people's rows (and a person's personal ones) are never taken for one.
//
// Mirrors `org_canonical_id` in crates/zeima-core/src/repo/sync_ids.rs. Both run the vectors in
// packages/shared-fixtures/sync/ids.json; change one, change the other.

import { createHash } from 'node:crypto'

/** Namespace of the derived ids (fixed; changing it would split every account). */
const NAMESPACE = Buffer.from('5a65696d612d73796e632d6964730001', 'hex')

function uuidV5(name: string): string {
  const h = createHash('sha1').update(NAMESPACE).update(name).digest()
  h[6] = (h[6]! & 0x0f) | 0x50
  h[8] = (h[8]! & 0x3f) | 0x80
  const x = h.subarray(0, 16).toString('hex')
  return `${x.slice(0, 8)}-${x.slice(8, 12)}-${x.slice(12, 16)}-${x.slice(16, 20)}-${x.slice(20)}`
}

/** The field besides the person that tells rows of a table apart; `null`: one row per person. */
const KEYED: Record<string, string | null> = {
  work_settings: null,
  jurisdiction_selection: null,
  work_schedule: 'validFrom',
  absence_type: 'key',
}

const text = (v: unknown): string | null => (typeof v === 'string' && v !== '' ? v : null)

/**
 * The id a row of an organization workspace must have, from its (flattened) fields. `null`: the table's rows keep
 * whatever id they were made with. `''`: the fields do not identify a row (a schedule without a start date).
 */
export function orgRowId(table: string, workspaceId: string, fields: Record<string, unknown>): string | null {
  if (!(table in KEYED)) return null
  const field = KEYED[table]!
  // The organization's own rows (its country selection, its absence types) are nobody's.
  const user = table === 'absence_type' ? 'org' : (text(fields.userId)?.toLowerCase() ?? 'org')
  let name = `${table}:ws=${workspaceId.toLowerCase()}:user=${user}`
  if (field) {
    const value = text(fields[field])
    // A custom absence type has no key and stays itself.
    if (!value) return table === 'absence_type' ? null : ''
    name += `:${field}=${value}`
  }
  return uuidV5(name)
}
