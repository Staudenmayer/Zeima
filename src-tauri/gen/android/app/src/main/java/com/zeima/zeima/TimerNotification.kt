package com.zeima.zeima

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.net.Uri
import android.os.Bundle
import android.util.Log
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit
import java.util.Locale
import java.util.TimeZone
import org.json.JSONObject

/**
 * The ongoing notification of the running timer. Rust decides what it shows (`timer_notice.rs`); this
 * draws it, and keeps the button taps on disk until Rust has applied them.
 */
object TimerNotification {
  const val CHANNEL = "timer"
  const val ID = 0x71AE
  /** A message about a tap that was not saved, or only late. */
  private const val ALERT_ID = 0x71AF

  const val ACTION_PAUSE = "com.zeima.zeima.TIMER_PAUSE"
  const val ACTION_RESUME = "com.zeima.zeima.TIMER_RESUME"
  const val ACTION_STOP = "com.zeima.zeima.TIMER_STOP"
  const val ACTION_DISMISSED = "com.zeima.zeima.TIMER_DISMISSED"
  const val OPEN_TIMER = "com.zeima.zeima.OPEN_TIMER"

  /** The notification's extra that holds what it was built from. */
  private const val CONTENT = "zeima.content"
  private const val PREFS = "timer_notification"
  private const val DISMISSED = "dismissed"
  private const val PENDING = "pending"
  private const val GERMAN = "de"
  private const val ZONE = "tz"

  private lateinit var app: Context

  /** Runs the taps, one after the other. */
  private val worker: ScheduledExecutorService = Executors.newSingleThreadScheduledExecutor()
  private var retry: ScheduledFuture<*>? = null

  /** Runs `work` on the worker; `done` follows however it went. */
  fun submit(done: () -> Unit = {}, work: () -> Unit) {
    worker.execute {
      try {
        work()
      } catch (e: Throwable) {
        Log.w("ZeimaTimer", "action failed")
      } finally {
        done()
      }
    }
  }

  fun init(context: Context) {
    app = context.applicationContext
  }

  private fun prefs(): SharedPreferences = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

  @Synchronized
  fun render(json: String?) {
    val manager = NotificationManagerCompat.from(app)
    if (json == null) {
      manager.cancel(ID)
      prefs().edit().remove(DISMISSED).apply()
      return
    }
    if (!manager.areNotificationsEnabled()) return

    val notice = JSONObject(json)
    prefs().edit().putBoolean(GERMAN, notice.getBoolean("de")).putString(ZONE, notice.getString("tz")).apply()
    createChannel(manager, notice.getString("channelName"))

    // Swiped away: stays away until the timer changes.
    val key = "${notice.getString("entryId")}|${notice.getBoolean("paused")}"
    val active = app.getSystemService(NotificationManager::class.java).activeNotifications.firstOrNull { it.id == ID }
    val dismissed = prefs().getString(DISMISSED, null)
    if (active == null && dismissed == key) return
    if (dismissed != null && dismissed != key) prefs().edit().remove(DISMISSED).apply()
    if (active?.notification?.extras?.getString(CONTENT) == json) return

    try {
      manager.notify(ID, build(notice, json))
    } catch (e: SecurityException) {
      Log.w("ZeimaTimer", "not allowed to notify")
    }
  }

  /** Every time, so that the name follows the app's language. */
  private fun createChannel(manager: NotificationManagerCompat, name: String) {
    // Without sound or vibration, but not of low importance: Android may keep those off the locked screen and
    // the status bar.
    manager.createNotificationChannel(
      NotificationChannelCompat.Builder(CHANNEL, NotificationManagerCompat.IMPORTANCE_DEFAULT)
        .setName(name)
        .setSound(null, null)
        .setVibrationEnabled(false)
        .setShowBadge(false)
        .build()
    )
  }

  /**
   * `{text, channelName, tag}`, without names. With a tag it is a tap's own message, which stays until dismissed;
   * without, the "not saved yet" one, which null removes.
   */
  @Synchronized
  fun alert(json: String?) {
    val manager = NotificationManagerCompat.from(app)
    if (json == null) {
      manager.cancel(ALERT_ID)
      return
    }
    if (!manager.areNotificationsEnabled()) return
    val message = JSONObject(json)
    createChannel(manager, message.getString("channelName"))
    val text = message.getString("text")
    val notification = NotificationCompat.Builder(app, CHANNEL)
      .setSmallIcon(R.drawable.ic_stat_timer)
      .setContentTitle("Zeima")
      .setContentText(text)
      .setStyle(NotificationCompat.BigTextStyle().bigText(text))
      .setSilent(true)
      .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
      .setContentIntent(openTimer())
      .setAutoCancel(true)
      .build()
    try {
      manager.notify(if (message.isNull("tag")) null else message.getString("tag"), ALERT_ID, notification)
    } catch (e: SecurityException) {
      Log.w("ZeimaTimer", "not allowed to notify")
    }
  }

