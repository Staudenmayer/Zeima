package com.zeima.zeima

import com.zeima.zeima.TimerQueue.Tap
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TimerQueueTest {
  private val done = 0

  @Test
  fun storedAndReadBack() {
    val taps = listOf(Tap("pause", "a", 1, 2), Tap("stop", "", 3))
    assertEquals(taps, TimerQueue.parse(TimerQueue.format(taps)))
    assertEquals(emptyList<Tap>(), TimerQueue.parse(""))
    // Written by the version without the count, and rubbish.
    assertEquals(listOf(Tap("stop", "a", 7)), TimerQueue.parse("stop|a|7\nrubbish\nstop|a|x"))
  }

  @Test
  fun aNewTapSupersedesOldOnesForTheSameEntry() {
    val kept = listOf(Tap("pause", "a", 1_000), Tap("stop", "b", 1_000))
    val later = 1_000 + TimerQueue.SUPERSEDE_MS + 1
    assertEquals(listOf(Tap("stop", "b", 1_000), Tap("stop", "a", later)), TimerQueue.add(kept, "stop", "a", later).kept)
  }

  @Test
  fun aSupersededTapIsReported() {
    val kept = listOf(Tap("resume", "a", 1_000, 1))
    val added = TimerQueue.add(kept, "stop", "a", 1_000 + TimerQueue.SUPERSEDE_MS + 1)
    assertEquals(kept, added.dropped)
  }

  @Test
  fun aTapThatTakesTheProcessDownIsGivenUp() {
    var stored = TimerQueue.format(listOf(Tap("stop", "a", 1)))
    // Each round: the run is begun, and the process dies before there is an answer.
    repeat(TimerQueue.MAX_TRIES) {
      val tap = TimerQueue.parse(stored).first()
      assertFalse(TimerQueue.isSpent(tap))
      stored = TimerQueue.format(TimerQueue.begin(TimerQueue.parse(stored), tap))
    }
    assertTrue(TimerQueue.isSpent(TimerQueue.parse(stored).first()))
  }

  @Test
  fun quickTapsAreAllKeptInOrder() {
    val first = TimerQueue.add(emptyList(), "resume", "a", 1_000).kept
    val taps = TimerQueue.add(first, "stop", "a", 1_500).kept
    assertEquals(listOf("resume", "stop"), taps.map { it.op })
  }

  @Test
  fun aTapThatWasNotSavedStaysFirstUntilItIs() {
    val taps = listOf(Tap("resume", "a", 1), Tap("stop", "a", 2))
    val once = TimerQueue.after(TimerQueue.begin(taps, taps[0]), taps[0], TimerQueue.RETRY)
    assertEquals(listOf(Tap("resume", "a", 1, 1), Tap("stop", "a", 2)), once)
    assertEquals(listOf(Tap("stop", "a", 2)), TimerQueue.after(once, once[0], done))
  }

  @Test
  fun aTapThatNeverSavesIsGivenUp() {
    var taps = listOf(Tap("stop", "a", 1), Tap("pause", "b", 2))
    var tries = 0
    while (taps.first().entryId == "a") {
      assertEquals(tries == TimerQueue.MAX_TRIES - 1, TimerQueue.isLastTry(taps.first()))
      val tap = taps.first()
      taps = TimerQueue.after(TimerQueue.begin(taps, tap), tap, TimerQueue.RETRY)
      tries++
      assertTrue(tries <= TimerQueue.MAX_TRIES)
    }
    assertEquals(TimerQueue.MAX_TRIES, tries)
    assertEquals(listOf(Tap("pause", "b", 2)), taps)
  }

  @Test
  fun anAnswerForASupersededTapChangesNothing() {
    val taps = listOf(Tap("stop", "a", 100_000))
    assertEquals(taps, TimerQueue.after(taps, Tap("pause", "a", 1), done))
    assertFalse(TimerQueue.isLastTry(taps[0]))
  }
}
