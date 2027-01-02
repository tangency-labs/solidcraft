//! At a vertex where edges meet: the direction an edge leaves it in, how far one edge turns
//! from running straight on into another there, whether an edge is convex there, which side of the
//! faces beside an edge a point off it is on, where an edge
//! continued past its end goes against a face beside it, and where a crease closes. The
//! measures a tangent-chain walk (and a sheet's extension past a corner) takes at each vertex.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust          | Upstream |
//! |---------------|----------|
//! | [`leaving`], [`leaving_derivative`] | (none) |
//! | [`turn_at`]   | (none)   |
//! | [`convex_at`], `convex_along` | (none) |
//! | [`material_off`] | (none) |
//! | [`past_corner`] | (none) |
//! | [`crease_closings`] | (none) |
//! | [`cylinders_touch`] | (none) |
//! | [`joint_turn`] | (none)  |
//! | [`turn_to_parallel`] | (none) |
//!
//! Deviations: no upstream counterpart.

use crate::blend::fillet_section::interval::Ivl;
use crate::error::{Result, SolidError, SM_FALSE, SM_TRUE};
use crate::geom::certified::unit;
use crate::geom::geom_utility::p1::line_point_distance;
use crate::geom::interval_vector::{cross as cross_ivl, dot as dot_ivl, norm as norm_ivl};
use crate::geom::vector2d::Vec2;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Vec3, PI};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::UNIT;
use crate::query::tangent_edge::face_use_normal;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "query::edge_turn";

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// Edge `e`'s parameter at its end `v`, and whether `v` is its start; `None` for a closed
/// edge (both ends `v`).
fn end_at(b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<(f64, bool)>> {
    let start = edge::start_vertex(b, e)?;
    let end = edge::end_vertex(b, e)?;
    if start == end {
        return Ok(None);
    }
    let ivl = edge::interval(b, e)?;
    if start == Some(v) {
        Ok(Some((ivl.min(), true)))
    } else if end == Some(v) {
        Ok(Some((ivl.max(), false)))
    } else {
        Err(invalid("a vertex that is not an end of the edge"))
    }
}

/// The derivative of edge `e`'s curve at its start (`at_start`) or its end, taken from inside
/// the edge and turned to point away from that end (not unit): the one evaluation every
/// "direction an edge leaves its vertex in" uses ([`leaving`], the mixed corner's). `None` for
/// an edge without curve.
///
/// Inside the edge is one-sided: `from_left` selects the half-open span `[U_i, U_(i+1))`
/// ([`crate::nurbs::knots::Side::Left`]), the one above a knot, so it is taken at the start
/// and not at the end, where the span below is. Across a knot where the curve kinks, the
/// other side would read the neighbouring segment's tangent.
///
/// # Errors
///
/// Those of the evaluation; [`SolidError::InvalidInput`] for an evaluation without its first
/// derivative.
pub fn leaving_derivative(k: &Kernel, b: &Brep, e: EdgeId, at_start: bool) -> Result<Option<Vec3>> {
    match leaving_tangent(k, b, e, at_start)? {
        Leaving::NoCurve => Ok(None),
        Leaving::NoTangent => Err(invalid("a curve's evaluation without its tangent")),
        Leaving::Tangent(d) => Ok(Some(d)),
    }
}

/// What [`leaving_derivative`]'s evaluation found, for a caller that names each case in its
/// own refusals (the mixed corner's typed errors).
pub enum Leaving {
    /// The edge has no curve.
    NoCurve,
    /// The curve's evaluation came back without its first derivative.
    NoTangent,
    /// The derivative inside the edge, turned away from the vertex.
    Tangent(Vec3),
}

/// [`leaving_derivative`], each case named ([`Leaving`]).
///
/// # Errors
///
/// Those of the evaluation.
pub fn leaving_tangent(k: &Kernel, b: &Brep, e: EdgeId, at_start: bool) -> Result<Leaving> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(Leaving::NoCurve);
    };
    let ivl = edge::interval(b, e)?;
    let t = if at_start { ivl.min() } else { ivl.max() };
    let d = curve.evaluate(k, t, 1, at_start, true)?;
    let Some(&tangent) = d.get(1) else {
        return Ok(Leaving::NoTangent);
    };
    Ok(Leaving::Tangent(if at_start { tangent } else { -tangent }))
}

