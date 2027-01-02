//! A weld bead's end on the foot blend: the faces it holds, the edge use it reads, the pair
//! of faces it is built between.

use crate::error::blend::BlendFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{EFF_ZERO, EFF_ZERO_RAD};
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::nurbs::knots::Side;
use crate::surface::surface::Surface;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, LoopId};

/// The operation a weld bead's failures name.
pub const OP: &str = "blend::weld_bead";

/// The parameters of `surface` (over `domain`) nearest `point`, from `near` when given;
/// `None` where the drop finds none.
///
/// # Errors
///
/// Those of the drop.
pub fn dropped(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    point: Point3,
    near: Option<Point2>,
) -> Result<Option<Point2>> {
    let d = surface.drop_point::<crate::surface::surface::p4::NoObject>(
        k,
        point,
        domain,
        &crate::surface::surface::p5::DropPointOptions {
            guess_uv: near,
            ..crate::surface::surface::p5::DropPointOptions::default()
        },
    )?;
    Ok(d.success.then_some(d.result_uv))
}

/// Whether `uv`, parameters of the support of `face`, lies on `face` of `target`, its boundary
/// included, by the kernel's classification, leaving `target` as it came in. Where every trim
/// curve the classification visits is already made it reads the part
/// ([`crate::query::face::p2::point_classify_prepared`]). Where one is not (a part saved
/// without some edge uses' uv curves), the classification would make it in the part, so it
/// runs on an exact copy of the part, which is then dropped
/// ([`Brep::with_rollback_untouched`], [`crate::query::face::p2::point_classify`]): one copy
/// per point classified, so each answer is the same whatever was classified before it (a copy
/// kept between points would carry the trims and the trim cache the earlier points made, which
/// the classification reads first).
///
/// # Errors
///
/// Those of the classification and of the copy.
pub fn face_holds(k: &Kernel, target: &mut Brep, face: FaceId, uv: Point2) -> Result<bool> {
    holds_against(k, target, face, uv, None)
}

/// [`face_holds`] with the face's holes ignored ([`hole_loops`]): a toe over a hole is on the
/// face (#24180 W19 item 2), a toe past the face's outer loop or inside a boss is not.
///
/// # Errors
///
/// Those of [`hole_loops`] and [`face_holds`].
pub fn face_holds_over_holes(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    uv: Point2,
) -> Result<bool> {
    let holes = hole_loops(k, target, face)?;
    face_holds_except(k, target, face, uv, &holes)
}

/// [`face_holds`] with the loops `holes` of `face` left out of the classification (the face's
/// [`hole_loops`], found once by a caller that classifies many points); with none, exactly
/// [`face_holds`].
///
/// # Errors
///
/// Those of the topology and of [`face_holds`].
pub fn face_holds_except(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    uv: Point2,
    holes: &[LoopId],
) -> Result<bool> {
    if holes.is_empty() {
        return holds_against(k, target, face, uv, None);
    }
    let kept: Vec<LoopId> = crate::topology::face::p2::loops(target, face, false, None)?
        .into_iter()
        .filter(|l| !holes.contains(l))
        .collect();
    holds_against(k, target, face, uv, Some(&kept))
}

