//! Not upstream (tangency-labs/solidcraft#40639, #43452): what a boss that stood on a flat wall a
//! round took away needs to go on down to the round: the walls, the flat faces left on their
//! planes, and the slabs to cut out what the part had under the boss. `solidcore-ops`' own `bosses`
//! module makes the solids with them.

use std::collections::BTreeMap;

use crate::blend::carried_face::SMOOTH;
use crate::blend::chamfer_side::outward;
use crate::error::Result;
use crate::eval::Frame;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::prism::profile::{self, Loop2, Region2, Seg2};
use crate::prism::sheet::planar_face_regions;
use crate::query::api_queries::{brep_bounding_box, face_internal_point, face_normal_at_point};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{edge, Brep, EdgeId, FaceId};

/// The part of a boss's volume under its wall that may be missing: a boolean's own rounding.
const MISSING: f64 = 1e-6;

/// How a boss's end is cut into cells to measure a gap under it, from its edge (0) in to its middle
/// (1): a gap can be a sliver at the edge.
const INWARD: [f64; 8] = [0.0, 0.002, 0.008, 0.024, 0.08, 0.24, 0.5, 1.0];

/// Places along a side of a boss's end, as many cells as lie between them.
fn along() -> impl Iterator<Item = f64> {
    (0..=32_u8).map(|i| f64::from(i) / 32.0)
}

/// How far from square to a wall's normal the sides beside a boss's end may look (the cosine) for
/// the boss to be carried on straight: rounding only. One that leans or tapers ever so little goes
/// on along its own sides, with no crease in them at the old wall.
const STRAIGHT: f64 = 1e-10;

/// How deep under the wall a boss is tried to be carried on, in parts of the round's size: a
/// tapered boss can end in a point, or a hollow of the part can lie, less deep than the whole.
const DEPTHS: [f64; 3] = [1.0, 0.5, 0.25];

/// The depths to carry a boss on under its wall, for a round of size `size`, the first to try first.
#[must_use]
pub fn depths(size: f64) -> [f64; 3] {
    DEPTHS.map(|part| part * size)
}

/// The levels over a wall, along its normal, that what is no more than `depth` under it lies between.
#[must_use]
pub fn under_wall(depth: f64) -> [f64; 2] {
    [-depth, 0.0]
}

/// Whether `missing`, the volume of what a rounded body lacks of a boss's `part` under its wall, is
/// more than a boolean's rounding.
#[must_use]
pub fn is_missing(missing: f64, part: f64) -> bool {
    missing > part * MISSING
}

/// Where something ends on a flat wall: a point of its end, and the wall's outward normal.
#[derive(Debug, Clone, Copy)]
pub struct OnWall {
    /// The point.
    pub at: Point3,
    /// The normal.
    pub out: Vec3,
}

impl OnWall {
    /// The same `depth` under the wall.
    #[must_use]
    pub fn lowered(&self, depth: f64) -> Self {
        Self {
            at: self.at - self.out * depth,
            out: self.out,
        }
    }

    /// The same `height` over the wall.
    #[must_use]
    pub fn raised(&self, height: f64) -> Self {
        self.lowered(-height)
    }

    /// The wall's plane, `out` its normal.
    #[must_use]
    pub fn frame(&self) -> Frame {
        let (x, y) = across(self.out);
        Frame {
            origin: [self.at.x, self.at.y, self.at.z],
            x_axis: [x.x, x.y, x.z],
            y_axis: [y.x, y.y, y.z],
        }
    }
}

/// A square in the plane of a frame at a point of `b` that covers all of `b`, whichever way the
/// frame lies.
///
/// # Errors
/// Those of the box's reads.
pub fn over_all(k: &Kernel, b: &mut Brep) -> Result<Region2> {
    let bounds = brep_bounding_box(k, b, true)?;
    let far = (bounds.max() - bounds.min()).length() * 1.5;
    let corners =
        [(-far, -far), (far, -far), (far, far), (-far, far)].map(|(x, y)| Point2::new(x, y));
    Ok(Region2 {
        outer: Loop2 {
            segs: corners
                .iter()
                .zip(corners.iter().cycle().skip(1))
                .map(|(&a, &b)| Seg2::Line { a, b })
                .collect(),
        },
        holes: Vec::new(),
    })
}

