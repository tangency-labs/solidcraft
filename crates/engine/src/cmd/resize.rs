//! Resize: the feature behind a face, and the size of it that a face edit changes.
//!
//! Press Pull grows a fillet or a chamfer from one of its faces; Resize sets a fillet's radius, a
//! chamfer's distance, a hole's diameter or a pattern's count from one of their faces. Both find
//! the feature through the face's persistent name here.

use cad_values::Vec3;
use solidcraft_doc::persistent_name::FaceName;
use solidcraft_doc::FeatureKind;

use crate::{Result, Session};

/// The feature that made a face, and the pattern that copied it there.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FaceFeature {
    /// The feature whose `F<n>:` starts the face's name.
    pub feature: u64,
    /// The face's persistent name.
    pub name: String,
    /// The pattern whose copy the face is; `None` for the feature's own face and for a mirror's copy.
    pub copied_by: Option<u64>,
}

/// The feature behind the face at `point` (on `body`, when given): `None` where the face's name
/// names no feature, as on an imported body.
pub(crate) fn face_feature(s: &Session, point: Vec3, body: Option<&str>) -> Result<Option<FaceFeature>> {
    let name = {
        let st = s.model.state();
        match body {
            Some(body) => st.body(body).and_then(|b| solidcraft_doc::naming::face_name_at_body(b, point)),
            None => solidcraft_doc::naming::face_names_at(&st, &[point]).into_iter().next().filter(|n| !n.is_empty()),
        }
    };
    let Some(name) = name else { return Ok(None) };
    let Ok(parsed) = FaceName::parse(&name) else { return Ok(None) };
    let Some(feature) = parsed.made_by().map(|f| f.0) else { return Ok(None) };
    let copied_by = parsed
        .is_copy()
        .then(|| parsed.feature().map(|f| f.0))
        .flatten()
        .filter(|id| matches!(s.doc.feature(*id).map(|f| &f.kind), Some(FeatureKind::Pattern { .. })));
    Ok(Some(FaceFeature { feature, name, copied_by }))
}
