//! (not upstream) A closed circular rim whose radius law turns where the rim closes (#29647): the
//! rim's one vertex moved to a place where the law runs smoothly, for the round, and put back
//! after it.
//!
//! Upstream: none. A variable round of a closed edge joins its two ends in one section at the
//! edge's vertex, so its law must run on smoothly there. Where the law turns there (1 -> 2 -> 1
//! round a cylinder's rim), the round's ends are two circles of one ball, a corner like one
//! inside the edge, which is built as two pieces (`blend::law_corners`). The vertex is no
//! feature of the body: it lies where the seam of the wall beside the rim ends, and a seam is
//! the surface's parameterisation (#2864). So the wall's seam is turned about its axis until the
//! rim's vertex lies where the law is smooth, and the law is read on from there
//! ([`FilletLaw::radii_from`]): the corner then lies inside the edge, and the round is built as
//! any round with corners inside its edge. After it the seam goes back to its ruling
//! ([`TurnedRim::seams_back`]), where a later round of the wall's other rim starts its law.
//!
//! | Rust                      | What                                                       |
//! |---------------------------|------------------------------------------------------------|
//! | [`turn_rim`]              | the seams beside a rim turned, and the rim with its law    |
//! | [`TurnedRim`]             | the rim after the turn, and the surfaces to put back       |
//! | `smooth_place` (private)  | where on the edge the vertex goes                          |
//!
//! Circles only. A law with corners runs in its edge curve's own parameter
//! ([`FilletLaw::along_arc_length`] declines it), so the rim must have the same parameter after
//! the turn as before it. A circle's is that of its rational form, four quarter arcs: a turn by
//! quarters gives it exactly, so a quarter is taken wherever one lies clear of the law's
//! corners. By another angle the parameter differs from the angle by at most 0.9 degrees within a
//! quarter, as it already does for any corner inside such an edge. The turned rim is read back
//! from the body and must be the whole circle, or the turn is declined.
//!
//! Deviations: none (not a port). No recursion.

use crate::blend::fillet_law::FilletLaw;
use crate::curve::curve::CurveKind;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::{angle_about, turn_seam, turned_by};
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// A radius law as [`FilletLaw::of_radii`] takes it.
#[derive(Debug, Clone, Copy)]
pub struct RadiiLaw<'a> {
    /// The degree.
    pub degree: usize,
    /// The knots, from 0 to 1.
    pub knots: &'a [f64],
    /// The control radii.
    pub radii: &'a [f64],
    /// The law runs from the edge's end.
    pub reversed: bool,
}

/// A rim after [`turn_rim`].
#[derive(Debug)]
pub struct TurnedRim {
    /// The rim's edge: the one it was, or a piece of it that took over the rest.
    pub edge: EdgeId,
    /// The law along it: at every point of the rim the radius it had there.
    pub law: FilletLaw,
    /// The faces whose seams were turned, each with the surface it had.
    was: Vec<(FaceId, Surface)>,
}

impl TurnedRim {
    /// The seams put back once the round is built: each turned face still in the body is given
    /// the surface it had ([`turn_seam`]).
    ///
    /// # Errors
    /// Those of [`turn_seam`]. After an error the caller gives the body up.
    pub fn seams_back(&self, k: &mut Kernel, b: &mut Brep) -> Result<()> {
        for (f, was) in &self.was {
            if b.face_list().contains(f) {
                turn_seam(k, b, *f, was.clone())?;
            }
        }
        Ok(())
    }
}

