//! CPU-only reference for leasing immutable CAD acceleration assets.
//! One pool per device/build configuration. No GPU objects are created here.
//! The caller keeps each lease through actual GPU completion, not just submit.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AssetKey(pub u64, pub u64); // stable mesh id, geometry revision

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidSize,
    ConflictingSize(AssetKey),
    Overflow,
    Budget { needed: u64, limit: u64 },
    Poisoned,
}

#[derive(Default)]
struct State {
    bytes: u64,
    assets: BTreeMap<AssetKey, (u64, u64)>, // bytes, live lease count
}

#[derive(Clone)]
pub struct Pool {
    limit: u64,
    state: Arc<Mutex<State>>,
}

pub struct Lease {
    state: Arc<Mutex<State>>,
    keys: Vec<AssetKey>,
    private_bytes: u64, // generation-local instance/TLAS bytes
}

impl Pool {
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    pub fn bytes(&self) -> Result<u64, Error> {
        Ok(self.state.lock().map_err(|_| Error::Poisoned)?.bytes)
    }

    pub fn reserve(
        &self,
        instances: impl IntoIterator<Item = (AssetKey, u64)>,
        private_bytes: u64,
    ) -> Result<Lease, Error> {
        // Several occurrences of the same mesh in one generation share a BLAS.
        let mut unique = BTreeMap::new();
        for (key, bytes) in instances {
            if bytes == 0 {
                return Err(Error::InvalidSize);
            }
            if unique.insert(key, bytes).is_some_and(|old| old != bytes) {
                return Err(Error::ConflictingSize(key));
            }
        }
        let keys = unique.keys().copied().collect();
        let mut state = self.state.lock().map_err(|_| Error::Poisoned)?;
        let mut peak = state
            .bytes
            .checked_add(private_bytes)
            .ok_or(Error::Overflow)?;
        for (&key, &bytes) in &unique {
            if let Some(&(existing, leases)) = state.assets.get(&key) {
                if bytes != existing {
                    return Err(Error::ConflictingSize(key));
                }
                leases.checked_add(1).ok_or(Error::Overflow)?;
            } else {
                peak = peak.checked_add(bytes).ok_or(Error::Overflow)?;
            }
        }
        if peak > self.limit {
            return Err(Error::Budget {
                needed: peak,
                limit: self.limit,
            });
        }
        // All arithmetic and admission checked before mutating any counters.
        for (key, bytes) in unique {
            state.assets.entry(key).or_insert((bytes, 0)).1 += 1;
        }
        state.bytes = peak;
        Ok(Lease {
            state: Arc::clone(&self.state),
            keys,
            private_bytes,
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        // A poisoned pool is never allowed to admit again. Ignore poison only
        // for destruction, where we still want surviving leases to retire.
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.bytes -= self.private_bytes;
        for key in &self.keys {
            if let std::collections::btree_map::Entry::Occupied(mut entry) =
                state.assets.entry(*key)
            {
                let (bytes, live) = entry.get_mut();
                *live -= 1;
                if *live == 0 {
                    let bytes = *bytes;
                    entry.remove();
                    state.bytes -= bytes;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const OLD: AssetKey = AssetKey(1, 0);
    const NEW: AssetKey = AssetKey(1, 1);

    #[test]
    fn ten_thousand_instances_share_blas_but_not_tlas_across_generations() {
        let pool = Pool::new(120);
        let a = pool
            .reserve(std::iter::repeat_n((OLD, 100), 10_000), 10)
            .unwrap();
        let b = pool.reserve([(OLD, 100)], 10).unwrap();
        assert_eq!(pool.bytes(), Ok(120));
        drop(a);
        assert_eq!(pool.bytes(), Ok(110));
        drop(b);
        assert_eq!(pool.bytes(), Ok(0));
    }

    #[test]
    fn newer_geometry_cannot_retire_old_inflight_generation_or_mutate_it() {
        let pool = Pool::new(200);
        let first = pool.reserve([(OLD, 110)], 5).unwrap();
        assert!(matches!(
            pool.reserve([(NEW, 90)], 5),
            Err(Error::Budget {
                needed: 210,
                limit: 200
            })
        ));
        assert_eq!(pool.bytes(), Ok(115));
        drop(first);
        let _second = pool.reserve([(NEW, 90)], 5).unwrap();
        assert_eq!(pool.bytes(), Ok(95));
    }

    #[test]
    fn out_of_order_completion_keeps_assets_shared_by_surviving_generation() {
        let pool = Pool::new(205);
        let stable = AssetKey(2, 0);
        let old = pool.reserve([(OLD, 70), (stable, 30)], 5).unwrap();
        let new = pool.reserve([(NEW, 75), (stable, 30)], 5).unwrap();
        assert_eq!(pool.bytes(), Ok(185));
        drop(new);
        assert_eq!(pool.bytes(), Ok(105));
        drop(old);
        assert_eq!(pool.bytes(), Ok(0));
    }

    #[test]
    fn malformed_and_overflow_requests_leave_existing_accounting_unchanged() {
        let pool = Pool::new(u64::MAX);
        let lease = pool.reserve([(OLD, 12)], 3).unwrap();
        assert!(matches!(
            pool.reserve([(OLD, 11)], 0),
            Err(Error::ConflictingSize(OLD))
        ));
        assert!(matches!(
            pool.reserve([(NEW, 11), (NEW, 12)], 0),
            Err(Error::ConflictingSize(NEW))
        ));
        assert!(matches!(
            pool.reserve([(NEW, 0)], 0),
            Err(Error::InvalidSize)
        ));
        assert!(matches!(
            pool.reserve([(NEW, u64::MAX)], 0),
            Err(Error::Overflow)
        ));
        assert_eq!(pool.bytes(), Ok(15));
        drop(lease);
        assert_eq!(pool.bytes(), Ok(0));
    }

    #[test]
    fn concurrent_reservations_cannot_oversubscribe() {
        let pool = Pool::new(100);
        let enter = std::sync::Barrier::new(3);
        std::thread::scope(|s| {
            let enter = &enter;
            let hold = pool.reserve([(OLD, 45)], 5).unwrap();
            let a = pool.clone();
            let b = pool.clone();
            // The barrier gates worker starts. Joined Lease values hold
            // successful reservations until both reservation calls finish.
            let x = s.spawn(move || {
                enter.wait();
                a.reserve([(AssetKey(2, 0), 30)], 5)
            });
            let y = s.spawn(move || {
                enter.wait();
                b.reserve([(AssetKey(3, 0), 30)], 5)
            });
            enter.wait();
            let x = x.join().unwrap();
            let y = y.join().unwrap();
            assert_ne!(x.is_ok(), y.is_ok());
            assert_eq!(pool.bytes(), Ok(85));
            drop((x, y, hold));
            assert_eq!(pool.bytes(), Ok(0));
        });
    }
}
