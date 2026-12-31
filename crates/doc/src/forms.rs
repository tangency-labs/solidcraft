//! Editable Forms source data and conversion through the existing kernel boundary.
use crate::{DocError, Result};
use serde::{Deserialize, Serialize};
pub(crate) use solidcraft_feature_forms::fitting::StarFit;
use solidcraft_feature_forms::{Cage, primitives::Parameters};
use solidcraft_geom::prelude::*;

mod association;
mod capping;
mod collapse;
mod edge_curve;
mod pipe;
pub mod pipe_network;
mod placement;
mod planar_wall;
mod preview_compaction;
mod profile;
mod quad_cap;
pub mod seams;
mod selection_frame;
mod selection_guides;
pub mod support;
mod unweld;
mod weld_native;
mod weld_seam;
pub use association::{MatchRequest, Matching, NamedEdge, SupportRef, match_openings};
pub(crate) use capping::cap;
pub use collapse::{PreparedBoundaryCollapse, author_boundary_collapse, prepare_boundary_collapse};
pub use edge_curve::{EdgeCurve, edge_curves};
pub use pipe::{Generator, Loft, Pipe, PipeSource, Revolve, SourceModel, Sweep};
pub use placement::Placement;
pub(crate) use planar_wall::build as build_planar_wall;
pub use planar_wall::can_build_planar_wall;
pub use profile::{Profile, ProfileDisplay, ProfileFit};
pub use quad_cap::{PreparedQuadCap, author_quad_cap, prepare_quad_cap};
pub use selection_frame::SelectionFrames;
pub use selection_guides::{NativeGuide, NativeGuides, SelectionGuides};
pub use unweld::prepare_refined_unweld;
pub use weld_native::{PreparedRefinedWeld, RefinedWeldFace, prepare_refined_weld};
pub use weld_seam::RefinedWeldSeam;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Imported {
    /// The name of the file, without its folders: a design that is passed on tells nobody where
    /// its author keeps their files. Designs saved before that hold the whole path, and lose it
    /// when they are read.
    #[serde(deserialize_with = "name_of_file")]
    pub file: String,
    pub object: String,
}

/// The last part of `path`, whichever system wrote it.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(path)
}

fn name_of_file<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<String, D::Error> {
    String::deserialize(from).map(|path| file_name(&path).to_owned())
}

impl Imported {
    /// The record of an import of `object` from the file at `path`.
    pub fn new(path: &str, object: &str) -> Self {
        Self { file: file_name(path).into(), object: object.into() }
    }

