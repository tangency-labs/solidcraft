//! Geometry of faceted exchange: sample curves in their own plane, lay out section
//! outlines, and carry them through rigid, scaled and reflected coordinate systems.
//! Inputs are coordinates in millimetres and angles in radians, not file entities.
//!
//! Not upstream. No recursion. A circular sweep samples at most one revolution.

use super::geometry::{Bounds, Placement};
use crate::geom::extent3d::Extent3d;
use crate::math::{circumcentre_2d, det, Vec2, Vec3};
use std::f64::consts::TAU;

/// One profile or face boundary, without its closing vertex repeated.
pub type Ring = Vec<[f64; 2]>;

/// Images of the three coordinate axes and of the origin under an affine map.
pub type AxisMap = ([[f64; 3]; 3], [f64; 3]);

/// Largest triangle set considered for recognition as a single planar-ended prism.
pub const MAX_PRISM_FACES: usize = 4096;

fn extent((low, high): Bounds) -> Extent3d {
    Extent3d::from_points(low.into(), high.into())
}

/// Bounding box containing both boxes.
pub fn union_bounds(a: Bounds, b: Bounds) -> Bounds {
    let b = extent(a).union(&extent(b));
    (b.min.to_array(), b.max.to_array())
}

/// The counterclockwise heading (radians) from global X.
pub fn heading([x, y]: [f64; 2]) -> f64 {
    det::atan2(y, x)
}

fn unit(v: Vec3, minimum: f64) -> Option<Vec3> {
    let length = v.length();
    (length.is_finite() && length > minimum).then(|| v / length)
}

fn perpendicular(z: Vec3, reference: Option<Vec3>, minimum: f64) -> Vec3 {
    let square = |v: Vec3| unit(v.project_to_plane(z), minimum);
    reference
        .and_then(square)
        .or_else(|| square(Vec3::X))
        .or_else(|| square(Vec3::Y))
        .unwrap_or(Vec3::X)
}

/// Build a right-handed placement with Z along `normal`, and X along the projection of
/// `reference`. Missing/degenerate directions fall back to coordinate axes.
pub fn rigid_placement(
    origin: [f64; 3],
    normal: Option<[f64; 3]>,
    reference: Option<[f64; 3]>,
) -> Placement {
    let z = normal.and_then(|v| unit(v.into(), 1e-9)).unwrap_or(Vec3::Z);
    let x = perpendicular(z, reference.map(Into::into), 1e-9);
    Placement {
        origin,
        x_axis: x.to_array(),
        z_axis: z.to_array(),
    }
}

/// A circular curve's plane, oriented by its zero-angle direction.
#[derive(Clone, Copy)]
pub struct CurvePlane<const N: usize> {
    origin: [f64; N],
    x: [f64; N],
    y: [f64; N],
}

impl CurvePlane<2> {
    /// The plane about `origin` whose first axis follows `reference`, or global X.
    pub fn planar(origin: [f64; 2], reference: [f64; 2]) -> Self {
        let length = Vec2::from(reference).length();
        let [x, y] = if length.is_finite() && length > 1e-12 {
            reference.map(|c| c / length)
        } else {
            [1.0, 0.0]
        };
        Self {
            origin,
            x: [x, y],
            y: [-y, x],
        }
    }
}

impl CurvePlane<3> {
    /// Plane of a spatial curve. The projected reference direction is its first axis.
    pub fn spatial(
        origin: [f64; 3],
        normal: Option<[f64; 3]>,
        reference: Option<[f64; 3]>,
    ) -> Self {
        let direction = |v: [f64; 3]| unit(v.into(), 1e-12);
        let z = normal.and_then(direction).unwrap_or(Vec3::Z);
        let x = perpendicular(z, reference.and_then(direction), 1e-12);
        Self {
            origin,
            x: x.to_array(),
            y: z.cross(x).to_array(),
        }
    }
}

