<!-- Upcoming absences, requests to decide, the vacation balance and, one step further, past absences. -->
<script setup lang="ts">
import { ArrowLeft, ChevronLeft, ChevronRight, History, Plus } from '@lucide/vue'
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { commands, events, type Absence, type HolidayView, type VacationSummary } from '@/bindings'
import { useAbsenceLabels } from '@/composables/useAbsences'
import { useFormat } from '@/composables/useFormat'
import { useToday } from '@/composables/useToday'
import { absenceTimes } from '@/lib/absenceItems'
import { call } from '@/lib/ipc'
import { addDays, parseDate, toDateInput } from '@/lib/time'
import { useApprovalsStore } from '@/stores/approvals'
import { useOrgStore } from '@/stores/org'
import { useWorkStore } from '@/stores/work'
import { useWorkspaceStore } from '@/stores/workspace'
import AbsenceRow from '../components/AbsenceRow.vue'
import BottomSheet from '../components/BottomSheet.vue'
import EmptyState from '../components/EmptyState.vue'
import FabButton from '../components/FabButton.vue'
import LoadState from '../components/LoadState.vue'
import NavRow from '../components/NavRow.vue'
import { backStack } from '../composables/backStack'
import { run } from '../composables/toast'
import { useLoad } from '../composables/useLoad'
import { splitAbsences } from '../lib/absenceForm'
import AbsenceSheet from '../sheets/AbsenceSheet.vue'

const { t, locale } = useI18n()
const work = useWorkStore()
const workspaces = useWorkspaceStore()
const org = useOrgStore()
const approvals = useApprovalsStore()
const format = useFormat()
const today = useToday()
const labels = useAbsenceLabels()

const todayDate = computed(() => toDateInput(today.value))
const thisYear = computed(() => Number(todayDate.value.slice(0, 4)))
const past = ref(false)
const year = ref(thisYear.value)

const mine = ref<Absence[]>([])
const others = ref<Absence[]>([])
const holidays = ref<HolidayView[]>([])
const vacation = ref<VacationSummary | null>(null)
const canApprove = computed(() => workspaces.inOrg && workspaces.can('absence.approve'))

const { loading, error, load } = useLoad(async () => {
  const y = thisYear.value
  const from = `${Math.min(year.value, y)}-01-01`
  const [a, o, h1, h2, v] = await Promise.all([
    call(commands.absenceList(from, `${y + 1}-12-31`)),
    workspaces.inOrg ? call(commands.absenceListOthers(todayDate.value, `${y + 1}-12-31`)) : Promise.resolve([]),
    call(commands.holidayList(y, locale.value)),
    call(commands.holidayList(y + 1, locale.value)),
    call(commands.vacationSummary(past.value ? year.value : y)),
  ])
  mine.value = a
  others.value = o
  holidays.value = [...h1, ...h2]
  vacation.value = v
  if (canApprove.value) await approvals.load()
  else approvals.absenceRequests = []
  const orgId = workspaces.active?.orgId
  if (orgId && (o.length || approvals.waiting)) await org.loadGlance(orgId).catch(() => {})
})
watch([year, past, locale, () => workspaces.active?.id, canApprove, todayDate], load, { immediate: true })
const unlisten = events.dataChanged.listen((e) => {
  if (e.payload.kinds.includes('work')) void load()
})

// Android's back leaves the past absences first.
let release: (() => void) | undefined
watch(past, (on) => {
  year.value = thisYear.value
  if (on) release = backStack().push(() => (past.value = false))
  else release?.()
})
onBeforeUnmount(() => {
  release?.()
  void unlisten.then((fn) => fn())
})

