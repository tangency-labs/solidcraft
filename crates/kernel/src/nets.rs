//! The router's control nets ([`solidcraft_kernel_api::ControlNets`]), as
//! `solidcraft_kernel::nets`: the control net of the B-spline surface a face lies on, for a client
//! to show, the findings on it for a client's hints, and the edits of nets that keep a body's
//! topology (points moved or a face refitted within a certified bound).

use solidcraft_kernel_api::{ControlNets, OpKind};

pub use solidcraft_kernel_api::nets::{
    Continuity, CreaseRun, EdgeEdit, EdgeEdited, EditLimits, FaceEdit, FaceEdited, FaceNet, GapLaw, GapOutlier, GapTrend, KnotCheck, KnotSkip,
    MAX_NET_POINTS, NearPair, NetCheck, NetDirection, NetEdit, NetEditRefused, NetEdited, NetFalloff, NetFalloffShape, NetMove, NetMoveRefused,
    NetMoved, NetPicks, NetRefused, NetShape, RemovedKnot, RunGap,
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

/// `body` with the control nets of the faces `edits` names edited (each by its index in the
/// body's record), within `limits` ([`ControlNets::edit_nets`]): the same topology in the same
/// order, every edited face within `limits.tolerance` of its old surface by the kernel's certified
/// bound, the faces not edited on their own surfaces. The result counts in the Offset family, as
/// Fair Surface's does: it changes the surfaces of a body's faces in place.
///
/// # Errors
/// [`NetEditRefused`]: a face the edit does not take, a bound past the tolerance, an edge neither
/// taken, held nor shared, a lost continuity, an argument out of range.
pub fn edit_nets(body: &crate::Body, edits: &[FaceEdit], limits: &EditLimits) -> Result<(crate::Body, NetEdited), NetEditRefused> {
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    match which(OpKind::ControlNets) {
        Which::Solidcore => Solidcore.edit_nets(body, edits, limits),
    }
}
