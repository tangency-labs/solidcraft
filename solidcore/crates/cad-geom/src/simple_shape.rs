//! The simple shape (a box, a cylinder or a sphere) that best stands in for a closed triangle
//! mesh: of the shapes that hold every vertex, the one of least volume. A box is tried with its
//! sides along the mesh's principal axes of inertia and along the axes its points are given in,
//! and a cylinder along each of those six axes. A simulator collides these shapes far faster than
//! a mesh: they are a robot export's simple collision shapes. Points are `[x, y, z]`.
//!
//! The smallest circle and the smallest ball round a set of points are Welzl's (1991): the
//! points are taken in a fixed shuffled order, and each one outside the circle or ball found so
//! far is put on its edge. The shuffle keeps the expected work linear in the number of points.

use cad_mesh::Mesh;

use crate::eigen::symmetric3;
use crate::mass::closed_mesh_mass_properties;
use crate::vector::{add, cross, dot, length_squared, non_negative_sqrt, scaled, sub, unit};

/// A point this far outside a circle or a ball, as a share of its radius, counts as on it: a
/// circle through three points never leaves one of them out by rounding.
const ON_EDGE: f64 = 1e-9;

/// The axes the points are given in.
const GIVEN: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// A box, a cylinder or a sphere. Lengths are whole lengths, not halves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SimpleShape {
    /// A box.
    Box {
        /// The box's centre.
        centre: [f64; 3],
        /// The directions of its sides: unit, at right angles to each other and right-handed.
        axes: [[f64; 3]; 3],
        /// The lengths of its sides along `axes`.
        size: [f64; 3],
    },
    /// A cylinder along the third of its `axes`.
    Cylinder {
        /// The cylinder's centre: the middle of its axis.
        centre: [f64; 3],
        /// Unit, at right angles to each other and right-handed: the third is the cylinder's
        /// axis.
        axes: [[f64; 3]; 3],
        /// The cylinder's radius.
        radius: f64,
        /// The cylinder's length along its axis.
        length: f64,
    },
    /// A sphere.
    Sphere {
        /// The sphere's centre.
        centre: [f64; 3],
        /// The sphere's radius.
        radius: f64,
    },
}

impl SimpleShape {
    /// The volume the shape holds.
    #[must_use]
    pub fn volume(&self) -> f64 {
        use std::f64::consts::PI;
        match *self {
            Self::Box { size, .. } => size.iter().product(),
            Self::Cylinder { radius, length, .. } => PI * radius * radius * length,
            Self::Sphere { radius, .. } => 4.0 / 3.0 * PI * radius * radius * radius,
        }
    }

    /// The shape's own frame as a row-vector placement map: its axes as the first three rows,
    /// its centre as the last. A sphere's axes are the ones its points were given in.
    #[must_use]
    pub fn frame(&self) -> [[f64; 4]; 4] {
        let (centre, axes) = match *self {
            Self::Box { centre, axes, .. } | Self::Cylinder { centre, axes, .. } => (centre, axes),
            Self::Sphere { centre, .. } => (centre, GIVEN),
        };
        let row = |[x, y, z]: [f64; 3], w: f64| [x, y, z, w];
        let [a0, a1, a2] = axes;
        [row(a0, 0.0), row(a1, 0.0), row(a2, 0.0), row(centre, 1.0)]
    }
}

/// What [`best_fit`] finds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimpleFit {
    /// The shape of least volume that holds every vertex of the mesh.
    pub shape: SimpleShape,
    /// The mesh's volume over the shape's, from 0 to 1: 1 for a mesh that fills its shape.
    pub fill: f64,
}

