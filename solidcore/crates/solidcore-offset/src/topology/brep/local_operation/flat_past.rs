//! (#33705) Flat faces moved along their normal past the faces beside them.
//!
//! The general move keeps every face beside a moved one and so stops where one of them ends:
//! a flat along a bolt cannot pass the thinner shaft, though the shaft would simply be round
//! again. Here the layer between the old plane and the new one is cut by the whole surfaces
//! of the faces beside the moved ones (plane, cylinder, sphere), the cells of it that stand on
//! the moved faces are added to the body (a move outward) or taken from it (inward), and the
//! Boolean closes or opens what the move passes. A move inward needs no surface where the body
//! ends at the old plane: what it takes is the body's own part of the layer behind the faces. The
//! result is refused where a face would have to appear that the body never had, or a face that is
//! not beside the moved ones is covered or reached.

use super::{move_faces, refuse_unsound, InputStanding};
use crate::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
use crate::error::{EntityRef, Result};
use crate::geom::attribute::{ids, Attribute, AttributeValue, Behavior};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::primitive::api_primitives::{create_box, create_cylinder_on, create_sphere};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::face::p1::point_on_face;
use crate::surface::implicit::AnalyticSupport;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2;
use crate::topology::brep::p5;
use crate::topology::edge;
use crate::topology::face::p2 as face_ops;
use crate::topology::face::p4 as face4;
use crate::topology::{Brep, FaceId};

/// What [`offset_flat_past_neighbours`] did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlatPast {
    /// The faces are moved.
    Moved,
    /// Nothing of the moved faces is left at that distance; `largest` is how far they could
    /// move and still be there, where that is known.
    NothingLeft {
        /// The distance at which the last of the faces goes.
        largest: Option<f64>,
    },
    /// The move would need a face the body never had, or cover or reach a face that is not
    /// beside the moved ones.
    RunsOver,
    /// The faces beside the moved ones do not close the layer.
    Open,
}

/// The layer's face on the old plane.
const FOOT: i64 = 0;
/// The layer's face on the new plane: what the moved faces become.
const CAP: i64 = 1;
/// The layer's faces across the move, far outside the body.
const SIDE: i64 = 2;
/// The first of the body's faces, each with its own number from here in the order of
/// [`Moved::faces`].
const BODY: i64 = 3;
/// The most cells of the layer followed at once.
const MAX_CELLS: usize = 64;
/// The most different surfaces beside the moved faces whose cells are followed. Each costs
/// two Booleans with the cell that holds the rest of the layer, which grows with them: on a
/// plate with 12, 30 and 60 holes through the moved face and its 4 sides the cells took 1.8,
/// 4.0 and 6.9 s where its general move took 2.9, 5.8 and 9.6 s (about 0.11 s a surface), and
/// a refusal is asked for at every step of a drag. Past this the first refusal stands.
const MAX_SURFACES: usize = 12;

/// The mark of this move on face `f`, if it has one.
fn mark(b: &Brep, f: FaceId) -> Option<i64> {
    b.entity_attributes(EntityRef::Face(f))
        .into_iter()
        .find_map(|(_, a)| match a.value() {
            AttributeValue::Long(v) if a.attribute_id() == ids::FLAT_PAST => Some(*v),
            _ => None,
        })
}

/// Marks face `f` with `value`.
fn set_mark(b: &mut Brep, f: FaceId, value: i64) -> Result<()> {
    b.add_attribute(
        EntityRef::Face(f),
        Attribute::long(ids::FLAT_PAST, value, Behavior::Copy),
    )?;
    Ok(())
}

/// Takes this move's marks off every face of `b`.
fn clear_marks(b: &mut Brep) -> Result<()> {
    for f in bp1::faces(b, None)? {
        let e = EntityRef::Face(f);
        let marks: Vec<_> = b
            .entity_attributes(e)
            .into_iter()
            .filter(|(_, a)| a.attribute_id() == ids::FLAT_PAST)
            .map(|(h, _)| h)
            .collect();
        for h in marks {
            b.remove_attribute(e, h)?;
        }
    }
    Ok(())
}

/// A point of face `f` at the middle of its parameters and its outward normal there.
fn outward(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let (Some(surface), Some(fu)) = (face_ops::surface(b, f)?, face_ops::outer_faceuse(b, f)?)
    else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let normal = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    let same = b.faceuse(fu)?.orientation == OrientType::Same;
    Ok(Some((at, if same { normal } else { normal * -1.0 })))
}

/// The frame at `origin` whose z axis is the unit vector `z`.
fn frame(origin: Point3, z: Vec3) -> Axis2Placement {
    let mut frame = Axis2Placement::from_plane(z, 0.0);
    frame.set_origin(origin);
    frame
}

/// Moves `b` to `placement`.
fn transform(k: &mut Kernel, b: &mut Brep, placement: &Axis2Placement) -> Result<()> {
    p5::transform(k, b, placement, None, false)
}

