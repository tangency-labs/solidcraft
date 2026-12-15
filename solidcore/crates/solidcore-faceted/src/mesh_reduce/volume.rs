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
/// the triangle's plane beside it sees it edge-on, and gets 0. Both are decided with exact
/// predicates on the coordinates as given, not from the rounded angle; past their range (a
/// coordinate that is not finite, or too large) the rounded angle is returned.
#[must_use]
pub fn triangle_solid_angle([a, b, c]: [Vec3; 3], q: Vec3) -> Option<f64> {
    match contact([a, b, c].map(Vec3::to_array), q.to_array()) {
        Some(Contact::On) => return None,
        Some(Contact::Beside) => return Some(0.),
        Some(Contact::Off) | None => {}
    }
    let (over, under) = solid_angle_terms([a - q, b - q, c - q]);
    Some(2. * crate::math::det::atan2(over, under))
}

/// The two terms of the van Oosterom and Strackee formula for the triangle `a b c` given
/// relative to the point it is seen from: `(over, under)`, with the solid angle
/// `2 atan2(over, under)`. `over` is the triple product, whose sign says which side of the
/// triangle's plane the point lies on. Callers that decide contact or that side their own way
/// ([`triangle_solid_angle`], the mesh repair's winding) share this one formula.
#[must_use]
pub fn solid_angle_terms([a, b, c]: [Vec3; 3]) -> (f64, f64) {
    let (la, lb, lc) = (a.length(), b.length(), c.length());
    let over = a.dot(b.cross(c));
    let under = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
    (over, under)
}

/// Where a point lies against a triangle's plane.
enum Contact {
    /// On the closed triangle.
    On,
    /// In the triangle's plane, beside it.
    Beside,
    /// Off the plane.
    Off,
}

/// Where `q` lies against the closed triangle `a b c`, decided exactly (`None` past the exact
/// predicates' range).
fn contact([a, b, c]: [[f64; 3]; 3], q: [f64; 3]) -> Option<Contact> {
    use super::collision::{orient2, orient3};
    if orient3(a, b, c, q)? != 0 {
        return Some(Contact::Off);
    }
    let on = |yes: bool| if yes { Contact::On } else { Contact::Beside };
    // In a view along an axis where the triangle keeps its area, its plane maps one to one, so
    // `q` is on the triangle when no edge has it strictly on its outer side.
    for axis in 0..3 {
        if orient2(a, b, c, axis)? != 0 {
            let sides = [
                orient2(a, b, q, axis)?,
                orient2(b, c, q, axis)?,
                orient2(c, a, q, axis)?,
            ];
            return Some(on(
                sides.iter().all(|s| *s >= 0) || sides.iter().all(|s| *s <= 0)
            ));
        }
    }
    // The triangle has no area: its corners lie on one line, or are one point. `q` is on it when
    // it lies on that line (no turn in any view) and within the corners' box.
    let Some(far) = [b, c].into_iter().find(|p| *p != a) else {
        return Some(on(q == a));
    };
    for axis in 0..3 {
        if orient2(a, far, q, axis)? != 0 {
            return Some(Contact::Beside);
        }
    }
    let boxed = q
        .iter()
        .zip(a)
        .zip(b)
        .zip(c)
        .all(|(((x, a), b), c)| a.min(b).min(c) <= *x && *x <= a.max(b).max(c));
    Some(on(boxed))
}
