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
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Orders(Arc<BTreeMap<Vec<u64>, Order>>);

impl Orders {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, path: &[u64]) -> Order {
        self.0.get(path).copied().unwrap_or_default()
    }

    /// Refuse paths beyond the design limits without changing an existing choice.
    pub fn set(&mut self, path: Vec<u64>, order: Order) -> bool {
        if path.len() > crate::MAX_PLACEMENT_DEPTH {
            return false;
        }
        if self.get(&path) == order {
            return true;
        }
        if order == Order::Manual {
            Arc::make_mut(&mut self.0).remove(&path);
        } else {
            if self.0.len() > crate::MAX_PLACEMENTS && !self.0.contains_key(&path) {
                return false;
            }
            Arc::make_mut(&mut self.0).insert(path, order);
        }
        true
    }

    pub fn retain(&mut self, keep: impl Fn(&Vec<u64>) -> bool) {
        let gone: Vec<_> = self.0.keys().filter(|path| !path.is_empty() && !keep(path)).cloned().collect();
        for path in gone {
            Arc::make_mut(&mut self.0).remove(&path);
        }
    }

    /// Only take a worker's changes on paths the user has not reordered meanwhile.
    pub fn merge(&mut self, start: &Self, ran: Self) {
        if start == &ran {
            return;
        }
        if self == start {
            *self = ran;
            return;
        }
        for path in start.0.keys().chain(ran.0.keys().filter(|path| !start.0.contains_key(*path))) {
            let order = ran.get(path);
            if order != start.get(path) && self.get(path) == start.get(path) {
                self.set(path.clone(), order);
            }
        }
    }
}

impl Serialize for Orders {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter())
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
