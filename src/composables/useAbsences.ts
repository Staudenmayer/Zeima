import { computed, onScopeDispose, ref, watch, type Ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { commands, events, type Absence } from '@/bindings'
import { call, errorMessage } from '@/lib/ipc'
import type { AbsenceLabels, AbsenceTimes } from '@/lib/absenceItems'
import { formatTimeText, toDateInput } from '@/lib/time'
import { useSettingsStore } from '@/stores/settings'

/** The person's own absences overlapping a local date range (`to` exclusive). Reloads on data changes. */
export function useAbsences(range: Ref<{ from: number; to: number }>) {
  const absences = ref<Absence[]>([])
  let request = 0

  async function reload() {
    const mine = ++request
    try {
      const list = await call(commands.absenceList(toDateInput(range.value.from), toDateInput(range.value.to - 1)))
      if (mine === request) absences.value = list
    } catch (err) {
      if (mine !== request) return
      absences.value = []
      toast.error(errorMessage(err))
    }
  }

  watch(range, reload, { immediate: true, deep: true })
  const unlisten = events.dataChanged.listen((e) => {
    if (e.payload.kinds.includes('work')) void reload()
  })
  onScopeDispose(() => void unlisten.then((fn) => fn()))

  return absences
}

/** The words that name a half day, a time range and a request. */
export function useAbsenceLabels() {
  const { t } = useI18n()
  const settings = useSettingsStore()
  return computed<AbsenceLabels>(() => {
    const h12 = settings.hour12
    return {
      am: t('absences.halfDays.am'),
      pm: t('absences.halfDays.pm'),
      requested: t('timesheet.requestedMark'),
      timeRange: ({ start, end }: AbsenceTimes) => t('absences.timeRange', { from: formatTimeText(start, h12), to: formatTimeText(end, h12) }),
    }
  })
}