/// The unit direction edge `e` leaves its end `v` in: its curve's tangent there from inside
/// the edge ([`leaving_derivative`]), turned to point away from `v`. `None` for a closed edge
/// (which end is meant is not said; the mixed corner takes the start), an edge without curve,
/// or a tangent of no length.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a vertex that is not an end of `e`; those of the
/// evaluation.
pub fn leaving(k: &Kernel, b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<Vec3>> {
    let Some((_, at_start)) = end_at(b, e, v)? else {
        return Ok(None);
    };
    let Some(d) = leaving_derivative(k, b, e, at_start)? else {
        return Ok(None);
    };
    Ok(d.unitize().ok())
}

/// How far (radians, 0 to pi) edge `f` turns at their shared end `v` from running straight on
/// from edge `e`: the angle between the direction `e` arrives at `v` in and the one `f` leaves
/// it in. 0 where `f` continues `e` tangentially. `None` where either direction is undefined
/// ([`leaving`]).
///
/// # Errors
///
/// Those of [`leaving`].
pub fn turn_at(k: &Kernel, b: &Brep, e: EdgeId, f: EdgeId, v: VertexId) -> Result<Option<f64>> {
    let (Some(arrives), Some(leaves)) = (leaving(k, b, e, v)?, leaving(k, b, f, v)?) else {
        return Ok(None);
    };
    let arrives = arrives * -1.0;
    Ok(Some(det::atan2(
        arrives.cross(leaves).length(),
        arrives.dot(leaves),
    )))
}

/// Edge `e`'s use on the material's side and its radial partner: their face uses bound the
/// material, and their normals point into it (the primary edge use may be on the void's, whose
/// normals point out). `None` for an edge with no use on a material region's side.
fn material_edgeuses(b: &Brep, e: EdgeId) -> Result<Option<(EdgeuseId, EdgeuseId)>> {
    for eu in edge::edgeuses(b, e, None, None)? {
        let Some(fu) = eu1::faceuse(b, eu)? else {
            continue;
        };
        if let Some(r) = eu1::faceuse_region(b, fu)? {
            if b.region(r)?.is_void() == 0 {
                return Ok(eu1::radial(b, eu)?.map(|radial| (eu, radial)));
            }
        }
    }
    Ok(None)
}

/// Whether `point` lies in the material, where the point of the whole body nearest to it is edge
/// `e`'s at parameter `t`. A point square off an edge at its nearest point lies in the cone of the
/// two faces' normals there, all of them out of the material or all into it, so its side is that
/// of the normals' middle. `None` for an edge not between two faces that each have the material on
/// one side and a void on the other, faces folded onto each other there (their normals have no
/// middle), a point no further off than the edge's tolerance, which the faces may pass it by,
/// one not square off the edge, as past its end, where the faces of the vertex count, and one
/// outside that cone, whose nearest point is not this one.
///
/// # Errors
///
/// Those of the topology queries and the evaluations.
pub fn material_off(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    t: f64,
    point: Vec3,
) -> Result<Option<bool>> {
    /// The cosine left for the rounding of the nearest point and the normals.
    const ROUNDING: f64 = 1e-3;
    // one side of the face of an edge use material and the other void
    let parts = |b: &Brep, eu: EdgeuseId| -> Result<bool> {
        let Some(f) = eu1::face(b, eu)? else {
            return Ok(false);
        };
        let [Some(up), Some(down)] = crate::topology::face::p2::face_side_regions(b, f)? else {
            return Ok(false);
        };
        let sides = [b.region(up)?.is_void(), b.region(down)?.is_void()];
        Ok(sides.contains(&SM_FALSE) && sides.contains(&SM_TRUE))
    };
    if !edge::is_manifold(b, e)? || eu1::edge_is_lamina(b, e)? {
        return Ok(None);
    }
    let Some((eu0, eu_r)) = material_edgeuses(b, e)? else {
        return Ok(None);
    };
    if !(parts(b, eu0)? && parts(b, eu_r)?) {
        return Ok(None);
    }
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let at = curve.evaluate(k, t, 1, true, true)?;
    let (Some(&foot), Some(&tangent)) = (at.first(), at.get(1)) else {
        return Ok(None);
    };
    let off = point - foot;
    let square = off.dot(tangent).abs() <= ROUNDING * off.length() * tangent.length();
    if !square || off.length() <= edge::tolerance(b, e)? {
        return Ok(None);
    }
    let (Some(na), Some(nc)) = (
        face_use_normal(k, b, eu0, t)?,
        face_use_normal(k, b, eu_r, t)?,
    ) else {
        return Ok(None);
    };
    let unit = |n: [Ivl; 3]| Vec3::new(n[0].mid(), n[1].mid(), n[2].mid()).unitize();
    // into the material; the length is twice the cosine of half the angle between the normals,
    // the widest a point of their cone is from their middle
    let middle = unit(na)? + unit(nc)?;
    let widest = (middle.length() / 2.0 - ROUNDING).max(ROUNDING);
    let along = off.dot(middle) / (off.length() * middle.length());
    Ok(if along >= widest {
        Some(true)
    } else if along <= -widest {
        Some(false)
    } else {
        None
    })
}

/// Whether edge `e` is convex at its end `v` (its faces meet at less than 180 degrees inside
/// the material there): the direction from the edge into its second face, square to it,
/// points along its first face's inward normal (the face use normals of the edge use on the
/// material's side, its face use's region not void, and of its radial partner, which point
/// into the material). `None` for an edge not between two face uses, a closed edge, an edge
/// with no edge use on a material region's side, faces not proved to part by more than
/// `smooth` radians (in `(0, pi / 2)`) there, or a side not proved apart from 0: tangent
/// faces have no convexity. The faces of a stored body are tangent only to the rounding of
/// its pcurves, so the sign of the side alone, past the arithmetic's rounding, can still be
/// that noise; the caller's smooth angle (the one its chain joins edges by) says when the
/// faces count as tangent. So `None` means: tangent within the angle asked, or not
/// decidable. The normals are enclosed (`query::tangent_edge`'s `F`); the
/// edge's tangent is taken as its evaluator gives it, and the evaluator's binormal only fixes
/// the sense of the direction into the second face.
///
/// Two ported convexity tests stay beside it, each with upstream's numerics:
/// [`crate::topology::edgeuse::p2::is_convex_radial_sector`] (`IsConvexRadialSector`) decides
/// a whole edge from samples along it with a degree tolerance, and the blend corner's
/// `continuing_edges` compares convexity by its port's rule. This one is a certified answer
/// at one vertex, and says `None` where the faces are tangent rather than guess a side.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a vertex that is not an end of `e` or a smooth angle out
/// of range; those of the evaluations.
pub fn convex_at(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    v: VertexId,
    smooth: f64,
) -> Result<Option<bool>> {
    if !(smooth > 0.0 && smooth < std::f64::consts::FRAC_PI_2) {
        return Err(invalid("a smooth angle not in (0, pi / 2)"));
    }
    if !edge::is_manifold(b, e)? || eu1::edge_is_lamina(b, e)? {
        return Ok(None);
    }
    let Some((t, _)) = end_at(b, e, v)? else {
        return Ok(None);
    };
    convex_there(k, b, e, t, smooth)
}

/// Whether edge `e`, closed or not, is convex ([`convex_at`]) at each quarter of the way along
/// it; `None` where one of the three is not decided or they differ. Two planar faces meet at one
/// angle all along their edge; beside a curved face the three say what the edge does there, not
/// between them.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a smooth angle out of range; those of the evaluations.
pub(crate) fn convex_along(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    smooth: f64,
) -> Result<Option<bool>> {
    if !(smooth > 0.0 && smooth < std::f64::consts::FRAC_PI_2) {
        return Err(invalid("a smooth angle not in (0, pi / 2)"));
    }
    if !edge::is_manifold(b, e)? || eu1::edge_is_lamina(b, e)? {
        return Ok(None);
    }
    let ivl = edge::interval(b, e)?;
    let mut all = None;
    for part in [0.25, 0.5, 0.75] {
        let t = ivl.min() + (ivl.max() - ivl.min()) * part;
        let here = convex_there(k, b, e, t, smooth)?;
        if here.is_none() || all.is_some_and(|have| Some(have) != here) {
            return Ok(None);
        }
        all = here;
    }
    Ok(all)
}

/// [`convex_at`] at parameter `t` of `e`, an edge between two face uses, for a `smooth` in range.
fn convex_there(k: &Kernel, b: &mut Brep, e: EdgeId, t: f64, smooth: f64) -> Result<Option<bool>> {
    let Some((eu0, eu_r)) = material_edgeuses(b, e)? else {
        return Ok(None);
    };
    // the two face use normals, enclosed (positive multiples of the unit normals, into the
    // material on this side)
    let (Some(na), Some(nc)) = (
        face_use_normal(k, b, eu0, t)?,
        face_use_normal(k, b, eu_r, t)?,
    ) else {
        return Ok(None);
    };
    // faces within `smooth` of each other: tangent, no convexity. They part by more only where
    // a dot product of at most 0 or |na x nc| > tan(smooth) (na . nc) is proved (the tangent
    // within 2 ulps, and the product one rounding: 8 u more)
    let (c, d) = (norm_ivl(cross_ivl(na, nc)), dot_ivl(na, nc));
    let parted = d.hi <= 0.0 || c.lo > det::tan(smooth) * (1.0 + 8.0 * UNIT) * d.hi;
    if !parted {
        return Ok(None);
    }
    // the direction from the edge into the second face, square to it: its normal across the
    // edge's tangent, turned to the evaluator's binormal (which only fixes its sense)
    let options = BinormalOptions::default();
    let second = evaluate_binormal(k, b, eu_r, t, false, &options)?;
    let tangent = [second.tangent.x, second.tangent.y, second.tangent.z].map(Ivl::from);
    let mut into = cross_ivl(nc, tangent);
    let along = into[0].mid() * second.binormal.x
        + into[1].mid() * second.binormal.y
        + into[2].mid() * second.binormal.z;
    if along < 0.0 {
        into = into.map(|x| Ivl::from(0.0) - x);
    }
    let side = dot_ivl(into, na);
    // tangent faces there: the enclosure holds 0, no convexity
    if side.lo <= 0.0 && side.hi >= 0.0 {
        return Ok(None);
    }
    Ok(Some(side.lo > 0.0))
}

/// Where an edge continued straight on past its end goes, against the faces round that end
/// ([`past_corner`]). Ordered from the best answer to the worst: a fan of faces answers with its
/// worst face's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PastCorner {
    /// Out of every face round the vertex: each either turns a corner of less than a straight
    /// angle away from the edge's line or leaves the line's direction out of its tangent plane,
    /// both by more than the caller's angle.
    Leaves,
    /// Along an edge of a face round the vertex (the continuation within the caller's angle of
    /// it), or a corner the test can't read (a face with other than two edges at the vertex, a
    /// direction undefined there): neither out nor in is proved.
    Along,
    /// Into a face round the vertex: the continuation lies in its tangent plane and inside its
    /// corner there (a re-entrant corner, or a face the vertex lies on the side of), by more
    /// than the caller's angle.
    Enters,
}

