//! Transactional Forms editing sessions. Saved source lives in doc::forms::Definition.
use crate::{EngineError, Result};
use serde_json::{Value, json};
use solidcraft_feature_forms::{Cage, SurfacePlan, SurfacePreview, primitives::Parameters};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) mod draft;
mod driven;
mod extrusion_preview;
mod freeze;
pub(crate) mod interpolate;
mod merge_edge;
mod net_lines;
mod objects;
mod placement;
mod surface_extrusion;
mod symmetry;
mod topology;
mod transform_job;
pub mod validation;

pub use driven::DrivenShift;
pub use extrusion_preview::{ExtrusionPreview, ExtrusionResponse};
pub use net_lines::{NetLine, NetPick};
pub use objects::Part;
pub use transform_job::{BrowserTransform, FormTargetSpace, FormTransformJob, FormTransformStamp, PreparedFormTransform};
pub(crate) use transform_job::{derived_edit_tolerance, qualify_derived_edit};

type InsertRecord = ([usize; 2], f64);

#[derive(Clone)]
struct Snapshot {
    repair: Option<String>,
    imported: Option<Box<crate::doc::forms::Imported>>,
    pipe_segments: Vec<solidcraft_feature_forms::pipe_network::SegmentGeometry>,
    pipe: Option<Box<crate::doc::forms::Pipe>>,
    profile: Option<Box<crate::doc::forms::Profile>>,
    report: Option<solidcraft_feature_forms::matching::Report>,
    matching: Option<Box<crate::doc::forms::Matching>>,
    parts: std::collections::BTreeMap<u64, Part>,
    consumed: std::collections::BTreeMap<u64, std::sync::Arc<crate::doc::Feature>>,
    next_part: u64,
    placement: crate::doc::forms::Placement,
    cage: Cage,
    levels: usize,
    parameters: Parameters,
    symmetry: Option<solidcraft_feature_forms::symmetry::Symmetry>,
    hierarchy: Option<solidcraft_feature_forms::hierarchy::Hierarchy>,
    /// The staged Finish operation Undo or Redo brings back with this state. Only the two
    /// sides of Make Independent Form hold one: no other step changes the operation.
    finish_operation: Option<Option<String>>,
    frozen: BTreeSet<usize>,
    driven: Vec<DrivenShift>,
}

#[derive(Clone)]
enum ExtrusionSource {
    Base(Cage),
    Hierarchical(Box<solidcraft_feature_forms::hierarchy::Hierarchy>, Option<solidcraft_feature_forms::symmetry::Symmetry>),
}

#[derive(Clone)]
struct ExtrusionGesture {
    source: ExtrusionSource,
    match_source: Option<Box<crate::doc::forms::Definition>>,
    surface_source: Option<Box<crate::doc::forms::Definition>>,
    faces: Vec<usize>,
    edges: Vec<[usize; 2]>,
    front: Vec<[usize; 2]>,
    revision: u64,
}

#[derive(Clone)]
pub(crate) struct RepairContext {
    pub document: std::sync::Arc<crate::doc::Document>,
    pub moves: std::collections::BTreeMap<u64, crate::doc::Mat>,
}

/// The face a Form-mode Edit Face edits, and its net as the cage started: Finish turns each cage
/// point's move into the moves of the net points it stands for.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditFaceSource {
    /// The body, by its model name.
    pub body: String,
    /// The face's pick: a point on it in the body's frame.
    pub face: [f64; 3],
    /// The net's point counts along u and v.
    pub count: [usize; 2],
    /// For each net point, row by row (u index major), the cage point that stands for it: a
    /// closed face's seam twins share one.
    pub point_of: Vec<usize>,
    /// The cage's points as the session started, in the body's frame.
    pub start: Vec<Vec3>,
    /// What each side of the face keeps (`surface.edit_face`'s locks), as given.
    pub locks: Value,
    /// Convert to freeform was picked: an analytic face is edited on its exact NURBS form.
    pub freeform: bool,
    /// Where the body is shown (its occurrence's placement) as the session opened: the cage,
    /// in the body's frame, is placed there, and Finish reads its points back through it.
    pub frame: crate::doc::forms::Placement,
}

#[derive(Clone)]
pub struct Form {
    /// Transient viewport choice. Never part of the design or of sculpt history.
    pub isolated: bool,
    /// Retained authoring data whose external support needs explicit reattachment.
    pub repair: Option<String>,
    pub(crate) repair_context: Option<RepairContext>,
    pub imported: Option<Box<crate::doc::forms::Imported>>,
    pub pipe_segments: Vec<solidcraft_feature_forms::pipe_network::SegmentGeometry>,
    pub pipe: Option<Box<crate::doc::forms::Pipe>>,
    pub profile: Option<Box<crate::doc::forms::Profile>>,
    pub match_report: Option<solidcraft_feature_forms::matching::Report>,
    pub matching: Option<Box<crate::doc::forms::Matching>>,
    pub parts: std::collections::BTreeMap<u64, Part>,
    pub(crate) consumed: std::collections::BTreeMap<u64, std::sync::Arc<crate::doc::Feature>>,
    next_part: u64,
    pub(crate) authoring_component: u64,
    pub(crate) authoring_path: Option<Vec<u64>>,
    pub placement: crate::doc::forms::Placement,
    local_vertices: Arc<[Vec3]>,
    pub(crate) tool_original: Option<std::sync::Arc<Form>>,
    /// The Weld or Unweld previewed on this Form turned symmetry off. Apply replies it and clears it.
    pub symmetry_off: bool,
    pub cage: Cage,
    pub logical: Cage,
    pub hierarchy: Option<solidcraft_feature_forms::hierarchy::Hierarchy>,
    pub parameters: Parameters,
    pub symmetry: Option<solidcraft_feature_forms::symmetry::Symmetry>,
    /// Logical point IDs that edits leave where they are, closed under the symmetry partners.
    pub frozen: BTreeSet<usize>,
    /// What Finish makes, as the entry or the card chose it; None for a Form saved before the
    /// choice (closed makes a solid, open a surface). Not part of the sculpt history.
    pub result: Option<crate::doc::forms::FormResult>,
    /// Edit Face in Form mode: the cage is a face's control net, and Finish adds an Edit Face
    /// feature (`surface.edit_face`) instead of a Form. Not saved with any Form.
    pub edit_face: Option<Box<EditFaceSource>>,
    /// Edit Face in Form mode: the moves given as expressions, which Finish keeps as they are.
    pub driven: Vec<DrivenShift>,
    pub editing_feature: Option<u64>,
    pub surface: Arc<SurfacePreview>,
    pub levels: usize,
    pub revision: u64,
    draft_identity: u64,
    pub finish_options: crate::schema::forms_prototype::FinishOptions,
    finish_revision: u64,
    undo: Vec<Arc<Snapshot>>,
    redo: Vec<Arc<Snapshot>>,
    response: Option<Arc<ResponseCache>>,
    /// How the surface last evaluated is connected, for the moves that only change points.
    plan: Option<Arc<SurfacePlan>>,
    extrusion: Option<ExtrusionGesture>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResponseSpace {
    BaseSurface,
    HierarchicalControl,
    HierarchicalSurface(usize),
    /// As `HierarchicalSurface`, with every control that was not requested left where it shows.
    HierarchicalThrough(usize),
}

/// What a refined solve is given places for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Placed {
    Controls,
    /// The controls' points on the surface. Controls beside them go part of the way along.
    Surface,
    /// The controls' points on the surface, and no control but these moves (Interpolate).
    SurfaceAlone,
}

struct ResponseCache {
    /// The requested targets, then the frozen controls held in place.
    vertices: Vec<usize>,
    /// How many of `vertices` were requested.
    requested: usize,
    levels: usize,
    space: ResponseSpace,
    matrix: Vec<Vec<f64>>,
}

impl ResponseCache {
    fn matches(&self, requested: &[usize], levels: usize, space: ResponseSpace) -> bool {
        self.vertices.get(..self.requested) == Some(requested) && self.levels == levels && self.space == space
    }
}

/// Actual constrained source and its exact CAD extents in local authoring axes.
pub(crate) struct DimensionShape {
    pub definition: crate::doc::forms::Definition,
    pub bounds: crate::geom::Aabb3,
    pub match_report: Option<solidcraft_feature_forms::matching::Report>,
}

