//! The perf guard (PLAN §9, S12): counts and a virtual-time bound, so P1, P2, P7 and P8
//! cannot come back, and no wall-clock number is ever compared on a noisy CI runner.
//!
//! The check tests run on tokio's paused clock: the mock's request latency (80-150 ms, per
//! repo, deterministic) and the fake inventory scan are virtual sleeps, so the elapsed time
//! is exact and the same on every machine. The semaphore-bounded makespan for N requests
//! with at most 8 in flight is at most `ceil(N / 8)` rounds of the slowest request; the test
//! allows twice that (`K`) plus the scan. Serial checks (P2) take about N times the mean
//! latency, which is far outside it.

mod common;

use std::time::Duration;

use common::perf::{MAX_LATENCY, SCAN_DELAY, World};
use common::*;
use molt_core::status::RowState;
use molt_engine::command::Selection;
use molt_engine::event::Event;

/// How much slower than the ideal a check may be.
const K: u32 = 2;
const NET: usize = 8;

fn bound(requests: usize) -> Duration {
    let rounds = requests.div_ceil(NET) as u32;
    (MAX_LATENCY * rounds + SCAN_DELAY) * K
}

/// One check of everything on a started engine; returns the (virtual) time it took.
async fn timed_check(e: &mut Engine, apps: usize) -> Duration {
    let t0 = tokio::time::Instant::now();
    let summary = e.check(Selection::All).await;
    let took = t0.elapsed();
    assert_eq!(summary.counts.available as usize, apps, "{summary:?}");
    assert_eq!(summary.counts.failed, 0, "{summary:?}");
    took
}

/// Cold (no ETags), then warm (every request a 304), for N apps. The launch scan is allowed
/// to finish first, so each check's scan count is its own.
async fn cold_then_warm(n: usize) {
    let world = World::new(n);
    let mut e = world.start();
    e.ready().await;
    tokio::time::sleep(SCAN_DELAY * 2).await;
    assert_eq!(world.platform.scans(), 1, "one scan at launch");
    // "Check all" also asks about Molt itself: N + 1 requests.
    let requests = n + 1;

    // ---- cold ----
    let (scans, calls) = (world.platform.scans(), world.releases.calls());
    let took = timed_check(&mut e, n).await;
    assert!(
        took <= bound(requests),
        "n={n}: cold check took {took:?}, allowed {:?} (P2)",
        bound(requests)
    );
    let calls = world.releases.calls().since(calls);
    assert_eq!(
        world.platform.scans() - scans,
        1,
        "n={n}: one scan per batch (P1)"
    );
    assert_eq!(calls.latest, requests, "n={n}: one request per app");
    assert_eq!(calls.since, 0, "n={n}: no second request per app");
    assert_eq!(
        calls.full_fetches, requests,
        "n={n}: cold means full bodies"
    );
    assert_eq!(calls.not_modified, 0, "n={n}");
    assert_eq!(
        (calls.downloads, calls.checksums),
        (0, 0),
        "n={n}: a check downloads nothing"
    );
    assert_eq!(
        world.releases.peak_in_flight(),
        NET.min(requests),
        "n={n}: the net semaphore lets exactly {NET} requests run at once (P2)"
    );
    assert!(
        took >= common::perf::MIN_LATENCY,
        "the latency really was injected: {took:?}"
    );
    eprintln!("n={n:3} cold {took:?} (allowed {:?})", bound(requests));

    // ---- warm ----
    world.releases.reset_peak();
    let (scans, calls) = (world.platform.scans(), world.releases.calls());
    let took = timed_check(&mut e, n).await;
    assert!(
        took <= bound(requests),
        "n={n}: warm check took {took:?}, allowed {:?} (P2)",
        bound(requests)
    );
    let calls = world.releases.calls().since(calls);
    assert_eq!(world.platform.scans() - scans, 1, "n={n}: warm: one scan");
    assert_eq!(calls.latest, requests, "n={n}: warm: one request per app");
    assert_eq!(calls.since, 0, "n={n}");
    assert_eq!(
        calls.full_fetches, 0,
        "n={n}: warm: no full body, every release answers 304 (P8)"
    );
    assert_eq!(calls.not_modified, requests, "n={n}");
    assert_eq!((calls.downloads, calls.checksums), (0, 0), "n={n}");
    assert_eq!(world.releases.peak_in_flight(), NET.min(requests), "n={n}");
    eprintln!("n={n:3} warm {took:?}");
    e.stop().await;
}

#[tokio::test(start_paused = true)]
async fn checking_25_apps_is_bounded_by_the_net_semaphore() {
    cold_then_warm(25).await;
}

#[tokio::test(start_paused = true)]
async fn checking_50_apps_is_bounded_by_the_net_semaphore() {
    cold_then_warm(50).await;
}

#[tokio::test(start_paused = true)]
async fn checking_100_apps_is_bounded_by_the_net_semaphore() {
    cold_then_warm(100).await;
}

/// The latencies are what the guard's bound assumes: inside 80-150 ms, spread, repeatable.
#[test]
fn the_injected_latencies_are_deterministic_and_in_range() {
    use common::perf::{MIN_LATENCY, app_name, latency_of};
    let all: Vec<Duration> = (0..100)
        .map(|i| latency_of(&format!("acme/{}", app_name(i))))
        .collect();
    assert!(all.iter().all(|d| (MIN_LATENCY..=MAX_LATENCY).contains(d)));
    assert!(
        all.iter().min().unwrap() < &Duration::from_millis(90),
        "{all:?}"
    );
    assert!(
        all.iter().max().unwrap() > &Duration::from_millis(140),
        "{all:?}"
    );
    assert_eq!(all[7], latency_of("acme/app007"));
    // Serial (what git-updater does, P2) is far outside the 100-app bound.
    let serial: Duration = all.iter().sum();
    assert!(serial > bound(101) * 2, "{serial:?} vs {:?}", bound(101));
}

/// P7: with a persisted check cache the window shows every app's last known state at once:
/// all the rows, flagged stale, arrive before `Ready`, with no request sent and with the
/// (slow) launch scan still running.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn launch_shows_the_cached_state_before_any_request_or_scan_finishes() {
    const N: usize = 100;
    let world = World::new(N);
    world.persist_a_check_cache().await;
    // From here the scan is slow enough that Ready can't be waiting for it.
    let slow = Duration::from_secs(10);
    *world.platform.0.scan_delay.lock().unwrap() = slow;

    let scans = world.platform.scans();
    let calls = world.releases.calls();
    let t0 = std::time::Instant::now();
    let mut e = world.start();
    e.ready().await;
    let to_ready = t0.elapsed();
    assert!(
        to_ready < slow / 5,
        "Ready took {to_ready:?}: it must not wait for the {slow:?} inventory scan"
    );

    let rows: Vec<_> = e
        .seen
        .iter()
        .filter_map(|ev| match ev {
            Event::AppState { app } => Some(app.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), N, "every app has a row before Ready");
    assert!(
        rows.iter().all(|r| r.flags.stale),
        "from the cache, flagged stale"
    );
    assert!(
        rows.iter()
            .all(|r| r.latest.as_ref().is_some_and(|l| l.tag == "v2.0.0")
                && !matches!(r.state, RowState::Loading)),
        "the last known Available column is shown at once, not a blank: {:?}",
        rows.first()
    );
    assert_eq!(
        world.releases.calls(),
        calls,
        "no request was needed to show them"
    );
    assert!(
        world.platform.scans() - scans <= 1,
        "the background scan may have started, never more than one"
    );
    eprintln!("100 apps: spawn -> Ready {to_ready:?}");
    e.stop().await;
}