/// Where edge `side` of face `face`, continued straight on past its end `v`, goes against every
/// other face round `v` ([`PastCorner`], the worst of them).
///
/// The continuation leaves `v` along `q`, the opposite of the direction `side` leaves `v` in
/// ([`leaving`], one-sided from inside the edge). A face `h` round `v` whose unit normal there
/// is more than `straight` (radians, in `(0, pi / 2)`) from square to `q` (`|q . n| > sin
/// straight`) is left at once: the continuation crosses out of its tangent plane, as a strip's
/// side leaves a strip standing at an angle beside it. Otherwise `h`'s corner at `v` is read
/// from its two edges there, `a` and `c`: in the frame of `a`'s one-sided leaving direction
/// `t` and the direction `w = n x t` into `h` (on the side of `a` the face lies on: `a`'s edge
/// use's tangent from inside the edge, turned about `n` the way the edge use's binormal on `h`
/// turns its own; a tangent evaluated at a C0 knot may read the span beyond), the corner spans the angles from 0 to `c`'s angle `C` in `(0, 2 pi)`, and `q`
/// at angle `Q` lies inside it when `straight < Q < C - straight`, along an edge of it within
/// `straight` of 0 or of `C`, else outside. The directions are taken at `v` only: this says
/// where the continuation starts out, not whether a curved face comes back across it further
/// on, nor whether the face grown past `v` crosses another face.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `straight` angle out of range, a vertex that is not an
/// end of `side`, or a `side` that does not bound `face`; those of the evaluations.
pub fn past_corner(
    k: &Kernel,
    b: &mut Brep,
    side: EdgeId,
    face: FaceId,
    v: VertexId,
    straight: f64,
) -> Result<PastCorner> {
    if !(straight > 0.0 && straight < std::f64::consts::FRAC_PI_2) {
        return Err(invalid("a straight angle not in (0, pi / 2)"));
    }
    if !edge::faces(b, side, None)?.contains(&face) {
        return Err(invalid("an edge that does not bound the face"));
    }
    // A closed side (its one vertex at both ends) has no corner to run past: checked to be that
    // vertex first, as an open side's ends are.
    let start = edge::start_vertex(b, side)?;
    if start == edge::end_vertex(b, side)? {
        if start != Some(v) {
            return Err(invalid("a vertex that is not an end of the edge"));
        }
        return Ok(PastCorner::Along);
    }
    end_at(b, side, v)?;
    let Some(back) = leaving(k, b, side, v)? else {
        return Ok(PastCorner::Along);
    };
    let q = back * -1.0;
    let mut round = Vec::new();
    for x in vertex::edges(b, v, None)? {
        for h in edge::faces(b, x, None)? {
            if h != face && !round.contains(&h) {
                round.push(h);
            }
        }
    }
    let margin = det::sin(straight);
    let mut worst = PastCorner::Leaves;
    for h in round {
        k.check_cancelled(OP)?;
        let here = match corner_of(k, b, h, v)? {
            None => PastCorner::Along,
            Some(c) if q.dot(c.normal).abs() > margin => PastCorner::Leaves,
            Some(c) => c.holds(q, straight),
        };
        worst = worst.max(here);
    }
    Ok(worst)
}

