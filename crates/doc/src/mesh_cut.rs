//! Cut Mesh: a mesh body cut by a plane into one or two mesh bodies beside it, which stays as it
//! is. The triangles are cut by the kernel (`kernel::cut_mesh`); here are the plane, the names and
//! what the design says about the cut.

use std::collections::BTreeMap;
use std::sync::Arc;

use cad_geom::plane_geom::PlaneGeom as _;
use cad_values::{Plane, Vec3};
use solidcraft_kernel::{self as kernel, MeshCutOpen, MeshCutRim};

use crate::expr::Value;
use crate::{BodyName, DocError, Document, Feature, MeshCutKeep, ModelBody, ModelState, PlaneRef, Result};

/// The kept sides by the slot of the body's name (`Feature::body_names`), which a side keeps when
/// the other one comes or goes, and the side's own name for a body nobody has named.
pub(crate) const SIDES: [(usize, &str); 2] = [(POSITIVE, "Positive Side"), (NEGATIVE, "Negative Side")];
const POSITIVE: usize = 0;
const NEGATIVE: usize = 1;

/// What a Cut Mesh found, for its result and its preview, in the frame of its component.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshCutReport {
    /// The mesh body cut.
    pub source: String,
    /// How many triangles it has.
    pub source_triangles: usize,
    /// The body of the side the plane's normal points to, when kept.
    pub positive: Option<String>,
    /// The body of the other side, when kept.
    pub negative: Option<String>,
    /// The way the plane faces, from the negative side to the positive one.
    pub normal: Vec3,
    /// The contours of the cut.
    pub rims: Vec<MeshCutRim>,
    /// The triangles that fill the loops, each side's having the same ones.
    pub caps: Vec<[Vec3; 3]>,
}

impl MeshCutReport {
    /// The middle of the cut's largest contour, where its direction is shown: a plate's outline, not
    /// a bore in it, whose circle can have more points.
    pub fn middle(&self) -> Option<Vec3> {
        let bounds = self.rims.iter().map(|rim| {
            let mut bounds = cad_geom::Aabb3::EMPTY;
            rim.points.iter().for_each(|p| bounds.add(*p));
            bounds
        });
        bounds.filter(|b| !b.is_empty()).max_by(|a, b| a.diagonal().total_cmp(&b.diagonal())).map(|b| b.center())
    }
}

/// The warning for contours left open where a cap was asked for: how many, and why.
fn open_warning(rims: &[MeshCutRim]) -> Option<String> {
    const WHY: [(MeshCutOpen, &str, &str); 5] = [
        (MeshCutOpen::Chain, "contour ends at an opening of the mesh", "contours end at openings of the mesh"),
        (MeshCutOpen::Branch, "contour ends where the cut branches", "contours end where the cut branches"),
        (MeshCutOpen::Winding, "loop runs along triangles that face opposite ways", "loops run along triangles that face opposite ways"),
        (MeshCutOpen::Hole, "loop is a hole whose outline is not closed", "loops are holes whose outline is not closed"),
        (MeshCutOpen::Unclear, "loop touches or crosses itself or another one", "loops touch or cross themselves or another one"),
    ];
    let reasons: Vec<String> = WHY
        .into_iter()
        .filter_map(|(open, one, more)| match rims.iter().filter(|rim| rim.open == Some(open)).count() {
            0 => None,
            1 => Some(format!("1 {one}")),
            count => Some(format!("{count} {more}")),
        })
        .collect();
    (!reasons.is_empty()).then(|| format!("the cut is not capped everywhere: {}", reasons.join("; ")))
}

/// The cutting plane in the frame of the feature's component.
fn cutting_plane(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    plane: &PlaneRef,
    st: &ModelState,
    warning: &mut Option<String>,
) -> Result<Plane> {
    if let Some(anchor) = crate::face_anchor::plane_face_anchor(plane) {
        let framed = crate::state_in_face_anchor_frame(doc, st, anchor, f.component)?;
        let (plane, note) = doc.resolve_attached_plane_noted(vals, plane, f.component, st, &framed)?;
        if let Some(note) = note {
            crate::eval::append_warning(warning, note);
        }
        return Ok(plane);
    }
    let reference = crate::eval::construction_planes_in_frame(doc, st, f.component, plane)?;
    if crate::eval::plane_reads_geometry(plane) {
        let framed = crate::eval::construction_state(doc, st, f.component)?;
        return doc.resolve_plane_in(vals, &reference, 0, f.component, Some(&framed));
    }
    doc.resolve_plane_in(vals, &reference, 0, f.component, Some(st))
}

