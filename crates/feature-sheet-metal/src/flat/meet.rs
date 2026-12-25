//! How the pieces of a sheet's flat meet a flange laid out in a hole (an internal flange, or
//! tongue): the middle of a bend's zone, whether two bends' lines cross, how far a piece hanging
//! from a bend runs into another across that bend, and which way the straight edges two pieces
//! share run. An application refuses a tongue whose flat does not lie clear in its hole from
//! these; the pieces' common part comes from its planar booleans.
//!
//! Not upstream (SolidCraft's tongue check, `crates/doc`'s `refuse_overlaps` and `meeting`, moved
//! into the kernel so the layers above compute no geometry, docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion. [`shared_edge_ways`] reads each pair
//! of its regions' lines once; [`overlap_across`] reads each segment of its regions' outer loops
//! once, halving a curve's span until its reach is known to [`REACH`]
//! ([`Region2::extent_along`], at most the kernel's piece limit).

use super::layout::loop_box;
use super::prune;
use super::{Joint, JointKind, Lap, Sheet, Zone};
use cad_geom::loop_lines;
use cad_values::Vec2;
use cad_values::{Region2, Seg2};
use solidcraft_math::prelude::*;

/// How far (mm) a point may lie off a line and still lie on it, and how long a stretch two
/// edges share must be to count: the planar booleans' rounding of the edges they cut.
const ON_LINE: f64 = 1e-7;

/// How closely (mm) [`overlap_across`] measures how far a curved edge reaches across a bend: well
/// inside [`ON_LINE`], the planar booleans' rounding.
const REACH: f64 = 1e-9;

/// The sine of the angle below which two bends' lines are parallel ([`zones_cross`]).
const PARALLEL: f64 = 1e-6;

/// How far (the sine or the cosine of the angle) an edge may turn from a bend's line and still
/// run along it or across it ([`shared_edge_ways`]).
const SQUARE: f64 = 0.1;

/// The middle of a bend's zone in the flat: the mean of its edges' ends.
#[must_use]
pub fn zone_middle(zone: &Zone) -> Vec2 {
    let ([n0, n1], [f0, f1]) = (zone.near, zone.far);
    (n0 + n1 + f0 + f1) * 0.25
}

/// The way along a bend's zone: along its near edge, from the end at the anchors' origin to the
/// other. `None` for an edge of no length.
fn way(zone: &Zone) -> Option<Vec2> {
    let [n0, n1] = zone.near;
    (n1 - n0).normalized()
}

/// Whether the lines of two bends in the flat cross: both have a length, and they are not
/// parallel (the sine of the angle between them above [`PARALLEL`]).
#[must_use]
pub fn zones_cross(a: &Zone, b: &Zone) -> bool {
    match (way(a), way(b)) {
        (Some(d), Some(e)) => d.cross(e).abs() > PARALLEL,
        _ => false,
    }
}

/// How piece `a` of a flat, hanging from the bend whose zone is `zone`, runs into another piece
/// where they overlap (`common`, their common part): measured across the bend, away from it on
/// `a`'s side (the side its box's middle lies on), how far `a`'s far end lies past where `common`
/// begins (its overrun), and how far `common` reaches (their overlap). Each is 0 at least, and
/// read off the regions' own edges, curves included, not a curve's control points. `None` for a
/// zone of no length, or a region whose reach is not measured ([`Region2::extent_along`]).
#[must_use]
pub fn overlap_across(a: &Region2, common: &[Region2], zone: &Zone) -> Option<(f64, f64)> {
    let e = way(zone)?;
    let m = zone_middle(zone);
    let reach = loop_box(&a.outer);
    let centre = (reach.min + reach.max) * 0.5;
    let side = if (centre - m).dot(e.perp()) < 0.0 { -1.0 } else { 1.0 };
    let n = e.perp() * side;
    // Along `n`: where `a` ends, and where `common` begins and ends (holes lie inside an outline).
    let (_, far) = solidcraft_kernel::affine::region_extent_along(a, n, REACH)?;
    let (lo, hi) = common.iter().try_fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), r| {
        let (l, h) = solidcraft_kernel::affine::region_extent_along(r, n, REACH)?;
        Some((lo.min(l), hi.max(h)))
    })?;
    Some(((far - lo).max(0.0), (hi - lo).max(0.0)))
}

