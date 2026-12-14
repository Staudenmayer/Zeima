<script setup lang="ts">
import { ok, postV1OrgsByOrgIdFreebusy } from '@/lib/api'
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { toast } from 'vue-sonner'
import { useStorage } from '@vueuse/core'
import { Check, CircleAlert, CircleCheck, CircleHelp, CircleX, CalendarDays, ChevronDown, UserPlus, ChevronLeft, ChevronRight, Clock, Copy, List, Merge, Pencil, Play, Plus, Scissors, Trash2, X } from '@lucide/vue'
import { commands, events, type AddonTimelineItem, type EntryPatch, type Meeting, type MeetingOccurrence, type RsvpStatus, type TimeEntry } from '@/bindings'
import { Button } from '@/components/ui/button'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import MultiFilter, { type FilterOption } from '@/components/time/MultiFilter.vue'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import TimeInput from '@/components/time/TimeInput.vue'
import { Checkbox } from '@/components/ui/checkbox'
import { Label } from '@/components/ui/label'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import ConfirmDialog from '@/components/time/ConfirmDialog.vue'
import EmptyState from '@/components/time/EmptyState.vue'
import ActivityLabel from '@/components/time/ActivityLabel.vue'
import DayTimeline from '@/components/time/DayTimeline.vue'
import DayTotal from '@/components/time/DayTotal.vue'
import EntryCalendar from '@/components/time/EntryCalendar.vue'
import AddDialog from '@/components/time/AddDialog.vue'
import EntryFieldChips from '@/components/time/EntryFieldChips.vue'
import EntryPopover from '@/components/time/EntryPopover.vue'
import PageHeader from '@/components/time/PageHeader.vue'
import ProjectDot from '@/components/time/ProjectDot.vue'
import TagList from '@/components/time/TagList.vue'
import { useAbsenceLabels, useAbsences } from '@/composables/useAbsences'
import { useEntries } from '@/composables/useEntries'
import type { EntryDraft } from '@/composables/useEntryForm'
import { useTimeline } from '@/composables/useTimeline'
import { useWorkDays } from '@/composables/useWorkDays'
import { useWorkStore } from '@/stores/work'
import DayStatus from '@/components/time/DayStatus.vue'
import { useFormat } from '@/composables/useFormat'
import { absenceItem, holidayItem, isAbsenceItem } from '@/lib/absenceItems'
import type { Anchor } from '@/lib/anchor'
import type { Busy, PersonDay } from '@/lib/busy'
import { call, errorMessage } from '@/lib/ipc'
import { HOUR, addDays, dayRange, daysBetween, fromInputs, getTimeZone, startOfDay, toDateInput, toTimeInput, weekDays } from '@/lib/time'
import UserAvatar from '@/components/time/UserAvatar.vue'
import MeetingPopover from '@/components/time/MeetingPopover.vue'
import type { MeetingState } from '@/lib/meetingStatus'
import MeetingPeople from '@/components/time/MeetingPeople.vue'
import MeetingDetailsDialog from '@/components/time/MeetingDetailsDialog.vue'
import TableToolbar from '@/components/time/TableToolbar.vue'
import { useActivitiesStore } from '@/stores/activities'
import { useProjectsStore } from '@/stores/projects'
import { useTasksStore } from '@/stores/tasks'
import { useSettingsStore } from '@/stores/settings'
import { useTagsStore } from '@/stores/tags'
import { useTimerStore } from '@/stores/timer'
import { useAccountStore } from '@/stores/account'
import { useOrgStore } from '@/stores/org'
import { useWorkspaceStore } from '@/stores/workspace'
import SortHead from '@/components/time/SortHead.vue'
import { useSort } from '@/composables/useSort'

definePage({ meta: { titleKey: 'nav.timesheet', fill: true } })

const { t } = useI18n()
const activities = useActivitiesStore()
const projects = useProjectsStore()
const tasks = useTasksStore()
const settings = useSettingsStore()
const tags = useTagsStore()
const timer = useTimerStore()
const format = useFormat()
const account = useAccountStore()
const org = useOrgStore()
const workspaces = useWorkspaceStore()

// Remembered: day/week and calendar/table across restarts; the shown date
// only while the app runs (a restart starts on today again).
const mode = useStorage<'day' | 'week'>('timesheet.mode', 'day')
const view = useStorage<'table' | 'calendar'>('timesheet.viewMode', 'calendar')
const anchor = useStorage('timesheet.anchor', startOfDay(Date.now()), sessionStorage)

const days = computed(() => (mode.value === 'day' ? [dayRange(anchor.value)] : weekDays(anchor.value)))
const range = computed(() => ({ from: days.value[0].from, to: days.value[days.value.length - 1].to }))
const { entries, summaries } = useEntries(range, days)
const { byDate, holidayName } = useWorkDays(range)
const { items: timeline } = useTimeline(range)

// ---------------------------------------------------------------- absences
// The person's absences (not the rejected ones) are shown as all-day items,
// read only: vacation, sick leave and the like, requests marked as such.
const work = useWorkStore()
const absences = useAbsences(range)
const absenceLabels = useAbsenceLabels()
const absenceItems = computed<AddonTimelineItem[]>(() =>
  absences.value
    .filter((a) => a.status !== 'rejected')
    .map((a) => {
      const type = work.absenceTypesById.get(a.typeId)
      return absenceItem(a, type ? work.absenceTypeName(type) : t('nav.absences'), type?.color ?? null, absenceLabels.value)
    }),
)
/** Public and company holidays of the shown days, as all-day items of the calendars. */
const holidayItems = computed(() =>
  days.value.flatMap((day) => {
    const date = toDateInput(day.from)
    const name = holidayName(date) ?? byDate(date)?.holiday
    return name ? [holidayItem(day, name)] : []
  }),
)
const isAbsence = isAbsenceItem
/** The time column of an absence: its times, else all day. */
const absencePeriod = (i: AddonTimelineItem) => (isAbsenceItem(i) && i.times ? absenceLabels.value.timeRange(i.times) : t('timesheet.allDay'))
const isRequested = (i: AddonTimelineItem) => isAbsenceItem(i) && i.requested
const router = useRouter()
/** An absence opens the absence list, filtered to that person, year and month. */
function openAbsence(item: AddonTimelineItem) {
  const a = absences.value.find((x) => x.id === item.id)
  void router.push({ path: '/absences', query: a ? { absence: a.id, person: a.userId, year: a.startDate.slice(0, 4), month: String(Number(a.startDate.slice(5, 7))) } : {} })
}

// ---------------------------------------------------------------- meetings
// The meetings of the range (organization workspaces): the answer of the person and what repeats.
// They are on the timeline already (except the ones declined: the table shows those dimmed).
const MEETINGS = 'zeima.meetings'
const occurrences = ref(new Map<string, MeetingOccurrence>())
let occurrenceRequest = 0
async function loadOccurrences() {
  const mine = ++occurrenceRequest
  if (!workspaces.inOrg) {
    occurrences.value = new Map()
    return
  }
  try {
    const list = await call(commands.meetingsList(toDateInput(range.value.from), toDateInput(range.value.to - 1)))
    if (mine === occurrenceRequest) occurrences.value = new Map(list.map((o) => [`${o.meeting.id}@${o.startAt}`, o]))
  } catch {
    if (mine === occurrenceRequest) occurrences.value = new Map()
  }
}
watch([range, () => workspaces.active?.id], loadOccurrences, { immediate: true, deep: true })
const unlistenMeetings = events.dataChanged.listen((e) => {
  if (e.payload.kinds.includes('timeline')) void loadOccurrences()
})
onScopeDispose(() => void unlistenMeetings.then((fn) => fn()))

