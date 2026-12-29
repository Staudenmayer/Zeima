package com.zeima.zeima

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** The timer notification's buttons, and putting it back after a reboot or an app update. Needs no activity. */
class TimerReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    // First: the moment of the tap.
    val at = System.currentTimeMillis()
    TimerNotification.init(context)
    val target = intent.data?.schemeSpecificPart.orEmpty()
    val entryId = target.substringBefore('/')
    val op = when (intent.action) {
      TimerNotification.ACTION_DISMISSED -> {
        TimerNotification.dismissed("$entryId|${target.substringAfter('/')}")
        return
      }
      Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> "refresh"
      TimerNotification.ACTION_PAUSE -> "pause"
      TimerNotification.ACTION_RESUME -> "resume"
      TimerNotification.ACTION_STOP -> "stop"
      else -> return
    }
    if (op != "refresh") TimerNotification.addPending(op, entryId, at)
    val result = goAsync()
    TimerNotification.submit(done = { result.finish() }) {
      TimerNotification.drain()
      if (op == "refresh") TimerNotification.refresh()
    }
  }
}