/// The seams that end at the vertex of `rim`, a closed edge whose curve is a whole circle,
/// turned so that the vertex lies where `law` runs smoothly (`smooth_place`), and the law read
/// on from there. `None`, with nothing changed, where the rim is not such a circle, an edge that is
/// not such a seam ends at its vertex, or a seam's surface is not one of revolution; `None` also
/// where the turned rim read back is not the same circle whole, the body then left turned: the
/// caller runs this under a rollback, as it must for an error.
///
/// # Errors
/// Those of reading the rim, of the turns and of the law.
pub fn turn_rim(
    k: &mut Kernel,
    b: &mut Brep,
    rim: EdgeId,
    law: RadiiLaw<'_>,
) -> Result<Option<TurnedRim>> {
    let RadiiLaw {
        degree,
        knots,
        radii,
        reversed,
    } = law;
    let (Some(before), Some(v)) = (Circle::of(k, b, rim)?, edge::start_vertex(b, rim)?) else {
        return Ok(None);
    };
    let unit = Extent1d::from_min_max(0.0, 1.0);
    let corners =
        FilletLaw::of_radii(degree, knots, radii, reversed)?.corner_parameters(&unit, false)?;
    let at = smooth_place(&corners);
    let (to, along) = before.at(k, b, rim, at)?;
    let Some(turns) = seams_through(k, b, rim, v, to)? else {
        return Ok(None);
    };
    let mut faces = edge::faces(b, rim, None)?;
    faces.sort();
    let mut was = Vec::new();
    for (f, own, turned) in turns {
        turn_seam(k, b, f, turned)?;
        was.push((f, own));
    }
    // the rim as the body now has it: the closed edge between the same faces at the new vertex
    let mut found = None;
    for e in b.edge_list().to_vec() {
        if !edge::is_closed(b, e)? {
            continue;
        }
        let Some(v) = edge::start_vertex(b, e)? else {
            continue;
        };
        let within = vertex::tolerance(b, v)?.max(k.tolerances.zone_tol_3d);
        let mut beside = edge::faces(b, e, None)?;
        beside.sort();
        if beside == faces && vertex::point(b, v)?.distance(to) <= within {
            found = Some((e, within));
        }
    }
    let Some((e, within)) = found else {
        return Ok(None);
    };
    let Some(after) = Circle::of(k, b, e)? else {
        return Ok(None);
    };
    let (start, direction) = after.at(k, b, e, 0.0)?;
    if after.centre.distance(before.centre) > within
        || (after.radius - before.radius).abs() > within
        || start.distance(to) > within
    {
        return Ok(None);
    }
    let backwards = direction.dot(along) < 0.0;
    let (knots, radii) = FilletLaw::radii_from(degree, knots, radii, reversed, at)?;
    Ok(Some(TurnedRim {
        edge: e,
        law: FilletLaw::of_radii(degree, &knots, &radii, backwards)?,
        was,
    }))
}

/// A closed edge's whole circle.
struct Circle {
    centre: Point3,
    radius: f64,
}

impl Circle {
    /// The circle closed edge `e` runs once round, `None` for another edge.
    fn of(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Self>> {
        if !edge::is_closed(b, e)? {
            return Ok(None);
        }
        let interval = b.edge(e)?.interval;
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(None);
        };
        let CurveKind::Ellipse(c) = curve.kind() else {
            return Ok(None);
        };
        let turn = curve.convert_t_from_nurbs_to_step(k, interval.max())?
            - curve.convert_t_from_nurbs_to_step(k, interval.min())?;
        let whole = (turn.abs() - 360.0).abs() <= k.tolerances.ang_tol_deg;
        Ok((c.is_circle() && whole).then(|| Self {
            centre: c.position().origin(),
            radius: c.x_radius(),
        }))
    }

    /// The point and the direction of the edge `e`'s curve at the share `s` of its interval.
    fn at(&self, k: &Kernel, b: &Brep, e: EdgeId, s: f64) -> Result<(Point3, Vec3)> {
        let interval = b.edge(e)?.interval;
        let values = match edge::curve(b, e)? {
            Some(curve) => curve.evaluate(k, interval.evaluate(s), 1, false, false)?,
            None => Vec::new(),
        };
        let or_centre = |i: usize, other: Vec3| values.get(i).copied().unwrap_or(other);
        Ok((or_centre(0, self.centre), or_centre(1, Vec3::ZERO)))
    }
}

