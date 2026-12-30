//! The symmetries a shape can have: a mirror about a plane, and equal turns about an axis.
use std::f64::consts::TAU;

use cad_values::{Vec2, Vec3};

use crate::det;
use crate::path::rotate_about;
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// Largest number of sectors of a [`CircularAxis`].
pub const MAX_SECTORS: usize = 64;

/// How a copy of a plane figure lies against its original, wherever it is: turned, or mirrored and
/// turned. It takes a direction of the original to the copy's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CopyTurn {
    /// What the x and the y direction become, at right angles and of length one.
    x: Vec2,
    y: Vec2,
}

impl CopyTurn {
    /// The copy lies as its original does.
    pub const NONE: CopyTurn = CopyTurn {
        x: Vec2::X,
        y: Vec2::Y,
    };

    /// A copy turned by `angle` radians.
    #[must_use]
    pub fn turned(angle: f64) -> CopyTurn {
        let x = Vec2::from_angle(angle);
        CopyTurn { x, y: x.perp() }
    }

    /// A copy mirrored in the line through `a` and `b`; `None` where they are one point.
    #[must_use]
    pub fn mirrored(a: Vec2, b: Vec2) -> Option<CopyTurn> {
        let along = (b - a).normalized()?;
        let of = |v: Vec2| along * (2.0 * v.dot(along)) - v;
        Some(CopyTurn {
            x: of(Vec2::X),
            y: of(Vec2::Y),
        })
    }

    /// A copy that lies as `next` says against this one, against this one's original.
    #[must_use]
    pub fn then(self, next: CopyTurn) -> CopyTurn {
        CopyTurn {
            x: next.of(self.x),
            y: next.of(self.y),
        }
    }

    /// How the original lies against the copy.
    #[must_use]
    pub fn back(self) -> CopyTurn {
        CopyTurn {
            x: Vec2::new(self.x.x, self.y.x),
            y: Vec2::new(self.x.y, self.y.y),
        }
    }

    /// The direction `v` of the original as the copy has it, of the same length.
    #[must_use]
    pub fn of(self, v: Vec2) -> Vec2 {
        self.x * v.x + self.y * v.y
    }
}

/// The plane of the points `p` with `normal · p = offset`, `normal` of unit length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirrorPlane {
    normal: Vec3,
    offset: f64,
}

impl MirrorPlane {
    /// The plane with the given normal, made unit here, `offset` along it from the origin. `None`
    /// for a normal of no length, as [`Vec3Geom::normalized`] measures it (not finite, or not above
    /// [`crate::vec_geom::EPS`]), or an offset that is not finite.
    #[must_use]
    pub fn new(normal: Vec3, offset: f64) -> Option<Self> {
        let normal = normal.normalized()?;
        offset.is_finite().then_some(Self { normal, offset })
    }
    /// The plane through `point` with the given normal, made unit as in [`Self::new`].
    #[must_use]
    pub fn through(point: Vec3, normal: Vec3) -> Option<Self> {
        let normal = normal.normalized()?;
        Self::new(normal, normal.dot(point))
    }
    /// The unit normal.
    #[must_use]
    pub fn normal(&self) -> Vec3 {
        self.normal
    }
    /// How far the plane lies from the origin along its normal.
    #[must_use]
    pub fn offset(&self) -> f64 {
        self.offset
    }
    /// The signed distance of `p` from the plane, positive on the normal's side.
    #[must_use]
    pub fn height(&self, p: Vec3) -> f64 {
        self.normal.dot(p) - self.offset
    }
    /// The mirror image of a point.
    #[must_use]
    pub fn reflect(&self, p: Vec3) -> Vec3 {
        p - self.normal * (2.0 * self.height(p))
    }
    /// The mirror image of a direction or displacement.
    #[must_use]
    pub fn reflect_vector(&self, v: Vec3) -> Vec3 {
        v - self.normal * (2.0 * self.normal.dot(v))
    }
    /// The foot of a point on the plane.
    #[must_use]
    pub fn project(&self, p: Vec3) -> Vec3 {
        p - self.normal * self.height(p)
    }
    /// The part of a displacement along the plane. `None` when nothing is left of it, or it is not
    /// finite.
    #[must_use]
    pub fn along(&self, v: Vec3) -> Option<Vec3> {
        nonzero(v - self.normal * self.normal.dot(v))
    }
    /// The plane carried by a linear `map` of the coordinates; its normal keeps to the side its own
    /// image points to. `None` when the map flattens it: the images of two unit directions along
    /// the plane then span no normal that [`Self::new`] takes.
    #[must_use]
    pub fn mapped(&self, map: impl Fn(Vec3) -> Vec3) -> Option<Self> {
        let along = self.normal.any_perp();
        let normal = map(along).cross(map(self.normal.cross(along)));
        let side = normal.dot(map(self.normal));
        Self::through(
            map(self.normal * self.offset),
            if side < 0.0 { -normal } else { normal },
        )
    }
}

