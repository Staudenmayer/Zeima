#![cfg(feature = "db")]

mod common;

use std::sync::Arc;

use chrono::{NaiveDate, TimeZone};
use zeima_core::autopause::{AutoPauseConfig, AwayCause, AwayPeriod, Detector, Observation};
use zeima_core::clock::ManualClock;
use zeima_core::model::{
    BudgetPeriod, EntryInput, PauseKind, ProjectInput, ProjectStatus, StartTimer, TimerState,
};
use zeima_core::summary::Range;
use zeima_core::worktime::parse_hhmm;
use zeima_core::{AwayResolution, Core};

fn at(day: &str, hhmm: &str) -> i64 {
    let local = day
        .parse::<NaiveDate>()
        .unwrap()
        .and_time(parse_hhmm(hhmm).unwrap());
    chrono_tz::Europe::Vienna
        .from_local_datetime(&local)
        .single()
        .unwrap()
        .timestamp_millis()
}

const DAY: &str = "2026-06-01";

async fn setup() -> (Core, Arc<ManualClock>, String) {
    let clock = Arc::new(ManualClock::new(at(DAY, "09:00")));
    let core = common::with_activity(Core::open_in_memory(clock.clone()).await.unwrap()).await;
    core.set_default_tz("Europe/Vienna").unwrap();
    let project = core
        .create_project(ProjectInput {
            name: "Client".into(),
            alias: Some("CL".into()),
            color: "#3b82f6".into(),
            parent_id: None,
            client: None,
            budget_minutes: None,
            budget_period: BudgetPeriod::Total,
            budget_warn_pct: 80,
            billable_default: false,
            status: ProjectStatus::Active,
            cost_center_id: None,
            visibility: Default::default(),
            manager_id: None,
            member_ids: Vec::new(),
        })
        .await
        .unwrap();
    core.start_timer(StartTimer {
        task_id: None,
        activity_id: common::activity(),
        project_id: Some(project.id.clone()),
        tag_ids: vec![],
        note: "work".into(),
        billable: None,
        addon_fields: None,
    })
    .await
    .unwrap();
    (core, clock, project.id)
}

/// `(start, end)` of all entries as local `HH:MM`.
async fn entries(core: &Core) -> Vec<(String, Option<String>)> {
    let fmt = |ms: i64| {
        chrono_tz::Europe::Vienna
            .timestamp_millis_opt(ms)
            .single()
            .unwrap()
            .format("%H:%M")
            .to_string()
    };
    core.list_entries(Range {
        from: 0,
        to: i64::MAX,
    })
    .await
    .unwrap()
    .into_iter()
    .map(|e| (fmt(e.start_at), e.end_at.map(fmt)))
    .collect()
}

fn s(v: &str) -> String {
    v.to_string()
}

fn period(from: &str, to: &str, cause: AwayCause) -> AwayPeriod {
    AwayPeriod {
        from: at(DAY, from),
        to: at(DAY, to),
        cause,
    }
}

#[tokio::test]
async fn lock_is_excluded_and_can_be_undone() {
    let (core, clock, _) = setup().await;
    clock.set(at(DAY, "10:30"));
    let cfg = AutoPauseConfig::default();
    let pause = core
        .handle_away(period("10:00", "10:30", AwayCause::Locked), &cfg)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pause.kind, PauseKind::AutoLock);
    assert!(pause.applied);
    assert_eq!(
        entries(&core).await,
        vec![(s("09:00"), Some(s("10:00"))), (s("10:30"), None)]
    );
    assert_eq!(core.pending_away().await.unwrap().len(), 1);

    core.resolve_away(&pause.id, AwayResolution::Keep).await.unwrap();
    assert_eq!(
        entries(&core).await,
        vec![(s("09:00"), None)],
        "merged back into one running entry"
    );
    assert!(core.pending_away().await.unwrap().is_empty());
}

