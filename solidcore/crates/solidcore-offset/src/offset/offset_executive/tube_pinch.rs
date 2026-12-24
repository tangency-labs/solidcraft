//! A rounded outset whose rim tube pinches at a hole's axis (not upstream; design note
//! `offset-tube-pinch`, after #13685).
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`offset_with_pinched_rims`] | none |
//!
//! **The event.** A rounded outset by `d` of a solid with a round hole: a wall `W` on a whole
//! cylinder of radius `rho` about the line `C + t a`, the material outside it, between two
//! planes square to `a`: the top `T` and either a bottom (a through hole: a second rim) or a
//! floor `F` (a blind bore or a recess). `W`'s rims with the top (and the bottom) are convex
//! circles, and with `d >= rho` the tube of radius `d` about each runs through the axis and
//! folds (`refuse_folding_tube`). `W`'s offset has radius `rho - d <= 0`: it vanishes.
//!
//! **The geometry.** Frame at the rim's centre `C`: `e_r` radial out from the axis, `a` along
//! the top's outward normal, heights `z` above the top. A point `p` over the hole's disc
//! (`r < rho`, `z > 0`) is nearest the body at the rim circle at its own angle, at distance
//! `sqrt((rho - r)^2 + z^2)`: the tube `C + rho e_r + d (cos v e_r + sin v a)`. Its distance
//! from the axis, `rho + d cos v`, is zero at `cos v* = -rho / d`: the tube pinches there, at
//! the apex `(axis, h*)`, `h* = d sin v* = sqrt(d^2 - rho^2)` (the top's own height at the
//! horn, `d = rho`). Over the disc the offset is the space under the tube's part
//! `v in [pi/2, v*]` (a `Torus` face, major radius `rho` and minor `d`, with a pole at the
//! apex), the dimple `D = { r < rho, (rho - r)^2 + z^2 > d^2, z <= d }` above it left out.
//! Inside the hole every point is within `rho <= d` of the wall: the hole is filled.
//! A floor at depth `Dep` below the top, moved to the height `u = d - Dep`, cuts the dimple at
//! `u` where `u > h*`: its offset is the disc of radius `rho - sqrt(d^2 - u^2)` there, and the
//! torus runs from the top's circle down to that disc's. Otherwise the floor is buried.
//!
//! **How it is built.** The body with each such hole filled (its walls and floor removed and
//! each rim closed by the disc it bounds) is a solid whose offset `O` contains the body's
//! offset: a point `p` near the plug that is not in the hole's disc's column above a rim is at
//! least as near the rim, the wall or the floor's edge as it is to the plug (its distance across
//! the axis and along it both at least as large), so `O` adds the dimples alone. The dimple
//! is under the disc `O` makes of the rim's disc, and that disc is replaced by the dimple's
//! skin: the torus face (and the floor's disc), a revolution of its section about the axis,
//! sewn to the top's offset along the rim's circle. Every new face is a torus or a plane.
//!
//! **When.** Decided from the topology and the numbers alone, before anything is built
//! ([`pinched_holes`]): the wall's faces on one cylinder, the material outside it; every edge
//! of the wall on the wall, the top, or the other end; the other end a plane square to the axis
//! (a floor: a whole disc meeting only the wall); `d >= rho` within the body's tolerance; and
//! nothing else of the body within `d` of a dimple: each face but the top, the wall and the
//! other end has a box apart from the dimple's grown by `d`, or lies on the top's side behind
//! it and apart from the hole's column, or is a plane square to the axis further than `d`
//! below the apex ([`clear`]). A hole that pinches with something else within `d` of a dimple
//! is refused as its tube's fold (`OffsetFailure::TubeFolds`, naming its rim and the largest
//! distance short of its radius): the dimple there is not the space the rim alone leaves.
//! Anything else (an elliptic rim, a cone or B-spline wall, a top not square to the axis, an
//! arc of a rim) is left to the executive, which refuses the fold as before.
//!
//! Deviations: none (no upstream counterpart). Any step that does not go through leaves the
//! body to the executive unchanged; only a cancellation is passed on.

pub(super) mod corners;

