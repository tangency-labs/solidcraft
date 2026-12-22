//! Stable configuration style targets. Display indices and placement names are never saved.
use super::Column;
use crate::{BodyId, DocError, Document, FeatureKind, ModelBody, ModelState, Result};
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_geom::prelude::*;

pub(crate) fn shell_plane_family(planes: impl IntoIterator<Item = Option<cad_values::Plane>>) -> bool {
    let mut planes = planes.into_iter();
    let Some(Some(first)) = planes.next() else { return false };
    first.origin.is_finite() && first.x.is_finite() && first.y.is_finite() && planes.all(|plane| plane == Some(first))
}

/// The longest face or edge name a saved model reference keeps, in bytes.
pub const MAX_REFERENCE_NAME_BYTES: usize = 512;

/// Whether `value` is a literal 0 of `kind` (`0`, `0 mm`, `0 deg`). No parameter values are at
/// hand here, so an expression that works out to 0 does not count.
fn literal_zero(value: &str, kind: crate::expr::Kind) -> bool {
    crate::expr::is_literal(value)
        && crate::expr::eval_with(value, &|name| Err(DocError::Unknown(name.into())))
            .ok()
            .and_then(|value| value.to_kind(kind).ok())
            .is_some_and(|value| value.abs() < 1e-12)
}

/// A taper of 0 builds a straight extrude, whose caps and sides are certified as with no taper
/// (the Extrude dialog saves a taper of 0, #15413). Both sides' tapers count: a second side's
/// draft leans its walls as the first side's does.
pub(crate) fn untapered(extent: &crate::Extent) -> bool {
    [&extent.taper, &extent.taper2].into_iter().all(|taper| taper.as_deref().is_none_or(|value| literal_zero(value, crate::expr::Kind::Angle)))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigFaceTarget {
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_id: Option<BodyId>,
    pub origin_feature: u64,
    pub name: String,
    /// Definition-frame point for diagnostics and rendering, never a resolver fallback.
    /// Anchored planes keep their own pick in PlaneRef::Face.at.
    pub point: Vec3,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate: Option<super::FaceCertificate>,
}
impl ConfigFaceTarget {
    pub(crate) fn matches_body(&self, body: &ModelBody) -> bool {
        self.body_id.map_or_else(|| body.definition_name() == self.body, |id| body.id == id)
    }

    pub(crate) fn body_in<'a>(&self, state: &'a ModelState) -> Option<&'a ModelBody> {
        match self.body_id {
            Some(id) => state.body_by_id(id),
            None => state.body(&self.body),
        }
    }

    pub fn key(&self) -> String {
        // Length-prefix encoding keeps punctuation in body/name unambiguous.
        format!("{}:{}{}", self.body.len(), self.body, self.name)
    }
    pub fn matches(&self, face: &crate::appearance::FaceLook) -> bool {
        face.body == self.body && face.name.as_ref().is_some_and(|name| crate::naming::strip_piece(name) == self.name)
    }
    pub fn validate(&self) -> Result<()> {
        if let Some(certificate) = &self.certificate {
            certificate.validate()?;
        }
        if self.body.is_empty()
            || self.body.chars().count() > 128
            || self.name.is_empty()
            || self.name.len() > MAX_REFERENCE_NAME_BYTES
            || self.origin_feature == 0
            || self.body_id.is_some_and(|id| id.feature == 0)
            || [self.point.x, self.point.y, self.point.z].iter().any(|v| !v.is_finite() || v.abs() > 1e9)
        {
            return Err(DocError::Invalid("invalid configuration face target".into()));
        }
        Ok(())
    }
}

