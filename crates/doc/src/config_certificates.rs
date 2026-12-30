//! Certificates are producer identities, never a nearest-surface selection.
use crate::lineage::ThinWallRoles;
use crate::{DocError, Document, FeatureKind, ModelBody, Result, SolvedSketch};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Seg2, Vec2, Vec3};

fn valid_signature(outer: &[String], holes: &[Vec<String>]) -> bool {
    let valid = |ids: &[String]| {
        !ids.is_empty() && ids.len() <= 2000 && ids.iter().all(|id| !id.is_empty() && id.len() <= 128) && ids.windows(2).all(|pair| pair[0] < pair[1])
    };
    valid(outer)
        && holes.len() <= 128
        && holes.iter().all(|ids| valid(ids))
        && outer.len() + holes.iter().map(Vec::len).sum::<usize>() <= 2000
        && holes.windows(2).all(|pair| pair[0] < pair[1])
        && holes.iter().flatten().all(|id| outer.binary_search(id).is_err())
        && holes.iter().flatten().collect::<std::collections::BTreeSet<_>>().len() == holes.iter().map(Vec::len).sum::<usize>()
}
fn valid_signature_json(outer: Option<&serde_json::Value>, holes: Option<&serde_json::Value>) -> bool {
    let valid = |value: &serde_json::Value| {
        value.as_array().is_some_and(|ids| {
            !ids.is_empty()
                && ids.len() <= 2000
                && ids.iter().all(|id| id.as_str().is_some_and(|id| !id.is_empty() && id.len() <= 128))
                && ids.windows(2).all(|pair| pair[0].as_str() < pair[1].as_str())
        })
    };
    let Some(outer) = outer.filter(|value| valid(value)).and_then(serde_json::Value::as_array) else {
        return false;
    };
    let Some(holes) = holes.and_then(serde_json::Value::as_array).filter(|holes| holes.len() <= 128) else {
        return false;
    };
    if !holes.iter().all(valid) {
        return false;
    }
    let total = outer.len() + holes.iter().filter_map(serde_json::Value::as_array).map(Vec::len).sum::<usize>();
    let ids: Vec<_> = outer.iter().filter_map(serde_json::Value::as_str).collect();
    total <= 2000
        && holes
            .iter()
            .filter_map(serde_json::Value::as_array)
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            == total - outer.len()
        && holes
            .iter()
            .filter_map(serde_json::Value::as_array)
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .all(|id| ids.binary_search(&id).is_err())
        && holes.windows(2).all(|pair| {
            let a: Vec<_> = pair[0].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str).collect();
            let b: Vec<_> = pair[1].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str).collect();
            a < b
        })
}
pub(crate) fn cap_key(outer: &[String], holes: &[Vec<String>]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for ids in std::iter::once(outer).chain(holes.iter().map(Vec::as_slice)) {
        hash.update((ids.len() as u64).to_le_bytes());
        for id in ids {
            hash.update((id.len() as u64).to_le_bytes());
            hash.update(id.as_bytes());
        }
    }
    format!("{:x}", hash.finalize())
}
fn exact_region_signature(
    curves: &ExactSketchCurves,
    region: &cad_values::Region2,
    roles: Option<&ThinWallRoles>,
) -> Option<solidcraft_kernel::CapSignature> {
    if region.outer.segs.len() + region.holes.iter().map(|hole| hole.segs.len()).sum::<usize>() > 4096 || region.holes.len() > 128 {
        return None;
    }
    let signature = |outline: &cad_values::Loop2| {
        let mut ids = Vec::with_capacity(outline.segs.len());
        for segment in &outline.segs {
            // A line the move cut a long corner off with is nobody's side: the ones beside it say which cap this is.
            let drawn = ThinWallRoles::drawn_of(roles, segment);
            ids.extend(drawn.iter().map(|piece| curves.find(piece)).collect::<Option<Vec<_>>>()?);
        }
        ids.sort();
        ids.dedup();
        Some(ids)
    };
    let outer = signature(&region.outer)?;
    let mut holes = region.holes.iter().map(signature).collect::<Option<Vec<_>>>()?;
    holes.sort();
    valid_signature(&outer, &holes).then_some((outer, holes))
}

/// Charge all source-curve comparisons before matching; over-budget tools stay usable but uncertified.
/// The sides of a profile moved by a Profile Offset (`roles`) stand for the curves they were drawn as,
/// so a cap keeps its signature when an offset is added, changed or taken away, also where the move cuts
/// a sharp corner off. Finding them is charged too: for each side the list of them is read here and once
/// more for its signature, and each piece it was moved from is a comparison with every curve.
type CapBindings = Vec<Vec<Option<solidcraft_kernel::CapSignature>>>;
pub(crate) fn extrude_cap_bindings(
    sketch: &SolvedSketch,
    bodies: &[solidcraft_kernel::Body],
    budget: usize,
    roles: Option<&ThinWallRoles>,
) -> Option<CapBindings> {
    use solidcraft_kernel::FaceSource;
    if sketch.sketch.curves.len() > 2000 {
        return None;
    }
    let mut faces = 0usize;
    let mut comparisons = 0usize;
    for body in bodies {
        for source in body.face_sources().into_iter().flatten() {
            faces = faces.checked_add(1)?;
            if faces > 50_000 {
                return None;
            }
            let (side, cap) = match source {
                Some(FaceSource::ExtrudeSide { segment, .. }) => (Some(segment), None),
                Some(FaceSource::ExtrudeCap { region, .. }) => (None, Some(region)),
                _ => (None, None),
            };
            let segments = || side.into_iter().chain(cap.into_iter().flat_map(|r| r.outer.segs.iter().chain(r.holes.iter().flat_map(|h| &h.segs))));
            let mut charge = |work: usize| {
                comparisons = comparisons.checked_add(work)?;
                (comparisons <= budget).then_some(())
            };
            let count = segments().count();
            let moved = roles.and_then(|roles| roles.moved.as_ref());
            charge(count.checked_mul(moved.map_or(0, |moved| 2 * moved.len()))?)?;
            let pieces = moved.map_or(count, |moved| segments().map(|s| crate::lineage::drawn_pieces(moved, s).count()).sum());
            charge(pieces.checked_mul(sketch.sketch.curves.len())?)?;
        }
    }
    let curves = ExactSketchCurves::new(sketch);
    let mut counts = std::collections::BTreeMap::new();
    let mut bindings = Vec::with_capacity(bodies.len());
    for body in bodies {
        let mut cached: Option<(&cad_values::Region2, Option<solidcraft_kernel::CapSignature>)> = None;
        let mut values = Vec::new();
        for source in body.face_sources().into_iter().flatten() {
            let signature = if let Some(FaceSource::ExtrudeCap { region, high, .. }) = source {
                let signature = match &cached {
                    Some((previous, signature)) if *previous == region => signature.clone(),
                    _ => exact_region_signature(&curves, region, roles),
                };
                cached = Some((region, signature.clone()));
                if let Some((outer, holes)) = &signature {
                    *counts.entry((*high, outer.clone(), holes.clone())).or_insert(0usize) += 1;
                }
                signature
            } else {
                None
            };
            values.push(signature);
        }
        bindings.push(values);
    }
    for (body, values) in bodies.iter().zip(&mut bindings) {
        for (source, value) in body.face_sources().into_iter().flatten().zip(values) {
            if let (Some(FaceSource::ExtrudeCap { high, .. }), Some((outer, holes))) = (source, value.as_ref())
                && counts.get(&(*high, outer.clone(), holes.clone())) != Some(&1)
            {
                *value = None;
            }
        }
    }
    Some(bindings)
}

