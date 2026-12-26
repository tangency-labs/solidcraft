//! Control-cage coordinates and topology for subdivision primitive families.
//! All sampling counts are bounded before constructing coordinates or faces.

use solidcore_kernel::geom::affine_fit;
use solidcore_kernel::math::det;
use solidcore_kernel::{Result, SolidError, Vec3};
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

pub mod bevel;
pub mod bridge;
pub mod extrusion;
pub mod interpolate;
pub mod projection;
pub mod pull;
pub mod smooth;

/// Maximum number of authored path points accepted by a primitive cage.
pub const MAX_PATH_POINTS: usize = 128;
/// Maximum number of controls accepted by cage operations.
pub const MAX_POINTS: usize = 40_000;
/// Maximum number of faces accepted by cage operations.
pub const MAX_FACES: usize = 30_000;

/// Primitive control-cage topology.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Primitive {
    /// A rectangular solid.
    Box,
    /// An open rectangular grid.
    Plane,
    /// A spherified cube.
    Quadball,
    /// A cylinder with quad end caps.
    Cylinder,
    /// A latitude-longitude sphere with quad poles.
    Sphere,
    /// A periodic torus.
    Torus,
    /// A hollow, closed tube.
    Tube,
    /// A capped pipe on an open sampled path.
    Pipe,
}

/// A generated control cage before authoring creases or hierarchy.
pub struct CageGeometry {
    /// Control coordinates in millimetres.
    pub points: Vec<Vec3>,
    /// Oriented quad faces indexing the controls.
    pub faces: Vec<Vec<usize>>,
}

fn bad(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: "form cage",
        reason,
    }
}

fn finite(v: Vec3) -> bool {
    v.to_array().into_iter().all(f64::is_finite)
}

fn unit(v: Vec3) -> Option<Vec3> {
    let length = v.length();
    (length.is_finite() && length > 1e-9).then(|| v / length)
}

fn perpendicular(v: Vec3) -> Result<Vec3> {
    let axis = if v.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    unit(v.cross(axis)).ok_or_else(|| bad("pipe frame"))
}

/// Check the authored size and sampling metadata independently of cage generation.
pub fn validate(
    dimensions: [f64; 3],
    segments: [usize; 3],
    radii: [f64; 2],
    path: &[Vec3],
) -> Result<()> {
    if dimensions.iter().any(|v| !(0.1..=10_000.0).contains(v))
        || segments.iter().any(|n| !(1..=16).contains(n))
    {
        return Err(bad(
            "primitive dimensions must be 0.1..10000 mm and segments 1..16",
        ));
    }
    if radii.iter().any(|r| !(0.0..=10_000.0).contains(r))
        || path.len() > MAX_PATH_POINTS
        || path.iter().any(|&p| !finite(p) || p.length() > 100_000.0)
    {
        return Err(bad(
            "primitive metadata must contain finite bounded radii and path points",
        ));
    }
    Ok(())
}

/// Generate a bounded cage. Face and vertex ordering are stable across rebuilds.
pub fn build(
    kind: Primitive,
    dimensions: [f64; 3],
    segments: [usize; 3],
    radii: [f64; 2],
    path: &[Vec3],
) -> Result<CageGeometry> {
    validate(dimensions, segments, radii, path)?;
    let [width, _, height] = dimensions;
    let [around, along, _] = segments;
    let [outer, inner] = radii;
    let radius = width / 2.0;
    match kind {
        Primitive::Box => Ok(box_grid(dimensions, segments, false)),
        Primitive::Plane => Ok(box_grid(dimensions, segments, true)),
        Primitive::Quadball => {
            let mut cage = box_grid([2.0; 3], [around; 3], false);
            for p in &mut cage.points {
                let (x, y, z) = (p.x, p.y, p.z);
                let (xx, yy, zz) = (x * x, y * y, z * z);
                *p = Vec3::new(
                    x * (1.0 - yy / 2.0 - zz / 2.0 + yy * zz / 3.0).max(0.0).sqrt(),
                    y * (1.0 - zz / 2.0 - xx / 2.0 + zz * xx / 3.0).max(0.0).sqrt(),
                    z * (1.0 - xx / 2.0 - yy / 2.0 + xx * yy / 3.0).max(0.0).sqrt(),
                ) * radius;
            }
            Ok(cage)
        }
        Primitive::Cylinder => Ok(cylinder(radius, height, around, along)),
        Primitive::Sphere => Ok(sphere(radius, around, along)),
        Primitive::Torus => torus(outer, inner, around, along),
        Primitive::Tube => tube(outer, inner, height, around, along),
        Primitive::Pipe => pipe(radius, path, around, along, height),
    }
}

