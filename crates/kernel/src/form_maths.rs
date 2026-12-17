//! The Forms editor's maths the router answers, as `solidcraft_kernel::form_maths`: directions
//! and components along them ([`segment_direction`], [`component_along`]), editing frames
//! ([`selection_unit`], [`selection_normal`], [`selection_axes`], [`selection_frame`],
//! [`guide_frame`], [`transport_detail`]), boundary readings ([`winding_normal`],
//! [`segment_proximity`]), the roundoff check of a continued subdivision control
//! ([`continued_control_within_roundoff`]), continued controls and fitted chart stations
//! ([`continued_control`], [`stations_agree`], [`fitted_station`]), weld rim matching
//! ([`endpoint_directions`], [`reversed_rim_phase`]), support controls
//! ([`rational_controls_in_frame`], [`controls_follow`]), planar walls ([`coplanar_normal`],
//! [`wall_offsets`]), a preview's vertex normals ([`vertex_normals`]), the
//! point transforms ([`numeric`], [`translate`], [`rotate`], [`scale`]) and their readouts
//! ([`scale_factors`], [`uniform_factors`], [`translation_measure`]), soft selection ([`weights`]),
//! placement frames ([`proper_axes`], [`from_frame`], [`frame_point`], [`frame_vector`]), the rigid
//! or affine map that fits moved controls ([`fit_between`], [`mapped_axes`], [`vector`],
//! [`is_rigid_placement`]), the editor's gesture maths ([`view_plane_basis`], [`SnapFrame`],
//! [`ring_angle`], [`pixel_distance`], [`pixel_component`], [`pixel_segment_distance`]),
//! viewport picks ([`Projection`], [`BoundsIndex`], [`curve_hits`], [`segment_hit`],
//! [`visibility`], [`occludes`], [`distance2`]), the exact restrictions of native guide curves
//! ([`bezier_pieces`], [`source_curve`]) and a quad cap's certified support ([`quad_cap_support`]).
//!
//! The router asks the kernel that runs the call ([`crate::which`]). solidcore's Forms maths is the
//! one implementation: the solidcore build asks it through its adapter. The stub build has no
//! kernel to ask: it refuses where the call can refuse ([`vertex_normals`]), answers nothing where
//! the answer is optional, and otherwise answers a value no caller takes for a real one (NaN,
//! false).
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::affine::Matrix;
use solidcraft_kernel_api::record::brep::Curve;
use solidcraft_kernel_api::record::{Plane, Vec3};

#[cfg(not(feature = "solidcore"))]
use crate::stub::{NO_KERNEL, unanswered};
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::services;

/// A Forms call refused, in the kernel's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormRefused(pub String);

impl fmt::Display for FormRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FormRefused {}

/// The rigid or affine map that takes every source point to its target ([`fit_between`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    /// A translation or rotation: every pair distance is kept.
    Rigid(Matrix),
    /// A proper affine map with a stretch that is not rigid.
    Affine(Matrix),
}

/// The unit direction of an authored segment, `None` for one too short (or not finite) to have
/// one.
pub fn segment_direction(vector: Vec3) -> Option<Vec3> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::segment_direction(vector),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The signed component of `vector` along `direction`; for two unit directions, their alignment.
pub fn component_along(vector: Vec3, direction: Vec3) -> f64 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::component_along(vector, direction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::component_along", f64::NAN),
    }
}

/// A finite editing direction made unit without squaring its scale; `None` for a zero or not
/// finite one.
pub fn selection_unit(vector: Vec3) -> Option<Vec3> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::selection_unit(vector),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The oriented surface normal of the differential `du`, `dv`; `None` for a singular chart.
pub fn selection_normal(du: Vec3, dv: Vec3) -> Option<Vec3> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::selection_normal(du, dv),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Proper editing axes: X along `tangent` projected into the tangent plane, Z along `normal`;
/// `None` when they cannot be made.
pub fn selection_axes(tangent: Vec3, normal: Vec3) -> Option<[Vec3; 3]> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::selection_axes(tangent, normal),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The editing frame at the surface differential `du`, `dv`, X along the chart direction
/// `direction` (in its UV metric); `None` for a singular chart.
pub fn selection_frame(du: Vec3, dv: Vec3, direction: [f64; 2]) -> Option<[Vec3; 3]> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::selection_frame(du, dv, direction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// `normal` or its reverse, whichever agrees with the area swept from `origin` by the boundary
/// `stations` in order.
pub fn winding_normal(origin: Vec3, normal: Vec3, stations: impl Iterator<Item = Vec3>) -> Vec3 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::winding_normal(origin, normal, stations),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::winding_normal", Vec3::new(f64::NAN, f64::NAN, f64::NAN)),
    }
}

/// The fraction along the segment `start`-`end` of its point closest to `point`, and the distance
/// to it; `None` for a segment too short to have one.
pub fn segment_proximity(point: Vec3, start: Vec3, end: Vec3) -> Option<(f64, f64)> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::segment_proximity(point, start, end),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// An authored offset `delta` from `origin` carried from the guide frame `before` into `after`,
/// its lengths kept.
pub fn transport_detail(origin: Vec3, delta: Vec3, before: [Vec3; 3], after: [Vec3; 3]) -> Vec3 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::transport_detail(origin, delta, before, after),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::transport_detail", Vec3::new(f64::NAN, f64::NAN, f64::NAN)),
    }
}

/// The material frame of a guide grid, X along `tangent`; `None` when `across` gives no plane.
pub fn guide_frame(tangent: Vec3, across: Vec3) -> Option<[Vec3; 3]> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::guide_frame(tangent, across),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether a continued subdivision control agrees with the old one to arithmetic roundoff after
/// `levels` refinements (independent of the modelling tolerance).
pub fn continued_control_within_roundoff(actual: Vec3, expected: Vec3, levels: usize) -> bool {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::continued_control_within_roundoff(actual, expected, levels),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::continued_control_within_roundoff", false),
    }
}

