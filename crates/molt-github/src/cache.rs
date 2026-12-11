//! The ETag cache behind conditional requests.
//!
//! The client asks the cache for the last `ETag` and body of a URL, sends `If-None-Match`,
//! and on `304 Not Modified` serves the stored body. A 304 costs no API quota.
//!
//! The storage is a trait because Molt's disk store (`molt-store`) owns the files. This
//! crate ships [`MemoryEtagCache`], which the tests and `GithubClient::new` use.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

/// One cached API response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedBody {
    /// The `ETag` header exactly as GitHub sent it (weak validators included).
    pub etag: String,
    /// The JSON body of the `200` response that carried that ETag.
    pub body: Vec<u8>,
}

/// Where ETags and bodies are kept, keyed by the full request URL.
///
/// Calls happen on the async runtime, so an implementation that touches the disk should keep
/// each call short. A failed `put` is the implementation's to swallow: the cache is an
/// optimisation, never a reason to fail a check.
pub trait EtagCache: Send + Sync + 'static {
    fn get(&self, url: &str) -> Option<CachedBody>;
    fn put(&self, url: &str, entry: CachedBody);
}

/// A process-lifetime cache.
#[derive(Default)]
pub struct MemoryEtagCache {
    entries: Mutex<HashMap<String, CachedBody>>,
}

impl MemoryEtagCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many URLs are cached.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, CachedBody>> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl fmt::Debug for MemoryEtagCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryEtagCache")
            .field("entries", &self.len())
            .finish()
    }
}

impl EtagCache for MemoryEtagCache {
    fn get(&self, url: &str) -> Option<CachedBody> {
        self.lock().get(url).cloned()
    }

    fn put(&self, url: &str, entry: CachedBody) {
        self.lock().insert(url.to_owned(), entry);
    }
}