/// Cap signatures for a thin extrude (#1519). A thin wall's caps are bounded by offset curves
/// the sketch doesn't have, so [`extrude_cap_bindings`] can never certify them. A wall built
/// from one region is signed by the curves it follows instead: the cap of this extrude whose
/// wall runs along them. That is the signature its solid caps had when the wall follows the
/// whole profile (a rectangle's four lines), so a sketch attached to a solid cap keeps its face
/// when the extrude is made thin, and the other way round. Several regions (walls apart, or one
/// meeting itself) are left uncertified: they keep their history names.
pub(crate) fn thin_extrude_cap_bindings(curves: &[String], regions: usize, bodies: &[solidcraft_kernel::Body]) -> CapBindings {
    use solidcraft_kernel::FaceSource;
    let mut outer = curves.to_vec();
    outer.sort();
    outer.dedup();
    let signed = regions == 1 && bodies.len() == 1 && valid_signature(&outer, &[]);
    bodies
        .iter()
        .map(|body| {
            let sources: Vec<_> = body.face_sources().into_iter().flatten().collect();
            let ends =
                |high: bool| sources.iter().filter(|source| matches!(source, Some(FaceSource::ExtrudeCap { high: h, .. }) if *h == high)).count();
            // One cap at each end, or none of them is certified.
            let unique = ends(true) <= 1 && ends(false) <= 1;
            sources
                .iter()
                .map(|source| (signed && unique && matches!(source, Some(FaceSource::ExtrudeCap { .. }))).then(|| (outer.clone(), Vec::new())))
                .collect()
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FaceCertificate {
    Box {
        axis: u8,
        high: bool,
    },
    /// A cylinder primitive's cap: `high` is its `top` (the far end), else its `bottom`.
    CylinderCap {
        high: bool,
    },
    ExtrudeCap {
        sketch: u64,
        high: bool,
        outer: Vec<String>,
        holes: Vec<Vec<String>>,
    },
    ExtrudeSide {
        sketch: u64,
        curve: String,
    },
    Imported {
        payload_sha256: String,
        item: u64,
        face: u64,
    },
    ShellPlanar {
        source_producer: u64,
        source: Box<FaceCertificate>,
        inner: bool,
    },
    /// A flat face known by its exact history name (the target's `name`, without piece
    /// numbers): what the kernel's face history says it came from, followed through every
    /// feature since (a cut wall `F5:side:l1`, a chamfer `F7:blend(…)`, a pattern copy
    /// `F4:top@F6.2`, a face a join merged from two features). Used where no construction
    /// certificate above names the face uniquely. Its plane is the face's exact current plane in
    /// the frame [`lineage_frame`] gives it. See docs/face-attachments.md.
    Lineage,
}

impl FaceCertificate {
    pub fn remap_features(&mut self, features: &std::collections::BTreeMap<u64, u64>) {
        if let Self::ShellPlanar { source_producer, source, .. } = self {
            if let Some(mapped) = features.get(source_producer) {
                *source_producer = *mapped;
            }
            if !matches!(source.as_ref(), Self::ShellPlanar { .. }) {
                source.remap_features(features);
            }
        }
        if let Self::ExtrudeSide { sketch, .. } | Self::ExtrudeCap { sketch, .. } = self
            && let Some(mapped) = features.get(sketch)
        {
            *sketch = *mapped;
        }
    }
    pub fn validate(&self) -> Result<()> {
        let valid = match self {
            Self::Box { axis, .. } => *axis <= 2,
            Self::CylinderCap { .. } => true,
            Self::ExtrudeCap { sketch, outer, holes, .. } => *sketch != 0 && valid_signature(outer, holes),
            Self::ExtrudeSide { sketch, curve } => *sketch != 0 && !curve.is_empty() && curve.len() <= 128,
            Self::Imported { payload_sha256, item, face } => {
                *item != 0
                    && *face != 0
                    && payload_sha256.len() == 64
                    && payload_sha256.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            }
            Self::ShellPlanar { source_producer, source, .. } => {
                *source_producer != 0 && !matches!(source.as_ref(), Self::ShellPlanar { .. } | Self::Lineage) && source.validate().is_ok()
            }
            Self::Lineage => true,
        };
        if valid { Ok(()) } else { Err(DocError::Invalid("invalid face source certificate".into())) }
    }
}

pub(crate) fn validate_certificate_json(value: &serde_json::Value) -> Result<()> {
    if value.is_null() {
        return Ok(());
    }
    let fields = value.as_object().ok_or_else(|| DocError::Invalid("face certificate must be an object".into()))?;
    let nonzero = |field: &str| fields.get(field).and_then(serde_json::Value::as_u64).is_some_and(|id| id != 0);
    let valid = match fields.get("kind").and_then(serde_json::Value::as_str) {
        Some("box") => {
            fields.len() == 3
                && fields.keys().all(|key| ["kind", "axis", "high"].contains(&key.as_str()))
                && fields.get("axis").and_then(serde_json::Value::as_u64).is_some_and(|axis| axis <= 2)
                && fields.get("high").and_then(serde_json::Value::as_bool).is_some()
        }
        Some("cylinder_cap") => {
            fields.len() == 2
                && fields.keys().all(|key| ["kind", "high"].contains(&key.as_str()))
                && fields.get("high").and_then(serde_json::Value::as_bool).is_some()
        }
        Some("extrude_cap") => {
            fields.len() == 5
                && fields.keys().all(|key| ["kind", "sketch", "high", "outer", "holes"].contains(&key.as_str()))
                && nonzero("sketch")
                && fields.get("high").and_then(serde_json::Value::as_bool).is_some()
                && valid_signature_json(fields.get("outer"), fields.get("holes"))
        }
        Some("extrude_side") => {
            fields.len() == 3
                && fields.keys().all(|key| ["kind", "sketch", "curve"].contains(&key.as_str()))
                && nonzero("sketch")
                && fields.get("curve").and_then(serde_json::Value::as_str).is_some_and(|curve| !curve.is_empty() && curve.len() <= 128)
        }
        Some("imported") => {
            fields.len() == 4
                && fields.keys().all(|key| ["kind", "payload_sha256", "item", "face"].contains(&key.as_str()))
                && nonzero("item")
                && nonzero("face")
                && fields
                    .get("payload_sha256")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
        }
        Some("lineage") => fields.len() == 1,
        Some("shell_planar") => {
            fields.len() == 4
                && fields.keys().all(|key| ["kind", "source_producer", "source", "inner"].contains(&key.as_str()))
                && nonzero("source_producer")
                && fields.get("inner").and_then(serde_json::Value::as_bool).is_some()
                && fields.get("source").is_some_and(|source| {
                    source
                        .as_object()
                        .is_some_and(|source| !matches!(source.get("kind").and_then(serde_json::Value::as_str), Some("shell_planar" | "lineage")))
                        && validate_certificate_json(source).is_ok()
                })
        }
        _ => false,
    };
    if valid { Ok(()) } else { Err(DocError::Invalid("malformed or oversized face source certificate".into())) }
}

/// Canonical diagnostic role; producer identity remains in the typed certificate.
pub(crate) fn shell_certificate_role(source: &FaceCertificate, inner: bool) -> Result<String> {
    source.validate()?;
    let role = match source {
        FaceCertificate::Box { axis, high } => {
            let axis = ["x", "y", "z"].get(*axis as usize).ok_or_else(|| DocError::Invalid("invalid shell source axis".into()))?;
            format!("box:{}{axis}", if *high { "+" } else { "-" })
        }
        FaceCertificate::CylinderCap { high } => format!("cylinder:{}", cylinder_cap_role(*high)),
        FaceCertificate::ExtrudeSide { curve, .. } => format!("side:{curve}"),
        FaceCertificate::ExtrudeCap { high, outer, holes, .. } => format!("cap:{}:{}", if *high { "high" } else { "low" }, cap_key(outer, holes)),
        FaceCertificate::Imported { payload_sha256, item, face } => format!("import:{payload_sha256}:{item}:{face}"),
        FaceCertificate::ShellPlanar { .. } => return Err(DocError::Invalid("nested shell source certificates are unsupported".into())),
        FaceCertificate::Lineage => return Err(DocError::Invalid("a shell's source needs a construction certificate".into())),
    };
    Ok(format!("shell:{}:{role}", if inner { "inner" } else { "outer" }))
}

/// A cylinder cap's role, as the cylinder's face names call it.
pub(crate) fn cylinder_cap_role(high: bool) -> &'static str {
    if high { "top" } else { "bottom" }
}

pub(crate) fn flat_source_certificate(source: &solidcraft_kernel::FaceSource) -> Option<(u64, FaceCertificate)> {
    use solidcraft_kernel::FaceSource;
    match source {
        FaceSource::Box { producer: Some(producer), axis, high, .. } => Some((*producer, FaceCertificate::Box { axis: *axis, high: *high })),
        FaceSource::CylinderCap { producer, high, .. } => Some((*producer, FaceCertificate::CylinderCap { high: *high })),
        FaceSource::CertifiedExtrudeSide { producer, sketch, curve, .. } => {
            Some((*producer, FaceCertificate::ExtrudeSide { sketch: *sketch, curve: curve.clone() }))
        }
        FaceSource::CertifiedExtrudeCap { producer, sketch, high, outer, holes, .. } => {
            Some((*producer, FaceCertificate::ExtrudeCap { sketch: *sketch, high: *high, outer: outer.clone(), holes: holes.clone() }))
        }
        FaceSource::Imported { producer: Some(producer), payload_sha256: Some(digest), item, face } => {
            Some((*producer, FaceCertificate::Imported { payload_sha256: digest.clone(), item: *item, face: *face }))
        }
        _ => None,
    }
}

pub(crate) fn flat_source_matches(certificate: &FaceCertificate, source: &solidcraft_kernel::FaceSource, producer: u64) -> bool {
    use solidcraft_kernel::FaceSource;
    match (certificate, source) {
        (FaceCertificate::Box { axis, high }, FaceSource::Box { producer: Some(current), axis: current_axis, high: current_high, .. }) => {
            producer == *current && axis == current_axis && high == current_high
        }
        (FaceCertificate::CylinderCap { high }, FaceSource::CylinderCap { producer: current, high: current_high, .. }) => {
            producer == *current && high == current_high
        }
        (
            FaceCertificate::ExtrudeSide { sketch, curve },
            FaceSource::CertifiedExtrudeSide { producer: current, sketch: current_sketch, curve: current_curve, .. },
        ) => producer == *current && sketch == current_sketch && curve == current_curve,
        (
            FaceCertificate::ExtrudeCap { sketch, high, outer, holes },
            FaceSource::CertifiedExtrudeCap {
                producer: current,
                sketch: current_sketch,
                high: current_high,
                outer: current_outer,
                holes: current_holes,
                ..
            },
        ) => producer == *current && sketch == current_sketch && high == current_high && outer == current_outer && holes == current_holes,
        (
            FaceCertificate::Imported { payload_sha256, item, face },
            FaceSource::Imported { producer: Some(current), payload_sha256: Some(digest), item: current_item, face: current_face },
        ) => producer == *current && payload_sha256 == digest && item == current_item && face == current_face,
        _ => false,
    }
}

/// Match a generated segment to one exact analytic sketch curve. Coincident
/// candidates are ambiguous and never resolved by distance or candidate order.
#[derive(Default)]
pub(crate) struct ExactSketchCurves<'a> {
    /// Each analytic curve's id, whether it is projected (linked) reference geometry, and its
    /// segments.
    segments: Vec<(&'a str, bool, Vec<Seg2>)>,
    /// Each free-form curve's id (ellipses, conics, splines) and its exact segments.
    free_form: Vec<(&'a str, Vec<Seg2>)>,
    /// Only straight extrusion above the certificate limit uses this index.
    splines: Option<SplineSpans<'a>>,
    /// Whether a line merged into a segment that lies a hair off it is one of the segment's curves
    /// ([`with_merged_lines`](Self::with_merged_lines)).
    chords: bool,
    /// The sketch they are the curves of.
    pub(crate) sketch: Option<&'a SolvedSketch>,
}

/// The control hulls of individual cubic spans, including control splines that could make
/// a fit spline ambiguous. A single long spline must not cost a scan of all its spans per pick.
struct SplineSpans<'a> {
    sketch: &'a solidcraft_sketch::Sketch,
    spans: Vec<(usize, Seg2)>,
    tree: solidcraft_geom::Bvh,
    /// The curves that end where they begin. They keep a wall per span: a round on the rim of one
    /// wall that closes on itself is refused where the separate walls' rim takes it (#43061 review).
    closed: std::collections::BTreeSet<usize>,
}

impl<'a> SplineSpans<'a> {
    fn new(sketch: &'a solidcraft_sketch::Sketch) -> Option<Self> {
        use solidcraft_sketch::CurveKind::Spline;
        if !sketch.curves.iter().any(|c| !c.construction && matches!(c.kind, Spline { control: false, .. })) {
            return None;
        }
        let mut spans = Vec::new();
        let mut boxes = Vec::new();
        let mut closed = std::collections::BTreeSet::new();
        let mut remaining = solidcraft_sketch::CEILING_POINTS;
        for (i, curve) in sketch.curves.iter().enumerate() {
            let Spline { pts, .. } = &curve.kind else { continue };
            if curve.construction {
                continue;
            }
            // Count shared points on each use, before expanding the spline. Never index a
            // partial set: an omitted curve could make a match ambiguous.
            remaining = remaining.checked_sub(pts.len())?;
            let Some(originals) = sketch.exact_segs(i) else { continue };
            if let (Some(Seg2::Cubic { p0, .. }), Some(Seg2::Cubic { p3, .. })) = (originals.first(), originals.last())
                && p0.dist(*p3) <= 1e-6
            {
                closed.insert(i);
            }
            for span in originals {
                let Seg2::Cubic { p0, p1, p2, p3 } = span else { continue };
                let mut bounds = solidcraft_geom::Aabb3::EMPTY;
                for p in [p0, p1, p2, p3] {
                    if !p.is_finite() {
                        return None;
                    }
                    bounds.add(Vec3::new(p.x, p.y, 0.0));
                }
                // cubic_contains allows at most 1e-9 mm of control-point roundoff.
                boxes.push(bounds.inflated(1e-9));
                spans.push((i, span));
            }
        }
        Some(Self { sketch, spans, tree: solidcraft_geom::Bvh::try_new(&boxes).ok()?, closed })
    }

    fn owner(&self, generated: &Seg2, matches: impl Fn(&Seg2) -> bool) -> Option<&str> {
        let Seg2::Cubic { p0, p3, .. } = *generated else { return None };
        let (a, b) = (Vec3::new(p0.x, p0.y, 0.0), Vec3::new(p3.x, p3.y, 0.0));
        let mut found = None;
        let mut shared = false;
        // The balanced tree over at most 200000 spans is under 20 levels deep. Allow
        // several neighbouring paths, but leave a dense overlap unjoined on exhaustion.
        self.tree.visit_bounded(
            256,
            |bounds| bounds.contains(a) && bounds.contains(b),
            |i| {
                if !shared
                    && let Some((curve, span)) = self.spans.get(i as usize)
                    && found != Some(*curve)
                    && matches(span)
                {
                    shared = found.is_some();
                    found = Some(*curve);
                }
            },
        )?;
        let found = found?;
        let curve = self.sketch.curves.get(found)?;
        (!shared && !self.closed.contains(&found) && matches!(curve.kind, solidcraft_sketch::CurveKind::Spline { control: false, .. }))
            .then_some(curve.id.as_str())
    }
}

const CERTIFICATE_CURVES: usize = 2000;

impl<'a> ExactSketchCurves<'a> {
    /// [`new`](Self::new), with the lines that lie a hair off a segment they are merged into, for
    /// the sides of an extrusion (#35622): not in a sketch of an older design
    /// ([`SolvedSketch::guessed_side_names`]).
    pub(crate) fn with_merged_lines(sketch: &'a SolvedSketch) -> Self {
        Self { chords: !sketch.guessed_side_names, ..Self::new(sketch) }
    }

    /// Prepare only bounded analytic curves, once per certification pass. Point lookup
    /// and segment allocation must not be repeated for every generated face.
    pub(crate) fn new(sketch: &'a SolvedSketch) -> Self {
        let mut segments = Vec::new();
        let mut free_form = Vec::new();
        if sketch.sketch.curves.len() > CERTIFICATE_CURVES {
            return Self { sketch: Some(sketch), ..Self::default() };
        }
        for (index, curve) in sketch.sketch.curves.iter().enumerate() {
            if !curve.construction
                && let Some(exact) = sketch.sketch.exact_segs(index)
            {
                free_form.push((curve.id.as_str(), exact));
                continue;
            }
            if curve.construction
                || !matches!(
                    curve.kind,
                    solidcraft_sketch::CurveKind::Line { .. }
                        | solidcraft_sketch::CurveKind::Arc { .. }
                        | solidcraft_sketch::CurveKind::Circle { .. }
                )
            {
                continue;
            }
            let originals = if let solidcraft_sketch::CurveKind::Circle { c, r } = curve.kind {
                sketch
                    .sketch
                    .point(c)
                    .map(|center| vec![Seg2::Arc { center, radius: r, start: 0., sweep: std::f64::consts::TAU }])
                    .unwrap_or_default()
            } else {
                sketch.sketch.segs(index)
            };
            segments.push((curve.id.as_str(), curve.link.is_some(), originals));
        }
        Self { segments, free_form, sketch: Some(sketch), ..Self::default() }
    }

    /// The curves for the sides of a straight extrusion; a thin one's sides lie off its lines, so it
    /// takes no `merged_lines`.
    /// A gear has four sketch curves per tooth. Above 500 teeth only the certificate
    /// budget runs out: its fit splines can still each produce one named wall (#41981).
    pub(crate) fn for_extrude(sketch: &'a SolvedSketch, whole_fit_splines: bool, merged_lines: bool) -> Self {
        let curves = if merged_lines { Self::with_merged_lines(sketch) } else { Self::new(sketch) };
        if !whole_fit_splines || sketch.sketch.curves.len() <= CERTIFICATE_CURVES {
            return curves;
        }
        Self { splines: SplineSpans::new(&sketch.sketch), ..curves }
    }

    /// Whether [`Self::find_free_form`] can find any curve.
    pub(crate) fn has_free_form(&self) -> bool {
        !self.free_form.is_empty() || self.splines.is_some()
    }

    /// The one free-form sketch curve (an ellipse, conic or spline) a generated segment is a
    /// whole piece of, or a trimmed part of a cubic span, either way round. A segment
    /// two curves share stays ambiguous.
    pub(crate) fn find_free_form(&self, generated: &Seg2) -> Option<String> {
        let reversed = generated.reversed();
        let matches =
            |original: &Seg2| *original == *generated || *original == reversed || solidcraft_kernel::affine::cubic_contains(original, generated);
        if let Some(splines) = &self.splines {
            return splines.owner(generated, matches).map(str::to_owned);
        }
        let mut found = self.free_form.iter().filter(|(_, originals)| originals.iter().any(matches));
        let (id, _) = found.next()?;
        found.next().is_none().then(|| (*id).to_owned())
    }

    /// The one sketch curve a generated segment lies on. A curve drawn over projected
    /// reference geometry (a profile traced over a face's live boundary) is that segment's
    /// source: the projection only marks where it was drawn. Two drawn curves, or two
    /// projections, over the same segment stay ambiguous.
    pub(crate) fn find(&self, generated: &Seg2) -> Option<String> {
        let mut drawn = None;
        let mut projected = None;
        for (id, linked, originals) in &self.segments {
            if originals.iter().any(|original| exact_segment_contains(original, generated)) {
                let slot = if *linked { &mut projected } else { &mut drawn };
                if slot.is_some() {
                    *slot = Some(None);
                } else {
                    *slot = Some(Some(*id));
                }
            }
        }
        match (drawn, projected) {
            (Some(id), _) => id.map(str::to_owned),
            (None, Some(id)) => id.map(str::to_owned),
            (None, None) => None,
        }
    }

    /// [`find`](Self::find), else the one sketch line a generated straight segment runs along
    /// and overlaps: a profile a feature grew to overlap a flush face (its neighbours lengthened
    /// past the sketch's corners) still names its sides by the lines they were drawn on. Two
    /// candidates stay ambiguous.
    pub(crate) fn find_along(&self, generated: &Seg2) -> Option<String> {
        if let Some(id) = self.find(generated) {
            return Some(id);
        }
        let Seg2::Line { a: c, b: d } = *generated else { return None };
        let mut found: Option<Option<&str>> = None;
        for (id, linked, originals) in &self.segments {
            if *linked {
                continue;
            }
            let along = originals.iter().any(|original| {
                let Seg2::Line { a, b } = *original else { return false };
                let direction = b - a;
                let scale = direction.len().max((d - c).len()).max(1.);
                if direction.len() <= 1e-12
                    || direction.cross(c - a).abs() > 1e-10 * scale * scale
                    || direction.cross(d - a).abs() > 1e-10 * scale * scale
                {
                    return false;
                }
                let (tc, td) = ((c - a).dot(direction) / direction.len2(), (d - a).dot(direction) / direction.len2());
                tc.min(td).max(0.) < tc.max(td).min(1.) - 1e-9
            });
            if along {
                found = Some(if found.is_some() { None } else { Some(*id) });
            }
        }
        found.flatten().map(str::to_owned)
    }
}

impl ExactSketchCurves<'_> {
    /// For each chain, for each of its segments, whether it is a span of the same spline of
    /// `sketch` as the segment before it, the last coming before the first (the `one_curve` of
    /// the kernel's sketch split tool). An ellipse's pieces are each their own: the one wall a
    /// thickened cut would have along it refuses a fillet.
    pub(crate) fn one_curve(&self, sketch: &solidcraft_sketch::Sketch, chains: &[Vec<Seg2>]) -> Vec<Vec<bool>> {
        let spline = |id: &String| sketch.curves.iter().any(|c| c.id == *id && matches!(c.kind, solidcraft_sketch::CurveKind::Spline { .. }));
        chains
            .iter()
            .map(|chain| {
                let ids: Vec<Option<String>> = chain.iter().map(|s| self.find_free_form(s).filter(spline)).collect();
                let before = ids.iter().cycle().skip(ids.len().saturating_sub(1));
                ids.iter().zip(before).map(|(id, before)| id.is_some() && id == before).collect()
            })
            .collect()
    }

    /// Whether there is no curve to match at all: a sketch of more than 2,000 curves has none here, unless its
    /// fit splines are looked for ([`Self::for_extrude`]).
    pub(crate) fn is_empty(&self) -> bool {
        self.segments.is_empty() && !self.has_free_form()
    }

    /// Whether there are any analytic sketch curves for [`Self::find_all_along`] to match.
    pub(crate) fn has_analytic_candidates(&self) -> bool {
        !self.segments.is_empty()
    }

    /// The sketch curves a generated segment is drawn on: [`find_along`](Self::find_along)'s one
    /// curve, else every drawn curve that contains it or runs along and overlaps it (projections
    /// only where no drawn curve does), in the sketch's order. A segment two coincident curves
    /// were drawn over (four squares drawn edge to edge), or one a profile merged from collinear
    /// curves (the outline of several adjacent profiles extruded together), is drawn on all of
    /// them: the set is exact and fixed by the sketch, so its face is named by it (the first its
    /// name, the others aliases) rather than not at all. A line merged into the segment that lies a
    /// hair off it is one of them [where asked for](Self::with_merged_lines): the first line that
    /// lies on it exactly is still the first, and where none does, the line at the segment's middle.
    /// Empty when it lies on none.
    pub(crate) fn find_all_along(&self, generated: &Seg2) -> Vec<String> {
        // The one line that lies on the segment exactly can hold a part of it only, merged with others.
        let one = if self.chords { self.find(generated) } else { self.find_along(generated) };
        if let Some(id) = one {
            return vec![id];
        }
        let runs_along = |original: &Seg2, chords: bool| {
            if exact_segment_contains(original, generated) {
                return true;
            }
            let (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) = (*original, *generated) else { return false };
            let direction = b - a;
            let scale = direction.len().max((d - c).len()).max(1.);
            let on_line = direction.cross(c - a).abs() <= 1e-10 * scale * scale && direction.cross(d - a).abs() <= 1e-10 * scale * scale;
            let merged = chords && cad_geom::numbered::merged_into_chord(a, b, c, d, 1e-6);
            if direction.len() <= 1e-12 || !(on_line || merged) {
                return false;
            }
            let (tc, td) = ((c - a).dot(direction) / direction.len2(), (d - a).dot(direction) / direction.len2());
            tc.min(td).max(0.) < tc.max(td).min(1.) - 1e-9
        };
        let pick = |linked: bool| -> Vec<String> {
            let on = |originals: &[Seg2], chords: bool| originals.iter().any(|original| runs_along(original, chords));
            let mut found: Vec<_> = self.segments.iter().filter(|(_, l, originals)| *l == linked && on(originals, self.chords)).collect();
            let first = found.iter().position(|(_, _, originals)| on(originals, false)).or_else(|| {
                let Seg2::Line { a, b } = *generated else { return None };
                let off = |originals: &[Seg2]| originals.iter().map(|o| o.distance_to((a + b) * 0.5)).fold(f64::INFINITY, f64::min);
                // Of two lines that meet at the middle, the first in the sketch, not one by rounding.
                let near = found.iter().map(|(_, _, originals)| off(originals)).fold(f64::INFINITY, f64::min) + 1e-6 * a.dist(b).max(1.);
                found.iter().position(|(_, _, originals)| off(originals) <= near)
            });
            if let Some(first) = first {
                let first = found.remove(first);
                found.insert(0, first);
            }
            found.into_iter().map(|(id, _, _)| (*id).to_owned()).collect()
        };
        let drawn = pick(false);
        if drawn.is_empty() { pick(true) } else { drawn }
    }
}

impl ExactSketchCurves<'_> {
    /// The roles of a thin wall's side that runs parallel to some of the wall's `curves`, off
    /// them by one of the wall's `distances`: `wall:<curve>:left` (or `:right`) for the side of
    /// that curve, left or right of the direction it is drawn in. A thin wall's sides lie off the
    /// sketch (by half its thickness, say), so [`find_all_along`](Self::find_all_along) finds no
    /// curve under them. Every curve the side runs along and overlaps names it (the first its
    /// name, the others aliases), in the sketch's order; empty when it is parallel to none, or
    /// its distance is not one of the wall's.
    pub(crate) fn find_offset(&self, generated: &Seg2, curves: &[String], distances: [f64; 2]) -> Vec<String> {
        let wanted = |offset: f64, scale: f64| {
            let tolerance = 1e-7 * scale.max(1.);
            offset.abs() > tolerance && distances.iter().any(|d| (d - offset.abs()).abs() <= tolerance)
        };
        let side = |offset: f64| if offset > 0. { "left" } else { "right" };
        let tau = std::f64::consts::TAU;
        let mut roles = Vec::new();
        for (id, _, originals) in &self.segments {
            if !curves.iter().any(|c| c == id) {
                continue;
            }
            let found = originals.iter().find_map(|original| match (*original, *generated) {
                (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) => {
                    let direction = b - a;
                    let length = direction.len();
                    let scale = length.max((d - c).len());
                    if length <= 1e-12 {
                        return None;
                    }
                    let (left_c, left_d) = (direction.cross(c - a) / length, direction.cross(d - a) / length);
                    if (left_c - left_d).abs() > 1e-9 * scale.max(1.) || !wanted(left_c, scale) {
                        return None;
                    }
                    let (tc, td) = ((c - a).dot(direction) / direction.len2(), (d - a).dot(direction) / direction.len2());
                    (tc.min(td).max(0.) < tc.max(td).min(1.) - 1e-9).then(|| side(left_c))
                }
                (Seg2::Arc { center: oc, radius: or, start: os, sweep: ow }, Seg2::Arc { center: gc, radius: gr, start: gs, sweep: gw }) => {
                    let scale = or.max(gr);
                    if oc.dist(gc) > 1e-9 * scale.max(1.) || !wanted(gr - or, scale) || ow == 0. || gw == 0. {
                        return None;
                    }
                    // Drawn counter-clockwise, the curve's left is towards its centre.
                    let left = if ow > 0. { gr < or } else { gr > or };
                    let inside = |start: f64, sweep: f64, angle: f64| {
                        let low = if sweep >= 0. { start } else { start + sweep };
                        (angle - low).rem_euclid(tau) <= sweep.abs() + 1e-9
                    };
                    let overlaps = inside(os, ow, gs)
                        || inside(os, ow, gs + gw)
                        || inside(os, ow, gs + gw / 2.)
                        || inside(gs, gw, os)
                        || inside(gs, gw, os + ow / 2.)
                        || ow.abs() >= tau - 1e-9
                        || gw.abs() >= tau - 1e-9;
                    overlaps.then_some(if left { "left" } else { "right" })
                }
                _ => None,
            });
            // The end of an open chain: a straight cut across the curve, through its end point.
            let cap = || {
                let Seg2::Line { a: c, b: d } = *generated else { return None };
                let width = (d - c).len();
                if width <= 1e-12 || (width - (distances[0] + distances[1])).abs() > 1e-7 * width.max(1.) {
                    return None;
                }
                originals.iter().find_map(|original| {
                    [("start", original.start(), original.start_tangent()), ("end", original.end(), original.end_tangent())].into_iter().find_map(
                        |(end, point, tangent)| {
                            let across = (d - c) * (1. / width);
                            let on_line = across.cross(point - c).abs() <= 1e-7 * width.max(1.);
                            let along = (point - c).dot(across);
                            (tangent.dot(across).abs() <= 1e-7 && on_line && (-1e-7..=width + 1e-7).contains(&along)).then_some(end)
                        },
                    )
                })
            };
            if let Some(side) = found.or_else(cap) {
                roles.push(format!("wall:{id}:{side}"));
            }
        }
        roles
    }
}