pub fn validate_face_target_json(target: &Value) -> Result<()> {
    let fields = target.as_object().ok_or_else(|| DocError::Invalid("face target must be an object".into()))?;
    if !(4..=6).contains(&fields.len())
        || fields.keys().any(|key| !["body", "body_id", "origin_feature", "name", "point", "certificate"].contains(&key.as_str()))
        || fields.get("body").and_then(Value::as_str).is_none_or(|body| body.is_empty() || body.chars().count() > 128)
        || fields.get("name").and_then(Value::as_str).is_none_or(|name| name.is_empty() || name.len() > MAX_REFERENCE_NAME_BYTES)
        || fields.get("origin_feature").and_then(Value::as_u64).is_none_or(|id| id == 0)
        || fields.get("point").and_then(Value::as_array).is_none_or(|point| {
            point.len() != 3 || point.iter().any(|value| value.as_f64().is_none_or(|value| !value.is_finite() || value.abs() > 1e9))
        })
    {
        return Err(DocError::Invalid("invalid or oversized configuration face target".into()));
    }
    if let Some(value) = fields.get("body_id")
        && Option::<BodyId>::deserialize(value).map_or(true, |id| id.is_some_and(|id| id.feature == 0))
    {
        return Err(DocError::Invalid("invalid configuration face body ID".into()));
    }
    if let Some(certificate) = fields.get("certificate") {
        super::validate_certificate_json(certificate)?;
    }
    Ok(())
}

/// Budget malformed style nodes before decoding their typed representation.
pub fn validate_styles_json(value: &Value) -> Result<()> {
    if let Some(columns) = value.get("configs").and_then(|v| v.get("columns")) {
        // The list rules (at most `MAX_COLUMNS`) are the design validator's: one function.
        crate::format::validate_columns_list(&columns.to_string())?;
    }
    if let Some(faces) = value.get("appearances").and_then(|value| value.get("faces")).and_then(Value::as_array) {
        for face in faces {
            validate_face_appearance_value(face)?;
        }
    }
    Ok(())
}

pub(crate) fn validate_column_value(column: &Value) -> Result<()> {
    if let Some(target) = column.get("face_appearance") {
        validate_face_target_json(target)?;
    }
    if let Some(id) = column.get("component_appearance")
        && id.as_u64().is_none_or(|id| id == 0)
    {
        return Err(DocError::Invalid("configuration component ID must be nonzero".into()));
    }
    Ok(())
}

pub(crate) fn validate_face_appearance_value(face: &Value) -> Result<()> {
    let Some(certificate) = face.get("certificate") else { return Ok(()) };
    super::validate_certificate_json(certificate)?;
    if certificate.is_null() {
        return Ok(());
    }
    let problem =
        if face.get("strict_name").and_then(Value::as_bool) != Some(true) {
            "only a configuration's face appearance may keep a face certificate".to_string()
        } else if face.get("body").and_then(Value::as_str).is_none_or(|body| body.is_empty() || body.chars().count() > 128) {
            "its body name is missing, empty or longer than 128 characters".to_string()
        } else if face.get("name").and_then(Value::as_str).is_none_or(|name| name.is_empty() || name.len() > MAX_REFERENCE_NAME_BYTES) {
            format!("its face name is missing, empty or longer than {MAX_REFERENCE_NAME_BYTES} bytes")
        } else if face.get("point").and_then(Value::as_array).is_none_or(|point| {
            point.len() != 3 || point.iter().any(|value| value.as_f64().is_none_or(|value| !value.is_finite() || value.abs() > 1e9))
        }) {
            "its point is not three numbers within 1e9 mm of the origin".to_string()
        } else {
            return Ok(());
        };
    Err(DocError::Invalid(format!("invalid certified face appearance ({}): {problem}", describe_face_appearance(face))))
}

