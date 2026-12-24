//! (not upstream) The tip of a face that a boolean closed within its tolerance, opened again up
//! to the point where the face's two edges touch.
//!
//! Upstream: none (tangency-labs/solidcraft#37331). A post as wide as the bar it stands on has
//! its foot run tangentially into the bar's rim: the top face T between the two narrows to
//! nothing at the tangent point P. Near P the rim and the foot are within the tolerance of each
//! other, and a vertex V of the foot on that stretch (the post's seam ends there) lies on the
//! rim too. The boolean then has the rim and the foot meet at V, and one edge S from V on to P
//! for both: T ends at V, and the wall W under the rim and the post's wall C meet along S. The
//! body is valid, each of its points within the tolerance of where it belongs, but its corner is
//! not where the two edges touch: at V they still cross at a small angle, and S, a smooth edge
//! no longer than the tolerance lets the two run together (0.02 on a radius of 10), is all that
//! lies between V and P. A blend of the rim and the foot is far wider than S and has to end past
//! it.
//!
//! | Rust                | What                                                          |
//! |---------------------|---------------------------------------------------------------|
//! | [`find_closed_tip`] | V, S, P and the two edges, read from two edges that meet at V  |
//! | [`open_closed_tip`] | S taken out, the two edges carried on along their own curves to P |
//!
//! Only what the body's own tolerances say is one place is changed: P must lie on both edges'
//! curves carried on (a line, a circle) within P's tolerance, S beside both pieces within the
//! larger of its own and V's, and the two curves must touch at P within the kernel's angular
//! tolerance. The two edges keep their curves' definitions; no point of the body moves by more
//! than those tolerances.
//!
//! Deviations: none (not a port). No recursion.

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::Ellipse;
use crate::curve::line::Line;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, PI};
use crate::topology::brep::p3;
use crate::topology::face::{p1 as face1, p3 as face3};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "topology::brep::closed_tip::open_closed_tip";

/// A face's tip closed within the tolerance (module docs).
#[derive(Debug, Clone)]
pub struct ClosedTip {
    /// V, where the face's two edges meet.
    pub at: VertexId,
    /// P, where their curves touch.
    pub end: VertexId,
    /// S, from V to P between the two edges' other faces.
    pub side: EdgeId,
    /// The two edges, each with its curve carried on to P.
    pub edges: [(EdgeId, Curve); 2],
    /// The face that ends at V, and the two that meet along S.
    pub faces: [FaceId; 3],
}

/// An edge's curve carried on past one of its ends.
struct CarriedOn {
    /// From the edge's other end to the foot of the point it was carried on to.
    curve: Curve,
    /// The piece past the edge's own end.
    piece: Curve,
    /// The unit tangent at the foot, back along the curve.
    back: Vec3,
}

