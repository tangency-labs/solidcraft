//! An image raised as one smooth spline face, the body still an exact solid (Spline mode).
//!
//! The image is read as for a mesh relief ([`Picture`]) and smoothed by at least the resolution,
//! which is then the spline's spans too: what the spline is asked for it can follow. The kernel cuts
//! the image's rectangle out of the face, fits the heights within [`TOLERANCE`] of the relief's
//! height and says how far off it is ([`nets::raise_face`]); this module only chooses. Where the
//! relief cannot be a spline (a mesh body, a face neither flat nor cylindrical, a tiled image, one
//! projected on a curved face or running past the face, too much detail) it says why and names Mesh
//! mode: it never makes a mesh instead.

use cad_geom::det;
use cad_geom::relief::image_map::RolledImage;
use cad_values::Vec3;
use solidcraft_kernel::nets::{self, ReliefFineness, ReliefRect, ReliefRefused};
use solidcraft_kernel::{Body, FaceSurface, face_surface, watch};

use crate::map::{FaceMap, Mapping};
use crate::picture::Picture;
use crate::{Grey, Relief, ReliefError, Tones, check, go_on};

/// How far from the image's heights the spline may be, as a share of the relief's height.
const TOLERANCE: f64 = 0.02;

/// The finest tolerance asked (mm), for a relief of a few hundredths.
const MIN_TOLERANCE: f64 = 1e-4;

/// The most spans either way: about 60,000 control points.
pub const MAX_SPANS: usize = 240;

/// A face Spline mode does not raise.
const NOT_THIS_FACE: &str = "the face is neither flat nor cylindrical; pick one that is";

/// The relief `r` of `image` on the solid `body`, its face raised as a smooth spline.
///
/// # Errors
/// [`ReliefError`]: numbers out of range, a face or centre not on the body, or
/// [`ReliefError::NotSpline`] where Spline mode does not make this relief.
pub fn spline_relief(body: &Body, image: &Grey, r: &Relief) -> Result<Body, ReliefError> {
    check(r)?;
    let not = |why: &str| Err(ReliefError::NotSpline(why.into()));
    if body.is_mesh() {
        return not("a mesh body has no exact faces to raise");
    }
    if r.tile {
        return not("a tiled image has too much detail for a spline");
    }
    match face_surface(body, r.face) {
        Some(FaceSurface::Plane { .. }) => {}
        Some(FaceSurface::Cylinder { .. }) if r.mapping == Mapping::Wrap => {}
        Some(FaceSurface::Cylinder { .. }) => return not("an image is projected on a flat face only"),
        _ => return not(NOT_THIS_FACE),
    }
    let map = FaceMap::new(body, r.face, r.anchor, r.angle, r.mapping)?;
    let (centre, x, laid) = laid(body, &map).ok_or_else(|| ReliefError::Input("the image has no direction at its centre; move it".into()))?;
    let (iw, ih) = (r.width, r.width * image.height() as f64 / image.width() as f64);
    let smooth = Relief { tones: Tones { blur: det::hypot(r.tones.blur, r.resolution), ..r.tones }, ..*r };
    let picture = Picture::new(image, &smooth, iw, ih, 1.0);
    let sign = if r.engrave { -1.0 } else { 1.0 };
    // Asked while the kernel works, so it asks nothing of the kernel ([`nets::raise_face`]). Once the
    // watch asks to stop it gives no height, which ends the fit.
    let watched = watch::current();
    let height = |p: [f64; 3]| {
        if watched.as_ref().is_some_and(|w| w.cancelled()) {
            return f64::NAN;
        }
        let level = picture.level(laid.image_xy(Vec3::new(p[0], p[1], p[2])));
        sign * r.height * level.raised(r.invert) + r.base * level.covered()
    };
    let rect = ReliefRect { centre: [centre.x, centre.y, centre.z], x: [x.x, x.y, x.z], size: [iw, ih] };
    let fine = ReliefFineness { cell: r.resolution, tolerance: (r.height * TOLERANCE).max(MIN_TOLERANCE), max_spans: MAX_SPANS };
    go_on()?;
    let made = nets::raise_face(body, r.face, &rect, &fine, &height);
    go_on()?;
    made.map(|(raised, _)| raised).map_err(refused)
}

/// The image's centre on the face of `map`, flat or cylindrical, the way its x runs there, and its own
/// map, which asks nothing of the kernel. `None` where the image has no direction there.
pub(crate) fn laid(body: &Body, map: &FaceMap) -> Option<(Vec3, Vec3, RolledImage)> {
    let (centre, normal, x) = map.frame()?;
    let cylinder = match face_surface(body, map.face()) {
        Some(FaceSurface::Cylinder { origin, axis, .. }) => Some((origin, axis.vec())),
        _ => None,
    };
    Some((centre, x, RolledImage::new(centre, normal, x, cylinder)?))
}

/// The kernel's refusal in the words of an image: what to change, never the kernel's own error.
pub(crate) fn refused(e: ReliefRefused) -> ReliefError {
    ReliefError::NotSpline(match e {
        ReliefRefused::Surface => NOT_THIS_FACE.into(),
        ReliefRefused::AllRound => "the image goes all the way round the face; make it narrower".into(),
        ReliefRefused::PastFace => "the image runs past the edge of the face or over a hole; make it smaller or move it".into(),
        ReliefRefused::TooFine { .. } => "the image has too much detail; make it narrower, or set a coarser resolution or more blur".into(),
        ReliefRefused::Folds => "the relief would fold into itself on this face; make it lower".into(),
        ReliefRefused::NotSolid => "the relief would run through another side of the body; make it lower".into(),
        ReliefRefused::Unsupported => "this build has no spline reliefs".into(),
        ReliefRefused::Stopped(words) => return ReliefError::Stopped(words),
        // The kernel's own words are in the log.
        e if watch::cancelled() => return ReliefError::Stopped(e.to_string()),
        _ => "the relief could not be made as a spline here; move the image, turn it, or change its width or height a little".into(),
    })
}
