//! How far each picked edge of a sheet moves so that the faces meeting at corners end on one
//! point of the side they share ([`corner_distances`]), each face's trim grown as one face's is
//! (a plane's by [`super::extend_trim`], a curved face's by
//! [`super::curved::extend_trim_on_surface`]).
//!
//! Not upstream. Where two picked edges end at a vertex of a side their faces share (a corner:
//! two walls' tops at the edge between the walls), each face's grown trim carries that side on,
//! along the geodesic leaving its end along its tangent, to where the face's moved edge meets it.
//! When a face's edge is trimmed within its surface, the two faces generally carry the side to
//! different points: each moved edge lies `distance` from its own edge across its own face, and
//! the two edges meet the side at different angles (a wall whose top falls more steeply away
//! from the corner reaches farther up it). The corner is the farther of the two, so that every
//! face moves out at least `distance`: the face that falls short moves its edge on, still
//! parallel to the old one across its surface (its geodesic offset, by a longer distance), until
//! its moved edge meets the carried side there. On a plane with a straight edge that distance is
//! exact ([`super::through_distance`]: the corner's distance from the edge's line); on any other
//! face it is found by the secant rule on how far along the side the face's corner lies, from the
//! grown trims themselves, to within half the body's tolerance (the corners the stitch then
//! makes one). A face whose edge has corners at both ends is moved for each in turn, the rounds
//! repeated until every corner is one point, as many rounds as faces (a chain settles one face a
//! round); distances only grow. The two faces must carry the side along the same curve: where
//! they reach as far along it at different points (a side that is a geodesic of one face but not
//! of the other), their extensions part and the corner is refused.
//!
//! Only the distances are made here: the faces are grown by them through each face's own
//! extension, and sewn, by the caller. A corner neither of whose faces grows its trim (both
//! edges whole sides of their faces' boxes, whose sides the box extension continues as they
//! are) is not moved: its faces already meet.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::error::{native_failure, Result, SolidError};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::surface::extend::Continuity;
use crate::topology::brep::side_extend::{faces_of, is_plane};
use crate::topology::{Brep, EdgeId, FaceId};

use super::curved::{extend_trim_keeping_on_surface, extend_trim_on_surface, Neighbours};
use super::{extend_trim, is_straight, loops_of, through_distance, TrimExtension};

const OP: &str = "topology::brep::trim_extend::corner::corner_distances";

/// How the faces grow.
#[derive(Clone, Copy, Debug)]
pub struct Growth {
    /// How a curved face's surface is continued.
    pub how: Continuity,
    /// Whether a curved face's trim grows as releases to 0.75.0 grew it wherever they did
    /// ([`Neighbours::geodesics_only`]), for a design made with one.
    pub geodesics_first: bool,
}

impl From<Continuity> for Growth {
    /// As a new design's faces grow.
    fn from(how: Continuity) -> Self {
        Self {
            how,
            geodesics_first: false,
        }
    }
}

/// How far, as a multiple of the distance, a face that falls short of a corner may move its edge
/// to meet it: a face that would have to move farther meets the side at a very different angle
/// from the other face's, and its extension would run far past what was asked.
pub const STRETCH: f64 = 4.0;

/// Secant steps that find the distance a face moves to meet a corner.
const STEPS: u32 = 24;

/// The refusal of two faces that carry the side they share along different curves.
const PARTS: &str =
    "the faces carry the side they share on along different curves: their extensions part";

/// The refusal of a face with another picked edge that must move on to meet a corner.
const TWO: &str = "a face with another picked edge would have to move on to meet its \
     neighbour at a corner (it grows once, by one distance, past all its picked edges)";

/// The refusal of a face that would have to move more than [`STRETCH`] times the distance.
const SHALLOW: &str = "a face would have to move its edge more than four times the distance to \
     meet its neighbour at the corner (they meet the side they share at very different angles)";

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// A corner: the side `side` two picked faces share, the vertex `at` where it meets both picked
/// edges and its other end `far`, and the picks (indices) on either side.
struct Corner {
    side: EdgeId,
    at: Point3,
    far: Point3,
    a: usize,
    b: usize,
}

/// A pick's face and edge, the sides at its edge's ends in the face's outer loop, and whether
/// the edge is straight.
struct Pick {
    face: FaceId,
    edge: EdgeId,
    sides: [EdgeId; 2],
    straight: bool,
}

