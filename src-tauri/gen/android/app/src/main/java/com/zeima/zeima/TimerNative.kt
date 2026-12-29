package com.zeima.zeima

import androidx.annotation.Keep

/** The Rust side of the timer notification (`src/mobile/timer_android.rs`). */
object TimerNative {
  init {
    System.loadLibrary("zeima_lib")
  }

  /** Lets Rust find [render]. */
  @JvmStatic external fun attach()

  /**
   * `op` is `pause`, `resume`, `stop` or `refresh`; `at` is when the button was tapped; `lastTry`: the tap is
   * dropped if it is not saved now, and the person is told.
   * Returns 0 done, 1 unchanged, 2 refused, 3 try again. Blocks: not for the main thread.
   */
  @JvmStatic external fun act(dataDir: String, op: String, entryId: String, at: Long, lastTry: Boolean): Int

  /** Says that a tap is dropped without having been run; [alert] is called back. */
  @JvmStatic external fun lost(op: String, at: Long, de: Boolean, tz: String)

  /** Called by Rust, from any thread. null: no timer. */
  @Keep @JvmStatic fun render(json: String?) = TimerNotification.render(json)

  /** Called by Rust: a message about a tap. null: the "not saved yet" one is out of date. */
  @Keep @JvmStatic fun alert(json: String?) = TimerNotification.alert(json)
}
