use quick_cache::unsync::Cache;
use quick_cache::{DefaultHashBuilder, Equivalent, Lifecycle, UnitWeighter};

use crate::PreparedStatement;

pub(crate) type StatementKey = (Option<String>, String);

#[derive(Hash)]
struct StatementKeyRef<'a>(Option<&'a str>, &'a str);

impl Equivalent<StatementKey> for StatementKeyRef<'_> {
    fn equivalent(&self, (db, sql): &StatementKey) -> bool {
        self.0 == db.as_deref() && self.1 == sql
    }
}

struct CollectEvicted;

impl Lifecycle<StatementKey, usize> for CollectEvicted {
    type RequestState = Vec<usize>;

    fn on_evict(&self, state: &mut Vec<usize>, _key: StatementKey, val: usize) {
        state.push(val);
    }
}

pub(crate) struct StatementCache {
    indices: Cache<StatementKey, usize, UnitWeighter, DefaultHashBuilder, CollectEvicted>,
    statements: Vec<Option<PreparedStatement>>,
    free_indices: Vec<usize>,
}

impl StatementCache {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            indices: Cache::with(
                capacity as u64,
                UnitWeighter,
                DefaultHashBuilder::default(),
                CollectEvicted,
            ),
            statements: Vec::new(),
            free_indices: Vec::new(),
        }
    }

    pub(crate) fn take(
        &mut self,
        db: Option<&str>,
        sql: &str,
    ) -> Option<(usize, PreparedStatement)> {
        let index = *self.indices.get(&StatementKeyRef(db, sql))?;
        let stmt = self.statements.get_mut(index)?.take()?;
        Some((index, stmt))
    }

    pub(crate) fn put_back(&mut self, index: usize, stmt: PreparedStatement) {
        self.statements[index] = Some(stmt);
    }

    pub(crate) fn insert(
        &mut self,
        key: StatementKey,
        stmt: PreparedStatement,
    ) -> Vec<PreparedStatement> {
        let index = self.free_indices.pop().unwrap_or(self.statements.len());
        match self.statements.get_mut(index) {
            Some(slot) => *slot = Some(stmt),
            None => self.statements.push(Some(stmt)),
        }
        let mut evicted = Vec::new();
        self.indices.insert_with_lifecycle(key, index, &mut evicted);
        self.free_indices.extend_from_slice(&evicted);
        evicted
            .into_iter()
            .filter_map(|evicted_index| self.statements[evicted_index].take())
            .collect()
    }

    pub(crate) fn drain(&mut self) -> Vec<PreparedStatement> {
        self.indices.clear();
        self.free_indices.clear();
        self.statements.drain(..).flatten().collect()
    }
}