/// Legacy radially projected cube grid. It shares Box's stable vertex/face
/// order; this is distinct from the latitude-longitude Sphere primitive.
pub fn radial_box(size: f64, spans: usize) -> Result<CageGeometry> {
    if !size.is_finite() || !(0.1..=10_000.0).contains(&size) || !(1..=4).contains(&spans) {
        return Err(bad("size must be 0.1..10000 mm and spans 1..4"));
    }
    let mut cage = box_grid([size; 3], [spans; 3], false);
    for point in &mut cage.points {
        *point = unit(*point).unwrap_or(Vec3::Z) * (size * 0.5);
    }
    Ok(cage)
}

fn pipe_section([u0, v0]: [Vec3; 2], [u1, v1]: [Vec3; 2], t: f64) -> Result<[Vec3; 3]> {
    let u = u0 * (1.0 - t) + u1 * t;
    let v = v0 * (1.0 - t) + v1 * t;
    affine_fit::frame(u, v).ok_or_else(|| bad("pipe frame flips"))
}

fn box_grid(d: [f64; 3], n: [usize; 3], plane: bool) -> CageGeometry {
    let [nx, ny, nz] = n.map(|v| v as i32);
    let [dx, dy, dz] = d;
    let plane_frame = [([0, 0, 0], [1, 0, 0], [0, 1, 0], nx, ny)];
    let box_frames = [
        ([0, 0, nz], [1, 0, 0], [0, 1, 0], nx, ny),
        ([0, ny, nz], [1, 0, 0], [0, 0, -1], nx, nz),
        ([nx, 0, 0], [0, 1, 0], [0, 0, 1], ny, nz),
        ([0, 0, 0], [0, 1, 0], [1, 0, 0], ny, nx),
        ([0, 0, 0], [1, 0, 0], [0, 0, 1], nx, nz),
        ([0, 0, 0], [0, 0, 1], [0, 1, 0], nz, ny),
    ];
    let frames = if plane {
        plane_frame.as_slice()
    } else {
        box_frames.as_slice()
    };
    let mut points = Vec::new();
    let mut faces = Vec::new();
    let mut ids = BTreeMap::new();
    for &([ox, oy, oz], [ux, uy, uz], [vx, vy, vz], ns, nt) in frames {
        for t in 0..nt {
            for s in 0..ns {
                let mut face = [0; 4];
                for (slot, (a, b)) in
                    face.iter_mut()
                        .zip([(s, t), (s + 1, t), (s + 1, t + 1), (s, t + 1)])
                {
                    let k = [
                        ox + a * ux + b * vx,
                        oy + a * uy + b * vy,
                        oz + a * uz + b * vz,
                    ];
                    let id = *ids.entry(k).or_insert_with(|| {
                        let id = points.len();
                        let [x, y, z] = k;
                        points.push(Vec3::new(
                            (f64::from(x) / f64::from(nx) - 0.5) * dx,
                            (f64::from(y) / f64::from(ny) - 0.5) * dy,
                            if plane {
                                0.0
                            } else {
                                (f64::from(z) / f64::from(nz) - 0.5) * dz
                            },
                        ));
                        id
                    });
                    *slot = id;
                }
                faces.push(face.to_vec());
            }
        }
    }
    CageGeometry { points, faces }
}
fn cylinder(radius: f64, height: f64, sides: usize, layers: usize) -> CageGeometry {
    let mut c = box_grid(
        [2.0 * radius, 2.0 * radius, height],
        [2 * sides, 2 * sides, layers],
        false,
    );
    for p in &mut c.points {
        let distance = p.x.abs().max(p.y.abs());
        if distance > radius * 1e-12 {
            let (u, v) = (p.x / distance, p.y / distance);
            let angle = if u.abs() >= v.abs() {
                if u >= 0.0 {
                    PI / 4.0 * v
                } else {
                    PI - PI / 4.0 * v
                }
            } else if v >= 0.0 {
                PI / 2.0 - PI / 4.0 * u
            } else {
                -PI / 2.0 + PI / 4.0 * u
            };
            p.x = distance * det::cos(angle);
            p.y = distance * det::sin(angle);
        }
    }
    c
}
fn sphere(radius: f64, longitude: usize, latitude: usize) -> CageGeometry {
    let n = 8 * longitude;
    let rings = 4 * latitude - 1;
    let mut points = vec![Vec3::Z * radius];
    for j in 1..=rings {
        let a = PI * j as f64 / (rings + 1) as f64;
        for i in 0..n {
            let b = TAU * i as f64 / n as f64;
            points.push(
                Vec3::new(
                    det::sin(a) * det::cos(b),
                    det::sin(a) * det::sin(b),
                    det::cos(a),
                ) * radius,
            );
        }
    }
    let south = points.len();
    points.push(-Vec3::Z * radius);
    let at = |r: usize, i: usize| 1 + r * n + i.checked_rem(n).unwrap_or(0);
    let mut faces = Vec::new();
    for i in (0..n).step_by(2) {
        faces.push([0, at(0, i), at(0, i + 1), at(0, i + 2)].to_vec());
    }
    for j in 0..rings - 1 {
        for i in 0..n {
            faces.push([at(j, i), at(j + 1, i), at(j + 1, i + 1), at(j, i + 1)].to_vec());
        }
    }
    for i in (0..n).step_by(2) {
        faces.push(
            [
                south,
                at(rings - 1, i + 2),
                at(rings - 1, i + 1),
                at(rings - 1, i),
            ]
            .to_vec(),
        );
    }
    CageGeometry { points, faces }
}
fn torus(major: f64, minor: f64, u: usize, v: usize) -> Result<CageGeometry> {
    if !major.is_finite()
        || !minor.is_finite()
        || minor <= 0.0
        || major <= minor
        || major + minor > 10_000.0
    {
        return Err(bad("torus requires 0 < minor radius < major radius"));
    }
    let (n, m) = (4 * u, 4 * v);
    let mut points = Vec::with_capacity(n * m);
    for i in 0..n {
        let a = TAU * i as f64 / n as f64;
        for j in 0..m {
            let b = TAU * j as f64 / m as f64;
            let r = major + minor * det::cos(b);
            points.push(Vec3::new(
                r * det::cos(a),
                r * det::sin(a),
                minor * det::sin(b),
            ));
        }
    }
    let at =
        |i: usize, j: usize| (i.checked_rem(n).unwrap_or(0)) * m + j.checked_rem(m).unwrap_or(0);
    let mut faces = Vec::with_capacity(n * m);
    for i in 0..n {
        for j in 0..m {
            faces.push([at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)].to_vec());
        }
    }
    Ok(CageGeometry { points, faces })
}
fn tube(outer: f64, inner: f64, height: f64, sides: usize, layers: usize) -> Result<CageGeometry> {
    if !outer.is_finite()
        || !inner.is_finite()
        || inner <= 0.0
        || outer <= inner
        || outer > 10_000.0
    {
        return Err(bad("tube requires 0 < inner radius < outer radius"));
    }
    let n = 4 * sides;
    let wall = (layers + 1) * n;
    let mut points = Vec::with_capacity(2 * wall);
    for radius in [outer, inner] {
        for j in 0..=layers {
            for i in 0..n {
                let a = TAU * i as f64 / n as f64;
                points.push(Vec3::new(
                    radius * det::cos(a),
                    radius * det::sin(a),
                    height * (j as f64 / layers as f64 - 0.5),
                ));
            }
        }
    }
    let at = |inside: bool, j: usize, i: usize| {
        usize::from(inside) * wall + j * n + i.checked_rem(n).unwrap_or(0)
    };
    let mut faces = Vec::new();
    for j in 0..layers {
        for i in 0..n {
            faces.push(
                [
                    at(false, j, i),
                    at(false, j, i + 1),
                    at(false, j + 1, i + 1),
                    at(false, j + 1, i),
                ]
                .to_vec(),
            );
            faces.push(
                [
                    at(true, j, i),
                    at(true, j + 1, i),
                    at(true, j + 1, i + 1),
                    at(true, j, i + 1),
                ]
                .to_vec(),
            );
        }
    }
    for i in 0..n {
        faces.push(
            [
                at(false, layers, i),
                at(false, layers, i + 1),
                at(true, layers, i + 1),
                at(true, layers, i),
            ]
            .to_vec(),
        );
        faces.push(
            [
                at(false, 0, i + 1),
                at(false, 0, i),
                at(true, 0, i),
                at(true, 0, i + 1),
            ]
            .to_vec(),
        );
    }
    Ok(CageGeometry { points, faces })
}
fn pipe(
    radius: f64,
    input: &[Vec3],
    sides: usize,
    samples: usize,
    height: f64,
) -> Result<CageGeometry> {
    let default = [
        Vec3::new(0., 0., -height / 2.),
        Vec3::ZERO,
        Vec3::new(height / 3., 0., height / 2.),
    ];
    let path = if input.is_empty() {
        &default[..]
    } else {
        input
    };
    if !(2..=MAX_PATH_POINTS).contains(&path.len()) {
        return Err(bad("pipe requires 2..128 finite path points"));
    }
    let mut directions = Vec::new();
    let mut lengths = Vec::new();
    let mut total = 0.0;
    for edge in path.windows(2) {
        let [a, b] = edge else { continue };
        let delta = *b - *a;
        let len = delta.length();
        let direction = unit(delta).ok_or_else(|| bad("pipe path has coincident points"))?;
        directions.push(direction);
        lengths.push(len);
        total += len;
    }
    let layers = samples * (path.len() - 1);
    if layers > 256 {
        return Err(bad("pipe path sample budget exceeded"));
    }
    // The capped cylinder has two square quad grids and four side grids.
    let side = 2 * sides;
    let face_count = 2 * side * side + 4 * side * layers;
    if face_count > MAX_FACES {
        return Err(bad("pipe cage exceeds the editable face budget"));
    }
    let mut frames = Vec::new();
    let mut previous = *directions.first().ok_or_else(|| bad("empty pipe path"))?;
    let mut u = perpendicular(previous)?;
    for i in 0..path.len() {
        let tangent = match (
            i.checked_sub(1).and_then(|j| directions.get(j)),
            directions.get(i),
        ) {
            (Some(a), Some(b)) => {
                unit(*a + *b).ok_or_else(|| bad("pipe path reverses direction"))?
            }
            (Some(a), None) => *a,
            (None, Some(b)) => *b,
            _ => return Err(bad("pipe frame")),
        };
        // Projection loses the transported direction when u meets the next
        // tangent; the existing minimal rotation stays continuous there.
        u = crate::form_pipe::sweep::transport(u, previous, tangent)?;
        previous = tangent;
        frames.push((u, tangent.cross(u)));
    }
    let mut cage = cylinder(radius, total, sides, layers);
    for p in &mut cage.points {
        let mut distance = p.z + total / 2.0;
        let mut segment = 0;
        while segment + 1 < lengths.len() && distance > lengths.get(segment).copied().unwrap_or(0.0)
        {
            distance -= lengths.get(segment).copied().unwrap_or(0.0);
            segment += 1;
        }
        let length = lengths
            .get(segment)
            .copied()
            .ok_or_else(|| bad("pipe segment"))?;
        let t = (distance / length).clamp(0.0, 1.0);
        let a = *path.get(segment).ok_or_else(|| bad("pipe segment"))?;
        let b = *path.get(segment + 1).ok_or_else(|| bad("pipe segment"))?;
        let (u0, v0) = *frames.get(segment).ok_or_else(|| bad("pipe frame"))?;
        let (u1, v1) = *frames.get(segment + 1).ok_or_else(|| bad("pipe frame"))?;
        let [up, vp, _] = pipe_section([u0, v0], [u1, v1], t)?;
        *p = a * (1.0 - t) + b * t + up * p.x + vp * p.y;
    }
    Ok(cage)
}

