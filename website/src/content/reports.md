# Reports and exports

The dashboard shows how your day and week are going. The Reports page answers questions about any period and exports
the result.

## Dashboard

The dashboard shows time tracked today and this week against your target, time per day, this week's projects, project
budgets that you have set, and this month's cost centers.

## Build a report

1. Choose a period: this or last week, month or year, or a custom range.
2. Filter by activity, project, tag, cost center, or whether the time is billable.
3. Group by activity, project, tag, cost center, billable, day, week or month. You can add a second level.

Switch between the **Summary** and the list of **Entries**. In an organization, people whose role lets them see other
people's time also get a team view.

### How durations add up

- Only the part of an entry inside the chosen period is counted.
- Overlapping entries each count in full. This differs from [worked time](work-time.md), where overlaps count once.
- An entry with several tags counts once per tag, so tag rows can add up to more than the total.

## Cost centers

Add the cost centers your accounting uses, with a code, a name, an optional parent and a validity range. An entry
gets its cost center from the value you set on it, otherwise from its project's default, otherwise from your default.
In an organization the list is shared and managed by people with the permission to do so.

## Exports

| Export | Contents |
|---|---|
| Excel (XLSX) | The summary and the entries. |
| CSV: entries | One row per entry: date, start, end, hours, activity, project, project code, client, tags, cost center, billable, note. |
| CSV: summary | One row per group with hours, billable hours and number of entries, then a total. |
| Monthly timesheet (PDF) | A printable month with worked time, breaks, difference and time per project, with lines for signatures. Choose print, then save as PDF. |
| Addon formats | Export formats added by [addons](addons.md). |

Hours are exported as decimal hours. Column titles are English or German, and dates and times follow your region
settings. Text that a spreadsheet could run as a formula is prefixed with an apostrophe.

## Export all data

Under **Settings → Data** you can export everything you tracked and set up as one JSON file. The same page imports
detailed CSV exports from Toggl or Clockify.