/// How far each picked edge of sheet `b` (`picks`: a face and an edge of its outer loop that no
/// other face shares) moves across its face, in the order of the picks, so that the faces
/// meeting at corners (a side two picked faces share, between their picked edges) end on one
/// point of it (module docs): `distance`, or farther for a face that moves on to meet a corner.
/// `trimmed` says, for each pick, whether its face grows its trim within its surface (its edge
/// not a whole side of the face's box, or the face not its surface's whole box, or holed): only
/// corners with such a face are solved, the others left at `distance`. Each face is modelled as
/// it grows alone ([`extend_trim`] on a plane, [`extend_trim_on_surface`] on a curved surface,
/// continued as `how` says), at every distance: a side is told kept from lengthened within half
/// the distance where that is under ten of the tolerance, so a short distance is solved as a long
/// one is. Every pick is checked before anything is solved, flagged trimmed or not (its face's
/// alone, on its outer loop); what is not a corner (a free side, a side three faces share, a
/// neighbour with no pick ending there) is left at `distance`, as its faces grow without one.
/// `b` is only read.
///
/// # Errors
///
/// - `InvalidInput`: a distance not finite and positive; no picks, or not as many `trimmed` as
///   picks; a picked edge not on its face's outer loop, or not its face's alone (shared with
///   another face, or another face's);
/// - `Unsupported`: a face with another picked edge that must move on to meet a corner (a face
///   at a corner whose faces already meet keeps the distance, whatever else is picked on it); a
///   face's grown trim that does not keep the side or carry it on, or whose corner does not move
///   on along it as the face's edge moves out; a face that would have to move more than
///   [`STRETCH`] times the distance; two faces that carry their side along different curves
///   (their extensions part); corners whose faces keep moving each other on past as many rounds
///   as faces;
/// - `NotConverged`: the secant rule not meeting a corner within half the tolerance in
///   twenty-four steps;
/// - those of the faces' grown trims ([`extend_trim`], [`extend_trim_on_surface`]).
pub fn corner_distances(
    k: &mut Kernel,
    b: &Brep,
    picks: &[(FaceId, EdgeId)],
    trimmed: &[bool],
    distance: f64,
    how: impl Into<Growth>,
) -> Result<Vec<f64>> {
    let how = how.into();
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    if picks.is_empty() || trimmed.len() != picks.len() {
        return Err(SolidError::invalid_input(
            OP,
            "no edge picked, or not as many trimmed flags as picks",
        ));
    }
    let tol = b.tolerance();
    // every pick an edge of its face's outer loop that no other face shares, whatever is solved
    for &(f, e) in picks {
        if faces_of(b, e)?.as_slice() != [f] {
            return Err(SolidError::invalid_input(
                OP,
                "a picked edge that is not its face's alone (shared with another face, or another face's)",
            ));
        }
        if !crate::topology::face::p4::edges(b, f, None, true, None)?.contains(&e) {
            return Err(SolidError::invalid_input(
                OP,
                "an edge not on its face's outer loop (an edge of a hole)",
            ));
        }
    }
    let mut moved: Vec<f64> = picks.iter().map(|_| distance).collect();
    // nothing trimmed, nothing to solve (an untrimmed face's trim is not read: its extension is
    // the box route's, unchanged)
    if !trimmed.contains(&true) {
        return Ok(moved);
    }
    let mut found: Vec<Option<Pick>> = Vec::new();
    for (&(f, e), &t) in picks.iter().zip(trimmed) {
        // an untrimmed face whose loops the trim's model cannot read (a vertex loop: an apex)
        // only takes no part in a corner
        found.push(match pick_at(k, b, f, e) {
            Ok(p) => p,
            Err(err) if t || err.is_unported_or_cancelled() => return Err(err),
            Err(_) => None,
        });
    }
    let corners: Vec<Corner> = corners_of(b, &found, trimmed)?
        .into_iter()
        .filter(|c| trimmed.get(c.a) == Some(&true) || trimmed.get(c.b) == Some(&true))
        .collect();
    if corners.is_empty() {
        return Ok(moved);
    }
    // each face at a corner grown by the distance, then moved on where it falls short of one
    let meet = 0.5 * tol;
    let near = kept_within(distance, tol);
    let mut made: Vec<Option<TrimExtension>> = picks.iter().map(|_| None).collect();
    for c in &corners {
        for i in [c.a, c.b] {
            let p = pick_of(&found, i)?;
            if made.get(i).is_some_and(Option::is_none) {
                let g = grow(k, b, p.face, p.edge, distance, how)?;
                if let Some(slot) = made.get_mut(i) {
                    *slot = Some(g);
                }
            }
        }
    }
    let mut settled = false;
    for _ in 0..=found.len() {
        let mut changed = false;
        for c in &corners {
            let pa = corner_on(grown_of(&made, c.a)?, c, near)?;
            let pb = corner_on(grown_of(&made, c.b)?, c, near)?;
            if (pa - pb).length() <= meet {
                continue;
            }
            // the face whose corner is the nearer moves on to the farther
            let (short, from, target) = if (pa - c.at).length() < (pb - c.at).length() {
                (c.a, pa, pb)
            } else {
                (c.b, pb, pa)
            };
            let p = pick_of(&found, short)?;
            // the face grows once by one distance past all its picked edges: one that must move
            // on for this corner would move its other edges on too
            if picks
                .iter()
                .enumerate()
                .any(|(n, q)| n != short && q.0 == p.face)
            {
                return Err(unsupported(TWO));
            }
            let now = *moved
                .get(short)
                .ok_or_else(|| SolidError::invalid_input(OP, "a pick"))?;
            let (d, m) = reach(k, b, p, how, c, (now, from), target, distance, meet)?;
            // a face that must move no farther to meet the farther point carries the side
            // elsewhere: the faces part
            if d <= now {
                return Err(unsupported(PARTS));
            }
            if let (Some(x), Some(y)) = (moved.get_mut(short), made.get_mut(short)) {
                *x = d;
                *y = Some(m);
            }
            changed = true;
        }
        if !changed {
            settled = true;
            break;
        }
    }
    if !settled {
        return Err(unsupported(
            "corners whose faces keep moving each other on (a ring of corners that does not settle)",
        ));
    }
    Ok(moved)
}

/// Pick `i`, read.
fn pick_of(found: &[Option<Pick>], i: usize) -> Result<&Pick> {
    found
        .get(i)
        .and_then(Option::as_ref)
        .ok_or_else(|| SolidError::invalid_input(OP, "a pick at a corner"))
}

/// The grown trim of pick `i`, made for its corner.
fn grown_of(made: &[Option<TrimExtension>], i: usize) -> Result<&TrimExtension> {
    made.get(i)
        .and_then(Option::as_ref)
        .ok_or_else(|| SolidError::invalid_input(OP, "a pick at a corner"))
}

/// Pick `e` of face `f`: the edges before and after it in the face's outer loop (the sides at
/// its start and end), and whether it is straight; `None` for an outer loop of fewer than three
/// edges (a closed rim, a half disc), which has no side at a corner: its distance is left.
fn pick_at(k: &Kernel, b: &Brep, f: FaceId, e: EdgeId) -> Result<Option<Pick>> {
    let loops = loops_of(k, b, f)?;
    let outer = loops
        .first()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without loops"))?;
    let n = outer.len();
    let at = outer
        .iter()
        .position(|u| u.edge == e)
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge not on its face's outer loop"))?;
    if n < 3 {
        return Ok(None);
    }
    // the loop's neighbours of `at`, round its end (no division: `at` < `n`)
    let before = outer
        .get(if at == 0 { n - 1 } else { at - 1 })
        .ok_or_else(|| SolidError::invalid_input(OP, "the edge before"))?;
    let after = outer
        .get(if at + 1 == n { 0 } else { at + 1 })
        .ok_or_else(|| SolidError::invalid_input(OP, "the edge after"))?;
    let picked = outer
        .get(at)
        .ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?;
    Ok(Some(Pick {
        face: f,
        edge: e,
        sides: [before.edge, after.edge],
        straight: is_straight(&picked.curve, b.tolerance())?,
    }))
}

