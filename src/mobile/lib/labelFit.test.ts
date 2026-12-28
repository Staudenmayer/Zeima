import { describe, expect, it } from 'vitest'
import { labelFit } from './labelFit'

const label = (clientWidth: number, scrollWidth: number) => ({ clientWidth, scrollWidth })

describe('labelFit', () => {
  it('leaves labels that fit alone', () => {
    expect(labelFit([label(40, 40), label(72, 72)])).toBe(1)
    expect(labelFit([])).toBe(1)
  })
  it('scales by the most cut-off label', () => {
    expect(labelFit([label(40, 40), label(72, 80), label(72, 90)])).toBe(0.78)
  })
})
