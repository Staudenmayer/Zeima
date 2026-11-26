# Work time and flexitime

How Zeima turns your entries into worked time, breaks, targets and a balance. Everything is calculated per local
day, in your time zone, from your entries, your schedule and your [country profile](country-profiles.md).

> Country profiles are best-effort defaults, not legal advice.

## Worked time

Worked time is the time your entries cover on that day. Entries that overlap are counted once, an entry that crosses
midnight is split between the two days, and a running timer counts up to now. Days on which the clocks change are 23
or 25 hours long and are calculated that way.

## Work schedule

Set your schedule under **Settings → Work hours**. It holds a target for each weekday and applies from its start
date until the next schedule starts, so changing your hours does not rewrite the past.

| Model | What it means |
|---|---|
| Fixed hours | Differences from the daily target count towards the balance. |
| Flexitime | Like fixed hours, with core hours you can note down. Core hours are informational for now. |
| Trust-based | Targets are shown, but no daily difference is added to a balance. |

## Holidays and absences

- A **public holiday** that is a day off, from your country profile or added by you, sets the day's target to zero.
- An **absence** such as vacation or sick leave lowers the target: by the whole day, or by half for a half day.
- **Comp time** does not lower the target, so the hours come out of your balance.

You can add absence types and choose whether each lowers the target and whether it counts as vacation.

## Breaks

Your country profile says how long a break is required once you have worked beyond a threshold. Gaps between entries
count towards it if they are at least the minimum length the rule names. If the break taken is too short, one of two
things happens, depending on your setting:

- the missing minutes are **deducted** from the worked time, or
- the time is kept and the day shows a **warning**.

## Balance

For each day, the difference is the worked time after deductions minus the target. The balance is the sum of those
differences plus any manual corrections.

## Warnings

A day is flagged when:

- the worked time exceeds the daily maximum of your country profile,
- the rest since your previous working day is shorter than the profile requires,
- a required break was not taken (when breaks are not deducted).

## Auto-pause

Auto-pause notices when you are away while a timer runs. It uses only the time since your last input, whether the
screen is locked, and whether the computer was asleep. Change it under **Settings → Auto-pause**.

| Situation | Default |
|---|---|
| No input for 10 minutes | You are asked what to do with the time. |
| Screen locked or computer asleep for 2 minutes or more | The time is removed from the entry. You can undo it. |
| Away for 15 minutes or more between 11:30 and 13:30 | The time is removed as a lunch break. |
| Away past 22:00 or overnight | The timer is stopped at your last activity. |
| First activity on the next working day after such a stop | The same activity, project and tags start again, if nothing was tracked yet. |

The rules are checked in this order: the night stop first, then the lunch window, then idle or lock. Idle and lock
can each be set to ask, remove the time, or keep it. Detecting idle time and screen locks depends on what your
operating system reports.
