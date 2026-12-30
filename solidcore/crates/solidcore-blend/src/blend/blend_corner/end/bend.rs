//! The End of one blend at a slight bend of its edge (tangency-labs/solidcraft#43530): where the
//! bend is a corner of the part rather than a smooth vertex, on the face past it.
//!
//! Upstream: none.

use super::{
    curve_of, edge_of, face_of, leaving_vertex, radial_of, solver_edgeuse, solver_surface,
};
use crate::blend::fillet_corner::p1::nurbs_curve;
use crate::blend::fillet_solver::p1::FilletSolver;
use crate::error::Result;
use crate::geom::tol::zone_tol3d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, PI};
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// The bend (radians, 2 degrees) up to which an edge that a blended edge runs on into continues it
/// whatever the blend's size: the bend a picked edge's tangent chain runs on over.
pub const SMOOTH_BEND: f64 = 2.0 * (PI / 180.0);

/// The solver that blends an edge use, if any.
type SolverOf<'a, 's> = &'a dyn Fn(EdgeuseId) -> Option<&'s FilletSolver>;

/// What [`ends_on_the_face_past_a_bend`] finds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PastBend {
    /// The End fits on the face C past the bend. How far from the vertex on C it reaches beside
    /// C's own edges (0 where it stays on them): C's surface is continued as far.
    Ends(f64),
    /// It would, but for an edge past the bend that ends before the blend's rail meets it.
    TooShort,
    /// The End stays at the vertex: no such corner, or something else is in its way.
    Blocked,
}

/// One of the blended edge's two faces F at the vertex.
struct Side {
    /// F.
    face: FaceId,
    /// The unit direction into F, square to the blended edge.
    into: Vec3,
    /// How far along `into` the blend's rail runs from the edge.
    rail: f64,
}