/// A face's corner at a vertex ([`corner_of`]): its unit normal there, and in the frame of its
/// first edge's leaving direction `along` and the direction `into` the face square to it, the
/// angle its second edge leaves at, in `(0, 2 pi)`.
struct Corner {
    normal: Vec3,
    along: Vec3,
    into: Vec3,
    turn: f64,
}

impl Corner {
    /// Where direction `q` (near the face's tangent plane) lies against the corner, decided past
    /// `straight` radians of its edges.
    fn holds(&self, q: Vec3, straight: f64) -> PastCorner {
        let mut at = det::atan2(q.dot(self.into), q.dot(self.along));
        if at < 0.0 {
            at += 2.0 * PI;
        }
        let near_edge =
            at <= straight || at >= 2.0 * PI - straight || (at - self.turn).abs() <= straight;
        if near_edge {
            PastCorner::Along
        } else if at < self.turn {
            PastCorner::Enters
        } else {
            PastCorner::Leaves
        }
    }
}

/// Face `h`'s corner at vertex `v` ([`Corner`]); `None` where `h` has other than two edges at
/// `v` (a seam, a pole), an edge there is closed, or a direction or the normal is undefined.
fn corner_of(k: &Kernel, b: &mut Brep, h: FaceId, v: VertexId) -> Result<Option<Corner>> {
    let edges = vertex::edges(b, v, Some(h))?;
    let [a, c] = *edges.as_slice() else {
        return Ok(None);
    };
    let Some((t, at_start)) = end_at(b, a, v)? else {
        return Ok(None);
    };
    let mut on_face = None;
    for eu in edge::edgeuses(b, a, None, None)? {
        if eu1::face(b, eu)? == Some(h) {
            on_face = Some(eu);
            break;
        }
    }
    let Some(eu) = on_face else {
        return Ok(None);
    };
    let (Some(along), Some(other)) = (leaving(k, b, a, v)?, leaving(k, b, c, v)?) else {
        return Ok(None);
    };
    // The side of `a` the face lies on: the binormal is the edge use's tangent turned about the
    // face use normal, one way or the other as the face use goes; which way is read from the
    // evaluation's own three directions. The tangent there is taken from one side of `t`, and at
    // a knot where `a`'s curve kinks (a trimmed edge ending on it) that is the span past the
    // edge: so the turn is applied to the edge use's tangent from inside the edge (`along`, the
    // way the use runs), never compared with the evaluator's.
    let options = BinormalOptions::default();
    let eval = evaluate_binormal(k, b, eu, t, false, &options)?;
    let Ok(normal) = eval.face_normal.unitize() else {
        return Ok(None);
    };
    let turned = eval.face_normal.cross(eval.tangent).dot(eval.binormal);
    if !turned.is_finite() || turned.abs() <= 0.0 {
        return Ok(None);
    }
    // The use runs away from `v` where the edge starts there and the use goes with the edge, or
    // the edge ends there and the use goes against it.
    let away = at_start == (eu1::orientation(b, eu)? != OrientType::Opposite);
    let use_tangent = if away { along } else { along * -1.0 };
    let Ok(mut into) = normal.cross(use_tangent).unitize() else {
        return Ok(None);
    };
    if turned < 0.0 {
        into *= -1.0;
    }
    let mut turn = det::atan2(other.dot(into), other.dot(along));
    if turn < 0.0 {
        turn += 2.0 * PI;
    }
    Ok(Some(Corner {
        normal,
        along,
        into,
        turn,
    }))
}