/// The loops of `face` that are holes (#24180 W19 item 2): not its outer loop, measured the
/// way a hole is (clockwise in the face, `compute_loop_orientation` opposite: inside the outer
/// loop and not round the surface's period, which reads as unknown), and every rim edge proved
/// convex all along, the material falling away from the face ([`rim_falls_away`]): a hole
/// through the part, a blind hole or a pocket. A loop with a rim edge that rises anywhere (a
/// boss or stud standing on the face) is not one, nor is a loop whose orientation is not read
/// or one rim edge of which is not proved either way (neither of its faces planar, a piece left
/// undecided, or a reading refused or not ported): it stays in the face's normal check, as
/// before holes were told. The orientation and convexity are read on an exact copy of `b`, which
/// is left as it came in.
///
/// # Errors
///
/// Those of the topology and of the copy; a cancelled reading.
pub fn hole_loops(k: &Kernel, b: &mut Brep, face: FaceId) -> Result<Vec<LoopId>> {
    use crate::topology::face::p3::compute_loop_orientation;
    use crate::topology::loopuse::{is_outer_loop, loop_edgeuses};
    let mut inner = Vec::new();
    for l in crate::topology::face::p2::loops(b, face, false, None)? {
        if !is_outer_loop(b, l)? {
            let rim = loop_edgeuses(b, l)?;
            if !rim.is_empty() {
                inner.push((l, rim));
            }
        }
    }
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    b.with_rollback_untouched(
        |copy| {
            let mut holes = Vec::new();
            'loops: for (l, rim) in inner {
                match compute_loop_orientation(k, copy, face, l, None, false) {
                    Ok(OrientType::Opposite) => {}
                    Err(e) if e.is_cancelled() => return Err(e),
                    // another orientation, or one not read: not a hole
                    Ok(_) | Err(_) => continue,
                }
                for eu in rim {
                    match rim_falls_away(k, copy, eu) {
                        Ok(Some(true)) => {}
                        Err(e) if e.is_cancelled() => return Err(e),
                        // a rim edge rising somewhere (a boss), one not proved either way, or
                        // one not read: not a hole
                        Ok(_) | Err(_) => continue 'loops,
                    }
                }
                holes.push(l);
            }
            Ok(holes)
        },
        |_| false,
    )
}

/// What is proved of each of the edge uses `rims` of faces of `b` ([`rim_falls_away`]): `Some(true)`
/// where the material falls away from the face all along it, `Some(false)` where it is proved to rise
/// from the face somewhere (a wall, a boss), `None` where neither is proved (a round that leaves the
/// face smoothly) or the edge is not read. Read on
/// an exact copy of `b`, which is left as it came in.
///
/// # Errors
///
/// Those of the copy; a cancelled reading.
pub fn rims_read(k: &Kernel, b: &mut Brep, rims: &[EdgeuseId]) -> Result<Vec<Option<bool>>> {
    b.with_rollback_untouched(
        |copy| {
            let mut read = Vec::with_capacity(rims.len());
            for &eu in rims {
                read.push(match rim_falls_away(k, copy, eu) {
                    Ok(falls) => falls,
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) => None,
                });
            }
            Ok(read)
        },
        |_| false,
    )
}

/// Whether rim edge use `eu` of a face is convex all along its interval, the material of its
/// radial partner's face (the wall) falling away from the face: proved, not sampled, where one
/// of the two faces is planar. Then [`side_along`](crate::query::tangent_edge::side_along) bounds
/// the other face's binormal over the whole edge against the planar face's outward normal (a
/// convex edge's binormal into either face points away from the other face's outer side):
/// `Some(true)` where its part along that normal stays under [`RIM_FALLS`] all along,
/// `Some(false)` where it is proved to rise as far past flat somewhere (a boss), `None` where
/// neither face is planar, the faces meet smoothly (a round), or a piece is left undecided.
///
/// # Errors
///
/// Those of the topology, the evaluations and `side_along`; a cancelled reading.
fn rim_falls_away(k: &Kernel, b: &mut Brep, eu: EdgeuseId) -> Result<Option<bool>> {
    use crate::query::tangent_edge::{side_along, SideAlong};
    use crate::topology::edgeuse::p2::{evaluate_binormal_step_off, StepOffOptions};
    let (Some(wall), Some(e)) = (eu1::radial(b, eu)?, eu1::edge(b, eu)?) else {
        return Ok(None);
    };
    let middle = b.edge(e)?.interval.evaluate(0.5);
    for (flat, other) in [(eu, wall), (wall, eu)] {
        let Some(face) = eu1::face(b, flat)? else {
            continue;
        };
        let planar = match crate::topology::face::p2::surface(b, face)? {
            Some(surface) => surface.is_planar(k, EFF_ZERO)?.is_planar,
            None => false,
        };
        if !planar {
            continue;
        }
        let normal =
            evaluate_binormal_step_off(k, b, flat, middle, 0.0, &StepOffOptions::default())?
                .face_normal;
        // a wall on a cylinder (a bolt hole, a round boss): decided from its axis in one reading,
        // not bounded piece by piece (an imported I-beam web's holes took minutes that way)
        if let Some(falls) = cylinder_rim_falls(k, b, other, normal, middle)? {
            return Ok(Some(falls));
        }
        return Ok(match side_along(k, b, other, normal, RIM_FALLS)? {
            SideAlong::Within => Some(true),
            // not falling away all along is not yet rising: a round leaves the face level
            SideAlong::RunsOn { .. } => {
                let rises = side_along(k, b, other, normal, -RIM_FALLS)?;
                matches!(rises, SideAlong::RunsOn { .. }).then_some(false)
            }
            SideAlong::Undecided { .. } => None,
        });
    }
    Ok(None)
}

