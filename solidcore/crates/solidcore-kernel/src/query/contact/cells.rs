//! Not upstream: the cells of the pair search of [`super`]. A cell is a face, or a piece of one cut
//! back to the face's trims ([`trimmed_hull`]), with the hull of its points. Cells are made in their
//! body's own frame and depend on the body alone, so one body's are kept for every search it is in;
//! a [`Side`] places them where one search has the body. Two cells are parted by their hulls
//! ([`gap_between`]) or by a round face's closed-form distance ([`round_gap`]).

use std::cell::OnceCell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use cad_geom::affine::Matrix;

use super::{chord_normal, gap_along, FacePieces, Prepared, TrimPart, OP};
use crate::error::query::QueryFailure;
use crate::geom::certified::gamma;
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point3, Transform, Vec3};
use crate::offset::construction::bernstein::{product_rounding, Bernstein2, Binomials};
use crate::query::api_queries::face_classify_uv;
use crate::query::distance_bound::Piece;
use crate::surface::distance_bound::Hull;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::surface::Surface;
use crate::topology::Brep;
use crate::{Result, SolidError};

/// A part of a face, in its body's own frame: a piece of it, or the whole face.
pub(super) struct FaceCell {
    pub(super) piece: Option<Piece>,
    /// The cells it is split into, made once: many pairs split the same cell, and so does every
    /// search of a [`GapBody`].
    pub(super) parts: OnceLock<Vec<Arc<FaceCell>>>,
    /// The parts of the face's trim curves that may cross the piece, none longer than it; `None`
    /// where the face has none to test.
    pub(super) crossing: Option<Vec<Arc<TrimPart>>>,
    /// What encloses the part of the piece on the face: the piece's own hull, or the hull of the
    /// piece cut back to the face's side of its trims ([`trimmed_hull`]).
    pub(super) hull: Hull,
    /// A direction near the piece's normal ([`chord_normal`]).
    pub(super) normal: [f64; 3],
}

impl FaceCell {
    /// The piece a witness is looked for from: its own, or the middle one of a whole face.
    pub(super) fn piece(&self) -> Option<&Piece> {
        let mut cell = self;
        while cell.piece.is_none() {
            let parts = cell.parts.get()?;
            cell = parts.get(parts.len() / 2)?;
        }
        cell.piece.as_ref()
    }

    /// The cells it is split into: a whole face its pieces, a piece its quarters on the face.
    pub(super) fn split(&self, k: &Kernel, b: &mut Brep, fp: &FacePieces) -> Result<&[Arc<Self>]> {
        if self.parts.get().is_none() {
            let mut parts = Vec::new();
            if let Some(piece) = &self.piece {
                for q in piece.quarters()? {
                    parts.extend(cell_of(k, b, fp, q, Some(self))?.map(Arc::new));
                }
            }
            return Ok(self.parts.get_or_init(|| parts).as_slice());
        }
        Ok(self.parts.get().map_or(&[], Vec::as_slice))
    }
}

/// A cell where a search has its body.
pub(super) struct PlacedCell {
    pub(super) cell: Arc<FaceCell>,
    pub(super) hull: Hull,
    /// A box that holds the part: the hull's, inside the face's own on a plane that stands still.
    pub(super) bounds: ([f64; 3], [f64; 3]),
    pub(super) normal: [f64; 3],
    /// The cells it is split into, placed.
    pub(super) parts: OnceCell<Vec<Rc<PlacedCell>>>,
}

impl PlacedCell {
    /// The largest side of its box.
    pub(super) fn size(&self) -> f64 {
        let (lo, hi) = self.bounds;
        lo.iter()
            .zip(&hi)
            .map(|(l, h)| h - l)
            .fold(0.0_f64, f64::max)
    }
}

/// Where a search has a body that is kept in its own frame: `p -> p R + t`, a row vector as every
/// placement's.
pub(super) struct Stand {
    pub(super) frame: Matrix,
    /// Where the point the body's pieces are about lies, from the search's common point.
    pub(super) shift: Vec3,
    /// What that point, and a surface's radius under rows not quite of length one, are known to.
    pub(super) rounding: f64,
}

impl Stand {
    pub(super) fn new(frame: Matrix, prep: &Prepared, common: Point3) -> Self {
        let origin = prep.origin;
        let at = Transform { m: frame }.transform_point(origin);
        let [t0, t1, t2, _] = frame[3];
        let far = |v: [f64; 3]| v.iter().map(|x| x.abs()).sum::<f64>();
        let reach = far(origin.to_array()) + far([t0, t1, t2]) + far(common.to_array());
        // (a cone's origin can lie far from its face, and its radius grows with the height)
        let round = prep
            .faces
            .iter()
            .filter_map(|f| f.round.as_ref())
            .map(|on| match *on {
                Implicit::Cone {
                    origin,
                    radius,
                    tan_angle,
                    ..
                } => (1.0 + tan_angle.abs()) * (origin.length() + radius.abs() + prep.size),
                Implicit::Sphere { centre, radius } => centre.length() + radius,
                Implicit::Torus {
                    centre,
                    major,
                    minor,
                    ..
                } => centre.length() + major + minor,
                Implicit::Plane { .. } => 0.0,
            })
            .fold(0.0_f64, f64::max);
        Self {
            shift: at - common,
            rounding: gamma(32) * reach + 4.0 * out_of_true(&frame) * (round + prep.size),
            frame,
        }
    }

    pub(super) fn turn(&self, v: Vec3) -> Vec3 {
        let [r0, r1, r2, _] = self.frame;
        let row = |r: [f64; 4]| Vec3::new(r[0], r[1], r[2]);
        row(r0) * v.x + row(r1) * v.y + row(r2) * v.z
    }

    /// The point of the body's frame that `p` of the search's frame is, to rounding: a start for a
    /// closest point, which is then placed itself.
    pub(super) fn back(&self, p: Point3) -> Point3 {
        let [r0, r1, r2, [t0, t1, t2, _]] = self.frame;
        let along = |v: Vec3| {
            let on = |r: [f64; 4]| v.dot(Vec3::new(r[0], r[1], r[2]));
            Vec3::new(on(r0), on(r1), on(r2))
        };
        let v = p - Point3::new(t0, t1, t2);
        let first = along(v);
        // (the rows are square to each other only to a few parts in 1e10: far from the origin that
        // is felt, and what it leaves out is turned back the same way)
        Point3::ZERO + (first + along(v - self.turn(first)))
    }
}

