//! Not upstream (solidcraft#18252): a recess through a moved face's rim that the move covers,
//! closed into a pocket.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`OffsetExecutive::find_covered_recesses`] | none |
//! | [`OffsetExecutive::in_covered_recess`] | none |
//! | [`OffsetExecutive::rebuild_covered_recesses`] | none |
//!
//! **The event.** A moved face F, a kept plane G (the top) beside it, and a recess cut down
//! through their edge: a wall W on a whole cylinder whose axis is square to G, and a kept
//! plane P (the floor) parallel to G. W meets F, G and P (and itself, along its own seam
//! where it has one), and P meets W, and F where the recess reaches F's side down to the
//! floor, and nothing else (a notch through the rim of a block's, a cylinder's or a
//! frustum's side; on the frustum the side meets the wall above the floor alone, the two
//! curves meeting on the wall's seam). Moved onto its new surface F', F
//! leans out past the recess: the band of W's cylinder between P and G, and with it the
//! floor's disc inside the cylinder, lie wholly on the material side of F'. Then F' and the
//! recess share no point: F's edges with W and P, and their ends, have no image, and the
//! recess closes. W's offset is the whole band, its edges with G and P whole circles; P's
//! is the whole disc; G's offset keeps the circle as an inner loop, and F's edges with G
//! either side of the recess continue into one another along F' ∩ G'. This is the "loops
//! touch or cross" event of a move (`docs/offset-and-shell.md` §5.1): G's boundary along F
//! and its boundary along W crossed at the recess's corners in the input, and are apart in
//! the result.
//!
//! **How it is decided.** From the topology and the move alone, before any reach is taken:
//! the faces as above (of W's two planes, P is the one whose outward normal points along the
//! axis towards the other, into the recess; G's points away from it), and the band's box (W's cylinder from P's height to G's, grown by
//! the body's tolerance) proved on the material side of every moved face's new surface
//! ([`reach::beyond_surface`] across the face's outward normal). The reach then asks no
//! reach of F's edges with the recess or their ends ([`reach::EdgeBounds::cover`]), the
//! lens pass leaves P alone ([`Self::in_covered_recess`]), and F's edges with the recess are
//! mated as any other (their offsets part: not mated, or not cut, and dropped below).
//!
//! **What is built.** Once every edge is mated, before the loop gaps are closed
//! (`rebuild_covered_recesses`):
//! - F's offset rebuilt without its edges with the recess, its two edges with G either
//!   side of the recess one edge along F' ∩ G';
//! - G's offset rebuilt the same way, with W's edge with it a whole circle, an inner loop;
//! - W's offset rebuilt on its whole cylinder: the two circles and the cylinder's seam
//!   (W's own seam, where it has one, runs on as the new one), its UV curves given;
//! - P's offset rebuilt: the whole circle of its edge with W.
//!
//! **A through bore leaving a slanted face.** W may instead end on two outer
//! planes, neither a pocket floor. The end beside F has one wall arc between
//! two F/end rim pieces; the remote end already has a closed wall rim. Prove
//! both complete plane/cylinder sections are inside F', and that the new disc
//! on the opened end fits every other boundary's material half-space. This
//! uses `reach::cylinder_section_height`, including oblique end planes, not
//! the cylinder's bounding box. Each end meets every ruling once, the end
//! sections are strictly ordered, and the disappearing arcs form one chain.
//! Rebuild F and the opened end as above, keep the remote end, and close W
//! round the two exact sections with its own seam. Sections are obtained by
//! parallel projection of a rational circle along the cylinder's axis, so
//! both start on the same ruling even when the end is oblique. At exact
//! contact the existing loop-contact pass joins the touching rim and hole.
//! A failed proof leaves the reach refusal; no topology is guessed.
//!
//! Each offset face is rebuilt on its own surface from its loops' curves, as round an
//! [`super::open_lens`] (a plane's domain grown to hold its new loops), and takes the old
//! face's attributes and places in the maps; the merge joins them.
//!
//! Deviations: none (no upstream counterpart). No recursion. The through-bore
//! chain walk consumes at most 256 arc pieces; other walks visit input topology.

