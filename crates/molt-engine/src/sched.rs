//! The scheduler's resources (PLAN §5.3): API and download semaphores, install lanes, the
//! rate-limit gate, and the in-process holder of the cross-process update lock.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use molt_core::Timestamp;
use molt_core::config::InstallerKind;
use molt_core::host::Os;
use molt_store::UpdateLock;
use tokio::sync::{OwnedMutexGuard, Semaphore};

use crate::job::Limits;

#[derive(Debug)]
pub(crate) struct Sched {
    /// Concurrent GitHub API calls.
    pub net: Semaphore,
    /// Concurrent asset downloads.
    pub downloads: Semaphore,
    pub lanes: Lanes,
    pub gate: RateGate,
    pub progress_interval: std::time::Duration,
}

impl Sched {
    pub fn new(limits: &Limits) -> Self {
        let hz = limits.progress_hz.max(1);
        Sched {
            net: Semaphore::new(limits.net.max(1)),
            downloads: Semaphore::new(limits.downloads.max(1)),
            lanes: Lanes::default(),
            gate: RateGate::default(),
            progress_interval: std::time::Duration::from_millis(1000 / u64::from(hz)),
        }
    }
}

/// Which install lane a job needs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Lane {
    /// Windows Installer: one at a time machine-wide (the global MSI mutex).
    Msi,
    /// Every other installer. On macOS and Linux pkg/deb/rpm share it, so they run one at
    /// a time; on Windows it is the second lane beside MSI.
    Installer,
    /// A portable swap, keyed by its folder (`norm_dir`): swaps of distinct folders run in
    /// parallel, two of the same folder never do.
    Folder(String),
}

impl Lane {
    pub fn for_installer(os: Os, kind: InstallerKind) -> Lane {
        if os == Os::Windows && kind == InstallerKind::Msi {
            Lane::Msi
        } else {
            Lane::Installer
        }
    }

    pub fn for_folder(os: Os, dir: &str) -> Lane {
        Lane::Folder(molt_core::config::norm_dir(dir, os))
    }
}

#[derive(Debug, Default)]
pub(crate) struct Lanes {
    lanes: Mutex<HashMap<Lane, Arc<tokio::sync::Mutex<()>>>>,
}

impl Lanes {
    fn lane(&self, lane: &Lane) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
        map.entry(lane.clone()).or_default().clone()
    }

    /// Take the lane now if it is free.
    pub fn try_enter(&self, lane: &Lane) -> Option<OwnedMutexGuard<()>> {
        self.lane(lane).try_lock_owned().ok()
    }

    /// Wait for the lane (FIFO).
    pub async fn enter(&self, lane: &Lane) -> OwnedMutexGuard<()> {
        self.lane(lane).lock_owned().await
    }
}

/// A rate-limit pause in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pause {
    /// When API calls may resume (tokio time, so tests can advance it).
    pub until: tokio::time::Instant,
    /// The quota reset GitHub announced, for the countdown.
    pub reset: Option<Timestamp>,
    pub throttled: bool,
}

/// While paused, every API-needing job waits (`waiting-github`); downloads continue.
#[derive(Debug, Default)]
pub(crate) struct RateGate {
    pause: Mutex<Option<Pause>>,
}

impl RateGate {
    pub fn current(&self) -> Option<Pause> {
        let p = self.pause.lock().unwrap_or_else(PoisonError::into_inner);
        if p.is_some_and(|p| p.until <= tokio::time::Instant::now()) {
            // Expired; whoever notices first reports the resume (see `end`).
            return *p;
        }
        *p
    }

    /// Start (or extend) a pause. `true` if there was none before.
    pub fn start(&self, pause: Pause) -> bool {
        let mut p = self.pause.lock().unwrap_or_else(PoisonError::into_inner);
        let fresh = p.is_none();
        match p.as_mut() {
            Some(old) if old.until >= pause.until => {}
            _ => *p = Some(pause),
        }
        fresh
    }

