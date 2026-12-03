import { computed, watch, type Ref } from 'vue'
import { useStorage } from '@vueuse/core'
import { useToday } from '@/composables/useToday'
import { addDays, parseDate, presetRange, toDateInput, type PeriodPreset } from '@/lib/time'
import type { ReportGroup } from '@/bindings'

export const NONE = 'none'

/** The Reports page's remembered filters, and the period range they select. */
export function useReportsState(canSeeTeam: Ref<boolean>) {
  const today = useToday()

  // Remembered between visits (per device).
  const state = useStorage('reports.state', {
    period: 'thisMonth' as PeriodPreset | 'custom',
    customFrom: toDateInput(Date.now()),
    customTo: toDateInput(Date.now()),
    activityIds: [] as (string | null)[],
    projectIds: [] as (string | null)[],
    tagIds: [] as (string | null)[],
    costCenterIds: [] as (string | null)[],
    billable: 'all' as 'all' | 'yes' | 'no',
    group1: 'project' as ReportGroup,
    group2: NONE as ReportGroup | typeof NONE,
    view: 'summary' as 'summary' | 'entries' | 'team',
  }, undefined, { mergeDefaults: true })

  // A remembered Team view is gone with the permission (or in another workspace).
  // Must stay below `state`: it runs immediately, during setup.
  watch(canSeeTeam, (ok) => { if (!ok && state.value.view === 'team') state.value.view = 'summary' }, { immediate: true })

  const range = computed(() => {
    if (state.value.period !== 'custom') return presetRange(state.value.period, today.value)
    // Half-typed date inputs fall back to today.
    const day = parseDate(toDateInput(today.value))
    const parse = (d: string) => (Number.isFinite(parseDate(d)) ? parseDate(d) : day)
    const from = parse(state.value.customFrom)
    const to = addDays(parse(state.value.customTo), 1)
    return { from, to: Math.max(from, to) }
  })

  return { state, range }
}