/// The closed tip at vertex `at` between edges `e` and `n`, which both end there on one face
/// (module docs). `seams` are the edges at `at` to look past: seams, which bound nothing.
/// `None` where the third edge at `at` is not such an S.
///
/// # Errors
/// Those of the topology walks, the curve evaluation, the proof's cancellation and of making
/// the curves.
pub fn find_closed_tip(
    k: &Kernel,
    b: &Brep,
    at: VertexId,
    [e, n]: [EdgeId; 2],
    seams: &[EdgeId],
) -> Result<Option<ClosedTip>> {
    let mut side = None;
    for x in vertex::edges(b, at, None)? {
        if x == e || x == n || seams.contains(&x) {
            continue;
        }
        if side.replace(x).is_some() {
            return Ok(None);
        }
    }
    let Some(side) = side else {
        return Ok(None);
    };
    let (Some(end), Some(far_e), Some(far_n)) = (
        far_end(b, side, at)?,
        far_end(b, e, at)?,
        far_end(b, n, at)?,
    ) else {
        return Ok(None);
    };
    if far_e == end || far_n == end {
        return Ok(None);
    }
    let (on_e, on_n, on_s) = (
        edge::faces(b, e, None)?,
        edge::faces(b, n, None)?,
        edge::faces(b, side, None)?,
    );
    if on_e.len() != 2 || on_n.len() != 2 || on_s.len() != 2 {
        return Ok(None);
    }
    let Some(&tip) = on_e.iter().find(|f| on_n.contains(f)) else {
        return Ok(None);
    };
    let (Some(&wall), Some(&other)) = (
        on_e.iter().find(|&&f| f != tip),
        on_n.iter().find(|&&f| f != tip),
    ) else {
        return Ok(None);
    };
    if wall == other || !(on_s.contains(&wall) && on_s.contains(&other)) {
        return Ok(None);
    }
    let p = vertex::point(b, end)?;
    if std::env::var("TD").is_ok() { eprintln!("TD candidate {side:?} to {end:?} {p:?} kinds {:?} {:?}", edge::curve(b, e)?.map(|c| std::mem::discriminant(c.kind())), edge::curve(b, n)?.map(|c| std::mem::discriminant(c.kind()))); } // DIAG
    let (Some(ce), Some(cn)) = (
        carried_on(k, b, e, at, p, vertex::tolerance(b, end)?)?,
        carried_on(k, b, n, at, p, vertex::tolerance(b, end)?)?,
    ) else {
        return Ok(None);
    };
    if std::env::var("TD").is_ok() { eprintln!("TD carried on, backs {:?} {:?} tol side {:?} at {:?} end {:?}", ce.back, cn.back, edge::tolerance(b, side)?, vertex::tolerance(b, at)?, vertex::tolerance(b, end)?); } // DIAG
    if ce.back.dot(cn.back) < det::cos(k.tolerances.ang_tol_deg.to_radians()) {
        return Ok(None);
    }
    let Some(curve) = edge::curve(b, side)? else {
        return Ok(None);
    };
    let within = edge::tolerance(b, side)?.max(vertex::tolerance(b, at)?);
    for piece in [&ce.piece, &cn.piece] {
        if !curve.proved_near(
            k,
            &edge::interval(b, side)?,
            piece,
            &piece.natural_interval(),
            within,
            &[],
        )? {
            return Ok(None);
        }
    }
    Ok(Some(ClosedTip {
        at,
        end,
        side,
        edges: [(e, ce.curve), (n, cn.curve)],
        faces: [tip, wall, other],
    }))
}

/// `tip` opened: S squeezed into P, the two edges given their curves carried on to P and the UV
/// trim curves of the three faces made again, in one edit ([`p3::edit_brep`]). `tip` must have
/// been read from `b` as it is, but for seams moved off V since.
///
/// # Errors
/// [`SolidError::InvalidInput`] where V still has another edge than the three; those of the
/// steps. On an error the body is left as the failing step left it: the caller works on a copy.
pub fn open_closed_tip(k: &mut Kernel, b: &mut Brep, tip: ClosedTip) -> Result<()> {
    let ClosedTip {
        at,
        end,
        side,
        edges,
        faces,
    } = tip;
    let left = vertex::edges(b, at, None)?;
    if left.len() != 3
        || !left.contains(&side)
        || !edges.iter().all(|(e, _)| left.contains(e))
    {
        return Err(SolidError::invalid_input(
            OP,
            "the tip's vertex has other edges than the tip's three",
        ));
    }
    p3::edit_brep(k, b, |k, b, scope| {
        p3::squeeze_edge(k, b, scope.env, side, end)?;
        for (e, curve) in edges {
            edge::replace_3d_curve(b, e, Some(curve), scope.env)?;
        }
        for f in faces {
            face1::remove_uv_trim_curves_with_notifications(b, f, scope.env)?;
            face3::create_uv_trim_curves_notified(k, b, f, true, None, Some(&mut *scope.env))?;
        }
        Ok(())
    })
}