/// How long the straight edges that pieces `a` and `b` of a flat share run along the bend whose
/// zone is `zone` (a piece's tip on another's edge), and across it (a piece's sides along
/// another's): `(along, across)`, each within [`SQUARE`] of the bend's line or of square to it.
/// Two edges share what of them lies on one line, within [`ON_LINE`]. `None` for a zone of no
/// length.
#[must_use]
pub fn shared_edge_ways(a: &Region2, b: &Region2, zone: &Zone) -> Option<(f64, f64)> {
    let e = way(zone)?;
    let (mine, others) = (lines(a), lines(b));
    // A pair counts only where their lines lie within `ON_LINE` of each other, so a pair whose
    // boxes lie further apart than that (the sweep grows them by more) is passed over: `prune`
    // only pre-filters, and keeps the full loop's order. Past a few pairs, or with a coordinate
    // it cannot bound, the full loop runs.
    let pairs = if mine.len().saturating_mul(others.len()) <= 4 {
        None
    } else {
        let boxes = |l: &[(Vec2, Vec2)]| l.iter().map(|&(a, b)| prune::seg_box(&Seg2::Line { a, b })).collect::<Vec<_>>();
        prune::candidates(&boxes(&mine), &boxes(&others), 2.0 * ON_LINE)
    };
    Some(shared_edge_ways_of(&mine, &others, e, &pairs.unwrap_or_else(|| prune::all_pairs(mine.len(), others.len()))))
}

/// The straight edges of `r`'s loops, as their ends.
fn lines(r: &Region2) -> Vec<(Vec2, Vec2)> {
    r.loops()
        .flat_map(|l| &l.segs)
        .filter_map(|s| match *s {
            Seg2::Line { a, b } => Some((a, b)),
            _ => None,
        })
        .collect()
}

/// [`shared_edge_ways`] over the pairs of edges given (an index into `mine`, one into `others`),
/// in the order they are read, along a bend whose way is `e`.
fn shared_edge_ways_of(mine: &[(Vec2, Vec2)], others: &[(Vec2, Vec2)], e: Vec2, pairs: &[(usize, usize)]) -> (f64, f64) {
    let (mut along, mut across) = (0.0, 0.0);
    for &(ia, ib) in pairs {
        let (Some(&(p, q)), Some(&(u, v))) = (mine.get(ia), others.get(ib)) else {
            continue;
        };
        let Some(d) = (q - p).normalized() else {
            continue;
        };
        let len = p.dist(q);
        #[cfg(test)]
        prune::count::pair();
        if d.cross(u - p).abs() > ON_LINE || d.cross(v - p).abs() > ON_LINE {
            continue;
        }
        let (s, t) = ((u - p).dot(d), (v - p).dot(d));
        let common = s.max(t).min(len) - s.min(t).max(0.0);
        if common > ON_LINE {
            if d.cross(e).abs() < SQUARE {
                along += common;
            } else if d.dot(e).abs() < SQUARE {
                across += common;
            }
        }
    }
    (along, across)
}

/// The stretches of the straight edges of piece `a` of a flat that piece `b` shares across the
/// bend whose zone is `zone` (a piece's sides along another's), each as its two ends. Across and
/// on one line as [`shared_edge_ways`] reads them. Empty for a zone of no length.
#[must_use]
pub fn shared_sides(a: &Region2, b: &Region2, zone: &Zone) -> Vec<[Vec2; 2]> {
    let Some(e) = way(zone) else { return Vec::new() };
    let others = lines(b);
    loop_lines::shared_sides(&lines(a), &others, e, ON_LINE, SQUARE)
}

/// `stretches` with those that lie on one line and overlap or meet end to end made one.
#[must_use]
pub fn join_stretches(stretches: Vec<[Vec2; 2]>) -> Vec<[Vec2; 2]> {
    loop_lines::join_stretches(stretches, ON_LINE)
}

/// Parts of a flange side still to cut, in order from `a` to `b`. An earlier slit (for
/// instance a tear extending past the bend tangent) can cover all or part of the side.
#[must_use]
pub fn uncut_stretches([a, b]: [Vec2; 2], slits: &[[Vec2; 2]]) -> Vec<[Vec2; 2]> {
    let side = Seg2::Line { a, b };
    if !side.length().is_finite() || a == b {
        return Vec::new();
    }
    // Measure across the side's normal so shared_sides clips each collinear slit to
    // the finite side and returns both ends in the side's direction.
    let others: Vec<_> = slits.iter().filter_map(|&[p, q]| (p.is_finite() && q.is_finite()).then_some((p, q))).collect();
    let mut covered = loop_lines::shared_sides(&[(a, b)], &others, side.start_tangent().perp(), ON_LINE, SQUARE);
    if covered.is_empty() {
        return vec![[a, b]];
    }
    // Keep the clipped ends themselves. Seg2Geom::uncovered_by splits curves with a
    // minimum parameter step, which can lengthen a short gap on a long straight side.
    covered.sort_by(|[p, _], [q, _]| a.dist(*p).total_cmp(&a.dist(*q)));
    let mut left = Vec::new();
    let mut at = a;
    for [from, to] in covered {
        let along = a.dist(at);
        if a.dist(from) > along && at.dist(from) > ON_LINE {
            left.push([at, from]);
        }
        if a.dist(to) > along {
            at = to;
        }
    }
    if at.dist(b) > ON_LINE {
        left.push([at, b]);
    }
    left
}

