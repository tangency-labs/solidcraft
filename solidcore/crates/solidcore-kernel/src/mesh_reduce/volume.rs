//! One signed mesh-volume accumulation, also used by reconstruction.
//!
//! The rounded value retains reconstruction's original arithmetic and input order.
//! A requested enclosure uses the existing outward-rounded interval primitives,
//! including coordinate subtraction, so no sign follows from a guessed tolerance.

use crate::{blend::fillet_section::interval::Ivl, math::Vec3};

/// The signed volume a closed set of triangles encloses, summed about one origin, with its enclosure.
pub struct Volume {
    origin: Vec3,
    six: f64,
    enclosure: Option<Ivl>,
}

impl Volume {
    /// An empty sum about `origin`.
    pub fn new(origin: Vec3) -> Self {
        Self {
            origin,
            six: 0.,
            enclosure: None,
        }
    }

    pub(crate) fn certified(origin: Vec3) -> Self {
        Self {
            enclosure: Some(Ivl::from(0.)),
            ..Self::new(origin)
        }
    }

    /// Adds the triangle `a`, `b`, `c`: six times the signed volume of its tetrahedron with the origin.
    pub fn add(&mut self, [a, b, c]: [Vec3; 3]) {
        self.six += (a - self.origin).dot((b - self.origin).cross(c - self.origin));
        if let Some(sum) = &mut self.enclosure {
            let relative = |p: Vec3| {
                [
                    Ivl::from(p.x).sub_ulp(Ivl::from(self.origin.x)),
                    Ivl::from(p.y).sub_ulp(Ivl::from(self.origin.y)),
                    Ivl::from(p.z).sub_ulp(Ivl::from(self.origin.z)),
                ]
            };
            let [ax, ay, az] = relative(a);
            let [bx, by, bz] = relative(b);
            let [cx, cy, cz] = relative(c);
            let x = by.mul_ulp(cz).sub_ulp(bz.mul_ulp(cy));
            let y = bz.mul_ulp(cx).sub_ulp(bx.mul_ulp(cz));
            let z = bx.mul_ulp(cy).sub_ulp(by.mul_ulp(cx));
            *sum = sum.add_ulp(ax.mul_ulp(x).add_ulp(ay.mul_ulp(y)).add_ulp(az.mul_ulp(z)));
        }
    }

    /// The signed volume summed so far.
    pub fn value(&self) -> f64 {
        self.six / 6.
    }

    pub(crate) fn sign(&self) -> Option<core::cmp::Ordering> {
        let bound = self.enclosure?;
        if !bound.is_finite() {
            None
        } else if bound.lo > 0. {
            Some(core::cmp::Ordering::Greater)
        } else if bound.hi < 0. {
            Some(core::cmp::Ordering::Less)
        } else {
            None
        }
    }
}

/// How many times planar triangles wind round `q`: the exact solid angle each subtends, summed
/// and divided by a full sphere. About one inside a closed outward shell, nought outside; only
/// shells' nesting reads it, never a body's shape.
pub fn winding_number(triangles: impl IntoIterator<Item = [Vec3; 3]>, q: Vec3) -> f64 {
    let mut angle = 0.;
    for triangle in triangles {
        // A point on a triangle adds nothing: nesting is read at points off the shells.
        angle += triangle_solid_angle(triangle, q).unwrap_or(0.);
    }
    angle / (4. * std::f64::consts::PI)
}

/// The signed solid angle, in steradians, that the planar triangle `a b c` subtends at `q`:
/// positive when `q` lies behind the triangle's right-hand normal (inside a closed outward
/// shell), negative in front of it, within (-2π, 2π). A. van Oosterom, J. Strackee, "The Solid
/// Angle of a Plane Triangle", IEEE TBME 1983.
///
/// `None` when `q` lies on the closed triangle (in its plane, inside it, on its rim or at a
/// corner): the angle jumps there, and the caller decides what such contact means. A point in
/// the triangle's plane beside it sees it edge-on, and gets 0.
#[must_use]
pub fn triangle_solid_angle([a, b, c]: [Vec3; 3], q: Vec3) -> Option<f64> {
    let (a, b, c) = (a - q, b - q, c - q);
    let (la, lb, lc) = (a.length(), b.length(), c.length());
    let over = a.dot(b.cross(c));
    let under = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
    if over == 0. && under <= 0. {
        return None;
    }
    Some(2. * crate::math::det::atan2(over, under))
}
