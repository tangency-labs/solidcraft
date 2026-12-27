//! (not in the fork) Holes through a round, filled before the move and drilled again after it.
//!
//! A hole through the bend of a flanged sheet opens on the bend's rounds, or cuts the lines where
//! they meet the flat faces. A round cut so cannot be taken off and put back, so the move of the
//! flat face was refused. The part as modelled, the move made before the hole was drilled, is the
//! body with the hole filled, moved with its rounds following, and drilled again.
//!
//! Only after the move refuses, and only for a wall on one cylinder, at any angle, that meets the
//! faces around it across no tangent edge and one of them curved. Each face it opens on is run on
//! across the opening, on its own surface: the patch is bounded by the wall's edges there and,
//! where the wall cut an edge between two of the faces in two, by the straight line that joins the
//! pieces. The filled body drilled again where it stands must be the body as it was, in volume and
//! number of faces, or the move stays refused.
//!
//! [`close_openings`] closes the openings of picked faces the same way, for good.

use super::holes::{cylinder_of, same_cylinder, Cylinder};
use super::{
    edge, face_across, face_edges, keep, marked_moved, on_target, put, FollowedBlendMark, Move,
    OffsetFacesExecutive, OffsetFacesRefusal, MARK_MOVED, TANGENCY_TOL_DEG,
};
use crate::blend::feature_executive::remove_patch_rims;
use crate::boolean::api_brep::boolean_difference;
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::{EntityRef, Result};
use crate::geom::attribute::Attribute;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::USE_DEFAULT;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::brep_volume_default;
use crate::math::{Point2, Point3};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side as Limit;
use crate::offset::offset_executive::consumed;
use crate::primitive::api_primitives::create_cylinder_on;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

use crate::topology::brep::p1::faces as all_faces;
use crate::topology::brep::p2::ArenaNotifyState;
use crate::topology::brep::validation::assert_valid;
use crate::topology::trimming_tools::{trim_surface_with_model_space_curves, TrimInput};
use crate::topology::{Brep, EdgeId, FaceId, VertexId};

/// How many equal steps an edge is read in, for the hole's reach and a patch's sense.
const STEPS: u32 = 16;

/// The most a drilled body's volume may differ from the body's as it was, as a share of the
/// drill's.
const SAME_VOLUME: f64 = 1e-4;

/// The accuracy the two volumes are measured with.
const VOLUME_ACCURACY: f64 = 1e-9;

/// A piece of a patch's boundary, from one vertex to the other.
struct Side {
    curve: Curve,
    from: VertexId,
    to: VertexId,
}

/// The drill of a filled hole.
struct Drill {
    cylinder: Cylinder,
    /// The wall's extent along the axis, from its origin.
    reach: [f64; 2],
    /// What the wall's face carries, for the face the drill leaves.
    attributes: Vec<Attribute>,
}

/// A hole through a round.
struct ThroughHole {
    wall: Vec<FaceId>,
    drill: Drill,
    closing: Closing,
}

/// What closes the openings of faces taken off a body.
struct Closing {
    /// The faces they open on, those of one surface together.
    around: Vec<Vec<FaceId>>,
    /// The patches: a surface and its closed boundary, in the surface's sense.
    patches: Vec<(Surface, Vec<Curve>)>,
    /// One of the faces is curved.
    curved: bool,
}

/// The points of edge `e` at equal steps from its start to its end.
fn points(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Vec<Point3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(Vec::new());
    };
    let span = edge::interval(b, e)?;
    (0..=STEPS)
        .map(|i| curve.evaluate_point(k, span.evaluate(f64::from(i) / f64::from(STEPS))))
        .collect()
}

/// The points of a closed boundary in order, its last piece's end the first one's start.
fn boundary_points(k: &Kernel, sides: &[Curve]) -> Result<Vec<Point3>> {
    let mut out = Vec::new();
    for curve in sides {
        let span = curve.natural_interval();
        for i in 0..STEPS {
            out.push(curve.evaluate_point(k, span.evaluate(f64::from(i) / f64::from(STEPS)))?);
        }
    }
    Ok(out)
}