/// Twice a face's vector area, taken about its first corner so that it keeps its digits far from
/// the origin. `corner` gives a control's position. `None` for a face of fewer than three corners.
fn vector_area(face: &[usize], corner: impl Fn(usize) -> Result<Vec3>) -> Result<Option<Vec3>> {
    let &[first, second, _, ..] = face else {
        return Ok(None);
    };
    let origin = corner(first)?;
    let mut last = corner(second)? - origin;
    let mut area = Vec3::ZERO;
    for &index in face.iter().skip(2) {
        let next = corner(index)? - origin;
        area += last.cross(next);
        last = next;
    }
    Ok(Some(area))
}

/// The normal at each control, as long as twice the area of the faces around it: the sum of their
/// vector areas ([`vector_area`]). Zero for a control no face uses.
fn control_normals(points: &[Vec3], faces: &[Vec<usize>]) -> Result<Vec<Vec3>> {
    if points.len() > MAX_POINTS || faces.len() > MAX_FACES {
        return Err(bad("control normal budget exceeded"));
    }
    let mut normals = vec![Vec3::ZERO; points.len()];
    let point = |index: usize| {
        points
            .get(index)
            .copied()
            .filter(|&p| finite(p))
            .ok_or_else(|| bad("invalid normal control"))
    };
    for face in faces {
        let normal = vector_area(face, point)?
            .ok_or_else(|| bad("control normals need at least three corners"))?;
        for &index in face {
            *normals
                .get_mut(index)
                .ok_or_else(|| bad("invalid normal control"))? += normal;
        }
    }
    Ok(normals)
}

