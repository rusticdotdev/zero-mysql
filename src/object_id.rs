use std::sync::atomic::{AtomicU64, Ordering};

static OBJECT_ID: AtomicU64 = AtomicU64::new(0);

pub(crate) fn next_object_id() -> u64 {
    OBJECT_ID.fetch_add(1, Ordering::Relaxed)
}
