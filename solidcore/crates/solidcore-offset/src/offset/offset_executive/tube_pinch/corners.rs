//! The round corner of a pocket, a window or an inside corner whose rim tube pinches at the
//! corner's axis (design note `offset-tube-pinch`, "Corner arcs").
//!
//! **The event.** A wall `W` on part of a cylinder of radius `rho` about the line `C + t a`, the
//! material outside it, between two planes `P0` and `P1` parallel to the axis that it meets
//! tangentially along straight edges (the straight walls either side of the corner), and two
//! planes square to the axis: the top `T` (a rim, convex) and the other end (a second rim, or a
//! floor the outset leaves below the apex). The outset is by `d >= rho`.
//!
//! **The geometry.** With the walls made sharp (`W` removed, `P0` and `P1` run on to their
//! line `K + t a`) the body `B_s` lies inside `B`, and its outset inside `B`'s. They differ only
//! over the corner, above the apex height `h* = sqrt(d^2 - rho^2)`: at height `u` over the top,
//! with `s = sqrt(d^2 - u^2)`, `B_s`'s opening is the outline moved in by `s` with a square
//! corner, and `B`'s has the corner radius `rho - s` where `s < rho`. Between them lies `R`,
//! bounded by the straight rims' tube cylinders (`B_s`'s outset there) and the corner's torus
//! `v in [pi/2, v*]` over the arc, which meets the cylinders tangentially along its end
//! meridians (each the cylinder's section at the arc's end) and closes at the apex
//! `(axis, h*)`. Below `h*` the cylinders meet each other in `B_s`'s outset as in `B`'s.
//!
//! **How it is built.** `B_s` is made from `B` (the wall's faces rebuilt on their own surfaces
//! with the corner squared), offset as before, and in its outset: the top's offset takes the
//! arc of radius `rho` at height `d` in place of its square corner, each cylinder the end
//! meridian in place of its part past the arc's end, the cylinders' common edge is cut at the
//! apex, and the torus patch (the meridian turned about the axis across the arc) is sewn in.
//!
//! Deviations: none (no upstream counterpart).

use super::super::consumed;
use super::super::covered_recess::{edges_across, outward_normal};
use super::{Changed, Clearance};
use crate::curve::curve::Curve;
use crate::error::EntityRef;
use crate::geom::attribute::Behavior;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::USE_DEFAULT;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::api_queries::face_bounding_box;
use crate::surface::surface::SurfaceKind;
use crate::sweep::directed;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::{is_manifold_solid, ArenaNotifyState};
use crate::topology::brep::p3::{
    brep_copy, delete_face, merge_brep_with_context, new_brep, notify_serial, opening_region,
    topology_ref, with_kernel_callbacks, CopySource, DeleteFaceOptions,
};
use crate::topology::brep::p8::{
    create_faces_with_curves, create_planar_face_with_3d_curves, FaceBuildEnv,
};
use crate::topology::face::p2 as face2;
use crate::topology::loopuse::{self, notify_ref};
use crate::topology::topology_traverser::Marks;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};
use crate::Result;

/// A rim of a pinched corner: where its wall meets a plane square to its axis.
#[derive(Debug, Clone, Copy)]
pub(super) struct CornerRim {
    /// The arc's centre on the axis, in the rim's plane.
    pub(super) centre: Point3,
    /// The plane's outward normal (unit), along the axis.
    pub(super) out: Vec3,
    /// The arc's ends, on `P0` and on `P1`.
    pub(super) ends: [Point3; 2],
    /// The arc's edge.
    pub(super) edge: EdgeId,
}

/// A corner whose rims' tubes pinch at its axis.
#[derive(Debug, Clone)]
pub(super) struct Corner {
    /// The wall's face.
    wall: FaceId,
    /// The two straight walls either side, `P0` beside the arc's first end.
    sides: [FaceId; 2],
    /// The two planes square to the axis: the rims' and a floor's.
    ends: [FaceId; 2],
    /// The wall's edges: with the sides (the straight lines), with the end planes (the arcs).
    lines: [EdgeId; 2],
    arcs: [EdgeId; 2],
    /// Its rims (one under a floor, two for a wall through the part).
    pub(super) rims: Vec<CornerRim>,
    /// The cylinder's radius.
    pub(super) rho: f64,
    /// Whether the corner's rims pinch but this event does not build it: its wall is a major arc
    /// (a teardrop's), or something else of the body comes within the distance of its region
    /// ([`clear`]). Such a corner is refused as its tube's fold.
    pub(super) blocked: bool,
}

/// An arc whose tube pinches at its axis, as [`cornered`] puts its torus patch back: a rim of a
/// [`Corner`] in an outset, or the corner of a boss's foot round in an inset
/// (`foot_corner`), where the tube is the round's own.
#[derive(Debug, Clone, Copy)]
pub(in crate::offset::offset_executive) struct PinchedArc {
    /// The arc's centre on the axis.
    pub(in crate::offset::offset_executive) centre: Point3,
    /// The unit axis, from the arc towards the plane the tube touches.
    pub(in crate::offset::offset_executive) out: Vec3,
    /// The arc's ends.
    pub(in crate::offset::offset_executive) ends: [Point3; 2],
    /// The arc's radius.
    pub(in crate::offset::offset_executive) rho: f64,
    /// The tube's radius.
    pub(in crate::offset::offset_executive) d: f64,
    /// The face of the source whose attributes the patch carries.
    pub(in crate::offset::offset_executive) patch: Option<FaceId>,
}

