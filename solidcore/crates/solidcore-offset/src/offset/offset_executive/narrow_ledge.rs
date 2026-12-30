//! (not upstream, solidcraft#41714) The wall beside an opening over a ledge narrower than the wall.
//!
//! A ledge runs from an open face to a side that turns down from it. The side's inset lies the
//! wall behind the side, so where the ledge is narrower than the wall it stands past the opening,
//! and the ledge's own inset between the opening and the side's inset is turned round
//! ([`super::crossing_loops`]). That region is no floor of the hollow: everything between it and the
//! ledge's level is nearer to the side than the wall. The hollow ends there at the ledge's own
//! level, where the side does, and the side's inset runs up to it.
//!
//! So the region is moved back by the wall, and each side that turns down is carried on to it.
//! Two such ledges can meet, as where a rib stands on the first one. Each is moved back then, and
//! the line they meet in moves with both, so the pieces of both meet edge to edge.

use super::consumed::{plane, Plane};
use super::crossing_loops::{
    edge_curve, edge_of, present, LoopStretch, EDGE_NO_VERTEX, FACE_NO_SURFACE, NO_NEW_FACE,
};
use super::eliminated_strip::neighbour;
use super::p1::{OffsetExecutive, OffsetOperation};
use super::p2::OffsetNotifications;
use super::reach::extended_by_margin;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::extent2d::Extent2d;
use crate::geom::object::NotifyOperation;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side as Limit;
use crate::surface::surface::Surface;
use crate::topology::brep::p7::{make_face_with_curve_owners, FaceCurvesInput};
use crate::topology::edge::{self, NotificationStores, NotifyState};
use crate::topology::edgeuse::{p1 as eu, p3 as eu3};
use crate::topology::face::p4::{edges, vertices};
use crate::topology::topology;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// What lies beside a stretch of the region's outline on the original.
#[derive(Clone, Copy)]
struct Beside {
    face: FaceId,
    /// The outward normal of its plane.
    normal: Vec3,
    /// Whether the face turns down from the ledge, away from the ledge's outward side.
    down: bool,
    open: bool,
    /// Whether it is a narrow ledge as well: the region's outline moves the wall along `normal`
    /// with it.
    ledge: bool,
}

/// A corner of a new piece, and where it was before the piece was moved.
#[derive(Clone, Copy)]
struct Corner {
    at: Point3,
    was: Point3,
}

/// A piece [`OffsetExecutive::flat_piece`] makes.
struct Piece {
    /// The face whose plane it lies on or beside, and whose attributes it takes.
    like: FaceId,
    corners: Vec<Corner>,
    /// For the side from each corner to the next, the offset edge use it comes from, if any.
    sides: Vec<Option<EdgeuseId>>,
    /// Whether it looks the other way than `like`.
    turned: bool,
}

/// Whether face `side`, on a plane of outward normal `normal`, turns down from face `ledge` at
/// their edge `e`: the body fills less than half the space round it.
fn turns_down(
    kernel: &Kernel,
    original: &mut Brep,
    ledge: FaceId,
    e: EdgeId,
    normal: Vec3,
) -> Result<bool> {
    for own in edge::edgeuses(original, e, None, None)? {
        if eu::face(original, own)? != Some(ledge) {
            continue;
        }
        let middle = edge::interval(original, e)?.evaluate(0.5);
        let options = eu3::BinormalOptions::default();
        // into the ledge from its edge
        let inward = eu3::evaluate_binormal(kernel, original, own, middle, false, &options)?;
        return Ok(normal.dot(inward.binormal) < 0.0);
    }
    Ok(false)
}

/// The move in the plane of the ledge that takes a corner of the outline with the
/// ledges among the faces `a` and `b` it lies between, each `wall` along its normal; `None` where
/// one line can't do both.
fn corner_move(a: Beside, b: Beside, wall: f64) -> Option<Vec3> {
    let [by_a, by_b] = [a, b].map(|side| if side.ledge { wall } else { 0.0 });
    let along = a.normal.dot(b.normal);
    let det = 1.0 - along * along;
    if det > 1.0e-6 {
        let x = (by_a - along * by_b) / det;
        let y = (by_b - along * by_a) / det;
        return Some(a.normal * x + b.normal * y);
    }
    let apart = a.normal * by_a - b.normal * by_b;
    (apart.length() <= 1.0e-9 * wall).then(|| a.normal * by_a)
}

