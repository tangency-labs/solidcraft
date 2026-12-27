//! Insert-based [`serde_json::Map`] collection helpers that avoid `Map::from_iter`'s
//! `driftsort` monomorphization at cold call sites.

use serde_json::Value;

/// Collect `(String, Value)` pairs into a [`serde_json::Map`] via `insert`, avoiding
/// `BTreeMap::from_iter`'s `driftsort` monomorphization.
pub trait CollectJsonMap: Iterator<Item = (String, Value)> + Sized {
    /// Collect into a [`serde_json::Map`] via `insert`.
    fn collect_json_map(self) -> serde_json::Map<String, Value> {
        let mut map = serde_json::Map::new();
        for (k, v) in self {
            map.insert(k, v);
        }
        map
    }
}

impl<I: Iterator<Item = (String, Value)>> CollectJsonMap for I {}

/// Build a [`serde_json::Map`] from any iterable via `insert`, avoiding `Map::from_iter`'s
/// `driftsort` monomorphization.
pub fn json_map_from(iter: impl IntoIterator<Item = (String, Value)>) -> serde_json::Map<String, Value> {
    iter.into_iter().collect_json_map()
}
