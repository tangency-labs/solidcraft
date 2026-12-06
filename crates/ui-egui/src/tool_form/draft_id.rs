//! Session-local identity for an authored row that has no document ID until its tool commits.
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DraftId(u64);

impl Default for DraftId {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl DraftId {
    pub(crate) fn key(self, prefix: &str) -> String {
        format!("{prefix}:{}", self.0)
    }
}
