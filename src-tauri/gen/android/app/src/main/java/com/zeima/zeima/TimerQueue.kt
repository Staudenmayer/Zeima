package com.zeima.zeima

/**
 * The button taps kept until Rust has applied them: what a new tap, and each answer, does to them. Plain Kotlin,
 * so that it is tested on the JVM (`TimerQueueTest`).
 */
object TimerQueue {
  /** `TimerNative.act`: not saved. Every other answer settles a tap. */
  const val RETRY = 3
  /** A tap that was never saved in this many tries is given up, so that it does not hold back the others. */
  const val MAX_TRIES = 5
  /** A new tap on an entry replaces kept ones for it that are older than this. */
  const val SUPERSEDE_MS = 60_000L

  data class Tap(val op: String, val entryId: String, val at: Long, val tries: Int = 0)

  /** One tap per line, `op|entryId|at|tries`; lines that are not that are dropped. */
  fun parse(stored: String): List<Tap> =
    stored.split('\n').mapNotNull { line ->
      val parts = line.split('|')
      val at = parts.getOrNull(2)?.toLongOrNull()
      if (parts.size < 3 || at == null) null
      else Tap(parts[0], parts[1], at, parts.getOrNull(3)?.toIntOrNull() ?: 0)
    }

  fun format(taps: List<Tap>): String = taps.joinToString("\n") { "${it.op}|${it.entryId}|${it.at}|${it.tries}" }

  /** `dropped`: superseded before they were saved; the person has to be told. */
  data class Added(val kept: List<Tap>, val dropped: List<Tap>)

  fun add(taps: List<Tap>, op: String, entryId: String, at: Long): Added {
    val (dropped, kept) = taps.partition { it.entryId == entryId && at - it.at > SUPERSEDE_MS }
    return Added(kept + Tap(op, entryId, at), dropped)
  }

  /** Whether running `tap` now is its last try. */
  fun isLastTry(tap: Tap): Boolean = tap.tries + 1 >= MAX_TRIES

  /** No try left: not to be run again. */
  fun isSpent(tap: Tap): Boolean = tap.tries >= MAX_TRIES

  // Not by `tries`; the tap may also be gone already, superseded while it ran.
  private fun indexOf(taps: List<Tap>, tap: Tap): Int =
    taps.indexOfFirst { it.op == tap.op && it.entryId == tap.entryId && it.at == tap.at }

  /** Before `tap` is run: the try is used up, however the run ends. */
  fun begin(taps: List<Tap>, tap: Tap): List<Tap> {
    val index = indexOf(taps, tap)
    if (index < 0) return taps
    return taps.toMutableList().also { it[index] = it[index].copy(tries = it[index].tries + 1) }
  }

  fun remove(taps: List<Tap>, tap: Tap): List<Tap> {
    val index = indexOf(taps, tap)
    return if (index < 0) taps else taps.filterIndexed { i, _ -> i != index }
  }

  /** What is kept after `tap`, as it was before [begin], was answered with `result`. */
  fun after(taps: List<Tap>, tap: Tap, result: Int): List<Tap> =
    if (result == RETRY && !isLastTry(tap)) taps else remove(taps, tap)

  fun retryDelayMs(tap: Tap): Long = 5_000L * (tap.tries + 1)
}