/// Widest mitre gap (mm) that a rip joint closing two straight-sided flanges can take without
/// cutting either flange back past its existing outline before the corner closed.
///
/// Returns `(limit, slope, panel, edge_start)` for the tightest flange of `joint`, or `None`
/// when `joint` is not a mitre rip, a panel's outline has non-line segments, or a flange already
/// ends nearer the mitre line than a zero-gap mitre cuts it.
#[must_use]
pub fn rip_gap_limit(before: &Sheet, joint: &Joint, t: f64) -> Option<(f64, f64, usize, Vec2)> {
    let JointKind::Rip(rip) = &joint.kind else { return None };
    if !matches!(rip.lap, Lap::Miter { .. }) {
        return None;
    }
    let turn = *rip.turns.first()?;
    let (none, one) = (Lap::Miter { gap: 0.0 }.cuts(turn, t), Lap::Miter { gap: 1.0 }.cuts(turn, t));
    let mut best: Option<(f64, f64, usize, Vec2)> = None;
    for (panel, edge, base, slope) in [(joint.a.panel, &rip.edges.0, none.0, one.0 - none.0), (joint.b.panel, &rip.edges.1, none.1, one.1 - none.1)] {
        // A flange cut back at no angle to its line (the lap cuts nothing) bounds nothing.
        if !(slope > 1e-9) {
            continue;
        }
        let (start, end) = (*edge.first()?, *edge.last()?);
        let way = (end - start).normalized()?;
        let region = &before.panels.get(panel)?.region;
        let toward = if (region.outer.centroid() - start).dot(way.perp()) < 0.0 { -way.perp() } else { way.perp() };
        let mut reach = f64::INFINITY;
        for seg in &region.outer.segs {
            let Seg2::Line { a, .. } = seg else { return None };
            reach = reach.min((*a - start).dot(toward));
        }
        let limit = (reach - base) / slope;
        if !(limit > 0.0 && limit.is_finite()) {
            return None;
        }
        if best.is_none_or(|(l, ..)| limit < l) {
            best = Some((limit, slope, panel, start));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flat::prune::{self, sample};
    use cad_values::Loop2;

    #[test]
    fn uncut_stretches_follow_the_side_through_overlapping_slits() {
        let cut = |a, b| [Vec2::new(4.0, a), Vec2::new(4.0, b)];
        let side = cut(0.0, 10.0);
        assert!(uncut_stretches(side, &[cut(11.0, -1.0)]).is_empty());
        assert!(uncut_stretches(side, &[cut(0.0, 4.0), cut(10.0, 4.0)]).is_empty());
        assert_eq!(uncut_stretches(side, &[cut(3.0, -1.0)]), [cut(3.0, 10.0)]);
        assert_eq!(uncut_stretches(side, &[cut(7.0, 11.0)]), [cut(0.0, 7.0)]);
        assert_eq!(uncut_stretches(side, &[cut(8.0, 2.0)]), [cut(0.0, 2.0), cut(8.0, 10.0)]);
        let slits = [cut(4.0, 2.0), cut(7.0, 9.0), cut(3.0, 5.0), cut(8.0, 7.0)];
        assert_eq!(uncut_stretches(cut(10.0, 0.0), &slits), [cut(10.0, 9.0), cut(7.0, 5.0), cut(2.0, 0.0)]);
    }

    #[test]
    fn uncut_stretches_ignore_crossings_contacts_and_separate_lines() {
        let p = Vec2::new;
        let side = [p(0.0, 0.0), p(8.0, 0.0)];
        let slits = [
            [p(3.0, -1.0), p(3.0, 1.0)],
            [p(8.0, 0.0), p(10.0, 0.0)],
            [p(-4.0, 0.0), p(-2.0, 0.0)],
            [p(2.0, 2.0 * ON_LINE), p(6.0, 2.0 * ON_LINE)],
            [p(4.0, 0.0), p(4.0, 0.0)],
            [p(f64::NAN, 0.0), p(5.0, 0.0)],
        ];
        assert_eq!(uncut_stretches(side, &slits), [side]);
        assert!(uncut_stretches([p(1.0, 0.0), p(1.0, 0.0)], &[]).is_empty());
    }

    #[test]
    fn uncut_stretches_clip_a_reversed_slit_on_a_sloping_side() {
        let p = Vec2::new;
        // Two 3-4-5 triangles along the side, the second covered by a longer slit.
        let left = uncut_stretches([p(1.0, 2.0), p(7.0, 10.0)], &[[p(10.0, 14.0), p(4.0, 6.0)]]);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0][0], p(1.0, 2.0));
        assert!(left[0][1].dist(p(4.0, 6.0)) < ON_LINE);
    }

    #[test]
    fn uncut_stretches_keep_short_gaps_on_long_sides() {
        // A gap five times ON_LINE on a 1 m side is below the curve splitter's 1e-9 parameter step.
        let tip = Vec2::new(5e-7, 0.0);
        let end = Vec2::new(1000.0, 0.0);
        assert_eq!(uncut_stretches([Vec2::ZERO, end], &[[end, tip]]), [[Vec2::ZERO, tip]]);
    }

    /// [`shared_edge_ways`] as it was written before the sweep, kept as it stood.
    fn shared_edge_ways_old(a: &Region2, b: &Region2, zone: &Zone) -> Option<(f64, f64)> {
        let e = way(zone)?;
        let lines = |r: &Region2| -> Vec<(Vec2, Vec2)> {
            r.loops()
                .flat_map(|l| &l.segs)
                .filter_map(|s| match *s {
                    Seg2::Line { a, b } => Some((a, b)),
                    _ => None,
                })
                .collect()
        };
        let others = lines(b);
        let (mut along, mut across) = (0.0, 0.0);
        for (p, q) in lines(a) {
            let Some(d) = (q - p).normalized() else {
                continue;
            };
            let len = p.dist(q);
            for &(u, v) in &others {
                prune::count::pair();
                if d.cross(u - p).abs() > ON_LINE || d.cross(v - p).abs() > ON_LINE {
                    continue;
                }
                let (s, t) = ((u - p).dot(d), (v - p).dot(d));
                let common = s.max(t).min(len) - s.min(t).max(0.0);
                if common > ON_LINE {
                    if d.cross(e).abs() < SQUARE {
                        along += common;
                    } else if d.dot(e).abs() < SQUARE {
                        across += common;
                    }
                }
            }
        }
        Some((along, across))
    }

    fn region(segs: Vec<Seg2>) -> Region2 {
        Region2 { outer: Loop2 { segs }, holes: Vec::new() }
    }

    fn zone(n0: Vec2, n1: Vec2) -> Zone {
        Zone { joint: 0, region: Region2::default(), near: [n0, n1], far: [n0, n1], panels: [0, 1], cuts: Vec::new() }
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
        Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }
    }

    fn filler(n: usize, at: f64) -> Vec<Seg2> {
        (0..n).map(|i| line((at + i as f64, at), (at + i as f64 + 0.5, at + 0.25))).collect()
    }

    /// The old loops and the new give the same to the bit; returns `(old pairs, new pairs)`.
    fn same(a: &Region2, b: &Region2, z: &Zone) -> (u64, u64) {
        let bits = |r: Option<(f64, f64)>| r.map(|(x, y)| (x.to_bits(), y.to_bits()));
        prune::count::reset();
        let old = shared_edge_ways_old(a, b, z);
        let (old_pairs, _) = prune::count::get();
        prune::count::reset();
        let new = shared_edge_ways(a, b, z);
        let (new_pairs, _) = prune::count::get();
        assert_eq!(bits(old), bits(new), "a: {a:?}\nb: {b:?}");
        assert!(new_pairs <= old_pairs);
        (old_pairs, new_pairs)
    }

    #[test]
    fn shared_edges_of_random_regions_are_those_of_the_full_loop_to_the_bit() {
        let mut r = sample::Rng(0xD1B5_4A32_D192_ED03);
        let mut shared = 0;
        for round in 0..400 {
            let (na, nb) = (r.below(30), r.below(30));
            let (a, b) = (region(sample::segs(&mut r, na, round % 4 == 0)), region(sample::segs(&mut r, nb, round % 5 == 0)));
            let (n0, n1) = (sample::point(&mut r), sample::point(&mut r));
            let z = zone(n0, n1);
            same(&a, &b, &z);
            if shared_edge_ways(&a, &b, &z).is_some_and(|(x, y)| x + y > 0.0) {
                shared += 1;
            }
        }
        assert!(shared > 10, "the random regions share too seldom to say anything: {shared}");
    }

    #[test]
    fn shared_edges_at_the_tolerance_overlapping_zero_length_and_duplicate_are_the_full_loops() {
        let z = zone(Vec2::ZERO, Vec2::new(1.0, 0.0));
        for gap in [0.0, ON_LINE * 0.5, ON_LINE * 0.999, ON_LINE, ON_LINE * 1.001, ON_LINE * 2.0, 1e-3] {
            for b in [
                line((0.5, gap), (3.0, gap)),
                line((0.5, -gap), (3.0, -gap)),
                line((-1.0, gap), (2.0, 0.0)),
                line((1.0 - ON_LINE * 0.5, 0.0), (3.0, gap)),
                line((1.0 + ON_LINE, 0.0), (3.0, 0.0)),
                line((1.0 + ON_LINE * 1.5, 0.0), (3.0, 0.0)),
                line((0.5, 0.0), (0.5, 0.0)),
                line((0.5, gap), (0.5, 4.0)),
            ] {
                let (mut aa, mut bb) = (vec![line((0.0, 0.0), (1.0, 0.0)), line((0.0, 0.0), (0.0, 0.0)), line((1.0, 0.0), (0.0, 0.0))], vec![b, b]);
                aa.extend(filler(4, 100.0));
                bb.extend(filler(4, 200.0));
                same(&region(aa), &region(bb), &z);
            }
        }
        // Edges that do share a stretch are summed, in order, the same: along and across.
        let a = region([vec![line((0.0, 0.0), (4.0, 0.0)), line((4.0, 0.0), (4.0, 3.0))], filler(5, 50.0)].concat());
        let b = region([vec![line((1.0, 0.0), (6.0, 0.0)), line((4.0, 1.0), (4.0, 5.0)), line((1.0, 0.0), (6.0, 0.0))], filler(5, 70.0)].concat());
        let (along, across) = shared_edge_ways(&a, &b, &z).expect("a zone with a length");
        assert!((along - 6.0).abs() < 1e-9 && (across - 2.0).abs() < 1e-9, "{along} {across}");
        same(&a, &b, &z);
    }

    #[test]
    fn shared_edges_of_regions_that_are_not_numbers_or_huge_run_the_full_loop() {
        let z = zone(Vec2::ZERO, Vec2::new(1.0, 0.0));
        for s in [
            line((f64::NAN, 0.0), (1.0, 0.0)),
            line((0.0, 0.0), (f64::INFINITY, 0.0)),
            line((0.0, 0.0), (1e12, 0.0)),
            line((-1e300, 0.0), (1e300, 0.0)),
        ] {
            let (mut aa, mut bb) = (vec![s, line((0.0, 0.0), (2.0, 0.0))], vec![line((1.0, 0.0), (3.0, 0.0))]);
            aa.extend(filler(5, 0.0));
            bb.extend(filler(5, 0.0));
            same(&region(aa.clone()), &region(bb.clone()), &z);
            same(&region(bb), &region(aa), &z);
        }
        // A zone of no length has no way.
        assert!(shared_edge_ways(&region(filler(5, 0.0)), &region(filler(5, 0.0)), &zone(Vec2::ZERO, Vec2::ZERO)).is_none());
    }

    /// Counts the work on a development of many pieces: two runs of cells side by side, the
    /// second a cell on, that share the sides of the cells they have in common. Prints the pairs
    /// of lines the predicate was asked about, before the sweep and after.
    /// `cargo test --profile profiling -p solidcraft-feature-sheet-metal --lib -- --ignored --nocapture shared_edges_count`
    #[test]
    #[ignore = "prints counts; run by hand"]
    fn shared_edges_count_before_and_after_on_a_long_unfolding() {
        let z = zone(Vec2::ZERO, Vec2::new(1.0, 0.0));
        for n in [50_usize, 200, 800] {
            let cell = |i: usize, y: f64| {
                let x = i as f64 * 2.0;
                [
                    line((x, y), (x + 2.0, y)),
                    line((x + 2.0, y), (x + 2.0, y + 1.0)),
                    line((x + 2.0, y + 1.0), (x, y + 1.0)),
                    line((x, y + 1.0), (x, y)),
                ]
            };
            let a = region((0..n).flat_map(|i| cell(i, 0.0)).collect());
            let b = region((0..n).flat_map(|i| cell(i + 1, 1.0)).chain((0..n).flat_map(|i| cell(i, 0.0))).collect());
            let (old, new) = same(&a, &b, &z);
            println!("{} x {} lines: pairs tested {old} -> {new}, shared {:?}", 4 * n, 8 * n, shared_edge_ways(&a, &b, &z));
        }
    }
}