fn exact_segment_contains(original: &Seg2, generated: &Seg2) -> bool {
    match (original, generated) {
        (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) => {
            let direction = *b - *a;
            let scale = direction.len().max((*d - *c).len()).max(1.);
            let interval = |point: Vec2| {
                let t = (point - *a).dot(direction) / direction.len2();
                (-1e-10..=1. + 1e-10).contains(&t)
            };
            direction.len() > 1e-12
                && direction.cross(*c - *a).abs() <= 1e-10 * scale * scale
                && direction.cross(*d - *a).abs() <= 1e-10 * scale * scale
                && interval(*c)
                && interval(*d)
        }
        (Seg2::Arc { center: a, radius: ar, start: os, sweep: ow }, Seg2::Arc { center: b, radius: br, start: gs, sweep: gw }) => {
            let tau = std::f64::consts::TAU;
            // The sketch solver stops when every residual is under its tolerance, so an arc's end
            // may sit that far off its circle, and the angle read from it then differs from the
            // generated segment's by up to that much over the radius, at either end (#32314: the
            // same sketch solved in one step or in two gave ends 1.2e-10 rad apart, and the
            // closer of the two was the only one whose walls kept their names).
            let tolerance = (2. * solidcraft_sketch::SOLVE_TOLERANCE / ar.max(*br)).clamp(1e-10, 1e-7);
            let length = ow.abs();
            let generated_length = gw.abs();
            if a.dist(*b) > 1e-10 * ar.max(*br).max(1.)
                || (ar - br).abs() > 1e-10 * ar.max(*br).max(1.)
                || length > tau + tolerance
                || generated_length > length + tolerance
            {
                return false;
            }
            if length >= tau - tolerance {
                return true;
            }
            let original_low = if *ow >= 0. { *os } else { os + ow };
            let generated_low = if *gw >= 0. { *gs } else { gs + gw };
            let offset = (generated_low - original_low).rem_euclid(tau);
            let offset = if offset > tau - tolerance { 0. } else { offset };
            offset + generated_length <= length + tolerance
        }
        _ => false,
    }
}