fn nonzero(v: Vec3) -> Option<Vec3> {
    (v.is_finite() && v.len() >= 1e-9).then_some(v)
}

/// An axis divided into `sectors` equal turns, right-handed about its direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CircularAxis {
    point: Vec3,
    direction: Vec3,
    sectors: usize,
}

impl CircularAxis {
    /// The axis through `point` along `direction`, made unit here, with 2 to [`MAX_SECTORS`]
    /// sectors. It keeps its point nearest the origin, so one axis has one description. `None` for
    /// another count, a direction of no length, as [`Vec3Geom::normalized`] measures it (not finite,
    /// or not above [`crate::vec_geom::EPS`]), or a point that is not finite.
    #[must_use]
    pub fn new(point: Vec3, direction: Vec3, sectors: usize) -> Option<Self> {
        let direction = direction.normalized()?;
        let point = point - direction * direction.dot(point);
        ((2..=MAX_SECTORS).contains(&sectors) && point.is_finite()).then_some(Self {
            point,
            direction,
            sectors,
        })
    }
    /// The parallel axis through `point`, with as many sectors.
    #[must_use]
    pub fn at(&self, point: Vec3) -> Self {
        Self {
            point: point - self.direction * self.direction.dot(point),
            ..*self
        }
    }
    /// The axis point nearest the origin.
    #[must_use]
    pub fn point(&self) -> Vec3 {
        self.point
    }
    /// The unit direction.
    #[must_use]
    pub fn direction(&self) -> Vec3 {
        self.direction
    }
    /// The number of sectors.
    #[must_use]
    pub fn sectors(&self) -> usize {
        self.sectors
    }
    /// The angle of `p` about the axis, from a direction that is the same for every point.
    #[must_use]
    pub fn angle(&self, p: Vec3) -> f64 {
        let (x, r) = (self.direction.any_perp(), p - self.point);
        det::atan2(r.dot(self.direction.cross(x)), r.dot(x))
    }
    /// `p` turned by `steps` sectors about the line through `about` along the direction.
    fn turned(&self, about: Vec3, p: Vec3, steps: usize) -> Vec3 {
        let angle = TAU * steps as f64 / self.sectors as f64;
        rotate_about(p, about, self.direction, angle)
    }
    /// The foot of a point on the axis.
    fn project(&self, p: Vec3) -> Vec3 {
        self.point + self.direction * self.direction.dot(p - self.point)
    }
}

/// A symmetry as the map that carries each part of a shape onto the next: `order` steps of it bring
/// everything back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SymmetryMap {
    /// The mirror about a plane, of order 2. It reverses the sense of turning.
    Mirror(MirrorPlane),
    /// The turn by one sector about an axis, of order `sectors`.
    Circular(CircularAxis),
}

