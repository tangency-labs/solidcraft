//! Where a point of a face lies in an image laid on it: the image's directions on the face, a
//! projection along a fixed direction, a plane's and a cylinder's maps in a few products, and spheres
//! a face's surface is known not to enter.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // `!(x > y)`: a NaN must take the refusing branch

use std::sync::RwLock;

use crate::det;
use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// The way an unturned image's width runs on a face whose outward normal is `n`, so that it reads
/// upright seen from outside: on a face nearer level than upright (a top or a bottom), along
/// world X as the face lies, so a top seen from above reads as a page on the desk; on a steeper
/// one, level (square to world Z) and to the right, so its height runs up the face. The two meet
/// at 45°. `None` for a normal of no length.
#[must_use]
pub fn upright(n: Vec3) -> Option<Vec3> {
    let z = Vec3::new(0.0, 0.0, 1.0);
    if n.dot(z).abs() > std::f64::consts::FRAC_1_SQRT_2 {
        let x = Vec3::new(1.0, 0.0, 0.0);
        (x - n * x.dot(n)).normalized()
    } else {
        z.cross(n).normalized()
    }
}

/// The angle (radians) an image whose x runs along `x` on a face of unit normal `n` is turned by
/// so that it lies as [`upright`] lays it, turned by `angle` more. `None` where `n` has no upright.
#[must_use]
pub fn upright_angle(n: Vec3, x: Vec3, angle: f64) -> Option<f64> {
    let want = upright(n)?;
    let want = want * det::cos(angle) + n.cross(want) * det::sin(angle);
    Some(angle + det::atan2(n.dot(x.cross(want)), x.dot(want)))
}

/// Where a drawn line puts an image: its middle is the image's centre, its length the image's
/// width, and from its start to its end is the way the width runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnLine {
    /// The line's middle.
    pub middle: Vec3,
    /// Its length.
    pub length: f64,
    /// Its unit direction, from its start to its end.
    pub direction: Vec3,
}

impl DrawnLine {
    /// The line from `a` to `b`. `None` for one of no length or not finite.
    #[must_use]
    pub fn new(a: Vec3, b: Vec3) -> Option<DrawnLine> {
        let (d, length) = (b - a, (b - a).len());
        let direction = d.normalized().filter(|_| length.is_finite())?;
        Some(DrawnLine {
            middle: a + d * 0.5,
            length,
            direction,
        })
    }

    /// The angle (radians, counter-clockwise about the unit normal `n`) from the direction `x`,
    /// square to `n`, to the line as seen along `n`. `None` for a line that runs along `n`, within
    /// a thousandth of a radian: seen so, it has no direction.
    #[must_use]
    pub fn angle_from(&self, n: Vec3, x: Vec3) -> Option<f64> {
        let d = self.direction;
        let (along, across) = (x.dot(d), n.dot(x.cross(d)));
        (along * along + across * across > 1e-6).then(|| det::atan2(across, along))
    }
}

/// The direction `normal` or its opposite, whichever leans the way `facing` does: the side of a
/// sketch an image drawn in it is seen from.
#[must_use]
pub fn leaning(normal: Vec3, facing: Vec3) -> Vec3 {
    if normal.dot(facing) < 0.0 {
        normal * -1.0
    } else {
        normal
    }
}

/// How a surface's parameters face against its outward normal `normal` at a point where its
/// derivatives are `su` and `sv`: positive where `su × sv` points outward, negative where inward.
#[must_use]
pub fn parameter_facing(su: Vec3, sv: Vec3, normal: Vec3) -> f64 {
    su.cross(sv).dot(normal)
}

/// Two unit directions square to the unit normal `n` and to each other, `n`, `t1`, `t2` turning
/// right-handed. `None` for a normal of no length.
#[must_use]
pub fn tangent_axes(n: Vec3) -> Option<(Vec3, Vec3)> {
    let off = if n.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let t1 = n.cross(off).normalized()?;
    Some((t1, n.cross(t1)))
}

