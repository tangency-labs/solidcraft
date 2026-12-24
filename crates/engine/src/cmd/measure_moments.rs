//! The second moments of area of a flat face (#37691), from its exact boundary with its holes, never
//! from the display mesh. The integrals are the ones the frame profiles' section properties use.

use cad_values::{Plane, Vec3};
use solidcraft_doc::ModelBody;

use crate::schema::inspect::AreaMoments;

/// How far from square to the face's normal a picked line may run and still set the X axis.
const IN_PLANE: f64 = 1e-6;

/// The second moments of area of faces `faces` of `body`, pieces of one flat face, about axes
/// through its centroid. The X axis runs along `along`, else along the world's X as seen on the
/// face (its Y on a face square to X). `None` for a mesh body or a face that isn't flat, where
/// `along` doesn't run along the face, and where the kernel doesn't read the boundary exactly.
pub(super) fn of_face(body: &ModelBody, faces: &[usize], along: Option<Vec3>) -> Option<AreaMoments> {
    if body.body.is_mesh() {
        return None;
    }
    let flat = body.body.planar_face(*faces.first()?)?;
    let normal = flat.normal().normalized()?;
    let x = match along {
        Some(line) => line.normalized().filter(|d| d.dot(normal).abs() <= IN_PLANE)?,
        None if normal.x.abs() < 1.0 - 1e-9 => Vec3::X,
        None => Vec3::Y,
    };
    let bounds = body.body.exact_bounds().ok()?;
    let tolerance = solidcraft_kernel::affine::zone_tolerance_for_size((bounds.max - bounds.min).len());
    // The plane's origin beside the face, so that a face far from the world's origin keeps its digits.
    let near = (bounds.max + bounds.min) * 0.5;
    let at = near - normal * (near - flat.origin).dot(normal);
    // The Y axis turns left from X as the face is seen from outside.
    let axes = |normal: Vec3| {
        let x = (x - normal * x.dot(normal)).normalized()?;
        Plane::new(at, x, normal.cross(x))
    };
    let read = |plane: &Plane| -> Option<Vec<_>> {
        let found: Vec<_> =
            solidcraft_kernel::planar_faces_on(&body.body, plane, tolerance).ok()?.into_iter().filter(|f| faces.contains(&f.face)).collect();
        (found.len() == faces.len()).then_some(found)
    };
    let mut plane = axes(normal)?;
    let mut found = read(&plane)?;
    if found.first()?.outward.dot(normal) < 0.0 {
        plane = axes(-normal)?;
        found = read(&plane)?;
    }
    let parts: Vec<_> = found.iter().flat_map(|f| &f.regions).map(solidcraft_doc::frame::section).collect();
    let area: f64 = parts.iter().map(|p| p.area).sum();
    let mean = |k: fn([f64; 2]) -> f64| parts.iter().map(|p| p.area * k(p.centroid)).sum::<f64>() / area;
    let (cx, cy) = (mean(|[x, _]| x), mean(|[_, y]| y));
    let (mut ixx, mut iyy, mut ixy) = (0.0, 0.0, 0.0);
    for p in &parts {
        let [x, y] = p.centroid;
        let (dx, dy) = (x - cx, y - cy);
        ixx += p.ixx + p.area * dy * dy;
        iyy += p.iyy + p.area * dx * dx;
        ixy += p.ixy + p.area * dx * dy;
    }
    let centroid = plane.origin + plane.x * cx + plane.y * cy;
    (area > 0.0 && [ixx, iyy, ixy].iter().all(|v| v.is_finite()) && centroid.is_finite()).then(|| AreaMoments {
        centroid: centroid.into(),
        x_axis: plane.x.into(),
        y_axis: plane.y.into(),
        ixx_mm4: ixx,
        iyy_mm4: iyy,
        ixy_mm4: ixy,
    })
}