/// The faces with a seam that ends at the vertex `v` of `rim`, each with its surface and that
/// surface turned about its axis so that the seam runs through `to`. `None` where another edge
/// ends at `v` too, no seam does, or a seam's surface is not one of revolution.
fn seams_through(
    k: &Kernel,
    b: &mut Brep,
    rim: EdgeId,
    v: VertexId,
    to: Point3,
) -> Result<Option<Vec<(FaceId, Surface, Surface)>>> {
    let mut others = vertex::edges(b, v, None)?;
    others.retain(|&e| e != rim);
    let from = vertex::point(b, v)?;
    let mut turns = Vec::new();
    for f in edge::faces(b, rim, None)? {
        for e in face4::edges(b, f, None, false, None)? {
            if !others.contains(&e)
                || edge::faces(b, e, None)?.as_slice() != [f]
                || !edge::is_seam(k, b, e)?
            {
                continue;
            }
            others.retain(|&other| other != e);
            let Some(own) = b.face(f)?.surface.clone() else {
                return Ok(None);
            };
            let Some(axis) = axis_of(&own) else {
                return Ok(None);
            };
            let (Some(was), Some(now)) = (angle_about(&axis, from), angle_about(&axis, to)) else {
                return Ok(None);
            };
            let turned = turned_by(k, &own, &axis, now - was)?;
            turns.push((f, own, turned));
        }
    }
    Ok((others.is_empty() && !turns.is_empty()).then_some(turns))
}

/// The placement a surface of revolution turns about, `None` for another surface.
fn axis_of(s: &Surface) -> Option<Axis2Placement> {
    match s.kind() {
        SurfaceKind::Cone(c) => Some(*c.rev().position()),
        SurfaceKind::Torus(t) => Some(*t.base().position()),
        SurfaceKind::Sphere(s) => Some(*s.base().position()),
        SurfaceKind::SurfOfRevolution(r) => Some(*r.position()),
        _ => None,
    }
}

/// The share of a closed edge at which its vertex lies clear of the law's corners: those inside
/// the edge at the shares `corners` (ascending), and the one where it closes. The quarter
/// farthest from them, where it lies at least half as far from them as any place does (see
/// the module on quarters); else the middle of the widest stretch between two of them.
fn smooth_place(corners: &[f64]) -> f64 {
    let mut ends = vec![0.0];
    ends.extend_from_slice(corners);
    ends.push(1.0);
    let clear = |at: f64| ends.iter().fold(1.0_f64, |c, e| c.min((at - e).abs()));
    let farthest = |best: f64, at: f64| if clear(at) > clear(best) { at } else { best };
    let middle = ends
        .windows(2)
        .filter_map(|w| match w {
            [a, z] => Some(a + (z - a) / 2.0),
            _ => None,
        })
        .fold(0.0, farthest);
    let quarter = [0.25, 0.5, 0.75].into_iter().fold(0.0, farthest);
    if clear(quarter) >= clear(middle) / 2.0 {
        quarter
    } else {
        middle
    }
}

#[cfg(test)]
mod tests {
    use super::smooth_place;

    /// The vertex goes to a quarter where one is clear of the corners, else to the middle of
    /// the widest stretch.
    #[test]
    fn the_vertex_goes_where_the_law_is_smooth() {
        // the closure alone: a half turn
        assert_eq!(smooth_place(&[]), 0.5);
        assert_eq!(smooth_place(&[0.5]), 0.25);
        assert_eq!(smooth_place(&[0.25, 0.75]), 0.5);
        // thirds: a half is 1/6 from both, as far as any place is
        assert_eq!(smooth_place(&[1.0 / 3.0, 2.0 / 3.0]), 0.5);
        // a corner on every quarter: the first eighth
        assert_eq!(smooth_place(&[0.25, 0.5, 0.75]), 0.125);
    }
}
