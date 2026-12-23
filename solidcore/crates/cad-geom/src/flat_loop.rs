//! Closed loops of curves that lie in a plane: the plane, proved from the curves' own data, and
//! which loops bound one flat face together (an outline and the holes in it).

use cad_values::Vec3;
use cad_values::brep::{Curve, Frame, Surface};

use crate::vec_geom::Vec3Geom;

/// A closed loop that lies in a plane.
#[derive(Clone, Debug)]
pub struct FlatLoop {
    /// Points along its curves, in the loop's order.
    points: Vec<Vec3>,
    /// The points' mean.
    mean: Vec3,
    /// The plane's unit normal, about which the loop runs counter-clockwise.
    normal: Vec3,
    /// How far the loop may lie from its plane.
    tol: f64,
}

impl FlatLoop {
    /// The loop of `curves` through `points` (points along the curves, in the loop's order) when
    /// it certainly lies in one plane within `tol`, `None` otherwise. The plane goes through the
    /// points' mean, its normal the loop's area vector; each curve is then certified
    /// conservatively: a line by its ends, a polyline or spline by its control points (the curve
    /// lies in their convex hull, weights positive), a circle or ellipse by its centre and how
    /// far its axes tilt out of the plane, a traced intersection only when one of its two
    /// surfaces is a plane that the loop's points lie on. Points alone are never trusted: a
    /// spline can bulge out of the plane between them.
    #[must_use]
    pub fn through(points: Vec<Vec3>, curves: &[&Curve], tol: f64) -> Option<Self> {
        let mean =
            points.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / points.len().max(1) as f64);
        let normal = area_vector(&points, mean).normalized()?;
        lies_flat(curves, &points, mean, normal, tol).then_some(Self {
            points,
            mean,
            normal,
            tol,
        })
    }

    /// How far the loop may lie from its plane, as [`through`](Self::through) was given it.
    #[must_use]
    pub fn tolerance(&self) -> f64 {
        self.tol
    }

    /// The loop's plane, its natural normal the one the loop runs counter-clockwise about.
    #[must_use]
    pub fn surface(&self) -> Option<Surface> {
        let n = self.normal;
        let t = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let u = (t - n * t.dot(n)).normalized()?;
        let arr = |p: Vec3| [p.x, p.y, p.z];
        Some(Surface::Plane {
            origin: arr(self.mean),
            u_axis: arr(u),
            v_axis: arr(n.cross(u)),
        })
    }
}

/// A flat loop with what tells which loops lie in it.
#[derive(Clone, Debug)]
pub struct LoopOutline<'a> {
    /// The loop.
    pub flat: FlatLoop,
    /// Its curves.
    pub curves: Vec<&'a Curve>,
    /// The loop drawn as a polygon, in the loop's order ([`draw`]).
    pub drawn: Vec<Vec3>,
}

/// The part of a curve that `point` runs along, `t` from 0 to 1, as a polygon that stays within
/// about 10⁻⁵ of the curve's own size of it; its end is left out. `None` where the curve gives no
/// point.
///
/// Sixteen pieces are halved until the curve's middle in each is that near the chord's, at most
/// ten times.
#[must_use]
pub fn draw(point: &mut dyn FnMut(f64) -> Option<Vec3>) -> Option<Vec<Vec3>> {
    const PIECES: u32 = 16;
    const HALVINGS: u32 = 10;
    let mut coarse = Vec::new();
    for k in 0..=PIECES {
        let t = f64::from(k) / f64::from(PIECES);
        coarse.push((t, point(t)?));
    }
    let (_, first) = *coarse.first()?;
    let (low, high) = coarse
        .iter()
        .fold((first, first), |(l, h), (_, p)| (l.min(*p), h.max(*p)));
    let near = (high - low).len() * 1e-5;
    let mut out = Vec::new();
    for (&a, &z) in coarse.iter().zip(coarse.iter().skip(1)) {
        let mut left = vec![(a, z, 0)];
        while let Some((a, z, depth)) = left.pop() {
            let t = (a.0 + z.0) * 0.5;
            let middle = (t, point(t)?);
            if depth >= HALVINGS || (middle.1 - (a.1 + z.1) * 0.5).len() <= near {
                out.push(a.1);
            } else {
                left.push((middle, z, depth + 1));
                left.push((a, middle, depth + 1));
            }
        }
    }
    Some(out)
}

/// A polygon in the coordinates of its loop's plane.
struct Polygon {
    corners: Vec<[f64; 2]>,
}