/// `Vec::swap_remove`, `None` past the end.
fn take_at<T>(list: &mut Vec<T>, i: usize) -> Option<T> {
    if i >= list.len() {
        return None;
    }
    let last = list.pop()?;
    Some(match list.get_mut(i) {
        Some(at) => std::mem::replace(at, last),
        None => last,
    })
}

/// `sides` in closed loops, each piece run from the one before it, or `None` where they do not
/// close, two at every vertex.
fn loops_of(k: &Kernel, mut sides: Vec<Side>) -> Result<Option<Vec<Vec<Curve>>>> {
    let mut loops = Vec::new();
    while let Some(first) = sides.pop() {
        let (start, mut at) = (first.from, first.to);
        let mut run = vec![first.curve];
        while at != start {
            let mut next = sides
                .iter()
                .enumerate()
                .filter(|(_, s)| s.from == at || s.to == at)
                .map(|(i, _)| i);
            let (Some(i), None) = (next.next(), next.next()) else {
                return Ok(None);
            };
            let Some(mut side) = take_at(&mut sides, i) else {
                return Ok(None);
            };
            if side.from == at {
                at = side.to;
            } else {
                let span = side.curve.natural_interval();
                side.curve.reverse_parameterization(k, &span)?;
                at = side.from;
            }
            run.push(side.curve);
        }
        if sides.iter().any(|s| s.from == start || s.to == start) {
            return Ok(None);
        }
        loops.push(run);
    }
    Ok(Some(loops))
}

/// `boundary` run so that it goes round its inside to the left on `surface`, seen from the end of
/// the surface's normal; `None` where that cannot be told.
fn in_the_surface_s_sense(
    k: &Kernel,
    surface: &Surface,
    mut boundary: Vec<Curve>,
) -> Result<Option<Vec<Curve>>> {
    let at = boundary_points(k, &boundary)?;
    let Some(&first) = at.first() else {
        return Ok(None);
    };
    let mut middle = Vec3::new(0.0, 0.0, 0.0);
    let mut area = Vec3::new(0.0, 0.0, 0.0);
    for (i, &p) in at.iter().enumerate() {
        let next = at.get(i + 1).copied().unwrap_or(first);
        middle += p - first;
        area += (p - first).cross(next - first);
    }
    let count = f64::from(u32::try_from(at.len()).unwrap_or(u32::MAX));
    let middle = first + middle * (1.0 / count);
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let foot = surface.drop_point::<NoObject>(k, middle, &domain, &DropPointOptions::default())?;
    if !foot.success {
        return Ok(None);
    }
    let normal = surface.evaluate_normal(k, foot.result_uv, Limit::Left, Limit::Left)?;
    let turn = area.dot(normal);
    if turn.is_nan() || turn == 0.0 {
        return Ok(None);
    }
    if turn < 0.0 {
        boundary.reverse();
        for curve in &mut boundary {
            let span = curve.natural_interval();
            curve.reverse_parameterization(k, &span)?;
        }
    }
    Ok(Some(boundary))
}

/// A copy of face `f`'s surface to lay a patch with the boundary `at` on: a plane is continued
/// over the boundary, any other surface is as it is.
fn support(k: &Kernel, b: &Brep, f: FaceId, at: &[Point3]) -> Result<Option<Surface>> {
    let Some(own) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    let mut surface = own.copy(k)?;
    let mut domain = surface.natural_uv_domain_with_nurb(k)?;
    if let SurfaceKind::Plane(plane) = surface.kind_mut() {
        let frame = *plane.position();
        for &p in at {
            let off = p - frame.origin();
            domain = domain.union(&Extent2d::from_points(
                Point2::new(off.dot(frame.x_axis()), off.dot(frame.y_axis())),
                Point2::new(off.dot(frame.x_axis()), off.dot(frame.y_axis())),
            ));
        }
        plane.update_analytical_domain(&domain);
    }
    Ok(Some(surface))
}