/// The simple shape of least volume that holds every vertex of `mesh`, and how much of it the
/// mesh fills. Each shape is convex, so holding the vertices it holds the whole mesh. `None` for
/// a mesh that is not closed (see [`closed_mesh_mass_properties`]).
#[must_use]
pub fn best_fit(mesh: &Mesh) -> Option<SimpleFit> {
    let triangles = mesh.triangle_indices();
    let mass = closed_mesh_mass_properties(&mesh.positions, triangles)?;
    // The vertices the triangles use, measured from the centre of mass, on the part's own scale.
    let mut used = vec![false; mesh.positions.len()];
    for &i in triangles.iter().flatten() {
        if let Some(u) = used.get_mut(i as usize) {
            *u = true;
        }
    }
    let points: Vec<[f64; 3]> = mesh
        .positions
        .iter()
        .zip(&used)
        .filter(|(_, u)| **u)
        .map(|(p, _)| sub((*p).into(), mass.centroid))
        .collect();
    let mut shapes = Vec::new();
    for axes in std::iter::once(GIVEN).chain(principal_axes(mass.inertia)) {
        shapes.extend(in_frame(&points, mass.centroid, axes));
    }
    if let Some((centre, radius)) = enclosing_ball(&points) {
        let centre = add(mass.centroid, centre);
        shapes.push(SimpleShape::Sphere { centre, radius });
    }
    // The first of equal volumes wins: a box before a cylinder before a sphere.
    let best = shapes
        .into_iter()
        .filter(|s| s.volume().is_finite() && s.volume() > 0.0)
        .min_by(|a, b| a.volume().total_cmp(&b.volume()))?;
    let fill = (mass.volume / best.volume()).min(1.0);
    Some(SimpleFit { shape: best, fill })
}

/// The principal axes of the inertia tensor `inertia`, as unit vectors, right-handed. `None`
/// when the eigen solver gives none. The tensor is scaled to its largest entry first, so the
/// solver's absolute test of convergence holds for a part of any size.
fn principal_axes(inertia: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let scale: f64 = inertia.iter().flatten().fold(0.0, |m, x| m.max(x.abs()));
    if !scale.is_normal() {
        return None;
    }
    let e = symmetric3(inertia.map(|row| row.map(|x| x / scale))).ok()?;
    // Column `c` of the solver's matrix is the eigenvector of its value `c`.
    let [r0, r1, r2] = e.vectors;
    let first = unit([r0[0], r1[0], r2[0]])?;
    let second = unit([r0[1], r1[1], r2[1]])?;
    let third = unit(cross(first, second))?;
    Some([first, second, third])
}

/// The least and the greatest of `points` along `a`.
fn span(points: &[[f64; 3]], a: [f64; 3]) -> (f64, f64) {
    let mut out = (f64::INFINITY, f64::NEG_INFINITY);
    for &p in points {
        let t = dot(p, a);
        out = (out.0.min(t), out.1.max(t));
    }
    out
}

/// The point `origin + c[0] axes[0] + c[1] axes[1] + c[2] axes[2]`.
fn at(origin: [f64; 3], axes: [[f64; 3]; 3], c: [f64; 3]) -> [f64; 3] {
    let [a0, a1, a2] = axes;
    let [c0, c1, c2] = c;
    let along = add(scaled(a0, c0), scaled(a1, c1));
    add(origin, add(along, scaled(a2, c2)))
}

/// The box round `points` with its sides along `axes`, and the cylinder round them along each
/// of `axes`: the smallest circle round the points seen along the axis, as long as their span
/// along it. The points are measured from `origin`, and the shapes are placed from it.
fn in_frame(points: &[[f64; 3]], origin: [f64; 3], axes: [[f64; 3]; 3]) -> Vec<SimpleShape> {
    let [a0, a1, a2] = axes;
    let mid = |(lo, hi): (f64, f64)| (lo + hi) / 2.0;
    let (s0, s1, s2) = (span(points, a0), span(points, a1), span(points, a2));
    let mut shapes = vec![SimpleShape::Box {
        centre: at(origin, axes, [mid(s0), mid(s1), mid(s2)]),
        axes,
        size: [s0.1 - s0.0, s1.1 - s1.0, s2.1 - s2.0],
    }];
    // Each axis after the two others in turn, so each cylinder's axes stay right-handed.
    for (u, v, axis, along) in [(a0, a1, a2, s2), (a1, a2, a0, s0), (a2, a0, a1, s1)] {
        let flat: Vec<[f64; 2]> = points.iter().map(|&p| [dot(p, u), dot(p, v)]).collect();
        let Some(([cu, cv], radius)) = enclosing_circle(&flat) else {
            continue;
        };
        shapes.push(SimpleShape::Cylinder {
            centre: at(origin, [u, v, axis], [cu, cv, mid(along)]),
            axes: [u, v, axis],
            radius,
            length: along.1 - along.0,
        });
    }
    shapes
}