/// Whether the two faces of edge `e` have normals within `angle` radians of one line at its
/// parameter `t`, either way round (`|F_a x F_c| <= tan(angle) |F_a . F_c|`, the face use normals
/// of its two uses there, from the middles of their enclosures). `None` for an edge not between
/// two face uses, or where a normal is not proved non-zero; an error the kernel gives for a
/// normal is `None` too, but a cancel.
///
/// # Errors
///
/// [`SolidError::Cancelled`] (and running out of fuel) from the evaluations; those of the
/// topology walks.
fn faces_touch(k: &Kernel, b: &mut Brep, e: EdgeId, t: f64, angle: f64) -> Result<Option<bool>> {
    if !edge::is_manifold(b, e)? || eu1::edge_is_lamina(b, e)? {
        return Ok(None);
    }
    let Some(eu0) = eu1::primary_edgeuse(b, e)? else {
        return Ok(None);
    };
    let Some(eu_r) = eu1::radial(b, eu0)? else {
        return Ok(None);
    };
    let normal = |b: &mut Brep, eu| match face_use_normal(k, b, eu, t) {
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
        Ok(n) => Ok(n),
    };
    let (Some(na), Some(nc)) = (normal(b, eu0)?, normal(b, eu_r)?) else {
        return Ok(None);
    };
    let (c, d) = (norm_ivl(cross_ivl(na, nc)).mid(), dot_ivl(na, nc).mid());
    Ok(Some(c <= det::tan(angle) * d.abs()))
}

/// The vertices where a crease closes: where exactly two edges that are not seams meet (each
/// between two face uses, a seam having both its uses on one face), the faces of the first have
/// normals within `angle` radians of one line there ([`faces_touch`]), and the faces of one edge
/// or the other part by more than `angle` at its middle. Two tubes meeting at a mitre are
/// tangent at two points of the mitre's ellipse, and the edges on either side of such a point
/// are a convex and a concave edge, each blended on its own; an edge whose faces are tangent
/// all along (a round's side) has no crease to close. Each vertex once, in the body's vertex
/// order.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an `angle` not in `(0, pi / 2)`; [`SolidError::Cancelled`]
/// when the kernel's cancel token is cancelled; those of the topology walks.
pub fn crease_closings(k: &Kernel, b: &mut Brep, angle: f64) -> Result<Vec<VertexId>> {
    if !(angle > 0.0 && angle < std::f64::consts::FRAC_PI_2) {
        return Err(invalid("an angle not in (0, pi / 2)"));
    }
    let mut out = Vec::new();
    for v in b.vertex_list().to_vec() {
        k.check_cancelled(OP)?;
        let mut creases: Vec<EdgeId> = Vec::new();
        let mut other = false;
        for x in vertex::edges(b, v, None)? {
            if creases.contains(&x) {
                continue;
            }
            match edge::faces(b, x, None)?.len() {
                1 => {}
                2 => creases.push(x),
                _ => other = true,
            }
        }
        let [a, c] = *creases.as_slice() else {
            continue;
        };
        if other {
            continue;
        }
        let Some((t, _)) = end_at(b, a, v)? else {
            continue;
        };
        if faces_touch(k, b, a, t, angle)? != Some(true) {
            continue;
        }
        let mut crosses = false;
        for x in [a, c] {
            let mid = edge::interval(b, x)?.mid();
            crosses |= faces_touch(k, b, x, mid, angle)? == Some(false);
        }
        if crosses {
            out.push(v);
        }
    }
    Ok(out)
}

/// A cylinder for [`cylinders_touch`]: a point of its axis, its frame's x and y axes (the axis
/// along their cross product) and its radius.
pub type CylinderFrame = (Vec3, Vec3, Vec3, f64);

/// Whether two cylinders can touch: have parallel normals at a common point. Both normals are
/// square to both axes there, so for axes not parallel the normal lies along their cross
/// product `n`, and the cylinders touch only where their axes lie `r1 + r2` or `|r1 - r2|`
/// apart along `n` (two equal tubes whose axes meet, as at a mitre, touch so). Within a
/// ten-thousandth of the larger radius counts as touching. Two cylinders with parallel axes
/// meet along lines, each with one pair of normals all along it, and are given as not
/// touching: no crease between them turns over. `None` for a frame whose axes give no
/// direction, a point that is not finite, or a radius that is not finite and non-zero.
#[must_use]
pub fn cylinders_touch(a: CylinderFrame, b: CylinderFrame) -> Option<bool> {
    let usable = |(origin, x, y, radius): CylinderFrame| {
        let axis = x.cross(y).unitize().ok()?;
        let r = radius.abs();
        let finite = origin.to_array().iter().all(|c| c.is_finite());
        (finite && r.is_finite() && r > 0.0).then_some((origin, axis, r))
    };
    let ((o1, z1, r1), (o2, z2, r2)) = (usable(a)?, usable(b)?);
    let n = z1.cross(z2);
    if n.length() <= 1e-9 {
        return Some(false);
    }
    let n = n.unitize().ok()?;
    let apart = (o2 - o1).dot(n).abs();
    let tol = 1e-4 * r1.max(r2);
    Some((apart - (r1 + r2)).abs() <= tol || (apart - (r1 - r2).abs()).abs() <= tol)
}

/// The angle in radians, in `[0, PI]`, between the planar directions `before` (the first
/// curve's end tangent) and `after` (the next curve's start tangent): 0 where a path runs
/// straight on, `PI` where it doubles back. The directions need not be unit.
///
/// # Errors
/// Invalid input for a direction that is not finite or is zero-length.
pub fn joint_turn(before: [f64; 2], after: [f64; 2]) -> Result<f64> {
    if !before.iter().chain(after.iter()).all(|c| c.is_finite()) {
        return Err(invalid("direction is not finite"));
    }
    Vec2::from(before).angle_between(Vec2::from(after))
}

/// The turn about an axis that makes a plane normal's tangent parallel to a line, with the two
/// measures a caller compares with tolerances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SquareTurnMeasure {
    /// [`Vec3::square_turn`] of the axis, normal and line, in radians. `0.0` when the line or
    /// the normal is along the axis (the turn means nothing then; the other two measures say so).
    pub turn: f64,
    /// `|n·a|` for the unit normal `n` and unit axis `a`: 0 when the normal is square to the axis.
    pub normal_along_axis: f64,
    /// The angle between the line and the axis, in [0, PI/2] (the line has no sense).
    pub line_off_axis: f64,
}