/// The part of `surface` inside `boundary`, trimmed to `tolerance`, the body's own: a looser patch
/// would loosen the whole body it is stitched to.
fn sheet(k: &mut Kernel, surface: Surface, boundary: Vec<Curve>, tolerance: f64) -> Result<Brep> {
    let mut b = crate::topology::brep::p3::new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    let region = b.infinite_region();
    let mut state = ArenaNotifyState::new(&b);
    let mut env = state.env(None);
    let input = TrimInput {
        loop_counts: vec![boundary.len()],
        orientations: vec![OrientType::Same; boundary.len()],
        curves: boundary,
        loop_points: Vec::new(),
        uv_domain: surface.natural_uv_domain_with_nurb(k)?,
        surface,
        surface_orientation: OrientType::Same,
    };
    trim_surface_with_model_space_curves(
        k, &mut b, region, tolerance, input, true, true, true, &mut env,
    )?;
    Ok(b)
}

/// The curved surfaces of the faces `around` a hole, each once; none for faces of one surface that
/// do not carry it over the same extent.
fn curved_surfaces(k: &Kernel, b: &Brep, around: &[Vec<FaceId>]) -> Result<Vec<Surface>> {
    let mut own = Vec::new();
    for same in around {
        let mut found: Option<Surface> = None;
        let mut alike = true;
        for &f in same {
            let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
                continue;
            };
            match &found {
                None => found = Some(surface.clone_for_evaluation()?),
                Some(first) => alike &= first.approx_eq(k, surface)?,
            }
        }
        own.extend(found.filter(|s| alike && !matches!(s.kind(), SurfaceKind::Plane(_))));
    }
    Ok(own)
}

/// Gives the filled face `f` the surface among `own` that it lies on, as it was before the hole was
/// filled, where another face of the body still has that surface. Running a patch into a face
/// lengthens the face's surface past it. The two halves of a round that the seam of its cylinder
/// splits are told by their one surface, so a half with a longer one was no part of the round, and
/// the round stayed behind. A face that took the patch's sense keeps its surface: its own one faces
/// the other way.
fn give_back(k: &mut Kernel, b: &mut Brep, f: FaceId, own: &[Surface], tol: f64) -> Result<()> {
    for surface in own {
        if !on_target(k, b, f, std::slice::from_ref(surface), tol)? {
            continue;
        }
        let same = match crate::topology::face::p2::surface(b, f)? {
            Some(now) => now.approx_eq(k, surface)?,
            None => true,
        };
        if same || !faces_as(k, b, f, surface)? {
            return Ok(());
        }
        let mut shared = false;
        for g in all_faces(b, None)? {
            if g != f {
                if let Some(other) = crate::topology::face::p2::surface(b, g)? {
                    shared |= other.approx_eq(k, surface)?;
                }
            }
        }
        if !shared {
            return Ok(());
        }
        let surface = surface.copy(k)?;
        return crate::topology::brep::p3::with_kernel_callbacks(k, b, |k, b, env| {
            let face_ref = (env.key_of)(EntityRef::Face(f));
            crate::topology::brep::p2::replace_surface(
                k,
                b,
                env,
                f,
                surface,
                face_ref,
                crate::topology::brep::p2::OldSurface::Delete,
                true,
            )
            .map(drop)
        });
    }
    Ok(())
}

/// Whether `surface` faces the same way as face `f`'s own in the middle of the face's domain.
fn faces_as(k: &Kernel, b: &Brep, f: FaceId, surface: &Surface) -> Result<bool> {
    let Some(own) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(false);
    };
    let domain = crate::topology::face::p2::uv_domain(b, f)?;
    let (from, to) = (domain.min(), domain.max());
    let at = Point2::new((from.x + to.x) * 0.5, (from.y + to.y) * 0.5);
    let on = own.evaluate_point(k, at)?;
    let natural = surface.natural_uv_domain_with_nurb(k)?;
    let foot = surface.drop_point::<NoObject>(k, on, &natural, &DropPointOptions::default())?;
    if !foot.success {
        return Ok(false);
    }
    let one = own.evaluate_normal(k, at, Limit::Left, Limit::Left)?;
    let other = surface.evaluate_normal(k, foot.result_uv, Limit::Left, Limit::Left)?;
    Ok(one.dot(other) > 0.0)
}

/// An edge the wall cut in two, as it ends on the wall: the piece, its vertex on the wall, and
/// the faces beside it (their places in the hole's faces around).
struct Cut {
    piece: EdgeId,
    at: VertexId,
    beside: [usize; 2],
}