/// How far the rows of a frame are from three unit vectors square to each other.
pub(super) fn out_of_true(frame: &Matrix) -> f64 {
    let [r0, r1, r2, _] = frame;
    let row = |r: &[f64; 4]| Vec3::new(r[0], r[1], r[2]);
    let (a, b, c) = (row(r0), row(r1), row(r2));
    [
        a.dot(a) - 1.0,
        b.dot(b) - 1.0,
        c.dot(c) - 1.0,
        a.dot(b),
        b.dot(c),
        c.dot(a),
    ]
    .into_iter()
    .fold(0.0_f64, |m, x| m.max(x.abs()))
}

/// One body of a pair search.
pub(super) struct Side<'a> {
    pub(super) brep: &'a mut Brep,
    pub(super) prep: &'a Prepared,
    /// `None`: the body stands where the search has it, its pieces about the common point.
    pub(super) stand: Option<Stand>,
    /// Each face whole; `None` for a face with no piece on it.
    pub(super) faces: Vec<Option<Rc<PlacedCell>>>,
    /// The cylinder, cone or sphere each face lies on, placed.
    pub(super) round: Vec<Option<Implicit>>,
    /// How many cells the search placed, and how many of them it was the first to split off.
    pub(super) placed: usize,
    pub(super) new_cells: usize,
}

impl<'a> Side<'a> {
    pub(super) fn new(
        brep: &'a mut Brep,
        prep: &'a Prepared,
        cells: &[Option<Arc<FaceCell>>],
        stand: Option<Stand>,
    ) -> Self {
        let mut side = Self {
            brep,
            prep,
            stand,
            faces: Vec::new(),
            round: Vec::new(),
            placed: 0,
            new_cells: 0,
        };
        side.faces = prep
            .faces
            .iter()
            .zip(cells)
            .map(|(fp, cell)| Some(Rc::new(side.place(fp, cell.as_ref()?))))
            .collect();
        side.round = prep
            .faces
            .iter()
            .map(|fp| fp.round.map(|on| side.surface(on)))
            .collect();
        side
    }

    /// The body where it stands, `prep` made about the common point.
    pub(super) fn still(k: &Kernel, brep: &'a mut Brep, prep: &'a Prepared) -> Result<Self> {
        let cells = cells_of(k, brep, prep)?;
        Ok(Self::new(brep, prep, &cells, None))
    }

    pub(super) fn face(&self, i: usize) -> Result<(&'a FacePieces, Option<&Implicit>)> {
        let prep = self.prep;
        prep.faces
            .get(i)
            .map(|fp| (fp, self.round.get(i).and_then(Option::as_ref)))
            .ok_or_else(|| {
                SolidError::query(
                    OP,
                    QueryFailure::Defect {
                        why: "a pair's face indices are those of the prepared faces it was made from, enumerated, so each is among them",
                    },
                )
            })
    }

    /// What every bound of a face loses: its form's distance from its definition, and what the
    /// body's place rounds by.
    pub(super) fn slack(&self, fp: &FacePieces) -> f64 {
        fp.slack + self.stand.as_ref().map_or(0.0, |s| s.rounding)
    }

    pub(super) fn place(&self, fp: &FacePieces, cell: &Arc<FaceCell>) -> PlacedCell {
        let (hull, normal) = match &self.stand {
            None => (cell.hull.clone(), cell.normal),
            Some(stand) => {
                let mut points = Vec::new();
                let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                let mut size = 0.0_f64;
                for &[x, y, z] in &cell.hull.points {
                    let p = (stand.turn(Vec3::new(x, y, z)) + stand.shift).to_array();
                    size = size.max(x.abs() + y.abs() + z.abs());
                    for ((l, h), x) in lo.iter_mut().zip(&mut hi).zip(p) {
                        *l = l.min(x);
                        *h = h.max(x);
                    }
                    points.push(p);
                }
                let [x, y, z] = stand.shift.to_array();
                let shift = x.abs() + y.abs() + z.abs();
                // (turned, the widening's box reaches no further than its diagonal, under 2)
                let widen = 2.0 * cell.hull.widen + gamma(8) * (2.0 * size + shift);
                let [x, y, z] = cell.normal;
                let normal = stand.turn(Vec3::new(x, y, z)).to_array();
                (
                    Hull {
                        points,
                        lo,
                        hi,
                        widen,
                    },
                    normal,
                )
            }
        };
        let (mut lo, mut hi) = hull.widened_box();
        if let (None, Some((least, most))) = (&self.stand, fp.planar_box) {
            for ((l, h), (x, y)) in lo.iter_mut().zip(&mut hi).zip(least.iter().zip(&most)) {
                *l = l.max(*x);
                *h = h.min(*y);
            }
        }
        PlacedCell {
            cell: Arc::clone(cell),
            hull,
            bounds: (lo, hi),
            normal,
            parts: OnceCell::new(),
        }
    }

