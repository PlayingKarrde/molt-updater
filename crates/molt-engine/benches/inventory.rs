//! The inventory scan on the real `Native` platform (S12): how long the host takes to list
//! what is installed (`InventoryScope::Fast`, what a check needs). Windows reads the
//! registry, Linux reads the dpkg/rpm/flatpak/snap databases.
//!
//! Host-dependent by nature: the numbers say something about this machine only, so nothing
//! is asserted. CI runs it once (`-- --test`) to show it still runs; macOS is an O4 stub and
//! is skipped with a message.
//!
//! Run: `cargo bench -p molt-engine --bench inventory`.

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod bench {
    use std::time::Duration;

    use criterion::{Criterion, criterion_group};
    use molt_platform::{InventoryScope, Native, Platform};

    fn scan(c: &mut Criterion) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let platform = match Native::new() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("inventory bench skipped: no native platform here ({e})");
                return;
            }
        };
        // One look, so the log says what was scanned.
        match rt.block_on(platform.installed_apps(InventoryScope::Fast)) {
            Ok(records) => eprintln!(
                "inventory scan on {:?}: {} installed entries",
                platform.host().os,
                records.len()
            ),
            Err(e) => eprintln!("inventory scan failed ({e}); timing the attempt anyway"),
        }
        let mut group = c.benchmark_group("inventory");
        group.sample_size(10);
        group.warm_up_time(Duration::from_secs(1));
        group.measurement_time(Duration::from_secs(10));
        group.bench_function("scan_fast", |b| {
            b.iter(|| {
                let _ = rt.block_on(platform.installed_apps(InventoryScope::Fast));
            });
        });
        group.finish();
    }

    criterion_group!(benches, scan);
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
criterion::criterion_main!(bench::benches);

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn main() {
    eprintln!(
        "inventory bench skipped on this OS: the macOS platform is an O4 stub and the \
         Native scan is not implemented yet"
    );
}
