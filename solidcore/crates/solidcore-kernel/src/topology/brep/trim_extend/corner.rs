//! Several faces of a sheet extended together past edges that meet at corners
//! ([`extend_trims_at_corners`]): each face's trim grown as one face's is (a plane's by
//! [`super::extend_trim`], a curved face's by [`super::curved::extend_trim_on_surface`]), the
//! side two grown faces share carried on so that both faces end on it at one point, and the
//! faces stitched again.
//!
//! Not upstream. Where two picked edges end at a vertex of a side their faces share (a corner:
//! two walls' tops at the edge between the walls), each face's grown trim carries that side on,
//! along the geodesic leaving its end along its tangent, to where the face's moved edge meets it.
//! The two faces generally carry it to different points: each moved edge lies `distance` from its
//! own edge across its own face, and the two edges meet the side at different angles (a wall
//! whose top falls more steeply away from the corner reaches farther up it). The corner is the
//! farther of the two, so that every face moves out at least `distance`: the face that falls
//! short moves its edge on, still parallel to the old one across its surface (its geodesic
//! offset, by a longer distance), until its moved edge meets the carried side there. The longer
//! distance is found by the secant rule on how far along the carried side the face's corner lies
//! (exact in one step where that is linear in the distance: a straight edge of a plane, or a
//! geodesic offset that runs on straight to a straight carried side, as on a cylinder or a wall
//! extruded straight). A face whose edge has corners at both ends is moved for each in turn, the
//! rounds repeated until every corner is one point ([`ROUNDS`]); distances only grow. The two
//! faces must carry the side along the same curve: where their carried pieces part (a side that
//! is a geodesic of one face but not of the other), the extension is refused.
//!
//! The faces not picked are kept as they are. Every face is built again in a new body from its
//! loops' 3D curves on its surface (the grown ones on their grown surfaces), facing as it did,
//! and the faces are stitched, so each side two faces share is one edge again; each corner's
//! carried side is checked to be one edge of both faces, and the result valid.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::error::{Result, SolidError};
use crate::geom::tol::USE_DEFAULT;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::extend::Continuity;
use crate::topology::brep::p1::{edges as brep_edges, faces as brep_faces};
use crate::topology::brep::p3::new_brep;
use crate::topology::brep::p4::stitch_faces;
use crate::topology::brep::side_extend::{faces_of, is_plane, on_edge};
use crate::topology::brep::validation::{check_brep_with_keys, CheckLevel};
use crate::topology::face::p1 as face_p1;
use crate::topology::face::p2 as fp2;
use crate::topology::loopuse::notify_ref;
use crate::topology::{Brep, EdgeId, FaceId};

use super::curved::extend_trim_on_surface;
use super::{build_into, extend_trim, loops_of, Built, Grown, NewCurve, TrimExtension};

const OP: &str = "topology::brep::trim_extend::corner::extend_trims_at_corners";

/// How far, as a multiple of the distance, a face that falls short of a corner may move its edge
/// to meet it: a face that would have to move farther meets the side at a shallow angle against
/// the other face's, and its extension would run far past what was asked.
pub const STRETCH: f64 = 4.0;

/// How many rounds over the corners settle them: a face moved for one corner moves its other
/// corner too, so a chain of faces settles one face a round.
pub const ROUNDS: usize = 8;

/// Secant steps that find the distance a face moves to meet a corner.
const STEPS: u32 = 24;

/// The refusal of two faces that carry the side they share along different curves.
const PARTS: &str =
    "the faces carry the side they share on along different curves: their extensions part";