/// A subdivision coefficient `point` moved from the ordinary stencil's answer `ordinary` to the
/// continued stencil's `continued`.
pub fn continued_control(point: Vec3, ordinary: Vec3, continued: Vec3) -> Vec3 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::continued_control(point, ordinary, continued),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::continued_control", Vec3::new(f64::NAN, f64::NAN, f64::NAN)),
    }
}

/// Whether two evaluated chart stations agree within `tolerance`.
pub fn stations_agree(a: Vec3, b: Vec3, tolerance: f64) -> bool {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::stations_agree(a, b, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::stations_agree", false),
    }
}

/// The station at `uv` of a fitted tensor patch (`degree`, `knots`, `count` controls, each read
/// as homogeneous `components`), placed by `placement`; `None` for a patch or parameter the
/// kernel cannot evaluate.
pub fn fitted_station<C>(
    degree: [usize; 2],
    knots: &[Vec<f64>; 2],
    count: [usize; 2],
    controls: &[C],
    uv: [f64; 2],
    placement: &Matrix,
    components: impl Fn(&C) -> [f64; 4],
) -> Option<Vec3> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::fitted_station(degree, knots, count, controls, uv, placement, components),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Which way a directed edge's ends `source` meet the ends `target` within `tolerance`: as given,
/// reversed, or both for an edge whose ends coincide.
pub fn endpoint_directions(source: [Vec3; 2], target: [Vec3; 2], tolerance: f64) -> [bool; 2] {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::endpoint_directions(source, target, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::endpoint_directions", [false; 2]),
    }
}

/// How the reversed second rim of a weld lines up with the first ([`reversed_rim_phase`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RimPhase {
    /// No cyclic phase fits within the tolerance.
    Missing,
    /// The index on the second rim paired with the first edge.
    Unique(usize),
    /// More than one cyclic phase fits within the tolerance.
    Ambiguous,
}

/// The cyclic phase at which the reversed `second` rim's edge ends meet the `first` rim's within
/// `tolerance`.
pub fn reversed_rim_phase(first: &[[Vec3; 2]], second: &[[Vec3; 2]], tolerance: f64) -> RimPhase {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => match services::form_curves::reversed_rim_phase(first, second, tolerance) {
            services::form_curves::RimPhase::Missing => RimPhase::Missing,
            services::form_curves::RimPhase::Unique(phase) => RimPhase::Unique(phase),
            services::form_curves::RimPhase::Ambiguous => RimPhase::Ambiguous,
        },
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => RimPhase::Missing,
    }
}

/// Homogeneous rational `controls` as points and weights in the frame `inverse` maps into;
/// `None` for a control the kernel does not take (a weight that is not positive).
pub fn rational_controls_in_frame(controls: &[[f64; 4]], inverse: &Matrix) -> Option<(Vec<Vec3>, Vec<f64>)> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::rational_controls_in_frame(controls, inverse),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether the `current` ordered points are the `saved` ones moved and scaled uniformly (a
/// positive factor).
pub fn controls_follow(saved: &[Vec3], current: &[Vec3]) -> bool {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::controls_follow(saved, current),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::controls_follow", false),
    }
}

/// The common normal of `planes`; `None` when they are not coplanar.
pub fn coplanar_normal(planes: impl Iterator<Item = Plane>) -> Option<Vec3> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::coplanar_normal(planes),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The offsets along `normal` of a planar wall's two caps for `thickness` (split both ways when
/// `symmetric`) and the tolerance that sews them; `None` for a thickness that is not finite and
/// nonzero.
pub fn wall_offsets(normal: Vec3, thickness: f64, symmetric: bool) -> Option<([Vec3; 2], f64)> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_curves::wall_offsets(normal, thickness, symmetric),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Area-weighted vertex normals of a preview mesh: one per point, from the triangles around it.
///
/// # Errors
/// [`FormRefused`]: a mesh over the kernel's budget or a triangle naming no point; always in the
/// stub build.
pub fn vertex_normals(points: &[Vec3], triangles: &[[u32; 3]]) -> Result<Vec<Vec3>, FormRefused> {
    match which(OpKind::Tessellate) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_subdivision::vertex_normals(points, triangles).map_err(|e| FormRefused(e.to_string())),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(FormRefused(format!("Form vertex normals: {NO_KERNEL}"))),
    }
}

/// `point` moved by the numeric Form transform in the frame at `pivot` with axes `basis`: moved
/// by `lengths`, turned by `angles` (radians) and scaled by `factors` along the axes, weighted by
/// `weight`. `None` for a transform the kernel does not make (a frame that is not one, numbers
/// not finite).
pub fn numeric(point: Vec3, pivot: Vec3, basis: [Vec3; 3], lengths: [f64; 3], angles: [f64; 3], factors: [f64; 3], weight: f64) -> Option<Vec3> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_transform::numeric(point, pivot, basis, lengths, angles, factors, weight),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The proper rigid or affine map that takes each point of `from` to the one at its index in
/// `to`, when one fits every pair; `None` otherwise.
pub fn fit_between(from: &[Vec3], to: &[Vec3]) -> Option<Fit> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_affine::fit_between(from, to).map(|fit| match fit {
            services::form_affine::Fit::Rigid(m) => Fit::Rigid(m),
            services::form_affine::Fit::Affine(m) => Fit::Affine(m),
        }),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The frame axes `axes` mapped by `matrix`, `None` when the map collapses an axis or a plane.
pub fn mapped_axes(matrix: &Matrix, axes: [Vec3; 3]) -> Option<[Vec3; 3]> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_affine::mapped_axes(matrix, axes),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// `vector` mapped by the linear part of `matrix`.
pub fn vector(matrix: &Matrix, vector: Vec3) -> Vec3 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_affine::vector(matrix, vector),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::vector", Vec3::new(f64::NAN, f64::NAN, f64::NAN)),
    }
}

/// Whether `axes` are a proper orthonormal frame to `tolerance`.
pub fn proper_axes(axes: [Vec3; 3], tolerance: f64) -> bool {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_affine::proper_axes(axes, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::proper_axes", false),
    }
}

