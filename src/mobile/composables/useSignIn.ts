// Sign-in on a phone finishes after the browser returns to the app. Shared by the account page and the first run.
//
// What it expects of the backend:
// - `account_sign_in` may answer before the person is signed in (status with `signedIn: false`) or
//   only when done; both show "Waiting for browser".
// - the event `account-changed` once the browser came back. Payload `{ error?: CmdError }` or anything
//   else: without an error the status is read again with `account_status`.
// - `signInError` in the status: the same error, for when the event found nobody listening.
// - `account_cancel` gives up; error codes `cancelled`, `server_needs_update`, `unavailable`.

import { listen } from '@tauri-apps/api/event'
import { effectScope, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { toast } from 'vue-sonner'
import type { CmdError } from '@/bindings'
import { AppError, errorMessage } from '@/lib/ipc'
import i18n from '@/plugins/i18n'
import { useAccountStore } from '@/stores/account'
import { useWorkspaceStore } from '@/stores/workspace'

const pending = ref(false)
const error = ref('')
/** Answers of an attempt that was cancelled or started again are dropped. */
let attempt = 0
let listening = false
/** Between pressing "Sign in" and the backend's answer: the status may still carry the previous error. */
let starting = false
/** The status error already shown: every read repeats it until the backend clears it. */
let shown = ''
/** How many sign-in forms are on screen; without one, an error is a toast. */
let panels = 0
const TOAST = 'sign-in-error'

/** For the component that shows `error`. */
export function useSignInPanel() {
  onMounted(() => {
    panels++
    // The form says it now.
    toast.dismiss(TOAST)
  })
  onBeforeUnmount(() => panels--)
}

/** What to say about a failed sign-in; `''` when the person gave up. */
export function signInMessage(err: unknown): string {
  const code = err instanceof AppError ? err.code : ''
  if (code === 'cancelled') return ''
  if (code === 'server_needs_update') return i18n.global.t('touch.account.serverNeedsUpdate')
  if (code === 'unavailable') return i18n.global.t('touch.account.signInUnavailable')
  return errorMessage(err)
}

export function useSignIn() {
  const account = useAccountStore()
  const workspaces = useWorkspaceStore()

  async function finished() {
    if (!account.status.signedIn) return
    toast.dismiss(TOAST)
    pending.value = false
    error.value = ''
    await account.loadSync()
    await workspaces.load().catch(() => {})
  }
  async function refresh() {
    await account.load()
    await finished()
  }
  function fail(err: CmdError) {
    shown = `${err.code}\n${err.message}`
    pending.value = false
    error.value = signInMessage(new AppError(err))
    // Stays until closed: after a cold start it came and went before the person looked.
    if (error.value && !panels) {
      toast.error(error.value, { id: TOAST, duration: Infinity, action: { label: i18n.global.t('common.close'), onClick: () => {} } })
    }
  }
  function read() {
    const { signedIn, signInError: err } = account.status
    if (signedIn) {
      shown = ''
      error.value = ''
    } else if (!err) shown = ''
    else if (!starting && shown !== `${err.code}\n${err.message}`) fail(err)
  }

  if (!listening) {
    listening = true
    // Outlives the component that asked first.
    effectScope(true).run(() => watch(() => account.status, read, { immediate: true, flush: 'sync' }))
    void listen<{ error?: CmdError | null } | null>('account-changed', (e) => {
      if (e.payload?.error) fail(e.payload.error)
      else void refresh()
    })
    // In case the event came while the app was suspended.
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'visible' && pending.value) void refresh()
    })
  }

  async function start() {
    const url = account.serverDraft.trim()
    if (!url) return
    const mine = ++attempt
    error.value = ''
    pending.value = true
    starting = true
    try {
      if (url !== (account.status.serverUrl ?? '')) await account.setServer(url)
      await account.signIn()
      if (mine === attempt) await finished()
    } catch (err) {
      if (mine === attempt) {
        pending.value = false
        error.value = signInMessage(err)
      }
    } finally {
      if (mine === attempt) starting = false
    }
  }
  async function cancel() {
    attempt++
    starting = false
    pending.value = false
    await account.cancel()
  }
  async function openAgain() {
    await cancel()
    await start()
  }

  return { pending, error, start, cancel, openAgain }
}