    pub(super) fn surface(&self, on: Implicit) -> Implicit {
        let Some(stand) = &self.stand else {
            return on;
        };
        match on {
            Implicit::Sphere { centre, radius } => Implicit::Sphere {
                centre: stand.turn(centre) + stand.shift,
                radius,
            },
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } => Implicit::Cone {
                origin: stand.turn(origin) + stand.shift,
                axis: stand.turn(axis),
                radius,
                tan_angle,
            },
            Implicit::Torus {
                centre,
                axis,
                major,
                minor,
            } => Implicit::Torus {
                centre: stand.turn(centre) + stand.shift,
                axis: stand.turn(axis),
                major,
                minor,
            },
            Implicit::Plane { .. } => on,
        }
    }

    pub(super) fn split(
        &mut self,
        k: &Kernel,
        face: usize,
        cell: &PlacedCell,
    ) -> Result<Vec<Rc<PlacedCell>>> {
        if let Some(parts) = cell.parts.get() {
            return Ok(parts.clone());
        }
        let (fp, _) = self.face(face)?;
        let mut parts = Vec::new();
        let new = cell.cell.parts.get().is_none();
        for part in cell.cell.split(k, self.brep, fp)? {
            parts.push(Rc::new(self.place(fp, part)));
        }
        self.placed = self.placed.saturating_add(parts.len());
        if new {
            self.new_cells = self.new_cells.saturating_add(parts.len());
        }
        Ok(cell.parts.get_or_init(|| parts).clone())
    }

    /// A point of the body, in the search's frame.
    pub(super) fn forward(&self, p: Point3) -> Point3 {
        self.stand
            .as_ref()
            .map_or(p, |s| Transform { m: s.frame }.transform_point(p))
    }

    pub(super) fn back(&self, p: Point3) -> Point3 {
        self.stand.as_ref().map_or(p, |s| s.back(p))
    }

    /// The faces that have a piece, with the slack of each.
    pub(super) fn whole(&self) -> Vec<(usize, f64, Rc<PlacedCell>)> {
        self.prep
            .faces
            .iter()
            .zip(&self.faces)
            .enumerate()
            .filter_map(|(i, (fp, cell))| Some((i, self.slack(fp), Rc::clone(cell.as_ref()?))))
            .collect()
    }

    /// The faces' pieces, each with its face and that one's slack.
    pub(super) fn pieces(&mut self, k: &Kernel) -> Result<Vec<(usize, f64, Rc<PlacedCell>)>> {
        let mut out = Vec::new();
        let mut open = self.whole();
        open.reverse();
        while let Some((i, slack, cell)) = open.pop() {
            if cell.cell.piece.is_some() {
                out.push((i, slack, cell));
            } else {
                let parts = self.split(k, i, &cell)?;
                open.extend(parts.into_iter().rev().map(|part| (i, slack, part)));
            }
        }
        Ok(out)
    }
}

/// The cylinder, cone or sphere a face lies on, moved to be about `origin`.
pub(super) fn round_about(surface: &Surface, origin: Point3) -> Option<Implicit> {
    match AnalyticSupport::of(surface)?.implicit() {
        Implicit::Sphere { centre, radius } => Some(Implicit::Sphere {
            centre: centre - origin,
            radius: radius.abs(),
        }),
        Implicit::Cone {
            origin: at,
            axis,
            radius,
            tan_angle,
        } => Some(Implicit::Cone {
            origin: at - origin,
            axis,
            radius,
            tan_angle,
        }),
        Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } => (major.abs() > minor.abs()).then(|| Implicit::Torus {
            centre: centre - origin,
            axis,
            major: major.abs(),
            minor: minor.abs(),
        }),
        Implicit::Plane { .. } => None,
    }
}

/// How far cell `y` is from the surface cell `x` lies on, rounded down; 0 where that surface is none
/// of [`round_about`]'s or `y` may cross it. The signed distance from a surface changes no faster than
/// the point moves and is zero on `x`, so no point of `x` is nearer `y` than this.
pub(super) fn round_gap(
    on: Option<&Implicit>,
    x: &PlacedCell,
    under: Option<&Implicit>,
    y: &PlacedCell,
) -> f64 {
    let Some(on) = on.filter(|on| holds(on, x)) else {
        return 0.0;
    };
    let Some((mut lo, mut hi)) = distances(on, &y.hull) else {
        return 0.0;
    };
    // Two surfaces about one axis or centre are as far apart everywhere.
    if let Some((least, most)) = under
        .filter(|under| holds(under, y))
        .and_then(|under| coaxial(on, under, &y.hull))
    {
        lo = lo.max(least);
        hi = hi.min(most);
    }
    lo.max(-hi).max(0.0)
}

/// Whether a cell lies on the side of a cone's apex where its radius is not negative, as the signed
/// distance takes it. Always for a cylinder and a sphere.
pub(super) fn holds(on: &Implicit, cell: &PlacedCell) -> bool {
    match *on {
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } if tan_angle != 0.0 => {
            let pad = distance_pad(on, &cell.hull);
            cell.hull.points.iter().all(|&[x, y, z]| {
                radius + tan_angle * (Vec3::new(x, y, z) - origin).dot(axis) >= -pad
            })
        }
        _ => true,
    }
}

/// What the signed distance of a point of `hull` from `on` rounds by, the hull's widening included.
pub(super) fn distance_pad(on: &Implicit, hull: &Hull) -> f64 {
    let size = hull
        .lo
        .iter()
        .chain(&hull.hi)
        .fold(0.0_f64, |m, x| m.max(x.abs()));
    let long = |axis: Vec3| (axis.dot(axis) - 1.0).abs();
    let (at, radius, tan, long) = match *on {
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => (origin, radius, tan_angle, long(axis)),
        Implicit::Sphere { centre, radius } => (centre, radius, 0.0, 0.0),
        Implicit::Plane { origin, .. } => (origin, 0.0, 0.0, 0.0),
        Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } => (centre, major + minor, 0.0, long(axis)),
    };
    // The three differences, two dot products, a length, the radius at the height and the
    // quotient: fewer than 32 roundings of terms no larger than this. A placed axis is of length
    // one only as far as the placement is rigid: that moves the height and the part square to the
    // axis by less than twice its square's distance from one, of the same terms.
    let terms =
        (1.0 + tan.abs()) * (3.0 * size + at.x.abs() + at.y.abs() + at.z.abs()) + radius.abs();
    2.0 * hull.widen + (gamma(32) + 2.0 * long) * terms
}

