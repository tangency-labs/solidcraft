//! (not upstream) A round narrower than the edge it takes off is known: the edge laid onto its
//! faces first.
//!
//! An imported edge can lie further from its faces than the body's tolerance. Its blend is
//! approximated to `TOL_FACTOR` times that distance, and every edge and vertex of the blend
//! carries it. On a closed edge between faces that turn little, a small round's two rails can
//! start closer to the edge's one vertex than those tolerances reach: both are then taken for
//! that vertex, the round has no width there, and the body it leaves is not a solid.
//!
//! | Rust               | What                                                        |
//! |--------------------|-------------------------------------------------------------|
//! | [`rails_meet_at`]  | whether a round of an edge is as narrow as that             |
//! | [`lay_on_faces`]   | the edge's curve made again where its two surfaces meet     |

use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::plane_height::three_planes_meet;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::math::CPoint;
use crate::query::api_queries::face_normal_at_vertex;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p2::ArenaNotifyState;
use crate::topology::edgeuse::{p1 as eu1, p3 as eu3};
use crate::topology::face::p2::outer_faceuse;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

use super::fillet_executive::p2::TOL_FACTOR;

const OP: &str = "blend::loose_edge";

/// The share of the body's tolerance the new curve lies within its surfaces.
const SHARE: f64 = 0.1;

/// The spans a curve starts with, and the most stations it may need.
const SPANS: usize = 16;
const MOST_STATIONS: usize = 4096;

/// Whether `v` ends the edge `e` and no other.
fn ends_only(b: &Brep, v: VertexId, e: EdgeId) -> Result<bool> {
    Ok(vertex::edges(b, v, None)?.iter().all(|&x| x == e))
}

/// Whether both rails of a round of `radius` along `e`, a closed edge with a vertex of its own,
/// start within reach of that vertex: the blend's tolerance (as
/// [`super::fillet_executive::p2`] takes it from how far the edge lies from its faces) and the
/// vertex's own. `false` for every other edge, and for one known to the body's tolerance.
///
/// # Errors
/// Those of the topology, the gaps and the normals.
pub fn rails_meet_at(k: &Kernel, b: &mut Brep, e: EdgeId, radius: f64) -> Result<bool> {
    let body = b.tolerance();
    let own = edge::tolerance(b, e)?;
    let (Some(v), Some(end)) = edge::start_end_vertices(b, e)? else {
        return Ok(false);
    };
    if v != end || own <= body || !ends_only(b, v, e)? {
        return Ok(false);
    }
    let &[f, g] = edge::faces(b, e, None)?.as_slice() else {
        return Ok(false);
    };
    let known = eu3::fit_tolerance(k, b, e)?;
    if f == g || known <= body {
        return Ok(false);
    }
    let mut gap = 0.0_f64;
    for eu in b.edge(e)?.edgeuses.clone() {
        if let Some(found) = eu1::max_edge_face_gap(k, b, eu, false)? {
            gap = gap.max(found.gap_3d);
        }
    }
    if gap <= body {
        return Ok(false);
    }
    let (Some(fu), Some(gu)) = (outer_faceuse(b, f)?, outer_faceuse(b, g)?) else {
        return Ok(false);
    };
    let n = face_normal_at_vertex(k, b, v, f, fu)?.value;
    let m = face_normal_at_vertex(k, b, v, g, gu)?.value;
    // the setback on the faces' tangent planes, `radius tan(turn / 2)`
    let cos = n.dot(m);
    let setback = radius * ((1.0 - cos).max(0.0) / (1.0 + cos).max(f64::MIN_POSITIVE)).sqrt();
    Ok(setback <= TOL_FACTOR * gap.min(known) + own.max(b.vertex(v)?.tolerance))
}

/// One of the edge's two surfaces, and where on it the last point fell.
struct Side {
    surface: Surface,
    domain: Extent2d,
    near: Option<Point2>,
}

impl Side {
    /// The foot of `p` and its distance.
    fn foot(&mut self, k: &Kernel, p: Point3) -> Result<Option<(Point2, f64)>> {
        let options = DropPointOptions {
            guess_uv: self.near,
            ..DropPointOptions::default()
        };
        let drop = self
            .surface
            .drop_point::<NoObject>(k, p, &self.domain, &options)?;
        if !drop.success {
            return Ok(None);
        }
        self.near = Some(drop.result_uv);
        Ok(Some((drop.result_uv, drop.gap)))
    }

    /// The tangent plane at the foot of `p` (unit normal, height), and the foot's distance.
    fn plane(&mut self, k: &Kernel, p: Point3) -> Result<Option<((Vec3, f64), f64)>> {
        let Some((uv, gap)) = self.foot(k, p)? else {
            return Ok(None);
        };
        let d = self
            .surface
            .evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
        let at = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
        let (Some(foot), Some(su), Some(sv)) = (at(0, 0), at(1, 0), at(0, 1)) else {
            return Ok(None);
        };
        Ok(su.cross(sv).unitize().ok().map(|n| ((n, n.dot(foot)), gap)))
    }
}