/// How far out from the wall of `on` the farthest corner of `b` lies.
///
/// # Errors
/// Those of the topology's reads.
pub fn height_over(b: &Brep, on: &OnWall) -> Result<f64> {
    let mut height = 0.0_f64;
    for &v in b.vertex_list() {
        height = height.max((b.vertex(v)?.point - on.at).dot(on.out));
    }
    Ok(height)
}

/// A flat face beside a picked edge ([`flat_walls`]).
#[derive(Debug, Clone)]
pub struct Wall {
    /// A point inside it, and its outward normal.
    pub on: OnWall,
    /// The largest size of the picked edges beside it.
    pub size: f64,
    /// Its outline in the frame of `on`, read where another wall with another size lies on its
    /// plane; none where that can't be read.
    outline: Vec<Region2>,
}

impl Wall {
    /// Whether it lies on the plane of `other` and looks the same way, within `near`.
    fn on_plane_of(&self, other: &OnWall, near: f64) -> bool {
        self.on.out.dot(other.out) > 1.0 - SMOOTH
            && (self.on.at - other.at).dot(other.out).abs() <= near
    }
}

/// The flat faces beside the `picked` edges, each edge blended by its size of `sizes` (one for all,
/// or one each). One whose normal can't be read is left out.
///
/// # Errors
/// Those of the topology's reads.
pub fn flat_walls(k: &Kernel, b: &mut Brep, picked: &[EdgeId], sizes: &[f64]) -> Result<Vec<Wall>> {
    let largest = sizes.iter().copied().fold(0.0, f64::max);
    let mut faces: BTreeMap<FaceId, f64> = BTreeMap::new();
    for (i, &e) in picked.iter().enumerate() {
        let size = if sizes.len() == 1 { 0 } else { i };
        let size = sizes.get(size).copied().unwrap_or(largest);
        for f in edge::faces(b, e, None)? {
            let most = faces.entry(f).or_insert(size);
            *most = most.max(size);
        }
    }
    let near = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let mut walls = Vec::new();
    let mut read = Vec::new();
    for (f, size) in faces {
        if let Some((at, out)) = flat_side(k, b, f)? {
            walls.push(Wall {
                on: OnWall { at, out },
                size,
                outline: Vec::new(),
            });
            read.push(f);
        }
    }
    for (i, &f) in read.iter().enumerate() {
        let Some(Wall { on, size, .. }) = walls.get(i).cloned() else {
            continue;
        };
        if walls
            .iter()
            .any(|w| (w.size - size).abs() > 0.0 && w.on_plane_of(&on, near))
        {
            let outline = outline_of(k, b, f, &on.frame(), near)?;
            if let Some(wall) = walls.get_mut(i) {
                wall.outline = outline;
            }
        }
    }
    Ok(walls)
}

/// The largest size of the blends beside the wall of `walls` that `end` stands on: of the one whose
/// outline holds its point where several lie on its plane, else of all of those.
#[must_use]
pub fn size_beside(walls: &[Wall], end: &WallEnd) -> f64 {
    let mut largest = 0.0_f64;
    for wall in walls.iter().filter(|w| w.on_plane_of(&end.on, end.near)) {
        let at = profile::to_local(&wall.on.frame(), end.on.at);
        let holds = |region: &Region2| region.outer.holds(at) == Some(true);
        if wall.outline.iter().any(holds) {
            return wall.size;
        }
        largest = largest.max(wall.size);
    }
    largest
}

/// The outline of the flat face `f` in `frame`, its plane's; none where it can't be read.
fn outline_of(k: &Kernel, b: &Brep, f: FaceId, frame: &Frame, near: f64) -> Result<Vec<Region2>> {
    match planar_face_regions(k, b, frame, near, |g, _| Ok(g == f)) {
        Ok(read) => Ok(read.regions),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(Vec::new()),
    }
}

/// Points along each edge of the face `f`.
fn rim_of(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Vec<Vec<Point3>>> {
    let mut rim = Vec::new();
    for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
        let Some(curve) = edge::evaluation_curve(b, e)? else {
            continue;
        };
        let span = edge::interval(b, e)?;
        let side: Result<Vec<Point3>> = along()
            .map(|t| curve.evaluate_point(k, span.evaluate(t)))
            .collect();
        rim.push(side?);
    }
    Ok(rim)
}