use super::open_lens::{ends, OffsetLoop, Slot};
use super::p1::OffsetExecutive;
use super::p2::OffsetNotifications;
use super::reach;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam, ProjectionType};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use crate::topology::edge;
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{Brep, EdgeId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::covered_recess";

/// A recess the move covers (see the module notes).
#[derive(Debug, Clone)]
pub(crate) struct CoveredRecess {
    /// F: the moved face the recess is cut through.
    pub(super) moved: FaceId,
    /// G: the kept plane at the recess's top.
    pub(super) top: FaceId,
    /// W: the recess's wall, on a whole cylinder.
    pub(super) wall: FaceId,
    /// P: the recess's floor.
    pub(super) floor: FaceId,
    /// F's edges with W and P: no image.
    pub(super) covered: Vec<EdgeId>,
    /// Their ends: no image.
    pub(super) vertices: Vec<VertexId>,
    /// W's arc chain with G, possibly split at the cylinder's seam.
    pub(super) top_arcs: Vec<EdgeId>,
    /// W's edges with P (one arc).
    pub(super) floor_arc: EdgeId,
    /// F's two edges with G that end at the recess.
    pub(super) pieces: [EdgeId; 2],
    /// W's cylinder: a point of its axis, the axis (unit), the direction its circles start
    /// from (unit, square to the axis) and its radius.
    pub(super) cylinder: (Point3, Vec3, Vec3, f64),
    /// The heights of G and P along the axis from its point.
    pub(super) heights: [f64; 2],
    /// A through bore has two outer end faces instead of a pocket floor. Their
    /// planes cut closed ellipses, parametrised from the cylinder's own seam.
    through_ends: Option<[(Point3, Vec3); 2]>,
}

fn missing(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// The edges of face `f`, each with the faces across it (not `f`).
pub(super) fn edges_across(b: &Brep, f: FaceId) -> Result<Vec<(EdgeId, Vec<FaceId>)>> {
    let mut out = Vec::new();
    for e in face4::edges(b, f, None, false, None)? {
        let across: Vec<FaceId> = edge::faces(b, e, None)?
            .into_iter()
            .filter(|&g| g != f)
            .collect();
        out.push((e, across));
    }
    Ok(out)
}

/// The edges of `f` whose only face across is `g`.
pub(super) fn edges_with(all: &[(EdgeId, Vec<FaceId>)], g: FaceId) -> Vec<EdgeId> {
    all.iter()
        .filter(|(_, across)| across.as_slice() == [g])
        .map(|(e, _)| *e)
        .collect()
}

/// The number of loops of face `f`.
pub(super) fn loop_count(b: &Brep, f: FaceId) -> Result<usize> {
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(0);
    };
    Ok(b.faceuse(fu)?.loopuses.len())
}

/// A point of face `f`'s surface at the middle of its parameters and the face's outward
/// normal there; `None` without a use or a normal.
pub(super) fn outward_normal(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(Vec3, Vec3)>> {
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let normal = match surface.evaluate_normal(k, uv, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let same = b.faceuse(fu)?.orientation == OrientType::Same;
    Ok(Some((at, if same { normal } else { normal * -1.0 })))
}

/// The box of the band of a cylinder of radius `r` about the axis through `origin` along
/// the unit `axis`, between the heights `h0` and `h1` on it, grown by `grow`.
pub(super) fn band_box(
    origin: Point3,
    axis: Vec3,
    r: f64,
    [h0, h1]: [f64; 2],
    grow: f64,
) -> Extent3d {
    let ends = [origin + axis * h0, origin + axis * h1];
    let reach = |a: f64| r * (1.0 - a * a).max(0.0).sqrt() + grow;
    let (rx, ry, rz) = (reach(axis.x), reach(axis.y), reach(axis.z));
    let lo = Point3::new(
        ends[0].x.min(ends[1].x) - rx,
        ends[0].y.min(ends[1].y) - ry,
        ends[0].z.min(ends[1].z) - rz,
    );
    let hi = Point3::new(
        ends[0].x.max(ends[1].x) + rx,
        ends[0].y.max(ends[1].y) + ry,
        ends[0].z.max(ends[1].z) + rz,
    );
    Extent3d::from_points(lo, hi)
}

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// The orientation that runs `c` the way `old`'s curve runs in its loop: their tangents
/// compared where `old`'s middle drops onto `c` (a whole circle put in place of an arc of
/// it, whose own middle may lie anywhere on it).
pub(super) fn orient_along(k: &Kernel, c: &Curve, old: &Slot) -> Result<OrientType> {
    let ivl = old.curve.natural_interval();
    let derivs = old.curve.evaluate(k, ivl.evaluate(0.5), 1, true, true)?;
    let (Some(at), Some(along)) = (derivs.first().copied(), derivs.get(1).copied()) else {
        return Err(missing("curve without tangent"));
    };
    let along = if old.orientation == OrientType::Same {
        along
    } else {
        along * -1.0
    };
    let civl = c.natural_interval();
    let dropped = c.drop_point(
        k,
        &civl,
        Point3::new(at.x, at.y, at.z),
        None,
        f64::MAX,
        None,
        SolverOperation::Minimize,
    )?;
    if !dropped.success {
        return Err(missing(
            "an edge's middle does not drop onto its whole curve",
        ));
    }
    let tangent = c
        .evaluate(k, dropped.parameter, 1, true, true)?
        .get(1)
        .copied()
        .ok_or_else(|| missing("curve without tangent"))?;
    Ok(if tangent.dot(along) >= 0.0 {
        OrientType::Same
    } else {
        OrientType::Opposite
    })
}

/// Ends of one simple open chain, with at most 256 pieces. Each link is
/// consumed once; a branch, a repeated vertex or a separate cycle is declined.
/// A cylinder's section may have extra vertices at its seam or at an earlier
/// split, so requiring a single edge would confuse topology with geometry.
fn open_chain_ends(k: &Kernel, b: &Brep, edges: &[EdgeId]) -> Result<Option<[VertexId; 2]>> {
    const MAX_ARC_PIECES: usize = 256;
    if edges.is_empty() || edges.len() > MAX_ARC_PIECES {
        return Ok(None);
    }
    let mut links = Vec::new();
    let mut degrees: Vec<(VertexId, usize)> = Vec::new();
    for &e in edges {
        let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        if s == t {
            return Ok(None);
        }
        links.push((s, t));
        for v in [s, t] {
            if let Some((_, degree)) = degrees.iter_mut().find(|(had, _)| *had == v) {
                *degree += 1;
            } else {
                degrees.push((v, 1));
            }
        }
    }
    let ends: Vec<VertexId> = degrees
        .iter()
        .filter(|(_, degree)| *degree == 1)
        .map(|(v, _)| *v)
        .collect();
    let [start, end] = ends.as_slice() else {
        return Ok(None);
    };
    if degrees.iter().any(|(_, degree)| *degree > 2) {
        return Ok(None);
    }
    let mut at = *start;
    for _ in 0..edges.len() {
        k.check_cancelled(OP)?;
        let Some(&(s, t)) = links.iter().find(|&&(s, t)| s == at || t == at) else {
            return Ok(None);
        };
        links.retain(|&link| link != (s, t));
        at = if s == at { t } else { s };
    }
    Ok((at == *end && links.is_empty()).then_some([*start, *end]))
}

/// The surface of offset face `face` of `b` and its domain grown to hold every curve of
/// `loops`, where the surface is a plane; `None` otherwise (the face's own domain is kept).
/// A face rebuilt round a covered recess reaches past the domain the offset left it with:
/// the floor's whole disc, the top's edge across the recess, the moved sides' new edges.
/// Each curve's certified box is projected onto the plane: the curve lies in the box, so
/// its parameters lie in the box's corners' hull.
///
/// # Errors
///
/// [`SolidError::Unsupported`] for a curve with no certified box; those of the boxes.
fn grown_on_plane(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    loops: &[Vec<Slot>],
) -> Result<Option<(Surface, Extent2d)>> {
    let f = b.face(face)?;
    let Some(surface) = f.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    let mut domain = f.uv_domain;
    for slot in loops.iter().flatten() {
        let ivl = slot.curve.natural_interval();
        let Some(bx) = slot.curve.certified_bounding_box(k, &ivl)? else {
            return Err(unsupported(
                "an edge round a covered recess has no certain box on the plane it lies in",
            ));
        };
        let (lo, hi) = (bx.min(), bx.max());
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    domain.add_point(plane.project_point_to_uv_domain(Point3::new(x, y, z)));
                }
            }
        }
    }
    Ok(Some((surface.copy(k)?, domain)))
}

