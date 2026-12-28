//! Browser sort choices saved by placement path. The empty path is the design.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    Manual,
    Ascending,
    Descending,
}

/// Share the index between snapshots. A choice stores neither the child list
/// nor the children's names, so renames and new placements need no migration.
#[derive(Clone, Debug, Default)]
pub struct Orders {
    values: Arc<BTreeMap<Vec<u64>, Order>>,
    // A change back to the same order, including Manual, still supersedes a worker.
    // The counters live only in this session and do not make the design dirty.
    revisions: Arc<BTreeMap<Vec<u64>, u64>>,
}

impl PartialEq for Orders {
    fn eq(&self, other: &Self) -> bool {
        self.values == other.values
    }
}

impl Orders {
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn get(&self, path: &[u64]) -> Order {
        self.values.get(path).copied().unwrap_or_default()
    }

    /// Refuse paths beyond the design limits without changing an existing choice.
    pub fn set(&mut self, path: Vec<u64>, order: Order) -> bool {
        if path.len() > crate::MAX_PLACEMENT_DEPTH {
            return false;
        }
        if self.get(&path) == order {
            return true;
        }
        if order != Order::Manual && self.values.len() > crate::MAX_PLACEMENTS && !self.values.contains_key(&path) {
            return false;
        }
        let revision = Arc::make_mut(&mut self.revisions).entry(path.clone()).or_default();
        *revision = revision.wrapping_add(1);
        if order == Order::Manual {
            Arc::make_mut(&mut self.values).remove(&path);
        } else {
            Arc::make_mut(&mut self.values).insert(path, order);
        }
        true
    }

    pub fn has_tracked_paths(&self) -> bool {
        !self.revisions.is_empty()
    }

    pub fn retain(&mut self, keep: impl Fn(&Vec<u64>) -> bool) {
        let gone: Vec<_> = self.revisions.keys().filter(|path| !path.is_empty() && !keep(path)).cloned().collect();
        for path in gone {
            Arc::make_mut(&mut self.values).remove(&path);
            Arc::make_mut(&mut self.revisions).remove(&path);
        }
    }

    /// Transfer choices for a moved placement and the entire branch below it.
    pub fn move_placements(&mut self, moved: impl Fn(&[u64]) -> Option<Vec<u64>>) {
        let changes: Vec<_> = self.values.iter().filter_map(|(path, &order)| moved(path).map(|new| (path.clone(), new, order))).collect();
        for (path, new, order) in changes {
            Arc::make_mut(&mut self.values).remove(&path);
            Arc::make_mut(&mut self.revisions).remove(&path);
            self.set(new, order);
        }
    }

    /// A returning placement gets its old choice. An existing one can have been reset to Manual.
    pub fn restore_returning(&mut self, snapshot: &Self, existed: impl Fn(&[u64]) -> bool) {
        if Arc::ptr_eq(&self.values, &snapshot.values) {
            return;
        }
        for (path, &order) in snapshot.values.iter() {
            if !path.is_empty() && !self.values.contains_key(path) && !existed(path) {
                self.set(path.clone(), order);
            }
        }
    }

    /// Only take a worker's changes on paths the user has not reordered meanwhile.
    pub fn merge(&mut self, start: &Self, ran: Self) {
        if start == &ran {
            return;
        }
        if Arc::ptr_eq(&self.revisions, &start.revisions) && self == start {
            *self = ran;
            return;
        }
        for path in start.values.keys().chain(ran.values.keys().filter(|path| !start.values.contains_key(*path))) {
            let order = ran.get(path);
            if order != start.get(path) && self.get(path) == start.get(path) && self.revisions.get(path) == start.revisions.get(path) {
                self.set(path.clone(), order);
            }
        }
    }
}

impl Serialize for Orders {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.values.iter())
    }
}

impl<'de> Deserialize<'de> for Orders {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // An invalid optional view choice must not keep a design from opening.
        let mut orders = Self::default();
        if let serde_json::Value::Array(entries) = serde_json::Value::deserialize(d)? {
            for entry in entries.into_iter().take(crate::MAX_PLACEMENTS + 1) {
                if let Ok((path, order)) = serde_json::from_value(entry) {
                    orders.set(path, order);
                }
            }
        }
        Ok(orders)
    }
}
