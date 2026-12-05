// The AI approval window loads no stores: its page asks the backend for the waiting requests itself. Only the
// language (a setting) is applied, so the window needs no command beyond `settings_get` and the approval commands.

import { commands } from '@/bindings'
import { applyLocale } from '@/plugins/i18n'

/** True in the approval window (its path, see src-tauri/src/windows.rs). */
export const isApprovalWindow = () => window.location.pathname.startsWith('/ai-approval')

export async function connectApproval() {
  const result = await commands.settingsGet()
  applyLocale(result.status === 'ok' ? (result.data.locale ?? null) : null)
}