/// The two ends of UV curve `c` as `o` orients it.
pub(super) fn ends_2d(k: &Kernel, c: &Curve, o: OrientType) -> Result<(Point2, Point2)> {
    let (a, b) = ends(k, c, o)?;
    Ok((Point2::new(a.x, a.y), Point2::new(b.x, b.y)))
}

/// The UV curve of closed `circle` on `surface` over `domain`, one whole period of a
/// periodic surface: the circle starts and ends on the surface's seam, run as `o` has it.
///
/// # Errors
///
/// [`SolidError::Unsupported`] where it does not drop as one branch from one end of the
/// period to the other; those of the drop.
pub(super) fn whole_period(
    k: &mut Kernel,
    surface: &Surface,
    domain: &Extent2d,
    circle: &Curve,
    o: OrientType,
    tol: f64,
) -> Result<Curve> {
    let ivl = circle.natural_interval();
    let dropped =
        surface.drop_curve::<NoObject>(k, domain, circle, &ivl, tol, false, None, true)?;
    let [uv] = <[Curve; 1]>::try_from(dropped.uv_curves).map_err(|_| {
        unsupported("a recess's wall circle does not drop onto the wall in one piece")
    })?;
    let (a, b) = ends_2d(k, &uv, o)?;
    let span_u = (b.x - a.x).abs();
    let span_v = (b.y - a.y).abs();
    let whole = (span_u - (domain.u_max() - domain.u_min())).abs() <= 1e-9 * (1.0 + span_u)
        || (span_v - (domain.v_max() - domain.v_min())).abs() <= 1e-9 * (1.0 + span_v);
    if !whole {
        return Err(unsupported(
            "a recess's wall circle does not span its surface's period",
        ));
    }
    Ok(uv)
}

/// The arc of the circle of radius `r` in `frame` from `start` round to `end`, about the frame's
/// axis: the whole circle where the two are one point.
///
/// # Errors
///
/// Those of the circle.
pub(super) fn arc_through(
    frame: &Axis2Placement,
    r: f64,
    start: Point3,
    end: Point3,
    tol: f64,
) -> Result<Curve> {
    let o = frame.origin();
    let (x, y) = (frame.x_axis(), frame.y_axis());
    let angle = |p: Point3| -> f64 {
        let d = p - o;
        crate::math::det::atan2(d.dot(y), d.dot(x)).to_degrees()
    };
    let (mut s, mut e) = (angle(start), angle(end));
    if start.distance(end) <= tol {
        e = s + 360.0;
    }
    while e <= s {
        e += 360.0;
    }
    // a segment's angles go no further than 360: a whole circle from just past the frame's x does
    if e > 360.0 {
        s -= 360.0;
        e -= 360.0;
    }
    Ok(Curve::from(BSplineCurve::create_circle_segment(
        3,
        frame,
        r,
        s,
        e,
        NurbCircleParam::Quadratic,
    )?))
}

