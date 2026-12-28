//! Not upstream: the stations a blend's definition was solved at, kept by content.
//!
//! [`super::definition::StationMemo`] keeps a kernel's last few stations under the definition's
//! identity, which a copy that moves or is made again renews. A boolean that is tried in more than
//! one way works on such a copy each time and comes to the same stations of the same blend, and
//! every one of them was solved again. This memo keeps them under what a solve reads: the
//! definition's supports, sides, offsets, law, rule, leader and seeds, the parameter, the orders
//! and the side asked for, and the kernel's settings ([`key`]). What it answers is, bit for bit,
//! what the solve gave ([`Feet`]), so it changes no result, only speed.
//!
//! It is bounded ([`HALF_BYTES`]) and drops the stations asked for longest ago. Off when
//! [`Kernel::memoize_curve_caches`] is false, and shared across kernels
//! ([`crate::kernel::SharedMemos`]).

use std::collections::HashMap;
use std::sync::PoisonError;

use super::series::{Ser, VSer};
use super::station::GnStation;
use crate::curve::curve::p5::CurveMemoKey;
use crate::geom::content::{Content, ContentId, Digest};
use crate::kernel::Kernel;
use crate::surface::procedural_blend::BlendDefinition;

/// The most the stations of one half take, in bytes (half of it in a browser, whose memory is
/// smaller). The memo holds two halves: when the one being filled is full it becomes the older one,
/// and the older one's stations go, but for those asked for since, which were carried over.
const HALF_BYTES: usize = if cfg!(target_family = "wasm") {
    32 << 20
} else {
    64 << 20
};

/// What a kept station takes besides its coefficients: its share of the map.
const ENTRY_BYTES: usize = 48;

/// What an evaluation reads of a [`GnStation`]: the feet's series and the centre's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Feet {
    /// The feet on faces 1 and 2 ([`GnStation::f`]).
    pub(super) f: [VSer<f64>; 2],
    /// The ball's centre ([`GnStation::v`]).
    pub(super) v: VSer<f64>,
}

impl Feet {
    /// Those of a solved station.
    pub(super) fn of(station: &GnStation) -> Self {
        Self {
            f: station.f,
            v: station.v,
        }
    }

    fn series(&self) -> impl Iterator<Item = &Ser<f64>> {
        self.f.iter().chain([&self.v]).flat_map(|v| &v.a)
    }

    fn series_mut(&mut self) -> impl Iterator<Item = &mut Ser<f64>> {
        self.f
            .iter_mut()
            .chain([&mut self.v])
            .flat_map(|v| &mut v.a)
    }
}

/// Where a station's coefficients start in its half's, and whether its partials differ on its two
/// sides, as the definition found.
#[derive(Clone, Copy, Debug)]
struct Kept {
    from: u32,
    sided: bool,
}

/// One half of the memo: the coefficients of its stations one after another, each station's those a
/// solve to its orders fills.
#[derive(Default)]
struct Half {
    at: HashMap<ContentId, Kept>,
    coefficients: Vec<f64>,
}

impl Half {
    fn bytes(&self) -> usize {
        self.at.len() * ENTRY_BYTES + size_of_val(&*self.coefficients)
    }

    fn get(&self, key: ContentId, (ts, te): (usize, usize)) -> Option<(Feet, bool)> {
        let kept = self.at.get(&key)?;
        let from = usize::try_from(kept.from).ok()?;
        let mut coefficients = self.coefficients.get(from..)?.iter();
        let none = VSer {
            a: [Ser::constant(0.0_f64); 3],
        };
        let mut feet = Feet {
            f: [none; 2],
            v: none,
        };
        for series in feet.series_mut() {
            for row in series.c.iter_mut().take(ts + 1) {
                for c in row.iter_mut().take(te + 1) {
                    *c = *coefficients.next()?;
                }
            }
        }
        Some((feet, kept.sided))
    }

    /// Keeps `feet`, solved to the orders `(ts, te)`. Not where a coefficient past them is set: it
    /// would be lost.
    fn keep(&mut self, key: ContentId, feet: &Feet, (ts, te): (usize, usize), sided: bool) {
        let past = feet.series().any(|series| {
            series.c.iter().enumerate().any(|(i, row)| {
                let from = if i <= ts { te + 1 } else { 0 };
                row.iter().skip(from).any(|c| c.to_bits() != 0)
            })
        });
        let Ok(from) = u32::try_from(self.coefficients.len()) else {
            return;
        };
        if past || self.at.contains_key(&key) {
            return;
        }
        for series in feet.series() {
            for row in series.c.iter().take(ts + 1) {
                self.coefficients.extend(row.iter().take(te + 1));
            }
        }
        self.at.insert(key, Kept { from, sided });
    }
}

/// The stations kept ([module](self)).
#[derive(Default)]
struct StationContentMemo {
    newer: Half,
    older: Half,
}

impl StationContentMemo {
    fn get(&mut self, key: ContentId, orders: (usize, usize), half: usize) -> Option<(Feet, bool)> {
        let mut found = self.newer.get(key, orders);
        if found.is_none() {
            found = self.older.get(key, orders);
            if let Some((feet, sided)) = &found {
                self.keep(key, feet, orders, *sided, half);
            }
        }
        found
    }

    fn keep(
        &mut self,
        key: ContentId,
        feet: &Feet,
        orders: (usize, usize),
        sided: bool,
        half: usize,
    ) {
        if self.newer.bytes() >= half {
            self.older = std::mem::take(&mut self.newer);
        }
        self.newer.keep(key, feet, orders, sided);
    }
}