/// A flat face of a body on the plane of a flat wall that a round may have taken away
/// ([`flats_on_walls`]).
#[derive(Debug, Clone)]
pub struct WallEnd {
    /// Its place in the body's face list.
    pub place: usize,
    /// A point inside it, and the wall's outward normal, the way a boss on it stands.
    pub on: OnWall,
    /// Its plane, with `out` as the normal.
    pub frame: Frame,
    /// Its outline in the frame; none where that can't be read.
    pub outline: Vec<Region2>,
    /// Points along each of its edges, where its outline can't be read.
    rim: Vec<Vec<Point3>>,
    /// Whether every side beside it runs straight along the normal.
    pub straight: bool,
    /// How far off the wall's plane it may lie.
    near: f64,
}

impl WallEnd {
    /// Whether the point `at` of its plane lies inside its outline, in none of its holes.
    #[must_use]
    pub fn holds(&self, at: Point3) -> bool {
        let at = profile::to_local(&self.frame, at);
        self.outline.iter().any(|region| {
            region.outer.holds(at) == Some(true)
                && region
                    .holes
                    .iter()
                    .all(|hole| hole.holds(at) == Some(false))
        })
    }

    /// Whether this is the end whose inner point is `at`: by its outline, or where that can't be read,
    /// by its own inner point.
    #[must_use]
    pub fn is_at(&self, at: Point3) -> bool {
        self.holds(at) || (self.outline.is_empty() && (at - self.on.at).length() <= self.near)
    }

    /// Whether the body has its material right under the end, all but a gap that holds no more of the
    /// boss's `part` under the wall than may be missing ([`is_missing`]). `inside` tells of points
    /// whether they lie in the body's material, farther from its faces than its zone tolerance.
    ///
    /// The gap is measured in the [`Cell`]s of the end: looked at deeper and deeper under each one until
    /// there is material.
    ///
    /// # Errors
    /// Those of `inside`.
    pub fn stands_on<E>(
        &self,
        part: f64,
        mut inside: impl FnMut(&[[f64; 3]]) -> std::result::Result<Vec<bool>, E>,
    ) -> std::result::Result<bool, E> {
        let mut open = self.cells();
        let whole: f64 = open.iter().map(|c| c.area).sum();
        // (as deep under every cell, this gap would hold a fifth of what may be missing)
        let mut gap = (self.near * 0.05).min(part * MISSING * 0.2 / whole);
        if !(whole > 0.0 && gap > 0.0 && gap.is_finite()) {
            return Ok(false);
        }
        let (mut above, mut missing) = (0.0, 0.0);
        loop {
            // material `gap` under the end is told from its face only the tolerance farther down
            let down = self.on.out * (self.near + gap);
            let points: Vec<[f64; 3]> = open
                .iter()
                .map(|c| c.at - down)
                .map(|p| [p.x, p.y, p.z])
                .collect();
            let mut found = inside(&points)?.into_iter();
            open.retain(|c| {
                let material = found.next() == Some(true);
                if material {
                    missing += c.area * 0.5 * (above + gap);
                }
                !material
            });
            let least: f64 = open.iter().map(|c| c.area * gap).sum();
            if is_missing(missing + least, part) {
                return Ok(false);
            }
            if open.is_empty() {
                return Ok(true);
            }
            (above, gap) = (gap, gap * 1.5);
        }
    }

    /// The end in cells, thinnest by its edges, where a gap that a round leaves is a sliver.
    fn cells(&self) -> Vec<Cell> {
        let middle = profile::to_local(&self.frame, self.on.at);
        let sides: Vec<Vec<Point2>> = if self.outline.is_empty() {
            self.rim
                .iter()
                .map(|side| {
                    side.iter()
                        .map(|&p| profile::to_local(&self.frame, p))
                        .collect()
                })
                .collect()
        } else {
            let loops = self.outline.iter().flat_map(Region2::loops);
            loops
                .flat_map(|l| &l.segs)
                .map(|side| along().map(|t| side.point_at(t)).collect())
                .collect()
        };
        let mut cells = Vec::new();
        for side in sides {
            for ends in side.windows(2) {
                let &[a, b] = ends else { continue };
                let (u, v) = (a - middle, b - middle);
                let area = 0.5 * (u.x * v.y - u.y * v.x).abs();
                let on_rim = middle + (u + v) * 0.5;
                for band in INWARD.windows(2) {
                    let &[from, to] = band else { continue };
                    let p = on_rim + (middle - on_rim) * (0.5 * (from + to));
                    let p3 = profile::to_world(&self.frame, p, 0.0);
                    let area = area * (to - from) * (2.0 - from - to);
                    // (the way in to the middle can lead out of an end that is no convex shape)
                    if area > 0.0 && (self.outline.is_empty() || self.holds(p3)) {
                        cells.push(Cell { at: p3, area });
                    }
                }
            }
        }
        cells
    }
}