/// `items` in a fixed shuffled order (Fisher and Yates, with an xorshift generator of a fixed
/// seed): the same input always gives the same order.
fn shuffled<T: Copy>(items: &[T]) -> Vec<T> {
    let mut out = items.to_vec();
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    for i in (1..out.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        // A pick from 0 to i by the high half of a 128-bit product, which needs no division.
        let j = ((u128::from(state) * (i as u128 + 1)) >> 64) as usize;
        out.swap(i, j);
    }
    out
}

/// The widest of three circles or balls.
fn widest<T: Copy>(candidates: [(T, f64); 3]) -> (T, f64) {
    let [a, b, c] = candidates;
    let wide = if a.1 >= b.1 { a } else { b };
    if wide.1 >= c.1 { wide } else { c }
}

/// The squared distance between two points in the plane.
fn distance_squared2(a: [f64; 2], b: [f64; 2]) -> f64 {
    let (x, y) = (a[0] - b[0], a[1] - b[1]);
    x * x + y * y
}

/// Whether the circle (centre, radius) holds `p`, to [`ON_EDGE`].
fn holds2((centre, radius): ([f64; 2], f64), p: [f64; 2]) -> bool {
    let reach = radius * (1.0 + ON_EDGE);
    distance_squared2(centre, p) <= reach * reach
}

/// The circle with `p` and `q` at the ends of a diameter.
fn circle_on(p: [f64; 2], q: [f64; 2]) -> ([f64; 2], f64) {
    let centre = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
    (centre, non_negative_sqrt(distance_squared2(p, q)) / 2.0)
}

/// The circle through `p`, `q` and `s`. Three points on one line (to rounding) have none: the
/// circle on the two farthest apart, which holds the third, stands in.
fn circle_through(p: [f64; 2], q: [f64; 2], s: [f64; 2]) -> ([f64; 2], f64) {
    let (bx, by) = (q[0] - p[0], q[1] - p[1]);
    let (cx, cy) = (s[0] - p[0], s[1] - p[1]);
    let (b2, c2) = (bx * bx + by * by, cx * cx + cy * cy);
    let d = 2.0 * (bx * cy - by * cx);
    if d.abs() <= 1e-12 * (b2 + c2) {
        return widest([circle_on(p, q), circle_on(p, s), circle_on(q, s)]);
    }
    let (ux, uy) = ((cy * b2 - by * c2) / d, (bx * c2 - cx * b2) / d);
    let radius = non_negative_sqrt(ux * ux + uy * uy);
    ([p[0] + ux, p[1] + uy], radius)
}

/// The smallest circle round `points` (Welzl): its centre and radius, the radius out to the
/// farthest point from that centre whatever the rounding. `None` for no points.
fn enclosing_circle(points: &[[f64; 2]]) -> Option<([f64; 2], f64)> {
    let points = shuffled(points);
    let mut circle = (*points.first()?, 0.0);
    for (i, &p) in points.iter().enumerate() {
        if holds2(circle, p) {
            continue;
        }
        circle = (p, 0.0);
        for (j, &q) in points.iter().take(i).enumerate() {
            if holds2(circle, q) {
                continue;
            }
            circle = circle_on(p, q);
            for &s in points.iter().take(j) {
                if !holds2(circle, s) {
                    circle = circle_through(p, q, s);
                }
            }
        }
    }
    let mut far: f64 = 0.0;
    for &p in &points {
        far = far.max(distance_squared2(circle.0, p));
    }
    Some((circle.0, non_negative_sqrt(far)))
}

/// Whether the ball (centre, radius) holds `p`, to [`ON_EDGE`].
fn holds((centre, radius): ([f64; 3], f64), p: [f64; 3]) -> bool {
    let reach = radius * (1.0 + ON_EDGE);
    length_squared(sub(p, centre)) <= reach * reach
}

