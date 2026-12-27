//! The router's control nets ([`solidcraft_kernel_api::ControlNets`]), as
//! `solidcraft_kernel::nets`: the control net of the B-spline surface a face lies on, for a client
//! to show, the findings on it for a client's hints, the edits of nets that keep a body's
//! topology (a face refitted within a certified bound), and a sheet made on a given net. The stub
//! build reads no face, so it refuses the reads and edits as a body with no exact faces
//! ([`NetRefused::NoRecord`]) and makes no sheet ([`NetSheetRefused::Unsupported`]).

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::ControlNets;
use solidcraft_kernel_api::OpKind;

pub use solidcraft_kernel_api::nets::{
    BoxSide, Continuity, ConvertRefused, CreaseRun, EdgeEdit, EdgeEdited, EditLimits, FaceConverted, FaceEdit, FaceEdited, FaceField, FaceNet,
    Falloff, FalloffShape, FieldLock, FieldLocks, GapLaw, GapOutlier, GapTrend, KnotCheck, KnotSkip, MAX_NET_LINE_POINTS, MAX_NET_POINTS, NearPair,
    NetCheck, NetCrease, NetDirection, NetEdit, NetEditRefused, NetEdited, NetInput, NetRefused, NetShape, NetSheet, NetSheetRefused, OwnSurfaces,
    ParameterSplit, ParameterSplitRefused, PointMove, RemovedKnot, RunGap, WeightedMove,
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

/// The control net an Edit Face moves on face `face` of `body`: a B-spline face's own, or an
/// analytic face's exact NURBS form over it, which the edit keeps
/// ([`solidcraft_kernel_api::ControlNets::edit_net`]).
///
/// # Errors
/// As [`face_net`]; an analytic face with no exact NURBS form over it, by its kind.
pub fn edit_net(body: &crate::Body, face: usize, max_points: usize) -> Result<FaceNet, NetRefused> {
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.edit_net(body, face, max_points),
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
/// form, a result that fails a test of the kernel's check the body passed, a mesh body, the
/// kernel's failure.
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

/// `body` with each of its faces `cut` that parameter lines of its B-spline surface bound on the
/// surface over the face alone ([`ControlNets::own_surfaces`]), `None` when there is none; its other
/// faces are left as they are. The result counts in the Offset family, as the other changes of a
/// face's net in place do.
///
/// # Errors
/// [`NetEditRefused`]: a face the body does not have, a net the kernel cannot cut, or a result it
/// does not take.
pub fn own_surfaces(body: &crate::Body, cut: &[usize]) -> Result<(Option<crate::Body>, OwnSurfaces), NetEditRefused> {
    crate::result_versions::mark_family(crate::result_versions::Family::Offset);
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.own_surfaces(body, cut),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (body, cut);
            Err(NetEditRefused::Unsupported)
        }
    }
}

/// `body` with face `face` split along the line where its parameter `along` is `value`
/// ([`ControlNets::split_at_parameter`]). The result counts in the Split family, as the other
/// splits of a face do.
///
/// # Errors
/// [`ParameterSplitRefused`]: a face with no net of its own, a value not strictly between its ends,
/// a line that does not cross it.
pub fn split_at_parameter(
    body: &crate::Body,
    face: usize,
    along: NetDirection,
    value: f64,
) -> Result<ParameterSplit<crate::Body>, ParameterSplitRefused> {
    crate::result_versions::mark_family(crate::result_versions::Family::Split);
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.split_at_parameter(body, face, along, value),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (body, face, along, value);
            Err(ParameterSplitRefused::Unsupported)
        }
    }
}

/// A sheet body of one face on the B-spline surface `net` gives, over its whole natural box
/// ([`ControlNets::sheet_from_net`]), with what the sheet is. The result counts in the Make
/// family, as the other surfaces made from their definitions do.
///
/// # Errors
/// [`NetSheetRefused`]: a net the kernel does not take, a surface of no area, an internal pole, a
/// sheet that fails the body check otherwise.
pub fn sheet_from_net(net: &NetInput) -> Result<(crate::Body, NetSheet), NetSheetRefused> {
    crate::result_versions::mark_family(crate::result_versions::Family::Make);
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.sheet_from_net(net),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = net;
            Err(NetSheetRefused::Unsupported)
        }
    }
}

/// `body` with face `face` displaced in place by the offset field `field` (Edit Face): the same
/// faces, edges and vertices, as [`solidcraft_kernel_api::ControlNets::field_face`] makes it.
///
/// # Errors
/// As [`solidcraft_kernel_api::ControlNets::field_face`].
pub fn field_face(body: &crate::Body, face: usize, field: &FaceField, keep_directions: bool) -> Result<crate::Body, NetEditRefused> {
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.field_face(body, face, field, keep_directions),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (body, field, keep_directions);
            Err(NetEditRefused::Net { face, why: NetRefused::NoRecord })
        }
    }
}

/// The offset field of face `face` of `body` with the control points `moves` names moved (Edit
/// Face), as [`solidcraft_kernel_api::ControlNets::face_field`] makes it.
///
/// # Errors
/// As [`solidcraft_kernel_api::ControlNets::face_field`].
pub fn face_field(body: &crate::Body, face: usize, moves: &[PointMove], locks: FieldLocks) -> Result<FaceField, NetEditRefused> {
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.face_field(body, face, moves, locks),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (body, moves, locks);
            Err(NetEditRefused::Net { face, why: NetRefused::NoRecord })
        }
    }
}

/// `field` with each of `moves` added (the moves of an Edit Face that follow an expression), as
/// [`solidcraft_kernel_api::ControlNets::field_plus`] adds them.
///
/// # Errors
/// As [`solidcraft_kernel_api::ControlNets::field_plus`].
pub fn field_plus(field: &FaceField, moves: &[WeightedMove]) -> Result<FaceField, NetEditRefused> {
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.field_plus(field, moves),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (field, moves);
            Err(NetEditRefused::Unsupported)
        }
    }
}

/// The points a move of `picks` with `falloff` takes on a net, each with its weight, as
/// [`solidcraft_kernel_api::ControlNets::soft_points`] finds them.
///
/// # Errors
/// As [`solidcraft_kernel_api::ControlNets::soft_points`].
pub fn soft_points(
    count: [usize; 2],
    ties: &[Vec<[usize; 2]>],
    picks: &[[usize; 2]],
    falloff: Falloff,
    locks: FieldLocks,
) -> Result<Vec<([usize; 2], f64)>, NetEditRefused> {
    match which(OpKind::ControlNets) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.soft_points(count, ties, picks, falloff, locks),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (count, ties, picks, falloff, locks);
            Err(NetEditRefused::Unsupported)
        }
    }
}