/// The height of the apex over the arc, `sqrt(d^2 - rho^2)`: where the tube of radius `d` about
/// the arc of radius `rho` passes the axis.
pub(in crate::offset::offset_executive) fn apex_height(rho: f64, d: f64) -> f64 {
    (d * d - rho * rho).max(0.0).sqrt()
}

/// The unit radial direction of `p` from the axis through `c` along unit `a`; `None` on it.
pub(in crate::offset::offset_executive) fn radial(p: Point3, c: Point3, a: Vec3) -> Option<Vec3> {
    let off = p - c;
    let w = off - a * off.dot(a);
    let l = w.length();
    (l.is_finite() && l > 0.0).then(|| w * (1.0 / l))
}

/// The sharp corner `K` the arc of radius `rho` about `c` from direction `u0` to `u1` rounds:
/// where the lines tangent at its ends meet.
pub(in crate::offset::offset_executive) fn sharp_corner(
    c: Point3,
    rho: f64,
    u0: Vec3,
    u1: Vec3,
) -> Point3 {
    c + (u0 + u1) * (rho / (1.0 + u0.dot(u1)))
}

/// Whether two boxes share no point.
pub(in crate::offset::offset_executive) fn apart(a: &Extent3d, b: &Extent3d) -> bool {
    let (a0, a1, b0, b1) = (a.min(), a.max(), b.min(), b.max());
    a1.x < b0.x || b1.x < a0.x || a1.y < b0.y || b1.y < a0.y || a1.z < b0.z || b1.z < a0.z
}

/// The box of the points within `r` of the axis segment from `c + h0 a` to `c + h1 a`.
fn column(c: Point3, a: Vec3, r: f64, h0: f64, h1: f64) -> Extent3d {
    let (p, q) = (c + a * h0, c + a * h1);
    Extent3d::from_points(
        Point3::new(p.x.min(q.x) - r, p.y.min(q.y) - r, p.z.min(q.z) - r),
        Point3::new(p.x.max(q.x) + r, p.y.max(q.y) + r, p.z.max(q.z) + r),
    )
}

