import { useI18n } from 'vue-i18n'
import type { TimeEntry } from '@/bindings'
import { useFormat } from '@/composables/useFormat'
import { useActivitiesStore } from '@/stores/activities'
import { useProjectsStore } from '@/stores/projects'
import { useTasksStore } from '@/stores/tasks'

export const NO_COLOR = '#64748b'

/** How an activity, project and entry are named and coloured in the touch UI. */
export function useEntryView() {
  const { t } = useI18n()
  const activities = useActivitiesStore()
  const projects = useProjectsStore()
  const tasks = useTasksStore()
  const format = useFormat()

  const activityName = (id: string | null | undefined) => (id ? activities.byId.get(id)?.name : undefined) ?? t('activities.none')
  const projectName = (id: string | null | undefined) => (id ? projects.byId.get(id)?.name : undefined) ?? t('common.noProject')
  const color = (e: { projectId?: string | null; activityId?: string | null } | null | undefined) =>
    (e?.projectId ? projects.byId.get(e.projectId)?.color : undefined) ??
    (e?.activityId ? activities.byId.get(e.activityId)?.color : undefined) ??
    NO_COLOR
  const title = (e: { projectId?: string | null; activityId?: string | null }) => `${activityName(e.activityId)} · ${projectName(e.projectId)}`
  const taskTitle = (id: string | null | undefined) => (id ? tasks.byId.get(id)?.title : undefined)
  const sub = (e: TimeEntry) => e.note || taskTitle(e.taskId) || t('touch.noNote')
  const range = (e: TimeEntry) => `${format.time(e.startAt)}–${e.endAt === null ? '…' : format.time(e.endAt)}`

  return { activityName, projectName, taskTitle, color, title, sub, range }
}