/// Not the fork's (tangency-labs/solidcraft#43530): whether the blend of `fil_eu`, one that keeps
/// its offsets, ends on the third face C of a corner of three where [`super::end_at_smooth_vertex`] finds
/// an edge it runs on into. A bend past [`SMOOTH_BEND`] is a corner of the part, and there the
/// blend ends as at any sharper one, wherever that End fits on the edges.
///
/// The three edges at `vertex` are straight, C is flat, and E meets it at [`SMOOTH_BEND`] or more:
/// a shallower face continues E, also where its own edge turns further aside in it. The rail on each face F of the blended
/// edge E runs along E and meets the line of F's other edge there, on C. Where that edge turns
/// towards the rail, they meet on it: the End fits where the edge is long enough for it and for the
/// blend ending on it from its other vertex ([`taken_along`]), and where nothing else of F or C
/// lies in the part of them it takes past the vertex ([`is_clear`]). Where the edge turns away,
/// they meet on its line carried back beside E: the End fits where E is long enough for it and for
/// what E's other end takes ([`taken_at_end`]), and where nothing else of the two faces F lies in
/// the band of the blend over that stretch of E. Else the blend ends square to E at the vertex, as
/// at a smooth one.
///
/// Where only an edge past the bend is too short for the End, with no other blend on it, that is
/// told apart ([`PastBend::TooShort`]), also where the face on its other side is narrower than the
/// blend: the blend may run out over that edge's far end (#41815).
///
/// # Errors
/// `SM_ERR_NULL_POINTER` for an edge use without face, radial or edge; those of the evaluations.
pub fn ends_on_the_face_past_a_bend(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    fil_eu: EdgeuseId,
    all_eus: &[EdgeuseId],
    solver_of: SolverOf<'_, '_>,
) -> Result<PastBend> {
    let e = edge_of(target, fil_eu)?;
    let at = vertex::point(target, vertex)?;
    let mut others: Vec<EdgeId> = Vec::new();
    for &eu in all_eus {
        let other = edge_of(target, eu)?;
        if other != e && !others.contains(&other) {
            others.push(other);
        }
    }
    let &[o0, o1] = others.as_slice() else {
        return Ok(PastBend::Blocked);
    };
    let Some((far, along, length)) = straight_from(k, target, e, vertex)? else {
        return Ok(PastBend::Blocked);
    };
    let Some(fs) = solver_of(fil_eu) else {
        return Ok(PastBend::Blocked);
    };
    let Some(sides) = blend_sides(k, target, vertex, fil_eu, along, fs)? else {
        return Ok(PastBend::Blocked);
    };
    let mut past: Option<(FaceId, FaceId)> = None;
    let mut reached = 0.0_f64;
    // whether an edge E runs on into ends before the rail meets it, and one it does not
    let (mut short, mut narrow) = (false, false);
    // how much of E the End takes
    let mut back = 0.0_f64;
    // where the End meets the two edges, if on them
    let mut met = Vec::new();
    for o in [o0, o1] {
        let on = edge::faces(target, o, None)?;
        let Some(side) = sides.iter().find(|s| on.contains(&s.face)) else {
            return Ok(PastBend::Blocked);
        };
        let Some(&c) = on.iter().find(|&&f| f != side.face) else {
            return Ok(PastBend::Blocked);
        };
        // one other edge on each side, both on C
        if sides.iter().any(|s| s.face == c)
            || past.is_some_and(|(first, seen)| first == side.face || seen != c)
        {
            return Ok(PastBend::Blocked);
        }
        past = Some((side.face, c));
        let Some((end, leave, reach)) = straight_from(k, target, o, vertex)? else {
            return Ok(PastBend::Blocked);
        };
        // how far the edge goes along E and into F
        let (run, rise) = (leave.dot(along), leave.dot(side.into));
        if run < 0.0 && rise.abs() < det::sin(SMOOTH_BEND) {
            return Ok(PastBend::Blocked);
        }
        if rise > 0.0 {
            let hit = at + leave * (side.rail / rise);
            let taken = taken_along(k, target, o, end, leave, [side.face, c], solver_of)?;
            if side.rail / rise > reach && taken <= 0.0 {
                if run < 0.0 {
                    short = true;
                } else {
                    narrow = true;
                }
                continue;
            }
            if side.rail / rise + taken > reach
                || (run < 0.0
                    && !is_clear(
                        k,
                        target,
                        side.face,
                        &[e, o],
                        &[at, at + side.into * side.rail, hit],
                    )?)
            {
                return Ok(PastBend::Blocked);
            }
            met.push(hit);
        } else {
            // (where it leaves back along E: a reflex corner, whose rail runs on over F itself)
            let taken = taken_at_end(k, target, e, far, along, side, solver_of)?;
            let stretch = side.rail * run / rise;
            if run >= 0.0 || stretch + taken > length {
                return Ok(PastBend::Blocked);
            }
            back = back.max(stretch);
            reached = reached.max(side.rail / -rise);
        }
    }
    let Some((_, c)) = past else {
        return Ok(PastBend::Blocked);
    };
    let face = target.face(c)?;
    let tol = zone_tol3d(k, face.tolerance);
    let Some(surface) = face.surface.as_ref() else {
        return Ok(PastBend::Blocked);
    };
    let plane = surface.is_planar(k, tol)?;
    // (a face that E runs on into at a smooth bend continues it, however far the edges bend within it)
    if !plane.is_planar
        || !plane
            .normal
            .unitize()
            .is_ok_and(|n| along.dot(n).abs() >= det::sin(SMOOTH_BEND))
    {
        return Ok(PastBend::Blocked);
    }
    if short || narrow {
        return Ok(if short && back <= 0.0 {
            PastBend::TooShort
        } else {
            PastBend::Blocked
        });
    }
    if let &[h0, h1] = met.as_slice() {
        if !is_clear(k, target, c, &[o0, o1], &[at, h0, h1])? {
            return Ok(PastBend::Blocked);
        }
    }
    if back > 0.0 {
        for side in &sides {
            let (along, into) = (along * back, side.into * side.rail);
            let band = [at, at + along, at + along + into, at + into];
            if !is_clear(k, target, side.face, &[e, o0, o1], &band)? {
                return Ok(PastBend::Blocked);
            }
        }
    }
    Ok(PastBend::Ends(reached))
}

/// The straight edge `e` seen from its end `from`: its other end, its unit direction and its
/// length; `None` where it is closed, of no length or not straight.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` for an edge without curve; those of the vertex lookups.
fn straight_from(
    k: &Kernel,
    target: &Brep,
    e: EdgeId,
    from: VertexId,
) -> Result<Option<(VertexId, Vec3, f64)>> {
    let Some(far) = edge::other_vertex(target, e, Some(from))? else {
        return Ok(None);
    };
    let run = vertex::point(target, far)? - vertex::point(target, from)?;
    let tol = vertex::corner::xsect_tol_3d_of_brep(k, target);
    if !curve_of(target, e)?.is_linear(k, tol, false)?.linear {
        return Ok(None);
    }
    Ok(run.unitize().ok().map(|d| (far, d, run.length())))
}