/// The end of `side` that edge `e` shares, and its other end.
fn shared_end(b: &Brep, e: EdgeId, side: EdgeId) -> Result<(Point3, Point3)> {
    let [e0, e1] = b.edge(e)?.vertices;
    let [s0, s1] = b.edge(side)?.vertices;
    let (at, far) = if s0 == e0 || s0 == e1 {
        (s0, s1)
    } else if s1 == e0 || s1 == e1 {
        (s1, s0)
    } else {
        return Err(SolidError::invalid_input(
            OP,
            "a side that does not meet the picked edge",
        ));
    };
    Ok((b.vertex(at)?.point, b.vertex(far)?.point))
}

/// The corners of the picks: each end of a side at a picked edge's end that one other face
/// shares, with that face's pick ending there too, a trimmed face (`trimmed`) at it. Anything
/// else at a picked edge's end is no corner to solve, its faces left at the distance to grow
/// alone as they do without one (the caller's sewing says whether they still meet): a free side
/// (only the picked face's), a side three faces share, a neighbour with no pick ending there (not
/// picked, or picked at the side's other end), two untrimmed faces (their surfaces grown past
/// their boxes' sides meet as they are).
fn corners_of(b: &Brep, picks: &[Option<Pick>], trimmed: &[bool]) -> Result<Vec<Corner>> {
    let one = 10.0 * b.tolerance().max(1e-9);
    let trims = |i: usize| trimmed.get(i) == Some(&true);
    let mut out: Vec<Corner> = Vec::new();
    for (i, p) in picks.iter().enumerate() {
        let Some(p) = p else { continue };
        for &side in &p.sides {
            let (at, far) = shared_end(b, p.edge, side)?;
            if out
                .iter()
                .any(|c| c.side == side && (c.at - at).length() <= one)
            {
                continue;
            }
            let others: Vec<FaceId> = faces_of(b, side)?
                .into_iter()
                .filter(|&g| g != p.face)
                .collect();
            let [g] = others.as_slice() else {
                continue;
            };
            let mut j = None;
            for (n, q) in picks.iter().enumerate() {
                let Some(q) = q else { continue };
                if n == i || q.face != *g || !q.sides.contains(&side) {
                    continue;
                }
                if (shared_end(b, q.edge, side)?.0 - at).length() <= one {
                    j = Some(n);
                    break;
                }
            }
            let Some(j) = j else { continue };
            if !trims(i) && !trims(j) {
                continue;
            }
            out.push(Corner {
                side,
                at,
                far,
                a: i,
                b: j,
            });
        }
    }
    Ok(out)
}

/// Face `f` of `b` with its edge `e` moved `d` outward across it, as it grows alone: a plane's
/// trim grown in the plane ([`extend_trim`], the same for every continuation), a curved face's on
/// its surface continued as `how` says ([`extend_trim_keeping_on_surface`]): with
/// `geodesics_first` as releases to 0.75.0 grew it, wherever they did.
fn grow(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    d: f64,
    Growth {
        how,
        geodesics_first,
    }: Growth,
) -> Result<TrimExtension> {
    if is_plane(b, f)? {
        return extend_trim(k, b, f, e, d);
    }
    if geodesics_first {
        // (one they refused is grown as any is now: a stop or a defect is passed on)
        let beside = Neighbours {
            geodesics_only: true,
            ..Neighbours::default()
        };
        let made = extend_trim_keeping_on_surface(k, b, f, e, d, how, beside);
        if let Some(made) = native_failure(made)? {
            return Ok(made);
        }
    }
    extend_trim_on_surface(k, b, f, e, d, how)
}

/// How near a side's end must stay to the corner's vertex to be kept rather than lengthened,
/// for faces moved at least `distance`: ten of the tolerance, the constructor's own nearness,
/// or half the distance where that is less (a lengthened side's end moves on along it at least
/// as far as the edge moves: the distance over the sine of the angle they meet at), so a short
/// distance is read as a long one is.
fn kept_within(distance: f64, tol: f64) -> f64 {
    (10.0 * tol.max(1e-9)).min(0.5 * distance)
}

/// Where the grown trim `made` carries corner `c`'s side to: the side lengthened (its far end
/// kept, the other moved on to the corner), or kept, its end at the corner's vertex within
/// `near` ([`kept_within`]), with a piece carried on from that vertex to the corner. The side's
/// end at the corner is the end farther from its far end, and a piece carried on is an added
/// edge on that end's vertex.
fn corner_on(made: &TrimExtension, c: &Corner, near: f64) -> Result<Point3> {
    let Some(s) = made
        .edges
        .iter()
        .find(|&&(old, _)| old == c.side)
        .map(|&(_, new)| new)
    else {
        return Err(unsupported(
            "a grown trim that does not keep the side at a corner",
        ));
    };
    let [v0, v1] = made.brep.edge(s)?.vertices;
    let (p0, p1) = (made.brep.vertex(v0)?.point, made.brep.vertex(v1)?.point);
    let (end, at) = if (p0 - c.far).length() >= (p1 - c.far).length() {
        (v0, p0)
    } else {
        (v1, p1)
    };
    // lengthened: from its far end on past the corner's vertex (an added piece on its end is
    // the moved edge's, carried on to the side)
    if (at - c.at).length() > near {
        return Ok(at);
    }
    // kept: a piece carried on from the corner's vertex
    for &a in &made.added {
        let [a0, a1] = made.brep.edge(a)?.vertices;
        let other = if a0 == end {
            a1
        } else if a1 == end {
            a0
        } else {
            continue;
        };
        return Ok(made.brep.vertex(other)?.point);
    }
    Err(unsupported(
        "a grown trim that does not carry the side at a corner on",
    ))
}