use super::consumed;
use super::covered_recess::{edges_across, loop_count, outward_normal};
use crate::curve::curve::Curve;
use crate::error::EntityRef;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use crate::query::api_queries::face_bounding_box;
use crate::surface::surface::SurfaceKind;
use crate::sweep::directed;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::{is_manifold_solid, ArenaNotifyState};
use crate::topology::brep::p3::{
    brep_copy, delete_face, merge_brep, notify_serial, topology_ref, with_kernel_callbacks,
    DeleteFaceOptions,
};
use crate::topology::brep::p8::{create_planar_face_with_3d_curves, FaceBuildEnv};
use crate::topology::face::p2 as face2;
use crate::topology::loopuse::notify_ref;
use crate::topology::topology_traverser::Marks;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId};
use crate::Result;

const OP: &str = "offset::offset_executive::tube_pinch";

/// A rim of a pinched hole: the circle where its wall meets a plane square to its axis.
#[derive(Debug, Clone, Copy)]
struct Rim {
    /// The plane (the top or a through hole's bottom).
    plane: FaceId,
    /// The rim's edge: the whole circle.
    edge: EdgeId,
    /// The circle's centre on the axis.
    centre: Point3,
    /// The plane's outward normal (unit), along the axis.
    out: Vec3,
    /// How far behind the plane the hole's other end lies (its depth from this rim).
    depth: f64,
    /// Whether the other end is a floor (kept, raised by `d`), not a second rim.
    floored: bool,
}

/// A hole whose rims' tubes pinch at its axis.
#[derive(Debug, Clone)]
struct Hole {
    /// The wall's faces, on one cylinder.
    walls: Vec<FaceId>,
    /// The floor of a blind hole.
    floor: Option<FaceId>,
    /// Its rims (two for a through hole).
    rims: Vec<Rim>,
    /// The cylinder's radius.
    rho: f64,
    /// Whether nothing else of the body comes within the distance of its dimples ([`clear`]):
    /// a hole that is not clear is refused (its tube folds, and the dimple would be wrong).
    clear: bool,
}

/// Whether two boxes share no point.
fn apart(a: &Extent3d, b: &Extent3d) -> bool {
    let (a0, a1, b0, b1) = (a.min(), a.max(), b.min(), b.max());
    a1.x < b0.x || b1.x < a0.x || a1.y < b0.y || b1.y < a0.y || a1.z < b0.z || b1.z < a0.z
}

/// The box of the solid cylinder of radius `r` about the axis through `c` along the unit `a`,
/// between the heights `h0 <= h1` along it.
fn column_box(c: Point3, a: Vec3, r: f64, h0: f64, h1: f64) -> Extent3d {
    let ends = [c + a * h0, c + a * h1];
    // the radius times the sine of the axis's angle to each coordinate axis, from the other two
    // components (not `1 - x^2`, which cancels for an axis near that coordinate's), padded by
    // a few rounding units of the radius
    let reach = |p: f64, q: f64| r * (p * p + q * q).sqrt() * (1.0 + 1e-12) + r * 1e-12;
    let (rx, ry, rz) = (reach(a.y, a.z), reach(a.x, a.z), reach(a.x, a.y));
    Extent3d::from_points(
        Point3::new(
            ends[0].x.min(ends[1].x) - rx,
            ends[0].y.min(ends[1].y) - ry,
            ends[0].z.min(ends[1].z) - rz,
        ),
        Point3::new(
            ends[0].x.max(ends[1].x) + rx,
            ends[0].y.max(ends[1].y) + ry,
            ends[0].z.max(ends[1].z) + rz,
        ),
    )
}

/// The height of the apex above a rim, `h* = sqrt(d^2 - rho^2)` (zero at the horn and within
/// the tolerance under it).
fn apex_height(rho: f64, d: f64) -> f64 {
    (d * d - rho * rho).max(0.0).sqrt()
}