/// Everything a solve of `def`'s station at `s` to the orders `(ts, te)` on the side `before` reads.
/// None where the memo is off or a support has no digest.
pub(crate) fn key(
    k: &Kernel,
    def: &BlendDefinition,
    s: f64,
    (ts, te): (usize, usize),
    before: bool,
) -> Option<ContentId> {
    let kernel = CurveMemoKey::of_kernel(k)?;
    let definition = def.station_content()?;
    let mut d = Digest::new();
    d.tag(0x5354_4154);
    kernel.write_debug(k, &mut d);
    // (a support that is a blend itself is read by its net within this distance)
    d.f64(k.blend_net_tolerance.get());
    d.u128(definition);
    d.f64(s);
    d.usize(ts);
    d.usize(te);
    d.bool(before);
    Some(d.finish())
}

/// `f` on the memo `k` holds, made empty where it holds none yet: the kernel's own layer cannot name
/// it.
fn with_memo<R>(k: &Kernel, f: impl FnOnce(&mut StationContentMemo) -> R) -> R {
    let mut slot = k
        .caches
        .station_memo
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut fresh = StationContentMemo::default();
    let memo = slot
        .get_or_insert_with(|| Box::new(StationContentMemo::default()))
        .downcast_mut::<StationContentMemo>()
        .unwrap_or(&mut fresh);
    f(memo)
}

/// What was kept under `key` of a station solved to `orders`, and whether its partials differ on its
/// two sides.
pub(super) fn lookup(k: &Kernel, key: ContentId, orders: (usize, usize)) -> Option<(Feet, bool)> {
    with_memo(k, |memo| memo.get(key, orders, HALF_BYTES))
}

/// Keeps `feet`, solved to `orders`, under `key`.
pub(super) fn insert(k: &Kernel, key: ContentId, feet: &Feet, orders: (usize, usize), sided: bool) {
    with_memo(k, |memo| memo.keep(key, feet, orders, sided, HALF_BYTES));
}

impl BlendDefinition {
    /// The digest of what a station's solve reads of this definition, worked out once for each
    /// identity ([`crate::surface::procedural_blend::DefinitionIdentity`]). None where a support
    /// has none.
    fn station_content(&self) -> Option<ContentId> {
        let Self {
            supports,
            sides,
            offsets,
            law,
            order,
            // (the section's, taken from a solved station)
            thumbweight: _,
            leader,
            seeds,
            // (how near the net is, and which way its parameters run)
            bound: _,
            chamfer,
            map_a: _,
            map_b: _,
            swapped: _,
            identity,
            uncertified: _,
            proved_with_room: _,
            shared,
        } = self;
        identity.station_content(|| {
            let mut d = Digest::new();
            for support in supports {
                support.eval_content(&mut d)?;
            }
            d.f64s(sides);
            d.f64s(offsets);
            d.bool(law.is_some());
            if let Some(law) = law {
                law.content(&mut d)?;
            }
            d.u64(u64::from(*order));
            leader.content(&mut d)?;
            for seed in seeds {
                seed.content(&mut d)?;
            }
            d.bool(chamfer.is_some());
            if let Some(chamfer) = chamfer {
                chamfer.content(&mut d);
            }
            d.bool(shared.is_some());
            if let Some(shared) = shared {
                shared.content(&mut d);
            }
            Some(d.finish())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDERS: (usize, usize) = (2, 1);

    fn feet(seed: f64) -> Feet {
        let mut ser = Ser::constant(seed);
        ser.set(1, 0, -0.0);
        ser.set(2, 1, seed / 3.0);
        let vector = VSer {
            a: [ser, Ser::constant(0.0), ser],
        };
        Feet {
            f: [vector; 2],
            v: vector,
        }
    }

    /// Bit for bit, a negative zero too ([`f64`]'s debug text tells it from zero).
    #[test]
    fn a_kept_station_comes_back_as_it_was() {
        let was = feet(0.1);
        let mut half = Half::default();
        half.keep(7, &feet(0.2), ORDERS, false);
        half.keep(8, &was, ORDERS, true);
        let (now, sided) = half.get(8, ORDERS).unwrap();
        assert!(sided);
        assert_eq!(format!("{now:?}"), format!("{was:?}"));
        assert_eq!(now.v.a[0].at(1, 0).to_bits(), (-0.0_f64).to_bits());
    }

    /// A station with a coefficient past the orders it is said to be solved to is not kept.
    #[test]
    fn a_station_solved_further_than_said_is_not_kept() {
        let mut half = Half::default();
        half.keep(7, &feet(0.1), (1, 1), false);
        half.keep(8, &feet(0.1), (2, 0), false);
        assert!(half.at.is_empty() && half.coefficients.is_empty());
    }

    /// The memo never holds more than its two halves and a station, and drops what was asked for
    /// longest ago.
    #[test]
    fn the_station_asked_for_longest_ago_goes_first() {
        let mut one = Half::default();
        one.keep(0, &feet(1.0), ORDERS, false);
        let half = 4 * one.bytes();
        let mut memo = StationContentMemo::default();
        for key in 0..100_u32 {
            memo.keep(key.into(), &feet(1.0 + f64::from(key)), ORDERS, false, half);
            assert!(memo.get(0, ORDERS, half).is_some(), "asked for, at {key}");
            assert!(memo.newer.bytes() <= half && memo.older.bytes() <= half);
        }
        assert!(memo.get(99, ORDERS, half).is_some());
        assert!(memo.get(50, ORDERS, half).is_none());
    }
}