/// A point of the new curve and its derivative there.
#[derive(Clone, Copy)]
struct Station {
    t: f64,
    at: Point3,
    d: Vec3,
}

/// Where both surfaces meet the plane across `curve` at `t`, within a tenth of `fine`; `None`
/// where they do not within `room` of the curve, or run along each other.
fn station(
    k: &Kernel,
    sides: &mut [Side; 2],
    curve: &Curve,
    t: f64,
    fine: f64,
    room: f64,
) -> Result<Option<Station>> {
    let given = curve.evaluate(k, t, 1, true, true)?;
    let (Some(&from), Some(&d)) = (given.first(), given.get(1)) else {
        return Ok(None);
    };
    let Ok(along) = d.unitize() else {
        return Ok(None);
    };
    let [first, second] = sides;
    let mut at = from;
    for _ in 0..8 {
        let (Some((a, off_a)), Some((b, off_b))) = (first.plane(k, at)?, second.plane(k, at)?)
        else {
            return Ok(None);
        };
        if off_a.max(off_b) <= 0.1 * fine {
            let Ok(way) = a.0.cross(b.0).unitize() else {
                return Ok(None);
            };
            let share = way.dot(along);
            return Ok((share.abs() > 0.5).then(|| Station {
                t,
                at,
                d: way * (d.length() / share),
            }));
        }
        match three_planes_meet([a, b, (along, along.dot(from))]) {
            Some(next) if next.distance(from) <= room => at = next,
            _ => return Ok(None),
        }
    }
    Ok(None)
}