/// [`rim_falls_away`] where the wall (edge use `wall`) lies on a cylinder whose axis `z` is at
/// most 60 degrees off the planar face's normal `normal`, exactly. The rim lies in the planar
/// face, so its tangent `t` is square to `normal`, and the wall's tangent plane holds both `t`
/// and `z`: the wall's binormal is `±(z - (z.t) t)` made unit, whose part along the unit normal
/// is `±(z.n) / |z - (z.t) t|`, at least `|z.n|` (`STEEP_AXIS`) in size all along the edge and,
/// never zero there, of one sign. That sign, read at the edge's middle `middle`, decides it:
/// `Some(true)` where it falls away. `None` where the wall is not on such a cylinder, or the
/// reading is not clear of zero (left to [`side_along`](crate::query::tangent_edge::side_along)).
///
/// # Errors
///
/// Those of the topology and of the binormal's evaluation.
fn cylinder_rim_falls(
    k: &Kernel,
    b: &mut Brep,
    wall: EdgeuseId,
    normal: Vec3,
    middle: f64,
) -> Result<Option<bool>> {
    use crate::surface::surface::SurfaceKind;
    use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
    let Some(face) = eu1::face(b, wall)? else {
        return Ok(None);
    };
    let axis = match crate::topology::face::p2::surface(b, face)?.map(Surface::kind) {
        Some(SurfaceKind::Cone(c)) if c.is_cylinder() => c.canonical().origin.z_axis(),
        _ => return Ok(None),
    };
    let (n, z) = (normal.length(), axis.length());
    if n.is_nan() || z.is_nan() || n <= 0.0 || z <= 0.0 {
        return Ok(None);
    }
    if (axis.dot(normal) / (z * n)).abs() < STEEP_AXIS {
        return Ok(None);
    }
    let options = BinormalOptions::default();
    let binormal = evaluate_binormal(k, b, wall, middle, true, &options)?.binormal;
    let len = binormal.length();
    if len.is_nan() || len <= 0.0 {
        return Ok(None);
    }
    let part = binormal.dot(normal) / (len * n);
    // proved at least `STEEP_AXIS` in size: a reading near zero is not this case
    if part.is_nan() || part.abs() < 0.5 * STEEP_AXIS {
        return Ok(None);
    }
    Ok(Some(part < 0.0))
}

/// The least part along a planar face's unit normal of a cylinder's axis for
/// [`cylinder_rim_falls`] to decide its rim (the cosine of 60 degrees).
const STEEP_AXIS: f64 = 0.5;

/// The part along the planar face's outward normal that a rim edge's other face's binormal must
/// stay under all along for [`rim_falls_away`] to prove it convex: the faces meet at least a
/// thousandth of a degree past flat. The bound's margin, not a tolerance on the geometry.
const RIM_FALLS: f64 = -2e-5;

