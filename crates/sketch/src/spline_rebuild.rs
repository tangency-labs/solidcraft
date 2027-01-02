//! A spline rebuilt in place with fewer control points (#34065): what the kernel is given to
//! rebuild, and the rebuilt control spline written back on the same curve.
//!
//! The kernel makes the rebuilt curve and certifies how far it is from the old one
//! (`solidcraft_kernel::curves::rebuild_spline`); this module only reads the spline's own form
//! and writes the new one. The curve keeps its index and id, so constraints on the curve stay.
//! Its end points stay (a clamped control spline ends on its first and last control points),
//! and a closed spline keeps its closing point where it passes through one. A closed spline
//! curvature-continuous at its seam is refused by the kernel's rebuild. Its other points
//! and its tangent handles go with the constraints that hold them, unless another curve uses
//! them. A spline another curve is joined to at one of those points on it is refused: the
//! rebuilt spline passes beside that point, and the two would come apart.

use cad_values::Vec2;

use crate::model::{ConstraintKind, CurveKind, Result, Sketch, SketchError};
use crate::union_find::{find, union};

/// A spline's own form for the kernel to rebuild ([`Sketch::spline_rebuild_source`]).
#[derive(Clone, Debug, PartialEq)]
pub enum RebuildSource {
    /// Polynomial Bézier pieces of one degree, end to end, in sketch coordinates.
    Pieces(Vec<Vec<Vec2>>),
    /// A clamped control spline on its own knots, not rational.
    Knots { degree: u8, knots: Vec<f64>, points: Vec<Vec2> },
}

/// A spline about to be rebuilt: its source, its degree, whether it closes, and for a control
/// spline how many control points it has (none for a fit spline, whose points are not control
/// points).
#[derive(Clone, Debug, PartialEq)]
pub struct SplineToRebuild {
    pub source: RebuildSource,
    pub degree: u8,
    pub closed: bool,
    pub control_points: Option<usize>,
}

/// What [`Sketch::replace_with_control_spline`] took away.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Replaced {
    /// Ids of the points removed (old fit or control points and tangent handles).
    pub points: Vec<String>,
    /// Ids of the constraints and dimensions removed with them.
    pub constraints: Vec<String>,
}

fn invalid<T>(why: &str) -> Result<T> {
    Err(SketchError::Invalid(why.into()))
}