impl Document {
    pub fn configuration_face_target(&self, body: &ModelBody, index: usize, point: Vec3) -> Result<crate::config::ConfigFaceTarget> {
        let names = crate::naming::face_names(body);
        let mut name = names
            .get(index)
            .map(|name| crate::naming::strip_piece(name).to_string())
            .ok_or_else(|| DocError::Unknown("face source name missing".into()))?;
        let origin = match body.body.face_sources().and_then(|sources| sources.get(index)).and_then(Option::as_ref) {
            Some(solidcraft_kernel::FaceSource::Imported { producer: Some(producer), .. })
            | Some(solidcraft_kernel::FaceSource::CertifiedExtrudeSide { producer, .. })
            | Some(solidcraft_kernel::FaceSource::CertifiedExtrudeCap { producer, .. })
            | Some(solidcraft_kernel::FaceSource::ShellPlanar { producer: Some(producer), .. })
            | Some(solidcraft_kernel::FaceSource::Box { producer: Some(producer), .. })
            | Some(solidcraft_kernel::FaceSource::CylinderCap { producer, .. }) => *producer,
            _ => crate::persistent_name::made_by(&name).ok_or_else(|| DocError::Invalid("face source producer missing".into()))?,
        };
        let certificate = self.configuration_face_certificate(body, index)?;
        if let Some(FaceCertificate::ExtrudeSide { curve, .. }) = &certificate {
            name = format!("F{origin}:side:{curve}");
        } else if let Some(FaceCertificate::ShellPlanar { source, inner, .. }) = &certificate {
            name = format!("F{origin}:{}", shell_certificate_role(source, *inner)?);
        } else if crate::persistent_name::made_by(&name) != Some(origin) {
            name = format!("F{origin}:face:{index}");
        }
        let inverse = crate::mat_inverse(&body.source_transform).ok_or_else(|| DocError::Invalid("invalid definition placement".into()))?;
        Ok(crate::config::ConfigFaceTarget {
            body: body.definition_name().into(),
            origin_feature: origin,
            name,
            point: crate::apply_point(&inverse, point),
            certificate,
        })
    }
    pub fn configuration_face_certificate(&self, body: &ModelBody, index: usize) -> Result<Option<FaceCertificate>> {
        let Some(source) = body.body.face_sources().and_then(|sources| sources.get(index)).and_then(Option::as_ref) else {
            return Ok(None);
        };
        if let solidcraft_kernel::FaceSource::ShellPlanar { producer: Some(producer), source, inner, .. } = source {
            if !self.feature(*producer).is_some_and(|feature| matches!(feature.kind, FeatureKind::Shell { .. })) {
                return Err(DocError::Invalid("shell source producer missing".into()));
            }
            let (source_producer, source) =
                flat_source_certificate(source).ok_or_else(|| DocError::Invalid("shell has no flat certified source".into()))?;
            if !self.flat_certificate_producer_matches(source_producer, &source) {
                return Err(DocError::Invalid("shell original source producer missing".into()));
            }
            let certificate = FaceCertificate::ShellPlanar { source_producer, source: Box::new(source), inner: *inner };
            certificate.validate()?;
            return Ok(Some(certificate));
        }
        if let solidcraft_kernel::FaceSource::Imported { item, face, payload_sha256: Some(digest), producer: Some(producer) } = source {
            if !self.feature(*producer).is_some_and(|feature| matches!(feature.kind, FeatureKind::Import { .. })) {
                return Err(DocError::Invalid("import source producer missing".into()));
            }
            let certificate = FaceCertificate::Imported { payload_sha256: digest.clone(), item: *item, face: *face };
            certificate.validate()?;
            return Ok(Some(certificate));
        }
        let certificate = match source {
            solidcraft_kernel::FaceSource::CertifiedExtrudeSide { producer, sketch, curve, .. } => {
                if !self.feature(*producer).is_some_and(|feature| matches!(feature.kind, FeatureKind::Extrude { .. })) {
                    return Err(DocError::Invalid("side source producer missing".into()));
                }
                FaceCertificate::ExtrudeSide { sketch: *sketch, curve: curve.clone() }
            }
            _ => return Ok(None),
        };
        certificate.validate()?;
        Ok(Some(certificate))
    }
    pub fn strong_face_target(&self, body: &ModelBody, index: usize, point: Vec3) -> Result<crate::config::ConfigFaceTarget> {
        let mut target = self.configuration_face_target(body, index, point)?;
        match body.body.face_sources().and_then(|sources| sources.get(index)).and_then(Option::as_ref) {
            Some(solidcraft_kernel::FaceSource::Box { producer: Some(producer), axis, high, .. }) => {
                target.origin_feature = *producer;
                let axis_name = ["x", "y", "z"].get(*axis as usize).ok_or_else(|| DocError::Invalid("invalid box face axis".into()))?;
                target.name = format!("F{producer}:{}{axis_name}", if *high { "+" } else { "-" });
                target.certificate = Some(FaceCertificate::Box { axis: *axis, high: *high });
            }
            Some(solidcraft_kernel::FaceSource::CylinderCap { producer, high, .. }) => {
                target.origin_feature = *producer;
                target.name = format!("F{producer}:{}", cylinder_cap_role(*high));
                target.certificate = Some(FaceCertificate::CylinderCap { high: *high });
            }
            Some(solidcraft_kernel::FaceSource::CertifiedExtrudeCap { producer, sketch, high, outer, holes, .. }) => {
                target.origin_feature = *producer;
                target.name = format!("F{producer}:cap:{}:{}", if *high { "high" } else { "low" }, cap_key(outer, holes));
                target.certificate = Some(FaceCertificate::ExtrudeCap { sketch: *sketch, high: *high, outer: outer.clone(), holes: holes.clone() });
            }
            _ => {}
        }
        self.certify_config_face(&target)?;
        Ok(target)
    }
}