/// `slots` (an offset loop without the recess's edges) with `pieces`' two slots, together
/// in it, made one: `along` where given (the curve made for the other face's loop),
/// otherwise the curve the pieces lie on from the first's start to the second's end, a
/// straight segment or an arc of their circle (the whole circle when nothing else is left
/// of the loop). Returns the loop's slots and the curve made, `None` where the loop holds
/// neither piece.
///
/// # Errors
///
/// [`SolidError::Unsupported`] where the loop holds one piece, or both apart, or they are
/// neither straight nor round.
fn join_pieces(
    k: &Kernel,
    slots: OffsetLoop,
    pieces: [EdgeId; 2],
    along: Option<&Curve>,
    tol: f64,
) -> Result<(Vec<Slot>, Option<Curve>)> {
    let at: Vec<usize> = slots
        .iter()
        .enumerate()
        .filter(|(_, (_, e))| e.is_some_and(|e| pieces.contains(&e)))
        .map(|(i, _)| i)
        .collect();
    let n = slots.len();
    let (first, second) = match at.as_slice() {
        [] => return Ok((slots.into_iter().map(|(s, _)| s).collect(), None)),
        [i, j] if (i + 1) % n.max(1) == *j => (*i, *j),
        [i, j] if (j + 1) % n.max(1) == *i => (*j, *i),
        _ => {
            return Err(unsupported(
                "a covered recess's pieces along the top are not together in the offset loop",
            ))
        }
    };
    let mut slots: Vec<Option<Slot>> = slots.into_iter().map(|(s, _)| Some(s)).collect();
    let a = slots
        .get_mut(first)
        .and_then(Option::take)
        .ok_or_else(|| missing("no piece"))?;
    let b = slots
        .get_mut(second)
        .and_then(Option::take)
        .ok_or_else(|| missing("no piece"))?;
    let (start, _) = ends(k, &a.curve, a.orientation)?;
    let (_, end) = ends(k, &b.curve, b.orientation)?;
    let curve = match along {
        Some(c) => c.copy(k)?,
        None => {
            if a.curve.is_line(k, 10, tol)?.is_some() {
                Curve::from(BSplineCurve::create_line_segment(3, start, end)?)
            } else if let Some((frame, r, _, _)) = a.curve.is_arc(k, 10, tol)? {
                arc_through(&frame, r, start, end, tol)?
            } else {
                return Err(unsupported(
                    "a covered recess's pieces along the top are neither straight nor round",
                ));
            }
        }
    };
    // run from the first piece's start to the second's end, or along the pieces where the
    // curve is closed or an arc the other way round
    let orientation = if along.is_none() && a.curve.is_line(k, 10, tol)?.is_some() {
        OrientType::Same
    } else {
        orient_along(k, &curve, &a)?
    };
    let mut sources = a.sources;
    sources.extend(b.sources);
    let made = curve.copy(k)?;
    let one = Slot {
        curve,
        uv: None,
        orientation,
        sources,
        chain: false,
        near: None,
        whole: None,
        vertices: None,
    };
    // the one slot where the first piece was
    let mut one = Some(one);
    let mut out = Vec::new();
    for (i, slot) in slots.into_iter().enumerate() {
        if i == first {
            out.extend(one.take());
        }
        out.extend(slot);
    }
    Ok((out, Some(made)))
}

impl OffsetExecutive {
    /// Not upstream (solidcraft#18252): in a local operation, finds the recesses the move
    /// covers (see the module notes) and notes their edges and vertices with the moved
    /// faces as covered for the reach. Run once the local surfaces are set, before any face
    /// is offset.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the normals and the proof.
    pub(super) fn find_covered_recesses(&mut self, k: &Kernel, original: &Brep) -> Result<()> {
        self.covered_recesses.clear();
        if self.local_faces.is_empty() || self.moved_faces.is_empty() {
            return Ok(());
        }
        let tol = original.tolerance();
        // every moved face's new surface, and its outward normal on the old face
        let mut moves: Vec<(FaceId, Surface, Vec3, Vec3)> = Vec::new();
        for (f, surface) in self.local_faces.iter().zip(&self.local_surfaces) {
            if !self.moved_faces.contains(f) {
                continue;
            }
            let Some((at, out)) = outward_normal(k, original, *f)? else {
                return Ok(());
            };
            moves.push((*f, surface.copy(k)?, at, out));
        }
        let mut found = Vec::new();
        for &(f, _, _, _) in &moves {
            for (_, across) in edges_across(original, f)? {
                for &w in &across {
                    if found.iter().any(|r: &CoveredRecess| r.wall == w) {
                        continue;
                    }
                    if let Some(recess) = self.covered_recess(k, original, f, w, &moves, tol)? {
                        found.push(recess);
                    }
                }
            }
        }
        for recess in &found {
            self.edge_bounds.cover(
                recess.covered.iter().copied(),
                recess.vertices.iter().copied(),
            );
        }
        self.covered_recesses = found;
        Ok(())
    }

