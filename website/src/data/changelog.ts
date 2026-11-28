export interface ReleaseGroup {
  name: string
  items: string[]
}
export interface Release {
  id: string
  version: string
  date: string
  headline: string
  groups: ReleaseGroup[]
}

const mk = (id: string, version: string, date: string, headline: string, groups: [name: string, items: string[]][]): Release => ({ id, version, date, headline, groups: groups.map(([name, items]) => ({ name, items })) })

export const releases: Release[] = [
  mk('v6', '1.0.0-alpha.6', '21 Nov 2026', 'A server you can run on several replicas, and a security pass over organizations and add-ons.', [
    ['New', ['The API can run as several copies that share state through PostgreSQL: graceful drain on shutdown, a Postgres bus and database-backed presence.']],
    ['Security', ['Hardened add-on HTTP access, workspace scoping and organization permissions.', 'Closed race, overflow and outgoing-traffic gaps in organizations, billing and add-ons.', 'When a member leaves or is removed, the organization’s data is removed from their devices; the server keeps their time entries and pauses for auditing.']],
    ['Fixed', ['Linux idle and lock detection ported to zbus 6.3.']],
  ]),
  mk('v5', '1.0.0-alpha.5', '16 Nov 2026', 'One dialog to add an entry or a meeting.', [
    ['New', ['A single add dialog for entries and meetings with a sliding switch, a tag input, place and attendee fields and a note toolbar.']],
    ['Improved', ['The old meeting dialog is gone, replaced by the new meeting form.']],
  ]),
  mk('v4', '1.0.0-alpha.4', '16 Nov 2026', 'Team views and a bigger addon SDK.', [
    ['New', ['Team report as a view in Reports.', 'Group catalog and team pages as tabs.', 'Addon SDK 1.0 with meetings, absences, work days, activities and new events.']],
    ['Improved', ['Online sidebar with offline members, collapsible departments and profile cards.', 'Archive filter for activities and an archive button for projects.']],
  ]),
  mk('v3', '1.0.0-alpha.3', '15 Nov 2026', 'The tray tells you what is running.', [
    ['New', ['Tray badge shows your status and the timer.', 'Follow accepted meetings.', 'Meetings and approvals now live in the Timesheet and Absences.']],
    ['Improved', ['Wider two-column entry and meeting dialogs of one height.', 'Timesheet columns: duration second, then title, place and people.', 'The timer restarts on the new day after a night stop.']],
    ['Fixed', ['The tray’s recent activities list.']],
  ]),
  mk('v2', '1.0.0-alpha.2', '14 Nov 2026', 'Meetings with attendees, and profile pictures.', [
    ['New', ['Answer a single date of a repeating meeting, with participants and their answers.', 'Profile pictures and presence statuses.', 'Table search.', 'A calendar picker for dates and a month calendar filter.']],
    ['Fixed', ['Changing your answer to a meeting updates it instead of failing.']],
  ]),
  mk('v1', '1.0.0-alpha.1', '14 Nov 2026', 'Sync that keeps up with you.', [
    ['New', ['Changes are sent soon after you make them, with the sync status shown.', 'Display settings sync between devices.', 'Conflict comparison with clearer conflict messages.']],
    ['Fixed', ['Server migrations no longer race when they run at the same time.']],
  ]),
  mk('v0', '1.0.0-alpha.0', '12 Nov 2026', 'The first alpha.', [
    ['New', ['The new Zeima logo.', 'A setup wizard on first start.']],
    ['Fixed', ['Quick switch and prompt windows have rounded corners on Windows and macOS.']],
  ]),
]

export const latestVersion = releases[0].version
