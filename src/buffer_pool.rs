use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use crate::BufferSet;

const POOL_CAPACITY: usize = 128;

pub static GLOBAL_BUFFER_POOL: LazyLock<Arc<BufferPool>> =
    LazyLock::new(|| Arc::new(BufferPool::default()));

/// A pooled `Vec<u8>` that returns itself to the pool on drop.
pub struct PooledColumnDefinitionVec {
    pool: Arc<BufferPool>,
    inner: ManuallyDrop<Vec<u8>>,
}

impl PooledColumnDefinitionVec {
    fn new(pool: Arc<BufferPool>, vec: Vec<u8>) -> Self {
        Self {
            pool,
            inner: ManuallyDrop::new(vec),
        }
    }
}

impl Deref for PooledColumnDefinitionVec {
    type Target = Vec<u8>;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for PooledColumnDefinitionVec {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl Drop for PooledColumnDefinitionVec {
    fn drop(&mut self) {
        // SAFETY: inner is never accessed after this
        let vec = unsafe { ManuallyDrop::take(&mut self.inner) };
        self.pool.return_column_definition(vec);
    }
}

/// A pooled `BufferSet` that returns itself to the pool on drop.
pub struct PooledBufferSet {
    pool: Arc<BufferPool>,
    inner: ManuallyDrop<BufferSet>,
}

impl PooledBufferSet {
    fn new(pool: Arc<BufferPool>, buffer_set: BufferSet) -> Self {
        Self {
            pool,
            inner: ManuallyDrop::new(buffer_set),
        }
    }
}

impl Deref for PooledBufferSet {
    type Target = BufferSet;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for PooledBufferSet {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl Drop for PooledBufferSet {
    fn drop(&mut self) {
        // SAFETY: inner is never accessed after this
        let buffer_set = unsafe { ManuallyDrop::take(&mut self.inner) };
        self.pool.return_buffer_set(buffer_set);
    }
}

#[derive(derive_more::Debug)]
pub struct BufferPool {
    #[debug("..")]
    buffer_sets: Mutex<Vec<BufferSet>>,
    #[debug("..")]
    column_definition_buffers: Mutex<Vec<Vec<u8>>>,
    capacity: usize,
    /// When a buffer is returned to the pool, calls `Vec::shrink_to(soft_buffer_cap)`
    pub soft_buffer_cap: Option<usize>,
}

impl BufferPool {
    pub fn new(capacity: usize) -> Self {
        Self {
            buffer_sets: Mutex::new(Vec::with_capacity(capacity)),
            column_definition_buffers: Mutex::new(Vec::with_capacity(capacity)),
            capacity,
            soft_buffer_cap: None,
        }
    }

    pub fn get_buffer_set(self: &Arc<Self>) -> PooledBufferSet {
        let buffer_set = self
            .buffer_sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        PooledBufferSet::new(Arc::clone(self), buffer_set.unwrap_or_default())
    }

    pub fn return_buffer_set(&self, mut buffer_set: BufferSet) {
        // Clear buffers but preserve capacity up to the soft cap
        buffer_set.initial_handshake.clear();
        buffer_set.read_buffer.clear();
        buffer_set.column_definition_buffer.clear();
        // write_buffer is handled by new_write_buffer()

        if let Some(soft_buffer_cap) = self.soft_buffer_cap {
            buffer_set.initial_handshake.shrink_to(soft_buffer_cap);
            buffer_set.read_buffer.shrink_to(soft_buffer_cap);
            buffer_set
                .column_definition_buffer
                .shrink_to(soft_buffer_cap);
            // shrink_to keeps the length, so drop the old payload first.
            // The 4-byte header space stays.
            buffer_set.write_buffer.truncate(4);
            buffer_set.write_buffer.shrink_to(soft_buffer_cap);
        }

        // Ignore if pool is full
        let mut buffer_sets = self
            .buffer_sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if buffer_sets.len() < self.capacity {
            buffer_sets.push(buffer_set);
        }
    }

    pub fn get_column_definition(self: &Arc<Self>) -> PooledColumnDefinitionVec {
        let vec = self
            .column_definition_buffers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        PooledColumnDefinitionVec::new(Arc::clone(self), vec.unwrap_or_default())
    }

    pub fn return_column_definition(&self, mut vec: Vec<u8>) {
        vec.clear();
        // Ignore if pool is full
        let mut column_definition_buffers = self
            .column_definition_buffers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if column_definition_buffers.len() < self.capacity {
            column_definition_buffers.push(vec);
        }
    }
}

impl Default for BufferPool {
    fn default() -> Self {
        Self::new(POOL_CAPACITY)
    }
}