const myId = computed(() => account.status.user?.id ?? '')
const occOf = (item: AddonTimelineItem) => (item.addonId === MEETINGS ? occurrences.value.get(item.id) : undefined)
/** The person is asked to the meeting (not its organizer) and it is still on. */
const isAsked = (o: MeetingOccurrence) => !o.meeting.cancelled && o.meeting.attendeeIds.includes(myId.value)
const isMine = (o: MeetingOccurrence | undefined) => !!o && o.meeting.userId === myId.value && !o.meeting.cancelled
const declined = (item: AddonTimelineItem) => occOf(item)?.myStatus === 'declined'
/** How a meeting looks in the calendar: the organizer's counts as accepted. */
const meetingState = (item: AddonTimelineItem): MeetingState | null => {
  const o = occOf(item)
  return o ? (o.meeting.userId === myId.value ? 'accepted' : (o.myStatus ?? 'none')) : null
}
/** The calendar shows declined meetings too, dimmed, so each answer is told apart. */
const calendarEvents = computed(() => [...holidayItems.value, ...shownTimeline.value, ...declinedItems.value])
const STATUS_ICON = { accepted: CircleCheck, tentative: CircleHelp, declined: CircleX, none: CircleAlert } as const
const STATUS_COLOR = { accepted: 'text-green-600', tentative: 'text-amber-500', declined: 'text-destructive', none: 'text-muted-foreground' } as const
const statusKey = (o: MeetingOccurrence): keyof typeof STATUS_ICON => (o.meeting.userId === myId.value ? 'accepted' : (o.myStatus ?? 'none'))
const statusTitle = (o: MeetingOccurrence) => {
  const key = statusKey(o)
  return t('meetings.answerMenu', { answer: key === 'none' ? t('meetings.noAnswer') : t(`meetings.answers.${key}`) })
}
/** What the menu offers: an answer for this date (or the one meeting) and, for a repeating one, for all dates. */
function answerChoices(o: MeetingOccurrence) {
  const order: RsvpStatus[] = ['accepted', 'tentative', 'declined']
  const repeats = !!o.meeting.rrule
  return [
    ...order.map((s) => ({ key: s, status: s, all: false, label: t(`meetings.${repeats ? 'answerThis' : 'answerOne'}.${s}`), current: o.myStatus === s && (!repeats || o.myDateAnswer) })),
    ...(repeats ? order.map((s) => ({ key: `all-${s}`, status: s, all: true, label: t(`meetings.answerAll.${s}`), current: o.myStatus === s && !o.myDateAnswer })) : []),
  ]
}
async function answerMeeting(o: MeetingOccurrence, status: RsvpStatus, all: boolean) {
  try {
    await call(commands.meetingRespond(o.meeting.id, status, o.meeting.rrule && !all ? o.startAt : null))
    // For all dates: an answer given for this date alone is taken back, so the series answer counts.
    if (all && o.myDateAnswer) await call(commands.meetingRespondClear(o.meeting.id, o.startAt))
    await loadOccurrences()
  } catch (err) {
    toast.error(errorMessage(err))
  }
}
const organizerNote = (o: MeetingOccurrence) =>
  [o.meeting.userId === myId.value ? '' : t('meetings.by', { name: org.nameOf(o.meeting.userId) || t('team.someone') }), o.meeting.rrule ? t('meetings.repeatsNote') : ''].filter(Boolean).join(' · ')

// A new or changed meeting: from the add dialog (which can switch to a meeting), a drag, or a meeting's Edit.
const mtgFormOpen = ref(false)
const mtgEditing = ref<Meeting | null>(null)
const mtgDraft = ref<{ startAt: number; endAt: number } | null>(null)
const mtgItem = ref<AddonTimelineItem | null>(null)
function openMeetingForm(m: Meeting | null, times: { startAt: number; endAt: number } | null = null, item: AddonTimelineItem | null = null) {
  mtgItem.value = item
  meetingOpen.value = false
  mtgEditing.value = m
  mtgDraft.value = times
  mtgFormOpen.value = true
}
/** The open meeting is the person's own, so the details offer to change it. */
const openedMine = computed(() => isMine(meetingItem.value ? occurrences.value.get(meetingItem.value.id) : undefined))

// ---------------------------------------------------------------- filters
// Entries, meetings and addon events are filtered alike, in every view.
const KINDS = ['entries', 'events', 'absences'] as const
const filter = ref({
  kinds: [] as (string | null)[],
  activityIds: [] as (string | null)[],
  projectIds: [] as (string | null)[],
  tagIds: [] as (string | null)[],
  billable: 'all' as 'all' | 'yes' | 'no',
})
const search = ref('')
const words = computed(() => search.value.trim().toLowerCase().split(/\s+/).filter(Boolean))
const hasFilter = computed(() => {
  const f = filter.value
  return words.value.length > 0 || f.kinds.length + f.activityIds.length + f.projectIds.length + f.tagIds.length > 0 || f.billable !== 'all'
})
function clearFilter() {
  search.value = ''
  filter.value = { kinds: [], activityIds: [], projectIds: [], tagIds: [], billable: 'all' }
}
const kindOptions = computed<FilterOption[]>(() => KINDS.map((k) => ({ value: k, label: t(`timesheet.kinds.${k}`) })))
const activityOptions = computed<FilterOption[]>(() => [
  ...activities.all.map((a) => ({ value: a.id, label: a.name, color: a.color })),
  { value: null, label: t('activities.none') },
])
const projectOptions = computed<FilterOption[]>(() => [
  ...projects.all.map((p) => ({ value: p.id, label: p.alias ? `${p.name} (${p.alias})` : p.name, color: p.color })),
  { value: null, label: t('common.noProject') },
])
const tagOptions = computed<FilterOption[]>(() => [
  ...tags.all.map((tag) => ({ value: tag.id, label: tag.name, color: tag.color })),
  { value: null, label: t('reports.noTag') },
])
type Filterable = { activityId: string | null; projectId: string | null; tagIds: string[]; billable: boolean; note?: string | null; title?: string | null; detail?: string | null }
/** The words typed in the search all appear in the note, title, project, activity or tags. */
function matchesSearch(x: Filterable): boolean {
  if (words.value.length === 0) return true
  const hay = [
    x.note,
    x.title,
    x.detail,
    x.projectId ? projects.byId.get(x.projectId)?.name : '',
    x.activityId ? activities.all.find((a) => a.id === x.activityId)?.name : '',
    ...x.tagIds.map((id) => tags.all.find((tg) => tg.id === id)?.name),
  ].filter(Boolean).join(' ').toLowerCase()
  return words.value.every((w) => hay.includes(w))
}
function matches(x: Filterable): boolean {
  if (!matchesSearch(x)) return false
  const f = filter.value
  if (f.activityIds.length && !f.activityIds.includes(x.activityId)) return false
  if (f.projectIds.length && !f.projectIds.includes(x.projectId)) return false
  if (f.tagIds.length && !(x.tagIds.length ? x.tagIds.some((id) => f.tagIds.includes(id)) : f.tagIds.includes(null))) return false
  if (f.billable !== 'all' && x.billable !== (f.billable === 'yes')) return false
  return true
}
const showsKind = (kind: (typeof KINDS)[number]) => filter.value.kinds.length === 0 || filter.value.kinds.includes(kind)
/** Declined meetings are not on the calendar; the table lists them dimmed, so the answer can be changed back. */
const declinedItems = computed<AddonTimelineItem[]>(() =>
  showsKind('events')
    ? [...occurrences.value.values()]
        .filter((o) => !o.meeting.cancelled && o.myStatus === 'declined')
        .map((o) => ({
          addonId: MEETINGS,
          id: `${o.meeting.id}@${o.startAt}`,
          title: o.meeting.title,
          startAt: o.startAt,
          endAt: o.endAt,
          allDay: false,
          detail: o.meeting.location,
          color: '#3b82f6',
          activityId: o.meeting.activityId,
          projectId: o.meeting.projectId,
          tagIds: o.meeting.tagIds,
          billable: o.meeting.billable,
          costCenterId: o.meeting.costCenterId,
          note: o.meeting.title,
        }))
        .filter(matches)
    : [],
)
const filterEntries = (list: TimeEntry[]) => (showsKind('entries') ? list.filter(matches) : [])
const shownEntries = computed(() => filterEntries(entries.value))
const shownTimeline = computed(() => [
  ...(showsKind('events') ? timeline.value.filter(matches) : []),
  ...(showsKind('absences') ? absenceItems.value.filter(matchesSearch) : []),
])