/// The hole whose wall has the cylinder face `w`, where the outset by `d` pinches its rims
/// (see the module notes); `None` otherwise.
fn pinched_hole(k: &Kernel, b: &Brep, w: FaceId, d: f64, tol: f64) -> Result<Option<Hole>> {
    let cylinder_of = |f: FaceId| -> Result<Option<(Point3, Vec3, f64)>> {
        let Some(surface) = face2::surface(b, f)? else {
            return Ok(None);
        };
        let SurfaceKind::Cone(c) = surface.kind() else {
            return Ok(None);
        };
        if !c.is_cylinder() {
            return Ok(None);
        }
        let frame = c.rev.position;
        Ok(Some((frame.origin(), frame.z_axis(), c.radius(0.0))))
    };
    let Some((origin, axis, rho)) = cylinder_of(w)? else {
        return Ok(None);
    };
    let axis = axis.unitize()?;
    if !(rho > tol && rho.is_finite() && d >= rho - tol) {
        return Ok(None);
    }
    // a hole's wall: the outward normal points at the axis
    let hole_wall = |f: FaceId| -> Result<bool> {
        let Some((at, n)) = outward_normal(k, b, f)? else {
            return Ok(false);
        };
        let off = at - origin;
        let radial = off - axis * off.dot(axis);
        Ok(n.dot(radial) < 0.0)
    };
    // the same cylinder: the axis parallel, through the same line, the same radius
    let same_cylinder = |f: FaceId| -> Result<bool> {
        let Some((o, a, r)) = cylinder_of(f)? else {
            return Ok(false);
        };
        let a = a.unitize()?;
        let off = o - origin;
        let gap = off - axis * off.dot(axis);
        Ok(a.cross(axis).length() <= 1e-9 && gap.length() <= tol && (r - rho).abs() <= tol)
    };
    if !hole_wall(w)? {
        return Ok(None);
    }
    // the wall's faces, gathered across their edges; the planes they meet
    let mut walls = vec![w];
    let mut planes: Vec<FaceId> = Vec::new();
    let mut next = 0;
    while let Some(&f) = walls.get(next) {
        next += 1;
        for (_, across) in edges_across(b, f)? {
            match across.as_slice() {
                [] => {}
                [g] if walls.contains(g) || planes.contains(g) => {}
                [g] => {
                    if same_cylinder(*g)? {
                        if !hole_wall(*g)? {
                            return Ok(None);
                        }
                        walls.push(*g);
                    } else if consumed::plane(b, *g)?
                        .is_some_and(|p| (p.normal.dot(axis).abs() - 1.0).abs() <= 1e-9)
                    {
                        planes.push(*g);
                    } else {
                        return Ok(None);
                    }
                }
                _ => return Ok(None),
            }
        }
    }
    let [p, q] = planes.as_slice() else {
        return Ok(None);
    };
    let level = |g: FaceId| -> Result<Option<(f64, Vec3)>> {
        Ok(consumed::plane(b, g)?.map(|p| ((p.origin - origin).dot(axis), p.normal)))
    };
    let (Some((hp, np)), Some((hq, nq))) = (level(*p)?, level(*q)?) else {
        return Ok(None);
    };
    if (hp - hq).abs() <= tol {
        return Ok(None);
    }
    // each plane faces away from the hole (a rim) or into it (a floor)
    let rim_at = |np: Vec3, own: f64, other: f64| np.dot(axis) * (own - other) > 0.0;
    let (p_rim, q_rim) = (rim_at(np, hp, hq), rim_at(nq, hq, hp));
    let mut ends = Vec::new();
    let mut floor = None;
    for (g, rim, h, n, other) in [(*p, p_rim, hp, np, hq), (*q, q_rim, hq, nq, hp)] {
        if rim {
            ends.push((g, h, n, (h - other).abs()));
        } else {
            // a floor: a whole disc meeting the wall alone
            if floor.is_some()
                || loop_count(b, g)? != 1
                || !edges_across(b, g)?.iter().all(|(_, across)| {
                    across.len() == 1 && across.iter().all(|x| walls.contains(x))
                })
            {
                return Ok(None);
            }
            floor = Some(g);
        }
    }
    let mut rims = Vec::new();
    for (g, h, n, depth) in ends {
        // the rim: the wall's one edge with the plane, a closed curve
        let mut on: Vec<EdgeId> = Vec::new();
        for &f in &walls {
            for (e, across) in edges_across(b, f)? {
                if across.as_slice() == [g] && !on.contains(&e) {
                    on.push(e);
                }
            }
        }
        let [e] = on.as_slice() else {
            return Ok(None);
        };
        if !edge::is_closed(b, *e)? {
            return Ok(None);
        }
        rims.push(Rim {
            plane: g,
            edge: *e,
            centre: origin + axis * h,
            out: n.unitize()?,
            depth,
            floored: floor.is_some(),
        });
    }
    if rims.is_empty() {
        return Ok(None);
    }
    let mut hole = Hole {
        walls,
        floor,
        rims,
        rho,
        clear: false,
    };
    hole.clear = clear(k, b, &hole, d, tol)?;
    Ok(Some(hole))
}