/// A stored face appearance as a person can find it again: its body, face name, point and appearance name.
/// Each value is cut short, so a damaged record cannot make the message huge.
fn describe_face_appearance(face: &Value) -> String {
    fn short(text: &str, limit: usize) -> String {
        let mut cut: String = text.chars().take(limit).collect();
        if text.chars().nth(limit).is_some() {
            cut.push_str("...");
        }
        cut
    }
    let quoted = |value: Option<&Value>| value.and_then(Value::as_str).map(|text| format!("{:?}", short(text, 64)));
    let body = quoted(face.get("body")).map_or_else(|| "no body".to_string(), |body| format!("body {body}"));
    let name = quoted(face.get("name")).map_or_else(|| "no face name".to_string(), |name| format!("face {name}"));
    let point = face.get("point").map_or_else(|| "no point".to_string(), |point| format!("point {}", short(&point.to_string(), 80)));
    let look = quoted(face.get("look").and_then(|look| look.get("name")))
        .map_or_else(|| "no appearance name".to_string(), |look| format!("appearance {look}"));
    format!("{body}, {name}, {point}, {look}")
}

impl Document {
    pub(crate) fn flat_certificate_producer_matches(&self, producer: u64, certificate: &super::FaceCertificate) -> bool {
        use super::FaceCertificate;
        let Some(feature) = self.feature(producer) else { return false };
        match (certificate, &feature.kind) {
            (FaceCertificate::Box { .. }, FeatureKind::Box { operation: crate::Operation::NewBody | crate::Operation::Join, .. }) => true,
            (FaceCertificate::CylinderCap { .. }, FeatureKind::Cylinder { operation: crate::Operation::NewBody | crate::Operation::Join, .. }) => true,
            (FaceCertificate::ExtrudeCap { sketch, .. }, FeatureKind::Extrude { sketch: current, extent, operation: crate::Operation::NewBody | crate::Operation::Join, .. }) => sketch == current && untapered(extent),
            (FaceCertificate::ExtrudeSide { sketch, curve }, FeatureKind::Extrude { sketch: current, extent, operation: crate::Operation::NewBody | crate::Operation::Join, .. }) => {
                sketch == current && untapered(extent)
                    && self.feature(*sketch).is_some_and(|feature| matches!(&feature.kind, FeatureKind::Sketch { sketch, .. } if sketch.curves.iter().any(|candidate| candidate.id == *curve && !candidate.construction && matches!(candidate.kind, solidcraft_sketch::CurveKind::Line { .. } | solidcraft_sketch::CurveKind::Circle { .. } | solidcraft_sketch::CurveKind::Arc { .. }))))
            }
            (FaceCertificate::Imported { .. }, FeatureKind::Import { .. }) => true,
            _ => false,
        }
    }
    /// Certify named generator lineage; generic index-derived naming is unsupported.
    pub fn certify_config_face(&self, target: &ConfigFaceTarget) -> Result<()> {
        target.validate()?;
        let role = crate::persistent_name::split_feature(&target.name)
            .filter(|(id, _)| *id == target.origin_feature)
            .map(|(_, role)| role)
            .ok_or_else(|| DocError::Invalid("face lineage does not match its feature".into()))?;
        // An exact history name may name a piece by the faces around it (`F2:top#[F2:side:l4,…]`),
        // never by a number (an older design's piece, or a tie the faces around it left).
        let numbered = crate::persistent_name::is_numbered_piece(&target.name);
        let lineage_piece = matches!(target.certificate, Some(super::FaceCertificate::Lineage)) && !numbered;
        if crate::naming::strip_piece(&target.name) != target.name && !lineage_piece {
            return Err(DocError::Invalid("configure a face lineage, not a numbered split piece".into()));
        }
        let feature = self.feature(target.origin_feature).ok_or_else(|| DocError::Unknown("face origin feature is gone".into()))?;
        if let Some(certificate) = &target.certificate {
            let valid = match (certificate, &feature.kind) {
                (super::FaceCertificate::Box { axis, high }, FeatureKind::Box { operation: crate::Operation::NewBody | crate::Operation::Join, .. }) => {
                    ["x", "y", "z"].get(*axis as usize).is_some_and(|axis| role == format!("{}{axis}", if *high { "+" } else { "-" }))
                }
                (super::FaceCertificate::CylinderCap { high }, FeatureKind::Cylinder { operation: crate::Operation::NewBody | crate::Operation::Join, .. }) => {
                    role == super::cylinder_cap_role(*high)
                }
                (super::FaceCertificate::ExtrudeCap { sketch, high, outer, holes }, FeatureKind::Extrude { sketch: producer_sketch, extent, operation: crate::Operation::NewBody | crate::Operation::Join, .. }) => {
                    sketch == producer_sketch && untapered(extent)
                        && role == format!("cap:{}:{}", if *high { "high" } else { "low" }, super::cap_key(outer, holes))
                }
                (super::FaceCertificate::ExtrudeSide { sketch, curve }, FeatureKind::Extrude { sketch: producer_sketch, extent, operation: crate::Operation::NewBody | crate::Operation::Join, .. }) => {
                    sketch == producer_sketch && untapered(extent) && role == format!("side:{curve}")
                        && self.feature(*sketch).is_some_and(|feature| matches!(&feature.kind, FeatureKind::Sketch { sketch, .. } if sketch.curves.iter().any(|candidate| candidate.id == *curve && !candidate.construction && matches!(candidate.kind, solidcraft_sketch::CurveKind::Line { .. } | solidcraft_sketch::CurveKind::Circle { .. } | solidcraft_sketch::CurveKind::Arc { .. }))))
                }
                // A linked design's face is named after its name there (`link:…`, see lineage::link_role).
                (super::FaceCertificate::Imported { .. }, FeatureKind::Import { .. }) => {
                    role.strip_prefix("face:").is_some_and(|index| index.parse::<usize>().is_ok()) || role.starts_with("link:")
                }
                (super::FaceCertificate::Lineage, _) => !role.is_empty(),
                (super::FaceCertificate::ShellPlanar { source_producer, source, inner }, FeatureKind::Shell { .. }) => {
                    *source_producer != target.origin_feature
                        && self.flat_certificate_producer_matches(*source_producer, source)
                        && super::shell_certificate_role(source, *inner).is_ok_and(|expected| role == expected)
                }
                _ => false,
            };
            return if valid { Ok(()) } else { Err(DocError::Invalid("face certificate no longer matches its producer".into())) };
        }
        let valid = match &feature.kind {
            FeatureKind::Box { .. } => ["+x", "-x", "+y", "-y", "+z", "-z"].contains(&role),
            FeatureKind::Cylinder { .. } => ["top", "bottom", "side"].contains(&role),
            FeatureKind::Sphere { .. } => role == "side",
            // Curved side lineage currently uses centroid/nearest-curve heuristics;
            // certify caps only until the naming layer supplies proven curve provenance.
            FeatureKind::Extrude { extent, .. } => {
                extent.from.is_none()
                    && extent.start_offset.as_deref().is_none_or(|value| literal_zero(value, crate::expr::Kind::Length))
                    && extent.distance2.is_none()
                    && ["start", "top", "bottom"].contains(&role)
            }
            FeatureKind::Revolve { angle2, symmetric, .. } => angle2.is_none() && !symmetric && ["start", "end"].contains(&role),
            _ => false,
        };
        if !valid {
            return Err(DocError::Invalid("this face has no supported stable semantic lineage".into()));
        }
        Ok(())
    }
    /// The cap a straight extrude certified, as a history-name target, once an edit has drafted
    /// that extrude (a thin wall's cap and any other producer are not read this way): the cap
    /// closing the same end, by the end's name without its loop. `None` for any other target and
    /// while the extrude is straight, which the certificate answers itself.
    fn drafted_cap_target(&self, target: &ConfigFaceTarget) -> Option<ConfigFaceTarget> {
        let Some(super::FaceCertificate::ExtrudeCap { sketch, .. }) = &target.certificate else { return None };
        let feature = self.feature(target.origin_feature)?;
        let FeatureKind::Extrude {
            sketch: producer_sketch, extent, operation: crate::Operation::NewBody | crate::Operation::Join, thin: None, ..
        } = &feature.kind
        else {
            return None;
        };
        if sketch != producer_sketch || untapered(extent) {
            return None;
        }
        let name = crate::history_names::cap_end_name(&target.name).into_owned();
        Some(ConfigFaceTarget { name, certificate: Some(super::FaceCertificate::Lineage), ..target.clone() })
    }
    /// A face target for messages: its role on its feature where the certificate tells it, else
    /// its name, and its body (`the top cap of E1 on `Body1``).
    pub(crate) fn describe_face_target(&self, target: &ConfigFaceTarget) -> String {
        let feature = self.feature(target.origin_feature).map_or_else(|| format!("F{}", target.origin_feature), |f| f.name.clone());
        let end = |high: bool| if high { "top" } else { "bottom" };
        let role = match &target.certificate {
            Some(super::FaceCertificate::ExtrudeCap { high, .. }) | Some(super::FaceCertificate::CylinderCap { high }) => {
                format!("the {} cap", end(*high))
            }
            Some(super::FaceCertificate::Box { axis, high }) => {
                format!("the {}{} side", if *high { "+" } else { "-" }, ["x", "y", "z"].get(usize::from(*axis)).copied().unwrap_or("?"))
            }
            Some(super::FaceCertificate::ExtrudeSide { curve, .. }) => format!("the side along `{curve}`"),
            Some(super::FaceCertificate::Imported { .. }) => "the imported face".to_string(),
            _ => format!("face `{}`", target.name),
        };
        format!("{role} of {feature} on `{}`", target.body)
    }