/// A small piece of a [`WallEnd`]: a point in it, and its area.
#[derive(Debug, Clone, Copy)]
struct Cell {
    at: Point3,
    area: f64,
}

/// Which way a face looks for [`flats_on_walls`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Looks {
    /// As the wall does.
    AsWall,
    /// Into what is behind the wall.
    Behind,
}

/// The flat faces of `b` that lie on one of the planes `walls` ([`flat_walls`]) and look the way
/// `looks` says.
///
/// # Errors
/// Those of the topology's reads.
pub fn flats_on_walls(
    k: &Kernel,
    b: &mut Brep,
    walls: &[OnWall],
    looks: Looks,
) -> Result<Vec<WallEnd>> {
    let near = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let mut ends = Vec::new();
    for (place, f) in b.face_list().to_vec().into_iter().enumerate() {
        let Some((at, n)) = flat_side(k, b, f)? else {
            continue;
        };
        let wall = walls.iter().find(|wall| {
            let along = match looks {
                Looks::AsWall => n.dot(wall.out),
                Looks::Behind => -n.dot(wall.out),
            };
            along > 1.0 - SMOOTH && (at - wall.at).dot(wall.out).abs() <= near
        });
        let Some(&OnWall { out, .. }) = wall else {
            continue;
        };
        let on = OnWall { at, out };
        let frame = on.frame();
        let outline = outline_of(k, b, f, &frame, near)?;
        let rim = if outline.is_empty() {
            rim_of(k, b, f)?
        } else {
            Vec::new()
        };
        ends.push(WallEnd {
            place,
            on,
            frame,
            outline,
            rim,
            straight: sides_run_along(k, b, f, out)?,
            near,
        });
    }
    Ok(ends)
}