    /// The recess with wall `w` through moved face `f`, where the move covers it (see the
    /// module notes); `None` otherwise.
    fn covered_recess(
        &self,
        k: &Kernel,
        original: &Brep,
        f: FaceId,
        w: FaceId,
        moves: &[(FaceId, Surface, Vec3, Vec3)],
        tol: f64,
    ) -> Result<Option<CoveredRecess>> {
        if self.moved_faces.contains(&w) || self.shell_faces().contains(&w) {
            return Ok(None);
        }
        let Some(surface) = face2::surface(original, w)? else {
            return Ok(None);
        };
        let SurfaceKind::Cone(cylinder) = surface.kind() else {
            return Ok(None);
        };
        if !cylinder.is_cylinder() || loop_count(original, w)? != 1 {
            return Ok(None);
        }
        let frame = cylinder.rev.position;
        let (origin, axis) = (frame.origin(), frame.z_axis());
        let radius = cylinder.radius(0.0);
        if radius.partial_cmp(&tol) != Some(core::cmp::Ordering::Greater) {
            return Ok(None);
        }
        // W's edges: with F, and one each with two kept planes square to the axis, and its
        // own seam (W on both sides), where it has one
        let w_edges = edges_across(original, w)?;
        let mut others: Vec<FaceId> = Vec::new();
        for (_, across) in &w_edges {
            match across.as_slice() {
                [] => {}
                [g] => {
                    if *g != f && !others.contains(g) {
                        others.push(*g);
                    }
                }
                _ => return Ok(None),
            }
        }
        let [a, b] = others.as_slice() else {
            return Ok(None);
        };
        // Two outward-facing ends bound a through bore, rather than a pocket.
        // Select the topology event before taking any reach; failure of its proof
        // leaves the original, typed refusal in place.
        if let (Some(pa), Some(pb)) = (
            super::consumed::plane(original, *a)?,
            super::consumed::plane(original, *b)?,
        ) {
            let (na, nb) = (pa.normal.dot(axis), pb.normal.dot(axis));
            if na * nb < 0.0 {
                let ha = (pa.origin - origin).dot(pa.normal) / na;
                let hb = (pb.origin - origin).dot(pb.normal) / nb;
                if na * (hb - ha) < 0.0 && nb * (ha - hb) < 0.0 {
                    return self.covered_through_bore(k, original, [f, w, *a, *b], moves);
                }
            }
        }
        // each plane's height on the axis and its outward normal's component along it
        let height = |g: FaceId| -> Result<Option<(f64, f64)>> {
            if self.moved_faces.contains(&g) {
                return Ok(None);
            }
            let Some(p) = super::consumed::plane(original, g)? else {
                return Ok(None);
            };
            let along = p.normal.unitize()?.dot(axis);
            if (along.abs() - 1.0).abs() > 1e-9 {
                return Ok(None);
            }
            Ok(Some(((p.origin - origin).dot(axis), along)))
        };
        let (Some((ha, na)), Some((hb, nb))) = (height(*a)?, height(*b)?) else {
            return Ok(None);
        };
        if (ha - hb).abs() <= tol {
            return Ok(None);
        }
        // the floor faces out into the recess, towards the top; the top faces away from it
        let (top, floor, heights) = match (na * (hb - ha) > 0.0, nb * (ha - hb) > 0.0) {
            (false, true) => (*a, *b, [ha, hb]),
            (true, false) => (*b, *a, [hb, ha]),
            _ => return Ok(None),
        };
        // the floor meets only W and F, in one loop
        if loop_count(original, floor)? != 1
            || !edges_across(original, floor)?
                .iter()
                .all(|(_, across)| across.as_slice() == [w] || across.as_slice() == [f])
        {
            return Ok(None);
        }
        let (top_arcs, floor_arcs) = (edges_with(&w_edges, top), edges_with(&w_edges, floor));
        let ([top_arc], [floor_arc]) = (top_arcs.as_slice(), floor_arcs.as_slice()) else {
            return Ok(None);
        };
        let mut covered = edges_with(&w_edges, f);
        covered.extend(edges_with(&edges_across(original, floor)?, f));
        if covered.is_empty() {
            return Ok(None);
        }
        let mut vertices: Vec<VertexId> = Vec::new();
        for &e in &covered {
            let (s, t) = edge::start_end_vertices(original, e)?;
            for v in [s, t].into_iter().flatten() {
                if !vertices.contains(&v) {
                    vertices.push(v);
                }
            }
        }
        // F's two edges with G that end at the recess's corners on G
        let on_top = edges_with(&edges_across(original, top)?, f);
        let mut pieces = Vec::new();
        for e in on_top {
            let (s, t) = edge::start_end_vertices(original, e)?;
            if [s, t].into_iter().flatten().any(|v| vertices.contains(&v)) {
                pieces.push(e);
            }
        }
        let [p0, p1] = pieces.as_slice() else {
            return Ok(None);
        };
        // the band, and with it the floor's disc, on every moved face's material side
        let band = band_box(origin, axis, radius, heights, tol);
        for (_, surface, at, out) in moves {
            if !reach::beyond_surface(k, surface, *at, *out * -1.0, &band, tol)? {
                return Ok(None);
            }
        }
        Ok(Some(CoveredRecess {
            moved: f,
            top,
            wall: w,
            floor,
            covered,
            vertices,
            top_arcs: vec![*top_arc],
            floor_arc: *floor_arc,
            pieces: [*p0, *p1],
            cylinder: (origin, axis, frame.x_axis().unitize()?, radius),
            heights,
            through_ends: None,
        }))
    }