/// The matrix of the frame at `origin` with axes `axes`.
pub fn from_frame(origin: Vec3, axes: [Vec3; 3]) -> Matrix {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_affine::from_frame(origin, axes),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::from_frame", [[f64::NAN; 4]; 4]),
    }
}

/// The components of `vector` along the orthonormal axes `axes`.
pub fn frame_vector(axes: [Vec3; 3], vector: Vec3) -> Vec3 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_affine::frame_vector(axes, vector),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::frame_vector", Vec3::new(f64::NAN, f64::NAN, f64::NAN)),
    }
}

/// `point` in the local coordinates of the orthonormal frame at `origin` with axes `axes`.
pub fn frame_point(origin: Vec3, axes: [Vec3; 3], point: Vec3) -> Vec3 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_affine::frame_point(origin, axes, point),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::frame_point", Vec3::new(f64::NAN, f64::NAN, f64::NAN)),
    }
}

/// `point` moved by `delta` weighted by `weight` (a Form translation).
pub fn translate(point: Vec3, delta: Vec3, weight: f64) -> Vec3 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_transform::translate(point, delta, weight),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::translate", Vec3::new(f64::NAN, f64::NAN, f64::NAN)),
    }
}

/// `point` turned about the line through `pivot` along `axis` by `angle` (radians) weighted by
/// `weight`; `None` for an axis the kernel does not turn about.
pub fn rotate(point: Vec3, pivot: Vec3, axis: Vec3, angle: f64, weight: f64) -> Option<Vec3> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_transform::rotate(point, pivot, axis, angle, weight),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// `point` scaled by `factors` along the orthonormal axes `basis` at `pivot`, weighted by `weight`.
pub fn scale(point: Vec3, pivot: Vec3, basis: [Vec3; 3], factors: [f64; 3], weight: f64) -> Vec3 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_transform::scale(point, pivot, basis, factors, weight),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::scale", Vec3::new(f64::NAN, f64::NAN, f64::NAN)),
    }
}

/// The two axes of the plane facing a viewport ray along `direction`, the first near `right`;
/// `None` when they cannot be made.
pub fn view_plane_basis(direction: Vec3, right: Vec3) -> Option<[Vec3; 2]> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_transform::view_plane_basis(direction, right),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// A fixed axis or plane for one translation gesture, quantising its moves ([`SnapFrame::quantise`]).
pub struct SnapFrame {
    #[cfg(feature = "solidcore")]
    frame: services::form_transform::SnapFrame,
}

impl SnapFrame {
    /// The line along `direction`; `None` for a direction the kernel does not take (none in the
    /// stub build).
    pub fn axis(direction: Vec3) -> Option<Self> {
        match which(OpKind::Affine) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => services::form_transform::SnapFrame::axis(direction).map(|frame| Self { frame }),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => None,
        }
    }

    /// The plane of two orthogonal `axes`; `None` for axes the kernel does not take (none in the
    /// stub build).
    pub fn plane(axes: [Vec3; 2]) -> Option<Self> {
        match which(OpKind::Affine) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => services::form_transform::SnapFrame::plane(axes).map(|frame| Self { frame }),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => None,
        }
    }

    /// `delta` quantised to multiples of `step` in this frame.
    pub fn quantise(&self, delta: Vec3, step: f64) -> Option<Vec3> {
        match which(OpKind::Affine) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => self.frame.quantise(delta, step),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => None,
        }
    }
}

/// The angle of `delta` around a manipulation ring with in-plane axes `x` and `y`.
pub fn ring_angle(delta: Vec3, x: Vec3, y: Vec3) -> f64 {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::ring_angle(delta, x, y),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::ring_angle", f64::NAN),
    }
}

/// The distance in pixels between two screen points.
pub fn pixel_distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::pixel_distance(a, b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::pixel_distance", f32::NAN),
    }
}

/// The component in pixels of a screen displacement along a screen direction.
pub fn pixel_component(vector: [f32; 2], direction: [f32; 2]) -> f32 {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::pixel_component(vector, direction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::pixel_component", f32::NAN),
    }
}

/// One exact source curve on its share of a directed quad rim side ([`quad_cap_support`]).
#[derive(Clone, Copy, Debug)]
pub struct CapPiece<'a> {
    /// Its increasing share of the side, on `[0, 1]`.
    pub range: [f64; 2],
    /// Its polynomial degree.
    pub degree: usize,
    /// Its own clamped knots, on `[0, 1]`.
    pub knots: &'a [f64],
    /// Its positive homogeneous controls `[w·x, w·y, w·z, w]`.
    pub controls: &'a [[f64; 4]],
}

/// A quad cap's tensor ([`quad_cap_support`]): its degrees, clamped knots and positive
/// homogeneous controls, control `(i, j)` at `j·count_u + i`.
#[derive(Clone, Debug, PartialEq)]
pub struct CapTensor {
    /// The degrees along u and v.
    pub degree: [usize; 2],
    /// The clamped knots along u and v.
    pub knots: [Vec<f64>; 2],
    /// The positive homogeneous controls.
    pub controls: Vec<[f64; 4]>,
}

/// A certified quad cap support ([`quad_cap_support`]). The planar variant carries its tensor only
/// as a reference for the four exact boundary curves: the cap is a trimmed plane.
#[derive(Clone, Debug, PartialEq)]
pub enum CapSupport<T = CapTensor> {
    /// A regular tensor chart, including certified boundary poles.
    Tensor(T),
    /// A simple planar rim whose interior uses the native plane chart.
    PlanarRim(T),
}

/// The most pieces a quad cap takes, on one side and on all four together
/// ([`quad_cap_support`] refuses more), in every build: solidcore's limit, checked equal to it.
pub const QUAD_CAP_MAX_PIECES: usize = 64;
#[cfg(feature = "solidcore")]
const _: () = assert!(QUAD_CAP_MAX_PIECES == services::form_fill::quad_cap::MAX_PIECES);

