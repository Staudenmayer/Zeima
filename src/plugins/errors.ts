import type { App } from 'vue'
import { toast } from 'vue-sonner'
import i18n from '@/plugins/i18n'
import { errorMessage } from '@/lib/ipc'

/** Logs the error and shows a non-blocking toast. `key` is an `errors.*` i18n key. */
export function reportError(key: 'unexpected' | 'startup', err: unknown) {
  console.error(key, err)
  toast.error(i18n.global.t(`errors.${key}`), { description: errorMessage(err) })
}

/** Route uncaught errors from components, watchers and handlers to the user. */
export function installErrorHandler(app: App) {
  app.config.errorHandler = (err) => reportError('unexpected', err)
}