impl<const N: usize> CurvePlane<N> {
    /// Map a point in the plane into the enclosing coordinate system.
    pub fn point(&self, [u, v]: [f64; 2]) -> [f64; N] {
        let mut p = self.origin;
        for ((p, x), y) in p.iter_mut().zip(self.x).zip(self.y) {
            *p = *p + u * x + v * y;
        }
        p
    }

    fn coordinates(&self, point: [f64; N]) -> [f64; 2] {
        let mut coords = [0.0, 0.0];
        for (((p, origin), x), y) in point.into_iter().zip(self.origin).zip(self.x).zip(self.y) {
            coords[0] += (p - origin) * x;
            coords[1] += (p - origin) * y;
        }
        coords
    }

    /// Angle of a point about the origin, measured from the first axis.
    pub fn angle(&self, point: [f64; N]) -> f64 {
        heading(self.coordinates(point))
    }

    /// Where a trim lands on a circle of this plane: its parameter (an angle in radians) when
    /// it gives one, else the angle of its point.
    pub fn trim_angle(&self, parameter: Option<f64>, point: Option<[f64; N]>) -> Option<f64> {
        parameter.or_else(|| point.map(|p| self.angle(p)))
    }

    /// Sample a directed circular arc, including its ends. Equal angles describe a full
    /// turn. Huge trim parameters cannot request more than one revolution of chords.
    pub fn arc(
        &self,
        radius: f64,
        from: f64,
        to: f64,
        forward: bool,
        circle_sides: u16,
    ) -> Vec<[f64; N]> {
        if !from.is_finite() || !to.is_finite() || circle_sides < 3 {
            return Vec::new();
        }
        let (from, to) = (from.rem_euclid(TAU), to.rem_euclid(TAU));
        let span = if forward {
            (to - from).rem_euclid(TAU)
        } else {
            -(from - to).rem_euclid(TAU)
        };
        let span = if span == 0. {
            if forward {
                TAU
            } else {
                -TAU
            }
        } else {
            span
        };
        let to = from + span;
        let step = TAU / f64::from(circle_sides);
        let steps = (((to - from).abs() / step - 1e-9).ceil() as u16)
            .min(circle_sides)
            .max(2);
        (0..=steps)
            .map(|k| {
                let t = from + (to - from) * f64::from(k) / f64::from(steps);
                self.point([radius * det::cos(t), radius * det::sin(t)])
            })
            .collect()
    }

    /// Sample a closed circle, including the repeated endpoint.
    pub fn circle(&self, radius: f64, sides: u16) -> Vec<[f64; N]> {
        self.arc(radius, 0.0, TAU, true, sides)
    }
}

/// Polyline through three points on a circular arc. Collinear points stay a polyline.
pub fn arc_through(a: [f64; 2], b: [f64; 2], c: [f64; 2], sides: u16) -> Ring {
    let Some(centre) = circumcentre_2d(a, b, c) else {
        return vec![a, b, c];
    };
    let ab = Vec2::from(b) - a.into();
    let bc = Vec2::from(c) - b.into();
    let forward = ab.x * bc.y - ab.y * bc.x > 0.0;
    let plane = CurvePlane::planar(centre, [1.0, 0.0]);
    let mut points = plane.arc(
        (Vec2::from(a) - centre.into()).length(),
        plane.angle(a),
        plane.angle(c),
        forward,
        sides,
    );
    if let Some(first) = points.first_mut() {
        *first = a;
    }
    if let Some(last) = points.last_mut() {
        *last = c;
    }
    points
}

/// Three-point arc sampled in its own plane in space. A degenerate triple stays as given.
pub fn spatial_arc_through(a: [f64; 3], b: [f64; 3], c: [f64; 3], sides: u16) -> Vec<[f64; 3]> {
    let ab = Vec3::from(b) - a.into();
    let ac = Vec3::from(c) - a.into();
    let (Some(x), Some(z)) = (unit(ab, 1e-12), unit(ab.cross(ac), 1e-12)) else {
        return vec![a, b, c];
    };
    let plane = CurvePlane {
        origin: a,
        x: x.to_array(),
        y: z.cross(x).to_array(),
    };
    let mut arc: Vec<_> = arc_through([0.0; 2], plane.coordinates(b), plane.coordinates(c), sides)
        .into_iter()
        .map(|p| plane.point(p))
        .collect();
    if let Some(last) = arc.last_mut() {
        *last = c;
    }
    arc
}

