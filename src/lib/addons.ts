// Display helpers for addon permissions and hooks.

import type { AddonInfo, Hook, Permission } from '@/bindings'

/** i18n key suffix per permission (keys cannot contain ':'). */
export const PERMISSION_KEYS: Record<Permission, string> = {
  'entries:read': 'entriesRead',
  'entries:write': 'entriesWrite',
  'entries:fields': 'entriesFields',
  'projects:read': 'projectsRead',
  'activities:read': 'activitiesRead',
  'tags:read': 'tagsRead',
  'cost-centers:read': 'costCentersRead',
  'meetings:read': 'meetingsRead',
  'meetings:respond': 'meetingsRespond',
  'people:read': 'peopleRead',
  'absences:read': 'absencesRead',
  'work:read': 'workRead',
  notify: 'notify',
  network: 'network',
}

/** i18n key suffix per hook. */
export const HOOK_KEYS: Record<Hook, string> = {
  'entry.started': 'entryStarted',
  'entry.stopped': 'entryStopped',
  'entry.created': 'entryCreated',
  'entry.updated': 'entryUpdated',
  'entry.deleted': 'entryDeleted',
  'day.closed': 'dayClosed',
  'meeting.changed': 'meetingChanged',
  'absence.changed': 'absenceChanged',
  'report.export': 'reportExport',
  'quickswitch.suggest': 'quickswitchSuggest',
  'schedule.tick': 'scheduleTick',
  'timeline.events': 'timelineEvents',
  'meeting.responses': 'meetingResponses',
  'entry_field.search': 'entryFieldSearch',
}

/** What the Addons page offers for an add-on besides removing it. Nothing while it is paused: it belongs to an account that is not signed in. */
export function addonControls(addon: Pick<AddonInfo, 'paused' | 'manifest'>) {
  const usable = !addon.paused
  return {
    settings: usable && !!addon.manifest?.settings?.length,
    toggle: usable,
    accounts: usable && !!addon.manifest?.oauth?.length,
  }
}
