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

/// One rail of a blend on its original face, for the touch test.
struct TouchRail {
    geom: FilletGeomId,
    side: usize,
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
    /// a face they share (`curve_point_crossings` within the solvers' tolerance: a touch,
    /// placed where the rails are nearest; never a stretch where they run together), each rail at the meetings inside it (farther than that
    /// tolerance from its ends), the pieces after the first joining its geometry's other
    /// rails on that side right after it, in the order they follow it, as a rail split at a
    /// cliff does. A meeting at an end of both rails
    /// (a corner's) splits neither. Rails whose bands overlap by more than the tolerance
    /// were refused by the band check before.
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
                            side,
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
                // where they meet at a point: rails that run together along a stretch (a
                // full round's rails of unequal lengths) share one edge there, which the
                // stitch and the mapping split out (`FilletBrep::fillet_brep_pieces_along`)
                let crossings = crate::intersect::api_intersectors::curve_point_crossings(
                    k,
                    &a.curve,
                    &a.curve.natural_interval(),
                    &b.curve,
                    &b.curve.natural_interval(),
                    tol,
                )?;
                for (ta, tb) in crossings {
                    let pa = a.curve.evaluate_point(k, ta)?;
                    let pb = b.curve.evaluate_point(k, tb)?;
                    let inside =
                        |r: &TouchRail, p: Point3| r.ends.iter().all(|e| e.distance(p) > tol);
                    if inside(a, pa) {
                        touches.entry(i).or_default().push(ta);
                    }
                    if inside(b, pb) {
                        touches.entry(j).or_default().push(tb);
                    }
                }
            }
        }

        for (i, mut at) in touches {
            let Some(r) = rails.get(i) else {
                continue;
            };
            at.sort_by(f64::total_cmp);
            let ivl = r.curve.natural_interval();
            let mut pieces = Vec::new();
            let mut from = ivl.min();
            let mut last = r.curve.evaluate_point(k, from)?;
            for t in at {
                let p = r.curve.evaluate_point(k, t)?;
                // one touch found twice (from two pairs) splits once
                if p.distance(last) <= tol
                    || t.partial_cmp(&from) != Some(core::cmp::Ordering::Greater)
                {
                    continue;
                }
                pieces.push(Extent1d::from_min_max(from, t));
                from = t;
                last = p;
            }
            pieces.push(Extent1d::from_min_max(from, ivl.max()));
            if pieces.len() < 2 {
                continue;
            }
            let (geom, side, rail) = (r.geom, r.side, r.rail);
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
            // the pieces follow the rail they were split from: before the side's other rails
            // when it is the side's rail, else right after it among them
            let record = self.pseudo.geom_mut(geom)?;
            let others = if side == 0 {
                &mut record.other_rails1
            } else {
                &mut record.other_rails2
            };
            let at = others.iter().position(|&o| o == rail).map_or(0, |k| k + 1);
            *others = others
                .iter()
                .take(at)
                .copied()
                .chain(new)
                .chain(others.iter().skip(at).copied())
                .collect();
        }
        Ok(())
    }
}
