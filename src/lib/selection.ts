/** Header checkbox state: all, some (indeterminate) or none of `ids` selected. */
export function selectionState(ids: readonly string[], selected: ReadonlySet<string>): boolean | 'indeterminate' {
  const count = ids.filter((id) => selected.has(id)).length
  return count === 0 ? false : count === ids.length ? true : 'indeterminate'
}

/** The selection with `ids` added or removed. */
export function withSelected(selected: ReadonlySet<string>, ids: readonly string[], on: boolean): Set<string> {
  const next = new Set(selected)
  for (const id of ids) {
    if (on) next.add(id)
    else next.delete(id)
  }
  return next
}