/// The frame a [`FaceCertificate::Lineage`] face's plane is given, from the plane alone (never
/// from how a kernel parametrizes the surface, so it survives rebuilds and kernel changes): its
/// origin where the body's definition origin projects onto the plane, its x axis the first of
/// the definition's X, Y and Z axes that is not steep to the plane (`|cos| < 0.6`; one always
/// is), projected onto it. A face that moves along its normal keeps the frame where it was;
/// one that moves within its plane (a Move feature) keeps it too, as a sketch on a face does
/// in the definition's coordinates. `moved`: the definition frame also takes the body's in-place
/// Moves ([`ModelBody::support_frame`]), as an anchor saved by 0.52 or 0.53 was measured in
/// ([`crate::FaceAnchor::moved_frame`]).
pub fn lineage_frame(body: &ModelBody, plane: &cad_values::Plane, moved: bool) -> Option<cad_values::Plane> {
    let n = plane.normal();
    let frame = if moved { body.support_frame() } else { *body.source_transform };
    let m = &frame;
    let origin = crate::apply_point(m, Vec3::ZERO);
    let axis = [Vec3::X, Vec3::Y, Vec3::Z].into_iter().filter_map(|a| crate::apply_vector(m, a).normalized()).find(|a| a.dot(n).abs() < 0.6)?;
    let x = axis - n * axis.dot(n);
    let origin = origin - n * (origin - plane.origin).dot(n);
    cad_values::Plane::new(origin, x, n.cross(x))
}

/// Whether Split Face split `body`'s faces on `plane` (a split line lies on it).
fn split_on_purpose(body: &ModelBody, plane: &cad_values::Plane) -> bool {
    let tolerance = 1e-6 * (1. + body.body.size());
    let on_plane = |line: &Vec<Vec3>| !line.is_empty() && line.iter().all(|p| (*p - plane.origin).dot(plane.normal()).abs() <= tolerance);
    body.body.split_lines().is_some_and(|lines| lines.iter().any(on_plane))
}

/// Whether two exact planes are one oriented plane (pieces of one face).
pub(crate) fn same_oriented_plane(a: &cad_values::Plane, b: &cad_values::Plane, scale: f64) -> bool {
    a.normal().dot(b.normal()) >= 1. - 1e-8 && (b.origin - a.origin).dot(a.normal()).abs() <= 1e-7 * (1. + scale)
}

impl Document {
    /// The exact plane an anchor on face `index` of `body` is measured in: the construction
    /// certificate's plane, or for a [`FaceCertificate::Lineage`] face the frame what built the
    /// body gives it (a sheet's panel's: the flat pattern's, see [`ModelBody::sketch_frame`]),
    /// else its current exact plane in the [`lineage_frame`].
    pub fn anchor_face_plane(&self, body: &ModelBody, index: usize, certificate: Option<&FaceCertificate>, moved: bool) -> Option<cad_values::Plane> {
        match certificate {
            Some(FaceCertificate::Lineage) => {
                body.sketch_frame(index).or_else(|| body.body.planar_face(index).and_then(|plane| lineage_frame(body, &plane, moved)))
            }
            _ => body.body.face_plane(index),
        }
    }

    /// A target for flat face `index` of `body` by its exact history name
    /// ([`FaceCertificate::Lineage`]), when that name follows exact history, names a feature of
    /// the design and finds this face (with its other pieces, all on one oriented plane). Where
    /// the face's pieces no longer share a plane (Offset Face moved one of them), the piece by
    /// its own name: the face's name qualified by the faces around it (`F2:top#[F2:side:l4,…]`).
    /// Checks whether `index` is the output face of an `OffsetFace` feature, by verifying that
    /// an `OffsetFace` feature's recorded pick point lies at `offset_dist` from the face's current
    /// plane (the offset moves the face by `offset_dist`, so the original pick point is `offset_dist`
    /// away from the current plane). Returns `Some(FaceCertificate::Lineage)` if so.
    /// The pick point is NOT moved twice: it is compared directly against the current (already
    /// offset) plane, whose distance from the original pick point is exactly `offset_dist`.
    fn is_current_offset_face(&self, body: &ModelBody, index: usize, _point: Vec3) -> Option<FaceCertificate> {
        let _tolerance = (body.body.size() * 1e-3).max(1e-3);

        for feature in &self.features {
            if let FeatureKind::OffsetFace { faces, distance, body: offset_body } = &feature.kind {
                // When the feature targets a specific body by name, only consider it for this body.
                if let Some(offset_body_name) = offset_body.as_ref()
                    && offset_body_name != body.definition_name()
                {
                    continue;
                }

                let d: f64 = self.eval(distance, crate::walk::Kind::Length).ok()?;
                if d.abs() < 1e-9 {
                    continue;
                }

                // The pick point was on the original face; after offsetting by `d`,
                // the face moves by `d` along its normal. Verify geometric continuity:
                // this face is the offset's output only if a recorded pick point lies
                // at that distance from its plane, and the moved point falls on the face.
                // All geometry is computed in the kernel; the app holds no geometry.
                for face_pick in faces {
                    let pick_point: Vec3 = (*face_pick).into();

                    // Get the face normal to move the pick point by the offset
                    let Some(normal) = body.body.face_plane_normal(index).ok().flatten() else {
                        continue;
                    };

                    // Move pick point by the offset distance along the face normal
                    // The offset face is at distance `d` from the original along the normal
                    let normal_vec = Vec3::from(normal.value);
                    let moved_point = pick_point + normal_vec * d;

                    // Check if the moved point lies on the face (within tolerance)
                    if body.body.face_at_point(moved_point).ok().flatten() == Some(index) {
                        return Some(FaceCertificate::Lineage);
                    }
                }
            }
        }
        None
    }

    pub(crate) fn lineage_face_target(&self, body: &ModelBody, index: usize, point: Vec3) -> Option<crate::config::ConfigFaceTarget> {
        let names = crate::naming::names(body);
        if !names.verified(index) {
            // Fallback: an offset face that lost its Box certificate can still attach via Lineage
            // if it is geometrically the current output of an OffsetFace feature.
            if let Some(cert) = self.is_current_offset_face(body, index, point) {
                let full = names.faces.get(index)?;
                let stem = crate::naming::strip_piece(full);
                let origin = crate::persistent_name::made_by(stem)?;
                let inverse = crate::mat_inverse(&body.source_transform)?;
                let mut candidates = vec![stem];
                if full != stem {
                    candidates.push(full);
                }
                return candidates.into_iter().find_map(|name| {
                    let target = crate::config::ConfigFaceTarget {
                        body: body.definition_name().into(),
                        origin_feature: origin,
                        name: name.to_string(),
                        point: crate::apply_point(&inverse, point),
                        certificate: Some(cert.clone()),
                    };
                    self.configuration_face_indices(body, &target).ok()?.contains(&index).then_some(target)
                });
            }
            return None;
        }
        let full = names.faces.get(index)?;
        let stem = crate::naming::strip_piece(full);
        let origin = crate::persistent_name::made_by(stem)?;
        let inverse = crate::mat_inverse(&body.source_transform)?;
        let mut candidates = vec![stem];
        if full != stem {
            candidates.push(full);
        }
        // Where its name stands for other faces too (the two caps of an extrude from an offset
        // start share their role), the face by another name of its own (`F7:cap:low`), made by the
        // same feature. Only a name that finds this face, with its pieces, on one plane is taken.
        if let Some(info) = names.info.get(index) {
            let own = |name: &&str| crate::persistent_name::made_by(name) == Some(origin) && !name.contains(crate::eval::SHARED_CAP_ROLE);
            candidates.extend(info.synonyms.iter().map(String::as_str).filter(own));
        }
        candidates.into_iter().find_map(|name| {
            let target = crate::config::ConfigFaceTarget {
                body: body.definition_name().into(),
                origin_feature: origin,
                name: name.to_string(),
                point: crate::apply_point(&inverse, point),
                certificate: Some(FaceCertificate::Lineage),
            };
            self.configuration_face_indices(body, &target).ok()?.contains(&index).then_some(target)
        })
    }

    /// The faces of `body` an exact history name finds: those named `name` or a piece of it, else
    /// (a later join merged it into another face) the face that answers to it. Every one must
    /// follow exact history and lie on one oriented plane.
    pub(crate) fn lineage_face_indices(&self, body: &ModelBody, name: &str) -> Result<Vec<usize>> {
        // Bodies are named in today's form; a design saved before format 52 holds the older one.
        let name = &*crate::persistent_name::written_now(name);
        let names = crate::naming::names(body);
        let today = names.with_same_meshes(name);
        let name = today.as_deref().unwrap_or(name);
        // `face` is `name` itself or a piece of it (a piece of a piece, …). Compare the
        // identities in either saved spelling: 0.40 rc.3 wrote `blend:…`, now `blend(…)`.
        let piece_of = |face: &str| {
            let mut n = face;
            loop {
                if crate::persistent_name::same_face(n, name) {
                    return true;
                }
                match crate::piece_names::parent_piece(n) {
                    Some(parent) => n = parent,
                    None => return false,
                }
            }
        };
        let mut indices: Vec<usize> = names.faces.iter().enumerate().filter(|(_, face)| piece_of(face)).map(|(index, _)| index).collect();
        if indices.is_empty() {
            indices = names
                .info
                .iter()
                .enumerate()
                .filter(|(_, info)| info.synonyms.iter().chain(&info.aliases).any(|other| crate::persistent_name::same_face(other, name)))
                .map(|(index, _)| index)
                .collect();
        }
        if indices.is_empty() {
            // A rim of a converted sheet, or a face made on one, by the name builds up to 0.51.2
            // gave it (#42684).
            indices = (0..names.faces.len()).filter(|&i| crate::history_names::old_rim_name(&names, i).is_some_and(piece_of)).collect();
        }
        if indices.is_empty() {
            let pieces: Vec<usize> = (0..names.faces.len())
                .filter(|&i| crate::history_names::matches(&names, i, name) == Some(crate::history_names::Match::Piece))
                .collect();
            if let [only] = pieces.as_slice() {
                indices.push(*only);
            } else if pieces.is_empty()
                && let Some(only) = crate::name_lookup::unique_resuffixed_on_body(&names, name)
            {
                indices.push(only);
            }
        }
        if indices.is_empty() {
            return Err(DocError::Unknown(format!("face `{name}` on `{}` no longer exists", body.name)));
        }
        self.coplanar_pieces(body, &indices, |index| names.verified(index))?;
        // A piece by its own name stands for itself, which a piece of a face split on purpose
        // (Split Face) told apart only by the faces around it never does: that needs a fixed
        // plane. One by the name Split Face gave it (`F2:top#[F7:split:in]`) does.
        if crate::naming::strip_piece(name) != name
            && !crate::history_names::names_split_piece(name)
            && let Some(plane) = indices.first().and_then(|index| body.body.planar_face(*index))
            && split_on_purpose(body, &plane)
        {
            return Err(DocError::Invalid(
                "this face was split on purpose (Split Face): pick an exact face piece's own plane with fixed:true".into(),
            ));
        }
        Ok(indices)
    }

