import { describe, expect, it, vi } from 'vitest'
import { createBackStack } from './backStack'

/** A browser history: `go` answers later, with a popstate. */
function setup() {
  const states: unknown[] = [{ position: 0 }]
  let at = 0
  const tasks: (() => void)[] = []
  const history = {
    get state() {
      return states[at]
    },
    pushState(data: unknown) {
      states.splice(++at, states.length, data)
    },
    go(delta: number) {
      tasks.push(() => {
        at += delta
        stack.onPop(states[at])
      })
    },
  }
  const stack = createBackStack(history, (fn) => tasks.push(fn))
  const flush = () => {
    while (tasks.length) tasks.shift()!()
  }
  const back = () => {
    history.go(-1)
    flush()
  }
  return { stack, history, flush, back, depth: () => at }
}

describe('back stack', () => {
  it('closes the top layer on back, one per press', () => {
    const { stack, flush, back, depth, history } = setup()
    const a = vi.fn()
    const b = vi.fn()
    stack.push(a)
    stack.push(b)
    flush()
    expect(depth()).toBe(2)
    expect(history.state).toMatchObject({ position: 0, zSheet: 2 })
    back()
    expect([a.mock.calls.length, b.mock.calls.length]).toEqual([0, 1])
    back()
    expect(a).toHaveBeenCalledOnce()
    expect(depth()).toBe(0)
  })

  it('drops the history entry of a layer that closes itself, without calling it', () => {
    const { stack, flush, depth } = setup()
    const close = vi.fn()
    const release = stack.push(close)
    flush()
    release()
    release()
    flush()
    expect(depth()).toBe(0)
    expect(close).not.toHaveBeenCalled()
  })

  it('keeps the depth when one layer replaces another in the same tick', () => {
    const { stack, flush, depth, back } = setup()
    const release = stack.push(vi.fn())
    flush()
    release()
    const next = vi.fn()
    stack.push(next)
    flush()
    expect(depth()).toBe(1)
    back()
    expect(next).toHaveBeenCalledOnce()
  })

  it('is settled once the history has caught up', async () => {
    const { stack, flush, depth } = setup()
    const release = stack.push(vi.fn())
    flush()
    release()
    let done = false
    void stack.settled().then(() => (done = true))
    await Promise.resolve()
    expect(done).toBe(false)
    flush()
    await Promise.resolve()
    expect([done, depth()]).toEqual([true, 0])
  })

  it('closes every layer at once, for leaving the page', async () => {
    const { stack, flush, depth } = setup()
    const a = vi.fn()
    const b = vi.fn()
    const release = stack.push(a)
    stack.push(b)
    flush()
    stack.closeAll()
    flush()
    expect([a.mock.calls.length, b.mock.calls.length, stack.size, depth()]).toEqual([1, 1, 0, 0])
    // A layer closed this way releases itself afterwards without effect.
    release()
    flush()
    expect(depth()).toBe(0)
  })
})