/// The corner whose wall is the face `w`, where the outset by `d` pinches its rims; `None`
/// otherwise (see the module notes).
#[allow(clippy::too_many_lines)] // one decision, read in order
fn pinched_corner(
    k: &Kernel,
    b: &Brep,
    w: FaceId,
    d: f64,
    tol: f64,
    clearance: &mut Clearance,
) -> Result<Option<Corner>> {
    let Some(surface) = face2::surface(b, w)? else {
        return Ok(None);
    };
    let SurfaceKind::Cone(cyl) = surface.kind() else {
        return Ok(None);
    };
    if !cyl.is_cylinder() {
        return Ok(None);
    }
    let frame = cyl.rev.position;
    let (origin, axis, rho) = (frame.origin(), frame.z_axis().unitize()?, cyl.radius(0.0));
    if !(rho > tol && rho.is_finite() && d >= rho - tol) {
        return Ok(None);
    }
    // a hole's wall: the outward normal points at the axis
    let Some((at, n)) = outward_normal(k, b, w)? else {
        return Ok(None);
    };
    let Some(r_at) = radial(at, origin, axis) else {
        return Ok(None);
    };
    if n.dot(r_at) >= 0.0 {
        return Ok(None);
    }
    // its edges: two lines along the axis with planes parallel to it, two arcs with planes
    // square to it, each across one face
    let mut sides: Vec<(EdgeId, FaceId)> = Vec::new();
    let mut ends: Vec<(EdgeId, FaceId, f64, Vec3)> = Vec::new();
    for (e, across) in edges_across(b, w)? {
        let [g] = across.as_slice() else {
            return Ok(None);
        };
        let Some(p) = consumed::plane(b, *g)? else {
            return Ok(None);
        };
        let along = p.normal.dot(axis);
        if along.abs() <= 1e-9 {
            sides.push((e, *g));
        } else if (along.abs() - 1.0).abs() <= 1e-9 {
            ends.push((e, *g, (p.origin - origin).dot(axis), p.normal));
        } else {
            return Ok(None);
        }
    }
    let ([s0, s1], [e0, e1]) = (sides.as_slice(), ends.as_slice()) else {
        return Ok(None);
    };
    if s0.1 == s1.1 || e0.1 == e1.1 || (e0.2 - e1.2).abs() <= tol {
        return Ok(None);
    }
    // the side planes touch the wall along its lines: their normals along the wall's there
    for &(e, g) in [s0, s1] {
        let (Some(v), _) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        let Some(u) = radial(vertex::point(b, v)?, origin, axis) else {
            return Ok(None);
        };
        let Some(p) = consumed::plane(b, g)? else {
            return Ok(None);
        };
        // the wall's outward normal there is -u: the side's must be too
        if p.normal.dot(u) > -1.0 + 1e-9 {
            return Ok(None);
        }
    }
    // each end: a rim (facing away from the wall along the axis) or a floor (facing into it)
    let mut rims = Vec::new();
    for (own, other) in [(e0, e1), (e1, e0)] {
        let (arc, _, h, n) = *own;
        let away = n.dot(axis) * (h - other.2) > 0.0;
        let centre = origin + axis * h;
        let out = n.unitize()?;
        if away {
            // the arc's ends, ordered: the one on s0's line first
            let (Some(va), Some(vb)) = edge::start_end_vertices(b, arc)? else {
                return Ok(None);
            };
            let (pa, pb) = (vertex::point(b, va)?, vertex::point(b, vb)?);
            let on = |line: EdgeId, p: Point3| -> Result<bool> {
                let (x, y) = edge::start_end_vertices(b, line)?;
                let mut hit = false;
                for v in [x, y].into_iter().flatten() {
                    hit |= vertex::point(b, v)?.distance(p) <= 10.0 * tol;
                }
                Ok(hit)
            };
            let ends_ = if on(s0.0, pa)? && on(s1.0, pb)? {
                [pa, pb]
            } else if on(s0.0, pb)? && on(s1.0, pa)? {
                [pb, pa]
            } else {
                return Ok(None);
            };
            rims.push(CornerRim {
                centre,
                out,
                ends: ends_,
                edge: arc,
            });
        } else {
            // a floor: its raised plane must stay under the apex (the dimple not cut)
            let depth = (h - other.2).abs();
            if d - depth > apex_height(rho, d) + tol {
                return Ok(None);
            }
        }
    }
    if rims.is_empty() {
        return Ok(None);
    }
    // a corner, not a slot's end: the arc short of a half turn
    let mut major = false;
    for rim in &rims {
        let (Some(u0), Some(u1)) = (
            radial(rim.ends[0], rim.centre, rim.out),
            radial(rim.ends[1], rim.centre, rim.out),
        ) else {
            return Ok(None);
        };
        if u0.dot(u1) <= -1.0 + 1e-6 {
            return Ok(None);
        }
        // the wall is the minor arc between its ends (a round corner, not a teardrop's major
        // arc): its middle's direction from the axis lies between the ends' directions, on the
        // side of their sum (sharp_corner, short_arc and the torus's turn all take that arc)
        if r_at.dot(u0 + u1) <= 0.0 {
            major = true;
        }
    }
    let corner = Corner {
        wall: w,
        sides: [s0.1, s1.1],
        ends: [e0.1, e1.1],
        lines: [s0.0, s1.0],
        arcs: [e0.0, e1.0],
        rims,
        rho,
        blocked: major,
    };
    let mut corner = corner;
    if !corner.blocked {
        corner.blocked = !clear(k, b, &corner, d, tol, clearance)?;
    }
    Ok(Some(corner))
}