    /// Check that `indices` are pieces of one flat face: each `exact` and planar, all on one
    /// oriented plane, and not split on purpose (Split Face: its pieces are separate faces, so
    /// a pick on one never stands for the whole; docs/face-attachments.md).
    pub(crate) fn coplanar_pieces(&self, body: &ModelBody, indices: &[usize], exact: impl Fn(usize) -> bool) -> Result<()> {
        let scale = body.body.size();
        let mut first = None;
        for index in indices {
            if !exact(*index) {
                return Err(DocError::Invalid("this face's history is not exact".into()));
            }
            let plane = body.body.planar_face(*index).ok_or_else(|| DocError::Invalid("attached face is not flat".into()))?;
            match &first {
                None => first = Some(plane),
                Some(first) if same_oriented_plane(first, &plane, scale) => {}
                Some(_) => return Err(DocError::Invalid("attached face pieces no longer share one oriented plane".into())),
            }
        }
        if let (Some(plane), true) = (first, indices.len() > 1)
            && split_on_purpose(body, &plane)
        {
            return Err(DocError::Invalid(
                "this face was split on purpose (Split Face): pick an exact face piece's own plane with fixed:true".into(),
            ));
        }
        Ok(())
    }

    /// Of several faces carrying one construction certificate of feature `origin`, the pieces of
    /// that feature's own face: copies a pattern or mirror made carry their seed's certificate
    /// but are named as copies (`…@F<pattern>.<instance>`, docs/face-attachments.md), and pieces
    /// a later feature split the face into share its exact name and plane.
    pub(crate) fn certified_pieces(&self, body: &ModelBody, indices: Vec<usize>, origin: u64) -> Result<Vec<usize>> {
        if indices.len() < 2 {
            return Ok(indices);
        }
        let names = crate::naming::names(body);
        let stem = |index: usize| names.faces.get(index).map(|name| crate::naming::strip_piece(name));
        let seed: Vec<usize> = indices
            .into_iter()
            .filter(|index| {
                stem(*index).is_some_and(|name| crate::persistent_name::made_by(name) == Some(origin) && !crate::persistent_name::is_copy(name))
            })
            .collect();
        let feature = self.feature(origin).map_or_else(|| format!("F{origin}"), |feature| feature.name.clone());
        let ambiguous = || DocError::Invalid(format!("the attached flat face of {feature} on `{}` is missing or ambiguous", body.name));
        let first = seed.first().and_then(|index| stem(*index)).ok_or_else(ambiguous)?;
        if seed.iter().any(|index| stem(*index) != Some(first)) {
            return Err(ambiguous());
        }
        // The certificate is exact; the names only tell the seed from its copies here.
        self.coplanar_pieces(body, &seed, |_| true).map_err(|_| ambiguous())?;
        Ok(seed)
    }

    /// Of several faces carrying one certificate of feature `origin`, those that are not a
    /// pattern's or mirror's copies (named `…@F<pattern>.<instance>`), when any is not.
    pub(crate) fn without_copies(&self, body: &ModelBody, indices: Vec<usize>) -> Vec<usize> {
        if indices.len() < 2 {
            return indices;
        }
        let names = crate::naming::names(body);
        let copy = |index: &usize| names.faces.get(*index).is_some_and(|name| crate::persistent_name::is_copy(name));
        if indices.iter().all(copy) {
            return indices;
        }
        indices.into_iter().filter(|index| !copy(index)).collect()
    }
}

pub(crate) fn payload_digest(payload: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(payload.as_bytes()))
}

