//! Attached fabrication gussets, composed from existing planar extrusion operations.
use std::collections::BTreeMap;

use crate::expr::{Kind, Value};
use crate::{DocError, Document, Expr, Feature, FeatureKind, ModelState, PlaneRef, Result};
use cad_values::Plane;
use serde::{Deserialize, Serialize};
use solidcraft_feature_frames::frame_data::{self as geometry, SupportData};
use solidcraft_feature_frames::frames_api::GussetFailure;
use solidcraft_kernel::KernelError;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub feature: crate::FeatureId,
    pub line: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Support {
    pub plane: PlaneRef,
    pub member: Option<Member>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    #[default]
    Center,
    Positive,
    Negative,
}

fn invalid(s: impl Into<String>) -> DocError {
    DocError::Invalid(s.into())
}

/// Identify the frame member by its producer and sketch line, even when the body is renamed.
pub fn member(doc: &Document, st: &ModelState, plane: &PlaneRef) -> Result<Option<Member>> {
    let PlaneRef::Face { anchor: Some(anchor), .. } = plane else { return Err(invalid("gusset supports require direct persistent planar faces")) };
    let source = doc.feature(anchor.target.origin_feature).ok_or_else(|| invalid("gusset support producer no longer exists"))?;
    if !matches!(source.kind, FeatureKind::FrameMember { .. }) {
        return Ok(None);
    }
    let line = st
        .body(&anchor.target.body)
        .filter(|body| body.feature == source.id)
        .and_then(|body| body.frame_member_line.as_deref())
        .ok_or_else(|| invalid("gusset support is no longer the selected member"))?;
    Ok(Some(Member { feature: source.id.into(), line: line.to_owned() }))
}

/// Input budgets for the existing exact support-face reader.
const MAX_LOOPS: usize = 4096;
const MAX_PIECES: usize = 65536;

/// Resolve the certified support and reconstruct its finite material from trimmed face loops.
fn face(doc: &Document, st: &ModelState, component: u64, support: &Support) -> Result<SupportData> {
    let PlaneRef::Face { anchor: Some(anchor), .. } = &support.plane else { return Err(invalid("gusset support must be an attached face")) };
    if member(doc, st, &support.plane)? != support.member {
        return Err(invalid("gusset support's member identity changed"));
    }
    let plane = doc.resolve_face_anchor(anchor, component, st)?;
    let body = st.body(&anchor.target.body).ok_or_else(|| invalid("gusset support body disappeared"))?;
    if body.body.face_count() > 4096 {
        return Err(invalid("gusset support exceeds the 4096-face limit"));
    }
    let (indices, _) = doc.anchored_face_indices(st, body, &anchor.target)?;
    let to_author = anchor.source_to_author(doc, component, body)?;
    let to_source = crate::mat_inverse(&to_author).ok_or_else(|| invalid("gusset support placement is not invertible"))?;
    let tolerance = body.body.planar_edges_tolerance().clamp(1e-9, 1e-3);
    let topology = body.body.topology();
    let mut source: Option<Plane> = None;
    let mut faces = Vec::new();
    for index in indices {
        let face_plane = body.body.planar_face(index).ok_or_else(|| invalid("gusset support face must be planar"))?;
        let face_plane = solidcraft_feature_frames::frames_route::gusset_support_plane(source.as_ref(), &face_plane, body.body.size(), tolerance)
            .map_err(geometry_error)?;
        source = Some(face_plane);
        let face_loops = topology.face_loops(index).ok_or_else(|| invalid("gusset support face disappeared"))?;
        if face_loops.len() > MAX_LOOPS {
            return Err(invalid("gusset support face has too many loops"));
        }
        let mut loops = Vec::new();
        // One budget for the big spline nets of all the face's loops.
        let mut nets = solidcraft_kernel::projection::NET_WORK;
        for l in &face_loops {
            // A vertex loop (a pole) bounds no area.
            let solidcraft_kernel::api::topology::TopoLoop::Edges(edges) = l else { continue };
            let ids: Vec<usize> = edges.iter().map(|&(edge, _)| edge as usize).collect();
            let mut segs = Vec::new();
            for pieces in body.body.planar_edges_within(&face_plane, &ids, &mut nets) {
                let pieces = pieces.ok_or_else(|| invalid("gusset support face has an edge that can't be read exactly"))?;
                for piece in pieces {
                    let crate::kernel::PlanarPiece::Seg(seg) = piece else {
                        return Err(invalid("not supported yet: a gusset on a face bounded by a free-form spline edge"));
                    };
                    segs.push(seg);
                }
                if segs.len() > MAX_PIECES {
                    return Err(invalid("gusset support face has too many edge pieces"));
                }
            }
            loops.push(segs);
        }
        faces.push(loops);
    }
    let source = source.ok_or_else(|| invalid("gusset support has no material"))?;
    solidcraft_feature_frames::frames_route::gusset_support(&geometry::SupportFrames { plane, source, to_source, to_author, tolerance }, &faces)
        .map_err(geometry_error)
}