/// The two faces of the blended edge of `fil_eu` at `vertex`, taken as flat there: with `t` the
/// angle between the directions into them square to the edge (whose unit tangent is `along`), and
/// `a`, `b` the offsets of the blend's centre from this face and the other, the rail runs at
/// `(b + a cos t) / sin t` from the edge. `None` where the solver has other faces or the two
/// faces run on into each other.
///
/// # Errors
/// Those of the binormals and of the solver's surfaces.
fn blend_sides(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    fil_eu: EdgeuseId,
    along: Vec3,
    fs: &FilletSolver,
) -> Result<Option<[Side; 2]>> {
    let e = edge_of(target, fil_eu)?;
    let ivl = edge::interval(target, e)?;
    let t = if edge::start_vertex(target, e)? == Some(vertex) {
        ivl.min()
    } else {
        ivl.max()
    };
    let radial = radial_of(target, fil_eu)?;
    let mut read = |eu: EdgeuseId| -> Result<Option<(FaceId, Vec3, f64)>> {
        let face = face_of(target, eu)?;
        let b = evaluate_binormal(k, target, eu, t, true, &BinormalOptions::default())?.binormal;
        let Ok(into) = (b - along * b.dot(along)).unitize() else {
            return Ok(None);
        };
        for j in 0..2 {
            if face_of(target, solver_edgeuse(fs, j)?)? == face {
                let offset = solver_surface(fs, j)?.surface.offset_distance().abs();
                return Ok(Some((face, into, offset)));
            }
        }
        Ok(None)
    };
    let (Some((f0, d0, a)), Some((f1, d1, b))) = (read(fil_eu)?, read(radial)?) else {
        return Ok(None);
    };
    let (cos, sin) = (d0.dot(d1), d0.cross(d1).length());
    if f0 == f1 || sin <= EFF_ZERO {
        return Ok(None);
    }
    Ok(Some([
        Side {
            face: f0,
            into: d0,
            rail: (b + a * cos) / sin,
        },
        Side {
            face: f1,
            into: d1,
            rail: (a + b * cos) / sin,
        },
    ]))
}

/// How far from the edge `e` a blend of it runs its rail on the face `f`, at `e`'s end `at`, and
/// the direction into `f` there. `None` where `e` is not blended, [`BIG_DOUBLE`] where it is and
/// that cannot be read.
///
/// # Errors
/// Those of [`blend_sides`].
fn rail_beside(
    k: &Kernel,
    target: &mut Brep,
    e: EdgeId,
    at: VertexId,
    f: FaceId,
    solver_of: SolverOf<'_, '_>,
) -> Result<Option<(f64, Vec3)>> {
    let unread = Ok(Some((BIG_DOUBLE, Vec3::ZERO)));
    for eu in edge::edgeuses(target, e, None, None)? {
        let Some(fs) = solver_of(eu) else {
            continue;
        };
        let Some(along) = leaving_vertex(k, target, e, at)? else {
            return unread;
        };
        let sides = blend_sides(k, target, at, eu, along, fs)?;
        return match sides.iter().flatten().find(|s| s.face == f) {
            Some(s) => Ok(Some((s.rail, s.into))),
            None => unread,
        };
    }
    Ok(None)
}

/// How much of the straight blended edge `e` (its unit tangent `along`, from its other end to
/// `at`) the blend's End or corner at `at` takes on the face of `side`: how far before `at` its
/// rail meets the line of the face's next edge there, or that edge's own rail where it is blended
/// too. 0 where it meets it past `at`, and at a bend that a lone blend ends square at
/// ([`SMOOTH_BEND`]); [`BIG_DOUBLE`] where the two rails run side by side.
///
/// # Errors
/// Those of the topology walks and of [`rail_beside`].
fn taken_at_end(
    k: &Kernel,
    target: &mut Brep,
    e: EdgeId,
    at: VertexId,
    along: Vec3,
    side: &Side,
    solver_of: SolverOf<'_, '_>,
) -> Result<f64> {
    let tol = vertex::corner::xsect_tol_3d_of_brep(k, target);
    let mut taken = 0.0_f64;
    for next in vertex::edges(target, at, None)? {
        if next == e || !edge::faces(target, next, None)?.contains(&side.face) {
            continue;
        }
        let beside = rail_beside(k, target, next, at, side.face, solver_of)?.map_or(0.0, |b| b.0);
        if let Some(leave) = leaving_vertex(k, target, next, at)? {
            let (run, rise) = (-leave.dot(along), leave.dot(side.into));
            if beside > 0.0 && rise.abs() <= EFF_ZERO {
                // rails side by side meet nowhere, unless they are one
                if (beside + side.rail * run).abs() > tol {
                    return Ok(BIG_DOUBLE);
                }
            } else if beside > 0.0 || rise.abs() >= det::sin(SMOOTH_BEND) {
                taken = taken.max((beside + side.rail * run) / rise);
            }
        }
    }
    Ok(taken)
}