/// The straight line that joins the two pieces of a cut edge across the hole, or `None` where the
/// pieces are not of one straight edge that the hole cut.
fn bridge(
    k: &Kernel,
    b: &Brep,
    cylinder: Option<&Cylinder>,
    one: &Cut,
    other: &Cut,
    tol: f64,
) -> Result<Option<Curve>> {
    let far = |cut: &Cut| -> Result<Option<VertexId>> {
        Ok(match edge::start_end_vertices(b, cut.piece)? {
            (Some(s), Some(t)) if s == cut.at && t != cut.at => Some(t),
            (Some(s), Some(t)) if t == cut.at && s != cut.at => Some(s),
            _ => None,
        })
    };
    let (Some(p), Some(q)) = (far(one)?, far(other)?) else {
        return Ok(None);
    };
    let (p, q) = (b.vertex(p)?.point, b.vertex(q)?.point);
    let Ok(along) = (q - p).unitize() else {
        return Ok(None);
    };
    let place = |x: Point3| (x - p).dot(along);
    for cut in [one, other] {
        for x in points(k, b, cut.piece)? {
            let off = x - p;
            if (off - along * off.dot(along)).length() > tol {
                return Ok(None);
            }
        }
    }
    let (from, to) = (b.vertex(one.at)?.point, b.vertex(other.at)?.point);
    let middle = from + (to - from) * 0.5;
    if place(to) <= place(from) + tol || cylinder.is_some_and(|c| c.off_axis(middle) >= c.radius())
    {
        return Ok(None);
    }
    Ok(Some(Curve::from(Line::from_points(from, to, 3))))
}

/// The hole through a round whose wall holds `start`, or `None` for anything else.
fn through_hole(k: &Kernel, b: &mut Brep, start: FaceId, tol: f64) -> Result<Option<ThroughHole>> {
    let Some(cylinder) = cylinder_of(k, b, start, tol)? else {
        return Ok(None);
    };
    // the wall, and the edges it opens at with the face across each
    let mut wall = vec![start];
    let mut mouth: Vec<(EdgeId, FaceId)> = Vec::new();
    let mut i = 0;
    while let Some(&f) = wall.get(i) {
        i += 1;
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                if edge::faces(b, e, None)?.iter().all(|&x| x == f) {
                    continue;
                }
                return Ok(None);
            };
            if wall.contains(&g) {
                continue;
            }
            if let Some(other) = cylinder_of(k, b, g, tol)? {
                if same_cylinder(&cylinder, &other, tol) {
                    wall.push(g);
                    continue;
                }
            }
            if edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
                return Ok(None);
            }
            mouth.push((e, g));
        }
    }
    let mut reach = [f64::INFINITY, f64::NEG_INFINITY];
    for &(e, _) in &mouth {
        for p in points(k, b, e)? {
            let at = cylinder.along(p);
            reach = [reach[0].min(at), reach[1].max(at)];
        }
    }
    if reach.iter().any(|x| !x.is_finite()) {
        return Ok(None);
    }
    let Some(closing) = closing(k, b, &wall, &mouth, Some(&cylinder), tol)? else {
        return Ok(None);
    };
    if !closing.curved {
        return Ok(None);
    }
    let marked =
        |b: &Brep, f: FaceId| FollowedBlendMark::has(b, Some(EntityRef::Face(f)), MARK_MOVED);
    if closing
        .around
        .iter()
        .any(|same| same.iter().any(|&f| marked(b, f)) && !same.iter().all(|&f| marked(b, f)))
    {
        return Ok(None);
    }
    let attributes = keep(b, EntityRef::Face(start));
    Ok(Some(ThroughHole {
        wall,
        drill: Drill {
            cylinder,
            reach,
            attributes,
        },
        closing,
    }))
}