impl Sketch {
    /// Spline `ci`'s own form, for a rebuild: a fit spline's and a closed control spline's exact
    /// Bézier pieces, a control spline's knots (its own, or none for the uniform ones: then its
    /// pieces). Refused for another curve, and for a spline that must not change on its own: a
    /// projected or fixed one, one in an offset or a pattern, one showing its control polygon, one
    /// another curve is joined to at a point the rebuild takes away ([`Self::joined_inside`]), and
    /// a weighted (rational) one, whose rebuild has no certified bound yet. (A closed spline
    /// curvature-continuous at its seam is refused by the kernel's rebuild, which judges the seam.)
    pub fn spline_rebuild_source(&self, ci: usize) -> Result<SplineToRebuild> {
        let curve = self.curves.get(ci).ok_or_else(|| SketchError::Unknown(format!("curve {ci}")))?;
        let CurveKind::Spline { pts, control, degree, periodic, nurbs, handles } = &curve.kind else {
            return Err(SketchError::WrongKind(curve.id.clone(), "only a spline can be rebuilt".into()));
        };
        let id = curve.id.as_str();
        if curve.link.is_some() {
            return invalid("a projected spline follows its source; it can't be rebuilt on its own");
        }
        if curve.fixed {
            return invalid("the spline is fixed; unfix it to rebuild it");
        }
        if self.is_freeform_offset_output(id) || self.is_linked_freeform_offset_source(id) {
            return invalid("the spline is part of an offset; break the offset association first");
        }
        if self.patterns.iter().any(|p| p.contains(id)) {
            return invalid("not supported yet: rebuilding a patterned spline");
        }
        if self.equation_of(id).is_some() {
            return invalid("an equation curve follows its formulas; it can't be rebuilt");
        }
        // G2 needs curvature the rebuild does not hold at the ends; the solve would move it
        if self.constraints.iter().any(|k| matches!(k.kind, crate::model::ConstraintKind::Smooth { .. }) && k.kind.indices().1.contains(&ci)) {
            return invalid("the spline is held curvature-continuous (Smooth) to another curve; remove that constraint first");
        }
        if self.curves.iter().any(|c| c.spline_control_polygon_of.as_deref() == Some(id)) {
            return invalid("remove the control polygon before rebuilding the spline");
        }
        if let Some((point, other)) = self.joined_inside(ci) {
            return Err(SketchError::Invalid(format!(
                "`{other}` is joined to the spline at `{point}`, a point the rebuild takes away: the rebuilt spline would pass beside it and the two would come apart; detach `{other}` from that point first"
            )));
        }
        let pt = |i: &usize| self.point(*i).ok_or_else(|| SketchError::Unknown(format!("point {i}")));
        let p: Vec<Vec2> = pts.iter().map(pt).collect::<Result<_>>()?;
        let closed = *periodic || (pts.len() > 2 && pts.first() == pts.last());
        let control_points = control.then_some(p.len());
        let pieces = |pieces: Vec<Vec<Vec2>>| Ok(SplineToRebuild { source: RebuildSource::Pieces(pieces), degree: *degree, closed, control_points });
        match (control, nurbs) {
            (false, _) => {
                let h: Vec<Vec2> = handles.iter().map(pt).collect::<Result<_>>()?;
                let fit = crate::curves::fit_beziers_with_handles(&p, &h, *periodic)?;
                Ok(SplineToRebuild { source: RebuildSource::Pieces(fit.iter().map(|b| b.to_vec()).collect()), degree: 3, closed, control_points })
            }
            (true, _) if *periodic => pieces(
                crate::nurbs::closed_control_beziers(&p, *degree)
                    .ok_or_else(|| SketchError::Invalid("the closed spline has no exact pieces".into()))?,
            ),
            (true, Some(own)) => {
                if own.weights.windows(2).any(|w| w.first() != w.get(1)) {
                    return invalid("not supported yet: rebuilding a weighted (rational) spline; its rebuild has no certified bound yet");
                }
                Ok(SplineToRebuild {
                    source: RebuildSource::Knots { degree: *degree, knots: own.knots.clone(), points: p },
                    degree: *degree,
                    closed,
                    control_points,
                })
            }
            (true, None) => {
                let k = usize::from(*degree).min(p.len().saturating_sub(1)).max(1);
                pieces(crate::curves::bspline_beziers(&p, k))
            }
        }
    }