/// What a tool solid fills, to tell a cell wholly on one side of it without a Boolean.
#[derive(Clone, Copy)]
enum Bound {
    /// The half space behind the plane through `at` square to `z`.
    Behind { at: Point3, z: Vec3 },
    /// The inside of the cylinder of `radius` about the line through `at` along `axis`.
    Round { at: Point3, axis: Vec3, radius: f64 },
    /// The ball of `radius` about `at`.
    Ball { at: Point3, radius: f64 },
}

impl Bound {
    /// Whether the box `extent` lies wholly inside the tool (`Some(true)`) or wholly outside
    /// it (`Some(false)`), each by more than `tol`; `None` where it may cross its surface.
    fn side_of(&self, extent: &Extent3d, tol: f64) -> Option<bool> {
        let corners = extent.corners();
        let middle = (extent.min() + extent.max()) * 0.5;
        let half = (extent.max() - extent.min()).length() * 0.5;
        // the distance of a point from the tool's centre line or centre
        let off = |p: Point3| match *self {
            Self::Behind { .. } => 0.0,
            Self::Round { at, axis, .. } => {
                let v = p - at;
                (v - axis * v.dot(axis)).length()
            }
            Self::Ball { at, .. } => (p - at).length(),
        };
        match *self {
            Self::Behind { at, z } => {
                if corners.iter().all(|&c| (c - at).dot(z) < -tol) {
                    Some(true)
                } else if corners.iter().all(|&c| (c - at).dot(z) > tol) {
                    Some(false)
                } else {
                    None
                }
            }
            Self::Round { radius, .. } | Self::Ball { radius, .. } => {
                if corners.iter().all(|&c| off(c) < radius - tol) {
                    Some(true)
                } else if off(middle) > radius + half + tol {
                    Some(false)
                } else {
                    None
                }
            }
        }
    }
}

/// The solid on one side of the whole surface `s`, reaching `reach` about `near`, and what it
/// fills: the half space behind a plane, a cylinder's inside along its axis, a ball. `None`
/// for any other surface, and for one that only touches the plane through `near` square to `n`.
fn side_solid(
    k: &mut Kernel,
    s: &AnalyticSupport,
    near: Point3,
    n: Vec3,
    reach: f64,
    tol: f64,
) -> Result<Option<(Brep, Bound)>> {
    match *s {
        AnalyticSupport::Plane { placement, .. } => {
            let m = placement.z_axis();
            if m.dot(n).abs() >= 1.0 - 1e-9 {
                return Ok(None);
            }
            let foot = near - m * (near - placement.origin()).dot(m);
            let at = frame(foot, m);
            let mut tool = create_box(
                k,
                Point3::new(-3.0 * reach, -3.0 * reach, -6.0 * reach),
                6.0 * reach,
                6.0 * reach,
                6.0 * reach,
            )?;
            transform(k, &mut tool, &at)?;
            let z = at.z_axis();
            Ok(Some((tool, Bound::Behind { at: foot, z })))
        }
        AnalyticSupport::Cylinder { placement, radius } => {
            let axis = placement.z_axis();
            let o = placement.origin();
            let off = (o - near).dot(n).abs();
            if axis.dot(n).abs() <= 1e-9 && (off - radius).abs() <= tol {
                return Ok(None);
            }
            let foot = o + axis * (near - o).dot(axis);
            let at = frame(foot - axis * (3.0 * reach), axis);
            let tool = create_cylinder_on(k, &at, radius, 6.0 * reach)?;
            Ok(Some((
                tool,
                Bound::Round {
                    at: foot,
                    axis,
                    radius,
                },
            )))
        }
        AnalyticSupport::Sphere { placement, radius } => {
            let at = placement.origin();
            let off = (at - near).dot(n).abs();
            if (off - radius).abs() <= tol {
                return Ok(None);
            }
            Ok(Some((
                create_sphere(k, at, radius)?,
                Bound::Ball { at, radius },
            )))
        }
        _ => Ok(None),
    }
}

/// The faces of `b` in the pieces they make: each piece the faces joined through edges.
fn pieces(b: &Brep) -> Result<Vec<Vec<FaceId>>> {
    let mut seen: Vec<FaceId> = Vec::new();
    let mut out = Vec::new();
    for f in bp1::faces(b, None)? {
        if seen.contains(&f) {
            continue;
        }
        let mut piece = vec![f];
        let mut next = 0;
        while let Some(&at) = piece.get(next) {
            for e in face4::edges(b, at, None, false, None)? {
                for g in edge::faces(b, e, None)? {
                    if !piece.contains(&g) {
                        piece.push(g);
                    }
                }
            }
            next += 1;
        }
        seen.extend_from_slice(&piece);
        out.push(piece);
    }
    Ok(out)
}

