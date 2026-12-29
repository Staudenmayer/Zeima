import type { PresenceItem } from '@/stores/org'

/** Everyone in the organization with what they report: working first, then other states, offline last. */
export function teamRows(people: { id: string; name: string | null }[], presence: PresenceItem[]) {
  const by = new Map(presence.map((p) => [p.userId, p]))
  const rank = { online: 0, in_meeting: 1, traveling: 2, away: 3, offline: 4 }
  return people
    .map((p) => ({ id: p.id, name: p.name, state: by.get(p.id)?.state ?? ('offline' as const), projectId: by.get(p.id)?.projectId ?? null }))
    .sort((a, b) => rank[a.state] - rank[b.state] || (a.name ?? '').localeCompare(b.name ?? ''))
}
