//! The inventory cache (PLAN §5.3, P1): one scan per batch, single-flight, refreshed per
//! app after its install instead of globally.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use molt_core::inventory::InventoryRecord;
use molt_core::{AppKey, MoltError};
use molt_platform::{InventoryScope, Platform};

#[derive(Debug, Default)]
pub(crate) struct InventoryCache {
    /// Held for the whole scan, so concurrent callers wait for one scan instead of
    /// starting their own.
    state: tokio::sync::Mutex<InvState>,
    /// The newest generation a batch asked for.
    wanted: AtomicU64,
    scanning: AtomicBool,
}

#[derive(Debug, Default)]
struct InvState {
    generation: u64,
    all: Option<Arc<Vec<InventoryRecord>>>,
    /// One app's entries, probed after its install (or seen by an installer watcher);
    /// they win over the full scan, for the generation they were read in: a later batch
    /// looks again.
    per_app: HashMap<AppKey, (u64, Arc<Vec<InventoryRecord>>)>,
}

impl InventoryCache {
    /// A new batch wants a fresh scan, unless one is already running (it started moments
    /// ago, so the batch shares it). Returns the generation the batch's jobs ask for.
    pub fn begin_batch(&self) -> u64 {
        if self.scanning.load(Ordering::Acquire) {
            return self.wanted.load(Ordering::Acquire);
        }
        self.wanted.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// The full inventory, scanned at most once per generation.
    pub async fn all<P: Platform>(
        &self,
        platform: &P,
        generation: u64,
    ) -> Result<Arc<Vec<InventoryRecord>>, MoltError> {
        let mut state = self.state.lock().await;
        if let Some(all) = &state.all
            && state.generation >= generation
        {
            return Ok(all.clone());
        }
        let target = self.wanted.load(Ordering::Acquire).max(generation);
        self.scanning.store(true, Ordering::Release);
        let scanned = platform.installed_apps(InventoryScope::Fast).await;
        self.scanning.store(false, Ordering::Release);
        let records = Arc::new(scanned?);
        state.all = Some(records.clone());
        state.generation = target;
        state.per_app.clear();
        Ok(records)
    }

    /// The records to match one app against: its own probe if it has one, else the full
    /// inventory for `generation`.
    pub async fn for_app<P: Platform>(
        &self,
        platform: &P,
        key: &AppKey,
        generation: u64,
    ) -> Result<Arc<Vec<InventoryRecord>>, MoltError> {
        if let Some(own) = self.own(key, generation).await {
            return Ok(own);
        }
        self.all(platform, generation).await
    }

    /// One app's own probe, if it is recent enough for `generation`.
    pub async fn own(&self, key: &AppKey, generation: u64) -> Option<Arc<Vec<InventoryRecord>>> {
        let state = self.state.lock().await;
        state
            .per_app
            .get(key)
            .filter(|(g, _)| *g >= generation)
            .map(|(_, records)| records.clone())
    }

    /// Re-read one app's entries (after its install), without a full scan.
    pub async fn refresh_app<P: Platform>(
        &self,
        platform: &P,
        key: &AppKey,
        needle: &str,
    ) -> Result<Arc<Vec<InventoryRecord>>, MoltError> {
        let records = Arc::new(platform.probe_installed(needle).await?);
        let generation = self.wanted.load(Ordering::Acquire);
        self.set_app(key, generation, records.clone()).await;
        Ok(records)
    }

    /// The installer watcher's probe, for the check it starts next: that batch needs no scan.
    pub async fn set_app_for_next_batch(&self, key: &AppKey, records: Arc<Vec<InventoryRecord>>) {
        let next = self.wanted.load(Ordering::Acquire) + 1;
        self.set_app(key, next, records).await;
    }

    async fn set_app(&self, key: &AppKey, generation: u64, records: Arc<Vec<InventoryRecord>>) {
        self.state
            .lock()
            .await
            .per_app
            .insert(key.clone(), (generation, records));
    }

    /// The last full scan, without scanning.
    pub async fn last(&self) -> Option<Arc<Vec<InventoryRecord>>> {
        self.state.lock().await.all.clone()
    }
}