// In an organization everyone can lay other people's days next to their own:
// owners, admins and managers see what they tracked (as far as the rules
// allow), everyone sees when they are busy: a meeting or an absence, never
// what it is.
const canPickPeople = computed(() => workspaces.inOrg)
watch(
  () => (canPickPeople.value ? workspaces.active?.orgId : null),
  (orgId) => {
    if (orgId && org.people.length === 0) void org.loadGlance(orgId).catch(() => {})
  },
  { immediate: true },
)
const candidates = computed(() =>
  canPickPeople.value
    ? org.people
        .filter((p) => p.id !== account.status.user?.id)
        .map((p) => ({ id: p.id, name: p.name || org.nameOf(p.id) || t('team.someone') }))
    : [],
)
/** Added people, kept while the page is open; unknown ones (another workspace) drop out. */
const peopleIds = ref<string[]>([])
const shownIds = computed(() => (canPickPeople.value ? peopleIds.value.filter((id) => candidates.value.some((c) => c.id === id)) : []))
const otherDays = ref<PersonDay[]>([])
const shownBusy = (list: Busy[]) => list.filter((b) => showsKind(b.kind === 'meeting' ? 'events' : 'absences'))
const shownOthers = computed(() => otherDays.value.map((o) => ({ ...o, entries: filterEntries(o.entries), busy: shownBusy(o.busy) })))
let loadToken = 0
async function loadOthers() {
  const token = ++loadToken
  const ids = shownIds.value
  const orgId = workspaces.active?.orgId
  // When they are busy: one question for all of them (the server allows up to 31 days).
  let busy: Record<string, Busy[]> = {}
  if (ids.length && orgId) {
    try {
      busy = ok(await postV1OrgsByOrgIdFreebusy({ path: { orgId }, body: { userIds: ids, from: range.value.from, to: range.value.to, timezone: getTimeZone() } })) ?? {}
    } catch {
      busy = {}
    }
  }
  const rows = await Promise.all(
    ids.map(async (id) => ({
      id,
      name: candidates.value.find((c) => c.id === id)?.name ?? '',
      entries: await call(commands.teamEntries(id, range.value)).catch(() => [] as TimeEntry[]),
      busy: busy[id] ?? [],
    })),
  )
  if (token === loadToken) otherDays.value = rows
}
watch([shownIds, range], () => void loadOthers(), { immediate: true })
const withPeople = computed(() => shownIds.value.length > 0)

const title = computed(() =>
  mode.value === 'day'
    ? format.day(anchor.value)
    : `${format.shortDate(range.value.from)} – ${format.longDate(days.value[6].from)}`,
)

function move(direction: -1 | 1) {
  anchor.value = addDays(anchor.value, direction * (mode.value === 'day' ? 1 : 7))
}

/** Tracked time of day `i`: the totals of the server, or of what the filter shows. */
function totalOf(i: number): number {
  if (!hasFilter.value) return summaries.value[i]?.totalMs ?? 0
  const day = days.value[i]!
  return shownEntries.value.filter((e) => e.startAt >= day.from && e.startAt < day.to).reduce((n, e) => n + durationMs(e), 0)
}

const workDays = computed(() => days.value.map((day) => byDate(toDateInput(day.from))))
const weekTotal = computed(() => ({
  total: days.value.reduce((n, _, i) => n + totalOf(i), 0),
  target: workDays.value.reduce((n, d) => n + (d?.targetMs ?? 0), 0),
  absence: workDays.value.reduce((n, d) => n + (d?.absenceMs ?? 0), 0),
}))

/** Entries grouped by the day they start, newest day first. */
const groups = computed(() =>
  days.value
    .map((day, i) => ({
      day,
      work: byDate(toDateInput(day.from)),
      totalMs: totalOf(i),
      entries: shownEntries.value.filter((e) => e.startAt >= day.from && e.startAt < day.to).reverse(),
      // Meetings and addon events of the day (as in the calendar), to track from here.
      events: [...shownTimeline.value, ...declinedItems.value].filter((i) =>
        isAbsence(i) ? i.startAt < day.to && i.endAt > day.from : !i.allDay && i.startAt >= day.from && i.startAt < day.to,
      ),
      // When the added people are busy that day (a meeting, an absence), not what for.
      busy: shownOthers.value
        .flatMap((o) => o.busy.filter((b) => b.from < day.to && b.to > day.from).map((b) => ({ ...b, name: o.name })))
        .sort((a, b) => a.from - b.from),
      // What the added people tracked that day (read only).
      others: shownOthers.value
        .flatMap((o) => o.entries.filter((e) => e.startAt >= day.from && e.startAt < day.to).map((entry) => ({ entry, name: o.name, ...entry, person: o.name })))
        .sort((a, b) => b.entry.startAt - a.entry.startAt),
    }))
    // One list per day, newest first: meetings, own entries and the other people's entries by their time.
    .map((g) => ({
      ...g,
      rows: [
        ...g.events.map((item) => ({ kind: 'event' as const, key: `e/${item.addonId}/${item.id}`, item, startAt: item.startAt, endAt: item.endAt, activityId: item.activityId, projectId: item.projectId, tagIds: item.tagIds, note: item.title, place: isAbsence(item) ? '' : (item.detail ?? ''), people: occurrences.value.get(item.id)?.meeting.attendeeIds.length ?? 0 })),
        ...g.entries.map((entry) => ({ kind: 'entry' as const, key: `t/${entry.id}`, entry, startAt: entry.startAt, endAt: entry.endAt, activityId: entry.activityId, projectId: entry.projectId, tagIds: entry.tagIds, note: entry.note })),
        ...g.others.map((o) => ({ kind: 'other' as const, key: `o/${o.name}/${o.entry.id}`, o, startAt: o.entry.startAt, endAt: o.entry.endAt, activityId: o.entry.activityId, projectId: o.entry.projectId, tagIds: o.entry.tagIds, note: o.entry.note, person: o.name })),
      ].sort((x, y) => Number(y.kind === 'event' && isAbsence(y.item)) - Number(x.kind === 'event' && isAbsence(x.item)) || y.startAt - x.startAt),
    }))
    .filter((g) => mode.value === 'day' || g.entries.length > 0 || g.events.length > 0 || g.others.length > 0 || g.busy.length > 0)
    .reverse(),
)