/// The patches that close the openings of the faces `wall` on the faces across the edges `mouth`,
/// each on the surface of the face it lies in, or `None` where an edge that ends at an opening
/// does not go on in one straight line past it. A line lies inside `cylinder` where one is given.
#[allow(clippy::too_many_lines)] // one walk: the wall's edges, the cut edges, the patches
fn closing(
    k: &Kernel,
    b: &Brep,
    wall: &[FaceId],
    mouth: &[(EdgeId, FaceId)],
    cylinder: Option<&Cylinder>,
    tol: f64,
) -> Result<Option<Closing>> {
    // the faces it opens on, the pieces the hole cut one face into together
    let mut around: Vec<Vec<FaceId>> = Vec::new();
    let mut curved = false;
    for &(_, g) in mouth {
        if around.iter().any(|same| same.contains(&g)) {
            continue;
        }
        let Some(own) = crate::topology::face::p2::surface(b, g)? else {
            return Ok(None);
        };
        curved |= !matches!(own.kind(), SurfaceKind::Plane(_));
        let own = [own.clone_for_evaluation()?];
        let mut place = None;
        for (i, same) in around.iter().enumerate() {
            if let Some(&f) = same.first() {
                if on_target(k, b, f, &own, tol)? {
                    place = Some(i);
                    break;
                }
            }
        }
        match place.and_then(|i| around.get_mut(i)) {
            Some(same) => same.push(g),
            None => around.push(vec![g]),
        }
    }
    let place_of = |f: FaceId| around.iter().position(|same| same.contains(&f));

    // the wall's edges as sides of the patches
    let mut sides: Vec<Vec<Side>> = around.iter().map(|_| Vec::new()).collect();
    let mut corners: Vec<VertexId> = Vec::new();
    for &(e, g) in mouth {
        let (Some(from), Some(to)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        corners.extend([from, to]);
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(None);
        };
        let mut curve = curve.copy(k)?;
        let mut span = edge::interval(b, e)?;
        curve.trim(k, &mut span, TrimMode::Silent)?;
        let Some(patch) = place_of(g).and_then(|i| sides.get_mut(i)) else {
            return Ok(None);
        };
        patch.push(Side { curve, from, to });
    }
    corners.sort_unstable();
    corners.dedup();

    // the edges the wall cut in two, and the lines across the hole that join them
    let mut cuts: Vec<Cut> = Vec::new();
    for &v in &corners {
        for piece in crate::topology::vertex::edges(b, v, None)? {
            let beside = edge::faces(b, piece, None)?;
            if beside.iter().any(|f| wall.contains(f)) {
                continue;
            }
            let [f, g] = beside.as_slice() else {
                return Ok(None);
            };
            let (Some(f), Some(g)) = (place_of(*f), place_of(*g)) else {
                return Ok(None);
            };
            if f == g {
                return Ok(None);
            }
            cuts.push(Cut {
                piece,
                at: v,
                beside: [f.min(g), f.max(g)],
            });
        }
    }
    while let Some(one) = cuts.pop() {
        let mut found = None;
        for (i, other) in cuts.iter().enumerate() {
            if other.beside == one.beside {
                if let Some(line) = bridge(k, b, cylinder, &one, other, tol)? {
                    if found.is_some() {
                        return Ok(None);
                    }
                    found = Some((i, line));
                }
            }
        }
        let Some((i, line)) = found else {
            return Ok(None);
        };
        let Some(other) = take_at(&mut cuts, i) else {
            return Ok(None);
        };
        for g in one.beside {
            let Some(patch) = sides.get_mut(g) else {
                return Ok(None);
            };
            patch.push(Side {
                curve: line.copy(k)?,
                from: one.at,
                to: other.at,
            });
        }
    }

    let mut patches = Vec::new();
    for (same, sides) in around.iter().zip(sides) {
        let Some(&face) = same.first() else {
            return Ok(None);
        };
        let Some(loops) = loops_of(k, sides)? else {
            return Ok(None);
        };
        for boundary in loops {
            let Some(surface) = support(k, b, face, &boundary_points(k, &boundary)?)? else {
                return Ok(None);
            };
            let Some(boundary) = in_the_surface_s_sense(k, &surface, boundary)? else {
                return Ok(None);
            };
            patches.push((surface, boundary));
        }
    }
    Ok(Some(Closing {
        around,
        patches,
        curved,
    }))
}

/// The first hole through a round, in the order of the body's faces.
fn first_through_hole(k: &Kernel, b: &mut Brep, tol: f64) -> Result<Option<ThroughHole>> {
    for f in all_faces(b, None)? {
        match through_hole(k, b, f, tol) {
            Ok(None) => {}
            Err(e) if !e.is_unported_or_cancelled() => {}
            r => return r,
        }
    }
    Ok(None)
}