    /// End the pause if it is over. `true` for the one caller that ended it.
    pub fn end_if_over(&self) -> bool {
        let mut p = self.pause.lock().unwrap_or_else(PoisonError::into_inner);
        if p.is_some_and(|p| p.until <= tokio::time::Instant::now()) {
            *p = None;
            return true;
        }
        false
    }

    /// End it now (a new token was saved, or every waiter was cancelled).
    pub fn end(&self) -> bool {
        self.pause
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .is_some()
    }
}

/// This process's share of the cross-process update lock (`molt_store::UpdateLock`).
///
/// Installs, relocations, state writes and startup recovery hold a [`LockShare`]. The OS
/// lock is taken when the first share is wanted and released when the last one is dropped,
/// so jobs inside one engine never block each other on it while the CLI (another process)
/// is kept out.
#[derive(Debug, Default)]
pub(crate) struct LockHolder {
    inner: Arc<Mutex<Held>>,
    /// Serialises taking the OS lock, so two jobs never race to take it (the second would
    /// see this process's own lock as "held by another").
    taking: tokio::sync::Mutex<()>,
}

#[derive(Debug, Default)]
struct Held {
    shares: usize,
    lock: Option<UpdateLock>,
}

/// One holder of the update lock. Dropping the last share releases the OS lock.
#[derive(Debug)]
pub(crate) struct LockShare {
    inner: Arc<Mutex<Held>>,
}

impl Drop for LockShare {
    fn drop(&mut self) {
        let mut held = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        held.shares -= 1;
        if held.shares == 0 {
            held.lock = None;
        }
    }
}

impl LockHolder {
    /// A share of the lock if this process holds it or can take it now; else `Err` from
    /// `take` (`UpdateLocked { pid }` when another process holds it). `fresh` is told
    /// whether this call took the OS lock (startup recovery that was put off runs then).
    pub async fn try_share(
        &self,
        take: impl FnOnce() -> Result<UpdateLock, molt_core::MoltError> + Send + 'static,
    ) -> Result<(LockShare, bool), molt_core::MoltError> {
        let _taking = self.taking.lock().await;
        {
            let mut held = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if held.lock.is_some() {
                held.shares += 1;
                return Ok((
                    LockShare {
                        inner: self.inner.clone(),
                    },
                    false,
                ));
            }
        }
        let lock = tokio::task::spawn_blocking(take).await.map_err(|e| {
            molt_core::MoltError::Internal {
                detail: format!("taking the update lock: {e}"),
            }
        })??;
        let mut held = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        held.lock = Some(lock);
        held.shares += 1;
        Ok((
            LockShare {
                inner: self.inner.clone(),
            },
            true,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_follow_the_os() {
        assert_eq!(
            Lane::for_installer(Os::Windows, InstallerKind::Msi),
            Lane::Msi
        );
        assert_eq!(
            Lane::for_installer(Os::Windows, InstallerKind::Nsis),
            Lane::Installer
        );
        // pkg/deb/rpm are serialised with each other on macOS and Linux.
        assert_eq!(
            Lane::for_installer(Os::Linux, InstallerKind::Deb),
            Lane::for_installer(Os::Linux, InstallerKind::Rpm)
        );
        assert_eq!(
            Lane::for_folder(Os::Windows, "C:\\Apps\\X\\"),
            Lane::for_folder(Os::Windows, "c:/apps/x")
        );
        assert_ne!(
            Lane::for_folder(Os::Linux, "/apps/X"),
            Lane::for_folder(Os::Linux, "/apps/x")
        );
    }

    #[tokio::test]
    async fn a_lane_admits_one_at_a_time() {
        let lanes = Lanes::default();
        let a = lanes.enter(&Lane::Msi).await;
        assert!(lanes.try_enter(&Lane::Msi).is_none());
        assert!(lanes.try_enter(&Lane::Installer).is_some());
        drop(a);
        assert!(lanes.try_enter(&Lane::Msi).is_some());
    }
}