/// Whether `p` lies within `reach` of `q`.
#[must_use]
pub fn within(p: Vec3, q: Vec3, reach: f64) -> bool {
    (p - q).dot(p - q).sqrt() <= reach
}

/// The direction along a face at `centre` (unit normal `n`) in which the image point moves along
/// x alone, where `at` gives the image point of a point of the face: worked out from how it moves
/// along two directions a step `h` long. `None` where `at` gives the centre no image point or the
/// image does not move with the face there.
pub fn x_direction(
    centre: Vec3,
    n: Vec3,
    h: f64,
    at: impl Fn(Vec3) -> Option<[f64; 2]>,
) -> Option<Vec3> {
    let (t1, t2) = tangent_axes(n)?;
    let (o, a, b) = (at(centre)?, at(centre + t1 * h)?, at(centre + t2 * h)?);
    let (j1, j2) = (
        [(a[0] - o[0]) / h, (a[1] - o[1]) / h],
        [(b[0] - o[0]) / h, (b[1] - o[1]) / h],
    );
    let det = j1[0] * j2[1] - j2[0] * j1[1];
    if !(det.abs() > 1e-12) {
        return None;
    }
    // The step (s, t) along (t1, t2) whose image step is along x alone: j1 s + j2 t = (1, 0).
    let (s, t) = (j2[1] / det, -j1[1] / det);
    (t1 * s + t2 * t).normalized()
}

/// An image laid along a fixed direction, as a projector: its centre, its x and y, the direction
/// it is laid along, and the sign that turns the surface's own normal (`su × sv`) outward. Only
/// the part of a face that faces the projector takes the image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projector {
    origin: Vec3,
    x: Vec3,
    y: Vec3,
    normal: Vec3,
    outward: f64,
}

impl Projector {
    /// The projector along the unit outward `normal` at `origin`, where the surface's derivatives
    /// are `su` and `sv`: its x along `su` as the face lies (along `sv × normal` where `su` runs
    /// along the normal). `None` where neither gives a direction along the face.
    #[must_use]
    pub fn new(origin: Vec3, su: Vec3, sv: Vec3, normal: Vec3) -> Option<Projector> {
        let x = (su - normal * su.dot(normal))
            .normalized()
            .or_else(|| sv.cross(normal).normalized())?;
        let outward = if parameter_facing(su, sv, normal) < 0.0 {
            -1.0
        } else {
            1.0
        };
        Some(Projector {
            origin,
            x,
            y: normal.cross(x),
            normal,
            outward,
        })
    }

    /// The image point of `p`, a point of the surface whose derivatives there are `su` and `sv`:
    /// `None` where the surface faces away from the projector.
    #[must_use]
    pub fn image_xy(&self, p: Vec3, su: Vec3, sv: Vec3) -> Option<[f64; 2]> {
        if self.outward * parameter_facing(su, sv, self.normal) <= 0.0 {
            return None;
        }
        let d = p - self.origin;
        Some([d.dot(self.x), d.dot(self.y)])
    }
}

/// A plane's map into an image, which is affine (a chart that keeps lengths, or a projection along
/// a fixed direction): a point on the plane, its unit normal, two unit directions along it, and
/// the image points of the point and of a millimetre along each direction from it. Through the
/// surface, each image point asks for the nearest point of the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaneImage {
    origin: Vec3,
    normal: Vec3,
    e1: Vec3,
    e2: Vec3,
    xy: [f64; 2],
    d1: [f64; 2],
    d2: [f64; 2],
}

