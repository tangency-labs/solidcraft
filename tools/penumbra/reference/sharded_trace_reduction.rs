//! CPU reference: reduce conservative per-shard hit candidates for one ray.
//! Each Ready shard must supply every local candidate whose lower distance
//! bound can reach its own nearest upper bound, or a certified empty vector.
//! An unfinished shard is never a miss. Use the same ray interval in all shards.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Primitive(pub u64, pub u64); // stable occurrence, primitive ordinal

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub id: Primitive,
    pub lo: f64,
    pub hi: f64,
}

pub enum Shard<'a> {
    Pending(usize),
    Ready(usize, &'a [Hit]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Miss,
    Nearest(Primitive),
    // Exact distance tie: report every member by stable ID. A caller must
    // classify the boundary event, not choose whichever record packed first.
    Coincident(Vec<Primitive>),
    // Overlapping bounds: refined predicates needed before choosing an event.
    Recheck(Vec<Primitive>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidInput,
    UnknownShard,
    DuplicateShard,
    UnreadyShard(usize),
    InvalidHit(Primitive),
    DuplicatePrimitive(Primitive),
}

pub fn reduce<'a>(
    expected: usize,
    ray_min: f64,
    ray_max: f64,
    shards: impl IntoIterator<Item = Shard<'a>>,
) -> Result<Outcome, Error> {
    if expected == 0
        || !ray_min.is_finite()
        || ray_min < 0.0
        || !ray_max.is_finite()
        || ray_max < ray_min
    {
        return Err(Error::InvalidInput);
    }
    let mut reports = BTreeMap::new();
    for report in shards {
        let (index, hits) = match report {
            Shard::Pending(i) => (i, None),
            Shard::Ready(i, hits) => (i, Some(hits)),
        };
        if index >= expected {
            return Err(Error::UnknownShard);
        }
        if reports.insert(index, hits).is_some() {
            return Err(Error::DuplicateShard);
        }
    }
    let mut hits = Vec::new();
    let mut ids = BTreeSet::new();
    let mut first_upper = f64::INFINITY;
    for i in 0..expected {
        for &hit in reports
            .get(&i)
            .copied()
            .flatten()
            .ok_or(Error::UnreadyShard(i))?
        {
            if !hit.lo.is_finite()
                || !hit.hi.is_finite()
                || hit.lo < ray_min
                || hit.hi > ray_max
                || hit.lo > hit.hi
            {
                return Err(Error::InvalidHit(hit.id));
            }
            if !ids.insert(hit.id) {
                return Err(Error::DuplicatePrimitive(hit.id));
            }
            first_upper = first_upper.min(hit.hi);
            hits.push(hit);
        }
    }
    hits.retain(|hit| hit.lo <= first_upper);
    match hits.as_slice() {
        [] => Ok(Outcome::Miss),
        [hit] => Ok(Outcome::Nearest(hit.id)),
        contenders => {
            let exact = contenders
                .iter()
                .all(|h| h.lo == first_upper && h.hi == first_upper);
            let mut ids: Vec<_> = contenders.iter().map(|h| h.id).collect();
            ids.sort_unstable();
            Ok(if exact {
                Outcome::Coincident(ids)
            } else {
                Outcome::Recheck(ids)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hit(ordinal: u64, lo: f64, hi: f64) -> Hit {
        Hit {
            id: Primitive(7, ordinal),
            lo,
            hi,
        }
    }

    #[test]
    fn compares_all_shards_not_the_first_nonempty_shard() {
        let a = [hit(1, 4., 5.)];
        let b = [hit(2, 1., 2.)];
        let want = Ok(Outcome::Nearest(Primitive(7, 2)));
        assert_eq!(
            reduce(
                3,
                0.,
                10.,
                [
                    Shard::Ready(0, &a),
                    Shard::Ready(1, &b),
                    Shard::Ready(2, &[])
                ]
            ),
            want
        );
        assert_eq!(
            reduce(
                3,
                0.,
                10.,
                [
                    Shard::Ready(2, &[]),
                    Shard::Ready(1, &b),
                    Shard::Ready(0, &a)
                ]
            ),
            want
        );
    }

    #[test]
    fn exact_tie_keeps_every_member_and_uses_stable_identity_only_for_order() {
        let a = [hit(91, 2., 2.), hit(7, 2., 2.)];
        let b = [hit(4, 2., 2.), hit(1, 2.01, 2.01)];
        let want = Ok(Outcome::Coincident(
            [4, 7, 91].map(|i| Primitive(7, i)).to_vec(),
        ));
        assert_eq!(
            reduce(2, 0., 10., [Shard::Ready(0, &a), Shard::Ready(1, &b)]),
            want
        );
        assert_eq!(
            reduce(2, 0., 10., [Shard::Ready(0, &b), Shard::Ready(1, &a)]),
            want
        );
    }

    #[test]
    fn touching_uncertain_intervals_are_rechecked_not_epsilon_sorted() {
        let a = [hit(40, 1., 2.)];
        let b = [hit(1, 2., 3.), hit(10, 2.00001, 3.)];
        assert_eq!(
            reduce(2, 0., 10., [Shard::Ready(1, &b), Shard::Ready(0, &a)]),
            Ok(Outcome::Recheck(vec![Primitive(7, 1), Primitive(7, 40)]))
        );
    }

    #[test]
    fn no_unready_or_missing_shard_is_treated_as_empty() {
        let a = [hit(1, 0., 0.)];
        assert_eq!(
            reduce(2, 0., 10., [Shard::Ready(0, &a), Shard::Pending(1)]),
            Err(Error::UnreadyShard(1))
        );
        assert_eq!(
            reduce(2, 0., 10., [Shard::Ready(0, &[])]),
            Err(Error::UnreadyShard(1))
        );
        assert_eq!(
            reduce(2, 0., 10., [Shard::Ready(0, &[]), Shard::Ready(1, &[])]),
            Ok(Outcome::Miss)
        );
    }

    #[test]
    fn rejects_duplicates_and_invalid_bounds() {
        let a = [hit(1, 0., 1.)];
        assert_eq!(
            reduce(2, 0., 10., [Shard::Ready(0, &a), Shard::Ready(0, &[])]),
            Err(Error::DuplicateShard)
        );
        assert_eq!(
            reduce(2, 0., 10., [Shard::Ready(0, &a), Shard::Ready(2, &[])]),
            Err(Error::UnknownShard)
        );
        assert_eq!(
            reduce(2, 0., 10., [Shard::Ready(0, &a), Shard::Ready(1, &a)]),
            Err(Error::DuplicatePrimitive(Primitive(7, 1)))
        );
        for (lo, hi) in [
            (1., 0.),
            (-1., 0.),
            (0., 11.),
            (0., f64::INFINITY),
            (f64::NAN, 1.),
        ] {
            assert_eq!(
                reduce(1, 0., 10., [Shard::Ready(0, &[hit(1, lo, hi)])]),
                Err(Error::InvalidHit(Primitive(7, 1)))
            );
        }
    }
}
