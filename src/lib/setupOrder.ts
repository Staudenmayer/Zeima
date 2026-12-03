/**
 * Order of the setup writes. Saving week start or time zone makes the window
 * reload (see plugins/backend.ts), so those settings go last: by then the
 * "setup done" marker (the country) is stored and a reload cannot reopen the
 * wizard with half-saved data.
 */
export async function applyInOrder(steps: {
  /** Everything that does not reload the window. */
  data: () => Promise<void>
  /** Marks the setup as done (the country). */
  markDone: () => Promise<void>
  /** Settings that may reload the window. */
  reloading: () => Promise<void>
}) {
  await steps.data()
  await steps.markDone()
  await steps.reloading()
}
