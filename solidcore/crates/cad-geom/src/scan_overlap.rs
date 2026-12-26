//! Count exactly coincident positions in already placed scans. Never fuse samples.
//!
//! Deviations: no upstream counterpart. No recursion. The caller supplies immutable
//! world positions in one frame and keeps ownership of each row's other attributes.

use cad_values::Vec3;
use std::collections::{BTreeMap, BTreeSet};

/// Bound the number of source pairs at a position to 496.
pub const MAX_SCANS: usize = 32;
/// At most two million references to measured points across all sources.
pub const MAX_SAMPLES: usize = 2_000_000;

/// One source. A missing placement is distinct from a known identity placement.
#[derive(Clone, Copy, Debug)]
pub struct Scan<'a> {
    /// A unique, stable source ID, independent of input order.
    pub source: u64,
    /// Positions in mm in source row order, or `None` if placement is unknown.
    pub placed: Option<&'a [Vec3]>,
}

/// A measured point in its original source. Equal positions keep separate rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample<'a> {
    /// Source ID supplied by the caller.
    pub source: u64,
    /// Zero-based row within that source.
    pub row: usize,
    /// Unchanged coordinates in the common frame.
    pub point: &'a Vec3,
}

/// Why the overlap report cannot be computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Expected between two sources and [`MAX_SCANS`], inclusive.
    SourceCount,
    /// The same source ID appeared twice.
    RepeatedSource(u64),
    /// No positions in the common frame for this source.
    MissingPlacement(u64),
    /// The placed source contained no measurements.
    EmptySource(u64),
    /// A component was infinite or NaN. Carries the source ID and row.
    InvalidPoint(u64, usize),
    /// More than [`MAX_SAMPLES`] input rows.
    TooManySamples,
    /// Insufficient memory for the row references.
    Allocation,
    /// The caller stopped the computation. No partial counts are returned.
    Cancelled,
}

/// Exact positional coincidence only. With no normals, surface agreement is undecided.
#[derive(Debug)]
pub struct Overlap<'a> {
    rows: Vec<Sample<'a>>,
    places: usize,
    pairs: BTreeMap<(u64, u64), usize>,
}

impl<'a> Overlap<'a> {
    /// All original rows, ordered by XYZ, then by source ID and row.
    pub fn samples(&self) -> &[Sample<'a>] {
        &self.rows
    }

    /// The number of distinct positions, including singly measured ones.
    pub fn distinct(&self) -> usize {
        self.places
    }

    /// Extra measurements, including repeated rows within any one source.
    pub fn extra(&self) -> usize {
        self.rows.len() - self.places
    }

    /// Each distinct position and every measurement made there.
    pub fn positions(&self) -> impl Iterator<Item = &[Sample<'a>]> {
        self.rows.chunk_by(|a, b| a.point == b.point)
    }

    /// Common positions per unordered source pair, including zero for disjoint
    /// sources. Keys put the lower source ID first.
    pub fn pairs(&self) -> &BTreeMap<(u64, u64), usize> {
        &self.pairs
    }
}