impl PlaneImage {
    /// The map of the plane through `point` with unit normal `normal`, worked out round `near` (a
    /// point on it) from `at`, which gives the image point of a point of the plane. `None` where
    /// `at` gives none there.
    pub fn new(
        point: Vec3,
        normal: Vec3,
        near: Vec3,
        at: impl Fn(Vec3) -> Option<[f64; 2]>,
    ) -> Option<PlaneImage> {
        let (e1, e2) = tangent_axes(normal)?;
        let o = point + e1 * (near - point).dot(e1) + e2 * (near - point).dot(e2);
        let (xy, x1, x2) = (at(o)?, at(o + e1)?, at(o + e2)?);
        Some(PlaneImage {
            origin: o,
            normal,
            e1,
            e2,
            xy,
            d1: [x1[0] - xy[0], x1[1] - xy[1]],
            d2: [x2[0] - xy[0], x2[1] - xy[1]],
        })
    }

    /// The image point of `p`, which must lie within `reach` of the plane; `None` for one farther
    /// off, or where the map gives no finite point.
    #[must_use]
    pub fn image_xy(&self, p: Vec3, reach: f64) -> Option<[f64; 2]> {
        let d = p - self.origin;
        if !(d.dot(self.normal).abs() <= reach) {
            return None;
        }
        let (s, t) = (d.dot(self.e1), d.dot(self.e2));
        let xy = [
            self.xy[0] + s * self.d1[0] + t * self.d2[0],
            self.xy[1] + s * self.d1[1] + t * self.d2[1],
        ];
        (xy[0].is_finite() && xy[1].is_finite()).then_some(xy)
    }
}

/// The map into an image laid on a plane or rolled round a cylinder, lengths kept: from the image's
/// centre on the face, the face's unit normal there and the unit direction the image's x runs. It asks
/// nothing of the surface, so a kernel may call it in the middle of its own work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RolledImage {
    centre: Vec3,
    x: Vec3,
    y: Vec3,
    round: Option<Round>,
}

/// The cylinder a [`RolledImage`] is rolled round.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Round {
    /// The point of the axis level with the centre.
    middle: Vec3,
    axis: Vec3,
    /// The unit direction from it to the centre, and the way round from there about the axis.
    out: Vec3,
    way: Vec3,
    radius: f64,
}

impl RolledImage {
    /// The map round `centre`, `cylinder` a point of its axis and its unit axis, or `None` for a
    /// plane. `None` where the centre is on the axis.
    #[must_use]
    pub fn new(
        centre: Vec3,
        normal: Vec3,
        x: Vec3,
        cylinder: Option<(Vec3, Vec3)>,
    ) -> Option<RolledImage> {
        let round = match cylinder {
            None => None,
            Some((point, axis)) => {
                let middle = point + axis * (centre - point).dot(axis);
                let out = (centre - middle).normalized()?;
                Some(Round {
                    middle,
                    axis,
                    out,
                    way: axis.cross(out),
                    radius: (centre - middle).len(),
                })
            }
        };
        Some(RolledImage {
            centre,
            x,
            y: normal.cross(x),
            round,
        })
    }

    /// The image point of `p`, a point of the face: x to the right and y up from the image's centre.
    #[must_use]
    pub fn image_xy(&self, p: Vec3) -> [f64; 2] {
        let along = match &self.round {
            None => p - self.centre,
            Some(r) => {
                let d = p - r.middle;
                let turn = det::atan2(d.dot(r.way), d.dot(r.out));
                r.way * (r.radius * turn) + r.axis * d.dot(r.axis)
            }
        };
        [along.dot(self.x), along.dot(self.y)]
    }
}

/// The most spheres [`ClearSpheres`] keeps.
const MOST_CLEAR: usize = 1024;

/// Spheres a surface does not enter: round a point found off it, as wide as it is far from it. A
/// point well inside a sphere already found is off the surface at once, without looking for its
/// nearest point again. Shared between threads.
#[derive(Debug, Default)]
pub struct ClearSpheres(RwLock<Vec<(Vec3, f64)>>);

impl ClearSpheres {
    /// Whether `p` is in a sphere found before, farther than `reach` from the surface.
    #[must_use]
    pub fn holds(&self, p: Vec3, reach: f64) -> bool {
        self.0.read().is_ok_and(|found| {
            found
                .iter()
                .any(|(c, r)| *r > reach && (p - *c).dot(p - *c) < (r - reach) * (r - reach))
        })
    }