/// Takes the faces `wall` off `b` and closes their openings with the patches of `closing`, each run
/// into the face it lies beside. Returns whether that gives a solid of the faces there were but
/// `wall`, the pieces of a face joined, no looser and in no more lumps than it was.
fn fill(k: &mut Kernel, b: &mut Brep, wall: &[FaceId], closing: Closing) -> Result<bool> {
    let supports: Vec<FaceId> = closing.around.iter().flatten().copied().collect();
    let left =
        (all_faces(b, None)?.len() + closing.around.len()).checked_sub(wall.len() + supports.len());
    let (tolerance, regions) = (b.tolerance(), b.regions().len());
    let own = curved_surfaces(k, b, &closing.around)?;
    let editing = b.editing_enabled();
    crate::topology::brep::p5::remove_faces(k, b, editing, wall)?;
    let mut laid = Vec::new();
    for (surface, boundary) in closing.patches {
        let mut patch = sheet(k, surface, boundary, tolerance)?;
        let faces = all_faces(&patch, None)?;
        let copies = crate::topology::brep::p7::copy_faces_carrying_checked(
            k,
            &mut patch,
            &faces,
            b,
            |_, cause| cause,
        )?;
        if copies.is_empty() {
            return Ok(false);
        }
        laid.extend(copies.into_iter().map(|(_, made)| made));
    }
    super::stitch_and_orient(k, b, &super::StitchAndOrientOptions::default())?;
    b.refresh_cached_topology();
    remove_patch_rims(k, b, &supports, &laid)?;
    b.refresh_cached_topology();
    for f in supports.into_iter().chain(laid) {
        if b.face(f).is_ok() {
            give_back(k, b, f, &own, tolerance)?;
        }
    }
    b.refresh_cached_topology();
    Ok(b.tolerance() <= tolerance
        && b.regions().len() <= regions
        && left == Some(all_faces(b, None)?.len())
        && crate::topology::brep::p2::is_manifold_solid(b)?)
}

/// (not in the fork) Takes the faces `picked` off the solid `b` and runs each face they open on
/// across its opening, on its own surface. A line between two of those faces that the picked ones
/// cut in two goes on through the gap, also one where they touch and no extension of the two
/// would find it: where a round meets the wall that a hole goes through beside it
/// (tangency-labs/solidcraft#41749). Returns whether that closes the solid; where it does not, and
/// with an error, `b` is left part way.
///
/// # Errors
///
/// Those of reading the faces and of closing the openings.
pub fn close_openings(k: &mut Kernel, b: &mut Brep, picked: &[FaceId]) -> Result<bool> {
    let tol = b.tolerance();
    let mut mouth: Vec<(EdgeId, FaceId)> = Vec::new();
    for &f in picked {
        for e in face_edges(b, f)? {
            let beside = edge::faces(b, e, None)?;
            let mut kept = beside.iter().filter(|g| !picked.contains(g));
            match (kept.next(), kept.next(), beside.len()) {
                (None, ..) => {}
                (Some(&g), None, 2) => mouth.push((e, g)),
                _ => return Ok(false),
            }
        }
    }
    match closing(k, b, picked, &mouth, None, tol)? {
        Some(closing) if !closing.patches.is_empty() => {
            let editing = b.editing_enabled();
            b.set_editing_enabled(true);
            let filled = fill(k, b, picked, closing);
            b.set_editing_enabled(editing);
            filled
        }
        _ => Ok(false),
    }
}