/// The refusal of a face that would have to move more than [`STRETCH`] times the distance.
const SHALLOW: &str = "a face would have to move its edge more than four times the distance to \
     meet its neighbour at the corner (they meet the side they share at very different angles)";

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// The sheet extended by [`extend_trims_at_corners`]: a new body, each old face and its new one,
/// each old edge and the edge it is now (`None` for an edge with no counterpart), and the
/// distance each picked edge moved, in the order of the picks.
#[derive(Debug)]
pub struct CornerExtension {
    /// The new body.
    pub brep: Brep,
    /// Each face of the sheet and its face in `brep`.
    pub faces: Vec<(FaceId, FaceId)>,
    /// Each edge of the sheet and its edge in `brep` (a moved or lengthened edge's is the new
    /// one; a shared side's the one the stitch kept).
    pub edges: Vec<(EdgeId, Option<EdgeId>)>,
    /// How far each picked edge moved across its face: the distance asked, or farther for a face
    /// that moved on to meet a corner.
    pub distances: Vec<f64>,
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

/// The sheet `b` with each picked edge (`picks`: a face and an edge of its outer loop that no
/// other face shares, one edge a face) moved `distance` outward across its face as one face's
/// trim grows ([`extend_trim`] on a plane, [`extend_trim_on_surface`] on a curved surface, its
/// surface continued as `how` says), the faces meeting at corners (a side two picked faces share,
/// between their picked edges) carried on to one point (module docs), the other faces kept, as a
/// new body. `b` is unchanged.
///
/// # Errors
///
/// - `InvalidInput`: a distance not finite and positive; no picks; a picked edge not on its
///   face's outer loop, or shared by two faces;
/// - `Unsupported`: two picked edges of one face (not supported yet); a picked edge whose face
///   shares the side at its end with a face whose edge at that corner is not picked, or with more
///   than one face; faces picked at the two ends of a side they share; a face's grown trim
///   that does not carry the side on, or whose corner does not move on along it as the face's
///   edge moves out; a face that would have to move more than [`STRETCH`] times the distance; two
///   faces that carry their side along different curves (their extensions part); corners that
///   do not settle in [`ROUNDS`] rounds; a sheet that is not valid once stitched, or whose
///   carried side is not one edge of both faces;
/// - `NotConverged`: the secant rule not meeting a corner within a tenth of the tolerance in
///   twenty-four steps;
/// - those of the faces' grown trims ([`extend_trim`], [`extend_trim_on_surface`]), the face
///   constructor and the stitch.
pub fn extend_trims_at_corners(
    k: &mut Kernel,
    b: &Brep,
    picks: &[(FaceId, EdgeId)],
    distance: f64,
    how: Continuity,
) -> Result<CornerExtension> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    if picks.is_empty() {
        return Err(SolidError::invalid_input(OP, "no edge picked"));
    }
    let tol = b.tolerance();
    // the sides at each picked edge's ends, in its face's outer loop
    let mut sides: Vec<[EdgeId; 2]> = Vec::new();
    for (i, &(f, e)) in picks.iter().enumerate() {
        if picks.iter().take(i).any(|&(g, _)| g == f) {
            return Err(unsupported(
                "two picked edges of one face (not supported yet)",
            ));
        }
        if faces_of(b, e)?.as_slice() != [f] {
            return Err(SolidError::invalid_input(OP, "an edge between two faces"));
        }
        sides.push(sides_at(k, b, f, e)?);
    }
    let corners = corners_of(b, picks, &sides)?;

    // each face grown by the distance, then moved on where it falls short of a corner
    let mut moved: Vec<f64> = picks.iter().map(|_| distance).collect();
    let mut made: Vec<TrimExtension> = Vec::new();
    for &(f, e) in picks {
        made.push(grow(k, b, f, e, distance, how)?);
    }
    let mut settled = false;
    for _ in 0..ROUNDS {
        let mut changed = false;
        for c in &corners {
            let pa = corner_on(pick_of(&made, c.a)?, c, tol)?.0;
            let pb = corner_on(pick_of(&made, c.b)?, c, tol)?.0;
            if (pa - pb).length() <= 0.5 * tol {
                continue;
            }
            // the face whose corner is the nearer moves on to the farther
            let (short, from, target) = if (pa - c.at).length() < (pb - c.at).length() {
                (c.a, pa, pb)
            } else {
                (c.b, pb, pa)
            };
            let (f, e) = *picks
                .get(short)
                .ok_or_else(|| SolidError::invalid_input(OP, "a pick"))?;
            let now = *moved
                .get(short)
                .ok_or_else(|| SolidError::invalid_input(OP, "a pick"))?;
            let (d, m) = reach(k, b, (f, e), how, c, (now, from), target, distance, tol)?;
            if let (Some(x), Some(y)) = (moved.get_mut(short), made.get_mut(short)) {
                *x = d;
                *y = m;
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
            "corners whose faces do not settle on one point each (a ring of corners)",
        ));
    }