/// The ball with `p` and `q` at the ends of a diameter.
fn ball_on(p: [f64; 3], q: [f64; 3]) -> ([f64; 3], f64) {
    let radius = non_negative_sqrt(length_squared(sub(q, p))) / 2.0;
    (scaled(add(p, q), 0.5), radius)
}

/// The smallest ball with `p`, `q` and `s` on its surface: its centre is in their plane. Three
/// points on one line (to rounding) have none: the ball on the two farthest apart stands in.
fn ball_through3(p: [f64; 3], q: [f64; 3], s: [f64; 3]) -> ([f64; 3], f64) {
    let (a, b) = (sub(q, p), sub(s, p));
    let (a2, b2) = (length_squared(a), length_squared(b));
    let normal = cross(a, b);
    let n2 = length_squared(normal);
    if n2 <= 1e-24 * a2 * b2 {
        return widest([ball_on(p, q), ball_on(p, s), ball_on(q, s)]);
    }
    // From p: ((|a|² b - |b|² a) × (a × b)) / (2 |a × b|²).
    let to_centre = scaled(cross(sub(scaled(b, a2), scaled(a, b2)), normal), 0.5 / n2);
    let radius = non_negative_sqrt(length_squared(to_centre));
    (add(p, to_centre), radius)
}

/// The ball with `p`, `q`, `s` and `t` on its surface. `None` for four points in one plane (to
/// rounding), which have none.
fn ball_through4(p: [f64; 3], q: [f64; 3], s: [f64; 3], t: [f64; 3]) -> Option<([f64; 3], f64)> {
    let (a, b, c) = (sub(q, p), sub(s, p), sub(t, p));
    let (a2, b2, c2) = (length_squared(a), length_squared(b), length_squared(c));
    let det = dot(a, cross(b, c));
    if det * det <= 1e-24 * a2 * b2 * c2 {
        return None;
    }
    // From p: (|a|² (b × c) + |b|² (c × a) + |c|² (a × b)) / (2 a · (b × c)).
    let bc_ca = add(scaled(cross(b, c), a2), scaled(cross(c, a), b2));
    let to_centre = scaled(add(bc_ca, scaled(cross(a, b), c2)), 0.5 / det);
    let radius = non_negative_sqrt(length_squared(to_centre));
    Some((add(p, to_centre), radius))
}

/// The smallest ball round `points` (Welzl): its centre and radius, the radius out to the
/// farthest point from that centre whatever the rounding. `None` for no points. Points that
/// are all the same give that point and the radius 0.
#[must_use]
pub fn enclosing_ball(points: &[[f64; 3]]) -> Option<([f64; 3], f64)> {
    let points = shuffled(points);
    let mut ball = (*points.first()?, 0.0);
    for (i, &p) in points.iter().enumerate() {
        if holds(ball, p) {
            continue;
        }
        ball = (p, 0.0);
        for (j, &q) in points.iter().take(i).enumerate() {
            if holds(ball, q) {
                continue;
            }
            ball = ball_on(p, q);
            for (k, &s) in points.iter().take(j).enumerate() {
                if holds(ball, s) {
                    continue;
                }
                ball = ball_through3(p, q, s);
                for &t in points.iter().take(k) {
                    if holds(ball, t) {
                        continue;
                    }
                    // Four points in one plane have no ball through them: the last pass below
                    // reaches the fourth then.
                    if let Some(through) = ball_through4(p, q, s, t) {
                        ball = through;
                    }
                }
            }
        }
    }
    let mut far: f64 = 0.0;
    for &p in &points {
        far = far.max(length_squared(sub(p, ball.0)));
    }
    Some((ball.0, non_negative_sqrt(far)))
}

#[cfg(test)]
mod tests {
    use super::{SimpleFit, SimpleShape, best_fit, enclosing_ball, enclosing_circle};
    use crate::det::{cos, sin};
    use crate::vector::{dot, length_squared, sub};
    use cad_mesh::Mesh;
    use cad_values::Vec3;