/// Pick `p` moved on from distance `from.0` (its corner `from.1` on corner `c`'s side) until its
/// corner is `target` (farther along the side), within `meet`: the distance and the grown trim
/// there. A straight edge of a plane by its exact distance from the target
/// ([`through_distance`]); any other by the secant rule on how far along the side its corner
/// lies. `distance` is the one asked.
#[allow(clippy::too_many_arguments)]
fn reach(
    k: &mut Kernel,
    b: &Brep,
    p: &Pick,
    how: Growth,
    c: &Corner,
    from: (f64, Point3),
    target: Point3,
    distance: f64,
    meet: f64,
) -> Result<(f64, TrimExtension)> {
    let tol = b.tolerance();
    let at_target = |made: &TrimExtension| -> Result<(Point3, f64)> {
        let w = corner_on(made, c, kept_within(distance, tol))?;
        Ok((w, (w - target).length()))
    };
    if p.straight && is_plane(b, p.face)? {
        let d = through_distance(k, b, p.face, p.edge, target)?;
        if d.is_nan() || d > STRETCH * distance {
            return Err(unsupported(SHALLOW));
        }
        let made = grow(k, b, p.face, p.edge, d, how)?;
        // the moved line passes through the target; its carried side must too
        if at_target(&made)?.1 > meet {
            return Err(unsupported(PARTS));
        }
        return Ok((d, made));
    }
    let want = (target - c.at).length();
    let (mut d0, w0) = from;
    let r0 = (w0 - c.at).length();
    // a carried side's corner moves along it at least as far as the edge moves (the distance
    // over the sine of the angle they meet at): one that moved less than half of that, or of the
    // tolerance, has not moved
    if r0.is_nan() || r0 <= 0.5 * d0.min(tol) {
        return Err(unsupported(
            "a face whose corner does not move along the side as its edge moves out",
        ));
    }
    let mut g0 = r0 - want;
    // the corner's distance along the side in proportion to the face's: exact where linear
    let mut d1 = d0 * want / r0;
    for _ in 0..STEPS {
        if !(d1.is_finite() && d1 > 0.0 && d1 <= STRETCH * distance) {
            return Err(unsupported(SHALLOW));
        }
        let made = grow(k, b, p.face, p.edge, d1, how)?;
        let (w1, apart) = at_target(&made)?;
        if apart <= meet {
            return Ok((d1, made));
        }
        let g1 = (w1 - c.at).length() - want;
        // as far along the side but elsewhere: the faces carry it differently
        if g1.abs() <= meet {
            return Err(unsupported(PARTS));
        }
        let slope = (g1 - g0) / (d1 - d0);
        if !(slope.is_finite() && slope > 0.0) {
            return Err(unsupported(
                "a face whose corner does not move along the side as its edge moves out",
            ));
        }
        (d0, g0) = (d1, g1);
        d1 -= g1 / slope;
    }
    Err(SolidError::NotConverged {
        operation: OP,
        iterations: STEPS,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::Curve;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::extent2d::Extent2d;
    use crate::geom::tol::USE_DEFAULT;
    use crate::math::{Vec2, Vec3};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::nurbs::math::CPoint;
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::surface::cone::Cone;
    use crate::surface::plane::Plane;
    use crate::surface::surface::Surface;
    use crate::topology::brep::p3::new_brep;
    use crate::topology::brep::p4::stitch_faces;
    use crate::topology::brep::side_extend::on_edge;
    use crate::topology::brep::trim_extend::{build_into, Grown, NewCurve};
    use crate::topology::brep::validation::{check_brep_with_keys, CheckLevel};
    use crate::topology::loopuse::notify_ref;

    const TOL: f64 = 1e-6;
    const PI: f64 = std::f64::consts::PI;
    const ALL: [Continuity; 3] = [
        Continuity::Natural,
        Continuity::Tangent,
        Continuity::Curvature,
    ];

    fn p(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    fn line(a: Point3, b: Point3) -> Curve {
        Curve::from(create_line_segment(a, b).unwrap())
    }

    /// The plane face through `points` (in order round it, counter-clockwise seen from
    /// `x` × `y`) on the plane through the origin with axes `x`, `y`, built into `nb`.
    fn plane_face(k: &mut Kernel, nb: &mut Brep, x: Vec3, y: Vec3, points: &[Point3]) {
        let domain = Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0);
        let surface = Surface::from(Plane::new(
            p(0.0, 0.0, 0.0),
            x,
            y,
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
        let n = points.len();
        let curves = (0..n)
            .map(|i| NewCurve {
                from: None,
                curve: line(points[i], points[(i + 1) % n]),
                orientation: OrientType::Same,
            })
            .collect();
        let g = Grown {
            surface,
            domain,
            counts: vec![n],
            curves,
            run_on: Vec::new(),
            tol: TOL,
        };
        build_into(k, nb, g).unwrap();
    }

    fn sheet(k: &mut Kernel) -> Brep {
        let mut nb = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
        nb.set_tolerance(TOL);
        nb
    }

    /// The faces built into one body and stitched, checked valid.
    fn stitched(k: &mut Kernel, mut nb: Brep) -> Brep {
        stitch_faces(k, &mut nb, TOL, None, false).unwrap();
        nb.refresh_cached_topology();
        assert!(
            check_brep_with_keys(k, &mut nb, CheckLevel::Level2, &notify_ref)
                .unwrap()
                .is_valid()
        );
        nb
    }

    /// The issue's corner (#31079) with both walls flat, trimmed by the plane
    /// z = 8 - 0.2 x - 0.3 y: the floor z = 0 (the 20 square less the corner past the plane's
    /// trace 0.2 x + 0.3 y = 8, from (20, 40/3) to (10, 20)), wall A on x = 0 (its top from
    /// (0, 0, 8) down to (0, 20, 2)) and wall B on y = 0 (its top from (0, 0, 8) down to
    /// (20, 0, 4)), sharing the edge from the origin to (0, 0, 8). Each loop runs its shared
    /// edges against its neighbour's.
    fn flat_corner(k: &mut Kernel) -> Brep {
        let mut nb = sheet(k);
        flat_corner_faces(k, &mut nb);
        stitched(k, nb)
    }

    /// [`flat_corner`]'s three faces, built into `nb`.
    fn flat_corner_faces(k: &mut Kernel, nb: &mut Brep) {
        let third = 40.0 / 3.0;
        plane_face(
            k,
            nb,
            Vec3::X,
            Vec3::Y,
            &[
                p(0.0, 0.0, 0.0),
                p(20.0, 0.0, 0.0),
                p(20.0, third, 0.0),
                p(10.0, 20.0, 0.0),
                p(0.0, 20.0, 0.0),
            ],
        );
        wall_faces(k, nb);
    }

    /// [`flat_corner`]'s walls alone, built into `nb`: their bottoms free.
    fn wall_faces(k: &mut Kernel, nb: &mut Brep) {
        plane_face(
            k,
            nb,
            Vec3::Y,
            Vec3::Z,
            &[
                p(0.0, 0.0, 0.0),
                p(0.0, 20.0, 0.0),
                p(0.0, 20.0, 2.0),
                p(0.0, 0.0, 8.0),
            ],
        );
        plane_face(
            k,
            nb,
            Vec3::Z,
            Vec3::X,
            &[
                p(0.0, 0.0, 0.0),
                p(0.0, 0.0, 8.0),
                p(20.0, 0.0, 4.0),
                p(20.0, 0.0, 0.0),
            ],
        );
    }

    /// The edge of `b` through `at`.
    fn edge_at(k: &Kernel, b: &Brep, at: Point3) -> EdgeId {
        *b.edge_list()
            .iter()
            .find(|&&e| on_edge(k, b, e, at, 1e-6))
            .expect("an edge through the point")
    }

    /// The face (of one) the edge through `at` bounds, and the edge.
    fn face_at(k: &Kernel, b: &Brep, at: Point3) -> (FaceId, EdgeId) {
        let e = edge_at(k, b, at);
        (faces_of(b, e).unwrap()[0], e)
    }

    fn area(k: &Kernel, out: &mut TrimExtension) -> f64 {
        crate::mass::integrator::properties::face_area(k, &mut out.brep, out.face, 1e-10).unwrap()
    }

    fn has_vertex(b: &Brep, at: Point3) -> bool {
        b.vertex_list()
            .iter()
            .any(|&v| (b.vertex(v).unwrap().point - at).length() < 1e-6)
    }

    /// Both trimmed wall tops of the flat corner. Alone, wall A (its top falling 0.3 a unit of y)
    /// would carry the shared edge up to z = 8 + 5 sqrt 1.09 and wall B (falling 0.2) to
    /// 8 + 5 sqrt 1.04; the corner is the higher, so A moves 5 and B moves on, parallel, to rise
    /// 5 sqrt 1.09 too: 5 sqrt(1.09 / 1.04) across it, exactly (a straight edge of a plane). Each
    /// grown by its distance alone, the two meet at (0, 0, 8 + 5 sqrt 1.09), and each wall grows by
    /// its width times that rise: A from 160 - 60 = 100 to 100 + 100 sqrt 1.09, B from 160 - 40 =
    /// 120 to 120 + 100 sqrt 1.09. Every continuity the same (planes). Not trimmed (the flags),
    /// the corner is left: both 5, as the box route grows untrimmed faces.
    #[test]
    fn an_all_flat_trimmed_corner_meets_at_one_point() {
        let rise = 5.0 * 1.09f64.sqrt();
        for how in ALL {
            let mut k = Kernel::default();
            let b = flat_corner(&mut k);
            let a = face_at(&k, &b, p(0.0, 10.0, 5.0));
            let bb = face_at(&k, &b, p(10.0, 0.0, 6.0));
            let d = corner_distances(&mut k, &b, &[a, bb], &[true, true], 5.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            assert!((d[0] - 5.0).abs() < 1e-12, "{how:?}: {d:?}");
            assert!(
                (d[1] - 5.0 * (1.09f64 / 1.04).sqrt()).abs() < 1e-12,
                "{how:?}: {d:?}"
            );
            let corner = p(0.0, 0.0, 8.0 + rise);
            for ((f, e), d, far, want) in [
                (a, d[0], p(0.0, 20.0, 2.0 + rise), 100.0),
                (bb, d[1], p(20.0, 0.0, 4.0 + rise), 120.0),
            ] {
                let mut out = extend_trim(&mut k, &b, f, e, d).unwrap();
                assert!(has_vertex(&out.brep, corner), "{how:?}: {d}");
                assert!(has_vertex(&out.brep, far), "{how:?}: {d}");
                let got = area(&k, &mut out);
                let want = want + 100.0 * 1.09f64.sqrt();
                assert!((got - want).abs() < 1e-9 * want, "{how:?}: {got} vs {want}");
            }
            let left = corner_distances(&mut k, &b, &[a, bb], &[false, false], 5.0, how).unwrap();
            assert_eq!(left, vec![5.0, 5.0], "{how:?}");
        }
    }

    /// What the corner cannot solve, refused with the reason: both tops with wall B's far end
    /// from (20, 0, 0) to (20, 0, 4), B being the face that must move on to meet A's corner (it
    /// grows once past both its edges, so its far end would move on too); the shared edge
    /// itself; a distance not finite or not positive; no picks. Moved 5e-6, the walls' corners
    /// are 5e-6 (sqrt 1.09 - sqrt 1.04) = 1.2e-7 apart, within half the tolerance: left as they
    /// are.
    #[test]
    fn a_corner_refuses_what_it_cannot_solve() {
        let mut k = Kernel::default();
        let b = flat_corner(&mut k);
        let a = face_at(&k, &b, p(0.0, 10.0, 5.0));
        let bb = face_at(&k, &b, p(10.0, 0.0, 6.0));
        let natural = Continuity::Natural;
        let far = face_at(&k, &b, p(20.0, 0.0, 2.0));
        for picks in [[a, bb, far], [far, a, bb]] {
            let e = corner_distances(&mut k, &b, &picks, &[true; 3], 5.0, natural).unwrap_err();
            assert!(
                format!("{e:?}").contains("another picked edge would have to move on"),
                "{e:?}"
            );
        }
        let shared = edge_at(&k, &b, p(0.0, 0.0, 4.0));
        let e = corner_distances(&mut k, &b, &[(a.0, shared)], &[true], 5.0, natural).unwrap_err();
        assert!(format!("{e:?}").contains("not its face's alone"), "{e:?}");
        for d in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
            assert!(
                corner_distances(&mut k, &b, &[a, bb], &[true; 2], d, natural).is_err(),
                "{d}"
            );
        }
        assert!(corner_distances(&mut k, &b, &[], &[], 5.0, natural).is_err());
        assert!(corner_distances(&mut k, &b, &[a, bb], &[true], 5.0, natural).is_err());
        assert_eq!(
            corner_distances(&mut k, &b, &[a, bb], &[true; 2], 5e-6, natural).unwrap(),
            vec![5e-6, 5e-6]
        );
    }

    /// An untrimmed pick's sides are no corners: wall A's top flagged untrimmed beside wall B's
    /// (not picked), with the floor's slanted edge from (20, 40/3) to (10, 20) flagged trimmed
    /// (both its sides free), is no corner to solve, refused or not: both keep the distance.
    #[test]
    fn an_untrimmed_pick_beside_an_unpicked_face_is_no_corner() {
        let mut k = Kernel::default();
        let b = flat_corner(&mut k);
        let a = face_at(&k, &b, p(0.0, 10.0, 5.0));
        let slant = face_at(&k, &b, p(15.0, 50.0 / 3.0, 0.0));
        let d = corner_distances(
            &mut k,
            &b,
            &[a, slant],
            &[false, true],
            5.0,
            Continuity::Natural,
        )
        .unwrap();
        assert_eq!(d, vec![5.0, 5.0]);
    }

    /// What is no corner keeps the distance, as its faces grow without one (main's face-by-face
    /// extension, the caller's sewing judging whether they still meet): wall A's top alone, its
    /// neighbour B not picked; A's top picked twice beside B's, and A's top with its far end from
    /// (0, 20, 0) to (0, 20, 2) beside B's top (the face with another pick is the one whose corner
    /// is the farther, so it keeps 5 and B alone moves on, 5 sqrt(1.09 / 1.04)); with no floor,
    /// A's top and B's bottom, which end at the two ends of the side they share.
    #[test]
    fn what_is_no_corner_keeps_the_distance() {
        let natural = Continuity::Natural;
        let on = 5.0 * (1.09f64 / 1.04).sqrt();
        let close = |d: &[f64], want: &[f64]| {
            d.len() == want.len() && d.iter().zip(want).all(|(x, y)| (x - y).abs() < 1e-12)
        };
        let mut k = Kernel::default();
        let b = flat_corner(&mut k);
        let a = face_at(&k, &b, p(0.0, 10.0, 5.0));
        let bb = face_at(&k, &b, p(10.0, 0.0, 6.0));
        let a_far = face_at(&k, &b, p(0.0, 20.0, 1.0));
        let d = corner_distances(&mut k, &b, &[a], &[true], 5.0, natural).unwrap();
        assert_eq!(d, vec![5.0]);
        let d = corner_distances(&mut k, &b, &[a, bb, a], &[true; 3], 5.0, natural).unwrap();
        assert!(close(&d, &[5.0, on, 5.0]), "{d:?}");
        let d = corner_distances(&mut k, &b, &[a, a_far, bb], &[true; 3], 5.0, natural).unwrap();
        assert!(close(&d, &[5.0, 5.0, on]), "{d:?}");

        let mut nb = sheet(&mut k);
        wall_faces(&mut k, &mut nb);
        let walls = stitched(&mut k, nb);
        let a = face_at(&k, &walls, p(0.0, 10.0, 5.0));
        let bottom = face_at(&k, &walls, p(10.0, 0.0, 0.0));
        let d = corner_distances(&mut k, &walls, &[a, bottom], &[true; 2], 5.0, natural).unwrap();
        assert_eq!(d, vec![5.0, 5.0]);
    }

    /// The flat corner's walls with a disc of radius 3 about (50, 50, 0) in the same sheet, its
    /// rim two half circles: a loop of fewer than three edges has no side at a corner, so the
    /// rim keeps the distance while the walls meet as they do alone (5 and 5 sqrt(1.09 / 1.04)).
    #[test]
    fn a_rim_of_fewer_than_three_edges_keeps_its_distance() {
        let mut k = Kernel::default();
        let mut nb = sheet(&mut k);
        flat_corner_faces(&mut k, &mut nb);
        let surface = Surface::from(Plane::new(
            p(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0),
        ));
        let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let half = |a: f64, z: f64| NewCurve {
            from: None,
            curve: Curve::from(create_arc(p(50.0, 50.0, 0.0), 3.0, a, z).unwrap()),
            orientation: OrientType::Same,
        };
        let g = Grown {
            surface,
            domain,
            counts: vec![2],
            curves: vec![half(0.0, 180.0), half(180.0, 360.0)],
            run_on: Vec::new(),
            tol: TOL,
        };
        build_into(&mut k, &mut nb, g).unwrap();
        let b = stitched(&mut k, nb);
        let a = face_at(&k, &b, p(0.0, 10.0, 5.0));
        let bb = face_at(&k, &b, p(10.0, 0.0, 6.0));
        let rim = face_at(&k, &b, p(50.0, 53.0, 0.0));
        let d = corner_distances(
            &mut k,
            &b,
            &[a, bb, rim],
            &[true; 3],
            5.0,
            Continuity::Natural,
        )
        .unwrap();
        assert!((d[0] - 5.0).abs() < 1e-12, "{d:?}");
        assert!(
            (d[1] - 5.0 * (1.09f64 / 1.04).sqrt()).abs() < 1e-12,
            "{d:?}"
        );
        assert_eq!(d[2], 5.0);
    }

    /// Two flat walls at a corner, wall A on x = 0 four wide with its top falling 1 a unit of y
    /// (from (0, 0, 8) to (0, 4, 4)), wall B on y = 0 twenty wide with a level top at z = 8. Moved
    /// d, A alone carries the shared edge up to 8 + d sqrt 2, B to 8 + d: B moves on d sqrt 2,
    /// exactly. At d = 5, A grows from 32 - 8 = 24 to 24 + 20 sqrt 2 and B from 160 to
    /// 160 + 100 sqrt 2, meeting at (0, 0, 8 + 5 sqrt 2). At d = 5e-6, five tolerances, the corners
    /// would be 5e-6 (sqrt 2 - 1) = 2.1e-6 apart, four times half the tolerance: solved the same.
    #[test]
    fn a_steep_corner_is_solved_at_every_distance() {
        let mut k = Kernel::default();
        let mut nb = sheet(&mut k);
        plane_face(
            &mut k,
            &mut nb,
            Vec3::Y,
            Vec3::Z,
            &[
                p(0.0, 0.0, 0.0),
                p(0.0, 4.0, 0.0),
                p(0.0, 4.0, 4.0),
                p(0.0, 0.0, 8.0),
            ],
        );
        plane_face(
            &mut k,
            &mut nb,
            Vec3::Z,
            Vec3::X,
            &[
                p(0.0, 0.0, 0.0),
                p(0.0, 0.0, 8.0),
                p(20.0, 0.0, 8.0),
                p(20.0, 0.0, 0.0),
            ],
        );
        let b = stitched(&mut k, nb);
        let a = face_at(&k, &b, p(0.0, 2.0, 6.0));
        let bb = face_at(&k, &b, p(10.0, 0.0, 8.0));
        let root2 = 2.0f64.sqrt();
        for d in [5.0, 5e-6] {
            for how in ALL {
                let got = corner_distances(&mut k, &b, &[a, bb], &[true; 2], d, how)
                    .unwrap_or_else(|e| panic!("{d} {how:?}: {e:?}"));
                assert!((got[0] - d).abs() < 1e-12, "{d} {how:?}: {got:?}");
                assert!((got[1] - d * root2).abs() < 1e-11, "{d} {how:?}: {got:?}");
            }
        }
        let corner = p(0.0, 0.0, 8.0 + 5.0 * root2);
        for ((f, e), d, want) in [
            (a, 5.0, 24.0 + 20.0 * root2),
            (bb, 5.0 * root2, 160.0 + 100.0 * root2),
        ] {
            let mut out = extend_trim(&mut k, &b, f, e, d).unwrap();
            assert!(has_vertex(&out.brep, corner), "{d}");
            let got = area(&k, &mut out);
            assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
        }
    }

    /// A square 20 x 20 with a square hole from (8, 8) to (12, 12): an edge of the hole is no edge
    /// the trim grows past, refused before anything is solved, flagged trimmed or not, at any
    /// distance.
    #[test]
    fn an_edge_of_a_hole_is_refused_at_every_distance() {
        let mut k = Kernel::default();
        let mut nb = sheet(&mut k);
        let surface = Surface::from(Plane::new(
            p(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0),
        ));
        let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
        // the outline counter-clockwise, the hole clockwise
        let outline = [
            p(0.0, 0.0, 0.0),
            p(20.0, 0.0, 0.0),
            p(20.0, 20.0, 0.0),
            p(0.0, 20.0, 0.0),
        ];
        let hole = [
            p(8.0, 8.0, 0.0),
            p(8.0, 12.0, 0.0),
            p(12.0, 12.0, 0.0),
            p(12.0, 8.0, 0.0),
        ];
        let mut curves = Vec::new();
        for ring in [&outline, &hole] {
            for i in 0..4 {
                curves.push(NewCurve {
                    from: None,
                    curve: line(ring[i], ring[(i + 1) % 4]),
                    orientation: OrientType::Same,
                });
            }
        }
        let g = Grown {
            surface,
            domain,
            counts: vec![4, 4],
            curves,
            run_on: Vec::new(),
            tol: TOL,
        };
        build_into(&mut k, &mut nb, g).unwrap();
        let b = stitched(&mut k, nb);
        let inner = face_at(&k, &b, p(10.0, 8.0, 0.0));
        for d in [5.0, 5e-6] {
            for flag in [false, true] {
                let e = corner_distances(&mut k, &b, &[inner], &[flag], d, Continuity::Natural)
                    .unwrap_err();
                assert!(format!("{e:?}").contains("outer loop"), "{d} {flag}: {e:?}");
            }
        }
    }

    /// Two flat walls at a corner, wall A on x = 0 one unit wide with its top falling 5 a unit
    /// (from (0, 0, 8) to (0, 1, 3)), wall B on y = 0 with a level top at z = 8. Extended 5, A
    /// alone would carry the corner up 5 sqrt 26 = 25.5, and B would have to move 25.5, past four
    /// times the distance: refused as too shallow rather than built far past what was asked.
    #[test]
    fn a_corner_too_shallow_to_meet_is_refused() {
        let mut k = Kernel::default();
        let mut nb = sheet(&mut k);
        plane_face(
            &mut k,
            &mut nb,
            Vec3::Y,
            Vec3::Z,
            &[
                p(0.0, 0.0, 0.0),
                p(0.0, 1.0, 0.0),
                p(0.0, 1.0, 3.0),
                p(0.0, 0.0, 8.0),
            ],
        );
        plane_face(
            &mut k,
            &mut nb,
            Vec3::Z,
            Vec3::X,
            &[
                p(0.0, 0.0, 0.0),
                p(0.0, 0.0, 8.0),
                p(20.0, 0.0, 8.0),
                p(20.0, 0.0, 0.0),
            ],
        );
        let b = stitched(&mut k, nb);
        let a = face_at(&k, &b, p(0.0, 0.5, 5.5));
        let bb = face_at(&k, &b, p(10.0, 0.0, 8.0));
        let e = corner_distances(&mut k, &b, &[a, bb], &[true; 2], 5.0, Continuity::Natural)
            .unwrap_err();
        assert!(
            format!("{e:?}").contains("four times the distance"),
            "{e:?}"
        );
    }

    /// The half cylinder of radius 10 about z (from (10, 0) over (0, 10) to (-10, 0), its surface
    /// 20 high) below `top` (from (10, 0, 15) to (-10, 0, 15)), and a flat wall on y = 0 from
    /// x = 10 to 30 whose top runs from (10, 0, 15) to (30, 0, `far`), sharing the cylinder's
    /// ruling at (10, 0) up to 15, built into one sheet. The wall's loop runs the ruling up, the
    /// cylinder's down.
    fn cylinder_corner(k: &mut Kernel, top: Curve, far: f64) -> Brep {
        let mut nb = sheet(k);
        let pl = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let mut c = Cone::create_canonical(k, &pl, 10.0, 10.0, 20.0, false, false).unwrap();
        c.adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, 0.0, 180.0, 20.0))
            .unwrap();
        let surface = Surface::from(c);
        let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
        let curve = |c: Curve, o: OrientType| NewCurve {
            from: None,
            curve: c,
            orientation: o,
        };
        let g = Grown {
            surface,
            domain,
            counts: vec![4],
            curves: vec![
                curve(
                    Curve::from(create_arc(p(0.0, 0.0, 0.0), 10.0, 0.0, 180.0).unwrap()),
                    OrientType::Same,
                ),
                curve(
                    line(p(-10.0, 0.0, 0.0), p(-10.0, 0.0, 15.0)),
                    OrientType::Same,
                ),
                curve(top, OrientType::Opposite),
                curve(
                    line(p(10.0, 0.0, 15.0), p(10.0, 0.0, 0.0)),
                    OrientType::Same,
                ),
            ],
            run_on: Vec::new(),
            tol: TOL,
        };
        build_into(k, &mut nb, g).unwrap();
        plane_face(
            k,
            &mut nb,
            Vec3::Z,
            Vec3::X,
            &[
                p(10.0, 0.0, 0.0),
                p(10.0, 0.0, 15.0),
                p(30.0, 0.0, far),
                p(30.0, 0.0, 0.0),
            ],
        );
        stitched(k, nb)
    }

    /// The top of the cut by the plane z = 15 - y / 2: the half ellipse from (10, 0, 15) over
    /// (0, 10, 10) to (-10, 0, 15), exactly (the half circle's rational quadratic net mapped by
    /// that affine height, as `curved`'s tests build it).
    fn slanted_top() -> Curve {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let q = |x: f64, y: f64, wt: f64| CPoint {
            x: x * wt,
            y: y * wt,
            z: (15.0 - 0.5 * y) * wt,
            w: wt,
        };
        let net = [
            q(10.0, 0.0, 1.0),
            q(10.0, 10.0, w),
            q(0.0, 10.0, 1.0),
            q(-10.0, 10.0, w),
            q(-10.0, 0.0, 1.0),
        ];
        Curve::from(
            BSplineCurve::from_data(3, 4, 7, 2, &net, &[0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0])
                .unwrap(),
        )
    }

    /// The level top of the cut at z = 15: the half circle there.
    fn level_top() -> Curve {
        Curve::from(create_arc(p(0.0, 0.0, 15.0), 10.0, 0.0, 180.0).unwrap())
    }

    /// The secant on a curved face: the half cylinder cut level at z = 15 beside a flat wall
    /// whose top falls 0.5 a unit away from the corner (to (30, 0, 5)). Alone the wall carries the
    /// ruling up 5 sqrt 1.25 = 2.5 sqrt 5 and the cylinder (its top level, moved straight up its
    /// rulings) 5: the wall sets the corner, and the cylinder moves 2.5 sqrt 5 (its corner rising
    /// exactly as far as it moves, so the first step is exact up to the offset's fit). Grown by
    /// it, the cylinder is pi 10 (15 + 2.5 sqrt 5) (half of 2 pi r h) and has its corner at
    /// (10, 0, 15 + 2.5 sqrt 5); the wall, moved 5, grows from 200 by 20 2.5 sqrt 5.
    #[test]
    fn a_trimmed_cylinder_moves_on_to_meet_a_slanted_wall() {
        let rise = 2.5 * 5f64.sqrt();
        for how in ALL {
            let mut k = Kernel::default();
            let b = cylinder_corner(&mut k, level_top(), 5.0);
            let wall = face_at(&k, &b, p(20.0, 0.0, 10.0));
            let curved = face_at(&k, &b, p(0.0, 10.0, 15.0));
            let d = corner_distances(&mut k, &b, &[wall, curved], &[true, true], 5.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            assert!((d[0] - 5.0).abs() < 1e-12, "{how:?}: {d:?}");
            assert!((d[1] - rise).abs() < 1e-6, "{how:?}: {d:?}");
            let mut out =
                extend_trim_on_surface(&mut k, &b, curved.0, curved.1, d[1], how).unwrap();
            assert!(has_vertex(&out.brep, p(10.0, 0.0, 15.0 + rise)), "{how:?}");
            let want = 10.0 * PI * (15.0 + rise);
            let got = area(&k, &mut out);
            assert!((got - want).abs() < 1e-6 * want, "{how:?}: {got} vs {want}");
            let mut out = extend_trim(&mut k, &b, wall.0, wall.1, d[0]).unwrap();
            assert!(has_vertex(&out.brep, p(10.0, 0.0, 15.0 + rise)), "{how:?}");
            let want = 200.0 + 20.0 * rise;
            let got = area(&k, &mut out);
            assert!((got - want).abs() < 1e-9 * want, "{how:?}: {got} vs {want}");
        }
    }

    /// The other way round: the cylinder cut by the plane z = 15 - y / 2 beside a level wall
    /// (top at 15). Alone the cylinder's top meets its ruling at (10, 0) at 15 + 2.5 sqrt 5
    /// (`curved`'s `a_slanted_cut_grows_its_ellipse_up_the_cylinder`), higher than the wall's 20:
    /// the cylinder sets the corner and moves 5; the wall moves exactly 2.5 sqrt 5 (a straight
    /// edge of a plane), to 20 (15 + 2.5 sqrt 5) = 300 + 50 sqrt 5.
    #[test]
    fn a_level_wall_moves_on_to_meet_a_slanted_cylinder() {
        let rise = 2.5 * 5f64.sqrt();
        for how in ALL {
            let mut k = Kernel::default();
            let b = cylinder_corner(&mut k, slanted_top(), 15.0);
            let wall = face_at(&k, &b, p(20.0, 0.0, 15.0));
            let curved = face_at(&k, &b, p(0.0, 10.0, 10.0));
            let d = corner_distances(&mut k, &b, &[wall, curved], &[false, true], 5.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            assert!((d[0] - rise).abs() < 1e-9, "{how:?}: {d:?}");
            assert!((d[1] - 5.0).abs() < 1e-12, "{how:?}: {d:?}");
            let mut out = extend_trim(&mut k, &b, wall.0, wall.1, d[0]).unwrap();
            assert!(has_vertex(&out.brep, p(10.0, 0.0, 15.0 + rise)), "{how:?}");
            let want = 300.0 + 50.0 * 5f64.sqrt();
            let got = area(&k, &mut out);
            assert!((got - want).abs() < 1e-6 * want, "{how:?}: {got} vs {want}");
        }
    }
}