/// Cuts the mesh body `body` and adds the kept sides to `st`.
pub(crate) fn evaluate(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &mut ModelState,
    warning: &mut Option<String>,
    (body, plane): (&BodyName, &PlaneRef),
    (flip, keep, cap): (bool, MeshCutKeep, bool),
) -> Result<()> {
    let source = st.body(body).cloned().ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    if doc.model_body_component(&source) != f.component {
        return Err(DocError::Invalid("activate the mesh body's component before cutting it".into()));
    }
    let triangles = source.body.triangle_mesh().ok_or_else(|| DocError::Invalid("select a mesh body".into()))?.1.len();
    let plane = cutting_plane(doc, vals, f, plane, st, warning)?;
    let normal = if flip { -plane.normal() } else { plane.normal() };
    // The mesh stands where its offset puts it in the component: the plane goes into its own frame.
    let offset = doc.model_body_offset(&source).copied().filter(|m| !crate::is_identity(m));
    let (origin, normal_there) = match &offset {
        Some(offset) => {
            let inverse = crate::mat_inverse(offset).ok_or_else(|| DocError::Invalid(format!("the placement of `{body}` is singular")))?;
            (crate::apply_point(&inverse, plane.origin), crate::apply_vector(&inverse, normal))
        }
        None => (plane.origin, normal),
    };
    let cut = kernel::cut_mesh(&source.body, origin, normal_there, keep.into(), cap)?;
    // A result with a stored placement of its own goes back through it to where the source stands.
    let mut made = [None, None];
    let mut caps = Vec::new();
    for ((slot, side), piece) in SIDES.into_iter().zip([cut.positive, cut.negative]) {
        let Some(mut piece) = piece else { continue };
        if caps.is_empty() && cut.cap_triangles > 0 {
            caps = last_triangles(&piece, cut.cap_triangles, offset.as_ref());
        }
        let name = crate::eval::copy_body_name(st, f, slot, &format!("{body} {side}"));
        let placed = offset.filter(|_| !doc.body_offsets.contains_key(&name));
        if let Some(offset) = placed {
            piece = kernel::transform_matrix(&piece, offset)?;
        }
        let inputs = crate::lineage::MeshInputs::of_cut(&source, (origin, normal_there), (slot, cap), placed.as_ref(), &piece);
        let mut result = ModelBody::new(name.clone(), piece, f.id);
        result.mesh_inputs = inputs.map(Arc::new);
        st.bodies.push(result);
        if let Some(place) = made.get_mut(slot) {
            *place = Some(name);
        }
    }
    let [positive, negative] = made;
    // The slot of a side left out before one that is kept, so the session keeps each name in its own.
    st.pattern_left_out.remove(&f.id);
    if positive.is_none() {
        st.pattern_left_out.insert(f.id, vec![POSITIVE]);
    }
    if let Some(why) = open_warning(&cut.rims) {
        crate::eval::append_warning(warning, why);
    }
    let mut rims = cut.rims;
    if let Some(offset) = &offset {
        for point in rims.iter_mut().flat_map(|rim| &mut rim.points) {
            *point = crate::apply_point(offset, *point);
        }
    }
    st.mesh_cuts
        .insert(f.id, Arc::new(MeshCutReport { source: body.to_string(), source_triangles: triangles, positive, negative, normal, rims, caps }));
    Ok(())
}

/// The last `count` triangles of `piece`, placed by `offset`.
fn last_triangles(piece: &kernel::Body, count: usize, offset: Option<&crate::Mat>) -> Vec<[Vec3; 3]> {
    let Some((positions, triangles)) = piece.triangle_mesh() else { return Vec::new() };
    let at = |i: u32| {
        let p = positions.get(i as usize).copied().unwrap_or(Vec3::ZERO);
        offset.map_or(p, |m| crate::apply_point(m, p))
    };
    triangles.iter().skip(triangles.len().saturating_sub(count)).map(|t| t.map(at)).collect()
}

impl From<MeshCutKeep> for kernel::MeshCutKeep {
    fn from(keep: MeshCutKeep) -> Self {
        match keep {
            MeshCutKeep::Positive => Self::Positive,
            MeshCutKeep::Negative => Self::Negative,
            MeshCutKeep::Both => Self::Both,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The arrow of the plate's cut stands in the middle of its outline of 4 points, not in the
    /// bore, whose circle has 64.
    #[test]
    fn a_cuts_direction_is_shown_in_the_middle_of_its_outline_not_of_a_bore() {
        let rim = |points: Vec<Vec3>| MeshCutRim { points, closed: true, open: None };
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 24.0], [0.0, 24.0]].map(|[x, y]| Vec3::new(x, y, 5.0));
        let bore = (0..64).map(|i| {
            let (sin, cos) = cad_geom::det::sin_cos(f64::from(i) * std::f64::consts::TAU / 64.0);
            Vec3::new(12.0 + 3.0 * cos, 12.0 + 3.0 * sin, 5.0)
        });
        let report = MeshCutReport {
            source: "Plate".into(),
            source_triangles: 0,
            positive: None,
            negative: None,
            normal: Vec3::new(0.0, 0.0, 1.0),
            rims: vec![rim(outline.to_vec()), rim(bore.collect())],
            caps: Vec::new(),
        };
        assert_eq!(report.middle(), Some(Vec3::new(20.0, 12.0, 5.0)));
    }
}
