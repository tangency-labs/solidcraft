//! The router's 2D layout ([`solidcraft_kernel_api::Arrange`]), as `solidcraft_kernel::arrange`:
//! parts packed on sheets, the footprints of bodies seen from above, the flat sides they can be
//! laid on and the turns that lay them there, by the kernel that runs the call. Arrange calls
//! them; the stub build refuses a layout and a footprint, and answers no flat side.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Arrange;
use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::record::brep::Brep;
use solidcraft_kernel_api::{Vec2, Vec3};

pub use solidcraft_kernel_api::arrange::{
    ArrangeError, ArrangeItem, ArrangeMethod, ArrangeOptions, ArrangeResult, Bounds2, COARSEN_BUDGET, FlatFace, FlatSide, Footprint, Hurry, IDENTITY,
    MAX_COPIES, MAX_CORNERS, MAX_IMPROVE, MAX_OBSTACLES, MAX_ROTATIONS, Placement2, Shape2,
};

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// A body made ready for its footprints ([`ready_for_footprints`]): the costly part, done once however it is
/// turned.
#[cfg(feature = "solidcore")]
pub type Shadow = <Solidcore as Arrange>::Shadow;
/// A body made ready for its footprints; the stub build makes none.
#[cfg(not(feature = "solidcore"))]
pub struct Shadow(());

#[cfg(not(feature = "solidcore"))]
fn no_kernel(what: &str) -> ArrangeError {
    ArrangeError::Refused(format!("{what}: {NO_KERNEL}").into())
}

/// `items` laid out on `sheet` clear of `obstacles` ([`Arrange::arrange_hurried`]).
///
/// # Errors
/// [`ArrangeError`]: a shape or option refused, or cancelled; always in the stub build.
pub fn arrange_hurried(
    items: &[ArrangeItem],
    sheet: &Shape2,
    obstacles: &[Shape2],
    options: &ArrangeOptions,
    cancel: &dyn Fn() -> bool,
    hurry: &dyn Fn() -> Hurry,
) -> Result<ArrangeResult, ArrangeError> {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.arrange_hurried(items, sheet, obstacles, options, cancel, hurry),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(no_kernel("laying parts out")),
    }
}

/// Whether `a` and `b` are at least `clear` apart; never in the stub build.
#[must_use]
pub fn apart(a: &Shape2, b: &Shape2, clear: f64) -> bool {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.apart(a, b, clear),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => false,
    }
}

/// The line `by` inside `ring` (outside it, for a `hole`); `None` in the stub build.
#[must_use]
pub fn margin_line(ring: &[Vec2], by: f64, hole: bool) -> Option<Vec<Vec2>> {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.margin_line(ring, by, hole),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// `shape` coarsened within `budget` ([`Arrange::coarsen`]); unchanged in the stub build.
#[must_use]
pub fn coarsen(shape: &Shape2, reach: f64, budget: f64) -> Shape2 {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.coarsen(shape, reach, budget),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => shape.clone(),
    }
}

/// `body` made ready for its footprints.
///
/// # Errors
/// [`ArrangeError`]: a body the kernel cannot outline, or cancelled; always in the stub build.
pub fn ready_for_footprints(body: &Brep, cancel: &(dyn Fn() -> bool + Sync)) -> Result<Shadow, ArrangeError> {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.ready_for_footprints(body, cancel),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(no_kernel("outlining a body")),
    }
}

/// The footprint of `shadows` moved as one, turned by `rotation`, seen along -Z.
///
/// # Errors
/// [`ArrangeError`]: a drawing too detailed or with nothing to outline, or cancelled; always in
/// the stub build.
pub fn footprint_of(shadows: &[&Shadow], rotation: [Vec3; 3], cancel: &(dyn Fn() -> bool + Sync)) -> Result<Footprint, ArrangeError> {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.footprint_of(shadows, rotation, cancel),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(no_kernel("outlining a body")),
    }
}

/// The footprint of one `body` turned by `rotation`, seen along -Z.
///
/// # Errors
/// As [`ready_for_footprints`] and [`footprint_of`].
pub fn footprint(body: &Brep, rotation: [Vec3; 3], cancel: &(dyn Fn() -> bool + Sync)) -> Result<Footprint, ArrangeError> {
    footprint_of(&[&ready_for_footprints(body, cancel)?], rotation, cancel)
}