/// Whether nothing of `b` but the hole's own faces comes within `d` of a dimple of `hole`
/// (see the module notes).
fn clear(k: &Kernel, b: &Brep, hole: &Hole, d: f64, tol: f64) -> Result<bool> {
    let rho = hole.rho;
    let h_star = apex_height(rho, d);
    for rim in &hole.rims {
        let (c, a) = (rim.centre, rim.out);
        // the dimple lies in the column of radius rho between h* and d over the rim: points
        // within d of it in the column of radius rho + d between h* - d and 2 d
        let near = column_box(c, a, rho + d + tol, h_star - d - tol, 2.0 * d + tol);
        // the hole's column under the rim
        let column = column_box(c, a, rho + tol, h_star - d - tol, tol);
        for f in bp1::faces(b, None)? {
            if f == rim.plane
                || hole.walls.contains(&f)
                || hole.floor == Some(f)
                || hole.rims.iter().any(|r| r.plane == f)
            {
                continue;
            }
            let bx = face_bounding_box(k, b, f, true)?;
            if apart(&bx, &near) {
                continue;
            }
            // behind the rim's plane, apart from the hole's column
            let behind = |p: Point3| (p - c).dot(a) <= tol;
            let (lo, hi) = (bx.min(), bx.max());
            let corners_behind = [lo.x, hi.x].iter().all(|&x| {
                [lo.y, hi.y]
                    .iter()
                    .all(|&y| [lo.z, hi.z].iter().all(|&z| behind(Point3::new(x, y, z))))
            });
            if corners_behind && apart(&bx, &column) {
                continue;
            }
            // a plane square to the axis further than d below the apex
            if let Some(p) = consumed::plane(b, f)? {
                if (p.normal.dot(a).abs() - 1.0).abs() <= 1e-9
                    && (p.origin - c).dot(a) < h_star - d - tol
                {
                    continue;
                }
            }
            return Ok(false);
        }
    }
    Ok(true)
}

/// The holes of `b` whose rims' tubes pinch at their axes in a rounded outset by `d`.
fn pinched_holes(k: &Kernel, b: &Brep, d: f64) -> Result<Vec<Hole>> {
    let tol = b.tolerance();
    let mut holes: Vec<Hole> = Vec::new();
    for f in bp1::faces(b, None)? {
        if holes.iter().any(|h| h.walls.contains(&f)) {
            continue;
        }
        if let Some(hole) = pinched_hole(k, b, f, d, tol)? {
            holes.push(hole);
        }
    }
    Ok(holes)
}

