//! Which faces of a body of several solids lie on a face of another of its solids, wholly or in
//! part, and a point of each face where none does.
//!
//! Not upstream (solidcraft#41893). A STEP file's stacked blocks are one body whose solids share
//! no face: two faces lie on each other there, facing apart, and a point names either. An
//! application that moves a face outward must know whether any of it is free. Every point is one
//! of the face's own, inside its trims.

use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{zone_tol3d, USE_DEFAULT};
use crate::kernel::Kernel;
use crate::query::api_queries::{edge_inward, face_bounding_box};
use crate::query::face::p1::{point_inside_face, point_on_face};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edge;
use crate::topology::face::{
    self,
    p2::{calculate_an_internal_point, face_side_regions, interior_line_samples_each},
};
use crate::topology::{Brep, EdgeId, FaceId, RegionId};
use crate::{Point3, Result, Vec3};

/// How far along each stretch of a line across a face its points are taken: the middle first, then
/// near the ends, for a strip left free there.
const ALONG: &[f64] = &[0.5, 0.02, 0.98, 0.0002, 0.9998];

/// How many tolerances beside an edge a point is taken: past the band in which it is on the edge.
const BESIDE: f64 = 20.0;

/// A face of a body of several solids, against the faces of its other solids.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchingFace {
    /// A point inside the face where no face of another solid lies. `None` where one lies at every
    /// point tried.
    pub free: Option<Point3>,
    /// A point inside the face: `free`, or else one where another solid's face lies. `None` for a
    /// face the kernel finds no point in.
    pub point: Option<Point3>,
    /// Whether a face of another solid lies on part of it or all of it.
    pub touched: bool,
}

/// The sine of the angle between two planes past which their faces can't lie on each other.
const TILTED: f64 = 1e-2;

/// A face, the solid it bounds, its box and, for a flat one, its plane's normal.
struct Side {
    face: FaceId,
    solid: RegionId,
    bounds: Extent3d,
    normal: Option<Vec3>,
}

impl Side {
    /// Whether this face and `other`, of another solid, may lie on each other within `tol`.
    fn may_touch(&self, other: &Self, tol: f64) -> bool {
        let tilted = |(m, n): (Vec3, Vec3)| m.cross(n).length() > TILTED;
        self.solid != other.solid
            && self.bounds.min_distance(&other.bounds) <= tol
            && !self.normal.zip(other.normal).is_some_and(tilted)
    }
}

/// `r`, or `None` for a face or an edge that has no answer; a cancellation stays an error.
fn answered<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The faces `faces` of `b` with the solid each bounds. `None` where one lies between two solids
/// (a wall they share) or bounds none (a sheet's).
fn sides(k: &mut Kernel, b: &mut Brep, faces: &[FaceId]) -> Result<Option<Vec<Side>>> {
    let mut out = Vec::new();
    for &face in faces {
        let mut solid = None;
        for region in face_side_regions(b, face)?.into_iter().flatten() {
            if b.region(region)?.is_void() == 0 && solid.replace(region).is_some() {
                return Ok(None);
            }
        }
        let Some(solid) = solid else {
            return Ok(None);
        };
        let bounds = face_bounding_box(k, b, face, true)?;
        let normal = match face::surface(b, face)?.map(Surface::kind) {
            Some(SurfaceKind::Plane(p)) => Some(p.position().z_axis()),
            _ => None,
        };
        out.push(Side {
            face,
            solid,
            bounds,
            normal,
        });
    }
    Ok(Some(out))
}

/// For each of `sides`, the faces of other solids that may lie on it within `tol`.
fn near(k: &Kernel, sides: &[Side], tol: f64) -> Result<Vec<Vec<usize>>> {
    let mut out = Vec::new();
    for at in sides {
        k.check_cancelled("touching_faces")?;
        let sides = sides.iter().enumerate();
        let near = sides.filter(|(_, s)| at.may_touch(s, tol));
        out.push(near.map(|(j, _)| j).collect());
    }
    Ok(out)
}

/// The points of a body's faces, asked of the faces of its other solids.
struct Search<'a> {
    sides: &'a [Side],
    found: Vec<TouchingFace>,
    tol: f64,
}