const typeName = (id: string) => {
  const type = work.absenceTypesById.get(id)
  return type ? work.absenceTypeName(type) : ''
}
const color = (id: string) => work.absenceTypesById.get(id)?.color ?? 'var(--t-mut)'
const person = (a: Absence) => org.nameOf(a.userId) || t('approvals.someone')
function when(a: Absence) {
  const from = parseDate(a.startDate)
  const dates = a.startDate === a.endDate ? `${format.weekday(from)} ${format.shortDate(from)}` : `${format.shortDate(from)} – ${format.shortDate(parseDate(a.endDate))}`
  const times = absenceTimes(a)
  if (times) return `${dates}, ${labels.value.timeRange(times)}`
  return a.halfDay ? `${dates}, ${labels.value[a.halfDay]}` : dates
}
const badge = (a: Absence) => (a.status === 'approved' ? '' : t(`absences.status.${a.status}`))

interface Row {
  key: string
  date: string
  color: string
  title: string
  when: string
  badge: string
  danger: boolean
  own: Absence | null
}
const row = (a: Absence, own: boolean): Row => ({
  key: a.id,
  date: a.startDate,
  color: color(a.typeId),
  title: own ? typeName(a.typeId) : `${person(a)} · ${typeName(a.typeId)}`,
  when: when(a),
  badge: badge(a),
  danger: a.status === 'rejected',
  own: own ? a : null,
})
const upcoming = computed(() => {
  const limit = toDateInput(addDays(today.value, 90))
  const off = holidays.value
    .filter((h) => h.dayOff && h.date >= todayDate.value && h.date <= limit)
    .slice(0, 3)
    .map((h): Row => ({
      key: `h-${h.date}-${h.name}`,
      date: h.date,
      color: '#b45309',
      title: h.name,
      when: `${format.weekday(parseDate(h.date))} ${format.shortDate(parseDate(h.date))}`,
      badge: t('work.holiday'),
      danger: false,
      own: null,
    }))
  const ownIds = new Set(mine.value.map((a) => a.id))
  return [
    ...splitAbsences(mine.value, todayDate.value).upcoming.map((a) => row(a, true)),
    ...others.value.filter((a) => !ownIds.has(a.id) && a.endDate >= todayDate.value).map((a) => row(a, false)),
    ...off,
  ].sort((a, b) => a.date.localeCompare(b.date))
})
const history = computed(() =>
  splitAbsences(mine.value, todayDate.value)
    .past.filter((a) => a.startDate.slice(0, 4) <= String(year.value) && a.endDate.slice(0, 4) >= String(year.value))
    .map((a) => row(a, true)),
)

const days = (n: number | null | undefined) => format.number(n ?? 0, 2)
const usedPct = computed(() => {
  const v = vacation.value
  return v?.entitlementDays ? Math.min(100, (((v.usedDays ?? 0) + (v.plannedDays ?? 0)) / v.entitlementDays) * 100) : 0
})

const open = ref(false)
const editing = ref<Absence | null>(null)
function show(a: Absence | null) {
  editing.value = a
  open.value = true
}

const deciding = ref<string | null>(null)
async function decide(a: Absence, approve: boolean, note = '') {
  deciding.value = a.id
  await run(async () => {
    await call(commands.absenceDecide(a.id, approve, note))
    await load()
  })
  deciding.value = null
}
const rejecting = ref<Absence | null>(null)
const reason = ref('')
const rejectOpen = computed({ get: () => rejecting.value !== null, set: (v) => !v && (rejecting.value = null) })
function askReject(a: Absence) {
  reason.value = ''
  rejecting.value = a
}
function reject() {
  const a = rejecting.value!
  rejecting.value = null
  void decide(a, false, reason.value)
}
</script>