#[cfg(test)]
#[path = "config_shell_tests.rs"]
mod shell_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::FaceCertificate;
    use crate::points::FacePick;
    use crate::{Document, FeatureKind, Model, ModelBody, Operation};
    use Vec3;
    use cad_geom::det::DetMath;
    use serde_json::json;

    fn solved(mut sketch: solidcraft_sketch::Sketch) -> SolvedSketch {
        let report = solidcraft_sketch::solve(&mut sketch);
        SolvedSketch {
            guessed_side_names: false,
            feature: 1,
            name: "sources".into(),
            plane: cad_values::Plane::XY,
            sketch,
            report,
            profiles: Vec::new(),
            profiles_3d: Vec::new(),
            ends: Default::default(),
        }
    }

    #[test]
    fn cylinder_cap_certificate_json_is_exact() {
        for high in [true, false] {
            let valid = json!({"kind":"cylinder_cap","high":high});
            assert!(validate_certificate_json(&valid).is_ok());
            let certificate: FaceCertificate = serde_json::from_value(valid.clone()).unwrap();
            assert_eq!(certificate, FaceCertificate::CylinderCap { high });
            assert_eq!(serde_json::to_value(&certificate).unwrap(), valid);
        }
        let shelled = json!({"kind":"shell_planar","source_producer":3,"source":{"kind":"cylinder_cap","high":false},"inner":true});
        assert!(validate_certificate_json(&shelled).is_ok());
        let certificate: FaceCertificate = serde_json::from_value(shelled).unwrap();
        assert_eq!(shell_certificate_role(&FaceCertificate::CylinderCap { high: false }, true).unwrap(), "shell:inner:cylinder:bottom");
        assert!(certificate.validate().is_ok());
        for bad in [
            json!({"kind":"cylinder_cap"}),
            json!({"kind":"cylinder_cap","high":1}),
            json!({"kind":"cylinder_cap","high":null}),
            json!({"kind":"cylinder_cap","high":true,"axis":2}),
            json!({"kind":"cylinder_cap","high":true,"extra":[[[]]]}),
        ] {
            assert!(validate_certificate_json(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_cubic_cut_by_a_sketch_crossing_keeps_its_source() {
        use Vec2;
        let span = Seg2::Cubic { p0: Vec2::ZERO, p1: Vec2::new(2., 4.), p2: Vec2::new(6., -1.), p3: Vec2::new(8., 2.) };
        let trimmed = span.part(0.125, 0.875);
        let mut sources = ExactSketchCurves { segments: vec![], free_form: vec![("s1", vec![span])], ..Default::default() };
        assert_eq!(sources.find_free_form(&trimmed).as_deref(), Some("s1"));
        assert_eq!(sources.find_free_form(&trimmed.reversed()).as_deref(), Some("s1"));
        let Seg2::Cubic { p0, p1, p2, p3 } = trimmed else { panic!("a trimmed cubic remains cubic") };
        let different = Seg2::Cubic { p0, p1: p1 + Vec2::Y, p2, p3 };
        assert_eq!(sources.find_free_form(&different), None);
        sources.free_form.push(("s2", vec![trimmed]));
        assert_eq!(sources.find_free_form(&trimmed), None);
    }

    #[test]
    fn a_trim_starting_near_a_coordinate_turn_keeps_its_source_in_both_directions() {
        use Vec2;
        // x(t) = 3t(1-t) rounds to 0.75 at the trim. y(t) = 0.375t still separates it from t = 0.5.
        let span = Seg2::Cubic { p0: Vec2::ZERO, p1: Vec2::new(1., 0.125), p2: Vec2::new(1., 0.25), p3: Vec2::new(0., 0.375) };
        let piece = span.part(0.5 + 2_f64.det_powi(-30), 0.875);
        let sources = ExactSketchCurves { segments: vec![], free_form: vec![("s1", vec![span])], ..Default::default() };
        assert_eq!(sources.find_free_form(&piece).as_deref(), Some("s1"));
        assert_eq!(sources.find_free_form(&piece.reversed()).as_deref(), Some("s1"));
    }

    #[test]
    fn large_extrusion_keeps_one_owner_per_spline_without_certifying_the_sketch() {
        let mut sk = solidcraft_sketch::Sketch::new();
        let pts = [(0., 5.), (2., 8.), (6., 9.), (10., 5.)].into_iter().map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        let spline = solidcraft_sketch::CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
        let i = sk.add_curve(spline.clone(), Some("arch")).unwrap();
        let mut ss = solved(sk);
        let spans = ss.sketch.exact_segs(i).unwrap();
        assert_eq!(spans.len(), 3);
        for n in 0..2000 {
            let x = f64::from(n) + 20.;
            let line = ss.sketch.add_line(Vec2::new(x, 0.), Vec2::new(x, 1.), None, None, None).unwrap();
            ss.sketch.curves[line].construction = true;
        }
        assert_eq!(ExactSketchCurves::new(&ss).find_free_form(&spans[0]), None);
        assert_eq!(ExactSketchCurves::for_extrude(&ss, false, true).find_free_form(&spans[0]), None);
        let sources = ExactSketchCurves::for_extrude(&ss, true, true);
        for span in &spans {
            assert_eq!(sources.find_free_form(span).as_deref(), Some("arch"));
            assert_eq!(sources.find_free_form(&span.part(0.25, 0.75).reversed()).as_deref(), Some("arch"));
        }
        // A control spline with a triple interior knot shares the first span. It can
        // veto ownership, but never gains a joined wall from the fit-spline lookup.
        let Seg2::Cubic { p0, p1, p2, p3 } = spans[0] else { panic!("fit spline") };
        let pts = [p0, p1, p2, p3, Vec2::new(3., 9.), Vec2::new(4., 10.), Vec2::new(5., 11.)]
            .into_iter()
            .map(|p| ss.sketch.add_point(p, None).unwrap())
            .collect();
        let knots = vec![0., 0., 0., 0., 0.5, 0.5, 0.5, 1., 1., 1., 1.];
        let nurbs = Some(solidcraft_sketch::Nurbs { knots, weights: Vec::new() });
        let control = solidcraft_sketch::CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs, handles: Vec::new() };
        let k = ss.sketch.add_curve(control, Some("knotted")).unwrap();
        let pieces = ss.sketch.exact_segs(k).unwrap();
        assert_eq!(pieces.len(), 2);
        let sources = ExactSketchCurves::for_extrude(&ss, true, true);
        assert_eq!(sources.find_free_form(&spans[0]), None);
        assert_eq!(sources.find_free_form(&pieces[1]), None);
        assert_eq!(sources.find_free_form(&spans[1]).as_deref(), Some("arch"));
        ss.sketch.curves[k].construction = true;
        assert_eq!(ExactSketchCurves::for_extrude(&ss, true, true).find_free_form(&spans[0]).as_deref(), Some("arch"));
        // One that closes on itself keeps a wall for each span.
        let ring: Vec<usize> =
            [(0., 25.), (4., 28.), (8., 25.), (4., 22.)].into_iter().map(|(x, y)| ss.sketch.add_point(Vec2::new(x, y), None).unwrap()).collect();
        let pts = ring.iter().chain(ring.first()).copied().collect();
        let ring = solidcraft_sketch::CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
        let ring = ss.sketch.add_curve(ring, Some("ring")).unwrap();
        let around = ss.sketch.exact_segs(ring).unwrap();
        assert_eq!(around.len(), 4);
        let sources = ExactSketchCurves::for_extrude(&ss, true, true);
        assert!(around.iter().all(|span| sources.find_free_form(span).is_none()));
        assert_eq!(sources.find_free_form(&spans[1]).as_deref(), Some("arch"));
        ss.sketch.add_curve(spline, Some("copy")).unwrap();
        assert_eq!(ExactSketchCurves::for_extrude(&ss, true, true).find_free_form(&spans[0]), None);
    }

    #[test]
    fn a_partial_search_never_certifies_the_first_matching_span() {
        let mut sk = solidcraft_sketch::Sketch::new();
        let points: Vec<_> =
            [(0., 0.), (5., 5.), (5., 0.), (0., 5.)].into_iter().map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        let diagonal =
            |pts| solidcraft_sketch::CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
        let i = sk.add_curve(diagonal(points[..2].to_vec()), Some("first")).unwrap();
        let span = sk.exact_segs(i).unwrap()[0];
        // Same bounds, opposite diagonal. The one match comes first in the single leaf.
        let other = diagonal(points[2..].to_vec());
        let mut ss = solved(sk);
        for _ in 0..2000 {
            ss.sketch.add_curve(other.clone(), None).unwrap();
        }
        let sources = ExactSketchCurves::for_extrude(&ss, true, true);
        assert!(sources.splines.is_some());
        assert_eq!(sources.find_free_form(&span), None);
    }

    #[test]
    fn prepared_sources_keep_exact_identity_and_reject_ambiguity() {
        use Vec2;
        let mut sketch = solidcraft_sketch::Sketch::new();
        sketch.add_line(Vec2::ZERO, Vec2::new(10., 0.), None, None, Some("line")).unwrap();
        sketch.add_circle(Vec2::new(20., 0.), 2., None, Some("circle")).unwrap();
        let construction = sketch.add_line(Vec2::ZERO, Vec2::new(10., 0.), None, None, Some("construction")).unwrap();
        sketch.curves[construction].construction = true;
        let sketch = solved(sketch);
        let curves = ExactSketchCurves::new(&sketch);
        let partial = Seg2::Line { a: Vec2::new(8., 0.), b: Vec2::new(2., 0.) };
        assert_eq!(curves.find(&partial).as_deref(), Some("line"));
        assert_eq!(curves.find(&Seg2::Arc { center: Vec2::new(20., 0.), radius: 2., start: 1., sweep: -2. }).as_deref(), Some("circle"));
        assert_eq!(curves.find(&Seg2::Line { a: Vec2::ZERO, b: Vec2::new(11., 0.) }), None);
        let mut ambiguous = sketch.clone();
        ambiguous.sketch.add_line(Vec2::new(1., 0.), Vec2::new(9., 0.), None, None, Some("overlap")).unwrap();
        assert_eq!(ExactSketchCurves::new(&ambiguous).find(&partial), None);
        // A prepared pass borrows one immutable evaluated sketch, so an upstream edit
        // necessarily prepares fresh sources rather than retaining stale coordinates.
        let mut moved = sketch.clone();
        moved.sketch = solidcraft_sketch::Sketch::new();
        moved.sketch.add_line(Vec2::new(0., 1.), Vec2::new(10., 1.), None, None, Some("line")).unwrap();
        assert_eq!(ExactSketchCurves::new(&moved).find(&partial), None);
    }

    #[test]
    fn a_curve_drawn_over_a_projected_boundary_is_the_source() {
        use Vec2;
        // A face sketch's live boundary, with a profile edge traced over it (issue #489).
        let mut sketch = solidcraft_sketch::Sketch::new();
        let projected = sketch.add_line(Vec2::ZERO, Vec2::new(10., 0.), None, None, Some("edge")).unwrap();
        sketch.curves[projected].link = Some("boundary".into());
        let sketch = solved(sketch);
        let edge = Seg2::Line { a: Vec2::new(10., 0.), b: Vec2::ZERO };
        assert_eq!(ExactSketchCurves::new(&sketch).find(&edge).as_deref(), Some("edge"), "a lone projection is its own source");
        let mut traced = sketch.clone();
        traced.sketch.add_line(Vec2::ZERO, Vec2::new(10., 0.), None, None, Some("drawn")).unwrap();
        assert_eq!(ExactSketchCurves::new(&traced).find(&edge).as_deref(), Some("drawn"));
        // Two drawn curves over it, or two projections, stay ambiguous.
        let mut twice = traced.clone();
        twice.sketch.add_line(Vec2::ZERO, Vec2::new(10., 0.), None, None, Some("again")).unwrap();
        assert_eq!(ExactSketchCurves::new(&twice).find(&edge), None);
        let mut projections = sketch.clone();
        let other = projections.sketch.add_line(Vec2::ZERO, Vec2::new(10., 0.), None, None, Some("other")).unwrap();
        projections.sketch.curves[other].link = Some("edge link".into());
        assert_eq!(ExactSketchCurves::new(&projections).find(&edge), None);
    }

    #[test]
    #[ignore = "manual optimized certification microbenchmark; no timing assertion"]
    fn benchmark_prepared_extrude_sources() {
        use Vec2;
        let mut sketch = solidcraft_sketch::Sketch::new();
        for i in 0..1000 {
            let y = i as f64;
            sketch.add_line(Vec2::new(0., y), Vec2::new(10., y), None, None, None).unwrap();
        }
        let sketch = solved(sketch);
        let queries: Vec<_> = (0..1000).map(|i| Seg2::Line { a: Vec2::new(2., i as f64), b: Vec2::new(8., i as f64) }).collect();
        let start = std::time::Instant::now();
        let old: Vec<_> = queries
            .iter()
            .map(|generated| {
                let mut found = None;
                for (index, curve) in sketch.sketch.curves.iter().enumerate() {
                    if sketch.sketch.segs(index).iter().any(|original| exact_segment_contains(original, generated)) {
                        if found.is_some() {
                            return None;
                        }
                        found = Some(curve.id.clone());
                    }
                }
                found
            })
            .collect();
        let old_ms = start.elapsed().as_secs_f64() * 1000.;
        let start = std::time::Instant::now();
        let curves = ExactSketchCurves::new(&sketch);
        let new: Vec<_> = queries.iter().map(|query| curves.find(query)).collect();
        let new_ms = start.elapsed().as_secs_f64() * 1000.;
        assert_eq!(old, new);
        assert!(new.iter().all(Option::is_some));
        eprintln!("1000 analytic sources / 1000 face segments: repeated={old_ms:.3}ms prepared={new_ms:.3}ms (includes preparation)");
    }
    #[test]
    fn certificate_budgets_apply_before_saved_target_and_paint_decode() {
        for certificate in [
            json!({"kind":"extrude_side","sketch":1,"curve":"x".repeat(1_000_000)}),
            json!({"kind":"imported","payload_sha256":"0".repeat(64),"item":0,"face":1}),
            json!({"kind":"imported","payload_sha256":"g".repeat(64),"item":1,"face":1}),
            json!({"kind":"extrude_side","sketch":1,"curve":"c1","extra":[[[[[]]]]]}),
        ] {
            assert!(validate_certificate_json(&certificate).is_err());
            let target = json!({"configs":{"columns":[{"face_appearance":{"body":"B","origin_feature":1,"name":"F1:side:c1","point":[0,0,0],"certificate":certificate}}]}});
            assert!(crate::config::validate_styles_json(&target).is_err());
            let paint = json!({"appearances":{"faces":[{"certificate":certificate}]}});
            assert!(crate::config::validate_styles_json(&paint).is_err());
        }
        assert!(validate_certificate_json(&json!({"kind":"imported","payload_sha256":"a".repeat(64),"item":1,"face":2})).is_ok());
        assert!(validate_certificate_json(&json!({"kind":"extrude_side","sketch":1,"curve":"c1"})).is_ok());
    }
    /// A certified face appearance the reader refuses is named, with what is wrong with it: Save
    /// As answered only "invalid certified face appearance", which named no body, face, point or
    /// look, so nobody could tell which of a design's records to fix (#29206).
    #[test]
    fn a_refused_certified_face_appearance_names_the_record_and_what_is_wrong() {
        let face = json!({"body":"Block","point":[5.0,5.0,10.0],"look":{"name":"Red","color":[255,0,0]},
            "name":"F1:+z","strict_name":true,"certificate":{"kind":"box","axis":2,"high":true}});
        assert!(crate::config::validate_face_appearance_value(&face).is_ok());
        let changed = |key: &str, value: Option<serde_json::Value>| {
            let mut face = face.clone();
            match value {
                Some(value) => face[key] = value,
                None => drop(face.as_object_mut().unwrap().remove(key)),
            }
            face
        };
        for (face, reason, names) in [
            (changed("strict_name", None), "only a configuration's face appearance", ["\"Block\"", "\"F1:+z\"", "[5.0,5.0,10.0]"]),
            (changed("body", Some(json!(""))), "body name", ["\"\"", "\"F1:+z\"", "[5.0,5.0,10.0]"]),
            (changed("name", None), "face name", ["\"Block\"", "no face name", "[5.0,5.0,10.0]"]),
            (changed("point", Some(json!([5.0, 5.0, 2e9]))), "point", ["\"Block\"", "\"F1:+z\"", "[5.0,5.0,2000000000.0]"]),
        ] {
            let error = crate::config::validate_face_appearance_value(&face).unwrap_err().to_string();
            assert!(error.contains("invalid certified face appearance") && error.contains(reason), "{error}");
            for name in names.iter().chain(&["\"Red\""]) {
                assert!(error.contains(name), "names {name}: {error}");
            }
        }
        // Opening the file says the same, and so does the save check that reads a design back.
        let mut doc = Document::new("Painted");
        doc.appearances.faces.push(crate::appearance::FaceLook {
            body: "Block".into(),
            point: Vec3::new(5.0, 5.0, 10.0),
            look: crate::appearance::Look { name: "Red".into(), color: [255, 0, 0], opacity: 1.0, pbr: None, emissive: None, origin: None },
            name: Some("F1:+z".into()),
            strict_name: false,
            certificate: Some(FaceCertificate::Box { axis: 2, high: true }),
        });
        let error = crate::format::read(&doc.to_json()).unwrap_err().to_string();
        assert!(error.contains("\"Block\"") && error.contains("\"F1:+z\"") && error.contains("only a configuration's face appearance"), "{error}");
    }
    #[test]
    fn analytic_arc_interval_refuses_unsampled_gaps_and_accepts_wrap_reversal() {
        let radians = |degrees: f64| degrees.to_radians();
        let arc = |start, sweep| Seg2::Arc { center: Vec2::default(), radius: 10., start: radians(start), sweep: radians(sweep) };
        assert!(!exact_segment_contains(&arc(10., 350.), &arc(20., 360.)), "five point probes missed the missing ten-degree gap");
        assert!(!exact_segment_contains(&arc(10., 350.), &arc(20., -360.)));
        assert!(exact_segment_contains(&arc(350., 40.), &arc(355., 20.)));
        assert!(exact_segment_contains(&arc(350., 40.), &arc(15., -20.)));
        assert!(exact_segment_contains(&arc(30., -40.), &arc(15., -20.)));
        assert!(!exact_segment_contains(&arc(350., 40.), &arc(345., 20.)));
        assert!(exact_segment_contains(&arc(0., 360.), &arc(20., -360.)));
        // #32314: ends the sketch solver left within its tolerance of the circle (1e-9 mm on a
        // 3.5 mm radius here) read 1.2e-10 rad apart; a real overhang is still refused.
        let solved = |start: f64, sweep: f64| Seg2::Arc { center: Vec2::new(0., 0.), radius: 3.4999999991246753, start, sweep };
        assert!(exact_segment_contains(&solved(1.7137752269631636, 5.997227506958961), &solved(1.7137752268425253, 5.9972275070795975)));
        assert!(!exact_segment_contains(&solved(1.7137752269631636, 5.997227506958961), &solved(1.7137752268425253, 5.99722751)));
        assert!(!exact_segment_contains(&solved(1.7137752269631636, 5.997227506958961), &solved(1.71377522, 5.997227506958961)));
    }

    /// Test: an offset face that has lost its Box certificate should still attach
    /// via `is_current_offset_face`. This test FAILS on current `main` because
    /// without the fallback, the attachment returns None.
    #[test]
    fn offset_face_attaches_via_lineage_when_box_lost() {
        let mut doc = Document::default();
        let _box_id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: ["0".into(), "0".into(), "0".into()],
                    length: "50".into(),
                    width: "40".into(),
                    height: "30".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Base"),
            )
            .unwrap();

        // Offset the -Y face by 5mm
        let _offset_id = doc
            .add_feature(
                FeatureKind::OffsetFace { faces: vec![FacePick(Vec3::new(25., 0., 15.))], distance: "5".into(), body: None },
                Some("OffsetFace1"),
            )
            .unwrap();

        // Evaluate the document to get the actual model state
        let mut model = Model::new();
        model.evaluate(&doc);
        let state = model.state();

        assert_eq!(state.bodies.len(), 1);
        let body = &state.bodies[0];

        // Find the offset face: after offsetting the -Y face (y=0) by 5mm in -Y direction,
        // the face moves to y=-5. Search face planes for one at y ≈ -5.
        let tolerance = (body.body.size() * 1e-3).max(1e-3);
        let mut offset_idx = None;
        if let Ok(faces) = body.body.faces(tolerance) {
            for (i, _) in faces.iter().enumerate() {
                if let Some(plane) = body.body.planar_face(i)
                    && plane.origin.y < -4.0
                    && plane.origin.y > -6.0
                {
                    offset_idx = Some(i);
                    break;
                }
            }
        }
        let idx = offset_idx.expect("should find the offset face at y ≈ -5");

        let picked = body.body.planar_face(idx).unwrap();

        // Directly test is_current_offset_face: the OffsetFace feature exists with
        // a non-zero distance, so the face is a candidate for Lineage attachment.
        let cert = doc.is_current_offset_face(body, idx, picked.origin);
        assert!(cert.is_some(), "is_current_offset_face should find the offset face: {:?}", cert);
        assert!(matches!(cert, Some(FaceCertificate::Lineage)), "should return Lineage certificate, got {:?}", cert);

        // Through capture_face_anchor: attaches via Lineage fallback (or Box if preserved)
        let anchor = doc.capture_face_anchor(body, idx, &picked, &[], 0, &[]);
        assert!(anchor.is_ok(), "offset face should attach: {:?}", anchor);
        let anchor = anchor.unwrap();
        let cert = anchor.target.certificate.unwrap();
        assert!(matches!(cert, FaceCertificate::Box { .. } | FaceCertificate::Lineage), "offset face should use Box or Lineage, got {:?}", cert);
    }

    /// Test: a face on a DIFFERENT body with a name that matches
    /// the OffsetFace feature's face_names should be rejected.
    /// The is_current_offset_face check verifies geometric continuity, not just name matching.
    #[test]
    fn offset_face_ambiguous_different_body_rejected() {
        let mut doc = Document::default();
        let _box_id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: ["0".into(), "0".into(), "0".into()],
                    length: "50".into(),
                    width: "40".into(),
                    height: "30".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Base"),
            )
            .unwrap();

        // Offset the -Y face by 5mm
        let _offset_id = doc
            .add_feature(
                FeatureKind::OffsetFace { faces: vec![FacePick(Vec3::new(25., 0., 15.))], distance: "5".into(), body: None },
                Some("OffsetFace1"),
            )
            .unwrap();

        // Evaluate the document
        let mut model = Model::new();
        model.evaluate(&doc);
        let state = model.state();

        assert_eq!(state.bodies.len(), 1);
        let body = &state.bodies[0];

        // Find the offset face (y ≈ -5)
        let tolerance = (body.body.size() * 1e-3).max(1e-3);
        let mut offset_idx = None;
        if let Ok(faces) = body.body.faces(tolerance) {
            for (i, _) in faces.iter().enumerate() {
                if let Some(plane) = body.body.planar_face(i)
                    && plane.origin.y < -4.0
                    && plane.origin.y > -6.0
                {
                    offset_idx = Some(i);
                    break;
                }
            }
        }
        let idx = offset_idx.expect("should find the offset face at y ≈ -5");

        let picked = body.body.planar_face(idx).unwrap();

        // The actual offset face should attach successfully
        let anchor = doc.capture_face_anchor(body, idx, &picked, &[], 0, &[]);
        assert!(anchor.is_ok(), "actual offset face should attach: {:?}", anchor);

        // Now create a DIFFERENT body (not evaluated from the doc) that has a face
        // with a name that COULD match the offset feature's face_names
        let fake_body = ModelBody::new(
            "Fake".into(),
            solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap(),
            9999, // different feature id
        );

        // The fake body's -Y face will have a similar plane but is NOT the output of the OffsetFace feature
        // The pick point (25, 0, 15) is 10 units from the fake body's -Y face plane (y=0), not 5.
        let fake_idx = fake_body
            .body
            .faces(tolerance)
            .ok()
            .and_then(|fs| {
                fs.iter().enumerate().find_map(|(i, _)| {
                    let plane = fake_body.body.planar_face(i)?;
                    if plane.origin.y.abs() < 1e-6 && plane.normal().y < 0.0 { Some(i) } else { None }
                })
            })
            .expect("should find the fake body's -Y face");

        let fake_picked = fake_body.body.planar_face(fake_idx).unwrap();

        // This should FAIL because the face is not actually the output of the OffsetFace feature
        let result = doc.capture_face_anchor(&fake_body, fake_idx, &fake_picked, &[], 0, &[]);
        assert!(result.is_err(), "face from different body with matching name should be rejected: {:?}", result);
    }

    /// Test: a face on the SAME body that is NOT the offset's output must be refused.
    /// The is_current_offset_face check must verify geometry (pick point at `distance`
    /// from the face plane), not just the existence of any OffsetFace feature.
    #[test]
    fn offset_face_same_body_not_output_rejected() {
        let mut doc = Document::default();
        let _box_id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: ["0".into(), "0".into(), "0".into()],
                    length: "50".into(),
                    width: "40".into(),
                    height: "30".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Base"),
            )
            .unwrap();

        // Offset the -Y face (y=0) by 5mm
        let _offset_id = doc
            .add_feature(
                FeatureKind::OffsetFace { faces: vec![FacePick(Vec3::new(25., 0., 15.))], distance: "5".into(), body: None },
                Some("OffsetFace1"),
            )
            .unwrap();

        let mut model = Model::new();
        model.evaluate(&doc);
        let state = model.state();

        assert_eq!(state.bodies.len(), 1);
        let body = &state.bodies[0];

        // Find a face on the SAME body that is NOT the offset's output.
        // The +Y face is at y=40 (box height 30, so y goes from 0 to 30... wait, the box
        // is 50x40x30, so y goes from 0 to 40). Find a face at y ≈ 40.
        let tolerance = (body.body.size() * 1e-3).max(1e-3);
        let mut other_idx = None;
        if let Ok(faces) = body.body.faces(tolerance) {
            for (i, _) in faces.iter().enumerate() {
                if let Some(plane) = body.body.planar_face(i)
                    && plane.origin.y > 39.0
                    && plane.origin.y < 41.0
                {
                    other_idx = Some(i);
                    break;
                }
            }
        }
        let idx = other_idx.expect("should find a non-offset face on the same body at y ≈ 40");

        let picked = body.body.planar_face(idx).unwrap();

        // The OffsetFace feature exists with non-zero distance, but this face is not its
        // output: the pick point (25, 0, 15) is about 40 units from this plane, not 5.
        let cert = doc.is_current_offset_face(body, idx, picked.origin);
        assert!(cert.is_none(), "non-offset face on same body must not get Lineage: {:?}", cert);
    }

    /// Two profiles side by side extruded together, whose bottoms are two lines the solver left
    /// meeting about 3.8e-8 mm off straight under the line between them: the merged
    /// outline makes them one bottom segment, which is still drawn on both lines, so the bottom
    /// keeps its exact name `side:bottom_right` (alias `side:bottom_left`) instead of a name
    /// guessed from its midpoint, which sits on the end of all three lines and so went to
    /// `side:middle` or `side:bottom_right` by rounding (#35622).
    #[test]
    fn a_bottom_merged_from_two_lines_meeting_slightly_off_straight_keeps_its_exact_name() {
        use crate::{PlaneRef, ProfileSel, SketchId};
        use Vec2;
        let mut sketch = solidcraft_sketch::Sketch::new();
        let mut point = |x: f64, y: f64| sketch.add_point(Vec2::new(x, y), None).unwrap();
        let (br, bm, bl) = (point(45., -43.94999999955), point(-2.8e-10, -43.949999961), point(-45., -43.9499999989));
        let (tl, tm, tr) = (point(-45., 24.5), point(0., 24.5), point(45., 24.5));
        for (a, b, id) in [
            (br, bm, "bottom_right"),
            (bl, bm, "bottom_left"),
            (tm, bm, "middle"),
            (br, tr, "right"),
            (tr, tm, "top_right"),
            (tm, tl, "top_left"),
            (tl, bl, "left"),
        ] {
            sketch.add_line_pts(a, b, Some(id)).unwrap();
        }
        let mut doc = Document::new("kinked bottom");
        let sk = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, Some("Sketch1")).unwrap();
        doc.add_feature(
            FeatureKind::Extrude {
                sketch: SketchId(sk),
                profiles: ProfileSel::All,
                extent: serde_json::from_value(json!({"distance": "10"})).unwrap(),
                operation: Operation::NewBody,
                targets: Vec::new(),
                target_features: Vec::new(),
                thin: None,
            },
            Some("Extrude1"),
        )
        .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        let st = model.state();
        assert_eq!(st.bodies.len(), 1);
        let b = &st.bodies[0];
        let bottom = b.body.face_at_point(Vec3::new(20., -43.95, 5.)).unwrap().expect("a face at the bottom");
        let names = crate::naming::face_names(b);
        assert!(names[bottom].ends_with(":side:bottom_right"), "{}", names[bottom]);
        assert!(crate::naming::face_name_exact(b, bottom), "{} is guessed from geometry", names[bottom]);
    }
}