    /// The first curve joined to spline `ci` at a point the spline passes through and its rebuild
    /// takes away, as (that point, the curve): one that uses the point itself, or a point
    /// coincident with it. The spline passes through its fit points, and through a control point
    /// where `degree` knots meet (every one at degree 1) or that happens to lie on it, which the
    /// kernel's distance from the spline tells ([`Self::on_control_spline`]); its other control
    /// points and its tangent handles lie beside it, so nothing meets it there. The points it keeps
    /// ([`Self::replace_with_control_spline`]: its ends, a closed spline's closing point) join
    /// nothing here, nor does what is coincident with them, which stays tied to them. The
    /// spline's own tangent handle lines are part of it.
    fn joined_inside(&self, ci: usize) -> Option<(String, String)> {
        let curve = self.curves.get(ci)?;
        let CurveKind::Spline { pts, control, degree, periodic, nurbs, .. } = &curve.kind else { return None };
        let closed = *periodic || (pts.len() > 2 && pts.first() == pts.last());
        // a closed control spline keeps none of its points
        let keeps = !(*control && *periodic);
        let first = pts.first().filter(|_| keeps);
        let last = pts.last().filter(|_| keeps && !closed);
        // control point i is on the curve where the knots i + 1 to i + degree are one
        let k = usize::from(*degree);
        let through = |i: usize, p: usize| {
            !*control || k <= 1 || nurbs.as_ref().is_some_and(|n| n.knots.get(i + 1) == n.knots.get(i + k)) || self.on_control_spline(ci, p)
        };
        let mut groups: Vec<usize> = (0..self.points.len()).collect();
        for c in &self.constraints {
            if let ConstraintKind::Coincident { p, q } = c.kind {
                union(&mut groups, p, q);
            }
        }
        let kept: Vec<usize> = first.into_iter().chain(last).map(|p| find(&mut groups, *p)).collect();
        let others = || self.curves.iter().enumerate().filter(|(i, c)| *i != ci && c.spline_handle_of.as_deref() != Some(curve.id.as_str()));
        let used: std::collections::BTreeSet<usize> = others().flat_map(|(_, c)| c.kind.point_ids()).map(|p| find(&mut groups, p)).collect();
        let mut taken = std::collections::BTreeMap::new();
        for (i, p) in pts.iter().enumerate() {
            let group = find(&mut groups, *p);
            // the distance is asked only of points another curve uses
            if used.contains(&group) && !kept.contains(&group) && !taken.contains_key(&group) && through(i, *p) {
                taken.insert(group, *p);
            }
        }
        others().find_map(|(_, c)| {
            let p = c.kind.point_ids().into_iter().find_map(|p| taken.get(&find(&mut groups, p)))?;
            Some((self.points.get(*p)?.id.clone(), c.id.clone()))
        })
    }

    /// Whether point `p` lies on control spline `ci`, as near as the sketch's profiles join the
    /// ends of curves ([`crate::profiles::ENDPOINT_JOIN_TOL`]). False for a weighted (rational)
    /// spline, which has no such distance and is not rebuilt.
    fn on_control_spline(&self, ci: usize, p: usize) -> bool {
        let Some(CurveKind::Spline { pts, control: true, degree, periodic, nurbs, .. }) = self.curves.get(ci).map(|c| &c.kind) else {
            return false;
        };
        let ctrl: Option<Vec<Vec2>> = pts.iter().map(|i| self.point(*i)).collect();
        let (Some(ctrl), Some(q)) = (ctrl, self.point(p)) else { return false };
        let (knots, weights) = (nurbs.as_ref().map(|n| n.knots.as_slice()), nurbs.as_ref().map(|n| n.weights.as_slice()));
        solidcraft_kernel::curves::bspline_closest(&ctrl, *degree, *periodic, knots, weights, q)
            .is_some_and(|hit| hit.signed_dist.abs() <= crate::profiles::ENDPOINT_JOIN_TOL)
    }

