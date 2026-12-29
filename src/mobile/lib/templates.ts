/** A quick start: one tap starts the timer on this activity and project. */
export interface Template {
  id: string
  activityId: string
  projectId: string | null
}

/** Replaces the template with the same id, or appends it. */
export function upsertTemplate(list: Template[], t: Template): Template[] {
  return list.some((x) => x.id === t.id) ? list.map((x) => (x.id === t.id ? t : x)) : [...list, t]
}

export const removeTemplate = (list: Template[], id: string) => list.filter((x) => x.id !== id)

/** Suggestions from what was tracked lately: one per activity and project. */
export function templatesFromRecent(recent: { activityId: string; projectId: string | null }[], max = 4): Template[] {
  const seen = new Map<string, Template>()
  for (const r of recent) {
    const id = `recent:${r.activityId}:${r.projectId ?? ''}`
    if (!seen.has(id)) seen.set(id, { id, activityId: r.activityId, projectId: r.projectId })
  }
  return [...seen.values()].slice(0, max)
}