    /// Verify the current named pieces describe one surface, not ambiguous generated roles.
    pub fn configuration_face_indices(&self, body: &crate::ModelBody, target: &ConfigFaceTarget) -> Result<Vec<usize>> {
        // A cap certified while its extrude was straight: an edit that drafts the extrude later
        // leaves no certified cap (only straight extrudes are certified), but the cap keeps the
        // name of the end it closes. The one face that name finds is the cap.
        if let Some(by_end) = self.drafted_cap_target(target) {
            let found = self.configuration_face_indices(body, &by_end)?;
            return match found.as_slice() {
                [_] => Ok(found),
                _ => Err(DocError::Invalid(format!("{} no longer exists", self.describe_face_target(target)))),
            };
        }
        self.certify_config_face(target)?;
        if body.body.is_mesh() || !target.matches_body(body) {
            return Err(DocError::Invalid("configured face definition does not match".into()));
        }
        if let Some(super::FaceCertificate::Lineage) = &target.certificate {
            return self.lineage_face_indices(body, &target.name);
        }
        if let Some(super::FaceCertificate::ShellPlanar { source_producer, source, inner }) = &target.certificate {
            // Suppression deliberately removes the support feature. It is not a
            // timeline move to the original face before an enabled Shell.
            let original_support = !*inner && self.feature(target.origin_feature).is_some_and(|feature| !feature.suppressed);
            let indices: Vec<_> = body
                .body
                .face_sources()
                .into_iter()
                .flatten()
                .enumerate()
                .filter_map(|(index, current)| {
                    let matched = match current {
                        Some(solidcraft_kernel::FaceSource::ShellPlanar {
                            producer: Some(producer),
                            source: current_source,
                            inner: current_inner,
                            ..
                        }) => {
                            *producer == target.origin_feature
                                && inner == current_inner
                                && super::flat_source_matches(source, current_source, *source_producer)
                        }
                        // The outer face is the original support, not an offset of it. A
                        // timeline move can put its sketch before the shell: the exact source
                        // certificate still identifies that support there. Inner faces exist
                        // only after shelling and must retain their shell certificate.
                        Some(current) if original_support => super::flat_source_matches(source, current, *source_producer),
                        _ => false,
                    };
                    matched.then_some(index)
                })
                .collect();
            // A shell can split one original support into several pieces. All pieces
            // must retain the same canonical frame, not merely lie on a common plane.
            if !shell_plane_family(indices.iter().map(|index| body.body.face_plane(*index))) {
                return Err(DocError::Unknown(format!(
                    "{}: shell planar face certificate is missing or ambiguous",
                    self.describe_face_target(target),
                )));
            }
            return Ok(indices);
        }
        if matches!(
            target.certificate,
            Some(super::FaceCertificate::Box { .. } | super::FaceCertificate::CylinderCap { .. } | super::FaceCertificate::ExtrudeCap { .. })
        ) {
            let indices: Vec<_> = body
                .body
                .face_sources()
                .into_iter()
                .flatten()
                .enumerate()
                .filter_map(|(index, source)| {
                    let matched = match (&target.certificate, source) {
                        (
                            Some(super::FaceCertificate::Box { axis, high }),
                            Some(solidcraft_kernel::FaceSource::Box { producer: Some(producer), axis: current_axis, high: current_high, .. }),
                        ) => *producer == target.origin_feature && axis == current_axis && high == current_high,
                        (
                            Some(super::FaceCertificate::CylinderCap { high }),
                            Some(solidcraft_kernel::FaceSource::CylinderCap { producer, high: current_high, .. }),
                        ) => *producer == target.origin_feature && high == current_high,
                        (
                            Some(super::FaceCertificate::ExtrudeCap { sketch, high, outer, holes }),
                            Some(solidcraft_kernel::FaceSource::CertifiedExtrudeCap {
                                producer,
                                sketch: current_sketch,
                                high: current_high,
                                outer: current_outer,
                                holes: current_holes,
                                ..
                            }),
                        ) => {
                            *producer == target.origin_feature
                                && sketch == current_sketch
                                && high == current_high
                                && outer == current_outer
                                && holes == current_holes
                        }
                        _ => false,
                    };
                    matched.then_some(index)
                })
                .collect();
            if indices.is_empty() {
                return Err(DocError::Invalid(format!("{} no longer exists", self.describe_face_target(target))));
            }
            return self.certified_pieces(body, indices, target.origin_feature);
        }
        if let Some(super::FaceCertificate::ExtrudeSide { sketch, curve }) = &target.certificate {
            let side = |index: usize, exact: bool| matches!(body.body.face_sources().and_then(|sources| sources.get(index)), Some(Some(solidcraft_kernel::FaceSource::CertifiedExtrudeSide { producer, sketch: current_sketch, curve: current_curve, .. })) if *producer == target.origin_feature && current_sketch == sketch && (!exact || current_curve == curve));
            let count = body.body.face_sources().map_or(0, |sources| sources.len());
            let mut indices: Vec<_> = (0..count).filter(|index| side(*index, true)).collect();
            // A side drawn in collinear pieces is one face over all of them (#1788): a certificate
            // made when the pieces were faces of their own finds it by the piece's name, which is
            // a name of the joined face too (one of its synonyms).
            if indices.is_empty() {
                let names = crate::naming::names(body);
                indices = (0..count)
                    .filter(|index| {
                        side(*index, false) && crate::history_names::matches(&names, *index, &target.name) == Some(crate::history_names::Match::Exact)
                    })
                    .collect();
            }
            if indices.is_empty() {
                // No face carries the side's certificate now (an edit before it changed how the
                // side was built, or what made it failed): the side's history name still finds
                // it when it is there (T-5161). A side that is gone fails the feature plainly, as
                // a lost cap does, never with the certificate's own wording.
                return self
                    .lineage_face_indices(body, &target.name)
                    .map(|indices| self.without_copies(body, indices))
                    .map_err(|_| DocError::Invalid(format!("{} no longer exists", self.describe_face_target(target))));
            }
            return Ok(self.without_copies(body, indices));
        }
        if let Some(super::FaceCertificate::Imported { payload_sha256, item, face }) = &target.certificate {
            let indices: Vec<_> = body.body.face_sources().into_iter().flatten().enumerate().filter_map(|(index, source)| {
                matches!(source, Some(solidcraft_kernel::FaceSource::Imported { item: current_item, face: current_face, payload_sha256: Some(digest), producer: Some(producer) }) if current_item == item && current_face == face && digest == payload_sha256 && *producer == target.origin_feature).then_some(index)
            }).collect();
            if indices.is_empty() {
                // A linked design's face is named after its name in that design (`link:…`, see
                // lineage::link_role): Update Links brings in a new file, whose digest no
                // certificate matches, but a face it left as it was keeps that name. Find it by
                // the name, as joints on linked faces do (#3330); a face numbered by its place
                // (`face:<k>`) is not followed, since another face may take that place.
                let linked = crate::persistent_name::split_feature(&target.name)
                    .is_some_and(|(id, role)| id == target.origin_feature && role.starts_with("link:"));
                let names = crate::naming::face_names(body);
                let named: Vec<usize> = if linked {
                    names
                        .iter()
                        .enumerate()
                        .filter(|(index, name)| {
                            crate::naming::strip_piece(name) == target.name
                                && matches!(
                                    body.body.face_sources().and_then(|sources| sources.get(*index)),
                                    Some(Some(solidcraft_kernel::FaceSource::Imported { producer: Some(producer), .. })) if *producer == target.origin_feature
                                )
                        })
                        .map(|(index, _)| index)
                        .collect()
                } else {
                    Vec::new()
                };
                if named.is_empty() {
                    return Err(DocError::Invalid(format!("{} no longer exists", self.describe_face_target(target))));
                }
                return Ok(self.without_copies(body, named));
            }
            return Ok(self.without_copies(body, indices));
        }
        let names = crate::naming::face_names(body);
        let indices: Vec<usize> =
            names.iter().enumerate().filter(|(_, name)| crate::naming::strip_piece(name) == target.name).map(|(index, _)| index).collect();
        if indices.is_empty() {
            return Err(DocError::Unknown(format!("configured face `{}` on `{}` no longer exists", target.name, target.body)));
        }
        if let Some(certificate) = &target.certificate {
            for index in &indices {
                if self.configuration_face_certificate(body, *index)?.as_ref() != Some(certificate) {
                    return Err(DocError::Invalid("face pieces do not share the exact certified source".into()));
                }
            }
            return Ok(indices);
        }
        if crate::persistent_name::is_wall(&target.name) {
            if indices.len() != 1 {
                return Err(DocError::Invalid("split curved face lineage is not yet certified".into()));
            }
            return Ok(indices);
        }
        // Caps and box faces must share an oriented plane. This rejects generic cap-role
        // collisions while permitting the coplanar pieces of a split supported face.
        let mut plane: Option<(Vec3, Vec3)> = None;
        for &index in &indices {
            let Some(pf) = body.body.planar_face(index).or_else(|| body.body.face_plane(index)) else {
                return Err(DocError::Invalid("configured face has no valid surface".into()));
            };
            let Some(normal) = pf.normal().normalized() else {
                return Err(DocError::Invalid("configured face has no valid surface".into()));
            };
            let point = pf.origin;
            if let Some((first_point, base)) = plane {
                let magnitude = [first_point.x, first_point.y, first_point.z, point.x, point.y, point.z]
                    .iter()
                    .fold(body.body.size(), |scale, value| scale.max(value.abs()));
                let tolerance = (magnitude * f64::EPSILON * 128.0).max(1e-7);
                if normal.dot(base) < 1.0 - 1e-6 || (point - first_point).dot(base).abs() > tolerance {
                    return Err(DocError::Invalid("face lineage names more than one oriented surface".into()));
                }
            } else {
                plane = Some((point, normal));
            }
        }
        if plane.is_none() {
            return Err(DocError::Invalid("configured face has no valid surface".into()));
        }
        Ok(indices)
    }
    pub fn config_face_look(&self, target: &ConfigFaceTarget) -> Option<crate::appearance::Look> {
        let index = self.configs.columns.iter().position(|column| matches!(column, Column::FaceAppearance(other) if other == target));
        if index.is_some_and(|index| self.inactive_body_property_column(index)) {
            return None;
        }
        let alias = index.and_then(|index| self.configuration_body_property_alias(index)).unwrap_or(&target.body);
        self.appearances.faces.iter().rev().find(|face| face.body == alias && target.matches_lineage(face)).map(|face| face.look.clone())
    }
    /// Validate against the final rebuilt definition state. Missing names never pick nearby faces.
    pub fn configuration_style_status(&self, state: &ModelState) -> Result<Vec<serde_json::Value>> {
        let mut result = Vec::new();
        for (index, column) in self.configs.columns.iter().enumerate() {
            match column {
                Column::ComponentAppearance(id) => {
                    let component =
                        self.components.iter().find(|c| c.id == *id).ok_or_else(|| DocError::Unknown(format!("component {id} is gone")))?;
                    result.push(serde_json::json!({"key":self.config_key(column),"target":component.name,"shared":true,"dormant":false}));
                }
                Column::FaceAppearance(target) => {
                    self.certify_config_face(target)?;
                    let body = if target.body_id.is_none() && self.inactive_body_property_column(index) { None } else { target.body_in(state) };
                    let dormant = match body {
                        None if self.inactive_body_property_column(index) || target.body_id.is_some_and(|id| self.feature(id.feature).is_some()) => {
                            true
                        }
                        None if self.feature(target.origin_feature).is_some_and(|feature| feature.suppressed) => true,
                        None => return Err(DocError::Unknown(format!("configured face body `{}` is gone", target.body))),
                        Some(body) => {
                            self.configuration_face_indices(body, target)?;
                            false
                        }
                    };
                    result.push(serde_json::json!({"key":self.config_key(column),"target":format!("{} / {}",target.body,target.name),"shared":true,"dormant":dormant}));
                }
                _ => {}
            }
        }
        Ok(result)
    }
    /// Maintain columns and row cell alignment when component definitions are deleted.
    pub fn remove_configuration_bodies(&mut self, gone: &std::collections::BTreeSet<String>) {
        let keep: Vec<bool> =
            self.configs.columns.iter().map(|c| !matches!(c, Column::Material(body) | Column::Appearance(body) if gone.contains(body))).collect();
        self.retain_configuration_columns(&keep);
    }

