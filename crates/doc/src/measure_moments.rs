//! The second moments of area of a flat face (#37691), from its exact boundary with its holes, never
//! from the display mesh. The integrals are the ones the frame profiles' section properties use.

use cad_geom::frame::z_frame;
use cad_geom::vector::{angle_between, parallel_sense};
use cad_values::{Plane, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::BoolOp;

use crate::ModelBody;
use crate::frame::section;

/// How far (radians) from square to the face's normal a picked line may run and still set the X axis.
const IN_PLANE: f64 = 1e-6;
/// The angle (degrees) to the world's X within which a face counts as square to it.
const SQUARE_TO_X_DEG: f64 = 1e-4;
/// The squared length under which a vector has no direction.
const NO_LENGTH_SQ: f64 = 1e-24;

/// The X and Y axes second moments are about on a plane of normal `normal`: X runs along `along`,
/// else along the world's X as seen on the plane (its Y on a plane square to X), and Y turns left
/// from X, seen from the side the normal points to. `None` where `along` doesn't run along the plane.
pub fn axes_on(normal: [f64; 3], along: Option<Vec3>) -> Option<[[f64; 3]; 2]> {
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

/// The second moments of area of a flat face about two axes through its centroid.
#[derive(Clone, Copy, Debug)]
pub struct FaceMoments {
    pub centroid: Vec3,
    /// Unit vectors along the two axes, in the model's coordinates.
    pub x_axis: [f64; 3],
    pub y_axis: [f64; 3],
    /// In mm⁴.
    pub ixx: f64,
    pub iyy: f64,
    pub ixy: f64,
}

/// The second moments of area of faces `faces` of `body`, pieces of one flat face, about axes
/// through its centroid. The X axis runs along `along`, else along the world's X as seen on the
/// face (its Y on a face square to X). `None` for a mesh body or a face that isn't flat, where
/// `along` doesn't run along the face, and where the kernel doesn't read the boundary exactly.
pub fn of_face(body: &ModelBody, faces: &[usize], along: Option<Vec3>) -> Option<FaceMoments> {
    if body.body.is_mesh() {
        return None;
    }
    let flat = body.body.planar_face(*faces.first()?)?;
    let tolerance = solidcraft_kernel::affine::zone_tolerance_for_size(body.body.exact_bounds().ok()?.diagonal());
    let on = |plane: &Plane| solidcraft_kernel::planar_faces_on(&body.body, plane, tolerance).ok();
    let outward: [f64; 3] = on(&flat)?.into_iter().find(|f| faces.contains(&f.face))?.outward.into();
    let [x, y] = axes_on(outward, along)?;
    let about = |origin: Vec3| {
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
        let section = section(region);
        Some((section, plane.to_world(section.centroid.into())))
    };
    // Again from the centroid: the figures of a face far from its plane's origin keep their digits.
    let (_, near) = about(flat.origin)?;
    let (section, centroid) = about(near)?;
    let figures = [section.ixx, section.iyy, section.ixy];
    (section.area > 0.0 && centroid.is_finite() && figures.iter().all(|v| v.is_finite())).then_some(FaceMoments {
        centroid,
        x_axis: x,
        y_axis: y,
        ixx: section.ixx,
        iyy: section.iyy,
        ixy: section.ixy,
    })
}
