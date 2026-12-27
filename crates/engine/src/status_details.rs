//! Retained diagnostics for the existing Continuity effect. Queries never evaluate geometry.
use schemars::JsonSchema;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContinuityVerdict {
    Smooth,
    CurvatureJump,
    Sharp,
    Gap,
}
impl From<crate::kernel::SeamVerdict> for ContinuityVerdict {
    fn from(value: crate::kernel::SeamVerdict) -> Self {
        match value {
            crate::kernel::SeamVerdict::Smooth => Self::Smooth,
            crate::kernel::SeamVerdict::CurvatureJump => Self::CurvatureJump,
            crate::kernel::SeamVerdict::Sharp => Self::Sharp,
            crate::kernel::SeamVerdict::Gap => Self::Gap,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ContinuityDetail {
    pub body: String,
    pub edge: usize,
    pub samples: usize,
    pub gap_tolerance_mm: f64,
    pub angle_tolerance_deg: f64,
    pub curvature_tolerance_per_mm: f64,
    pub gap_mm: f64,
    pub normal_angle_deg: f64,
    pub curvature_jump_per_mm: f64,
    pub length_mm: f64,
    pub verdict: ContinuityVerdict,
    pub gap_at: [f64; 3],
    pub gap_fraction: f64,
    pub normal_angle_at: [f64; 3],
    pub normal_angle_fraction: f64,
    pub curvature_jump_at: [f64; 3],
    pub curvature_jump_fraction: f64,
    pub skipped: usize,
    pub unmeasured: usize,
    /// The seam between two bodies this is (`inspect.continuity`'s `between`); absent for a seam
    /// inside `body`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub between: Option<ContinuityBetween>,
    /// True only while the exact evaluated geometry and occurrence placement still exist.
    pub current: bool,
    #[serde(skip)]
    pub(crate) geometry_key: Option<u64>,
    #[serde(skip)]
    pub(crate) feature: u64,
}

/// The other side of a seam between two bodies.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ContinuityBetween {
    /// The other body.
    pub body: String,
    /// Its edge along the seam.
    pub edge: usize,
    /// The part of each edge the seam runs over, as fractions of it: this body's, then the
    /// other's.
    pub edge_fractions: [[f64; 2]; 2],
    /// The measurement that found the seam.
    #[serde(flatten)]
    pub search: ContinuitySearch,
}

/// What a measurement between two bodies looked for.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ContinuitySearch {
    /// The distance within which edges of the two bodies were taken as one seam, mm.
    pub search_mm: f64,
    /// The two bodies, each with the open edges it was asked for (none: all of them).
    pub bodies: [ContinuitySide; 2],
}

/// One body of a measurement between two.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ContinuitySide {
    pub body: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<usize>,
    #[serde(skip)]
    pub(crate) geometry_key: Option<u64>,
    #[serde(skip)]
    pub(crate) feature: u64,
}

impl ContinuitySide {
    /// `body` as it is measured now, asked for `edges`.
    pub(crate) fn of(body: &crate::doc::ModelBody, edges: Vec<usize>) -> Self {
        Self { body: body.name.clone(), edges, geometry_key: body.geometry_key(), feature: body.feature }
    }
}

impl ContinuitySearch {
    /// Whether both bodies are still the ones measured, where they stood.
    fn current(&self, world: Option<&crate::doc::ModelState>) -> bool {
        self.bodies.iter().all(|side| current(world, &side.body, side.geometry_key, side.feature))
    }

    /// Whether this measured the same two bodies, whatever it was asked of them. Either order: a
    /// move in the timeline turns the design's order of two bodies round.
    pub fn same_bodies(&self, other: &Self) -> bool {
        let ([a, b], [c, d]) = (&self.bodies, &other.bodies);
        (a.body == c.body && b.body == d.body) || (a.body == d.body && b.body == c.body)
    }
}

/// Whether `world` still holds `body` as it was measured.
fn current(world: Option<&crate::doc::ModelState>, body: &str, geometry_key: Option<u64>, feature: u64) -> bool {
    world
        .and_then(|world| world.body(body))
        .is_some_and(|body| geometry_key.is_some() && body.geometry_key() == geometry_key && body.feature == feature)
}

/// A part of an open edge that no edge of the other body runs along: open, with its length. It has
/// no measures, and never counts as passed.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ContinuityOpenDetail {
    pub body: String,
    pub edge: usize,
    /// The part of the edge, as fractions of it.
    pub edge_fractions: [f64; 2],
    pub length_mm: f64,
    pub samples: usize,
    pub gap_tolerance_mm: f64,
    pub angle_tolerance_deg: f64,
    pub curvature_tolerance_per_mm: f64,
    #[serde(flatten)]
    pub search: ContinuitySearch,
    /// True only while both bodies still are as they were measured.
    pub current: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct StatusDetailItem {
    pub source: crate::status_items::StatusItem,
    pub has_details: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct StatusDetails {
    pub document_id: String,
    pub items: Vec<StatusDetailItem>,
    pub continuity: Vec<ContinuityDetail>,
    /// The open pieces beside the seams between two bodies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continuity_open: Vec<ContinuityOpenDetail>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

impl crate::Session {
    /// Cheap current-state lookup. A pending model evaluation or cold/stale assembly world
    /// is conservatively unavailable, even if the old state's geometry keys still match.
    pub fn continuity_details(&self) -> Vec<ContinuityDetail> {
        let world = if self.model.is_stale() { None } else { self.cached_world_state() };
        self.continuity
            .iter()
            .map(|seam| {
                let mut detail = seam.details.clone();
                detail.verdict = seam.verdict.into();
                detail.current = current(world.as_deref(), &seam.body, detail.geometry_key, detail.feature)
                    && detail.between.as_ref().is_none_or(|between| between.search.current(world.as_deref()));
                detail
            })
            .collect()
    }

    /// The open pieces shown, each as [`Session::continuity_details`] gives a seam.
    pub fn continuity_open_details(&self) -> Vec<ContinuityOpenDetail> {
        let world = if self.model.is_stale() { None } else { self.cached_world_state() };
        self.continuity_open
            .iter()
            .map(|piece| {
                let mut detail = piece.details.clone();
                detail.current = detail.search.current(world.as_deref());
                detail
            })
            .collect()
    }

    /// Whether Continuity Analysis shows anything: seams, or open pieces.
    pub fn continuity_shown(&self) -> bool {
        !(self.continuity.is_empty() && self.continuity_open.is_empty())
    }

    /// Take the seams and open pieces shown away.
    pub(crate) fn clear_continuity(&mut self) {
        self.continuity.clear();
        self.continuity_open.clear();
    }

    /// Validate again at activation; a button's earlier descriptor is never authority.
    pub fn continuity_target_points(&self, body: &str, edge: usize) -> Option<&[solidcraft_kernel::api::record::Vec3]> {
        // A seam inside the body: one to another body names both ([`ContinuityBetween`]).
        let wanted = |detail: &ContinuityDetail| detail.body == body && detail.edge == edge && detail.between.is_none();
        if !self.continuity_details().iter().any(|row| wanted(row) && row.current) {
            return None;
        }
        self.continuity.iter().find(|seam| wanted(&seam.details)).map(|seam| seam.points.as_slice())
    }
}