/// Where planar face `f` of `original` is a ledge narrower than `wall` between one of its faces
/// `open` and sides that turn down from it, parallel to that face: those sides, each with its edge
/// on the ledge. Only flat sides are found.
///
/// # Errors
///
/// Those of the topology and of the edges' binormals.
pub(in crate::offset) fn narrow_ledge_sides(
    kernel: &Kernel,
    original: &mut Brep,
    f: FaceId,
    open: &[FaceId],
    wall: f64,
) -> Result<Vec<(FaceId, EdgeId)>> {
    let mut openings = Vec::new();
    let mut sides = Vec::new();
    for e in edges(original, f, None, false, None)? {
        for g in edge::faces(original, e, None)? {
            if g == f {
                continue;
            }
            let Some(side) = plane(original, g)? else {
                continue;
            };
            if open.contains(&g) {
                openings.push(side);
            } else if turns_down(kernel, original, f, e, side.normal)? {
                sides.push((g, e, side));
            }
        }
    }
    let tol = original.tolerance();
    let narrow = |side: &Plane| {
        openings.iter().any(|opening| {
            let width = -side.normal.dot(opening.origin - side.origin);
            side.normal.cross(opening.normal).length() * wall <= tol && width > tol && width < wall
        })
    };
    Ok(sides
        .into_iter()
        .filter(|(.., side)| narrow(side))
        .map(|(g, e, _)| (g, e))
        .collect())
}

impl OffsetExecutive {
    /// What lies beside the ledge across the edge of offset edge use `edgeuse`: `None` unless it is
    /// one face on a plane square on the ledge's.
    fn beside_ledge(
        &self,
        kernel: &Kernel,
        original: &mut Brep,
        b: &Brep,
        ledge: FaceId,
        level: Vec3,
        edgeuse: EdgeuseId,
    ) -> Result<Option<Beside>> {
        let slack = original.tolerance() / self.offset_distance().abs();
        let mut found: Option<Beside> = None;
        for offset_use in [Some(edgeuse), eu::mate(b, edgeuse)?].into_iter().flatten() {
            for source in self.edgeuse_to_edgeuses.firsts(offset_use) {
                let Some((e, face)) = neighbour(original, ledge, source)? else {
                    return Ok(None);
                };
                if found.is_some_and(|known| known.face == face) {
                    continue;
                }
                let Some(side) = plane(original, face)? else {
                    return Ok(None);
                };
                if found.is_some() || side.normal.dot(level).abs() > slack {
                    return Ok(None);
                }
                found = Some(Beside {
                    face,
                    normal: side.normal,
                    down: turns_down(kernel, original, ledge, e, side.normal)?,
                    open: self.shell_faces().contains(&face),
                    ledge: false,
                });
            }
        }
        Ok(found)
    }

