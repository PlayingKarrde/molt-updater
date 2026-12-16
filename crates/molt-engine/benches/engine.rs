//! Engine benchmarks (S12): wall-clock numbers for PLAN §3.1's P2, P7 and P8.
//!
//! * `check/{cold,warm}/{25,50,100}`: "Check all" over N mocked repos. The mock release
//!   source sleeps 80-150 ms per request (deterministic per repo), so what is measured is
//!   the 8-slot net semaphore working through the requests, plus the engine's own cost.
//!   *Cold*: the client holds no ETags, every request is a full fetch. *Warm*: every request
//!   is a conditional GET answered `304 Not Modified`. A fake inventory scan of 300 ms
//!   overlaps the requests (one scan per batch).
//! * `launch/ready/100`: from `spawn` to the first `Ready` with a persisted check cache of
//!   100 apps, with a slow inventory scan running behind it.
//! * `launch/first_app_state/100`: from `spawn` to the first `AppState` event.
//!
//! Nothing here asserts a time; the regression guard is `tests/perf_guard.rs`, which counts
//! requests and scans and compares a virtual clock.
//!
//! Run: `cargo bench -p molt-engine --bench engine` (about 3 minutes). `-- --test` runs
//! every benchmark once, as a smoke test.

#[path = "../tests/common/mod.rs"]
mod common;

use std::time::{Duration, Instant};

use common::perf::World;
use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use molt_engine::command::Selection;
use molt_engine::event::Event;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap()
}

fn check(c: &mut Criterion) {
    let rt = runtime();
    let mut group = c.benchmark_group("check");
    group.sample_size(10);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(10));
    for n in [25usize, 50, 100] {
        for warm in [false, true] {
            let world = World::new(n);
            let mut engine = rt.block_on(async {
                let mut e = world.start();
                e.ready().await;
                // Let the launch scan finish, and (for warm) fill the ETag cache.
                tokio::time::sleep(common::perf::SCAN_DELAY * 2).await;
                e.check(Selection::All).await;
                e
            });
            let id = BenchmarkId::new(if warm { "warm" } else { "cold" }, n);
            group.bench_function(id, |b| {
                b.iter_custom(|iters| {
                    let mut total = Duration::ZERO;
                    for _ in 0..iters {
                        if !warm {
                            world.releases.forget_etags();
                        }
                        let before = world.releases.calls();
                        total += rt.block_on(async {
                            let t0 = Instant::now();
                            let summary = engine.check(Selection::All).await;
                            let took = t0.elapsed();
                            assert_eq!(summary.counts.available as usize, n);
                            took
                        });
                        let calls = world.releases.calls().since(before);
                        // The bench would be measuring something else if these moved.
                        assert_eq!(calls.latest, n + 1);
                        if warm {
                            assert_eq!(calls.full_fetches, 0);
                        } else {
                            assert_eq!(calls.not_modified, 0);
                        }
                    }
                    total
                });
            });
            rt.block_on(engine.stop());
        }
    }
    group.finish();
}

fn launch(c: &mut Criterion) {
    const N: usize = 100;
    let rt = runtime();
    let world = World::new(N);
    rt.block_on(world.persist_a_check_cache());
    // A scan that outlives the measurement: Ready must not wait for it.
    *world.platform.0.scan_delay.lock().unwrap() = Duration::from_secs(5);

    let mut group = c.benchmark_group("launch");
    group.sample_size(30);
    group.measurement_time(Duration::from_secs(5));
    group.bench_function(format!("ready/{N}"), |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                total += rt.block_on(async {
                    let t0 = Instant::now();
                    let mut e = world.start();
                    e.ready().await;
                    let took = t0.elapsed();
                    e.stop().await;
                    took
                });
            }
            total
        });
    });
    group.bench_function(format!("first_app_state/{N}"), |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                total += rt.block_on(async {
                    let t0 = Instant::now();
                    let mut e = world.start();
                    e.until("the first AppState", |ev| {
                        matches!(ev, Event::AppState { .. })
                    })
                    .await;
                    let took = t0.elapsed();
                    e.ready().await;
                    e.stop().await;
                    took
                });
            }
            total
        });
    });
    group.finish();
}

criterion_group!(benches, check, launch);
criterion_main!(benches);