/// Measure the turn about `axis` that makes a direction square to `axis` (given by its normal
/// `normal`) parallel to `line`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a zero or non-finite vector.
pub fn turn_to_parallel(axis: Vec3, normal: Vec3, line: Vec3) -> Result<SquareTurnMeasure> {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    if !(finite(axis) && finite(normal) && finite(line)) {
        return Err(invalid("non-finite vector"));
    }
    let axis = axis.unitize()?;
    let normal = normal.unitize()?;
    let line = line.unitize()?;
    let normal_along_axis = normal.dot(axis).abs();
    let angle = axis.angle_between(line)?;
    let line_off_axis = if angle > PI / 2.0 { PI - angle } else { angle };
    let turn = if line_off_axis < 1e-9 || normal_along_axis > 1.0 - 1e-9 {
        0.0
    } else {
        axis.square_turn(normal, line)?
    };
    Ok(SquareTurnMeasure {
        turn,
        normal_along_axis,
        line_off_axis,
    })
}

/// Whether two 3D directions agree within cosine threshold `min_cos` (`a·b >= min_cos`, or
/// `|a·b| >= min_cos` when `unsigned` is true).
#[must_use]
pub fn directions_aligned(a: Vec3, b: Vec3, min_cos: f64, unsigned: bool) -> bool {
    cad_geom::vector::directions_aligned(a.to_array(), b.to_array(), min_cos, unsigned)
}

/// How far a frame's origin and Z axis moved between two column-major 4×4 transforms:
/// `(origin_shift_mm, z_angle_deg)`.
#[must_use]
pub fn frame_z_deviation(before: &[[f64; 4]; 4], after: &[[f64; 4]; 4]) -> (f64, f64) {
    let [_, _, [bz0, bz1, bz2, _], [bt0, bt1, bt2, _]] = *before;
    let [_, _, [az0, az1, az2, _], [at0, at1, at2, _]] = *after;
    let shift = Vec3::new(at0 - bt0, at1 - bt1, at2 - bt2).length();
    let bz = Vec3::new(bz0, bz1, bz2);
    let az = Vec3::new(az0, az1, az2);
    let angle_deg = det::atan2(bz.cross(az).length(), bz.dot(az)).to_degrees();
    (shift, angle_deg)
}

/// The angle in degrees, from 0 to 180, between two directions (their lengths do not matter):
/// the arctangent of the cross product's length over the dot product, exact for tiny angles.
#[must_use]
pub fn angle_between_deg(a: Vec3, b: Vec3) -> f64 {
    det::atan2(a.cross(b).length(), a.dot(b)).to_degrees()
}

/// The cosine of the angle between two unit directions.
#[must_use]
pub fn cosine_between(a: Vec3, b: Vec3) -> f64 {
    a.dot(b)
}

/// How far `to` lies from `from` along the unit direction `dir`, either way.
#[must_use]
pub fn distance_along(from: Vec3, dir: Vec3, to: Vec3) -> f64 {
    (to - from).dot(dir).abs()
}

/// How far point `p` lies from the line where two planes meet, each given by a point and a unit
/// normal; `None` for parallel planes.
///
/// With `a` and `b` how far `p` lies from each plane and `c` the cosine between the normals `m` and
/// `n`, the line's nearest point is `p + x m + y n` with `x + c y = -a` and `c x + y = -b`.
#[must_use]
pub fn distance_to_meeting_line(p: Vec3, one: (Vec3, Vec3), two: (Vec3, Vec3)) -> Option<f64> {
    let (a, b) = ((p - one.0).dot(one.1), (p - two.0).dot(two.1));
    let c = one.1.dot(two.1);
    let sine = one.1.cross(two.1).length();
    (sine > 1e-6).then(|| (a * a + b * b - 2.0 * a * b * c).max(0.0).sqrt() / sine)
}

/// The four points `off` from both of two lines crossing at `at` along `u` and `v` (of any length),
/// one in each angle between them; `None` where a direction has no length or the sine between the
/// two is below `least_sine`.
#[must_use]
pub fn points_beside_crossing(
    at: Vec3,
    u: Vec3,
    v: Vec3,
    off: f64,
    least_sine: f64,
) -> Option<[Vec3; 4]> {
    let (u, v) = (unit(u)?, unit(v)?);
    let sine = u.cross(v).length();
    // From `at` along `u + v`, whose distance from either line is that sine.
    (sine > 0.0 && sine >= least_sine)
        .then(|| [u + v, u - v, v - u, -(u + v)].map(|d| at + (off / sine) * d))
}

/// The flat end of a round bar, square to its axis: its centre, the unit axis out of the bar and the
/// bar's radius.
pub type BarEnd = (Vec3, Vec3, f64);

