// Add-ons' fields on time entries (docs/addons.md): `<addon id>/<field key>` → value and label.
// Everything shown here comes from add-ons: it is only ever rendered as text.

import type { EntryFieldValue } from '@/bindings'

export type EntryFields = { [key in string]: EntryFieldValue }

/** Most fields one entry holds. */
export const MAX_ENTRY_FIELDS = 8
/** Pause after typing before the add-on is asked. */
export const SEARCH_DELAY_MS = 250

export const entryFieldKey = (addonId: string, field: string) => `${addonId}/${field}`

/** The fields of an entry in a stable order. */
export function fieldList(fields: EntryFields | null | undefined): { key: string; value: EntryFieldValue }[] {
  return Object.entries(fields ?? {})
    .flatMap(([key, value]) => (value ? [{ key, value }] : []))
    .sort((a, b) => a.key.localeCompare(b.key))
}

/** `fields` with `key` set to `value`, or without it (`null`). */
export function withField(fields: EntryFields, key: string, value: EntryFieldValue | null): EntryFields {
  const next = { ...fields }
  if (value) next[key] = value
  else delete next[key]
  return next
}

/** What combined entries start with: the earliest entry's fields, plus what later ones add. */
export function combinedFields(entries: { startAt: number; addonFields?: EntryFields }[]): EntryFields {
  const out: EntryFields = {}
  for (const entry of [...entries].sort((a, b) => a.startAt - b.startAt)) {
    for (const { key, value } of fieldList(entry.addonFields)) {
      if (!(key in out) && Object.keys(out).length < MAX_ENTRY_FIELDS) out[key] = value
    }
  }
  return out
}

/** Whether two sets of fields name the same values (references are the add-ons' business). */
export function sameFields(a: EntryFields | null | undefined, b: EntryFields | null | undefined): boolean {
  const text = (f: EntryFields | null | undefined) => JSON.stringify(fieldList(f).map(({ key, value }) => [key, value.value, value.label ?? '']))
  return text(a) === text(b)
}

/** The note after picking a search result: the label, if there was no note. */
export function noteAfterPick(note: string, label: string): string {
  return note.trim() ? note : label
}

export interface SearchState<T> {
  results: T[]
  error: string | null
  busy: boolean
}

/**
 * Searches after a pause in typing. Only the answer to the latest query is delivered; `cancel` drops a pending
 * search and any answer still on its way.
 */
export function debouncedSearch<T>(
  search: (query: string) => Promise<T[]>,
  deliver: (state: SearchState<T>) => void,
  delay = SEARCH_DELAY_MS,
) {
  let timer: ReturnType<typeof setTimeout> | undefined
  let latest = 0
  function cancel() {
    clearTimeout(timer)
    latest++
  }
  function run(query: string) {
    cancel()
    const mine = latest
    deliver({ results: [], error: null, busy: true })
    timer = setTimeout(async () => {
      try {
        const results = await search(query)
        if (mine === latest) deliver({ results, error: null, busy: false })
      } catch (err) {
        if (mine === latest) deliver({ results: [], error: err instanceof Error ? err.message : String(err), busy: false })
      }
    }, delay)
  }
  return { run, cancel }
}