#[tokio::test]
async fn idle_prompt_changes_nothing_until_excluded() {
    let (core, clock, _) = setup().await;
    clock.set(at(DAY, "10:20"));
    let cfg = AutoPauseConfig::default();
    let pause = core
        .handle_away(period("10:00", "10:20", AwayCause::Idle), &cfg)
        .await
        .unwrap()
        .unwrap();
    assert!(!pause.applied);
    assert_eq!(entries(&core).await, vec![(s("09:00"), None)]);

    core.resolve_away(&pause.id, AwayResolution::Exclude)
        .await
        .unwrap();
    assert_eq!(
        entries(&core).await,
        vec![(s("09:00"), Some(s("10:00"))), (s("10:20"), None)]
    );
    assert!(core.pending_away().await.unwrap().is_empty());
}

#[tokio::test]
async fn away_time_can_be_assigned_to_another_project() {
    let (core, clock, _) = setup().await;
    let other = core
        .create_project(ProjectInput {
            name: "Meeting".into(),
            alias: None,
            color: "#22c55e".into(),
            parent_id: None,
            client: None,
            budget_minutes: None,
            budget_period: BudgetPeriod::Total,
            budget_warn_pct: 80,
            billable_default: false,
            status: ProjectStatus::Active,
            cost_center_id: None,
            visibility: Default::default(),
            manager_id: None,
            member_ids: Vec::new(),
        })
        .await
        .unwrap();
    clock.set(at(DAY, "10:20"));
    let pause = core
        .handle_away(
            period("10:00", "10:20", AwayCause::Idle),
            &AutoPauseConfig::default(),
        )
        .await
        .unwrap()
        .unwrap();
    core.resolve_away(
        &pause.id,
        AwayResolution::Assign {
            project_id: other.id.clone(),
        },
    )
    .await
    .unwrap();
    let list = core
        .list_entries(Range {
            from: 0,
            to: i64::MAX,
        })
        .await
        .unwrap();
    assert_eq!(
        entries(&core).await,
        vec![
            (s("09:00"), Some(s("10:00"))),
            (s("10:00"), Some(s("10:20"))),
            (s("10:20"), None),
        ]
    );
    assert_eq!(list[1].project_id.as_deref(), Some(other.id.as_str()));
}

#[tokio::test]
async fn timer_left_overnight_is_stopped_at_last_activity() {
    let (core, clock, _) = setup().await;
    clock.set(at("2026-06-02", "08:00"));
    let p = AwayPeriod {
        from: at(DAY, "18:30"),
        to: at("2026-06-02", "08:00"),
        cause: AwayCause::Suspended,
    };
    let pause = core
        .handle_away(p, &AutoPauseConfig::default())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pause.kind, PauseKind::AutoNight);
    assert_eq!(core.timer_state().await.unwrap(), TimerState::Idle);
    assert_eq!(entries(&core).await, vec![(s("09:00"), Some(s("18:30")))]);

    // "It was work" → the entry runs again.
    core.resolve_away(&pause.id, AwayResolution::Keep).await.unwrap();
    assert!(matches!(
        core.timer_state().await.unwrap(),
        TimerState::Running { .. }
    ));
}