/// [`face_holds`]' classification of `uv` on `face`, against `loops` of the face only when
/// given (the others ignored), else against all of them.
fn holds_against(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    uv: Point2,
    loops: Option<&[LoopId]>,
) -> Result<bool> {
    use crate::intersect::point_class::{PointClassType as C, PointClassification};
    use crate::query::face::p2::{point_classify, point_classify_prepared, PointClassifyOptions};
    let tolerance = crate::geom::tol::zone_tol3d(k, crate::geom::tol::USE_DEFAULT);
    let zone = target.face(face)?.tolerance;
    let options = || PointClassifyOptions {
        src_zone_tol_3d: zone,
        use_uv_classification: true,
        tgt_loops_only: loops.is_some(),
        tgt_loops: loops,
        ..PointClassifyOptions::default()
    };
    let mut classification = PointClassification::new(tolerance);
    match point_classify_prepared(k, target, face, uv, &mut classification, options()) {
        Ok(()) => {
            return Ok(matches!(
                classification.point_class(),
                C::Face | C::Edge | C::Vertex | C::Edgeuse
            ));
        }
        Err(e) if e.is_unported() => {}
        Err(e) => return Err(e),
    }
    target.with_rollback_untouched(
        |copy| {
            let mut classification = PointClassification::new(tolerance);
            point_classify(k, copy, face, uv, &mut classification, options())?;
            Ok(matches!(
                classification.point_class(),
                C::Face | C::Edge | C::Vertex | C::Edgeuse
            ))
        },
        |_| false,
    )
}

/// The most faces [`continuing_faces`] gathers: a plate split into more pieces than this
/// within one leg of a joint is not looked at past them.
const RUN_FACES: usize = 64;

/// The faces a toe may run on onto past `face` of `target` (`face` itself not among them): those
/// reached from it, breadth first, across edges with exactly two faces, through faces that
/// continue its surface with the same outward side
/// ([`crate::query::faces_continue::faces_continue_within`], within `tol` inside `region`): the
/// other pieces of a face split by an imprint or a seam, or of a plate made of two faces. At
/// most [`RUN_FACES`]. `target` is only read.
///
/// # Errors
///
/// Those of the topology and of the comparison.
pub fn continuing_faces(
    target: &Brep,
    face: FaceId,
    tol: f64,
    region: &crate::geom::extent3d::Extent3d,
) -> Result<Vec<FaceId>> {
    use crate::query::faces_continue::{faces_continue_within, Continues};
    let mut run = vec![face];
    let mut next = 0;
    while let Some(&f) = run.get(next) {
        next += 1;
        for l in crate::topology::face::p2::loops(target, f, false, None)? {
            for u in crate::topology::loopuse::loop_edgeuses(target, l)? {
                let Some(e) = eu1::edge(target, u)? else {
                    continue;
                };
                let faces = edge::faces(target, e, None)?;
                let [a, b] = faces.as_slice() else {
                    continue;
                };
                let g = if *a == f { *b } else { *a };
                if g == f || run.contains(&g) || run.len() > RUN_FACES {
                    continue;
                }
                if faces_continue_within(target, f, g, e, tol, region)? == Continues::Proved {
                    run.push(g);
                }
            }
        }
    }
    run.retain(|&g| g != face);
    Ok(run)
}

/// `surface`, the surface of `face` of `body`, as the support a foot is solved on. A plane
/// carries on past a split of its face only as far as its own domain, which a split can leave
/// at the edge of the piece: a plane with faces that continue it ([`continuing_faces`], within
/// `tol` inside `region`) is given its domain grown to hold the corners of each such face's
/// bounding box, projected into the plane's parameters: as far as a toe can lie on the joined
/// faces, as a split-free plate's domain holds its one face. The plane is the same (its origin,
/// axes and scales, so its parameters, unchanged; the domain grown in place as
/// [`super::FootBlend::carried_past`] grows a support's), so a foot past the piece is found on it,
/// and a foot past every piece is not, as on a plate in one face. Any other surface, or a plane
/// with no such faces, is returned as it is. `body` is only read.
///
/// # Errors
///
/// Those of [`continuing_faces`], of the faces' bounding boxes and of growing the domain.
pub fn reaching_support(
    k: &Kernel,
    body: &Brep,
    face: FaceId,
    mut surface: Surface,
    tol: f64,
    region: &crate::geom::extent3d::Extent3d,
) -> Result<Surface> {
    if !matches!(
        surface.kind(),
        crate::surface::surface::SurfaceKind::Plane(_)
    ) {
        return Ok(surface);
    }
    let onward = continuing_faces(body, face, tol, region)?;
    if onward.is_empty() {
        return Ok(surface);
    }
    let mut corners = Vec::new();
    for g in onward {
        corners.extend(crate::query::api_queries::face_bounding_box(k, body, g, false)?.corners());
    }
    if let crate::surface::surface::p2::SurfaceKind::Plane(plane) = surface.kind_mut() {
        let mut domain = plane.step_uv_domain();
        for p in corners {
            domain.add_point(plane.project_point_to_uv_domain(p));
        }
        plane.adjust_step_uv_domain(&domain)?;
    }
    Ok(surface)
}

