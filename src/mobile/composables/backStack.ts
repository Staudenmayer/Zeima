// Android back button / gesture: every open sheet is one history entry, so the WebView's own
// "back" closes the top sheet. The entries are kept in step with the stack after each change,
// which also makes "close one and open another" in one tick safe.

export interface HistoryLike {
  state: unknown
  pushState(data: unknown, unused: string): void
  go(delta: number): void
}

const depthOf = (state: unknown) => (state as { zSheet?: number } | null)?.zSheet ?? 0

export function createBackStack(history: HistoryLike, defer: (fn: () => void) => void = queueMicrotask) {
  const stack: { close: () => void }[] = []
  /** A `go` of ours is on its way. */
  let going = false
  let scheduled = false
  let waiting: (() => void)[] = []

  function sync() {
    scheduled = false
    if (going) return
    let have = depthOf(history.state)
    if (have > stack.length) {
      going = true
      history.go(stack.length - have)
      return
    }
    while (have < stack.length) {
      have++
      // vue-router's own state (its position) is kept, so it sees no navigation.
      history.pushState({ ...(history.state as object | null), zSheet: have }, '')
    }
    const done = waiting
    waiting = []
    done.forEach((fn) => fn())
  }

  function schedule() {
    if (scheduled) return
    scheduled = true
    defer(sync)
  }

  return {
    get size() {
      return stack.length
    },
    /** Adds a layer; `close` is called when the person goes back. Returns how the layer is released when it closes by itself. */
    push(close: () => void): () => void {
      const layer = { close }
      stack.push(layer)
      schedule()
      return () => {
        const i = stack.indexOf(layer)
        if (i < 0) return
        stack.splice(i, 1)
        schedule()
      }
    },
    /** Closes every layer, before leaving the page: navigating first would be undone by their entries. */
    closeAll() {
      while (stack.length) stack.pop()!.close()
      schedule()
    },
    /** For `popstate`. */
    onPop(state: unknown) {
      if (going) {
        going = false
        sync()
        return
      }
      const have = depthOf(state)
      while (stack.length > have) stack.pop()!.close()
      schedule()
    },
    /** Resolves when no history change is outstanding (before navigating). */
    settled(): Promise<void> {
      if (!going && !scheduled) return Promise.resolve()
      return new Promise((resolve) => waiting.push(resolve))
    },
  }
}

let shared: ReturnType<typeof createBackStack> | undefined

export function backStack() {
  if (!shared) {
    shared = createBackStack(window.history)
    window.addEventListener('popstate', (e) => shared!.onPop(e.state))
  }
  return shared
}