/// Whether nothing of `b` but the corner's own faces comes within `d` of its region `R`: each
/// other face apart from the box of the points within `d` of the corner's column over each rim,
/// or behind the rim's plane and apart from the corner's column; and a face the boxes, which lie
/// along the coordinates, do not settle by its distance from the axis ([`Clearance`]).
fn clear(
    k: &Kernel,
    b: &Brep,
    corner: &Corner,
    d: f64,
    tol: f64,
    clearance: &mut Clearance,
) -> Result<bool> {
    let rho = corner.rho;
    let h_star = apex_height(rho, d);
    let own = |f: FaceId| f == corner.wall || corner.sides.contains(&f) || corner.ends.contains(&f);
    for rim in &corner.rims {
        let (c, a) = (rim.centre, rim.out);
        // the region the corner changes lies between its arc and the sharp corner K, at most
        // |K - C| = rho / cos(phi / 2) from the axis (phi the arc's turn), not rho
        let (Some(u0), Some(u1)) = (radial(rim.ends[0], c, a), radial(rim.ends[1], c, a)) else {
            return Ok(false);
        };
        let reach = sharp_corner(c, rho, u0, u1).distance(c).max(rho);
        let near = column(c, a, reach + d + tol, h_star - d - tol, 2.0 * d + tol);
        let col = column(c, a, reach + tol, h_star - d - tol, tol);
        for f in bp1::faces(b, None)? {
            if own(f) {
                continue;
            }
            let bx = face_bounding_box(k, b, f, true)?;
            if apart(&bx, &near) {
                continue;
            }
            let (lo, hi) = (bx.min(), bx.max());
            let behind = [lo.x, hi.x].iter().all(|&x| {
                [lo.y, hi.y].iter().all(|&y| {
                    [lo.z, hi.z]
                        .iter()
                        .all(|&z| (Point3::new(x, y, z) - c).dot(a) <= tol)
                })
            });
            if behind && apart(&bx, &col) {
                continue;
            }
            let changed = Changed {
                centre: c,
                out: a,
                rho,
                reach,
                d,
            };
            if !clearance.keeps_off(k, b, f, &changed, tol)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The corners of `b` whose rims' tubes pinch at their axes in a rounded outset by `d`.
pub(super) fn pinched_corners(k: &Kernel, b: &Brep, d: f64) -> Result<Vec<Corner>> {
    let tol = b.tolerance();
    let mut out = Vec::new();
    let mut clearance = Clearance::default();
    for f in bp1::faces(b, None)? {
        if let Some(c) = pinched_corner(k, b, f, d, tol, &mut clearance)? {
            out.push(c);
        }
    }
    // two corners sharing a side's straight edge or an end's arc would edit one edge twice
    for (i, a) in out.iter().enumerate() {
        for b_ in out.iter().skip(i + 1) {
            if a.lines.iter().any(|l| b_.lines.contains(l)) {
                return Ok(Vec::new());
            }
        }
    }
    Ok(out)
}

/// A face to rebuild: its surface, its loops (each curve with how it is run) and whether it is
/// a plane.
type Rebuilt = (
    Option<crate::surface::surface::Surface>,
    Vec<Vec<(Curve, OrientType)>>,
    bool,
);

/// Edits to make to a B-rep's faces, then the faces rebuilt on their own surfaces from their
/// loops' curves and sewn ([`rebuild`]).
#[derive(Default)]
struct Edits {
    /// Faces deleted outright.
    gone: Vec<FaceId>,
    /// Faces rebuilt from their loops' curves with the edits below.
    rebuilt: Vec<FaceId>,
    /// Straight edges whose end at a point moves to another: (edge, from, to).
    moves: Vec<(EdgeId, Point3, Point3)>,
    /// Edges dropped from the loops they are in, or put in place by another curve.
    swaps: Vec<(EdgeId, Option<Curve>)>,
    /// Curves added to the loop of a face that holds an edge: (face, edge, curve).
    adds: Vec<(FaceId, EdgeId, Curve)>,
    /// Sheets sewn in.
    sheets: Vec<Brep>,
    /// Whether the rebuilt faces keep the attributes of those they replace.
    keep_attributes: bool,
}

/// The curve of edge `e` with `edits`' moves and swaps: `None` for an edge dropped.
fn edited_curve(k: &Kernel, b: &Brep, e: EdgeId, edits: &Edits, tol: f64) -> Result<Option<Curve>> {
    if let Some((_, c)) = edits.swaps.iter().find(|(x, _)| *x == e) {
        return c.as_ref().map(|c| c.copy(k)).transpose();
    }
    let moves: Vec<_> = edits.moves.iter().filter(|(x, _, _)| *x == e).collect();
    if !moves.is_empty() {
        let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? else {
            return Err(crate::SolidError::invalid_input(
                OP,
                "a moved edge without ends",
            ));
        };
        let mut ends = [vertex::point(b, v0)?, vertex::point(b, v1)?];
        for p in &mut ends {
            if let Some((_, _, to)) = moves
                .iter()
                .find(|(_, from, _)| from.distance(*p) <= 10.0 * tol)
            {
                *p = *to;
            }
        }
        return Ok(Some(Curve::from(directed::segment_apart(
            ends[0], ends[1], 1e-9,
        )?)));
    }
    edge::create_trimmed_nurbs_curve(k, b, e)
}

const OP: &str = "offset::offset_executive::tube_pinch::corners";

/// The ends of `c` as `o` runs it.
fn run_ends(k: &Kernel, c: &Curve, o: OrientType) -> Result<(Point3, Point3)> {
    let ivl = c.natural_interval();
    let at = |t: f64| -> Result<Point3> {
        let v = c.evaluate(k, t, 0, true, true)?;
        let p = v
            .first()
            .copied()
            .ok_or_else(|| crate::SolidError::invalid_input(OP, "a curve without a point"))?;
        Ok(Point3::new(p.x, p.y, p.z))
    };
    let (a, z) = (at(ivl.min())?, at(ivl.max())?);
    Ok(if o == OrientType::Same {
        (a, z)
    } else {
        (z, a)
    })
}

/// A loop from `chain` (its curves in the loop's order, with how the face's edge uses run
/// them) and `extra` (curves that close the gaps edits left in it): each curve run on from the
/// last one's end, a gap closed by a curve of `extra` joining its two ends, the whole loop then
/// run the way the edge uses ran its first curve. `None` where a gap has no such curve, or a
/// curve of `extra` is left over.
fn close_gaps(
    k: &Kernel,
    chain: &[(Curve, OrientType)],
    extra: &[Curve],
    tol: f64,
) -> Result<Option<Vec<(Curve, OrientType)>>> {
    let hint = chain.first().map(|(_, o)| *o);
    for first in [OrientType::Same, OrientType::Opposite] {
        if let Some(mut out) = try_chain(k, chain, extra, first, tol)? {
            if hint.is_some_and(|h| h != first) {
                out.reverse();
                for (_, o) in &mut out {
                    *o = flip(*o);
                }
            }
            return Ok(Some(out));
        }
    }
    Ok(None)
}

fn flip(o: OrientType) -> OrientType {
    if o == OrientType::Same {
        OrientType::Opposite
    } else {
        OrientType::Same
    }
}

/// [`close_gaps`]' walk with the first curve run `first`.
fn try_chain(
    k: &Kernel,
    chain: &[(Curve, OrientType)],
    extra: &[Curve],
    first: OrientType,
    tol: f64,
) -> Result<Option<Vec<(Curve, OrientType)>>> {
    let near = |p: Point3, q: Point3| p.distance(q) <= 10.0 * tol;
    // each curve of `extra` with its ends, taken out of its slot once used
    let mut left: Vec<Option<(Curve, Point3, Point3)>> = Vec::new();
    for c in extra {
        let (a, z) = run_ends(k, c, OrientType::Same)?;
        left.push(Some((c.copy(k)?, a, z)));
    }
    let mut out: Vec<(Curve, OrientType)> = Vec::new();
    let mut start_pt = None;
    let mut end_pt: Option<Point3> = None;
    for (c, _) in chain {
        let (a, z) = run_ends(k, c, OrientType::Same)?;
        let o = match end_pt {
            None => first,
            Some(e) if near(a, e) => OrientType::Same,
            Some(e) if near(z, e) => OrientType::Opposite,
            Some(e) => {
                // a gap: a curve of `extra` from `e` to one end of this one
                let found = left.iter_mut().find(|slot| {
                    slot.as_ref().is_some_and(|(_, p, q)| {
                        (near(*p, e) || near(*q, e))
                            && [*p, *q].iter().any(|x| near(*x, a) || near(*x, z))
                    })
                });
                let Some((g, p, q)) = found.and_then(Option::take) else {
                    return Ok(None);
                };
                let (go, to) = if near(p, e) {
                    (OrientType::Same, q)
                } else {
                    (OrientType::Opposite, p)
                };
                out.push((g, go));
                if near(a, to) {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                }
            }
        };
        let (s, t) = if o == OrientType::Same {
            (a, z)
        } else {
            (z, a)
        };
        if start_pt.is_none() {
            start_pt = Some(s);
        }
        end_pt = Some(t);
        out.push((c.copy(k)?, o));
    }
    // the loop closed, by a curve of `extra` where it is not
    if let (Some(s), Some(e)) = (start_pt, end_pt) {
        if !near(s, e) {
            let found = left.iter_mut().find(|slot| {
                slot.as_ref().is_some_and(|(_, p, q)| {
                    (near(*p, e) && near(*q, s)) || (near(*q, e) && near(*p, s))
                })
            });
            let Some((g, p, _)) = found.and_then(Option::take) else {
                return Ok(None);
            };
            out.push((
                g,
                if near(p, e) {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                },
            ));
        }
    }
    Ok(left.iter().all(Option::is_none).then_some(out))
}

/// Gives every face of `made` the attributes of face `f` of `b`, in whose place it is made.
fn carry_attributes(b: &Brep, f: FaceId, made: &mut Brep) -> Result<()> {
    for g in bp1::faces(made, None)? {
        for (_, a) in b.entity_attributes(EntityRef::Face(f)) {
            if !matches!(a.behavior(), Behavior::Temp) {
                made.add_attribute(EntityRef::Face(g), a.make_copy())?;
            }
        }
    }
    Ok(())
}

/// `b` with `edits` made: the faces to rebuild remade on their surfaces from their loops' edited
/// curves, the faces to delete gone, the sheets merged, all sewn into a solid; `None` where it
/// does not close into a manifold solid. The faces may bound a cavity of `b`: they are put back
/// into the region their removal opened.
fn rebuild(k: &mut Kernel, b: &Brep, edits: Edits) -> Result<Option<Brep>> {
    let mut x = brep_copy(k, b)?;
    let tol = b.tolerance().max(1e-9);
    // the rebuilt faces' surfaces and loops, read from `b` (the copy's ids are its own)
    let mut made: Vec<Rebuilt> = Vec::new();
    for &f in &edits.rebuilt {
        let Some(surface) = face2::surface(b, f)? else {
            return Ok(None);
        };
        let planar = matches!(surface.kind(), SurfaceKind::Plane(_));
        let Some(fu) = face2::outer_faceuse(b, f)? else {
            return Ok(None);
        };
        // each loop's curves in its order, each run as its edge use runs it (as the face use
        // reads the surface), the added curves put in the gaps they close
        let flip = b.faceuse(fu)?.orientation != OrientType::Same;
        let mut loops = Vec::new();
        for lu in b.faceuse(fu)?.loopuses.clone() {
            let eus = loopuse::edgeuses(b, lu, None, None)?;
            let mut chain: Vec<(Curve, OrientType)> = Vec::new();
            let mut es = Vec::new();
            for &eu in &eus {
                let use_ = b.edgeuse(eu)?;
                let Some(e) = use_.edge else {
                    return Ok(None);
                };
                es.push(e);
                let mut o = use_.orientation;
                if flip {
                    o = if o == OrientType::Same {
                        OrientType::Opposite
                    } else {
                        OrientType::Same
                    };
                }
                if let Some(c) = edited_curve(k, b, e, &edits, tol)? {
                    chain.push((c, o));
                }
            }
            let mut extra: Vec<Curve> = Vec::new();
            for (g, anchor, c) in &edits.adds {
                if *g == f && es.contains(anchor) {
                    extra.push(c.copy(k)?);
                }
            }
            let Some(ordered) = close_gaps(k, &chain, &extra, tol)? else {
                return Ok(None);
            };
            if !ordered.is_empty() {
                loops.push(ordered);
            }
        }
        made.push((Some(surface.copy(k)?), loops, planar));
    }
    // the copy's faces to remove: found again by matching boxes (the copy numbers afresh)
    let mut wanted: Vec<Extent3d> = Vec::new();
    for &f in edits.gone.iter().chain(&edits.rebuilt) {
        wanted.push(face_bounding_box(k, b, f, true)?);
    }
    let mut gone = Vec::new();
    for f in bp1::faces(&x, None)? {
        let bx = face_bounding_box(k, &x, f, true)?;
        if wanted
            .iter()
            .any(|w| w.min().distance(bx.min()) <= tol && w.max().distance(bx.max()) <= tol)
        {
            gone.push(f);
        }
    }
    if gone.len() != wanted.len() {
        return Ok(None);
    }
    let editing = x.editing_enabled();
    x.set_editing_enabled(true);
    let done = (|| -> Result<()> {
        let mut state = ArenaNotifyState::new(&x);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        for f in gone {
            let options = DeleteFaceOptions {
                delete_edges_vertices: true,
                do_region_nesting: true,
                ..DeleteFaceOptions::default()
            };
            delete_face(k, &mut x, &mut env, &mut marks, f, options)?;
        }
        Ok(())
    })();
    x.set_editing_enabled(editing);
    x.refresh_cached_topology();
    done?;
    // each rebuilt face made in a B-rep of its own (made in `x`, a loop's curves would go into
    // whichever face of `x` holds its first point), then merged with the sheets
    let mut sheets = Vec::new();
    for (&source, (surface, loops, planar)) in edits.rebuilt.iter().zip(made) {
        let mut fresh = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
        let tol_f = tol;
        fresh.set_editing_enabled(true);
        let built = (|| -> Result<()> {
            let mut state = ArenaNotifyState::new(&fresh);
            let mut env = state.env(None);
            let mut marks = Marks::default();
            let this_face = |f: FaceId| notify_ref(EntityRef::Face(f));
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            if planar {
                let all: Vec<Curve> = loops.into_iter().flatten().map(|(c, _)| c).collect();
                create_planar_face_with_3d_curves(k, &mut fresh, None, &all, tol_f, &mut fenv)?;
            } else {
                let counts: Vec<usize> = loops.iter().map(Vec::len).collect();
                let (curves, orients): (Vec<Option<Curve>>, Vec<OrientType>) = loops
                    .into_iter()
                    .flatten()
                    .map(|(c, o)| (Some(c), o))
                    .unzip();
                create_faces_with_curves(
                    k,
                    &mut fresh,
                    None,
                    &counts,
                    Some(curves),
                    &orients,
                    surface,
                    &mut fenv,
                )?;
            }
            Ok(())
        })();
        fresh.set_editing_enabled(false);
        fresh.refresh_cached_topology();
        built?;
        if edits.keep_attributes {
            carry_attributes(b, source, &mut fresh)?;
        }
        sheets.push(fresh);
    }
    sheets.extend(edits.sheets);
    // the faces go into the region the opening they close lies in: the cavity's in a closed shell
    // (solidcraft#33240), where the infinite region's vertices would not be glued to the hollow's
    let outside = opening_region(&x)?;
    for mut sheet in sheets {
        let serial = notify_serial(&mut k.context, &mut sheet)?;
        let source_key = move |e| topology_ref(serial, e);
        with_kernel_callbacks(k, &mut x, |k, g, env| {
            let source = CopySource {
                key_of: &source_key,
                context: None,
            };
            merge_brep_with_context(k, env, g, &sheet, source, None, None, true, outside)
        })?;
        x.refresh_cached_topology();
    }
    let sewn = crate::heal::stitch::p2::stitch_into_solid(k, &mut x)?;
    x.refresh_cached_topology();
    Ok((sewn.produces_a_solid && is_manifold_solid(&x)?).then_some(x))
}

/// `b` with each corner of `corners` made sharp: the wall removed, the sides run on to their
/// common line and the end planes to the sharp corner (see the module notes).
pub(super) fn sharpened(k: &mut Kernel, b: &Brep, corners: &[Corner]) -> Result<Option<Brep>> {
    let tol = b.tolerance().max(1e-9);
    let mut edits = Edits::default();
    for c in corners {
        let surface = face2::surface(b, c.wall)?;
        let Some(SurfaceKind::Cone(cyl)) = surface.map(crate::surface::surface::Surface::kind)
        else {
            return Ok(None);
        };
        let frame = cyl.rev.position;
        let (origin, axis) = (frame.origin(), frame.z_axis().unitize()?);
        edits.gone.push(c.wall);
        // the sharp corner's line: at each end plane's height
        let mut tops = Vec::new();
        for (i, &arc) in c.arcs.iter().enumerate() {
            let (Some(va), Some(vb)) = edge::start_end_vertices(b, arc)? else {
                return Ok(None);
            };
            let (pa, pb) = (vertex::point(b, va)?, vertex::point(b, vb)?);
            let h = (pa - origin).dot(axis);
            let centre = origin + axis * h;
            let (Some(ua), Some(ub)) = (radial(pa, centre, axis), radial(pb, centre, axis)) else {
                return Ok(None);
            };
            let kk = sharp_corner(centre, c.rho, ua, ub);
            tops.push(kk);
            edits.swaps.push((arc, None));
            // each side's edge with this end plane: its end at the arc moves to the corner
            for side in &c.sides {
                for (e, across) in edges_across(b, *side)? {
                    if Some(across.as_slice()) != c.ends.get(i).map(core::slice::from_ref) {
                        continue;
                    }
                    for p in [pa, pb] {
                        let (x, y) = edge::start_end_vertices(b, e)?;
                        for v in [x, y].into_iter().flatten() {
                            if vertex::point(b, v)?.distance(p) <= 10.0 * tol {
                                edits.moves.push((e, p, kk));
                            }
                        }
                    }
                }
            }
        }
        let [k0, k1] = tops.as_slice() else {
            return Ok(None);
        };
        for (side, line) in c.sides.iter().zip(c.lines) {
            edits.swaps.push((line, None));
            // the sides' new common edge, added to each side's loop
            let anchor = edges_across(b, *side)?
                .into_iter()
                .find(|(_, a)| a.as_slice() == [c.ends[0]])
                .map(|(e, _)| e);
            let Some(anchor) = anchor else {
                return Ok(None);
            };
            let seg = Curve::from(directed::segment_apart(*k0, *k1, 1e-9)?);
            edits.adds.push((*side, anchor, seg));
            if !edits.rebuilt.contains(side) {
                edits.rebuilt.push(*side);
            }
        }
        for e in c.ends {
            if !edits.rebuilt.contains(&e) {
                edits.rebuilt.push(e);
            }
        }
    }
    rebuild(k, b, edits)
}

/// The arc of radius `r` about `centre`, from `from` (on it) the short way round to `to`.
fn short_arc(centre: Point3, r: f64, from: Point3, to: Point3) -> Result<Curve> {
    let x = (from - centre).unitize()?;
    let t = to - centre;
    let y = (t - x * t.dot(x)).unitize()?;
    let angle = det::atan2(t.dot(y), t.dot(x));
    let mut frame = Axis2Placement::IDENTITY;
    frame.set_canonical(centre, x, y)?;
    Ok(Curve::from(BSplineCurve::create_circle_segment(
        3,
        &frame,
        r,
        0.0,
        angle.to_degrees(),
        NurbCircleParam::Quadratic,
    )?))
}

/// The part of edge `e`'s curve of `o` from `at` (a point on it) to its end farther from `far_from`.
fn piece_from(
    k: &Kernel,
    o: &Brep,
    e: EdgeId,
    at: Point3,
    far_from: Point3,
) -> Result<Option<Curve>> {
    let Some(mut c) = edge::create_trimmed_nurbs_curve(k, o, e)? else {
        return Ok(None);
    };
    let ivl = c.natural_interval();
    let dropped = c.drop_point(k, &ivl, at, None, f64::MAX, None, SolverOperation::Minimize)?;
    if !dropped.success {
        return Ok(None);
    }
    let t = dropped.parameter;
    let start = c.evaluate(k, ivl.min(), 0, true, true)?;
    let Some(s0) = start.first().copied() else {
        return Ok(None);
    };
    let s0 = Point3::new(s0.x, s0.y, s0.z);
    // keep the side whose end is away from `far_from`
    let mut keep = if s0.distance(far_from) > at.distance(far_from) {
        Extent1d::from_min_max(ivl.min(), t)
    } else {
        Extent1d::from_min_max(t, ivl.max())
    };
    if keep.max() - keep.min() <= 1e-12 * (1.0 + ivl.max().abs()) {
        return Ok(None);
    }
    c.trim(k, &mut keep, TrimMode::Silent)?;
    Ok(Some(c))
}

/// The arcs of `corners`' rims, in the outset by `d`.
pub(super) fn rim_arcs(corners: &[Corner], d: f64) -> Vec<PinchedArc> {
    let mut arcs = Vec::new();
    for c in corners {
        for rim in &c.rims {
            arcs.push(PinchedArc {
                centre: rim.centre,
                out: rim.out,
                ends: rim.ends,
                rho: c.rho,
                d,
                patch: None,
            });
        }
    }
    arcs
}

/// `o` (the outset of the sharpened body, or a shell whose foot corners are mitred) with each
/// arc's region added (see the module notes), its patch carrying the attributes of its face of
/// `source`; `None` where any part of it is not found or it does not close.
#[allow(clippy::too_many_lines)] // one construction, in order
pub(in crate::offset::offset_executive) fn cornered(
    k: &mut Kernel,
    o: &Brep,
    arcs: &[PinchedArc],
    source: Option<&Brep>,
) -> Result<Option<Brep>> {
    let tol = o.tolerance().max(1e-9);
    let mut edits = Edits {
        keep_attributes: source.is_some(),
        ..Edits::default()
    };
    for rim in arcs {
        let (rho, d) = (rim.rho, rim.d);
        let h_star = apex_height(rho, d);
        let v_star = det::acos((-rho / d).max(-1.0));
        let a = rim.out;
        let (Some(u0), Some(u1)) = (
            radial(rim.ends[0], rim.centre, a),
            radial(rim.ends[1], rim.centre, a),
        ) else {
            return Ok(None);
        };
        let kk = sharp_corner(rim.centre, rho, u0, u1) + a * d;
        let ends = [rim.ends[0] + a * d, rim.ends[1] + a * d];
        let centre = rim.centre + a * d;
        let apex = rim.centre + a * h_star;
        // the vertex at the sharp corner of the top's offset and its three edges
        let Some(vk) = o
            .vertex_list()
            .iter()
            .copied()
            .find(|&v| vertex::point(o, v).is_ok_and(|p| p.distance(kk) <= 10.0 * tol))
        else {
            return Ok(None);
        };
        let mut at_k: Vec<(EdgeId, Point3)> = Vec::new();
        for &e in o.edge_list() {
            let (x, y) = edge::start_end_vertices(o, e)?;
            let (Some(x), Some(y)) = (x, y) else {
                continue;
            };
            if x == vk || y == vk {
                let other: VertexId = if x == vk { y } else { x };
                at_k.push((e, vertex::point(o, other)?));
            }
        }
        if at_k.len() != 3 {
            return Ok(None);
        }
        // the lines along the top run from K' towards the arc's ends; the third edge, the
        // cylinders' common one, runs down
        let mut lines: [Option<EdgeId>; 2] = [None, None];
        let mut down = None;
        for &(e, p) in &at_k {
            let dir = p - kk;
            if dir.dot(a).abs() <= 10.0 * tol {
                for (slot, end) in lines.iter_mut().zip(ends) {
                    // (as far as the arc's end at least)
                    if (end - kk).unitize()?.dot(dir.unitize()?) > 1.0 - 1e-9
                        && dir.length() >= end.distance(kk) - 10.0 * tol
                    {
                        *slot = Some(e);
                    }
                }
            } else if dir.dot(a) < 0.0 && (p - apex).dot(a) <= 10.0 * tol {
                // (as far as the apex at least)
                down = Some((e, p));
            }
        }
        let ([Some(l0), Some(l1)], Some((bis, high))) = (lines, down) else {
            return Ok(None);
        };
        // the faces: the top's offset (on both lines) and each line's cylinder
        let f0 = edge::faces(o, l0, None)?;
        let f1 = edge::faces(o, l1, None)?;
        let Some(&top) = f0.iter().find(|f| f1.contains(f)) else {
            return Ok(None);
        };
        let (Some(&cyl0), Some(&cyl1)) = (
            f0.iter().find(|&&f| f != top),
            f1.iter().find(|&&f| f != top),
        ) else {
            return Ok(None);
        };
        edits.moves.push((l0, kk, ends[0]));
        edits.moves.push((l1, kk, ends[1]));
        // (none of it where the apex is its end)
        let piece = if high.distance(apex) <= tol {
            None
        } else {
            piece_from(k, o, bis, apex, kk)?
        };
        edits.swaps.push((bis, piece));
        edits
            .adds
            .push((top, l0, short_arc(centre, rho, ends[0], ends[1])?));
        // the end meridians: the arcs of radius d about the arc's ends, from the top down
        // to the apex
        let meridian = |end: Point3, u: Vec3| -> Result<Curve> {
            let mut frame = Axis2Placement::IDENTITY;
            frame.set_canonical(end - a * d, a, u * -1.0)?;
            Ok(Curve::from(BSplineCurve::create_circle_segment(
                3,
                &frame,
                d,
                0.0,
                (v_star - core::f64::consts::FRAC_PI_2).to_degrees(),
                NurbCircleParam::Quadratic,
            )?))
        };
        edits.adds.push((cyl0, l0, meridian(ends[0], u0)?));
        edits.adds.push((cyl1, l1, meridian(ends[1], u1)?));
        for f in [top, cyl0, cyl1] {
            if !edits.rebuilt.contains(&f) {
                edits.rebuilt.push(f);
            }
        }
        // the torus patch: a meridian turned about the axis across the arc, from the end
        // the turn about `a` leaves towards the other
        let (from, u_from, to_u) = if a.cross(u0).dot(u1) > 0.0 {
            (ends[0], u0, u1)
        } else {
            (ends[1], u1, u0)
        };
        let span = det::acos(u_from.dot(to_u).clamp(-1.0, 1.0)).to_degrees();
        let section = [meridian(from, u_from)?];
        let refs: Vec<Option<&Curve>> = section.iter().map(Some).collect();
        let mut sheet = directed::revolve(k, &refs, rim.centre, a, span, false)?;
        if let (Some(source), Some(patch)) = (source, rim.patch) {
            carry_attributes(source, patch, &mut sheet)?;
        }
        edits.sheets.push(sheet);
    }
    rebuild(k, o, edits)
}