  private fun openTimer(): PendingIntent =
    PendingIntent.getActivity(
      app,
      0,
      Intent(app, MainActivity::class.java).setAction(OPEN_TIMER).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
      PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

  private fun build(notice: JSONObject, json: String): Notification {
    val entryId = notice.getString("entryId")
    val paused = notice.getBoolean("paused")

    fun broadcast(action: String): PendingIntent {
      val intent = Intent(app, TimerReceiver::class.java)
        .setAction(action)
        // Part of the PendingIntent's identity: a late tap on an old notification keeps its old entry.
        .setData(Uri.parse("zeima-timer:$entryId/$paused"))
        .addFlags(Intent.FLAG_RECEIVER_FOREGROUND)
      return PendingIntent.getBroadcast(app, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    val open = openTimer()

    fun builder(title: String, text: String): NotificationCompat.Builder {
      val builder = NotificationCompat.Builder(app, CHANNEL)
        .setSmallIcon(R.drawable.ic_stat_timer)
        .setContentTitle(title)
        .setContentText(text.ifEmpty { null })
        .setOngoing(true)
        .setOnlyAlertOnce(true)
        .setSilent(true)
        .setCategory(NotificationCompat.CATEGORY_STOPWATCH)
        .setPriority(NotificationCompat.PRIORITY_DEFAULT)
        .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
        .setContentIntent(open)
        .setDeleteIntent(broadcast(ACTION_DISMISSED))
        .addAction(0, notice.getString("toggleLabel"), broadcast(if (paused) ACTION_RESUME else ACTION_PAUSE))
        .addAction(0, notice.getString("stopLabel"), broadcast(ACTION_STOP))
      if (paused) {
        builder.setShowWhen(false)
      } else {
        builder.setWhen(notice.getLong("startedAt")).setShowWhen(true).setUsesChronometer(true)
      }
      return builder
    }

    return builder(notice.getString("title"), notice.getString("text"))
      // Without names, for a locked screen that hides sensitive content.
      .setPublicVersion(builder(notice.getString("publicTitle"), notice.getString("publicText")).build())
      .addExtras(Bundle().apply { putString(CONTENT, json) })
      .build()
  }

  @Synchronized
  fun dismissed(key: String) {
    prefs().edit().putString(DISMISSED, key).apply()
  }

  private fun pending(): List<TimerQueue.Tap> = TimerQueue.parse(prefs().getString(PENDING, "")!!)

  /** On disk at once (`commit`): the process may die before the tap is applied. */
  @Synchronized
  private fun change(how: (List<TimerQueue.Tap>) -> List<TimerQueue.Tap>) {
    prefs().edit().putString(PENDING, TimerQueue.format(how(pending()))).commit()
  }

  fun addPending(op: String, entryId: String, at: Long) = change {
    val added = TimerQueue.add(it, op, entryId, at)
    // Before they are gone from disk: told twice is one message.
    added.dropped.forEach(::lost)
    added.kept
  }

  private fun lost(tap: TimerQueue.Tap) {
    try {
      val stored = prefs()
      TimerNative.lost(
        tap.op,
        tap.at,
        stored.getBoolean(GERMAN, Locale.getDefault().language == "de"),
        stored.getString(ZONE, null) ?: TimeZone.getDefault().id,
      )
    } catch (e: Throwable) {
      Log.w("ZeimaTimer", "could not tell about a tap")
    }
  }

  @Synchronized
  private fun firstPending(): TimerQueue.Tap? = pending().firstOrNull()

  /** Applies the kept taps, oldest first. On the [worker] only (see [submit]). */
  fun drain() {
    while (true) {
      val tap = firstPending() ?: return
      if (TimerQueue.isSpent(tap)) {
        // Every try was used up without an answer: it took the process with it.
        lost(tap)
        change { TimerQueue.remove(it, tap) }
        continue
      }
      val lastTry = TimerQueue.isLastTry(tap)
      // Counted before it runs, so that a tap that crashes the process is given up too.
      change { TimerQueue.begin(it, tap) }
      // Repeating one that did get through is harmless.
      val result = TimerNative.act(app.dataDir.absolutePath, tap.op, tap.entryId, tap.at, lastTry)
      change { TimerQueue.after(it, tap, result) }
      // Not saved: it stays and holds back the later ones; again in a moment, if the process is still there.
      if (result == TimerQueue.RETRY && !lastTry) {
        if (retry?.isDone != false) {
          retry = worker.schedule(
            { submit { drain() } },
            TimerQueue.retryDelayMs(tap),
            TimeUnit.MILLISECONDS,
          )
        }
        return
      }
    }
  }

  /** Shows what is true now. On the [worker] only. */
  fun refresh() {
    TimerNative.act(app.dataDir.absolutePath, "refresh", "", System.currentTimeMillis(), false)
  }
}