/// The planes `body` has planar faces in, largest first; none in the stub build.
#[must_use]
pub fn flat_sides(body: &Brep) -> Vec<FlatSide> {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.flat_sides(body),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Vec::new(),
    }
}

/// The plane of `body`'s planar faces through `at`; none in the stub build.
#[must_use]
pub fn side_at(body: &Brep, at: Vec3, tol: f64) -> Option<FlatSide> {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.side_at(body, at, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The planar face of `body` through `at`, flattened in its own frame; none in the stub build.
#[must_use]
pub fn flat_face_at(body: &Brep, at: Vec3, tol: f64) -> Option<FlatFace> {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.flat_face_at(body, at, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The turn whose X and Y are `x` and `y` made square; none in the stub build.
#[must_use]
pub fn plane_frame(x: Vec3, y: Vec3) -> Option<[Vec3; 3]> {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.plane_frame(x, y),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// `v` in the frame whose axes are `rows`; `v` itself in the stub build.
#[must_use]
pub fn in_frame(rows: [Vec3; 3], v: Vec3) -> Vec3 {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.in_frame(rows, v),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => v,
    }
}

/// Whether `a` and `b` are parallel within `tol`; never in the stub build.
#[must_use]
pub fn parallel(a: Vec3, b: Vec3, tol: f64) -> bool {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.parallel(a, b, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => false,
    }
}

/// `v` turned by `angle` radians about `axis`; `v` itself in the stub build.
#[must_use]
pub fn turned_about(axis: Vec3, angle: f64, v: Vec3) -> Vec3 {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.turned_about(axis, angle, v),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => v,
    }
}

/// The turn that points `n` straight down; no turn in the stub build.
#[must_use]
pub fn pointing_down(n: Vec3) -> [Vec3; 3] {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.pointing_down(n),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => IDENTITY,
    }
}

/// `rotation` turned further about Z so `edge` runs along X; unchanged in the stub build.
#[must_use]
pub fn squared_up(rotation: [Vec3; 3], edge: Vec3) -> [Vec3; 3] {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.squared_up(rotation, edge),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => rotation,
    }
}

/// `r` as a turn by an angle (radians) about an axis; no turn in the stub build.
#[must_use]
pub fn axis_angle(r: [Vec3; 3]) -> (Vec3, f64) {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.axis_angle(r),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => (Vec3::new(0.0, 0.0, 1.0), 0.0),
    }
}

/// `v` given in the frame `rows`, back in space; `v` itself in the stub build.
#[must_use]
pub fn out_of_frame(rows: [Vec3; 3], v: Vec3) -> Vec3 {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.out_of_frame(rows, v),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => v,
    }
}

/// The turn `rotation` followed by `angle` radians about Z; unchanged in the stub build.
#[must_use]
pub fn spun_about_z(rotation: [Vec3; 3], angle: f64) -> [Vec3; 3] {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.spun_about_z(rotation, angle),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => rotation,
    }
}

/// The box from `lo` to `hi` turned by `r`, seen from above; empty in the stub build.
#[must_use]
pub fn turned_box(lo: Vec3, hi: Vec3, r: [Vec3; 3]) -> Shape2 {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.turned_box(lo, hi, r),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Shape2::default(),
    }
}

/// `shape` turned by `angle` radians, then moved by `shift`; unchanged in the stub build.
#[must_use]
pub fn placed(shape: &Shape2, angle: f64, shift: Vec2) -> Shape2 {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.placed(shape, angle, shift),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => shape.clone(),
    }
}

/// The area of `shape`, mm²; 0 in the stub build.
#[must_use]
pub fn area(shape: &Shape2) -> f64 {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.area(shape),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => 0.0,
    }
}

/// The box round the outer rings of `shapes`, grown by `by`; empty in the stub build.
#[must_use]
pub fn grown_bounds(shapes: &[Shape2], by: f64) -> Bounds2 {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.grown_bounds(shapes, by),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Bounds2 { min: Vec2::new(f64::INFINITY, f64::INFINITY), max: Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY) },
    }
}

/// `count` sheets `width` by `length` in a row along X, `gap` apart, the first at `corner`
/// moved by `offset`; none in the stub build.
#[must_use]
pub fn sheet_row(corner: Vec2, offset: Vec2, width: f64, length: f64, gap: f64, count: usize) -> Vec<Shape2> {
    match which(OpKind::Arrange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.sheet_row(corner, offset, width, length, gap, count),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Vec::new(),
    }
}