/// The certified support of a G0 tensor cap over four explicit, ordered rim sides (bottom, right,
/// top, left), each one or more exact pieces: the kernel normalises the directed sides, embeds
/// them exactly, blends and certifies the cap. Nothing is sampled or refitted.
///
/// # Errors
/// A side missing or with too many pieces ("quad cap needs four complete bounded sides"), or the
/// kernel's refusal of the rim; the stub build has no kernel and refuses every cap.
pub fn quad_cap_support(sides: [&[CapPiece<'_>]; 4]) -> Result<CapSupport, FormRefused> {
    match which(OpKind::Curves) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            use services::form_fill::quad_cap::{self as cap, CapSupport as Support, Piece};
            // Bound the data-only view allocation before building the borrowed piece rows.
            if sides.iter().any(|side| side.is_empty() || side.len() > QUAD_CAP_MAX_PIECES)
                || sides.iter().map(|side| side.len()).sum::<usize>() > QUAD_CAP_MAX_PIECES
            {
                return Err(FormRefused("quad cap needs four complete bounded sides".into()));
            }
            let rows = sides.map(|side| {
                side.iter().map(|p| Piece { range: p.range, degree: p.degree, knots: p.knots, controls: p.controls }).collect::<Vec<_>>()
            });
            let [bottom, right, top, left] = &rows;
            let tensor = |t: services::form_fill::Tensor| CapTensor { degree: t.degree, knots: t.knots, controls: t.controls };
            match cap::support([bottom, right, top, left]).map_err(|e| FormRefused(e.to_string()))? {
                Support::Tensor(t) => Ok(CapSupport::Tensor(tensor(t))),
                Support::PlanarRim(t) => Ok(CapSupport::PlanarRim(tensor(t))),
            }
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(FormRefused(format!("quad cap: {NO_KERNEL}"))),
    }
}

/// The scale factors along `basis` for a drag of `delta` from a handle `length` away: the same
/// factors for the transform and its readout.
pub fn scale_factors(delta: Vec3, length: f64, basis: [Vec3; 3]) -> [f64; 3] {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_transform::scale_factors(delta, length, basis),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::scale_factors", [f64::NAN; 3]),
    }
}

/// The uniform scale factors for a drag of `delta` from a handle `length` away in the view plane
/// of `right` and `up`: the same factors for the transform and its readout.
pub fn uniform_factors(delta: Vec3, length: f64, right: Vec3, up: Vec3) -> [f64; 3] {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_transform::uniform_factors(delta, length, right, up),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::uniform_factors", [f64::NAN; 3]),
    }
}

/// The length of a Form translation `delta` and its components along `basis`.
pub fn translation_measure(delta: Vec3, basis: [Vec3; 3]) -> (f64, [f64; 3]) {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_transform::translation_measure(delta, basis),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::translation_measure", (f64::NAN, [f64::NAN; 3])),
    }
}

/// The most points one soft selection query ([`weights`]) takes: the kernel's.
#[cfg(feature = "solidcore")]
pub const MAX_WEIGHT_POINTS: usize = services::form_transform::MAX_WEIGHT_POINTS;
/// The stub build answers no soft selection query, so it takes no points.
#[cfg(not(feature = "solidcore"))]
pub const MAX_WEIGHT_POINTS: usize = 0;

/// A soft selection query ([`weights`]) that was not answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WeightError {
    /// The radius is not usable, or the falloff choice does not exist.
    InvalidRadius,
    /// The topology or its coordinates are invalid.
    InvalidSource,
    /// The source exceeds the point or face-vertex budget.
    Limit,
    /// Refused, in the kernel's words; always in the stub build.
    Refused(FormRefused),
}

/// The soft selection weight of each point of `points` near the `seeds`, by distance along the
/// logical edges of `faces` within `radius`, with falloff `kind`: only `editable` points move and
/// `locked` points keep a zero weight.
///
/// # Errors
/// [`WeightError`]: a radius, falloff or source the kernel does not take, a source over its
/// budget; [`WeightError::Refused`] in the stub build.
pub fn weights(
    points: &[Vec3],
    faces: &[Vec<usize>],
    seeds: &BTreeSet<usize>,
    editable: &BTreeSet<usize>,
    locked: &BTreeSet<usize>,
    radius: f64,
    kind: usize,
) -> Result<BTreeMap<usize, f64>, WeightError> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_transform::weights(points, faces, seeds, editable, locked, radius, kind).map_err(|e| match e {
            services::form_transform::WeightError::InvalidRadius => WeightError::InvalidRadius,
            services::form_transform::WeightError::InvalidSource => WeightError::InvalidSource,
            services::form_transform::WeightError::Limit => WeightError::Limit,
        }),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(WeightError::Refused(FormRefused(format!("Form soft selection: {NO_KERNEL}")))),
    }
}

/// Whether the column-major affine placement `matrix` (columns 0 to 2 the images of x, y and z,
/// column 3 the translation) is a rigid motion, which keeps a record's topology: no scale, shear
/// or reflection, every entry finite.
pub fn is_rigid_placement(matrix: &[[f64; 4]; 4]) -> bool {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::Rigid::of_matrix(matrix).is_some(),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::is_rigid_placement", false),
    }
}

/// The distance in pixels from the screen point `p` to the screen segment from `a` to `b`.
pub fn pixel_segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::pixel_segment_distance(p, a, b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::pixel_segment_distance", f32::NAN),
    }
}

/// A column-major homogeneous projection and its screen rectangle, for the viewport picks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projection {
    /// World-to-clip transform.
    pub matrix: [[f64; 4]; 4],
    /// Left and top of the screen rectangle, in display points.
    pub origin: [f32; 2],
    /// Width and height of the screen rectangle, in display points.
    pub size: [f32; 2],
}

#[cfg(feature = "solidcore")]
impl From<Projection> for services::forms_view_queries::Projection {
    fn from(Projection { matrix, origin, size }: Projection) -> Self {
        Self { matrix, origin, size }
    }
}