/// The move: its faces, their plane, and what each face of the body is to it.
struct Moved<'a> {
    /// The moved faces.
    picked: &'a [FaceId],
    /// The faces beside them.
    beside: Vec<FaceId>,
    /// The body's faces, in the order of their marks.
    faces: Vec<FaceId>,
    /// The other plane faces that face the way the moved ones do.
    level: Vec<FaceId>,
    /// A point of the old plane.
    origin: Point3,
    /// The moved faces' outward normal.
    n: Vec3,
    /// The way they move: that normal, or against it.
    way: Vec3,
    /// Whether they move outward.
    adds: bool,
    /// The body's tolerance.
    tol: f64,
}

impl Moved<'_> {
    /// The body's face a mark stands for.
    fn face(&self, mark: i64) -> Option<FaceId> {
        usize::try_from(mark - BODY)
            .ok()
            .and_then(|i| self.faces.get(i).copied())
    }

    /// Whether a mark is that of a face that is neither moved nor beside a moved one.
    fn other(&self, mark: i64) -> bool {
        self.face(mark)
            .is_some_and(|f| !self.picked.contains(&f) && !self.beside.contains(&f))
    }

    /// The moved face that `g` of `part` lies on, if it does: a face of the body's own that is
    /// one, or a face on the old plane with a point inside one.
    fn stands_on(&self, k: &Kernel, b: &mut Brep, part: &mut Brep, g: FaceId) -> Result<Stand> {
        match mark(part, g) {
            Some(FOOT) => {
                let p = face_ops::calculate_an_internal_point(k, part, g)?;
                for &f in self.picked {
                    if point_on_face(k, b, f, p, self.tol)?.is_some() {
                        return Ok(Stand::On(f));
                    }
                }
                Ok(Stand::Off)
            }
            Some(v) => Ok(match self.face(v) {
                Some(f) if self.picked.contains(&f) => Stand::On(f),
                _ => Stand::Not,
            }),
            None => Ok(Stand::Not),
        }
    }

    /// The moved face that the cap `g` of a piece of the layer comes from, of the `feet` that
    /// piece stands on: the only one, or where a rung joins several, the one `g` lies straight
    /// behind (the first where it lies behind none).
    fn foot_of(
        &self,
        k: &Kernel,
        b: &mut Brep,
        part: &mut Brep,
        g: FaceId,
        feet: &[FaceId],
    ) -> Result<Option<FaceId>> {
        if feet.len() > 1 {
            let p = face_ops::calculate_an_internal_point(k, part, g)?;
            let p = p - self.n * (p - self.origin).dot(self.n);
            for &f in feet {
                if point_on_face(k, b, f, p, self.tol)?.is_some() {
                    return Ok(Some(f));
                }
            }
        }
        Ok(feet.first().copied())
    }

    /// `b` with every face marked as itself.
    fn marked(&self, b: &Brep) -> Result<Brep> {
        let mut out = b.clone_standing_for_self()?;
        for (i, &f) in self.faces.iter().enumerate() {
            set_mark(&mut out, f, BODY + i64::try_from(i).unwrap_or(i64::MAX))?;
        }
        Ok(out)
    }
}

/// Whether the surfaces `a` and `b` are one surface: the same plane, cylinder or sphere,
/// whichever way round and wherever its frame's origin lies on it (two heads of one radius on
/// one axis are one cylinder). One tool cuts the layer for both.
fn same_surface(a: &AnalyticSupport, b: &AnalyticSupport, tol: f64) -> bool {
    match (a, b) {
        (
            AnalyticSupport::Plane { placement: p, .. },
            AnalyticSupport::Plane { placement: q, .. },
        ) => {
            p.z_axis().dot(q.z_axis()).abs() >= 1.0 - 1e-12
                && (q.origin() - p.origin()).dot(p.z_axis()).abs() <= tol
        }
        (
            AnalyticSupport::Cylinder {
                placement: p,
                radius: r,
            },
            AnalyticSupport::Cylinder {
                placement: q,
                radius: s,
            },
        ) => {
            let between = q.origin() - p.origin();
            let off = between - p.z_axis() * between.dot(p.z_axis());
            (r - s).abs() <= tol
                && p.z_axis().dot(q.z_axis()).abs() >= 1.0 - 1e-12
                && off.length() <= tol
        }
        (
            AnalyticSupport::Sphere {
                placement: p,
                radius: r,
            },
            AnalyticSupport::Sphere {
                placement: q,
                radius: s,
            },
        ) => (r - s).abs() <= tol && (q.origin() - p.origin()).length() <= tol,
        _ => false,
    }
}

/// How far `tools` reach from the old plane the way the faces move, where their tight boxes say
/// it to within the body's tolerance: along an axis. `None` along any other way, also one that
/// leans off an axis by so little that only a long tool shows it.
fn reach_of(k: &Kernel, m: &Moved<'_>, tools: &[&Brep]) -> Result<Option<f64>> {
    let w = m.way;
    let mut far: Option<f64> = None;
    for &tool in tools {
        let options = BoundingBoxOptions {
            tight: true,
            expand_by_zone_tol_3d: false,
            ..BoundingBoxOptions::default()
        };
        let extent = calculate_bounding_box(k, tool, options)?;
        // The tool touches its box's side across the main axis of the way, somewhere on it: the
        // box's farthest corner lies past that point by at most its size along the other two.
        let size = extent.max() - extent.min();
        let (x, y, z) = (w.x.abs(), w.y.abs(), w.z.abs());
        let past = if x >= y && x >= z {
            y * size.y + z * size.z
        } else if y >= z {
            x * size.x + z * size.z
        } else {
            x * size.x + y * size.y
        };
        let told = past <= m.tol;
        if !told {
            return Ok(None);
        }
        for c in extent.corners() {
            let along = (c - m.origin).dot(w);
            far = Some(far.map_or(along, |f| f.max(along)));
        }
    }
    Ok(far)
}

