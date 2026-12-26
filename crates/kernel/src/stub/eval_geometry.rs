//! The stub build's exact face and edge reads, under the solidcore build's names: a face's
//! evaluator with its trim loops ([`FaceGeometry`]) and an edge's exact curve ([`CurveGeometry`]).
//! Their evaluator forms are the open plan forms ([`EvalSurface`], [`EvalCurve`]) the solidcore
//! build's carry, but only a kernel reads them off a body, so no value of either type exists here:
//! [`face_geometry`] and [`edge_geometry`] refuse, and the readers need no answer.
use solidcore_nurbs::plan::{EvalCurve, EvalSurface};
use solidcraft_kernel_api::record::Vec3;

use super::body::Body;
use super::{NO_KERNEL, Never};
use crate::{KernelError, Result};

/// An exact edge and its oriented original parameter interval.
#[derive(Clone, Debug)]
pub struct CurveGeometry {
    /// A rational shape representation for control hulls. Its parameter may differ from an
    /// analytic record's angle. Use [`Self::at`] for positions and derivatives.
    pub curve: EvalCurve,
    /// The edge's parameter interval, in its direction.
    pub range: [f64; 2],
    never: Never,
}

impl CurveGeometry {
    /// The homogeneous control points of the rational shape, unless the edge is a traced
    /// intersection.
    pub fn control_points(&self) -> Option<&[[f64; 4]]> {
        match self.never {}
    }
    /// Whether the edge is a straight line.
    pub fn is_linear(&self) -> bool {
        match self.never {}
    }
    /// The parameters where the edge's pieces meet.
    pub fn parameter_breaks(&self) -> &[f64] {
        match self.never {}
    }
    /// Position and derivative with respect to the normalized interval 0..1.
    pub fn at(&self, _fraction: f64) -> Option<(Vec3, Vec3)> {
        match self.never {}
    }
    /// A bounded polygon of this exact edge, with certified chord deviation.
    ///
    /// # Errors
    /// Never returns: no value of this type exists in the stub build.
    pub fn path_samples(&self, _tolerance: f64, _limit: usize) -> Result<Vec<Vec3>> {
        match self.never {}
    }
    /// The exact tensor between two translated copies of this spline edge.
    ///
    /// # Errors
    /// Never returns: no value of this type exists in the stub build.
    pub fn planar_wall_strip(&self, _offsets: [Vec3; 2], _work: &mut usize) -> Result<Body> {
        match self.never {}
    }
}

/// A face's exact evaluator, trim loops in natural surface order, and shell sense.
#[derive(Clone, Debug)]
pub struct FaceGeometry {
    /// The face's surface, in the plan evaluator's form.
    pub surface: EvalSurface,
    /// The trim loops, each edge's curve in loop order.
    pub loops: Vec<Vec<CurveGeometry>>,
    /// The outer loop's index in [`Self::loops`].
    pub outer: usize,
    /// Whether the surface's normal points out of the shell.
    pub outward: bool,
    never: Never,
}

impl FaceGeometry {
    /// The surface parameters of `point`, from `near` when given, within `tolerance`.
    ///
    /// # Errors
    /// Never returns: no value of this type exists in the stub build.
    pub fn parameters(&self, _point: Vec3, _near: Option<[f64; 2]>, _tolerance: f64) -> Result<[f64; 2]> {
        match self.never {}
    }
}

/// Face `face`'s exact evaluator and trim loops.
///
/// # Errors
/// Always, in the stub build.
pub fn face_geometry(_body: &Body, _face: usize) -> Result<FaceGeometry> {
    Err(KernelError::Failed(format!("face geometry: {NO_KERNEL}")))
}

/// The exact curves of `edges`, each in its own direction.
///
/// # Errors
/// Always, in the stub build.
pub fn edge_geometry(_body: &Body, _edges: &[usize]) -> Result<Vec<CurveGeometry>> {
    Err(KernelError::Failed(format!("edge geometry: {NO_KERNEL}")))
}
