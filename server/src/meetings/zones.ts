// Wall-clock days in a time zone, as unix milliseconds.

const OFFSET_PARTS = ['year', 'month', 'day', 'hour', 'minute', 'second'] as const

/** Offset of `tz` from UTC at the instant `ms`, in milliseconds. */
function offsetMs(ms: number, tz: string): number {
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone: tz,
    hourCycle: 'h23',
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  }).formatToParts(new Date(ms))
  const v = Object.fromEntries(parts.filter((p) => (OFFSET_PARTS as readonly string[]).includes(p.type)).map((p) => [p.type, Number(p.value)]))
  return Date.UTC(v.year!, v.month! - 1, v.day!, v.hour!, v.minute!, v.second!) - Math.floor(ms / 1000) * 1000
}

/** The instant the clocks of `tz` show `time` (`HH:MM`) on `date`: in a gap an hour later, the earlier one of two. */
export function wallTime(date: string, time: string, tz: string): number {
  const [y, m, d] = date.split('-').map(Number) as [number, number, number]
  const [hour, minute] = time.split(':').map(Number) as [number, number]
  const wall = Date.UTC(y, m - 1, d, hour, minute)
  // The offsets on either side of a change of that day.
  const before = offsetMs(wall - 86_400_000, tz)
  const after = offsetMs(wall + 86_400_000, tz)
  const fits = [wall - before, wall - after].filter((t) => t + offsetMs(t, tz) === wall)
  return fits.length ? Math.min(...fits) : wall - before
}

/** Midnight at the start of `date` (`YYYY-MM-DD`) in `tz`, as unix ms. */
export function startOfDay(date: string, tz: string): number {
  const [y, m, d] = date.split('-').map(Number) as [number, number, number]
  const wall = Date.UTC(y, m - 1, d)
  // The offset at midnight itself; one correction covers a change of offset on that day.
  const first = wall - offsetMs(wall, tz)
  return wall - offsetMs(first, tz)
}