    /// `p` turned 30° about z, then 20° about x, then moved by (5, -3, 7): off every axis.
    fn turned(p: [f64; 3]) -> [f64; 3] {
        let (a, b) = (30f64.to_radians(), 20f64.to_radians());
        let [x, y, z] = p;
        let (x, y) = (x * cos(a) - y * sin(a), x * sin(a) + y * cos(a));
        let (y, z) = (y * cos(b) - z * sin(b), y * sin(b) + z * cos(b));
        [x + 5.0, y - 3.0, z + 7.0]
    }

    fn mesh(points: &[[f64; 3]], triangles: Vec<[u32; 3]>) -> Mesh {
        let at = |&[x, y, z]: &[f64; 3]| Vec3::new(x, y, z);
        Mesh {
            positions: points.iter().map(at).collect(),
            triangles,
            ..Mesh::default()
        }
    }

    /// A box from the origin to `size`, its faces facing out.
    fn cuboid(size: [f64; 3]) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let [sx, sy, sz] = size;
        // Corner i is at x = sx when bit 0 of i is set, at y = sy for bit 1, at z = sz for bit 2.
        let corner = |i: u32| {
            let bit = |b: u32| f64::from((i >> b) & 1);
            [bit(0) * sx, bit(1) * sy, bit(2) * sz]
        };
        let quads = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let triangles = quads
            .iter()
            .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
            .collect();
        ((0..8).map(corner).collect(), triangles)
    }

    /// A prism of `sides` sides round the z axis, `radius` to each corner, from z = 0 to
    /// `length`.
    fn prism(sides: u32, radius: f64, length: f64) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let n = sides;
        let corner = |i: u32, z: f64| {
            let a = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            [radius * cos(a), radius * sin(a), z]
        };
        let mut points: Vec<[f64; 3]> = (0..n).map(|i| corner(i, 0.0)).collect();
        points.extend((0..n).map(|i| corner(i, length)));
        points.extend([[0.0, 0.0, 0.0], [0.0, 0.0, length]]);
        let (bottom, top) = (2 * n, 2 * n + 1);
        let mut triangles = Vec::new();
        for i in 0..n {
            let j = (i + 1) % n;
            triangles.extend([
                [i, j, n + j],
                [i, n + j, n + i],
                [bottom, j, i],
                [top, n + i, n + j],
            ]);
        }
        (points, triangles)
    }

    /// A sphere of `radius` round the origin: two poles, and `rings` - 1 rings of `around`
    /// points between them.
    fn globe(radius: f64, rings: u32, around: u32) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let mut points = vec![[0.0, 0.0, radius], [0.0, 0.0, -radius]];
        for k in 1..rings {
            let polar = std::f64::consts::PI * f64::from(k) / f64::from(rings);
            for i in 0..around {
                let a = std::f64::consts::TAU * f64::from(i) / f64::from(around);
                let r = radius * sin(polar);
                points.push([r * cos(a), r * sin(a), radius * cos(polar)]);
            }
        }
        let at = |k: u32, i: u32| 2 + (k - 1) * around + i % around;
        let mut triangles = Vec::new();
        for i in 0..around {
            triangles.push([0, at(1, i), at(1, i + 1)]);
            triangles.push([1, at(rings - 1, i + 1), at(rings - 1, i)]);
            for k in 1..rings - 1 {
                triangles.push([at(k, i), at(k + 1, i), at(k + 1, i + 1)]);
                triangles.push([at(k, i), at(k + 1, i + 1), at(k, i + 1)]);
            }
        }
        (points, triangles)
    }

    /// Whether `shape` holds `p`, to 1e-7.
    fn holds(shape: &SimpleShape, p: [f64; 3]) -> bool {
        let tol = 1e-7;
        match *shape {
            SimpleShape::Box { centre, axes, size } => {
                let d = sub(p, centre);
                let inside = |(a, s): ([f64; 3], f64)| 2.0 * dot(d, a).abs() <= s + tol;
                axes.into_iter().zip(size).all(inside)
            }
            SimpleShape::Cylinder {
                centre,
                axes,
                radius,
                length,
            } => {
                let d = sub(p, centre);
                let along = dot(d, axes[2]);
                let (wide, radial) = (radius + tol, length_squared(d) - along * along);
                along.abs() <= length / 2.0 + tol && radial <= wide * wide
            }
            SimpleShape::Sphere { centre, radius } => {
                let wide = radius + tol;
                length_squared(sub(p, centre)) <= wide * wide
            }
        }
    }

    /// The fit of the closed mesh `points`, `triangles`, which holds every point.
    fn fit_of(points: &[[f64; 3]], triangles: Vec<[u32; 3]>) -> SimpleFit {
        let mesh = mesh(points, triangles);
        let fit = best_fit(&mesh).expect("a closed mesh has a fit");
        for &p in points {
            assert!(holds(&fit.shape, p), "{p:?} outside {fit:?}");
        }
        fit
    }

    /// A box turned off every axis is fitted by a box of its own size along its own sides, which
    /// it fills: its principal axes are its sides.
    #[test]
    fn a_turned_box_is_its_own_box() {
        let (points, triangles) = cuboid([40.0, 20.0, 10.0]);
        let points: Vec<[f64; 3]> = points.into_iter().map(turned).collect();
        let fit = fit_of(&points, triangles);
        let SimpleShape::Box { centre, axes, size } = fit.shape else {
            panic!("a box: {fit:?}");
        };
        // Its frame is its axes and its centre, as a row-vector placement map.
        let [[x, y, z], ..] = axes;
        let [c0, c1, c2] = centre;
        let frame = fit.shape.frame();
        assert_eq!((frame[0], frame[3]), ([x, y, z, 0.0], [c0, c1, c2, 1.0]));
        let mut sides = size;
        sides.sort_by(f64::total_cmp);
        for (got, want) in sides.into_iter().zip([10.0, 20.0, 40.0]) {
            assert!((got - want).abs() < 1e-6, "{sides:?}");
        }
        let middle = turned([20.0, 10.0, 5.0]);
        assert!(length_squared(sub(centre, middle)) < 1e-12, "{centre:?}");
        assert!((fit.fill - 1.0).abs() < 1e-9, "{}", fit.fill);
    }

    /// A round bar, as a prism of many sides turned off every axis, is fitted by a cylinder along
    /// its axis, as wide and as long as the bar.
    #[test]
    fn a_turned_round_bar_is_a_cylinder_along_its_axis() {
        let (points, triangles) = prism(96, 5.0, 30.0);
        let points: Vec<[f64; 3]> = points.into_iter().map(turned).collect();
        let fit = fit_of(&points, triangles);
        let SimpleShape::Cylinder {
            centre,
            axes,
            radius,
            length,
        } = fit.shape
        else {
            panic!("a cylinder: {fit:?}");
        };
        assert!((radius - 5.0).abs() < 1e-6, "{radius}");
        assert!((length - 30.0).abs() < 1e-6, "{length}");
        let axis = sub(turned([0.0, 0.0, 1.0]), turned([0.0, 0.0, 0.0]));
        assert!((dot(axes[2], axis).abs() - 1.0).abs() < 1e-9, "{axes:?}");
        let middle = turned([0.0, 0.0, 15.0]);
        assert!(length_squared(sub(centre, middle)) < 1e-12, "{centre:?}");
        assert!(fit.fill > 0.99 && fit.fill <= 1.0, "{}", fit.fill);
    }

    /// A ball is fitted by a sphere of its radius round its centre, not by the cylinder or the
    /// box round it.
    #[test]
    fn a_ball_is_a_sphere() {
        let (points, triangles) = globe(10.0, 16, 32);
        let points: Vec<[f64; 3]> = points.into_iter().map(turned).collect();
        let fit = fit_of(&points, triangles);
        let SimpleShape::Sphere { centre, radius } = fit.shape else {
            panic!("a sphere: {fit:?}");
        };
        // Four points close together on the surface can put the centre a little off by
        // rounding; the radius then reaches the farthest point from it.
        assert!((radius - 10.0).abs() < 1e-4, "{radius}");
        let middle = turned([0.0, 0.0, 0.0]);
        assert!(length_squared(sub(centre, middle)) < 1e-8, "{centre:?}");
    }

    /// An L whose legs lie along x and y has its principal axes along the diagonals, where its
    /// box is larger: it gets the box along its own sides.
    #[test]
    fn an_l_keeps_the_box_along_its_sides_when_that_box_is_smaller() {
        // An L in the xy plane, 5 thick: a 40 × 10 leg along x and a 10 × 30 leg along y.
        let outline = [
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 10.0],
            [10.0, 10.0],
            [10.0, 40.0],
            [0.0, 40.0],
        ];
        let mut points: Vec<[f64; 3]> = outline.iter().map(|&[x, y]| [x, y, 0.0]).collect();
        points.extend(outline.iter().map(|&[x, y]| [x, y, 5.0]));
        // Fans from corner 0, which sees every other corner: the bottom faces down, the top up.
        let mut triangles = Vec::new();
        for k in 1..5 {
            triangles.push([0, k + 1, k]);
            triangles.push([6, k + 6, k + 7]);
        }
        for i in 0..6 {
            let j = (i + 1) % 6;
            triangles.push([i, j, j + 6]);
            triangles.push([i, j + 6, i + 6]);
        }
        let fit = fit_of(&points, triangles);
        let SimpleShape::Box { size, .. } = fit.shape else {
            panic!("a box: {fit:?}");
        };
        let volume: f64 = size.iter().product();
        assert!((volume - 40.0 * 40.0 * 5.0).abs() < 1e-6, "{size:?}");
        // The L fills 700 of the 1600 mm² square round it.
        assert!((fit.fill - 700.0 / 1600.0).abs() < 1e-9, "{}", fit.fill);
    }

    /// An open mesh, a box missing a face, has no inside to fit; nor has an empty one.
    #[test]
    fn an_open_mesh_has_no_fit() {
        let (points, mut triangles) = cuboid([1.0, 2.0, 3.0]);
        triangles.truncate(10);
        assert_eq!(best_fit(&mesh(&points, triangles)), None);
        assert_eq!(best_fit(&Mesh::default()), None);
    }

    /// The smallest circle and ball: on the two points farthest apart when they are a diameter,
    /// through three or four points when not, and on the ends of points on one line.
    #[test]
    fn the_smallest_circle_and_ball_hold_every_point() {
        assert_eq!(enclosing_circle(&[]), None);
        assert_eq!(enclosing_ball(&[]), None);
        let points = [[0.0, 0.0], [4.0, 0.0], [2.0, 1.0], [1.0, -1.0]];
        let (c, r) = enclosing_circle(&points).unwrap();
        assert!((c[0] - 2.0).abs() < 1e-12 && c[1].abs() < 1e-12, "{c:?}");
        assert!((r - 2.0).abs() < 1e-12, "{r}");
        // An equilateral triangle of side 2: the circle through its corners.
        let h = 3f64.sqrt();
        let triangle = [[0.0, 0.0], [2.0, 0.0], [1.0, h]];
        let (c, r) = enclosing_circle(&triangle).unwrap();
        assert!((r - 2.0 / h).abs() < 1e-12, "{r}");
        assert!((c[0] - 1.0).abs() < 1e-12, "{c:?}");
        // Points on one line: the circle on the two at its ends.
        let line = [[0.0, 0.0], [1.0, 1.0], [3.0, 3.0], [2.0, 2.0]];
        let (c, r) = enclosing_circle(&line).unwrap();
        assert!((r - 1.5 * 2f64.sqrt()).abs() < 1e-12, "{r}");
        assert!((c[0] - 1.5).abs() < 1e-12, "{c:?}");
        // A regular tetrahedron's corners: the ball through all four.
        let tetra = [
            [1.0, 1.0, 1.0],
            [1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
        ];
        let (c, r) = enclosing_ball(&tetra).unwrap();
        assert!(length_squared(c) < 1e-24, "{c:?}");
        assert!((r - 3f64.sqrt()).abs() < 1e-12, "{r}");
        // A square's corners, four points in one plane: the ball on its diagonal.
        let square = [
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
        ];
        let (c, r) = enclosing_ball(&square).unwrap();
        assert!(length_squared(sub(c, [1.0, 1.0, 0.0])) < 1e-24, "{c:?}");
        assert!((r - 2f64.sqrt()).abs() < 1e-12, "{r}");
    }
}