impl Polygon {
    fn sides(&self) -> impl Iterator<Item = ([f64; 2], [f64; 2])> + '_ {
        let next = self.corners.iter().cycle().skip(1);
        self.corners.iter().zip(next).map(|(a, z)| (*a, *z))
    }

    /// Where the polygon crosses the line at height `y`, in order.
    fn crossings(&self, y: f64) -> Vec<f64> {
        let mut at: Vec<f64> = self
            .sides()
            .filter(|(a, z)| (a[1] > y) != (z[1] > y))
            .map(|(a, z)| a[0] + (z[0] - a[0]) * (y - a[1]) / (z[1] - a[1]))
            .collect();
        at.sort_by(f64::total_cmp);
        at
    }

    fn contains(&self, p: [f64; 2]) -> bool {
        self.crossings(p[1]).iter().filter(|x| **x > p[0]).count() % 2 == 1
    }

    /// How near the polygon comes to `p`, squared.
    fn distance_squared(&self, p: [f64; 2]) -> f64 {
        self.sides()
            .map(|(a, z)| {
                let (dx, dy) = (z[0] - a[0], z[1] - a[1]);
                let (x, y) = (p[0] - a[0], p[1] - a[1]);
                let length = dx * dx + dy * dy;
                let t = if length > 0.0 {
                    ((x * dx + y * dy) / length).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (x, y) = (x - t * dx, y - t * dy);
                x * x + y * y
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// A point well inside the polygon: of the middles of its stretches at some heights, the one
    /// farthest from it.
    fn deep_inside(&self) -> Option<[f64; 2]> {
        const HEIGHTS: u32 = 15;
        let (low, high) = self
            .corners
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), c| {
                (l.min(c[1]), h.max(c[1]))
            });
        let mut best: Option<(f64, [f64; 2])> = None;
        for k in 1..=HEIGHTS {
            let y = low + (high - low) * f64::from(k) / f64::from(HEIGHTS + 1);
            let mut crossings = self.crossings(y).into_iter();
            while let (Some(a), Some(z)) = (crossings.next(), crossings.next()) {
                let p = [(a + z) * 0.5, y];
                let far = self.distance_squared(p);
                if best.is_none_or(|(b, _)| far > b) {
                    best = Some((far, p));
                }
            }
        }
        best.map(|(_, p)| p)
    }
}

/// Loops that bound one flat face together, by their place in the list given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoledOutline {
    /// The loop round the face.
    pub outline: usize,
    /// The holes in it, each with whether its loop runs counter-clockwise about the outline's
    /// normal, as the outline does (a face's hole runs the other way).
    pub holes: Vec<(usize, bool)>,
}

/// Which of `loops` (none crosses another) bound one flat face together: an outline and the loops
/// straight inside it in its plane, within the larger tolerance of the two. A loop in a hole of
/// that face is the outline of a face of its own, with or without holes (a pin in a bore). A
/// loop with none inside or round it is in no answer.
#[must_use]
pub fn holed_outlines(loops: &[LoopOutline<'_>]) -> Vec<HoledOutline> {
    if loops.len() < 2 {
        return Vec::new();
    }
    let sizes: Vec<(f64, Vec3, Vec3)> = loops
        .iter()
        .map(|l| {
            let (mean, normal) = (l.flat.mean, l.flat.normal);
            let area = area_vector(&l.drawn, mean).dot(normal);
            let (low, high) = l
                .drawn
                .iter()
                .fold((mean, mean), |(l, h), p| (l.min(*p), h.max(*p)));
            (area, low, high)
        })
        .collect();
    // Two loops that do not cross are one inside the other or apart, whole. So a point well inside
    // the smaller one says which, where a point on it can be too near the other to tell (the rims
    // of a thin tube).
    let within = |i: usize, j: usize| {
        let (Some(a), Some(z)) = (loops.get(i), loops.get(j)) else {
            return false;
        };
        let (Some((small, al, ah)), Some((large, zl, zh))) = (sizes.get(i), sizes.get(j)) else {
            return false;
        };
        let tol = a.flat.tol.max(z.flat.tol);
        let apart = [
            (al.x, ah.x, zl.x, zh.x),
            (al.y, ah.y, zl.y, zh.y),
            (al.z, ah.z, zl.z, zh.z),
        ];
        small < large
            && apart
                .iter()
                .all(|&(lo, hi, l, h)| lo <= h + tol && hi >= l - tol)
            && lies_flat(&a.curves, &a.flat.points, z.flat.mean, z.flat.normal, tol)
            && encloses(&z.flat, &z.drawn, &a.drawn)
    };
    let around: Vec<Vec<usize>> = (0..loops.len())
        .map(|i| {
            (0..loops.len())
                .filter(|&j| i != j && within(i, j))
                .collect()
        })
        .collect();
    let mut out = Vec::new();
    for (outline, (l, outside)) in loops.iter().zip(&around).enumerate() {
        if outside.len() % 2 == 1 {
            continue;
        }
        let holes: Vec<(usize, bool)> = loops
            .iter()
            .zip(&around)
            .enumerate()
            .filter(|(_, (_, a))| a.len() == outside.len() + 1 && a.contains(&outline))
            .map(|(k, (hole, _))| (k, hole.flat.normal.dot(l.flat.normal) > 0.0))
            .collect();
        if !holes.is_empty() || !outside.is_empty() {
            out.push(HoledOutline { outline, holes });
        }
    }
    out
}

/// Whether the polygon `inner` lies inside `outer`, neither crossing the other, both in the plane
/// of `flat`.
fn encloses(flat: &FlatLoop, outer: &[Vec3], inner: &[Vec3]) -> bool {
    let n = flat.normal;
    let across = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let Some(u) = across.cross(n).normalized() else {
        return false;
    };
    let v = n.cross(u);
    let polygon = |points: &[Vec3]| Polygon {
        corners: points
            .iter()
            .map(|p| [(*p - flat.mean).dot(u), (*p - flat.mean).dot(v)])
            .collect(),
    };
    let outer = polygon(outer);
    polygon(inner)
        .deep_inside()
        .is_some_and(|p| outer.contains(p))
}

/// Twice the vector area of the closed polygon `points`, taken about `mean`.
fn area_vector(points: &[Vec3], mean: Vec3) -> Vec3 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .fold(Vec3::ZERO, |n, (p, q)| n + (*p - mean).cross(*q - mean))
}