function durationMs(e: TimeEntry) {
  return (e.endAt ?? timer.now) - e.startAt
}

// Dialogs
const entryDialogOpen = ref(false)
const editing = ref<TimeEntry | null>(null)
const newEntryDay = ref<number>(Date.now())
const draft = ref<EntryDraft | null>(null)
/** Entries being combined in the entry dialog (see openMerge). */
const merging = ref<TimeEntry[] | null>(null)
watch(entryDialogOpen, (open) => {
  if (!open) merging.value = null
})

function openNew(day?: number) {
  merging.value = null
  editing.value = null
  draft.value = null
  newEntryDay.value = day ?? (mode.value === 'day' ? anchor.value : Date.now())
  entryDialogOpen.value = true
}

/** A new one-hour entry starting at `at` (double-click in the day timeline). */
function createAt(at: number) {
  editing.value = null
  draft.value = { startAt: at, endAt: at + HOUR, activityId: null, projectId: null, tagIds: [], note: '' }
  entryDialogOpen.value = true
}

/** "Time entry" chosen in the new-meeting dialog: the entry dialog with the same times. */
function meetingToEntry(times: { startAt: number; endAt: number }) {
  editing.value = null
  draft.value = { startAt: times.startAt, endAt: times.endAt, activityId: null, projectId: null, tagIds: [], note: '' }
  entryDialogOpen.value = true
}

/** A new entry over the time span dragged in the calendar. */
function createRange(startAt: number, endAt: number) {
  editing.value = null
  draft.value = { startAt, endAt, activityId: null, projectId: null, tagIds: [], note: '' }
  entryDialogOpen.value = true
}

/** A meeting opens its details (who takes part, what they answered); other events are tracked straight away. */
const meetingItem = ref<AddonTimelineItem | null>(null)
const meetingOpen = ref(false)
const meetingAnchor = shallowRef<Anchor | null>(null)
// A click outside closes a popover on the press, before the click arrives: a click on the card whose
// popover was just closed must not open it again, so it acts as a toggle.
const JUST_CLOSED_MS = 400
let meetingClosed = { id: '', at: 0 }
let entryClosed = { id: '', at: 0 }
watch(meetingOpen, (open) => {
  if (!open && meetingItem.value) meetingClosed = { id: meetingItem.value.id, at: Date.now() }
})
function openItem(item: AddonTimelineItem, anchor: Anchor) {
  if (item.addonId !== 'zeima.meetings') return track(item)
  if (meetingClosed.id === item.id && Date.now() - meetingClosed.at < JUST_CLOSED_MS) return
  // A second click on the same meeting closes it.
  if (meetingOpen.value && meetingItem.value?.id === item.id) {
    meetingOpen.value = false
    return
  }
  popoverOpen.value = false
  meetingItem.value = item
  meetingAnchor.value = anchor
  meetingOpen.value = true
}
// In the list a meeting opens in a dialog (as on the Meetings page); in the calendar views in a popover next to the click.
const meetingDialogOpen = ref(false)
function openItemInDialog(item: AddonTimelineItem) {
  if (item.addonId !== 'zeima.meetings') return track(item)
  meetingOpen.value = false
  meetingItem.value = item
  meetingDialogOpen.value = true
}

/** "Track this event": a new entry with the item's times and values. */
function track(item: AddonTimelineItem) {
  editing.value = null
  draft.value = {
    startAt: item.startAt,
    endAt: item.endAt,
    activityId: item.activityId,
    projectId: item.projectId,
    tagIds: item.tagIds,
    note: item.note,
    billable: item.billable,
    costCenterId: item.costCenterId,
  }
  entryDialogOpen.value = true
}

function openEdit(e: TimeEntry) {
  editing.value = e
  entryDialogOpen.value = true
}

// Calendar: clicking a block edits it in a popover next to the block.
const popoverOpen = ref(false)
const popoverId = ref<string | null>(null)
/** The current version of the entry (it reloads after saves and drags). */
const popoverEntry = computed(() => entries.value.find((e) => e.id === popoverId.value) ?? null)
const popoverAnchor = shallowRef<Anchor | null>(null)
/** Times of the entry being dragged in the calendar, live. */
const dragTimes = ref<{ id: string; startAt: number; endAt: number | null } | null>(null)
watch(popoverOpen, (open) => {
  if (!open && popoverId.value) entryClosed = { id: popoverId.value, at: Date.now() }
})
/** A click on a block opens its popover; a second click closes it. */
function openPopover(e: TimeEntry, anchor: Anchor) {
  meetingOpen.value = false
  if (entryClosed.id === e.id && Date.now() - entryClosed.at < JUST_CLOSED_MS) return
  if (popoverOpen.value && popoverId.value === e.id) {
    popoverOpen.value = false
    return
  }
  popoverId.value = e.id
  popoverAnchor.value = anchor
  popoverOpen.value = true
}

/** Calendar drag: new times, everything else unchanged. */
async function resizeEntry(e: TimeEntry, startAt: number, endAt: number | null): Promise<boolean> {
  try {
    await call(
      commands.entryUpdate(e.id, {
        activityId: e.activityId,
        projectId: e.projectId,
        startAt,
        endAt,
        tz: e.tz,
        note: e.note,
        billable: e.billable,
        tagIds: e.tagIds,
        costCenterId: e.costCenterId,
        taskId: e.taskId,
      }),
    )
    return true
  } catch (err) {
    toast.error(errorMessage(err))
    return false
  }
}

async function run<T>(promise: Promise<T>) {
  try {
    await promise
  } catch (err) {
    toast.error(errorMessage(err))
  }
}

const duplicate = (e: TimeEntry) => run(call(commands.entryDuplicate(e.id)))
const continueEntry = (e: TimeEntry) =>
  run(timer.continueEntry({ ...e, taskId: e.taskId && tasks.byId.has(e.taskId) ? e.taskId : null }))

const deleting = ref<TimeEntry | null>(null)
const confirmOpen = ref(false)
function askDelete(e: TimeEntry) {
  deleting.value = e
  confirmOpen.value = true
}
async function confirmDelete() {
  if (deleting.value) await run(call(commands.entryDelete(deleting.value.id)))
}

// Table selection and bulk actions
const selected = ref(new Set<string>())
const visibleEntries = computed(() => groups.value.flatMap((g) => g.entries))
/** Selected entries still shown (navigation or deletion drops the rest). */
const selectedEntries = computed(() => visibleEntries.value.filter((e) => selected.value.has(e.id)))
watch([range, view], () => (selected.value = new Set()))

function setSelected(list: TimeEntry[], on: boolean) {
  const next = new Set(selected.value)
  for (const e of list) {
    if (on) next.add(e.id)
    else next.delete(e.id)
  }
  selected.value = next
}
/** Header checkbox: all, some (indeterminate) or none of `list` selected. */
function checkState(list: TimeEntry[]): boolean | 'indeterminate' {
  const count = list.filter((e) => selected.value.has(e.id)).length
  return count === 0 ? false : count === list.length ? true : 'indeterminate'
}

/** Tags on any selected entry, for "remove tag". */
const selectedTags = computed(() => {
  const ids = new Set(selectedEntries.value.flatMap((e) => e.tagIds))
  return tags.all.filter((t) => ids.has(t.id))
})

async function bulkUpdate(patch: EntryPatch) {
  const ids = selectedEntries.value.map((e) => e.id)
  try {
    const result = await call(commands.entryBulkUpdate(ids, patch))
    toast.success(t('timesheet.bulk.updated', result.changed))
    if (result.skippedLocked) toast.warning(t('timesheet.bulk.skippedLocked', result.skippedLocked))
  } catch (err) {
    toast.error(errorMessage(err))
  }
}

