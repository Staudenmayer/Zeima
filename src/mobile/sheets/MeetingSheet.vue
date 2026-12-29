<!-- A meeting: when, where and who, the person's answer and tracking it; the organizer changes it,
     and in an organization new ones are made here. Commands and rules as on the desktop. -->
<script setup lang="ts">
import { CalendarDays, ExternalLink, MapPin, Pencil, Play, X } from '@lucide/vue'
import { openUrl } from '@tauri-apps/plugin-opener'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { commands, type MeetingInput, type MeetingOccurrence, type Room, type RsvpStatus } from '@/bindings'
import { useFormat } from '@/composables/useFormat'
import { ok, postV1OrgsByOrgIdFreebusy, postV1OrgsByOrgIdRoomsBookings } from '@/lib/api'
import { call } from '@/lib/ipc'
import { ANSWER_COLORS, participantsOf } from '@/lib/meetingPeople'
import { addDays, fromInputs, getTimeZone, parseDate, toDateInput, toTimeInput } from '@/lib/time'
import { webUrl } from '@/lib/webUrl'
import { useAccountStore } from '@/stores/account'
import { useActivitiesStore } from '@/stores/activities'
import { costCenterLabel, useCostCentersStore } from '@/stores/costCenters'
import { useOrgStore } from '@/stores/org'
import { useProjectsStore } from '@/stores/projects'
import { useWorkspaceStore } from '@/stores/workspace'
import BottomSheet from '../components/BottomSheet.vue'
import ChipGroup from '../components/ChipGroup.vue'
import DatePickerSheet from '../components/DatePickerSheet.vue'
import TagChips from '../components/TagChips.vue'
import TimeStepper from '../components/TimeStepper.vue'
import { openEntry, sheets } from '../composables/sheets'
import { showInvalid } from '../composables/invalidField'
import { run } from '../composables/toast'
import { type Repeat, canAnswer, canEdit, meetingTimes, occurrenceKey, parseRule, repeatRule, trackDraft, weekdayOf } from '../lib/meeting'

const { t, locale } = useI18n()
const format = useFormat()
const account = useAccountStore()
const activities = useActivitiesStore()
const costCenters = useCostCentersStore()
const org = useOrgStore()
const projects = useProjectsStore()
const workspaces = useWorkspaceStore()

const open = computed({ get: () => sheets.meeting !== null, set: (v) => !v && (sheets.meeting = null) })
// Kept while the sheet closes, so its content does not change under the person.
const occurrence = ref<MeetingOccurrence | null>(null)
const editing = ref(false)
const me = computed(() => account.status.user?.id ?? '')
const meeting = computed(() => occurrence.value?.meeting ?? null)

const blank = () => ({ title: '', date: toDateInput(Date.now()), endDate: '', start: '09:00', end: '10:00', location: '', roomId: null as string | null, url: '', note: '', projectId: null as string | null, activityId: null as string | null, tagIds: [] as string[], billable: false, costCenterId: null as string | null, attendees: [] as string[], repeat: 'none' as Repeat, weekdays: [] as number[], count: 0 })
const form = ref(blank())
const saving = ref(false)
const titleMissing = ref(false)
const weekdaysMissing = ref(false)
const titleError = computed(() => titleMissing.value && !form.value.title.trim())
const weekdaysError = computed(() => weekdaysMissing.value && form.value.repeat === 'weekly' && !form.value.weekdays.length)
const roomError = computed(() => !!form.value.roomId && booked.value.has(form.value.roomId))
/** Until the weekdays are chosen by hand, a weekly meeting repeats on the weekday of its date. */
let weekdaysTouched = false

