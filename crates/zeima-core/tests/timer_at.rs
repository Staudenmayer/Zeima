//! `Core::at`: an action that is applied a moment after it happened.
//! Needs the `db` feature: `cargo test -p zeima-core --features db --test timer_at`.

mod common;

use std::sync::Arc;

use common::{activity, with_activity};
use zeima_core::clock::{Clock, ManualClock};
use zeima_core::model::{StartTimer, TimerState};
use zeima_core::Core;

const T0: i64 = 1_790_000_000_000;
const MIN: i64 = 60_000;

async fn running() -> (Core, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(T0));
    let core = with_activity(Core::open_in_memory(clock.clone()).await.unwrap()).await;
    core.start_timer(StartTimer {
        activity_id: activity(),
        project_id: None,
        tag_ids: vec![],
        note: String::new(),
        billable: None,
        task_id: None,
        addon_fields: None,
    })
    .await
    .unwrap();
    (core, clock)
}

async fn entry_end(core: &Core) -> Option<i64> {
    sqlx::query_scalar("SELECT end_at FROM time_entry")
        .fetch_one(core.pool())
        .await
        .unwrap()
}

async fn last_hlc(core: &Core) -> String {
    sqlx::query_scalar("SELECT hlc FROM change_log ORDER BY seq DESC LIMIT 1")
        .fetch_one(core.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn stops_and_pauses_at_the_given_time() {
    let (core, clock) = running().await;
    clock.advance(10 * MIN);
    core.at(T0 + 3 * MIN).stop_timer().await.unwrap();
    assert_eq!(entry_end(&core).await, Some(T0 + 3 * MIN));

    let (core, clock) = running().await;
    clock.advance(10 * MIN);
    let state = core.at(T0 + 4 * MIN).pause_timer().await.unwrap();
    assert!(matches!(state, TimerState::Paused { pause, .. } if pause.start_at == T0 + 4 * MIN));
    assert_eq!(entry_end(&core).await, Some(T0 + 4 * MIN));
}

#[tokio::test]
async fn a_future_time_is_now() {
    let (core, clock) = running().await;
    clock.advance(MIN);
    assert_eq!(core.at(T0 + 60 * MIN).now_ms(), clock.now_ms());
    core.at(T0 + 60 * MIN).stop_timer().await.unwrap();
    assert_eq!(entry_end(&core).await, Some(T0 + MIN));
}

#[tokio::test]
async fn an_old_time_still_gets_a_later_sync_stamp() {
    let (core, clock) = running().await;
    let before = last_hlc(&core).await;
    clock.advance(10 * MIN);
    core.at(T0 + MIN).stop_timer().await.unwrap();
    let after = last_hlc(&core).await;
    assert!(after > before, "{after} <= {before}");
    // The stamp carries the real time, so it also sorts after what another device wrote before the action arrived.
    let other = zeima_core::hlc::HlcClock::new("zzz").tick(T0 + 9 * MIN);
    assert!(after > other, "{after} <= {other}");
}

#[tokio::test]
async fn a_personal_handle_stays_personal() {
    let (core, _clock) = running().await;
    assert_eq!(core.at(T0).ctx(), core.ctx());
    assert!(!core.at(T0).ctx().shared);
}