    /// A finite cylindrical neighbour left completely behind by a moved plane.
    /// Each ruling meets each end once; the two end sections lie strictly inside
    /// the opposite end's half-space, so they bound one annulus, never crossed ends.
    /// The opened end has one boundary, one wall arc and two rim pieces. Every
    /// other boundary of that end is a plane whose material half-space contains
    /// the whole section disc. Thus completing the arc introduces neither another
    /// hole nor a crossing of the outer rim. The remote end already has a closed
    /// rim and is kept. The general solid gate still checks the rebuilt body.
    /// Work is bounded by the input's edges and vertices, with two section proofs
    /// per boundary face; there is no search or subdivision loop here.
    fn covered_through_bore(
        &self,
        k: &Kernel,
        b: &Brep,
        [f, w, a, z]: [FaceId; 4],
        moves: &[(FaceId, Surface, Vec3, Vec3)],
    ) -> Result<Option<CoveredRecess>> {
        let tol = b.tolerance();
        // The existing pocket event also accepts other moved surfaces. This event
        // proves the entire finite band against one moved plane only.
        let [(moved, new, _, out)] = moves else {
            return Ok(None);
        };
        if *moved != f
            || !matches!(new.kind(), SurfaceKind::Plane(_))
            || new.procedural_definition().is_some()
            || !face2::surface(b, f)?.is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)))
        {
            return Ok(None);
        }
        let surface = |g| face2::surface(b, g)?.ok_or_else(|| missing("face without surface"));
        let wall = surface(w)?;
        let SurfaceKind::Cone(c) = wall.kind() else {
            return Ok(None);
        };
        // The projection used below must represent the definition, not a fitted net.
        let frame = c.rev.position;
        let origin = frame.origin();
        // A turned part's axis is unit only to rounding, so it is made unit, not asked to be.
        let Ok(axis) = frame.z_axis().unitize() else {
            return Ok(None);
        };
        if wall.procedural_definition().is_some()
            || !c.is_cylinder()
            || c.rev.anal_uv_domain.max().x - c.rev.anal_uv_domain.min().x != 360.0
        {
            return Ok(None);
        }
        let Some((at, normal)) = outward_normal(k, b, w)? else {
            return Ok(None);
        };
        let radial = at - origin - axis * (at - origin).dot(axis);
        if normal.dot(radial).partial_cmp(&0.0) != Some(core::cmp::Ordering::Less) {
            return Ok(None); // a peg is not a hole
        }
        let ea = edges_across(b, a)?;
        let ez = edges_across(b, z)?;
        let (top, floor) = match (edges_with(&ea, f).len(), edges_with(&ez, f).len()) {
            (2, 0) => (a, z),
            (0, 2) => (z, a),
            _ => return Ok(None),
        };
        if self.moved_faces.contains(&top)
            || self.moved_faces.contains(&floor)
            || self.shell_faces().contains(&top)
            || self.shell_faces().contains(&floor)
            || loop_count(b, top)? != 1
        {
            return Ok(None);
        }
        let Some(top_plane) = super::consumed::plane(b, top)? else {
            return Ok(None);
        };
        let Some(floor_plane) = super::consumed::plane(b, floor)? else {
            return Ok(None);
        };
        let planes = [top_plane, floor_plane];
        let ends = [surface(top)?, surface(floor)?];
        if ends.iter().any(|s| s.procedural_definition().is_some()) {
            return Ok(None);
        }
        let [top_end, floor_end] = ends;
        for (plane, opposite) in [(top_plane, floor_end), (floor_plane, top_end)] {
            let Some(height) = reach::cylinder_section_height(
                k,
                (plane.origin, -plane.normal),
                opposite,
                wall,
                tol,
            )?
            else {
                return Ok(None);
            };
            if height.lo.partial_cmp(&tol) != Some(core::cmp::Ordering::Greater) {
                return Ok(None);
            }
        }
        let SurfaceKind::Plane(new_plane) = new.kind() else {
            return Ok(None);
        };
        // An affine height attains its extrema at an end of each ruling. Proving
        // both full end sections inside F' proves every point of the band inside.
        // At a tangency use exactly the contact predicate used by crossing_loops:
        // rounding of copies only, never an enlarged modelling tolerance.
        let new_normal = new_plane.evaluate_normal().unitize()?;
        let inward = if new_normal.dot(*out) > 0.0 {
            -new_normal
        } else {
            new_normal
        };
        let size = planes.iter().fold(c.radius(0.0), |size, p| {
            size.max(p.origin.x.abs())
                .max(p.origin.y.abs())
                .max(p.origin.z.abs())
        });
        for end in &ends {
            let Some(height) = reach::cylinder_section_height(
                k,
                (new_plane.position().origin(), inward),
                end,
                wall,
                tol,
            )?
            else {
                return Ok(None);
            };
            if !(height.lo > tol
                || (height.lo >= -crate::geom::tol::contact_tol_3d(k)
                    && crate::geom::tol::within_contact_tol(-height.lo, 0.0, size)))
            {
                return Ok(None);
            }
        }
        let w_edges = edges_across(b, w)?;
        let (top_arcs, floor_arcs) = (edges_with(&w_edges, top), edges_with(&w_edges, floor));
        let [floor_arc] = floor_arcs.as_slice() else {
            return Ok(None);
        };
        let Some(rim_ends) = open_chain_ends(k, b, &top_arcs)? else {
            return Ok(None);
        };
        let (Some(remote_start), Some(remote_end)) = edge::start_end_vertices(b, *floor_arc)?
        else {
            return Ok(None);
        };
        if remote_start != remote_end {
            return Ok(None);
        }
        // All of the restored disc must fit inside the other boundaries of the
        // opened end. One loop and these supporting half-spaces prove containment;
        // a nonplanar boundary or another loop keeps the refusal.
        for (_, across) in edges_across(b, top)? {
            let [g] = across.as_slice() else {
                return Ok(None);
            };
            if *g == f || *g == w {
                continue;
            }
            let Some(p) = super::consumed::plane(b, *g)? else {
                return Ok(None);
            };
            if self.moved_faces.contains(g) {
                return Ok(None);
            }
            let Some(height) =
                reach::cylinder_section_height(k, (p.origin, -p.normal), top_end, wall, tol)?
            else {
                return Ok(None);
            };
            if height.lo.partial_cmp(&tol) != Some(core::cmp::Ordering::Greater) {
                return Ok(None);
            }
        }
        let covered = edges_with(&w_edges, f);
        let Some(arc_ends) = open_chain_ends(k, b, &covered)? else {
            return Ok(None);
        };
        let [rim_start, rim_end] = rim_ends;
        if !(arc_ends == rim_ends || arc_ends == [rim_end, rim_start]) {
            return Ok(None);
        }
        let mut vertices = Vec::new();
        for &e in &covered {
            let (s, t) = edge::start_end_vertices(b, e)?;
            for v in [s, t].into_iter().flatten() {
                if !vertices.contains(&v) {
                    vertices.push(v);
                }
            }
        }
        let pieces = edges_with(&edges_across(b, top)?, f);
        let [p0, p1] = pieces.as_slice() else {
            return Ok(None);
        };
        // Only the two corners on the opened end may disappear. Interior vertices
        // where the wall's seam splits F's arc are allowed, no additional face is.
        for &v in &vertices {
            if crate::topology::vertex::faces(b, v)?
                .iter()
                .any(|g| ![f, w, top].contains(g))
            {
                return Ok(None);
            }
        }
        for &e in &pieces {
            let (s, t) = edge::start_end_vertices(b, e)?;
            if [s, t]
                .into_iter()
                .flatten()
                .filter(|v| vertices.contains(v))
                .count()
                != 1
            {
                return Ok(None);
            }
        }
        Ok(Some(CoveredRecess {
            moved: f,
            top,
            wall: w,
            floor,
            covered,
            vertices,
            top_arcs,
            floor_arc: *floor_arc,
            pieces: [*p0, *p1],
            cylinder: (origin, axis, frame.x_axis().unitize()?, c.radius(0.0)),
            heights: planes.map(|p| (p.origin - origin).dot(p.normal) / axis.dot(p.normal)),
            through_ends: Some(planes.map(|p| (p.origin, p.normal))),
        }))
    }

    /// Not upstream (solidcraft#18252): rebuilds the offsets of every recess the move covers
    /// (see the module notes). Run once every edge is mated, before the loop gaps are closed.
    ///
    /// # Errors
    ///
    /// Those of the face builds, the drops and the deletions; [`SolidError::Unsupported`]
    /// where an offset loop is not as the event has it (F's or G's pieces not together once
    /// the recess's edges are gone, a piece neither straight nor round, a wall circle that
    /// does not drop onto the wall's surface as one whole period).
    pub(super) fn rebuild_covered_recesses(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let recesses = self.covered_recesses.clone();
        for recess in recesses {
            self.rebuild_covered_recess(kernel, original, &recess, notifications)?;
        }
        Ok(())
    }

    fn rebuild_covered_recess(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        r: &CoveredRecess,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let tol = original.tolerance();
        let (origin, axis, x_axis, radius) = r.cylinder;
        let circle_at = |h: f64| -> Result<Curve> {
            let frame = Axis2Placement::new(origin + axis * h, x_axis, axis.cross(x_axis));
            Ok(Curve::from(BSplineCurve::create_circle_segment(
                3,
                &frame,
                radius,
                0.0,
                360.0,
                NurbCircleParam::Quadratic,
            )?))
        };
        let [top_h, floor_h] = r.heights;
        let (top_circle, floor_circle) = if let Some(planes) = r.through_ends {
            let frame = Axis2Placement::new(origin, x_axis, axis.cross(x_axis));
            let circle = BSplineCurve::create_circle_segment(
                3,
                &frame,
                radius,
                0.0,
                360.0,
                NurbCircleParam::Quadratic,
            )?;
            let section = |(point, normal)| -> Result<Curve> {
                Ok(Curve::from(circle.create_plane_projection(
                    ProjectionType::Parallel,
                    point,
                    normal,
                    axis,
                )?))
            };
            (section(planes[0])?, section(planes[1])?)
        } else {
            (circle_at(top_h)?, circle_at(floor_h)?)
        };

        // F's offset: without the recess's edges, its pieces along G one edge
        let f_face = self.offset_face_of(original, r.moved)?;
        let mut joined: Option<Curve> = None;
        let mut f_loops = Vec::new();
        for slots in self.offset_loops(kernel, original, f_face)? {
            let kept: OffsetLoop = slots
                .into_iter()
                .filter(|(_, e)| !e.is_some_and(|e| r.covered.contains(&e)))
                .collect();
            let (slots, curve) = join_pieces(kernel, kept, r.pieces, None, tol)?;
            if let Some(curve) = curve {
                joined = Some(curve);
            }
            f_loops.push(slots);
        }
        let Some(joined) = joined else {
            return Err(unsupported(
                "the moved face's offset has no edges along the top",
            ));
        };
        let on = grown_on_plane(kernel, self.offset_b()?, f_face, &f_loops)?;
        self.replace_offset_face_on(kernel, f_face, on, f_loops, notifications)?;

        // G's offset: the pieces on the same curve, W's circle an inner loop
        let g_face = self.offset_face_of(original, r.top)?;
        let mut g_loops = Vec::new();
        let mut hole: Option<Slot> = None;
        for slots in self.offset_loops(kernel, original, g_face)? {
            let mut kept: OffsetLoop = Vec::new();
            for (slot, e) in slots {
                if e.is_some_and(|e| r.top_arcs.contains(&e)) {
                    if let Some(hole) = &mut hole {
                        hole.sources.extend(slot.sources);
                        continue;
                    }
                    let orientation = orient_along(kernel, &top_circle, &slot)?;
                    hole = Some(Slot {
                        curve: top_circle.copy(kernel)?,
                        uv: None,
                        orientation,
                        sources: slot.sources,
                        chain: false,
                        near: None,
                        whole: None,
                        vertices: None,
                    });
                } else {
                    kept.push((slot, e));
                }
            }
            let (slots, _) = join_pieces(kernel, kept, r.pieces, Some(&joined), tol)?;
            g_loops.push(slots);
        }
        let Some(hole) = hole else {
            return Err(unsupported(
                "the top's offset has no edge along the recess's wall",
            ));
        };
        g_loops.push(vec![hole]);
        let on = grown_on_plane(kernel, self.offset_b()?, g_face, &g_loops)?;
        self.replace_offset_face_on(kernel, g_face, on, g_loops, notifications)?;

        // A through bore's remote end already has its full closed rim. It must
        // keep all its other boundaries; only a pocket floor becomes a whole disc.
        if r.through_ends.is_none() {
            // P's offset: the whole disc
            let p_face = self.offset_face_of(original, r.floor)?;
            let mut rim = None;
            for slots in self.offset_loops(kernel, original, p_face)? {
                for (slot, e) in slots {
                    if e == Some(r.floor_arc) {
                        let orientation = orient_along(kernel, &floor_circle, &slot)?;
                        rim = Some(Slot {
                            curve: floor_circle.copy(kernel)?,
                            uv: None,
                            orientation,
                            sources: slot.sources,
                            chain: false,
                            near: None,
                            whole: None,
                            vertices: None,
                        });
                    }
                }
            }
            let Some(rim) = rim else {
                return Err(unsupported(
                    "the floor's offset has no edge along the recess's wall",
                ));
            };
            let p_loops = vec![vec![rim]];
            let on = grown_on_plane(kernel, self.offset_b()?, p_face, &p_loops)?;
            self.replace_offset_face_on(kernel, p_face, on, p_loops, notifications)?;
        }

        // W's offset: the whole band between the circles, closed across its surface's seam
        let w_face = self.offset_face_of(original, r.wall)?;
        let mut top_old: Option<Slot> = None;
        let mut floor_old = None;
        // W's own seam, where it has one, runs on as the new seam: its uses, up and down
        let mut seam_up = Vec::new();
        let mut seam_down = Vec::new();
        for slots in self.offset_loops(kernel, original, w_face)? {
            for (slot, e) in slots {
                if e.is_some_and(|e| r.top_arcs.contains(&e)) {
                    if let Some(old) = &mut top_old {
                        old.sources.extend(slot.sources);
                    } else {
                        top_old = Some(slot);
                    }
                } else if e == Some(r.floor_arc) {
                    floor_old = Some(slot);
                } else if let Some(e) = e {
                    if edge::faces(original, e, None)?.iter().all(|&g| g == r.wall) {
                        let (s, t) = ends(kernel, &slot.curve, slot.orientation)?;
                        if (t - s).dot(axis) * (top_h - floor_h) > 0.0 {
                            seam_up.extend(slot.sources);
                        } else {
                            seam_down.extend(slot.sources);
                        }
                    }
                }
            }
        }
        let (Some(top_old), Some(floor_old)) = (top_old, floor_old) else {
            return Err(unsupported(
                "the wall's offset has no edges along the top and the floor",
            ));
        };
        let (surface, uv_domain) = {
            let b = self
                .offset_brep_mut()
                .ok_or_else(|| missing("no offset B-rep"))?;
            let surface = b
                .face(w_face)?
                .surface
                .as_ref()
                .ok_or_else(|| missing("offset face without surface"))?
                .copy(kernel)?;
            let domain = surface.natural_uv_domain_with_nurb(kernel)?;
            (surface, domain)
        };
        let top_o = orient_along(kernel, &top_circle, &top_old)?;
        let floor_o = orient_along(kernel, &floor_circle, &floor_old)?;
        let top_uv = whole_period(kernel, &surface, &uv_domain, &top_circle, top_o, tol)?;
        let floor_uv = whole_period(kernel, &surface, &uv_domain, &floor_circle, floor_o, tol)?;
        let (top_at, top_end) = (
            top_circle.evaluate_point(kernel, top_circle.natural_interval().min())?,
            ends_2d(kernel, &top_uv, top_o)?,
        );
        let floor_at =
            floor_circle.evaluate_point(kernel, floor_circle.natural_interval().min())?;
        let floor_end = ends_2d(kernel, &floor_uv, floor_o)?;
        let seam = |from: Point3, to: Point3, uv: (Point2, Point2), sources| -> Result<Slot> {
            Ok(Slot {
                curve: Curve::from(BSplineCurve::create_line_segment(3, from, to)?),
                uv: Some(Curve::from(BSplineCurve::create_line_segment(
                    2,
                    Point3::new(uv.0.x, uv.0.y, 0.0),
                    Point3::new(uv.1.x, uv.1.y, 0.0),
                )?)),
                orientation: OrientType::Same,
                sources,
                chain: false,
                near: None,
                whole: None,
                vertices: None,
            })
        };
        // the top circle, down the seam where it ends, the floor circle, up where it ends
        let down = seam(top_at, floor_at, (top_end.1, floor_end.0), seam_down)?;
        let up = seam(floor_at, top_at, (floor_end.1, top_end.0), seam_up)?;
        let band = vec![
            Slot {
                curve: top_circle,
                uv: Some(top_uv),
                orientation: top_o,
                sources: top_old.sources,
                chain: false,
                near: None,
                whole: None,
                vertices: None,
            },
            down,
            Slot {
                curve: floor_circle,
                uv: Some(floor_uv),
                orientation: floor_o,
                sources: floor_old.sources,
                chain: false,
                near: None,
                whole: None,
                vertices: None,
            },
            up,
        ];
        let mut domain = Extent2d::from_points(top_end.0, top_end.1);
        domain.add_point(floor_end.0);
        domain.add_point(floor_end.1);
        // An oblique end's height has extrema away from the seam. Its two
        // endpoints alone do not bound the band's parameters. Enclose every
        // trim curve, including those interior extrema, before installing it.
        if r.through_ends.is_some() {
            for uv in band.iter().filter_map(|s| s.uv.as_ref()) {
                let Some(extent) = uv.certified_bounding_box(kernel, &uv.natural_interval())?
                else {
                    return Err(unsupported("a bore's end section has no certified UV box"));
                };
                let (lo, hi) = (extent.min(), extent.max());
                domain.add_point(Point2::new(lo.x, lo.y));
                domain.add_point(Point2::new(hi.x, hi.y));
            }
        }
        self.replace_offset_face_on(
            kernel,
            w_face,
            Some((surface, domain)),
            vec![band],
            notifications,
        )
        .map(|_| ())
    }

    fn offset_b(&mut self) -> Result<&Brep> {
        self.offset_brep_mut()
            .map(|b| &*b)
            .ok_or_else(|| missing("no offset B-rep"))
    }

    /// Not upstream (solidcraft#18252): whether face `f` of the input is a wall or a floor
    /// of a recess the move covers ([`Self::find_covered_recesses`]).
    pub(super) fn in_covered_recess(&self, f: FaceId) -> bool {
        self.covered_recesses
            .iter()
            .any(|r| r.wall == f || (r.through_ends.is_none() && r.floor == f))
    }
}