/// Whether `curves`, with `points` along them, certainly lie within `tol` of the plane through
/// `mean` with unit normal `n` ([`FlatLoop::through`]).
fn lies_flat(curves: &[&Curve], points: &[Vec3], mean: Vec3, n: Vec3, tol: f64) -> bool {
    let off = |p: Vec3| (p - mean).dot(n).abs();
    let on = |p: [f64; 3]| off(Vec3::new(p[0], p[1], p[2])) <= tol;
    if !points.iter().all(|p| off(*p) <= tol) {
        return false;
    }
    let holds = |s: &Surface| -> bool {
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = s
        else {
            return false;
        };
        let (u, v) = (
            Vec3::new(u_axis[0], u_axis[1], u_axis[2]),
            Vec3::new(v_axis[0], v_axis[1], v_axis[2]),
        );
        let o = Vec3::new(origin[0], origin[1], origin[2]);
        let Some(q) = u.cross(v).normalized() else {
            return false;
        };
        points.iter().all(|p| {
            (*p - o).dot(q).abs() <= tol && (*p - n * (*p - mean).dot(n) - o).dot(q).abs() <= tol
        })
    };
    curves.iter().all(|curve| match curve {
        Curve::Line { start, end } => on(*start) && on(*end),
        Curve::Polyline { points } | Curve::Spline { points, .. } => points.iter().all(|p| on(*p)),
        Curve::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .all(|h| h[3] > 0.0 && on([h[0] / h[3], h[1] / h[3], h[2] / h[3]])),
        Curve::Circle { frame, radius } => conic_on(frame, [*radius; 2], &on, n, tol),
        Curve::Ellipse { frame, radii } => conic_on(frame, *radii, &on, n, tol),
        Curve::SurfaceIntersection { surfaces, .. } => surfaces.iter().any(|s| holds(s)),
    })
}

