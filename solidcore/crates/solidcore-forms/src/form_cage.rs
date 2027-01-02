//! Control-cage coordinates and topology for subdivision primitive families.
//! All sampling counts are bounded before constructing coordinates or faces.

use crate::form_subdivision::{MAX_STEP_FACES, MAX_STEP_POINTS};
use solidcore_kernel::geom::affine_fit;
use solidcore_kernel::math::det;
use solidcore_kernel::{Result, SolidError, Vec3};
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

pub mod bevel;
pub mod bridge;
pub mod chain_curve;
pub mod extrusion;
pub mod inset;
pub mod interpolate;
pub mod projection;
pub mod pull;
pub mod ring_circle;
pub mod slide;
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
/// vector areas ([`face_areas`]). Zero for a control no face uses.
fn control_normals(points: &[Vec3], faces: &[Vec<usize>]) -> Result<Vec<Vec3>> {
    if points.len() > MAX_POINTS || faces.len() > MAX_FACES {
        return Err(bad("control normal budget exceeded"));
    }
    let mut normals = vec![Vec3::ZERO; points.len()];
    for (face, area) in faces.iter().zip(face_areas(points, faces)?) {
        for &index in face {
            *normals
                .get_mut(index)
                .ok_or_else(|| bad("invalid normal control"))? += area;
        }
    }
    Ok(normals)
}

/// Twice the vector area of every face ([`vector_area`]), within the budget of a cage subdivided
/// for evaluation.
fn face_areas(points: &[Vec3], faces: &[Vec<usize>]) -> Result<Vec<Vec3>> {
    if points.len() > MAX_STEP_POINTS || faces.len() > MAX_STEP_FACES {
        return Err(bad("control normal budget exceeded"));
    }
    let point = |index: usize| {
        points
            .get(index)
            .copied()
            .filter(|&p| finite(p))
            .ok_or_else(|| bad("invalid normal control"))
    };
    faces
        .iter()
        .map(|face| {
            vector_area(face, point)?
                .ok_or_else(|| bad("control normals need at least three corners"))
        })
        .collect()
}

/// Where Thicken aims the limit point of each of the first `count` points of `points`: `points`
/// are the limit points of a cage subdivided a few times and its first `count` points the
/// controls of the cage before (a control keeps its index under subdivision). The aim is
/// `distance` along the unit sum of the vector areas of the faces round the point; with every
/// level those faces shrink onto the limit point, so this tends to the surface's normal there.
///
/// Where the fully sharp edges `sharp` part the faces round a point into exactly two sides (a
/// point on a sharp crease, or where one meets the rim), the aim is the mitre of the two sides
/// instead, so that the copy lies `distance` off both and a flat side stays flat:
/// (n1 + n2) × distance / (1 + n1 · n2), n1 and n2 the unit normals of the sides, each the unit
/// sum of its faces' vector areas. It is at most twice the distance long, which it reaches
/// where the sides fold by 120°; a sharper fold keeps that length. A point where three or more
/// sides meet takes the plain aim.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a distance that is not finite, more controls than points or
/// than an editable cage has, a cage past the evaluation budget, a face with fewer than three
/// corners or a corner that is not a finite point, and a point whose faces have no normal.
pub fn offset_aims(
    points: &[Vec3],
    faces: &[Vec<usize>],
    sharp: &[[usize; 2]],
    count: usize,
    distance: f64,
) -> Result<Vec<Vec3>> {
    if !distance.is_finite() || count > points.len() || count > MAX_POINTS {
        return Err(bad(
            "offset aims need a finite distance and the controls among the points",
        ));
    }
    let areas = face_areas(points, faces)?;
    // A sum of vector areas gives a direction once it is longer than the 1e-9 [`unit`] takes,
    // scaled down with the faces where the largest is smaller than 1: so a sheet of small faces,
    // subdivided, keeps its normals and mitres.
    let least = 1e-9
        * areas
            .iter()
            .map(|a| a.length())
            .fold(0.0, f64::max)
            .min(1.0);
    let direction = |v: Vec3| {
        let length = v.length();
        (length.is_finite() && length > least).then(|| v / length)
    };
    let mut around = vec![Vec::new(); count];
    for (f, face) in faces.iter().enumerate() {
        for &v in face {
            if let Some(list) = around.get_mut(v) {
                list.push(f);
            }
        }
    }
    let sharp: std::collections::BTreeSet<(usize, usize)> =
        sharp.iter().map(|&[a, b]| (a.min(b), a.max(b))).collect();
    let sum = |faces: &mut dyn Iterator<Item = &usize>| {
        faces.fold(Vec3::ZERO, |total, &f| {
            total + areas.get(f).copied().unwrap_or(Vec3::ZERO)
        })
    };
    around
        .iter()
        .enumerate()
        .map(|(v, round)| {
            let plain = direction(sum(&mut round.iter()))
                .map(|n| n * distance)
                .ok_or_else(|| bad("undefined limit normal"));
            let Some([one, other]) = two_sides(faces, round, v, &sharp) else {
                return plain;
            };
            let (Some(n1), Some(n2)) = (
                direction(sum(&mut one.iter())),
                direction(sum(&mut other.iter())),
            ) else {
                return plain;
            };
            let bend = 1.0 + n1.dot(n2);
            if bend >= 0.5 {
                return Ok((n1 + n2) * (distance / bend));
            }
            match unit(n1 + n2) {
                Some(along) => Ok(along * (2.0 * distance)),
                None => plain,
            }
        })
        .collect()
}