    /// Keeps the sphere round `p`, whose nearest point of the surface is `nearest`.
    pub fn add(&self, p: Vec3, nearest: Vec3) {
        if let Ok(mut found) = self.0.write()
            && found.len() < MOST_CLEAR
        {
            found.push((p, (p - nearest).dot(p - nearest).sqrt()));
        }
    }
}

/// The scale that makes a whole number of `iw` × `ih` tiles of an image go once round a face,
/// given the image step of one turn round it (`turn`): 1 when the face does not close round, or
/// the turn runs aslant the image (no whole number of tiles meets itself there).
#[must_use]
pub fn tiles_round(turn: Option<[f64; 2]>, iw: f64, ih: f64) -> f64 {
    let Some([tx, ty]) = turn else { return 1.0 };
    let len = det::hypot(tx, ty);
    // Square to the image within a millionth of a radian.
    let tile = if ty.abs() <= 1e-6 * len {
        iw
    } else if tx.abs() <= 1e-6 * len {
        ih
    } else {
        return 1.0;
    };
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !(positive(len) && positive(tile)) {
        return 1.0;
    }
    len / ((len / tile).round().max(1.0) * tile)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// On a top an unturned image's width runs along X; on a side, level and to the right.
    #[test]
    fn an_unturned_image_runs_upright() {
        assert_eq!(upright(v(0.0, 0.0, 1.0)), Some(v(1.0, 0.0, 0.0)));
        assert_eq!(upright(v(0.0, -1.0, 0.0)), Some(v(1.0, 0.0, 0.0)));
        assert_eq!(upright(v(0.0, 0.0, 0.0)), None);
        // x along Y on a top is turned a quarter back to X.
        let turned = upright_angle(v(0.0, 0.0, 1.0), v(0.0, 1.0, 0.0), 0.0).unwrap();
        assert!(
            (turned + std::f64::consts::FRAC_PI_2).abs() < 1e-12,
            "{turned}"
        );
    }

    /// A plane's map, worked out once, gives what the map through the surface gives.
    #[test]
    fn a_plane_maps_as_through_its_surface() {
        let n = v(0.0, 0.0, 1.0);
        let at = |p: Vec3| Some([2.0 * p.x + 1.0, -p.y]);
        let plane = PlaneImage::new(v(0.0, 0.0, 3.0), n, v(5.0, 5.0, 3.0), at).unwrap();
        let xy = plane.image_xy(v(1.0, 2.0, 3.0), 1e-9).unwrap();
        assert!(
            (xy[0] - 3.0).abs() < 1e-12 && (xy[1] + 2.0).abs() < 1e-12,
            "{xy:?}"
        );
        assert_eq!(plane.image_xy(v(1.0, 2.0, 4.0), 0.5), None);
        let x = x_direction(v(0.0, 0.0, 3.0), n, 1e-3, at).unwrap();
        assert!((x.x - 1.0).abs() < 1e-9, "{x:?}");
    }

    /// A projector takes only the part of a face that faces it.
    #[test]
    fn a_projector_takes_what_faces_it() {
        let (su, sv) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
        let pr = Projector::new(v(0.0, 0.0, 0.0), su, sv, v(0.0, 0.0, 1.0)).unwrap();
        assert_eq!(pr.image_xy(v(2.0, 3.0, 1.0), su, sv), Some([2.0, 3.0]));
        assert_eq!(pr.image_xy(v(2.0, 3.0, 1.0), sv, su), None);
    }

    /// A point inside a sphere found off the surface is off it; one near its rim is not.
    #[test]
    fn clear_spheres_hold_what_is_off_the_surface() {
        let clear = ClearSpheres::default();
        clear.add(v(0.0, 0.0, 10.0), v(0.0, 0.0, 0.0));
        assert!(clear.holds(v(1.0, 0.0, 10.0), 1.0));
        assert!(!clear.holds(v(0.0, 0.0, 0.5), 1.0));
        assert!(within(v(0.0, 0.0, 1.0), v(0.0, 0.0, 0.0), 1.0));
    }

    /// Rolled round a cylinder of radius 10 about z, a quarter turn is 5 pi mm along the image; on a
    /// plane the map is the plane's own directions.
    #[test]
    fn an_image_rolls_round_a_cylinder() {
        let (z, x) = (v(0.0, 0.0, 1.0), v(1.0, 0.0, 0.0));
        let axis = Some((v(0.0, 0.0, -4.0), z));
        // at (10, 0, 1) seen from outside, right is +Y and up is +Z
        let out = RolledImage::new(v(10.0, 0.0, 1.0), x, v(0.0, 1.0, 0.0), axis).unwrap();
        let [a, b] = out.image_xy(v(0.0, 10.0, 4.0));
        assert!((a - 5.0 * std::f64::consts::PI).abs() < 1e-12 && (b - 3.0).abs() < 1e-12);
        // the same place on a bore's wall is seen from the axis: right is -Y
        let bore = RolledImage::new(v(10.0, 0.0, 1.0), x * -1.0, v(0.0, -1.0, 0.0), axis).unwrap();
        let [a, b] = bore.image_xy(v(0.0, 10.0, 4.0));
        assert!((a + 5.0 * std::f64::consts::PI).abs() < 1e-12 && (b - 3.0).abs() < 1e-12);
        let flat = RolledImage::new(v(1.0, 2.0, 3.0), z, x, None).unwrap();
        assert_eq!(flat.image_xy(v(4.0, 1.0, 3.0)), [3.0, -1.0]);
        assert_eq!(RolledImage::new(v(0.0, 0.0, 1.0), x, x, axis), None);
    }

    /// A whole number of tiles goes round; aslant, none is fitted.
    #[test]
    fn tiles_fit_round_a_whole_number_of_times() {
        let fit = tiles_round(Some([100.0, 0.0]), 15.0, 7.5);
        assert!(((100.0 / (15.0 * fit)) - 7.0).abs() < 1e-9, "{fit}");
        assert_eq!(tiles_round(Some([3.0, 4.0]), 15.0, 7.5), 1.0);
        assert_eq!(tiles_round(None, 15.0, 7.5), 1.0);
    }

    /// A drawn line's middle, length and direction, and its angle on a face it is drawn over: the
    /// part of it along the normal does not count, and one along the normal has no angle.
    #[test]
    fn a_drawn_line_places_an_image() {
        let (n, x) = (v(0.0, 0.0, 1.0), v(1.0, 0.0, 0.0));
        let l = DrawnLine::new(v(2.0, 1.0, 5.0), v(2.0, 7.0, 5.0)).unwrap();
        assert_eq!((l.middle, l.length), (v(2.0, 4.0, 5.0), 6.0));
        let quarter = std::f64::consts::FRAC_PI_2;
        assert!((l.angle_from(n, x).unwrap() - quarter).abs() < 1e-12);
        // Seen from below, the same line is turned the other way.
        assert!((l.angle_from(v(0.0, 0.0, -1.0), x).unwrap() + quarter).abs() < 1e-12);
        let tilted = DrawnLine::new(v(0.0, 0.0, 0.0), v(3.0, 3.0, 4.0)).unwrap();
        assert!((tilted.angle_from(n, x).unwrap() - quarter / 2.0).abs() < 1e-12);
        let upright = DrawnLine::new(v(0.0, 0.0, 0.0), v(0.0, 0.0, 4.0)).unwrap();
        assert_eq!(upright.angle_from(n, x), None);
        assert_eq!(DrawnLine::new(n, n), None);
        assert_eq!(leaning(n, v(3.0, 0.0, -1.0)), v(0.0, 0.0, -1.0));
        assert_eq!(leaning(n, v(3.0, 0.0, 1.0)), n);
        assert_eq!(DrawnLine::new(n, v(f64::INFINITY, 0.0, 0.0)), None);
    }
}