/// The certified range of the signed distance from `on` over `hull`. The distance from a point and
/// from an axis are convex: over a hull the largest is at one of its points, and the least is no less
/// than along any one direction from there, taken toward the hull's middle. A torus's is
/// [`from_circle`]'s, less its minor radius.
pub(super) fn distances(on: &Implicit, hull: &Hull) -> Option<(f64, f64)> {
    let pad = distance_pad(on, hull);
    let point = |&[x, y, z]: &[f64; 3]| Vec3::new(x, y, z);
    let middle = hull.points.iter().map(point).fold(Vec3::ZERO, |m, p| m + p)
        * (1.0 / hull.points.len() as f64);
    let unit = |v: Vec3| {
        let len = v.length();
        if len > 0.0 {
            v * (1.0 / len)
        } else {
            Vec3::ZERO
        }
    };
    // (a cone's radius at the point's height is linear in the point, as the part of it square to the
    // axis is, which is no shorter than along any direction: `out` need not be square to the axis,
    // and is not where the middle is on it)
    let (at, axis, out, tan, radius, share) = match *on {
        Implicit::Sphere { centre, radius } => {
            (centre, Vec3::ZERO, unit(middle - centre), 0.0, radius, 1.0)
        }
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let v = middle - origin;
            let out = unit(v - axis * v.dot(axis));
            let share = (1.0 + tan_angle * tan_angle).sqrt();
            (origin, axis, out, tan_angle, radius, share)
        }
        Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            let (lo, hi) = from_circle(centre, axis, major, hull, middle);
            return (lo.is_finite() && hi.is_finite())
                .then_some((lo - minor - pad, hi - minor + pad));
        }
        Implicit::Plane { .. } => return None,
    };
    let toward = |p: Vec3| {
        let v = p - at;
        let h = v.dot(axis);
        (v - axis * h).dot(out) - tan * h
    };
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in hull.points.iter().map(point) {
        lo = lo.min((toward(p) - radius) / share);
        hi = hi.max(on.signed_distance(p));
    }
    (lo.is_finite() && hi.is_finite()).then_some((lo - pad, hi + pad))
}

/// The range of the distance from a circle over `hull`, before rounding. With `rho` the distance from
/// the axis and `h` the height over the circle's plane, it is the most of `c (rho - major) + s h` over
/// the unit vectors `(c, s)`: no less than for the one toward the hull's middle. `rho` is convex, so
/// that is least at one of the hull's points where `c` is negative, and else no less than with `rho`
/// taken along one direction.
fn from_circle(centre: Vec3, axis: Vec3, major: f64, hull: &Hull, middle: Vec3) -> (f64, f64) {
    let about = |p: Vec3| {
        let v = p - centre;
        let h = v.dot(axis);
        (v - axis * h, h)
    };
    let (out, height) = about(middle);
    let rho = out.length();
    let away = ((rho - major) * (rho - major) + height * height).sqrt();
    if !(rho > 0.0 && away > 0.0) {
        return (0.0, f64::INFINITY);
    }
    let (out, c, s) = (out * (1.0 / rho), (rho - major) / away, height / away);
    let (mut lo, mut wide, mut high) = (f64::INFINITY, 0.0_f64, 0.0_f64);
    for &[x, y, z] in &hull.points {
        let (v, h) = about(Vec3::new(x, y, z));
        let (far, along) = (v.length(), v.dot(out));
        let rho = if c < 0.0 { far } else { along };
        lo = lo.min(c * (rho - major) + s * h);
        wide = wide.max(far - major).max(major - along);
        high = high.max(h.abs());
    }
    (lo.max(0.0), (wide * wide + high * high).sqrt())
}

/// The certified range of the signed distance from `on` over the part of `under` in `hull`, where
/// both are spheres, both tori or both cones or cylinders: the difference of the two distances in the hull's
/// middle, which changes over the hull only by how far the two centres or axes stand apart.
pub(super) fn coaxial(on: &Implicit, under: &Implicit, hull: &Hull) -> Option<(f64, f64)> {
    let ([lx, ly, lz], [hx, hy, hz]) = (hull.lo, hull.hi);
    let middle = Vec3::new(lx.midpoint(hx), ly.midpoint(hy), lz.midpoint(hz));
    let spread = match (*on, *under) {
        (Implicit::Sphere { centre: a, .. }, Implicit::Sphere { centre: b, .. }) => {
            2.0 * (a - b).length()
        }
        // (no further than the one circle's furthest point is from the other circle)
        (
            Implicit::Torus {
                centre: a,
                axis: u,
                major: ra,
                ..
            },
            Implicit::Torus {
                centre: b,
                axis: v,
                major: rb,
                ..
            },
        ) => {
            let v = if u.dot(v) < 0.0 { -v } else { v };
            2.0 * ((a - b).length() + (u - v).length() * ra.max(rb) + (ra - rb).abs())
        }
        (
            Implicit::Cone {
                origin: a,
                axis: u,
                radius: ra,
                tan_angle: s,
            },
            Implicit::Cone {
                origin: b,
                axis: v,
                radius: rb,
                tan_angle: t,
            },
        ) => {
            let (v, t) = if u.dot(v) < 0.0 { (-v, -t) } else { (v, t) };
            let reach = (Vec3::new(hx - lx, hy - ly, hz - lz).length()
                + (middle - a).length()
                + (middle - b).length())
                + ra.abs()
                + rb.abs();
            let beside = (a - b) - u * (a - b).dot(u);
            2.0 * (beside.length() + (u - v).length() * reach) * (1.0 + s.abs().max(t.abs()))
                + 2.0 * (s - t).abs() * reach
        }
        _ => return None,
    };
    let apart = on.signed_distance(middle) - under.signed_distance(middle);
    let pad = distance_pad(on, hull) + distance_pad(under, hull) + spread * (1.0 + gamma(8));
    (apart.is_finite() && pad.is_finite()).then_some((apart - pad, apart + pad))
}

/// The steps [`gap_between`] takes.
pub(super) const TURNS_TOWARD: usize = 6;