/// Displace each control by a fixed distance along its area-weighted incident face normal.
pub fn offset_controls(points: &[Vec3], faces: &[Vec<usize>], distance: f64) -> Result<Vec<Vec3>> {
    if !distance.is_finite() || faces.iter().any(|face| face.len() != 4) {
        return Err(bad("control offsets need quad faces and a finite distance"));
    }
    points
        .iter()
        .zip(control_normals(points, faces)?)
        .map(|(&p, normal)| {
            let n = unit(normal).ok_or_else(|| bad("undefined vertex normal"))?;
            let moved = p + n * distance;
            if !finite(moved) {
                return Err(bad("offset control is not finite"));
            }
            Ok(moved)
        })
        .collect()
}

/// Whether the corners of a face lie on one line, so that the face has no area: every corner
/// within a millionth of the face's size of the line through its two ends. The ends are the
/// same in whatever order the corners come: the corner farthest from the first one in
/// coordinate order (x, then y, then z), and the corner farthest from that one; the size is the
/// distance between the two. For corners on one line, and for any three corners, these are the
/// two farthest apart. A few passes, so the work grows with the number of corners. Corners are
/// measured from the least corner of the box around them in units of its longest side, so no
/// absolute length enters and a face of any size is told the same way. Corners that all
/// coincide lie on one line too; so does a face with a corner that is not finite, or with
/// corners too far apart for a side of that box to be finite, as nothing can be built on it.
pub fn on_one_line(corners: &[Vec3]) -> bool {
    let Some(&first) = corners.first() else {
        return true;
    };
    if !corners.iter().all(|&p| finite(p)) {
        return true;
    }
    let (low, high) = corners.iter().fold((first, first), |(low, high), p| {
        (
            Vec3::new(low.x.min(p.x), low.y.min(p.y), low.z.min(p.z)),
            Vec3::new(high.x.max(p.x), high.y.max(p.y), high.z.max(p.z)),
        )
    });
    let side = (high - low).max_dimension();
    if !(side.is_finite() && side > 0.0) {
        return true;
    }
    let local = || corners.iter().map(move |&p| (p - low) / side);
    // By x, then y, then z, as numbers, so that a minus zero is a zero. All are finite here.
    let order = |p: Vec3, q: Vec3| {
        p.to_array()
            .partial_cmp(&q.to_array())
            .unwrap_or(std::cmp::Ordering::Equal)
    };
    // Of corners equally far away, the first in coordinate order.
    let farthest_from = |from: Vec3| {
        local().max_by(|&p, &q| {
            from.distance(p)
                .total_cmp(&from.distance(q))
                .then_with(|| order(q, p))
        })
    };
    let Some(end) = local().min_by(|&p, &q| order(p, q)).and_then(farthest_from) else {
        return true;
    };
    let Some(start) = farthest_from(end) else {
        return true;
    };
    let chord = end - start;
    // A corner's distance from the line is |offset x chord| / |chord|.
    local().all(|p| (p - start).cross(chord).length() <= 1e-6 * chord.length_squared())
}