impl Drill {
    /// Cuts the hole out of `b`, the drill `past` both ends of the wall as it was. Returns whether
    /// it went through: neither end of the drill is left as a face.
    fn cut(&self, k: &mut Kernel, b: &mut Brep, past: f64, tol: f64) -> Result<bool> {
        let [from, to] = [self.reach[0] - past, self.reach[1] + past];
        let Some(frame) = self.cylinder.frame_at(from) else {
            return Ok(false);
        };
        let mut drill = self.solid(k, &frame, to - from)?;
        for f in all_faces(&drill, None)? {
            if consumed::plane(&drill, f)?.is_none() {
                put(&mut drill, &self.attributes, Some(EntityRef::Face(f)))?;
            }
        }
        let body = std::mem::take(b);
        *b = boolean_difference(k, body, drill)?;
        b.refresh_cached_topology();
        if !crate::topology::brep::p2::is_manifold_solid(b)? {
            return Ok(false);
        }
        for f in all_faces(b, None)? {
            let Some(p) = consumed::plane(b, f)? else {
                continue;
            };
            if self.cylinder.is_square_to(p.normal)
                && [from, to]
                    .iter()
                    .any(|end| (self.cylinder.along(p.origin) - end).abs() <= tol)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn solid(&self, k: &mut Kernel, frame: &Axis2Placement, height: f64) -> Result<Brep> {
        create_cylinder_on(k, frame, self.cylinder.radius(), height)
    }

    /// The drill's volume over the wall's extent.
    fn volume(&self) -> f64 {
        let r = self.cylinder.radius();
        crate::math::PI * r * r * (self.reach[1] - self.reach[0])
    }
}

impl OffsetFacesExecutive {
    /// (not in the fork) The move `how` of the faces marked moved, made with the holes through
    /// rounds filled and drilled again after it. `None` where there is no such hole, one does not
    /// fill, no round follows, or a drill does not go through.
    ///
    /// # Errors
    ///
    /// Those of the move, of the filling and of the drilling.
    pub(super) fn move_without_through_holes(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        distance: f64,
        tol: f64,
    ) -> Result<Option<()>> {
        let mut drills: Vec<Drill> = Vec::new();
        while let Some(hole) = first_through_hole(k, b, tol)? {
            let past = distance.abs() + hole.drill.cylinder.radius();
            let mut before = b.clone_standing_for_self()?;
            let faces = all_faces(b, None)?;
            let drill = hole.drill;
            if !fill(k, b, &hole.wall, hole.closing)? {
                return Ok(None);
            }
            // drilled again where it stands, it is the body as it was
            let mut again = b.clone_standing_for_self()?;
            if !drill.cut(k, &mut again, past, tol)?
                || all_faces(&again, None)?.len() != faces.len()
            {
                return Ok(None);
            }
            let had = brep_volume_default(k, &mut before, VOLUME_ACCURACY)?;
            let has = brep_volume_default(k, &mut again, VOLUME_ACCURACY)?;
            let apart = (had - has).abs();
            if apart.is_nan() || apart > SAME_VOLUME * drill.volume() {
                return Ok(None);
            }
            drills.push(drill);
        }
        if drills.is_empty() {
            return Ok(None);
        }
        let moved = marked_moved(b)?;
        self.follow_with_picked(k, b, &moved, Vec::new(), Move::By { distance, tol }, tol)?;
        // the hole kept a round beside the moved faces from following, and with the hole filled
        // none follows: it would stay behind, beside a step
        if self.followed == 0 {
            return Ok(None);
        }
        for drill in drills.iter().rev() {
            let past = distance.abs() + drill.cylinder.radius();
            if !drill.cut(k, b, past, tol)? {
                return Ok(None);
            }
        }
        let naming = b.naming();
        let recorded = b.geometry_owner_keys().clone();
        let keys =
            |e: EntityRef| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e);
        Ok(assert_valid(k, b, None, 2, true, &keys)?.then_some(()))
    }

    /// (not in the fork) `first`, the refusal of the move of the faces marked moved, unless the
    /// move can be made with the holes through rounds filled ([`Self::move_without_through_holes`]).
    ///
    /// # Errors
    ///
    /// `first` where that fails too; a cancellation.
    pub(super) fn past_through_holes(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        distance: f64,
        tol: f64,
        first: crate::error::SolidError,
    ) -> Result<()> {
        let (refusal, reason, followed) = (self.refusal, self.reason.clone(), self.followed);
        self.refusal = OffsetFacesRefusal::None;
        self.reason.clear();
        match b.with_rollback(
            |b| self.move_without_through_holes(k, b, distance, tol),
            |r| matches!(r, Ok(Some(()))),
        ) {
            Ok(Some(())) => Ok(()),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Ok(None) | Err(_) => {
                self.refusal = refusal;
                self.reason = reason;
                self.followed = followed;
                Err(first)
            }
        }
    }
}