/// The gap between two hulls along the directions Gilbert's iteration (1966) takes toward the line of
/// their nearest points: where two rims face each other at a slant, neither face's normal nor the
/// boxes' sides part them. Each step moves from the best difference of their points so far toward
/// the one furthest against it. Every direction's gap is a bound, so none has to be exact.
pub(super) fn gap_between(a: &Hull, b: &Hull) -> f64 {
    let point = |&[x, y, z]: &[f64; 3]| Vec3::new(x, y, z);
    let middle = |h: &Hull| {
        let ([x, y, z], [u, v, w]) = (h.lo, h.hi);
        Vec3::new(x.midpoint(u), y.midpoint(v), z.midpoint(w))
    };
    let furthest = |h: &Hull, u: Vec3| {
        h.points
            .iter()
            .map(point)
            .fold((f64::NEG_INFINITY, Vec3::ZERO), |(m, best), p| {
                let d = p.dot(u);
                if d > m {
                    (d, p)
                } else {
                    (m, best)
                }
            })
            .1
    };
    let mut between = middle(b) - middle(a);
    let mut most = 0.0_f64;
    for _ in 0..TURNS_TOWARD {
        most = most.max(gap_along(a, b, [between.x, between.y, between.z]));
        let nearer = furthest(b, -between) - furthest(a, between);
        let step = between - nearer;
        let length = step.dot(step);
        if length.is_nan() || length <= 0.0 {
            break;
        }
        let t = (between.dot(step) / length).clamp(0.0, 1.0);
        if t == 0.0 {
            break;
        }
        between -= step * t;
    }
    most
}

/// A piece of a face for the pair search; `None` where it is proved off the face: no trim curve
/// crosses it and its centre is outside. `within` is the cell it is a quarter of: only the trims
/// that may cross that one may cross it.
pub(super) fn cell_of(
    k: &Kernel,
    b: &mut Brep,
    fp: &FacePieces,
    piece: Piece,
    within: Option<&FaceCell>,
) -> Result<Option<FaceCell>> {
    let crossing = match &fp.trims {
        Some(parts) => {
            let known = within.and_then(|c| c.crossing.as_ref()).unwrap_or(parts);
            Some(trims_across(k, known, piece.uv)?)
        }
        None => None,
    };
    // (a quarter of a piece that no trim crosses is on the face as that piece is)
    let settled = within.is_some_and(|c| c.crossing.as_ref().is_some_and(Vec::is_empty));
    if !settled && crossing.as_ref().is_some_and(Vec::is_empty) {
        let [u0, u1, v0, v1] = piece.uv;
        let centre = Point2::new(0.5 * (u0 + u1), 0.5 * (v0 + v1));
        if off_face(k, b, fp, centre)? {
            return Ok(None);
        }
    }
    let hull = match &crossing {
        Some(parts) if !parts.is_empty() => trimmed_hull(k, b, fp, &piece, parts)?,
        _ => None,
    };
    let hull = match hull {
        Some(hull) => hull,
        None => piece.hull()?,
    };
    Ok(Some(FaceCell {
        normal: chord_normal(&piece),
        piece: Some(piece),
        parts: OnceLock::new(),
        crossing,
        hull,
    }))
}

/// The parts of `known` that may cross the rectangle `uv`, halved until none is longer than it. The
/// hull of a longer one stands off its curve by more than the rectangle's size, however small that
/// is: beside a rim no piece would be told off the face.
fn trims_across(k: &Kernel, known: &[Arc<TrimPart>], uv: [f64; 4]) -> Result<Vec<Arc<TrimPart>>> {
    let [u0, u1, v0, v1] = uv;
    let size = (u1 - u0).max(v1 - v0);
    let mut open: Vec<Arc<TrimPart>> = known.iter().rev().cloned().collect();
    let mut out = Vec::new();
    let mut looked_at = 0_usize;
    while let Some(part) = open.pop() {
        looked_at += 1;
        if looked_at.trailing_zeros() >= 8 {
            k.check_cancelled(OP)?;
        }
        if !part.may_meet(uv) {
            continue;
        }
        let halves = (part.size() > size).then(|| part.halves()).flatten();
        if let Some([first, second]) = halves {
            open.extend([Arc::new(second), Arc::new(first)]);
        } else {
            out.push(part);
        }
    }
    Ok(out)
}