/// Whether the cubic between two stations lies within `fine` of both surfaces at its quarters.
fn lies_on_both(
    k: &Kernel,
    sides: &mut [Side; 2],
    from: &Station,
    to: &Station,
    fine: f64,
) -> Result<bool> {
    let h = to.t - from.t;
    for s in [0.25, 0.5, 0.75] {
        let r = 1.0 - s;
        let p = from.at * (r * r * (1.0 + 2.0 * s))
            + from.d * (h * s * r * r)
            + to.at * (s * s * (1.0 + 2.0 * r))
            - to.d * (h * s * s * r);
        for side in sides.iter_mut() {
            if side
                .foot(k, p)?
                .is_none_or(|(_, gap)| gap.is_nan() || gap > fine)
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The cubic through `stations` with their derivatives, each inner knot twice.
fn through(stations: &[Station]) -> Result<Curve> {
    let few = || SolidError::invalid_input(OP, "a curve through fewer than two points");
    let (first, last) = (
        stations.first().ok_or_else(few)?,
        stations.last().ok_or_else(few)?,
    );
    let mut points = vec![CPoint::from_point(first.at)];
    let mut knots = vec![first.t; 2];
    for s in stations {
        knots.extend([s.t; 2]);
    }
    knots.extend([last.t; 2]);
    for pair in stations.windows(2) {
        let [a, b] = pair else { continue };
        let third = (b.t - a.t) / 3.0;
        points.push(CPoint::from_point(a.at + a.d * third));
        points.push(CPoint::from_point(b.at - b.d * third));
    }
    points.push(CPoint::from_point(last.at));
    BSplineCurve::from_data(3, points.len() - 1, knots.len() - 1, 3, &points, &knots)
        .map(Curve::from)
}

/// The curve of `e` over `ivl` made again where the surfaces of `sides` meet, within `fine` of
/// both; `None` where that is not found.
fn laid(
    k: &Kernel,
    sides: &mut [Side; 2],
    curve: &Curve,
    ivl: &Extent1d,
    closed: bool,
    [fine, room]: [f64; 2],
) -> Result<Option<Vec<Station>>> {
    let mut ahead = Vec::with_capacity(SPANS + 1);
    for i in 0..=SPANS {
        let t = ivl.evaluate(i as f64 / SPANS as f64);
        match station(k, sides, curve, t, fine, room)? {
            Some(s) => ahead.push(s),
            None => return Ok(None),
        }
    }
    if closed {
        if let [first, .., last] = ahead.as_mut_slice() {
            last.at = first.at;
        }
    }
    ahead.reverse();
    let mut done: Vec<Station> = ahead.pop().into_iter().collect();
    while let (Some(&from), Some(&to)) = (done.last(), ahead.last()) {
        k.check_cancelled(OP)?;
        if lies_on_both(k, sides, &from, &to, fine)? {
            done.push(to);
            ahead.pop();
            continue;
        }
        if done.len() + ahead.len() >= MOST_STATIONS {
            return Ok(None);
        }
        match station(k, sides, curve, 0.5 * (from.t + to.t), fine, room)? {
            Some(s) => ahead.push(s),
            None => return Ok(None),
        }
    }
    Ok(Some(done))
}

/// Gives `e` the curve where its two faces' surfaces meet beside its own, within a tenth of the
/// body's tolerance of both, and that tolerance, its vertex too where that ends no other edge.
/// The ends stay where they are. `false`, with nothing changed, where the edge has not two faces,
/// its ends are not on both surfaces, or no such curve is found.
///
/// # Errors
/// Those of the evaluations, the drops and the edit.
pub fn lay_on_faces(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    crate::profile::profile_scope!(k, "blend::loose_edge::lay_on_faces");
    let body = b.tolerance();
    let (fine, room) = (SHARE * body, 10.0 * edge::tolerance(b, e)?);
    let &[f, g] = edge::faces(b, e, None)?.as_slice() else {
        return Ok(false);
    };
    let (Some(start), Some(end)) = edge::start_end_vertices(b, e)? else {
        return Ok(false);
    };
    let side = |f: FaceId| -> Result<Option<Side>> {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(None);
        };
        Ok(Some(Side {
            surface: surface.clone_for_evaluation()?,
            domain: surface.natural_uv_domain_with_nurb(k)?,
            near: None,
        }))
    };
    let (Some(first), Some(second), Some(curve)) = (side(f)?, side(g)?, edge::curve(b, e)?) else {
        return Ok(false);
    };
    let ivl = edge::interval(b, e)?;
    let mut sides = [first, second];
    let Some(stations) = laid(k, &mut sides, curve, &ivl, start == end, [fine, room])? else {
        return Ok(false);
    };
    for (s, v) in [(stations.first(), start), (stations.last(), end)] {
        let point = b.vertex(v)?.point;
        if s.is_none_or(|s| s.at.distance(point) > fine) {
            return Ok(false);
        }
    }
    let curve = through(&stations)?;
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let set = put(b, e, curve, body);
    b.set_editing_enabled(editing);
    set.map(|()| true)
}

/// Gives `e` the curve `curve` over its natural interval and the tolerance `tol`, its vertices
/// too where they end no other edge.
fn put(b: &mut Brep, e: EdgeId, curve: Curve, tol: f64) -> Result<()> {
    let mut state = ArenaNotifyState::new(b);
    edge::replace_3d_curve(b, e, Some(curve), &mut state.env(None))?;
    edge::set_tolerance(b, e, tol, false, false)?;
    let (start, end) = edge::start_end_vertices(b, e)?;
    for v in [start, end].into_iter().flatten() {
        if ends_only(b, v, e)? {
            vertex::set_tolerance(b, v, tol, false, false)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cylinder's rim given as a cubic of 16 spans, 6e-4 mm off the wall between them, comes
    /// back onto the wall and the cap, with its ends where they were.
    #[test]
    fn a_rim_off_its_wall_is_laid_on_it() {
        let mut k = Kernel::default();
        let (radius, height) = (10.0, 5.0);
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, Vec3::ZERO, radius, height)
                .unwrap();
        let rim = b
            .edge_list()
            .to_vec()
            .into_iter()
            .find(|&e| {
                let (start, end) = edge::start_end_vertices(&b, e).unwrap();
                start == end && edge::faces(&b, e, None).unwrap().len() == 2
            })
            .unwrap();
        let ivl = edge::interval(&b, rim).unwrap();
        let circle = edge::curve(&b, rim).unwrap().unwrap();
        let coarse: Vec<Station> = (0..=16)
            .map(|i| {
                let t = ivl.evaluate(f64::from(i) / 16.0);
                let p = circle.evaluate(&k, t, 1, true, true).unwrap();
                Station {
                    t,
                    at: p[0],
                    d: p[1],
                }
            })
            .collect();
        let off = |b: &Brep| {
            let curve = edge::curve(b, rim).unwrap().unwrap();
            (0..=500).fold(0.0_f64, |most, i| {
                let p = curve
                    .evaluate_point(&k, ivl.evaluate(f64::from(i) / 500.0))
                    .unwrap();
                let z = p.z.abs().min((p.z - height).abs());
                most.max((Vec3::new(p.x, p.y, 0.0).length() - radius).abs())
                    .max(z)
            })
        };
        b.set_editing_enabled(true);
        put(&mut b, rim, through(&coarse).unwrap(), 2e-3).unwrap();
        assert!(off(&b) > 1e-4, "{}", off(&b));
        assert!(lay_on_faces(&k, &mut b, rim).unwrap());
        assert!(off(&b) <= b.tolerance(), "{}", off(&b));
        assert_eq!(edge::tolerance(&b, rim).unwrap(), b.tolerance());
        assert_eq!(edge::interval(&b, rim).unwrap(), ivl);
    }
}