/// What a face is to the old plane.
enum Stand {
    /// On the moved face.
    On(FaceId),
    /// On the old plane beside the moved faces.
    Off,
    /// Not on the old plane.
    Not,
}

/// The far faces (caps) among the faces `of` a tool.
fn caps(tool: &Brep, of: &[FaceId]) -> Vec<FaceId> {
    let far = of.iter().copied();
    far.filter(|&g| mark(tool, g) == Some(CAP)).collect()
}

/// Gives the caps of `tool`, all of them in `pairs` after the moved face each comes from, the
/// attributes of those faces, and leaves them marked; whether it has any.
fn cap(k: &mut Kernel, b: &Brep, pairs: &[(FaceId, FaceId)], tool: &mut Brep) -> Result<bool> {
    let copies: Vec<_> = pairs
        .iter()
        .map(|&(from, g)| (EntityRef::Face(from), EntityRef::Face(g)))
        .collect();
    crate::offset::offset_executive::p2::copy_local_sweep_attributes(k, b, &copies, tool)?;
    // (the copy leaves the tool only what it copied: its caps are marked again)
    for &(_, g) in pairs {
        set_mark(tool, g, CAP)?;
    }
    Ok(!pairs.is_empty())
}

/// What a way of finding the tools gives.
enum Found {
    /// The solids to add or take away, their caps carrying the moved faces' attributes.
    Tools(Vec<Brep>),
    /// The move's answer without them.
    Answer(Option<FlatPast>),
    /// This way does not apply: the next one.
    Next,
}

/// A move inward where the body ends at the old plane: the body's own part of the layer
/// behind the moved faces, with no surface extended. [`Found::Next`] where that part goes on
/// through the old plane beside the moved faces (a pocket's floor: the walls bound the move
/// there, not the body). Refused where it holds another plane face that faces the same way (a
/// boss's top pushed below the plate it stands on).
fn own_part(k: &mut Kernel, b: &mut Brep, m: &Moved<'_>, layer: &Brep) -> Result<Found> {
    let mut part = boolean_intersection(k, m.marked(b)?, layer.clone_standing_for_self()?)?;
    let mut drop: Vec<FaceId> = Vec::new();
    let mut stands = false;
    let mut pairs = Vec::new();
    for piece in pieces(&part)? {
        let mut feet = Vec::new();
        let mut beyond = false;
        let mut level = false;
        for &g in &piece {
            match m.stands_on(k, b, &mut part, g)? {
                Stand::On(f) if feet.contains(&f) => {}
                Stand::On(f) => feet.push(f),
                Stand::Off => beyond = true,
                Stand::Not => {
                    level = level
                        || mark(&part, g)
                            .and_then(|v| m.face(v))
                            .is_some_and(|f| m.level.contains(&f));
                }
            }
        }
        if feet.is_empty() {
            drop.extend_from_slice(&piece);
            continue;
        }
        if beyond {
            return Ok(Found::Next);
        }
        if level {
            return Ok(Found::Answer(Some(FlatPast::RunsOver)));
        }
        stands = true;
        for g in caps(&part, &piece) {
            if let Some(from) = m.foot_of(k, b, &mut part, g, &feet)? {
                pairs.push((from, g));
            }
        }
    }
    if !stands {
        return Ok(Found::Next);
    }
    if !drop.is_empty() {
        let editing = part.editing_enabled();
        part.set_editing_enabled(true);
        let removed = p5::remove_faces(k, &mut part, true, &drop);
        part.set_editing_enabled(editing);
        removed?;
        part.refresh_cached_topology();
    }
    if !cap(k, b, &pairs, &mut part)? {
        let largest = reach_of(k, m, &[&part])?;
        return Ok(Found::Answer(Some(FlatPast::NothingLeft { largest })));
    }
    Ok(Found::Tools(vec![part]))
}

