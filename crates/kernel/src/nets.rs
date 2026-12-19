//! The router's control nets ([`solidcraft_kernel_api::ControlNets`]), as
//! `solidcraft_kernel::nets`: the control net of the B-spline surface a face lies on, for a client
//! to show, the findings on it for a client's hints, and the edits of nets that keep a body's
//! topology (a face refitted within a certified bound). The stub build reads no face, so it
//! refuses them all as a body with no exact faces ([`NetRefused::NoRecord`]).

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::ControlNets;
use solidcraft_kernel_api::OpKind;

pub use solidcraft_kernel_api::nets::{
    Continuity, ConvertRefused, CreaseRun, EdgeEdit, EdgeEdited, EditLimits, FaceConverted, FaceEdit, FaceEdited, FaceNet, GapLaw, GapOutlier,
    GapTrend, KnotCheck, KnotSkip, MAX_NET_POINTS, NearPair, NetCheck, NetDirection, NetEdit, NetEditRefused, NetEdited, NetRefused, NetShape,
    RemovedKnot, RunGap,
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
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.edit_nets(body, edits, limits),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (body, limits);
            Err(NetEditRefused::Net { face: edits.first().map_or(0, |e| e.face), why: NetRefused::NoRecord })
        }
    }
}

/// `body` with the faces `faces` names (each by its index in the body's record) on their exact
/// NURBS forms ([`ControlNets::convert_to_nurbs`]): the same topology in the same order, every
/// point where it was, a face on a B-spline surface already left as it is. The result counts in
/// the Offset family, as the net edits do: it changes the surfaces of a body's faces in place.
///
/// # Errors
/// [`ConvertRefused`]: no faces, no such face, a blend or sweep face, a face with no exact NURBS
/// form, a mesh body, the kernel's failure.
pub fn convert_to_nurbs(body: &crate::Body, faces: &[usize]) -> Result<(crate::Body, Vec<FaceConverted>), ConvertRefused> {
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.convert_to_nurbs(body, faces),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (body, faces);
            Err(ConvertRefused::NoRecord)
        }
    }
}