/// How far two round bars have to be lengthened, both by as much, for their ends to stand a wall
/// apart (solidcraft#41434): where the ends' planes meet in a line that is an edge of the joined
/// bars but lies in the wall alone once they are hollowed by `wall`. `None` for any other two ends.
///
/// The line lies `D = (c2 - c1) . n2 / s` before the first end's centre `c1`, in that end's plane,
/// with `n1` and `n2` the axes and `s` the sine between them: before it the first end is under the
/// second one's plane. It crosses both ends where `D` is less than the radius `r` of each bar, and lies
/// in the wall alone where `D` is more than each `r - wall`, here by a thousandth of the wall at least.
/// Lengthened by `e`, `D` grows by `e (1 - n1 . n2) / s`; the ends are apart where it is `r + wall`.
///
/// `None` too where the bars open by a right angle or more. Below that, the hollow of each bar behind
/// its own end stays behind the other bar's end too, all along it, so what the longer hollow has past
/// one end is none of the other bar's. Past a right angle a bar's far part comes round before the
/// other's end.
#[must_use]
pub fn bar_ends_part_after([one, two]: [BarEnd; 2], wall: f64) -> Option<f64> {
    let (cosine, sine) = (one.1.dot(two.1), one.1.cross(two.1).length());
    let radii = one.2.min(two.2);
    let fits = wall > 0.0 && wall < radii && sine > 1e-3 && cosine > 0.0;
    if !fits {
        return None;
    }
    let before = |a: BarEnd, b: BarEnd| (b.0 - a.0).dot(b.1) / sine;
    let ends = [(before(one, two), one.2), (before(two, one), two.2)];
    let in_the_wall = ends
        .iter()
        .all(|&(line, radius)| line > radius - 0.999 * wall);
    let an_edge = ends.iter().all(|&(line, radius)| line < radius);
    if !(in_the_wall && an_edge) {
        return None;
    }
    let after = ends
        .iter()
        .map(|&(line, radius)| (radius + wall - line) * sine / (1.0 - cosine))
        .fold(0.0, f64::max);
    after.is_finite().then_some(after)
}

/// How far point `p` lies from the line through `origin` along `dir`.
#[must_use]
pub fn distance_to_line(origin: Vec3, dir: Vec3, p: Vec3) -> f64 {
    line_point_distance(origin, dir, p).0
}

/// The radius of a cone of half angle `half_angle` (radians) at `from_apex` along its axis from
/// the apex.
#[must_use]
pub fn cone_radius(from_apex: f64, half_angle: f64) -> f64 {
    from_apex * det::tan(half_angle)
}