/// The box round `points`, grown by `grow` on every side: where [`continuing_faces`] compares
/// two planes.
#[must_use]
pub fn reach_box(points: &[Point3], grow: f64) -> crate::geom::extent3d::Extent3d {
    let first = points.first().copied().unwrap_or(Point3::ZERO);
    let (mut lo, mut hi) = (first, first);
    for p in points {
        lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    crate::geom::extent3d::Extent3d::from_bounds(
        lo.x - grow,
        lo.y - grow,
        lo.z - grow,
        hi.x + grow,
        hi.y + grow,
        hi.z + grow,
    )
}

/// Faces, each with its holes ([`with_holes`]), as [`held_on_any`] reads them.
pub type FacesWithHoles = Vec<(FaceId, Vec<LoopId>)>;

/// `faces` of `target`, each with its holes ([`hole_loops`]): read once, for [`held_on_any`] to
/// ask at every point.
///
/// # Errors
///
/// Those of the holes' reading.
pub fn with_holes(k: &Kernel, target: &mut Brep, faces: &[FaceId]) -> Result<FacesWithHoles> {
    faces
        .iter()
        .map(|&f| Ok((f, hole_loops(k, target, f)?)))
        .collect()
}

/// Whether the point `p` lies on one of `faces` of `target`, boundary included: dropped onto
/// each face's surface, within that face's tolerance of it, and classified on the face with its
/// holes (read beside it, [`with_holes`]) left out ([`face_holds_except`]), as the face a toe
/// starts on is read: a toe over a hole of a face it runs on onto past a split is on that face
/// (#24180 W19 item 2). `target` is left as it came in.
///
/// # Errors
///
/// Those of the drop, the evaluation and the classification.
pub fn held_on_any(
    k: &Kernel,
    target: &mut Brep,
    faces: &[(FaceId, Vec<LoopId>)],
    p: Point3,
) -> Result<bool> {
    for (g, holes) in faces {
        let g = *g;
        let Some(surface) = crate::topology::face::p2::surface(target, g)?.cloned() else {
            continue;
        };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let Some(uv) = dropped(k, &surface, &domain, p, None)? else {
            continue;
        };
        if surface.evaluate_point(k, uv)?.distance(p) > target.face(g)?.tolerance {
            continue;
        }
        if face_holds_except(k, target, g, uv, holes)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// One face of a bead's pair, read at a station of its edge ([`bead_pair`]).
#[derive(Debug, Clone, Copy)]
pub struct PairSide {
    /// The face.
    pub face: FaceId,
    /// Its edge use the bead's side is read on: on the void's side, its face's normal toward
    /// the other face of the pair.
    pub eu: EdgeuseId,
    /// The unit direction from the edge into the face, square to the edge use's tangent.
    pub into: Vec3,
    /// The face use's normal there, as the surface gives it.
    pub normal: Vec3,
    /// The point's parameters on the face's surface.
    pub uv: Point2,
}

/// Edge use `eu` of `target` at its edge's curve parameter `t` (clamped to the edge's
/// interval), the part only read: `(into, normal, uv)`, the unit direction from the edge into
/// the face (the face use's normal crossed with the edge use's tangent), that normal, and the
/// point's parameters on the face's surface: from the edge use's uv trim where it has one whose
/// point lies over the edge's (within twice the edge's tolerance, measured square to the
/// surface's normal), else the edge's point dropped onto the surface. These are the readings
/// of [`crate::topology::edgeuse::p3::evaluate_binormal`] in 3D, which builds the face's trimmed
/// surface cache where the edge use has no uv trim, and so attaches uv trims to the face's edge
/// uses that had none: the part's file would change.
///
/// shortcut: no step-off where the tangent or the normal vanishes (refused); upgrade if a
/// joint's middle or a check station can land on a degenerate point of its curve or surface
///
/// # Errors
///
/// Native invalid input for an edge use with no edge or face, an edge with no curve, a face
/// with no surface, a point that does not drop onto the surface, and a zero tangent or
/// normal there; those of the evaluations.
pub fn read_edge_use(
    k: &Kernel,
    target: &Brep,
    eu: EdgeuseId,
    t: f64,
) -> Result<(Vec3, Vec3, Point2)> {
    let edge_id = eu1::edge(target, eu)?
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge use with no edge"))?;
    let face = eu1::face(target, eu)?
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge use with no face"))?;
    let record = target.edge(edge_id)?;
    let curve = record
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge with no curve"))?;
    let t = record.interval.clamp_value(t);
    let tol = 2.0 * record.tolerance;
    let at = curve.evaluate(k, t, 1, true, true)?;
    let (Some(&point), Some(&d)) = (at.first(), at.get(1)) else {
        return Err(SolidError::invalid_input(
            OP,
            "the edge's curve gave no point or no tangent",
        ));
    };
    let tangent = if eu1::orientation(target, eu)? == OrientType::Opposite {
        -d
    } else {
        d
    };
    let face_record = target.face(face)?;
    let surface = face_record
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face with no surface"))?;
    let normal_at = |uv: Point2| surface.evaluate_normal(k, uv, Side::Left, Side::Left);
    let trimmed = match eu1::uv_trim_curve(target, eu)?.0 {
        Some(trim) => {
            let p = trim.evaluate_point(k, trim.natural_interval().clamp_value(t))?;
            Some(face_record.uv_domain.clamp_point(Point2::new(p.x, p.y)))
        }
        None => None,
    };
    // the trim's point, where it lies over the edge's: the gap square to the surface's normal
    let over = |uv: Point2| -> Result<bool> {
        if tol <= 0.0 {
            return Ok(true);
        }
        let on = surface
            .evaluate(k, uv, 0, 0, EvaluateFlags::default())?
            .first()
            .and_then(|r| r.first())
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "the face's surface gave no point"))?;
        let n = normal_at(uv)?.unitize()?;
        let gap = point - on;
        Ok((gap - n * gap.dot(n)).length() < tol)
    };
    let uv = match trimmed {
        Some(uv) if over(uv)? => uv,
        _ => {
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            dropped(k, surface, &domain, point, trimmed)?.ok_or_else(|| {
                SolidError::invalid_input(OP, "the edge's point does not drop onto its face")
            })?
        }
    };
    let mut normal = normal_at(uv)?;
    let use_of_face = eu1::faceuse(target, eu)?
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge use with no face use"))?;
    if target.faceuse(use_of_face)?.orientation == OrientType::Opposite {
        normal = -normal;
    }
    // into the face on the edge use's left, as the evaluation's binormal
    let into = normal.cross(tangent).unitize()?;
    Ok((into, normal, uv))
}

/// The two faces a bead along `edge_id` of `target` lies between, read at its curve parameter
/// `t`, the part only read: `pair` in its order (the first is the one the first leg runs
/// along), or the edge's two faces in the order of its edge uses. Of each face's edge uses on
/// the void's side (the infinite region's shell: one on a solid, both on a sheet) the one
/// whose face normal points toward the other face's direction into it, so the bead lies in the
/// angle under 180 degrees between the two, whichever way a sheet's faces run. On a solid that
/// is its one use there, as before the pair.
///
/// # Errors
///
/// Native invalid input for a pair that is not two different faces of the edge, no pair on an
/// edge with more than two faces, fewer than two faces, faces that meet in an outside or a
/// tangent edge (no use of one points toward the other), and another face of the edge whose
/// direction lies strictly between the two (it stands in the corner); those of
/// [`read_edge_use`].
pub fn bead_pair(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    pair: Option<[FaceId; 2]>,
    t: f64,
) -> Result<[PairSide; 2]> {
    let void = target.infinite_region();
    let mut faces: Vec<(FaceId, Vec<EdgeuseId>)> = Vec::with_capacity(2);
    for eu in edge::edgeuses(target, edge_id, None, None)? {
        let Some(face) = eu1::face(target, eu)? else {
            continue;
        };
        let region = match eu1::shell(target, eu)? {
            Some(shell) => target.shell(shell)?.region,
            None => None,
        };
        if void.is_some() && region != void {
            continue;
        }
        match faces.iter_mut().find(|(f, _)| *f == face) {
            Some((_, uses)) => uses.push(eu),
            None => faces.push((face, vec![eu])),
        }
    }
    let on_edge = |f: FaceId| faces.iter().any(|(g, _)| *g == f);
    let [a, b] = match (pair, faces.as_slice()) {
        (Some([a, b]), _) if a != b && on_edge(a) && on_edge(b) => [a, b],
        (Some(_), _) => {
            return Err(SolidError::invalid_input(
                OP,
                "a bead's two faces are two different faces of its edge",
            ));
        }
        (None, [(a, _), (b, _)]) => [*a, *b],
        (None, [_, _, _, ..]) => {
            return Err(SolidError::invalid_input(
                OP,
                "a bead on an edge between more than two faces names its two faces",
            ));
        }
        (None, _) => return Err(SolidError::invalid_input(OP, "an edge between two faces")),
    };
    // every use of every face read once: a face's uses agree on the direction into it, a
    // sheet's two disagree on the normal
    let mut read: Vec<Vec<PairSide>> = Vec::new();
    for (face, uses) in &faces {
        let mut sides = Vec::new();
        for &eu in uses {
            let (into, normal, uv) = read_edge_use(k, target, eu, t)?;
            sides.push(PairSide {
                face: *face,
                eu,
                into,
                normal,
                uv,
            });
        }
        read.push(sides);
    }
    let of = |f: FaceId| read.iter().find(|r| r.first().is_some_and(|s| s.face == f));
    let (Some(ra), Some(rb)) = (of(a), of(b)) else {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why:
                    "a face of the bead's pair, found among the edge's faces, had no edge use read",
            },
        ));
    };
    // the use whose normal points toward the other face: `n . u` the sine of the other face's
    // rise off this one's plane (both unit), read against the angle zero; none at or below it
    // is an outside corner (negative) or a tangent edge (zero), where the chord would run
    // through the part or through the edge
    let facing = |sides: &[PairSide], other: &[PairSide]| -> Result<Option<PairSide>> {
        let Some(towards) = other.first().map(|s| s.into) else {
            return Ok(None);
        };
        for s in sides {
            if s.normal.unitize()?.dot(towards) > EFF_ZERO_RAD {
                return Ok(Some(*s));
            }
        }
        Ok(None)
    };
    let (Some(first), Some(second)) = (facing(ra, rb)?, facing(rb, ra)?) else {
        return Err(SolidError::invalid_input(
            OP,
            "a weld bead lies in an inside corner (a concave edge) only, not on an outside or a tangent edge",
        ));
    };
    // no other face of the edge in the corner: its direction strictly between the pair's,
    // on the same turn from each (each sine read against the angle zero)
    let turn = first.into.cross(second.into);
    for sides in &read {
        let Some(other) = sides.first().filter(|s| s.face != a && s.face != b) else {
            continue;
        };
        let margin = EFF_ZERO_RAD * turn.length();
        if first.into.cross(other.into).dot(turn) > margin
            && other.into.cross(second.into).dot(turn) > margin
        {
            return Err(SolidError::invalid_input(
                OP,
                "another face of the edge stands in the corner between the bead's two faces",
            ));
        }
    }
    Ok([first, second])
}

/// How a bead's span ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BeadEnd {
    /// Cut off square to the edge: the bead's section is the end face.
    #[default]
    Square,
    /// A 45-degree ramp down to the end's point on the edge, as long as the bead is high.
    Taper,
    /// Rounded: the bead shrinks to the end's point on the edge within one bead reach, its
    /// outline on each plate ending in a round.
    Round,
}