function fill(day?: number, times?: { startAt: number; endAt: number }) {
  const m = meeting.value
  weekdaysTouched = m !== null
  titleMissing.value = false
  weekdaysMissing.value = false
  query.value = ''
  const startAt = m?.startAt ?? times?.startAt
  const endAt = m?.endAt ?? times?.endAt
  const date = toDateInput(startAt ?? day ?? Date.now())
  form.value = {
    ...blank(),
    date,
    endDate: endAt ? toDateInput(endAt) : date,
    start: startAt ? toTimeInput(startAt) : '09:00',
    end: endAt ? toTimeInput(endAt) : '10:00',
    ...parseRule(m?.rrule ?? null, date),
    ...(m && {
      title: m.title,
      location: m.location ?? '',
      roomId: m.roomId,
      url: m.onlineUrl ?? '',
      note: m.note,
      projectId: m.projectId,
      activityId: m.activityId,
      tagIds: [...m.tagIds],
      billable: m.billable,
      costCenterId: m.costCenterId,
      attendees: [...m.attendeeIds],
    }),
  }
}

watch(
  () => sheets.meeting,
  (s) => {
    if (!s) return
    occurrence.value = s.occurrence
    editing.value = s.occurrence === null
    dateOnly.value = s.occurrence?.myDateAnswer ?? false
    fill(s.day, s.times)
    const orgId = workspaces.active?.orgId
    if (orgId && org.people.length === 0) void org.loadGlance(orgId).catch(() => {})
  },
  { immediate: true },
)

// ---- details and the answer
const dateOnly = ref(false)
const nameOf = (id: string) => org.nameOf(id) || t('team.someone')
async function refresh() {
  const o = occurrence.value
  if (!o) return
  const date = toDateInput(o.startAt)
  const found = (await call(commands.meetingsList(date, date))).find((x) => occurrenceKey(x) === occurrenceKey(o))
  if (found) occurrence.value = found
}
const ANSWERS: { status: RsvpStatus; label: string }[] = [
  { status: 'accepted', label: 'meetings.accept' },
  { status: 'tentative', label: 'meetings.maybe' },
  { status: 'declined', label: 'meetings.decline' },
]
const answer = (status: RsvpStatus) =>
  run(async () => {
    const o = occurrence.value!
    await call(commands.meetingRespond(o.meeting.id, status, o.meeting.rrule && dateOnly.value ? o.startAt : null))
    await refresh()
  })
async function chooseScope(only: boolean) {
  const o = occurrence.value!
  dateOnly.value = only
  // Back to all dates: the answer for this date is taken back, so the series answer counts again.
  if (!only && o.myDateAnswer) {
    await run(async () => {
      await call(commands.meetingRespondClear(o.meeting.id, o.startAt))
      await refresh()
    })
  }
}
const scopeModel = computed({ get: () => (dateOnly.value ? 'date' : 'all'), set: (v: string) => void chooseScope(v === 'date') })
function track() {
  const o = occurrence.value!
  open.value = false
  openEntry(null, o.startAt, trackDraft(o))
}

// ---- the form
const picking = ref(false)
watch(
  () => form.value.date,
  (date, old) => {
    if (!date) return
    if (!weekdaysTouched) form.value.weekdays = [weekdayOf(date)]
    if (!form.value.endDate || form.value.endDate === old || form.value.endDate < date) form.value.endDate = date
  },
)
watch(
  () => form.value.projectId,
  (id) => {
    // A new meeting takes the project's billable default, as a new entry does.
    if (!meeting.value) form.value.billable = id ? (projects.byId.get(id)?.billableDefault ?? false) : false
  },
)
const repeats = computed(() =>
  (form.value.repeat === 'daily' ? ['none', 'daily', 'weekly'] : ['none', 'weekly']).map((r) => ({ value: r as Repeat, label: t(`meetings.repeats.${r}`) })),
)
// 1 January 2024 was a Monday.
const dayNames = computed(() => Array.from({ length: 7 }, (_, i) => new Date(2024, 0, 1 + i).toLocaleDateString(locale.value, { weekday: 'short' })))
function toggleDay(i: number) {
  weekdaysTouched = true
  const days = form.value.weekdays
  form.value.weekdays = days.includes(i) ? days.filter((d) => d !== i) : [...days, i].sort()
}