/// Construct the two homogeneous rows of a regular ruled strip on an oriented seam.
/// Positive weights and strictly increasing projected controls certify transversality.
pub fn ruled_strip(seam: &[[f64; 4]], delta: Vec3) -> Result<Vec<[f64; 4]>> {
    let direction =
        unit(delta).ok_or_else(|| bad("trim extrusion requires finite nonzero displacement"))?;
    if !(2..=16_384).contains(&seam.len()) {
        return Err(bad("invalid trim extrusion control count"));
    }
    let projected = seam
        .iter()
        .map(|&[x, y, z, w]| {
            let point = Vec3::new(x / w, y / w, z / w);
            if w <= f64::MIN_POSITIVE || !w.is_finite() || !finite(point) {
                return Err(bad("invalid trim spline weight"));
            }
            Ok(point)
        })
        .collect::<Result<Vec<_>>>()?;
    let start = *projected.first().ok_or_else(|| bad("empty trim spline"))?;
    let end = *projected.last().ok_or_else(|| bad("empty trim spline"))?;
    let chord = end - start;
    let axis = unit(chord - direction * chord.dot(direction))
        .ok_or_else(|| bad("trim extrusion runs along the seam"))?;
    if projected
        .windows(2)
        .any(|pair| matches!(pair, [a, b] if (*b - *a).dot(axis) <= 1e-12))
    {
        return Err(bad("trim extrusion needs a regular transverse seam"));
    }
    let mut controls = seam.to_vec();
    for (&[x, y, z, w], p) in seam.iter().zip(projected) {
        let q = p + delta;
        if !finite(q) || q.x.abs().max(q.y.abs()).max(q.z.abs()) > 100_000.0 {
            return Err(bad(
                "trim extrusion coordinates must remain within 100000 mm",
            ));
        }
        let moved = Vec3::new(x, y, z) + delta * w;
        if !finite(moved) {
            return Err(bad(
                "trim extrusion homogeneous controls must remain finite",
            ));
        }
        controls.push([moved.x, moved.y, moved.z, w]);
    }
    Ok(controls)
}

