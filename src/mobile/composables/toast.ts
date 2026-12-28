import { toast } from 'vue-sonner'
import { errorMessage } from '@/lib/ipc'
import i18n from '@/plugins/i18n'

/** A message with an "Undo" button. */
export function toastUndo(message: string, undo: () => unknown) {
  toast(message, {
    duration: 6000,
    action: { label: i18n.global.t('touch.undo'), onClick: () => void run(async () => void (await undo())) },
  })
}

/** Runs an action and shows what went wrong. Returns whether it worked. */
export async function run(action: () => Promise<unknown>): Promise<boolean> {
  try {
    await action()
    return true
  } catch (err) {
    toast.error(errorMessage(err))
    return false
  }
}