/// The end of edge `e` that is not `at`; `None` for a closed edge or one without both ends.
fn far_end(b: &Brep, e: EdgeId, at: VertexId) -> Result<Option<VertexId>> {
    Ok(match edge::start_end_vertices(b, e)? {
        (Some(s), Some(z)) if s != z => Some(if s == at { z } else { s }),
        _ => None,
    })
}

/// Edge `e`'s curve carried on past its end `at` to the foot of `p`. `None` for a curve that is
/// neither a line nor a circle, and where `p` is farther than `tol` from it or not past the end.
fn carried_on(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    at: VertexId,
    p: Point3,
    tol: f64,
) -> Result<Option<CarriedOn>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let past_start = edge::start_vertex(b, e)? == Some(at);
    let ends = [
        curve.evaluate_point(k, interval.min())?,
        curve.evaluate_point(k, interval.max())?,
    ];
    let [near, far] = if past_start {
        ends
    } else {
        let [s, z] = ends;
        [z, s]
    };
    // a curve from `from` to `to`, running as `e`'s does
    let ordered = |from: Point3, to: Point3| {
        if past_start {
            (to, from)
        } else {
            (from, to)
        }
    };
    match curve.kind() {
        CurveKind::Line(_) => {
            let Ok(along) = (near - far).unitize() else {
                return Ok(None);
            };
            let foot = far + along * (p - far).dot(along);
            if !((foot - near).dot(along) > 0.0 && foot.distance(p) <= tol) {
                return Ok(None);
            }
            let line = |(s, z): (Point3, Point3)| Line::create_line_segment(3, s, z, None);
            Ok(Some(CarriedOn {
                curve: Curve::from(line(ordered(far, foot))?),
                piece: Curve::from(line(ordered(near, foot))?),
                back: -along,
            }))
        }
        CurveKind::Ellipse(c) if c.is_circle() => {
            let centre = c.position().origin();
            let radius = c.x_radius();
            // the circle about its axis so that `e` runs from its far end to `at` with rising
            // angle
            let ends = curve.evaluate(k, interval.min(), 1, true, true)?;
            let [_, along, ..] = ends.as_slice() else {
                return Ok(None);
            };
            let along = if past_start { -*along } else { *along };
            let (px, py) = (c.position().x_axis(), c.position().y_axis());
            let start = curve.evaluate_point(k, interval.min())? - centre;
            let rising = px.cross(py).dot(start.cross(along)) > 0.0;
            let Ok(x) = (far - centre).unitize() else {
                return Ok(None);
            };
            let axis = if rising { px.cross(py) } else { py.cross(px) };
            let y = axis.cross(x);
            let angle = |q: Point3| {
                let d = q - centre;
                det::atan2(d.dot(y), d.dot(x)).rem_euclid(2.0 * PI) * (180.0 / PI)
            };
            let (to_near, to_foot) = (angle(near), angle(p));
            let (sin, cos) = det::sin_cos(to_foot * (PI / 180.0));
            let foot = centre + (x * cos + y * sin) * radius;
            if !(to_foot > to_near && foot.distance(p) <= tol) {
                return Ok(None);
            }
            // from angle `from` to `to`, running as `e`'s curve does: the other way round, the
            // angles are taken from the far end of the arc
            let arc = |from: f64, to: f64| -> Result<Curve> {
                let start = if past_start { to } else { from };
                let (sin, cos) = det::sin_cos(start * (PI / 180.0));
                let x0 = x * cos + y * sin;
                let turn = if past_start { -axis } else { axis };
                let c = Ellipse::create_canonical_circle(
                    k,
                    &Axis2Placement::new(centre, x0, turn.cross(x0)),
                    radius,
                    Some(&Extent1d::from_min_max(0.0, to - from)),
                    None,
                )?;
                Ok(Curve::from(c))
            };
            Ok(Some(CarriedOn {
                curve: arc(0.0, to_foot)?,
                piece: arc(to_near, to_foot)?,
                back: x * sin - y * cos,
            }))
        }
        _ => Ok(None),
    }
}
