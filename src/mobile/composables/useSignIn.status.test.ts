import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { AccountStatus, CmdError } from '@/bindings'

const toasted = vi.fn()
let status: AccountStatus
let event: (e: { payload: { error?: CmdError } | null }) => void
let visible: () => void

vi.mock('vue-sonner', () => ({ toast: { error: (m: string) => toasted(m), dismiss: () => {} } }))
vi.mock('@tauri-apps/api/event', () => ({ listen: async (_: string, f: typeof event) => ((event = f), () => {}) }))
vi.mock('@/bindings', () => {
  const ok = async (data: unknown) => ({ status: 'ok', data })
  return {
    commands: {
      accountStatus: () => ok(status),
      accountSetServer: () => ok(status),
      accountSignIn: () => ok({ ...status, signInError: null }),
      accountCancel: () => ok(null),
      syncStatus: () => ok({ conflicts: 0 }),
      planStatus: () => ok(null),
      billingPlans: () => ok([]),
      workspaceList: () => ok([]),
    },
    events: { syncChanged: { listen: async () => () => {} } },
  }
})

const failure = (code = 'oauth'): CmdError => ({ code, message: 'expired', field: null })
const signedOut = (signInError: CmdError | null = null): AccountStatus => ({ serverUrl: 'https://z.example', signedIn: false, user: null, signInError })

async function setup() {
  vi.resetModules()
  const { createPinia, setActivePinia } = await import('pinia')
  setActivePinia(createPinia())
  const { useSignIn } = await import('./useSignIn')
  const account = (await import('@/stores/account')).useAccountStore()
  // Only now: Vue looks for a real document when it is imported.
  vi.stubGlobal('document', { visibilityState: 'visible', addEventListener: (_: string, f: () => void) => (visible = f) })
  return { account, signIn: useSignIn() }
}

beforeEach(() => {
  toasted.mockClear()
  status = signedOut()
  vi.unstubAllGlobals()
})

describe('sign-in error from the status', () => {
  it('shows it once, on start', async () => {
    const { account, signIn } = await setup()
    status = signedOut(failure())
    await account.load()
    await account.load()
    expect(signIn.error.value).toBe('expired')
    expect(toasted).toHaveBeenCalledTimes(1)
  })
  it('is not repeated after the event said it', async () => {
    const { account } = await setup()
    event({ payload: { error: failure() } })
    status = signedOut(failure())
    await account.load()
    expect(toasted).toHaveBeenCalledTimes(1)
  })
  it('ends the wait on return to the foreground', async () => {
    const { account, signIn } = await setup()
    account.serverDraft = 'https://z.example'
    await signIn.start()
    expect(signIn.pending.value).toBe(true)
    status = signedOut(failure())
    visible()
    await vi.waitFor(() => expect(signIn.pending.value).toBe(false))
    expect(signIn.error.value).toBe('expired')
  })
  it('keeps quiet about a cancel', async () => {
    const { account, signIn } = await setup()
    status = signedOut(failure('cancelled'))
    await account.load()
    expect(signIn.error.value).toBe('')
    expect(toasted).not.toHaveBeenCalled()
  })
  it('ignores the previous error while a new attempt starts', async () => {
    const { account, signIn } = await setup()
    status = signedOut(failure())
    await account.load()
    // Choosing another server answers with the old error still set.
    account.serverDraft = 'https://other.example'
    await signIn.start()
    expect(signIn.error.value).toBe('')
    expect(signIn.pending.value).toBe(true)
    expect(toasted).toHaveBeenCalledTimes(1)
  })
  it('is cleared by a successful sign-in', async () => {
    const { account, signIn } = await setup()
    status = signedOut(failure())
    await account.load()
    status = { ...signedOut(), signedIn: true }
    await account.load()
    expect(signIn.error.value).toBe('')
  })
})
