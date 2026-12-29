// The sheets every page can open. They are rendered once, by the touch layout.
import { reactive } from 'vue'
import type { MeetingOccurrence, TimeEntry } from '@/bindings'
import type { EntryDraft } from '@/composables/useEntryForm'
import type { Template } from '../lib/templates'

export interface StartPreset {
  activityId?: string | null
  projectId?: string | null
  taskId?: string | null
}

export const sheets = reactive({
  start: null as { preset: StartPreset } | null,
  entry: null as { entry: TimeEntry | null; day?: number; draft?: EntryDraft } | null,
  meeting: null as { occurrence: MeetingOccurrence | null; day?: number; times?: { startAt: number; endAt: number } } | null,
  template: null as { template: Template | null } | null,
  workspace: false,
  /** The tablet's account dialog; `accountFrom` is where the phone's account page goes back to. */
  account: false,
  accountFrom: '/',
})

export const openStart = (preset: StartPreset = {}) => (sheets.start = { preset })
/** `null` creates a new entry on `day` (unix ms, default today), prefilled by `draft`. */
export const openEntry = (entry: TimeEntry | null, day?: number, draft?: EntryDraft) => (sheets.entry = { entry, day, draft })
/** `null` creates a new meeting. */
export const openMeeting = (occurrence: MeetingOccurrence | null, when: { day?: number; times?: { startAt: number; endAt: number } } = {}) =>
  (sheets.meeting = { occurrence, ...when })
/** `null` creates a new quick start template. */
export const openTemplate = (template: Template | null) => (sheets.template = { template })
export const openWorkspaces = () => (sheets.workspace = true)