    /// Whether the wall beside `side`, a side that turns down from `ledge`, ends where face `rise`
    /// stands up from the ledge: `rise` is a narrow ledge of its own to a side in the same plane, or
    /// it does not reach `side` on the ledge. Otherwise the wall turns a corner there which no straight
    /// piece closes.
    fn rises_in_line(
        &self,
        kernel: &Kernel,
        original: &mut Brep,
        ledge: FaceId,
        side: FaceId,
        rise: Beside,
        open: &[FaceId],
    ) -> Result<bool> {
        let shared = |original: &Brep, a: FaceId, b: FaceId| -> Result<Vec<VertexId>> {
            let of_b = vertices(original, b, None, false, None)?;
            let mut both = vertices(original, a, None, false, None)?;
            both.retain(|v| of_b.contains(v));
            Ok(both)
        };
        if !rise.ledge {
            let on_ledge = shared(original, side, ledge)?;
            return Ok(!shared(original, rise.face, ledge)?
                .iter()
                .any(|v| on_ledge.contains(v)));
        }
        let Some(own) = plane(original, side)? else {
            return Ok(false);
        };
        let (tol, wall) = (original.tolerance(), self.offset_distance().abs());
        for (other, _) in narrow_ledge_sides(kernel, original, rise.face, open, wall)? {
            let level = plane(original, other)?;
            if level.is_some_and(|p| own.normal.dot(p.origin - own.origin).abs() <= tol)
                && (other == side || !shared(original, other, side)?.is_empty())
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Where the region of offset face `f` that the stretches `chain` wind round the other way is
    /// such a piece of a narrow ledge's inset (see the module), makes the hollow's end at the ledge's
    /// own level and carries on to it the insets of the sides that turn down. Returns whether it did.
    ///
    /// Only planes are read: the ledge and all that lies beside the region, square on the ledge, so
    /// that the region has straight sides at both levels.
    ///
    /// # Errors
    ///
    /// Those of the topology, the evaluations and the face construction.
    #[allow(clippy::too_many_arguments)] // the crossing routine's state
    pub(super) fn close_beside_opening(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        b: &mut Brep,
        f: FaceId,
        stretches: &[LoopStretch],
        chain: &[usize],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<bool> {
        if !self.inset() || self.operation() == OffsetOperation::LocalOperation {
            return Ok(false);
        }
        let originals = self.faceuse_to_faces.firsts(f);
        let Some(&faceuse) = originals.first() else {
            return Ok(false);
        };
        let Some(ledge) = original.faceuse(faceuse)?.face else {
            return Ok(false);
        };
        let Some(level) = plane(original, ledge)? else {
            return Ok(false);
        };
        let wall = self.offset_distance().abs();
        let mut outline = Vec::new();
        for stretch in chain.iter().filter_map(|&ss| stretches.get(ss)) {
            let Some(beside) =
                self.beside_ledge(kernel, original, b, ledge, level.normal, stretch.edgeuse)?
            else {
                return Ok(false);
            };
            let curve = edge_curve(b, edge_of(b, stretch.edgeuse)?)?;
            let (lo, hi) = (
                curve.evaluate_point(kernel, stretch.lo)?,
                curve.evaluate_point(kernel, stretch.hi)?,
            );
            let forward = eu::orientation(b, stretch.edgeuse)? == OrientType::Same;
            outline.push((stretch, beside, if forward { lo } else { hi }));
        }
        let open: Vec<FaceId> = outline
            .iter()
            .filter(|(_, beside, _)| beside.open)
            .map(|&(_, beside, _)| beside.face)
            .collect();
        let narrow = narrow_ledge_sides(kernel, original, ledge, &open, wall)?;
        if narrow.is_empty() {
            return Ok(false);
        }
        for (_, beside, _) in &mut outline {
            beside.ledge = !beside.open
                && !narrow_ledge_sides(kernel, original, beside.face, &open, wall)?.is_empty();
        }
        // (a corner of the wall that no straight piece closes is left as it was)
        let ring = outline.iter().zip(outline.iter().cycle().skip(1));
        for ((_, one, _), (_, next, _)) in ring {
            for (side, rise) in [(one, next), (next, one)] {
                if narrow.iter().any(|&(face, _)| face == side.face)
                    && !rise.down
                    && !rise.open
                    && !self.rises_in_line(kernel, original, ledge, side.face, *rise, &open)?
                {
                    return Ok(false);
                }
            }
        }
        // the corners of the region, and where each goes
        let mut corners = Vec::new();
        let mut moved = Vec::new();
        let before = outline.iter().cycle().skip(outline.len().saturating_sub(1));
        for ((_, one, _), &(_, next, corner)) in before.zip(&outline) {
            let Some(aside) = corner_move(*one, next, wall) else {
                return Ok(false);
            };
            corners.push(corner);
            moved.push(Corner {
                at: corner + aside + level.normal * wall,
                was: corner,
            });
        }

        // the insets of the sides, from the region's outline to the moved one
        let mut strips = Vec::new();
        let after = (0..corners.len()).cycle().skip(1);
        for ((i, j), &(stretch, beside, _)) in (0..corners.len()).zip(after).zip(&outline) {
            if beside.open || !beside.down || beside.ledge {
                continue;
            }
            let (Some(&a), Some(&z), Some(&za), Some(&aa)) =
                (corners.get(i), corners.get(j), moved.get(j), moved.get(i))
            else {
                return Ok(false);
            };
            let mut inset = None;
            for across in self.walls_across(original, b, f, stretch.edgeuse)? {
                inset = inset.or(edge::faces(b, across, None)?.into_iter().find(|&g| g != f));
            }
            let Some(inset) = inset else {
                return Ok(false);
            };
            let kept = |p| Corner { at: p, was: p };
            strips.push(Piece {
                like: inset,
                corners: vec![kept(a), kept(z), za, aa],
                sides: vec![Some(stretch.edgeuse), None, Some(stretch.edgeuse), None],
                turned: false,
            });
        }
        for piece in strips {
            let inset = piece.like;
            let (made, _) = self.flat_piece(kernel, b, piece, notifications)?;
            for original_use in self.faceuse_to_faces.firsts(inset) {
                self.faceuse_to_faces.relate_pair(original_use, made)?;
            }
            self.wall_extensions.push((inset, made));
        }
        let sides = outline.iter().map(|(s, ..)| Some(s.edgeuse)).collect();
        let piece = Piece {
            like: f,
            corners: moved,
            sides,
            turned: true,
        };
        let (made, sources) = self.flat_piece(kernel, b, piece, notifications)?;
        // the ledge's edges now have their offsets on the moved piece
        for (new_edge, old) in sources {
            self.relate_new_edge(b, new_edge, old)?;
        }
        for original_use in originals {
            self.faceuse_to_faces.relate_pair(original_use, made)?;
        }
        Ok(true)
    }

    /// A face with the straight outline of `piece`, which takes the attributes of the face, edges
    /// and corners it comes from. Returns it, and those of its edges that come from an offset edge
    /// use, each with that.
    fn flat_piece(
        &self,
        kernel: &mut Kernel,
        b: &mut Brep,
        piece: Piece,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<(FaceId, Vec<(EdgeId, EdgeuseId)>)> {
        let Piece {
            like,
            mut corners,
            mut sides,
            turned,
        } = piece;
        let wall = self.offset_distance().abs();
        let mut surface: Surface = extended_by_margin(
            kernel,
            present(b.face(like)?.surface.as_ref(), FACE_NO_SURFACE)?,
            2.0 * wall,
            &[],
        )?;
        let base = b.face(like)?.uv_domain.min();
        let normal = surface
            .evaluate_normal(kernel, base, Limit::Left, Limit::Left)?
            .unitize()?;
        let first = present(corners.first().copied(), NO_NEW_FACE)?.at;
        let off = normal * normal.dot(first - surface.evaluate_point(kernel, base)?);
        surface.transform(
            kernel,
            &crate::geom::axis2_placement::Axis2Placement::new(
                Point3::new(off.x, off.y, off.z),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ),
            None,
        )?;
        // the outline's area, on the left of its direction round `normal`
        let mut area = Vec3::new(0.0, 0.0, 0.0);
        for (a, z) in corners.iter().zip(corners.iter().skip(1)) {
            area += (a.at - first).cross(z.at - first);
        }
        if (area.dot(normal) < 0.0) != turned {
            corners.reverse();
            // the last side stays between the first and the last corner
            if let Some(last) = sides.pop() {
                sides.reverse();
                sides.push(last);
            }
        }
        let origin = surface.evaluate_point(kernel, base)?;
        let along_u = surface.evaluate_point(kernel, Point2::new(base.x + 1.0, base.y))? - origin;
        let along_v = surface.evaluate_point(kernel, Point2::new(base.x, base.y + 1.0))? - origin;
        let (uu, uv, vv) = (
            along_u.dot(along_u),
            along_u.dot(along_v),
            along_v.dot(along_v),
        );
        let det = uu * vv - uv * uv;
        let place = |p: Point3| {
            let (u, v) = ((p - origin).dot(along_u), (p - origin).dot(along_v));
            Point2::new(
                base.x + (u * vv - v * uv) / det,
                base.y + (v * uu - u * uv) / det,
            )
        };
        let mut uv_domain = Extent2d::from_point(place(first));
        let mut curves_3d = Vec::new();
        let mut uv_curves = Vec::new();
        let ends = corners.iter().cycle().skip(1);
        for (a, z) in corners.iter().map(|c| c.at).zip(ends.map(|c| c.at)) {
            let (from, to) = (place(a), place(z));
            uv_domain.add_point(from);
            curves_3d.push(Some(Curve::from(BSplineCurve::create_line_segment(
                3, a, z,
            )?)));
            uv_curves.push(Curve::from(BSplineCurve::create_line_segment(
                2,
                Point3::new(from.x, from.y, 0.0),
                Point3::new(to.x, to.y, 0.0),
            )?));
        }
        let input = FaceCurvesInput {
            loops: vec![corners.len()],
            orientations: vec![OrientType::Same; corners.len()],
            curves_3d: Some(curves_3d),
            uv_curves: Some(uv_curves),
            loop_points: Vec::new(),
        };
        let region = b.infinite_region();
        let key_of = notifications.result_key_of;
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of,
        };
        let side = if turned {
            OrientType::Opposite
        } else {
            OrientType::Same
        };
        let mut owners = Vec::new();
        let made = NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
            kernel,
            |kernel, env| {
                make_face_with_curve_owners(
                    kernel,
                    b,
                    region,
                    input,
                    surface,
                    &uv_domain,
                    side,
                    None,
                    &|face| key_of(EntityRef::Face(face)),
                    &mut owners,
                    env,
                )
            },
        )?;
        let made = present(made.face, NO_NEW_FACE)?;
        let sources: Vec<(EdgeId, EdgeuseId)> = owners
            .into_iter()
            .zip(sides)
            .filter_map(|(owner, source)| Some((owner?, source?)))
            .collect();
        let copies = piece_copies(b, like, made, &corners, &sources, self.corner_tolerance(b))?;
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of,
        };
        NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |_, env| {
            for (old, new) in copies {
                topology::notify(
                    env.records,
                    env.attributes,
                    env.context.as_deref_mut(),
                    NotifyOperation::Copy,
                    key_of(old),
                    Some(key_of(new)),
                    None,
                    None,
                )?;
            }
            Ok(())
        })?;
        Ok((made, sources))
    }