<template>
  <div class="mx-auto grid max-w-3xl grid-cols-[minmax(0,1fr)] gap-5">
    <div v-if="past" class="flex items-center gap-2">
      <button type="button" class="t-icon-btn -ml-2" :aria-label="t('setup.back')" @click="past = false"><ArrowLeft :size="22" /></button>
      <h2 class="min-w-0 flex-1 text-lg font-semibold">{{ t('touch.absences.past') }}</h2>
      <button type="button" class="t-icon-btn" :aria-label="t('timesheet.previous')" @click="year--"><ChevronLeft /></button>
      <span class="t-mono">{{ year }}</span>
      <button type="button" class="t-icon-btn" :aria-label="t('timesheet.next')" :disabled="year >= thisYear" @click="year++"><ChevronRight /></button>
    </div>

    <LoadState :loading="loading" :error="error" @retry="load">
      <section v-if="!past && approvals.absenceRequests.length" class="grid gap-2" :aria-label="t('approvals.absenceRequests')">
        <h2 class="t-h2">{{ t('approvals.absenceRequests') }}</h2>
        <article v-for="a in approvals.absenceRequests" :key="a.id" class="t-card grid gap-2 !p-3">
          <p class="font-medium break-words">{{ person(a) }} · {{ typeName(a.typeId) }}</p>
          <p class="t-mut text-sm">{{ when(a) }}</p>
          <p v-if="a.note" class="t-mut text-sm break-words">{{ a.note }}</p>
          <div class="grid grid-cols-2 gap-2">
            <button type="button" class="t-btn !min-h-12" :disabled="deciding === a.id" @click="decide(a, true)">{{ t('approvals.approve') }}</button>
            <button type="button" class="t-btn t-btn-danger !min-h-12" :disabled="deciding === a.id" @click="askReject(a)">{{ t('approvals.reject') }}</button>
          </div>
        </article>
      </section>

      <section v-if="!past" class="grid gap-2">
        <h2 class="t-h2">{{ t('touch.absences.upcoming') }}</h2>
        <ul v-if="upcoming.length" class="grid gap-2">
          <li v-for="r in upcoming" :key="r.key">
            <AbsenceRow v-bind="r" :clickable="!!r.own" @click="r.own && show(r.own)" />
          </li>
        </ul>
        <EmptyState v-else :text="t('touch.absences.noneUpcoming')" />
      </section>

      <section v-if="vacation" class="t-panel" :aria-label="t('absences.vacation', { year: vacation.year })">
        <div class="t-mut text-sm">{{ t('absences.vacation', { year: vacation.year }) }}</div>
        <div class="my-1 flex items-baseline gap-2">
          <span class="t-mono text-3xl font-semibold">{{ days(vacation.remainingDays) }}</span>
          <span class="t-mut">{{ t('touch.absences.daysLeft') }}</span>
        </div>
        <div class="t-track" role="progressbar" :aria-valuenow="Math.round(usedPct)" aria-valuemin="0" aria-valuemax="100" :aria-label="t('absences.used')">
          <span :style="{ width: `${usedPct}%` }" />
        </div>
        <dl class="t-mut mt-2 flex flex-wrap gap-x-4 text-[13px]">
          <div v-for="k in (['entitlement', 'used', 'planned'] as const)" :key="k" class="flex gap-1.5">
            <dt>{{ t(`absences.${k}`) }}</dt>
            <dd class="t-mono font-semibold" style="color: var(--t-fg)">{{ days(vacation[k === 'entitlement' ? 'entitlementDays' : k === 'used' ? 'usedDays' : 'plannedDays']) }}</dd>
          </div>
        </dl>
      </section>

      <template v-if="past">
        <ul v-if="history.length" class="grid gap-2">
          <li v-for="r in history" :key="r.key"><AbsenceRow v-bind="r" clickable @click="show(r.own)" /></li>
        </ul>
        <EmptyState v-else :text="t('touch.absences.noPast')" />
      </template>
      <div v-else class="t-card !py-1"><NavRow :icon="History" :label="t('touch.absences.past')" @click="past = true" /></div>
    </LoadState>

    <FabButton :icon="Plus" :label="t('absences.add')" @click="show(null)" />
    <AbsenceSheet v-model:open="open" :absence="editing" />
    <BottomSheet v-model:open="rejectOpen" :title="t('approvals.reject')" :width="440">
      <label class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('approvals.rejectReason') }}</span>
        <input v-model="reason" class="t-input" maxlength="500" enterkeyhint="done" @keydown.enter="reject" />
      </label>
      <template #footer>
        <button type="button" class="t-btn t-btn-plain" @click="rejecting = null">{{ t('common.cancel') }}</button>
        <button type="button" class="t-btn" @click="reject">{{ t('approvals.reject') }}</button>
      </template>
    </BottomSheet>
  </div>
</template>