/// `b` with every hole it has filled (the `count` holes [`pinched_holes`] finds by `d`): their
/// walls and floors removed and each rim closed by the disc it bounds, sewn into a solid;
/// `None` where it does not close.
fn filled(k: &mut Kernel, b: &Brep, d: f64, count: usize) -> Result<Option<Brep>> {
    let mut x = brep_copy(k, b)?;
    let tol = x.tolerance();
    // the holes again, as the copy's faces (the copy numbers its objects afresh)
    let holes: Vec<Hole> = pinched_holes(k, &x, d)?
        .into_iter()
        .filter(|h| h.clear)
        .collect();
    if holes.len() != count {
        return Ok(None);
    }
    let mut circles = Vec::new();
    for hole in &holes {
        for rim in &hole.rims {
            let Some(c) = edge::curve(&x, rim.edge)? else {
                return Ok(None);
            };
            circles.push(c.copy(k)?);
        }
    }
    let gone: Vec<FaceId> = holes
        .iter()
        .flat_map(|h| h.walls.iter().copied().chain(h.floor))
        .collect();
    let editing = x.editing_enabled();
    x.set_editing_enabled(true);
    let made = (|| -> Result<()> {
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
        let this_face = |f: FaceId| notify_ref(EntityRef::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        for c in circles {
            create_planar_face_with_3d_curves(k, &mut x, None, &[c], tol, &mut fenv)?;
        }
        Ok(())
    })();
    x.set_editing_enabled(editing);
    x.refresh_cached_topology();
    made?;
    let sewn = crate::heal::stitch::p2::stitch_into_solid(k, &mut x)?;
    x.refresh_cached_topology();
    Ok((sewn.produces_a_solid && is_manifold_solid(&x)?).then_some(x))
}

/// The disc of `o` the outset by `d` made of `rim`'s disc: a plane square to the rim's axis at
/// `d` over it, bounded by one closed edge, the circle of radius `rho` about the axis; with
/// that edge's vertex.
fn moved_disc(
    k: &Kernel,
    o: &Brep,
    rim: &Rim,
    rho: f64,
    d: f64,
) -> Result<Option<(FaceId, Point3)>> {
    let tol = o.tolerance().max(1e-9);
    let centre = rim.centre + rim.out * d;
    for f in bp1::faces(o, None)? {
        let Some(p) = consumed::plane(o, f)? else {
            continue;
        };
        // square to the axis at that height (whichever side its use is read from)
        if (p.normal.dot(rim.out).abs() - 1.0).abs() > 1e-9
            || (p.origin - centre).dot(rim.out).abs() > tol
        {
            continue;
        }
        let across = edges_across(o, f)?;
        let [(e, _)] = across.as_slice() else {
            continue;
        };
        if !edge::is_closed(o, *e)? || loop_count(o, f)? != 1 {
            continue;
        }
        let Some(v) = edge::start_vertex(o, *e)? else {
            continue;
        };
        let at = vertex::point(o, v)?;
        let off = at - centre;
        if off.dot(rim.out).abs() > tol || (off.length() - rho).abs() > tol {
            continue;
        }
        // the disc's middle on the axis
        let bx = face_bounding_box(k, o, f, true)?;
        if bx.mid().distance(centre) > 10.0 * tol {
            continue;
        }
        return Ok(Some((f, at)));
    }
    Ok(None)
}

/// The skin of `rim`'s dimple: the section in the half-plane through `start` (the moved
/// disc's vertex, on the circle of radius `rho` at `d` over the rim) turned about the axis, a
/// sheet. The section is the tube's arc from `start` (`v = pi/2`) down to the apex
/// (`v = v*`), or, over a floor raised above the apex, to the floor's height and then across
/// it to the axis.
fn dimple_skin(k: &mut Kernel, rim: &Rim, rho: f64, d: f64, start: Point3) -> Result<Brep> {
    let (c, a) = (rim.centre, rim.out);
    let off = start - c;
    let e_r = (off - a * off.dot(a)).unitize()?;
    let rim_point = c + e_r * rho;
    let h_star = apex_height(rho, d);
    // the floor's height once moved, where it is above the apex
    let floor_at = rim.floored.then_some(d - rim.depth).filter(|&u| u > h_star);
    let end_angle = match floor_at {
        // d sin v = u, v in (pi/2, v*)
        Some(u) => core::f64::consts::PI - det::asin((u / d).min(1.0)),
        None => det::acos((-rho / d).max(-1.0)),
    };
    let mut frame = Axis2Placement::IDENTITY;
    frame.set_canonical(rim_point, a, e_r * -1.0)?;
    // the frame's angle 0 is `a` (v = pi/2), turning towards the axis: angle v - pi/2
    let arc = BSplineCurve::create_circle_segment(
        3,
        &frame,
        d,
        0.0,
        (end_angle - core::f64::consts::FRAC_PI_2).to_degrees(),
        NurbCircleParam::Quadratic,
    )?;
    let mut section = vec![Curve::from(arc)];
    if let Some(u) = floor_at {
        let r_f = rho + d * det::cos(end_angle);
        let from = c + e_r * r_f + a * u;
        section.push(Curve::from(directed::segment_apart(from, c + a * u, 1e-9)?));
    }
    let refs: Vec<Option<&Curve>> = section.iter().map(Some).collect();
    directed::revolve(k, &refs, c, a, 360.0, false)
}

/// `o` (the outset of the filled body) with each moved disc of `holes`' rims replaced by its
/// dimple's skin, sewn into a solid; `None` where a disc is not found or it does not close.
fn dimpled(k: &mut Kernel, mut o: Brep, holes: &[Hole], d: f64) -> Result<Option<Brep>> {
    for hole in holes {
        for rim in &hole.rims {
            let Some((disc, start)) = moved_disc(k, &o, rim, hole.rho, d)? else {
                return Ok(None);
            };
            let mut skin = dimple_skin(k, rim, hole.rho, d, start)?;
            let editing = o.editing_enabled();
            o.set_editing_enabled(true);
            let removed = {
                let mut state = ArenaNotifyState::new(&o);
                let mut env = state.env(None);
                let mut marks = Marks::default();
                let options = DeleteFaceOptions {
                    delete_edges_vertices: false,
                    do_region_nesting: true,
                    ..DeleteFaceOptions::default()
                };
                delete_face(k, &mut o, &mut env, &mut marks, disc, options)
            };
            o.set_editing_enabled(editing);
            removed?;
            let serial = notify_serial(&mut k.context, &mut skin)?;
            let source_key = move |e| topology_ref(serial, e);
            with_kernel_callbacks(k, &mut o, |k, g, env| {
                merge_brep(k, env, g, &skin, &source_key, None, None, true)
            })?;
            o.refresh_cached_topology();
        }
    }
    let sewn = crate::heal::stitch::p2::stitch_into_solid(k, &mut o)?;
    o.refresh_cached_topology();
    Ok((sewn.produces_a_solid && is_manifold_solid(&o)?).then_some(o))
}

/// A cancellation passed on; any other failure leaves the body to the executive.
pub(super) fn or_none<T>(r: Result<Option<T>>) -> Result<Option<T>> {
    match r {
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
        ok => ok,
    }
}

/// The rounded outset of the solid `b` by `distance` where its holes' rim tubes pinch at
/// their axes ([module](self)): `offset` (the caller's outset of a solid) of `b` with those
/// holes filled, each dimple then cut. `None` where `b` has no such hole, the outset is not
/// rounded or not outward, or any step does not go through (the caller then offsets `b` as
/// before, and refuses the folding tubes).
///
/// # Errors
///
/// A cancellation or spent fuel, from any step.
pub fn offset_with_pinched_rims(
    k: &mut Kernel,
    b: &Brep,
    distance: f64,
    round: bool,
    offset: &mut dyn FnMut(&mut Kernel, &mut Brep) -> Result<Brep>,
) -> Result<Option<Brep>> {
    if !(round && distance > 0.0 && distance.is_finite()) {
        return Ok(None);
    }
    let holes = or_none(pinched_holes(k, b, distance).map(Some))?.unwrap_or_default();
    // a hole whose rims pinch but with something else of the body within the distance of a
    // dimple: its tube folds and this event does not build it; refused, naming the rim and
    // the largest distance its tube is regular at (short of the hole's radius)
    if let Some(h) = holes.iter().find(|h| !h.clear) {
        if let Some(rim) = h.rims.first() {
            use crate::error::offset::OffsetFailure;
            use crate::error::Failure;
            let largest = (h.rho - b.tolerance()).max(0.0);
            return Err(Failure::new(
                OP,
                OffsetFailure::TubeFolds {
                    edge: rim.edge,
                    distance,
                    largest: (largest > 0.0).then_some(largest),
                },
            )
            .into_error());
        }
    }
    // round corners of pockets, windows and inside corners (the holes' walls are whole
    // cylinders, never corners)
    let corners = or_none(corners::pinched_corners(k, b, distance).map(Some))?.unwrap_or_default();
    // the same for a round corner this event does not build (a teardrop's major arc, or
    // something else within the distance of the corner's region)
    if let Some(c) = corners.iter().find(|c| c.blocked) {
        if let Some(rim) = c.rims.first() {
            use crate::error::offset::OffsetFailure;
            use crate::error::Failure;
            let largest = (c.rho - b.tolerance()).max(0.0);
            return Err(Failure::new(
                OP,
                OffsetFailure::TubeFolds {
                    edge: rim.edge,
                    distance,
                    largest: (largest > 0.0).then_some(largest),
                },
            )
            .into_error());
        }
    }
    if holes.is_empty() && corners.is_empty() {
        return Ok(None);
    }
    let filled_body = if holes.is_empty() {
        None
    } else {
        let Some(x) = or_none(filled(k, b, distance, holes.len()))? else {
            return Ok(None);
        };
        Some(x)
    };
    let base: &Brep = filled_body.as_ref().unwrap_or(b);
    // the corners again on the filled copy (it numbers its objects afresh)
    let corners = if holes.is_empty() {
        corners
    } else {
        match or_none(corners::pinched_corners(k, base, distance).map(Some))? {
            Some(c) if c.len() == corners.len() => c,
            _ => return Ok(None),
        }
    };
    let mut x = if corners.is_empty() {
        match filled_body {
            Some(x) => x,
            None => return Ok(None),
        }
    } else {
        let sh = corners::sharpened(k, base, &corners);
        let Some(sharp) = or_none(sh)? else {
            return Ok(None);
        };
        sharp
    };
    let off = offset(k, &mut x);
    let Some(mut o) = or_none(off.map(Some))? else {
        return Ok(None);
    };
    if !holes.is_empty() {
        let Some(dimpled) = or_none(dimpled(k, o, &holes, distance))? else {
            return Ok(None);
        };
        o = dimpled;
    }
    if corners.is_empty() {
        return Ok(Some(o));
    }
    let arcs = corners::rim_arcs(&corners, distance);
    or_none(corners::cornered(k, &o, &arcs, None))
}