/** Combining needs two or more finished entries; locked ones are refused by the core. */
const canMerge = computed(() => selectedEntries.value.length >= 2 && selectedEntries.value.every((e) => e.endAt != null))
/** The entry dialog, prefilled from the earliest entry (tags and notes of all, as long as all together). */
function openMerge() {
  const list = [...selectedEntries.value].sort((a, b) => a.startAt - b.startAt)
  const first = list[0]
  if (!first) return
  const total = list.reduce((n, e) => n + ((e.endAt ?? e.startAt) - e.startAt), 0)
  const usable = new Set(tags.usableFor(first.projectId).map((x) => x.id))
  editing.value = null
  merging.value = list
  draft.value = {
    startAt: first.startAt,
    endAt: first.startAt + total,
    activityId: first.activityId,
    projectId: first.projectId,
    tagIds: [...new Set(list.flatMap((e) => e.tagIds))].filter((id) => usable.has(id)),
    note: [...new Set(list.map((e) => e.note.trim()).filter(Boolean))].join('\n\n'),
    billable: first.billable,
    costCenterId: first.costCenterId,
  }
  entryDialogOpen.value = true
}

const bulkDeleteOpen = ref(false)
async function bulkDelete() {
  const ids = selectedEntries.value.map((e) => e.id)
  try {
    const result = await call(commands.entryBulkDelete(ids))
    toast.success(t('timesheet.bulk.deleted', result.changed))
    if (result.skippedLocked) toast.warning(t('timesheet.bulk.skippedLocked', result.skippedLocked))
    selected.value = new Set()
  } catch (err) {
    toast.error(errorMessage(err))
  }
}

const splitting = ref<TimeEntry | null>(null)
const splitOpen = ref(false)
const splitTime = ref('')
function openSplit(e: TimeEntry) {
  splitting.value = e
  splitTime.value = toTimeInput(e.startAt + durationMs(e) / 2)
  splitOpen.value = true
}
async function confirmSplit() {
  const e = splitting.value
  if (!e) return
  let at = fromInputs(toDateInput(e.startAt), splitTime.value)
  if (at <= e.startAt) at = addDays(at, 1) // entry crosses midnight
  if (Number.isNaN(at)) {
    toast.error(t('entry.invalidTime'))
    return
  }
  try {
    await call(commands.entrySplit(e.id, at))
    splitOpen.value = false
  } catch (err) {
    toast.error(errorMessage(err))
  }
}

// Sorting a column orders the rows of each day (meetings, own entries and other people's entries each as a block).
interface SortRow { startAt: number; endAt: number | null; activityId: string | null; projectId: string | null; tagIds: string[]; note: string; person?: string; place?: string; people?: number }
const { sort, apply: sortRows } = useSort<SortRow>(null, {
  person: (r) => r.person ?? t('timesheet.me'),
  time: (r) => r.startAt,
  activity: (r) => (r.activityId ? activities.byId.get(r.activityId)?.name : '') ?? '',
  project: (r) => (r.projectId ? projects.byId.get(r.projectId)?.name : '') ?? '',
  tags: (r) => r.tagIds.map((id) => tags.byId.get(id)?.name ?? '').join(' '),
  note: (r) => r.note,
  place: (r) => r.place ?? '',
  people: (r) => r.people ?? 0,
  duration: (r) => (r.endAt ?? timer.now) - r.startAt,
})

/** Sorting by time also orders the days: oldest first when ascending, newest first when descending (and unsorted). */
const orderedGroups = computed(() => (sort.key === 'time' && sort.dir === 'asc' ? [...groups.value].reverse() : groups.value))
</script>

