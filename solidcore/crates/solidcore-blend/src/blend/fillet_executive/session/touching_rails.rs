//! Rails of two blends that meet on a face they share: each split where the other meets it.
//!
//! Upstream: not in SMLib at the pinned commit, nor in SolidCraft's fork.
//!
//! Two blends whose bands only meet (the band check, `BandsClearOtherRails`, takes rails
//! that touch within the solvers' tolerance) leave the face between their rails pinched to
//! a point: the face's boundary there is one loop that passes through the touch twice
//! (`docs/validity-and-tolerances.md` §4), so the point is a vertex of both rails. Nothing
//! put it there before the fillet faces were made. The stitch of those faces splits an
//! edge only where a vertex lands inside it, so a touch inside both rails stayed inside
//! both: a rail was mapped by its midpoint to the other rail's edge where the two midpoints
//! were the touch, or the insertion split the face's copy of one rail and left its mate in
//! the fillet B-rep whole, and the trim took the pinched face away with the bands. Where the
//! touch was a closed rail's vertex inside the other's middle, the stitch split that one but
//! its rail was not split to match, and no edge mapped to it. So every rail is split here,
//! before the fillet faces are made, at each point inside it where another blend's rail on
//! the same face meets it: the faces carry the vertices, the stitch glues the coincident
//! ones, and every later step sees rails that meet at vertices.
//!
//! | Rust                                         | Upstream |
//! |----------------------------------------------|----------|
//! | [`SessionObjects::split_touching_rails`]     | none     |
//!
//! Deviations: none (not ported). The loops are over the session's rails, pairwise; there
//! is no recursion.

use std::collections::BTreeMap;

use super::{invalid, FilletObject, SessionObjects};
use crate::blend::fillet_geom::p1::{FilletEdgeType, FilletGeomId, FilletGeomType};
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::topology::{EdgeId, FaceId};

/// The pieces a rail running from `ends[0]` to `ends[1]` (each a parameter and its point) is
/// split into at the touches `at` (parameters in order, with their points): a touch within
/// `one_point` of the last split, of the rail's start or of its end is not split at, so no
/// piece is shorter than the stitch keeps (#35676), and one touch found twice splits once.
fn pieces_between(ends: [(f64, Point3); 2], at: &[(f64, Point3)], one_point: f64) -> Vec<Extent1d> {
    let [(mut from, mut last), (end, end_point)] = ends;
    let mut pieces = Vec::new();
    for &(t, p) in at {
        if p.distance(last) <= one_point
            || p.distance(end_point) <= one_point
            || t.partial_cmp(&from) != Some(core::cmp::Ordering::Greater)
            || t.partial_cmp(&end) != Some(core::cmp::Ordering::Less)
        {
            continue;
        }
        pieces.push(Extent1d::from_min_max(from, t));
        from = t;
        last = p;
    }
    pieces.push(Extent1d::from_min_max(from, end));
    pieces
}

/// The parameter of `p`'s foot on `curve`, `p` within `tol` of it (an end of another rail that
/// meets this one).
///
/// # Errors
///
/// [`crate::SolidError::InvalidInput`] where the point drops on no point of the curve within
/// `tol`: the meeting the curve intersection found there says it lies on the curve; those of
/// the drop.
fn foot(k: &Kernel, curve: &Curve, p: Point3, tol: f64) -> Result<f64> {
    let dropped = curve.drop_point(
        k,
        &curve.natural_interval(),
        p,
        None,
        tol,
        None,
        crate::geom::global_solver::SolverOperation::Minimize,
    )?;
    if !dropped.success || curve.evaluate_point(k, dropped.parameter)?.distance(p) > 2.0 * tol {
        return Err(invalid(
            "a rail's end at a touch does not drop onto the other rail",
        ));
    }
    Ok(dropped.parameter)
}

/// One rail of a blend on its original face, for the touch test.
struct TouchRail {
    geom: FilletGeomId,
    rail: EdgeId,
    face: FaceId,
    curve: Curve,
    /// A box holding the curve, where its control points give one (the convex hull).
    hull: Option<Extent3d>,
    /// The points that end the rail (one for a closed rail).
    ends: Vec<Point3>,
}

