//! The router's control nets ([`solidcraft_kernel_api::ControlNets`]), as
//! `solidcraft_kernel::nets`: the control net of the B-spline surface a face lies on, for a client
//! to show, the findings on it for a client's hints, and a move of its control points.

use solidcraft_kernel_api::{ControlNets, OpKind};

pub use solidcraft_kernel_api::nets::{
    CreaseRun, FaceNet, GapLaw, GapOutlier, GapTrend, KnotCheck, KnotSkip, MAX_NET_POINTS, NearPair, NetCheck, NetDirection, NetFalloff,
    NetFalloffShape, NetMove, NetMoveRefused, NetMoved, NetPicks, NetRefused, RemovedKnot, RunGap,
};

use crate::{Which, which};
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The control net of the B-spline surface face `face` of `body` lies on (its index in the body's
/// record), at most `max_points` points ([`MAX_NET_POINTS`] for a client to draw).
///
/// # Errors
/// [`NetRefused`]: no such face, a face not on a B-spline surface of its own, a net of more than
/// `max_points` points, a mesh body, a surface the kernel does not read.
pub fn face_net(body: &crate::Body, face: usize, max_points: usize) -> Result<FaceNet, NetRefused> {
    match which(OpKind::ControlNets) {
        Which::Solidcore => Solidcore.face_net(body, face, max_points),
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
        Which::Solidcore => Solidcore.check_net(body, face, max_points, tolerance),
    }
}

/// `body` with the control points `mv` picks on one of its faces moved by its offset (and the
/// points around them by their falloff weight), the body's faces and edges kept, each in its place,
/// and what the move did ([`ControlNets::move_net`]).
///
/// # Errors
/// [`NetMoveRefused`]: a face whose net cannot be edited, picks past the net, an offset not
/// finite, a neighbour that cannot follow the move.
pub fn move_net(body: &crate::Body, mv: &NetMove) -> Result<(crate::Body, NetMoved), NetMoveRefused> {
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    match which(OpKind::ControlNets) {
        Which::Solidcore => Solidcore.move_net(body, mv),
    }
}