/// The most curves one projected pick index ([`BoundsIndex`]) takes: the kernel's.
#[cfg(feature = "solidcore")]
pub const MAX_CURVES: usize = services::forms_view_queries::MAX_CURVES;
/// The stub build makes no pick index, so it takes no curves.
#[cfg(not(feature = "solidcore"))]
pub const MAX_CURVES: usize = 0;

/// Curve bounds, in source order, for a projected pick query.
pub struct BoundsIndex {
    #[cfg(feature = "solidcore")]
    index: services::forms_view_queries::BoundsIndex,
}

impl BoundsIndex {
    /// The index of the lower and upper `bounds` of each source; `None` for bounds the kernel
    /// does not take (always in the stub build).
    pub fn new(bounds: impl IntoIterator<Item = [Vec3; 2]>) -> Option<Self> {
        match which(OpKind::Query) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => services::forms_view_queries::BoundsIndex::new(bounds).map(|index| Self { index }),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => None,
        }
    }

    /// The indices whose projected bounds lie within `radius` of `pixel`; `None` past `limit`.
    pub fn candidates(&self, projection: Projection, pixel: [f32; 2], radius: f32, limit: usize) -> Option<Vec<usize>> {
        match which(OpKind::Query) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => self.index.candidates(projection.into(), pixel, radius, limit),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => None,
        }
    }
}

/// The projected hits of the curve `evaluate` traces (by fraction) within `radius` of `pixel`, in
/// distance order, as (squared screen distance, fraction, source point); none in the stub build.
pub fn curve_hits(projection: Projection, pixel: [f32; 2], radius: f32, evaluate: impl Fn(f64) -> Option<Vec3>) -> Vec<(f32, f64, Vec3)> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::curve_hits(projection.into(), pixel, radius, evaluate).collect(),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Vec::new(),
    }
}

/// The squared screen distance from `pixel` to the projected `segment` and the world point
/// nearest it; `None` when the segment does not project.
pub fn segment_hit(projection: Projection, pixel: [f32; 2], segment: [Vec3; 2]) -> Option<(f32, Vec3)> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::segment_hit(projection.into(), pixel, segment),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// A picking ray restricted to the visible side of the active section planes.
pub struct SectionRay {
    #[cfg(feature = "solidcore")]
    ray: services::forms_view_queries::SectionRay,
}

impl SectionRay {
    /// Prepare a ray over the renderer's retained interval.
    pub fn new(origin: Vec3, direction: Vec3, span: [f64; 2]) -> Option<Self> {
        match which(OpKind::Query) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => services::forms_view_queries::SectionRay::new(origin, direction, span).map(|ray| Self { ray }),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => None,
        }
    }

    /// The point where the retained ray begins.
    pub fn origin(&self) -> Vec3 {
        #[cfg(feature = "solidcore")]
        return self.ray.origin();
        #[cfg(not(feature = "solidcore"))]
        unanswered("form_maths::SectionRay::origin", Vec3::new(f64::NAN, f64::NAN, f64::NAN))
    }

    /// Convert a retained hit to its depth along the original ray.
    pub fn depth(&self, local: f64) -> Option<f64> {
        #[cfg(feature = "solidcore")]
        return self.ray.depth(local);
        #[cfg(not(feature = "solidcore"))]
        None
    }
}

/// The portion of a display segment inside the section.
pub fn section_segment(segment: [Vec3; 2], span: impl FnOnce(Vec3, Vec3) -> Option<[f64; 2]>) -> Option<[Vec3; 2]> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::section_segment(segment, span),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether the entire enclosed rational control hull is outside the section.
pub fn section_excludes_enclosed_hull(origin: Vec3, normal: Vec3, slack: f64, controls: impl ExactSizeIterator<Item = [[f64; 2]; 4]>) -> bool {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::section_excludes_enclosed_hull(origin, normal, slack, controls),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => false,
    }
}

/// Clip a display triangle against the active section planes.
pub fn section_triangle(triangle: [Vec3; 3], planes: impl IntoIterator<Item = (Vec3, Vec3)>, plane_limit: usize) -> Vec<Vec3> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::section_triangle(triangle, planes, plane_limit),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Vec::new(),
    }
}

/// The depth and ray of an exact source point for its occlusion tests ([`visibility`]).
pub struct Visibility {
    #[cfg(feature = "solidcore")]
    visibility: services::forms_view_queries::Visibility,
}

impl Visibility {
    /// Whether a `hit` depth on the point's own display surface leaves the point visible.
    pub fn own_surface_visible(&self, hit: Option<f64>) -> bool {
        match which(OpKind::Query) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => self.visibility.own_surface_visible(hit),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => unanswered("form_maths::Visibility::own_surface_visible", false),
        }
    }

    /// The exact point's ray (origin, direction) and depth, for context bodies shown beside it.
    pub fn context_ray(&self) -> (Vec3, Vec3, f64) {
        match which(OpKind::Query) {
            #[cfg(feature = "solidcore")]
            Which::Solidcore => self.visibility.context_ray(),
            #[cfg(not(feature = "solidcore"))]
            Which::Stub => {
                let nan = Vec3::new(f64::NAN, f64::NAN, f64::NAN);
                unanswered("form_maths::Visibility::context_ray", (nan, nan, f64::NAN))
            }
        }
    }
}

/// The occlusion tests of `point` seen along the ray from `origin` in `direction`, with `nearby`
/// the origin of a ray one step away on screen and `fit` the display tolerance; `None` when they
/// cannot be made (always in the stub build).
pub fn visibility(point: Vec3, origin: Vec3, direction: Vec3, nearby: Vec3, fit: f64, perspective: bool) -> Option<Visibility> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => {
            services::forms_view_queries::visibility(point, origin, direction, nearby, fit, perspective).map(|visibility| Visibility { visibility })
        }
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether a context `hit` along the ray from `origin` comes before the point at `depth` by more
/// than arithmetic roundoff.
pub fn occludes(origin: Vec3, depth: f64, hit: f64) -> bool {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::occludes(origin, depth, hit),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::occludes", false),
    }
}

