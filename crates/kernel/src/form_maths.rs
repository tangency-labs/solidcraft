//! The Forms editor's maths the router answers, as `solidcraft_kernel::form_maths`: directions
//! and components along them ([`segment_direction`], [`component_along`]), the roundoff check of a
//! continued subdivision control ([`continued_control_within_roundoff`]), a preview's vertex
//! normals ([`vertex_normals`]), the numeric point transform ([`numeric`]) and the rigid or affine
//! map that fits moved controls ([`fit_between`], [`mapped_axes`], [`vector`]).
//!
//! The router asks the kernel that runs the call ([`crate::which`]). solidcore's Forms maths is the
//! one implementation: the solidcore build asks it through its adapter. The stub build has no
//! kernel to ask: it refuses where the call can refuse ([`vertex_normals`]), answers nothing where
//! the answer is optional, and otherwise answers a value no caller takes for a real one (NaN,
//! false).
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use std::fmt;

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::affine::Matrix;
use solidcraft_kernel_api::record::Vec3;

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
    }
}