    /// How near an old corner a new one lies that is the same.
    fn corner_tolerance(&self, b: &Brep) -> f64 {
        self.approximation_tol_3d().max(b.tolerance()) * 10.0
    }
}

/// What each part of the new face `made` is a copy of: the face of `like`, each edge of `sources`
/// of its offset edge, and each of that edge's corners of the old edge's corner it was moved from.
/// Each new corner is named once.
fn piece_copies(
    b: &Brep,
    like: FaceId,
    made: FaceId,
    corners: &[Corner],
    sources: &[(EdgeId, EdgeuseId)],
    tol: f64,
) -> Result<Vec<(EntityRef, EntityRef)>> {
    let ends = |e: EdgeId| -> Result<[VertexId; 2]> {
        Ok([
            present(edge::start_vertex(b, e)?, EDGE_NO_VERTEX)?,
            present(edge::end_vertex(b, e)?, EDGE_NO_VERTEX)?,
        ])
    };
    let mut copies = vec![(EntityRef::Face(like), EntityRef::Face(made))];
    for &(new_edge, old) in sources {
        let old_edge = edge_of(b, old)?;
        copies.push((EntityRef::Edge(old_edge), EntityRef::Edge(new_edge)));
        for new in ends(new_edge)? {
            let at = b.vertex(new)?.point;
            let Some(corner) = corners.iter().find(|c| c.at.distance(at) <= tol) else {
                continue;
            };
            for old in ends(old_edge)? {
                let copy = (EntityRef::Vertex(old), EntityRef::Vertex(new));
                if b.vertex(old)?.point.distance(corner.was) <= tol && !copies.contains(&copy) {
                    copies.push(copy);
                }
            }
        }
    }
    Ok(copies)
}