impl SessionObjects<'_> {
    /// Splits the rails of `solvers`' blends where the rails of two blends meet at a point on
    /// a face they share (the points of `curve_contacts` within the solvers' tolerance: a
    /// crossing, or a touch placed where the rails are nearest; never a stretch where they
    /// run together, which the stitch and the mapping split): each rail at the meetings
    /// inside it, also where the meeting is an end of the other rail (a circle's seam vertex
    /// inside a wall's rail). A meeting within two of the solvers' tolerances of a rail's end
    /// is at that end, as the stitch takes it: that rail is not split, and the other is split
    /// at the end's foot. The pieces after
    /// the first join its geometry's other rails on that side right after it, in the order
    /// they follow it, as a rail split at a cliff does. A meeting at an end of both rails (a
    /// corner's) splits neither. Rails whose bands overlap by more than the tolerance were
    /// refused by the band check before.
    ///
    /// # Errors
    ///
    /// [`crate::SolidError::InvalidInput`] for an object that is not a solver; those of the
    /// lookups, the curve crossings and the splits.
    pub(super) fn split_touching_rails(
        &mut self,
        k: &mut Kernel,
        solvers: &[FilletObject],
    ) -> Result<()> {
        let mut rails: Vec<TouchRail> = Vec::new();
        let mut tol: f64 = 0.0;
        for &solver in solvers {
            let FilletObject::Solver(id) = solver else {
                return Err(invalid("object is not a solver"));
            };
            let base = self.solver(id)?.base();
            tol = tol.max(base.approx_tol_3d);
            for g in base.fillet_geoms() {
                let geom = self.pseudo.geom(g)?;
                if geom.fillet_geom_type() != FilletGeomType::Default {
                    continue;
                }
                for side in 0..2 {
                    let mut all: Vec<EdgeId> = geom.rail(side).into_iter().collect();
                    all.extend_from_slice(if side == 0 {
                        &geom.other_rails1
                    } else {
                        &geom.other_rails2
                    });
                    for rail in all {
                        let record = self.pseudo.fillet_edge(rail)?;
                        if record.fillet_edge_type() != FilletEdgeType::Rail {
                            continue;
                        }
                        let Some(face) = record.original_face() else {
                            continue;
                        };
                        let pseudo = self.pseudo.brep();
                        let Some(curve) = crate::topology::edge::curve(pseudo, rail)? else {
                            continue;
                        };
                        let mut ends = Vec::new();
                        for v in crate::topology::edge::vertices(pseudo, rail, None)?
                            .into_iter()
                            .flatten()
                        {
                            ends.push(pseudo.vertex(v)?.point);
                        }
                        rails.push(TouchRail {
                            geom: g,
                            rail,
                            face,
                            hull: super::control_hull_box(curve),
                            curve: curve.clone(),
                            ends,
                        });
                    }
                }
            }
        }
        if tol.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return Ok(());
        }
        // once the faces are made, the rails' vertices carry the solvers' tolerance, and the
        // stitch takes two vertices within the sum of their tolerances for one point
        // (`heal::stitch`): a meeting that close to a rail's end is at that end, and two
        // meetings that close are one, so no piece is made shorter than the stitch keeps
        let one_point = 2.0 * tol;

        // each rail's touches, by its curve's parameter
        let mut touches: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
        for (i, a) in rails.iter().enumerate() {
            for (j, b) in rails.iter().enumerate().skip(i + 1) {
                if a.geom == b.geom || a.face != b.face {
                    continue;
                }
                // curves whose hulls lie apart by more than the tolerance cannot meet
                if let (Some(ha), Some(hb)) = (&a.hull, &b.hull) {
                    if ha.are_disjoint(hb, tol) {
                        continue;
                    }
                }
                // where they meet at a point; rails that run together along a stretch (a
                // full round's rails of unequal lengths) share one edge there, which the
                // stitch and the mapping split out (`FilletBrep::fillet_brep_pieces_along`)
                let contacts = crate::intersect::api_intersectors::curve_contacts(
                    k,
                    &a.curve,
                    &a.curve.natural_interval(),
                    &b.curve,
                    &b.curve.natural_interval(),
                    tol,
                )?;
                for &(ta, tb) in &contacts.points {
                    let (pa, pb) = (
                        a.curve.evaluate_point(k, ta)?,
                        b.curve.evaluate_point(k, tb)?,
                    );
                    // the meeting is at an end of one rail where it lies that close to it:
                    // the other rail is split at that end's foot, where the stitch puts the
                    // shared vertex, and the rail it ends is not split
                    let near_end = |r: &TouchRail, p: Point3| {
                        r.ends.iter().copied().find(|e| e.distance(p) <= one_point)
                    };
                    match (near_end(a, pa), near_end(b, pb)) {
                        (Some(_), Some(_)) => {}
                        (None, None) => {
                            touches.entry(i).or_default().push(ta);
                            touches.entry(j).or_default().push(tb);
                        }
                        (None, Some(end)) => {
                            touches
                                .entry(i)
                                .or_default()
                                .push(foot(k, &a.curve, end, tol)?);
                        }
                        (Some(end), None) => {
                            touches
                                .entry(j)
                                .or_default()
                                .push(foot(k, &b.curve, end, tol)?);
                        }
                    }
                }
            }
        }

        for (i, mut at) in touches {
            let Some(r) = rails.get(i) else {
                continue;
            };
            at.sort_by(f64::total_cmp);
            // the rail's whole curve, as `split_rail_along` reads its pieces
            let ivl = r.curve.natural_interval();
            let ends = [
                (ivl.min(), r.curve.evaluate_point(k, ivl.min())?),
                (ivl.max(), r.curve.evaluate_point(k, ivl.max())?),
            ];
            let mut touches = Vec::with_capacity(at.len());
            for t in at {
                touches.push((t, r.curve.evaluate_point(k, t)?));
            }
            let pieces = pieces_between(ends, &touches, one_point);
            if pieces.len() < 2 {
                continue;
            }
            let (geom, rail) = (r.geom, r.rail);
            let new = crate::blend::fillet_solver::p1::RetainedRailOwnership::with_context(
                k,
                &mut self.pseudo,
                &mut self.attributes,
                |k, pseudo, ownership| {
                    crate::blend::fillet_solver::p1::split_rail_along(
                        k, pseudo, ownership, geom, rail, &pieces,
                    )
                },
            )?;
            // the pieces follow the rail they were split from
            if !self
                .pseudo
                .geom_mut(geom)?
                .insert_rail_pieces_after(rail, new)
            {
                return Err(invalid("a rail split at a touch is not its geometry's"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::pieces_between;
    use crate::math::Point3;

    /// A rail along x from 0 to 10, its parameter its x.
    fn at(x: f64) -> (f64, Point3) {
        (x, Point3::new(x, 0.0, 0.0))
    }

    fn spans(pieces: &[crate::geom::extent1d::Extent1d]) -> Vec<(f64, f64)> {
        pieces.iter().map(|p| (p.min(), p.max())).collect()
    }

    /// A touch nearer the rail's end than the stitch keeps is not split at, so no sliver is
    /// left at the end (#35676); one near its start, or near the last split, neither.
    #[test]
    fn no_piece_is_shorter_than_the_stitch_keeps() {
        let ends = [at(0.0), at(10.0)];
        let one_point = 0.2;
        assert_eq!(
            spans(&pieces_between(ends, &[at(4.0), at(9.9)], one_point)),
            vec![(0.0, 4.0), (4.0, 10.0)]
        );
        assert_eq!(
            spans(&pieces_between(
                ends,
                &[at(0.1), at(4.0), at(4.15), at(7.0)],
                one_point
            )),
            vec![(0.0, 4.0), (4.0, 7.0), (7.0, 10.0)]
        );
        // a touch past the stitch's reach of the end still splits
        assert_eq!(
            spans(&pieces_between(ends, &[at(9.7)], one_point)),
            vec![(0.0, 9.7), (9.7, 10.0)]
        );
        // only touches at the ends: one piece, nothing to split
        assert_eq!(
            spans(&pieces_between(ends, &[at(9.95)], one_point)),
            vec![(0.0, 10.0)]
        );
    }
}