const times = computed(() => meetingTimes(form.value))
/** The end may be tomorrow's morning (or later, as stored). */
const overnight = computed(() => form.value.endDate !== form.value.date)
function setTime(which: 'start' | 'end', value: string) {
  form.value[which] = value
  if (!overnight.value && form.value.start >= form.value.end) form.value[which === 'start' ? 'end' : 'start'] = value
}
function toggleOvernight(on: boolean) {
  form.value.endDate = on ? toDateInput(addDays(parseDate(form.value.date), 1)) : form.value.date
}

const projectChips = computed(() =>
  projects.all.filter((p) => p.status !== 'archived' || p.id === form.value.projectId).map((p) => ({ value: p.id, label: p.name, color: p.color })),
)
const activityChips = computed(() =>
  activities.all.filter((a) => !a.archived || a.id === form.value.activityId).map((a) => ({ value: a.id, label: a.name })),
)
const costCenterChips = computed(() => costCenters.all.filter((c) => c.active || c.id === form.value.costCenterId).map((c) => ({ value: c.id, label: costCenterLabel(c) })))

// People: search, add, remove; who is busy then.
const query = ref('')
const found = computed(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) return []
  return org.people
    .filter((p) => p.id !== me.value && !form.value.attendees.includes(p.id) && nameOf(p.id).toLowerCase().includes(q))
    .slice(0, 6)
})
// The suggestions open below the field: bring the field to the top, so they are not behind the footer or keyboard.
const people = ref<HTMLElement | null>(null)
watch(
  found,
  (list) => list.length && people.value?.scrollIntoView({ block: 'start' }),
  { flush: 'post' },
)
function addPerson(id: string) {
  form.value.attendees = [...form.value.attendees, id]
  query.value = ''
}
const busy = ref<Record<string, { from: number; to: number; kind: string }[]>>({})
let busyRequest = 0
watch(
  () => [open.value && editing.value, form.value.date, form.value.attendees.join(',')],
  async () => {
    const mine = ++busyRequest
    const orgId = workspaces.active?.orgId
    if (!open.value || !editing.value || !orgId || !form.value.date || !form.value.attendees.length) return void (busy.value = {})
    const from = fromInputs(form.value.date, '00:00')
    try {
      const result = ok(await postV1OrgsByOrgIdFreebusy({ path: { orgId }, body: { userIds: form.value.attendees, from, to: from + 86_400_000, timezone: getTimeZone() } }))
      if (mine === busyRequest) busy.value = result ?? {}
    } catch {
      if (mine === busyRequest) busy.value = {}
    }
  },
)
const conflicts = computed(() =>
  form.value.attendees
    .map((id) => ({ id, times: (busy.value[id] ?? []).filter((b) => b.from < times.value.endAt && b.to > times.value.startAt) }))
    .filter((c) => c.times.length),
)
const busyText = (list: { from: number; to: number; kind: string }[]) =>
  list.map((b) => (b.kind === 'absence' ? t('meetings.absent') : `${format.time(b.from)}–${format.time(b.to)}`)).join(', ')

// Rooms of the organization, and which are taken then.
const rooms = ref<Room[]>([])
const booked = ref(new Set<string>())
let roomRequest = 0
watch(
  () => [open.value && editing.value, times.value.startAt, times.value.endAt],
  async () => {
    const mine = ++roomRequest
    if (!open.value || !editing.value) return
    try {
      rooms.value = (await call(commands.roomsList())) ?? []
      const orgId = workspaces.active?.orgId
      if (!orgId || !rooms.value.length) return void (booked.value = new Set())
      const taken = ok(await postV1OrgsByOrgIdRoomsBookings({ path: { orgId }, body: { from: times.value.startAt, to: times.value.endAt, ...(meeting.value ? { exclude: meeting.value.id } : {}) } }))
      if (mine === roomRequest) booked.value = new Set(Object.keys(taken ?? {}))
    } catch {
      if (mine === roomRequest) booked.value = new Set()
    }
  },
  { immediate: true },
)
const roomChips = computed(() => rooms.value.map((r) => ({ value: r.id, label: booked.value.has(r.id) ? `${r.name} · ${t('meetings.booked')}` : r.name })))
const roomModel = computed({
  get: () => form.value.roomId,
  set: (id) => {
    form.value.roomId = id
    if (id) form.value.location = ''
  },
})
function typePlace(value: string) {
  form.value.roomId = null
  form.value.location = value
}
const placeText = computed(() => rooms.value.find((r) => r.id === form.value.roomId)?.name ?? form.value.location)