/// Compare finite coordinates as supplied, with no rounding or distance threshold.
/// Both signed zeros refer to the same coordinate. A coincident site counts once
/// per source pair regardless of how often the scanner measured it.
///
/// For N samples and S sources, sorting costs O(N log N). There are at most
/// N(S-1)/2 pair updates, each a lookup in a map of at most 496 entries.
/// Scratch and result storage are O(N + S²). Cancellation is polled on either
/// side of the in-place sort and during collection and counting.
pub fn exact_overlap<'a>(
    scans: &[Scan<'a>],
    cancelled: &dyn Fn() -> bool,
) -> Result<Overlap<'a>, Refusal> {
    if !(2..=MAX_SCANS).contains(&scans.len()) {
        return Err(Refusal::SourceCount);
    }
    let mut ids = BTreeSet::new();
    let mut total = 0;
    for scan in scans {
        if !ids.insert(scan.source) {
            return Err(Refusal::RepeatedSource(scan.source));
        }
        let points = scan.placed.ok_or(Refusal::MissingPlacement(scan.source))?;
        if points.is_empty() {
            return Err(Refusal::EmptySource(scan.source));
        }
        if points.len() > MAX_SAMPLES - total {
            return Err(Refusal::TooManySamples);
        }
        total += points.len();
    }
    if cancelled() {
        return Err(Refusal::Cancelled);
    }
    let mut rows = Vec::new();
    rows.try_reserve_exact(total)
        .map_err(|_| Refusal::Allocation)?;
    for scan in scans {
        let points = scan.placed.ok_or(Refusal::MissingPlacement(scan.source))?;
        for (row, point) in points.iter().enumerate() {
            if row.is_multiple_of(4096) && cancelled() {
                return Err(Refusal::Cancelled);
            }
            if !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()) {
                return Err(Refusal::InvalidPoint(scan.source, row));
            }
            rows.push(Sample {
                source: scan.source,
                row,
                point,
            });
        }
    }

    // Only the sort key collapses signed zero. The caller's coordinates stay intact.
    let by_coordinate = |a: f64, b: f64| (a + 0.0).total_cmp(&(b + 0.0));
    if cancelled() {
        return Err(Refusal::Cancelled);
    }
    rows.sort_unstable_by(|a, b| {
        by_coordinate(a.point.x, b.point.x)
            .then_with(|| by_coordinate(a.point.y, b.point.y))
            .then_with(|| by_coordinate(a.point.z, b.point.z))
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.row.cmp(&b.row))
    });
    if cancelled() {
        return Err(Refusal::Cancelled);
    }

    let mut pairs = BTreeMap::new();
    for &right in &ids {
        for &left in ids.range(..right) {
            pairs.insert((left, right), 0);
        }
    }
    let mut places = 0_usize;
    let mut seen = Vec::new();
    for at in rows.chunk_by(|a, b| a.point == b.point) {
        if places.is_multiple_of(1024) && cancelled() {
            return Err(Refusal::Cancelled);
        }
        places += 1;
        seen.clear();
        // Rows at one position are sorted by ID. Count a pair when its
        // second source first appears, even if the first occurs many times.
        for sample in at {
            if seen.last() == Some(&sample.source) {
                continue;
            }
            for &left in &seen {
                *pairs.entry((left, sample.source)).or_default() += 1;
            }
            seen.push(sample.source);
        }
    }
    if cancelled() {
        return Err(Refusal::Cancelled);
    }
    Ok(Overlap {
        rows,
        places,
        pairs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(offset: i32) -> Vec<Vec3> {
        (0..5)
            .flat_map(|x| (0..5).map(move |y| Vec3::new(f64::from(offset + x), f64::from(y), 0.0)))
            .collect()
    }

    fn scan(source: u64, points: &[Vec3]) -> Scan<'_> {
        Scan {
            source,
            placed: Some(points),
        }
    }

    #[test]
    fn three_translated_grids_keep_every_row() {
        let (a, b, c) = (grid(0), grid(2), grid(4));
        let scans = [scan(10, &a), scan(30, &b), scan(60, &c)];
        let r = exact_overlap(&scans, &|| false).unwrap();
        assert_eq!((r.samples().len(), r.distinct(), r.extra()), (75, 45, 30));
        assert_eq!(
            r.pairs(),
            &BTreeMap::from([((10, 30), 15), ((10, 60), 5), ((30, 60), 15)])
        );
        assert_eq!(r.positions().filter(|group| group.len() == 3).count(), 5);
        let mut origins = BTreeSet::new();
        for sample in r.samples() {
            assert!(origins.insert((sample.source, sample.row)));
            let original = scans.iter().find(|s| s.source == sample.source).unwrap();
            assert!(std::ptr::eq(
                sample.point,
                &original.placed.unwrap()[sample.row]
            ));
        }
        let reversed = exact_overlap(&[scans[2], scans[1], scans[0]], &|| false).unwrap();
        assert_eq!(r.samples(), reversed.samples());
        let outer = exact_overlap(&[scans[2], scans[0]], &|| false).unwrap();
        assert_eq!(outer.pairs(), &BTreeMap::from([((10, 60), 5)]));
        assert_eq!((outer.distinct(), outer.extra()), (45, 5));
    }

    #[test]
    fn repeats_do_not_multiply_overlap_or_bridge_a_gap() {
        let a = [Vec3::ZERO, Vec3::ZERO, Vec3::new(-0.0, 1.0, 0.0)];
        let b = [Vec3::new(-0.0, 0.0, 0.0), Vec3::ZERO, Vec3::Y];
        let c = [Vec3::new(0.0, 0.0, f64::EPSILON)];
        let r = exact_overlap(&[scan(1, &a), scan(2, &b), scan(3, &c)], &|| false).unwrap();
        assert_eq!((r.distinct(), r.extra()), (3, 4));
        assert_eq!(
            r.pairs(),
            &BTreeMap::from([((1, 2), 2), ((1, 3), 0), ((2, 3), 0)])
        );
        assert_eq!(
            r.positions().map(<[Sample<'_>]>::len).collect::<Vec<_>>(),
            [4, 1, 2]
        );
    }

    #[test]
    fn incomplete_or_ambiguous_sources_are_refused() {
        let points = [Vec3::ZERO];
        let a = scan(7, &points);
        let check = |other| exact_overlap(&[a, other], &|| false).unwrap_err();
        assert_eq!(check(a), Refusal::RepeatedSource(7));
        assert_eq!(
            check(Scan {
                source: 8,
                placed: None
            }),
            Refusal::MissingPlacement(8)
        );
        assert_eq!(check(scan(8, &[])), Refusal::EmptySource(8));
        let invalid = [Vec3::ZERO, Vec3::new(0.0, f64::NAN, 0.0)];
        assert_eq!(check(scan(8, &invalid)), Refusal::InvalidPoint(8, 1));
        assert_eq!(
            exact_overlap(&[a], &|| false).unwrap_err(),
            Refusal::SourceCount
        );
        assert_eq!(
            exact_overlap(&[a; MAX_SCANS + 1], &|| false).unwrap_err(),
            Refusal::SourceCount
        );
    }

    #[test]
    fn excess_rows_are_refused_before_allocating_the_report() {
        let points = vec![Vec3::ZERO; MAX_SAMPLES / MAX_SCANS + 1];
        let scans: Vec<_> = (0..MAX_SCANS).map(|id| scan(id as u64, &points)).collect();
        assert_eq!(
            exact_overlap(&scans, &|| false).unwrap_err(),
            Refusal::TooManySamples
        );
    }

    #[test]
    fn cancellation_during_counting_gives_no_partial_report() {
        let points = [Vec3::ZERO];
        let scans = [scan(0, &points), scan(1, &points)];
        let calls = std::cell::Cell::new(0);
        let stop = || {
            calls.set(calls.get() + 1);
            calls.get() >= 6
        };
        assert_eq!(
            exact_overlap(&scans, &stop).unwrap_err(),
            Refusal::Cancelled
        );
    }
}