    // the new body: each face of the sheet in its order, grown or as it was
    let mut nb = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    nb.set_tolerance(tol);
    let mut face_map = Vec::new();
    let mut pre: Vec<(EdgeId, EdgeId)> = Vec::new();
    for f in brep_faces(b, None)? {
        let (nf, edges) = match picks.iter().position(|&(g, _)| g == f) {
            Some(i) => {
                let m = pick_of(&made, i)?;
                // a new edge continues the old edge mapped to it; an added one none
                let back = |e: EdgeId| m.edges.iter().find(|&&(_, n)| n == e).map(|&(o, _)| o);
                rebuilt(k, &mut nb, &m.brep, m.face, &back, tol)?
            }
            None => rebuilt(k, &mut nb, b, f, &Some::<EdgeId>, tol)?,
        };
        face_map.push((f, nf));
        pre.extend(edges);
    }
    // each new edge's middle, before the stitch keeps one edge of each shared side
    let mut middles: Vec<(EdgeId, EdgeId, Point3)> = Vec::new();
    for (old, new) in pre {
        if middles.iter().any(|&(o, _, _)| o == old) {
            continue;
        }
        middles.push((old, new, middle(k, &nb, new)?));
    }
    // a point on each piece of each corner's carried side
    let mut carried: Vec<Point3> = Vec::new();
    for c in &corners {
        let m = pick_of(&made, c.a)?;
        for e in corner_on(m, c, tol)?.1 {
            carried.push(middle(k, &m.brep, e)?);
        }
    }
    let _stitched = stitch_faces(k, &mut nb, tol, None, false)?;
    nb.refresh_cached_topology();
    let check = check_brep_with_keys(k, &mut nb, CheckLevel::Level2, &notify_ref)?;
    if !check.is_valid() {
        return Err(unsupported("the extended sheet is not valid"));
    }
    if brep_faces(&nb, None)?.len() != face_map.len() {
        return Err(unsupported("the extended sheet is not as many faces"));
    }
    // each corner's carried side one edge of both its faces
    let near = 10.0 * tol.max(1e-9);
    let live = brep_edges(&nb, None)?;
    for p in carried {
        let mut shared = false;
        for &x in &live {
            if on_edge(k, &nb, x, p, near) && faces_of(&nb, x)?.len() == 2 {
                shared = true;
            }
        }
        if !shared {
            return Err(unsupported(PARTS));
        }
    }

    // each old edge: its new edge where it survived the stitch, else the edge through its middle
    let mut edge_map = Vec::new();
    for old in brep_edges(b, None)? {
        let now = match middles.iter().find(|&&(o, _, _)| o == old) {
            Some(&(_, new, _)) if live.contains(&new) => Some(new),
            Some(&(_, _, m)) => live.iter().copied().find(|&x| on_edge(k, &nb, x, m, near)),
            None => None,
        };
        edge_map.push((old, now));
    }
    Ok(CornerExtension {
        brep: nb,
        faces: face_map,
        edges: edge_map,
        distances: moved,
    })
}

/// The grown trim of pick `i`.
fn pick_of(made: &[TrimExtension], i: usize) -> Result<&TrimExtension> {
    made.get(i)
        .ok_or_else(|| SolidError::invalid_input(OP, "a pick"))
}