/// A flat grid of `columns` by `rows` points, 10 mm apart, numbered row by row from the
/// origin, and its quads: the sheet the tests of Smooth and Interpolate work on.
#[cfg(test)]
fn grid(columns: usize, rows: usize) -> (Vec<Vec3>, Vec<Vec<usize>>) {
    let points = (0..rows)
        .flat_map(|row| {
            (0..columns).map(move |column| Vec3::new(10.0 * column as f64, 10.0 * row as f64, 0.0))
        })
        .collect();
    let faces = (0..rows - 1)
        .flat_map(|row| {
            (0..columns - 1).map(move |column| {
                let first = row * columns + column;
                vec![first, first + 1, first + columns + 1, first + columns]
            })
        })
        .collect();
    (points, faces)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_on_one_line_are_told_within_a_millionth_of_the_face_size() {
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        // Three and four corners in a row, in any order along it.
        assert!(on_one_line(&[at(0.0, 0.0), at(10.0, 0.0), at(20.0, 0.0)]));
        let row = [at(10.0, 0.0), at(30.0, 0.0), at(0.0, 0.0), at(20.0, 0.0)];
        assert!(on_one_line(&row));
        // A slanted row, out of the XY plane: (1, 2, 3) steps.
        let step = Vec3::new(1.0, 2.0, 3.0);
        assert!(on_one_line(&[step, step * 2.0, step * 5.0]));
        // The two ends are 20 apart, so a millionth of the face's size is 2e-5: the middle
        // corner 1e-5 off the line is on it, 1e-4 off is not.
        assert!(on_one_line(&[at(0.0, 0.0), at(10.0, 1e-5), at(20.0, 0.0)]));
        assert!(!on_one_line(&[at(0.0, 0.0), at(10.0, 1e-4), at(20.0, 0.0)]));
        // A triangle, a square and a crossed square span an area.
        assert!(!on_one_line(&[at(0.0, 0.0), at(10.0, 0.0), at(0.0, 10.0)]));
        let square = [at(0.0, 0.0), at(10.0, 0.0), at(10.0, 10.0), at(0.0, 10.0)];
        let crossed = [at(0.0, 0.0), at(10.0, 10.0), at(10.0, 0.0), at(0.0, 10.0)];
        assert!(!on_one_line(&square));
        assert!(!on_one_line(&crossed));
        // Coinciding, missing and unfinite corners give no face either.
        assert!(on_one_line(&[at(5.0, 5.0); 3]));
        assert!(on_one_line(&[]));
        let unfinite = [at(0.0, 0.0), at(f64::NAN, 0.0), at(0.0, 10.0)];
        assert!(on_one_line(&unfinite));
    }

    /// Every order of `corners`: 6 of three, 24 of four.
    fn orders(corners: &[Vec3]) -> Vec<Vec<Vec3>> {
        let n = corners.len();
        (0..n.pow(n as u32))
            .map(|code| {
                (0..n)
                    .map(|place| code / n.pow(place as u32) % n)
                    .collect::<Vec<_>>()
            })
            .filter(|picks| (0..n).all(|corner| picks.contains(&corner)))
            .map(|picks| picks.iter().map(|&corner| corners[corner]).collect())
            .collect()
    }

    #[test]
    fn corners_on_one_line_are_told_the_same_in_every_order() {
        // Ends 10 000 apart, so a millionth of the face's size is 0.01: a corner 0.008 off the
        // line between them is on it and one 0.012 off is not, whichever corner comes first. In
        // the second face the middle corner is also the first in coordinate order.
        for (off, on_it) in [(0.008, true), (0.012, false)] {
            let along_x = [Vec3::ZERO, Vec3::X * 10_000.0, Vec3::new(5_000.0, off, 0.0)];
            let along_y = [
                Vec3::ZERO,
                Vec3::Y * 10_000.0,
                Vec3::new(-off, 5_000.0, 0.0),
            ];
            for face in [along_x, along_y] {
                let all = orders(&face);
                assert_eq!(all.len(), 6);
                for corners in all {
                    assert_eq!(on_one_line(&corners), on_it, "{corners:?}");
                }
            }
            // Four corners: one 0.008 off the line to +Y, the other by `off` to -Z.
            let four = [
                Vec3::ZERO,
                Vec3::X * 10_000.0,
                Vec3::new(4_000.0, 0.008, 0.0),
                Vec3::new(7_000.0, 0.0, -off),
            ];
            let all = orders(&four);
            assert_eq!(all.len(), 24);
            for corners in all {
                assert_eq!(on_one_line(&corners), on_it, "{corners:?}");
            }
        }
        // A zero and a minus zero are the same coordinate: ends 1 apart, the other corners 0.8e-6
        // and 0.9e-6 off the line between them, so on it in every order.
        let (w, o) = (0.8e-6, 0.9e-6);
        let zeros = [
            Vec3::ZERO,
            Vec3::new(-0.0, 1.0 / 3.0, -w),
            Vec3::Y,
            Vec3::new(0.0, 1.0 - o * o, o),
        ];
        for corners in orders(&zeros) {
            assert!(on_one_line(&corners), "{corners:?}");
        }
    }

    #[test]
    fn corners_on_one_line_are_told_at_any_size_of_face() {
        // A right triangle, a row of three, and rows with the middle corner off the line, from
        // half a nanometre and far below it to far above any model. The ends of the rows are
        // 2 sizes apart, so a millionth of the face's size is 2e-6 sizes.
        for size in [5e-10, 1e-200, 1.0, 1e200] {
            let triangle = [Vec3::ZERO, Vec3::X * size, Vec3::Y * size];
            assert!(!on_one_line(&triangle), "{size}");
            let row = |off: f64| {
                [
                    Vec3::ZERO,
                    Vec3::new(size, off * size, 0.0),
                    Vec3::X * (2.0 * size),
                ]
            };
            assert!(on_one_line(&row(0.0)), "{size}");
            assert!(on_one_line(&row(1e-6)), "{size}");
            assert!(!on_one_line(&row(4e-6)), "{size}");
        }
        // Corners too far apart for their distance to be finite give no face.
        let apart = [Vec3::X * -1.5e308, Vec3::X * 1.5e308, Vec3::Y * 1.5e308];
        assert!(on_one_line(&apart));
    }

    #[test]
    fn radial_box_reuses_canonical_cube_ids_and_preserves_its_radius() {
        for spans in 1..=4 {
            let radial = radial_box(2.0, spans).unwrap();
            let cube = build(Primitive::Box, [2.0; 3], [spans; 3], [0.0; 2], &[]).unwrap();
            assert_eq!(radial.faces, cube.faces);
            assert_eq!(radial.points.len(), cube.points.len());
            for (point, source) in radial.points.iter().zip(&cube.points) {
                assert!((point.length() - 1.0).abs() < 1e-14);
                assert!(point.cross(*source).length() < 1e-14);
                assert!(point.dot(*source) > 0.0);
            }
        }
        assert!(radial_box(f64::NAN, 1).is_err());
        assert!(radial_box(2.0, usize::MAX).is_err());
    }

    #[test]
    fn pipe_sections_have_perpendicular_axes_through_nonplanar_turns() {
        let a = [Vec3::X, Vec3::Y];
        let b = [Vec3::Y, Vec3::Z];
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let axes = pipe_section(a, b, t).unwrap();
            assert!(affine_fit::proper_axes(axes, 1e-12));
            assert!(axes[0].cross(a[0] * (1.0 - t) + b[0] * t).length() < 1e-12);
        }
        assert!(pipe_section(a, [-a[0], -a[1]], 0.5).is_err());
    }

    #[test]
    fn pipe_face_budget_counts_the_end_caps_and_side_grids() {
        let path: Vec<_> = (0..17).map(|i| Vec3::Z * f64::from(i)).collect();
        assert!(matches!(
            build(Primitive::Pipe, [8.0; 3], [16, 16, 1], [0.0; 2], &path),
            Err(SolidError::InvalidInput {
                reason: "pipe cage exceeds the editable face budget",
                ..
            })
        ));
        let valid = build(Primitive::Pipe, [8.0; 3], [16, 13, 1], [0.0; 2], &path).unwrap();
        assert_eq!(valid.faces.len(), 2 * 32 * 32 + 4 * 32 * 13 * 16);
    }

    #[test]
    fn a_box_keeps_stable_oriented_faces_and_quadball_projects_to_its_radius() {
        let dims = [8.0, 10.0, 12.0];
        let box_cage = build(Primitive::Box, dims, [1; 3], [0.0; 2], &[]).unwrap();
        assert_eq!(box_cage.points.len(), 8);
        assert_eq!(box_cage.faces.len(), 6);
        assert_eq!(box_cage.faces[0], [0, 1, 2, 3]);
        assert_eq!(box_cage.points[0], Vec3::new(-4.0, -5.0, 6.0));
        assert!(build(Primitive::Sphere, dims, [usize::MAX; 3], [0.0; 2], &[]).is_err());
        let round = build(Primitive::Quadball, dims, [3; 3], [0.0; 2], &[]).unwrap();
        assert!(round
            .points
            .iter()
            .all(|point| (point.length() - 4.0).abs() < 1e-12));
    }

    #[test]
    fn flat_quad_control_offsets_follow_their_oriented_normal() {
        let points = [Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y];
        assert_eq!(
            offset_controls(&points, &[vec![0, 1, 2, 3]], -0.25).unwrap(),
            points.map(|point| point - Vec3::Z * 0.25)
        );
        assert!(offset_controls(&points, &[vec![0, 1, 2, 4]], 0.25).is_err());
    }

    #[test]
    fn ruled_strip_keeps_exact_rational_rows_and_rejects_a_parallel_move() {
        let seam = [[0.0, 0.0, 0.0, 1.0], [4.0, 0.0, 0.0, 2.0]];
        assert_eq!(
            ruled_strip(&seam, Vec3::Z).unwrap(),
            [seam[0], seam[1], [0.0, 0.0, 1.0, 1.0], [4.0, 0.0, 2.0, 2.0]]
        );
        assert!(ruled_strip(&seam, Vec3::X).is_err());
    }
    #[test]
    fn primitive_pipe_transport_is_continuous_near_the_z_y_negative_z_projection_singularity() {
        let path = |offset| {
            [
                Vec3::ZERO,
                Vec3::Z * 10.,
                (Vec3::Z + Vec3::Y) * 10.,
                Vec3::Y * 10. + Vec3::X * offset,
            ]
        };
        let original = path(0.);
        let saved = original;
        let baseline = build(
            Primitive::Pipe,
            [0.4, 0.4, 30.],
            [1, 3, 1],
            [0.; 2],
            &original,
        )
        .unwrap();
        assert_eq!(original, saved);
        for epsilon in [1e-2, 1e-4, 1e-6] {
            let mut pair = Vec::new();
            for sign in [-1., 1.] {
                let points = path(sign * epsilon);
                let saved = points;
                let cage = build(
                    Primitive::Pipe,
                    [0.4, 0.4, 30.],
                    [1, 3, 1],
                    [0.; 2],
                    &points,
                )
                .unwrap();
                assert_eq!(points, saved);
                assert_eq!(
                    cage.faces, baseline.faces,
                    "source control/face ordering stays fixed"
                );
                assert_eq!(cage.points.len(), baseline.points.len());
                let moved = cage
                    .points
                    .iter()
                    .zip(&baseline.points)
                    .map(|(&p, &q)| p.distance(q))
                    .fold(0.0_f64, f64::max);
                assert!(
                    moved < 4. * epsilon,
                    "epsilon={epsilon}, sign={sign}, displacement={moved}"
                );
                pair.push(cage);
            }
            let crossed = pair[0]
                .points
                .iter()
                .zip(&pair[1].points)
                .map(|(&p, &q)| p.distance(q))
                .fold(0.0_f64, f64::max);
            assert!(
                crossed < 8. * epsilon,
                "nearby opposite perturbations must not roll a section by pi"
            );
        }
    }

    #[test]
    fn pipe_transport_keeps_the_planar_limit_proper_without_changing_its_initial_seed() {
        use crate::form_pipe::sweep::transport;
        assert_eq!(perpendicular(Vec3::Z).unwrap(), Vec3::Y);
        assert_eq!(perpendicular(Vec3::Y).unwrap(), -Vec3::Z);
        assert_eq!(perpendicular(-Vec3::Z).unwrap(), -Vec3::Y);
        let a = unit(Vec3::Y + Vec3::Z).unwrap();
        let b = unit(Vec3::Y - Vec3::Z).unwrap();
        let first = transport(Vec3::Y, Vec3::Z, a).unwrap();
        assert!(first.distance(b) < 1e-14);
        let second = transport(first, a, b).unwrap();
        assert!(second.distance(-a) < 1e-14);
        assert!(transport(second, b, -Vec3::Z).unwrap().distance(-Vec3::Y) < 1e-14);
        for epsilon in [-1e-3, -1e-5, -1e-7, 0., 1e-7, 1e-5, 1e-3] {
            let tangent = unit(Vec3::Y - Vec3::Z + Vec3::X * epsilon).unwrap();
            let up = transport(first, a, tangent).unwrap();
            assert!(affine_fit::proper_axes(
                [up, tangent.cross(up), tangent],
                1e-12
            ));
            assert!(up.distance(-a) < 2. * epsilon.abs() + 1e-14);
        }
        assert!(transport(Vec3::Y, Vec3::Z, -Vec3::Z).is_err());
        assert!(build(
            Primitive::Pipe,
            [0.4, 0.4, 30.],
            [1, 3, 1],
            [0.; 2],
            &[Vec3::ZERO, Vec3::Z, Vec3::ZERO]
        )
        .is_err());
    }
}