<template>
  <PageHeader :title="title">
    <Tabs v-model="view">
      <TabsList>
        <TabsTrigger value="calendar" :title="$t('timesheet.calendar')"><CalendarDays /><span class="sr-only">{{ $t('timesheet.calendar') }}</span></TabsTrigger>
        <TabsTrigger value="table" :title="$t('timesheet.table')"><List /><span class="sr-only">{{ $t('timesheet.table') }}</span></TabsTrigger>
      </TabsList>
    </Tabs>
    <Tabs v-model="mode">
      <TabsList>
        <TabsTrigger value="day">{{ $t('timesheet.day') }}</TabsTrigger>
        <TabsTrigger value="week">{{ $t('timesheet.week') }}</TabsTrigger>
      </TabsList>
    </Tabs>
    <div class="flex items-center">
      <Button size="icon" variant="ghost" :title="$t('timesheet.previous')" @click="move(-1)"><ChevronLeft /></Button>
      <Button size="sm" variant="outline" @click="anchor = startOfDay(Date.now())">{{ $t('timesheet.today') }}</Button>
      <Button size="icon" variant="ghost" :title="$t('timesheet.next')" @click="move(1)"><ChevronRight /></Button>
    </div>
    <Button @click="openNew()"><Plus /> {{ $t('timesheet.add') }}</Button>
  </PageHeader>

  <!-- Filters: what the calendar, the table and the totals show. -->
  <TableToolbar v-model="search" :active="hasFilter" @clear="clearFilter">
    <DropdownMenu v-if="canPickPeople">
      <DropdownMenuTrigger as-child>
        <Button variant="outline" size="sm" :title="$t('timesheet.peopleHint')">
          <UserPlus /> {{ shownIds.length ? $t('timesheet.mePlus', { n: shownIds.length }) : $t('timesheet.addPeople') }}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" class="max-h-72 min-w-56 overflow-y-auto">
        <DropdownMenuCheckboxItem
          v-for="c in candidates"
          :key="c.id"
          :model-value="shownIds.includes(c.id)"
          @select.prevent="peopleIds = shownIds.includes(c.id) ? shownIds.filter((x) => x !== c.id) : [...shownIds, c.id]"
        ><UserAvatar :user-id="c.id" :name="c.name" size="xs" />{{ c.name }}</DropdownMenuCheckboxItem>
        <DropdownMenuItem v-if="candidates.length === 0" disabled>{{ $t('timesheet.noPeople') }}</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
    <MultiFilter v-model="filter.kinds" :label="$t('timesheet.show')" :options="kindOptions" />
    <MultiFilter v-model="filter.activityIds" :label="$t('entry.activity')" :options="activityOptions" />
    <MultiFilter v-model="filter.projectIds" :label="$t('entry.project')" :options="projectOptions" />
    <MultiFilter v-if="tags.all.length" v-model="filter.tagIds" :label="$t('entry.tags')" :options="tagOptions" />
    <Select v-model="filter.billable">
      <SelectTrigger size="sm" class="w-40"><SelectValue /></SelectTrigger>
      <SelectContent>
        <SelectItem value="all">{{ $t('reports.billableAll') }}</SelectItem>
        <SelectItem value="yes">{{ $t('reports.billable') }}</SelectItem>
        <SelectItem value="no">{{ $t('reports.notBillable') }}</SelectItem>
      </SelectContent>
    </Select>
  </TableToolbar>

  <p v-if="mode === 'week'" class="mb-2 flex flex-wrap items-baseline justify-end gap-x-1.5 text-xs">
    <span class="font-medium">{{ $t('timesheet.weekTotal') }}:</span>
    <DayTotal v-bind="weekTotal" />
  </p>

  <DayTimeline
    v-if="view === 'calendar' && mode === 'day'"
    class="flex-1"
    :day="days[0]"
    :entries="shownEntries"
    :total="totalOf(0)"
    :work="workDays[0]"
    :now="timer.now"
    :events="calendarEvents"
    :meeting-state="meetingState"
    :others="shownOthers"
    @edit="openPopover"
    @create="createAt"
    @absence="openAbsence"
    @create-range="createRange"
    @track="openItem"
  />

  <EntryCalendar
    v-else-if="view === 'calendar'"
    class="min-h-80 flex-1"
    :days="days"
    :entries="shownEntries"
    :totals="days.map((_, i) => totalOf(i))"
    :work-days="workDays"
    :now="timer.now"
    :events="calendarEvents"
    :meeting-state="meetingState"
    :others="shownOthers"
    @edit="openPopover"
    @create="openNew"
    @absence="openAbsence"
    @create-range="createRange"
    @resize="resizeEntry"
    @preview="dragTimes = $event"
    @track="openItem"
  />

  <EmptyState v-else-if="groups.every((g) => g.entries.length === 0 && g.events.length === 0 && g.others.length === 0 && g.busy.length === 0)" :icon="Clock" :text="hasFilter ? $t('timesheet.noMatch') : $t('timesheet.empty')">
    <Button v-if="hasFilter" variant="outline" @click="clearFilter"><X /> {{ $t('reports.clearFilter') }}</Button>
    <Button v-else variant="outline" @click="openNew()"><Plus /> {{ $t('timesheet.addEntry') }}</Button>
  </EmptyState>

  <template v-else>
  <!-- Constant room below the table, so the last rows can scroll above the bar. -->
  <div class="mb-16 overflow-x-auto rounded-lg border">
    <table class="w-full text-sm">
      <thead class="text-left text-xs text-muted-foreground">
        <tr class="border-b">
          <th class="w-8 py-2 pr-0 pl-3">
            <Checkbox
              class="flex"
              :model-value="checkState(visibleEntries)"
              :aria-label="$t('timesheet.bulk.selectAll')"
              @update:model-value="setSelected(visibleEntries, $event === true)"
            />
          </th>
          <SortHead v-if="withPeople" :sort="sort" column="person" class="w-32 px-3 py-2 font-medium">{{ $t('timesheet.person') }}</SortHead>
          <SortHead :sort="sort" column="time" class="w-28 px-3 py-2 font-medium">{{ $t('timesheet.time') }}</SortHead>
          <SortHead :sort="sort" column="duration" class="w-20 px-3 py-2 font-medium">{{ $t('timesheet.duration') }}</SortHead>
          <SortHead :sort="sort" column="activity" class="px-3 py-2 font-medium">{{ $t('entry.activity') }}</SortHead>
          <SortHead :sort="sort" column="project" class="px-3 py-2 font-medium">{{ $t('entry.project') }}</SortHead>
          <SortHead :sort="sort" column="tags" class="px-3 py-2 font-medium">{{ $t('entry.tags') }}</SortHead>
          <SortHead :sort="sort" column="note" class="px-3 py-2 font-medium">{{ $t('timesheet.titleColumn') }}</SortHead>
          <SortHead :sort="sort" column="place" class="px-3 py-2 font-medium">{{ $t('meetings.location') }}</SortHead>
          <SortHead :sort="sort" column="people" class="px-3 py-2 font-medium">{{ $t('meetings.attendees') }}</SortHead>
          <th class="w-40 px-1 py-2"><span class="sr-only">{{ $t('common.edit') }}</span></th>
        </tr>
      </thead>
      <tbody v-for="group in orderedGroups" :key="group.day.from">
        <tr class="border-b bg-muted/40">
          <th class="w-8 py-1.5 pr-0 pl-3">
            <Checkbox
              v-if="group.entries.length"
              class="flex"
              :model-value="checkState(group.entries)"
              :aria-label="$t('timesheet.bulk.selectDay')"
              @update:model-value="setSelected(group.entries, $event === true)"
            />
          </th>
          <th :colspan="withPeople ? 10 : 9" class="px-3 py-1.5 text-left font-normal">
            <div class="flex items-center justify-between gap-3">
              <span class="font-medium">{{ format.day(group.day.from) }}</span>
              <DayStatus v-if="group.work" :day="group.work" :holiday-name="holidayName(group.work.date)" />
              <span v-else class="text-muted-foreground">
                {{ $t('timesheet.dayTotal') }}:
                <span class="font-medium tabular-nums text-foreground">{{ settings.formatDuration(group.totalMs) }} h</span>
              </span>
            </div>
          </th>
        </tr>
        <template v-for="row in sortRows(group.rows)" :key="row.key">
        <tr
          v-if="row.kind === 'event'"
          class="group cursor-pointer border-b text-muted-foreground last:border-b-0 hover:bg-muted/30"
          :class="[isAbsence(row.item) ? 'absent-stripes' : '', isRequested(row.item) ? 'absent-hatch-pending' : '', declined(row.item) ? 'opacity-55' : '']"
          :title="isAbsence(row.item) ? undefined : $t('timesheet.trackEvent')"
          @click="isAbsence(row.item) ? openAbsence(row.item) : isMine(occOf(row.item)) ? openMeetingForm(occOf(row.item)!.meeting, null, row.item) : openItemInDialog(row.item)"
        >
          <td class="w-8 py-1.5 pr-0 pl-3" />
          <td v-if="withPeople" class="px-3 py-1.5">{{ $t('timesheet.me') }}</td>
          <td class="whitespace-nowrap px-3 py-1.5 tabular-nums">{{ isAbsence(row.item) ? absencePeriod(row.item) : `${format.time(row.item.startAt)}–${format.time(row.item.endAt)}` }}</td>
          <td class="whitespace-nowrap px-3 py-1.5 tabular-nums">{{ isAbsence(row.item) ? '–' : settings.formatDuration(row.item.endAt - row.item.startAt) }}</td>
          <td class="max-w-44 px-3 py-1.5">
            <ActivityLabel v-if="row.item.activityId" :activity="activities.byId.get(row.item.activityId)" />
            <span v-else>–</span>
          </td>
          <td class="max-w-56 px-3 py-1.5">
            <ProjectDot v-if="row.item.projectId" :project="projects.byId.get(row.item.projectId) ?? null" show-alias />
            <span v-else>–</span>
          </td>
          <td class="whitespace-nowrap px-3 py-1.5"><TagList :ids="row.item.tagIds" /></td>
          <td class="max-w-0 w-full truncate px-3 py-1.5" :title="row.item.title">
            <span class="font-medium text-foreground" :class="declined(row.item) ? 'line-through' : ''">{{ row.item.title }}</span><span v-if="isAbsence(row.item) && row.item.detail"> · {{ row.item.detail }}</span>
            <span v-if="occOf(row.item) && organizerNote(occOf(row.item)!)" class="ml-2 text-xs">{{ organizerNote(occOf(row.item)!) }}</span>
          </td>
          <td class="max-w-40 truncate px-3 py-1.5" :title="isAbsence(row.item) ? undefined : (row.item.detail ?? undefined)">{{ isAbsence(row.item) ? '' : row.item.detail || '–' }}</td>
          <td class="px-3 py-1.5">
            <MeetingPeople v-if="occOf(row.item) && occOf(row.item)!.meeting.attendeeIds.length" :occurrence="occOf(row.item)!" />
          </td>
          <td class="px-1 py-0.5" @click.stop>
            <div v-if="!isAbsence(row.item)" class="flex items-center justify-end gap-1">
              <template v-if="occOf(row.item)">
                <DropdownMenu v-if="isAsked(occOf(row.item)!)">
                  <DropdownMenuTrigger as-child>
                    <Button size="icon" variant="ghost" class="size-7" :class="STATUS_COLOR[statusKey(occOf(row.item)!)]" :title="statusTitle(occOf(row.item)!)" :aria-label="statusTitle(occOf(row.item)!)">
                      <component :is="STATUS_ICON[statusKey(occOf(row.item)!)]" />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end" class="min-w-52">
                    <DropdownMenuItem v-for="a in answerChoices(occOf(row.item)!)" :key="a.key" @select="answerMeeting(occOf(row.item)!, a.status, a.all)">
                      <span class="flex-1">{{ a.label }}</span><Check v-if="a.current" class="size-4" />
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
                <span v-else class="flex size-7 items-center justify-center" :class="STATUS_COLOR[statusKey(occOf(row.item)!)]" :title="statusTitle(occOf(row.item)!)"><component :is="STATUS_ICON[statusKey(occOf(row.item)!)]" class="size-4" /></span>
              </template>
              <div class="flex w-14 justify-end opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
                <Button v-if="isMine(occOf(row.item))" size="icon" variant="ghost" class="size-7" :title="$t('meetings.edit')" @click="openMeetingForm(occOf(row.item)!.meeting, null, row.item)"><Pencil /></Button>
                <Button size="icon" variant="ghost" class="size-7" :title="$t('timesheet.trackEvent')" @click="track(row.item)"><Play /></Button>
              </div>
            </div>
          </td>
        </tr>
        <tr
          v-else-if="row.kind === 'entry'"
          class="group cursor-pointer border-b last:border-b-0 hover:bg-muted/30"
          :class="selected.has(row.entry.id) ? 'bg-muted/50' : ''"
          @click="openEdit(row.entry)"
        >
          <td class="w-8 py-1.5 pr-0 pl-3" @click.stop>
            <Checkbox
              class="flex"
              :model-value="selected.has(row.entry.id)"
              :aria-label="$t('timesheet.bulk.select')"
              @update:model-value="setSelected([row.entry], $event === true)"
            />
          </td>
          <td v-if="withPeople" class="whitespace-nowrap px-3 py-1.5">{{ $t('timesheet.me') }}</td>
          <td class="whitespace-nowrap px-3 py-1.5 tabular-nums text-muted-foreground">
            {{ format.time(row.entry.startAt) }}–{{ row.entry.endAt === null ? '' : format.time(row.entry.endAt) }}
            <sup
              v-if="row.entry.endAt !== null && daysBetween(row.entry.startAt, row.entry.endAt) > 0"
              class="text-[10px] font-medium text-foreground"
              :title="format.day(row.entry.endAt)"
            >+{{ daysBetween(row.entry.startAt, row.entry.endAt) }}</sup>
          </td>
          <td
            class="whitespace-nowrap px-3 py-1.5 font-medium tabular-nums"
            :class="row.entry.endAt === null ? 'text-green-600 dark:text-green-400' : ''"
          >
            <span v-if="row.entry.billable" class="mr-1 text-xs font-normal text-muted-foreground" :title="$t('entry.billable')">€</span>
            {{ settings.formatDuration(durationMs(row.entry)) }}
          </td>
          <td class="max-w-44 px-3 py-1.5">
            <ActivityLabel :activity="row.entry.activityId ? activities.byId.get(row.entry.activityId) : null" />
          </td>
          <td class="max-w-56 px-3 py-1.5">
            <ProjectDot :project="row.entry.projectId ? projects.byId.get(row.entry.projectId) : null" show-alias />
          </td>
          <td class="whitespace-nowrap px-3 py-1.5"><TagList :ids="row.entry.tagIds" /></td>
          <td class="max-w-0 w-full truncate px-3 py-1.5 text-muted-foreground" :title="row.entry.note"><EntryFieldChips :fields="row.entry.addonFields" class="mr-2" />{{ row.entry.note }}</td>
          <td class="px-3 py-1.5" /><td class="px-3 py-1.5" />
          <td class="px-1 py-0.5" @click.stop>
            <div class="flex justify-end opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
              <Button v-if="row.entry.endAt !== null" size="icon" variant="ghost" class="size-7" :title="$t('timer.continue')" @click="continueEntry(row.entry)"><Play /></Button>
              <Button size="icon" variant="ghost" class="size-7" :title="$t('common.edit')" @click="openEdit(row.entry)"><Pencil /></Button>
              <Button size="icon" variant="ghost" class="size-7" :title="$t('timesheet.split')" :disabled="row.entry.locked" @click="openSplit(row.entry)"><Scissors /></Button>
              <Button v-if="row.entry.endAt !== null" size="icon" variant="ghost" class="size-7" :title="$t('timesheet.duplicate')" @click="duplicate(row.entry)"><Copy /></Button>
              <Button size="icon" variant="ghost" class="size-7" :title="$t('common.delete')" :disabled="row.entry.locked" @click="askDelete(row.entry)"><Trash2 /></Button>
            </div>
          </td>
        </tr>
        <tr v-else-if="row.kind === 'other'" class="border-b text-muted-foreground last:border-b-0">
          <td class="w-8 py-1.5 pr-0 pl-3" />
          <td class="whitespace-nowrap px-3 py-1.5 font-medium text-foreground">{{ row.o.name }}</td>
          <td class="whitespace-nowrap px-3 py-1.5 tabular-nums">{{ format.time(row.o.entry.startAt) }}–{{ row.o.entry.endAt === null ? '' : format.time(row.o.entry.endAt) }}</td>
          <td class="whitespace-nowrap px-3 py-1.5 font-medium tabular-nums">{{ settings.formatDuration(durationMs(row.o.entry)) }}</td>
          <td class="max-w-44 px-3 py-1.5"><ActivityLabel :activity="row.o.entry.activityId ? activities.byId.get(row.o.entry.activityId) : null" /></td>
          <td class="max-w-56 px-3 py-1.5"><ProjectDot :project="row.o.entry.projectId ? projects.byId.get(row.o.entry.projectId) : null" show-alias /></td>
          <td class="whitespace-nowrap px-3 py-1.5"><TagList :ids="row.o.entry.tagIds" /></td>
          <td class="max-w-0 w-full truncate px-3 py-1.5" :title="row.o.entry.note"><EntryFieldChips :fields="row.o.entry.addonFields" class="mr-2" />{{ row.o.entry.note }}</td>
          <td class="px-3 py-1.5" /><td class="px-3 py-1.5" />
          <td class="px-1 py-0.5" />
        </tr>
        </template>
        <tr v-for="b in group.busy" :key="`${b.name}/${b.kind}/${b.from}`" class="border-b text-muted-foreground last:border-b-0" :class="b.kind === 'absence' ? 'absent-stripes' : ''">
          <td class="w-8 py-1.5 pr-0 pl-3" />
          <td class="whitespace-nowrap px-3 py-1.5 font-medium text-foreground">{{ b.name }}</td>
          <td class="whitespace-nowrap px-3 py-1.5 tabular-nums">{{ b.kind === 'absence' && b.from <= group.day.from && b.to >= group.day.to ? $t('timesheet.allDay') : `${format.time(Math.max(b.from, group.day.from))}–${format.time(Math.min(b.to, group.day.to))}` }}</td>
          <td class="px-3 py-1.5 italic" colspan="7">{{ b.kind === 'absence' ? $t('timesheet.absent') : $t('timesheet.busy') }}</td>
          <td class="px-1 py-0.5" />
        </tr>
        <tr v-if="group.entries.length === 0 && group.events.length === 0 && group.others.length === 0 && group.busy.length === 0" class="border-b last:border-b-0">
          <td :colspan="withPeople ? 11 : 10" class="px-3 py-6 text-center text-muted-foreground">{{ $t('timesheet.empty') }}</td>
        </tr>
      </tbody>
    </table>
  </div>
  <!-- Bulk actions: float at the bottom of the page. The zero-height wrapper
       keeps the table from moving; `mt-auto` (the page is a full-height
       column) puts it at the bottom on short tables, `sticky` on long ones. -->
  <div class="pointer-events-none sticky bottom-6 z-20 mt-auto h-0">
    <Transition
      enter-from-class="translate-y-2 opacity-0"
      leave-to-class="translate-y-2 opacity-0"
      enter-active-class="transition duration-150"
      leave-active-class="transition duration-150"
    >
    <div
      v-if="selectedEntries.length"
      class="pointer-events-auto absolute bottom-0 left-1/2 flex w-max max-w-full -translate-x-1/2 flex-wrap items-center gap-2 rounded-lg border bg-background px-3 py-2 text-sm shadow-lg"
    >
      <span class="font-medium">{{ $t('timesheet.bulk.selected', selectedEntries.length) }}</span>
      <div class="flex flex-wrap items-center gap-2">
        <DropdownMenu>
          <DropdownMenuTrigger as-child>
            <Button size="sm" variant="outline">{{ $t('entry.activity') }} <ChevronDown /></Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" class="max-h-72 overflow-y-auto">
            <DropdownMenuItem v-for="a in activities.active" :key="a.id" @select="bulkUpdate({ activityId: a.id })">
              <ActivityLabel :activity="a" />
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
        <DropdownMenu>
          <DropdownMenuTrigger as-child>
            <Button size="sm" variant="outline">{{ $t('entry.project') }} <ChevronDown /></Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" class="max-h-72 overflow-y-auto">
            <DropdownMenuItem @select="bulkUpdate({ setProject: true, projectId: null })">
              <ProjectDot :project="null" />
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem v-for="p in projects.active" :key="p.id" @select="bulkUpdate({ setProject: true, projectId: p.id })">
              <ProjectDot :project="p" show-alias />
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
        <DropdownMenu>
          <DropdownMenuTrigger as-child>
            <Button size="sm" variant="outline">{{ $t('entry.tags') }} <ChevronDown /></Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuSub>
              <DropdownMenuSubTrigger>{{ $t('timesheet.bulk.addTag') }}</DropdownMenuSubTrigger>
              <DropdownMenuSubContent class="max-h-72 overflow-y-auto">
                <DropdownMenuItem v-for="tag in tags.all" :key="tag.id" @select="bulkUpdate({ addTagIds: [tag.id] })">
                  <span class="size-2.5 rounded-full" :style="{ backgroundColor: tag.color }" />
                  {{ tag.name }}
                  <span v-if="tag.projectId" class="text-xs text-muted-foreground">· {{ projects.byId.get(tag.projectId)?.name }}</span>
                </DropdownMenuItem>
                <DropdownMenuItem v-if="tags.all.length === 0" disabled>{{ $t('common.none') }}</DropdownMenuItem>
              </DropdownMenuSubContent>
            </DropdownMenuSub>
            <DropdownMenuSub>
              <DropdownMenuSubTrigger :disabled="selectedTags.length === 0">{{ $t('timesheet.bulk.removeTag') }}</DropdownMenuSubTrigger>
              <DropdownMenuSubContent class="max-h-72 overflow-y-auto">
                <DropdownMenuItem v-for="tag in selectedTags" :key="tag.id" @select="bulkUpdate({ removeTagIds: [tag.id] })">
                  <span class="size-2.5 rounded-full" :style="{ backgroundColor: tag.color }" />
                  {{ tag.name }}
                </DropdownMenuItem>
              </DropdownMenuSubContent>
            </DropdownMenuSub>
          </DropdownMenuContent>
        </DropdownMenu>
        <DropdownMenu>
          <DropdownMenuTrigger as-child>
            <Button size="sm" variant="outline">{{ $t('entry.billable') }} <ChevronDown /></Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem @select="bulkUpdate({ billable: true })">{{ $t('reports.billable') }}</DropdownMenuItem>
            <DropdownMenuItem @select="bulkUpdate({ billable: false })">{{ $t('reports.notBillable') }}</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
        <Button size="sm" variant="outline" :disabled="!canMerge" :title="canMerge ? undefined : $t('timesheet.bulk.mergeFinished')" @click="openMerge"><Merge /> {{ $t('timesheet.bulk.merge') }}</Button>
        <Button size="sm" variant="outline" class="text-destructive" @click="bulkDeleteOpen = true"><Trash2 /> {{ $t('common.delete') }}</Button>
        <Button size="icon" variant="ghost" class="size-7" :title="$t('timesheet.bulk.clear')" :aria-label="$t('timesheet.bulk.clear')" @click="selected = new Set()">
          <X />
        </Button>
      </div>
    </div>
    </Transition>
  </div>
  </template>

  <EntryPopover
    v-model:open="popoverOpen"
    :entry="popoverEntry"
    :reference="popoverAnchor"
    :times="dragTimes?.id === popoverId ? dragTimes : null"
    @continue="continueEntry"
    @duplicate="duplicate"
    @split="openSplit"
    @delete="askDelete"
    @more="openEdit"
  />
  <AddDialog
    v-model:entry-open="entryDialogOpen"
    v-model:meeting-open="mtgFormOpen"
    :entry="editing"
    :day="newEntryDay"
    :draft="draft"
    :merge="merging"
    :meeting="mtgEditing"
    :meeting-draft="mtgDraft"
    :track-item="mtgItem"
    @saved="loadOccurrences"
    @entry-saved="selected = new Set()"
    @track="track"
    @to-meeting="openMeetingForm(null, $event)"
    @to-entry="meetingToEntry"
  />
  <ConfirmDialog v-model:open="confirmOpen" :title="$t('timesheet.deleteConfirm')" @confirm="confirmDelete" />
  <ConfirmDialog
    v-model:open="bulkDeleteOpen"
    :title="$t('timesheet.bulk.deleteConfirm', selectedEntries.length)"
    @confirm="bulkDelete"
  />
  <Dialog v-model:open="splitOpen">
    <DialogContent :aria-describedby="undefined" class="sm:max-w-xs">
      <DialogHeader>
        <DialogTitle>{{ $t('timesheet.split') }}</DialogTitle>
      </DialogHeader>
      <form class="grid gap-4" @submit.prevent="confirmSplit">
        <div class="grid gap-2">
          <Label for="split-at">{{ $t('timesheet.splitAt') }}</Label>
          <TimeInput id="split-at" v-model="splitTime" required />
        </div>
        <DialogFooter>
          <Button type="button" variant="outline" @click="splitOpen = false">{{ $t('common.cancel') }}</Button>
          <Button type="submit">{{ $t('timesheet.split') }}</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
  <MeetingDetailsDialog v-model:open="meetingDialogOpen" :item="meetingItem" :can-edit="openedMine" @edit="openMeetingForm($event, null, meetingItem)" @answered="loadOccurrences" @track="track" />
  <MeetingPopover v-model:open="meetingOpen" :item="meetingItem" :reference="meetingAnchor" :can-edit="openedMine" @edit="openMeetingForm($event, null, meetingItem)" @answered="loadOccurrences" @track="track" />
</template>