/// Whether a point is classified outside the face; a classification that fails decides nothing.
pub(super) fn off_face(k: &Kernel, b: &mut Brep, fp: &FacePieces, uv: Point2) -> Result<bool> {
    match face_classify_uv(k, b, fp.face, uv) {
        Ok(class) => Ok(class == PointClassType::Unknown),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// The most trim parts whose directions [`trimmed_hull`] cuts a piece along.
const TRIM_CUTS: usize = 8;

/// The hull of the part of a piece on its face, where the face's trims cut off a corner of
/// it. A piece across a hole's rim carries its surface on into the hole, up to the pin in it, and is as
/// near the pin as that whatever the gap is: only pieces smaller than the gap, all along the rim,
/// would tell the two apart. Across each trim part's own direction, the strip of the piece past
/// every part that may cross it holds no trim, so it lies on one side of them: off the face where its
/// corner is. The piece without those strips holds what is on the face, and a chord across the rim
/// stands off it by the square of the piece's size. `None` where nothing is cut off, or the piece
/// bends by more than it is worth ([`affine_form`]).
pub(super) fn trimmed_hull(
    k: &Kernel,
    b: &mut Brep,
    fp: &FacePieces,
    piece: &Piece,
    crossing: &[Arc<TrimPart>],
) -> Result<Option<Hull>> {
    let [u0, u1, v0, v1] = piece.uv;
    if !(u1 > u0 && v1 > v0) {
        return Ok(None);
    }
    let corners = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    let reach = corners
        .iter()
        .flatten()
        .fold(0.0_f64, |m, x| m.max(x.abs()));
    // Each part as far as it runs in the piece: beyond it a rim's next part bends round into the
    // strip across this one.
    let crossing: Vec<(&TrimPart, Vec<[f64; 2]>)> = crossing
        .iter()
        .map(|t| (t.as_ref(), t.within(piece.uv)))
        .filter(|(_, points)| !points.is_empty())
        .collect();
    let mut off: [Option<bool>; 4] = [None; 4];
    let mut kept: Vec<[f64; 2]> = corners.to_vec();
    // As many of them, evenly spread, as cut the piece.
    let mut cuts: Vec<usize> = (0..TRIM_CUTS)
        .map(|i| i * crossing.len() / TRIM_CUTS)
        .collect();
    cuts.dedup();
    for (part, _) in cuts.iter().filter_map(|&i| crossing.get(i)) {
        let (Some(p), Some(q)) = (part.pts.first(), part.pts.last()) else {
            continue;
        };
        let along = [-(q[1] - p[1]), q[0] - p[0]];
        let norm1 = along[0].abs() + along[1].abs();
        if !(norm1 > 0.0 && norm1.is_finite()) {
            continue;
        }
        for d in [along, [-along[0], -along[1]]] {
            let height = |x: &[f64; 2]| d[0] * x[0] + d[1] * x[1];
            // The furthest any trim part reaches along `d`, its hull widened, and the rounding of
            // these products and of the cut below.
            let trims = crossing
                .iter()
                .fold(f64::NEG_INFINITY, |most, (t, points)| {
                    let far = points.iter().map(height).fold(f64::NEG_INFINITY, f64::max);
                    let size = t.bounds.iter().fold(reach, |m, x| m.max(x.abs()));
                    most.max(far + norm1 * (t.widen + gamma(16) * size))
                });
            let heights = corners.map(|c| height(&c));
            let (at, top) =
                heights
                    .iter()
                    .enumerate()
                    .fold(
                        (0, f64::NEG_INFINITY),
                        |(i, m), (j, &h)| {
                            if h > m {
                                (j, h)
                            } else {
                                (i, m)
                            }
                        },
                    );
            // (a strip under a thousandth of the piece is not worth its classification)
            let strip = top - trims;
            if strip.is_nan() || strip <= 1e-3 * norm1 * (u1 - u0).max(v1 - v0) {
                continue;
            }
            let (Some(corner), Some(known)) = (corners.get(at), off.get_mut(at)) else {
                continue;
            };
            let outside = if let Some(outside) = *known {
                outside
            } else {
                off_face(k, b, fp, Point2::new(corner[0], corner[1]))?
            };
            *known = Some(outside);
            if outside {
                kept = below(&kept, height, trims);
            }
        }
    }
    if kept.is_empty() || kept == corners {
        return Ok(None);
    }
    let whole = piece.hull()?;
    let Some((form, bend)) = affine_form(piece, &fp.binomials)? else {
        return Ok(None);
    };
    // (cut back, the piece is known only to its bend: not worth it until that is small beside it)
    let extent = whole
        .lo
        .iter()
        .zip(&whole.hi)
        .map(|(l, h)| h - l)
        .fold(0.0_f64, f64::max);
    if bend.is_nan() || bend > 0.125 * extent {
        return Ok(None);
    }
    let at = |[u, v]: [f64; 2]| {
        let (s, t) = ((u - u0) / (u1 - u0), (v - v0) / (v1 - v0));
        form.map(|[c, along_u, along_v]| c + along_u * s + along_v * t)
    };
    // A parameter within gamma_16 of its size moves the point by that share of the form's
    // speed; the sum rounds by its terms, which are no larger than the piece's points.
    let speed = form.iter().fold(0.0_f64, |m, [_, along_u, along_v]| {
        m.max(along_u.abs() / (u1 - u0) + along_v.abs() / (v1 - v0))
    });
    let size = form.iter().flatten().fold(0.0_f64, |m, x| m.max(x.abs()));
    let widen = bend + gamma(16) * (3.0 * size + reach * speed * (1.0 + gamma(16)));
    let points: Vec<[f64; 3]> = kept.into_iter().map(at).collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in &points {
        for ((l, h), x) in lo.iter_mut().zip(&mut hi).zip(p) {
            *l = l.min(*x);
            *h = h.max(*x);
        }
    }
    let hull = Hull {
        points,
        lo,
        hi,
        widen,
    };
    Ok(hull.extent_along([1.0; 3]).0.is_finite().then_some(hull))
}

/// For each coordinate the affine form `c + a s + b t` through a piece's corners, `s` and `t` in
/// `[0, 1]`, and the most the piece is off it in any coordinate: `|X / W - A|` is at most the
/// largest Bernstein coefficient of `X - A W` over the least of `W`.
pub(super) fn affine_form(
    piece: &Piece,
    binomials: &Binomials,
) -> Result<Option<([[f64; 3]; 3], f64)>> {
    let [x, y, z, w] = &piece.h;
    let (du, dv) = w.degrees();
    let least = w.min_coefficient() - piece.err;
    if least.is_nan() || least <= 0.0 {
        return Ok(None);
    }
    let mut form = [[0.0_f64; 3]; 3];
    let mut bend = 0.0_f64;
    for (out, h) in form.iter_mut().zip([x, y, z]) {
        let corner = |s: f64, t: f64| h.eval(s, t) / w.eval(s, t);
        let c = corner(0.0, 0.0);
        let (a, b) = (corner(1.0, 0.0) - c, corner(0.0, 1.0) - c);
        let affine = Bernstein2::new(1, 1, vec![c, c + b, c + a, c + a + b])?;
        // (a net of the highest degree has no room for the product: it is not cut back)
        let (Ok(on), Ok(raised)) = (
            affine.mul(w, binomials),
            h.elevate(du + 1, dv + 1, binomials),
        ) else {
            return Ok(None);
        };
        let off = raised.sub(&on, binomials)?;
        // The two products round by their terms, and every coefficient is within the piece's error.
        let far = c.abs() + a.abs() + b.abs();
        let size = h.max_abs_coefficient() + far * w.max_abs_coefficient();
        let rounding = gamma(2 * product_rounding(du + 1, dv + 1) + 8) * size
            + piece.err * (1.0 + far) * (1.0 + gamma(8));
        bend = bend.max((off.max_abs_coefficient() + rounding) / least * (1.0 + gamma(4)));
        *out = [c, a, b];
    }
    Ok(bend.is_finite().then_some((form, bend)))
}

/// The part of the convex polygon `points` whose `height` is at most `most`.
pub(super) fn below(
    points: &[[f64; 2]],
    height: impl Fn(&[f64; 2]) -> f64,
    most: f64,
) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    let next = points.iter().skip(1).chain(points.first());
    for (p, q) in points.iter().zip(next) {
        let (hp, hq) = (height(p), height(q));
        if hp <= most {
            out.push(*p);
        }
        if (hp <= most) != (hq <= most) {
            let t = ((most - hp) / (hq - hp)).clamp(0.0, 1.0);
            out.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
        }
    }
    out
}

/// The cell of each of a body's faces, whole; `None` for a face with no piece on it.
pub(super) fn cells_of(
    k: &Kernel,
    b: &mut Brep,
    p: &Prepared,
) -> Result<Vec<Option<Arc<FaceCell>>>> {
    let mut out = Vec::new();
    for fp in &p.faces {
        k.check_cancelled(OP)?;
        let mut cells = Vec::new();
        for piece in &fp.pieces {
            cells.extend(cell_of(k, b, fp, piece.clone(), None)?.map(Arc::new));
        }
        out.push(match cells.as_slice() {
            [] => None,
            [only] => Some(Arc::clone(only)),
            _ => Some(Arc::new(whole_face(cells))),
        });
    }
    Ok(out)
}

/// The most points the hull of a cell of several pieces has before its box stands for it.
const HULL_POINTS: usize = 128;

/// A face of several pieces as one cell. Where the face lies on a cylinder, a cone or a sphere, its
/// distance from another cell is often settled without telling its pieces apart ([`round_gap`]). The
/// hundreds of pieces of a thread's flank hang in a tree, four neighbours together.
pub(super) fn whole_face(mut cells: Vec<Arc<FaceCell>>) -> FaceCell {
    while cells.len() > 8 {
        cells = cells
            .chunks(4)
            .map(|few| Arc::new(joined(few.to_vec())))
            .collect();
    }
    joined(cells)
}

/// Several cells as one.
fn joined(cells: Vec<Arc<FaceCell>>) -> FaceCell {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut widen = 0.0_f64;
    for cell in &cells {
        widen = widen.max(cell.hull.widen);
        let from = cell.hull.lo.iter().zip(&cell.hull.hi);
        for ((l, h), (x, y)) in lo.iter_mut().zip(&mut hi).zip(from) {
            *l = l.min(*x);
            *h = h.max(*y);
        }
    }
    let count: usize = cells.iter().map(|c| c.hull.points.len()).sum();
    let points = if count <= HULL_POINTS {
        cells.iter().flat_map(|c| c.hull.points.clone()).collect()
    } else {
        let ([x, y, z], [u, v, w]) = (lo, hi);
        [x, u]
            .into_iter()
            .flat_map(|x| [y, v].map(|y| [x, y]))
            .flat_map(|[x, y]| [z, w].map(|z| [x, y, z]))
            .collect()
    };
    FaceCell {
        piece: None,
        parts: OnceLock::from(cells),
        crossing: None,
        hull: Hull {
            points,
            lo,
            hi,
            widen,
        },
        normal: [0.0; 3],
    }
}

/// The certified range of `(x - origin) . u` over a body's boundary, from its faces.
pub(super) fn reach_of(faces: &[(usize, f64, Rc<PlacedCell>)], u: [f64; 3]) -> (f64, f64) {
    let norm1 = u[0].abs() + u[1].abs() + u[2].abs();
    faces.iter().fold(
        (f64::INFINITY, f64::NEG_INFINITY),
        |(least, most), (_, slack, cell)| {
            let (lo, hi) = cell.hull.extent_along(u);
            (least.min(lo - slack * norm1), most.max(hi + slack * norm1))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::boolean_difference;
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    #[test]
    fn a_piece_cut_back_to_its_face_keeps_every_point_on_it() {
        // Pieces of a bored block's faces, four levels down: every point the face holds lies in the
        // hull of its cell along any direction, a piece without a cell holds none, and across the
        // bore's rim the hull stops at it.
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-20.0, -20.0, 0.0), 40.0, 40.0, 10.0).unwrap();
        let hole = create_cylinder(&mut k, Point3::new(0.0, 0.0, -1.0), 6.0, 12.0).unwrap();
        let mut block = boolean_difference(&mut k, block, hole).unwrap();
        let prep = Prepared::new(&k, &block, Point3::ZERO).unwrap();
        let mut rng = k.seeded_rng();
        let (mut cut, mut checked, mut left_out) = (0, 0, 0);
        let nothing_on = |k: &Kernel, block: &mut Brep, face, [u0, u1, v0, v1]: [f64; 4]| {
            for (s, t) in (0..36).map(|i| (f64::from(i % 6), f64::from(i / 6))) {
                let (s, t) = ((s + 0.5) / 6.0, (t + 0.5) / 6.0);
                let uv = Point2::new(u0 + (u1 - u0) * s, v0 + (v1 - v0) * t);
                let class = face_classify_uv(k, block, face, uv).unwrap();
                assert_ne!(class, PointClassType::Face, "{uv:?} of a piece left out");
            }
        };
        for fp in &prep.faces {
            let mut level = Vec::new();
            for p in &fp.pieces {
                match cell_of(&k, &mut block, fp, p.clone(), None).unwrap() {
                    Some(cell) => level.push(Arc::new(cell)),
                    None => nothing_on(&k, &mut block, fp.face, p.uv),
                }
            }
            for _ in 0..4 {
                let mut next = Vec::new();
                for cell in &level {
                    let piece = cell.piece().unwrap();
                    let whole = piece.hull().unwrap();
                    cut += usize::from(whole.points != cell.hull.points);
                    let [u0, u1, v0, v1] = piece.uv;
                    for _ in 0..8 {
                        let mut share = || rng.next_f64();
                        let uv = Point2::new(u0 + (u1 - u0) * share(), v0 + (v1 - v0) * share());
                        let class = face_classify_uv(&k, &mut block, fp.face, uv).unwrap();
                        if class != PointClassType::Face {
                            continue;
                        }
                        let p = fp.surface.evaluate_point(&k, uv).unwrap();
                        let n = [share() - 0.5, share() - 0.5, share() - 0.5];
                        let (lo, hi) = cell.hull.extent_along(n);
                        let at = p.x * n[0] + p.y * n[1] + p.z * n[2];
                        assert!(
                            lo <= at + 1e-9 && at <= hi + 1e-9,
                            "{p:?} along {n:?}: {lo}..{hi}"
                        );
                        checked += 1;
                    }
                    for q in piece.quarters().unwrap() {
                        let uv = q.uv;
                        if let Some(part) = cell_of(&k, &mut block, fp, q, Some(cell)).unwrap() {
                            next.push(Arc::new(part));
                        } else {
                            nothing_on(&k, &mut block, fp.face, uv);
                            left_out += 1;
                        }
                    }
                }
                level = next;
            }
        }
        assert!(
            cut > 20 && checked > 1000 && left_out > 20,
            "{cut} cut back, {left_out} left out, {checked} points"
        );
    }

    #[test]
    fn the_distance_from_a_round_surface_encloses_every_point_of_a_hull() {
        // Random hulls beside a sphere, a cylinder, a cone and a torus and random points of each hull;
        // every other one about a point of the axis, where no direction leads away from it.
        let axis = Vec3::new(0.6, 0.0, 0.8);
        let surfaces = [
            Implicit::Sphere {
                centre: Vec3::new(1.0, -2.0, 3.0),
                radius: 4.0,
            },
            Implicit::Cone {
                origin: Vec3::new(-1.0, 0.5, 2.0),
                axis,
                radius: 3.0,
                tan_angle: 0.0,
            },
            Implicit::Cone {
                origin: Vec3::new(2.0, 1.0, -1.0),
                axis,
                radius: 5.0,
                tan_angle: 0.5,
            },
            Implicit::Torus {
                centre: Vec3::new(1.0, 0.0, 2.0),
                axis,
                major: 7.0,
                minor: 1.5,
            },
        ];
        let mut rng = Kernel::default().seeded_rng();
        let mut bounded = 0;
        for on in &surfaces {
            let (centre, axis) = match *on {
                Implicit::Sphere { centre, .. } => (centre, Vec3::ZERO),
                Implicit::Cone { origin, axis, .. } => (origin, axis),
                Implicit::Torus { centre, axis, .. } => (centre, axis),
                Implicit::Plane { .. } => unreachable!(),
            };
            for i in 0..200 {
                let mut draw = |size: f64| (rng.next_f64() - 0.5) * size;
                let points: Vec<[f64; 3]> = if i % 2 == 0 {
                    let middle = [draw(20.0), draw(20.0), draw(20.0)];
                    (0..6).map(|_| middle.map(|m| m + draw(6.0))).collect()
                } else {
                    let middle = centre + axis * draw(20.0);
                    (0..3)
                        .map(|_| Vec3::new(draw(6.0), draw(6.0), draw(6.0)))
                        .flat_map(|d| [(middle + d).to_array(), (middle - d).to_array()])
                        .collect()
                };
                let far = |pick: fn(f64, f64) -> f64, start: f64| {
                    points.iter().fold([start; 3], |m, p| {
                        [pick(m[0], p[0]), pick(m[1], p[1]), pick(m[2], p[2])]
                    })
                };
                let hull = Hull {
                    lo: far(f64::min, f64::INFINITY),
                    hi: far(f64::max, f64::NEG_INFINITY),
                    points: points.clone(),
                    widen: 0.0,
                };
                let Some((lo, hi)) = distances(on, &hull) else {
                    // (no direction leads from a torus's axis to the nearest point of its circle)
                    assert!(matches!(on, Implicit::Torus { .. }) && i % 2 == 1, "{on:?}");
                    continue;
                };
                bounded += 1;
                for _ in 0..20 {
                    let shares: Vec<f64> = (0..6).map(|_| draw(1.0) + 0.5).collect();
                    let sum: f64 = shares.iter().sum();
                    let p = points.iter().zip(&shares).fold(Vec3::ZERO, |m, (p, s)| {
                        m + Vec3::new(p[0], p[1], p[2]) * (s / sum)
                    });
                    let d = on.signed_distance(p);
                    assert!(lo <= d && d <= hi, "{on:?} {p:?}: {d} outside {lo}..{hi}");
                }
            }
        }
        assert!(bounded >= 700, "{bounded} of 800 bounded");
    }

    #[test]
    fn a_point_comes_back_from_a_placement_not_quite_rigid() {
        // One row a part in 2.5e9 long, as a placement may be: over 10 m the transposed frame alone
        // is 8e-6 mm off, over 1000 km 0.8 mm.
        let (sin, cos) = (0.6, 0.8);
        let stand = Stand {
            frame: [
                [(1.0 + 4e-10) * cos, (1.0 + 4e-10) * sin, 0.0, 0.0],
                [-sin, cos, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [12.0, -7.0, 3.0, 1.0],
            ],
            shift: Vec3::ZERO,
            rounding: 0.0,
        };
        for (x, most) in [(1e4, 1e-11), (1e9, 1e-6)] {
            let p = Point3::new(x, 2.0, 3.0);
            let placed = Transform { m: stand.frame }.transform_point(p);
            let off = stand.back(placed).distance(p);
            assert!(off <= most, "{x}: {off}");
        }
    }

    #[test]
    fn two_cones_about_one_axis_are_as_far_apart_everywhere() {
        // Half-angle atan(1/2), the second's radius 1 mm more at every height: 1 / sqrt(1.25)
        // apart square to the surface, over a hull 10 mm across. Set 0.3 mm beside the axis, the
        // range is no wider than that costs.
        let cone = |x: f64, radius: f64| Implicit::Cone {
            origin: Vec3::new(x, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius,
            tan_angle: 0.5,
        };
        let hull = Hull {
            points: vec![[8.0, -5.0, 0.0], [8.0, 5.0, 0.0], [10.0, 0.0, 10.0]],
            lo: [8.0, -5.0, 0.0],
            hi: [10.0, 5.0, 10.0],
            widen: 0.0,
        };
        let apart = 1.0 / 1.25_f64.sqrt();
        let (lo, hi) = coaxial(&cone(0.0, 7.0), &cone(0.0, 8.0), &hull).unwrap();
        assert!(
            lo <= apart && apart <= hi && hi - lo < 1e-10,
            "{lo}..{hi}, {apart}"
        );
        let (lo, hi) = coaxial(&cone(0.3, 7.0), &cone(0.0, 8.0), &hull).unwrap();
        assert!(
            lo <= apart - 0.3 && apart + 0.3 <= hi && hi - lo < 2.5,
            "{lo}..{hi}"
        );
    }
}
