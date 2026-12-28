// The figures of the tablet's "Today" page (the desktop dashboard's, computed for the touch layout).
import { useIntervalFn } from '@vueuse/core'
import { computed, onScopeDispose, ref, type Ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { commands, events, type BudgetStatus, type Report, type TimeEntry } from '@/bindings'
import { call } from '@/lib/ipc'
import { presetRange } from '@/lib/time'
import { costCenterLabel, useCostCentersStore } from '@/stores/costCenters'
import { useActivitiesStore } from '@/stores/activities'
import { useProjectsStore } from '@/stores/projects'
import { useTimerStore } from '@/stores/timer'
import { overlapMs } from '../lib/time'
import { NO_COLOR } from './useEntryView'

export interface Slice {
  key: string
  label: string
  color: string
  ms: number
}

export function useDashboard(entries: Ref<TimeEntry[]>, week: Ref<{ from: number; to: number }>) {
  const { t } = useI18n()
  const activities = useActivitiesStore()
  const projects = useProjectsStore()
  const costCenters = useCostCentersStore()
  const timer = useTimerStore()

  const budgets = ref<BudgetStatus[]>([])
  const month = ref<Report | null>(null)
  async function load() {
    const [b, r] = await Promise.all([
      call(commands.budgetList()).catch(() => []),
      call(
        commands.report({
          range: presetRange('thisMonth', Date.now()),
          filter: { projectIds: [], tagIds: [], costCenterIds: [], billable: null },
          groupBy: ['costCenter'],
        }),
      ).catch(() => null),
    ])
    budgets.value = b
    month.value = r
  }
  void load()
  const unlisten = events.dataChanged.listen((e) => {
    if (e.payload.kinds.some((k) => k === 'entry' || k === 'project' || k === 'costCenter')) void load()
  })
  onScopeDispose(() => void unlisten.then((fn) => fn()))
  useIntervalFn(() => timer.running && void load(), 60_000)

  const slices = (key: (e: TimeEntry) => { key: string; label: string; color: string }) => {
    const map = new Map<string, Slice>()
    for (const e of entries.value) {
      const ms = overlapMs(e, week.value, timer.now)
      if (!ms) continue
      const k = key(e)
      const slice = map.get(k.key) ?? { ...k, ms: 0 }
      slice.ms += ms
      map.set(k.key, slice)
    }
    return [...map.values()].sort((a, b) => b.ms - a.ms)
  }
  const byActivity = computed(() =>
    slices((e) => {
      const a = e.activityId ? activities.byId.get(e.activityId) : undefined
      return { key: a?.id ?? '_', label: a?.name ?? t('activities.none'), color: a?.color ?? NO_COLOR }
    }),
  )
  const byProject = computed(() =>
    slices((e) => {
      const p = e.projectId ? projects.byId.get(e.projectId) : undefined
      return { key: p?.id ?? '_', label: p?.name ?? t('common.noProject'), color: p?.color ?? NO_COLOR }
    }),
  )
  const budgetRows = computed(() =>
    budgets.value
      .map((b) => {
        const pct = b.budgetMs > 0 ? (b.usedMs / b.budgetMs) * 100 : 0
        const project = projects.byId.get(b.projectId)
        const warn = project?.budgetWarnPct ?? 90
        return { ...b, project, pct, color: pct >= 100 ? '#ef4444' : pct >= warn ? '#f59e0b' : 'var(--t-pri)' }
      })
      .sort((a, b) => b.pct - a.pct),
  )
  const costCenterRows = computed(() => {
    const total = Math.max(1, month.value?.totalMs ?? 0)
    return (month.value?.rows ?? []).map((r) => ({
      key: r.key ?? '_',
      label: r.key ? costCenterLabel(costCenters.byId.get(r.key)) || r.key : t('common.none'),
      ms: r.ms,
      pct: (r.ms / total) * 100,
    }))
  })

  return { byActivity, byProject, budgetRows, costCenterRows }
}