#[tokio::test]
async fn forgotten_timer_after_app_was_closed() {
    let (core, clock, _) = setup().await;
    clock.set(at(DAY, "17:00"));
    core.heartbeat().await.unwrap();
    clock.set(at("2026-06-02", "08:30"));
    let pause = core
        .check_forgotten_timer(&AutoPauseConfig::default())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pause.kind, PauseKind::AutoNight);
    assert_eq!(entries(&core).await, vec![(s("09:00"), Some(s("17:00")))]);
    // A recent heartbeat is not a forgotten timer.
    core.start_timer(StartTimer {
        task_id: None,
        activity_id: common::activity(),
        project_id: None,
        tag_ids: vec![],
        note: String::new(),
        billable: None,
        addon_fields: None,
    })
    .await
    .unwrap();
    core.heartbeat().await.unwrap();
    assert!(core
        .check_forgotten_timer(&AutoPauseConfig::default())
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn lunch_is_excluded_automatically() {
    let (core, clock, _) = setup().await;
    clock.set(at(DAY, "12:45"));
    let pause = core
        .handle_away(
            period("12:00", "12:45", AwayCause::Idle),
            &AutoPauseConfig::default(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pause.kind, PauseKind::AutoLunch);
    assert_eq!(
        entries(&core).await,
        vec![(s("09:00"), Some(s("12:00"))), (s("12:45"), None)]
    );
}

#[tokio::test]
async fn nothing_happens_without_a_running_timer_or_when_disabled() {
    let (core, clock, _) = setup().await;
    clock.set(at(DAY, "10:30"));
    let off = AutoPauseConfig {
        enabled: false,
        ..AutoPauseConfig::default()
    };
    assert!(core
        .handle_away(period("10:00", "10:30", AwayCause::Locked), &off)
        .await
        .unwrap()
        .is_none());
    core.stop_timer().await.unwrap();
    let cfg = AutoPauseConfig::default();
    assert!(core
        .handle_away(period("10:00", "10:30", AwayCause::Locked), &cfg)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn undo_after_the_continuation_was_edited_fills_the_gap() {
    let (core, clock, project) = setup().await;
    clock.set(at(DAY, "10:30"));
    let pause = core
        .handle_away(
            period("10:00", "10:30", AwayCause::Locked),
            &AutoPauseConfig::default(),
        )
        .await
        .unwrap()
        .unwrap();
    // The user changes the note of the continuation before undoing.
    let next = core
        .get_entry(pause.followup_entry_id.as_deref().unwrap())
        .await
        .unwrap();
    core.update_entry(
        &next.id,
        EntryInput {
            task_id: None,
            activity_id: common::activity(),
            project_id: Some(project),
            start_at: next.start_at,
            end_at: None,
            tz: None,
            note: "changed".into(),
            billable: None,
            tag_ids: vec![],
            cost_center_id: None,
            addon_fields: None,
        },
    )
    .await
    .unwrap();
    core.resolve_away(&pause.id, AwayResolution::Keep).await.unwrap();
    assert_eq!(
        entries(&core).await,
        vec![
            (s("09:00"), Some(s("10:00"))),
            (s("10:00"), Some(s("10:30"))),
            (s("10:30"), None),
        ]
    );
}

// End-of-day scenarios on Windows (idle only, no lock state), simulated like
// src-tauri/src/activity.rs: poll every 5 s, heartbeat every 30 s.

const POLL: i64 = 5_000;
const D1: &str = DAY;
const D2: &str = "2026-06-02";

struct Sim {
    core: Core,
    clock: Arc<ManualClock>,
    det: Detector,
    cfg: AutoPauseConfig,
    last_input: i64,
    last_active: i64,
}

impl Sim {
    async fn new() -> Self {
        let clock = Arc::new(ManualClock::new(at(D1, "09:00")));
        let core = common::with_activity(Core::open_in_memory(clock.clone()).await.unwrap()).await;
        core.set_default_tz("Europe/Vienna").unwrap();
        core.start_timer(StartTimer {
            task_id: None,
            activity_id: common::activity(),
            project_id: None,
            tag_ids: vec![],
            note: "work".into(),
            billable: None,
            addon_fields: None,
        })
        .await
        .unwrap();
        let cfg = AutoPauseConfig::default();
        Sim {
            core,
            clock,
            det: Detector::new(cfg.idle_minutes, POLL),
            cfg,
            last_input: at(D1, "09:00"),
            last_active: at(D1, "09:00"),
        }
    }

    /// One poll at `now` (GetLastInputInfo: idle = now - last input, also across sleep).
    async fn poll(&mut self, now: i64) {
        self.clock.set(now);
        let obs = Observation {
            now,
            idle_ms: Some(now - self.last_input),
            locked: None,
        };
        let period = self.det.feed(obs);
        if !self.det.is_away() {
            self.last_active = self.last_input;
        }
        if let Some(p) = period {
            self.core.handle_away(p, &self.cfg).await.unwrap();
        }
        if now % 30_000 == 0 {
            if let Ok(TimerState::Running { .. }) = self.core.timer_state().await {
                self.core.heartbeat_at(self.last_active).await.unwrap();
            }
        }
    }

    /// Polls every 5 s in [from, to), with input at each time in `inputs`.
    async fn run(&mut self, from: i64, to: i64, inputs: &[i64]) {
        let mut t = from;
        while t < to {
            if inputs.iter().any(|&i| i > t - POLL && i <= t) {
                self.last_input = *inputs.iter().filter(|&&i| i <= t).max().unwrap();
            }
            self.poll(t).await;
            t += POLL;
        }
    }

    /// The one entry ends when the work ended.
    async fn check(&self, end: &str) {
        assert_eq!(entries(&self.core).await, vec![(s("09:00"), Some(s(end)))]);
    }
}

/// Day of work: inputs until 16:00.
async fn workday(s: &mut Sim) {
    let inputs: Vec<i64> = (0..=7 * 60).map(|m| at(D1, "09:00") + m * 60_000).collect();
    s.run(at(D1, "09:00"), at(D1, "16:00") + POLL, &inputs).await;
}

#[tokio::test]
async fn s3_mouse_bump_at_1720() {
    let mut s = Sim::new().await;
    workday(&mut s).await;
    s.run(at(D1, "16:00") + POLL, at(D2, "08:00"), &[at(D1, "17:20")])
        .await;
    s.run(at(D2, "08:00"), at(D2, "08:01"), &[at(D2, "08:00")]).await;
    s.check("16:00").await;
}

#[tokio::test]
async fn s4_sleep_1730_background_wake_0200_no_input() {
    let mut s = Sim::new().await;
    workday(&mut s).await;
    s.run(at(D1, "16:00") + POLL, at(D1, "17:30"), &[]).await;
    s.run(at(D2, "02:00"), at(D2, "02:01"), &[]).await; // maintenance wake
    s.run(at(D2, "08:00"), at(D2, "08:01"), &[at(D2, "08:00")]).await;
    s.check("16:00").await;
}

#[tokio::test]
async fn s5_modern_standby_wakes_every_30_min_same_evening() {
    let mut s = Sim::new().await;
    workday(&mut s).await;
    s.run(at(D1, "16:00") + POLL, at(D1, "17:00"), &[]).await;
    // Standby from 17:00; the process gets a minute every 30 minutes.
    let mut t = at(D1, "17:30");
    while t < at(D2, "08:00") {
        s.run(t, t + 60_000, &[]).await;
        t += 30 * 60_000;
    }
    s.run(at(D2, "08:00"), at(D2, "08:01"), &[at(D2, "08:00")]).await;
    s.check("16:00").await;
}

#[tokio::test]
async fn s6_shutdown_at_1730() {
    let mut s = Sim::new().await;
    workday(&mut s).await;
    s.run(at(D1, "16:00") + POLL, at(D1, "17:30"), &[]).await;
    // App gone (shutdown / update restart). Next morning: startup check.
    s.clock.set(at(D2, "08:00"));
    s.core.check_forgotten_timer(&s.cfg).await.unwrap();
    s.check("16:00").await;
}

#[tokio::test]
async fn s7_wake_counts_as_input_at_1745_then_sleep() {
    // Wake (lid, Wake-on-LAN, display) resets GetLastInputInfo at 17:45, PC sleeps again 18:15.
    let mut s = Sim::new().await;
    workday(&mut s).await;
    s.run(at(D1, "16:00") + POLL, at(D1, "17:30"), &[]).await;
    s.run(at(D1, "17:45"), at(D1, "18:15"), &[at(D1, "17:45")]).await;
    s.run(at(D2, "08:00"), at(D2, "08:01"), &[at(D2, "08:00")]).await;
    s.check("16:00").await;
}

#[tokio::test]
async fn a_real_return_between_two_away_periods_is_not_bridged() {
    let mut s = Sim::new().await;
    workday(&mut s).await;
    let inputs: Vec<i64> = (0..=12).map(|m| at(D1, "17:20") + m * 60_000).collect();
    s.run(at(D1, "16:00") + POLL, at(D2, "08:00"), &inputs).await;
    s.run(at(D2, "08:00"), at(D2, "08:01"), &[at(D2, "08:00")]).await;
    assert_eq!(
        entries(&s.core).await,
        vec![(self::s("09:00"), Some(self::s("17:32")))]
    );
}

#[tokio::test]
async fn bridged_pauses_are_resolved_and_the_stop_can_be_undone() {
    let (core, clock, _) = setup().await;
    let cfg = AutoPauseConfig::default();
    clock.set(at(DAY, "17:20"));
    core.handle_away(period("16:00", "17:20", AwayCause::Locked), &cfg)
        .await
        .unwrap();
    clock.set(at("2026-06-02", "08:00"));
    let night = AwayPeriod {
        from: at(DAY, "17:20"),
        to: at("2026-06-02", "08:00"),
        cause: AwayCause::Suspended,
    };
    let pause = core.handle_away(night, &cfg).await.unwrap().unwrap();
    assert_eq!(entries(&core).await, vec![(s("09:00"), Some(s("16:00")))]);
    assert_eq!(core.pending_away().await.unwrap().len(), 1);
    core.resolve_away(&pause.id, AwayResolution::Keep).await.unwrap();
    assert_eq!(entries(&core).await, vec![(s("09:00"), None)]);
}

#[tokio::test]
async fn no_empty_entry_after_a_decided_pause_and_undo_keeps_the_gap() {
    let (core, clock, _) = setup().await;
    let cfg = AutoPauseConfig::default();
    clock.set(at(DAY, "17:20"));
    let first = core
        .handle_away(period("16:00", "17:20", AwayCause::Locked), &cfg)
        .await
        .unwrap()
        .unwrap();
    core.resolve_away(&first.id, AwayResolution::Exclude)
        .await
        .unwrap();
    clock.set(at("2026-06-02", "08:00"));
    let night = AwayPeriod {
        from: at(DAY, "17:20"),
        to: at("2026-06-02", "08:00"),
        cause: AwayCause::Suspended,
    };
    let pause = core.handle_away(night, &cfg).await.unwrap().unwrap();
    assert_eq!(entries(&core).await, vec![(s("09:00"), Some(s("16:00")))]);
    core.resolve_away(&pause.id, AwayResolution::Keep).await.unwrap();
    let list = entries(&core).await;
    assert_eq!(list[0], (s("09:00"), Some(s("16:00"))));
    assert_eq!(list[1], (s("17:20"), None));
}

#[tokio::test]
async fn a_short_away_without_a_stop_is_unchanged() {
    let (core, clock, _) = setup().await;
    let cfg = AutoPauseConfig::default();
    clock.set(at(DAY, "10:12"));
    for (from, to) in [("10:00", "10:05"), ("10:06", "10:12")] {
        core.handle_away(period(from, to, AwayCause::Locked), &cfg)
            .await
            .unwrap();
    }
    assert_eq!(entries(&core).await.len(), 3);
    assert_eq!(core.pending_away().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_restart_after_idle_time_during_the_day_does_not_cut_it() {
    let (core, clock, _) = setup().await;
    clock.set(at(DAY, "10:40"));
    core.heartbeat_at(at(DAY, "10:00")).await.unwrap();
    clock.set(at(DAY, "10:41"));
    let cfg = AutoPauseConfig::default();
    assert!(core.check_forgotten_timer(&cfg).await.unwrap().is_none());
    // A longer closure still only counts from the last heartbeat.
    clock.set(at(DAY, "10:45"));
    let pause = core.check_forgotten_timer(&cfg).await.unwrap().unwrap();
    assert_eq!(pause.start_at, at(DAY, "10:40"));
}

#[tokio::test]
async fn a_few_minutes_of_real_use_are_not_bridged() {
    let (core, clock, _) = setup().await;
    let cfg = AutoPauseConfig::default();
    clock.set(at(DAY, "15:50"));
    let idle = core
        .handle_away(period("15:10", "15:50", AwayCause::Idle), &cfg)
        .await
        .unwrap()
        .unwrap();
    clock.set(at("2026-06-02", "08:00"));
    let night = AwayPeriod {
        from: at(DAY, "15:53"),
        to: at("2026-06-02", "08:00"),
        cause: AwayCause::Idle,
    };
    core.handle_away(night, &cfg).await.unwrap();
    assert_eq!(entries(&core).await, vec![(s("09:00"), Some(s("15:53")))]);
    let pending = core.pending_away().await.unwrap();
    assert!(pending
        .iter()
        .any(|i| i.pause.id == idle.id && i.pause.accepted.is_none()));
}