/// How far two rigid column-major 4×4 transforms differ: `(translation_mm, rotation_deg)`.
#[must_use]
pub fn rigid_pose_delta(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> (f64, f64) {
    let [[ax0, ax1, ax2, _], [ay0, ay1, ay2, _], [az0, az1, az2, _], [at0, at1, at2, _]] = *a;
    let [[bx0, bx1, bx2, _], [by0, by1, by2, _], [bz0, bz1, bz2, _], [bt0, bt1, bt2, _]] = *b;
    let t = Vec3::new(at0 - bt0, at1 - bt1, at2 - bt2).length();
    let ax = Vec3::new(ax0, ax1, ax2);
    let ay = Vec3::new(ay0, ay1, ay2);
    let az = Vec3::new(az0, az1, az2);
    let bx = Vec3::new(bx0, bx1, bx2);
    let by = Vec3::new(by0, by1, by2);
    let bz = Vec3::new(bz0, bz1, bz2);
    let c00 = ax.dot(bx);
    let c11 = ay.dot(by);
    let c22 = az.dot(bz);
    let c12 = ay.dot(bz);
    let c21 = az.dot(by);
    let c20 = az.dot(bx);
    let c02 = ax.dot(bz);
    let c01 = ax.dot(by);
    let c10 = ay.dot(bx);
    let sin2 = Vec3::new(c12 - c21, c20 - c02, c01 - c10).length();
    let angle_deg = det::atan2(sin2, c00 + c11 + c22 - 1.0).to_degrees();
    (t, angle_deg)
}

/// How far two stretches of one line overlap: `a_span` along the axis through `a_origin` along
/// `a_dir`, and `b_span` along the axis through `b_origin` along `b_dir` (each pair of numbers
/// measured from its own origin along its own direction, in either order). 0 when a direction is
/// zero, the axes are not one line (the sine of the angle between the directions above
/// `turn_tol`, or either origin farther than `dist_tol` from the other's line), or the stretches
/// do not meet.
#[must_use]
pub fn coaxial_overlap(
    (a_origin, a_dir, a_span): (Vec3, Vec3, (f64, f64)),
    (b_origin, b_dir, b_span): (Vec3, Vec3, (f64, f64)),
    dist_tol: f64,
    turn_tol: f64,
) -> f64 {
    let (Ok(a_dir), Ok(b_dir)) = (a_dir.unitize(), b_dir.unitize()) else {
        return 0.0;
    };
    if a_dir.cross(b_dir).length() > turn_tol {
        return 0.0;
    }
    let far = |origin: Vec3, dir: Vec3, p: Vec3| line_point_distance(origin, dir, p).0 > dist_tol;
    if far(a_origin, a_dir, b_origin) || far(b_origin, b_dir, a_origin) {
        return 0.0;
    }
    // `b`'s ends on `a`'s axis.
    let on_a = |t: f64| line_point_distance(a_origin, a_dir, b_origin + t * b_dir).1;
    let (b0, b1) = (on_a(b_span.0), on_a(b_span.1));
    let lo = a_span.0.min(a_span.1).max(b0.min(b1));
    let hi = a_span.0.max(a_span.1).min(b0.max(b1));
    let overlap = hi - lo;
    if overlap.is_finite() && overlap > 0.0 {
        overlap
    } else {
        0.0
    }
}

#[cfg(test)]
mod coaxial_tests {
    use super::*;

    const X: (f64, f64) = (1e-6, 1e-9);

    #[test]
    fn stretches_of_one_line_overlap_whatever_the_direction_sign() {
        let a = (
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            (-10.0, 0.0),
        );
        // Reversed axis from z = 5: its 2..12 is z in -7..3.
        let b = (
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::new(0.0, 0.0, -1.0),
            (2.0, 12.0),
        );
        assert!((coaxial_overlap(a, b, X.0, X.1) - 7.0).abs() < 1e-9);
        assert!((coaxial_overlap(b, a, X.0, X.1) - 7.0).abs() < 1e-9);
    }

    #[test]
    fn apart_off_axis_or_tilted_is_nothing() {
        let a = (
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            (-10.0, 0.0),
        );
        let apart = (
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::new(0.0, 0.0, -1.0),
            (2.0, 4.0),
        );
        let off = (
            Vec3::new(1.0, 0.0, 5.0),
            Vec3::new(0.0, 0.0, -1.0),
            (2.0, 12.0),
        );
        let tilted = (
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::new(0.01, 0.0, -1.0),
            (2.0, 12.0),
        );
        let none = (
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::new(0.0, 0.0, 0.0),
            (2.0, 12.0),
        );
        for b in [apart, off, tilted, none] {
            assert_eq!(coaxial_overlap(a, b, X.0, X.1), 0.0);
        }
    }
}

#[cfg(test)]
mod hole_measure_tests {
    use super::*;

    #[test]
    fn points_beside_a_crossing_are_as_far_from_both_lines() {
        let (at, u) = (Vec3::new(3.0, -2.0, 5.0), Vec3::new(4.0, 0.0, 0.0));
        for v in [Vec3::new(0.0, 0.5, 0.0), Vec3::new(3.0, 1.0, 0.0)] {
            let points = points_beside_crossing(at, u, v, 0.04, 0.1).unwrap();
            for p in points {
                assert!((distance_to_line(at, u, p) - 0.04).abs() < 1e-12, "{p:?}");
                let v = v.unitize().unwrap();
                assert!((distance_to_line(at, v, p) - 0.04).abs() < 1e-12, "{p:?}");
            }
            // One in each angle: every pair of sides of the two lines once.
            let mut sides = points.map(|p| {
                let side = |d: Vec3| d.cross(p - at).z > 0.0;
                (side(u), side(v))
            });
            sides.sort_unstable();
            let all = [(false, false), (false, true), (true, false), (true, true)];
            assert_eq!(sides, all);
        }
        let lean = Vec3::new(1.0, 0.09, 0.0);
        assert_eq!(points_beside_crossing(at, u, lean, 0.04, 0.1), None);
        assert_eq!(points_beside_crossing(at, u, u, 0.04, 0.0), None);
        let zero = Vec3::new(0.0, 0.0, 0.0);
        assert_eq!(points_beside_crossing(at, u, zero, 0.04, 0.0), None);
    }

    #[test]
    fn angles_between_directions_are_exact_for_tiny_leans() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        assert!(angle_between_deg(z, Vec3::new(0.0, 0.0, 3.0)).abs() < 1e-12);
        assert!((angle_between_deg(z, Vec3::new(1.0, 0.0, 0.0)) - 90.0).abs() < 1e-12);
        assert!((angle_between_deg(z, Vec3::new(0.0, 0.0, -2.0)) - 180.0).abs() < 1e-12);
        let tiny = 1e-6;
        let got = angle_between_deg(z, Vec3::new(tiny, 0.0, 1.0));
        assert!((got - tiny * 180.0 / PI).abs() < 1e-12, "{got}");
    }

    #[test]
    fn a_point_lies_its_distance_square_to_a_line_and_a_cone_widens_by_its_tangent() {
        let d = distance_to_line(
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(4.0, 5.0, 9.0),
        );
        assert!((d - 5.0).abs() < 1e-12);
        assert!((cone_radius(5.0, PI / 4.0) - 5.0).abs() < 1e-12);
    }

    /// Two bars of radius 13 and length 80 from one point (solidcraft#41434): their ends' planes meet
    /// 80 tan(a / 2) from either axis. In a wall of 2 that lies between 2 atan(11 / 80) = 15.66 and
    /// 2 atan(13 / 80) = 18.46 degrees, and lengthened until they stand 2 apart the bars are
    /// 15 / tan(a / 2) long.
    #[test]
    fn two_bars_whose_ends_share_an_edge_in_the_wall_part_when_longer() {
        let ends = |degrees: f64, radius: f64| {
            let (sin, cos) = det::sin_cos(degrees * PI / 180.0);
            let tilted = Vec3::new(sin, 0.0, cos);
            let upright = Vec3::new(0.0, 0.0, 1.0);
            [
                (upright * 80.0, upright, 13.0),
                (tilted * 80.0, tilted, radius),
            ]
        };
        for degrees in [15.0, 15.6, 18.5, 40.0, 90.0] {
            assert_eq!(
                bar_ends_part_after(ends(degrees, 13.0), 2.0),
                None,
                "{degrees}"
            );
        }
        for degrees in [15.7, 16.0, 17.0, 18.4] {
            let (sin, cos) = det::sin_cos(0.5 * degrees * PI / 180.0);
            let want = 15.0 * cos / sin - 80.0;
            let got = bar_ends_part_after(ends(degrees, 13.0), 2.0).unwrap();
            assert!((got - want).abs() < 1e-9, "{degrees}: {got} against {want}");
        }
        // The edge is in the wall of one bar only, a wall as thick as a bar, and bars side by side.
        assert_eq!(bar_ends_part_after(ends(17.0, 14.5), 2.0), None);
        assert_eq!(bar_ends_part_after(ends(17.0, 13.0), 13.0), None);
        assert_eq!(bar_ends_part_after(ends(0.0, 13.0), 2.0), None);
        // Two stubs 7 long that open by 120 degrees: the line lies 12.12 before both ends, in the wall.
        let (sin, cos) = det::sin_cos(2.0 * PI / 3.0);
        let axes = [Vec3::new(0.0, 0.0, 1.0), Vec3::new(sin, 0.0, cos)];
        let stubs = axes.map(|axis| (axis * 7.0, axis, 13.0));
        assert_eq!(bar_ends_part_after(stubs, 2.0), None);
    }
}