/// The squared distance from `eye` to `point`, which orders overlapping projected Form points.
pub fn distance2(point: Vec3, eye: Vec3) -> f64 {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::forms_view_queries::distance2(point, eye),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("form_maths::distance2", f64::NAN),
    }
}

/// One rational Bezier span of a guide curve ([`bezier_pieces`]).
#[derive(Clone, Debug, PartialEq)]
pub struct BezierPiece {
    /// The span's parameter interval on the original B-spline. The controls take a local 0..1
    /// parameter.
    pub parameter: [f64; 2],
    /// The exact homogeneous world controls, in Bernstein order.
    pub controls: Vec<[f64; 4]>,
}

/// The rational Bezier spans of the clamped B-spline of `degree` with `knots` and homogeneous
/// `controls`, split at interior knots of multiplicity the degree (or one more), spending
/// `remaining` work.
///
/// # Errors
/// Another knot structure, a malformed spline or a spent budget, in the kernel's words; always in
/// the stub build.
pub fn bezier_pieces(degree: usize, knots: &[f64], controls: &[[f64; 4]], remaining: &mut usize) -> Result<Vec<BezierPiece>, &'static str> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_guide_curves::bezier_pieces(degree, knots, controls, remaining)
            .map(|pieces| pieces.into_iter().map(|piece| BezierPiece { parameter: piece.parameter, controls: piece.controls }).collect()),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err("Form guide Bezier pieces: this build has no geometry kernel"),
    }
}