    /// Replace spline `ci` by the clamped control spline of `degree` on `knots` over `ctrl`, in
    /// place: the same curve index and id. Its first and last control points are the spline's
    /// own end points (a closed spline's closing point), which stay where they are; where the
    /// spline passes through none (a closed control spline), a new point is added at `ctrl`'s
    /// first. The other control points are new points. The old points and tangent handles that
    /// no other curve uses are removed, with the constraints on them, planar and 3D (coincident
    /// points they joined stay tied: [`Sketch::keep_ties_through`]; refused when the sketch has
    /// no room for those ties). Nothing changes on a refusal. Returns what was removed.
    pub fn replace_with_control_spline(&mut self, ci: usize, ctrl: &[Vec2], degree: u8, knots: Vec<f64>) -> Result<Replaced> {
        let curve = self.curves.get(ci).ok_or_else(|| SketchError::Unknown(format!("curve {ci}")))?;
        let CurveKind::Spline { pts, control, periodic, handles, .. } = &curve.kind else {
            return Err(SketchError::WrongKind(curve.id.clone(), "only a spline can be rebuilt".into()));
        };
        let id = curve.id.clone();
        let (old, old_handles) = (pts.clone(), handles.clone());
        let closed = *periodic || (old.len() > 2 && old.first() == old.last());
        // the end points the curve passes through: all but a closed control spline's
        let through = !(*control && *periodic);
        let (Some(&first_ctrl), Some(&last_ctrl)) = (ctrl.first(), ctrl.last()) else {
            return invalid("a rebuilt spline needs control points");
        };
        if ctrl.len() < 2 || ctrl.len() > crate::curves::MAX_SPLINE_POINTS || knots.len() != ctrl.len() + usize::from(degree) + 1 {
            return invalid("the rebuilt spline's knots do not fit its control points");
        }
        // Staged on a copy and committed at the end, so a refusal part way leaves the sketch as
        // it was. The old points go before the new ones come, so a sketch at its point limit
        // takes a rebuild with no more points than the spline had.
        let mut sk = self.clone();
        let start = match (through, old.first()) {
            (true, Some(s)) => *s,
            _ => sk.add_point(first_ctrl, None)?,
        };
        let end = match (closed, through, old.last()) {
            (true, _, _) => start,
            (false, true, Some(e)) => *e,
            _ => sk.add_point(last_ctrl, None)?,
        };
        let before: Vec<String> = sk.constraints.iter().map(|c| c.id.clone()).chain(sk.wire_constraints.iter().map(|c| c.id.clone())).collect();
        // the curve on its two ends only (a straight control spline) while the old points go
        if let Some(c) = sk.curves.get_mut(ci) {
            c.kind = CurveKind::Spline { pts: vec![start, end], control: true, degree: 1, periodic: false, nurbs: None, handles: Vec::new() };
        }
        // the tangent handle lines (#6502) are part of the old spline
        let lines: Vec<usize> =
            sk.curves.iter().enumerate().filter(|(_, c)| c.spline_handle_of.as_deref() == Some(id.as_str())).map(|(i, _)| i).collect();
        let line_ids: Vec<String> = lines.iter().filter_map(|i| sk.curves.get(*i).map(|c| c.id.clone())).collect();
        sk.drop_curves(&lines);
        let mut gone: Vec<usize> = old.iter().chain(&old_handles).copied().filter(|p| *p != 0 && *p != start && *p != end).collect();
        gone.sort_unstable();
        gone.dedup();
        gone.retain(|p| !sk.point_used_by_curve(*p));
        let point_ids: Vec<String> = gone.iter().filter_map(|p| sk.points.get(*p).map(|q| q.id.clone())).collect();
        if !sk.keep_ties_through(&gone) {
            return invalid("the sketch has no room for the constraints that keep the removed points' coincident neighbours together");
        }
        sk.remove_points(&gone);
        // a 3D constraint held to one of them would name nothing, and the sketch not evaluate
        for id in point_ids.iter().chain(&line_ids) {
            sk.drop_wire_constraints_on(id);
        }
        // the two ends, renumbered by the removal
        let ci = sk.curve_index(&id).ok_or_else(|| SketchError::Unknown(id.clone()))?;
        let Some(CurveKind::Spline { pts: ends, .. }) = sk.curves.get(ci).map(|c| &c.kind) else {
            return invalid("the rebuilt spline lost its ends");
        };
        let (Some(&start), Some(&end)) = (ends.first(), ends.last()) else {
            return invalid("the rebuilt spline lost its ends");
        };
        let mut new = vec![start];
        for q in ctrl.get(1..ctrl.len() - 1).unwrap_or_default() {
            new.push(sk.add_point(*q, None)?);
        }
        new.push(end);
        if let Some(c) = sk.curves.get_mut(ci) {
            c.kind = CurveKind::Spline {
                pts: new,
                control: true,
                degree,
                periodic: false,
                nurbs: Some(crate::Nurbs { knots, weights: Vec::new() }),
                handles: Vec::new(),
            };
        }
        let constraints =
            before.into_iter().filter(|c| !sk.constraints.iter().any(|k| &k.id == c) && !sk.wire_constraints.iter().any(|k| &k.id == c)).collect();
        *self = sk;
        Ok(Replaced { points: point_ids, constraints })
    }
}