    pub fn validate(&self) -> Result<()> {
        if self.file.is_empty()
            || self.file.len() > 4096
            || self.object.is_empty()
            || self.object.len() > 256
            || self.file.contains('\0')
            || self.object.contains('\0')
        {
            return Err(DocError::Invalid("invalid imported Form provenance".into()));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<Box<Imported>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipe: Option<Box<Pipe>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Box<Profile>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matching: Option<Box<Matching>>,
    #[serde(default, skip_serializing_if = "Placement::is_identity")]
    pub placement: Placement,
    pub cage: Cage,
    pub parameters: Parameters,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symmetry: Option<solidcraft_feature_forms::symmetry::Symmetry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hierarchy: Option<solidcraft_feature_forms::hierarchy::Hierarchy>,
    /// Frozen points: logical point IDs that edits leave where they are.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub frozen: std::collections::BTreeSet<usize>,
    /// What Finish makes: a solid or a surface. None (every design saved before the choice) makes
    /// a solid of a closed cage and a surface of an open one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<FormResult>,
}
/// What a Form makes when it is finished. Create Form on the Model tab starts a solid Form, on
/// the Surface tab a surface Form; the Form's card switches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormResult {
    /// A closed solid; a cage with openings is refused.
    Solid,
    /// A surface body, closed or open.
    Surface,
}
impl FormResult {
    /// The name the commands and the file use.
    pub fn name(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Surface => "surface",
        }
    }
    /// The result named `name` (`solid` or `surface`).
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "solid" => Some(Self::Solid),
            "surface" => Some(Self::Surface),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct ConversionReport {
    pub sampled_deviation_mm: f64,
    /// The tolerance of the fit used: the one asked for, or that of the second fit ([`convert`]).
    pub tolerance_mm: f64,
    pub subdivision_level: usize,
    pub patches: usize,
    pub patch_roots: Vec<usize>,
    pub root_surfaces: usize,
    pub trimmed_roots: bool,
    pub solid: bool,
}
impl Definition {
    /// The opening that the Form's match holds at its support, as its points in order along the
    /// rim. None without a match. For a base cage: on a refined Form the match names an opening of
    /// what the refinement shows, which its cage alone does not tell.
    pub fn matched_opening(&self) -> Result<Option<Vec<usize>>> {
        let opening = |matching: &Matching| solidcraft_feature_forms::matching::opening(&self.cage, matching.config.edge);
        self.matching.as_deref().map(opening).transpose().map_err(|e| DocError::Invalid(e.to_string()))
    }
    /// Turns off a saved circular symmetry that is not the cage's own: partners that are not each
    /// other's turned copies, or faces or creases that do not follow them. Says what was turned
    /// off, for the design's load warnings. A record no command writes. A mirror record is left
    /// as it is, and so is a damaged one (no axis, or not a partner for every control): the Form
    /// reports that when it is built.
    pub(crate) fn turn_off_mismatched_symmetry(&mut self) -> Option<String> {
        let symmetry = self.symmetry.as_ref().filter(|symmetry| symmetry.circular.is_some())?;
        symmetry.validate(&self.cage).ok()?;
        let why = symmetry.validate_reflection(&self.cage).err()?;
        self.symmetry = None;
        Some(format!("its saved circular symmetry does not match its cage ({}); symmetry was turned off", why.0))
    }
}
fn validate_definition(definition: &Definition) -> Result<()> {
    if let Some(imported) = &definition.imported {
        imported.validate()?;
    }
    if let Some(pipe) = &definition.pipe {
        pipe.validate()?;
        if definition.profile.is_some()
            || (pipe.follow_path && (definition.matching.is_some() || definition.hierarchy.is_some() || definition.symmetry.is_some()))
        {
            return Err(DocError::Invalid("sculpt a parametric pipe before changing its topology or symmetry".into()));
        }
    }
    if definition.profile.is_some() {
        return Err(DocError::Invalid("Form Surface conversion requires its source document state".into()));
    }
    definition.parameters.validate().map_err(|e| DocError::Invalid(e.to_string()))?;
    definition.placement.validate()?;
    if let Some(matching) = &definition.matching {
        matching.validate(&definition.cage, definition.hierarchy.as_ref())?;
    }
    if let Some(symmetry) = &definition.symmetry {
        symmetry.validate_record(&definition.cage).map_err(|e| DocError::Invalid(e.to_string()))?;
        if symmetry.circular.is_some() && definition.matching.is_some() {
            return Err(DocError::Invalid("Match keeps a mirror symmetry only, not circular symmetry".into()));
        }
    }
    if let Some(hierarchy) = &definition.hierarchy {
        if hierarchy.has_boundary_collapse() && (definition.matching.is_some() || definition.symmetry.is_some() || definition.pipe.is_some()) {
            return Err(DocError::Invalid("a retained Collapse requires an independent Form without symmetry".into()));
        }
        if hierarchy.has_quad_cap() && (definition.matching.is_some() || definition.symmetry.is_some()) {
            return Err(DocError::Invalid("a derived quad cap requires an independent Form without symmetry".into()));
        }
        let evaluated = hierarchy.evaluate().map_err(|e| DocError::Invalid(e.to_string()))?;
        if evaluated.faces != definition.cage.faces
            || evaluated.points.len() != definition.cage.points.len()
            || evaluated.points.iter().zip(&definition.cage.points).any(|(a, b)| a.dist(*b) > 1e-8)
            || evaluated.edge_creases != definition.cage.edge_creases
            || evaluated.vertex_creases != definition.cage.vertex_creases
        {
            return Err(DocError::Invalid("saved Form evaluator disagrees with its hierarchy".into()));
        }
    }
    validate_frozen(definition)
}
/// `frozen` with every copy of each point: its mirror partner, or each of its turned copies around
/// a circular axis, so that a symmetric edit cannot pull a frozen point through a copy.
pub fn frozen_closure(
    mut frozen: std::collections::BTreeSet<usize>,
    symmetry: Option<&solidcraft_feature_forms::symmetry::Symmetry>,
) -> std::collections::BTreeSet<usize> {
    if let Some(symmetry) = symmetry {
        // One step fewer than the order reaches every copy. The record may not be checked yet, so
        // its sector count is capped where a valid one ends, which bounds the walk.
        let steps = symmetry.order().min(solidcraft_feature_forms::MAX_SECTORS).saturating_sub(1);
        let copies: Vec<_> =
            frozen.iter().flat_map(|&id| std::iter::successors(Some(id), |&v| symmetry.partners.get(v).copied()).skip(1).take(steps)).collect();
        frozen.extend(copies);
    }
    frozen
}
/// Whether `id` is a control an edit can move: on a refined Form a live control, not one that
/// Collapse retired.
pub fn editable_control(hierarchy: Option<&solidcraft_feature_forms::hierarchy::Hierarchy>, id: usize) -> bool {
    hierarchy.is_none_or(|h| h.controls.contains_key(&id) && !h.is_retired_collapse_control(id))
}
/// Frozen points name points of the cage, and with symmetry on their mirror partners or turned
/// copies are frozen too. A pipe that follows its path regenerates its cage, so it has none.
pub fn validate_frozen(definition: &Definition) -> Result<()> {
    let frozen = &definition.frozen;
    if frozen.is_empty() {
        return Ok(());
    }
    if definition.pipe.as_ref().is_some_and(|pipe| pipe.follow_path) {
        return Err(DocError::Invalid("a pipe that follows its path regenerates its points, so none of them can be frozen".into()));
    }
    if let Some(id) = frozen.iter().find(|&&id| id >= definition.cage.points.len()) {
        return Err(DocError::Invalid(format!("frozen Form point {id} is not a point of the Form")));
    }
    let symmetry = definition.symmetry.as_ref();
    if let Some(copy) = frozen_closure(frozen.clone(), symmetry).difference(frozen).next() {
        let what = if symmetry.is_some_and(|symmetry| symmetry.circular.is_some()) { "a turned copy" } else { "the mirror partner" };
        return Err(DocError::Invalid(format!("Form point {copy} is {what} of a frozen point but is not frozen")));
    }
    Ok(())
}
/// Frozen points of a Form opened for editing are controls an edit can move, never the fixed rim
/// of a Form Surface. [`convert`] does not ask this: an edit's candidate may retire a frozen
/// control, and the editor refuses that edit with its own message.
pub fn validate_frozen_controls(definition: &Definition) -> Result<()> {
    let hierarchy = definition.hierarchy.as_ref();
    if let Some(id) = definition.frozen.iter().find(|&&id| !editable_control(hierarchy, id)) {
        return Err(DocError::Invalid(format!("frozen Form point {id} is not a control point of the refined Form")));
    }
    let rim = definition.profile.as_ref().map(|profile| profile.boundary()).unwrap_or_default();
    if let Some(id) = definition.frozen.iter().find(|id| rim.contains(id)) {
        return Err(DocError::Invalid(format!("frozen Form point {id} is on the fixed rim of the Form Surface")));
    }
    Ok(())
}
/// The Form's CAD body, fitted within `tolerance`. Where the body check refuses that fit, the Form
/// is fitted once more at a fifth of the tolerance, and that body is used if it passes.
pub fn convert(definition: &Definition, tolerance: f64) -> Result<(crate::kernel::Body, ConversionReport)> {
    let (body, report, _) = convert_source(definition, tolerance)?;
    Ok((body, report))
}
/// The Form fitted once, at `tolerance`, with the roots at smooth star points fitted as `stars`
/// says, and whether the check at the feature's end will refuse it. Only an offset of the finished
/// Form asks for another fit than [`convert`]'s (#24961).
pub(crate) fn convert_with(definition: &Definition, tolerance: f64, stars: StarFit) -> Result<(crate::kernel::Body, ConversionReport, bool)> {
    let mut refused = false;
    let (body, report, _) = convert_once(definition, tolerance, false, stars, &mut refused)?;
    Ok((body, report, refused))
}
/// Exact skin and logical guide routes from the very same source fit.
pub fn convert_with_guides(definition: &Definition, tolerance: f64) -> Result<(crate::kernel::Body, ConversionReport, SelectionGuides)> {
    let (body, report, source) = convert_source(definition, tolerance)?;
    let guides = selection_guides::from_source(definition, source);
    Ok((body, report, guides))
}
/// Exact logical editing frames derived from the accepted fitted source. The
/// axes are Form-local, including when the sewn native body uses new charts.
pub fn convert_with_selection(
    definition: &Definition,
    tolerance: f64,
) -> Result<(crate::kernel::Body, ConversionReport, SelectionGuides, SelectionFrames)> {
    let (body, report, source) = convert_source_with_preview(definition, tolerance, true)?;
    let mut frames = SelectionFrames::from_faces(definition, &source);
    let guides = selection_guides::from_source(definition, source);
    frames.add_guides(definition, &guides);
    Ok((body, report, guides, frames))
}
fn convert_source(definition: &Definition, tolerance: f64) -> Result<(crate::kernel::Body, ConversionReport, FittedSource)> {
    convert_source_with_preview(definition, tolerance, false)
}
/// Every edge of the Form's faces (its refined layout's, when it has one) is shared by two.
fn cage_closed(definition: &Definition) -> Result<bool> {
    let mut uses = std::collections::BTreeMap::new();
    let logical = definition.hierarchy.as_ref().map(|h| h.layout()).transpose().map_err(|e| DocError::Invalid(e.to_string()))?;
    let faces = logical.as_ref().map_or(&definition.cage.faces, |layout| &layout.faces);
    for f in faces {
        for (&a, &b) in f.iter().zip(f.iter().cycle().skip(1)).take(f.len()) {
            *uses.entry((a.min(b), a.max(b))).or_insert(0_usize) += 1;
        }
    }
    Ok(uses.values().all(|&n| n == 2))
}

/// What the Form makes, checked where it is final: Finish, and a saved Form's evaluation. A
/// solid Form needs a closed cage. Edits in Form mode convert without this check, so a cage can
/// be opened and closed again a step at a time.
pub fn check_result(definition: &Definition) -> Result<()> {
    if definition.profile.is_none() && definition.result == Some(FormResult::Solid) && !cage_closed(definition)? {
        return Err(DocError::Invalid("a solid Form needs a closed cage: fill its openings, or set Result to Surface".into()));
    }
    Ok(())
}

/// [`convert`]'s two fits.
fn convert_source_with_preview(
    definition: &Definition,
    tolerance: f64,
    compact_preview: bool,
) -> Result<(crate::kernel::Body, ConversionReport, FittedSource)> {
    let mut refused = false;
    let first = convert_once(definition, tolerance, compact_preview, StarFit::Independent, &mut refused);
    refused |= first.as_ref().is_err_and(check_refused);
    if !refused || stopped() {
        return first;
    }
    let mut refused_again = false;
    match convert_once(definition, tolerance / 5.0, compact_preview, StarFit::Independent, &mut refused_again) {
        Ok(finer) if !refused_again => Ok(finer),
        Err(error) if stopped() => Err(error),
        // The user reads why the fit at the tolerance asked for was refused.
        _ => first,
    }
}

/// Whether the work on this thread was asked to stop: no second fit starts then.
pub(crate) fn stopped() -> bool {
    crate::kernel::stop_token().is_some_and(|token| token.is_cancelled()) || crate::kernel::watch::cancelled() || crate::progress::cancelled()
}

/// Whether `error` is the check of a fitted sheet or of the body refusing it. A finer fit can cure
/// that, and nothing else [`convert_once`] fails with: a definition, the fit's own budget, a stop.
pub(crate) fn check_refused(error: &DocError) -> bool {
    let words = error.to_string();
    ["SMLib's check refuses the result", "failed native validation", "failed native validity", "Forms CAD solid failed validation"]
        .iter()
        .any(|refusal| words.contains(refusal))
}

/// `sheets` sewn into one body. An evaluation leaves a refusal of the stitch's check to the end of
/// the feature, so it is asked for here and told in `refused`.
fn sew(sheets: &[crate::kernel::Body], refused: &mut bool) -> Result<crate::kernel::Body> {
    let sheets: Vec<_> = sheets.iter().collect();
    let body = crate::kernel::stitch(&sheets, 1e-7)?;
    let check = crate::kernel::check_kept(&body);
    if crate::kernel::kept_check_intact(&body) {
        return Ok(body);
    }
    *refused |= check.is_err_and(|error| check_refused(&error.into()));
    // The check took what the stitch left for the feature's own check: sewn again, the body has it.
    Ok(crate::kernel::stitch(&sheets, 1e-7)?)
}

/// One fit of the Form at `tolerance`, sewn. `refused` is set where the body is made but the check
/// at the feature's end will refuse it ([`sew`]).
fn convert_once(
    definition: &Definition,
    tolerance: f64,
    compact_preview: bool,
    stars: StarFit,
    refused: &mut bool,
) -> Result<(crate::kernel::Body, ConversionReport, FittedSource)> {
    #[cfg(test)]
    tests::fit_started()?;
    validate_definition(definition)?;
    #[cfg(test)]
    let timing = std::time::Instant::now();
    let caps = definition
        .hierarchy
        .as_ref()
        .map(|h| h.validated_quad_caps())
        .transpose()
        .map_err(|error| DocError::Invalid(error.to_string()))?
        .unwrap_or_default();
    let mut source = fitted_source_with(definition, tolerance, stars)?;
    for (face, rim) in caps {
        quad_cap::FittedQuadCap::append(definition, &mut source, face, rim)?;
    }
    let site =
        definition.hierarchy.as_ref().map(|h| h.validated_boundary_collapse()).transpose().map_err(|e| DocError::Invalid(e.to_string()))?.flatten();
    let collapsed = site.map(|site| collapse::stitch(&mut source, site, refused)).transpose()?;
    let FittedSource { fit, sheets, trimmed_roots, quad_caps } = &source;
    #[cfg(test)]
    solidcraft_geom::note!("Forms fit ({} patches): {:?}", fit.patches.len(), timing.elapsed());
    // Caps add sewing operands. The fitted skin's patches, charts and owners stay aligned.
    let sheet_roots = if quad_caps.is_empty() {
        std::borrow::Cow::Borrowed(fit.patch_roots.as_slice())
    } else {
        std::borrow::Cow::Owned(fit.patch_roots.iter().copied().chain(quad_caps.iter().map(|cap| cap.face)).collect())
    };
    let prepared = if let Some((body, owners)) = collapsed {
        Some((body, owners, fit.sampled_deviation))
    } else if compact_preview {
        preview_compaction::stitch(definition, &source, tolerance)
    } else {
        None
    };
    let (mut body, patch_roots, sampled_deviation) = match prepared {
        Some(preview) => preview,
        None => {
            let body = sew(sheets, refused)?;
            let owners = stitched_roots(&body, sheets, &sheet_roots)?;
            (body, owners, fit.sampled_deviation)
        }
    };
    #[cfg(test)]
    solidcraft_geom::note!("Forms stitch: {:?}", timing.elapsed());
    if body.is_mesh() {
        return Err(DocError::Invalid("Forms CAD conversion returned a mesh instead of a B-rep".into()));
    }
    let closed = cage_closed(definition)?;
    // A Form Surface replaces a face of its support, so the support says what it makes. A solid
    // Form's openings are refused where its result is final (`check_result`), not here: an edit
    // in Form mode may leave one open for the next to fill, and its skin is converted meanwhile.
    let result = definition.result.filter(|_| definition.profile.is_none());
    if !quad_caps.is_empty() {
        quad_cap::qualify(quad_caps, &body, &patch_roots, &sheet_roots, closed)?;
    }
    if closed && body.is_surface() {
        return Err(DocError::Invalid("Forms CAD patches did not sew into a closed solid".into()));
    }
    if closed {
        let issues = body.validity();
        #[cfg(test)]
        solidcraft_geom::note!("Forms validity: {:?}", timing.elapsed());
        if !issues.is_empty() {
            return Err(DocError::Invalid(format!("Forms CAD solid failed validation: {}", issues.join("; "))));
        }
    }
    let solid = closed && result != Some(FormResult::Surface);
    if closed && !solid {
        // The same faces in the same order, so the patch owners stand.
        body = crate::kernel::as_surface(&body)?;
    }
    if !definition.placement.is_identity() {
        body = crate::kernel::place_matrix(&body, definition.placement.matrix())?;
    }
    Ok((
        body,
        ConversionReport {
            sampled_deviation_mm: sampled_deviation,
            tolerance_mm: tolerance,
            subdivision_level: fit.subdivision_level,
            patches: patch_roots.len(),
            root_surfaces: fit.patches.len() + quad_caps.len(),
            trimmed_roots: *trimmed_roots,
            patch_roots,
            solid,
        },
        source,
    ))
}
/// Logical owners in the sewn body's canonical face order. A stitch may reorder
/// or split faces, so input position is never a face identity.
fn stitched_roots(body: &crate::kernel::Body, sheets: &[crate::kernel::Body], roots: &[usize]) -> Result<Vec<usize>> {
    use crate::kernel::history::BodyHistory;
    if sheets.len() != roots.len() {
        return Err(DocError::Invalid("Form CAD sheets lost their logical owners".into()));
    }
    let history = body.history().ok_or_else(|| DocError::Invalid("Form CAD stitching did not retain exact face provenance".into()))?;
    history.check(body, &sheets.iter().collect::<Vec<_>>())?;
    roots_from_origins(&history.faces, roots)
}

fn roots_from_origins(faces: &[crate::kernel::history::FaceProv], roots: &[usize]) -> Result<Vec<usize>> {
    use crate::kernel::history::FaceOrigin;
    faces
        .iter()
        .map(|face| {
            let mut owner = None;
            for origin in &face.origins {
                let FaceOrigin::Face { operand, .. } = origin else {
                    return Err(DocError::Invalid("Form CAD face has no exact source sheet".into()));
                };
                let root = *roots.get(*operand).ok_or_else(|| DocError::Invalid("Form CAD face names a missing source sheet".into()))?;
                if owner.is_some_and(|previous| previous != root) {
                    return Err(DocError::Invalid("Form CAD stitching merged distinct logical faces".into()));
                }
                owner = Some(root);
            }
            owner.ok_or_else(|| DocError::Invalid("Form CAD face lost its logical source".into()))
        })
        .collect()
}

fn root_sheets(
    hierarchy: &solidcraft_feature_forms::hierarchy::Hierarchy,
    tolerance: f64,
) -> Result<(solidcraft_feature_forms::fitting::Fit, Vec<crate::kernel::Body>)> {
    let mut fit = hierarchy.fit_root_patches(tolerance).map_err(|e| DocError::Invalid(e.to_string()))?;
    let regions = hierarchy.cad_regions().map_err(|e| DocError::Invalid(e.to_string()))?;
    let mut sheets = Vec::with_capacity(regions.len());
    let mut owners = Vec::with_capacity(regions.len());
    let remaining = tolerance - fit.sampled_deviation;
    let mut rechart_deviation = 0.0_f64;
    for mut region in regions {
        let area =
            |wire: &Vec<[f64; 2]>| wire.iter().zip(wire.iter().cycle().skip(1)).take(wire.len()).map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum::<f64>();
        region.wires.sort_by(|a, b| area(b).total_cmp(&area(a)));
        if region.wires.iter().filter(|w| area(w) > 0.0).count() != 1 {
            return Err(DocError::Invalid("a root trim requires one exterior boundary".into()));
        }
        let surface = fit.patches.get(region.root).ok_or_else(|| DocError::Invalid("missing fitted root surface".into()))?;
        let (sheet, deviation) = crate::kernel::fitted_nurbs_region_sheet(surface, &region.wires, remaining)?;
        sheets.push(sheet);
        rechart_deviation = rechart_deviation.max(deviation);
        owners.push(region.owner);
    }
    if let Some(wall) = hierarchy.validated_trim_wall().map_err(|e| DocError::Invalid(e.to_string()))? {
        let skin = fit.patches.get(wall.root()).ok_or_else(|| DocError::Invalid("missing trim wall root surface".into()))?;
        let patch = wall.ruled_patch(skin).map_err(|e| DocError::Invalid(e.to_string()))?;
        let (sheet, deviation) = crate::kernel::fitted_nurbs_sheet(&patch, remaining)?;
        sheets.push(sheet);
        rechart_deviation = rechart_deviation.max(deviation);
        fit.charts.push(solidcraft_feature_forms::fitting::PatchChart::whole(fit.patches.len()));
        fit.patches.push(patch);
        owners.push(hierarchy.leaves.len());
    }
    fit.sampled_deviation += rechart_deviation;
    fit.patch_roots = owners;
    Ok((fit, sheets))
}

fn fitted_sheets(fit: &mut solidcraft_feature_forms::fitting::Fit, tolerance: f64) -> Result<Vec<crate::kernel::Body>> {
    let remaining = tolerance - fit.sampled_deviation;
    let mut rechart_deviation = 0.0_f64;
    let mut sheets = Vec::with_capacity(fit.patches.len());
    for patch in &fit.patches {
        let (sheet, deviation) = crate::kernel::fitted_nurbs_sheet(patch, remaining)?;
        sheets.push(sheet);
        rechart_deviation = rechart_deviation.max(deviation);
    }
    fit.sampled_deviation += rechart_deviation;
    Ok(sheets)
}
struct FittedSource {
    fit: solidcraft_feature_forms::fitting::Fit,
    sheets: Vec<crate::kernel::Body>,
    trimmed_roots: bool,
    quad_caps: Vec<quad_cap::FittedQuadCap>,
}
fn fitted_source(definition: &Definition, tolerance: f64) -> Result<FittedSource> {
    fitted_source_with(definition, tolerance, StarFit::Independent)
}
fn fitted_source_with(definition: &Definition, tolerance: f64, stars: StarFit) -> Result<FittedSource> {
    if let Some(hierarchy) = &definition.hierarchy
        && hierarchy.has_trim_wall()
    {
        if definition.matching.is_some() || definition.symmetry.is_some() {
            return Err(DocError::Invalid("trim walls require a Form without Match or symmetry".into()));
        }
        let (fit, sheets) = root_sheets(hierarchy, tolerance)?;
        return Ok(FittedSource { fit, sheets, trimmed_roots: true, quad_caps: Vec::new() });
    }
    if let Some(matching) = &definition.matching {
        let mut fit = matching.cad_fit(definition, tolerance)?;
        if let Some(hierarchy) = &definition.hierarchy {
            filter_evaluator_patches(&mut fit, hierarchy)?;
        }
        let sheets = fitted_sheets(&mut fit, tolerance)?;
        return Ok(FittedSource { fit, sheets, trimmed_roots: false, quad_caps: Vec::new() });
    }
    if let Some(hierarchy) = &definition.hierarchy
        && let Ok((fit, sheets)) = root_sheets(hierarchy, tolerance)
    {
        return Ok(FittedSource { fit, sheets, trimmed_roots: true, quad_caps: Vec::new() });
    }
    let mut fit = definition.cage.fit_patches_with(tolerance, stars).map_err(|e| DocError::Invalid(e.to_string()))?;
    if let Some(hierarchy) = &definition.hierarchy {
        filter_evaluator_patches(&mut fit, hierarchy)?;
    }
    let sheets = fitted_sheets(&mut fit, tolerance)?;
    Ok(FittedSource { fit, sheets, trimmed_roots: false, quad_caps: Vec::new() })
}
fn filter_evaluator_patches(
    fit: &mut solidcraft_feature_forms::fitting::Fit,
    hierarchy: &solidcraft_feature_forms::hierarchy::Hierarchy,
) -> Result<()> {
    let owners = hierarchy.layout().map_err(|e| DocError::Invalid(e.to_string()))?.owners;
    for ((patch, root), chart) in
        std::mem::take(&mut fit.patches).into_iter().zip(std::mem::take(&mut fit.patch_roots)).zip(std::mem::take(&mut fit.charts))
    {
        if let Some(owner) = *owners.get(root).ok_or_else(|| DocError::Invalid("missing hierarchical CAD leaf".into()))? {
            fit.patches.push(patch);
            fit.patch_roots.push(owner);
            fit.charts.push(chart);
        }
    }
    Ok(())
}
impl crate::walk::Walk for Definition {
    fn walk_exprs<'a>(&'a self, f: &mut dyn FnMut(crate::walk::ExprItem<'a>)) {
        if let Some(pipe) = &self.pipe {
            crate::walk::Walk::walk_exprs(pipe.as_ref(), f);
        }
    }
    fn walk_exprs_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::ExprItemMut<'a>)) {
        if let Some(pipe) = &mut self.pipe {
            crate::walk::Walk::walk_exprs_mut(pipe.as_mut(), f);
        }
    }
    fn walk_refs<'a>(&'a self, f: &mut dyn FnMut(crate::walk::RefItem<'a>)) {
        if let Some(pipe) = &self.pipe {
            crate::walk::Walk::walk_refs(pipe.as_ref(), f);
        }
        if let Some(profile) = &self.profile {
            crate::walk::Walk::walk_refs(profile.as_ref(), f);
        }
        if let Some(matching) = &self.matching {
            crate::walk::Walk::walk_refs(matching.as_ref(), f);
        }
    }
    fn walk_refs_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::RefItemMut<'a>)) {
        if let Some(pipe) = &mut self.pipe {
            crate::walk::Walk::walk_refs_mut(pipe.as_mut(), f);
        }
        if let Some(profile) = &mut self.profile {
            crate::walk::Walk::walk_refs_mut(profile.as_mut(), f);
        }
        if let Some(matching) = &mut self.matching {
            crate::walk::Walk::walk_refs_mut(matching.as_mut(), f);
        }
    }
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(crate::walk::GeoItem<'a>)) {
        if let Some(pipe) = &self.pipe {
            crate::walk::Walk::walk_geometry(pipe.as_ref(), f);
        }
        if let Some(profile) = &self.profile {
            crate::walk::Walk::walk_geometry(profile.as_ref(), f);
        }
        f(crate::walk::Geo::Pos(&self.placement.origin));
        for axis in &self.placement.axes {
            f(crate::walk::Geo::Dir(axis));
        }
        if let Some(matching) = &self.matching {
            crate::walk::Walk::walk_geometry(matching.as_ref(), f);
        }
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::GeoItemMut<'a>)) {
        if let Some(pipe) = &mut self.pipe {
            crate::walk::Walk::walk_geometry_mut(pipe.as_mut(), f);
        }
        if let Some(profile) = &mut self.profile {
            crate::walk::Walk::walk_geometry_mut(profile.as_mut(), f);
        }
        f(crate::walk::Geo::Pos(&mut self.placement.origin));
        for axis in &mut self.placement.axes {
            f(crate::walk::Geo::Dir(axis));
        }
        if let Some(matching) = &mut self.matching {
            crate::walk::Walk::walk_geometry_mut(matching.as_mut(), f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::history::BodyHistory;
    use cad_geom::det::DetMath;

    fn assert_surface_cell_owners(fit: &ProfileFit, cage: &Cage) {
        let roots = fit.patch_roots.as_ref().expect("the fitted surface must retain its CAD cells");
        assert_eq!(roots.len(), fit.patch.face_count());
        assert_eq!(roots.iter().copied().collect::<std::collections::BTreeSet<_>>(), (0..cage.faces.len()).collect());
        for (face, &owner) in roots.iter().enumerate() {
            let geometry = crate::kernel::face_geometry(&fit.patch, face).unwrap();
            let corners: Vec<_> = geometry.loops.iter().flatten().map(|edge| edge.at(0.0).unwrap().0).collect();
            let expected = &cage.faces[owner];
            assert_eq!(corners.len(), expected.len());
            for &vertex in expected {
                assert!(corners.iter().any(|point| point.dist(cage.points[vertex]) < 0.01), "CAD face {face} does not belong to guide cell {owner}");
            }
        }
    }
    #[test]
    fn stitched_cad_cells_follow_their_exact_sources_after_canonical_reordering() {
        use solidcraft_geom::bspline::NurbsSurface;
        use solidcraft_kernel::api::Vec3;
        let sheets = [0.0, 10.0, 1.0, 11.0].map(|x| {
            let surface = NurbsSurface::new(
                [1, 1],
                [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
                &[Vec3::new(x, 0.0, 0.0), Vec3::new(x + 1.0, 0.0, 0.0), Vec3::new(x, 1.0, 0.0), Vec3::new(x + 1.0, 1.0, 0.0)],
                &[1.0; 4],
            )
            .unwrap();
            crate::kernel::nurbs_sheet(&surface).unwrap()
        });
        let inputs = [17, 42, 19, 44];
        let body = crate::kernel::stitch(&sheets.iter().collect::<Vec<_>>(), 1e-7).unwrap();
        assert_eq!(body.shell_count(), 2);
        assert_eq!(body.face_count(), 4, "sewing must keep each distinct CAD cell");
        let owners = stitched_roots(&body, &sheets, &inputs).unwrap();
        assert_ne!(owners, inputs, "interleaved disconnected shells must be canonicalized");
        for (face, owner) in owners.into_iter().enumerate() {
            let geometry = crate::kernel::face_geometry(&body, face).unwrap();
            let [[u0, u1], [v0, v1]] = crate::kernel::face_parameter_span(&body, face).unwrap();
            let x = geometry.surface.eval((u0 + u1) * 0.5, (v0 + v1) * 0.5).0.x;
            let expected = if x < 1.0 {
                17
            } else if x < 5.0 {
                19
            } else if x < 11.0 {
                42
            } else {
                44
            };
            assert_eq!(owner, expected, "face {face} at x={x} inherited the wrong logical cell");
        }
    }

    #[test]
    fn fitted_logical_edge_curves_keep_parameters_reversal_and_placement() {
        use solidcraft_kernel::api::Vec3;
        let parameters = Parameters { dimensions: [10.0; 3], segments: [1; 3], ..Default::default() };
        let mut cage = parameters.build().unwrap();
        cage.points[0] += Vec3::new(2.0, 0.0, 3.0);
        let edge = [cage.faces[0][0], cage.faces[0][1]];
        let source = Definition {
            cage,
            parameters,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            placement: Default::default(),
            symmetry: None,
            hierarchy: None,
            frozen: Default::default(),
            result: None,
        };
        let curves = edge_curves(&source, 0.01, &[edge, [edge[1], edge[0]]]).unwrap();
        for t in [0.0, 0.3, 0.65, 1.0] {
            assert!(curves[0].at(t).unwrap().dist(curves[1].at(t).unwrap()) < 1e-12);
        }
        assert!(curves[0].at(f64::NAN).is_err());
        assert!(curves[0].at(-0.1).is_err());
        let mut placed = source.clone();
        placed.placement.origin = Vec3::new(1000.0, -2000.0, 3000.0);
        placed.placement.axes = [Vec3::Y, -Vec3::X, Vec3::Z];
        let world = edge_curves(&placed, 0.01, &[edge]).unwrap().remove(0);
        assert!(world.at(0.3).unwrap().dist(placed.placement.point(curves[0].at(0.3).unwrap())) < 1e-10);
        let hierarchy = solidcraft_feature_forms::hierarchy::Hierarchy::new(source.cage.clone()).unwrap().subdivide(&[0], [2, 2]).unwrap();
        let (edge, _) = hierarchy.layout().unwrap().paths.into_iter().find(|(_, path)| path.len() > 2).unwrap();
        let mut refined = source;
        refined.cage = hierarchy.evaluate().unwrap();
        refined.hierarchy = Some(hierarchy);
        let curve = edge_curves(&refined, 0.01, &[edge]).unwrap().remove(0);
        for t in [0.0, 0.3, 0.5, 0.65, 1.0] {
            assert!(curve.at(t).unwrap().is_finite());
        }
        let converted = convert(&refined, 0.01).unwrap();
        assert!(!converted.0.is_mesh());
    }

    #[test]
    fn rational_tiled_edge_restrictions_use_exact_parameter_positions() {
        use solidcraft_feature_forms::fitting::{EdgeChart, PatchChart};
        use solidcraft_geom::bspline::NurbsSurface;
        use solidcraft_kernel::api::Vec3;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let surface = std::sync::Arc::new(
            NurbsSurface::new(
                [2, 1],
                [vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
                &[
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(1.0, 1.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec3::new(1.0, 0.0, 2.0),
                    Vec3::new(1.0, 1.0, 2.0),
                    Vec3::new(0.0, 1.0, 2.0),
                ],
                &[1.0, w, 1.0, 1.0, w, 1.0],
            )
            .unwrap(),
        );
        let chart = EdgeChart { face: 0, uv: [[0.0, 0.0], [1.0, 0.0]], range: [0.0, 1.0] };
        let mut patches = Vec::new();
        for range in [[0.0, 0.5], [0.5, 1.0]] {
            let (knots, ctrl) = surface.iso_curve_segment(solidcraft_geom::bspline::Dir::S, 0.0, range).unwrap();
            let mut net = ctrl.clone();
            net.extend(ctrl.into_iter().map(|mut p| {
                p.z += 2.0 * p.w;
                p
            }));
            let tile = NurbsSurface::from_homogeneous([2, 1], [knots, vec![0.0, 0.0, 1.0, 1.0]], net).unwrap();
            patches.push((PatchChart { face: 0, domain: [range[0], 0.0, range[1], 1.0] }, std::sync::Arc::new(tile)));
        }
        let curve = super::edge_curve::assemble([0, 1], vec![chart], &patches, &Default::default()).unwrap();
        for t in [0.3, 0.5, 0.65] {
            let p = curve.at(t).unwrap();
            assert!((p.x * p.x + p.y * p.y - 1.0).abs() < 1e-12);
            assert!(p.dist(surface.eval(t, 0.0).unwrap()) < 1e-12);
        }
        let q = curve.at(0.3).unwrap();
        assert!(q.dist(Vec3::new(0.7, 0.3, 0.0)) > 0.1, "the exact rational curve must not become its endpoint chord");
        // A distance runs along the arc, over the joint of the two tiles and from either end: 30 and 60 degrees.
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_6};
        let (near, far) = (Vec3::new(0.75f64.sqrt(), 0.5, 0.0), Vec3::new(0.5, 0.75f64.sqrt(), 0.0));
        for (distance, from_end, point) in [(FRAC_PI_6, false, near), (FRAC_PI_3, false, far), (FRAC_PI_6, true, far), (FRAC_PI_3, true, near)] {
            let t = curve.fraction_at_distance(distance, from_end).unwrap().unwrap();
            assert!(curve.at(t).unwrap().dist(point) < 1e-6, "{distance} from_end={from_end}: {t}");
        }
        assert_eq!(curve.fraction_at_distance(FRAC_PI_2 + 0.01, false).unwrap(), None, "the arc is a quarter circle");
        let bounds = curve.bounds();
        for i in 0..=100 {
            let p = curve.at(i as f64 / 100.0).unwrap();
            assert!(p.x >= bounds.min.x - 1e-12 && p.x <= bounds.max.x + 1e-12 && p.y >= bounds.min.y - 1e-12 && p.y <= bounds.max.y + 1e-12);
        }
    }
    #[test]
    fn nested_t_junction_edge_targets_follow_independent_leaf_root_parameters() {
        use solidcraft_feature_forms::hierarchy::{Hierarchy, MAX_DEPTH};
        use solidcraft_kernel::api::Vec3;
        let parameters = Parameters { dimensions: [10.0; 3], segments: [1; 3], ..Default::default() };
        let mut hierarchy = Hierarchy::new(parameters.build().unwrap()).unwrap().subdivide(&[0], [2, 2]).unwrap().subdivide(&[6], [2, 2]).unwrap();
        let corners = hierarchy.leaf_corners().unwrap();
        let detail = corners[13].unwrap()[0];
        hierarchy.add_deltas(&[detail], &[Vec3::new(0.0, 0.2, 0.7)]).unwrap();
        let layout = hierarchy.layout().unwrap();
        assert!(layout.faces[7].len() > 4, "coarse neighbor must expose the nested T-junction");
        let leaf = &hierarchy.leaves[7];
        let corner = corners[7].unwrap();
        let edge = [corner[1], corner[2]];
        assert!(
            layout.paths.iter().any(|(e, path)| [e[0].min(e[1]), e[0].max(e[1])] == [edge[0].min(edge[1]), edge[0].max(edge[1])] && path.len() > 2)
        );
        let grid = (1usize << MAX_DEPTH) as f64;
        let [_, v, x, y] = leaf.domain;
        let uv = if edge[0] < edge[1] {
            [[x as f64 / grid, v as f64 / grid], [x as f64 / grid, y as f64 / grid]]
        } else {
            [[x as f64 / grid, y as f64 / grid], [x as f64 / grid, v as f64 / grid]]
        };
        let root = leaf.root;
        let source = Definition {
            cage: hierarchy.evaluate().unwrap(),
            hierarchy: Some(hierarchy),
            parameters,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            symmetry: None,
            placement: Default::default(),
            frozen: Default::default(),
            result: None,
        };
        let fitted = fitted_source(&source, 0.02).unwrap();
        assert!(fitted.trimmed_roots);
        let curve = edge_curves(&source, 0.02, &[edge, [edge[1], edge[0]]]).unwrap();
        for t in [0.3, 0.65] {
            let u = uv[0][0] * (1.0 - t) + uv[1][0] * t;
            let v = uv[0][1] * (1.0 - t) + uv[1][1] * t;
            let expected = fitted.fit.patches[root].eval(u, v).unwrap();
            assert!(curve[0].at(t).unwrap().dist(expected) < 1e-9);
            assert!(curve[1].at(t).unwrap().dist(expected) < 1e-9);
        }
    }
    #[test]
    fn ngon_source_edge_curves_retain_original_ids_over_first_step_quad_charts() {
        use solidcraft_kernel::api::Vec3;
        let parameters = Parameters::default();
        let cage = Cage {
            points: vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(3.0, 0.0, 0.2),
                Vec3::new(4.0, 2.0, 0.0),
                Vec3::new(1.0, 4.0, 0.5),
                Vec3::new(-1.0, 2.0, -0.3),
            ],
            faces: vec![vec![0, 1, 2, 3, 4]],
            ..Default::default()
        };
        let source = Definition {
            cage,
            parameters: parameters.clone(),
            hierarchy: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            symmetry: None,
            placement: Default::default(),
            frozen: Default::default(),
            result: None,
        };
        let fitted = fitted_source(&source, 0.05).unwrap();
        assert!(fitted.fit.charts.iter().all(|chart| chart.domain == [0.0, 0.0, 1.0, 1.0]));
        let curves = edge_curves(&source, 0.05, &[[0, 1], [1, 0]]).unwrap();
        assert_eq!(curves[0].edge, [0, 1]);
        for t in [0.3, 0.65] {
            let (face, u, v) = if t < 0.5 { (0, t * 2.0, 0.0) } else { (1, 0.0, 2.0 * (1.0 - t)) };
            let index = fitted.fit.charts.iter().position(|chart| chart.face == face).unwrap();
            let expected = fitted.fit.patches[index].eval(u, v).unwrap();
            assert!(curves[0].at(t).unwrap().dist(expected) < 1e-9);
            assert!(curves[1].at(t).unwrap().dist(expected) < 1e-9);
        }
        let cube = Parameters { segments: [1; 3], dimensions: [10.0; 3], ..parameters }.build().unwrap();
        let edge = [cube.faces[0][0], cube.faces[0][1]];
        let dissolved = cube.dissolve_edge(edge).unwrap();
        assert!(dissolved.faces.iter().any(|face| face.len() > 4));
        let face = dissolved.faces.iter().find(|face| face.len() > 4).unwrap();
        let edge = [face[0], face[1]];
        let source = Definition { cage: dissolved, ..source };
        let curve = edge_curves(&source, 0.05, &[edge]).unwrap().remove(0);
        for t in [0.0, 0.3, 0.5, 0.65, 1.0] {
            assert!(curve.at(t).unwrap().is_finite());
        }
        assert!(!convert(&source, 0.05).unwrap().0.is_mesh());
    }

    #[test]
    fn cad_face_provenance_requires_all_source_owners_to_agree() {
        use crate::kernel::history::{Change, FaceOrigin, FaceProv};
        let origin = |operand| FaceOrigin::Face { operand, face: 0 };
        let merged = FaceProv { origins: vec![origin(1), origin(0)], change: Change::Modified };
        assert_eq!(roots_from_origins(std::slice::from_ref(&merged), &[7, 7]).unwrap(), vec![7]);
        assert!(roots_from_origins(&[merged], &[7, 8]).unwrap_err().to_string().contains("distinct logical faces"));
        assert!(roots_from_origins(&[FaceProv { origins: Vec::new(), change: Change::Generated }], &[7]).is_err());
    }

    #[test]
    fn pipe_sources_follow_sketch_and_named_cad_edges_until_the_cage_is_sculpted() {
        use solidcraft_feature_forms::pipe_network::PipeSettings;
        use solidcraft_kernel::api::{Plane, Vec2, Vec3};
        let mut state = crate::ModelState::default();
        let body = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        state.bodies.push(crate::ModelBody::new("Support".into(), body, 1));
        let mesh = state.bodies[0].mesh();
        let edges: Vec<_> = mesh
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e.first().is_some_and(|p| p.len() < 1e-8) || e.last().is_some_and(|p| p.len() < 1e-8))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(edges.len(), 3);
        let pipe = Pipe {
            source: PipeSource::from_edges(&state.bodies[0], &edges).unwrap(),
            settings: PipeSettings { diameter: 2.0, ..Default::default() },
            follow_path: true,
            generator: None,
        };
        let doc = crate::Document::default();
        let original = pipe.rebuild(&SourceModel::new(&doc, 0, &state, &state)).unwrap();
        let keys: Vec<_> = original.segments.iter().map(|s| s.key.clone()).collect();
        state.bodies[0] = crate::ModelBody::new("Support".into(), crate::kernel::box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 20.0)).unwrap(), 1);
        let updated = pipe.rebuild(&SourceModel::new(&doc, 0, &state, &state)).unwrap();
        assert_eq!(updated.segments.iter().map(|s| s.key.clone()).collect::<Vec<_>>(), keys);
        assert!(updated.cage.points.iter().any(|p| p.x > 29.9));
        assert!(!original.cage.points.iter().any(|p| p.x > 21.0));
        let restored: Pipe = serde_json::from_slice(&serde_json::to_vec(&pipe).unwrap()).unwrap();
        assert_eq!(restored, pipe);
        let mut frozen = pipe.clone();
        frozen.follow_path = false;
        let empty = crate::ModelState::default();
        assert_eq!(frozen.recompute(&original.cage, &SourceModel::new(&doc, 0, &empty, &empty)).unwrap(), original.cage);
        assert!(pipe.rebuild(&SourceModel::new(&doc, 0, &empty, &empty)).is_err());
        let mut sketch = solidcraft_sketch::Sketch::new();
        for (id, end) in [("a", Vec2::new(20.0, 0.0)), ("b", Vec2::new(-20.0, 0.0)), ("c", Vec2::new(0.0, 20.0))] {
            sketch.add_line(Vec2::ZERO, end, None, None, Some(id)).unwrap();
        }
        let report = solidcraft_sketch::solve(&mut sketch);
        let solved = crate::SolvedSketch {
            guessed_side_names: false,
            feature: 7,
            name: "Path".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles: Vec::new(),
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        let pipe = Pipe {
            source: PipeSource::from_sketch(&solved, &[]).unwrap(),
            settings: PipeSettings { diameter: 2.0, ..Default::default() },
            follow_path: true,
            generator: None,
        };
        state.sketches.push(std::sync::Arc::new(solved));
        let first = pipe.rebuild(&SourceModel::new(&doc, 0, &state, &state)).unwrap();
        assert_eq!(first.segments.len(), 3);
        let solved = std::sync::Arc::make_mut(&mut state.sketches[0]);
        let solidcraft_sketch::CurveKind::Line { b, .. } = solved.sketch.curves[0].kind else { panic!("line") };
        solved.sketch.points[b].pos.x = 35.0;
        let second = pipe.recompute(&first.cage, &SourceModel::new(&doc, 0, &state, &state)).unwrap();
        assert!(second.points.iter().any(|p| p.x > 34.9));
    }
    #[test]
    fn an_extrude_generator_follows_its_sketch_profile_and_saves_no_pipe_settings() {
        use serde_json::json;
        use solidcraft_feature_forms::{pipe_network::PipeSettings, profile_extrusion::ExtrudeSettings};
        use solidcraft_kernel::api::{Plane, Vec2};
        let mut sketch = solidcraft_sketch::Sketch::new();
        sketch.add_circle(Vec2::new(5.0, 0.0), 10.0, None, Some("rim")).unwrap();
        let report = solidcraft_sketch::solve(&mut sketch);
        let solved = crate::SolvedSketch {
            guessed_side_names: false,
            feature: 7,
            name: "Profile".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles: Vec::new(),
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        let settings = ExtrudeSettings { distance: -4.0, segments: 16, layers: 2, ..Default::default() };
        let pipe = Pipe {
            source: PipeSource::from_sketch(&solved, &[]).unwrap(),
            settings: PipeSettings::default(),
            follow_path: true,
            generator: Some(Generator::Extrude(settings.clone())),
        };
        let mut state = crate::ModelState::default();
        state.sketches.push(std::sync::Arc::new(solved));
        let doc = crate::Document::default();
        let built = pipe.rebuild(&SourceModel::new(&doc, 0, &state, &state)).unwrap();
        // Three rings of 16 and two caps of 4 by 4 quads with 3 by 3 controls inside; a
        // generator has no pipe segments.
        assert_eq!((built.cage.points.len(), built.cage.faces.len()), (3 * 16 + 2 * 9, 2 * 16 + 2 * 16));
        assert!(built.segments.is_empty());
        // A negative distance goes against the sketch plane's normal: from z = 0 to z = -4.
        let reach = |cage: &Cage, of: fn(&crate::kernel::api::Vec3) -> f64| {
            cage.points.iter().map(of).fold([f64::MAX, f64::MIN], |[low, high], value| [low.min(value), high.max(value)])
        };
        assert_eq!(reach(&built.cage, |p| p.z), [-4.0, 0.0]);
        // The ring's controls lie outside the circle they round off to: 10 * 6 / (4 + 2 cos 22.5 degrees) = 10.26 mm from the centre.
        let [low, high] = reach(&built.cage, |p| p.x);
        assert!((low + 5.26).abs() < 0.01 && (high - 15.26).abs() < 0.01, "{low} {high}");
        // The cage follows the sketch until it is sculpted.
        let solved = std::sync::Arc::make_mut(&mut state.sketches[0]);
        let solidcraft_sketch::CurveKind::Circle { r, .. } = &mut solved.sketch.curves[0].kind else { panic!("circle") };
        *r = 20.0;
        let wider = pipe.recompute(&built.cage, &SourceModel::new(&doc, 0, &state, &state)).unwrap();
        let [low, high] = reach(&wider, |p| p.x);
        assert!((low + 15.52).abs() < 0.01 && (high - 25.52).abs() < 0.01, "{low} {high}");
        let mut frozen = pipe.clone();
        frozen.follow_path = false;
        assert_eq!(frozen.recompute(&built.cage, &SourceModel::new(&doc, 0, &state, &state)).unwrap(), built.cage);
        // A triangle drawn clockwise about the sketch plane's normal still goes along that normal.
        let mut sketch = solidcraft_sketch::Sketch::new();
        for (id, [from, to]) in [("a", [[0.0, 0.0], [0.0, 40.0]]), ("b", [[0.0, 40.0], [30.0, 0.0]]), ("c", [[30.0, 0.0], [0.0, 0.0]])] {
            sketch.add_line(Vec2::new(from[0], from[1]), Vec2::new(to[0], to[1]), None, None, Some(id)).unwrap();
        }
        let report = solidcraft_sketch::solve(&mut sketch);
        let solved = crate::SolvedSketch {
            guessed_side_names: false,
            feature: 8,
            name: "Triangle".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles: Vec::new(),
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        let triangle = Pipe {
            source: PipeSource::from_sketch(&solved, &[]).unwrap(),
            generator: Some(Generator::Extrude(ExtrudeSettings { distance: 5.0, segments: 6, caps: false, ..Default::default() })),
            ..pipe.clone()
        };
        state.sketches.push(std::sync::Arc::new(solved));
        assert_eq!(reach(&triangle.rebuild(&SourceModel::new(&doc, 0, &state, &state)).unwrap().cage, |p| p.z), [0.0, 5.0]);
        // The generator is saved beside the source, without the pipe settings it does not read.
        let saved = serde_json::to_value(&pipe).unwrap();
        let expected = json!({
            "source": {"kind": "sketch", "sketch": 7, "curves": ["rim"]},
            "follow_path": true,
            "generator": {"extrude": {"distance": -4.0, "symmetric": false, "segments": 16, "layers": 2, "corner_angle": 30.0, "caps": true}}
        });
        assert_eq!(saved, expected);
        assert_eq!(serde_json::from_value::<Pipe>(saved).unwrap(), pipe);
        // A pipe saves what it always did, and a design saved before generators reads as a pipe.
        let round = Pipe { generator: None, settings: PipeSettings { diameter: 2.0, ..Default::default() }, ..pipe.clone() };
        let saved = serde_json::to_value(&round).unwrap();
        let expected = json!({
            "source": {"kind": "sketch", "sketch": 7, "curves": ["rim"]},
            "settings": {"diameter": 2.0, "section_density": 1, "path_samples": 3, "overrides": {}},
            "follow_path": true
        });
        assert_eq!(saved, expected);
        assert_eq!(serde_json::from_value::<Pipe>(saved).unwrap(), round);
        // Only a generator may leave the pipe settings out: a pipe's record without them is not read,
        // and neither is one with a key that is not a pipe's. A generator's record may still have them.
        let source = json!({"kind": "sketch", "sketch": 7, "curves": ["rim"]});
        let bare = serde_json::from_value::<Pipe>(json!({"source": source, "follow_path": true}));
        assert!(bare.unwrap_err().to_string().contains("missing field `settings`"));
        let extra = serde_json::from_value::<Pipe>(json!({"source": source, "settings": {}, "follow_path": true, "spacing": 1}));
        assert!(extra.unwrap_err().to_string().contains("unknown field `spacing`"));
        let both = json!({"source": source, "settings": {"diameter": 2.0}, "follow_path": true, "generator": {"extrude": {"distance": -4.0}}});
        assert_eq!(serde_json::from_value::<Pipe>(both).unwrap(), Pipe { settings: round.settings.clone(), ..pipe.clone() });
        // Settings out of range are refused before anything is built, and an unknown generator is not read.
        let wrong = Pipe { generator: Some(Generator::Extrude(ExtrudeSettings { segments: 2, ..settings })), ..pipe.clone() };
        assert!(wrong.validate().unwrap_err().to_string().contains("3 to 256 segments"));
        let unknown = json!({"source": {"kind": "sketch", "sketch": 7, "curves": ["rim"]}, "follow_path": true, "generator": {"twirl": {}}});
        assert!(serde_json::from_value::<Pipe>(unknown).unwrap_err().to_string().contains("unknown variant `twirl`"));
    }
    #[test]
    fn a_revolve_generator_follows_its_profile_and_the_sketch_of_its_axis() {
        use crate::walk::{Geo, Ref, Walk};
        use crate::{AxisRef, Dir};
        use serde_json::json;
        use solidcraft_feature_forms::{pipe_network::PipeSettings, profile_revolution::RevolveSettings};
        use solidcraft_kernel::api::{Plane, Vec2, Vec3};
        let solved = |feature: u64, name: &str, lines: &[(&str, [[f64; 2]; 2])]| {
            let mut sketch = solidcraft_sketch::Sketch::new();
            for (id, [from, to]) in lines {
                sketch.add_line(Vec2::new(from[0], from[1]), Vec2::new(to[0], to[1]), None, None, Some(id)).unwrap();
            }
            let report = solidcraft_sketch::solve(&mut sketch);
            crate::SolvedSketch {
                guessed_side_names: false,
                feature,
                name: name.into(),
                plane: Plane::XY,
                sketch,
                report,
                profiles: Vec::new(),
                profiles_3d: Vec::new(),
                ends: Default::default(),
            }
        };
        // A rectangle from 10 to 20 mm beside the Y axis and 20 mm along it, and in a second
        // sketch a line along the Y axis.
        let corners = [[10.0, 0.0], [20.0, 0.0], [20.0, 20.0], [10.0, 20.0]];
        let sides =
            [("a", [corners[0], corners[1]]), ("b", [corners[1], corners[2]]), ("c", [corners[2], corners[3]]), ("d", [corners[3], corners[0]])];
        let profile = solved(7, "Profile", &sides);
        let axis = solved(8, "Axis", &[("axis", [[0.0, 0.0], [0.0, 30.0]])]);
        let settings = RevolveSettings { segments: 12, ..Default::default() };
        let source = PipeSource::from_sketch(&profile, &[]).unwrap();
        let turned = |axis: AxisRef, settings: &RevolveSettings| Pipe {
            source: source.clone(),
            settings: PipeSettings::default(),
            follow_path: true,
            generator: Some(Generator::Revolve(Revolve { axis, settings: settings.clone() })),
        };
        let about = |axis: AxisRef| turned(axis, &settings);
        // The axis is a solid Revolve's: here the line of the second sketch.
        let pipe = about(AxisRef::SketchLine { curve: "axis".into(), sketch: Some(8) });
        let doc = crate::Document::default();
        let mut state = crate::ModelState::default();
        state.sketches.push(std::sync::Arc::new(profile));
        state.sketches.push(std::sync::Arc::new(axis));
        let built = pipe.rebuild(&SourceModel::new(&doc, 0, &state, &state)).unwrap();
        // Sixteen rings of twelve controls and as many quads; a generator has no pipe segments.
        assert_eq!((built.cage.points.len(), built.cage.faces.len()), (16 * 12, 16 * 12));
        assert!(built.segments.is_empty());
        let reach = |cage: &Cage, of: fn(&Vec3) -> f64| {
            cage.points.iter().map(of).fold([f64::MAX, f64::MIN], |[low, high], value| [low.min(value), high.max(value)])
        };
        // The rings' controls lie outside the circles they round off to, 3 / (2 + cos 22.5 degrees)
        // = 1.026034 of their radius: the widest 20.52 mm from the Y axis. Along the axis the
        // rectangle's sharp corners keep their place.
        let [low, high] = reach(&built.cage, |p| p.x);
        assert!((low + 20.5207).abs() < 1e-3 && (high - 20.5207).abs() < 1e-3, "{low} {high}");
        let [low, high] = reach(&built.cage, |p| p.y);
        assert!(low.abs() < 1e-9 && (high - 20.0).abs() < 1e-9, "{low} {high}");
        // The cage follows the sketch of its axis: about a line 5 mm beside the Y axis the widest
        // circle is 15 mm, so the controls reach from 5 - 15.39 to 5 + 15.39 mm.
        let moved = std::sync::Arc::make_mut(&mut state.sketches[1]);
        let solidcraft_sketch::CurveKind::Line { a, b } = moved.sketch.curves[0].kind else { panic!("line") };
        moved.sketch.points[a].pos.x = 5.0;
        moved.sketch.points[b].pos.x = 5.0;
        let model = SourceModel::new(&doc, 0, &state, &state);
        let beside = pipe.recompute(&built.cage, &model).unwrap();
        let [low, high] = reach(&beside, |p| p.x);
        assert!((low + 10.3905).abs() < 1e-3 && (high - 20.3905).abs() < 1e-3, "{low} {high}");
        let mut frozen = pipe.clone();
        frozen.follow_path = false;
        assert_eq!(frozen.recompute(&built.cage, &model).unwrap(), built.cage);
        // Without the sketch of its axis there is no turn, and the refusal names that sketch.
        let mut alone = state.clone();
        alone.sketches.truncate(1);
        let error = pipe.rebuild(&SourceModel::new(&doc, 0, &alone, &alone)).err().unwrap().to_string();
        assert!(error.contains("unknown sketch 8 (it must come earlier in the timeline)"), "{error}");
        // The Form names the sketch of its profile. Its axis names what a solid Revolve's names:
        // a construction axis by its feature, and no sketch for a line of one.
        let definition = Definition {
            imported: None,
            pipe: Some(Box::new(pipe.clone())),
            profile: None,
            matching: None,
            placement: Default::default(),
            cage: built.cage.clone(),
            parameters: Parameters::default(),
            symmetry: None,
            hierarchy: None,
            frozen: Default::default(),
            result: None,
        };
        let names = |definition: &Definition| {
            let mut named = Vec::new();
            definition.walk_refs(&mut |item| match item {
                Ref::Sketch(sketch) => named.push(("sketch", sketch.0)),
                Ref::Feature(feature) => named.push(("feature", feature.0)),
                _ => {}
            });
            named
        };
        assert_eq!(names(&definition), [("sketch", 7)]);
        let built_on = about(AxisRef::Construction { feature: 9.into() });
        assert_eq!(names(&Definition { pipe: Some(Box::new(built_on)), ..definition.clone() }), [("sketch", 7), ("feature", 9)]);
        // The generator is saved beside the source, without the pipe settings it does not read,
        // and its axis as a solid Revolve saves its own.
        let saved = serde_json::to_value(&pipe).unwrap();
        let expected = json!({
            "source": {"kind": "sketch", "sketch": 7, "curves": ["a", "b", "c", "d"]},
            "follow_path": true,
            "generator": {"revolve": {
                "axis": {"type": "sketch_line", "curve": "axis", "sketch": 8},
                "settings": {"angle": 360.0, "symmetric": false, "segments": 12, "around": 16, "corner_angle": 30.0, "caps": true}
            }}
        });
        assert_eq!(saved, expected);
        assert_eq!(serde_json::from_value::<Pipe>(saved).unwrap(), pipe);
        let near = |a: &Cage, b: &Cage| a.points.len() == b.points.len() && a.points.iter().zip(&b.points).all(|(a, b)| a.dist(*b) < 1e-9);
        // A stated axis is saved as a line. About the line through (5, 0, 0) along Y the turn is
        // the one about the moved sketch line.
        let line = AxisRef::Line { origin: crate::point_expr(Vec3::new(5.0, 0.0, 0.0)), dir: Dir(Vec3::new(0.0, 2.0, 0.0)) };
        let stated = about(line.clone());
        assert!(near(&stated.rebuild(&model).unwrap().cage, &beside));
        let saved = serde_json::to_value(&stated).unwrap();
        assert_eq!(saved["generator"]["revolve"]["axis"], json!({"type": "line", "origin": [5.0, 0.0, 0.0], "dir": [0.0, 2.0, 0.0]}));
        assert_eq!(serde_json::from_value::<Pipe>(saved).unwrap(), stated);
        // Its origin follows a parameter, read with the values of the evaluation. The design
        // itself has no such parameter.
        let follows = about(AxisRef::Line { origin: ["w".into(), "0".into(), "0".into()], dir: Dir(Vec3::Y) });
        let mut names_w = Vec::new();
        follows.walk_exprs(&mut |(_, expression, ..)| names_w.push(expression.to_string()));
        assert_eq!(names_w, ["w", "0", "0"]);
        let values = std::collections::BTreeMap::from([("w".to_string(), crate::expr::Value::length(5.0))]);
        assert!(near(&follows.rebuild(&SourceModel { values: Some(&values), ..model }).unwrap().cage, &beside));
        let error = follows.rebuild(&model).err().unwrap().to_string();
        assert!(error.contains("unknown parameter `w`"), "{error}");
        // The origin and the direction are the record's geometry beside the picks of edges, in
        // the frame of the Form's component. A placement that turns X to Y and moves 10 mm along
        // Z carries both, and the pick of an edge the profile turns about.
        let mut walked = Vec::new();
        stated.walk_geometry(&mut |item| match item {
            Geo::Placement(point) => walked.push(format!("origin {point:?}")),
            Geo::Dir(direction) => walked.push(format!("direction {direction:?}")),
            _ => {}
        });
        assert_eq!(walked.len(), 2, "{walked:?}");
        let quarter = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 10.0, 1.0]];
        let mut moved = line.clone();
        moved.transform_geometry(&quarter);
        assert_eq!(moved, AxisRef::Line { origin: crate::point_expr(Vec3::new(0.0, 5.0, 10.0)), dir: Dir(Vec3::new(-2.0, 0.0, 0.0)) });
        // The picks of an edit session are the world's: an edge's goes there and back, and an
        // axis that is no pick stays in the Form's component.
        let edge = |at: Vec3| AxisRef::Model { geo: crate::construct::GeoRef::Edge { at, name: None } };
        let mut picked = about(edge(Vec3::new(5.0, 0.0, 0.0)));
        picked.transform_picks(&quarter);
        assert_eq!(picked.axis(), Some(&edge(Vec3::new(0.0, 5.0, 10.0))));
        let mut placed = stated.clone();
        placed.transform_picks(&quarter);
        assert_eq!(placed, stated);
        // The sketch's own Y axis and the component's are the same line here, and each turns as
        // the sketch line along it does. The component's Z axis is not in the sketch plane, and
        // neither is a line 5 mm above it.
        let whole = about(AxisRef::SketchLine { curve: "axis".into(), sketch: Some(8) });
        let straight = std::sync::Arc::make_mut(&mut state.sketches[1]);
        let solidcraft_sketch::CurveKind::Line { a, b } = straight.sketch.curves[0].kind else { panic!("line") };
        straight.sketch.points[a].pos.x = 0.0;
        straight.sketch.points[b].pos.x = 0.0;
        let model = SourceModel::new(&doc, 0, &state, &state);
        let about_line = whole.rebuild(&model).unwrap().cage;
        assert_eq!(about_line, built.cage);
        for axis in [AxisRef::SketchAxis { axis: "y".into() }, AxisRef::World { axis: "Y".into() }] {
            assert!(near(&about(axis.clone()).rebuild(&model).unwrap().cage, &about_line), "{axis:?}");
        }
        let error = about(AxisRef::World { axis: "Z".into() }).rebuild(&model).err().unwrap().to_string();
        assert!(error.contains("the Z axis does not lie in the sketch plane"), "{error}");
        let above = AxisRef::Line { origin: crate::point_expr(Vec3::new(0.0, 0.0, 5.0)), dir: Dir(Vec3::Y) };
        let error = about(above).rebuild(&model).err().unwrap().to_string();
        assert!(error.contains("the revolve axis does not lie in the sketch plane"), "{error}");
        // A positive angle turns the profile to the side the sketch plane's normal points to,
        // as a solid Revolve does, whichever way the axis points: a quarter turn of the rectangle
        // beside the Y axis of the XY plane goes from z = 0 up to the plane through the axis where
        // its far side stands at z = 20, and a negative one down to z = -20.
        let quarter_turn = |angle: f64, y: f64| {
            let axis = AxisRef::Line { origin: crate::point_expr(Vec3::ZERO), dir: Dir(Vec3::new(0.0, y, 0.0)) };
            let cage = turned(axis, &RevolveSettings { angle, ..settings.clone() }).rebuild(&model).unwrap().cage;
            reach(&cage, |p| p.z)
        };
        for y in [1.0, -1.0] {
            let [low, high] = quarter_turn(90.0, y);
            assert!(low.abs() < 1e-9 && (high - 20.0).abs() < 0.7, "{y}: {low} {high}");
            let [low, high] = quarter_turn(-90.0, y);
            assert!(high.abs() < 1e-9 && (low + 20.0).abs() < 0.7, "{y}: {low} {high}");
        }
        // A side of the rectangle may be its axis and is then no part of the profile: the other
        // three sides turn into a cylinder. Of their 13 stations two at each end make a pole's
        // grid of nine controls, which leaves nine rings of sixteen.
        let own = about(AxisRef::SketchLine { curve: "c".into(), sketch: None });
        let cylinder = own.rebuild(&model).unwrap().cage;
        assert_eq!((cylinder.points.len(), cylinder.faces.len()), (9 * 16 + 2 * 9, 8 * 16 + 2 * 16));
        // A line through the rectangle is no axis for it, and a curve that is no line none at all.
        let through = about(AxisRef::Line { origin: crate::point_expr(Vec3::new(15.0, 0.0, 0.0)), dir: Dir(Vec3::Y) });
        let error = through.rebuild(&model).err().unwrap().to_string();
        assert!(error.contains("one half-plane beside the axis"), "{error}");
        let error = about(AxisRef::SketchLine { curve: "gone".into(), sketch: None }).rebuild(&model).err().unwrap().to_string();
        assert!(error.contains("unknown sketch line `gone`"), "{error}");
        let error = about(AxisRef::Line { origin: crate::point_expr(Vec3::ZERO), dir: Dir(Vec3::ZERO) }).rebuild(&model).err().unwrap().to_string();
        assert!(error.contains("revolve axis has no direction"), "{error}");
        // Settings out of range are refused before anything is built; a revolve without its axis
        // or its settings, with a key of its own it does not know, and an unknown generator are not read.
        let wrong = turned(line, &RevolveSettings { around: 2, ..settings.clone() });
        assert!(wrong.validate().unwrap_err().to_string().contains("1 to 256 around the axis (at least 3 for a full turn)"));
        let source = json!({"kind": "sketch", "sketch": 7, "curves": ["a"]});
        let record =
            |generator: serde_json::Value| serde_json::from_value::<Pipe>(json!({"source": source, "follow_path": true, "generator": generator}));
        let axis = json!({"type": "line", "origin": [0, 0, 0], "dir": [0, 1, 0]});
        assert!(record(json!({"revolve": {"axis": axis, "settings": {}}})).is_ok());
        assert!(record(json!({"revolve": {}})).unwrap_err().to_string().contains("missing field `axis`"));
        assert!(record(json!({"revolve": {"axis": axis}})).unwrap_err().to_string().contains("missing field `settings`"));
        assert!(
            record(json!({"revolve": {"axis": axis, "settings": {}, "circular": true}}))
                .unwrap_err()
                .to_string()
                .contains("unknown field `circular`")
        );
        assert!(
            record(json!({"revolve": {"axis": axis, "settings": {"circular": true}}})).unwrap_err().to_string().contains("unknown field `circular`")
        );
        assert!(record(json!({"revolve": {"axis": {"point": [0, 0, 0]}, "settings": {}}})).is_err());
        assert!(record(json!({"twirl": {}})).unwrap_err().to_string().contains("unknown variant `twirl`"));
    }
    #[test]
    fn a_sweep_generator_follows_its_profile_and_the_sketch_of_its_path() {
        use crate::walk::{Ref, Walk};
        use serde_json::json;
        use solidcraft_feature_forms::{pipe_network::PipeSettings, profile_sweep::SweepSettings};
        use solidcraft_kernel::api::{Plane, Vec2, Vec3};
        let solved = |feature: u64, name: &str, plane: Plane, lines: &[(&str, [[f64; 2]; 2])]| {
            let mut sketch = solidcraft_sketch::Sketch::new();
            for (id, [from, to]) in lines {
                sketch.add_line(Vec2::new(from[0], from[1]), Vec2::new(to[0], to[1]), None, None, Some(id)).unwrap();
            }
            let report = solidcraft_sketch::solve(&mut sketch);
            crate::SolvedSketch {
                feature,
                name: name.into(),
                plane,
                sketch,
                report,
                profiles: Vec::new(),
                profiles_3d: Vec::new(),
                ends: Default::default(),
                guessed_side_names: false,
            }
        };
        // The square of side 10 about the origin of the XY plane, and in a second sketch, on the
        // XZ plane whose vertical runs down the Z axis, the line from the origin 30 mm up Z.
        let corners = [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
        let sides =
            [("a", [corners[0], corners[1]]), ("b", [corners[1], corners[2]]), ("c", [corners[2], corners[3]]), ("d", [corners[3], corners[0]])];
        let profile = solved(7, "Profile", Plane::XY, &sides);
        let path = solved(8, "Path", Plane::XZ, &[("up", [[0.0, 0.0], [0.0, -30.0]])]);
        let settings = SweepSettings { segments: 4, along: 3, ..Default::default() };
        let pipe = Pipe {
            source: PipeSource::from_sketch(&profile, &[]).unwrap(),
            settings: PipeSettings::default(),
            follow_path: true,
            generator: Some(Generator::Sweep(Sweep { path: PipeSource::from_sketch(&path, &[]).unwrap(), settings: settings.clone() })),
        };
        let doc = crate::Document::default();
        let mut state = crate::ModelState::default();
        state.sketches.push(std::sync::Arc::new(profile));
        state.sketches.push(std::sync::Arc::new(path));
        let built = pipe.rebuild(&SourceModel::new(&doc, 0, &state, &state)).unwrap();
        // Four rings of the square's corners, 10 mm apart up Z, and a quad at each end; a
        // generator has no pipe segments.
        assert_eq!((built.cage.points.len(), built.cage.faces.len()), (4 * 4, 3 * 4 + 2));
        assert!(built.segments.is_empty());
        for (index, point) in built.cage.points.iter().enumerate() {
            let height = 10.0 * (index / 4) as f64;
            assert!((point.x.abs() - 5.0).abs() < 1e-9 && (point.y.abs() - 5.0).abs() < 1e-9 && (point.z - height).abs() < 1e-9, "{index} {point:?}");
        }
        // The cage follows the sketch of its path: with the line 40 mm long the rings stand
        // 40 / 3 mm apart. A sculpted cage stays as it is.
        let longer = std::sync::Arc::make_mut(&mut state.sketches[1]);
        let solidcraft_sketch::CurveKind::Line { b, .. } = longer.sketch.curves[0].kind else { panic!("line") };
        longer.sketch.points[b].pos.y = -40.0;
        let model = SourceModel::new(&doc, 0, &state, &state);
        let along = pipe.recompute(&built.cage, &model).unwrap();
        assert!(along.points.iter().enumerate().all(|(index, point)| (point.z - 40.0 / 3.0 * (index / 4) as f64).abs() < 1e-9));
        let mut frozen = pipe.clone();
        frozen.follow_path = false;
        assert_eq!(frozen.recompute(&built.cage, &model).unwrap(), built.cage);
        // Without the sketch of its path there is no sweep, and the refusal says which is missing.
        let mut alone = state.clone();
        alone.sketches.truncate(1);
        let error = pipe.rebuild(&SourceModel::new(&doc, 0, &alone, &alone)).err().unwrap().to_string();
        assert!(error.contains("the path's sketch is missing"), "{error}");
        // A path of three lines from one point branches there.
        let mut branched = state.clone();
        let fork = [("up", [[0.0, 0.0], [0.0, -30.0]]), ("left", [[0.0, -30.0], [-10.0, -40.0]]), ("right", [[0.0, -30.0], [10.0, -40.0]])];
        let forked = solved(8, "Path", Plane::XZ, &fork);
        let on_fork = Pipe {
            generator: Some(Generator::Sweep(Sweep { path: PipeSource::from_sketch(&forked, &[]).unwrap(), settings: settings.clone() })),
            ..pipe.clone()
        };
        branched.sketches[1] = std::sync::Arc::new(forked);
        let error = on_fork.rebuild(&SourceModel::new(&doc, 0, &branched, &branched)).err().unwrap().to_string();
        assert!(
            error.contains("a Form Sweep path is one chain of curves without branches, and 3 ends of these curves meet in one point: select the curves of one path"),
            "{error}"
        );
        // Another path, or none, is another set of sources; the same two are the same.
        let elsewhere = Pipe {
            generator: Some(Generator::Sweep(Sweep {
                path: PipeSource::from_sketch(&solved(9, "Other", Plane::XZ, &fork), &[]).unwrap(),
                settings: settings.clone(),
            })),
            ..pipe.clone()
        };
        let extruded = Pipe { generator: None, ..pipe.clone() };
        assert!(pipe.same_sources(&pipe.clone()));
        assert!(!pipe.same_sources(&elsewhere) && !pipe.same_sources(&extruded) && !extruded.same_sources(&pipe));
        // The Form names the sketches of its profile and of its path.
        let definition = Definition {
            imported: None,
            pipe: Some(Box::new(pipe.clone())),
            profile: None,
            matching: None,
            placement: Default::default(),
            cage: built.cage.clone(),
            parameters: Parameters::default(),
            symmetry: None,
            hierarchy: None,
            frozen: Default::default(),
            result: None,
        };
        let mut named = Vec::new();
        definition.walk_refs(&mut |item| {
            if let Ref::Sketch(sketch) = item {
                named.push(sketch.0);
            }
        });
        assert_eq!(named, [7, 8]);
        // The generator is saved beside the source, without the pipe settings it does not read.
        let saved = serde_json::to_value(&pipe).unwrap();
        let expected = json!({
            "source": {"kind": "sketch", "sketch": 7, "curves": ["a", "b", "c", "d"]},
            "follow_path": true,
            "generator": {"sweep": {
                "path": {"kind": "sketch", "sketch": 8, "curves": ["up"]},
                "settings": {"segments": 4, "along": 3, "corner_angle": 30.0, "twist": 0.0, "scale": 1.0, "caps": true}
            }}
        });
        assert_eq!(saved, expected);
        assert_eq!(serde_json::from_value::<Pipe>(saved).unwrap(), pipe);
        // The picks of an edit session are the world's, in the path's edges as in the profile's.
        let edges = |at: Vec3| PipeSource::Edges { body: "Rail".into(), edges: vec![crate::forms::NamedEdge { name: "e1".into(), pick: at }] };
        let mut picked = Pipe { generator: Some(Generator::Sweep(Sweep { path: edges(Vec3::X), settings: settings.clone() })), ..pipe.clone() };
        let quarter = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 10.0, 1.0]];
        picked.transform_picks(&quarter);
        assert_eq!(picked.path(), Some(&edges(Vec3::new(0.0, 1.0, 10.0))));
        // A renumbered sketch is renumbered in the path as in the source, and the picks of the
        // path's edges move with the geometry.
        let mut renumbered = pipe.clone();
        renumbered.walk_refs_mut(&mut |item| {
            if let Ref::Sketch(sketch) = item {
                sketch.0 += 10;
            }
        });
        let sketches: Vec<u64> = renumbered
            .sources()
            .filter_map(|source| match source {
                PipeSource::Sketch { sketch, .. } => Some(sketch.0),
                PipeSource::Edges { .. } => None,
            })
            .collect();
        assert_eq!(sketches, [17, 18]);
        picked.walk_geometry_mut(&mut |item| {
            if let crate::walk::Geo::Pos(at) = item {
                *at += Vec3::X;
            }
        });
        assert_eq!(picked.path(), Some(&edges(Vec3::new(1.0, 1.0, 10.0))));
        // Settings out of range are refused before anything is built; a sweep without its path
        // or its settings, or with a key of its own it does not know, is not read.
        let wrong = Pipe {
            generator: Some(Generator::Sweep(Sweep { path: edges(Vec3::X), settings: SweepSettings { scale: 0.0, ..settings.clone() } })),
            ..pipe.clone()
        };
        assert!(wrong.validate().unwrap_err().to_string().contains("an end scale of 0.01 to 100"));
        // The path is a source as the profile is, of at most 128 curves.
        let many = PipeSource::Sketch { sketch: crate::SketchId(8), curves: (0..129).map(|i| format!("c{i}")).collect() };
        let long = Pipe { generator: Some(Generator::Sweep(Sweep { path: many, settings: settings.clone() })), ..pipe.clone() };
        assert!(long.validate().unwrap_err().to_string().contains("a Form takes at most 128 sketch curves"));
        let source = json!({"kind": "sketch", "sketch": 7, "curves": ["a"]});
        let record =
            |generator: serde_json::Value| serde_json::from_value::<Pipe>(json!({"source": source, "follow_path": true, "generator": generator}));
        let line = json!({"kind": "sketch", "sketch": 8, "curves": ["up"]});
        assert!(record(json!({"sweep": {"path": line, "settings": {}}})).is_ok());
        assert!(record(json!({"sweep": {"settings": {}}})).unwrap_err().to_string().contains("missing field `path`"));
        assert!(record(json!({"sweep": {"path": line}})).unwrap_err().to_string().contains("missing field `settings`"));
        assert!(record(json!({"sweep": {"path": line, "settings": {}, "rail": 1}})).unwrap_err().to_string().contains("unknown field `rail`"));
        assert!(record(json!({"sweep": {"path": line, "settings": {"rail": 1}}})).unwrap_err().to_string().contains("unknown field `rail`"));
    }
    #[test]
    fn a_loft_generator_follows_every_section_and_saves_them_beside_the_source() {
        use crate::walk::{Geo, Ref, Walk};
        use serde_json::json;
        use solidcraft_feature_forms::{pipe_network::PipeSettings, profile_loft::LoftSettings};
        use solidcraft_kernel::api::{Plane, Vec2, Vec3};
        // A circle of radius 10 about the Z axis in sketch 7 on XY and in sketch 8 on the plane
        // 30 mm above it.
        let circle = |feature: u64, z: f64| {
            let mut sketch = solidcraft_sketch::Sketch::new();
            sketch.add_circle(Vec2::new(0.0, 0.0), 10.0, None, Some("rim")).unwrap();
            let report = solidcraft_sketch::solve(&mut sketch);
            crate::SolvedSketch {
                feature,
                name: format!("Section {feature}"),
                plane: Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY },
                sketch,
                report,
                profiles: Vec::new(),
                profiles_3d: Vec::new(),
                ends: Default::default(),
                guessed_side_names: false,
            }
        };
        let (low, high) = (circle(7, 0.0), circle(8, 30.0));
        let pipe = Pipe {
            source: PipeSource::from_sketch(&low, &[]).unwrap(),
            settings: PipeSettings::default(),
            follow_path: true,
            generator: Some(Generator::Loft(Loft {
                sections: vec![PipeSource::from_sketch(&high, &[]).unwrap()],
                settings: LoftSettings::default(),
            })),
        };
        let doc = crate::Document::default();
        let mut state = crate::ModelState::default();
        state.sketches.push(std::sync::Arc::new(low));
        state.sketches.push(std::sync::Arc::new(high));
        let built = pipe.rebuild(&SourceModel::new(&doc, 0, &state, &state)).unwrap();
        // Seventeen rings of 16 and two caps of 4 by 4 quads with 3 by 3 controls inside; a
        // generator has no pipe segments.
        assert_eq!((built.cage.points.len(), built.cage.faces.len()), (17 * 16 + 2 * 9, 16 * 16 + 2 * 16));
        assert!(built.segments.is_empty());
        let reach = |cage: &Cage, of: fn(&Vec3) -> f64| {
            cage.points.iter().map(of).fold([f64::MAX, f64::MIN], |[low, high], value| [low.min(value), high.max(value)])
        };
        let [bottom, top] = reach(&built.cage, |p| p.z);
        assert!(bottom.abs() < 1e-9 && (top - 30.0).abs() < 1e-9, "{bottom} {top}");
        // A ring's controls lie outside the circle they round off to, 3 / (2 + cos 22.5 degrees)
        // = 1.026034 of its radius.
        let [low_x, high_x] = reach(&built.cage, |p| p.x);
        assert!((low_x + 10.2603).abs() < 1e-3 && (high_x - 10.2603).abs() < 1e-3, "{low_x} {high_x}");
        // The cage follows the second sketch: at radius 20 the top ring reaches 20.52 mm out.
        let solved = std::sync::Arc::make_mut(&mut state.sketches[1]);
        let solidcraft_sketch::CurveKind::Circle { r, .. } = &mut solved.sketch.curves[0].kind else { panic!("circle") };
        *r = 20.0;
        let model = SourceModel::new(&doc, 0, &state, &state);
        let wider = pipe.recompute(&built.cage, &model).unwrap();
        let [_, high_x] = reach(&wider, |p| p.x);
        assert!((high_x - 20.5207).abs() < 1e-3, "{high_x}");
        let mut frozen = pipe.clone();
        frozen.follow_path = false;
        assert_eq!(frozen.recompute(&built.cage, &model).unwrap(), built.cage);
        // Without the second sketch there is no loft, and the refusal names the section.
        let mut alone = state.clone();
        alone.sketches.truncate(1);
        let error = pipe.rebuild(&SourceModel::new(&doc, 0, &alone, &alone)).err().unwrap().to_string();
        assert!(error.contains("section 2: the section's sketch is missing"), "{error}");
        // The same sources are every section in order, whatever the settings.
        fn loft_of(pipe: &mut Pipe) -> &mut Loft {
            let Some(Generator::Loft(loft)) = &mut pipe.generator else { panic!("a loft") };
            loft
        }
        let mut other = pipe.clone();
        loft_of(&mut other).settings.segments = 8;
        assert!(pipe.same_sources(&other));
        loft_of(&mut other).sections[0] = PipeSource::Sketch { sketch: crate::SketchId(9), curves: vec!["rim".into()] };
        assert!(!pipe.same_sources(&other));
        loft_of(&mut other).sections.clear();
        assert!(!pipe.same_sources(&other) && !other.same_sources(&pipe));
        // The Form names both sketches, and a rename reaches both.
        let mut definition = Definition {
            imported: None,
            pipe: Some(Box::new(pipe.clone())),
            profile: None,
            matching: None,
            placement: Default::default(),
            cage: built.cage.clone(),
            parameters: Parameters::default(),
            symmetry: None,
            hierarchy: None,
            frozen: Default::default(),
            result: None,
        };
        let names = |definition: &Definition| {
            let mut named = Vec::new();
            definition.walk_refs(&mut |item| {
                if let Ref::Sketch(sketch) = item {
                    named.push(sketch.0);
                }
            });
            named
        };
        assert_eq!(names(&definition), [7, 8]);
        definition.walk_refs_mut(&mut |item| {
            if let Ref::Sketch(sketch) = item {
                sketch.0 += 100;
            }
        });
        assert_eq!(names(&definition), [107, 108]);
        // A section of CAD edges has its picks walked and carried as the source's are.
        let edges = PipeSource::Edges { body: "Body 1".into(), edges: vec![NamedEdge { name: "f3:e1".into(), pick: Vec3::new(1.0, 2.0, 3.0) }] };
        let mut on_body =
            Pipe { generator: Some(Generator::Loft(Loft { sections: vec![edges], settings: LoftSettings::default() })), ..pipe.clone() };
        let mut picks = Vec::new();
        on_body.walk_geometry(&mut |item| {
            if let Geo::Pos(pick) = item {
                picks.push(*pick);
            }
        });
        assert_eq!(picks, [Vec3::new(1.0, 2.0, 3.0)]);
        let shifted = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.5, 0.0, 0.0, 1.0]];
        on_body.transform_picks(&shifted);
        let moved = on_body.sources().find_map(|source| match source {
            PipeSource::Edges { edges, .. } => edges.first().map(|edge| edge.pick),
            PipeSource::Sketch { .. } => None,
        });
        assert_eq!(moved, Some(Vec3::new(1.5, 2.0, 3.0)));
        on_body.walk_geometry_mut(&mut |item| {
            if let Geo::Pos(pick) = item {
                pick.z = 9.0;
            }
        });
        let Some(Generator::Loft(loft)) = &on_body.generator else { panic!("a loft") };
        let PipeSource::Edges { edges, .. } = &loft.sections[0] else { panic!("edges") };
        assert_eq!(edges[0].pick, Vec3::new(1.5, 2.0, 9.0));
        // The generator is saved beside the source, without the pipe settings it does not read.
        let saved = serde_json::to_value(&pipe).unwrap();
        let expected = json!({
            "source": {"kind": "sketch", "sketch": 7, "curves": ["rim"]},
            "follow_path": true,
            "generator": {"loft": {
                "sections": [{"kind": "sketch", "sketch": 8, "curves": ["rim"]}],
                "settings": {"segments": 16, "layers": 16, "corner_angle": 30.0, "caps": true}
            }}
        });
        assert_eq!(saved, expected);
        assert_eq!(serde_json::from_value::<Pipe>(saved).unwrap(), pipe);
        // A loft joins 2 to 32 sections, with settings in range; a record without its sections,
        // or with a key it does not know, is not read.
        let section = PipeSource::Sketch { sketch: crate::SketchId(8), curves: vec!["rim".into()] };
        let lofted = |sections: usize, settings: LoftSettings| Pipe {
            generator: Some(Generator::Loft(Loft { sections: vec![section.clone(); sections], settings })),
            ..pipe.clone()
        };
        assert!(lofted(31, LoftSettings::default()).validate().is_ok());
        for sections in [0, 32] {
            let error = lofted(sections, LoftSettings::default()).validate().unwrap_err().to_string();
            assert!(error.contains(&format!("joins 2 to 32 sections, and {} were given", sections + 1)), "{error}");
        }
        let error = lofted(1, LoftSettings { segments: 2, ..LoftSettings::default() }).validate().unwrap_err().to_string();
        assert!(error.contains("3 to 256 segments around the sections"), "{error}");
        // A further section is checked as the source is: one that names no curve is refused.
        let mut empty = lofted(1, LoftSettings::default());
        let Some(Generator::Loft(loft)) = &mut empty.generator else { panic!("a loft") };
        loft.sections[0] = PipeSource::Sketch { sketch: crate::SketchId(8), curves: Vec::new() };
        let error = empty.validate().unwrap_err().to_string();
        assert!(error.contains("1..128 distinct bounded curve identities"), "{error}");
        let source = json!({"kind": "sketch", "sketch": 7, "curves": ["rim"]});
        let record =
            |generator: serde_json::Value| serde_json::from_value::<Pipe>(json!({"source": source, "follow_path": true, "generator": generator}));
        assert!(record(json!({"loft": {"sections": [source], "settings": {}}})).is_ok());
        assert!(record(json!({"loft": {"settings": {}}})).unwrap_err().to_string().contains("missing field `sections`"));
        assert!(record(json!({"loft": {"sections": [], "settings": {}, "rails": []}})).unwrap_err().to_string().contains("unknown field `rails`"));
    }
    #[test]
    fn network_pipe_build_covers_the_prepared_chains_once_in_requested_order() {
        use crate::kernel::api::Vec3;
        use solidcraft_feature_forms::pipe_network::{BranchSettings, Network, PathEdge};
        let geometry = solidcraft_kernel::pipe_geometry().unwrap();
        let network = Network::new(
            geometry,
            vec![
                PathEdge { key: "left".into(), points: vec![Vec3::ZERO, Vec3::X * 10.0] },
                PathEdge { key: "right".into(), points: vec![Vec3::Y * 20.0, Vec3::Y * 20.0 + Vec3::X * 10.0] },
            ],
        )
        .unwrap();
        assert_eq!(network.chains().len(), 2);
        let setting = |chain| BranchSettings { chain, diameter: 2.0, samples: 2 };
        let soft = [solidcraft_feature_forms::pipe_network::EndShape::Soft; 2];
        assert!(network.build(geometry, &[setting(0)], 1, soft).is_err());
        assert!(network.build(geometry, &[setting(0), setting(0)], 1, soft).is_err());
        assert!(network.build(geometry, &[setting(0), setting(2)], 1, soft).is_err());
        let built = network.build(geometry, &[setting(1), setting(0)], 1, soft).unwrap();
        assert_eq!(built.segments.len(), 2);
        assert_eq!(built.segments[0].path, network.sample(geometry, 1, 2).unwrap());
        assert_eq!(built.segments[1].path, network.sample(geometry, 0, 2).unwrap());
        assert!(built.cage.boundary_loops().unwrap().is_empty());
    }

    #[test]
    fn network_pipe_sweeps_have_quad_caps_and_closed_frames_on_nonplanar_paths() {
        use crate::kernel::api::Vec3;
        use solidcraft_feature_forms::pipe_network::swept_path;
        let geometry = solidcraft_kernel::pipe_geometry().unwrap();
        let open = [Vec3::ZERO, Vec3::new(0.0, 0.0, 5.0), Vec3::new(3.0, 0.0, 10.0)];
        for density in [1, 2, 3] {
            let cage = swept_path(geometry, &open, 0.8, density, false, [true; 2]).unwrap();
            assert!(cage.boundary_loops().unwrap().is_empty());
            assert!(cage.faces.iter().all(|face| face.len() == 4));
            assert_eq!(cage.faces.len(), 16 * density + 8 * density * density);
            let mesh = cage.mesh(1).unwrap();
            let volume: f64 = mesh
                .triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
                    a.dot(b.cross(c)) / 6.0
                })
                .sum();
            assert!(volume > 0.1);
            let open_end = swept_path(geometry, &open, 0.8, density, false, [false, true]).unwrap();
            let loops = open_end.boundary_loops().unwrap();
            assert_eq!(loops.len(), 1);
            assert_eq!(loops[0].len(), 8 * density);
        }
        let mut loop_points: Vec<_> = (0..32)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / 32.0;
                Vec3::new(8.0 * a.det_cos(), 8.0 * a.det_sin(), (2.0 * a).det_sin())
            })
            .collect();
        loop_points.push(loop_points[0]);
        let cage = swept_path(geometry, &loop_points, 0.5, 2, true, [false; 2]).unwrap();
        assert!(cage.boundary_loops().unwrap().is_empty());
        assert_eq!(cage.faces.len(), 32 * 16);
        assert!(cage.mesh(1).unwrap().normals.iter().all(|p| p.is_finite()));
        assert!(swept_path(geometry, &open, f64::NAN, 1, false, [true; 2]).is_err());
        assert!(swept_path(geometry, &[Vec3::ZERO, Vec3::X, Vec3::ZERO], 0.5, 1, false, [true; 2]).is_err());
        assert!(swept_path(geometry, &open, 0.5, usize::MAX, false, [true; 2]).is_err());
        assert!(swept_path(geometry, &[Vec3::ZERO, Vec3::X, Vec3::ZERO], 0.5, 1, true, [false; 2]).is_err());
    }

    #[test]
    fn network_pipe_junctions_share_quad_rims_for_three_to_six_branches_and_overrides() {
        use super::pipe_network::Network;
        use crate::kernel::api::Vec3;
        use solidcraft_feature_forms::pipe_network::{PathEdge, PipeSettings, SegmentOverride};
        let axes = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
        for directions in [
            vec![Vec3::X, Vec3::new(-0.5, 0.866025403784, 0.0), Vec3::new(-0.5, -0.866025403784, 0.0)],
            vec![Vec3::X, -Vec3::X, Vec3::Y],
            vec![Vec3::X, Vec3::Y, Vec3::Z],
            axes[..4].to_vec(),
            axes[..5].to_vec(),
            axes.to_vec(),
        ] {
            let network = Network::new(
                directions.iter().enumerate().map(|(i, &d)| PathEdge { key: format!("edge{i}"), points: vec![Vec3::ZERO, d * 20.0] }).collect(),
            )
            .unwrap();
            let mut settings = PipeSettings { diameter: 2.0, ..Default::default() };
            settings.overrides.insert(network.chains()[0].key.clone(), SegmentOverride { diameter: Some(3.0), samples: Some(5) });
            let built = network.build(&settings).unwrap();
            assert!(built.cage.faces.iter().all(|f| f.len() == 4));
            assert!(built.cage.boundary_loops().unwrap().is_empty());
            assert_eq!(built.cage.points.len() as i64 - built.cage.edges().unwrap().len() as i64 + built.cage.faces.len() as i64, 2);
            assert_eq!(built.segments[0].diameter, 3.0);
            assert_eq!(built.segments[0].samples, 5);
            assert_eq!(built.segments.len(), directions.len());
            assert!(built.cage.mesh(1).unwrap().normals.iter().all(|p| p.is_finite()));
        }
        let short = Network::new(vec![
            PathEdge { key: "a".into(), points: vec![Vec3::ZERO, Vec3::X] },
            PathEdge { key: "b".into(), points: vec![Vec3::ZERO, Vec3::Y] },
            PathEdge { key: "c".into(), points: vec![Vec3::ZERO, Vec3::Z] },
        ])
        .unwrap();
        assert!(short.build(&PipeSettings::default()).is_err());
        assert!(short.build(&PipeSettings { diameter: f64::INFINITY, ..Default::default() }).is_err());
    }
    #[test]
    fn network_pipe_chains_keep_source_identity_and_distribute_intervals_by_length() {
        use super::pipe_network::Network;
        use crate::kernel::api::Vec3;
        use solidcraft_feature_forms::pipe_network::PathEdge;
        let edge = |key: &str, a: Vec3, b: Vec3| PathEdge { key: key.into(), points: vec![a, b] };
        let source = vec![edge("a", Vec3::ZERO, Vec3::X), edge("b", Vec3::X, Vec3::X * 10.0)];
        let network = Network::new(source.clone()).unwrap();
        assert_eq!(network.chains().len(), 1);
        assert!(!network.chains()[0].closed);
        let points = network.sample(0, 3).unwrap();
        assert_eq!(points.len(), 7);
        assert_eq!(points[0], Vec3::ZERO);
        assert_eq!(points[1], Vec3::X);
        assert_eq!(points[6], Vec3::X * 10.0);
        let uneven =
            Network::new(vec![edge("a", Vec3::ZERO, Vec3::X), edge("b", Vec3::X, Vec3::X * 11.0), edge("c", Vec3::X * 11.0, Vec3::X * 111.0)])
                .unwrap();
        let samples = uneven.sample(0, 3).unwrap();
        assert_eq!(samples.len(), 10);
        assert_eq!(samples[2], Vec3::X * 11.0, "short edges retain one interval each while the long edge receives seven");
        let moved = source
            .into_iter()
            .rev()
            .map(|mut e| {
                for p in &mut e.points {
                    *p += Vec3::Y;
                }
                e
            })
            .collect();
        assert_eq!(Network::new(moved).unwrap().chains()[0].key, network.chains()[0].key);
        let branch =
            Network::new(vec![edge("a", Vec3::ZERO, Vec3::X * 10.0), edge("b", Vec3::ZERO, Vec3::Y * 10.0), edge("c", Vec3::ZERO, Vec3::Z * 10.0)])
                .unwrap();
        assert_eq!(branch.chains().len(), 3);
        assert!(branch.degree().contains(&3));
        let circle = (0..=16)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / 16.0;
                Vec3::new(a.det_cos(), a.det_sin(), 0.0)
            })
            .collect();
        let closed = Network::new(vec![PathEdge { key: "circle".into(), points: circle }]).unwrap();
        assert!(closed.chains()[0].closed);
        assert_eq!(closed.sample(0, 1).unwrap().len(), 4);
        assert!(network.sample(usize::MAX, 3).is_err());
        assert!(network.sample(0, usize::MAX).is_err());
        assert!(Network::new(vec![]).is_err());
        assert!(Network::new(vec![edge("a", Vec3::ZERO, Vec3::X), edge("a", Vec3::Y, Vec3::Z)]).is_err());
    }
    #[test]
    fn network_pipe_cages_fit_closed_cad_at_junctions_and_closed_paths() {
        use super::pipe_network::Network;
        use crate::kernel::api::Vec3;
        use solidcraft_feature_forms::pipe_network::{PathEdge, PipeSettings};
        let mut paths =
            vec![vec![Vec3::X, -Vec3::X, Vec3::Y], vec![Vec3::X, Vec3::new(-0.5, 0.866025403784, 0.0), Vec3::new(-0.5, -0.866025403784, 0.0)]];
        for (id, directions) in paths.drain(..).enumerate() {
            let source =
                directions.iter().enumerate().map(|(i, &d)| PathEdge { key: format!("edge{i}"), points: vec![Vec3::ZERO, d * 20.0] }).collect();
            let network = Network::new(source).unwrap();
            let built = network.build(&PipeSettings { diameter: 2.0, ..Default::default() }).unwrap();
            let definition = Definition {
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                placement: Default::default(),
                cage: built.cage,
                parameters: Parameters { kind: "pipe".into(), dimensions: [2.0; 3], ..Default::default() },
                symmetry: None,
                hierarchy: None,
                frozen: Default::default(),
                result: None,
            };
            let (body, report) = convert(&definition, 0.05).unwrap_or_else(|e| panic!("junction {id}: {e}"));
            assert!(!body.is_surface() && body.validity().is_empty(), "junction {id}");
            assert!(report.solid && crate::kernel::measure(&body).unwrap().volume > 1.0);
        }
        let points = (0..=24)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / 24.0;
                Vec3::new(a.det_cos() * 10.0, a.det_sin() * 10.0, (2.0 * a).det_sin())
            })
            .collect();
        let network = Network::new(vec![PathEdge { key: "closed".into(), points }]).unwrap();
        let built = network.build(&PipeSettings { diameter: 1.0, path_samples: 16, ..Default::default() }).unwrap();
        let definition = Definition {
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            placement: Default::default(),
            cage: built.cage,
            parameters: Parameters { kind: "pipe".into(), dimensions: [1.0; 3], ..Default::default() },
            symmetry: None,
            hierarchy: None,
            frozen: Default::default(),
            result: None,
        };
        let (body, report) = convert(&definition, 0.05).unwrap();
        assert!(!body.is_surface() && body.validity().is_empty() && report.solid);
    }
    #[test]
    fn network_pipe_free_ends_take_their_shapes_and_junction_and_loop_ends_do_not() {
        use super::pipe_network::Network;
        use crate::kernel::api::Vec3;
        use solidcraft_feature_forms::VertexCrease;
        use solidcraft_feature_forms::pipe_network::{EndShape, PathEdge, PipeSettings};
        use std::collections::BTreeSet;
        let edge = |key: &str, points: Vec<Vec3>| PathEdge { key: key.into(), points };
        // One path 40 mm along +X, diameter 10: three intervals, so 4 rings of 8 points (0..32,
        // the start's ring 0..8 and the end's 24..32) and 24 side faces. A closed end adds a
        // 2 by 2 grid: its middle point and 4 faces, the start's grid first.
        let line = Network::new(vec![edge("line", vec![Vec3::ZERO, Vec3::X * 40.0])]).unwrap();
        let cage = |start, end| line.build(&PipeSettings { start, end, ..Default::default() }).unwrap().cage;
        let soft = cage(EndShape::Soft, EndShape::Soft);
        assert_eq!((soft.points.len(), soft.faces.len()), (34, 32));
        assert!(soft.edge_creases.is_empty() && soft.vertex_creases.is_empty());
        assert!(soft.boundary_loops().unwrap().is_empty());
        // A point at the start, one radius back from it, sharp for three levels; the end left open.
        let pointed = cage(EndShape::Point, EndShape::Open);
        assert_eq!((pointed.points.len(), pointed.faces.len()), (33, 28));
        assert!(pointed.points[32].dist(Vec3::new(-5.0, 0.0, 0.0)) < 1e-9, "{:?}", pointed.points[32]);
        assert_eq!(pointed.vertex_creases, [VertexCrease { vertex: 32, sharpness: 3.0 }]);
        assert!(pointed.edge_creases.is_empty());
        let loops = pointed.boundary_loops().unwrap();
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].iter().copied().collect::<BTreeSet<_>>(), (24..32).collect());
        // Flat ends: the soft grids behind sharp rims, the 8 edges of each end ring.
        let flat = cage(EndShape::Flat, EndShape::Flat);
        assert_eq!((flat.points, flat.faces), (soft.points.clone(), soft.faces.clone()));
        let rims: BTreeSet<_> = [0, 24].into_iter().flat_map(|ring| (0..8).map(move |j| [ring + j, ring + (j + 1) % 8])).collect();
        assert_eq!(flat.edge_creases.iter().map(|crease| crease.edge).collect::<BTreeSet<_>>(), rims);
        assert!(flat.edge_creases.iter().all(|crease| crease.sharpness == 10.0) && flat.vertex_creases.is_empty());
        // A round end's pole one radius on from the end, nothing sharp.
        let round = cage(EndShape::Open, EndShape::Round);
        assert!(round.points[32].dist(Vec3::new(45.0, 0.0, 0.0)) < 1e-9, "{:?}", round.points[32]);
        assert!(round.edge_creases.is_empty() && round.vertex_creases.is_empty());
        // Three paths 20 mm out from a junction, diameter 2: only the three far ends are free, and
        // each takes the shape whichever way its chain runs. Points end one radius past them.
        let arms = [Vec3::X, Vec3::Y, Vec3::Z];
        let junction = Network::new(arms.iter().enumerate().map(|(i, &d)| edge(&format!("arm{i}"), vec![Vec3::ZERO, d * 20.0])).collect()).unwrap();
        let built = |shape| junction.build(&PipeSettings { diameter: 2.0, start: shape, end: shape, ..Default::default() }).unwrap().cage;
        let soft = built(EndShape::Soft);
        let open = built(EndShape::Open);
        assert_eq!(open.boundary_loops().unwrap().len(), 3);
        assert_eq!((open.points.len(), open.faces.len()), (soft.points.len() - 3, soft.faces.len() - 12));
        let pointed = built(EndShape::Point);
        assert_eq!(pointed.vertex_creases.len(), 3);
        assert!(pointed.boundary_loops().unwrap().is_empty());
        for (crease, arm) in pointed.vertex_creases.iter().zip(arms) {
            assert_eq!(crease.sharpness, 3.0);
            assert!(pointed.points[crease.vertex].dist(arm * 21.0) < 1e-9, "{:?}", pointed.points[crease.vertex]);
        }
        // A sphere's Euler characteristic: the junction and the tips close it.
        let euler = pointed.points.len() as i64 - pointed.edges().unwrap().len() as i64 + pointed.faces.len() as i64;
        assert_eq!(euler, 2);
        // A closed loop has no ends: every shape gives the soft cage.
        let circle = (0..=16)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / 16.0;
                Vec3::new(10.0 * a.det_cos(), 10.0 * a.det_sin(), 0.0)
            })
            .collect();
        let ring = Network::new(vec![edge("circle", circle)]).unwrap();
        let looped = |shape| ring.build(&PipeSettings { diameter: 2.0, start: shape, end: shape, ..Default::default() }).unwrap().cage;
        let plain = looped(EndShape::Soft);
        for shape in [EndShape::Flat, EndShape::Round, EndShape::Point, EndShape::Open] {
            assert_eq!(looped(shape), plain, "{shape:?}");
        }
    }
    /// Each segment record says whether its chain is a closed loop, as the network traced it: a
    /// circle is one, a line and the arms of a junction are not.
    #[test]
    fn network_pipe_segments_say_which_are_closed_loops() {
        use super::pipe_network::Network;
        use crate::kernel::api::Vec3;
        use solidcraft_feature_forms::pipe_network::{PathEdge, PipeSettings};
        let edge = |key: &str, points: Vec<Vec3>| PathEdge { key: key.into(), points };
        let closed = |edges: Vec<PathEdge>| -> Vec<bool> {
            let settings = PipeSettings { diameter: 2.0, ..Default::default() };
            Network::new(edges).unwrap().build(&settings).unwrap().segments.iter().map(|s| s.closed).collect()
        };
        assert_eq!(closed(vec![edge("line", vec![Vec3::ZERO, Vec3::X * 40.0])]), [false]);
        let arms = [Vec3::X, Vec3::Y, Vec3::Z].iter().enumerate().map(|(i, &d)| edge(&format!("arm{i}"), vec![Vec3::ZERO, d * 20.0])).collect();
        assert_eq!(closed(arms), [false; 3]);
        let circle = (0..=16)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / 16.0;
                Vec3::new(10.0 * a.det_cos(), 10.0 * a.det_sin(), 0.0)
            })
            .collect();
        assert_eq!(closed(vec![edge("circle", circle)]), [true]);
    }
    #[test]
    fn network_pipe_end_shapes_finish_to_valid_cad_and_an_open_end_to_a_surface() {
        use super::pipe_network::Network;
        use crate::kernel::api::Vec3;
        use solidcraft_feature_forms::pipe_network::{EndShape, PathEdge, PipeSettings};
        let line = Network::new(vec![PathEdge { key: "line".into(), points: vec![Vec3::ZERO, Vec3::X * 40.0] }]).unwrap();
        for (start, end) in [(EndShape::Flat, EndShape::Point), (EndShape::Round, EndShape::Soft), (EndShape::Point, EndShape::Open)] {
            let built = line.build(&PipeSettings { start, end, ..Default::default() }).unwrap();
            let definition = Definition {
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                placement: Default::default(),
                cage: built.cage,
                parameters: Parameters { kind: "pipe".into(), dimensions: [10.0; 3], ..Default::default() },
                symmetry: None,
                hierarchy: None,
                frozen: Default::default(),
                result: None,
            };
            let (body, report) = convert(&definition, 0.05).unwrap_or_else(|e| panic!("{start:?} {end:?}: {e}"));
            let open = end == EndShape::Open;
            assert_eq!((body.is_surface(), report.solid), (open, !open), "{start:?} {end:?}");
            // A surface is an open shell by definition, which is all its validity reports.
            let expected: &[&str] = if open { &["shell 0 is open, not closed", "volume 0"] } else { &[] };
            assert_eq!(body.validity(), expected, "{start:?} {end:?}");
            assert_eq!(body.shell_count(), 1, "{start:?} {end:?}");
        }
    }
    #[test]
    fn surface_rim_parameters_keep_exact_closed_seam_identity_and_refuse_unrelated_rewrites() {
        use solidcraft_kernel::api::Vec3;
        let body = crate::kernel::cylinder(Vec3::ZERO, Vec3::Z, 3.0, 2.0).unwrap();
        let topology = body.topology();
        let seam = (0..topology.edge_count()).find(|&edge| topology.edge_vertices(edge).is_some_and(|[a, b]| a == b)).unwrap();
        let source = &body.edge_exact(seam).unwrap();
        let [low, high] = source.interval;
        let middle = 0.5 * low + 0.5 * high;
        let parameter = |source, value, interval| super::profile::quilt::rim_parameter(source, true, value, interval);
        assert_eq!(parameter(source, low, [middle, high]), Some(high));
        assert_eq!(parameter(source, high, [low, middle]), Some(low));
        assert_eq!(parameter(source, middle, [low, middle]), Some(middle));
        assert_eq!(parameter(source, middle, [middle + 0.25 * (high - low), high]), None, "interior parameters never wrap");
        assert_eq!(parameter(source, f64::from_bits(low.to_bits() + 1), [middle, high]), None, "near an endpoint is not that endpoint");
        let open = super::profile::quilt::rim_parameter(source, false, low, [middle, high]);
        assert_eq!(open, None, "an open edge does not establish a seam alias");
        assert_eq!(parameter(source, low, [middle, high - 0.01 * (high - low)]), None, "the other exact endpoint must belong to the known interval");
        assert_eq!(parameter(source, f64::NAN, [low, high]), None);
    }
    #[test]
    fn circular_surface_guides_fit_across_the_cad_quilt_and_display_on_its_exact_charts() {
        use solidcraft_kernel::api::Vec3;
        let mut state = crate::ModelState::default();
        let body = crate::kernel::cylinder(Vec3::ZERO, Vec3::Z, 3.0, 2.0).unwrap();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        state.bodies.push(crate::ModelBody::new("Support".into(), body, 1));
        let (mut profile, cage) = Profile::seed(&state.bodies[0], top, [3, 2], 0).unwrap();
        profile.partition = false;
        let source = serde_json::to_value((&profile, &cage)).unwrap();
        let interior: Vec<_> = (0..cage.points.len()).filter(|i| !profile.boundary().contains(i)).collect();
        assert_eq!(interior.len(), 2);
        assert!(interior.iter().all(|&i| cage.points[i].x.det_hypot(cage.points[i].y) < 3.0));
        let ring = cage.boundary_loops().unwrap().pop().unwrap();
        let perimeter: std::collections::BTreeSet<_> =
            ring.iter().zip(ring.iter().cycle().skip(1)).take(ring.len()).map(|(&a, &b)| [a.min(b), a.max(b)]).collect();
        let mut fixed_rim = None;
        for sculpt in [false, true] {
            let mut edited = cage.clone();
            if sculpt {
                edited.points[interior[0]] += Vec3::new(0.12, -0.08, 0.8);
                edited.points[interior[1]] += Vec3::new(-0.09, 0.06, 0.35);
            }
            let before = serde_json::to_value((&profile, &edited)).unwrap();
            let fit = profile.fit(&state, &edited, &Placement::default(), 0.01).unwrap();
            assert!(fit.patch.face_count() > 1, "the actual circular fill must exercise multiple native charts");
            assert!(!fit.solid.is_surface() && fit.solid.shell_count() == 1 && fit.solid.validity().is_empty());
            assert!(fit.farthest <= 0.01);
            let faces: Vec<_> = (0..fit.patch.face_count()).map(|face| crate::kernel::face_geometry(&fit.patch, face).unwrap()).collect();
            for &i in &interior {
                assert!(
                    faces.iter().any(|face| face.parameters(edited.points[i], None, 0.01).is_ok()),
                    "authored guide {i} must lie on an actual exact patch face"
                );
            }
            if !sculpt {
                assert!(
                    interior.iter().any(|&i| faces[0].parameters(edited.points[i], None, 0.01).is_err()),
                    "a face-zero-only check must refuse this actual fixture"
                );
            }
            let (mesh, report) = profile.display(&state, &edited, &Placement::default(), 0.01).unwrap();
            let rim = super::profile::QuiltRim::new(&profile, &edited, &Placement::default(), &state.bodies[0].body, top).unwrap();
            let logical_edges = edited.edges().unwrap();
            let originals: Vec<_> = logical_edges
                .iter()
                .map(|&edge| rim.stations(edge).unwrap().into_iter().map(|t| rim.sample(edge, t).unwrap()).collect::<Vec<_>>())
                .collect();
            let native_before = serde_json::to_value(fit.patch.try_record().unwrap()).unwrap();
            let tolerance = crate::kernel::MeshTolerance::chord(0.01);
            let cached = fit.patch.keeping_meshes();
            let ordinary_before = cached.mesh_plan(&tolerance).unwrap();
            let ordinary_mesh_before = serde_json::to_value(cached.mesh(&tolerance).unwrap()).unwrap();
            let raw_guides = super::profile::quilt_guide_edges(&fit.patch, &edited, &Placement::default(), &logical_edges, &rim).unwrap();
            let sampled = super::profile::quilt::display(&cached, &fit.open, &state.bodies[0].body, &logical_edges, &rim, &raw_guides, 0.01).unwrap();
            assert_eq!(
                cached.mesh_plan(&tolerance).unwrap(),
                ordinary_before,
                "a guide-dependent temporary plan must not enter the ordinary tolerance-only memo"
            );
            assert_eq!(
                serde_json::to_value(cached.mesh(&tolerance).unwrap()).unwrap(),
                ordinary_mesh_before,
                "guided display must not replace the ordinary tolerance-only mesh memo"
            );
            assert_eq!(
                serde_json::to_value(fit.patch.try_record().unwrap()).unwrap(),
                native_before,
                "display constraints must not author CAD edges or faces"
            );
            let key = |p: Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
            let side = |a: Vec3, b: Vec3| {
                let (a, b) = (key(a), key(b));
                if a < b { [a, b] } else { [b, a] }
            };
            let triangle_sides: std::collections::BTreeSet<_> = sampled
                .mesh
                .triangles
                .iter()
                .flat_map(|&[a, b, c]| {
                    let [a, b, c] = [a, b, c].map(|id| sampled.mesh.positions[id as usize]);
                    [side(a, b), side(b, c), side(c, a)]
                })
                .collect();
            for curve in &sampled.guides {
                for pair in curve.windows(2) {
                    assert!(triangle_sides.contains(&side(pair[0], pair[1])), "each quilt guide chord must be a bit-identical skin triangle side");
                }
            }
            for (edge, curve) in sampled.mesh.edges.iter().enumerate() {
                let owners = &sampled.mesh.edge_faces[edge];
                if owners.len() != 2 {
                    continue;
                }
                for &point in curve {
                    for &owner in owners {
                        assert!(
                            sampled
                                .mesh
                                .triangles
                                .iter()
                                .zip(&sampled.mesh.tri_face)
                                .any(|(triangle, &face)| face == owner && triangle.iter().any(|&id| sampled.mesh.positions[id as usize] == point)),
                            "both incident charts must use the identical canonical native seam node"
                        );
                    }
                }
            }
            assert!(!mesh.triangles.is_empty());
            assert_eq!(mesh.edges.len(), edited.edges().unwrap().len());
            assert_eq!(report.patch_roots, vec![0; fit.patch.face_count()]);
            assert!(report.sampled_deviation_mm <= 0.01);
            let curves: Vec<_> = edited
                .edges()
                .unwrap()
                .iter()
                .zip(&mesh.edges)
                .filter(|(edge, _)| perimeter.contains(*edge))
                .map(|(_, curve)| curve.clone())
                .collect();
            assert_eq!(curves.len(), ring.len());
            for curve in &curves {
                for point in curve {
                    assert!(
                        (point.x.det_hypot(point.y) - 3.0).abs() < 1e-7 && (point.z - 2.0).abs() < 1e-7,
                        "every perimeter sample must stay on the original exact circle"
                    );
                }
            }
            let logical_rim: Vec<_> = logical_edges
                .iter()
                .zip(&originals)
                .zip(&mesh.edges)
                .filter(|((edge, _), _)| perimeter.contains(*edge))
                .map(|((_, original), curve)| {
                    let original: Vec<_> = original.iter().copied().flatten().collect();
                    assert!(
                        original.iter().all(|point| curve.iter().any(|sample| sample.dist(*point) < 1e-12)),
                        "co-discretization must retain every immutable original rim station"
                    );
                    original
                })
                .collect();
            if let Some(before) = &fixed_rim {
                assert_eq!(&logical_rim, before, "asymmetric sculpt must not re-associate fixed rim arcs");
            } else {
                fixed_rim = Some(logical_rim);
            }
            for &guide in &interior {
                assert!(edited.edges().unwrap().iter().zip(&mesh.edges).any(|(edge, curve)| {
                    edge[0] == guide && curve[0].dist(edited.points[guide]) <= 0.01
                        || edge[1] == guide && curve.last().unwrap().dist(edited.points[guide]) <= 0.01
                }));
            }
            for curve in &mesh.edges {
                assert!(
                    curve.len() >= 25,
                    "native seam stations and exact skin intersections may add display nodes, never omit the original guide stations"
                );
                for &point in curve {
                    assert!(point.is_finite());
                    assert!(
                        faces.iter().any(|face| face.parameters(point, None, 1e-7).is_ok()),
                        "display guides must remain on the actual exact quilt"
                    );
                }
            }
            assert_eq!(serde_json::to_value((&profile, &edited)).unwrap(), before);
        }
        assert_eq!(serde_json::to_value((&profile, &cage)).unwrap(), source);
        // With one V row, an interior edge can have two fixed endpoints. It is
        // still a guide chord and must not become an extra perimeter arc.
        let (profile, thin) = Profile::seed(&state.bodies[0], top, [3, 1], 0).unwrap();
        let rim = super::profile::QuiltRim::new(&profile, &thin, &Placement::default(), &state.bodies[0].body, top).unwrap();
        let loop_ = thin.boundary_loops().unwrap().pop().unwrap();
        let perimeter: std::collections::BTreeSet<_> =
            loop_.iter().zip(loop_.iter().cycle().skip(1)).take(loop_.len()).map(|(&a, &b)| [a.min(b), a.max(b)]).collect();
        let edge = thin.edges().unwrap().into_iter().find(|e| !perimeter.contains(e)).unwrap();
        assert!(edge.iter().all(|i| profile.boundary().contains(i)));
        assert!(rim.sample(edge, 0.0).unwrap().is_some() && rim.sample(edge, 1.0).unwrap().is_some());
        assert!(rim.sample(edge, 0.5).unwrap().is_none());
    }
    #[test]
    fn circular_surface_default_and_denser_guides_share_the_native_skin_before_and_after_sculpt() {
        use solidcraft_kernel::api::Vec3;
        let mut state = crate::ModelState::default();
        let body = crate::kernel::cylinder(Vec3::ZERO, Vec3::Z, 3.0, 2.0).unwrap();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        state.bodies.push(crate::ModelBody::new("Support".into(), body, 1));
        for segments in [[2, 2], [4, 4]] {
            let (mut profile, cage) = Profile::seed(&state.bodies[0], top, segments, 0).unwrap();
            profile.partition = false;
            let immutable = serde_json::to_value((&profile, &cage, state.bodies[0].body.try_record().unwrap())).unwrap();
            let boundary = profile.boundary();
            let centre = (0..cage.points.len())
                .filter(|id| !boundary.contains(id))
                .min_by(|&a, &b| cage.points[a].x.det_hypot(cage.points[a].y).total_cmp(&cage.points[b].x.det_hypot(cage.points[b].y)))
                .unwrap();
            let ring = cage.boundary_loops().unwrap().pop().unwrap();
            let perimeter: std::collections::BTreeSet<_> =
                ring.iter().zip(ring.iter().cycle().skip(1)).take(ring.len()).map(|(&a, &b)| [a.min(b), a.max(b)]).collect();
            for sculpt in [false, true] {
                let mut edited = cage.clone();
                if sculpt {
                    edited.points[centre] += Vec3::new(0.13, -0.07, 0.45);
                }
                let authored = serde_json::to_value((&profile, &edited)).unwrap();
                let fit = profile
                    .fit(&state, &edited, &Placement::default(), 0.01)
                    .unwrap_or_else(|error| panic!("{segments:?} sculpt={sculpt} fit: {error}"));
                assert!(fit.patch.face_count() > 1, "the actual density must exercise a quilt");
                let native = serde_json::to_value(fit.patch.try_record().unwrap()).unwrap();
                let rim = super::profile::QuiltRim::new(&profile, &edited, &Placement::default(), &state.bodies[0].body, top).unwrap();
                let edges = edited.edges().unwrap();
                let original = super::profile::quilt_guide_edges(&fit.patch, &edited, &Placement::default(), &edges, &rim).unwrap();
                let sampled = super::profile::quilt::display(&fit.patch, &fit.open, &state.bodies[0].body, &edges, &rim, &original, 0.01)
                    .unwrap_or_else(|error| panic!("{segments:?} sculpt={sculpt} direct route: {error}"));
                assert_eq!(sampled.guides.len(), edges.len());
                let key = |point: Vec3| [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()];
                let side = |a: Vec3, b: Vec3| {
                    let (a, b) = (key(a), key(b));
                    if a < b { [a, b] } else { [b, a] }
                };
                let sides: std::collections::BTreeSet<_> = sampled
                    .mesh
                    .triangles
                    .iter()
                    .flat_map(|&[a, b, c]| {
                        let [a, b, c] = [a, b, c].map(|id| sampled.mesh.positions[id as usize]);
                        [side(a, b), side(b, c), side(c, a)]
                    })
                    .collect();
                for (&edge, curve) in edges.iter().zip(&sampled.guides) {
                    assert!(curve.len() >= 2);
                    for pair in curve.windows(2) {
                        assert!(sides.contains(&side(pair[0], pair[1])), "{segments:?} sculpt={sculpt}: every chord must be an actual skin side");
                    }
                    if perimeter.contains(&edge) {
                        for point in curve {
                            assert!(
                                (point.x.det_hypot(point.y) - 3.0).abs() < 1e-7 && (point.z - 2.0).abs() < 1e-7,
                                "all perimeter samples remain on the fixed original circle"
                            );
                        }
                        for t in rim.stations(edge).unwrap() {
                            let point = rim.sample(edge, t).unwrap().unwrap();
                            assert!(curve.iter().any(|sample| sample.dist(point) < 1e-12), "immutable fixed rim stations must all be retained");
                        }
                    }
                }
                assert_eq!(serde_json::to_value(fit.patch.try_record().unwrap()).unwrap(), native);
                assert_eq!(serde_json::to_value((&profile, &edited)).unwrap(), authored);
            }
            assert_eq!(serde_json::to_value((&profile, &cage, state.bodies[0].body.try_record().unwrap())).unwrap(), immutable);
        }
    }
    #[test]
    fn surface_fixed_rim_keeps_more_source_corners_than_logical_boundary_controls() {
        use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2};
        let polygon: Vec<_> = (0..9)
            .map(|i| {
                let angle = std::f64::consts::TAU * i as f64 / 9.0;
                Vec2::new(3.0 * angle.det_cos(), 3.0 * angle.det_sin())
            })
            .collect();
        let region = Region2 { outer: Loop2::polygon(&polygon), holes: vec![] };
        let body = crate::kernel::extrude(&Plane::XY, &[region], 0.0, 2.0).unwrap().pop().unwrap();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let source = crate::ModelBody::new("Support".into(), body, 1);
        let (profile, cage) = Profile::seed(&source, top, [2, 2], 0).unwrap();
        let before = serde_json::to_value((&profile, &cage)).unwrap();
        let ring = cage.boundary_loops().unwrap().pop().unwrap();
        assert_eq!(ring.len(), 8);
        let geometry = crate::kernel::face_geometry(&source.body, top).unwrap();
        let corners: Vec<_> = geometry.loops[0].iter().map(|edge| edge.at(0.0).unwrap().0).collect();
        assert_eq!(corners.len(), 9);
        let rim = super::profile::QuiltRim::new(&profile, &cage, &Placement::default(), &source.body, top).unwrap();
        let curves: Vec<_> = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .take(ring.len())
            .map(|(&a, &b)| {
                let edge = [a, b];
                let stations = rim.stations(edge).unwrap();
                assert!(stations.windows(2).all(|pair| pair[0] < pair[1]));
                stations.into_iter().map(|t| rim.sample(edge, t).unwrap().unwrap()).collect::<Vec<_>>()
            })
            .collect();
        assert!(curves.iter().any(|curve| curve.len() > 25), "source corners add display samples rather than new authored controls");
        for &corner in &corners {
            assert!(curves.iter().flatten().any(|point| point.dist(corner) < 1e-8), "no perimeter polyline may cut a source corner");
        }
        for curve in &curves {
            for point in curve {
                assert!(
                    geometry.loops[0].iter().any(|edge| {
                        let a = edge.at(0.0).unwrap().0;
                        let b = edge.at(1.0).unwrap().0;
                        let direction = b - a;
                        let t = ((*point - a).dot(direction) / direction.len2()).clamp(0.0, 1.0);
                        point.dist(a + direction * t) < 1e-8
                    }),
                    "every perimeter sample must stay on an actual native source edge"
                );
            }
        }
        let mut state = crate::ModelState::default();
        state.bodies.push(source.clone());
        let mut display_profile = profile.clone();
        display_profile.partition = false;
        let fit = display_profile.fit(&state, &cage, &Placement::default(), 0.01).unwrap();
        solidcraft_geom::note!("nine-corner Surface fixture: {} native patch faces", fit.patch.face_count());
        if fit.patch.face_count() > 1 {
            let native = serde_json::to_value(fit.patch.try_record().unwrap()).unwrap();
            let edges = cage.edges().unwrap();
            let original = super::profile::quilt_guide_edges(&fit.patch, &cage, &Placement::default(), &edges, &rim).unwrap();
            let sampled = super::profile::quilt::display(&fit.patch, &fit.open, &source.body, &edges, &rim, &original, 0.01).unwrap();
            let (centre_id, incident_faces) = (0..fit.patch.try_record().unwrap().vertices.len())
                .map(|id| {
                    let faces: std::collections::BTreeSet<_> = fit
                        .patch
                        .try_record()
                        .unwrap()
                        .edges
                        .iter()
                        .filter(|edge| edge.vertices.contains(&(id as u32)))
                        .flat_map(|edge| edge.uses.iter().map(|use_| use_.face))
                        .collect();
                    (id, faces.len())
                })
                .max_by_key(|&(_, count)| count)
                .unwrap();
            assert!(incident_faces >= 5, "this fixture must exercise its many-sector common centre");
            let point = fit.patch.try_record().unwrap().vertices[centre_id].point;
            let centre = solidcraft_kernel::api::Vec3::new(point[0], point[1], point[2]);
            let mut near_misses = 0;
            for (reference, curve) in original.iter().zip(&sampled.guides) {
                let distance = reference.windows(2).map(|pair| centre.dist_to_segment(pair[0], pair[1])).fold(f64::INFINITY, f64::min);
                if distance > 1e-4 {
                    assert!(
                        !curve.contains(&centre),
                        "an off-centre guide must traverse intermediate sectors rather than detour through their common vertex"
                    );
                    if reference.windows(2).any(|pair| {
                        let direction = pair[1] - pair[0];
                        let t = (centre - pair[0]).dot(direction) / direction.len2();
                        t > 0.05 && t < 0.95 && centre.dist_to_segment(pair[0], pair[1]) < 0.1
                    }) {
                        near_misses += 1;
                    }
                }
                assert!(
                    reference.iter().all(|point| curve.iter().any(|sample| sample.dist(*point) < 1e-10)),
                    "sector tracing must retain every original actual-endpoint guide station"
                );
            }
            assert!(near_misses > 0, "the fixture must contain a guide that passes near but misses the valence-nine centre");
            solidcraft_geom::note!("nine-corner common centre {centre:?}: {incident_faces} incident faces, {near_misses} off-centre guides");
            let key = |point: solidcraft_kernel::api::Vec3| [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()];
            let side = |a, b| {
                let (a, b) = (key(a), key(b));
                if a < b { [a, b] } else { [b, a] }
            };
            let sides: std::collections::BTreeSet<_> = sampled
                .mesh
                .triangles
                .iter()
                .flat_map(|&[a, b, c]| {
                    let [a, b, c] = [a, b, c].map(|id| sampled.mesh.positions[id as usize]);
                    [side(a, b), side(b, c), side(c, a)]
                })
                .collect();
            for curve in &sampled.guides {
                for pair in curve.windows(2) {
                    assert!(sides.contains(&side(pair[0], pair[1])), "nine-corner quilt guide chords must be actual skin edges");
                }
            }
            for corner in corners {
                assert!(
                    sampled.guides.iter().flatten().any(|point| point.dist(corner) < 1e-12),
                    "co-discretization must retain every original polygon corner"
                );
            }
            assert_eq!(serde_json::to_value(fit.patch.try_record().unwrap()).unwrap(), native);
        }
        assert_eq!(serde_json::to_value((&profile, &cage)).unwrap(), before);
    }
    #[test]
    fn native_surface_selection_frames_follow_directed_stations_and_owned_material() {
        use crate::kernel::{DisplayGuide, DisplayGuidePoint};
        use solidcraft_geom::bspline::NurbsSurface;
        use solidcraft_kernel::api::Vec3;

        let support = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 6.0, 2.0)).unwrap();
        let face = (0..support.face_count()).find(|&i| support.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let support = crate::ModelBody::new("Support".into(), support, 1);
        let (profile, mut cage) = Profile::seed(&support, face, [1, 1], 0).unwrap();
        let point = |u: f64, v: f64| Vec3::new(10.0 * u, 6.0 * v, 2.0 * u * v);
        let uv = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
        cage.points = uv.map(|[u, v]| point(u, v)).to_vec();
        let surface = NurbsSurface::new([1, 1], std::array::from_fn(|_| vec![0.0, 0.0, 1.0, 1.0]), &cage.points, &[1.0; 4]).unwrap();
        let body = crate::kernel::nurbs_region_sheet(&surface, &[vec![uv[0], uv[1], uv[3], uv[2]]]).unwrap();
        let mut native = NativeGuides { body: body.clone(), edges: Vec::new() };
        for edge @ [a, b] in cage.edges().unwrap() {
            let (id, parameters) = body
                .try_record()
                .unwrap()
                .edges
                .iter()
                .enumerate()
                .find_map(|(id, native)| {
                    let [first, last] = native.vertices.map(|vertex| {
                        let [x, y, z] = body.try_record().unwrap().vertices[vertex as usize].point;
                        Vec3::new(x, y, z)
                    });
                    if first.dist(cage.points[a]) < 1e-10 && last.dist(cage.points[b]) < 1e-10 {
                        Some((id, native.interval))
                    } else if last.dist(cage.points[a]) < 1e-10 && first.dist(cage.points[b]) < 1e-10 {
                        Some((id, [native.interval[1], native.interval[0]]))
                    } else {
                        None
                    }
                })
                .unwrap();
            native.edges.push(NativeGuide {
                edge,
                pieces: vec![DisplayGuide {
                    face: 0,
                    points: parameters.map(|parameter| DisplayGuidePoint::Edge { edge: id as u32, parameter }).to_vec(),
                }],
            });
        }
        // Two ordered chart restrictions that meet at the centre. This
        // station is derived from native UV, independent of any display mesh.
        native.edges.push(NativeGuide {
            edge: [4, 5],
            pieces: vec![DisplayGuide { face: 0, points: [[0.2, 0.4], [0.5, 0.4], [0.8, 0.4]].map(DisplayGuidePoint::Surface).to_vec() }],
        });
        let definition = Definition {
            imported: None,
            pipe: None,
            profile: Some(Box::new(profile)),
            matching: None,
            placement: Placement::default(),
            cage,
            parameters: Parameters::default(),
            symmetry: None,
            hierarchy: None,
            frozen: Default::default(),
            result: None,
        };
        let guides = SelectionGuides::Native(Box::new(native.clone()));
        let frames = SelectionFrames::from_profile(&definition, &body, Some(&[0]), &guides);
        let normal = |u: f64, v: f64| Vec3::new(10.0, 0.0, 2.0 * v).cross(Vec3::new(0.0, 6.0, 2.0 * u)).normalized().unwrap();
        let on_cell = frames.faces[&0];
        let on_edge = frames.edges[&[0, 1]];
        let at_point = frames.points[&0];
        let routed = frames.edges[&[4, 5]];
        assert!(on_cell[0].dist(Vec3::new(10.0, 0.0, 1.0).normalized().unwrap()) < 1e-10);
        assert!(on_cell[2].dist(normal(0.5, 0.5)) < 1e-10);
        assert!(on_edge[0].dist(Vec3::X) < 1e-10);
        assert!(on_edge[2].dist(normal(0.5, 0.0)) < 1e-10);
        assert!(at_point[0].dist(Vec3::X) < 1e-10 && at_point[2].dist(Vec3::Z) < 1e-10);
        assert!(routed[0].dist(Vec3::new(10.0, 0.0, 0.8).normalized().unwrap()) < 1e-10);
        assert!(routed[2].dist(normal(0.5, 0.4)) < 1e-10);
        for frame in [on_cell, on_edge, at_point, routed] {
            assert!(frame[0].cross(frame[1]).dist(frame[2]) < 1e-10);
        }

        let unowned = SelectionFrames::from_profile(&definition, &body, None, &guides);
        assert!(unowned.faces.is_empty());
        assert_eq!(unowned.edges[&[4, 5]], routed);
        let mut kinked = native.clone();
        kinked.edges.last_mut().unwrap().pieces[0].points[2] = DisplayGuidePoint::Surface([0.5, 0.8]);
        let refused = SelectionFrames::from_profile(&definition, &body, Some(&[0]), &SelectionGuides::Native(Box::new(kinked)));
        assert!(!refused.edges.contains_key(&[4, 5]), "two incompatible sided tangents cannot define the central station");
        assert_eq!(refused.faces[&0], on_cell);

        let matrix = crate::rigid(Vec3::new(2.0, 4.0, -3.0), Vec3::ZERO, Vec3::Y, 0.7);
        let moved = crate::kernel::transform_matrix(&body, matrix).unwrap();
        let mut placed = definition;
        placed.placement = Placement::from_matrix(&matrix).unwrap();
        native.body = moved.clone();
        let frames = SelectionFrames::from_profile(&placed, &moved, Some(&[0]), &SelectionGuides::Native(Box::new(native)));
        for (actual, original) in [(frames.faces[&0], on_cell), (frames.edges[&[0, 1]], on_edge), (frames.points[&0], at_point)] {
            for (actual, original) in actual.into_iter().zip(original) {
                assert!(actual.dist(original) < 1e-10, "native world derivatives are stored in Form-local axes once");
            }
        }
    }

    #[test]
    fn surface_cad_cells_follow_skewed_guides_without_refitting_the_skin() {
        use solidcraft_kernel::api::Vec3;
        let mut state = crate::ModelState::default();
        let body = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).unwrap();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        state.bodies.push(crate::ModelBody::new("Support".into(), body, 1));
        let (profile, mut cage) = Profile::seed(&state.bodies[0], top, [2, 2], 0).unwrap();
        cage.points[4] += Vec3::new(0.7, -0.4, 1.0);
        let fit = profile.fit(&state, &cage, &Placement::default(), 0.01).unwrap();
        assert_surface_cell_owners(&fit, &cage);
        assert_eq!(fit.patch.face_count(), 4);
        assert_eq!(fit.solid.face_count(), 9);
        assert!(!fit.solid.is_surface() && fit.solid.validity().is_empty());
        fit.solid.history().unwrap().check(&fit.solid, &[&fit.open, &fit.patch]).unwrap();
        let mut legacy = profile.clone();
        legacy.partition = false;
        let old = legacy.fit(&state, &cage, &Placement::default(), 0.01).unwrap();
        let volume = crate::kernel::measure(&fit.solid).unwrap().volume;
        let previous = crate::kernel::measure(&old.solid).unwrap().volume;
        assert!((volume - previous).abs() < 0.1, "{volume} vs {previous}");
        let (mesh, report) = profile.display(&state, &cage, &Placement::default(), 0.01).unwrap();
        assert_surface_guides_are_triangle_edges(&mesh);
        assert_eq!(report.patch_roots, fit.patch_roots.clone().unwrap());
        assert_eq!(mesh.tri_face.iter().copied().collect::<std::collections::BTreeSet<_>>(), (0..4).collect());
        for (edge, curve) in cage.edges().unwrap().iter().zip(&mesh.edges) {
            assert!(curve[0].dist(cage.points[edge[0]]) < 0.01);
            assert!(curve.last().unwrap().dist(cage.points[edge[1]]) < 0.01);
        }
        let authored = serde_json::to_value((&legacy, &cage)).unwrap();
        let original_patch = serde_json::to_value(old.patch.try_record().unwrap()).unwrap();
        let original_solid = serde_json::to_value(old.solid.try_record().unwrap()).unwrap();
        let (legacy_mesh, legacy_report) = legacy.display(&state, &cage, &Placement::default(), 0.01).unwrap();
        assert_surface_guides_are_triangle_edges(&legacy_mesh);
        assert_eq!(legacy_mesh.edges.len(), cage.edges().unwrap().len());
        assert!(legacy_mesh.tri_face.iter().all(|&face| face == u32::MAX));
        assert!(legacy_mesh.edge_faces.iter().all(|faces| faces == &[u32::MAX]));
        assert_eq!(legacy_report.patch_roots, vec![0; old.patch.face_count()]);
        assert_eq!(serde_json::to_value((&legacy, &cage)).unwrap(), authored);
        let after_display = legacy.fit(&state, &cage, &Placement::default(), 0.01).unwrap();
        assert_eq!(serde_json::to_value(after_display.patch.try_record().unwrap()).unwrap(), original_patch);
        assert_eq!(serde_json::to_value(after_display.solid.try_record().unwrap()).unwrap(), original_solid);
        for (up, segments, continuity) in [(true, [2, 2], 1), (true, [3, 2], 0), (false, [2, 2], 0)] {
            let source = &state.bodies[0];
            let face = (0..source.body.face_count())
                .find(|&i| source.body.planar_face(i).is_some_and(|p| p.normal().z * if up { 1.0 } else { -1.0 } > 0.99))
                .unwrap();
            let (profile, mut cage) = Profile::seed(source, face, segments, continuity).unwrap();
            for (id, point) in cage.points.iter_mut().enumerate() {
                if !profile.boundary().contains(&id) {
                    *point += Vec3::new(0.3, -0.2, if up { 1.0 } else { -1.0 });
                }
            }
            let fit = profile.fit(&state, &cage, &Placement::default(), 0.01).unwrap();
            assert_surface_cell_owners(&fit, &cage);
            assert!(!fit.solid.is_surface() && fit.solid.validity().is_empty());
        }
    }

    fn assert_surface_guides_are_triangle_edges(mesh: &solidcraft_geom::Mesh) {
        let point_key = |point: solidcraft_kernel::api::Vec3| {
            [point.x, point.y, point.z].map(|coordinate| if coordinate == 0.0 { 0 } else { coordinate.to_bits() })
        };
        let edge_key = |a, b| {
            let mut key = [point_key(a), point_key(b)];
            key.sort();
            key
        };
        let sides: std::collections::BTreeSet<_> = mesh
            .triangles
            .iter()
            .flat_map(|triangle| {
                let [a, b, c] = mesh.tri(triangle).unwrap();
                [edge_key(a, b), edge_key(b, c), edge_key(c, a)]
            })
            .collect();
        for curve in &mesh.edges {
            assert!(curve.len() >= 2);
            for segment in curve.windows(2) {
                assert!(sides.contains(&edge_key(segment[0], segment[1])), "a Surface guide must share its skin's exact triangle edge nodes");
            }
        }
    }
    #[test]
    fn tall_g1_surface_cells_snap_only_inverse_projection_roundoff_at_stored_knots() {
        use solidcraft_kernel::api::Vec3;
        for height in [2.0, 3.0] {
            let mut state = crate::ModelState::default();
            let body = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, height)).unwrap();
            let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
            state.bodies.push(crate::ModelBody::new("Support".into(), body, 1));
            let (profile, mut cage) = Profile::seed(&state.bodies[0], top, [2, 2], 1).unwrap();
            let center = cage.points.iter().position(|point| (point.x - 5.0).abs() < 1e-12 && (point.y - 5.0).abs() < 1e-12).unwrap();
            cage.points[center].z += 5.0;
            let fit = profile.fit(&state, &cage, &Placement::default(), 0.01).unwrap();
            assert_surface_cell_owners(&fit, &cage);
            assert_eq!(fit.patch.face_count(), 4, "a roundoff-oblique seam must not silently fall back to one CAD face");
            assert_eq!(fit.solid.face_count(), 9);
            assert!(!fit.solid.is_surface() && fit.solid.validity().is_empty());
            assert!(fit.report.normal_deviation_deg <= 0.051);
            fit.solid.history().unwrap().check(&fit.solid, &[&fit.open, &fit.patch]).unwrap();
            assert!(profile.boundary().iter().all(|&i| cage.points[i] == profile.rest[i]));
        }
    }
    #[test]
    fn face_profile_keeps_the_cad_rim_and_rebases_interior_offsets_on_source_changes() {
        use solidcraft_kernel::api::Vec3;
        let mut state = crate::ModelState::default();
        let original = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).unwrap();
        state.bodies.push(crate::ModelBody::new("Support".into(), original.clone(), 1));
        let top = (0..original.face_count()).find(|&i| original.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let (mut profile, mut cage) = Profile::seed(&state.bodies[0], top, [2, 2], 0).unwrap();
        profile.partition = false;
        let boundary = profile.boundary();
        cage.points[4].z += 1.0;
        let ProfileFit { open, patch, solid, .. } = profile.fit(&state, &cage, &Placement::default(), 0.01).unwrap();
        assert!(open.is_surface() && patch.face_count() == 1 && !solid.is_surface() && solid.validity().is_empty());
        assert!(crate::kernel::face_geometry(&patch, 0).unwrap().parameters(cage.points[4], None, 0.01).is_ok());
        assert!(boundary.iter().all(|&i| cage.points[i] == profile.rest[i]));
        assert!(state.bodies[0].body.same_shape(&original));
        let volume = crate::kernel::measure(&solid).unwrap().volume;
        assert!(volume > 200.1 && volume < 300.0, "{volume}");
        let mut tangent = profile.clone();
        tangent.continuity = 1;
        let mut dome = cage.clone();
        dome.points[4].z = 7.0;
        let fitted = tangent.fit(&state, &dome, &Placement::default(), 0.01).unwrap();
        assert!(fitted.report.normal_deviation_deg <= 0.051);
        assert!(!fitted.solid.is_surface() && fitted.solid.validity().is_empty());
        let definition = Definition {
            imported: None,
            pipe: None,
            profile: Some(Box::new(profile.clone())),
            matching: None,
            placement: Default::default(),
            cage,
            parameters: Parameters { kind: "face".into(), ..Default::default() },
            hierarchy: None,
            symmetry: None,
            frozen: Default::default(),
            result: None,
        };
        let saved = serde_json::to_vec(&definition).unwrap();
        assert!(!serde_json::to_value(&definition).unwrap()["profile"].as_object().unwrap().contains_key("partition"));
        let restored: Definition = serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored, definition);
        state.bodies[0] = crate::ModelBody::new("Support".into(), crate::kernel::box_solid(Vec3::ZERO, Vec3::new(12.0, 8.0, 3.0)).unwrap(), 1);
        let (changed, cage) = profile.recompute(&definition, &state).unwrap();
        assert!((cage.points[4].z - changed.rest[4].z - 1.0).abs() < 1e-9);
        assert!((changed.rest[4].z - 3.0).abs() < 1e-9);
        assert!(changed.boundary().iter().all(|&i| cage.points[i] == changed.rest[i]));
        assert!(Profile::seed(&state.bodies[0], top, [0, 2], 0).is_err());
        assert!(Profile::seed(&state.bodies[0], top, [2, 2], 2).is_err());
    }
    #[test]
    fn legacy_surface_chart_preserves_rectangular_asymmetric_sculpt_and_follows_source_motion() {
        use solidcraft_kernel::api::Vec3;
        let source = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(12.0, 8.0, 2.0)).unwrap();
        let top = (0..source.face_count()).find(|&i| source.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let mut state = crate::ModelState::default();
        state.bodies.push(crate::ModelBody::new("Support".into(), source, 1));
        let (mut profile, mut cage) = Profile::seed(&state.bodies[0], top, [3, 2], 0).unwrap();
        // Historical chart: logical U runs toward -X and V toward -Y.
        // Unequal resolution catches implementations that only reverse or
        // permute a square grid instead of resampling swapped native axes.
        profile.chart = None;
        profile.rest = (0..=2).flat_map(|j| (0..=3).map(move |i| Vec3::new(12.0 - 4.0 * i as f64, 8.0 - 4.0 * j as f64, 2.0))).collect();
        cage.points = profile.rest.clone();
        let first = Vec3::new(0.2, -0.3, 1.25);
        let second = Vec3::new(-0.15, 0.1, 0.4);
        cage.points[5] += first;
        cage.points[6] += second;
        let definition = Definition {
            imported: None,
            pipe: None,
            profile: Some(Box::new(profile.clone())),
            matching: None,
            placement: Default::default(),
            cage,
            parameters: Parameters { kind: "face".into(), ..Default::default() },
            hierarchy: None,
            symmetry: None,
            frozen: Default::default(),
            result: None,
        };
        let before = definition.clone();
        let (upgraded, recovered) = profile.recompute(&definition, &state).unwrap();
        assert_eq!(recovered, definition.cage, "an unchanged legacy source must preserve every sculpted coordinate");
        assert_eq!(upgraded.rest, profile.rest);
        assert!(upgraded.chart.is_some());
        assert_eq!(definition, before, "chart recovery is not a document mutation");
        let mut bound = definition.clone();
        bound.profile = Some(Box::new(upgraded.clone()));
        let saved = serde_json::to_vec(&bound).unwrap();
        let restored: Definition = serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored, bound);
        let (unchanged_profile, unchanged_cage) = upgraded.recompute(&restored, &state).unwrap();
        assert_eq!(unchanged_profile, upgraded);
        assert_eq!(unchanged_cage, definition.cage);
        let resized = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(18.0, 6.0, 3.0)).unwrap();
        state.bodies[0] = crate::ModelBody::new("Support".into(), resized, 1);
        let (changed, changed_cage) = upgraded.recompute(&restored, &state).unwrap();
        for j in 0..=2 {
            for i in 0..=3 {
                let id = j * 4 + i;
                let expected = Vec3::new(18.0 - 6.0 * i as f64, 6.0 - 3.0 * j as f64, 3.0);
                assert!(changed.rest[id].dist(expected) < 1e-9, "guide {id}: {:?} vs {expected:?}", changed.rest[id]);
                let delta = match id {
                    5 => first,
                    6 => second,
                    _ => Vec3::ZERO,
                };
                assert!(changed_cage.points[id].dist(expected + delta) < 1e-9);
            }
        }
        let mut rebased = restored;
        rebased.profile = Some(Box::new(changed.clone()));
        rebased.cage = changed_cage.clone();
        // A 90-degree source rotation about X plus translation has a known
        // physical answer for every point and every asymmetric sculpt vector.
        let motion = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [7.0, -4.0, 9.0, 1.0]];
        let old_body = state.bodies[0].clone();
        state.bodies[0] = state.body_in_frame(&old_body, &motion).unwrap();
        assert_eq!(*state.bodies[0].source_transform, motion);
        let (rotated, rotated_cage) = changed.recompute(&rebased, &state).unwrap();
        for id in 0..changed_cage.points.len() {
            assert!(rotated.rest[id].dist(crate::apply_point(&motion, changed.rest[id])) < 1e-9);
            assert!(
                rotated_cage.points[id].dist(crate::apply_point(&motion, changed_cage.points[id])) < 1e-9,
                "sculpt {id} did not follow source rotation"
            );
        }
        assert_eq!(rebased.cage, changed_cage);
        // Without an established binding an already changed physical source
        // cannot be upgraded by nearest-position guesses.
        assert!(profile.recompute(&definition, &state).is_err());
        assert_eq!(definition, before);
    }
    #[test]
    fn moved_circular_surface_quilt_retains_the_resized_source_rim_at_saved_tolerance() {
        use solidcraft_kernel::api::Vec3;
        use solidcraft_kernel::api::eval::CurveEval as _;
        let mut doc = crate::Document::new("Moved circular Surface display");
        let source = doc
            .add_feature(
                crate::FeatureKind::Cylinder {
                    base: crate::point_expr(Vec3::ZERO),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "3".into(),
                    height: "2".into(),
                    operation: crate::Operation::NewBody,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        doc.feature_mut(source).unwrap().body_names = vec!["Support".into()];
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|result| result.error.is_none()));
        let state = model.state();
        let body = &state.bodies[0].body;
        let top = (0..body.face_count()).find(|&face| body.planar_face(face).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
        let (profile, mut cage) = Profile::seed(&state.bodies[0], top, [3, 2], 0).unwrap();
        cage.points[5] += Vec3::new(0.12, -0.08, 0.8);
        cage.points[6] += Vec3::new(-0.09, 0.06, 0.35);
        let mut definition = Definition {
            imported: None,
            pipe: None,
            profile: Some(Box::new(profile)),
            matching: None,
            placement: Default::default(),
            cage,
            parameters: Parameters { kind: "face".into(), segments: [3, 2, 1], ..Default::default() },
            hierarchy: None,
            symmetry: None,
            frozen: Default::default(),
            result: None,
        };
        let crate::FeatureKind::Cylinder { radius, height, .. } = &mut doc.feature_mut(source).unwrap().kind else { panic!("cylinder") };
        *radius = "4".into();
        *height = "3".into();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|result| result.error.is_none()));
        let (profile, cage) = definition.profile.as_ref().unwrap().recompute(&definition, &model.state()).unwrap();
        definition.profile = Some(Box::new(profile));
        definition.cage = cage;
        doc.add_feature(
            crate::FeatureKind::Move {
                bodies: vec!["Support".into()],
                body_features: vec![],
                translate: ["7".into(), "-4".into(), "9".into()],
                rotate_axis: Some(Vec3::X.into()),
                rotate_about: None,
                origin: None,
                angle: Some("90 deg".into()),
                copy: false,
                copy_frames: vec![],
                carry: vec![],
                leave: vec![],
                follows_bodies: None,
            },
            None,
        )
        .unwrap();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|result| result.error.is_none()));
        let state = model.state();
        let (profile, cage) = definition.profile.as_ref().unwrap().recompute(&definition, &state).unwrap();
        definition.profile = Some(Box::new(profile));
        definition.cage = cage;
        let before = serde_json::to_value(&definition).unwrap();
        let profile = definition.profile.as_ref().unwrap();
        let tolerance = 0.05;
        let fit = profile.fit(&state, &definition.cage, &definition.placement, tolerance).unwrap();
        assert!(fit.patch_roots.is_none() && fit.patch.face_count() > 1);
        fit.open.history().unwrap().check(&fit.open, &[&state.bodies[0].body]).unwrap();
        fit.patch.history().unwrap().check(&fit.patch, &[&fit.open]).unwrap();
        let map = |patch_history: &crate::kernel::history::History| {
            super::profile::quilt::rim_sources(&fit.patch, &fit.open, &state.bodies[0].body, patch_history, fit.open.history().unwrap())
        };
        let origins = map(fit.patch.history().unwrap()).unwrap();
        let outer = fit.patch.try_record().unwrap().edges.iter().position(|edge| edge.uses.len() == 1).unwrap();
        let source_edge = &state.bodies[0].body.edge_exact(origins[outer].unwrap()).unwrap();
        let patch_edge = &fit.patch.edge_exact(outer).unwrap();
        assert_ne!(source_edge.parameters(), patch_edge.parameters(), "the fixture must exercise actual native coefficient roundoff");
        let retained = super::profile::quilt::retained_parameters;
        assert!(retained(source_edge, patch_edge));
        let mut ambiguous = fit.patch.history().unwrap().clone();
        let duplicate = ambiguous.edges[outer].origins[0].clone();
        ambiguous.edges[outer].origins.push(duplicate);
        assert!(map(&ambiguous).is_err(), "multiple origins cannot be disambiguated by curve nearness");
        ambiguous.edges[outer].origins.clear();
        assert!(map(&ambiguous).is_err(), "an unrecorded origin is not guessed from the same curve");
        ambiguous.edges[outer].origins.push(crate::kernel::history::EdgeOrigin::Edge { operand: 1, edge: 0 });
        assert!(map(&ambiguous).is_err(), "the known operation has exactly one operand");
        let mut rewritten = patch_edge.clone();
        let solidcraft_kernel::api::record::brep::Curve::RationalSpline { knots, .. } = rewritten.form.as_mut().unwrap() else {
            panic!("rational rim")
        };
        for knot in knots {
            *knot *= 2.0;
        }
        for parameter in &mut rewritten.interval {
            *parameter *= 2.0;
        }
        let original_curve = solidcraft_kernel::record_curve(patch_edge.parameters()).unwrap();
        let rewritten_curve = solidcraft_kernel::record_curve(rewritten.parameters()).unwrap();
        for t in [0.17, 0.43, 0.81] {
            let parameter = patch_edge.interval[0] * (1.0 - t) + patch_edge.interval[1] * t;
            assert!(original_curve.point(parameter).unwrap().dist(rewritten_curve.point(2.0 * parameter).unwrap()) < 1e-12);
        }
        assert!(!retained(source_edge, &rewritten), "the identical physical rim with rewritten parameters requires an explicit map");
        let mut changed = patch_edge.clone();
        let solidcraft_kernel::api::record::brep::Curve::RationalSpline { homogeneous, .. } = changed.form.as_mut().unwrap() else {
            panic!("rational rim")
        };
        homogeneous.reverse();
        assert!(!retained(source_edge, &changed), "reversed intrinsic orientation is refused");
        let mut changed = patch_edge.clone();
        let solidcraft_kernel::api::record::brep::Curve::RationalSpline { homogeneous, .. } = changed.form.as_mut().unwrap() else {
            panic!("rational rim")
        };
        homogeneous[3][2] += 1e-6;
        assert!(!retained(source_edge, &changed), "a change far below fit tolerance is still not coefficient roundoff");
        let mut changed = patch_edge.clone();
        let solidcraft_kernel::api::record::brep::Curve::RationalSpline { homogeneous, .. } = changed.form.as_mut().unwrap() else {
            panic!("rational rim")
        };
        homogeneous[3][2] = f64::NAN;
        assert!(!retained(source_edge, &changed));
        let mut changed = patch_edge.clone();
        let solidcraft_kernel::api::record::brep::Curve::RationalSpline { homogeneous, .. } = changed.form.as_mut().unwrap() else {
            panic!("rational rim")
        };
        homogeneous[3][3] = f64::from_bits(homogeneous[3][3].to_bits() + 1);
        assert!(!retained(source_edge, &changed), "weights and rational basis remain exact");
        changed = patch_edge.clone();
        changed.interval[0] = source_edge.interval[0] - 1e-6;
        assert!(!retained(source_edge, &changed), "a piece cannot escape its known source interval");
        let (_, top) = profile.resolve(&state).unwrap();
        let rim = super::profile::QuiltRim::new(profile, &definition.cage, &definition.placement, &state.bodies[0].body, top).unwrap();
        let edges = definition.cage.edges().unwrap();
        let guides = super::profile::quilt_guide_edges(&fit.patch, &definition.cage, &definition.placement, &edges, &rim).unwrap();
        let native_before =
            serde_json::to_value((fit.patch.try_record().unwrap(), fit.open.try_record().unwrap(), state.bodies[0].body.try_record().unwrap()))
                .unwrap();
        let cached = fit.patch.keeping_meshes();
        let mesh_tolerance = crate::kernel::MeshTolerance::chord(tolerance);
        let memo_before = serde_json::to_value(cached.mesh(&mesh_tolerance).unwrap()).unwrap();
        let plan_before = cached.mesh_plan(&mesh_tolerance).unwrap();
        let direct = super::profile::quilt::display(&cached, &fit.open, &state.bodies[0].body, &edges, &rim, &guides, tolerance);
        assert!(direct.is_ok(), "the direct co-sampled path must retain a moved source rim: {:?}", direct.err());
        assert!(map(&crate::kernel::history::History::default()).is_err(), "missing operation history is refused");
        let (mesh, _) = profile.display(&state, &definition.cage, &definition.placement, tolerance).unwrap();
        assert_eq!(edges.len(), 3 * 3 + 2 * 4, "the analytic 3x2 guide grid has seventeen edges");
        assert_eq!(mesh.edges.len(), edges.len());
        assert!(mesh.edges.iter().all(|curve| curve.len() >= 2));
        assert!(!mesh.triangles.is_empty());
        let key = |point: Vec3| [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()];
        let side = |a, b| {
            let (a, b) = (key(a), key(b));
            if a < b { [a, b] } else { [b, a] }
        };
        let sides: std::collections::BTreeSet<_> = mesh
            .triangles
            .iter()
            .flat_map(|&[a, b, c]| {
                let [a, b, c] = [a, b, c].map(|id| mesh.positions[id as usize]);
                [side(a, b), side(b, c), side(c, a)]
            })
            .collect();
        for pair in mesh.edges.iter().flat_map(|curve| curve.windows(2)) {
            assert!(sides.contains(&side(pair[0], pair[1])), "every public guide chord must be a bit-identical skin triangle edge");
        }
        let ring = definition.cage.boundary_loops().unwrap().pop().unwrap();
        let perimeter: std::collections::BTreeSet<_> =
            ring.iter().zip(ring.iter().cycle().skip(1)).take(ring.len()).map(|(&a, &b)| [a.min(b), a.max(b)]).collect();
        for (edge, curve) in edges.iter().zip(&mesh.edges).filter(|(edge, _)| perimeter.contains(*edge)) {
            for point in curve {
                assert!(((point.x - 7.0).det_hypot(point.z - 9.0) - 4.0).abs() < 1e-12 && (point.y + 7.0).abs() < 1e-12);
            }
            for t in rim.stations(*edge).unwrap() {
                let fixed = rim.sample(*edge, t).unwrap().unwrap();
                assert!(curve.iter().any(|point| point.dist(fixed) < 1e-12), "every original fixed rim station must remain in its guide");
            }
        }
        assert_eq!(serde_json::to_value(&definition).unwrap(), before);
        assert_eq!(
            serde_json::to_value((fit.patch.try_record().unwrap(), fit.open.try_record().unwrap(), state.bodies[0].body.try_record().unwrap()))
                .unwrap(),
            native_before
        );
        assert_eq!(serde_json::to_value(cached.mesh(&mesh_tolerance).unwrap()).unwrap(), memo_before);
        assert_eq!(cached.mesh_plan(&mesh_tolerance).unwrap(), plan_before);
    }
    #[test]
    fn surface_chart_uses_the_circular_trim_when_uv_bbox_corners_are_off_the_rim() {
        use solidcraft_kernel::api::Vec3;
        let mut doc = crate::Document::new("Circular Surface source motion");
        let source = doc
            .add_feature(
                crate::FeatureKind::Cylinder {
                    base: crate::point_expr(Vec3::ZERO),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "3".into(),
                    height: "2".into(),
                    operation: crate::Operation::NewBody,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        doc.feature_mut(source).unwrap().body_names = vec!["Support".into()];
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let state = model.state();
        let body = &state.bodies[0].body;
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let (profile, cage) = Profile::seed(&state.bodies[0], top, [3, 2], 0).unwrap();
        assert!(cage.points.iter().any(|p| p.x.det_hypot(p.y) > 3.5), "the rectangular UV bbox must have points outside the circular rim");
        let definition = Definition {
            imported: None,
            pipe: None,
            profile: Some(Box::new(profile.clone())),
            matching: None,
            placement: Default::default(),
            cage,
            parameters: Parameters { kind: "face".into(), ..Default::default() },
            hierarchy: None,
            symmetry: None,
            frozen: Default::default(),
            result: None,
        };
        let (unchanged, cage) = profile.recompute(&definition, &state).unwrap();
        assert_eq!(unchanged, profile);
        assert_eq!(cage, definition.cage);
        let support = profile.source.resolve(&state).unwrap();
        for anchor in &profile.chart.as_ref().unwrap().anchors {
            let point = support.at_coordinate(&anchor.coordinate).unwrap().0;
            assert!((point.x.det_hypot(point.y) - 3.0).abs() < 1e-9);
        }
        let motion = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [7.0, -4.0, 9.0, 1.0]];
        doc.add_feature(
            crate::FeatureKind::Move {
                bodies: vec!["Support".into()],
                body_features: vec![],
                translate: ["7".into(), "-4".into(), "9".into()],
                rotate_axis: Some(Vec3::X.into()),
                rotate_about: None,
                origin: None,
                angle: Some("90 deg".into()),
                copy: false,
                copy_frames: vec![],
                carry: vec![],
                leave: vec![],
                follows_bodies: None,
            },
            None,
        )
        .unwrap();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let state = model.state();
        assert_eq!(state.bodies[0].support_frame(), crate::rigid(Vec3::new(7.0, -4.0, 9.0), Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_2));
        let (changed, cage) = profile.recompute(&definition, &state).unwrap();
        for id in 0..profile.rest.len() {
            assert!(changed.rest[id].dist(crate::apply_point(&motion, profile.rest[id])) < 1e-9);
            assert!(cage.points[id].dist(crate::apply_point(&motion, definition.cage.points[id])) < 1e-9);
        }

        let bottom_center = crate::apply_point(&motion, Vec3::ZERO);
        doc.add_feature(
            crate::FeatureKind::DeleteFace {
                faces: vec![crate::FacePick(bottom_center)],
                body: Some(crate::BodyName("Support".into())),
                heal: false,
                grow: false,
            },
            None,
        )
        .unwrap();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let modified = model.state();
        assert!(modified.bodies[0].is_surface());
        assert_eq!(modified.bodies[0].support_frame(), state.bodies[0].support_frame());
        let (support, face) = profile.resolve(&modified).unwrap();
        let support_center = crate::apply_point(&motion, Vec3::new(0.0, 0.0, 2.0));
        assert_eq!(crate::appearance::face_index_at(support, support_center), Some(face));
    }
    #[test]
    fn adjacent_matching_follows_neighboring_wall_jets_and_sews_the_same_conditions() {
        use solidcraft_kernel::api::Vec3;
        let source = crate::kernel::box_solid(Vec3::new(-1.0, -1.0, -2.0), Vec3::new(1.0, 1.0, 0.0)).unwrap();
        let top = (0..source.face_count()).find(|&i| source.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        let support = support::BoundarySupport::from_adjacent_faces(&source, top).unwrap();
        for t in [0.031, 0.27, 0.58, 0.89] {
            let target = support.target(t, &Placement::default(), 2).unwrap();
            assert!(target.normal.dot(Vec3::Z).abs() < 1e-9);
            assert!(!target.corner);
            assert!(target.normal.dot(target.tangent).abs() < 1e-9);
        }
        assert!(support.target(0.0, &Placement::default(), 2).unwrap().corner);
        let mut state = crate::ModelState::default();
        state.bodies.push(crate::ModelBody::new("Support".into(), source, 1));
        let reference = SupportRef::face(&state.bodies[0], top).unwrap();
        for order in [1, 2] {
            let parameters = Parameters { dimensions: [2.0; 3], segments: [3; 3], ..Default::default() };
            let cage = parameters.build().unwrap();
            let bottom: Vec<_> = cage
                .faces
                .iter()
                .enumerate()
                .filter(|(_, face)| face.iter().all(|&i| (cage.points[i].z + 1.0).abs() < 1e-9))
                .map(|(i, _)| i)
                .collect();
            let cage = cage.delete_faces(&bottom).unwrap();
            let ring = cage.boundary_loops().unwrap().remove(0);
            let definition = Definition {
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                placement: Placement { origin: Vec3::Z, ..Default::default() },
                cage,
                parameters,
                symmetry: None,
                hierarchy: None,
                frozen: Default::default(),
                result: None,
            };
            let request =
                MatchRequest { source: reference.clone(), adjacent_faces: true, edge: [ring[0], ring[1]], order, tolerances: Default::default() };
            let (matched, report) = Matching::attach(&definition, &state, request, 0.01).unwrap_or_else(|e| panic!("adjacent G{order}: {e}"));
            assert!(report.position_mm <= 0.001 && report.tangent_deg <= 0.1);
            assert!(order < 2 || report.curvature_relative <= 0.01);
            assert!(matched.matching.as_ref().unwrap().adjacent_faces);
            let (cad, _) = convert(&matched, 0.01).unwrap();
            let (closed, cap) = cap(&matched, &state, &cad, 0.01).unwrap().unwrap();
            assert!(!closed.is_surface() && closed.validity().is_empty());
            assert_eq!(cap.face_count(), 1);
            assert_eq!(closed.face_count(), cad.face_count() + 1);
            assert!(crate::kernel::measure(&closed).unwrap().volume > 0.1);
            let mesh = cad.mesh(&crate::kernel::MeshTolerance::chord(0.01)).unwrap();
            for (i, faces) in mesh.edge_faces.iter().enumerate().filter(|(_, faces)| faces.len() == 1) {
                let curve = crate::kernel::edge_geometry(&cad, &[i]).unwrap().remove(0);
                let face = crate::kernel::face_geometry(&cad, faces[0] as usize).unwrap();
                for t in [0.25, 0.5, 0.75] {
                    let point = curve.at(t).unwrap().0;
                    let uv = face.parameters(point, None, 1e-7).unwrap();
                    let jet = face.surface.jet(uv[0], uv[1]).unwrap();
                    let normal = if (point.x.abs() - 1.0).abs() < 1e-5 { Vec3::X } else { Vec3::Y };
                    assert!(jet.normal().unwrap().dot(normal).abs().det_acos().to_degrees() < 0.11);
                    if order == 2 {
                        let along = normal.cross(Vec3::Z);
                        for (a, b) in [(along, along), (along, Vec3::Z), (Vec3::Z, Vec3::Z)] {
                            assert!(jet.curvature(a, b).unwrap().abs() < 0.004);
                        }
                    }
                }
            }
            let decoded: Definition = serde_json::from_value(serde_json::to_value(&matched).unwrap()).unwrap();
            assert!(decoded.matching.as_ref().unwrap().adjacent_faces);
        }
    }
    #[test]
    fn matching_survives_serialization_and_recomputes_native_edge_bindings() {
        use solidcraft_kernel::api::Vec3;
        let state = |width: f64| {
            let mut state = crate::ModelState::default();
            state.bodies.push(crate::ModelBody::new("Support".into(), crate::kernel::box_solid(Vec3::ZERO, Vec3::new(width, 6.0, 8.0)).unwrap(), 1));
            state
        };
        let old = state(4.0);
        let body = &old.bodies[0];
        let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        let source = SupportRef::face(body, top).unwrap();
        for order in 0..=2 {
            let parameters = Parameters { kind: "face".into(), dimensions: [4.0, 6.0, 1.0], segments: [2; 3], ..Default::default() };
            let definition = Definition {
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                placement: Placement { origin: Vec3::new(2.0, 3.0, 3.0), ..Default::default() },
                cage: parameters.build().unwrap(),
                parameters,
                symmetry: None,
                hierarchy: None,
                frozen: Default::default(),
                result: None,
            };
            let ring = definition.cage.boundary_loops().unwrap().remove(0);
            let request =
                MatchRequest { adjacent_faces: false, source: source.clone(), edge: [ring[0], ring[1]], order, tolerances: Default::default() };
            let (matched, report) = Matching::attach(&definition, &old, request, 0.01).unwrap();
            assert!(report.position_mm <= 0.001);
            let matched: Definition = serde_json::from_value(serde_json::to_value(&matched).unwrap()).unwrap();
            let (resized, report) = matched
                .matching
                .as_ref()
                .unwrap()
                .recompute(&matched, &state(8.0), 0.01)
                .unwrap_or_else(|e| panic!("resize order {order}, metadata {:?}: {e}", matched.matching));
            assert!(report.position_mm <= 0.001);
            let (cad, _) = convert(&resized, 0.01).unwrap();
            assert!(cad.is_surface());
            let mesh = cad.mesh(&crate::kernel::MeshTolerance::chord(0.01)).unwrap();
            let boundary: Vec<_> = mesh.edges.iter().zip(&mesh.edge_faces).filter(|(_, f)| f.len() == 1).flat_map(|(e, _)| e).copied().collect();
            assert!(!boundary.is_empty());
            for point in &boundary {
                assert!((point.z - 8.0).abs() < 0.0011);
            }
            for corner in [Vec3::new(0.0, 0.0, 8.0), Vec3::new(8.0, 0.0, 8.0), Vec3::new(8.0, 6.0, 8.0), Vec3::new(0.0, 6.0, 8.0)] {
                assert!(boundary.iter().any(|p| p.dist(corner) < 0.0011), "missing resized corner {corner:?}");
            }
            assert!(matched.matching.as_ref().unwrap().recompute(&matched, &crate::ModelState::default(), 0.01).is_err());
            assert!(cad.face_count() <= matched.cage.faces.len());
        }
    }
    #[test]
    fn named_match_boundary_keeps_its_seam_through_native_reordering_and_source_changes() {
        use solidcraft_kernel::api::{Vec3, record::brep::Loop};
        let old_body = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(4.0, 6.0, 8.0)).unwrap();
        let top = (0..old_body.face_count()).find(|&i| old_body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        let mut state = crate::ModelState::default();
        state.bodies.push(crate::ModelBody::new("Support".into(), old_body.clone(), 1));
        let source = SupportRef::face(&state.bodies[0], top).unwrap();
        let (old, binding) = source.resolve_bound(&state, false, None).unwrap();
        let binding: support::BoundaryBinding = serde_json::from_value(serde_json::to_value(&binding).unwrap()).unwrap();
        let bytes = crate::kernel::encode_native_body(&old_body).unwrap();
        let mut saved = solidcraft_kernel::api::record::native::decode(&bytes).unwrap();
        for wire in &mut saved.solid.faces[top].loops {
            if let Loop::Edges { edges } = wire {
                edges.rotate_left(1);
            }
        }
        // Rebuild canonical edge/vertex numbering after the changed first walk.
        // Native decoding retains all of its ordinary structural/geometric checks.
        saved.solid = saved.solid.canonical().unwrap().brep;
        let shifted = crate::kernel::decode_native_body(&solidcraft_kernel::api::record::native::encode(&saved).unwrap()).unwrap();
        let mut reordered = crate::ModelState::default();
        reordered.bodies.push(crate::ModelBody::new("Support".into(), shifted, 1));
        let raw = source.resolve(&reordered).unwrap();
        let (bound, _) = source.resolve_bound(&reordered, false, Some(&binding)).unwrap();
        let first = support::BoundaryCoordinate { curve: 0, fraction: 0.25 };
        assert!(old.at_coordinate(&first).unwrap().0.dist(raw.at_coordinate(&first).unwrap().0) > 1.0);
        for curve in 0..4 {
            for fraction in [0.0, 0.25, 0.7, 1.0] {
                let coordinate = support::BoundaryCoordinate { curve, fraction };
                let (a, ta) = old.at_coordinate(&coordinate).unwrap();
                let (b, tb) = bound.at_coordinate(&coordinate).unwrap();
                assert!(a.dist(b) < 1e-12);
                assert!(ta.dist(tb) < 1e-12, "the derivative must follow the same orientation");
            }
        }
        let mut resized = crate::ModelState::default();
        resized.bodies.push(crate::ModelBody::new("Support".into(), crate::kernel::box_solid(Vec3::ZERO, Vec3::new(8.0, 6.0, 10.0)).unwrap(), 1));
        let (large, _) = source.resolve_bound(&resized, false, Some(&binding)).unwrap();
        for curve in 0..4 {
            for fraction in [0.0, 0.3, 1.0] {
                let coordinate = support::BoundaryCoordinate { curve, fraction };
                let p = old.at_coordinate(&coordinate).unwrap().0;
                assert!(large.at_coordinate(&coordinate).unwrap().0.dist(Vec3::new(p.x * 2.0, p.y, 10.0)) < 1e-10);
            }
        }
        let matrix = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [30.0, 40.0, 50.0, 1.0]];
        let mut moved = crate::ModelState::default();
        moved.bodies.push(state.body_in_frame(&state.bodies[0], &matrix).unwrap());
        let (rigid, _) = source.resolve_bound(&moved, false, Some(&binding)).unwrap();
        for curve in 0..4 {
            for fraction in [0.0, 0.3, 1.0] {
                let coordinate = support::BoundaryCoordinate { curve, fraction };
                let (p, t) = old.at_coordinate(&coordinate).unwrap();
                let (q, u) = rigid.at_coordinate(&coordinate).unwrap();
                assert!(q.dist(crate::apply_point(&matrix, p)) < 1e-10);
                assert!(u.dist(crate::apply_vector(&matrix, t)) < 1e-10);
            }
        }
    }
    #[test]
    fn legacy_match_recovers_only_a_unique_unchanged_physical_boundary() {
        use solidcraft_kernel::api::{Vec3, record::brep::Loop};
        let body = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(4.0, 6.0, 8.0)).unwrap();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        let mut old = crate::ModelState::default();
        old.bodies.push(crate::ModelBody::new("Support".into(), body.clone(), 1));
        let source = SupportRef::face(&old.bodies[0], top).unwrap();
        let mut saved = solidcraft_kernel::api::record::native::decode(&crate::kernel::encode_native_body(&body).unwrap()).unwrap();
        for wire in &mut saved.solid.faces[top].loops {
            if let Loop::Edges { edges } = wire {
                edges.rotate_left(1);
            }
        }
        // Rebuild canonical edge/vertex numbering after the changed first walk.
        // Native decoding retains all of its ordinary structural/geometric checks.
        saved.solid = saved.solid.canonical().unwrap().brep;
        let shifted = crate::kernel::decode_native_body(&solidcraft_kernel::api::record::native::encode(&saved).unwrap()).unwrap();
        let mut now = crate::ModelState::default();
        now.bodies.push(crate::ModelBody::new("Support".into(), shifted, 1));
        for order in 0..=2 {
            let parameters = Parameters { kind: "face".into(), dimensions: [4.0, 6.0, 1.0], segments: [2; 3], ..Default::default() };
            let definition = Definition {
                cage: parameters.build().unwrap(),
                parameters,
                placement: Placement { origin: Vec3::new(2.0, 3.0, 8.0), ..Default::default() },
                matching: None,
                hierarchy: None,
                symmetry: None,
                profile: None,
                pipe: None,
                imported: None,
                frozen: Default::default(),
                result: None,
            };
            let ring = definition.cage.boundary_loops().unwrap().remove(0);
            let request =
                MatchRequest { source: source.clone(), adjacent_faces: false, edge: [ring[0], ring[1]], order, tolerances: Default::default() };
            let (mut legacy, _) = Matching::attach(&definition, &old, request, 0.01).unwrap();
            legacy.matching.as_mut().unwrap().binding = None;
            let before = serde_json::to_value(&legacy).unwrap();
            let (restored, report) = legacy.matching.as_ref().unwrap().recompute(&legacy, &now, 0.01).unwrap();
            assert_eq!(restored.cage, legacy.cage, "G{order} legacy authoring controls must not rotate or drift");
            assert!(restored.matching.as_ref().unwrap().binding.is_some());
            let mut existing_fields = serde_json::to_value(&restored).unwrap();
            existing_fields["matching"].as_object_mut().unwrap().remove("binding");
            assert_eq!(existing_fields, before, "legacy upgrade may add only its certified binding");
            assert!(report.position_mm <= 0.001);
            let mut changed = crate::ModelState::default();
            changed.bodies.push(crate::ModelBody::new("Support".into(), crate::kernel::box_solid(Vec3::ZERO, Vec3::new(12.0, 6.0, 8.0)).unwrap(), 1));
            assert!(legacy.matching.as_ref().unwrap().recompute(&legacy, &changed, 0.01).is_err());
            assert_eq!(serde_json::to_value(&legacy).unwrap(), before, "refusal must retain the authored source");
        }
        let tiny = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(0.2, 0.2, 0.2)).unwrap();
        let support = support::BoundarySupport::from_face(&tiny, top).unwrap();
        let coordinates = [0.0, 0.25, 0.5, 0.75].map(|f| support.coordinate(f).unwrap());
        let points = coordinates.iter().map(|c| support.at_coordinate(c).unwrap().0).collect::<Vec<_>>();
        assert!(support.recover_legacy(&coordinates, &points, 1.0).err().unwrap().to_string().contains("ambiguous"));
    }
    #[test]
    fn two_open_edges_with_the_same_incidence_follow_distinct_named_vertices() {
        use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
        let sheet = |radius: f64, sweep: f64| {
            let a = Vec2::new(radius, 0.0);
            let b = Vec2::new(radius * sweep.det_cos(), radius * sweep.det_sin());
            let outer = Loop2 { segs: vec![Seg2::Arc { center: Vec2::ZERO, radius, start: 0.0, sweep }, Seg2::Line { a: b, b: a }] };
            crate::kernel::patch_region(&Plane::XY, &Region2 { outer, holes: Vec::new() }).unwrap()
        };
        let state = |body| {
            let mut state = crate::ModelState::default();
            state.bodies.push(crate::ModelBody::new("Support".into(), body, 1));
            state
        };
        let original = state(sheet(4.0, std::f64::consts::PI));
        assert_eq!(original.bodies[0].body.edge_count(), 2);
        let reference = SupportRef::face(&original.bodies[0], 0).unwrap();
        let (before, binding) = reference.resolve_bound(&original, false, None).unwrap();
        let record = serde_json::to_value(&binding).unwrap();
        for curve in record["curves"].as_array().unwrap() {
            assert_eq!(curve["start"], curve["end"]);
            assert!(curve["intrinsic"].is_null());
            let vertices = curve["endpoint_vertices"].as_array().unwrap();
            assert_ne!(vertices[0], vertices[1]);
        }
        let binding = serde_json::from_value(record).unwrap();
        let after = state(sheet(4.0, std::f64::consts::FRAC_PI_2 * 1.9));
        let (after, _) = reference.resolve_bound(&after, false, Some(&binding)).unwrap();
        let bound = |wire: &support::BoundarySupport, curve| {
            let a = wire.at_coordinate(&support::BoundaryCoordinate { curve, fraction: 0.0 }).unwrap().0;
            let b = wire.at_coordinate(&support::BoundaryCoordinate { curve, fraction: 1.0 }).unwrap().0;
            (a, b)
        };
        for i in 0..2 {
            let (a, b) = bound(&before, i);
            let (x, y) = bound(&after, i);
            assert_eq!(a.x.is_sign_positive(), x.x.is_sign_positive());
            assert_eq!(b.x.is_sign_positive(), y.x.is_sign_positive());
            assert!((x.len() - 4.0).abs() < 1e-9 && (y.len() - 4.0).abs() < 1e-9);
        }
        assert!(after.supports_curvature());
        assert!(after.target(0.2, &Placement::default(), 2).unwrap().normal.dot(Vec3::Z).abs() > 0.99);
    }

    #[test]
    fn periodic_support_binding_follows_radius_and_real_source_frame_but_refuses_intrinsic_rewrites() {
        use solidcraft_kernel::api::Vec3;
        let cylinder = |radius, height| crate::kernel::cylinder(Vec3::ZERO, Vec3::Z, radius, height).unwrap();
        let body = cylinder(2.0, 3.0);
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        let mut state = crate::ModelState::default();
        state.bodies.push(crate::ModelBody::new("Support".into(), body.clone(), 1));
        let source = SupportRef::face(&state.bodies[0], top).unwrap();
        let (old, binding) = source.resolve_bound(&state, false, None).unwrap();
        assert_eq!(old.curve_count(), 1);
        let binding: support::BoundaryBinding = serde_json::from_value(serde_json::to_value(&binding).unwrap()).unwrap();
        let mut resized = crate::ModelState::default();
        resized.bodies.push(crate::ModelBody::new("Support".into(), cylinder(4.0, 5.0), 1));
        let (large, _) = source.resolve_bound(&resized, false, Some(&binding)).unwrap();
        for fraction in [0.0, 0.13, 0.37, 0.79, 1.0] {
            let coordinate = support::BoundaryCoordinate { curve: 0, fraction };
            let p = old.at_coordinate(&coordinate).unwrap().0;
            assert!(large.at_coordinate(&coordinate).unwrap().0.dist(Vec3::new(p.x * 2.0, p.y * 2.0, 5.0)) < 1e-9);
        }
        let matrix = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [30.0, 40.0, 50.0, 1.0]];
        let mut moved = crate::ModelState::default();
        moved.bodies.push(state.body_in_frame(&state.bodies[0], &matrix).unwrap());
        let (rigid, _) = source.resolve_bound(&moved, false, Some(&binding)).unwrap();
        for fraction in [0.0, 0.13, 0.37, 0.79, 1.0] {
            let coordinate = support::BoundaryCoordinate { curve: 0, fraction };
            let p = old.at_coordinate(&coordinate).unwrap().0;
            assert!(rigid.at_coordinate(&coordinate).unwrap().0.dist(crate::apply_point(&matrix, p)) < 1e-9);
        }
        // The same geometric circle redefined with a different intrinsic seam has no source
        // placement to follow. Its old fractional anchors must not silently rotate with it.
        let rotation = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let mut rewritten = crate::ModelState::default();
        rewritten.bodies.push(crate::ModelBody::new("Support".into(), crate::kernel::transform_matrix(&body, rotation).unwrap(), 1));
        assert!(source.resolve_bound(&rewritten, false, Some(&binding)).is_err());
        let certificate = serde_json::to_value(&binding).unwrap();
        // Interval-only changes must fail even if the complete rational shape
        // coefficients are identical (shape() ignores trimmed spline intervals).
        let mut shifted_interval = certificate.clone();
        shifted_interval["curves"][0]["intrinsic"]["interval"][0] = serde_json::json!(0.125);
        let shifted_interval: support::BoundaryBinding = serde_json::from_value(shifted_interval).unwrap();
        shifted_interval.validate().unwrap();
        assert!(source.resolve_bound(&state, false, Some(&shifted_interval)).is_err());
        let mut wrong_kind = serde_json::to_value(&binding).unwrap();
        wrong_kind["curves"][0]["intrinsic"]["kind"] = serde_json::json!("different-exact-curve-kind");
        let wrong_kind: support::BoundaryBinding = serde_json::from_value(wrong_kind).unwrap();
        assert!(source.resolve_bound(&state, false, Some(&wrong_kind)).is_err());
        let mut oversized = serde_json::to_value(&binding).unwrap();
        oversized["curves"][0]["intrinsic"]["points"] = serde_json::json!(vec![[0.0, 0.0, 0.0]; 257]);
        let oversized: support::BoundaryBinding = serde_json::from_value(oversized).unwrap();
        assert!(oversized.validate().is_err());
        // A real 3 -> 4 resize changes normalized 3/4 knots by one rounding
        // step, while all indexed controls keep their physical phase/direction.
        let mut seed = crate::ModelState::default();
        let body = cylinder(3.0, 2.0);
        seed.bodies.push(crate::ModelBody::new("Support".into(), body, 1));
        let reference = SupportRef::face(&seed.bodies[0], top).unwrap();
        let (original, bound) = reference.resolve_bound(&seed, false, None).unwrap();
        let mut scaled = crate::ModelState::default();
        scaled.bodies.push(crate::ModelBody::new("Support".into(), cylinder(4.0, 3.0), 1));
        let (large, _) = reference.resolve_bound(&scaled, false, Some(&bound)).unwrap();
        let matrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [7.0, -4.0, 9.0, 1.0]];
        let mut moved = crate::ModelState::default();
        moved.bodies.push(scaled.body_in_frame(&scaled.bodies[0], &matrix).unwrap());
        let (transformed, _) = reference.resolve_bound(&moved, false, Some(&bound)).unwrap();
        for fraction in [0.0, 0.13, 0.25, 0.37, 0.5, 0.75, 0.79, 1.0] {
            let coordinate = support::BoundaryCoordinate { curve: 0, fraction };
            let (point, tangent) = original.at_coordinate(&coordinate).unwrap();
            let expected = Vec3::new(point.x * 4.0 / 3.0, point.y * 4.0 / 3.0, 3.0);
            let (actual, direction) = large.at_coordinate(&coordinate).unwrap();
            assert!(actual.dist(expected) < 1e-9);
            assert!(direction.normalized().unwrap().dot(tangent.normalized().unwrap()) > 1.0 - 1e-12);
            let (actual, direction) = transformed.at_coordinate(&coordinate).unwrap();
            assert!(actual.dist(crate::apply_point(&matrix, expected)) < 1e-9);
            assert!(direction.normalized().unwrap().dot(crate::apply_vector(&matrix, tangent).normalized().unwrap()) > 1.0 - 1e-12);
        }
        let certificate = serde_json::to_value(&bound).unwrap();
        for (label, changed) in [
            ("real parameter change", vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.750001, 0.750001, 1.0, 1.0, 1.0]),
            ("split knot multiplicity", vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, f64::from_bits(0.75_f64.to_bits() + 1), 1.0, 1.0, 1.0]),
        ] {
            let mut altered = certificate.clone();
            altered["curves"][0]["intrinsic"]["knots"] = serde_json::json!(changed);
            let altered: support::BoundaryBinding = serde_json::from_value(altered).unwrap();
            altered.validate().unwrap();
            assert!(reference.resolve_bound(&seed, false, Some(&altered)).is_err(), "{label} must retain explicit reattachment refusal");
        }
    }
    #[test]
    fn a_nonplanar_closed_wire_refuses_tangent_and_curvature_support() {
        use solidcraft_kernel::api::Vec3;
        let body = crate::kernel::box_solid(Vec3::ZERO, Vec3::new(3.0, 2.0, 1.0)).unwrap();
        let record = body.try_record().unwrap();
        let points = [[0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 2.0, 0.0], [3.0, 2.0, 1.0], [0.0, 2.0, 1.0], [0.0, 0.0, 1.0]];
        let vertices: Vec<_> = points.iter().map(|p| record.vertices.iter().position(|v| &v.point == p).unwrap() as u32).collect();
        let edges: Vec<_> = vertices
            .iter()
            .zip(vertices.iter().cycle().skip(1))
            .take(vertices.len())
            .map(|(&a, &b)| record.edges.iter().position(|e| e.vertices == [a, b] || e.vertices == [b, a]).unwrap())
            .collect();
        let wire = support::BoundarySupport::from_edges(&body, &edges).unwrap();
        assert!(!wire.supports_curvature());
        assert!(wire.target(0.2, &Placement::default(), 0).is_ok());
        for order in [1, 2] {
            assert!(wire.target(0.2, &Placement::default(), order).is_err());
        }
    }

    #[test]
    fn exact_face_and_reordered_wire_supports_match_a_placed_form_and_sew_to_cad() {
        use solidcraft_kernel::api::Vec3;
        let body = crate::kernel::box_solid(Vec3::new(10.0, 20.0, 0.0), Vec3::new(14.0, 26.0, 8.0)).unwrap();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        let face = support::BoundarySupport::from_face(&body, top).unwrap();
        let resized = crate::kernel::box_solid(Vec3::new(10.0, 20.0, 0.0), Vec3::new(18.0, 26.0, 8.0)).unwrap();
        let resized = support::BoundarySupport::from_face(&resized, top).unwrap();
        for curve in 0..4 {
            let coordinate = support::BoundaryCoordinate { curve, fraction: 0.0 };
            let old = face.at(face.fraction(&coordinate).unwrap()).unwrap().0;
            let new = resized.at(resized.fraction(&coordinate).unwrap()).unwrap().0;
            assert!(new.dist(Vec3::new(10.0 + (old.x - 10.0) * 2.0, old.y, old.z)) < 1e-8);
        }
        for fraction in [0.0, 0.13, 0.37, 0.88] {
            let coordinate = face.coordinate(fraction).unwrap();
            assert!((face.fraction(&coordinate).unwrap() - fraction).abs() < 1e-12);
        }
        let mesh = body.mesh(&crate::kernel::MeshTolerance::chord(0.01)).unwrap();
        let edges: Vec<_> = mesh.edge_faces.iter().enumerate().filter(|(_, faces)| faces.contains(&(top as u32))).map(|(i, _)| i).rev().collect();
        assert_eq!(edges.len(), 4);
        let wire = support::BoundarySupport::from_edges(&body, &edges).unwrap();
        assert!(face.supports_curvature() && wire.supports_curvature());
        assert!(support::BoundarySupport::from_edges(&body, &edges[..2]).is_err());
        let placement = Placement { origin: Vec3::new(12.0, 23.0, 3.0), ..Default::default() };
        for support in [&face, &wire] {
            for t in [0.0, 0.21, 0.57, 0.99] {
                let target = support.target(t, &placement, 2).unwrap();
                assert!((target.point.z - 5.0).abs() < 1e-8);
                assert!((target.normal.dot(Vec3::Z).abs() - 1.0).abs() < 1e-8);
                assert!(target.support.curvature(Vec3::X, Vec3::X).unwrap().abs() < 1e-10);
            }
        }
        for order in 0..=2 {
            let parameters = Parameters { kind: "face".into(), dimensions: [4.0, 6.0, 1.0], segments: [2; 3], ..Default::default() };
            let definition = Definition {
                placement: placement.clone(),
                cage: parameters.build().unwrap(),
                parameters,
                symmetry: None,
                hierarchy: None,
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                frozen: Default::default(),
                result: None,
            };
            let ring = definition.cage.boundary_loops().unwrap().remove(0);
            let config = face.initialize(&definition.cage, &placement, [ring[0], ring[1]], order, Default::default()).unwrap();
            let result = face.match_opening(&definition, &config, 0.01).unwrap();
            assert!(result.report.position_mm <= 0.001);
            assert!(order == 0 || result.report.tangent_deg <= 0.1);
            assert!(order < 2 || result.report.curvature_relative <= 0.01);
            let final_definition = Definition { cage: result.cage, ..definition };
            let (cad, report) = convert(&final_definition, 0.01).unwrap();
            assert!(!cad.is_mesh() && cad.is_surface() && !report.solid);
            let mesh = cad.mesh(&crate::kernel::MeshTolerance::chord(0.01)).unwrap();
            for (edge, faces) in mesh.edges.iter().zip(&mesh.edge_faces) {
                if faces.len() == 1 {
                    assert!(edge.iter().all(|p| (p.z - 8.0).abs() < 0.001));
                }
            }
            if order > 0 {
                for i in 0..cad.face_count() {
                    let geometry = crate::kernel::face_geometry(&cad, i).unwrap();
                    let jet = geometry.surface.jet(0.37, 0.61).unwrap();
                    assert!((jet.point.z - 8.0).abs() < 1e-7);
                    assert!((jet.normal().unwrap().dot(Vec3::Z).abs() - 1.0).abs() < 1e-7);
                    assert!(jet.curvature(Vec3::X, Vec3::X).unwrap().abs() < 1e-7);
                    assert!(jet.curvature(Vec3::X, Vec3::Y).unwrap().abs() < 1e-7);
                    assert!(jet.curvature(Vec3::Y, Vec3::Y).unwrap().abs() < 1e-7);
                }
            }
        }
    }
    #[test]
    fn rigid_placement_moves_the_cad_sheet_and_loads_older_local_cages() {
        use solidcraft_kernel::api::Vec3;
        let parameters = Parameters { kind: "face".into(), dimensions: [10.0; 3], segments: [1; 3], ..Default::default() };
        let cage = parameters.build().unwrap().with_creases(&[], &[0, 1, 2, 3], 10.0).unwrap();
        let matrix = crate::rigid(Vec3::new(30.0, 40.0, 50.0), Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_2);
        let definition = Definition {
            placement: Placement::from_matrix(&matrix).unwrap(),
            cage,
            parameters,
            symmetry: None,
            hierarchy: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let (body, report) = convert(&definition, 0.01).unwrap();
        assert!(!report.solid && body.is_surface());
        let mesh = body.mesh(&crate::kernel::MeshTolerance::chord(0.01)).unwrap();
        let bounds: solidcraft_geom::Aabb3 = mesh.positions.iter().copied().collect();
        assert!(bounds.center().dist(Vec3::new(30.0, 40.0, 50.0)) < 1e-9);
        assert!(bounds.size().dist(Vec3::new(10.0, 0.0, 10.0)) < 1e-8);
        assert!(mesh.normals.iter().all(|n| n.dot(-Vec3::Y) > 1.0 - 1e-9));
        let mut old = serde_json::to_value(&definition).unwrap();
        old.as_object_mut().unwrap().remove("placement");
        let old: Definition = serde_json::from_value(old).unwrap();
        assert!(old.placement.is_identity());
        assert_eq!(old.cage, definition.cage);
        let mut invalid = crate::IDENTITY;
        invalid[0][0] = -1.0;
        assert!(Placement::from_matrix(&invalid).is_err());
        invalid[0][0] = 2.0;
        assert!(Placement::from_matrix(&invalid).is_err());
    }
    /// A cube of 20 mm is mirrored about its YZ plane and repeats twice about its Z axis: saved
    /// with either symmetry it opens with it, and without a warning. The same records with every
    /// control as its own partner still lead from partner to partner as they should, but they are
    /// not the cube's symmetry: its corner at (10, 10, 10) lies 10 mm from the plane and 14 mm
    /// from the axis. With the circular record the Form opens as it was saved, without symmetry,
    /// and the design says so. The mirror record is read as before, by its partners alone.
    #[test]
    fn a_saved_circular_symmetry_that_is_not_the_cages_own_is_turned_off_when_the_design_opens() {
        use crate::{Document, FeatureKind, Operation};
        use cad_geom::symmetry::{CircularAxis, SymmetryMap};
        use solidcraft_feature_forms::symmetry::Symmetry;
        use solidcraft_kernel::api::Vec3;
        let parameters = Parameters { dimensions: [20.0; 3], segments: [1; 3], ..Default::default() };
        let cage = parameters.build().unwrap();
        assert_eq!(cage.points.len(), 8);
        let mirror = Symmetry::new(&cage, 0).unwrap();
        let turn = SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, 2).unwrap());
        let circular = Symmetry::of(turn, Vec::new()).rederive(&cage).unwrap();
        let saved = |symmetry: &Symmetry| Definition { symmetry: Some(symmetry.clone()), ..plain_form(parameters.clone(), cage.clone()) };
        let opened = |definition: &Definition| {
            let mut document = Document::new("Symmetry");
            let kind = FeatureKind::Form {
                definition: Box::new(definition.clone()),
                tolerance: "0.05 mm".into(),
                operation: Operation::NewBody,
                targets: Vec::new(),
            };
            let id = document.add_feature(kind, None).unwrap();
            let reopened = Document::from_json(&document.to_json()).unwrap();
            let FeatureKind::Form { definition, .. } = &reopened.feature(id).unwrap().kind else { panic!("expected saved Form") };
            (definition.as_ref().clone(), reopened.load_warnings.clone(), reopened)
        };
        for symmetry in [&mirror, &circular] {
            let (definition, warnings, _) = opened(&saved(symmetry));
            assert_eq!((definition.symmetry.as_ref(), warnings), (Some(symmetry), Vec::new()));
            convert(&definition, 0.05).unwrap();
        }
        let own = |symmetry: &Symmetry| Symmetry { partners: (0..8).collect(), ..symmetry.clone() };
        own(&circular).validate(&cage).unwrap();
        assert!(convert(&saved(&own(&circular)), 0.05).is_err());
        let (definition, warnings, reopened) = opened(&saved(&own(&circular)));
        assert_eq!(definition, Definition { symmetry: None, ..saved(&circular) });
        assert_eq!(
            warnings,
            ["Form1: its saved circular symmetry does not match its cage (control positions must repeat around the axis); symmetry was turned off"]
        );
        convert(&definition, 0.05).unwrap();
        // Saved again, it is a Form without symmetry: nothing is left to say.
        assert!(Document::from_json(&reopened.to_json()).unwrap().load_warnings.is_empty());
        let (definition, warnings, _) = opened(&saved(&own(&mirror)));
        assert_eq!((definition.symmetry, warnings), (Some(own(&mirror)), Vec::new()));
        convert(&saved(&own(&mirror)), 0.05).unwrap();
        // A damaged record, with a partner short, is not turned off: the Form reports it when it
        // is built, as it did.
        let short = Symmetry { partners: (0..7).collect(), ..circular.clone() };
        let (definition, warnings, _) = opened(&saved(&short));
        assert_eq!((definition.symmetry.as_ref(), warnings), (Some(&short), Vec::new()));
        assert!(convert(&definition, 0.05).unwrap_err().to_string().contains("invalid saved symmetry"));
    }
    thread_local! {
        /// Fits [`convert_once`] made on this thread, and who cancels as the second one starts.
        static FITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static CANCEL_SECOND: std::cell::RefCell<Option<std::sync::Arc<crate::progress::Progress>>> = const { std::cell::RefCell::new(None) };
        /// The fits, counted from 1, that end refused by the check, whatever the kernel thinks of them.
        static REFUSED: std::cell::Cell<&'static [usize]> = const { std::cell::Cell::new(&[]) };
    }
    pub(super) fn fit_started() -> Result<()> {
        FITS.with(|fits| fits.set(fits.get() + 1));
        if FITS.get() == 2 {
            CANCEL_SECOND.with_borrow(|progress| progress.iter().for_each(|progress| progress.cancel()));
        }
        if REFUSED.get().contains(&FITS.get()) {
            return Err(DocError::Invalid(format!("fit {} failed native validation", FITS.get())));
        }
        Ok(())
    }
    /// `f`'s result and the fits it made on this thread.
    fn fits<R>(f: impl FnOnce() -> R) -> (R, usize) {
        FITS.set(0);
        let result = f();
        (result, FITS.get())
    }
    /// [`fits`], with the check refusing the fits `refused`: which shapes it refuses by itself is
    /// the kernel's matter, what follows a refusal is not.
    fn fits_refusing<R>(refused: &'static [usize], f: impl FnOnce() -> R) -> (R, usize) {
        REFUSED.set(refused);
        let out = fits(f);
        REFUSED.set(&[]);
        out
    }
    /// A flat sheet of `segments` faces with its points at `positions`, thickened with sharp rims.
    fn thick_sheet(segments: [usize; 3], positions: &[[f64; 3]], creased: &[usize], thickness: f64) -> Definition {
        let parameters = Parameters { kind: "face".into(), dimensions: [100.0, 100.0, 1.0], segments, ..Default::default() };
        let mut cage = parameters.build().unwrap();
        assert_eq!(cage.points.len(), positions.len());
        cage.points = positions.iter().map(|&[x, y, z]| solidcraft_kernel::api::Vec3::new(x, y, z)).collect();
        cage.vertex_creases = creased.iter().map(|&vertex| solidcraft_feature_forms::VertexCrease { vertex, sharpness: 7.2307 }).collect();
        plain_form(parameters, cage.thicken(thickness, true).unwrap())
    }
    /// A wavy sheet of 380 x 470 mm, thickened by 8 mm (#40710). Fitted at 0.05 mm, a curve at its
    /// rounded rim corner has a cusp and SMLib's check refuses the body; at a fifth it passes.
    fn wavy_sheet() -> Definition {
        let positions = [
            [-191.2064, -231.224, -41.916],
            [-58.8096, -237.8992, 40.6448],
            [-65.3144, -119.1216, -18.8184],
            [-189.308, -113.7368, 19.4072],
            [59.788, -239.0744, 16.4416],
            [66.572, -121.1, -7.6128],
            [192.4544, -234.7472, -50.9496],
            [186.6984, -120.2536, 23.5896],
            [-66.7536, 4.2584, -53.808],
            [-192.1608, 1.9424, 55.4904],
            [62.3752, 2.8048, -21.7664],
            [189.2096, 0.2136, 67.4504],
            [-67.316, 114.1432, -18.8184],
            [-191.2368, 120.3592, 19.4072],
            [60.9328, 118.4176, -7.6128],
            [192.316, 121.2552, 23.5896],
            [-64.5472, 233.0088, 40.6448],
            [-190.6616, 238.5912, -41.916],
            [68.0512, 239.3416, 16.4416],
            [192.8832, 238.9408, -50.9496],
        ];
        thick_sheet([3, 4, 1], &positions, &[], 8.0)
    }

    fn form_feature(definition: &Definition, operation: crate::Operation) -> crate::FeatureKind {
        crate::FeatureKind::Form { definition: Box::new(definition.clone()), tolerance: "0.05 mm".into(), operation, targets: Vec::new() }
    }

    /// Every way to the body takes the second fit, and says its tolerance and deviation: the live
    /// preview as an edit does, and a saved Form, where the evaluation leaves the check of the
    /// first fit to the end of the feature.
    #[test]
    fn a_form_the_check_refuses_is_fitted_once_more_at_a_fifth_of_the_tolerance() {
        let definition = wavy_sheet();
        // Refused by the kernel itself or not, the body the user gets passes the check.
        for (refused, least) in [(&[][..], 1), (&[1], 2)] {
            let ((body, report, ..), made) = fits_refusing(refused, || convert_with_selection(&definition, 0.05).unwrap());
            assert!((least..=2).contains(&made) && report.solid, "{refused:?}: {made} fits");
            assert_eq!(report.tolerance_mm, if made == 2 { 0.01 } else { 0.05 }, "{refused:?}");
            assert!(report.sampled_deviation_mm <= report.tolerance_mm, "{refused:?}: {report:?}");
            assert!(crate::kernel::check_kept(&body).is_ok(), "{refused:?}");
            // 380 x 470 x 8 mm is 1.43e6 mm³ flat; the waves add a few percent.
            let volume = crate::kernel::measure_mass(&body).unwrap().volume;
            assert!((1.43e6..1.5e6).contains(&volume), "{refused:?}: {volume}");
        }
        let ((body, ..), _) = fits_refusing(&[1], || convert(&definition, 0.05).unwrap());

        let mut document = crate::Document::new("Wavy");
        document.add_feature(form_feature(&definition, crate::Operation::NewBody), None).unwrap();
        for (refused, least) in [(&[][..], 1), (&[1], 2)] {
            let mut model = crate::Model::new();
            let ((), made) = fits_refusing(refused, || model.evaluate(&crate::Document::from_json(&document.to_json()).unwrap()));
            assert_eq!(model.results[0].error, None, "{refused:?}");
            assert!((least..=2).contains(&made), "{refused:?}: {made} fits");
            let state = model.state();
            let saved = &state.bodies[0].body;
            assert!(crate::kernel::check_kept(saved).is_ok(), "{refused:?}");
            assert!(refused.is_empty() || saved.same_content(&body));
        }
    }

    /// A box joined with another, and the sheet joined with that other one, which is part of the
    /// box now.
    fn sheet_joined_to_a_post(x: f64) -> crate::Document {
        let mut document = crate::Document::new("Post");
        for z in [0.0, 150.0] {
            let parameters = Parameters { kind: "box".into(), dimensions: [40.0, 40.0, 200.0], segments: [1; 3], ..Default::default() };
            let mut cage = parameters.build().unwrap();
            cage.points.iter_mut().for_each(|point| *point = solidcraft_kernel::api::Vec3::new(point.x + x, point.y, point.z + z));
            document.add_feature(form_feature(&plain_form(parameters, cage), crate::Operation::NewBody), None).unwrap();
        }
        let combine = crate::FeatureKind::Combine {
            target: "Body1".into(),
            tools: vec!["Body2".into()],
            tool_features: Vec::new(),
            operation: crate::Operation::Join,
            keep_tools: false,
            offset: None,
            offset_edges: Default::default(),
            offset_faces: Vec::new(),
            offset_radius: None,
            placement: Vec::new(),
        };
        document.add_feature(combine, None).unwrap();
        let mut sheet = form_feature(&wavy_sheet(), crate::Operation::Join);
        if let crate::FeatureKind::Form { targets, .. } = &mut sheet {
            *targets = vec!["Body2".into()];
        }
        document.add_feature(sheet, None).unwrap();
        document
    }

    /// The box is a post through the sheet: the check takes the two joined with the sheet's first
    /// fit, whose cusp the sheet brings along, and that body stays as it was. Clear of the sheet,
    /// the sheet stays a body of its own, which the check refuses: it is fitted once more. What
    /// the first try noted is not said twice.
    #[test]
    fn a_combined_form_is_fitted_again_only_where_its_result_is_refused() {
        // Two fits are the boxes'. A second fit of the sheet comes after a first one made again.
        // A kernel whose check takes the sheet's first fit by itself makes no other.
        for (x, refused, bodies, sheet_fits) in [(0.0, &[][..], 1, &[1][..]), (1000.0, &[], 2, &[1, 3]), (1000.0, &[3, 4], 2, &[3])] {
            let document = sheet_joined_to_a_post(x);
            let mut model = crate::Model::new();
            let ((), made) = fits_refusing(refused, || model.evaluate(&document));
            assert!(model.results.iter().all(|result| result.error.is_none()), "{:?}", model.results[3].error);
            assert_eq!(model.state().bodies.len(), bodies, "box at {x}");
            assert!(sheet_fits.contains(&(made - 2)), "box at {x}, {refused:?} refused: {made} fits");
            let note = model.results[3].warning.clone().unwrap_or_default();
            assert_eq!(note.matches("`Body2` is part of `Body1` now").count(), 1, "box at {x}: {note}");
        }
    }

    /// Cancel, given while the sheet's first fit is checked with the box, starts no other fit.
    #[test]
    fn cancel_during_the_check_of_a_combined_form_starts_no_second_fit() {
        struct AtTheCheck;
        impl crate::kernel::watch::Watch for AtTheCheck {
            fn cancelled(&self) -> bool {
                let mut checks = 0;
                crate::eval::cost_tests::count(|counts| checks = counts.kept_checks);
                FITS.get() == 3 && checks > 0
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let document = sheet_joined_to_a_post(1000.0);
        let ((), made) = fits(|| {
            crate::eval::cost_tests::counted(|| {
                crate::kernel::watch::scoped(Some(std::sync::Arc::new(AtTheCheck)), || crate::Model::new().evaluate(&document));
            });
        });
        assert_eq!(made, 3);
    }

    /// A sheet of 283 x 48 mm: the check refuses its fit at 0.01 mm, and at 0.002 mm there is none
    /// within the refinement budget, which would have the user type a larger tolerance.
    #[test]
    fn a_form_refused_twice_says_why_the_first_fit_was() {
        let positions = [
            [-144.7892, -23.7532, 0.0535],
            [2.4076, -24.0056, 0.1934],
            [-0.2072, 0.0522, -0.5908],
            [-139.8014, -0.0223, -0.1633],
            [142.5997, -23.6902, -0.415],
            [140.59, 0.0719, 1.2675],
            [1.5057, 23.518, 0.2289],
            [-142.6379, 23.8489, 0.0633],
            [139.8927, 24.3004, -0.491],
        ];
        let definition = thick_sheet([2, 2, 1], &positions, &[6, 1], -3.0308);
        let (error, made) = fits_refusing(&[1], || convert(&definition, 0.01).unwrap_err().to_string());
        assert!(made == 2 && error.contains("fit 1 failed native validation"), "{made}: {error}");
        let error = convert(&definition, 0.002).unwrap_err();
        assert!(!check_refused(&error), "the second fit fails for another reason: {error}");
        // Left to the kernel: its own refusal of the first fit, there or at the feature's end, or a
        // body that passes the check.
        match convert_with(&definition, 0.01, StarFit::Independent) {
            Err(first) => {
                assert!(check_refused(&first), "{first}");
                let (error, made) = fits(|| convert(&definition, 0.01).unwrap_err().to_string());
                assert_eq!((error, made), (first.to_string(), 2));
            }
            // A body the check at the feature's end refuses comes back itself, for that check to say why.
            Ok((body, report, refused)) => {
                assert!(report.solid && report.sampled_deviation_mm <= 0.01, "{report:?}");
                assert_eq!(crate::kernel::check_kept(&body).is_err(), refused);
                let (kept, made) = fits(|| convert(&definition, 0.01).unwrap().1);
                assert_eq!((kept.tolerance_mm, made), (0.01, if refused { 2 } else { 1 }));
            }
        }
    }

    #[test]
    fn a_form_a_finer_fit_cannot_cure_is_fitted_once() {
        let sphere = Parameters { kind: "sphere".into(), dimensions: [50.0; 3], ..Default::default() };
        let over_budget = plain_form(sphere.clone(), sphere.build().unwrap());
        let mut no_cage = over_budget.clone();
        no_cage.cage.faces[0][0] = usize::MAX;
        for (definition, tolerance, why) in [(&over_budget, 0.001, "CAD fit validation budget"), (&no_cage, 0.05, "invalid vertex")] {
            let (error, made) = fits(|| convert(definition, tolerance).unwrap_err().to_string());
            assert!(made == 1 && error.contains(why), "{made}: {error}");
        }
        let (_, made) = fits(|| convert(&over_budget, 0.05).unwrap());
        assert_eq!(made, 1);
    }

    /// Cancel, given as the second fit starts, ends it: without it that fit gives a body. The error
    /// is what the stopped fit ended with, not the refusal before it. Given at the start, there is
    /// no second fit.
    #[test]
    fn cancel_stops_the_second_fit_of_a_form() {
        let definition = wavy_sheet();
        let progress = std::sync::Arc::new(crate::progress::Progress::default());
        CANCEL_SECOND.set(Some(progress.clone()));
        let (error, made) = fits_refusing(&[1], || crate::progress::watch(progress.clone(), || convert(&definition, 0.05)).unwrap_err());
        CANCEL_SECOND.set(None);
        assert!(made == 2 && !check_refused(&error), "{made}: {error}");
        let (_, made) = fits_refusing(&[1], || crate::progress::watch(progress.clone(), || convert(&definition, 0.05)).unwrap_err());
        assert_eq!(made, 1, "a refused fit is not followed by another once the work is cancelled");
        let (error, made) = fits(|| crate::progress::watch(progress, || convert(&definition, 0.05)).unwrap_err());
        assert!(made == 1 && !check_refused(&error), "{made}: {error}");
    }
    #[test]
    fn sharp_thickened_sheet_is_a_valid_cad_solid_of_the_requested_height() {
        let parameters = Parameters { kind: "face".into(), dimensions: [10.0; 3], ..Default::default() };
        let cage = parameters.build().unwrap().thicken(2.0, true).unwrap();
        let definition = Definition {
            placement: Default::default(),
            cage,
            parameters,
            symmetry: None,
            hierarchy: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let (body, report) = convert(&definition, 0.02).unwrap();
        assert!(report.solid && !body.is_mesh() && !body.is_surface());
        let mesh = body.mesh(&crate::kernel::MeshTolerance::chord(0.02)).unwrap();
        let low = mesh.positions.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
        let high = mesh.positions.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        assert!(low.abs() < 1e-8 && (high - 2.0).abs() < 1e-8);
        let volume = crate::kernel::measure(&body).unwrap().volume;
        assert!(volume > 100.0 && volume < 201.0, "volume {volume}");
    }
    #[test]
    fn forms_deleted_local_leaf_is_an_open_cad_shell_with_surviving_identities() {
        let parameters = Parameters { dimensions: [10.0; 3], segments: [1; 3], ..Default::default() };
        let original = solidcraft_feature_forms::hierarchy::Hierarchy::new(parameters.build().unwrap()).unwrap();
        let refined = original.subdivide(&[0], [2, 1]).unwrap();
        let hierarchy = refined.delete_faces(&[6]).unwrap();
        let definition = Definition {
            placement: Default::default(),
            cage: hierarchy.evaluate().unwrap(),
            parameters,
            symmetry: None,
            hierarchy: Some(hierarchy),
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let (body, report) = convert(&definition, 0.05).unwrap();
        assert!(!report.solid && body.is_surface() && !body.is_mesh());
        assert_eq!(report.patch_roots.len(), body.face_count());
        assert_eq!(report.patch_roots.iter().copied().collect::<std::collections::BTreeSet<_>>(), [1, 2, 3, 4, 5, 7].into_iter().collect());
        assert!(!body.mesh(&crate::kernel::MeshTolerance::chord(0.05)).unwrap().triangles.is_empty());
        assert_eq!(serde_json::from_str::<Definition>(&serde_json::to_string(&definition).unwrap()).unwrap(), definition);
    }
    fn collapse_plane_fixture(detail: bool) -> Definition {
        use solidcraft_feature_forms::hierarchy::Hierarchy;
        use solidcraft_kernel::api::Vec3;
        let parameters = Parameters { kind: "plane".into(), dimensions: [8., 8., 1.], segments: [1, 1, 1], ..Default::default() };
        let mut h = Hierarchy::new(parameters.build().unwrap()).unwrap().subdivide(&[0], [2, 1]).unwrap();
        if detail {
            let cage = h.evaluate().unwrap();
            let mid = h.controls.iter().find(|&(&id, &birth)| birth == 1 && cage.points[id].x.abs() < 1e-9).map(|(&id, _)| id).unwrap();
            h.add_deltas(&[mid], &[Vec3::X * 0.125]).unwrap();
            assert_ne!(h.evaluate().unwrap(), cage);
        }
        Definition {
            cage: h.evaluate().unwrap(),
            hierarchy: Some(h),
            placement: Placement { origin: Vec3::new(2., -3., 4.), ..Default::default() },
            parameters,
            symmetry: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        }
    }
    #[test]
    fn boundary_collapse_keeps_native_neighbor_and_creates_a_true_triangle() {
        use crate::kernel;
        use solidcraft_kernel::api::Vec3;
        for detail in [false, true] {
            let source = collapse_plane_fixture(detail);
            let before = source.clone();
            let layout = source.hierarchy.as_ref().unwrap().layout().unwrap();
            let left = &layout.faces[1];
            let picks = [left[3], left[0]];
            let prepared = prepare_boundary_collapse(&source, picks, 0.05).unwrap();
            let opposite = prepare_boundary_collapse(&source, [picks[1], picks[0]], 0.05).unwrap();
            assert_eq!(prepared.site, opposite.site);
            assert_eq!(prepared.site.face, 1);
            assert_eq!(prepared.site.retained_neighbor, 2);
            assert!(!left.contains(&prepared.site.point));
            assert_eq!(prepared.site.boundary[0], prepared.site.point);
            assert_eq!(prepared.site.parameters, [[0., 0.5], [0.5, 0.], [0.5, 1.]]);
            assert_eq!(prepared.body.face_count(), 2);
            assert_eq!(prepared.body.edge_count(), 6);
            assert_eq!(prepared.body.shell_count(), 1);
            assert!(prepared.body.is_surface() && kernel::validity(&prepared.body).ok());
            let old = convert(&source, 0.05).unwrap().0;
            let old_area = kernel::measure(&old).unwrap().area;
            let new_area = kernel::measure(&prepared.body).unwrap().area;
            assert!(new_area < old_area - 1.);
            println!("detail {detail}, apex {:?}, original area {old_area}, collapsed area {new_area}", prepared.point);
            if !detail {
                assert!(prepared.point.dist(Vec3::new(2. - 11. / 3., -3., 4.)) < 1e-8);
            }
            assert_eq!(prepared.face_owners.iter().copied().collect::<std::collections::BTreeSet<_>>(), [1, 2].into_iter().collect());
            assert_eq!(source, before);
        }
    }
    #[test]
    fn mixed_depth_collapse_retains_both_fine_sculpted_neighbors() {
        use crate::kernel;
        use solidcraft_kernel::api::Vec3;
        let mut source = collapse_plane_fixture(false);
        let mut h = source.hierarchy.as_ref().unwrap().subdivide(&[2], [2, 1]).unwrap();
        assert_eq!(h.depth, 2);
        let cage = h.evaluate().unwrap();
        let fine = h.controls.iter().find(|&(&_, &birth)| birth == 2).map(|(&id, _)| id).unwrap();
        h.add_deltas(&[fine], &[Vec3::X * 0.125]).unwrap();
        assert_ne!(h.evaluate().unwrap(), cage);
        source.cage = h.evaluate().unwrap();
        source.hierarchy = Some(h);
        let source_before = source.clone();
        let layout = source.hierarchy.as_ref().unwrap().layout().unwrap();
        let left = &layout.faces[1];
        let prepared = prepare_boundary_collapse(&source, [left[3], left[0]], 0.05).unwrap();
        assert_eq!((prepared.site.face, prepared.site.retained_neighbor), (1, 3));
        assert_eq!(prepared.face_owners.iter().copied().collect::<std::collections::BTreeSet<_>>(), [1, 3, 4].into_iter().collect());
        assert_eq!((prepared.body.face_count(), prepared.body.edge_count()), (3, 9));
        assert!(kernel::validity(&prepared.body).ok());
        assert_eq!(source, source_before);
        println!("preserved mixed-depth owners 1,3,4 and fine source sculpt");
    }

    #[test]
    fn authored_boundary_collapse_replays_exact_diagonals_and_retires_original_endpoints() {
        use crate::{Document, FeatureKind, Operation};
        let source = collapse_plane_fixture(true);
        let before = source.hierarchy.as_ref().unwrap().layout().unwrap();
        let face = &before.faces[1];
        let endpoints = [face[3], face[0]];
        let saved = author_boundary_collapse(&source, endpoints, 0.05).unwrap();
        let hierarchy = saved.hierarchy.as_ref().unwrap();
        let layout = hierarchy.layout().unwrap();
        let site = hierarchy.validated_boundary_collapse().unwrap().unwrap();
        assert_eq!(hierarchy.collapsed_face(), Some(1));
        assert_eq!(layout.faces[1], site.boundary);
        assert_eq!(layout.faces[2], before.faces[2]);
        assert_eq!(saved.cage, source.cage);
        assert_eq!(hierarchy.details, source.hierarchy.as_ref().unwrap().details);
        assert!(endpoints.iter().all(|&id| hierarchy.is_retired_collapse_control(id)));
        assert!(layout.visible_edges().all(|edge| !edge.iter().any(|id| endpoints.contains(id))));
        let (native, report, guides, _) = convert_with_selection(&saved, 0.05).unwrap();
        assert_eq!(report.patch_roots.len(), 2);
        let points = guides.points().unwrap();
        assert!(endpoints.iter().all(|id| !points.contains_key(id)));
        let expected = prepare_boundary_collapse(&source, endpoints, 0.05).unwrap();
        assert!(points[&site.point].dist(expected.point) < 1e-8);
        let SelectionGuides::Subdivision(curves) = guides else { panic!("expected exact source routes") };
        for edge in site.diagonal_edges() {
            let curve = curves.iter().find(|curve| curve.edge == edge).unwrap();
            let pieces = curve.rational_pieces().unwrap();
            assert!(!pieces.is_empty());
            assert!(curve.at(0.0).unwrap().dist(points[&edge[0]]) < 1e-8);
            assert!(curve.at(1.0).unwrap().dist(points[&edge[1]]) < 1e-8);
        }
        let mut document = Document::new("Refined Collapse");
        let id = document
            .add_feature(
                FeatureKind::Form {
                    definition: Box::new(saved.clone()),
                    tolerance: "0.05 mm".into(),
                    operation: Operation::NewBody,
                    targets: Vec::new(),
                },
                None,
            )
            .unwrap();
        let reopened = Document::from_json(&document.to_json()).unwrap();
        let FeatureKind::Form { definition, .. } = &reopened.feature(id).unwrap().kind else { panic!("expected saved Form") };
        assert_eq!(definition.as_ref(), &saved);
        let (body, reopened_report) = convert(definition, 0.05).unwrap();
        assert_eq!(native.try_record().unwrap(), body.try_record().unwrap());
        assert_eq!(report.patch_roots, reopened_report.patch_roots);
        let mut forged = serde_json::to_value(&saved).unwrap();
        forged["hierarchy"]["boundary_collapse"]["site"]["retained_neighbor"] = serde_json::json!(1);
        let forged: Definition = serde_json::from_value(forged).unwrap();
        assert!(convert(&forged, 0.05).is_err());
    }

    fn refined_weld_source(lower: bool) -> crate::FeatureKind {
        use crate::{FeatureKind, Operation};
        use solidcraft_feature_forms::hierarchy::Hierarchy;
        use solidcraft_kernel::api::Vec3;

        let parameters = Parameters { kind: "box".into(), dimensions: [8.0, 8.0, 5.0], ..Default::default() };
        let mut points = Vec::new();
        for z in [-5.0, 0.0] {
            for (x, y) in [(-4.0, -4.0), (4.0, -4.0), (4.0, 4.0), (-4.0, 4.0)] {
                points.push(Vec3::new(x, y, z));
            }
        }
        let mut faces = (0..4)
            .map(|a| {
                let b = (a + 1) % 4;
                vec![a, b, b + 4, a + 4]
            })
            .collect::<Vec<_>>();
        faces.push(if lower { vec![3, 2, 1, 0] } else { vec![4, 5, 6, 7] });
        let count = if lower { 2 } else { 4 };
        let mut hierarchy = Hierarchy::new(Cage { points, faces, ..Default::default() }).unwrap().subdivide(&[4], [count, count]).unwrap();
        let cage = hierarchy.evaluate().unwrap();
        let center = hierarchy
            .controls
            .iter()
            .find(|&(&id, &level)| {
                let p = cage.points[id];
                level == 1 && p.x == 0.0 && p.y == 0.0
            })
            .map(|(&id, _)| id)
            .unwrap();
        hierarchy.add_deltas(&[center], &[Vec3::Z * 0.25]).unwrap();
        assert_ne!(hierarchy.evaluate().unwrap(), cage);
        let placement = Placement { origin: if lower { Vec3::ZERO } else { Vec3::Z * 5.0 }, ..Default::default() };
        FeatureKind::Form {
            definition: Box::new(Definition {
                cage: hierarchy.evaluate().unwrap(),
                hierarchy: Some(hierarchy),
                placement,
                parameters,
                symmetry: None,
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                frozen: Default::default(),
                result: None,
            }),
            tolerance: "0.05 mm".into(),
            operation: Operation::NewBody,
            targets: Vec::new(),
        }
    }

    #[test]
    fn refined_weld_seam_replays_source_namespaces_and_refuses_retired_rim_owners() {
        use crate::walk::{Ref, Walk};
        use crate::{Document, FeatureId, FeatureKind};

        let mut doc = Document::new("Refined weld sources");
        let first = FeatureId(doc.add_feature(refined_weld_source(true), Some("Lower")).unwrap());
        let second = FeatureId(doc.add_feature(refined_weld_source(false), Some("Upper")).unwrap());
        let sources = [first, second];
        let seam = RefinedWeldSeam::capture(&doc, sources, [[4, 5], [0, 1]]).unwrap();
        assert_eq!(seam.sources(), sources);
        assert!(RefinedWeldSeam::capture(&doc, [first, first], [[4, 5], [4, 5]]).is_err());
        let expected = seam.replay(&doc).unwrap();
        assert_eq!(expected.len(), 4);
        assert_eq!(expected[0].each_ref().map(|side| side.owner), [0, 0], "the same local ID has two source namespaces");
        assert_eq!(expected[0].each_ref().map(|side| side.edge), [[5, 4], [0, 1]]);
        let mut refs = Vec::new();
        seam.walk_refs(&mut |reference| {
            if let Ref::Feature(id) = reference {
                refs.push(*id);
            }
        });
        assert_eq!(refs, sources);
        let json = serde_json::to_value(&seam).unwrap();
        let saved: RefinedWeldSeam = serde_json::from_value(json.clone()).unwrap();
        let mut reopened = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(saved.replay(&reopened).unwrap(), expected);
        assert_eq!(reopened.feature(first.0), doc.feature(first.0));
        assert_eq!(reopened.feature(second.0), doc.feature(second.0));

        let edit = |doc: &mut Document, leaf, split| {
            let FeatureKind::Form { definition, .. } = &mut doc.feature_mut(first.0).unwrap().kind else { panic!("source Form") };
            let old = definition.hierarchy.as_ref().unwrap();
            let next = old.subdivide(&[leaf], split).unwrap();
            assert_eq!(old.details, next.details[..old.details.len()]);
            definition.cage = next.evaluate().unwrap();
            definition.hierarchy = Some(next);
        };
        edit(&mut reopened, 5, [2, 2]);
        let refined = saved.replay(&reopened).unwrap();
        assert_eq!(refined[0][0].owner, expected[0][0].owner);
        assert_eq!(refined[0][0].edge, expected[0][0].edge);
        assert_eq!(refined[0][0].path.len(), 5);
        assert_eq!(refined[0][1], expected[0][1]);
        edit(&mut reopened, 0, [2, 1]);
        let failed = reopened.to_json();
        assert!(saved.replay(&reopened).is_err());
        assert_eq!(reopened.to_json(), failed, "a refused replay never changes either source");

        let mut wrong_owner = json.clone();
        wrong_owner["sides"][0][0]["owner"] = serde_json::json!(2);
        assert!(serde_json::from_value::<RefinedWeldSeam>(wrong_owner).unwrap().replay(&doc).is_err());
        let mut over_budget = json.clone();
        let side = json["sides"][0].clone();
        over_budget["sides"] = serde_json::json!(vec![side; 257]);
        assert!(serde_json::from_value::<RefinedWeldSeam>(over_budget).is_err());
    }

    #[test]
    fn refined_weld_qualifies_real_native_coedges_and_preserves_both_source_face_namespaces() {
        use crate::{Document, FeatureId, FeatureKind};
        use std::collections::BTreeSet;
        let mut doc = Document::new("Refined weld CAD");
        let a = FeatureId(doc.add_feature(refined_weld_source(true), Some("Lower")).unwrap());
        let b = FeatureId(doc.add_feature(refined_weld_source(false), Some("Upper")).unwrap());
        let seam = RefinedWeldSeam::capture(&doc, [a, b], [[4, 5], [0, 1]]).unwrap();
        let before = doc.to_json();
        let made = prepare_refined_weld(&doc, &seam, [0.05; 2]).unwrap();
        assert_eq!((made.body.face_count(), made.body.edge_count(), made.body.shell_count()), (28, 64, 1));
        assert!(!made.body.is_surface());
        assert!(crate::kernel::validity(&made.body).ok());
        for (source, count) in [(a, 8), (b, 20)] {
            let FeatureKind::Form { definition, .. } = &doc.feature(source.0).unwrap().kind else { panic!("expected Form") };
            let expected = definition
                .hierarchy
                .as_ref()
                .unwrap()
                .layout()
                .unwrap()
                .faces
                .iter()
                .enumerate()
                .filter_map(|(id, face)| (!face.is_empty()).then_some(id))
                .collect::<BTreeSet<_>>();
            let actual = made.face_owners.iter().filter(|face| face.source == source).map(|face| face.face).collect::<BTreeSet<_>>();
            assert_eq!(actual.len(), count);
            assert_eq!(actual, expected);
        }
        let restored = Document::from_json(&before).unwrap();
        let replayed = prepare_refined_weld(&restored, &seam, [0.05; 2]).unwrap();
        assert!(made.matches_operands(replayed.operands()));
        let [first, second] = replayed.operands();
        assert!(!made.matches_operands([second, first]));
        assert_eq!(made.face_owners, replayed.face_owners);
        assert_eq!(before, doc.to_json());

        let wrong = RefinedWeldSeam::capture(&doc, [a, b], [[4, 5], [1, 2]]).unwrap();
        let error = prepare_refined_weld(&doc, &wrong, [0.05; 2]).err().unwrap().to_string();
        assert!(error.contains("do not coincide"), "{error}");
        let mut offset = restored.clone();
        let FeatureKind::Form { definition, .. } = &mut offset.feature_mut(b.0).unwrap().kind else { panic!("expected Form") };
        definition.placement.origin.z += 0.01;
        let frozen = offset.to_json();
        let error = prepare_refined_weld(&offset, &seam, [0.05; 2]).err().unwrap().to_string();
        assert!(error.contains("do not coincide"), "{error}");
        assert_eq!(frozen, offset.to_json());

        let mut opened = restored;
        let FeatureKind::Form { definition, .. } = &mut opened.feature_mut(b.0).unwrap().kind else { panic!("expected Form") };
        let hierarchy = definition.hierarchy.as_ref().unwrap();
        let cap = hierarchy.leaves.iter().enumerate().filter_map(|(id, leaf)| (leaf.active && leaf.root == 4).then_some(id)).collect::<Vec<_>>();
        let hierarchy = hierarchy.delete_faces(&cap).unwrap();
        definition.cage = hierarchy.evaluate().unwrap();
        definition.hierarchy = Some(hierarchy);
        assert_eq!(seam.replay(&opened).unwrap().len(), 4, "the selected rim still exists");
        let frozen = opened.to_json();
        let error = prepare_refined_weld(&opened, &seam, [0.05; 2]).err().unwrap().to_string();
        assert!(error.contains("no other free edges"), "{error}");
        assert_eq!(frozen, opened.to_json());
    }

    fn quad_cap_opening_fixture() -> (Definition, [usize; 2], [usize; 2]) {
        use solidcraft_feature_forms::hierarchy::Hierarchy;
        use solidcraft_kernel::api::Vec3;

        let parameters = Parameters { kind: "face".into(), dimensions: [8.0, 8.0, 1.0], segments: [4, 4, 1], ..Default::default() };
        let original = Hierarchy::new(parameters.build().unwrap()).unwrap();
        let mut refined = original.subdivide(&[0], [2, 2]).unwrap();
        let layout = refined.layout().unwrap();
        let children = &layout.faces[original.leaves.len()..];
        let center = *children[0].iter().find(|vertex| children.iter().all(|face| face.contains(vertex))).unwrap();
        refined.add_deltas(&[center], &[Vec3::Z * 0.01]).unwrap();
        let mut ring = layout.faces[10].clone();
        assert_eq!(ring.len(), 4);
        ring.rotate_left(1);
        let seed = [ring[0], ring[1]];
        let hierarchy = refined.delete_faces(&[10]).unwrap();
        let definition = Definition {
            placement: Placement { origin: Vec3::new(2.0, -3.0, 4.0), ..Default::default() },
            cage: hierarchy.evaluate().unwrap(),
            parameters,
            symmetry: None,
            hierarchy: Some(hierarchy),
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let interior = layout.faces[5][..2].try_into().unwrap();
        (definition, seed, interior)
    }

    #[test]
    fn quad_cap_preparation_sews_new_owned_face_without_reactivating_sculpted_source() {
        use solidcraft_kernel::api::Vec3;
        let (definition, seed, interior) = quad_cap_opening_fixture();
        let before = definition.clone();
        let (_, original_report) = convert(&definition, 0.05).unwrap();
        let cap = prepare_quad_cap(&definition, 0.05, &[seed], &[]).unwrap();
        assert_eq!(cap.face, definition.hierarchy.as_ref().unwrap().leaves.len());
        assert!(!cap.rim.closes_skin && cap.body.is_surface() && !cap.body.is_mesh());
        assert_eq!(cap.face_owners.iter().filter(|&&owner| owner == cap.face).count(), 1);
        assert!(!cap.face_owners.contains(&10), "the original material remains deleted");
        let mut expected: std::collections::BTreeSet<_> = original_report.patch_roots.into_iter().collect();
        expected.insert(cap.face);
        assert_eq!(cap.face_owners.iter().copied().collect::<std::collections::BTreeSet<_>>(), expected);
        assert!(crate::kernel::validity(&cap.body).ok());
        let face = cap.face_owners.iter().position(|&owner| owner == cap.face).unwrap();
        let edges = crate::kernel::face_boundaries(&cap.body, face).unwrap();
        let record = cap.body.try_record().unwrap();
        for uv in [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]] {
            let expected = definition.placement.point(cap.surface.eval(uv[0], uv[1]).unwrap());
            assert!(edges.iter().flatten().flat_map(|edge| record.edges[edge.edge].vertices).any(|vertex| {
                let [x, y, z] = record.vertices[vertex as usize].point;
                expected.dist(Vec3::new(x, y, z)) < 1e-7
            }));
        }
        assert!(prepare_quad_cap(&definition, 0.05, &[seed, interior], &[]).is_err());
        assert_eq!(definition, before);
    }
    #[test]
    fn quad_cap_selection_frames_keep_logical_identity_local_axes_and_refuse_singular_charts() {
        use solidcraft_kernel::api::Vec3;
        let (source, seed, _) = quad_cap_opening_fixture();
        let authored = author_quad_cap(&source, 0.05, &[seed], &[]).unwrap();
        let before = authored.clone();
        let face = authored.hierarchy.as_ref().unwrap().quad_cap_face().unwrap();
        let (_, report, _, frames) = convert_with_selection(&authored, 0.05).unwrap();
        assert!(report.patch_roots.contains(&face));
        let frame = frames.faces[&face];
        assert!(crate::kernel::form_maths::proper_axes(frame, 1e-12));
        assert!(frame[2].dist(Vec3::Z) < 1e-10, "{frame:?}");

        let placed =
            Definition { placement: Placement { origin: Vec3::new(20.0, -30.0, 40.0), axes: [-Vec3::Y, -Vec3::Z, Vec3::X] }, ..authored.clone() };
        let (_, _, _, moved) = convert_with_selection(&placed, 0.05).unwrap();
        for (a, b) in moved.faces[&face].into_iter().zip(frame) {
            assert!(a.dist(b) < 1e-12);
        }
        let world = moved.faces[&face].map(|axis| placed.placement.vector(axis));
        assert!(crate::kernel::form_maths::proper_axes(world, 1e-12));
        assert!(world[2].dist(Vec3::X) < 1e-10);
        assert_eq!(authored, before);

        let (_, _, mut fitted) = convert_source(&authored, 0.05).unwrap();
        let cap = fitted.quad_caps.iter_mut().find(|cap| cap.face == face).unwrap();
        let points = [Vec3::ZERO, Vec3::X, Vec3::X * 2.0, Vec3::X * 3.0];
        cap.surface =
            solidcraft_geom::bspline::NurbsSurface::new([1, 1], [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]], &points, &[1.0; 4]).unwrap();
        assert!(!SelectionFrames::from_faces(&authored, &fitted).faces.contains_key(&face));
    }
    #[test]
    fn nonplanar_cap_on_original_rounded_rim_keeps_one_logical_owner() {
        use solidcraft_feature_forms::hierarchy::Hierarchy;
        use solidcraft_kernel::api::Vec3;

        let parameters = Parameters { kind: "face".into(), dimensions: [64.0, 64.0, 1.0], segments: [8, 8, 1], ..Default::default() };
        let cage = parameters.build().unwrap();
        let seed = <[usize; 2]>::try_from(&cage.faces[18][..2]).unwrap();
        let mut hierarchy = Hierarchy::new(cage.delete_faces(&[18]).unwrap()).unwrap().subdivide(&[0], [2, 2]).unwrap();
        let rim = hierarchy.quad_cap_rim(&[seed], &[]).unwrap();
        let vertex = rim.sides[0].edge[0];
        hierarchy.add_deltas(&[vertex], &[Vec3::Z * 0.05]).unwrap();
        let face = hierarchy.leaves.len();
        let definition = Definition {
            cage: hierarchy.evaluate().unwrap(),
            parameters,
            hierarchy: Some(hierarchy),
            placement: Placement::default(),
            symmetry: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let prepared = prepare_quad_cap(&definition, 0.05, &[seed], &[]).unwrap();
        assert_eq!(prepared.face, face);
        assert_eq!(prepared.rim, rim);
        assert!(prepared.body.is_surface() && crate::kernel::validity(&prepared.body).ok());
        assert!(prepared.face_owners.iter().filter(|&&id| id == face).count() > 1);

        let authored = author_quad_cap(&definition, 0.05, &[seed], &[]).unwrap();
        let hierarchy = authored.hierarchy.as_ref().unwrap();
        assert_eq!(hierarchy.validated_quad_cap().unwrap(), Some((face, rim)));
        assert_eq!(authored.cage, definition.cage);
        let saved: Definition = serde_json::from_value(serde_json::to_value(&authored).unwrap()).unwrap();
        let (_, report, fitted) = convert_source(&saved, 0.05).unwrap();
        assert_eq!(report.patch_roots, prepared.face_owners);
        let frame = SelectionFrames::from_faces(&saved, &fitted).faces[&face];
        let (point, du, dv) = prepared.surface.derivs([0.5, 0.5]).unwrap();
        assert!(point.is_finite() && crate::kernel::form_maths::proper_axes(frame, 1e-12));
        let normal = du.cross(dv).normalized().unwrap();
        assert!(frame[0].dist(du.normalized().unwrap()) < 1e-12);
        assert!(frame[2].dist(normal) < 1e-12);
        assert!(normal.x.abs() + normal.y.abs() > 1e-7, "the cap fixture must have a tilted analytic tangent");
        // Independent centered differences verify the derivatives behind the
        // frame on the full cap chart, across its native atlas partition.
        let step = 1e-5;
        let finite_u = (prepared.surface.eval(0.5 + step, 0.5).unwrap() - prepared.surface.eval(0.5 - step, 0.5).unwrap()) / (2.0 * step);
        let finite_v = (prepared.surface.eval(0.5, 0.5 + step).unwrap() - prepared.surface.eval(0.5, 0.5 - step).unwrap()) / (2.0 * step);
        assert!(du.dist(finite_u) < 1e-7 && dv.dist(finite_v) < 1e-7);

        // The preview for a second cap still groups every atlas chart of
        // the existing cap under the earlier reserved face ID.
        let next_seed = <[usize; 2]>::try_from(&hierarchy.layout().unwrap().faces[44][..2]).unwrap();
        let mut opened = authored.clone();
        let next = hierarchy.delete_faces(&[44]).unwrap();
        let next_face = next.leaves.len();
        opened.hierarchy = Some(next);
        let preview = prepare_quad_cap(&opened, 0.05, &[next_seed], &[]).unwrap();
        assert_eq!(preview.face, next_face);
        let atlas_faces = preview.face_owners.iter().filter(|&&id| id == face).count();
        assert!(atlas_faces > 1);
        assert_eq!(preview.face_owners.iter().filter(|&&id| id == next_face).count(), 1);
        let both = author_quad_cap(&opened, 0.05, &[next_seed], &[]).unwrap();

        let mut document = crate::Document::new("Nonplanar cap and planar cap");
        let feature = document
            .add_feature(
                crate::FeatureKind::Form {
                    definition: Box::new(both.clone()),
                    tolerance: "0.05 mm".into(),
                    operation: crate::Operation::NewBody,
                    targets: Vec::new(),
                },
                None,
            )
            .unwrap();
        let reopened = crate::Document::from_json(&document.to_json()).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&reopened);
        assert!(model.results.iter().all(|result| result.error.is_none()), "{:?}", model.results);
        let state = model.state();
        let names = crate::naming::face_names(&state.bodies[0]);
        let atlas_name = format!("F{feature}:FormPatch{}", face + 1);
        let planar_name = format!("F{feature}:FormPatch{}", next_face + 1);
        assert_eq!(names.iter().filter(|name| crate::naming::strip_piece(name) == atlas_name).count(), atlas_faces);
        assert_eq!(names.iter().filter(|name| *name == &planar_name).count(), 1);

        let mut removed = both.clone();
        removed.hierarchy = Some(both.hierarchy.as_ref().unwrap().delete_faces(&[face]).unwrap());
        let (_, report) = convert(&removed, 0.05).unwrap();
        assert!(!report.patch_roots.contains(&face));
        assert!(report.patch_roots.contains(&next_face));
        let recapped = author_quad_cap(&removed, 0.05, &[seed], &[]).unwrap();
        let recapped = recapped.hierarchy.as_ref().unwrap();
        assert_eq!(recapped.quad_cap_faces().collect::<Vec<_>>(), [next_face, next_face + 1]);
        assert!(recapped.layout().unwrap().faces[face].is_empty());
    }

    #[test]
    fn authored_quad_cap_keeps_its_face_after_leaf_allocation_and_design_reopen() {
        let (source, seed, _) = quad_cap_opening_fixture();
        let before = source.clone();
        let mut definition = author_quad_cap(&source, 0.05, &[seed], &[]).unwrap();
        let hierarchy = definition.hierarchy.as_ref().unwrap();
        let original = source.hierarchy.as_ref().unwrap();
        let (face, rim) = hierarchy.validated_quad_cap().unwrap().unwrap();
        let vertices = rim.sides.each_ref().map(|side| side.edge[0]);
        assert_eq!(face, original.leaves.len());
        assert_eq!(hierarchy.layout().unwrap().faces[face], vertices);
        assert_eq!(hierarchy.base, original.base);
        assert_eq!(hierarchy.details, original.details);
        assert_eq!(hierarchy.controls, original.controls);
        assert_eq!(hierarchy.sharpness, original.sharpness);
        assert_eq!(definition.cage, source.cage);
        assert_eq!(definition.placement, source.placement);
        assert!(author_quad_cap(&definition, 0.05, &[seed], &[]).is_err());
        let support = rim.sides[0].owner;
        assert!(hierarchy.subdivide(&[support], [2, 2]).is_err(), "a cap side cannot silently gain a different owner");
        assert!(hierarchy.delete_faces(&[support]).is_err(), "the bound rim must survive source edits");
        assert!(hierarchy.delete_faces(&[face, support]).is_err(), "delete the derived face on its own");
        assert!(hierarchy.restore_deleted_holes(&[seed], &[], false).is_err(), "the new cap and original material cannot overlap");
        assert_eq!(hierarchy.validated_quad_cap().unwrap(), Some((face, rim.clone())));
        assert_eq!(source, before);

        let refined = hierarchy.subdivide(&[3], [4, 4]).unwrap();
        assert!(refined.depth > hierarchy.depth && refined.leaves.len() > face + 1);
        assert_eq!(refined.validated_quad_cap().unwrap(), Some((face, rim.clone())));
        assert_eq!(refined.layout().unwrap().faces[face], vertices);
        assert_eq!(&refined.details[..hierarchy.details.len()], &hierarchy.details);
        definition.cage = refined.evaluate().unwrap();
        definition.hierarchy = Some(refined);

        let mut document = crate::Document::new("Quad cap");
        let id = document
            .add_feature(
                crate::FeatureKind::Form {
                    definition: Box::new(definition.clone()),
                    tolerance: "0.05 mm".into(),
                    operation: crate::Operation::NewBody,
                    targets: Vec::new(),
                },
                None,
            )
            .unwrap();
        let reopened = crate::Document::from_json(&document.to_json()).unwrap();
        assert_eq!(reopened.feature(id), document.feature(id));
        let crate::FeatureKind::Form { definition: saved, .. } = &reopened.feature(id).unwrap().kind else { panic!("saved Form") };
        assert_eq!(saved.hierarchy.as_ref().unwrap().validated_quad_cap().unwrap(), Some((face, rim.clone())));
        let mut model = crate::Model::new();
        model.evaluate(&reopened);
        assert!(model.results.iter().all(|result| result.error.is_none()), "{:?}", model.results);
        let state = model.state();
        assert_eq!(state.bodies.len(), 1);
        assert!(state.bodies[0].body.is_surface());
        let (body, report) = convert(saved, 0.05).unwrap();
        assert_eq!(report.patch_roots.iter().filter(|&&owner| owner == face).count(), 1);
        assert!(crate::kernel::validity(&body).ok());

        let mut hostile = serde_json::to_value(saved).unwrap();
        hostile["hierarchy"]["quad_cap"]["sides"][0]["owner"] = serde_json::json!(face);
        let moved: Definition = serde_json::from_value(hostile).unwrap();
        assert!(convert(&moved, 0.05).is_err(), "a changed saved owner cannot retarget the cap");
        let old = serde_json::to_value(source).unwrap();
        assert!(old["hierarchy"].get("quad_cap").is_none());
        assert_eq!(serde_json::from_value::<Definition>(old).unwrap(), before);
    }
    #[test]
    fn disjoint_quad_caps_replay_and_reshape_independently_with_stable_ids() {
        use solidcraft_feature_forms::hierarchy::Hierarchy;
        use solidcraft_kernel::api::Vec3;

        let parameters = Parameters { kind: "face".into(), dimensions: [64.0, 64.0, 1.0], segments: [8, 8, 1], ..Default::default() };
        let refined = Hierarchy::new(parameters.build().unwrap()).unwrap().subdivide(&[0], [2, 2]).unwrap();
        let layout = refined.layout().unwrap();
        let [first_edge, second_edge] = [18, 45].map(|id| <[usize; 2]>::try_from(&layout.faces[id][..2]).unwrap());
        let hierarchy = refined.delete_faces(&[18, 45]).unwrap();
        let first = hierarchy.leaves.len();
        let second = first + 1;
        let source = Definition {
            cage: hierarchy.evaluate().unwrap(),
            hierarchy: Some(hierarchy),
            parameters,
            placement: Placement::default(),
            imported: None,
            pipe: None,
            profile: None,
            symmetry: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let single = author_quad_cap(&source, 0.05, &[first_edge], &[]).unwrap();
        let legacy = serde_json::to_value(&single).unwrap();
        assert!(legacy["hierarchy"].get("additional_quad_caps").is_none());
        assert_eq!(serde_json::from_value::<Definition>(legacy).unwrap(), single);
        let prepared = prepare_quad_cap(&single, 0.05, &[second_edge], &[]).unwrap();
        assert_eq!(prepared.face, second);
        assert!(prepared.body.is_surface());
        for owner in [first, second] {
            assert_eq!(prepared.face_owners.iter().filter(|&&id| id == owner).count(), 1);
        }
        let both = author_quad_cap(&single, 0.05, &[second_edge], &[]).unwrap();
        let hierarchy = both.hierarchy.as_ref().unwrap();
        assert_eq!(hierarchy.quad_cap_faces().collect::<Vec<_>>(), [first, second]);
        let rims = hierarchy.validated_quad_caps().unwrap();
        assert_eq!(rims[0].1.sides.each_ref().map(|side| side.owner), [10, 19, 26, 17]);
        assert_eq!(rims[1].1.sides.each_ref().map(|side| side.owner), [37, 46, 53, 44]);
        assert!(author_quad_cap(&both, 0.05, &[first_edge], &[]).is_err());
        assert!(author_quad_cap(&both, 0.05, &[second_edge], &[]).is_err());
        assert!(hierarchy.delete_faces(&[first, second]).is_err());

        let mut document = crate::Document::new("Disjoint caps");
        let feature = document
            .add_feature(
                crate::FeatureKind::Form {
                    definition: Box::new(both.clone()),
                    tolerance: "0.05 mm".into(),
                    operation: crate::Operation::NewBody,
                    targets: Vec::new(),
                },
                None,
            )
            .unwrap();
        let reopened = crate::Document::from_json(&document.to_json()).unwrap();
        assert_eq!(reopened.feature(feature), document.feature(feature));

        let (body, report, fitted) = convert_source(&both, 0.05).unwrap();
        assert!(crate::kernel::validity(&body).ok());
        let frames = SelectionFrames::from_faces(&both, &fitted);
        for cap in &fitted.quad_caps {
            let frame = frames.faces[&cap.face];
            let (_, du, dv) = cap.surface.derivs([0.5, 0.5]).unwrap();
            assert!(crate::kernel::form_maths::proper_axes(frame, 1e-12));
            assert!(frame[0].dist(du.normalized().unwrap()) < 1e-12);
            assert!(frame[2].dist(du.cross(dv).normalized().unwrap()) < 1e-12);
        }
        assert!(!report.patch_roots.iter().any(|id| [18, 45].contains(id)));
        let center = |cap: &quad_cap::FittedQuadCap| cap.surface.eval(0.5, 0.5).unwrap();
        let mut sculpted = both.clone();
        let sculpted_h = sculpted.hierarchy.as_mut().unwrap();
        sculpted_h.add_deltas(&[rims[0].1.sides[0].edge[0]], &[Vec3::X * 0.05]).unwrap();
        sculpted.cage = sculpted_h.evaluate().unwrap();
        let (body, report, sculpted_fit) = convert_source(&sculpted, 0.05).unwrap();
        assert!(crate::kernel::validity(&body).ok());
        assert_eq!(sculpted_fit.quad_caps.iter().map(|cap| cap.face).collect::<Vec<_>>(), [first, second]);
        let movement = center(&sculpted_fit.quad_caps[0]) - center(&fitted.quad_caps[0]);
        assert!((0.01..0.05).contains(&movement.x), "{movement:?}");
        assert!(center(&sculpted_fit.quad_caps[1]).dist(center(&fitted.quad_caps[1])) < 1e-12);
        assert_eq!(report.patch_roots.iter().filter(|&&id| id == second).count(), 1);

        for (removed, retained, seed) in [(first, second, first_edge), (second, first, second_edge)] {
            let mut open = both.clone();
            let next = hierarchy.delete_faces(&[removed]).unwrap();
            let cap = next.leaves.len();
            assert_eq!(next.quad_cap_faces().collect::<Vec<_>>(), [retained]);
            assert!(next.layout().unwrap().faces[removed].is_empty());
            open.hierarchy = Some(next);
            let (_, report) = convert(&open, 0.05).unwrap();
            assert!(report.patch_roots.contains(&retained));
            assert!(!report.patch_roots.contains(&removed));
            let recapped = author_quad_cap(&open, 0.05, &[seed], &[]).unwrap();
            let recapped_h = recapped.hierarchy.as_ref().unwrap();
            assert_eq!(recapped_h.quad_cap_faces().collect::<Vec<_>>(), [retained, cap]);
            assert!(recapped_h.layout().unwrap().faces[removed].is_empty());
            // The old survivor may precede a previously retired slot.
            let retired = recapped_h.delete_faces(&[retained]).unwrap();
            assert_eq!(retired.quad_cap_faces().collect::<Vec<_>>(), [cap]);
            let layout = retired.layout().unwrap();
            assert!(layout.faces[retained].is_empty());
            assert!(layout.faces[removed].is_empty());
        }

        let mut invalid = serde_json::to_value(&both).unwrap();
        let saved_first = invalid["hierarchy"]["quad_cap"].clone();
        invalid["hierarchy"]["additional_quad_caps"][0]["sides"] = saved_first["sides"].clone();
        let repeated_rim: Definition = serde_json::from_value(invalid).unwrap();
        assert!(convert(&repeated_rim, 0.05).is_err());
    }

    #[test]
    fn disjoint_quad_caps_close_a_box_and_either_cap_can_reopen_it() {
        use solidcraft_feature_forms::hierarchy::Hierarchy;

        let parameters = Parameters { kind: "box".into(), dimensions: [20.0; 3], segments: [1; 3], ..Default::default() };
        let base = parameters.build().unwrap();
        let opposite = base.faces.iter().position(|face| face.iter().all(|v| !base.faces[0].contains(v))).unwrap();
        let [a, b] = [0, opposite].map(|id| [base.faces[id][0], base.faces[id][1]]);
        let hierarchy = Hierarchy::new(base).unwrap().delete_faces(&[0, opposite]).unwrap();
        let first = hierarchy.leaves.len();
        let second = first + 1;
        let source = Definition {
            cage: hierarchy.evaluate().unwrap(),
            hierarchy: Some(hierarchy),
            parameters,
            placement: Placement::default(),
            symmetry: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let single = author_quad_cap(&source, 0.05, &[a], &[]).unwrap();
        let both = author_quad_cap(&single, 0.05, &[b], &[]).unwrap();
        let (body, report) = convert(&both, 0.05).unwrap();
        assert!(report.solid && !body.is_surface() && crate::kernel::validity(&body).ok());
        assert_eq!(report.patch_roots.len(), 6);
        assert!(report.patch_roots.contains(&first) && report.patch_roots.contains(&second));
        let hierarchy = both.hierarchy.as_ref().unwrap();
        for (removed, retained) in [(first, second), (second, first)] {
            let mut reopened = both.clone();
            reopened.hierarchy = Some(hierarchy.delete_faces(&[removed]).unwrap());
            let (body, report) = convert(&reopened, 0.05).unwrap();
            assert!(!report.solid && body.is_surface() && crate::kernel::validity(&body).ok());
            assert!(report.patch_roots.contains(&retained) && !report.patch_roots.contains(&removed));
        }
    }

    #[test]
    fn refined_erase_and_fill_replaces_a_real_fine_sculpt_with_a_native_cap() {
        use solidcraft_feature_forms::hierarchy::Hierarchy;
        use solidcraft_kernel::api::Vec3;
        let parameters = Parameters { kind: "face".into(), dimensions: [8.0, 8.0, 1.0], segments: [4, 4, 1], ..Default::default() };
        let mut hierarchy = Hierarchy::new(parameters.build().unwrap()).unwrap().subdivide(&[10], [4, 4]).unwrap();
        let selected: Vec<_> = hierarchy.leaves.iter().enumerate().filter_map(|(id, leaf)| (leaf.active && leaf.root == 10).then_some(id)).collect();
        let center = hierarchy.leaf_corners().unwrap()[selected[5]].unwrap()[2];
        hierarchy.add_deltas(&[center], &[Vec3::Z * 0.25]).unwrap();
        let before = Definition {
            placement: Default::default(),
            cage: hierarchy.evaluate().unwrap(),
            parameters,
            symmetry: None,
            hierarchy: Some(hierarchy.clone()),
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let previous = fitted_source(&before, 0.05).unwrap();
        assert!(previous.trimmed_roots, "the fixture must retain the old root chart");
        let original = previous.fit.patches[10].eval(0.5, 0.5).unwrap();
        assert!(original.z > 0.06, "the original fitted region must contain the fine sculpt");
        let next = hierarchy.erase_and_cap(&selected).unwrap();
        let face = next.quad_cap_face().unwrap();
        let after = Definition { hierarchy: Some(next), ..before.clone() };
        let (body, report, current) = convert_source(&after, 0.05).unwrap();
        assert!(body.is_surface() && crate::kernel::validity(&body).ok());
        assert!(current.trimmed_roots);
        for (root, (old, new)) in previous.fit.patches.iter().zip(&current.fit.patches).enumerate() {
            if root != 10 {
                for [u, v] in [[0.0, 0.0], [0.25, 0.75], [0.5, 0.5], [1.0, 1.0]] {
                    assert!(old.eval(u, v).unwrap().dist(new.eval(u, v).unwrap()) < 1e-9);
                }
            }
        }
        let native = report.patch_roots.iter().position(|&owner| owner == face).unwrap();
        let [[u0, u1], [v0, v1]] = body.try_record().unwrap().faces[native].domain;
        let geometry = crate::kernel::face_geometry(&body, native).unwrap();
        let (point, _, _) = geometry.surface.derivs((u0 + u1) / 2.0, (v0 + v1) / 2.0).unwrap();
        assert!(point.dist(Vec3::new(original.x, original.y, point.z)) < 1e-9);
        // The fine control also raises the exact rim. The cap follows that rim,
        // with a lower center than the sculpted patch at the same XY station.
        assert!(point.z > 0.0 && original.z - point.z > 0.05, "the new cap replaces the raised interior");
        assert!(selected.iter().all(|id| !report.patch_roots.contains(id)));
        let expected: std::collections::BTreeSet<_> =
            previous.fit.patch_roots.into_iter().filter(|id| !selected.contains(id)).chain([face]).collect();
        assert_eq!(report.patch_roots.iter().copied().collect::<std::collections::BTreeSet<_>>(), expected);
        assert_eq!(after.cage, before.cage);
        assert_eq!(after.hierarchy.as_ref().unwrap().details, hierarchy.details);
    }
    /// #37130, at Finish Form's default tolerance.
    #[test]
    fn a_cylinder_with_a_deleted_and_filled_end_finishes_as_a_valid_cad_solid() {
        use solidcraft_feature_forms::topology_tools::FillMode;
        let tolerance = 0.05;
        let cylinder = Parameters { kind: "cylinder".into(), dimensions: [40.0, 40.0, 60.0], ..Default::default() };
        let open = cylinder.build().unwrap().delete_faces(&(32..48).collect::<Vec<_>>()).unwrap();
        let rim = open.boundary_loops().unwrap().remove(0);
        for mode in [FillMode::Automatic, FillMode::Minimal] {
            let cage = open.fill_boundaries(&[[rim[0], rim[1]]], mode).unwrap();
            // The limit surface's own volume, from its fine mesh.
            let mesh = cage.mesh(3).unwrap();
            let (volume, _) = cad_geom::mass::closed_surface_volume(&mesh.positions, mesh.triangle_indices()).unwrap();
            let definition = Definition {
                placement: Default::default(),
                cage,
                parameters: cylinder.clone(),
                symmetry: None,
                hierarchy: None,
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                frozen: Default::default(),
                result: None,
            };
            let (body, report) = convert(&definition, tolerance).unwrap();
            assert!(report.solid && report.sampled_deviation_mm <= tolerance, "{report:?}");
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            let measured = crate::kernel::measure(&body).unwrap();
            assert!((measured.volume - volume).abs() <= tolerance * measured.area, "{} against {volume}", measured.volume);
        }
    }
    #[test]
    fn a_basic_extruded_face_finishes_as_a_valid_cad_solid() {
        let parameters = Parameters::default();
        let cage = parameters.build().unwrap().extrude_faces(&[0], solidcraft_kernel::api::Vec3::X * 8.0).unwrap();
        let definition = Definition {
            placement: Default::default(),
            cage,
            parameters,
            symmetry: None,
            hierarchy: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let started = std::time::Instant::now();
        let (body, report) = convert(&definition, 0.01).unwrap();
        solidcraft_geom::note!("basic extrusion CAD conversion: {:?}, {} patches", started.elapsed(), report.patches);
        assert!(report.solid && !body.is_mesh() && !body.is_surface());
        assert!(report.sampled_deviation_mm <= 0.01);
        assert_eq!(report.patch_roots.len(), body.face_count());
        assert_eq!(report.patch_roots.iter().copied().collect::<std::collections::BTreeSet<_>>(), (0..28).collect());
    }
    #[test]
    fn hierarchical_form_sews_and_retains_logical_leaf_ids() {
        let parameters = Parameters { dimensions: [10.0; 3], segments: [1; 3], ..Default::default() };
        let hierarchy = solidcraft_feature_forms::hierarchy::Hierarchy::new(parameters.build().unwrap()).unwrap().subdivide(&[0], [2, 1]).unwrap();
        let definition = Definition {
            placement: Default::default(),
            cage: hierarchy.evaluate().unwrap(),
            parameters,
            symmetry: None,
            hierarchy: Some(hierarchy),
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let (body, report) = convert(&definition, 0.05).unwrap();
        assert!(report.trimmed_roots);
        assert_eq!(report.root_surfaces, 6);
        assert_eq!(body.face_count(), 7);
        assert!(!body.is_mesh() && !body.is_surface());
        assert!(body.validity().is_empty());
        assert_eq!(report.patch_roots.iter().copied().collect::<std::collections::BTreeSet<_>>(), [1, 2, 3, 4, 5, 6, 7].into_iter().collect());
        assert_eq!(serde_json::from_str::<Definition>(&serde_json::to_string(&definition).unwrap()).unwrap(), definition);

        let mut document = crate::Document::new("Refined Form");
        let id = document
            .add_feature(
                crate::FeatureKind::Form {
                    definition: Box::new(definition),
                    tolerance: "0.05 mm".into(),
                    operation: crate::Operation::NewBody,
                    targets: Vec::new(),
                },
                None,
            )
            .unwrap();
        let saved = serde_json::to_vec(&document).unwrap();
        let reopened: crate::Document = serde_json::from_slice(&saved).unwrap();
        assert_eq!(reopened.feature(id), document.feature(id));
    }
    #[test]
    fn refined_plane_extrusion_compacts_only_preview_sheets_and_keeps_logical_routes() {
        use std::collections::{BTreeMap, BTreeSet};

        let parameters = Parameters { kind: "face".into(), dimensions: [64.0, 64.0, 1.0], segments: [8, 8, 1], ..Default::default() };
        let hierarchy = solidcraft_feature_forms::hierarchy::Hierarchy::new(parameters.build().unwrap())
            .unwrap()
            .subdivide(&[27], [2, 2])
            .unwrap()
            .extrude_faces(&[67], solidcraft_kernel::api::Vec3::new(0.0, 0.0, 4.0))
            .unwrap();
        let definition = Definition {
            cage: hierarchy.evaluate().unwrap(),
            hierarchy: Some(hierarchy),
            parameters,
            placement: Default::default(),
            symmetry: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let (saved, old, guides) = convert_with_guides(&definition, 0.05).unwrap();
        let (preview, new, preview_guides, _) = convert_with_selection(&definition, 0.05).unwrap();
        assert_eq!(saved.face_count(), 260);
        assert!(preview.face_count() < saved.face_count());
        assert!(preview.is_surface() && crate::kernel::validity(&preview).ok());
        assert!(old.sampled_deviation_mm <= new.sampled_deviation_mm && new.sampled_deviation_mm <= 0.05);
        assert_eq!(old.patch_roots.iter().copied().collect::<BTreeSet<_>>(), new.patch_roots.iter().copied().collect());

        let owner_edges = |body: &crate::kernel::Body, report: &ConversionReport| {
            let mut edges = BTreeMap::new();
            for edge in &body.try_record().unwrap().edges {
                let mut owners: BTreeSet<_> = edge.uses.iter().map(|use_| report.patch_roots[use_.face as usize]).collect();
                let first = owners.pop_first().unwrap();
                let second = owners.pop_first();
                if second.is_some() || edge.uses.len() == 1 {
                    *edges.entry((first, second)).or_insert(0usize) += 1;
                }
            }
            edges
        };
        assert_eq!(owner_edges(&saved, &old), owner_edges(&preview, &new));
        let (SelectionGuides::Subdivision(old), SelectionGuides::Subdivision(new)) = (guides, preview_guides) else {
            panic!("both bodies must retain exact subdivision guide routes");
        };
        assert_eq!(old.len(), new.len());
        for (a, b) in old.iter().zip(&new) {
            assert_eq!(a.edge, b.edge);
            assert_eq!(a.rational_pieces().unwrap(), b.rational_pieces().unwrap());
        }
    }

    #[test]
    fn nested_sculpted_leaves_are_exact_root_trims_and_deleted_regions_stay_open() {
        use solidcraft_feature_forms::hierarchy::Hierarchy;
        let parameters = Parameters { dimensions: [10.0; 3], segments: [1; 3], ..Default::default() };
        let mut h = Hierarchy::new(parameters.build().unwrap()).unwrap().subdivide(&[0], [2, 1]).unwrap().subdivide(&[6], [2, 1]).unwrap();
        let vertex = *h.controls.iter().find(|(_, level)| **level == 2).unwrap().0;
        h.add_deltas(&[vertex], &[solidcraft_kernel::api::Vec3::new(0.15, 0.1, 0.2)]).unwrap();
        for deleted in [false, true] {
            let hierarchy = if deleted { h.delete_faces(&[8]).unwrap() } else { h.clone() };
            let definition = Definition {
                placement: Default::default(),
                cage: hierarchy.evaluate().unwrap(),
                parameters: parameters.clone(),
                symmetry: None,
                hierarchy: Some(hierarchy),
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                frozen: Default::default(),
                result: None,
            };
            let (body, report) = convert(&definition, 0.05).unwrap();
            assert!(report.trimmed_roots);
            assert_eq!(report.root_surfaces, 6);
            assert_eq!(body.face_count(), if deleted { 7 } else { 8 });
            assert_eq!(report.solid, !deleted);
            assert_eq!(body.is_surface(), deleted);
            assert_eq!(report.patch_roots.len(), body.face_count());
            assert_eq!(report.patches, body.face_count());
            assert_eq!(report.patch_roots.iter().filter(|&&id| id == 8).count(), usize::from(!deleted));
        }
    }
    #[test]
    fn dissolved_polygon_converts_without_losing_its_logical_root() {
        let parameters = Parameters { dimensions: [10.0; 3], ..Default::default() };
        let cage = parameters.build().unwrap();
        let edges = cage.edges().unwrap();
        let edge = edges.into_iter().find(|e| e.iter().all(|v| cage.faces.iter().filter(|f| f.contains(v)).count() == 4)).unwrap();
        let cage = cage.dissolve_edge(edge).unwrap();
        assert_eq!(cage.faces.len(), 23);
        let definition = Definition {
            placement: Default::default(),
            cage,
            parameters,
            symmetry: None,
            hierarchy: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let (body, report) = convert(&definition, 0.05).unwrap();
        assert!(!body.is_mesh());
        assert!(!body.is_surface());
        assert_eq!(report.patch_roots.len(), body.face_count());
        assert_eq!(report.patch_roots.iter().copied().collect::<std::collections::BTreeSet<_>>(), (0..23).collect());
        assert!(report.patch_roots.iter().filter(|&&root| root == 22).count() > 1);
    }
    #[test]
    fn sculpted_open_form_preserves_logical_owners_and_the_total_cad_fit_budget() {
        for picked in [2, 4] {
            let parameters = Parameters { kind: "face".into(), dimensions: [10.0; 3], segments: [2; 3], ..Default::default() };
            let mut cage = parameters.build().unwrap();
            cage.points[picked].z = 2.0;
            let definition = Definition {
                cage,
                parameters,
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                placement: Default::default(),
                symmetry: None,
                hierarchy: None,
                frozen: Default::default(),
                result: None,
            };
            let curves = edge_curves(&definition, 0.05, &definition.cage.edges().unwrap()).unwrap();
            let original_error = definition.cage.fit_patches(0.05).unwrap().sampled_deviation;
            let (body, report) = convert(&definition, 0.05).unwrap();
            assert_eq!(report.sampled_deviation_mm, original_error);
            assert_eq!(body.face_count(), 20);
            assert!(!body.is_mesh() && body.is_surface());
            assert!(!report.solid && report.sampled_deviation_mm <= 0.05);
            assert_eq!(report.patch_roots.len(), body.face_count());
            assert_eq!(report.patches, body.face_count());
            assert_eq!(report.patch_roots.iter().copied().collect::<std::collections::BTreeSet<_>>(), (0..4).collect());
            assert!(body.mesh(&crate::kernel::MeshTolerance::chord(0.01)).unwrap().positions.iter().any(|p| p.z > 0.1));
            let boundary = crate::kernel::edge_geometry(&body, &(0..body.edge_count()).collect::<Vec<_>>()).unwrap();
            // Source picking and Insert Point keep their original fitted curves:
            // the alternate CAD chart keeps those curves as its exact rims.
            for source in curves {
                for f in [0.13, 0.57, 0.91] {
                    let point = source.at(f).unwrap();
                    assert!(boundary.iter().any(|curve| {
                        let distance = |t: f64| curve.at(t).unwrap().0.dist(point);
                        let best: usize = (0..=32).min_by(|a, b| distance(*a as f64 / 32.0).total_cmp(&distance(*b as f64 / 32.0))).unwrap();
                        let mut lo = best.saturating_sub(1) as f64 / 32.0;
                        let mut hi = (best + 1).min(32) as f64 / 32.0;
                        for _ in 0..72 {
                            let a = lo + (hi - lo) / 3.0;
                            let b = hi - (hi - lo) / 3.0;
                            if distance(a) < distance(b) {
                                hi = b;
                            } else {
                                lo = a;
                            }
                        }
                        distance((lo + hi) * 0.5) < 1e-8
                    }));
                }
            }
        }
    }

    #[test]
    fn sphere_converts_at_tight_tolerance_without_losing_source_faces() {
        let parameters = Parameters { kind: "sphere".into(), dimensions: [10.0; 3], segments: [4, 4, 2], ..Default::default() };
        let definition = Definition {
            cage: parameters.build().unwrap(),
            parameters,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            placement: Default::default(),
            symmetry: None,
            hierarchy: None,
            frozen: Default::default(),
            result: None,
        };
        let (body, report) = convert(&definition, 0.01).unwrap();
        assert!(report.solid && !body.is_surface() && !body.is_mesh());
        assert_eq!(body.shell_count(), 1);
        assert_eq!(report.patches, body.face_count());
        assert_eq!(report.patches, definition.cage.faces.len());
        assert_eq!(report.patch_roots.iter().copied().collect::<std::collections::BTreeSet<_>>(), (0..definition.cage.faces.len()).collect());
        assert!(report.sampled_deviation_mm <= 0.01);
    }

    /// Sewing a Form must not go through a record that keeps every loose patch as a shell of its
    /// own: the record's validation cap is `MAX_SHELLS` shells, and a Form with more patches than
    /// that is still one closed solid. 6x6x1 is 1,104 patches, just over the cap; 8x6x1 is 1,472.
    #[test]
    fn sphere_with_more_patches_than_the_record_shell_cap_finishes() {
        use solidcraft_kernel::api::record::brep::MAX_SHELLS;
        for segments in [[6, 6, 1], [8, 6, 1]] {
            let parameters = Parameters { kind: "sphere".into(), dimensions: [40.0; 3], segments, ..Default::default() };
            let definition = Definition {
                cage: parameters.build().unwrap(),
                parameters,
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                placement: Default::default(),
                symmetry: None,
                hierarchy: None,
                frozen: Default::default(),
                result: None,
            };
            assert!(definition.cage.faces.len() > MAX_SHELLS, "{} patches must pass the {}-shell cap", definition.cage.faces.len(), MAX_SHELLS);
            let tolerance = 0.05;
            let (body, report) = convert(&definition, tolerance).unwrap_or_else(|error| panic!("{segments:?}: {error}"));
            assert!(report.solid && !body.is_surface() && !body.is_mesh(), "{segments:?}");
            assert_eq!(body.shell_count(), 1, "{segments:?}");
            assert!(report.sampled_deviation_mm <= tolerance, "{segments:?}");
            // The closed form: a 40 mm sphere holds 4/3 * pi * 20^3, and a fit no further than
            // `tolerance` from it changes the volume by at most its surface area times that.
            let sphere = 4.0 / 3.0 * std::f64::consts::PI * 20.0f64.det_powi(3);
            let band = 4.0 * std::f64::consts::PI * (20.0 + tolerance).det_powi(2) * tolerance;
            let volume = crate::kernel::measure(&body).unwrap().volume;
            assert!((volume - sphere).abs() <= 2.0 * band, "{segments:?}: volume {volume}, {sphere} +-{band}");
        }
    }

    /// One triangle has every face of a Form fitted in quarters, so a box of 10 x 9 x 9 segments
    /// with two neighbouring points welded passes 2,048 sheets, twice `MAX_SHELLS`, where the sew's
    /// history was lost and the Form could not finish (#38761).
    #[test]
    fn large_form_with_a_triangle_finishes() {
        use solidcraft_kernel::api::record::brep::MAX_SHELLS;
        let parameters = Parameters { kind: "box".into(), dimensions: [40.0, 30.0, 20.0], segments: [10, 9, 9], ..Default::default() };
        let whole = parameters.build().unwrap();
        let cage = whole.weld(&whole.faces[0][..2]).unwrap();
        assert_eq!(cage.faces.iter().filter(|f| f.len() == 3).count(), 2);
        let quarters: usize = cage.faces.iter().map(Vec::len).sum();
        assert!(quarters > 2 * MAX_SHELLS, "{quarters} sheets");
        let faces = cage.faces.len();
        let definition = Definition {
            cage,
            parameters,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            placement: Default::default(),
            symmetry: None,
            hierarchy: None,
            frozen: Default::default(),
            result: None,
        };
        let (body, report) = convert(&definition, 0.05).unwrap();
        assert!(report.solid && !body.is_surface() && !body.is_mesh());
        assert_eq!((body.shell_count(), body.face_count()), (1, quarters));
        // Each cage face owns a patch for each of its corners.
        let mut owned = vec![0; faces];
        for &root in &report.patch_roots {
            owned[root] += 1;
        }
        assert!(owned.iter().zip(&definition.cage.faces).all(|(&n, f)| n == f.len()));
        assert!(report.sampled_deviation_mm <= 0.05);
    }

    #[test]
    fn subdivision_box_is_a_cad_solid_and_plane_stays_open() {
        for kind in ["box", "plane"] {
            let parameters = Parameters { kind: kind.into(), dimensions: [10.0; 3], segments: [1; 3], ..Default::default() };
            let definition = Definition {
                placement: Default::default(),
                cage: parameters.build().unwrap(),
                parameters,
                symmetry: None,
                hierarchy: None,
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                frozen: Default::default(),
                result: None,
            };
            let (body, report) = convert(&definition, 0.05).unwrap();
            assert!(!body.is_mesh());
            assert_eq!(body.is_surface(), kind == "plane");
            assert_eq!(report.solid, kind == "box");
            let mesh = body.mesh(&crate::kernel::MeshTolerance::chord(0.05)).unwrap();
            assert!(!mesh.triangles.is_empty());
            if report.solid {
                let properties = crate::kernel::measure(&body).unwrap();
                assert!(properties.volume > 0.0);
                assert_eq!(properties.faces, 6);
            }
        }
    }

    /// A Form of `cage` built from `parameters`, with nothing else.
    fn plain_form(parameters: Parameters, cage: Cage) -> Definition {
        Definition {
            placement: Default::default(),
            cage,
            parameters,
            symmetry: None,
            hierarchy: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        }
    }

    /// Check Form CAD's seam rows of a Form fitted at the issue's 0.05 mm (#23996).
    fn seam_rows(definition: &Definition) -> Vec<seams::SeamKindContinuity> {
        let (body, report) = convert(definition, 0.05).unwrap();
        seams::seam_continuity(definition, &body, Some(&report.patch_roots)).unwrap()
    }

    /// The largest normal angle, degrees, that two equal unit normals can read: the acos of
    /// their dot product rounded by 8u, `sqrt(2 * 8u)` radians (solidcore's
    /// `query::continuity::seam_angle_rounding` at 0, its floor), with that floor's `(1 + 8u)`.
    fn equal_normals_read_deg() -> f64 {
        let rounding = 8.0 * (f64::EPSILON / 2.0);
        ((2.0 * rounding).sqrt() * (1.0 + rounding)).to_degrees()
    }

    /// How many cage edges meet at each cage point.
    fn valences(cage: &Cage) -> Vec<usize> {
        let mut edges = std::collections::BTreeSet::new();
        for face in &cage.faces {
            for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)).take(face.len()) {
                edges.insert((a.min(b), a.max(b)));
            }
        }
        let mut valence = vec![0; cage.points.len()];
        for (a, b) in edges {
            valence[a] += 1;
            valence[b] += 1;
        }
        valence
    }

    #[test]
    fn a_torus_forms_seams_are_all_regular_and_meet_without_kink_or_curvature_jump() {
        // The torus cage is 4 × 2 by 4 × 2 quads. Every point has four edges, so every patch is
        // the exact bicubic B-spline of Catmull-Clark and neighbouring patches are C2: the normals
        // agree, so the angle reads no more than their dot product's rounding gives, and the
        // curvatures agree to rounding (1e-6 1/mm is a loose cap on it).
        let parameters = Parameters { kind: "torus".into(), dimensions: [40.0; 3], segments: [2, 2, 1], ..Default::default() };
        let cage = parameters.build().unwrap();
        assert_eq!(cage.faces.len(), 64);
        assert!(valences(&cage).iter().all(|&n| n == 4));
        let rows = seam_rows(&plain_form(parameters, cage));
        let [row] = rows.as_slice() else { panic!("one kind of seam expected, got {rows:?}") };
        assert_eq!(row.kind, seams::SeamKind::Regular);
        // Finish makes one patch per cage face, so each of the cage's 128 edges is one seam
        assert_eq!(row.seams, 128, "{row:?}");
        assert_eq!((row.over_threshold, row.unmeasured), (0, 0), "{row:?}");
        assert!(row.max_normal_angle_deg <= equal_normals_read_deg() && row.max_curvature_jump_per_mm < 1e-6, "{row:?}");
    }

    #[test]
    fn a_box_forms_seams_ending_at_its_corners_are_flagged_and_its_creases_are_not() {
        // The 3×3×3 box cage: its eight corners have three edges (star points), every other point
        // four, and Finish makes one patch per cage face. Of its 108 edges, 24 end at a corner
        // (two of the three on each box edge); each box side's 3×3 grid has 12 inner edges, of
        // which the 8 at a corner face run beside a star point and the 4 round the centre are
        // regular, as are the 12 middle thirds of the box edges: 48 beside, 36 regular. Regular
        // seams are C2 as on the torus. #23996 measured the kink at this box's star points:
        // 15.7° at 0.05% of the edge from the corner, past the 1° threshold.
        let parameters = Parameters { dimensions: [40.0; 3], segments: [3; 3], ..Default::default() };
        let cage = parameters.build().unwrap();
        let valence = valences(&cage);
        assert_eq!(valence.iter().filter(|&&n| n == 3).count(), 8);
        assert!(valence.iter().all(|&n| n == 3 || n == 4));
        let rows = seam_rows(&plain_form(parameters.clone(), cage.clone()));
        let row = |rows: &[seams::SeamKindContinuity], kind| {
            rows.iter().find(|r| r.kind == kind).cloned().unwrap_or_else(|| panic!("no {kind:?} row in {rows:?}"))
        };
        let ending = row(&rows, seams::SeamKind::EndingAtStarPoint);
        assert_eq!(ending.seams, 24, "{ending:?}");
        assert_eq!(row(&rows, seams::SeamKind::BesideStarPoint).seams, 48, "{rows:?}");
        assert!(ending.max_normal_angle_deg > 10.0 && ending.over_threshold > 0, "{ending:?}");
        let regular = row(&rows, seams::SeamKind::Regular);
        assert_eq!((regular.seams, regular.over_threshold), (36, 0), "{regular:?}");
        assert!(regular.max_normal_angle_deg <= equal_normals_read_deg() && regular.max_curvature_jump_per_mm < 1e-6, "{regular:?}");
        assert!(rows.iter().all(|r| r.unmeasured == 0 && r.kind != seams::SeamKind::Crease), "{rows:?}");

        // Crease the three cage edges along one edge of the box: their seams are creases, sharp
        // by design and not flagged; the two of them that end at a corner leave the 24 and the
        // middle one the 36.
        let low = |axis: fn(&_) -> f64| cage.points.iter().map(axis).fold(f64::INFINITY, f64::min);
        let (x, y) = (low(|p| p.x), low(|p| p.y));
        let on_edge = |i: usize| (cage.points[i].x - x).abs() < 1e-9 && (cage.points[i].y - y).abs() < 1e-9;
        let mut creased = cage.clone();
        let mut edges = std::collections::BTreeSet::new();
        for face in &cage.faces {
            for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)).take(face.len()) {
                if on_edge(a) && on_edge(b) {
                    edges.insert((a.min(b), a.max(b)));
                }
            }
        }
        assert_eq!(edges.len(), 3);
        creased.edge_creases = edges.into_iter().map(|(a, b)| solidcraft_feature_forms::EdgeCrease { edge: [a, b], sharpness: 10.0 }).collect();
        let rows = seam_rows(&plain_form(parameters, creased));
        let crease = row(&rows, seams::SeamKind::Crease);
        assert!(crease.seams == 3 && crease.over_threshold == 0 && crease.max_normal_angle_deg > 1.0, "{crease:?}");
        let counts: Vec<usize> = [seams::SeamKind::Regular, seams::SeamKind::BesideStarPoint, seams::SeamKind::EndingAtStarPoint]
            .map(|kind| row(&rows, kind).seams)
            .to_vec();
        assert_eq!(counts, [35, 48, 22], "{rows:?}");
    }

    #[test]
    fn a_flat_open_forms_seams_are_regular_up_to_its_boundary_and_meet_flat() {
        // A flat 3×3 sheet: inner points have four edges, boundary points three, corners two, so
        // no point is a star point. Every patch lies in one plane: equal normals, no curvature.
        let parameters = Parameters { kind: "plane".into(), dimensions: [40.0; 3], segments: [3, 3, 1], ..Default::default() };
        let cage = parameters.build().unwrap();
        assert_eq!(cage.faces.len(), 9);
        let z = cage.points[0].z;
        assert!(cage.points.iter().all(|p| p.z == z));
        let rows = seam_rows(&plain_form(parameters, cage));
        let [row] = rows.as_slice() else { panic!("one kind of seam expected, got {rows:?}") };
        // the 12 inner edges of the 3×3 grid; boundary edges have one face and are no seams
        assert_eq!((row.kind, row.seams, row.over_threshold, row.unmeasured), (seams::SeamKind::Regular, 12, 0, 0), "{row:?}");
        assert!(row.max_normal_angle_deg <= equal_normals_read_deg() && row.max_curvature_jump_per_mm < 1e-6, "{row:?}");
    }
}