impl Search<'_> {
    /// Whether one of the faces `near` holds `p`, on its edges too, and those that hold it inside.
    fn on(
        &self,
        k: &Kernel,
        b: &mut Brep,
        near: &[usize],
        p: Point3,
    ) -> Result<(bool, Vec<usize>)> {
        let (mut any, mut within) = (false, Vec::new());
        for &j in near {
            let Some(side) = self.sides.get(j) else {
                continue;
            };
            if side.bounds.contains_point(p, self.tol)
                && point_on_face(k, b, side.face, p, self.tol)?.is_some()
            {
                any = true;
                if point_inside_face(k, b, side.face, p, self.tol)? {
                    within.push(j);
                }
            }
        }
        Ok((any, within))
    }

    /// Note `p`, a point inside face `i`. On the edge of another face it says nothing of whether
    /// the two lie on each other: one can stand on the other there.
    fn note(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        (i, near): (usize, &[usize]),
        p: Point3,
    ) -> Result<()> {
        let (any, within) = self.on(k, b, near, p)?;
        for &j in &within {
            if let Some(other) = self.found.get_mut(j) {
                other.touched = true;
            }
        }
        if let Some(this) = self.found.get_mut(i) {
            if !any {
                this.free = this.free.or(Some(p));
            }
            this.touched |= !within.is_empty();
            this.point = this.free.or(this.point).or(Some(p));
        }
        Ok(())
    }

    /// Whether nothing more is asked of face `i`.
    fn known(&self, i: usize, near: &[usize]) -> bool {
        let known = |t: &TouchingFace| t.free.is_some() && (t.touched || near.is_empty());
        self.found.get(i).is_none_or(known)
    }

    /// Points inside face `i`: one, and along lines across it until all is known of it.
    fn across(&mut self, k: &Kernel, b: &mut Brep, i: usize, near: &[usize]) -> Result<()> {
        let Some(face) = self.sides.get(i).map(|s| s.face) else {
            return Ok(());
        };
        if let Some(p) = answered(calculate_an_internal_point(k, b, face))? {
            self.note(k, b, (i, near), p)?;
        }
        if self.known(i, near) {
            return Ok(());
        }
        let points = answered(interior_line_samples_each(k, b, face, ALONG))?;
        for p in points.into_iter().flatten() {
            if self.known(i, near) {
                break;
            }
            self.note(k, b, (i, near), p)?;
        }
        Ok(())
    }

    /// Points beside the middle of each edge of face `i`: inside it, and out of it on the faces it
    /// lies on, where a gap between two faces that lie there is free. `all` has the faces near
    /// each face.
    fn beside_edges(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        i: usize,
        all: &[Vec<usize>],
    ) -> Result<()> {
        let around = |j: usize| all.get(j).map_or(&[] as &[usize], Vec::as_slice);
        let near = around(i);
        let Some(face) = self.sides.get(i).map(|s| s.face) else {
            return Ok(());
        };
        for e in face::edges(b, face, None, false, None)? {
            k.check_cancelled("touching_faces")?;
            let Some((middle, step)) =
                answered(beside(k, b, e, face, BESIDE * self.tol))?.flatten()
            else {
                continue;
            };
            let (inside, outside) = (middle + step, middle - step);
            if !self.known(i, near) && self.lies_in(k, b, i, inside)? {
                self.note(k, b, (i, near), inside)?;
            }
            for &j in near {
                if !self.known(j, around(j)) && self.lies_in(k, b, j, outside)? {
                    self.note(k, b, (j, around(j)), outside)?;
                }
            }
        }
        Ok(())
    }

    /// Whether `p` lies inside face `i`, off its edges.
    fn lies_in(&self, k: &Kernel, b: &mut Brep, i: usize, p: Point3) -> Result<bool> {
        let Some(side) = self.sides.get(i) else {
            return Ok(false);
        };
        Ok(side.bounds.contains_point(p, self.tol)
            && point_inside_face(k, b, side.face, p, self.tol)?)
    }
}

/// The middle of edge `e` and the step of length `by` from there into face `f`. `None` for an edge
/// without a curve.
fn beside(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    f: FaceId,
    by: f64,
) -> Result<Option<(Point3, Vec3)>> {
    let inward = edge_inward(k, b, e, f)?;
    let ivl = edge::interval(b, e)?;
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let middle = curve.evaluate_point(k, 0.5 * ivl.min() + 0.5 * ivl.max())?;
    Ok(Some((middle, inward * by)))
}

/// Each of the faces `faces` of `b` against the faces of `b`'s other solids, in their order.
/// `None` for a body in which a face lies between two solids or bounds none: its solids are not
/// bodies of their own. A free part is looked for along 40 lines across the face and beside the
/// middle of every edge of the faces that lie on it.
///
/// # Errors
///
/// Those of the topology and of a face's box; a cancellation.
pub fn touching_faces(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
) -> Result<Option<Vec<TouchingFace>>> {
    let Some(sides) = sides(k, b, faces)? else {
        return Ok(None);
    };
    let tol = zone_tol3d(k, USE_DEFAULT).max(b.tolerance());
    let near = near(k, &sides, tol)?;
    let mut search = Search {
        found: vec![TouchingFace::default(); sides.len()],
        sides: &sides,
        tol,
    };
    for (i, near) in near.iter().enumerate() {
        k.check_cancelled("touching_faces")?;
        search.across(k, b, i, near)?;
    }
    for i in 0..sides.len() {
        if near.get(i).is_some_and(|near| !near.is_empty()) {
            search.beside_edges(k, b, i, &near)?;
        }
    }
    Ok(Some(search.found))
}