impl SymmetryMap {
    /// How many steps bring everything back.
    #[must_use]
    pub fn order(&self) -> usize {
        match self {
            Self::Mirror(_) => 2,
            Self::Circular(axis) => axis.sectors,
        }
    }
    /// A point after `steps` steps; `order` steps return `p` itself.
    #[must_use]
    pub fn point(&self, p: Vec3, steps: usize) -> Vec3 {
        match (self, steps % self.order()) {
            (_, 0) => p,
            (Self::Mirror(plane), _) => plane.reflect(p),
            (Self::Circular(axis), k) => axis.turned(axis.point, p, k),
        }
    }
    /// A direction or displacement after `steps` steps.
    #[must_use]
    pub fn vector(&self, v: Vec3, steps: usize) -> Vec3 {
        match (self, steps % self.order()) {
            (_, 0) => v,
            (Self::Mirror(plane), _) => plane.reflect_vector(v),
            (Self::Circular(axis), k) => axis.turned(Vec3::ZERO, v, k),
        }
    }
    /// The point nearest `p` that the symmetry leaves where it is: its foot on the plane or the axis.
    #[must_use]
    pub fn project(&self, p: Vec3) -> Vec3 {
        match self {
            Self::Mirror(plane) => plane.project(p),
            Self::Circular(axis) => axis.project(p),
        }
    }
    /// The part of a displacement the symmetry leaves as it is: along the plane or the axis. `None`
    /// when nothing is left of it, or it is not finite.
    #[must_use]
    pub fn along(&self, v: Vec3) -> Option<Vec3> {
        match self {
            Self::Mirror(plane) => plane.along(v),
            Self::Circular(axis) => nonzero(axis.direction * axis.direction.dot(v)),
        }
    }
    /// The distance of `p` from the plane or the axis.
    #[must_use]
    pub fn distance(&self, p: Vec3) -> f64 {
        match self {
            Self::Mirror(plane) => plane.height(p).abs(),
            Self::Circular(axis) => p.dist(axis.project(p)),
        }
    }
    /// The mean of copies of one point, each given with the steps that lead to it. `None` without
    /// copies.
    #[must_use]
    pub fn mean(&self, copies: impl IntoIterator<Item = (usize, Vec3)>) -> Option<Vec3> {
        let (mut sum, mut count) = (Vec3::ZERO, 0_usize);
        for (steps, p) in copies {
            sum += self.point(p, self.order() - steps % self.order());
            count += 1;
        }
        (count > 0).then(|| sum / count as f64)
    }
    /// The plane or the axis carried by a linear `map` of the coordinates. `None` when the map
    /// flattens it: a plane as in [`MirrorPlane::mapped`], an axis when the image of its direction
    /// is none that [`CircularAxis::new`] takes.
    #[must_use]
    pub fn mapped(&self, map: impl Fn(Vec3) -> Vec3) -> Option<Self> {
        match self {
            Self::Mirror(plane) => plane.mapped(map).map(Self::Mirror),
            Self::Circular(axis) => {
                CircularAxis::new(map(axis.point), map(axis.direction), axis.sectors)
                    .map(Self::Circular)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter turn takes x to y. Across the line at 45 degrees x and y change places, and one
    /// after the other they mirror in the y axis. Back again, everything is as it was.
    #[test]
    fn a_copy_is_turned_and_mirrored() {
        let near = |a: Vec2, b: Vec2| assert!(a.dist(b) < 1e-14, "{a:?} {b:?}");
        let v = Vec2::new(3.0, 5.0);
        let quarter = CopyTurn::turned(std::f64::consts::FRAC_PI_2);
        near(quarter.of(v), Vec2::new(-5.0, 3.0));
        let across = CopyTurn::mirrored(Vec2::new(2.0, 1.0), Vec2::new(4.0, 3.0)).unwrap();
        near(across.of(v), Vec2::new(5.0, 3.0));
        let both = across.then(quarter);
        near(both.of(v), Vec2::new(-3.0, 5.0));
        near(both.of(v), quarter.of(across.of(v)));
        for copy in [CopyTurn::NONE, quarter, across, both] {
            near(copy.back().of(copy.of(v)), v);
            near(copy.then(copy.back()).of(v), v);
        }
        assert_eq!(CopyTurn::NONE.of(v), v);
        assert_eq!(CopyTurn::mirrored(v, v), None);
    }

    /// About z = 2, looked at from below: heights change sides, images do not.
    #[test]
    fn a_mirror_reflects_and_projects() {
        let plane =
            MirrorPlane::through(Vec3::new(7.0, 0.0, 2.0), Vec3::new(0.0, 0.0, -3.0)).unwrap();
        assert_eq!((plane.normal(), plane.offset()), (-Vec3::Z, -2.0));
        let p = Vec3::new(1.0, 2.0, 5.0);
        assert_eq!(
            (plane.height(p), plane.reflect(p), plane.project(p)),
            (-3.0, Vec3::new(1.0, 2.0, -1.0), Vec3::new(1.0, 2.0, 2.0))
        );
        assert_eq!(
            (plane.reflect_vector(p), plane.along(p)),
            (Vec3::new(1.0, 2.0, -5.0), Some(Vec3::new(1.0, 2.0, 0.0)))
        );
        for v in [Vec3::Z, Vec3::new(1e-10, 0.0, 4.0), Vec3::X * f64::NAN] {
            assert_eq!(plane.along(v), None);
        }
        assert_eq!(MirrorPlane::new(Vec3::ZERO, 0.0), None);
        assert_eq!(MirrorPlane::new(Vec3::X, f64::NAN), None);
        assert_eq!(
            MirrorPlane::through(Vec3::new(f64::INFINITY, 0.0, 0.0), Vec3::X),
            None
        );
    }

    /// x + y = 2 scaled by 3 is x + y = 6; x = 1 under (2x, y, -z) is x = 2, still facing +X.
    #[test]
    fn a_plane_follows_a_linear_map() {
        let mapped = |normal, offset, map: fn(Vec3) -> Vec3| {
            let plane = MirrorPlane::new(normal, offset)?.mapped(map)?;
            Some((plane.normal(), plane.offset()))
        };
        let diagonal = Vec3::new(1.0, 1.0, 0.0) / 2.0_f64.sqrt();
        let (normal, offset) = mapped(diagonal, 2.0_f64.sqrt(), |v| v * 3.0).unwrap();
        assert!(normal.dist(diagonal) < 1e-15 && (offset - 18.0_f64.sqrt()).abs() < 1e-12);
        assert_eq!(
            mapped(Vec3::X, 1.0, |v| Vec3::new(2.0 * v.x, v.y, -v.z)),
            Some((Vec3::X, 2.0))
        );
        assert_eq!(mapped(Vec3::X, 1.0, |v| Vec3::new(v.x, 0.0, v.z)), None);
    }

    /// Quarter turns about the line x = 5, y = 0.
    #[test]
    fn a_circular_axis_turns_and_projects() {
        let axis =
            CircularAxis::new(Vec3::new(5.0, 0.0, 7.0), Vec3::new(0.0, 0.0, 2.0), 4).unwrap();
        assert_eq!(
            (axis.point(), axis.direction(), axis.sectors()),
            (Vec3::new(5.0, 0.0, 0.0), Vec3::Z, 4)
        );
        let map = SymmetryMap::Circular(axis);
        let p = Vec3::new(6.0, 0.0, 1.0);
        for (steps, turned) in [
            (1, Vec3::new(5.0, 1.0, 1.0)),
            (2, Vec3::new(4.0, 0.0, 1.0)),
            (7, Vec3::new(5.0, -1.0, 1.0)),
        ] {
            assert!(map.point(p, steps).dist(turned) < 1e-14, "{steps}");
        }
        assert_eq!((map.order(), map.point(p, 4)), (4, p));
        // (5, 1, 1) is one step on from p, (4, 0, 4) is two steps on from (6, 0, 4).
        let mean = map
            .mean([(1, Vec3::new(5.0, 1.0, 1.0)), (2, Vec3::new(4.0, 0.0, 4.0))])
            .unwrap();
        assert!(mean.dist(Vec3::new(6.0, 0.0, 2.5)) < 1e-14);
        assert_eq!(map.mean([]), None);
        assert!(
            map.vector(Vec3::new(1.0, 0.0, 3.0), 3)
                .dist(Vec3::new(0.0, -1.0, 3.0))
                < 1e-14
        );
        let q = Vec3::new(8.0, 4.0, -2.0);
        assert_eq!(
            (map.project(q), map.distance(q)),
            (Vec3::new(5.0, 0.0, -2.0), 5.0)
        );
        assert_eq!(
            (map.along(q), map.along(Vec3::X)),
            (Some(Vec3::new(0.0, 0.0, -2.0)), None)
        );
        let beside = CircularAxis::new(q, Vec3::Z, 4).unwrap();
        assert_eq!(axis.at(q), beside);
        let quarter = (axis.angle(map.point(p, 1)) - axis.angle(p)).rem_euclid(TAU);
        assert!((quarter - TAU / 4.0).abs() < 1e-14);
        for (point, direction, sectors) in [
            (Vec3::ZERO, Vec3::Z, 1),
            (Vec3::ZERO, Vec3::Z, 65),
            (Vec3::ZERO, Vec3::ZERO, 4),
        ] {
            assert_eq!(CircularAxis::new(point, direction, sectors), None);
        }
        assert_eq!(
            CircularAxis::new(Vec3::new(f64::NAN, 0.0, 0.0), Vec3::Z, 4),
            None
        );
        let doubled = CircularAxis::new(Vec3::X * 10.0, Vec3::Z, 4).map(SymmetryMap::Circular);
        assert_eq!(
            (
                map.mapped(|v| v * 2.0),
                map.mapped(|v| Vec3::new(v.x, v.y, 0.0))
            ),
            (doubled, None)
        );
    }

    /// x = 2: a mirror returns after two steps, for points and displacements.
    #[test]
    fn a_mirror_is_a_map_of_order_two() {
        let plane = MirrorPlane::new(Vec3::X, 2.0).unwrap();
        let (map, p) = (SymmetryMap::Mirror(plane), Vec3::new(5.0, 1.0, 0.0));
        assert_eq!(
            (map.order(), map.distance(p), map.project(p)),
            (2, 3.0, Vec3::new(2.0, 1.0, 0.0))
        );
        assert_eq!(
            (map.point(p, 1), map.point(p, 2)),
            (Vec3::new(-1.0, 1.0, 0.0), p)
        );
        assert_eq!(
            (map.vector(p, 3), map.vector(p, 4)),
            (Vec3::new(-5.0, 1.0, 0.0), p)
        );
        assert_eq!(
            map.mapped(|v| v * 2.0),
            MirrorPlane::new(Vec3::X, 4.0).map(SymmetryMap::Mirror)
        );
    }
}