/// The cells of `layer`, cut by the whole surfaces of the faces beside the moved ones, that
/// stand on the moved faces.
#[allow(
    clippy::too_many_lines,
    reason = "one pass, read top to bottom: the tools, the cells, which of them stand, their caps"
)]
fn cells_on(k: &mut Kernel, b: &mut Brep, m: &Moved<'_>, layer: Brep, reach: f64) -> Result<Found> {
    let mut supports: Vec<AnalyticSupport> = Vec::new();
    for &g in &m.beside {
        let Some(s) = face_ops::surface(b, g)?.and_then(AnalyticSupport::of) else {
            return Ok(Found::Answer(None));
        };
        if !supports.iter().any(|known| same_surface(known, &s, m.tol)) {
            supports.push(s);
        }
    }
    if supports.len() > MAX_SURFACES {
        return Ok(Found::Answer(None));
    }
    let mut tools = Vec::new();
    for s in &supports {
        let Some(tool) = side_solid(k, s, m.origin, m.n, reach, m.tol)? else {
            return Ok(Found::Answer(None));
        };
        tools.push(tool);
    }
    // the cells: each piece on either side of each tool, with the sides it is on
    let mut cells: Vec<(Brep, Vec<bool>)> = vec![(layer, Vec::new())];
    for (tool, bound) in &tools {
        let mut next = Vec::new();
        for (cell, mut sides) in cells {
            let extent = calculate_bounding_box(k, &cell, BoundingBoxOptions::default())?;
            if let Some(inside) = bound.side_of(&extent, m.tol) {
                sides.push(inside);
                next.push((cell, sides));
                continue;
            }
            for inside in [true, false] {
                let (a, t) = (
                    cell.clone_standing_for_self()?,
                    tool.clone_standing_for_self()?,
                );
                let part = if inside {
                    boolean_intersection(k, a, t)?
                } else {
                    boolean_difference(k, a, t)?
                };
                if !bp1::faces(&part, None)?.is_empty() {
                    let mut sides = sides.clone();
                    sides.push(inside);
                    next.push((part, sides));
                }
            }
        }
        if next.len() > MAX_CELLS {
            return Ok(Found::Answer(None));
        }
        cells = next;
    }
    // where each cell stands on the old plane: on a moved face, off them, or not at all
    let mut taken: Vec<Option<Option<FaceId>>> = Vec::new();
    for (cell, _) in &mut cells {
        let mut on: Option<FaceId> = None;
        let mut off = false;
        for g in bp1::faces(cell, None)? {
            if mark(cell, g) == Some(FOOT) {
                match m.stands_on(k, b, cell, g)? {
                    Stand::On(f) => on = on.or(Some(f)),
                    Stand::Off | Stand::Not => off = true,
                }
            }
        }
        // a cell that stands on them in part only is not one cell of the faces beside them
        if on.is_some() && off {
            return Ok(Found::Answer(None));
        }
        taken.push((on.is_some() || off).then_some(on));
    }
    // A cell that does not reach the old plane lies past where two of the surfaces cross (a
    // shaft's sides past their corner, inside a wider head). The cells that reach the plane
    // tell how such a cell stands, by three rules and no guess:
    //
    // A surface that runs along the way of the move (a step between a shaft and its head)
    // parts the layer into sections for the surfaces whose line in the old plane it cuts (not
    // for those it runs beside: a hole's upright side does not end a slanted side of the bar
    // it is in). In a section a surface is a wall where two cells that reach the plane lie
    // across it alone and stand differently: an edge of the moved faces lies on it there.
    // Where it is no wall in the section, the body knows nothing of it there (a head's
    // cylinder beside the shaft), and the cells across it stand alike. Where it is a wall and
    // nothing stands on one side of it at the plane, nothing stands on that side past the
    // plane either: the wall goes on. A surface with no straight line in the old plane (a
    // ball, a cylinder askew) tells nothing. And two surfaces that cross never leave two
    // cells standing corner to corner with nothing beside them, so a cell between two that
    // stand, across from one that does not, stands (a hole's sides past where they meet: the
    // hole has closed).
    //
    // Where two rules tell differently, or a cell is left untold, this is not a move for
    // this way.
    let upright = |s: &AnalyticSupport| match s {
        AnalyticSupport::Plane { placement, .. } => placement.z_axis().dot(m.n).abs() <= 1e-12,
        AnalyticSupport::Cylinder { placement, .. } => {
            placement.z_axis().dot(m.n).abs() >= 1.0 - 1e-12
        }
        _ => false,
    };
    // the way of each surface's line in the old plane, where it has one and is not upright
    let lines: Vec<Option<Vec3>> = supports
        .iter()
        .map(|s| match s {
            _ if upright(s) => None,
            AnalyticSupport::Plane { placement, .. } => Some(m.n.cross(placement.z_axis())),
            AnalyticSupport::Cylinder { placement, .. }
                if placement.z_axis().dot(m.n).abs() <= 1e-12 =>
            {
                Some(placement.z_axis())
            }
            _ => None,
        })
        .collect();
    // whether the surface `x` parts the layer into sections for a surface with the `line`
    let parts = |x: usize, line: Vec3| match supports.get(x) {
        Some(s @ AnalyticSupport::Plane { placement, .. }) => {
            upright(s) && placement.z_axis().dot(line).abs() > 1e-9 * line.length()
        }
        Some(s) => upright(s),
        None => false,
    };
    let signs: Vec<Vec<bool>> = cells.iter().map(|(_, sides)| sides.clone()).collect();
    let reaches: Vec<bool> = taken.iter().map(Option::is_some).collect();
    // the cell across exactly the surfaces `over` from the cell with the sides `of`
    let across = |of: &[bool], over: &[usize]| {
        signs.iter().position(|other| {
            of.iter()
                .zip(other)
                .enumerate()
                .all(|(x, (p, q))| (p != q) == over.contains(&x))
        })
    };
    loop {
        let mut found: Vec<(usize, Option<FaceId>)> = Vec::new();
        let known = |j: usize| taken.get(j).copied().flatten();
        for (i, sides) in signs.iter().enumerate() {
            if known(i).is_some() {
                continue;
            }
            // what the rules say of this cell: `Some` it stands (on which face), `None` not
            let mut says: Vec<Option<FaceId>> = Vec::new();
            for (t, side) in sides.iter().enumerate() {
                let Some(line) = lines.get(t).copied().flatten() else {
                    continue;
                };
                let mut wall = false;
                let mut stands_here = false;
                for (j, other) in signs.iter().enumerate() {
                    let same_section = sides
                        .iter()
                        .zip(other)
                        .enumerate()
                        .all(|(x, (p, q))| p == q || !parts(x, line));
                    let (Some(&true), true, Some(stand)) = (reaches.get(j), same_section, known(j))
                    else {
                        continue;
                    };
                    if stand.is_some() && other.get(t) == Some(side) {
                        stands_here = true;
                    }
                    let beyond = across(other, &[t]).filter(|&x| reaches.get(x) == Some(&true));
                    if let Some(there) = beyond.and_then(known) {
                        wall = wall || there.is_some() != stand.is_some();
                    }
                }
                if !wall {
                    if let Some(stand) = across(sides, &[t]).and_then(known) {
                        says.push(stand);
                    }
                } else if !stands_here {
                    says.push(None);
                }
            }
            for t in 0..sides.len() {
                for u in 0..t {
                    // both stand, and the cell across both does not
                    if let (Some(Some(a)), Some(Some(_)), Some(None)) = (
                        across(sides, &[t]).and_then(known),
                        across(sides, &[u]).and_then(known),
                        across(sides, &[t, u]).and_then(known),
                    ) {
                        says.push(Some(a));
                    }
                }
            }
            let on = says.iter().find_map(|stand| *stand);
            match (on, says.iter().any(Option::is_none)) {
                (Some(_), true) => return Ok(Found::Answer(None)),
                (None, false) => {}
                (stand, _) => found.push((i, stand)),
            }
        }
        if found.is_empty() {
            break;
        }
        for (i, stand) in found {
            if let Some(slot) = taken.get_mut(i) {
                *slot = Some(stand);
            }
        }
    }
    if taken.iter().any(Option::is_none) {
        return Ok(Found::Answer(None));
    }
    let mut standing: Vec<(Brep, FaceId)> = Vec::new();
    for ((cell, _), from) in cells.into_iter().zip(taken) {
        let Some(from) = from.flatten() else {
            continue;
        };
        if bp1::faces(&cell, None)?
            .iter()
            .any(|&g| mark(&cell, g) == Some(SIDE))
        {
            return Ok(Found::Answer(Some(FlatPast::Open)));
        }
        standing.push((cell, from));
    }
    if standing.is_empty() {
        return Ok(Found::Answer(None));
    }
    // Inward, the cells may reach past the body where the surfaces part, and hold a part of
    // it that hangs beside the moved faces and has nothing to do with them: every piece of the
    // body in the cells must stand on a moved face.
    if !m.adds {
        let mut all: Option<Brep> = None;
        for (cell, _) in &standing {
            let cell = cell.clone_standing_for_self()?;
            all = Some(match all {
                None => cell,
                Some(sum) => boolean_union(k, sum, cell)?,
            });
        }
        if let Some(all) = all {
            let mut held = boolean_intersection(k, m.marked(b)?, all)?;
            for piece in pieces(&held)? {
                let mut on = false;
                for &g in &piece {
                    on = on || matches!(m.stands_on(k, b, &mut held, g)?, Stand::On(_));
                }
                if !on {
                    return Ok(Found::Answer(Some(FlatPast::RunsOver)));
                }
            }
        }
    }
    let mut capped = false;
    let mut out = Vec::new();
    for (mut cell, from) in standing {
        let far = caps(&cell, &bp1::faces(&cell, None)?);
        let pairs: Vec<_> = far.into_iter().map(|g| (from, g)).collect();
        capped = cap(k, b, &pairs, &mut cell)? || capped;
        out.push(cell);
    }
    if !capped {
        let largest = reach_of(k, m, &out.iter().collect::<Vec<_>>())?;
        return Ok(Found::Answer(Some(FlatPast::NothingLeft { largest })));
    }
    Ok(Found::Tools(out))
}