/// A line with a signed distance per unit of parameter.
pub struct ParametricLine<const N: usize> {
    origin: [f64; N],
    direction: [f64; N],
    magnitude: f64,
}

impl ParametricLine<2> {
    /// A planar line, or `None` for a degenerate direction.
    pub fn planar(origin: [f64; 2], [dx, dy]: [f64; 2], magnitude: f64) -> Option<Self> {
        let len = det::hypot(dx, dy);
        (len.is_finite() && len > 1e-12).then(|| Self {
            origin,
            direction: [dx / len, dy / len],
            magnitude,
        })
    }
}

impl ParametricLine<3> {
    /// A spatial line, or `None` for a degenerate direction.
    pub fn spatial(origin: [f64; 3], direction: [f64; 3], magnitude: f64) -> Option<Self> {
        Some(Self {
            origin,
            direction: unit(direction.into(), 1e-12)?.to_array(),
            magnitude,
        })
    }
}

impl<const N: usize> ParametricLine<N> {
    /// Evaluate the line at its parameter.
    pub fn at(&self, parameter: f64) -> [f64; N] {
        let mut point = self.origin;
        for (c, d) in point.iter_mut().zip(self.direction) {
            *c += parameter * self.magnitude * d;
        }
        point
    }
}

fn close<const N: usize>(a: &[f64; N], b: &[f64; N]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// Join sampled pieces without repeating a shared endpoint.
pub fn append_piece<const N: usize>(chain: &mut Vec<[f64; N]>, piece: Vec<[f64; N]>) {
    let skip = usize::from(
        chain
            .last()
            .zip(piece.first())
            .is_some_and(|(a, b)| close(a, b)),
    );
    chain.extend(piece.into_iter().skip(skip));
}

/// Remove a closing point repeated within tolerance. A ring needs at least three points.
pub fn open_ring(mut points: Ring) -> Option<Ring> {
    if points.len() > 1
        && points
            .first()
            .zip(points.last())
            .is_some_and(|(a, b)| close(a, b))
    {
        points.pop();
    }
    (points.len() >= 3).then_some(points)
}

fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// Centred rectangular outline inset by `wall` on each side (zero for the outer outline).
pub fn rectangle_ring(width: f64, height: f64, wall: f64) -> Ring {
    let (x, y) = (width / 2.0, height / 2.0);
    rectangle(-x + wall, -y + wall, x - wall, y - wall)
}

/// Centred circular outline, without a repeated endpoint.
pub fn circle_ring(radius: f64, sides: u16) -> Ring {
    if sides < 3 {
        return Vec::new();
    }
    (0..sides)
        .map(|i| {
            let t = f64::from(i) / f64::from(sides) * TAU;
            [radius * det::cos(t), radius * det::sin(t)]
        })
        .collect()
}

/// Concentric inner ring sharing the outer ring's sample positions.
pub fn inner_circle_ring(outer: &[[f64; 2]], radius: f64, wall: f64) -> Ring {
    outer
        .iter()
        .map(|p| p.map(|x| x * (radius - wall) / radius))
        .collect()
}

/// Centred I section with square fillets.
pub fn i_profile(width: f64, depth: f64, web: f64, flange: f64) -> Ring {
    let (w, d, tw) = (width / 2.0, depth / 2.0, web / 2.0);
    vec![
        [-w, -d],
        [w, -d],
        [w, -d + flange],
        [tw, -d + flange],
        [tw, d - flange],
        [w, d - flange],
        [w, d],
        [-w, d],
        [-w, d - flange],
        [-tw, d - flange],
        [-tw, -d + flange],
        [-w, -d + flange],
    ]
}

/// Centred lipped channel, web on the left and opening toward +X.
pub fn c_profile(depth: f64, width: f64, t: f64, girth: f64) -> Ring {
    let (hd, hw, g) = (depth / 2.0, width / 2.0, girth.max(t));
    vec![
        [-hw, -hd],
        [hw, -hd],
        [hw, -hd + g],
        [hw - t, -hd + g],
        [hw - t, -hd + t],
        [-hw + t, -hd + t],
        [-hw + t, hd - t],
        [hw - t, hd - t],
        [hw - t, hd - g],
        [hw, hd - g],
        [hw, hd],
        [-hw, hd],
    ]
}

/// Centred plain channel opening toward +X.
pub fn u_profile(depth: f64, width: f64, web: f64, flange: f64) -> Ring {
    let (hd, hw) = (depth / 2.0, width / 2.0);
    vec![
        [-hw, -hd],
        [hw, -hd],
        [hw, -hd + flange],
        [-hw + web, -hd + flange],
        [-hw + web, hd - flange],
        [hw, hd - flange],
        [hw, hd],
        [-hw, hd],
    ]
}

/// A rigid placement inside a (possibly scaled or reflected) map, inside a rigid placement.
pub struct Frame {
    outer: Placement,
    axes: [Vec3; 3],
    origin: Vec3,
    inner: Placement,
}

/// A map's images of the coordinate axes. An omitted Y axis completes a right-handed frame.
pub fn mapped_axes(
    x: Option<[f64; 3]>,
    y: Option<[f64; 3]>,
    z: Option<[f64; 3]>,
    scales: [f64; 3],
) -> [[f64; 3]; 3] {
    let normalized = |v: [f64; 3]| {
        let v = Vec3::from(v);
        unit(v, 1e-12).unwrap_or(v)
    };
    let x = x.map_or(Vec3::X, normalized);
    let z = z.map_or(Vec3::Z, normalized);
    let y = y.map_or_else(|| z.cross(x), normalized);
    let [sx, sy, sz] = scales;
    [x * sx, y * sy, z * sz].map(Vec3::to_array)
}

/// The placement, profile scales and depth of an orthogonally mapped linear sweep.
pub struct SweepImage {
    /// Right-handed placement; a reflection is accounted for by the profile scales.
    pub placement: Placement,
    /// Mapped direction expressed in that placement.
    pub direction: [f64; 3],
    /// Length along the mapped direction.
    pub depth: f64,
    scales: [f64; 2],
}

impl SweepImage {
    /// Map an outer or inner ring of the sweep into the right-handed section frame.
    pub fn ring(&self, ring: Ring) -> Ring {
        let [sx, sy] = self.scales;
        ring.into_iter().map(|[x, y]| [x * sx, y * sy]).collect()
    }
}

impl Frame {
    /// Rigid frame without an affine map.
    pub fn rigid(outer: Placement) -> Self {
        Self {
            outer,
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            origin: Vec3::ZERO,
            inner: Placement::default(),
        }
    }

    /// Affine map (images of X, Y, Z and origin) between two rigid placements.
    pub fn mapped(outer: Placement, map: Option<AxisMap>, inner: Placement) -> Self {
        let (axes, origin) = map.map_or(
            ([Vec3::X, Vec3::Y, Vec3::Z], Vec3::ZERO),
            |(axes, origin)| (axes.map(Vec3::from), origin.into()),
        );
        Self {
            outer,
            axes,
            origin,
            inner,
        }
    }

    fn turn(&self, [u, v, w]: [f64; 3]) -> Vec3 {
        let [x, y, z] = self.axes;
        x * u + y * v + z * w
    }

    fn shift(&self, point: [f64; 3]) -> [f64; 3] {
        (self.turn(point) + self.origin).to_array()
    }

    /// Carry a point through the whole frame.
    pub fn point(&self, point: [f64; 3]) -> [f64; 3] {
        self.outer
            .transform_point(self.shift(self.inner.transform_point(point)))
    }

    /// Fold the frame into one placement if it neither scales, shears nor reflects.
    pub fn as_placement(&self) -> Option<Placement> {
        let [x, y, z] = self.axes;
        let unit = |v: Vec3| (v.length_squared() - 1.0).abs() < 1e-9;
        let square = x.dot(y).abs() < 1e-9 && y.dot(z).abs() < 1e-9 && z.dot(x).abs() < 1e-9;
        let middle = Placement {
            origin: self.origin.to_array(),
            x_axis: x.to_array(),
            z_axis: z.to_array(),
        };
        (unit(x) && unit(y) && unit(z) && square && z.cross(x).dot(y) > 0.0)
            .then(|| Placement::compose(&self.outer, &Placement::compose(&middle, &self.inner)))
    }

    /// Map a sweep, keeping axial scales and reflections and refusing sheared or collapsed axes.
    pub fn sweep(
        &self,
        position: &Placement,
        direction: [f64; 3],
        depth: f64,
    ) -> Option<SweepImage> {
        let local = Placement::compose(&self.inner, position);
        let [x, y, z] = [local.x_axis, local.y_axis(), local.z_axis].map(|v| self.turn(v));
        let [sx, sy, sz] = [x, y, z].map(Vec3::length);
        if [sx, sy, sz].iter().any(|s| !s.is_finite() || *s < 1e-12) {
            return None;
        }
        let (x, y, z) = (x / sx, y / sy, z / sz);
        if x.dot(y).abs() > 1e-6 || y.dot(z).abs() > 1e-6 || z.dot(x).abs() > 1e-6 {
            return None;
        }
        let sy = if z.cross(x).dot(y) < 0.0 { -sy } else { sy };
        let local = Placement {
            origin: self.shift(local.origin),
            x_axis: x.to_array(),
            z_axis: z.to_array(),
        };
        let [dx, dy, dz] = direction;
        let stretched = Vec3::new(dx * sx, dy * sy, dz * sz);
        let stretch = stretched.length() / Vec3::from(direction).length().max(1e-12);
        Some(SweepImage {
            placement: Placement::compose(&self.outer, &local),
            direction: stretched.to_array(),
            depth: depth * stretch,
            scales: [sx, sy],
        })
    }
}

/// A section extruded along its own frame's Z direction.
pub struct RightPrism {
    /// Section coordinates in the placement's XY plane.
    pub section: Ring,
    /// Distance from base to top.
    pub depth: f64,
    /// Location and orientation of the base.
    pub placement: Placement,
}

/// An oriented half space with inward normal.
pub struct HalfSpacePlane {
    origin: Vec3,
    inward: Vec3,
}

/// Recover a rectangular prism from eight distinct corners and three perpendicular edges.
/// Coordinates within a micrometre on every axis describe the same corner.
pub fn box_from_corners(positions: &[[f64; 3]]) -> Option<RightPrism> {
    let near = |a: Vec3, b: Vec3| (a - b).to_array().iter().all(|d| d.abs() < 1e-3);
    let mut corners = Vec::new();
    for &p in positions {
        let p = Vec3::from(p);
        if !corners.iter().any(|&corner| near(p, corner)) {
            corners.push(p);
            if corners.len() > 8 {
                return None;
            }
        }
    }
    if corners.len() != 8 {
        return None;
    }
    let (&origin, others) = corners.split_first()?;
    let square = |a: Vec3, b: Vec3| a.dot(b).abs() < 1e-6 * a.length() * b.length();
    for (i, &p) in others.iter().enumerate() {
        let a = p - origin;
        for (j, &q) in others.iter().enumerate().skip(i + 1) {
            let b = q - origin;
            for &r in others.iter().skip(j + 1) {
                let c = r - origin;
                if !(square(a, b) && square(b, c) && square(a, c)) {
                    continue;
                }
                let spanned = (0..8u32).all(|mask| {
                    let p = origin
                        + a * f64::from(mask & 1)
                        + b * f64::from(mask >> 1 & 1)
                        + c * f64::from(mask >> 2 & 1);
                    corners.iter().any(|&corner| near(corner, p))
                });
                if spanned {
                    let (a, b) = if a.cross(b).dot(c) > 0.0 {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    return Some(RightPrism {
                        section: rectangle(0.0, 0.0, a.length(), b.length()),
                        depth: c.length(),
                        placement: Placement {
                            origin: origin.to_array(),
                            x_axis: (a / a.length()).to_array(),
                            z_axis: (c / c.length()).to_array(),
                        },
                    });
                }
            }
        }
    }
    None
}

fn end_boundary(triangles: &[[u32; 3]]) -> Option<Vec<u32>> {
    use std::collections::{BTreeMap, BTreeSet};

    let mut edges = BTreeSet::new();
    for &[a, b, c] in triangles {
        for (a, b) in [(a, b), (b, c), (c, a)] {
            if !edges.remove(&(b, a)) {
                edges.insert((a, b));
            }
        }
    }
    let start = edges.first()?.0;
    let n = edges.len();
    let onward: BTreeMap<_, _> = edges.into_iter().collect();
    if n < 3 || onward.len() != n {
        return None;
    }
    let mut ring = vec![start];
    let mut at = *onward.get(&start)?;
    while at != start && ring.len() < n {
        ring.push(at);
        at = *onward.get(&at)?;
    }
    (at == start && ring.len() == n).then_some(ring)
}

/// Recover a straight single-outline prism from a closed, welded, outward-oriented mesh.
/// Its cap vertices must share a plane, its side normals must be square to the axis, and
/// its reconstructed volume must agree with the volume enclosed by the triangles.
pub fn prism_from_faces(
    positions: &[[f64; 3]],
    triangles: &[[u32; 3]],
    volume: f64,
) -> Option<RightPrism> {
    if triangles.is_empty()
        || triangles.len() > MAX_PRISM_FACES
        || !volume.is_finite()
        || volume < 1e-6
    {
        return None;
    }
    let point = |index: u32| positions.get(index as usize).copied().map(Vec3::from);
    let mut normals = Vec::new();
    for &[a, b, c] in triangles {
        let (a, b, c) = (point(a)?, point(b)?, point(c)?);
        let n = (b - a).cross(c - a);
        let length = n.length();
        if length < 1e-9 || !length.is_finite() {
            return None;
        }
        normals.push(n / length);
    }
    let mut tried: Vec<Vec3> = Vec::new();
    'axis: for &way in &normals {
        if tried.iter().any(|known| known.dot(way).abs() > 1.0 - 1e-9) {
            continue;
        }
        if tried.len() >= 32 {
            break;
        }
        tried.push(way);
        let (mut near, mut far) = (Vec::new(), Vec::new());
        for (&t, n) in triangles.iter().zip(&normals) {
            match n.dot(way) {
                along if along > 1.0 - 1e-6 => far.push(t),
                along if along < -1.0 + 1e-6 => near.push(t),
                along if along.abs() > 1e-6 => continue 'axis,
                _ => {}
            }
        }
        let (Some(first_near), Some(first_far)) = (near.first(), far.first()) else {
            continue;
        };
        let level = |index| point(index).map(|p| way.dot(p));
        let (low, high) = (level(first_near[0])?, level(first_far[0])?);
        let flat = |end: &[[u32; 3]], at: f64| {
            end.iter()
                .flatten()
                .all(|&c| level(c).is_some_and(|l| (l - at).abs() < 1e-3))
        };
        let depth = high - low;
        if depth < 1e-6 || !flat(&near, low) || !flat(&far, high) {
            continue;
        }
        let Some(ring) = end_boundary(&near) else {
            continue;
        };
        let origin = point(*ring.first()?)?;
        let seed = [Vec3::X, Vec3::Y, Vec3::Z]
            .into_iter()
            .min_by(|a, b| a.dot(way).abs().total_cmp(&b.dot(way).abs()))?;
        let x = unit(seed.project_to_plane(way), 1e-12)?;
        let y = way.cross(x);
        let projected: Vec<_> = ring
            .iter()
            .map(|&c| {
                let relative = point(c)? - origin;
                Some(Vec3::new(relative.dot(x), relative.dot(y), 0.))
            })
            .collect::<Option<_>>()?;
        let area = crate::geom::geom_utility::p1::polygon_area(&projected, Vec3::Z)
            .ok()?
            .abs();
        if (area * depth - volume).abs() <= 1e-6 * volume + 1e-3 {
            return Some(RightPrism {
                section: projected.iter().map(|p| [p.x, p.y]).collect(),
                depth,
                placement: Placement {
                    origin: origin.to_array(),
                    x_axis: x.to_array(),
                    z_axis: way.to_array(),
                },
            });
        }
    }
    None
}

impl HalfSpacePlane {
    /// Half space whose inward normal follows (or opposes) the plane's local Z.
    pub fn from_plane(plane: &Placement, reversed: bool) -> Self {
        let normal = Vec3::from(plane.z_axis);
        Self {
            origin: plane.origin.into(),
            inward: if reversed { -normal } else { normal },
        }
    }

    /// A finite slab covering the part of `bounds` on the chosen side of the plane,
    /// or `None` when the box lies entirely outside. Padding keeps coincident side faces
    /// out of subsequent boolean operations.
    pub fn slab(&self, bounds: Bounds, reverse: bool, padding: f64) -> Option<RightPrism> {
        let z = unit(if reverse { -self.inward } else { self.inward }, 1e-12)?;
        let seed = if z.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let x = unit(seed.project_to_plane(z), 1e-12)?;
        let place = Placement {
            origin: self.origin.to_array(),
            x_axis: x.to_array(),
            z_axis: z.to_array(),
        };
        let extent = extent(bounds);
        let span = |axis| {
            let [lo, hi] = extent.span_along(self.origin, axis);
            (lo - padding, hi + padding)
        };
        let ((x0, x1), (y0, y1), (_, depth)) = (span(x), span(z.cross(x)), span(z));
        (depth > padding + 1e-6).then(|| RightPrism {
            section: rectangle(x0, y0, x1, y1),
            depth,
            placement: place,
        })
    }

    /// Extrude a polygonal boundary over the extent of `bounds`. A plane parallel to its
    /// ends trims the extrusion directly; a slant still needs the opposite slab subtracted.
    pub fn bounded_prism(
        &self,
        place: &Placement,
        ring: &[[f64; 2]],
        bounds: Bounds,
        padding: f64,
    ) -> Option<(RightPrism, bool)> {
        let axis = Vec3::from(place.z_axis);
        let [lo, hi] = extent(bounds).span_along(place.origin.into(), axis);
        let (mut from, mut to) = (lo - padding, hi + padding);
        let lean = self.inward.dot(axis);
        let square = lean.abs() > 1.0 - 1e-9;
        if square {
            let level = self.origin.distance_along(place.origin.into(), axis);
            if lean > 0.0 {
                from = from.max(level);
            } else {
                to = to.min(level);
            }
        }
        (to - from >= 1e-6).then(|| {
            (
                RightPrism {
                    section: ring.to_vec(),
                    depth: to - from,
                    placement: Placement {
                        origin: place.transform_point([0.0, 0.0, from]),
                        ..place.clone()
                    },
                },
                !square,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_trims_wrap_in_the_requested_direction() {
        let plane = CurvePlane::planar([0., 0.], [1., 0.]);
        for forward in [true, false] {
            let sign = if forward { 1. } else { -1. };
            let arc = plane.arc(1., 2. * TAU, sign * TAU / 4., forward, 36);
            assert_eq!(arc.len(), 10);
            assert!(arc.iter().all(|p| p[0] >= -1e-12 && sign * p[1] >= -1e-12));
            assert!((arc[9][1] - sign).abs() < 1e-12);
            assert_eq!(plane.arc(1., 2. * TAU, 0., forward, 36).len(), 37);
        }
    }

    #[test]
    fn a_spatial_arc_keeps_its_plane_and_chooses_the_side_through_the_middle_point() {
        let (a, b, c) = ([7., 3., 1.], [7., 1., 3.], [7., -1., 1.]);
        let points = spatial_arc_through(a, b, c, 20);
        assert_eq!((points.first(), points.last()), (Some(&a), Some(&c)));
        assert_eq!(points.len(), 11);
        assert!((Vec3::from(points[5]) - b.into()).length() < 1e-12);
        for [x, y, z] in points {
            assert!((x - 7.).abs() < 1e-12);
            assert!((det::hypot(y - 1., z - 1.) - 2.).abs() < 1e-12 && z >= 1. - 1e-12);
        }
        let line = [[1., 2., 3.], [2., 4., 6.], [3., 6., 9.]];
        assert_eq!(spatial_arc_through(line[0], line[1], line[2], 20), line);
    }

    #[test]
    fn nested_frames_keep_mirrored_sweep_points_and_refuse_shear() {
        let inner = Placement {
            origin: [4., -1., 5.],
            ..Placement::default()
        };
        let outer = Placement {
            origin: [8., 0., 3.],
            x_axis: [0., 1., 0.],
            ..Placement::default()
        };
        let map = mapped_axes(None, None, None, [2., -3., 5.]);
        let frame = Frame::mapped(outer.clone(), Some((map, [1., 2., 0.])), inner.clone());
        assert!(frame.as_placement().is_none());
        let image = frame
            .sweep(&Placement::default(), [0., 0., 1.], 4.)
            .unwrap();
        let profile = image.ring(vec![[3., 2.]]);
        let [x, y] = profile[0];
        assert_eq!(
            image.placement.transform_point([x, y, image.depth]),
            frame.point([3., 2., 4.])
        );
        let shear = [[1., 0., 0.], [0.2, 1., 0.], [0., 0., 1.]];
        let sheared = Frame::mapped(outer, Some((shear, [0.; 3])), inner);
        assert!(sheared
            .sweep(&Placement::default(), [0., 0., 1.], 4.)
            .is_none());
    }

    #[test]
    fn a_triangle_prism_needs_two_planar_ends_and_matching_volume() {
        let points = [
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 3., 0.],
            [0., 0., 4.],
            [2., 0., 4.],
            [0., 3., 4.],
        ];
        let faces = [
            [0, 2, 1],
            [3, 4, 5],
            [0, 1, 4],
            [0, 4, 3],
            [1, 2, 5],
            [1, 5, 4],
            [2, 0, 3],
            [2, 3, 5],
        ];
        let prism = prism_from_faces(&points, &faces, 12.).unwrap();
        assert_eq!(prism.depth, 4.);
        assert_eq!(prism.section.len(), 3);
        assert!(prism_from_faces(&points, &faces, 8.).is_none());
        let mut malformed = faces;
        malformed[0][1] = 15;
        assert!(prism_from_faces(&points, &malformed, 12.).is_none());
    }

    #[test]
    fn a_bounded_half_space_uses_the_plane_to_trim_the_prism_end() {
        let plane = Placement {
            origin: [0., 0., 7.],
            ..Placement::default()
        };
        let boundary = rectangle_ring(2., 6., 0.);
        let bounds = ([0., 0., 5.], [1., 1., 9.]);
        let (p, needs_clip) = HalfSpacePlane::from_plane(&plane, true)
            .bounded_prism(&Placement::default(), &boundary, bounds, 1.)
            .unwrap();
        assert!(!needs_clip);
        assert_eq!(p.placement.origin, [0., 0., 4.]);
        assert_eq!(p.depth, 3.);
        assert!(HalfSpacePlane::from_plane(&plane, false)
            .slab(([0.; 3], [1.; 3]), false, 1.)
            .is_none());
    }
}