/// Whether a round of the `picked` edges, each by its size of `sizes` (one for all, or one each),
/// may take a flat face beside it away under something that stands on it or cuts into it. Read off
/// the body as it is, for every blend: `true` wherever it can't be told that the round ends before
/// it gets there.
///
/// # Errors
/// Those of the topology's reads.
pub fn walls_may_go(b: &Brep, picked: &[EdgeId], sizes: &[f64]) -> Result<bool> {
    for (i, &e) in picked.iter().enumerate() {
        for f in edge::faces(b, e, None)? {
            if flat_normal(b, f)?.is_none() {
                continue;
            }
            let outer = edges_of_loops(b, f, true)?;
            let mut inner = edges_of_loops(b, f, false)?;
            inner.retain(|e| !outer.contains(e));
            // (a boss flush with the wall's end is part of its outline)
            if inner.is_empty() && outer.len() <= 4 {
                continue;
            }
            let size = sizes.get(if sizes.len() == 1 { 0 } else { i });
            let reach = size.map(|&size| most_reach(b, e, size)).transpose()?;
            let (Some(Some(reach)), true) = (reach, outer.len() <= 4) else {
                return Ok(true);
            };
            for on in inner {
                if !lies_beyond(b, f, e, on, reach)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The edges of the flat face `f`'s outer loop, or of all its loops.
fn edges_of_loops(b: &Brep, f: FaceId, outer: bool) -> Result<Vec<EdgeId>> {
    let Some(side) = b.face(f)?.faceuse else {
        return Ok(Vec::new());
    };
    let mut edges = Vec::new();
    for l in crate::topology::edgeuse::p1::faceuse_loopuses(b, side, outer, None)? {
        edges.extend(
            crate::topology::loopuse::edges(b, l, None)?
                .into_iter()
                .flatten(),
        );
    }
    Ok(edges)
}

/// The normal of the face `f`'s plane, whichever way; `None` for a curved face.
fn flat_normal(b: &Brep, f: FaceId) -> Result<Option<Vec3>> {
    Ok(match b.face(f)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Plane(p)) => Some(p.is_planar().1),
        _ => None,
    })
}

/// The farthest a round of size `size` can reach from the edge `e` along its faces, whichever way
/// they look: at the sharper of the two angles their planes make. A curvature-continuous round ends
/// where the ball of its size touches the faces, and a round sized by its chord before that. `None`
/// where a face is curved, or they (almost) lie in one plane.
fn most_reach(b: &Brep, e: EdgeId, size: f64) -> Result<Option<f64>> {
    let mut normals = Vec::new();
    for f in edge::faces(b, e, None)? {
        normals.push(flat_normal(b, f)?);
    }
    let [Some(m), Some(n)] = normals.as_slice() else {
        return Ok(None);
    };
    // the tangent of half the sharper angle
    let cos = m.dot(*n).abs().min(1.0);
    let half = ((1.0 - cos) / (1.0 + cos)).sqrt();
    Ok((half > 1e-6).then(|| size / half))
}

/// Whether the edge `on` of the flat face `f` lies farther than `reach` from the line of its
/// straight edge `e`, all on one side of it: read off the curve's control points, which hold it
/// between them. `false` where that can't be read.
fn lies_beyond(b: &Brep, f: FaceId, e: EdgeId, on: EdgeId, reach: f64) -> Result<bool> {
    let (Some(line), Some(points), Some(normal)) = (hull(b, e)?, hull(b, on)?, flat_normal(b, f)?)
    else {
        return Ok(false);
    };
    let (Some(&start), Some(&end)) = (line.first(), line.last()) else {
        return Ok(false);
    };
    let Some((length, along)) = (end - start).length_and_unit() else {
        return Ok(false);
    };
    let near = length * 1e-9;
    if line
        .iter()
        .any(|&p| (p - start).cross(along).length() > near)
    {
        return Ok(false);
    }
    let into = normal.cross(along);
    let reach = reach * (1.0 + 1e-6) + near;
    let beyond = |side: f64| points.iter().all(|&p| (p - start).dot(into) * side > reach);
    Ok(!points.is_empty() && (beyond(1.0) || beyond(-1.0)))
}

/// The control points of the edge `e`'s curve, between which it lies; `None` where it has none.
fn hull(b: &Brep, e: EdgeId) -> Result<Option<Vec<Point3>>> {
    let Some(spline) = b
        .edge(e)?
        .curve
        .as_ref()
        .and_then(|curve| curve.b_spline_base())
    else {
        return Ok(None);
    };
    let (points, weights) = spline.control_polygon()?;
    Ok(weights.iter().all(|&w| w > 0.0).then_some(points))
}

/// Two unit vectors square to the unit vector `out` and to each other, `out` their cross product.
fn across(out: Vec3) -> (Vec3, Vec3) {
    let axis = if out.x.abs() < 0.6 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let x = axis.cross(out);
    let x = x * (1.0 / x.length());
    (x, out.cross(x))
}

/// Whether the faces beside the face `f` run along `out` where they meet it, read at points along
/// its edges. `false` where a normal can't be read.
fn sides_run_along(k: &Kernel, b: &mut Brep, f: FaceId, out: Vec3) -> Result<bool> {
    for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
        let span = edge::interval(b, e)?;
        for u in edge::edgeuses(b, e, None, None)? {
            for t in [0.2, 0.5, 0.8] {
                match outward(k, b, u, span.evaluate(t)) {
                    Ok((g, n)) => {
                        if g != f && n.dot(out).abs() > STRAIGHT {
                            return Ok(false);
                        }
                    }
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) => return Ok(false),
                }
            }
        }
    }
    Ok(true)
}

/// A point inside the flat face `f` and its outward normal there. `None` for a curved face, and
/// where either can't be read.
fn flat_side(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    if !matches!(
        b.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Plane(_))
    ) {
        return Ok(None);
    }
    let Some(side) = crate::topology::face::p2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let p = match face_internal_point(k, b, f) {
        Ok(p) => p,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    match face_normal_at_point(k, b, f, p, b.tolerance(), side) {
        Ok(normal) => Ok(normal.map(|n| (p, n.value))),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}