/// The pairs of a face beside the moved ones and another face of the body that share an edge
/// in `b`, each by its number among the body's faces; `of` reads a face's number.
fn meetings(
    b: &Brep,
    m: &Moved<'_>,
    of: &dyn Fn(FaceId) -> Option<i64>,
) -> Result<Vec<(i64, i64)>> {
    let mut out = Vec::new();
    for f in bp1::faces(b, None)? {
        let Some(v) = of(f) else {
            continue;
        };
        if !m.face(v).is_some_and(|x| m.beside.contains(&x)) {
            continue;
        }
        for e in face4::edges(b, f, None, false, None)? {
            for g in edge::faces(b, e, None)? {
                if let Some(w) = of(g).filter(|&w| m.other(w)) {
                    if !out.contains(&(v, w)) {
                        out.push((v, w));
                    }
                }
            }
        }
    }
    Ok(out)
}

/// (#33705) The coplanar plane faces `picked` of the solid `b` moved `distance` along their
/// outward normal (negative: into the body), past the faces beside them. Inward, where the
/// body ends at the old plane, its own part of the layer between the old plane and the new one
/// behind the moved faces is taken away (`own`; without it the cells alone are tried, for
/// tests of them). Else the cells of that layer, cut by the whole surfaces of the faces beside
/// the moved ones, that stand on the moved faces are added to the body or taken from it.
///
/// `None` where the faces are not such faces, a face beside them is not a plane, a cylinder or
/// a sphere or only touches their plane, or no cell stands on them: the caller's own refusal
/// stands. The body is as it was unless the answer is [`FlatPast::Moved`].
///
/// # Errors
///
/// Those of the queries, the tools and the Booleans (the body rolled back).
pub fn offset_flat_past_neighbours(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[FaceId],
    distance: f64,
    own: bool,
) -> Result<Option<FlatPast>> {
    if !(distance.is_finite() && distance != 0.0) || picked.is_empty() {
        return Ok(None);
    }
    b.with_rollback_untouched(
        |b| moved_past(k, b, picked, distance, own),
        |r| matches!(r, Ok(Some(FlatPast::Moved))),
    )
}