/// How much of the straight edge `o`, which leaves its other end along `leave`, the blends of the
/// edges at its end `at` take on its `faces`: the farthest their rails meet it from `at`. A blend
/// takes nothing of it where it turns away from the rail, and where it runs on from the blended
/// edge, at a bend the blend ends square at ([`SMOOTH_BEND`]).
///
/// # Errors
/// Those of the topology walks and of [`rail_beside`].
fn taken_along(
    k: &Kernel,
    target: &mut Brep,
    o: EdgeId,
    at: VertexId,
    leave: Vec3,
    faces: [FaceId; 2],
    solver_of: SolverOf<'_, '_>,
) -> Result<f64> {
    let mut taken = 0.0_f64;
    for next in vertex::edges(target, at, None)? {
        if next == o {
            continue;
        }
        let on = edge::faces(target, next, None)?;
        for f in faces {
            if !on.contains(&f) {
                continue;
            }
            let Some((rail, into)) = rail_beside(k, target, next, at, f, solver_of)? else {
                continue;
            };
            let Some(beside) = leaving_vertex(k, target, next, at)? else {
                return Ok(BIG_DOUBLE);
            };
            let rise = -leave.dot(into);
            if rail >= BIG_DOUBLE || (rise.abs() < det::sin(SMOOTH_BEND) && beside.dot(leave) < 0.0)
            {
                return Ok(BIG_DOUBLE);
            }
            if rise >= det::sin(SMOOTH_BEND) {
                taken = taken.max(rail / rise);
            }
        }
    }
    Ok(taken)
}

/// Whether no edge of the flat face `f` but those of `own` comes into the convex polygon `corners`
/// on it: each lies past one of the polygon's sides with all of its curve's control points, whose
/// hull holds the curve, or is straight and has the whole polygon on one side of its line. An edge
/// that cannot be read so counts as in the polygon. A polygon without area is clear: the End takes
/// nothing of the face where the rail ends on an edge square to the blended one.
///
/// # Errors
/// Those of the topology walk and of the curves.
fn is_clear(
    k: &Kernel,
    target: &mut Brep,
    f: FaceId,
    own: &[EdgeId],
    corners: &[Point3],
) -> Result<bool> {
    let tol = zone_tol3d(k, target.face(f)?.tolerance);
    let Some((&a, rest)) = corners.split_first() else {
        return Ok(true);
    };
    // twice the area, square to the face
    let up = rest
        .iter()
        .zip(rest.iter().skip(1))
        .fold(Vec3::ZERO, |sum, (&b, &c)| sum + (b - a).cross(c - a));
    let sides = corners.iter().zip(corners.iter().skip(1).chain([&a]));
    let longest = sides
        .clone()
        .map(|(&p, &q)| (q - p).length())
        .fold(0.0, f64::max);
    if up.length() <= tol * longest {
        return Ok(true);
    }
    // each side's point and its unit direction out of the polygon
    let out: Vec<_> = sides
        .filter_map(|(&p, &q)| Some((p, (q - p).cross(up).unitize().ok()?)))
        .collect();
    for e in face4::edges(target, f, None, false, None)? {
        if own.contains(&e) {
            continue;
        }
        let Some(curve) = edge::create_trimmed_nurbs_curve(k, target, e)? else {
            return Ok(false);
        };
        let Ok(curve) = nurbs_curve(&curve) else {
            return Ok(false);
        };
        let form = curve.canonical()?;
        let points = &form.control_points;
        let beside = points.first().zip(points.last()).is_some_and(|(&p, &q)| {
            (q - p).cross(up).unitize().is_ok_and(|d| {
                points.iter().all(|&x| (x - p).dot(d).abs() <= tol)
                    && (corners.iter().all(|&x| (x - p).dot(d) >= -tol)
                        || corners.iter().all(|&x| (x - p).dot(d) <= tol))
            })
        });
        let past = form.weights.iter().all(|&w| w > 0.0)
            && (beside
                || out
                    .iter()
                    .any(|&(p, d)| points.iter().all(|&q| (q - p).dot(d) >= -tol)));
        if !past {
            return Ok(false);
        }
    }
    Ok(true)
}