impl Form {
    pub fn replace_primitive(&mut self, next: Self) {
        self.checkpoint();
        self.imported = next.imported;
        self.pipe = next.pipe;
        self.pipe_segments = next.pipe_segments;
        self.cage = next.cage;
        self.profile = next.profile;
        self.matching = next.matching;
        self.match_report = next.match_report;
        self.placement = next.placement;
        self.local_vertices = next.local_vertices;
        self.logical = next.logical;
        self.hierarchy = next.hierarchy;
        self.parameters = next.parameters;
        self.symmetry = next.symmetry;
        self.frozen = next.frozen;
        self.surface = next.surface;
        self.levels = next.levels;
        self.response = None;
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
    }
    pub(crate) fn set_parameters(
        &mut self,
        parameters: Parameters,
        tolerance: f64,
        mut evaluate: impl FnMut(&crate::doc::forms::Definition) -> Result<DimensionShape>,
    ) -> Result<()> {
        if let Some(pipe) = &self.pipe {
            let settings = match pipe.generator {
                Some(crate::doc::forms::Generator::Extrude(_)) => "use Extrude settings to regenerate from its source profile",
                Some(crate::doc::forms::Generator::Revolve(_)) => "use Revolve settings to regenerate from its source profile",
                Some(crate::doc::forms::Generator::Loft(_)) => "use Loft settings to regenerate from its source sections",
                Some(crate::doc::forms::Generator::Sweep(_)) => "use Sweep settings to regenerate from its source profile and path",
                None => "use Pipe settings to regenerate its source path",
            };
            return Err(error(settings));
        }
        if self.profile.is_some() {
            return Err(error("Form Surface resolution changes require a new source grid"));
        }
        if self.hierarchy.is_some() {
            return Err(error("primitive parameter changes on hierarchical Forms are not supported yet"));
        }
        let mut candidate = parameters.build().map_err(error)?;
        let mut resolved = None;
        if parameters.segments != self.parameters.segments
            || parameters.radii != self.parameters.radii
            || parameters.kind != self.parameters.kind
            || parameters.path != self.parameters.path
        {
            let original = self.parameters.build().map_err(error)?;
            if self.cage != original {
                return Err(error("changing primitive topology after sculpting requires shape-preserving resampling, which is not implemented yet"));
            }
        } else if self.parameters.build().is_ok_and(|original| original != self.cage) {
            candidate = self.cage.clone();
            let changed: [bool; 3] = std::array::from_fn(|i| parameters.dimensions[i] != self.parameters.dimensions[i]);
            if changed.iter().any(|&axis| axis) {
                let initial = evaluate(&self.definition())?;
                let baseline = initial.definition;
                let bounds = initial.bounds;
                if bounds.is_empty() || !bounds.min.is_finite() || !bounds.max.is_finite() {
                    return Err(error("Form CAD bounds must be finite and nonempty"));
                }
                let center = bounds.center();
                let size = bounds.size();
                let mut previous_extents = [size.x, size.y, size.z];
                let mut previous_factors = [1.0; 3];
                let mut factors = [1.0; 3];
                for i in 0..3 {
                    if changed[i] {
                        if previous_extents[i] <= 1e-8 {
                            return Err(error("a Form dimension cannot scale an axis with no CAD extent"));
                        }
                        factors[i] = parameters.dimensions[i] / previous_extents[i];
                    }
                }
                // Always scale the same resolved baseline. A fixed support seam can
                // change the response to scaling, so qualify against the returned
                // constrained source and use bounded secant corrections.
                for _ in 0..6 {
                    candidate = baseline.cage.clone();
                    for point in &mut candidate.points {
                        let q = *point - center;
                        *point = center + Vec3::new(q.x * factors[0], q.y * factors[1], q.z * factors[2]);
                    }
                    candidate.validate().map_err(error)?;
                    let mut source = baseline.clone();
                    source.cage = candidate.clone();
                    source.parameters = parameters.clone();
                    let measured = evaluate(&source)?;
                    let bounds = measured.bounds;
                    if bounds.is_empty() || !bounds.min.is_finite() || !bounds.max.is_finite() {
                        return Err(error("Form CAD bounds must be finite and nonempty"));
                    }
                    let size = bounds.size();
                    let extents = [size.x, size.y, size.z];
                    if (0..3).all(|i| !changed[i] || (extents[i] - parameters.dimensions[i]).abs() <= tolerance) {
                        candidate = measured.definition.cage.clone();
                        resolved = Some(measured);
                        break;
                    }
                    for i in 0..3 {
                        if !changed[i] || (extents[i] - parameters.dimensions[i]).abs() <= tolerance {
                            continue;
                        }
                        let response = extents[i] - previous_extents[i];
                        let step = factors[i] - previous_factors[i];
                        if response.abs() <= 1e-10 || step.abs() <= 1e-12 {
                            return Err(error("the fixed Form support prevents the requested CAD dimension"));
                        }
                        let next = factors[i] + (parameters.dimensions[i] - extents[i]) * step / response;
                        if !next.is_finite() || next <= 1e-8 {
                            return Err(error("the requested Form CAD dimension is incompatible with its support"));
                        }
                        previous_extents[i] = extents[i];
                        previous_factors[i] = factors[i];
                        factors[i] = next;
                    }
                }
                if resolved.is_none() {
                    return Err(error("Form CAD dimensions did not converge within the fitting tolerance"));
                }
            }
        }
        if let Some(measured) = resolved.filter(|shape| shape.definition.matching.is_some()) {
            let report = measured.match_report.ok_or_else(|| error("the qualified Form dimension lost its Match report"))?;
            self.install_matching(measured.definition, report, true)?;
            self.parameters = parameters;
            return Ok(());
        }
        if candidate == self.cage && parameters != self.parameters {
            self.checkpoint();
            self.redo.clear();
            self.revision = self.revision.wrapping_add(1);
        }
        self.replace_cage(candidate, None)?;
        self.parameters = parameters;
        Ok(())
    }
    /// Install the result of a base topology tool. `renumbered` maps each kept point to its new
    /// number when the tool renumbers them.
    pub fn replace_cage(&mut self, cage: Cage, renumbered: Option<&BTreeMap<usize, usize>>) -> Result<()> {
        if self.hierarchy.is_some() {
            return Err(error("this base topology tool cannot rewrite hierarchical leaves"));
        }
        self.adopt_base(cage, renumbered)
    }
    fn adopt_base(&mut self, cage: Cage, renumbered: Option<&BTreeMap<usize, usize>>) -> Result<()> {
        if let Some(profile) = &self.profile {
            profile.validate(&cage)?;
            if profile.boundary().iter().any(|&i| cage.points.get(i) != self.cage.points.get(i)) {
                return Err(error("the Form Surface CAD rim is fixed"));
            }
        }
        let symmetry = self.symmetry.as_ref().map(|s| s.rederive(&cage)).transpose().map_err(error)?;
        self.install_base(cage, symmetry, renumbered)
    }
    fn install_base(
        &mut self,
        cage: Cage,
        symmetry: Option<solidcraft_feature_forms::symmetry::Symmetry>,
        renumbered: Option<&BTreeMap<usize, usize>>,
    ) -> Result<()> {
        if let Some(symmetry) = &symmetry {
            symmetry.validate_reflection(&cage).map_err(error)?;
            symmetry::validate_layout(&cage, None, symmetry)?;
        }
        let levels = cage.preview_level(self.levels).map_err(error)?;
        if self.matching.is_some() && (cage.faces != self.cage.faces || cage.points.len() != self.cage.points.len()) {
            return Err(error("changing a matched opening's topology requires matching the new opening again"));
        }
        let surface = Self::preview(&cage, None, self.matching.as_deref(), self.profile.as_deref(), levels)?.0;
        if cage == self.cage && symmetry == self.symmetry && self.hierarchy.is_none() {
            return Ok(());
        }
        let frozen = self.kept_frozen(&cage, None, symmetry.as_ref(), renumbered)?;
        self.checkpoint();
        self.freeze_pipe();
        self.cage = cage;
        self.symmetry = symmetry;
        self.frozen = frozen;
        self.logical = self.cage.clone();
        self.hierarchy = None;
        self.match_report = None;
        self.levels = levels;
        self.install_surface(surface);
        self.response = None;
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
    pub fn create(kind: &str, size: f64, spans: usize, levels: usize) -> Result<Self> {
        Self::create_parameters(
            Parameters { kind: kind.into(), dimensions: [size; 3], segments: [spans; 3], radii: [size / 2.0, size / 5.0], ..Default::default() },
            levels,
        )
    }
    pub fn create_parameters(parameters: Parameters, levels: usize) -> Result<Self> {
        let cage = parameters.build().map_err(error)?;
        Self::from_definition(
            crate::doc::forms::Definition {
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
            },
            levels,
            None,
        )
    }
    pub fn from_definition(definition: crate::doc::forms::Definition, levels: usize, editing_feature: Option<u64>) -> Result<Self> {
        crate::doc::forms::validate_frozen(&definition)?;
        crate::doc::forms::validate_frozen_controls(&definition)?;
        let crate::doc::forms::Definition { imported, pipe, profile, matching, placement, cage, parameters, symmetry, hierarchy, frozen, result } =
            definition;
        if symmetry.is_some() && hierarchy.as_ref().is_some_and(|h| h.has_trim_wall()) {
            return Err(error("trim walls require symmetry off"));
        }
        if let Some(source) = &imported {
            source.validate()?;
        }
        placement.validate()?;
        if let Some(pipe) = &pipe {
            pipe.validate()?;
            if profile.is_some() || (pipe.follow_path && (matching.is_some() || symmetry.is_some() || hierarchy.is_some())) {
                return Err(error("parametric pipes require their generated base cage"));
            }
        }
        if let Some(matching) = &matching {
            matching.validate(&cage, hierarchy.as_ref())?;
        }
        if let Some(profile) = &profile {
            profile.validate(&cage)?;
            if matching.is_some() || symmetry.is_some() || hierarchy.is_some() {
                return Err(error("Form Surface requires its fixed guide grid"));
            }
        }
        parameters.validate().map_err(error)?;
        if let Some(s) = &symmetry {
            s.validate_record(&cage).map_err(error)?;
        }
        if let Some(h) = &hierarchy
            && h.evaluate().map_err(error)? != cage
        {
            return Err(error("Form hierarchy does not match its evaluator"));
        }
        let (surface, logical) = Self::preview(&cage, hierarchy.as_ref(), matching.as_deref(), profile.as_deref(), levels)?;
        let local_vertices = Arc::from(surface.vertices.as_slice());
        let surface = placement::placed_surface(surface, &placement);
        Ok(Self {
            isolated: false,
            repair: None,
            repair_context: None,
            imported,
            pipe_segments: Vec::new(),
            pipe,
            profile,
            match_report: None,
            matching,
            parts: Default::default(),
            consumed: Default::default(),
            next_part: 1,
            authoring_component: 0,
            authoring_path: None,
            placement,
            local_vertices,
            tool_original: None,
            symmetry_off: false,
            cage,
            logical,
            hierarchy,
            parameters,
            symmetry,
            frozen,
            result,
            edit_face: None,
            driven: Vec::new(),
            editing_feature,
            surface: Arc::new(surface),
            levels,
            revision: 1,
            draft_identity: draft::new_identity(),
            finish_options: Default::default(),
            finish_revision: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            response: None,
            plan: None,
            extrusion: None,
        })
    }
    fn preview(
        cage: &Cage,
        hierarchy: Option<&solidcraft_feature_forms::hierarchy::Hierarchy>,
        matching: Option<&crate::doc::forms::Matching>,
        profile: Option<&crate::doc::forms::Profile>,
        levels: usize,
    ) -> Result<(SurfacePreview, Cage)> {
        if let Some(profile) = profile {
            return Ok((profile.preview(cage)?, cage.clone()));
        }
        if let Some(matching) = matching {
            if hierarchy.is_some_and(|h| h.has_trim_wall()) {
                return Err(error("Match requires removing the derived trim wall"));
            }
            matching.validate(cage, hierarchy)?;
            let order = matching.evaluation_order(cage, hierarchy)?;
            let surface = solidcraft_feature_forms::matching::preview(cage, order, levels).map_err(error)?;
            return match hierarchy {
                Some(h) => h.layout_surface(cage, surface).map_err(error),
                None => Ok((surface, cage.clone())),
            };
        }
        match hierarchy {
            Some(h) => h.surface(cage, levels).map_err(error),
            None => Ok((cage.surface(levels).map_err(error)?, cage.clone())),
        }
    }
    /// [`Self::preview`] of this Form with `cage` for its own. An edit that only moves points
    /// evaluates those alone.
    fn edited_preview(
        &mut self,
        cage: &Cage,
        hierarchy: Option<&solidcraft_feature_forms::hierarchy::Hierarchy>,
        levels: usize,
    ) -> Result<(SurfacePreview, Cage)> {
        if self.profile.is_some() || self.matching.is_some() {
            return Self::preview(cage, hierarchy, self.matching.as_deref(), self.profile.as_deref(), levels);
        }
        let plan = match self.plan.take().filter(|plan| plan.matches(cage, levels)) {
            Some(plan) => plan,
            None => Arc::new(SurfacePlan::new(cage, levels).map_err(error)?),
        };
        let surface = plan.surface(&cage.points).map_err(error);
        self.plan = Some(plan);
        match hierarchy {
            Some(h) => h.layout_surface(cage, surface?).map_err(error),
            None => Ok((surface?, cage.clone())),
        }
    }
    /// Cheap identity and revision of the live editor source, including tool
    /// candidates. Reading this does not inspect document or recovery state.
    pub fn source_revision(&self) -> (u64, u64) {
        (self.draft_identity, self.revision)
    }

    pub fn definition(&self) -> crate::doc::forms::Definition {
        crate::doc::forms::Definition {
            imported: self.imported.clone(),
            pipe: self.pipe.clone(),
            profile: self.profile.clone(),
            matching: self.matching.clone(),
            placement: self.placement.clone(),
            cage: self.cage.clone(),
            parameters: self.parameters.clone(),
            symmetry: self.symmetry.clone(),
            hierarchy: self.hierarchy.clone(),
            frozen: self.frozen.clone(),
            result: self.result,
        }
    }
    pub fn apply_matching(&mut self, definition: crate::doc::forms::Definition, report: solidcraft_feature_forms::matching::Report) -> Result<()> {
        self.install_matching(definition, report, true)
    }
    /// Incorporate a qualified release solve into the existing edit gesture.
    /// The caller verifies that the input snapshot is still current.
    pub fn refresh_match_preview(
        &mut self,
        definition: crate::doc::forms::Definition,
        report: solidcraft_feature_forms::matching::Report,
    ) -> Result<()> {
        if self.definition() == definition {
            self.match_report = Some(report);
            return Ok(());
        }
        self.install_matching(definition, report, false)
    }
    /// Incorporate a qualified source rebase without adding an edit gesture or
    /// replacing the editor's Undo/Redo and staged-operation metadata.
    pub fn refresh_profile_preview(&mut self, definition: crate::doc::forms::Definition) -> Result<()> {
        let mut expected = self.definition();
        if expected == definition {
            return Ok(());
        }
        expected.cage.points = definition.cage.points.clone();
        expected.profile = definition.profile.clone();
        let same_source = self.profile.as_ref().zip(definition.profile.as_ref()).is_some_and(|(old, new)| {
            old.source == new.source && old.segments == new.segments && old.continuity == new.continuity && old.partition == new.partition
        });
        if !same_source || expected != definition {
            return Err(error("a Surface preview may only refresh its existing source and guide positions"));
        }
        let (surface, logical) = Self::preview(
            &definition.cage,
            definition.hierarchy.as_ref(),
            definition.matching.as_deref(),
            definition.profile.as_deref(),
            self.levels,
        )?;
        self.cage = definition.cage;
        self.profile = definition.profile;
        self.logical = logical;
        self.install_surface(surface);
        self.response = None;
        self.extrusion = None;
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
    fn install_matching(
        &mut self,
        definition: crate::doc::forms::Definition,
        report: solidcraft_feature_forms::matching::Report,
        checkpoint: bool,
    ) -> Result<()> {
        let (surface, logical) = Self::preview(
            &definition.cage,
            definition.hierarchy.as_ref(),
            definition.matching.as_deref(),
            definition.profile.as_deref(),
            self.levels,
        )?;
        // Match keeps its rows on the support: a refresh or a repair moves frozen points with it.
        let frozen = self.frozen_for(&definition, checkpoint && self.repair.is_none())?;
        if checkpoint {
            self.checkpoint();
            self.redo.clear();
        }
        self.freeze_pipe();
        self.cage = definition.cage;
        self.hierarchy = definition.hierarchy;
        self.symmetry = definition.symmetry;
        self.frozen = frozen;
        self.matching = definition.matching;
        self.match_report = Some(report);
        self.logical = logical;
        self.install_surface(surface);
        self.response = None;
        self.extrusion = None;
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
    pub fn refine(&mut self, faces: &[usize], counts: [usize; 2]) -> Result<()> {
        self.refine_symmetric(faces, counts)
    }
    /// Install an edited copy of this Form, as one undo step when `checkpoint`. Rebinding Match inside the
    /// edit puts the rows at the opening back on the support, which a point pulled off it does not survive,
    /// so the frozen points are checked against the source here.
    pub(crate) fn adopt_candidate(&mut self, mut candidate: Self, checkpoint: bool) -> Result<()> {
        self.check_frozen(&candidate.cage, candidate.hierarchy.as_ref(), None)?;
        if checkpoint {
            self.checkpoint();
        }
        candidate.undo = std::mem::take(&mut self.undo);
        candidate.redo.clear();
        *self = candidate;
        Ok(())
    }
    pub(crate) fn refine_with_match(&mut self, state: &crate::doc::ModelState, edit: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        let Some(matching) = &self.matching else { return edit(self) };
        let mut candidate = self.clone();
        candidate.matching = None;
        candidate.match_report = None;
        edit(&mut candidate)?;
        let (definition, report) = matching.rebind_refinement(&self.definition(), candidate.definition(), state, 0.01)?;
        candidate.refresh_match_preview(definition, report)?;
        self.adopt_candidate(candidate, true)
    }
    pub(crate) fn insert_points(&mut self, records: &[([usize; 2], f64)], state: Option<&crate::doc::ModelState>, tolerance: f64) -> Result<()> {
        // Circular symmetry has one chain per sector, which Insert Point does not insert.
        if self.symmetry.as_ref().is_some_and(|symmetry| symmetry.circular.is_some()) {
            return Err(error(
                "Insert Point supports mirror symmetry only: turn circular symmetry off first, in the Form's card under More, Symmetry and pivot (form.prototype.symmetry with axis null)",
            ));
        }
        if !(2..=32).contains(&records.len()) {
            return Err(error(format!("Insert Point needs 2..32 edge positions, not {}", records.len())));
        }
        // Before a mirror pair averages its fractions, which could move a position off an edge's end.
        inside_edges(records)?;
        // Around a corner of a face, one edge and the next share that corner.
        let turns = records.windows(2).any(|pair| pair[0].0.iter().filter(|id| pair[1].0.contains(id)).count() == 1);
        let Some(symmetry) = &self.symmetry else {
            return if turns { self.cut_corners(&[records]) } else { self.insert_source_points(records, state, tolerance, false) };
        };
        // A chain that is its own mirror image names every face twice, which gives one seam.
        let [chain, mirrored] = topology::mirrored_chain(records, symmetry)?;
        if turns {
            return self.cut_corners(&[&chain, &mirrored]);
        }
        self.insert_source_chains(&[&chain, &mirrored], state, tolerance, false)
    }
    /// Local refinement only halves faces and cannot turn a corner. So such a chain splits the cage itself,
    /// which moves the surface slightly, as Insert Edge's whole loop does on an unrefined Form.
    fn cut_corners(&mut self, chains: &[&[InsertRecord]]) -> Result<()> {
        if self.hierarchy.is_some() {
            return Err(error(
                "Insert Point turns a corner only on a Form without local refinement or dissolved seams; here, pick opposite edges of each face",
            ));
        }
        // The cut itself takes its edges in any order.
        let has = |face: &[usize], edge: [usize; 2]| face.iter().zip(face.iter().cycle().skip(1)).any(|(&a, &b)| edge == [a, b] || edge == [b, a]);
        let on_one_face = |pair: &[InsertRecord]| self.cage.faces.iter().any(|face| pair.iter().all(|&(edge, _)| has(face, edge)));
        if !chains.iter().all(|chain| chain.windows(2).all(on_one_face)) {
            return Err(error("each edge of a cut that turns a corner must lie on one face with the edge before it"));
        }
        let cage = self.cage.cut_along(&chains.concat(), self.symmetry.as_ref()).map_err(error)?;
        // A cut only adds points, so the others keep their numbers.
        self.replace_cage(cage, None)
    }

    // Independent mirror chains share one topology and Match transaction. The
    // public point tool retains its separate 32-record contract.
    fn insert_source_points(
        &mut self,
        records: &[InsertRecord],
        state: Option<&crate::doc::ModelState>,
        tolerance: f64,
        new_controls_only: bool,
    ) -> Result<()> {
        self.insert_source_chains(&[records], state, tolerance, new_controls_only)
    }

    fn insert_source_chains(
        &mut self,
        chains: &[&[InsertRecord]],
        state: Option<&crate::doc::ModelState>,
        tolerance: f64,
        new_controls_only: bool,
    ) -> Result<()> {
        if chains.is_empty() || chains.len() > 2 || chains.iter().any(|chain| !(2..=257).contains(&chain.len())) {
            return Err(error("Insert Loop needs one or two bounded source strips"));
        }
        let records: Vec<_> = chains.iter().flat_map(|chain| chain.iter().copied()).collect();
        if new_controls_only {
            let mut requests = std::collections::BTreeMap::new();
            for &(edge, fraction) in &records {
                let key = [edge[0].min(edge[1]), edge[0].max(edge[1])];
                let fraction = if edge == key { fraction } else { 1.0 - fraction };
                if requests.insert(key, fraction).is_some_and(|old: f64| (old - fraction).abs() > 4.0 * f64::EPSILON) {
                    return Err(error("mirrored Insert Loop requests different stations on the same source edge"));
                }
            }
            if !(2..=256).contains(&requests.len()) {
                return Err(error("Insert Loop needs 2..256 unique source edge positions across both mirror strips"));
            }
        }
        if self.cage.faces.iter().any(|face| face.len() != 4) {
            return Err(error("Insert Point requires a quad source cage"));
        }
        let mut source = self.definition();
        let mut candidate = self.clone();
        if let Some(matching) = &source.matching {
            let state = state.ok_or_else(|| error("matched insertion requires its source document"))?;
            let (resolved, report) = matching.recompute(&source, state, tolerance)?;
            candidate.refresh_match_preview(resolved.clone(), report)?;
            source = resolved;
        }
        // Resolve original matched CAD curves before removing Match. Mirror
        // routes refer to that same source, not an already edited first strip.
        let edges: Vec<_> = records.iter().map(|(edge, _)| *edge).collect();
        let curves = crate::doc::forms::edge_curves(&source, tolerance, &edges)?;
        let targets =
            curves.iter().zip(&records).map(|(curve, (_, fraction))| curve.at(*fraction).map_err(Into::into)).collect::<Result<Vec<_>>>()?;
        candidate.matching = None;
        candidate.match_report = None;
        let (hierarchy, inserted) = candidate.insertion_topology_chains(chains)?;
        if new_controls_only {
            let previous = candidate.hierarchy.as_ref().ok_or_else(|| error("missing insertion hierarchy"))?;
            if inserted.iter().any(|vertex| previous.controls.contains_key(vertex) || !hierarchy.controls.contains_key(vertex)) {
                return Err(error("Insert Loop must expose new controls without moving an existing authored control"));
            }
        }
        let mut positions = std::collections::BTreeMap::new();
        for (&vertex, &target) in inserted.iter().zip(&targets) {
            if positions.insert(vertex, target).is_some_and(|previous: Vec3| previous.dist(target) > 1e-8) {
                return Err(error("Insert Point chain has incompatible shared endpoints"));
            }
        }
        candidate.adopt_hierarchy(hierarchy, false)?;
        candidate.verify_insertion_symmetry(&source, &records, &inserted, &targets, tolerance)?;
        if let Some(matching) = &source.matching {
            let state = state.ok_or_else(|| error("matched insertion requires its source document"))?;
            let (definition, report) = matching.rebind_refinement_with_targets(&source, candidate.definition(), state, tolerance, &positions)?;
            candidate.refresh_match_preview(definition, report)?;
        }
        // Rebind continuation before the inverse endpoint solve. Otherwise a
        // later G2 transfer would move an endpoint that was already positioned.
        // New matched rim stations already refer to these exact targets rather
        // than the dyadic midpoint introduced by the topology-only refinement.
        let indices: Vec<_> = positions.keys().copied().collect();
        let points: Vec<_> = positions.values().map(|point| [point.x, point.y, point.z]).collect();
        candidate.set_surface(&indices, &points, false)?;
        if let Some(matching) = candidate.matching.clone() {
            let state = state.ok_or_else(|| error("matched insertion requires its source document"))?;
            let (definition, report) = matching.recompute(&candidate.definition(), state, tolerance)?;
            candidate.refresh_match_preview(definition, report)?;
        }
        for (&vertex, target) in inserted.iter().zip(&targets) {
            let position = candidate.local_vertices.get(vertex).copied().ok_or_else(|| error("inserted source endpoint is missing"))?;
            if candidate.world_point(position).dist(*target) > tolerance.max(1e-8) {
                return Err(error("Match could not retain the inserted point within the CAD tolerance"));
            }
        }
        candidate.verify_insertion_symmetry(&source, &records, &inserted, &targets, tolerance)?;
        self.adopt_candidate(candidate, true)
    }

    fn insertion_topology_chains(&self, chains: &[&[InsertRecord]]) -> Result<(solidcraft_feature_forms::hierarchy::Hierarchy, Vec<usize>)> {
        let hierarchy =
            self.hierarchy.clone().map_or_else(|| solidcraft_feature_forms::hierarchy::Hierarchy::new(self.cage.clone()), Ok).map_err(error)?;
        let mut plans = Vec::new();
        let mut union = std::collections::BTreeMap::new();
        for records in chains {
            let mut plan = Vec::new();
            let mut faces = std::collections::BTreeSet::new();
            for pair in records.windows(2) {
                let (face, axis) = hierarchy.insert_target(pair[0].0, pair[1].0).map_err(error)?;
                if !faces.insert(face) {
                    return Err(error("an Insert Point chain cannot cross the same logical face twice"));
                }
                let canonical = |edge: [usize; 2]| [edge[0].min(edge[1]), edge[0].max(edge[1])];
                let mut edges = [canonical(pair[0].0), canonical(pair[1].0)];
                edges.sort_unstable();
                if union.insert(face, (axis, edges)).is_some_and(|previous| previous != (axis, edges)) {
                    return Err(error("the mirrored strips overlap with different parent seams"));
                }
                plan.push((face, axis));
            }
            plans.push(plan);
        }
        let mut refined = hierarchy;
        for (&face, &(axis, _)) in &union {
            refined = refined.subdivide(&[face], if axis == 0 { [2, 1] } else { [1, 2] }).map_err(error)?;
        }
        let layout = refined.layout().map_err(error)?;
        let mut vertices = Vec::new();
        for (records, plan) in chains.iter().zip(plans) {
            let mut record_vertices = vec![None; records.len()];
            for (i, (face, axis)) in plan.into_iter().enumerate() {
                let endpoints = refined.seam_endpoints(face, axis).map_err(error)?;
                let original = records[i].0;
                let adjacent = |vertex: usize| {
                    layout.paths.iter().any(|(edge, _)| edge.contains(&vertex) && (edge.contains(&original[0]) || edge.contains(&original[1])))
                };
                let endpoints = if adjacent(endpoints[0]) { endpoints } else { [endpoints[1], endpoints[0]] };
                for (offset, vertex) in endpoints.into_iter().enumerate() {
                    if record_vertices[i + offset].replace(vertex).is_some_and(|previous| previous != vertex) {
                        return Err(error("Insert Point chain has incompatible endpoint identities"));
                    }
                }
            }
            vertices.extend(
                record_vertices
                    .into_iter()
                    .map(|vertex| vertex.ok_or_else(|| error("missing inserted endpoint identity")))
                    .collect::<Result<Vec<_>>>()?,
            );
        }
        Ok((refined, vertices))
    }

    /// Rebind a topology edit away from the associated opening before installing it.
    /// A drag always evaluates from its original matched source, so later moves
    /// change its displacement without accumulating walls or Undo checkpoints.
    pub(crate) fn extrude_drag_with_match(
        &mut self,
        state: &crate::doc::ModelState,
        faces: &[usize],
        edges: &[[usize; 2]],
        displacement: Vec3,
        checkpoint: bool,
    ) -> Result<()> {
        if self.matching.is_none() {
            return self.extrude_drag(faces, edges, displacement, checkpoint);
        }
        let (mut candidate, original) = self.matched_extrusion_candidate(faces, edges, displacement, checkpoint)?;
        let matching = original.matching.as_ref().ok_or_else(|| error("extrusion has no associated Match source"))?;
        let mut gesture = candidate.extrusion.take().ok_or_else(|| error("missing extrusion gesture"))?;
        let (definition, report) = matching.rebind_refinement(&original, candidate.definition(), state, 0.01)?;
        candidate.refresh_match_preview(definition, report)?;
        gesture.match_source = Some(Box::new(original));
        gesture.revision = candidate.revision;
        candidate.extrusion = Some(gesture);
        self.adopt_candidate(candidate, checkpoint)
    }
    fn matched_extrusion_candidate(
        &self,
        faces: &[usize],
        edges: &[[usize; 2]],
        displacement: Vec3,
        checkpoint: bool,
    ) -> Result<(Self, crate::doc::forms::Definition)> {
        let original = if checkpoint {
            self.definition()
        } else {
            let gesture = self.extrusion.as_ref().ok_or_else(|| error("start an extrusion gesture first"))?;
            if gesture.revision != self.revision || gesture.faces != faces || gesture.edges != edges {
                return Err(error("extrusion gesture is stale"));
            }
            gesture.match_source.as_deref().ok_or_else(|| error("extrusion has no associated Match source"))?.clone()
        };
        let matching = original.matching.as_ref().ok_or_else(|| error("extrusion has no associated Match source"))?;
        let ring = crate::doc::forms::match_openings(&original.cage, original.hierarchy.as_ref())?
            .into_iter()
            .find(|ring| matching.config.edge.iter().all(|v| ring.contains(v)))
            .ok_or_else(|| error("the matched opening is no longer available"))?;
        let logical = original.hierarchy.as_ref().map(|h| h.layout()).transpose().map_err(error)?;
        let logical = logical.as_ref().map_or(original.cage.faces.as_slice(), |layout| layout.faces.as_slice());
        let selected = original
            .symmetry
            .as_ref()
            .map_or_else(|| Ok(faces.to_vec()), |symmetry| symmetry.mirror_face_selection(logical, faces).map_err(error))?;
        if selected.iter().any(|&id| logical.get(id).is_none_or(|face| face.iter().any(|v| ring.contains(v))))
            || edges.iter().flatten().any(|v| ring.contains(v))
        {
            return Err(error("extrude faces or free edges away from the matched opening"));
        }
        let mut candidate = self.clone();
        candidate.matching = None;
        candidate.match_report = None;
        if checkpoint && candidate.hierarchy.is_none() {
            candidate.hierarchy = Some(solidcraft_feature_forms::hierarchy::Hierarchy::new(candidate.cage.clone()).map_err(error)?);
        }
        candidate.extrude_drag(faces, edges, displacement, checkpoint)?;
        Ok((candidate, original))
    }
    pub(crate) fn extrude_once_with_match(
        &mut self,
        state: &crate::doc::ModelState,
        faces: &[usize],
        edges: &[[usize; 2]],
        displacement: Vec3,
    ) -> Result<()> {
        self.extrude_drag_with_match(state, faces, edges, displacement, true)?;
        self.extrusion = None;
        Ok(())
    }
    pub fn extrude_drag(&mut self, faces: &[usize], edges: &[[usize; 2]], displacement: Vec3, checkpoint: bool) -> Result<()> {
        if self.hierarchy.as_ref().is_some_and(|h| h.has_quad_cap()) {
            return Err(error("extrusion on a Form with a derived cap is not supported yet"));
        }
        if !checkpoint && self.extrusion.as_ref().is_some_and(|gesture| gesture.surface_source.is_some()) {
            return Err(error("continue the extrusion with its original surface mode"));
        }
        if self.profile.is_some() {
            return Err(error("Form Surface keeps its fixed source boundary"));
        }
        if self.matching.is_some() {
            return Err(error("extrusion changes a matched opening's topology; match the resulting opening separately"));
        }
        let displacement = self.placement.local_vector(displacement);
        let source = if checkpoint {
            let hierarchy = if self.hierarchy.is_none() && self.symmetry.is_some() {
                Some(solidcraft_feature_forms::hierarchy::Hierarchy::new(self.cage.clone()).map_err(error)?)
            } else {
                self.hierarchy.clone()
            };
            hierarchy.map_or_else(
                || ExtrusionSource::Base(self.cage.clone()),
                |hierarchy| ExtrusionSource::Hierarchical(Box::new(hierarchy), self.symmetry.clone()),
            )
        } else {
            let gesture = self.extrusion.as_ref().ok_or_else(|| error("start an extrusion gesture first"))?;
            if gesture.revision != self.revision || gesture.faces != faces || gesture.edges != edges {
                return Err(error("extrusion gesture is stale"));
            }
            gesture.source.clone()
        };
        let front = match &source {
            ExtrusionSource::Hierarchical(hierarchy, symmetry) => {
                let (edited, front) = match (symmetry, faces.is_empty(), edges.is_empty()) {
                    (Some(symmetry), false, true) => (hierarchy.extrude_symmetric_faces(faces, displacement, symmetry).map_err(error)?, Vec::new()),
                    (Some(symmetry), true, false) => hierarchy.extrude_symmetric_edges(edges, displacement, symmetry).map_err(error)?,
                    (None, false, true) => (hierarchy.extrude_faces(faces, displacement).map_err(error)?, Vec::new()),
                    (None, true, false) => hierarchy.extend_edges(edges, displacement).map_err(error)?,
                    _ => return Err(error("select faces or boundary edges to extrude")),
                };
                self.adopt_hierarchy(edited, checkpoint)?;
                front
            }
            ExtrusionSource::Base(original) => {
                let (cage, renumbered) = if !faces.is_empty() && edges.is_empty() {
                    original.extrude_faces_with_map(faces, displacement).map(|(cage, map)| (cage, Some(map)))
                } else if faces.is_empty() && !edges.is_empty() {
                    original.extrude_edges(edges, displacement).map(|cage| (cage, None))
                } else {
                    return Err(error("select faces or boundary edges to extrude"));
                }
                .map_err(error)?;
                if cage.faces.len() <= original.faces.len() {
                    return Err(error("extrusion needs a region with a boundary"));
                }
                let surface = cage.surface(self.levels).map_err(error)?;
                let front = if faces.is_empty() {
                    cage.faces
                        .iter()
                        .skip(original.faces.len())
                        .filter_map(|wall| {
                            let (&a, &b) = wall.get(2).zip(wall.get(3))?;
                            Some([a.min(b), a.max(b)])
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                // The first frame renumbers the source. Later frames keep the numbers of the first: the stale
                // check above holds the faces, and the map depends only on the topology, not on the drag.
                let renumbered = renumbered.filter(|_| checkpoint);
                let frozen = self.kept_frozen(&cage, None, self.symmetry.as_ref(), renumbered.as_ref())?;
                if checkpoint {
                    self.checkpoint();
                }
                self.freeze_pipe();
                self.cage = cage;
                self.frozen = frozen;
                self.logical = self.cage.clone();
                self.install_surface(surface);
                self.response = None;
                self.redo.clear();
                self.revision = self.revision.wrapping_add(1);
                front
            }
        };
        self.extrusion = Some(ExtrusionGesture {
            source,
            match_source: None,
            surface_source: None,
            faces: faces.to_vec(),
            edges: edges.to_vec(),
            front,
            revision: self.revision,
        });
        Ok(())
    }
    /// A complete topology edit with no subsequent gesture updates.
    pub(crate) fn extrude_once(&mut self, faces: &[usize], edges: &[[usize; 2]], displacement: Vec3) -> Result<()> {
        self.extrude_drag(faces, edges, displacement, true)?;
        self.extrusion = None;
        Ok(())
    }
    /// Logical edges translated by the current edge extrusion gesture.
    pub fn extruded_edges(&self) -> &[[usize; 2]] {
        self.extrusion.as_ref().filter(|gesture| gesture.revision == self.revision).map_or(&[], |gesture| &gesture.front)
    }
    pub fn delete_logical_faces(&mut self, faces: &[usize]) -> Result<()> {
        self.delete_logical_faces_at_tolerance(faces, 0.01)
    }
    pub(crate) fn delete_logical_faces_at_tolerance(&mut self, faces: &[usize], tolerance: f64) -> Result<()> {
        let h = self.hierarchy.clone().map_or_else(|| solidcraft_feature_forms::hierarchy::Hierarchy::new(self.cage.clone()), Ok).map_err(error)?;
        let deleting_cap = faces.iter().any(|&id| h.is_quad_cap_face(id));
        let next = h.delete_faces(faces).map_err(error)?;
        if !deleting_cap {
            return self.adopt_hierarchy(next, true);
        }
        let owners: BTreeSet<_> =
            next.layout().map_err(error)?.faces.into_iter().enumerate().filter_map(|(id, face)| (!face.is_empty()).then_some(id)).collect();
        let mut candidate = self.definition();
        candidate.hierarchy = Some(next);
        let (body, report) = crate::doc::forms::convert(&candidate, tolerance)?;
        if report.solid || !body.is_surface() || report.patch_roots.iter().copied().collect::<BTreeSet<_>>() != owners {
            return Err(error("removing the quad cap did not leave the expected open Form skin"));
        }
        let validity = crate::doc::kernel::validity(&body);
        if !validity.ok() {
            return Err(error(format!("the uncapped Form failed native validation: {validity:?}")));
        }
        let next = candidate.hierarchy.take().ok_or_else(|| error("missing uncapped Form source"))?;
        self.adopt_hierarchy(next, true)
    }
    /// Delete Edges on a refined Form, with the rules of `Hierarchy::delete_edges`.
    pub fn delete_logical_edges(&mut self, edges: &[[usize; 2]], points: &[usize]) -> Result<()> {
        let h = self.hierarchy.as_ref().ok_or_else(|| error("missing refined Form"))?;
        self.adopt_hierarchy(h.delete_edges(edges, points).map_err(error)?, true)
    }
    pub fn dissolve_logical_edges(&mut self, edges: &[[usize; 2]]) -> Result<()> {
        let h = self.hierarchy.clone().map_or_else(|| solidcraft_feature_forms::hierarchy::Hierarchy::new(self.cage.clone()), Ok).map_err(error)?;
        self.adopt_hierarchy(h.dissolve_edges(edges).map_err(error)?, true)
    }
    pub(crate) fn collapse_boundary(&mut self, vertices: [usize; 2], tolerance: f64) -> Result<()> {
        if !self.parts.is_empty() || self.consumed_features().next().is_some() {
            return Err(error("finish the staged Form bodies before Collapse"));
        }
        let candidate = crate::doc::forms::author_boundary_collapse(&self.definition(), vertices, tolerance)?;
        let hierarchy = candidate.hierarchy.ok_or_else(|| error("missing qualified Collapse hierarchy"))?;
        self.adopt_hierarchy(hierarchy, true)
    }

    fn adopt_hierarchy(&mut self, h: solidcraft_feature_forms::hierarchy::Hierarchy, checkpoint: bool) -> Result<()> {
        if self.profile.is_some() {
            return Err(error("Form Surface keeps its original regular guide grid"));
        }
        let cage = h.evaluate().map_err(error)?;
        let symmetry = self.symmetry.as_ref().map(|s| s.rederive(&cage)).transpose().map_err(error)?;
        let levels = cage.preview_level(self.levels).map_err(error)?;
        let (surface, logical) = self.edited_preview(&cage, Some(&h), levels)?;
        if let Some(symmetry) = &symmetry {
            symmetry.validate_reflection(&cage).map_err(error)?;
            symmetry::validate_layout(&logical, Some(&h), symmetry)?;
        }
        let frozen = self.kept_frozen(&cage, Some(&h), symmetry.as_ref(), None)?;
        if checkpoint {
            self.checkpoint();
        }
        self.freeze_pipe();
        self.cage = cage;
        self.symmetry = symmetry;
        self.frozen = frozen;
        self.logical = logical;
        self.hierarchy = Some(h);
        self.match_report = None;
        self.install_surface(surface);
        self.levels = levels;
        self.response = None;
        self.extrusion = None;
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
    fn snapshot(&self) -> Arc<Snapshot> {
        Arc::new(Snapshot {
            repair: self.repair.clone(),
            imported: self.imported.clone(),
            pipe_segments: self.pipe_segments.clone(),
            pipe: self.pipe.clone(),
            profile: self.profile.clone(),
            report: self.match_report.clone(),
            matching: self.matching.clone(),
            parts: self.parts.clone(),
            consumed: self.consumed.clone(),
            next_part: self.next_part,
            placement: self.placement.clone(),
            cage: self.cage.clone(),
            levels: self.levels,
            parameters: self.parameters.clone(),
            symmetry: self.symmetry.clone(),
            hierarchy: self.hierarchy.clone(),
            finish_operation: None,
            frozen: self.frozen.clone(),
            driven: self.driven.clone(),
        })
    }
    fn set_local(&mut self, indices: &[usize], positions: &[[f64; 3]], checkpoint: bool) -> Result<()> {
        if self.hierarchy.is_some() {
            return self.set_hierarchical(indices, positions, checkpoint, Placed::Controls);
        }
        if indices.is_empty() || indices.len() != positions.len() || indices.len() > self.cage.points.len() {
            return Err(EngineError::Other("select matching vertices and positions".into()));
        }
        let mut cage = self.cage.clone();
        let mut targets = std::collections::BTreeMap::new();
        let mut unique = std::collections::BTreeSet::new();
        let locked = self.profile.as_ref().map(|p| p.boundary()).unwrap_or_default();
        for (&i, p) in indices.iter().zip(positions) {
            if !unique.insert(i) {
                return Err(EngineError::Other("duplicate control vertex".into()));
            }
            cage.point(i).map_err(error)?;
            let point = Vec3::new(p[0], p[1], p[2]);
            if !point.is_finite() || point.len() > 100_000.0 {
                return Err(error("invalid Form guide position"));
            }
            if !locked.contains(&i) {
                targets.insert(i, point);
            }
        }
        if let Some(symmetry) = &self.symmetry {
            symmetry.constrain(&cage, &mut targets).map_err(error)?;
        }
        for (i, p) in targets {
            *cage.points.get_mut(i).ok_or_else(|| error("invalid mirrored control"))? = p;
        }
        if cage == self.cage {
            return Ok(());
        }
        self.check_frozen(&cage, None, None)?;
        let surface = self.edited_preview(&cage, None, self.levels)?.0;
        if checkpoint {
            self.checkpoint();
        }
        self.freeze_pipe();
        self.cage = cage;
        self.logical = self.cage.clone();
        self.match_report = None;
        self.install_surface(surface);
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
    fn checkpoint(&mut self) {
        if self.undo.len() >= 64 {
            self.undo.remove(0);
        }
        self.undo.push(self.snapshot());
    }
    fn freeze_pipe(&mut self) {
        if let Some(pipe) = &mut self.pipe {
            pipe.follow_path = false;
        }
    }
    pub fn quality(&mut self, levels: usize) -> Result<()> {
        if levels == self.levels {
            return Ok(());
        }
        let (surface, logical) = Self::preview(&self.cage, self.hierarchy.as_ref(), self.matching.as_deref(), self.profile.as_deref(), levels)?;
        self.checkpoint();
        self.redo.clear();
        self.levels = levels;
        self.install_surface(surface);
        self.logical = logical;
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }

    /// Move evaluated surface vertices to the requested positions while holding other controls
    /// fixed. The inverse subdivision response keeps the picked surface under the dragger.
    fn set_surface_local(&mut self, indices: &[usize], positions: &[[f64; 3]], checkpoint: bool) -> Result<()> {
        if self.profile.is_some() {
            return self.set_local(indices, positions, checkpoint);
        }
        if self.hierarchy.is_some() {
            return self.set_hierarchical(indices, positions, checkpoint, Placed::Surface);
        }
        if indices.len() != positions.len() {
            return Err(error("select matching vertices and positions"));
        }
        if let Some(symmetry) = &self.symmetry {
            let mut targets = std::collections::BTreeMap::new();
            for (&i, p) in indices.iter().zip(positions) {
                if targets.insert(i, Vec3::new(p[0], p[1], p[2])).is_some() {
                    return Err(error("duplicate surface vertex"));
                }
            }
            symmetry.constrain(&self.cage, &mut targets).map_err(error)?;
            let ids: Vec<_> = targets.keys().copied().collect();
            let positions: Vec<_> = targets.values().map(|p| [p.x, p.y, p.z]).collect();
            return self.set_surface_unconstrained(&ids, &positions, checkpoint);
        }
        self.set_surface_unconstrained(indices, positions, checkpoint)
    }
    // Bound evaluator work from authored topology, independently of cached
    // viewport triangles (which can have different trimming or display quality).
    fn surface_solve_cost(&self, targets: usize) -> usize {
        let faces = &self.cage.faces;
        let samples = if self.levels == 0 {
            faces.iter().fold(0_usize, |sum, face| sum.saturating_add(face.len().saturating_sub(2)))
        } else {
            let growth = u32::try_from(self.levels - 1).ok().and_then(|level| 4_usize.checked_pow(level)).unwrap_or(usize::MAX);
            faces.iter().fold(0_usize, |sum, face| sum.saturating_add(face.len())).saturating_mul(growth).saturating_mul(2)
        };
        targets.saturating_mul(samples)
    }
    fn set_surface_unconstrained(&mut self, indices: &[usize], positions: &[[f64; 3]], checkpoint: bool) -> Result<()> {
        if self.surface_solve_cost(indices.len()) > 4_000_000 {
            return Err(error("surface solve budget exceeded; lower preview subdivision or select fewer elements"));
        }
        if indices.is_empty() || indices.len() != positions.len() || indices.len() > 256 {
            return Err(error("surface edits require 1..256 matching vertices and positions"));
        }
        let unique: std::collections::BTreeSet<_> = indices.iter().copied().collect();
        if unique.len() != indices.len() || indices.iter().any(|&i| i >= self.cage.points.len()) {
            return Err(error("surface selection contains duplicate or invalid vertices"));
        }
        let cached = self.response.as_ref().is_some_and(|response| response.matches(indices, self.levels, ResponseSpace::BaseSurface));
        if !cached {
            let mut matrix = vec![vec![0.0; indices.len()]; indices.len()];
            for (column, &control) in indices.iter().enumerate() {
                let mut basis = self.cage.clone();
                basis.points.fill(Vec3::ZERO);
                basis.points.get_mut(control).ok_or_else(|| error("invalid surface control"))?.x = 1.0;
                let evaluated =
                    solidcraft_feature_forms::matching::evaluated_vertices(&basis, self.matching.as_ref().map_or(0, |m| m.config.order), self.levels)
                        .map_err(error)?;
                for (row, &vertex) in indices.iter().enumerate() {
                    let coefficient = evaluated.get(vertex).ok_or_else(|| error("invalid response vertex"))?.x;
                    *matrix.get_mut(row).and_then(|r| r.get_mut(column)).ok_or_else(|| error("invalid response matrix"))? = coefficient;
                }
            }
            self.response = Some(Arc::new(ResponseCache {
                vertices: indices.to_vec(),
                requested: indices.len(),
                levels: self.levels,
                space: ResponseSpace::BaseSurface,
                matrix,
            }));
        }
        let matrix = &self.response.as_ref().ok_or_else(|| error("missing surface response"))?.matrix;
        let mut rhs = Vec::with_capacity(indices.len());
        for (&i, p) in indices.iter().zip(positions) {
            let target = Vec3::new(p[0], p[1], p[2]);
            if !target.is_finite() {
                return Err(error("surface positions must be finite"));
            }
            rhs.push(target - *self.local_vertices.get(i).ok_or_else(|| error("invalid evaluated vertex"))?);
        }
        let delta = solve_response(matrix, rhs)?;
        let points = indices
            .iter()
            .zip(delta)
            .map(|(&i, d)| {
                let p = self.cage.point(i).map_err(error)? + d;
                Ok([p.x, p.y, p.z])
            })
            .collect::<Result<Vec<_>>>()?;
        self.set_local(indices, &points, checkpoint)
    }
    /// The evaluated points of the last surface edit, and how much of each one's own move their
    /// controls take (a row a control); `None` where the points cannot move one by one.
    pub(crate) fn surface_inverse(&self) -> Option<(&[usize], Vec<Vec<f64>>)> {
        let response = self.response.as_deref().filter(|r| r.space == ResponseSpace::BaseSurface && r.levels == self.levels)?;
        let n = response.vertices.len();
        let mut inverse = vec![Vec::with_capacity(n + 2); n];
        // Three points at a time, one along each axis.
        for first in (0..n).step_by(3) {
            let one = |i: usize, axis: usize| f64::from(u8::from(i == first + axis));
            let alone = (0..n).map(|i| Vec3::new(one(i, 0), one(i, 1), one(i, 2))).collect();
            for (row, taken) in inverse.iter_mut().zip(solve_response(&response.matrix, alone).ok()?) {
                row.extend([taken.x, taken.y, taken.z]);
            }
        }
        Some((&response.vertices, inverse))
    }
    /// Takes over the response of another state of the same Form, so that placing the same points
    /// again need not make it again. An edit of other points makes its own.
    pub(crate) fn share_surface_response(&mut self, other: &Self) {
        if self.levels == other.levels && self.cage.faces == other.cage.faces {
            self.response.clone_from(&other.response);
        }
    }
    fn set_hierarchical(&mut self, indices: &[usize], positions: &[[f64; 3]], checkpoint: bool, placed: Placed) -> Result<()> {
        let surface = placed != Placed::Controls;
        if indices.len() != positions.len() || indices.is_empty() || indices.len() > 256 {
            return Err(error("select at most256 matching hierarchical targets"));
        }
        if indices.iter().any(|&id| id >= self.cage.points.len()) {
            return self.set_trim_rim(indices, positions, checkpoint, surface);
        }
        let mut targets: std::collections::BTreeMap<_, _> =
            indices.iter().copied().zip(positions.iter().map(|p| Vec3::new(p[0], p[1], p[2]))).collect();
        if targets.len() != indices.len() {
            return Err(error("duplicate hierarchical selection"));
        }
        if let Some(symmetry) = &self.symmetry {
            symmetry.constrain(&self.cage, &mut targets).map_err(error)?;
        }
        let selected: Vec<_> = targets.keys().copied().collect();
        let positions: Vec<_> = targets.values().map(|p| [p.x, p.y, p.z]).collect();
        let indices = selected.as_slice();
        if indices.is_empty() || indices.len() > 256 || indices.len() != positions.len() || self.surface_solve_cost(indices.len()) > 4_000_000 {
            return Err(error("hierarchical edit exceeds the bounded surface solve budget"));
        }
        let unique: std::collections::BTreeSet<_> = indices.iter().copied().collect();
        if unique.len() != indices.len() {
            return Err(error("duplicate hierarchical selection"));
        }
        let mut h = self.hierarchy.clone().ok_or_else(|| error("missing hierarchy"))?;
        let order = self.matching.as_ref().map_or(Ok(0), |m| m.evaluation_order(&self.cage, Some(&h)))?;
        let source: &[Vec3] = if surface { &self.local_vertices } else { &self.cage.points };
        let mut rhs = Vec::with_capacity(indices.len());
        for (&vertex, p) in indices.iter().zip(&positions) {
            let target = Vec3::new(p[0], p[1], p[2]);
            if !target.is_finite() {
                return Err(error("hierarchical targets must be finite"));
            }
            rhs.push(target - *source.get(vertex).ok_or_else(|| error("invalid hierarchical target"))?);
        }
        if rhs.iter().all(|v| v.len() < 1e-12) {
            return Ok(());
        }
        let space = match placed {
            Placed::Controls => ResponseSpace::HierarchicalControl,
            Placed::Surface => ResponseSpace::HierarchicalSurface(order),
            Placed::SurfaceAlone => ResponseSpace::HierarchicalThrough(order),
        };
        let response = match &self.response {
            Some(response) if response.matches(indices, self.levels, space) => response.clone(),
            // Frozen controls that the moved ones would carry along join the solve, held in place.
            _ => Arc::new(self.held_response(&h, indices, space)?),
        };
        rhs.resize(response.vertices.len(), Vec3::ZERO);
        let deltas = solve_response(&response.matrix, rhs)?;
        h.add_deltas(&response.vertices, &deltas).map_err(error)?;
        if placed == Placed::SurfaceAlone {
            // What the moved controls carried along goes back, as the response reckoned.
            let kept = interpolate::left_in_place(&h, indices);
            h = self.put_back(h, &kept)?;
        }
        self.adopt_hierarchy(h, checkpoint)?;
        // Only detail coefficients changed. Structural edits and history restores
        // clear this cache through their ordinary adoption paths.
        self.response = Some(response);
        Ok(())
    }
    fn set_trim_rim(&mut self, indices: &[usize], positions: &[[f64; 3]], checkpoint: bool, surface: bool) -> Result<()> {
        let h = self.hierarchy.as_ref().filter(|h| h.has_trim_wall()).ok_or_else(|| error("missing derived trim wall"))?;
        let first = self.cage.points.len();
        if indices.len() > 2 || indices.iter().any(|&i| i < first || i > first + 1) || (indices.len() == 2 && indices[0] == indices[1]) {
            return Err(error("select only distinct trim wall rim controls to translate the wall"));
        }
        let source: &[Vec3] = if surface { &self.local_vertices } else { &self.logical.points };
        let mut deltas = indices.iter().zip(positions).map(|(&i, p)| {
            let old = source.get(i).ok_or_else(|| error("missing trim rim control"))?;
            let delta = Vec3::new(p[0], p[1], p[2]) - *old;
            delta.is_finite().then_some(delta).ok_or_else(|| error("trim wall rim targets must be finite"))
        });
        let delta = deltas.next().ok_or_else(|| error("select a trim wall rim control"))??;
        if let Some(other) = deltas.next()
            && other?.dist(delta) > 1e-8
        {
            return Err(error("trim wall rim controls translate together"));
        }
        if delta.len() < 1e-12 {
            return Ok(());
        }
        self.adopt_hierarchy(h.move_trim_rim(delta).map_err(error)?, checkpoint)
    }
    pub fn selectable_control(&self, id: usize) -> bool {
        crate::doc::forms::editable_control(self.hierarchy.as_ref(), id)
            || self.hierarchy.as_ref().is_some_and(|h| {
                !h.is_retired_collapse_control(id) && h.has_trim_wall() && id >= self.cage.points.len() && id < self.logical.points.len()
            })
    }
    /// The points a whole-Form tool (Smooth, Interpolate) works on: `vertices`, or every point of
    /// a face that can be edited when none is given. A point that is none of this Form's, or
    /// that is given twice, is refused.
    pub fn editable_points(&self, vertices: &[usize]) -> Result<BTreeSet<usize>> {
        let editable = |id: usize| id < self.logical.points.len() && self.selectable_control(id);
        let mut points = BTreeSet::new();
        if vertices.is_empty() {
            points.extend(self.logical.faces.iter().flatten().copied().filter(|&id| editable(id)));
        }
        for &id in vertices {
            if !editable(id) || !points.insert(id) {
                return Err(error(format!("point {id} is not a point of this Form, or is listed twice")));
            }
        }
        Ok(points)
    }
    pub fn history(&mut self, redo: bool) -> Result<()> {
        let snap = if redo { self.redo.last() } else { self.undo.last() }
            .cloned()
            .ok_or_else(|| EngineError::Other("no Forms history in that direction".into()))?;
        let (surface, logical) = Self::preview(&snap.cage, snap.hierarchy.as_ref(), snap.matching.as_deref(), snap.profile.as_deref(), snap.levels)?;
        let mut current = self.snapshot();
        if snap.finish_operation.is_some() {
            // The other direction brings back the operation this state has now.
            Arc::make_mut(&mut current).finish_operation = Some(self.finish_options.operation.clone());
        }
        if redo {
            self.redo.pop();
            self.undo.push(current);
        } else {
            self.undo.pop();
            self.redo.push(current);
        }
        let snap = Arc::unwrap_or_clone(snap);
        self.repair = snap.repair;
        self.repair_context = None;
        self.cage = snap.cage;
        self.imported = snap.imported;
        self.pipe = snap.pipe;
        self.pipe_segments = snap.pipe_segments;
        self.profile = snap.profile;
        self.matching = snap.matching;
        self.match_report = snap.report;
        self.parts = snap.parts;
        self.consumed = snap.consumed;
        self.next_part = snap.next_part;
        self.placement = snap.placement;
        self.logical = logical;
        self.hierarchy = snap.hierarchy;
        self.parameters = snap.parameters;
        self.symmetry = snap.symmetry;
        self.frozen = snap.frozen;
        self.driven = snap.driven;
        self.response = None;
        self.levels = snap.levels;
        self.install_surface(surface);
        self.revision = self.revision.wrapping_add(1);
        if let Some(operation) = snap.finish_operation
            && operation != self.finish_options.operation
        {
            self.finish_options.operation = operation;
            self.finish_revision = self.finish_revision.wrapping_add(1);
        }
        Ok(())
    }
    /// Constant-time source-stack availability as (Undo, Redo).
    /// Active tool restrictions are enforced separately by the commands.
    pub fn history_available(&self) -> (bool, bool) {
        (!self.undo.is_empty(), !self.redo.is_empty())
    }
    pub fn inspect(&self) -> Value {
        json!({"active":true,"repair":self.repair,"placement":self.placement,"tool_preview":self.tool_original.is_some(),"points":self.control_positions().iter().map(|p| [p.x,p.y,p.z]).collect::<Vec<_>>(),"faces":self.logical.faces,"parameters":self.parameters,"editing_feature":self.editing_feature,
            "finish_options":self.finish_options,"isolated":self.isolated,
            "parts":self.parts.iter().map(|(id,p)|json!({"id":id,"name":p.name,"point_count":p.definition.cage.points.len(),"face_count":p.definition.cage.faces.len(),"placement":p.definition.placement})).collect::<Vec<_>>(),
            "consumed_features":self.consumed.keys().copied().collect::<Vec<_>>(),
            "imported":self.imported,"hierarchy":self.hierarchy,"pipe":self.pipe,"pipe_segments":self.pipe_segments,"profile":self.profile,"matching":self.matching,"match_report":self.match_report,
            "edge_creases":self.cage.edge_creases,"vertex_creases":self.cage.vertex_creases,
            "symmetry":self.symmetry.as_ref().and_then(|s|s.own_plane()),"frozen":self.frozen,"result":self.result.map(|r| r.name()),
            "symmetry_plane":self.symmetry_plane().map(|(origin,normal)|json!({"origin":[origin.x,origin.y,origin.z],"normal":[normal.x,normal.y,normal.z]})),
            "symmetry_axis":self.symmetry_axis().map(|(origin,dir,sectors)|json!({"origin":[origin.x,origin.y,origin.z],"dir":[dir.x,dir.y,dir.z],"sectors":sectors})),
            "levels":self.levels,"triangles":self.surface.mesh.triangles.len(),"undo":self.undo.len(),"redo":self.redo.len(),"revision":self.revision})
    }
    pub fn set_symmetry(&mut self, axis: Option<usize>) -> Result<()> {
        if axis.is_some() && self.hierarchy.as_ref().is_some_and(|h| h.has_quad_cap()) {
            return Err(error("symmetry on a Form with a derived cap is not supported yet"));
        }
        if axis.is_some() && self.hierarchy.as_ref().is_some_and(|h| h.has_trim_wall()) {
            return Err(error("remove the derived trim wall before enabling symmetry"));
        }
        if self.profile.is_some() && axis.is_some() {
            return Err(error("Form Surface keeps its fixed source boundary"));
        }
        let symmetry = axis.map(|axis| solidcraft_feature_forms::symmetry::Symmetry::new(&self.cage, axis)).transpose().map_err(error)?;
        if let Some(symmetry) = &symmetry {
            self.validate_logical_symmetry(symmetry)?;
            symmetry.validate_reflection(&self.cage).map_err(error)?;
        }
        if symmetry != self.symmetry {
            self.checkpoint();
            self.freeze_pipe();
            self.frozen = crate::doc::forms::frozen_closure(std::mem::take(&mut self.frozen), symmetry.as_ref());
            self.symmetry = symmetry;
            self.redo.clear();
            self.response = None;
            self.revision = self.revision.wrapping_add(1);
        }
        Ok(())
    }
    pub(crate) fn same_authoring_source(&self, other: &Self) -> bool {
        self.repair == other.repair
            && self.draft_identity == other.draft_identity
            && self.revision == other.revision
            && self.finish_options == other.finish_options
            && self.levels == other.levels
            && self.editing_feature == other.editing_feature
            && self.tool_original.is_some() == other.tool_original.is_some()
            && self.cage == other.cage
            && self.placement == other.placement
            && self.parts == other.parts
            && self.consumed == other.consumed
            && self.authoring_component == other.authoring_component
            && self.authoring_path == other.authoring_path
            && self.parameters == other.parameters
            && self.symmetry == other.symmetry
            && self.frozen == other.frozen
            && self.result == other.result
            && self.hierarchy == other.hierarchy
            && self.matching == other.matching
            && self.profile == other.profile
            && self.imported == other.imported
            && self.pipe == other.pipe
    }
    pub fn has_tool_preview(&self) -> bool {
        self.tool_original.is_some()
    }

    /// Sets what Finish makes. The fitted CAD changes with it, so previews are made again.
    pub fn set_result(&mut self, result: Option<crate::doc::forms::FormResult>) {
        if result != self.result {
            self.result = result;
            self.revision = self.revision.wrapping_add(1);
        }
    }
    /// The staged Finish options with what Finish makes, as `form.prototype.finish_options` answers.
    pub fn finish_options_reply(&self) -> crate::schema::forms_prototype::FinishOptions {
        crate::schema::forms_prototype::FinishOptions { result: self.result.map(Into::into), ..self.finish_options.clone() }
    }
    pub(crate) fn update_finish_options(&mut self, update: crate::schema::forms_prototype::FinishOptions) {
        if let Some(result) = update.result {
            self.set_result(Some(result.into()));
        }
        let next = crate::schema::forms_prototype::FinishOptions {
            tolerance: update.tolerance.or_else(|| self.finish_options.tolerance.clone()),
            operation: update.operation.or_else(|| self.finish_options.operation.clone()),
            result: None,
        };
        if next != self.finish_options {
            self.finish_options = next;
            self.finish_revision = self.finish_revision.wrapping_add(1);
        }
    }
}

/// The CAD fit tolerance a Form is finished and checked at when neither the call, the staged Finish
/// options nor the saved feature names one: the default of the app's Forms CAD tolerance
/// preference (`forms_cad_tolerance`), so a script, an agent and the Finish button fit alike.
pub const DEFAULT_FINISH_TOLERANCE_MM: f64 = 0.05;
/// [`DEFAULT_FINISH_TOLERANCE_MM`] as the expression a saved Form keeps.
pub(crate) const DEFAULT_FINISH_TOLERANCE: &str = "0.05 mm";

fn validate_tolerance_text(text: &str) -> Result<&str> {
    if text.len() > 1024 || text.contains('\0') || text.trim().is_empty() {
        return Err(error("invalid Form CAD tolerance expression"));
    }
    Ok(text.trim())
}

pub(crate) fn finish_tolerance(session: &crate::Session, text: &str) -> Result<f64> {
    let text = validate_tolerance_text(text)?;
    text.parse::<f64>()
        .ok()
        .or_else(|| session.doc.eval(text, crate::doc::expr::Kind::Length).ok())
        .filter(|value| (1e-6..=1.0).contains(value))
        .ok_or_else(|| error("Form CAD tolerance must be between 0.000001 and 1 mm"))
}

/// Check the durable source without evaluating expressions against parameters
/// that may have changed since the Form was last edited.
pub(crate) fn checked_finish_options(
    mut options: crate::schema::forms_prototype::FinishOptions,
) -> Result<crate::schema::forms_prototype::FinishOptions> {
    if let Some(tolerance) = &options.tolerance {
        validate_tolerance_text(tolerance)?;
    }
    if let Some(operation) = &options.operation {
        use crate::doc::Operation;
        let operation = match (operation.len() <= 32).then(|| Operation::parse(operation)).flatten() {
            Some(Operation::NewBody) if Operation::names_new_component(operation) => "new_component",
            Some(Operation::NewBody) => "new",
            Some(Operation::Join) => "join",
            Some(Operation::Cut) => "cut",
            Some(Operation::Intersect) => "intersect",
            None => return Err(error("unknown Form operation")),
        };
        options.operation = Some(operation.into());
    }
    Ok(options)
}

/// Derived exact curves for an insertion marker, prepared on a worker. The
/// original Match is recomputed before extracting its saved-basis curves.
///
/// Worked out on the design's own kernel, also on a thread of its own.
pub fn insertion_curves(session: &crate::Session, tolerance: f64, edges: &[[usize; 2]]) -> Result<Vec<crate::doc::forms::EdgeCurve>> {
    session.doc.runs_on.run(|| insertion_curves_on_its_kernel(session, tolerance, edges))
}

fn insertion_curves_on_its_kernel(session: &crate::Session, tolerance: f64, edges: &[[usize; 2]]) -> Result<Vec<crate::doc::forms::EdgeCurve>> {
    let form = session.forms_prototype.as_ref().ok_or_else(|| error("no Form is being edited"))?;
    let mut source = form.definition();
    if let Some(matching) = &source.matching {
        let before = form.editing_feature.map_or_else(|| session.model.state(), |id| session.model.state_before(id));
        let mut document = std::borrow::Cow::Borrowed(session.doc.as_ref());
        if !session.pending_moves.is_empty() {
            for occurrence in &mut document.to_mut().occurrences {
                if let Some(matrix) = session.pending_moves.get(&occurrence.id) {
                    occurrence.transform = *matrix;
                }
            }
        }
        let state = crate::doc::world_state(&document, &before)?;
        source = matching.recompute(&source, &state, tolerance)?.0;
    }
    let all;
    let edges = if edges.is_empty() {
        let layout = source.hierarchy.as_ref().map(|h| h.layout()).transpose().map_err(error)?;
        let faces = layout.as_ref().map_or(source.cage.faces.as_slice(), |layout| layout.faces.as_slice());
        let mut unique = std::collections::BTreeSet::new();
        for face in faces {
            for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)).take(face.len()) {
                unique.insert([a.min(b), a.max(b)]);
            }
        }
        all = unique.into_iter().collect::<Vec<_>>();
        all.as_slice()
    } else {
        edges
    };
    crate::doc::forms::edge_curves(&source, tolerance, edges).map_err(Into::into)
}

fn solve_response(matrix: &[Vec<f64>], rhs: Vec<Vec3>) -> Result<Vec<Vec3>> {
    let n = rhs.len();
    if n == 0 || matrix.len() != n || matrix.iter().any(|r| r.len() != n) {
        return Err(error("invalid surface response dimensions"));
    }
    let mut a = matrix.to_vec();
    let mut b = rhs.clone();
    let mut pivots = Vec::new();
    for column in 0..n {
        let row = pivots.len();
        if row == n {
            break;
        }
        let pivot = (row..n).max_by(|&i, &j| a[i][column].abs().total_cmp(&a[j][column].abs())).ok_or_else(|| error("missing surface pivot"))?;
        let diagonal = a[pivot][column];
        if !diagonal.is_finite() {
            return Err(error("nonfinite surface response"));
        }
        if diagonal.abs() < 1e-12 {
            continue;
        }
        a.swap(row, pivot);
        b.swap(row, pivot);
        for value in &mut a[row] {
            *value /= diagonal;
        }
        b[row] = b[row] / diagonal;
        let source = a[row].clone();
        let value = b[row];
        for i in 0..n {
            if i != row {
                let factor = a[i][column];
                for (v, &s) in a[i].iter_mut().zip(&source) {
                    *v -= factor * s;
                }
                b[i] -= value * factor;
            }
        }
        pivots.push(column);
    }
    let scale = rhs.iter().map(|v| v.len()).fold(1.0_f64, f64::max);
    if b.iter().skip(pivots.len()).any(|v| v.len() > 1e-9 * scale) {
        return Err(error("requested surface positions conflict with the subdivision constraints"));
    }
    let mut out = vec![Vec3::ZERO; n];
    for (row, &column) in pivots.iter().enumerate() {
        out[column] = b[row];
    }
    // Some complete limit stencils have genuine null modes (for example the cube's
    // alternating corner mode). Keep the minimum-norm compatible control displacement.
    let free: Vec<_> = (0..n).filter(|c| !pivots.contains(c)).collect();
    if !free.is_empty() {
        let nulls: Vec<Vec<f64>> = free
            .into_iter()
            .map(|column| {
                let mut z = vec![0.0; n];
                z[column] = 1.0;
                for (row, &pivot) in pivots.iter().enumerate() {
                    z[pivot] = -a[row][column];
                }
                z
            })
            .collect();
        let gram: Vec<Vec<f64>> = nulls.iter().map(|x| nulls.iter().map(|y| x.iter().zip(y).map(|(a, b)| a * b).sum()).collect()).collect();
        let projections: Vec<_> = nulls.iter().map(|z| out.iter().zip(z).fold(Vec3::ZERO, |v, (&p, &w)| v + p * w)).collect();
        let weights = solve_full(&gram, projections)?;
        for (z, weight) in nulls.iter().zip(weights) {
            for (p, &w) in out.iter_mut().zip(z) {
                *p -= weight * w;
            }
        }
    }
    for (row, wanted) in matrix.iter().zip(rhs) {
        let actual = row.iter().zip(&out).fold(Vec3::ZERO, |v, (&w, &p)| v + p * w);
        if !actual.is_finite() || actual.dist(wanted) > 1e-8 * scale {
            return Err(error("surface response could not meet its positional tolerance"));
        }
    }
    Ok(out)
}
fn solve_full(matrix: &[Vec<f64>], mut rhs: Vec<Vec3>) -> Result<Vec<Vec3>> {
    let mut a = matrix.to_vec();
    let n = rhs.len();
    for k in 0..n {
        let pivot = (k..n)
            .max_by(|&x, &y| {
                let v = |i: usize| a.get(i).and_then(|r| r.get(k)).copied().unwrap_or(0.0).abs();
                v(x).total_cmp(&v(y))
            })
            .ok_or_else(|| error("empty surface response"))?;
        a.swap(k, pivot);
        rhs.swap(k, pivot);
        let row = a.get(k).cloned().ok_or_else(|| error("invalid surface response"))?;
        let diagonal = *row.get(k).ok_or_else(|| error("invalid surface response"))?;
        if !diagonal.is_finite() || diagonal.abs() < 1e-12 {
            return Err(error("surface selection has no independent control response"));
        }
        let source = *rhs.get(k).ok_or_else(|| error("invalid surface response"))?;
        for i in k + 1..n {
            let r = a.get_mut(i).ok_or_else(|| error("invalid surface response"))?;
            let factor = *r.get(k).ok_or_else(|| error("invalid surface response"))? / diagonal;
            for j in k..n {
                *r.get_mut(j).ok_or_else(|| error("invalid surface response"))? -=
                    factor * row.get(j).copied().ok_or_else(|| error("invalid surface response"))?;
            }
            let value = rhs.get_mut(i).ok_or_else(|| error("invalid surface response"))?;
            *value -= source * factor;
        }
    }
    let mut out = vec![Vec3::ZERO; n];
    for i in (0..n).rev() {
        let row = a.get(i).ok_or_else(|| error("invalid surface response"))?;
        let mut b = *rhs.get(i).ok_or_else(|| error("invalid surface response"))?;
        for j in i + 1..n {
            b -= *out.get(j).ok_or_else(|| error("invalid surface response"))?
                * row.get(j).copied().ok_or_else(|| error("invalid surface response"))?;
        }
        let value = b / row.get(i).copied().ok_or_else(|| error("invalid surface response"))?;
        if !value.is_finite() {
            return Err(error("surface control response exceeded its bounds"));
        }
        *out.get_mut(i).ok_or_else(|| error("invalid surface response"))? = value;
    }
    Ok(out)
}
fn error(e: impl std::fmt::Display) -> EngineError {
    EngineError::Other(e.to_string())
}
fn inside_edges(records: &[InsertRecord]) -> Result<()> {
    if records.iter().any(|(_, fraction)| !fraction.is_finite() || !(1e-6..=1.0 - 1e-6).contains(fraction)) {
        return Err(error("insert positions must be inside their edges"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    fn bits(points: &[Vec3]) -> Vec<[u64; 3]> {
        points.iter().map(|p| [p.x, p.y, p.z].map(f64::to_bits)).collect()
    }
    /// The surface shown is bit for bit the one a full evaluation of the cage gives.
    fn check(s: &Session, step: &str) {
        let form = s.forms_prototype.as_ref().unwrap();
        let mut full = form.clone();
        full.plan = None;
        full.install_surface(Form::preview(&form.cage, form.hierarchy.as_ref(), None, None, form.levels).unwrap().0);
        let (shown, fresh) = (&form.surface, &full.surface);
        assert_eq!(bits(&form.local_vertices), bits(&full.local_vertices), "{step}");
        assert_eq!(bits(&shown.mesh.positions), bits(&fresh.mesh.positions), "{step}");
        assert_eq!(bits(&shown.mesh.normals), bits(&fresh.mesh.normals), "{step}");
        assert_eq!(shown.mesh.triangle_indices(), fresh.mesh.triangle_indices(), "{step}");
        assert_eq!(shown.mesh.tri_face, fresh.mesh.tri_face, "{step}");
        let curves = |surface: &SurfacePreview| surface.boundaries.iter().map(|(edge, path)| (*edge, bits(path))).collect::<Vec<_>>();
        assert_eq!(curves(shown), curves(fresh), "{step}");
        // The definition: refine the whole cage, then take each point's limit.
        let limit = form.cage.refined(form.levels).unwrap().limit_vertices().unwrap();
        assert_eq!(bits(form.local_vertices.get(..form.cage.points.len()).unwrap()), bits(&limit[..form.cage.points.len()]), "{step}");
    }
    /// Pull point 0 along `by`, by its control or by the surface.
    fn pull(s: &mut Session, surface: bool, by: f64) {
        let form = s.forms_prototype.as_ref().unwrap();
        let at = if surface { form.local_vertices[0] } else { form.cage.points[0] };
        let command = if surface { "form.prototype.set_surface_vertices" } else { "form.prototype.set_vertices" };
        s.execute(command, &json!({"vertices":[0],"positions":[[at.x + 0.3 * by, at.y - 0.7 * by, at.z + by]]})).unwrap();
    }
    fn crease(s: &mut Session, edge: usize, sharpness: f64) {
        let edge = s.forms_prototype.as_ref().unwrap().surface.boundaries[edge].0;
        s.execute("form.prototype.topology", &json!({"tool":"crease","edges":[edge],"distance":sharpness})).unwrap();
    }
    fn forms() -> Vec<(&'static str, Session)> {
        let form = |refined: bool, creased: bool, mirrored: bool| {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"box","segments":[2,2,2],"levels":2})).unwrap();
            if refined {
                let faces: Vec<_> = if mirrored { (0..s.forms_prototype.as_ref().unwrap().logical.faces.len()).collect() } else { vec![0] };
                s.execute("form.prototype.refine", &json!({"faces":faces,"counts":[2,2]})).unwrap();
            }
            if creased {
                crease(&mut s, 0, 2.5);
            }
            if mirrored {
                s.execute("form.prototype.symmetry", &json!({"axis":2})).unwrap();
            }
            s
        };
        vec![
            ("plain", form(false, false, false)),
            ("refined", form(true, false, false)),
            ("creased", form(false, true, false)),
            ("mirrored", form(false, false, true)),
            ("refined and creased", form(true, true, false)),
            ("refined and mirrored", form(true, false, true)),
        ]
    }

    /// Working out how a Form is connected was most of the time of each move of a drag.
    #[test]
    fn moves_keep_how_the_form_is_connected_and_a_crease_works_it_out_again() {
        let plan = |s: &Session| s.forms_prototype.as_ref().and_then(|form| form.plan.clone()).unwrap();
        for (_, mut s) in forms() {
            pull(&mut s, false, 0.5);
            let first = plan(&s);
            pull(&mut s, false, 0.5);
            pull(&mut s, true, 0.5);
            assert!(Arc::ptr_eq(&first, &plan(&s)));
            crease(&mut s, 1, 4.0);
            pull(&mut s, false, 0.5);
            assert!(!Arc::ptr_eq(&first, &plan(&s)));
        }
    }

    #[test]
    fn a_moved_form_is_shown_bit_for_bit_as_a_full_evaluation_shows_it() {
        for (name, mut s) in forms() {
            let mut step = 0;
            let mut check = |s: &Session, what: &str| {
                step += 1;
                check(s, &format!("{name}, step {step}, {what}"));
            };
            let history = |s: &mut Session, way: &str| s.execute(&format!("form.prototype.{way}"), &json!({})).map(|_| ()).unwrap();
            for surface in [false, true] {
                for by in [0.4, 1.1, -0.6] {
                    pull(&mut s, surface, by);
                    check(&s, "move");
                }
                history(&mut s, "undo");
                check(&s, "undo");
                history(&mut s, "undo");
                history(&mut s, "redo");
                check(&s, "redo");
                pull(&mut s, surface, 0.8);
                check(&s, "move after undo");
            }
            // A refinement between two moves, then taken back.
            let faces = &s.forms_prototype.as_ref().unwrap().logical.faces;
            let all: Vec<_> = (0..faces.len()).filter(|f| !faces[*f].is_empty()).collect();
            pull(&mut s, false, 0.5);
            s.execute("form.prototype.refine", &json!({"faces":all,"counts":[2,2]})).unwrap();
            check(&s, "refined between moves");
            for surface in [false, true] {
                pull(&mut s, surface, 0.5);
                check(&s, "move after refining");
            }
            for _ in 0..3 {
                history(&mut s, "undo");
                check(&s, "undo past the refinement");
            }
            pull(&mut s, false, -0.4);
            check(&s, "move after undoing it");
            // A drag that ends with other faces and points than it began with.
            let faces = &s.forms_prototype.as_ref().unwrap().logical.faces;
            let (count, face) = (faces.len(), faces.iter().rposition(|f| !f.is_empty()).unwrap());
            for (checkpoint, by) in [(true, 1.0), (false, 2.5), (false, 4.0)] {
                s.execute("form.prototype.extrude_drag", &json!({"faces":[face],"displacement":[by, 0.5, 0.0],"checkpoint":checkpoint})).unwrap();
                check(&s, "extrude drag");
            }
            assert!(s.forms_prototype.as_ref().unwrap().logical.faces.len() > count, "{name}");
            pull(&mut s, false, 0.7);
            check(&s, "move after the extrusion");
            history(&mut s, "undo");
            history(&mut s, "undo");
            check(&s, "the extrusion undone");
            pull(&mut s, true, 0.9);
            check(&s, "move on the old faces");
        }
    }
}