/// [`offset_flat_past_neighbours`] on `b`, which the caller rolls back.
#[allow(
    clippy::too_many_lines,
    reason = "one move, read top to bottom: the plane, the layer, the tools, the Booleans, the checks"
)]
fn moved_past(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[FaceId],
    distance: f64,
    own: bool,
) -> Result<Option<FlatPast>> {
    if !p2::is_manifold_solid(b)? {
        return Ok(None);
    }
    let tol = b.tolerance();
    // the one plane of the moved faces and its outward normal
    let mut plane: Option<(Point3, Vec3)> = None;
    for &f in picked {
        let Some(surface) = face_ops::surface(b, f)? else {
            return Ok(None);
        };
        if surface.procedural_definition().is_some()
            || !matches!(
                AnalyticSupport::of(surface),
                Some(AnalyticSupport::Plane { .. })
            )
        {
            return Ok(None);
        }
        let Some((at, n)) = outward(k, b, f)? else {
            return Ok(None);
        };
        match plane {
            None => plane = Some((at, n)),
            Some((o, m)) => {
                if m.dot(n) < 1.0 - 1e-9 || (at - o).dot(m).abs() > tol {
                    return Ok(None);
                }
            }
        }
    }
    let Some((origin, n)) = plane else {
        return Ok(None);
    };
    // the faces beside them, each once, and the other plane faces that face their way
    let faces = bp1::faces(b, None)?;
    let mut beside: Vec<FaceId> = Vec::new();
    for &f in picked {
        for e in face4::edges(b, f, None, false, None)? {
            for g in edge::faces(b, e, None)? {
                if !picked.contains(&g) && !beside.contains(&g) {
                    beside.push(g);
                }
            }
        }
    }
    let mut level = Vec::new();
    for &f in &faces {
        if picked.contains(&f) {
            continue;
        }
        let flat = face_ops::surface(b, f)?
            .and_then(AnalyticSupport::of)
            .is_some_and(|s| matches!(s, AnalyticSupport::Plane { .. }));
        if flat && outward(k, b, f)?.is_some_and(|(_, m)| m.dot(n) >= 1.0 - 1e-9) {
            level.push(f);
        }
    }
    let adds = distance > 0.0;
    let way = if adds { n } else { n * -1.0 };
    let m = Moved {
        picked,
        beside,
        faces,
        level,
        origin,
        n,
        way,
        adds,
        tol,
    };
    // the layer: from the old plane the way the faces move
    let extent = calculate_bounding_box(k, &*b, BoundingBoxOptions::default())?;
    let reach = 2.0 * (extent.max() - extent.min()).length() + 2.0 * distance.abs() + 1.0;
    let mut layer = create_box(
        k,
        Point3::new(-reach, -reach, 0.0),
        2.0 * reach,
        2.0 * reach,
        distance.abs(),
    )?;
    transform(k, &mut layer, &frame(origin, way))?;
    for f in bp1::faces(&layer, None)? {
        let Some((_, to)) = outward(k, &layer, f)? else {
            return Ok(None);
        };
        let along = to.dot(way);
        let value = if along < -0.5 {
            FOOT
        } else if along > 0.5 {
            CAP
        } else {
            SIDE
        };
        set_mark(&mut layer, f, value)?;
    }
    let mut found = if adds || !own {
        Found::Next
    } else {
        own_part(k, b, &m, &layer)?
    };
    if matches!(found, Found::Next) {
        found = cells_on(k, b, &m, layer, reach)?;
    }
    let tools = match found {
        Found::Tools(tools) => tools,
        Found::Answer(answer) => return Ok(answer),
        Found::Next => return Ok(None),
    };
    // the body, each face marked as itself, with the tools added or taken away
    let mut input = InputStanding::of(b)?;
    let before = meetings(b, &m, &|f| {
        m.faces
            .iter()
            .position(|&x| x == f)
            .and_then(|i| i64::try_from(i).ok())
            .map(|i| BODY + i)
    })?;
    let mut result = m.marked(b)?;
    for tool in tools {
        result = if adds {
            boolean_union(k, result, tool)?
        } else {
            boolean_difference(k, result, tool)?
        };
    }
    // What the result may not have: a face from no face of the body (a wall that would have
    // to turn round), the moved faces gone; and outward, another face of the body gone, met
    // by a moved face, or met by a face beside them that it did not meet before.
    // A round face beside the moved ones that grows back over its own seam comes out in two
    // faces, the one past the seam with no mark: it is that face, and is marked as it is.
    for f in bp1::faces(&result, None)? {
        if mark(&result, f).is_some() {
            continue;
        }
        let Some(s) = face_ops::surface(&result, f)?.and_then(AnalyticSupport::of) else {
            continue;
        };
        if matches!(s, AnalyticSupport::Plane { .. }) {
            continue;
        }
        let mut same = None;
        for e in face4::edges(&result, f, None, false, None)? {
            for g in edge::faces(&result, e, None)? {
                let beside =
                    mark(&result, g).filter(|&v| m.face(v).is_some_and(|x| m.beside.contains(&x)));
                let on = face_ops::surface(&result, g)?.and_then(AnalyticSupport::of);
                if on.is_some_and(|t| same_surface(&s, &t, m.tol)) {
                    same = same.or(beside);
                }
            }
        }
        if let Some(v) = same {
            set_mark(&mut result, f, v)?;
        }
    }
    let mut left = vec![false; m.faces.len()];
    let mut caps = Vec::new();
    for f in bp1::faces(&result, None)? {
        match mark(&result, f) {
            None | Some(FOOT | SIDE) => return Ok(Some(FlatPast::RunsOver)),
            Some(CAP) => caps.push(f),
            Some(v) => {
                if let Some(seen) = usize::try_from(v - BODY).ok().and_then(|i| left.get_mut(i)) {
                    *seen = true;
                }
            }
        }
    }
    if caps.is_empty() {
        return Ok(Some(FlatPast::NothingLeft { largest: None }));
    }
    if adds {
        let gone = m
            .faces
            .iter()
            .zip(&left)
            .any(|(f, seen)| !seen && !m.picked.contains(f) && !m.beside.contains(f));
        if gone {
            return Ok(Some(FlatPast::RunsOver));
        }
        for &f in &caps {
            for e in face4::edges(&result, f, None, false, None)? {
                for g in edge::faces(&result, e, None)? {
                    if mark(&result, g).is_some_and(|v| m.other(v)) {
                        return Ok(Some(FlatPast::RunsOver));
                    }
                }
            }
        }
        let after = meetings(&result, &m, &|f| mark(&result, f).filter(|&v| v >= BODY))?;
        if after.iter().any(|pair| !before.contains(pair)) {
            return Ok(Some(FlatPast::RunsOver));
        }
    }
    clear_marks(&mut result)?;
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let moved = move_faces(k, b, &mut result);
    b.set_editing_enabled(editing);
    moved?;
    b.refresh_cached_topology();
    refuse_unsound(k, b, &mut input)?;
    Ok(Some(FlatPast::Moved))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box far along a cylinder's axis is told by its distance from that axis: the corner
    /// (2, 2) lies 2.83 from it however far up, outside a radius of 1. The difference of the
    /// squares of the distances there is lost to rounding. A box that is no number is not told.
    #[test]
    fn a_box_far_along_an_axis_is_told_by_its_distance_from_it() {
        let round = Bound::Round {
            at: Point3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 1.0,
        };
        for far in [0.0, 1e3, 1e6, 1e9] {
            for (from, to, want) in [(2.0, 2.1, Some(false)), (0.1, 0.2, Some(true))] {
                let extent =
                    Extent3d::from_points(Point3::new(from, from, far), Point3::new(to, to, far));
                assert_eq!(round.side_of(&extent, 1e-6), want, "{from} at {far}");
            }
        }
        let none = Extent3d::from_point(Point3::new(f64::NAN, 0.0, 0.0));
        assert_eq!(round.side_of(&none, 1e-6), None);
    }
}
