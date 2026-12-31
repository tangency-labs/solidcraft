//! Not upstream (tangency-labs/solidcraft#41283): an intersection curve that runs beside a
//! seam within the band of both tolerances is on the seam, and the bits of curve between the
//! two are no edges ([`read_runs_on_seams`]).
//!
//! The strip between such a curve L and the seam is proved by
//! [`seam_strip_contacts`](super::coincident_strip::seam_strip_contacts), which makes each end
//! of L and its foot on the seam one point. The classifications of the face pairs, made
//! before, know nothing of that:
//!
//! - L was read inside the face, since a seam adds no tolerance of its own (docs/booleans.md,
//!   "Seams and poles"). It then became a second edge between the two points the seam runs
//!   between ("Face has Coincident Edges").
//! - A curve that crosses the strip from the seam to L's end (the end of a groove that stops
//!   1.1e-5 to 2e-5 past a rod's seam) had an interval of its own there. Its two ends are one
//!   point, so it became an edge from that point to itself, and the merge found no face for it
//!   (`make_faceuse`: "no radial sector lies between the faces").
//!
//! So L is read on the seam, as it is within one tolerance of it, and an interval that lies
//! within one tolerance of the segment across the strip at one of L's ends is dropped: all of
//! it is that one point. Its neighbours on the curve end at the same two places, so the point
//! keeps its definitions.
//!
//! Only strips no wider than the band are read so. In a wider one (two faces crossing at a
//! small angle, #19680) L is farther from the seam than an edge may lie from its curve; the
//! imprint proves it the seam's edge (`find_edge_proved_along`).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`read_runs_on_seams`] (super) | none (own design) |
//!
//! Deviations: not upstream at all; always on. No recursion.

use crate::error::Result;
use crate::geom::solution_array::SolutionObject;
use crate::geom::tol::{zone_tol3d, USE_DEFAULT};
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::topology::proto_topology::DeclaredContact;

use super::coincident_strip::FacePairIntersection;
use super::p2::IntersectorBrepP2;

const OP: &str = "boolean::topology_intersector::seam_run::read_runs_on_seams";

/// A curve interval proved to run beside a seam within the band of both tolerances.
#[derive(Debug, Clone, Copy)]
pub(super) struct SeamRun<O> {
    /// The indices of the face pair, of its curve and of the curve's interval.
    pub at: [usize; 3],
    /// Whether the seam is one of the pair's first face, else of its second.
    pub first: bool,
    /// The seam edge.
    pub seam: O,
    /// The interval's two ends, each with its foot on the seam.
    pub ends: [DeclaredContact; 2],
}

/// Reads each of `runs` on its seam and drops the intervals of `intersections` that lie across
/// one of their strips (module docs). `runs` index `intersections` as it stands.
///
/// # Errors
///
/// The kernel's cancellation and those of the curve and classification queries.
pub(super) fn read_runs_on_seams<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    intersections: &mut [FacePairIntersection<O>],
    runs: &[SeamRun<O>],
) -> Result<()> {
    for run in runs {
        k.check_cancelled(OP)?;
        let [pair, ci, ll] = run.at;
        let Some((_, _, _, fi, _)) = intersections.get_mut(pair) else {
            continue;
        };
        let classifications = if run.first { &mut fi.cc1 } else { &mut fi.cc2 };
        let Some(cc) = classifications.get_mut(ci) else {
            continue;
        };
        let Some(curve) = cc.curve().and_then(|c| ClassGeometry::curve(brep, c)) else {
            continue;
        };
        let interval = cc.at_mut(ll)?;
        if interval.mid.point_class() != PointClassType::Face {
            continue;
        }
        let ivl = interval.interval;
        let on_seam = |pc: &PointClassification<O>, t: f64| {
            let mut on = *pc;
            // (an end already on an edge or a vertex of the face stays there)
            if pc.point_class() == PointClassType::Face {
                on.set_class_object(PointClassType::Edge, Some(run.seam));
                on.unset_parameters();
                on.compute_point_parameters(k, brep, curve.evaluate_point(k, t)?)?;
            }
            Ok(on)
        };
        let read: Result<[PointClassification<O>; 3]> = (|| {
            Ok([
                on_seam(&interval.start, ivl.min())?,
                on_seam(&interval.mid, ivl.mid())?,
                on_seam(&interval.end, ivl.max())?,
            ])
        })();
        match read {
            Ok([start, mid, end]) => {
                (interval.start, interval.mid, interval.end) = (start, mid, end);
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // (a point that does not drop onto the seam's curve is not on it)
            Err(_) => {}
        }
    }
    if runs.is_empty() {
        return Ok(());
    }

    let tol = zone_tol3d(k, USE_DEFAULT);
    for (_, _, coincident, fi, _) in intersections.iter_mut() {
        if *coincident {
            continue;
        }
        k.check_cancelled(OP)?;
        for (c1, c2) in fi.cc1.iter_mut().zip(fi.cc2.iter_mut()) {
            let Some(curve) = c1.curve().and_then(|c| ClassGeometry::curve(brep, c)) else {
                continue;
            };
            // from the last, so that the earlier indices hold
            for ll in (0..c1.size().min(c2.size())).rev() {
                // (the curve's only interval has no neighbour to define its point)
                if c1.size() < 2 {
                    break;
                }
                let ivl = c1.at(ll)?.interval;
                let Some(([a, b], rho)) = curve.piece_tube(ivl.min(), ivl.max())? else {
                    continue;
                };
                // every point of the piece is within `rho` of the segment between `a` and `b`,
                // and a distance to a segment is convex along another: the two ends decide
                let one_point = runs.iter().flat_map(|run| run.ends).any(|end| {
                    let across = DeclaredContact {
                        radius: tol - rho,
                        ..end
                    };
                    across.holds(a) && across.holds(b)
                });
                if one_point {
                    c1.remove_at(ll)?;
                    c2.remove_at(ll)?;
                }
            }
        }
    }
    Ok(())
}
