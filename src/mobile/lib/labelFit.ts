/** One scale for all labels so that the widest cut-off one fits (`1`: nothing is cut off). */
export function labelFit(labels: readonly { clientWidth: number; scrollWidth: number }[]): number {
  const ratios = labels.map((l) => (l.scrollWidth > l.clientWidth && l.clientWidth > 1 ? (l.clientWidth - 1) / l.scrollWidth : 1))
  return Math.floor(Math.min(1, ...ratios) * 100) / 100
}