/// Least cosine between an aim and the aim taken on the cage that [`bound_aims`] keeps the aim
/// at: past 37° the limit surface folds near the point, as beside a rim corner dragged far in,
/// and its normal there points anywhere. In a model of 98 sheets without creases the copy then
/// lands farther off the thickness than moving the controls along their cage normals on 3 (at
/// 60°: on 8).
const LEAN: f64 = 0.8;

/// Most a mitre may step along an edge from its point, as a share of the edge, in
/// [`bound_aims`]: past about 0.8 the copy folds over itself on the inside of a sharp fold.
const REACH: f64 = 0.75;

/// [`offset_aims`] of a sheet's controls `points` (its faces `faces`, its fully sharp edges
/// `sharp`) kept within what the cage allows. An aim that leans by more than [`LEAN`] allows
/// both off the same aim taken on the cage itself ([`offset_aims`] of `points`: the cage normal
/// times `distance`, or on a crease the mitre of the cage's two sides) and off the cage normal
/// is replaced by the aim on the cage, as Thicken moved every point along its cage normal
/// before it aimed at the limit surface. Then at a point on a crease (a fully sharp edge
/// between two faces) a mitre longer than `distance` is shortened so that it steps at most
/// [`REACH`] of each other edge from the point along it, but never below `distance`: so on the
/// inside of a fold whose faces are narrow, the copy is thinner instead of folding over.
///
/// # Errors
/// [`SolidError::InvalidInput`]: a distance that is not finite, an aim count other than the
/// points', more points or faces than an editable cage has, a face of fewer than three corners
/// or naming a point the sheet does not have, a corner that is not a finite point, and a point
/// whose aim on the cage is the plain one but whose faces have no normal.
pub fn bound_aims(
    points: &[Vec3],
    faces: &[Vec<usize>],
    sharp: &[[usize; 2]],
    aims: &[Vec3],
    distance: f64,
) -> Result<Vec<Vec3>> {
    if !distance.is_finite() || aims.len() != points.len() {
        return Err(bad(
            "bounded aims need a finite distance and one aim a point",
        ));
    }
    let on_cage = offset_aims(points, faces, sharp, points.len(), distance)?;
    let normals = control_normals(points, faces)?;
    // Each edge with the number of faces on it.
    let mut edges: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for face in faces {
        for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
            *edges.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let creases: std::collections::BTreeSet<(usize, usize)> = sharp
        .iter()
        .map(|&[a, b]| (a.min(b), a.max(b)))
        .filter(|edge| edges.get(edge) == Some(&2))
        .collect();
    let mut around = vec![Vec::new(); points.len()];
    for &(a, b) in edges.keys() {
        around
            .get_mut(a)
            .ok_or_else(|| bad("invalid normal control"))?
            .push(b);
        around
            .get_mut(b)
            .ok_or_else(|| bad("invalid normal control"))?
            .push(a);
    }
    let crease = |v: usize, w: usize| creases.contains(&(v.min(w), v.max(w)));
    Ok(points
        .iter()
        .zip(aims)
        .zip(&around)
        .zip(normals.into_iter().zip(on_cage))
        .enumerate()
        .map(|(v, (((&p, &aim), near), (normal, cage)))| {
            let along = |toward: Vec3| {
                toward.length() > 0.0 && aim.dot(toward) >= LEAN * aim.length() * toward.length()
            };
            let aim = if along(cage) || along(normal * distance.signum()) {
                aim
            } else {
                cage
            };
            let length = aim.length();
            if near.iter().any(|&w| crease(v, w)) {
                let shorter = near
                    .iter()
                    .filter(|&&w| !crease(v, w))
                    .filter_map(|&w| points.get(w))
                    .fold(1.0_f64, |k, &q| {
                        let edge = q - p;
                        let step = aim.dot(edge) / edge.length();
                        if step > 0.0 {
                            k.min(REACH * edge.length() / step)
                        } else {
                            k
                        }
                    });
                if shorter < 1.0 && length > distance.abs() {
                    return aim * (distance.abs().max(shorter * length) / length);
                }
            }
            aim
        })
        .collect())
}

/// The faces of `round` (the faces round the point `v`) in two sides, where the fully sharp
/// edges `sharp` part them into exactly two: faces meeting at an edge from `v` that is not
/// sharp are on one side. `None` for one side or more than two.
fn two_sides(
    faces: &[Vec<usize>],
    round: &[usize],
    v: usize,
    sharp: &std::collections::BTreeSet<(usize, usize)>,
) -> Option<[Vec<usize>; 2]> {
    // The two points beside `v` on face `f`: the other ends of its edges from `v`.
    let beside = |f: usize| -> Option<[usize; 2]> {
        let face = faces.get(f)?;
        let at = face.iter().position(|&p| p == v)?;
        let after = face.get(at + 1).or_else(|| face.first())?;
        let before = at
            .checked_sub(1)
            .map_or_else(|| face.last(), |k| face.get(k))?;
        Some([*after, *before])
    };
    // Two faces share a side when they meet at an edge from `v` that is not sharp.
    let joined = |f: usize, g: usize| {
        let (Some(a), Some(b)) = (beside(f), beside(g)) else {
            return false;
        };
        a.iter()
            .any(|p| b.contains(p) && !sharp.contains(&(v.min(*p), v.max(*p))))
    };
    let mut left = round.to_vec();
    let mut sides: Vec<Vec<usize>> = Vec::new();
    while let Some(start) = left.pop() {
        let mut side = vec![start];
        let mut next = 0;
        while let Some(&f) = side.get(next) {
            next += 1;
            let (near, far): (Vec<_>, Vec<_>) = left.into_iter().partition(|&g| joined(f, g));
            side.extend(near);
            left = far;
        }
        sides.push(side);
    }
    <[Vec<usize>; 2]>::try_from(sides).ok()
}

/// Most rounds [`offset_limit`] takes. Each round shrinks the miss of a mode by `1 - λ`, `λ` its
/// eigenvalue of the limit-point matrix: 1/9 at the least on a regular grid, 1/12 on an open box
/// of one face a side, 0.027 round nested points of two and three edges, down to about 0.018
/// seen on an open sheet, where a miss takes about 38 rounds to halve. It is 0 on a closed box
/// of one face a side, which a Form can hold beside its open sheet: unless that box is even, no
/// controls give the wall there and the miss stops shrinking ([`STALLED_ROUNDS`]).
const OFFSET_ROUNDS: usize = 2000;

/// Rounds without the miss halving after which [`offset_limit`] stops and keeps the controls of
/// the round in which it last halved: well over the 38 rounds a halving takes at the least
/// eigenvalue seen above 0. Running on would only add the remaining miss to a mode the
/// limit points do not see (the closed box's alternating one), and the controls would drift.
const STALLED_ROUNDS: usize = 100;

/// The controls of a sheet, `points`, moved so that its limit points move by `aims`. `rows` is
/// the sheet's limit-point map: for each limit point, the controls it is made of and their
/// weights. The moves solve `rows` × moves = `aims` by Richardson's iteration: start with the
/// aims, then add each round what the limit points still miss. They are returned once no limit
/// point misses its aim by more than a millionth of `distance` (and 1e-11 mm), the first guess
/// untouched where it already does; so a flat sheet in a coordinate plane moves by exactly its
/// aims. Where the miss stops halving ([`STALLED_ROUNDS`]) or [`OFFSET_ROUNDS`] run out, the
/// moves of the round in which it last halved are returned: within a factor of two of the lowest
/// miss reached, and no worse than the aims themselves. The stop is for the whole sheet, so then
/// no limit point is exact, also on an open sheet beside the part that stalls.
///
/// # Errors
/// [`SolidError::InvalidInput`]: a distance, control, aim or weight that is not finite, a row
/// or aim count other than the controls', more controls than an editable cage has, rows with
/// more entries in all than an all-quad cage of that budget has, a row naming a control the
/// sheet does not have, and a miss that stops being finite.
pub fn offset_limit(
    points: &[Vec3],
    rows: &[Vec<(usize, f64)>],
    aims: &[Vec3],
    distance: f64,
) -> Result<Vec<Vec3>> {
    let n = points.len();
    if !distance.is_finite() || rows.len() != n || aims.len() != n || n > MAX_POINTS {
        return Err(bad(
            "a limit offset needs a finite distance and one row and aim a control",
        ));
    }
    // A limit point is made of the points of the faces round it: each quad adds at most its
    // four corners to each of its four corners' rows, 12 others in all.
    if rows.iter().map(Vec::len).sum::<usize>() > MAX_POINTS + 12 * MAX_FACES {
        return Err(bad("limit rows exceed the cage budget"));
    }
    if !points.iter().chain(aims).all(|&p| finite(p)) {
        return Err(bad("a limit offset needs finite controls and aims"));
    }
    if rows
        .iter()
        .any(|row| row.iter().any(|&(j, w)| j >= n || !w.is_finite()))
    {
        return Err(bad("a limit row names a control the sheet does not have"));
    }
    let enough = 1e-6 * distance.abs() + 1e-11;
    let mut moves = aims.to_vec();
    // The miss and the moves of the round in which the miss last halved, and the rounds since.
    let mut best: Option<(f64, Vec<Vec3>)> = None;
    let mut stalled = 0;
    for _ in 0..OFFSET_ROUNDS {
        let misses: Vec<Vec3> = rows
            .iter()
            .zip(aims)
            .map(|(row, &aim)| {
                aim - row.iter().fold(Vec3::ZERO, |reached, &(j, w)| {
                    reached + moves.get(j).copied().unwrap_or(Vec3::ZERO) * w
                })
            })
            .collect();
        let worst = misses.iter().fold(0.0_f64, |w, m| w.max(m.length()));
        if !worst.is_finite() {
            return Err(bad("the controls for the limit offset are not finite"));
        }
        if worst <= enough {
            return Ok(points.iter().zip(&moves).map(|(&p, &m)| p + m).collect());
        }
        if best.as_ref().is_none_or(|(last, _)| worst <= 0.5 * last) {
            best = Some((worst, moves.clone()));
            stalled = 0;
        } else {
            stalled += 1;
            if stalled >= STALLED_ROUNDS {
                break;
            }
        }
        for (m, miss) in moves.iter_mut().zip(misses) {
            *m += miss;
        }
    }
    let kept = best.map_or(moves, |(_, kept)| kept);
    Ok(points.iter().zip(&kept).map(|(&p, &m)| p + m).collect())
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
    fn a_limit_offset_moves_the_limit_points_by_the_aims_not_the_controls() {
        // A closed uniform cubic B-spline on a regular octagon of radius 10: each limit point is
        // (previous + 4 × own + next) / 6, on a circle of radius 10 k, k = (4 + 2 cos 45°) / 6
        // = 0.902369. Its offset by 2 has controls on radius 10 + 2 / k = 12.216388, by hand.
        let ring: Vec<Vec3> = (0..8)
            .map(|i| {
                let a = TAU * f64::from(i) / 8.0;
                Vec3::new(10.0 * det::cos(a), 10.0 * det::sin(a), 0.0)
            })
            .collect();
        let rows: Vec<Vec<(usize, f64)>> = (0..8)
            .map(|i| {
                vec![
                    ((i + 7) % 8, 1.0 / 6.0),
                    (i, 4.0 / 6.0),
                    ((i + 1) % 8, 1.0 / 6.0),
                ]
            })
            .collect();
        let limit = |p: &[Vec3]| -> Vec<Vec3> {
            (0..8)
                .map(|i| (p[(i + 7) % 8] + p[i] * 4.0 + p[(i + 1) % 8]) / 6.0)
                .collect()
        };
        let aims: Vec<Vec3> = ring.iter().map(|p| *p / 10.0 * 2.0).collect();
        let moved = offset_limit(&ring, &rows, &aims, 2.0).unwrap();
        for p in &moved {
            assert!((p.length() - 12.216_388).abs() < 1e-5, "{}", p.length());
        }
        // The limit points themselves: 2 farther out, on radius 9.023689 + 2.
        for p in limit(&moved) {
            assert!((p.length() - 11.023_689).abs() < 1e-5, "{}", p.length());
        }
        // Moved along the normals by the distance, as Thicken used to: 0.2 short of 2.
        let old: Vec<Vec3> = ring.iter().zip(&aims).map(|(p, a)| *p + *a).collect();
        assert!((limit(&old)[0].length() - 9.023_689 - 1.804_738).abs() < 1e-6);
        // Refused, never guessed.
        assert!(offset_limit(&ring, &rows, &aims[..7], 2.0).is_err());
        assert!(offset_limit(&ring, &rows[..7], &aims, 2.0).is_err());
        assert!(offset_limit(&ring, &rows, &aims, f64::NAN).is_err());
        let mut far = rows.clone();
        far[0][0].0 = 8;
        assert!(offset_limit(&ring, &far, &aims, 2.0).is_err());
        // A map whose iteration grows (a weight of 3 on a point's own control): the miss never
        // halves, so the first guess, the aims, is kept.
        let wild: Vec<Vec<(usize, f64)>> = (0..8).map(|i| vec![(i, 3.0)]).collect();
        let kept: Vec<Vec3> = ring.iter().zip(&aims).map(|(p, a)| *p + *a).collect();
        assert_eq!(offset_limit(&ring, &wild, &aims, 2.0).unwrap(), kept);
        // A map that misses a mode (two controls a point sees only as their mean: aims 1 and 3
        // apart can't both land): the miss halves no more after the first round, so the
        // controls of that round are kept and do not drift on in the mode it does not see.
        let pair = [Vec3::ZERO, Vec3::X];
        let mean = vec![vec![(0, 0.5), (1, 0.5)], vec![(0, 0.5), (1, 0.5)]];
        let apart = [Vec3::Z, Vec3::Z * 3.0];
        let stuck = offset_limit(&pair, &mean, &apart, 2.0).unwrap();
        assert_eq!(stuck, vec![pair[0] + apart[0], pair[1] + apart[1]]);
        // Rows longer in all than an all-quad cage of the budget has.
        let mut too_many = vec![vec![(0, 1.0)]; 8];
        too_many[0] = vec![(0, 0.0); MAX_POINTS + 12 * MAX_FACES + 1];
        assert!(offset_limit(&ring, &too_many, &aims, 2.0).is_err());
    }

    #[test]
    fn a_limit_offset_returns_its_first_guess_when_it_lands() {
        // Rows that sum to 1 on a sheet moved as a whole: the aims land as they are, to the bit.
        let points = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let rows: Vec<Vec<(usize, f64)>> = (0..3)
            .map(|_| vec![(0, 1.0 / 6.0), (1, 4.0 / 6.0), (2, 1.0 / 6.0)])
            .collect();
        let aims = [Vec3::Z * 0.1; 3];
        assert_eq!(
            offset_limit(&points, &rows, &aims, 0.1).unwrap(),
            points.map(|p| p + Vec3::Z * 0.1)
        );
    }

    #[test]
    fn offset_aims_follow_the_area_normal_and_mitre_two_sharp_sides() {
        // Two unit squares folded 90° along the Y axis: one flat (normal +Z), one standing at
        // x = 0 (normal -X). Points 0 and 1 are on the fold.
        let points = [
            Vec3::ZERO,
            Vec3::Y,
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::Z,
            Vec3::new(0.0, 1.0, 1.0),
        ];
        let faces = [vec![2, 0, 1, 3], vec![0, 4, 5, 1]];
        // Without a sharp edge the fold's points take the area normal: (-1, 0, 1) / √2.
        let plain = offset_aims(&points, &faces, &[], 6, 2.0).unwrap();
        assert!((plain[0] - Vec3::new(-1.0, 0.0, 1.0) * 2.0_f64.sqrt()).length() < 1e-12);
        assert_eq!(plain[2], Vec3::Z * 2.0);
        assert_eq!(plain[4], Vec3::X * -2.0);
        // A sharp fold: open ends, so the rim and the crease part each point's faces in two,
        // and the mitre (n1 + n2) × 2 / (1 + 0) lies 2 off both sides.
        let mitred = offset_aims(&points, &faces, &[[1, 0]], 6, 2.0).unwrap();
        assert_eq!(mitred[0], Vec3::new(-2.0, 0.0, 2.0));
        assert_eq!(mitred[1], Vec3::new(-2.0, 0.0, 2.0));
        assert_eq!(mitred[2], Vec3::Z * 2.0);
        // Ten micrometres a side the fold keeps its normals and its mitre, though its vector
        // areas, 1e-10, are shorter than the 1e-9 a unit vector takes.
        let small: Vec<Vec3> = points.iter().map(|&p| p * 1e-5).collect();
        let tiny = offset_aims(&small, &faces, &[], 6, 2e-5).unwrap();
        assert!((tiny[0] - Vec3::new(-1.0, 0.0, 1.0) * (2.0_f64.sqrt() * 1e-5)).length() < 1e-17);
        let tiny = offset_aims(&small, &faces, &[[1, 0]], 6, 2e-5).unwrap();
        assert!((tiny[0] - Vec3::new(-2e-5, 0.0, 2e-5)).length() < 1e-17);
        assert!((tiny[2] - Vec3::Z * 2e-5).length() < 1e-17);
        // Folded back to 150°: n1 · n2 = cos 150°, so the mitre would be 2 / sin 15° = 7.7 long;
        // it keeps twice the distance along the bisector.
        let (s, c) = (det::sin(PI / 6.0), det::cos(PI / 6.0));
        let mut back = points;
        back[4] = Vec3::new(-c, 0.0, s);
        back[5] = Vec3::new(-c, 1.0, s);
        let capped = offset_aims(&back, &faces, &[[0, 1]], 2, 2.0).unwrap();
        let bisector = unit(Vec3::Z + Vec3::new(-s, 0.0, -c)).unwrap();
        assert!((capped[0] - bisector * 4.0).length() < 1e-12);
        // The corner of a cube, three unit squares with normals -Z, -X, -Y meeting at the
        // origin, each edge from it sharp: three sides, so no mitre but the mean normal.
        let corner = [
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec3::Z,
            Vec3::X + Vec3::Y,
            Vec3::Y + Vec3::Z,
            Vec3::X + Vec3::Z,
        ];
        let three = [vec![0, 2, 4, 1], vec![0, 3, 5, 2], vec![0, 1, 6, 3]];
        let aim = offset_aims(&corner, &three, &[[0, 1], [2, 0], [0, 3]], 1, 2.0).unwrap();
        let mean = Vec3::new(-1.0, -1.0, -1.0) * (2.0 / 3.0_f64.sqrt());
        assert!((aim[0] - mean).length() < 1e-12);
        // Refused: no finite distance, more controls than points, a face of two corners.
        assert!(offset_aims(&points, &faces, &[], 6, f64::NAN).is_err());
        assert!(offset_aims(&points, &faces, &[], 7, 2.0).is_err());
        assert!(offset_aims(&points, &[vec![0, 1]], &[], 2, 2.0).is_err());
    }

    #[test]
    fn bound_aims_shorten_a_mitre_on_narrow_faces_and_turn_back_a_leaning_aim() {
        // The 90° fold of unit squares: flat (normal +Z) and standing at x = 0 (normal -X),
        // crease 0-1. Inside, the mitre (-2, 0, 2) steps 2 along both unit edges from point 0, so
        // it is shortened to the distance, along the bisector.
        let fold = [
            Vec3::ZERO,
            Vec3::Y,
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::Z,
            Vec3::new(0.0, 1.0, 1.0),
        ];
        let faces = [vec![2, 0, 1, 3], vec![0, 4, 5, 1]];
        let mitre = Vec3::new(-2.0, 0.0, 2.0);
        let aims = [
            mitre,
            mitre,
            Vec3::Z * 2.0,
            Vec3::Z * 2.0,
            Vec3::X * -2.0,
            Vec3::X * -2.0,
        ];
        let bound = bound_aims(&fold, &faces, &[[0, 1]], &aims, 2.0).unwrap();
        let half = 2.0_f64.sqrt();
        assert!((bound[0] - Vec3::new(-half, 0.0, half)).length() < 1e-12);
        assert_eq!(&bound[2..], &aims[2..]);
        // On the crease, an aim 45° off both the cage's mitre and its normal (-1, 0, 1) turns
        // back to that mitre before it is shortened.
        let mut turned = aims;
        turned[1] = Vec3::Z * 2.0;
        let bound = bound_aims(&fold, &faces, &[[0, 1]], &turned, 2.0).unwrap();
        assert!((bound[1] - Vec3::new(-half, 0.0, half)).length() < 1e-12);
        // The same fold ten micrometres a side, every length scaled alike.
        let small: Vec<Vec3> = fold.iter().map(|&p| p * 1e-5).collect();
        let scaled: Vec<Vec3> = aims.iter().map(|&a| a * 1e-5).collect();
        let bound = bound_aims(&small, &faces, &[[0, 1]], &scaled, 2e-5).unwrap();
        assert!((bound[0] - Vec3::new(-half, 0.0, half) * 1e-5).length() < 1e-17);
        // Faces ten times wider: the mitre steps less than 0.75 of them and stays as it is;
        // outside the fold it steps away from them and stays too.
        let wide: Vec<Vec3> = fold.iter().map(|&p| p * 10.0).collect();
        assert_eq!(
            bound_aims(&wide, &faces, &[[0, 1]], &aims, 2.0).unwrap(),
            aims
        );
        let outside: Vec<Vec3> = aims.iter().map(|&a| a * -1.0).collect();
        assert_eq!(
            bound_aims(&fold, &faces, &[[0, 1]], &outside, -2.0).unwrap(),
            outside
        );
        // A flat square, normal +Z: an aim turned over, and one 45° off, move along +Z; one
        // 26.6° off stays.
        let square = [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
        let leaning = [
            Vec3::Z * -2.0,
            Vec3::new(1.0, 0.0, 2.0),
            Vec3::new(half, 0.0, half),
            Vec3::Z * 2.0,
        ];
        let bound = bound_aims(&square, &[vec![0, 1, 2, 3]], &[], &leaning, 2.0).unwrap();
        assert_eq!(
            bound,
            vec![Vec3::Z * 2.0, leaning[1], Vec3::Z * 2.0, Vec3::Z * 2.0]
        );
        // Refused: no finite distance, an aim count other than the points'.
        assert!(bound_aims(&square, &[vec![0, 1, 2, 3]], &[], &leaning, f64::NAN).is_err());
        assert!(bound_aims(&square, &[vec![0, 1, 2, 3]], &[], &leaning[..3], 2.0).is_err());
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
