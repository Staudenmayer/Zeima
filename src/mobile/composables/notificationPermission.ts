// The mobile app notifies too (budgets, meetings, sync): the system asks for the permission once, when the
// person first starts a timer, not at launch.
import { invoke } from '@tauri-apps/api/core'

const ASKED = 'zeima.notifications.asked'

export async function askForNotifications(
  call: (command: string) => Promise<unknown> = invoke,
  storage: Pick<Storage, 'getItem' | 'setItem'> = localStorage,
) {
  if (storage.getItem(ASKED)) return
  try {
    if ((await call('plugin:notification|is_permission_granted')) !== true) await call('plugin:notification|request_permission')
    storage.setItem(ASKED, '1')
  } catch (err) {
    console.warn('notification permission', err)
  }
}