/// Bound geometry inputs; signed offsets share the size limit but need no positive minimum.
/// `refusal` says so for the feature.
pub(crate) fn length(v: f64, positive: bool, refusal: &str) -> Result<f64> {
    if !v.is_finite() || v.abs() > 1e6 || (positive && v < 0.01) {
        return Err(invalid(refusal));
    }
    Ok(v)
}

fn side(placement: Placement) -> geometry::Placement {
    match placement {
        Placement::Center => geometry::Placement::Center,
        Placement::Positive => geometry::Placement::Positive,
        Placement::Negative => geometry::Placement::Negative,
    }
}

/// The sizes `wanted` with each leg and the thickness made no larger than fits on `supports`,
/// for a gusset added to `component` in the design as it is in `st` (#36486). `None` when smaller
/// ones don't help.
///
/// # Errors
/// Supports no gusset stands on.
pub fn largest_sizes(
    doc: &Document,
    st: &ModelState,
    component: u64,
    supports: [&Support; 2],
    wanted: geometry::Dimensions,
    placement: Placement,
) -> Result<Option<geometry::Dimensions>> {
    let [a, b] = supports;
    let (a, b) = (face(doc, st, component, a)?, face(doc, st, component, b)?);
    solidcraft_feature_frames::frames_route::gusset_largest_sizes([&a, &b], wanted, side(placement)).map_err(geometry_error)
}

/// Validate persistent supports and create the operation's independent plate in the author frame.
pub(crate) fn evaluate(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState) -> Result<()> {
    let FeatureKind::FrameGusset { supports, leg1, leg2, thickness, relief, clip, offset, placement } = &f.kind else {
        return Err(invalid("not a gusset"));
    };
    let [a, b] = supports.as_slice() else { return Err(invalid("a gusset requires exactly two supports")) };
    if a.plane == b.plane {
        return Err(invalid("select two different support faces"));
    }
    let (a, b) = (face(doc, st, f.component, a)?, face(doc, st, f.component, b)?);
    let refusal = "gusset sizes must be 0.01…1e6 mm; offsets must be finite and within 1e6 mm";
    let value = |e: &Expr, positive| length(crate::eval::val(vals, e, Kind::Length)?, positive, refusal);
    let dimensions = geometry::Dimensions {
        leg1: value(leg1, true)?,
        leg2: value(leg2, true)?,
        thickness: value(thickness, true)?,
        relief: value(relief, false)?,
        clip: value(clip, false)?,
        offset: value(offset, false)?,
    };
    let prepared = solidcraft_feature_frames::frames_route::gusset_prepare([&a, &b], dimensions, side(*placement)).map_err(geometry_error)?;
    let mut bodies = solidcraft_kernel::extrude(&prepared.plane, &[prepared.profile], prepared.start, prepared.end)?;
    let body = bodies.pop().filter(|_| bodies.is_empty()).ok_or_else(|| invalid("gusset must be one solid"))?;
    let name = gusset_name(st, f);
    st.bodies.push(crate::ModelBody::traced_new(name, crate::lineage::numbered_tool(body), f.id));
    Ok(())
}

/// The kernel's refusal in its words, or its error as the application's.
fn geometry_error(error: GussetFailure<KernelError>) -> DocError {
    match error {
        GussetFailure::Refused(reason) => invalid(reason),
        GussetFailure::Kernel(e) => e.into(),
    }
}

/// A free body name for the plate: its stored name, else `Gusset`, then `Gusset (2)`, `Gusset (3)`…
fn gusset_name(st: &mut ModelState, f: &Feature) -> String {
    if f.body_names.first().is_some_and(|n| !n.is_empty()) {
        return crate::eval::new_name(st, f, 0);
    }
    free_name(st, |i| if i == 1 { "Gusset".into() } else { format!("Gusset ({i})") })
}

/// The first of `name(1)`, `name(2)`… no body has and the design doesn't keep for a suppressed
/// feature or a rename (#4302, #4957).
pub(crate) fn free_name(st: &ModelState, name: impl Fn(usize) -> String) -> String {
    let tries = st.bodies.len() + st.reserved_body_names.len() + 2;
    (1..=tries).map(&name).find(|n| st.body(n).is_none() && !st.reserved_body_names.contains(n)).unwrap_or_else(|| name(1))
}
