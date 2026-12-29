/** One day of the calendar as `TimeGrid` draws it. Minutes count from midnight. */
export interface GridDay {
  from: number
  label: string
  total: string
  today: boolean
  notes: { key: string; label: string; color: string | null }[]
  bands: { key: string; start: number; end: number; color: string | null }[]
  blocks: {
    key: string
    start: number
    end: number
    lane: number
    lanes: number
    title: string
    sub: string
    color: string
    kind: 'entry' | 'running' | 'meeting'
    dim?: boolean
  }[]
}

/**
 * How a block fits its column. Too narrow for two lines it shows a few letters only; narrower than a
 * finger, next to other days, tapping it opens its day instead (`width` 0: not measured yet).
 */
export function blockFit(width: number, lanes: number, days: number) {
  const block = width / lanes - 1
  return { short: width > 0 && block < 64, opensDay: width > 0 && days > 1 && lanes > 1 && block < 44 }
}