async function save() {
  const f = form.value
  titleMissing.value = !f.title.trim()
  weekdaysMissing.value = f.repeat === 'weekly' && !f.weekdays.length
  if (titleError.value || weekdaysError.value || roomError.value) return void showInvalid()
  const input: MeetingInput = {
    title: f.title.trim(),
    ...times.value,
    tz: getTimeZone() ?? null,
    location: f.roomId ? null : f.location || null,
    roomId: f.roomId,
    onlineUrl: f.url || null,
    projectId: f.projectId,
    activityId: f.activityId,
    tagIds: f.tagIds,
    billable: f.billable,
    costCenterId: f.costCenterId,
    note: f.note,
    rrule: repeatRule(f.repeat, f.weekdays, f.count),
    attendeeIds: f.attendees,
  }
  saving.value = true
  const id = meeting.value?.id
  if (await run(() => call(id ? commands.meetingUpdate(id, input) : commands.meetingCreate(input)))) {
    open.value = false
    toast.success(t('common.saved'))
  }
  saving.value = false
}

const sheetTitle = computed(() => (editing.value ? t(meeting.value ? 'meetings.edit' : 'meetings.new') : (meeting.value?.title ?? '')))
</script>

<template>
  <BottomSheet v-model:open="open" :title="sheetTitle" :width="620">
    <div v-if="!editing && occurrence && meeting" class="grid gap-4">
      <div>
        <p>{{ format.day(occurrence.startAt) }}</p>
        <p class="t-mono text-2xl font-semibold">{{ format.time(occurrence.startAt) }}–{{ format.time(occurrence.endAt) }}</p>
        <p v-if="meeting.rrule" class="t-mut text-sm">{{ t('meetings.repeating') }}</p>
      </div>
      <p v-if="meeting.location" class="flex items-center gap-2"><MapPin :size="18" class="t-mut flex-none" /><span class="min-w-0 break-words">{{ meeting.location }}</span></p>
      <button v-if="webUrl(meeting.onlineUrl)" type="button" class="t-btn t-btn-plain justify-self-start" @click="run(() => openUrl(webUrl(meeting!.onlineUrl)!))">
        <ExternalLink :size="18" />{{ t('meetings.join') }}
      </button>
      <p v-if="meeting.projectId && projects.byId.get(meeting.projectId)" class="t-mut">{{ projects.byId.get(meeting.projectId)?.name }}</p>
      <p v-if="meeting.note" class="t-mut break-words whitespace-pre-line">{{ meeting.note }}</p>

      <div>
        <h3 class="t-mut mb-1 text-sm">{{ t('meetings.participants') }}</h3>
        <ul>
          <li v-for="p in participantsOf(occurrence)" :key="p.userId" class="flex min-h-9 items-center gap-2">
            <span class="min-w-0 flex-1 truncate">{{ nameOf(p.userId) }}</span>
            <span class="size-2.5 flex-none rounded-full" :style="{ background: ANSWER_COLORS[p.answer] }" />
            <span class="t-mut text-sm">{{ t(`meetings.answers.${p.answer}`) }}</span>
          </li>
        </ul>
      </div>

      <div v-if="canAnswer(occurrence, me)">
        <h3 class="t-mut mb-2 text-sm">{{ t('meetings.answer') }}</h3>
        <div class="grid grid-cols-3 gap-2">
          <button v-for="a in ANSWERS" :key="a.status" type="button" class="t-btn !min-h-11 !px-2" :class="{ 't-btn-plain': occurrence.myStatus !== a.status }" :aria-pressed="occurrence.myStatus === a.status" @click="answer(a.status)">
            {{ t(a.label) }}
          </button>
        </div>
        <div v-if="meeting.rrule" class="t-seg-row mt-2" role="group" :aria-label="t('meetings.answer')">
          <button v-for="s in ['all', 'date']" :key="s" type="button" class="t-btn t-btn-plain !min-h-11 !px-2 text-sm" :aria-pressed="scopeModel === s" @click="scopeModel = s">
            {{ t(s === 'all' ? 'meetings.allDates' : 'meetings.thisDate') }}
          </button>
        </div>
      </div>
    </div>

    <div v-else class="grid min-w-0 gap-4">
      <label class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('meetings.title') }}</span>
        <input v-model="form.title" class="t-input" maxlength="200" enterkeyhint="done" :aria-invalid="titleError" :aria-describedby="titleError ? 'meeting-title-error' : undefined" />
        <span v-if="titleError" id="meeting-title-error" class="t-error block" role="alert">{{ t('touch.meeting.titleRequired') }}</span>
      </label>
      <button type="button" class="t-input flex items-center gap-3 text-left" :aria-label="`${t('meetings.date')}: ${format.day(parseDate(form.date))}`" @click="picking = true">
        <CalendarDays :size="20" class="t-mut" />{{ format.day(parseDate(form.date)) }}
      </button>
      <!-- One under the other when a large system font needs the width. -->
      <div class="flex flex-wrap items-start gap-3 *:flex-1">
        <TimeStepper :model-value="form.start" :label="t('meetings.start')" @update:model-value="setTime('start', $event)" />
        <TimeStepper :model-value="form.end" :label="t('meetings.end')" @update:model-value="setTime('end', $event)" />
      </div>
      <label class="flex min-h-11 items-center justify-between gap-3">
        <span>{{ t('touch.meeting.endsLater') }}<span v-if="overnight" class="t-mut"> · {{ format.shortDate(parseDate(form.endDate)) }}</span></span>
        <input type="checkbox" role="switch" class="size-6 flex-none" style="accent-color: var(--t-pri)" :checked="overnight" @change="toggleOvernight(($event.target as HTMLInputElement).checked)" />
      </label>

      <div>
        <div class="t-mut mb-2 text-sm">{{ t('meetings.repeat') }}</div>
        <ChipGroup v-model="form.repeat" :label="t('meetings.repeat')" :options="repeats" />
      </div>
      <div v-if="form.repeat === 'weekly'">
        <div class="grid grid-cols-7 gap-0.5" role="group" :aria-label="t('meetings.weekdays')" :aria-invalid="weekdaysError || undefined" :aria-describedby="weekdaysError ? 'meeting-days-error' : undefined">
          <button v-for="(name, i) in dayNames" :key="i" type="button" class="t-weekday" :aria-pressed="form.weekdays.includes(i)" @click="toggleDay(i)">{{ name }}</button>
        </div>
        <p v-if="weekdaysError" id="meeting-days-error" class="t-error" role="alert">{{ t('meetings.pickWeekday') }}</p>
      </div>
      <label v-if="form.repeat !== 'none'" class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('meetings.times') }}</span>
        <input :value="form.count || ''" class="t-input" type="number" inputmode="numeric" min="1" max="500" :placeholder="t('meetings.noEnd')" @input="form.count = Number(($event.target as HTMLInputElement).value) || 0" />
      </label>

      <div>
        <label class="block">
          <span class="t-mut mb-1 block text-sm">{{ t('meetings.location') }} {{ t('common.optional') }}</span>
          <input :value="placeText" class="t-input" maxlength="200" @input="typePlace(($event.target as HTMLInputElement).value)" />
        </label>
        <ChipGroup v-if="roomChips.length" v-model="roomModel" clearable class="mt-2" :label="t('meetings.rooms')" :options="roomChips" :aria-invalid="roomError || undefined" :aria-describedby="roomError ? 'meeting-room-error' : undefined" />
        <p v-if="roomError" id="meeting-room-error" class="t-error" role="alert">{{ t('meetings.roomTaken') }}</p>
      </div>
      <label class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('meetings.onlineUrl') }}</span>
        <input v-model="form.url" class="t-input" type="url" inputmode="url" placeholder="https://" />
      </label>

      <div ref="people">
        <label class="block">
          <span class="t-mut mb-1 block text-sm">{{ t('meetings.attendees') }} · {{ form.attendees.length ? t('meetings.invited', { n: form.attendees.length }) : t('meetings.onlyYou') }}</span>
          <input v-model="query" class="t-input" autocomplete="off" :placeholder="t('meetings.searchPeople')" />
        </label>
        <ul v-if="found.length" class="mt-1 rounded-2xl border p-1" style="border-color: var(--t-bd)">
          <li v-for="p in found" :key="p.id">
            <button type="button" class="flex min-h-11 w-full items-center px-3 text-left" @click="addPerson(p.id)"><span class="truncate">{{ nameOf(p.id) }}</span></button>
          </li>
        </ul>
        <ul>
          <li v-for="id in form.attendees" :key="id" class="flex min-h-11 items-center gap-2">
            <span class="min-w-0 flex-1 truncate">{{ nameOf(id) }}</span>
            <button type="button" class="t-icon-btn" :aria-label="t('touch.meeting.remove', { name: nameOf(id) })" @click="form.attendees = form.attendees.filter((x) => x !== id)"><X :size="20" /></button>
          </li>
        </ul>
        <p v-for="c in conflicts" :key="c.id" class="text-sm" style="color: var(--t-danger)">{{ t('meetings.busy', { name: nameOf(c.id), times: busyText(c.times) }) }}</p>
      </div>

      <div>
        <div class="t-mut mb-2 text-sm">{{ t('meetings.project') }}</div>
        <ChipGroup v-model="form.projectId" clearable :label="t('meetings.project')" :options="projectChips" />
      </div>
      <div>
        <div class="t-mut mb-2 text-sm">{{ t('meetings.activity') }}</div>
        <ChipGroup v-model="form.activityId" clearable :label="t('meetings.activity')" :options="activityChips" />
      </div>
      <TagChips v-model="form.tagIds" :project-id="form.projectId" />
      <div v-if="costCenterChips.length">
        <div class="t-mut mb-2 text-sm">{{ t('costCenters.costCenter') }} {{ t('common.optional') }}</div>
        <ChipGroup v-model="form.costCenterId" clearable :label="t('costCenters.costCenter')" :options="costCenterChips" />
      </div>
      <label class="flex min-h-12 items-center justify-between">
        {{ t('entry.billable') }}
        <input v-model="form.billable" type="checkbox" role="switch" class="size-6" style="accent-color: var(--t-pri)" />
      </label>
      <label class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('meetings.note') }}</span>
        <textarea v-model="form.note" class="t-input py-3" rows="3" />
      </label>
    </div>

    <template #footer>
      <template v-if="editing">
        <button type="button" class="t-btn t-btn-plain" @click="open = false">{{ t('common.cancel') }}</button>
        <button type="button" class="t-btn" :disabled="saving" @click="save">{{ t('common.save') }}</button>
      </template>
      <template v-else-if="meeting">
        <button v-if="canEdit(meeting, me)" type="button" class="t-btn t-btn-plain" @click="editing = true"><Pencil :size="18" />{{ t('common.edit') }}</button>
        <button type="button" class="t-btn" @click="track"><Play :size="18" />{{ t('timesheet.trackEvent') }}</button>
      </template>
    </template>
  </BottomSheet>
  <DatePickerSheet v-model:open="picking" :title="t('common.pickDate')" :model-value="parseDate(form.date)" @update:model-value="form.date = toDateInput($event)" />
</template>

<style scoped>
.t-seg-row {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
}
.t-seg-row button[aria-pressed='true'] {
  border-color: var(--t-pri);
  background: var(--t-tint);
}
.t-weekday {
  min-width: 0;
  min-height: 44px;
  border: 1px solid var(--t-bd);
  border-radius: 12px;
  font-size: 13px;
}
.t-weekday[aria-pressed='true'] {
  border-color: var(--t-pri);
  background: var(--t-pri);
  color: var(--t-onpri);
  font-weight: 600;
}
</style>