/// A conic lies within `tol` of the plane (normal `n`) when its centre does and its axes, scaled by
/// its radii, tilt out of the plane by no more than that together.
fn conic_on(
    frame: &Frame,
    radii: [f64; 2],
    on: &dyn Fn([f64; 3]) -> bool,
    n: Vec3,
    tol: f64,
) -> bool {
    let axis = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]).dot(n).abs();
    on(frame.origin) && radii[0] * axis(frame.x_axis) + radii[1] * axis(frame.y_axis) <= tol
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det;

    /// A square of half side `r` about (`x`, 0, `z`), counter-clockwise seen from above unless
    /// `back`, as one closed polyline.
    fn square(x: f64, z: f64, r: f64, back: bool) -> (Vec<Vec3>, Curve) {
        let mut c = vec![[x - r, -r, z], [x + r, -r, z], [x + r, r, z], [x - r, r, z]];
        if back {
            c.reverse();
        }
        let points = c.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
        c.push(c[0]);
        (points, Curve::Polyline { points: c })
    }

    fn groups(squares: &[(Vec<Vec3>, Curve)]) -> Vec<HoledOutline> {
        let loops: Vec<_> = squares
            .iter()
            .map(|(p, c)| LoopOutline {
                flat: FlatLoop::through(p.clone(), &[c], 1e-6).unwrap(),
                curves: vec![c],
                drawn: p.clone(),
            })
            .collect();
        holed_outlines(&loops)
    }

    /// The circle of radius `r` about the z axis at height `z`, from the angle `seam`.
    fn circle(r: f64, z: f64, seam: f64) -> (Curve, impl Fn(f64) -> Option<Vec3>) {
        let at = move |t: f64| {
            let a = seam + std::f64::consts::TAU * t;
            Some(Vec3::new(r * det::cos(a), r * det::sin(a), z))
        };
        let frame = Frame {
            origin: [0.0, 0.0, z],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        (Curve::Circle { frame, radius: r }, at)
    }

    /// The rims of a tube whose wall is a 10⁻⁴ of its radius, the inner one's seam turned.
    #[test]
    fn a_thin_rings_rims_bound_one_face_wherever_their_seams_are() {
        for seam in [0.0, 0.1, 0.19634954084936207, 1.0, 3.0] {
            let rims = [circle(10.0, 0.0, 0.0), circle(9.999, 0.0, seam)];
            let loops: Vec<_> = rims
                .iter()
                .map(|(c, at)| {
                    let points = (0..16).map(|k| at(f64::from(k) / 16.0).unwrap()).collect();
                    LoopOutline {
                        flat: FlatLoop::through(points, &[c], 1e-6).unwrap(),
                        curves: vec![c],
                        drawn: draw(&mut |t| at(t)).unwrap(),
                    }
                })
                .collect();
            let want = HoledOutline {
                outline: 0,
                holes: vec![(1, true)],
            };
            assert_eq!(holed_outlines(&loops), [want], "seam {seam}");
        }
    }

    /// A loose loop elsewhere does not bring a square 0.05 above the outline into its plane; the
    /// square's own tolerance does.
    #[test]
    fn a_loop_is_compared_within_its_own_tolerance() {
        let squares = [
            square(0.0, 0.0, 10.0, false),
            square(0.0, 0.05, 2.0, false),
            square(40.0, 0.0, 2.0, false),
        ];
        let found = |tols: [f64; 3]| {
            let loops: Vec<_> = squares
                .iter()
                .zip(tols)
                .map(|((p, c), tol)| LoopOutline {
                    flat: FlatLoop::through(p.clone(), &[c], tol).unwrap(),
                    curves: vec![c],
                    drawn: p.clone(),
                })
                .collect();
            holed_outlines(&loops).len()
        };
        assert_eq!(found([1e-6, 1e-6, 0.1]), 0);
        assert_eq!(found([1e-6, 0.1, 1e-6]), 1);
    }

    #[test]
    fn a_loop_in_a_hole_is_the_outline_of_a_face_of_its_own() {
        // A hole at 5 that runs the outline's way, one at -5 that runs the other way with a pin
        // in it, and a square beside them all.
        let found = groups(&[
            square(5.0, 0.0, 2.0, false),
            square(0.0, 0.0, 10.0, false),
            square(-5.0, 0.0, 3.0, true),
            square(-5.0, 0.0, 1.0, false),
            square(30.0, 0.0, 1.0, false),
        ]);
        let want = [
            HoledOutline {
                outline: 1,
                holes: vec![(0, true), (2, false)],
            },
            HoledOutline {
                outline: 3,
                holes: vec![],
            },
        ];
        assert_eq!(found, want);
    }

    #[test]
    fn loops_in_other_planes_or_beside_each_other_are_apart() {
        let outline = square(0.0, 0.0, 10.0, false);
        assert!(groups(&[outline.clone(), square(0.0, 1.0, 2.0, false)]).is_empty());
        assert!(groups(&[outline.clone(), square(13.0, 0.0, 2.0, false)]).is_empty());
        assert!(groups(&[outline]).is_empty());
    }

    #[test]
    fn a_spline_that_leaves_the_plane_between_the_points_is_not_flat() {
        let (points, flat) = square(0.0, 0.0, 10.0, false);
        let bulge = Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![[-10.0, -10.0, 0.0], [0.0, -10.0, 0.1], [10.0, -10.0, 0.0]],
        };
        assert!(FlatLoop::through(points.clone(), &[&flat], 1e-6).is_some());
        assert!(FlatLoop::through(points, &[&flat, &bulge], 1e-6).is_none());
    }
}
