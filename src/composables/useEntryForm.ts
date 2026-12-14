import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { commands, type EntryInput, type TimeEntry } from '@/bindings'
import { combinedFields, noteAfterPick, sameFields, type EntryFields } from '@/lib/entryFields'
import { call, errorMessage } from '@/lib/ipc'
import { HOUR, addDays, daysBetween, fromInputs, parseDate, rangeFromDates, toDateInput, toTimeInput } from '@/lib/time'
import { useProjectsStore } from '@/stores/projects'
import { useTasksStore } from '@/stores/tasks'
import { useTagsStore } from '@/stores/tags'

/** Prefilled values of a new entry. */
export interface EntryDraft {
  startAt: number
  endAt: number
  activityId: string | null
  projectId: string | null
  tagIds: string[]
  note: string
  taskId?: string | null
  /** Where the draft comes with its own (a meeting): otherwise the project's default and automatic. */
  billable?: boolean
  costCenterId?: string | null
}

/**
 * Form state for creating or editing an entry, shared by the entry dialog
 * and the calendar's edit popover.
 *
 * @param entry  the entry to edit; `null` creates a new one
 * @param day    day preselected for new entries (unix ms)
 * @param draft  values for a new entry (e.g. from a calendar event)
 */
export function useEntryForm(
  entry: () => TimeEntry | null,
  day: () => number | undefined = () => undefined,
  draft: () => EntryDraft | null = () => null,
  /** Ids of the entries this one replaces (combine); `null` creates or edits. */
  mergeIds: () => string[] | null = () => null,
  /** The entries being combined, for the add-on fields the combined one starts with. */
  merged: () => TimeEntry[] | null = () => null,
) {
  const { t } = useI18n()
  const projects = useProjectsStore()
  const tags = useTagsStore()
  const tasks = useTasksStore()

  const activityId = ref<string | null>(null)
  /** Set after a save attempt without activity, to highlight the field. */
  const activityMissing = ref(false)
  const projectId = ref<string | null>(null)
  /** A task that is gone (deleted, or not known here) counts as none. */
  const knownTask = (id: string | null | undefined) => (id && tasks.byId.has(id) ? id : null)
  const taskId = ref<string | null>(null)
  const tagIds = ref<string[]>([])
  /** Start date; `endDate` differs for entries spanning several days. */
  const date = ref('')
  const endDate = ref('')
  const start = ref('')
  const end = ref('')
  const note = ref('')
  const billable = ref(false)
  /** `null` = automatic (project default, then the user's default). */
  const costCenterId = ref<string | null>(null)
  /** Picked by the user; otherwise it is resolved again on save. */
  const costCenterTouched = ref(false)
  const saving = ref(false)
  /** Values of add-ons' entry fields. */
  const addonFields = ref<EntryFields>({})
  /** Changed here; otherwise they are not sent, so the entry keeps its own. */
  const addonFieldsTouched = ref(false)

  const running = computed(() => {
    const e = entry()
    return e !== null && e.endAt === null
  })

  /** Set while values are loaded, so the date watcher leaves them alone. */
  let loading = false

  /** Loads the entry's values, or defaults for a new entry. */
  function reset() {
    loading = true
    try {
      load()
    } finally {
      loading = false
    }
  }

  function load() {
    const e = entry()
    activityMissing.value = false
    if (e) {
      activityId.value = e.activityId
      projectId.value = e.projectId
      taskId.value = knownTask(e.taskId)
      tagIds.value = [...e.tagIds]
      date.value = toDateInput(e.startAt)
      endDate.value = toDateInput(e.endAt ?? e.startAt)
      start.value = toTimeInput(e.startAt)
      end.value = e.endAt === null ? '' : toTimeInput(e.endAt)
      note.value = e.note
      billable.value = e.billable
      costCenterId.value = e.costCenterId
      addonFields.value = { ...e.addonFields }
    } else {
      // New entry: the hour before now, or 09:00–10:00 on another day.
      const now = Date.now()
      const d = day() ?? now
      const isToday = toDateInput(d) === toDateInput(now)
      const startAt = isToday ? now - HOUR : fromInputs(toDateInput(d), '09:00')
      activityId.value = null
      projectId.value = null
      taskId.value = null
      tagIds.value = []
      date.value = toDateInput(d)
      endDate.value = toDateInput(startAt + HOUR)
      start.value = toTimeInput(startAt)
      end.value = toTimeInput(startAt + HOUR)
      note.value = ''
      billable.value = false
      costCenterId.value = null
      addonFields.value = combinedFields(merged() ?? [])
      const preset = draft()
      if (preset) {
        activityId.value = preset.activityId
        projectId.value = preset.projectId
        taskId.value = knownTask(preset.taskId)
        tagIds.value = [...preset.tagIds]
        date.value = toDateInput(preset.startAt)
        endDate.value = toDateInput(preset.endAt)
        start.value = toTimeInput(preset.startAt)
        end.value = toTimeInput(preset.endAt)
        note.value = preset.note
        // The project's default, as when picking it by hand.
        billable.value =
          preset.billable ?? (preset.projectId ? (projects.byId.get(preset.projectId)?.billableDefault ?? false) : false)
        costCenterId.value = preset.costCenterId ?? null
      }
    }
    addonFieldsTouched.value = false
    // A cost center that came with the draft is a choice, not the automatic one.
    costCenterTouched.value = draft()?.costCenterId != null
  }

  // The user moving the start date moves the end date along (same length).
  // Synchronous, so loading values (flagged) is never mistaken for that.
  watch(
    date,
    (next, prev) => {
      if (loading) return
      const from = parseDate(prev)
      const to = parseDate(next)
      const end = parseDate(endDate.value)
      if (!Number.isFinite(from) || !Number.isFinite(to) || !Number.isFinite(end)) return
      endDate.value = toDateInput(addDays(end, daysBetween(from, to)))
    },
    { flush: 'sync' },
  )

  /** Sets dates and times at once (e.g. from a calendar drag). */
  function setTimes(startAt: number, endAt: number | null) {
    loading = true
    try {
      date.value = toDateInput(startAt)
      start.value = toTimeInput(startAt)
      if (endAt !== null) {
        endDate.value = toDateInput(endAt)
        end.value = toTimeInput(endAt)
      }
    } finally {
      loading = false
    }
  }

  // Tags of another project do not apply: drop them in the same change,
  // so nothing (e.g. an autosave) ever sees the invalid combination.
  watch(
    projectId,
    (id) => {
      const usable = new Set(tags.usableFor(id).map((t) => t.id))
      if (tagIds.value.some((t) => !usable.has(t))) tagIds.value = tagIds.value.filter((t) => usable.has(t))
    },
    { flush: 'sync' },
  )

  // New entries take the project's billable default.
  watch(projectId, (id) => {
    if (entry()) return
    billable.value = id ? (projects.byId.get(id)?.billableDefault ?? false) : false
  })

  watch(activityId, (id) => {
    if (id) activityMissing.value = false
  })

  /** A task was picked: it fills in the project and the activity, where there are none yet. */
  function setTask(id: string | null) {
    taskId.value = id
    const task = id ? tasks.byId.get(id) : undefined
    if (!task) return
    if (!projectId.value && task.projectId) projectId.value = task.projectId
    if (!activityId.value && task.activityId) activityId.value = task.activityId
  }

  function setCostCenter(id: string | null) {
    costCenterId.value = id
    costCenterTouched.value = true
  }

  function setAddonFields(fields: EntryFields) {
    addonFields.value = fields
    addonFieldsTouched.value = true
  }

  /** A search result was picked: its label is the note, if there is none. */
  function pickedField(option: { label: string }) {
    note.value = noteAfterPick(note.value, option.label)
  }

  type Built = { input: EntryInput } | { error: 'activity' | 'time' }

  /** The form as entry input, or what is wrong with it. */
  function build(): Built {
    const e = entry()
    if (!activityId.value) return { error: 'activity' }
    let startAt: number
    let endAt: number | null
    // The inputs only have minutes: a time the user did not change keeps the stored seconds and ms.
    const keep = (ms: number | null | undefined, d: string, t: string) =>
      ms != null && toDateInput(ms) === d && toTimeInput(ms) === t ? ms : null
    if (running.value) {
      startAt = keep(e?.startAt, date.value, start.value) ?? fromInputs(date.value, start.value)
      endAt = null
    } else {
      ;({ startAt, endAt } = rangeFromDates(date.value, start.value, endDate.value || date.value, end.value))
      startAt = keep(e?.startAt, date.value, start.value) ?? startAt
      // Compared with the computed end date, so an end rolled over past midnight stays rolled over.
      if (!Number.isNaN(endAt)) endAt = keep(e?.endAt, toDateInput(endAt), end.value) ?? endAt
    }
    if (Number.isNaN(startAt) || (endAt !== null && (Number.isNaN(endAt) || endAt <= startAt))) {
      return { error: 'time' }
    }
    return {
      input: {
        activityId: activityId.value,
        projectId: projectId.value,
        taskId: taskId.value,
        startAt,
        endAt,
        tz: null,
        note: note.value,
        billable: billable.value,
        tagIds: tagIds.value,
        // Untouched: keep the entry's cost center unless the project changed.
        costCenterId: costCenterTouched.value
          ? costCenterId.value
          : e && e.projectId === projectId.value
            ? e.costCenterId
            : null,
        addonFields: addonFieldsTouched.value ? addonFields.value : null,
      },
    }
  }

  /** Times that cannot be saved (e.g. the end before the start). */
  const timeInvalid = computed(() => {
    const b = build()
    return 'error' in b && b.error === 'time'
  })

  /** The form differs from the stored entry (and is valid). */
  function changed(): boolean {
    const e = entry()
    const b = build()
    if (!e || 'error' in b) return false
    const i = b.input
    const sameTags = [...i.tagIds].sort().join() === [...e.tagIds].sort().join()
    return (
      i.activityId !== e.activityId ||
      i.projectId !== e.projectId ||
      (i.taskId ?? null) !== knownTask(e.taskId) ||
      i.startAt !== e.startAt ||
      i.endAt !== e.endAt ||
      i.note.trim() !== e.note ||
      i.billable !== e.billable ||
      !sameTags ||
      (addonFieldsTouched.value && !sameFields(i.addonFields, e.addonFields)) ||
      (costCenterTouched.value && i.costCenterId !== e.costCenterId)
    )
  }

  /** Validates and writes the entry. Returns whether it was saved. */
  async function save(): Promise<boolean> {
    const e = entry()
    const b = build()
    if ('error' in b) {
      if (b.error === 'activity') {
        activityMissing.value = true
        toast.error(t('activities.required'))
      } else {
        toast.error(t('entry.invalidTime'))
      }
      return false
    }
    saving.value = true
    try {
      const merging = mergeIds()
      if (merging) await call(commands.entryMerge(merging, b.input))
      else if (e) await call(commands.entryUpdate(e.id, b.input))
      else await call(commands.entryCreate(b.input))
      return true
    } catch (err) {
      toast.error(errorMessage(err))
      return false
    } finally {
      saving.value = false
    }
  }

  return {
    activityId,
    activityMissing,
    projectId,
    taskId,
    setTask,
    tagIds,
    date,
    endDate,
    start,
    end,
    note,
    billable,
    costCenterId,
    saving,
    running,
    timeInvalid,
    changed,
    reset,
    setTimes,
    setCostCenter,
    addonFields,
    setAddonFields,
    pickedField,
    save,
  }
}