/// The edges before and after `e` in face `f`'s outer loop: the sides at its start and end.
fn sides_at(k: &Kernel, b: &Brep, f: FaceId, e: EdgeId) -> Result<[EdgeId; 2]> {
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
        return Err(unsupported("an outer loop of fewer than three edges"));
    }
    // the loop's neighbours of `at`, round its end (no division: `at` < `n`)
    let before = outer
        .get(if at == 0 { n - 1 } else { at - 1 })
        .ok_or_else(|| SolidError::invalid_input(OP, "the edge before"))?;
    let after = outer
        .get(if at + 1 == n { 0 } else { at + 1 })
        .ok_or_else(|| SolidError::invalid_input(OP, "the edge after"))?;
    Ok([before.edge, after.edge])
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

/// The corners of the picks: each side at a picked edge's end that another face shares, with
/// that face's pick at the same end of it. A side only the picked face bounds is free.
fn corners_of(b: &Brep, picks: &[(FaceId, EdgeId)], sides: &[[EdgeId; 2]]) -> Result<Vec<Corner>> {
    let mut out: Vec<Corner> = Vec::new();
    for (i, (&(f, e), ends)) in picks.iter().zip(sides).enumerate() {
        for &side in ends {
            if out.iter().any(|c| c.side == side) {
                continue;
            }
            let others: Vec<FaceId> = faces_of(b, side)?.into_iter().filter(|&g| g != f).collect();
            let g = match others.as_slice() {
                [] => continue,
                [g] => *g,
                _ => {
                    return Err(unsupported(
                        "a side at a picked edge's end that three faces share",
                    ))
                }
            };
            let j = picks
                .iter()
                .zip(sides)
                .position(|(&(h, _), s)| h == g && s.contains(&side))
                .ok_or_else(|| {
                    unsupported(
                        "a side the picked edge's face shares with a face whose edge at that corner is not picked",
                    )
                })?;
            let (at, far) = shared_end(b, e, side)?;
            let (_, other_e) = *picks
                .get(j)
                .ok_or_else(|| SolidError::invalid_input(OP, "a pick"))?;
            let (other_at, _) = shared_end(b, other_e, side)?;
            if (other_at - at).length() > 10.0 * b.tolerance().max(1e-9) {
                return Err(unsupported(
                    "faces picked at the two ends of a side they share",
                ));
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

/// Face `f` of `b` with its edge `e` moved `d` outward across it: a plane's trim grown in the
/// plane ([`extend_trim`], the same for every continuation), a curved face's on its surface
/// continued as `how` says ([`extend_trim_on_surface`]).
fn grow(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    d: f64,
    how: Continuity,
) -> Result<TrimExtension> {
    if is_plane(b, f)? {
        extend_trim(k, b, f, e, d)
    } else {
        extend_trim_on_surface(k, b, f, e, d, how)
    }
}

/// Where the grown trim `made` carries corner `c`'s side to, and its edges along the side: the
/// side lengthened (its far end kept, the other moved on to the corner), or kept with a piece
/// carried on from the corner's vertex to the corner.
fn corner_on(made: &TrimExtension, c: &Corner, tol: f64) -> Result<(Point3, Vec<EdgeId>)> {
    let near = 10.0 * tol.max(1e-9);
    let close = |p: Point3, q: Point3| (p - q).length() <= near;
    let ends = |e: EdgeId| -> Result<[Point3; 2]> {
        let [a, z] = made.brep.edge(e)?.vertices;
        Ok([made.brep.vertex(a)?.point, made.brep.vertex(z)?.point])
    };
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
    let [p, q] = ends(s)?;
    for (x, y) in [(p, q), (q, p)] {
        // lengthened: from its far end on past the corner's vertex
        if close(x, c.far) && !close(y, c.at) && !close(y, c.far) {
            return Ok((y, vec![s]));
        }
    }
    // kept: a piece carried on from the corner's vertex
    for &a in &made.added {
        let [p, q] = ends(a)?;
        for (x, y) in [(p, q), (q, p)] {
            if close(x, c.at) && !close(y, c.at) {
                return Ok((y, vec![s, a]));
            }
        }
    }
    Err(unsupported(
        "a grown trim that does not carry the side at a corner on",
    ))
}

/// Pick `pick` moved on from distance `from.0` (its corner `from.1` on corner `c`'s side) until
/// its corner is `target` (farther along the side): the distance, by the secant rule on how far
/// along the side its corner lies, and the grown trim there. `distance` is the one asked.
#[allow(clippy::too_many_arguments)]
fn reach(
    k: &mut Kernel,
    b: &Brep,
    pick: (FaceId, EdgeId),
    how: Continuity,
    c: &Corner,
    from: (f64, Point3),
    target: Point3,
    distance: f64,
    tol: f64,
) -> Result<(f64, TrimExtension)> {
    let want = (target - c.at).length();
    let (mut d0, w0) = from;
    let r0 = (w0 - c.at).length();
    if r0.is_nan() || r0 <= tol {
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
        let made = grow(k, b, pick.0, pick.1, d1, how)?;
        let (w1, _) = corner_on(&made, c, tol)?;
        let g1 = (w1 - c.at).length() - want;
        if g1.abs() <= 0.1 * tol {
            // as far along: the same point, unless the faces carry the side differently
            if (w1 - target).length() > tol {
                return Err(unsupported(PARTS));
            }
            return Ok((d1, made));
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

/// Face `f` of `src` built again in `nb` from its loops' 3D curves on its own surface (over the
/// surface's whole box), facing as it did; each curve's edge named as `from` names the edge it
/// came from (`None`: an added one). Its new face, and each old edge (as `from` names it) with
/// its new edge.
fn rebuilt(
    k: &mut Kernel,
    nb: &mut Brep,
    src: &Brep,
    f: FaceId,
    from: &dyn Fn(EdgeId) -> Option<EdgeId>,
    tol: f64,
) -> Result<(FaceId, Vec<(EdgeId, EdgeId)>)> {
    let surface = src
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?
        .clone();
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let mut counts = Vec::new();
    let mut curves = Vec::new();
    for l in loops_of(k, src, f)? {
        counts.push(l.len());
        for u in l {
            curves.push(NewCurve {
                from: from(u.edge),
                orientation: u.orientation(),
                curve: u.curve,
            });
        }
    }
    let same = match fp2::upward_faceuse(src, f)? {
        Some(fu) => src.faceuse(fu)?.orientation == OrientType::Same,
        None => true,
    };
    let Built { face, edges, .. } = build_into(
        k,
        nb,
        Grown {
            surface,
            domain,
            counts,
            curves,
            tol,
        },
    )?;
    // built facing the surface's normal (`build_into`)
    if !same {
        face_p1::flip_face_orientation(nb, face)?;
        nb.refresh_cached_topology();
    }
    Ok((face, edges))
}

/// The point at the middle of edge `e`'s interval.
fn middle(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Point3> {
    let r = b.edge(e)?;
    let c = r
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge without a curve"))?;
    c.evaluate_point(k, r.interval.mid())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::Curve;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::extent2d::Extent2d;
    use crate::math::{det, Vec2, Vec3};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::math::CPoint;
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::surface::cone::Cone;
    use crate::surface::plane::Plane;
    use crate::surface::surface::Surface;

    const TOL: f64 = 1e-6;
    const PI: f64 = std::f64::consts::PI;

    fn p(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    fn line(a: Point3, b: Point3) -> Curve {
        Curve::from(create_line_segment(a, b).unwrap())
    }

    /// The plane face through `points` (in order round it, counter-clockwise seen from
    /// `x` × `y`) on the plane through the origin with axes `x`, `y`, built into `nb`.
    fn plane_face(k: &mut Kernel, nb: &mut Brep, x: Vec3, y: Vec3, points: &[Point3]) -> FaceId {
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
            tol: TOL,
        };
        build_into(k, nb, g).unwrap().face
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

    fn sheet(k: &mut Kernel) -> Brep {
        let mut nb = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
        nb.set_tolerance(TOL);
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
        let (x, y, z) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let third = 40.0 / 3.0;
        plane_face(
            k,
            &mut nb,
            x,
            y,
            &[
                p(0.0, 0.0, 0.0),
                p(20.0, 0.0, 0.0),
                p(20.0, third, 0.0),
                p(10.0, 20.0, 0.0),
                p(0.0, 20.0, 0.0),
            ],
        );
        plane_face(
            k,
            &mut nb,
            y,
            z,
            &[
                p(0.0, 0.0, 0.0),
                p(0.0, 20.0, 0.0),
                p(0.0, 20.0, 2.0),
                p(0.0, 0.0, 8.0),
            ],
        );
        plane_face(
            k,
            &mut nb,
            z,
            x,
            &[
                p(0.0, 0.0, 0.0),
                p(0.0, 0.0, 8.0),
                p(20.0, 0.0, 4.0),
                p(20.0, 0.0, 0.0),
            ],
        );
        stitched(k, nb)
    }

    /// The edge of `b` through `at`.
    fn edge_at(k: &Kernel, b: &Brep, at: Point3) -> EdgeId {
        *b.edge_list()
            .iter()
            .find(|&&e| on_edge(k, b, e, at, 1e-6))
            .expect("an edge through the point")
    }

    /// The face of `b` (one face) the edge through `at` bounds.
    fn face_at(k: &Kernel, b: &Brep, at: Point3) -> (FaceId, EdgeId) {
        let e = edge_at(k, b, at);
        (faces_of(b, e).unwrap()[0], e)
    }

    fn area(k: &Kernel, b: &mut Brep, f: FaceId) -> f64 {
        crate::mass::integrator::properties::face_area(k, b, f, 1e-10).unwrap()
    }

    fn has_vertex(b: &Brep, at: Point3) -> bool {
        b.vertex_list()
            .iter()
            .any(|&v| (b.vertex(v).unwrap().point - at).length() < 1e-6)
    }

    /// Both trimmed wall tops of the flat corner extended 5. Alone, wall A (its top falling 0.3 a
    /// unit of y) would carry the shared edge up to z = 8 + 5 sqrt 1.09 and wall B (falling 0.2)
    /// to 8 + 5 sqrt 1.04; the corner is the higher, so A moves 5 and B moves on, parallel, to
    /// rise 5 sqrt 1.09 too (5 sqrt(1.09 / 1.04) across it). Each wall grows by its width times
    /// that rise: A from 160 - 60 = 100 to 100 + 100 sqrt 1.09, B from 160 - 40 = 120 to
    /// 120 + 100 sqrt 1.09; the floor stays 400 - 100 / 3. One sheet of three faces, ten edges,
    /// the walls sharing the edge from the origin to the new corner. Every continuity the same
    /// (planes).
    #[test]
    fn an_all_flat_trimmed_corner_meets_on_one_edge() {
        let rise = 5.0 * 1.09f64.sqrt();
        for how in [
            Continuity::Natural,
            Continuity::Tangent,
            Continuity::Curvature,
        ] {
            let mut k = Kernel::default();
            let b = flat_corner(&mut k);
            assert_eq!((b.face_list().len(), b.edge_list().len()), (3, 10));
            let a = face_at(&k, &b, p(0.0, 10.0, 5.0));
            let bb = face_at(&k, &b, p(10.0, 0.0, 6.0));
            let floor = faces_of(&b, edge_at(&k, &b, p(15.0, 50.0 / 3.0, 0.0))).unwrap()[0];
            let mut out = extend_trims_at_corners(&mut k, &b, &[a, bb], 5.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            let [da, db] = out.distances[..] else {
                panic!("two distances")
            };
            assert!((da - 5.0).abs() < 1e-12, "{how:?}: {da}");
            assert!(
                (db - 5.0 * (1.09f64 / 1.04).sqrt()).abs() < 1e-9,
                "{how:?}: {db}"
            );
            let nb = &out.brep;
            assert_eq!(
                (nb.face_list().len(), nb.edge_list().len()),
                (3, 10),
                "{how:?}"
            );
            for at in [
                p(0.0, 0.0, 8.0 + rise),
                p(0.0, 20.0, 2.0 + rise),
                p(20.0, 0.0, 4.0 + rise),
            ] {
                assert!(has_vertex(nb, at), "{how:?}: no vertex at {at:?}");
            }
            // the walls share one edge up to the new corner
            let corner = edge_at(&k, nb, p(0.0, 0.0, 8.0 + 0.5 * rise));
            assert_eq!(faces_of(nb, corner).unwrap().len(), 2, "{how:?}");
            let new = |f: FaceId| out.faces.iter().find(|(o, _)| *o == f).unwrap().1;
            let want = [
                (a.0, 100.0 + 100.0 * 1.09f64.sqrt()),
                (bb.0, 120.0 + 100.0 * 1.09f64.sqrt()),
                (floor, 400.0 - 100.0 / 3.0),
            ];
            for (f, w) in want {
                let nf = new(f);
                let got = area(&k, &mut out.brep, nf);
                assert!((got - w).abs() < 1e-9 * w, "{how:?}: {got} vs {w}");
            }
        }
    }

    /// The flat corner with only wall A's top picked: extending it would run past wall B, whose
    /// edge at that corner is not picked. Refused, and so are two edges of one face, the shared
    /// edge itself, and a distance not finite.
    #[test]
    fn a_corner_refuses_what_it_cannot_build() {
        let mut k = Kernel::default();
        let b = flat_corner(&mut k);
        let a = face_at(&k, &b, p(0.0, 10.0, 5.0));
        let bb = face_at(&k, &b, p(10.0, 0.0, 6.0));
        let e = extend_trims_at_corners(&mut k, &b, &[a], 5.0, Continuity::Natural).unwrap_err();
        assert!(format!("{e:?}").contains("not picked"), "{e:?}");
        let far = edge_at(&k, &b, p(0.0, 20.0, 1.0));
        let e = extend_trims_at_corners(&mut k, &b, &[a, bb, (a.0, far)], 5.0, Continuity::Natural)
            .unwrap_err();
        assert!(
            format!("{e:?}").contains("two picked edges of one face"),
            "{e:?}"
        );
        let shared = edge_at(&k, &b, p(0.0, 0.0, 4.0));
        let e = extend_trims_at_corners(&mut k, &b, &[(a.0, shared)], 5.0, Continuity::Natural)
            .unwrap_err();
        assert!(format!("{e:?}").contains("between two faces"), "{e:?}");
        for d in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
            assert!(
                extend_trims_at_corners(&mut k, &b, &[a, bb], d, Continuity::Natural).is_err(),
                "{d}"
            );
        }
        assert!(extend_trims_at_corners(&mut k, &b, &[], 5.0, Continuity::Natural).is_err());
    }

    /// Two flat walls at a corner, wall A on x = 0 one unit wide with its top falling 5 a unit
    /// (from (0, 0, 8) to (0, 1, 3)), wall B on y = 0 with a level top at z = 8. Extended 5, A
    /// alone would carry the corner up 5 sqrt 26 = 25.5, and B would have to move 25.5, past
    /// four times the distance: refused as too shallow rather than built far past what was asked.
    #[test]
    fn a_corner_too_shallow_to_meet_is_refused() {
        let mut k = Kernel::default();
        let mut nb = sheet(&mut k);
        let (x, y, z) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        plane_face(
            &mut k,
            &mut nb,
            y,
            z,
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
            z,
            x,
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
        let e =
            extend_trims_at_corners(&mut k, &b, &[a, bb], 5.0, Continuity::Natural).unwrap_err();
        assert!(
            format!("{e:?}").contains("four times the distance"),
            "{e:?}"
        );
    }

    /// The half cylinder of radius 10 about z (from (10, 0) over (0, 10) to (-10, 0), 20 high)
    /// cut by the plane z = 15 - y / 2: its top the half ellipse from (10, 0, 15) over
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

    /// The trimmed half cylinder of [`slanted_top`] and a flat wall on y = 0 from x = 10 to 30,
    /// 15 high (the plane's height there), sharing the cylinder's ruling at (10, 0), built into
    /// one sheet. Wall A's loop runs the ruling up, the cylinder's down.
    fn cylinder_corner(k: &mut Kernel) -> Brep {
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
                curve(slanted_top(), OrientType::Opposite),
                curve(
                    line(p(10.0, 0.0, 15.0), p(10.0, 0.0, 0.0)),
                    OrientType::Same,
                ),
            ],
            tol: TOL,
        };
        build_into(k, &mut nb, g).unwrap();
        let (x, z) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        plane_face(
            k,
            &mut nb,
            z,
            x,
            &[
                p(10.0, 0.0, 0.0),
                p(10.0, 0.0, 15.0),
                p(30.0, 0.0, 15.0),
                p(30.0, 0.0, 0.0),
            ],
        );
        stitched(k, nb)
    }

    /// The flat wall's level top and the cylinder's slanted one extended 5 together. Alone the
    /// cylinder's top meets its ruling at (10, 0) at z = 15 + 2.5 sqrt 5 = 20.590 (unrolled, its
    /// parallel curve carried on along its end tangent, slope -1/2: `curved`'s
    /// `a_slanted_cut_grows_its_ellipse_up_the_cylinder`), higher than the flat wall's 20: the
    /// cylinder sets the corner and is what it is alone, area 150 pi - 100 + 5 L - 25 atan(1/2)
    /// + 12.5 (L the old top's length); the flat wall moves on 2.5 sqrt 5, to 20 (15 + 2.5 sqrt 5)
    /// = 300 + 50 sqrt 5. The two share one edge, the ruling up to the corner, on both surfaces.
    /// Every continuity: the cylinder is continued only along its rulings.
    #[test]
    fn a_flat_wall_meets_a_trimmed_cylinder_at_its_corner() {
        let n = 256;
        let length = (0..n)
            .map(|i| {
                let c = det::cos(PI * f64::from(i) / f64::from(n));
                (1.0 + 0.25 * c * c).sqrt()
            })
            .sum::<f64>()
            * 10.0
            * PI
            / f64::from(n);
        let cylinder = 150.0 * PI - 100.0 + 5.0 * length - 25.0 * det::atan(0.5) + 12.5;
        let rise = 2.5 * 5f64.sqrt();
        for how in [
            Continuity::Natural,
            Continuity::Tangent,
            Continuity::Curvature,
        ] {
            let mut k = Kernel::default();
            let b = cylinder_corner(&mut k);
            let wall = face_at(&k, &b, p(20.0, 0.0, 15.0));
            let curved = face_at(&k, &b, p(0.0, 10.0, 10.0));
            let mut out = extend_trims_at_corners(&mut k, &b, &[wall, curved], 5.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            let [dw, dc] = out.distances[..] else {
                panic!("two distances")
            };
            assert!((dw - rise).abs() < 1e-7, "{how:?}: {dw}");
            assert!((dc - 5.0).abs() < 1e-12, "{how:?}: {dc}");
            let nb = &out.brep;
            assert_eq!(nb.face_list().len(), 2, "{how:?}");
            assert!(has_vertex(nb, p(10.0, 0.0, 15.0 + rise)), "{how:?}");
            let shared = edge_at(&k, nb, p(10.0, 0.0, 10.0));
            assert_eq!(faces_of(nb, shared).unwrap().len(), 2, "{how:?}");
            let new = |f: FaceId| out.faces.iter().find(|(o, _)| *o == f).unwrap().1;
            let (nw, nc) = (new(wall.0), new(curved.0));
            let got = area(&k, &mut out.brep, nw);
            let want = 300.0 + 50.0 * 5f64.sqrt();
            assert!(
                (got - want).abs() < 1e-7 * want,
                "{how:?}: wall {got} vs {want}"
            );
            let got = area(&k, &mut out.brep, nc);
            assert!(
                (got - cylinder).abs() < 1e-6 * cylinder,
                "{how:?}: cylinder {got} vs {cylinder}"
            );
        }
    }
}
