// Quick start templates, per workspace. The backend has no place for them (the settings are a fixed
// struct), so they live in the webview's storage on this device. Until the person edits one, what was
// tracked lately is suggested.
import { useStorage } from '@vueuse/core'
import { computed, ref, watch } from 'vue'
import { commands } from '@/bindings'
import { call } from '@/lib/ipc'
import { useActivitiesStore } from '@/stores/activities'
import { useProjectsStore } from '@/stores/projects'
import { useSettingsStore } from '@/stores/settings'
import { useWorkspaceStore } from '@/stores/workspace'
import { removeTemplate, templatesFromRecent, upsertTemplate, type Template } from '../lib/templates'

export function useTemplates() {
  const workspaces = useWorkspaceStore()
  const settings = useSettingsStore()
  const activities = useActivitiesStore()
  const projects = useProjectsStore()
  const workspaceId = computed(() => workspaces.active?.id ?? settings.info?.workspaceId ?? '')
  const stored = useStorage<Record<string, Template[]>>('zeima.touch.templates', {}, undefined, { deep: true })
  const recent = ref<Template[]>([])

  watch(
    workspaceId,
    async () => {
      recent.value = templatesFromRecent(await call(commands.activityRecent(12)).catch(() => []))
    },
    { immediate: true },
  )

  const list = computed(() => stored.value[workspaceId.value] ?? recent.value)
  /** Only those whose activity and project still exist. */
  const templates = computed(() =>
    list.value.filter(
      (t) => activities.active.some((a) => a.id === t.activityId) && (!t.projectId || projects.active.some((p) => p.id === t.projectId)),
    ),
  )
  const put = (next: Template[]) => (stored.value = { ...stored.value, [workspaceId.value]: next })

  return {
    templates,
    save: (t: Template) => put(upsertTemplate(list.value, t)),
    remove: (id: string) => put(removeTemplate(list.value, id)),
  }
}