    pub fn remove_configuration_components(&mut self, ids: &[u64]) {
        let keep: Vec<bool> = self.configs.columns.iter().map(|c| !matches!(c,Column::ComponentAppearance(id) if ids.contains(id))).collect();
        self.retain_configuration_columns(&keep);
        self.appearances.components.retain(|id, _| !ids.contains(id));
    }

    /// Removing a placement also removes its suppression column, that column's cells and the
    /// suppression the active row applied to it.
    pub fn remove_configuration_occurrences(&mut self, ids: &std::collections::BTreeSet<u64>) {
        self.configs.suppressed_occurrences.retain(|id| !ids.contains(id));
        let keep: Vec<bool> = self.configs.columns.iter().map(|c| !matches!(c, Column::SuppressOccurrence(id) if ids.contains(id))).collect();
        self.retain_configuration_columns(&keep);
    }

    fn retain_configuration_columns(&mut self, keep: &[bool]) {
        // Rows another snapshot shares are copied only when a column actually goes.
        if keep.contains(&false) {
            let mut mask = keep.iter();
            self.configs.columns.retain(|_| mask.next().copied().unwrap_or(false));
            for row in &mut self.configs.rows {
                let row = std::sync::Arc::make_mut(row);
                let mut mask = keep.iter();
                row.cells.retain(|_| mask.next().copied().unwrap_or(false));
            }
        }
    }
}