/// The record curve `curve` restricted exactly to its parameter interval `range`, as homogeneous
/// world controls of rational Bezier spans, spending `remaining` work.
///
/// # Errors
/// A curve over the kernel's budget, one it cannot restrict exactly (a procedural intersection)
/// or a spent budget, in the kernel's words; always in the stub build.
pub fn source_curve(curve: &Curve, range: [f64; 2], remaining: &mut usize) -> Result<Vec<Vec<[f64; 4]>>, String> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => services::form_guide_curves::source_curve(curve, range, remaining),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(format!("Form guide curve: {NO_KERNEL}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// solidcore's Forms maths answers through the router as it does through the adapter.
    #[cfg(feature = "solidcore")]
    #[test]
    fn the_shipped_kernel_answers_the_forms_maths() {
        let x = Vec3::new(2.0, 0.0, 0.0);
        assert_eq!(segment_direction(x), Some(Vec3::new(1.0, 0.0, 0.0)));
        assert_eq!(segment_direction(Vec3::ZERO), None);
        assert_eq!(component_along(Vec3::new(3.0, 4.0, 5.0), Vec3::new(0.0, 1.0, 0.0)), 4.0);
        assert!(continued_control_within_roundoff(x, x, 2));
        assert!(!continued_control_within_roundoff(x, Vec3::new(2.0, 1e-3, 0.0), 2));
        let points = [Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        assert_eq!(vertex_normals(&points, &[[0, 1, 2]]), Ok(vec![Vec3::new(0.0, 0.0, 1.0); 3]));
        let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        assert_eq!(numeric(x, Vec3::ZERO, axes, [0.0, 0.0, 1.0], [0.0; 3], [1.0; 3], 1.0), Some(Vec3::new(2.0, 0.0, 1.0)));
        let moved: Vec<_> = points.iter().map(|&p| p + Vec3::new(0.0, 0.0, 5.0)).collect();
        let fit = fit_between(&points, &moved);
        assert!(matches!(fit, Some(Fit::Rigid(_))), "a translation is rigid: {fit:?}");
        if let Some(Fit::Rigid(m)) = fit {
            assert_eq!(mapped_axes(&m, axes), Some(axes));
            assert_eq!(vector(&m, x), x);
        }
        assert_eq!(translate(x, x, 0.5), Vec3::new(3.0, 0.0, 0.0));
        assert_eq!(scale(x, Vec3::ZERO, axes, [2.0, 1.0, 1.0], 1.0), Vec3::new(4.0, 0.0, 0.0));
        let turned = rotate(x, Vec3::ZERO, axes[2], std::f64::consts::FRAC_PI_2, 1.0).map(|p| [p.x, p.y - 2.0, p.z]);
        assert!(turned.is_some_and(|d| d.iter().all(|c| c.abs() < 1e-12)), "{turned:?}");
        assert!(view_plane_basis(axes[2], axes[0]).is_some());
        let snapped = SnapFrame::axis(axes[0]).and_then(|frame| frame.quantise(Vec3::new(1.4, 0.0, 0.0), 1.0));
        assert_eq!(snapped, Some(Vec3::new(1.0, 0.0, 0.0)));
        assert!(SnapFrame::plane([axes[0], axes[1]]).is_some());
        assert!((ring_angle(axes[1], axes[0], axes[1]) - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert_eq!(pixel_distance([0.0, 0.0], [3.0, 4.0]), 5.0);
        assert_eq!(pixel_component([3.0, 4.0], [0.0, 1.0]), 4.0);
        assert_eq!(scale_factors(Vec3::ZERO, 1.0, axes), [1.0; 3]);
        assert_eq!(uniform_factors(Vec3::ZERO, 1.0, axes[0], axes[1]), [1.0; 3]);
        assert_eq!(translation_measure(Vec3::new(3.0, 4.0, 0.0), axes), (5.0, [3.0, 4.0, 0.0]));
        const { assert!(MAX_WEIGHT_POINTS > 0) };
        let faces = vec![vec![0, 1, 2]];
        let all: BTreeSet<usize> = (0..3).collect();
        let seed = BTreeSet::from([0]);
        let weighted = weights(&points, &faces, &seed, &all, &BTreeSet::new(), 10.0, 0);
        assert!(weighted.as_ref().is_ok_and(|w| w.get(&0) == Some(&1.0)), "{weighted:?}");
        assert_eq!(weights(&points, &faces, &seed, &all, &BTreeSet::new(), f64::NAN, 0), Err(WeightError::InvalidRadius));
        let mut placement = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 6.0, 7.0, 1.0]];
        assert!(is_rigid_placement(&placement));
        placement[0][0] = 2.0;
        assert!(!is_rigid_placement(&placement));
        assert_eq!(pixel_segment_distance([0.0, 3.0], [-1.0, 0.0], [1.0, 0.0]), 3.0);
        // The identity view of the square [-1, 1]^2 onto a 100-point screen.
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let view = Projection { matrix: identity, origin: [0.0, 0.0], size: [100.0, 100.0] };
        const { assert!(MAX_CURVES > 0) };
        let index = BoundsIndex::new([[Vec3::ZERO, Vec3::new(0.1, 0.1, 0.0)], [Vec3::new(0.8, 0.8, 0.0), Vec3::new(0.9, 0.9, 0.0)]]);
        let candidates = index.and_then(|index| index.candidates(view, [52.0, 48.0], 5.0, 8));
        assert_eq!(candidates, Some(vec![0]));
        let segment = [Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.5, 0.0, 0.0)];
        let hit = segment_hit(view, [50.0, 50.0], segment);
        assert!(hit.is_some_and(|(d, p)| d < 1e-6 && p.x.abs() < 1e-9), "{hit:?}");
        let hits = curve_hits(view, [50.0, 50.0], 5.0, |t| Some(Vec3::new(t - 0.5, 0.0, 0.0)));
        assert!(hits.first().is_some_and(|&(d, t, _)| d < 1e-6 && (t - 0.5).abs() < 1e-6), "{hits:?}");
        let seen = visibility(Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.01, 0.0, 10.0), 0.01, false);
        assert!(seen.as_ref().is_some_and(|v| v.own_surface_visible(None)));
        assert!(seen.is_some_and(|v| v.context_ray().2.is_finite()));
        assert!(occludes(Vec3::ZERO, 10.0, 5.0) && !occludes(Vec3::ZERO, 10.0, 10.0));
        assert_eq!(distance2(Vec3::new(3.0, 4.0, 0.0), Vec3::ZERO), 25.0);
        // A quadratic Bezier is one span whose controls are its own.
        let arc = [[0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 0.0, 1.0], [2.0, 0.0, 0.0, 1.0]];
        let pieces = bezier_pieces(2, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &arc, &mut 1024);
        assert_eq!(pieces, Ok(vec![BezierPiece { parameter: [0.0, 1.0], controls: arc.to_vec() }]));
        assert!(bezier_pieces(2, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &arc, &mut 0).is_err());
        let line = Curve::Polyline { points: vec![[0.0; 3], [2.0, 0.0, 0.0]] };
        let restricted = source_curve(&line, [0.0, 1.0], &mut 1024);
        assert!(restricted.as_ref().is_ok_and(|pieces| pieces.len() == 1), "{restricted:?}");
        // Editing frames, boundary readings and placement frames.
        let [ex, ey, ez] = axes;
        assert_eq!(selection_unit(x), Some(ex));
        assert_eq!(selection_unit(Vec3::ZERO), None);
        assert_eq!(selection_normal(ex, ey), Some(ez));
        assert_eq!(selection_normal(ex, x), None);
        assert_eq!(selection_axes(x, ez), Some(axes));
        assert_eq!(selection_frame(ex, ey, [1.0, 0.0]), Some(axes));
        assert_eq!(guide_frame(x, ey), Some(axes));
        assert_eq!(guide_frame(x, x), None);
        assert_eq!(transport_detail(Vec3::ZERO, x, axes, [ey, -ex, ez]), Vec3::new(0.0, 2.0, 0.0));
        assert_eq!(winding_normal(Vec3::ZERO, -ez, points.into_iter()), ez);
        assert_eq!(segment_proximity(Vec3::new(1.0, 3.0, 0.0), Vec3::ZERO, x), Some((0.5, 3.0)));
        assert_eq!(segment_proximity(x, x, x), None);
        let origin = Vec3::new(5.0, 6.0, 7.0);
        assert!(proper_axes(axes, 1e-12) && !proper_axes([ex, ex, ez], 1e-12));
        assert_eq!(from_frame(origin, axes)[3], [5.0, 6.0, 7.0, 1.0]);
        assert_eq!(frame_point(origin, axes, origin + x), x);
        assert_eq!(frame_vector([ey, -ex, ez], x), Vec3::new(0.0, -2.0, 0.0));
        // Continued controls, chart stations, weld rims, support controls and planar walls.
        assert_eq!(continued_control(x, ex, ey), Vec3::new(1.0, 1.0, 0.0));
        assert!(stations_agree(x, Vec3::new(2.0, 1e-9, 0.0), 1e-7) && !stations_agree(x, origin, 1e-7));
        // The bilinear patch on the unit square, moved by `origin`.
        let corners = [[0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0], [1.0, 1.0, 0.0, 1.0]];
        let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let moved = from_frame(origin, axes);
        let station = fitted_station([1, 1], &knots, [2, 2], &corners, [0.5, 0.5], &moved, |&c| c);
        assert!(station.is_some_and(|p| [p.x - 5.5, p.y - 6.5, p.z - 7.0].iter().all(|d| d.abs() < 1e-12)), "{station:?}");
        assert_eq!(fitted_station([1, 1], &knots, [2, 2], &corners, [2.0, 0.5], &moved, |&c| c), None);
        assert_eq!(endpoint_directions([Vec3::ZERO, x], [x, Vec3::ZERO], 1e-9), [false, true]);
        let rim = [[Vec3::ZERO, ex], [ex, ey], [ey, Vec3::ZERO]];
        let reversed: Vec<_> = rim.iter().rev().map(|&[a, b]| [b, a]).collect();
        assert_eq!(reversed_rim_phase(&rim, &reversed, 1e-9), RimPhase::Unique(2));
        assert_eq!(reversed_rim_phase(&rim, &rim[..2], 1e-9), RimPhase::Missing);
        let identity = from_frame(Vec3::ZERO, axes);
        let framed = rational_controls_in_frame(&[[0.0, 0.0, 0.0, 2.0], [2.0, 0.0, 0.0, 2.0]], &identity);
        assert_eq!(framed, Some((vec![Vec3::ZERO, ex], vec![1.0, 1.0])));
        assert_eq!(rational_controls_in_frame(&[[0.0; 4], [1.0; 4]], &identity), None);
        let grown: Vec<_> = points.iter().map(|&p| p * 2.0 + origin).collect();
        assert!(controls_follow(&points, &grown) && !controls_follow(&points, &points[..2]));
        assert_eq!(coplanar_normal([Plane::XY, Plane::XY].into_iter()), Some(ez));
        assert_eq!(coplanar_normal([Plane::XY, Plane::XZ].into_iter()), None);
        assert_eq!(wall_offsets(ez, 2.0, true).map(|(caps, _)| caps), Some([-ez, ez]));
        assert_eq!(wall_offsets(ez, 0.0, false), None);
    }

    /// The stub build has no kernel to ask, so it refuses or answers nothing a caller takes.
    #[cfg(not(feature = "solidcore"))]
    #[test]
    fn the_stub_answers_no_forms_maths() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(segment_direction(x), None);
        assert!(component_along(x, x).is_nan());
        assert!(!continued_control_within_roundoff(x, x, 1));
        let refused = vertex_normals(&[x], &[]).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains(NO_KERNEL), "{refused}");
        assert_eq!(numeric(x, x, [x; 3], [0.0; 3], [0.0; 3], [1.0; 3], 1.0), None);
        assert_eq!(fit_between(&[x], &[x]), None);
        assert!(translate(x, x, 1.0).x.is_nan());
        assert!(scale(x, x, [x; 3], [1.0; 3], 1.0).x.is_nan());
        assert_eq!(rotate(x, x, x, 1.0, 1.0), None);
        assert_eq!(view_plane_basis(x, x), None);
        assert!(SnapFrame::axis(x).is_none() && SnapFrame::plane([x, x]).is_none());
        assert!(ring_angle(x, x, x).is_nan());
        assert!(pixel_distance([0.0; 2], [1.0; 2]).is_nan() && pixel_component([0.0; 2], [1.0; 2]).is_nan());
        let side = [CapPiece { range: [0.0, 1.0], degree: 1, knots: &[0.0, 0.0, 1.0, 1.0], controls: &[[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]] }];
        let refused = quad_cap_support([&side; 4]).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains(NO_KERNEL), "{refused}");
        assert!(scale_factors(x, 1.0, [x; 3]).iter().all(|f| f.is_nan()));
        assert!(uniform_factors(x, 1.0, x, x).iter().all(|f| f.is_nan()));
        assert!(translation_measure(x, [x; 3]).0.is_nan());
        assert_eq!(MAX_WEIGHT_POINTS, 0);
        let none = BTreeSet::new();
        let refused = weights(&[x], &[], &none, &none, &none, 1.0, 0);
        assert!(matches!(&refused, Err(WeightError::Refused(FormRefused(why))) if why.contains(NO_KERNEL)), "{refused:?}");
        assert!(!is_rigid_placement(&[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]));
        assert!(pixel_segment_distance([0.0; 2], [1.0; 2], [2.0; 2]).is_nan());
        let view = Projection { matrix: [[1.0; 4]; 4], origin: [0.0; 2], size: [1.0; 2] };
        assert_eq!(MAX_CURVES, 0);
        assert!(BoundsIndex::new([[x, x]]).is_none());
        assert!(curve_hits(view, [0.0; 2], 1.0, |_| Some(x)).is_empty());
        assert_eq!(segment_hit(view, [0.0; 2], [x, x]), None);
        assert!(visibility(x, x, x, x, 1.0, false).is_none());
        assert!(!occludes(x, 1.0, 0.0));
        assert!(distance2(x, x).is_nan());
        let refused = bezier_pieces(1, &[0.0, 0.0, 1.0, 1.0], &[[0.0; 4]; 2], &mut 1024);
        assert!(refused.is_err_and(|why| why.contains(NO_KERNEL)));
        let line = Curve::Polyline { points: vec![[0.0; 3], [1.0, 0.0, 0.0]] };
        assert!(source_curve(&line, [0.0, 1.0], &mut 1024).is_err_and(|why| why.contains(NO_KERNEL)));
        assert_eq!(selection_unit(x), None);
        assert_eq!(selection_normal(x, x), None);
        assert_eq!(selection_axes(x, x), None);
        assert_eq!(selection_frame(x, x, [1.0, 0.0]), None);
        assert_eq!(guide_frame(x, x), None);
        assert!(transport_detail(x, x, [x; 3], [x; 3]).x.is_nan());
        assert!(winding_normal(x, x, [x].into_iter()).x.is_nan());
        assert_eq!(segment_proximity(x, x, x), None);
        assert!(!proper_axes([x; 3], 1.0));
        assert!(from_frame(x, [x; 3]).iter().flatten().all(|c| c.is_nan()));
        assert!(frame_point(x, [x; 3], x).x.is_nan() && frame_vector([x; 3], x).x.is_nan());
        assert!(continued_control(x, x, x).x.is_nan());
        assert!(!stations_agree(x, x, 1.0));
        let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        assert_eq!(fitted_station([1, 1], &knots, [2, 2], &[[0.0, 0.0, 0.0, 1.0]; 4], [0.5; 2], &[[1.0; 4]; 4], |&c| c), None);
        assert_eq!(endpoint_directions([x, x], [x, x], 1.0), [false; 2]);
        assert_eq!(reversed_rim_phase(&[[x, x]; 3], &[[x, x]; 3], 1.0), RimPhase::Missing);
        assert_eq!(rational_controls_in_frame(&[[0.0, 0.0, 0.0, 1.0]; 2], &[[1.0; 4]; 4]), None);
        assert!(!controls_follow(&[x, x], &[x, x]));
        assert_eq!(coplanar_normal([Plane::XY].into_iter()), None);
        assert_eq!(wall_offsets(x, 1.0, false), None);
    }
}
