//! The router's control nets ([`solidcraft_kernel_api::ControlNets`]), as
//! `solidcraft_kernel::nets`: the control net of the B-spline surface a face lies on, for a client
//! to show, and the findings on it for a client's hints. The stub build reads no face, so it
//! refuses both as a body with no exact faces ([`NetRefused::NoRecord`]).

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::ControlNets;
use solidcraft_kernel_api::OpKind;

pub use solidcraft_kernel_api::nets::{
    CreaseRun, FaceNet, GapLaw, GapOutlier, GapTrend, KnotCheck, KnotSkip, MAX_NET_POINTS, NearPair, NetCheck, NetDirection, NetRefused, RemovedKnot,
    RunGap,
};

use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The control net of the B-spline surface face `face` of `body` lies on (its index in the body's
/// record), at most `max_points` points ([`MAX_NET_POINTS`] for a client to draw).
///
/// # Errors
/// [`NetRefused`]: no such face, a face not on a B-spline surface of its own, a net of more than
/// `max_points` points, a mesh body, a surface the kernel does not read.
pub fn face_net(body: &crate::Body, face: usize, max_points: usize) -> Result<FaceNet, NetRefused> {
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.face_net(body, face, max_points),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (body, face, max_points);
            Err(NetRefused::NoRecord)
        }
    }
}

/// The findings on the control net of the B-spline surface face `face` of `body` lies on: nearly
/// coincident control points, uneven crease runs, and the knots that can be removed within
/// `tolerance` with the kernel's certified bound.
///
/// # Errors
/// As [`face_net`].
pub fn check_net(body: &crate::Body, face: usize, max_points: usize, tolerance: f64) -> Result<NetCheck, NetRefused> {
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.check_net(body, face, max_points, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (body, face, max_points, tolerance);
            Err(NetRefused::NoRecord)
        }
    }
}
