//! The second moments of area of a flat face (#37691) and of the regions a plane cuts (#34014), from
//! their exact boundary with its holes, never from the display mesh. The integrals are the ones the
//! frame profiles' section properties use.

use cad_geom::frame::z_frame;
use cad_geom::vector::{angle_between, parallel_sense};
use cad_values::{Plane, Region2, Vec2, Vec3};
use solidcraft_doc::ModelBody;
use solidcraft_doc::frame::Section;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::BoolOp;

use crate::schema::inspect::AreaMoments;
use crate::schema::section::SecondMoments;

/// How far (radians) from square to the face's normal a picked line may run and still set the X axis.
const IN_PLANE: f64 = 1e-6;
/// The angle (degrees) to the world's X within which a face counts as square to it.
const SQUARE_TO_X_DEG: f64 = 1e-4;
/// The squared length under which a vector has no direction.
const NO_LENGTH_SQ: f64 = 1e-24;

/// The X and Y axes second moments are about on a plane of normal `normal`: X runs along `along`,
/// else along the world's X as seen on the plane (its Y on a plane square to X), and Y turns left
/// from X, seen from the side the normal points to. `None` where `along` doesn't run along the plane.
pub(super) fn axes_on(normal: [f64; 3], along: Option<Vec3>) -> Option<[[f64; 3]; 2]> {
    let x: [f64; 3] = match along {
        Some(line) => {
            let angle = angle_between(line.into(), normal, NO_LENGTH_SQ)?;
            if (angle - std::f64::consts::FRAC_PI_2).abs() > IN_PLANE {
                return None;
            }
            line.into()
        }
        None if parallel_sense(normal, Vec3::X.into(), SQUARE_TO_X_DEG, NO_LENGTH_SQ).0 => Vec3::Y.into(),
        None => Vec3::X.into(),
    };
    let [x, y, _] = z_frame(normal, Some(x)).ok()?;
    Some([x, y])
}

/// The area, centroid and second moments of `region`, taken about its centroid: the figures of a
/// region far from its plane's origin keep their digits.
fn about_centroid(region: &Region2) -> Section {
    let first = solidcraft_doc::frame::section(region);
    let near = solidcraft_doc::frame::placed(region, first.centroid.into(), Vec2::ZERO, 0.0);
    let [dx, dy] = first.centroid;
    let section = solidcraft_doc::frame::section(&near);
    let [cx, cy] = section.centroid;
    Section { centroid: [cx + dx, cy + dy], ..section }
}

/// The second moments of area of each of `regions`, and of all of them together with their
/// centroid, in the regions' coordinates. The whole is `None` without a region, and everything is
/// where a figure isn't finite.
pub(super) fn of_regions<'a>(regions: impl Iterator<Item = &'a Region2>) -> Option<(Vec<SecondMoments>, Option<([f64; 2], SecondMoments)>)> {
    let parts: Vec<Section> = regions.map(about_centroid).collect();
    let area: f64 = parts.iter().map(|p| p.area).sum();
    let mean = |i: usize| parts.iter().filter_map(|p| Some(p.area * p.centroid.get(i)?)).sum::<f64>() / area;
    let each: Vec<SecondMoments> = parts.iter().map(|p| SecondMoments { ixx_mm4: p.ixx, iyy_mm4: p.iyy, ixy_mm4: p.ixy }).collect();
    let mut whole = None;
    if !parts.is_empty() {
        let (cx, cy) = (mean(0), mean(1));
        let mut sum = SecondMoments { ixx_mm4: 0.0, iyy_mm4: 0.0, ixy_mm4: 0.0 };
        // The parallel axis theorem moves each region's moments to the common centroid.
        for p in &parts {
            let [x, y] = p.centroid;
            let (dx, dy) = (x - cx, y - cy);
            sum.ixx_mm4 += p.ixx + p.area * dy * dy;
            sum.iyy_mm4 += p.iyy + p.area * dx * dx;
            sum.ixy_mm4 += p.ixy + p.area * dx * dy;
        }
        whole = Some(([cx, cy], sum));
    }
    let finite = |m: &SecondMoments| [m.ixx_mm4, m.iyy_mm4, m.ixy_mm4].iter().all(|v| v.is_finite());
    let sound = each.iter().all(finite) && whole.as_ref().is_none_or(|(c, m)| c.iter().all(|v| v.is_finite()) && finite(m));
    sound.then_some((each, whole))
}

/// The area (mm²) and second moments of faces `faces` of `body`, pieces of one flat face, about axes
/// through its centroid. The X axis runs along `along`, else along the world's X as seen on the
/// face (its Y on a face square to X). `None` for a mesh body or a face that isn't flat, where
/// `along` doesn't run along the face, and where the kernel doesn't read the boundary exactly.
pub(super) fn of_face(body: &ModelBody, faces: &[usize], along: Option<Vec3>) -> Option<(AreaMoments, f64)> {
    if body.body.is_mesh() {
        return None;
    }
    let flat = body.body.planar_face(*faces.first()?)?;
    let tolerance = solidcraft_kernel::affine::zone_tolerance_for_size(body.body.exact_bounds().ok()?.diagonal());
    let on = |plane: &Plane| solidcraft_kernel::planar_faces_on(&body.body, plane, tolerance).ok();
    let outward: [f64; 3] = on(&flat)?.into_iter().find(|f| faces.contains(&f.face))?.outward.into();
    let [x, y] = axes_on(outward, along)?;
    let section = |origin: Vec3| {
        let plane = Plane { origin, x: x.into(), y: y.into() };
        let found: Vec<_> = on(&plane)?.into_iter().filter(|f| faces.contains(&f.face)).collect();
        if found.len() != faces.len() {
            return None;
        }
        let mut whole = Vec::new();
        for piece in found {
            whole = if whole.is_empty() {
                piece.regions
            } else {
                solidcraft_kernel::planar_regions_boolean(&whole, &piece.regions, BoolOp::Union, tolerance).ok()?
            };
        }
        let [region] = whole.as_slice() else { return None };
        let section = solidcraft_doc::frame::section(region);
        Some((section, plane.to_world(section.centroid.into())))
    };
    // Again from the centroid: the figures of a face far from its plane's origin keep their digits.
    let (_, near) = section(flat.origin)?;
    let (section, centroid) = section(near)?;
    let figures = [section.ixx, section.iyy, section.ixy];
    (section.area.is_finite() && section.area > 0.0 && centroid.is_finite() && figures.iter().all(|v| v.is_finite())).then(|| {
        (
            AreaMoments { centroid: centroid.into(), x_axis: x, y_axis: y, ixx_mm4: section.ixx, iyy_mm4: section.iyy, ixy_mm4: section.ixy },
            section.area,
        )
    })
}
