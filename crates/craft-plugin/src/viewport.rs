//! Native GPU viewport overlay layers and playback timelines (`viewport@0.1`, RFC 0015 §3).
//!
//! Overlays are transient host-rendered geometry owned per plugin: they are never serialised into
//! a design file and never push an undo step. Every buffer length, index, timestamp ordering,
//! float finiteness and hard safety budget is validated before retention.

use crate::{HostError, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// RFC 0015 §3 hard safety budgets enforced per plugin across all its retained layers.
pub const MAX_LAYERS_PER_PLUGIN: usize = 16;
pub const MAX_TOTAL_VERTICES: usize = 4_000_000;
pub const MAX_BUFFER_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_LABELS: usize = 2_000;

/// Per-field string/collection bounds to keep metadata small and printable.
pub const MAX_ID_BYTES: usize = 128;
pub const MAX_TITLE_BYTES: usize = 128;
pub const MAX_LABEL_TEXT_BYTES: usize = 256;
pub const MAX_UNIT_BYTES: usize = 32;
pub const MAX_TIMELINE_MARKERS: usize = 256;
pub const MAX_SPEED: f32 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    pub fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

/// Semantic colour role resolved against the active theme, or `ScalarRamp` for per-vertex scalars.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ColorRole {
    Accent,
    AccentMuted,
    Ok,
    Warn,
    Danger,
    Neutral,
    ScalarRamp,
}

/// Either a semantic theme role or a packed `0xRRGGBBAA` colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
pub enum Paint {
    Role(ColorRole),
    Rgba(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LineStyle {
    Solid,
    Dashed,
    Dotted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Polyline {
    pub id: String,
    pub points: Vec<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub times: Option<Vec<f32>>,
    pub paint: Paint,
    pub style: LineStyle,
    pub width_px: f32,
    pub radius_mm: f32,
    pub depth_test: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PolylineSequence {
    pub id: String,
    pub frame_times: Vec<f32>,
    pub point_count: u32,
    pub positions: Vec<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scalars: Option<Vec<f32>>,
    pub closed: bool,
    pub paint: Paint,
    pub radius_mm: f32,
    pub min_width_px: f32,
    pub depth_test: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PointSet {
    pub id: String,
    pub points: Vec<f32>,
    pub paint: Paint,
    pub size_px: f32,
    pub depth_test: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Label {
    pub id: String,
    pub at: Vec3,
    pub text: String,
    pub paint: Paint,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MeshOverlay {
    pub id: String,
    pub positions: Vec<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normals: Option<Vec<f32>>,
    pub indices: Vec<u32>,
    pub paint: Paint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_times: Option<Vec<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transforms: Option<Vec<f32>>,
    pub depth_test: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Primitive {
    Polyline(Polyline),
    PolylineSequence(PolylineSequence),
    Points(PointSet),
    Label(Label),
    Mesh(MeshOverlay),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Layer {
    pub id: String,
    pub title: String,
    pub visible: bool,
    pub pickable: bool,
    pub primitives: Vec<Primitive>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimelineMarker {
    pub time: f32,
    pub label: String,
    pub role: ColorRole,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MotionStudySync {
    pub study_name: String,
    pub start_step: f32,
    pub end_step: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Timeline {
    pub duration: f32,
    pub unit: String,
    pub looping: bool,
    pub default_speed: f32,
    pub markers: Vec<TimelineMarker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_sync: Option<MotionStudySync>,
}

/// Budget usage accounted for one or more validated layers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BudgetUsage {
    pub vertices: usize,
    pub buffer_bytes: usize,
    pub labels: usize,
}

impl BudgetUsage {
    pub fn checked_add(self, other: Self) -> Result<Self> {
        let vertices = self
            .vertices
            .checked_add(other.vertices)
            .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport vertex budget ({MAX_TOTAL_VERTICES})") })?;
        let buffer_bytes = self
            .buffer_bytes
            .checked_add(other.buffer_bytes)
            .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })?;
        let labels = self
            .labels
            .checked_add(other.labels)
            .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport label budget ({MAX_LABELS})") })?;
        let sum = Self { vertices, buffer_bytes, labels };
        sum.check_within_limits()?;
        Ok(sum)
    }

    pub fn check_within_limits(self) -> Result<()> {
        if self.vertices > MAX_TOTAL_VERTICES {
            return Err(HostError::LimitExceeded { limit: format!("viewport vertex budget ({MAX_TOTAL_VERTICES}): got {}", self.vertices) });
        }
        if self.buffer_bytes > MAX_BUFFER_BYTES {
            return Err(HostError::LimitExceeded {
                limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes): got {} bytes", self.buffer_bytes),
            });
        }
        if self.labels > MAX_LABELS {
            return Err(HostError::LimitExceeded { limit: format!("viewport label budget ({MAX_LABELS}): got {}", self.labels) });
        }
        Ok(())
    }
}

fn bad(field: &str, reason: impl Into<String>) -> HostError {
    HostError::InvalidInput { field: field.into(), reason: reason.into() }
}

/// Validate a layer or primitive identifier (non-empty, bounded length, no control chars).
pub fn validate_id(field: &str, id: &str) -> Result<()> {
    if id.trim().is_empty() || id.len() > MAX_ID_BYTES || id.chars().any(char::is_control) {
        return Err(bad(field, format!("must be non-empty, at most {MAX_ID_BYTES} bytes, with no control characters")));
    }
    Ok(())
}

fn validate_text(field: &str, text: &str, max_bytes: usize) -> Result<()> {
    if text.len() > max_bytes || text.chars().any(char::is_control) {
        return Err(bad(field, format!("must be at most {max_bytes} bytes with no control characters")));
    }
    Ok(())
}

fn validate_finite_slice(field: &str, values: &[f32]) -> Result<()> {
    if values.iter().any(|v| !v.is_finite()) {
        return Err(bad(field, "contains non-finite value (NaN or Inf)"));
    }
    Ok(())
}

fn validate_non_decreasing_times(field: &str, times: &[f32]) -> Result<()> {
    validate_finite_slice(field, times)?;
    for pair in times.windows(2) {
        if let [prev, next] = *pair
            && next < prev
        {
            return Err(bad(field, "timestamps must be monotonic non-decreasing"));
        }
    }
    Ok(())
}

fn f32_bytes(len: usize) -> Result<usize> {
    len.checked_mul(std::mem::size_of::<f32>())
        .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })
}

fn u32_bytes(len: usize) -> Result<usize> {
    len.checked_mul(std::mem::size_of::<u32>())
        .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })
}

impl Layer {
    /// Validate structural invariants, finite coordinates, monotonic timestamps, index bounds
    /// and RFC 0015 §3 single-layer safety budgets, returning this layer's [`BudgetUsage`].
    pub fn validate(&self) -> Result<BudgetUsage> {
        validate_id("viewport.layer.id", &self.id)?;
        validate_text("viewport.layer.title", &self.title, MAX_TITLE_BYTES)?;

        let mut usage = BudgetUsage::default();
        for prim in &self.primitives {
            let prim_usage = match prim {
                Primitive::Polyline(pl) => {
                    validate_id("viewport.polyline.id", &pl.id)?;
                    if !pl.points.len().is_multiple_of(3) {
                        return Err(bad("viewport.polyline.points", "length must be a multiple of 3"));
                    }
                    validate_finite_slice("viewport.polyline.points", &pl.points)?;
                    if !pl.width_px.is_finite() || pl.width_px < 0.0 {
                        return Err(bad("viewport.polyline.width_px", "must be finite and non-negative"));
                    }
                    if !pl.radius_mm.is_finite() || pl.radius_mm < 0.0 {
                        return Err(bad("viewport.polyline.radius_mm", "must be finite and non-negative"));
                    }
                    let vert_count = pl.points.len() / 3;
                    let mut bytes = f32_bytes(pl.points.len())?;
                    if let Some(times) = &pl.times {
                        if times.len() != vert_count {
                            return Err(bad("viewport.polyline.times", "length must match vertex count"));
                        }
                        validate_non_decreasing_times("viewport.polyline.times", times)?;
                        bytes = bytes
                            .checked_add(f32_bytes(times.len())?)
                            .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })?;
                    }
                    BudgetUsage { vertices: vert_count, buffer_bytes: bytes, labels: 0 }
                }
                Primitive::PolylineSequence(seq) => {
                    validate_id("viewport.polyline_sequence.id", &seq.id)?;
                    if seq.frame_times.is_empty() {
                        return Err(bad("viewport.polyline_sequence.frame_times", "must contain at least 1 frame"));
                    }
                    validate_non_decreasing_times("viewport.polyline_sequence.frame_times", &seq.frame_times)?;
                    let point_count = seq.point_count as usize;
                    if point_count < 2 {
                        return Err(bad("viewport.polyline_sequence.point_count", "must be at least 2"));
                    }
                    if !seq.radius_mm.is_finite() || seq.radius_mm < 0.0 {
                        return Err(bad("viewport.polyline_sequence.radius_mm", "must be finite and non-negative"));
                    }
                    if !seq.min_width_px.is_finite() || seq.min_width_px < 0.0 {
                        return Err(bad("viewport.polyline_sequence.min_width_px", "must be finite and non-negative"));
                    }
                    let total_verts = seq
                        .frame_times
                        .len()
                        .checked_mul(point_count)
                        .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport vertex budget ({MAX_TOTAL_VERTICES})") })?;
                    let expected_pos = total_verts
                        .checked_mul(3)
                        .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })?;
                    if seq.positions.len() != expected_pos {
                        return Err(bad(
                            "viewport.polyline_sequence.positions",
                            format!(
                                "expected {expected_pos} floats ({} frames * {point_count} points * 3), got {}",
                                seq.frame_times.len(),
                                seq.positions.len()
                            ),
                        ));
                    }
                    validate_finite_slice("viewport.polyline_sequence.positions", &seq.positions)?;
                    let mut bytes = f32_bytes(seq.frame_times.len())?
                        .checked_add(f32_bytes(seq.positions.len())?)
                        .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })?;
                    if let Some(scalars) = &seq.scalars {
                        if scalars.len() != total_verts {
                            return Err(bad("viewport.polyline_sequence.scalars", format!("expected {total_verts} scalars, got {}", scalars.len())));
                        }
                        validate_finite_slice("viewport.polyline_sequence.scalars", scalars)?;
                        bytes = bytes
                            .checked_add(f32_bytes(scalars.len())?)
                            .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })?;
                    }
                    BudgetUsage { vertices: total_verts, buffer_bytes: bytes, labels: 0 }
                }
                Primitive::Points(ps) => {
                    validate_id("viewport.point_set.id", &ps.id)?;
                    if !ps.points.len().is_multiple_of(3) {
                        return Err(bad("viewport.point_set.points", "length must be a multiple of 3"));
                    }
                    validate_finite_slice("viewport.point_set.points", &ps.points)?;
                    if !ps.size_px.is_finite() || ps.size_px < 0.0 {
                        return Err(bad("viewport.point_set.size_px", "must be finite and non-negative"));
                    }
                    BudgetUsage { vertices: ps.points.len() / 3, buffer_bytes: f32_bytes(ps.points.len())?, labels: 0 }
                }
                Primitive::Label(lbl) => {
                    validate_id("viewport.label.id", &lbl.id)?;
                    if !lbl.at.is_finite() {
                        return Err(bad("viewport.label.at", "anchor coordinates must be finite"));
                    }
                    validate_text("viewport.label.text", &lbl.text, MAX_LABEL_TEXT_BYTES)?;
                    BudgetUsage { vertices: 0, buffer_bytes: lbl.text.len(), labels: 1 }
                }
                Primitive::Mesh(mesh) => {
                    validate_id("viewport.mesh.id", &mesh.id)?;
                    if !mesh.positions.len().is_multiple_of(3) {
                        return Err(bad("viewport.mesh.positions", "length must be a multiple of 3"));
                    }
                    validate_finite_slice("viewport.mesh.positions", &mesh.positions)?;
                    let vert_count = mesh.positions.len() / 3;
                    let mut bytes = f32_bytes(mesh.positions.len())?;
                    if let Some(normals) = &mesh.normals {
                        if normals.len() != mesh.positions.len() {
                            return Err(bad("viewport.mesh.normals", "length must match positions length"));
                        }
                        validate_finite_slice("viewport.mesh.normals", normals)?;
                        bytes = bytes
                            .checked_add(f32_bytes(normals.len())?)
                            .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })?;
                    }
                    if !mesh.indices.len().is_multiple_of(3) {
                        return Err(bad("viewport.mesh.indices", "length must be a multiple of 3"));
                    }
                    if mesh.indices.iter().any(|&idx| (idx as usize) >= vert_count) {
                        return Err(bad("viewport.mesh.indices", "triangle index out of vertex bounds"));
                    }
                    bytes = bytes
                        .checked_add(u32_bytes(mesh.indices.len())?)
                        .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })?;
                    match (&mesh.frame_times, &mesh.transforms) {
                        (None, None) => {}
                        (Some(ft), Some(tf)) => {
                            if ft.is_empty() {
                                return Err(bad("viewport.mesh.frame_times", "must contain at least 1 frame when transforms are present"));
                            }
                            validate_non_decreasing_times("viewport.mesh.frame_times", ft)?;
                            let expected_tf = ft
                                .len()
                                .checked_mul(12)
                                .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })?;
                            if tf.len() != expected_tf {
                                return Err(bad(
                                    "viewport.mesh.transforms",
                                    format!("expected {expected_tf} floats ({} frames * 12), got {}", ft.len(), tf.len()),
                                ));
                            }
                            validate_finite_slice("viewport.mesh.transforms", tf)?;
                            bytes = bytes
                                .checked_add(f32_bytes(ft.len())?)
                                .and_then(|b| b.checked_add(f32_bytes(tf.len()).ok()?))
                                .ok_or_else(|| HostError::LimitExceeded { limit: format!("viewport buffer budget ({MAX_BUFFER_BYTES} bytes)") })?;
                        }
                        _ => {
                            return Err(bad("viewport.mesh.transforms", "frame_times and transforms must both be present or both absent"));
                        }
                    }
                    BudgetUsage { vertices: vert_count, buffer_bytes: bytes, labels: 0 }
                }
            };
            usage = usage.checked_add(prim_usage)?;
        }

        usage.check_within_limits()?;
        Ok(usage)
    }

    /// Compute the [`BudgetUsage`] of an already-validated layer (saturating, never panics).
    pub fn budget_usage(&self) -> BudgetUsage {
        self.validate().unwrap_or(BudgetUsage { vertices: MAX_TOTAL_VERTICES, buffer_bytes: MAX_BUFFER_BYTES, labels: MAX_LABELS })
    }
}

impl Timeline {
    pub fn validate(&self) -> Result<()> {
        if !self.duration.is_finite() || self.duration < 0.0 {
            return Err(bad("viewport.timeline.duration", "must be finite and non-negative"));
        }
        validate_text("viewport.timeline.unit", &self.unit, MAX_UNIT_BYTES)?;
        if !self.default_speed.is_finite() || self.default_speed <= 0.0 || self.default_speed > MAX_SPEED {
            return Err(bad("viewport.timeline.default_speed", format!("must be finite and in (0, {MAX_SPEED}]")));
        }
        if self.markers.len() > MAX_TIMELINE_MARKERS {
            return Err(HostError::LimitExceeded {
                limit: format!("viewport timeline markers ({MAX_TIMELINE_MARKERS}): got {}", self.markers.len()),
            });
        }
        for marker in &self.markers {
            if !marker.time.is_finite() || marker.time < 0.0 {
                return Err(bad("viewport.timeline.markers", "marker time must be finite and non-negative"));
            }
            validate_text("viewport.timeline.markers.label", &marker.label, MAX_TITLE_BYTES)?;
        }
        if let Some(sync) = &self.motion_sync {
            validate_id("viewport.timeline.motion_sync.study_name", &sync.study_name)?;
            if !sync.start_step.is_finite() || !sync.end_step.is_finite() {
                return Err(bad("viewport.timeline.motion_sync", "start_step and end_step must be finite"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_sequence() -> PolylineSequence {
        PolylineSequence {
            id: "seq:rope-1".into(),
            frame_times: vec![0.0, 0.5, 1.0],
            point_count: 2,
            positions: vec![0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 10.0, 1.0, 0.0, 0.0, 0.0, 0.0, 10.0, 2.0, 0.0],
            scalars: Some(vec![0.0, 0.2, 0.4, 0.6, 0.8, 1.0]),
            closed: false,
            paint: Paint::Role(ColorRole::ScalarRamp),
            radius_mm: 2.0,
            min_width_px: 1.5,
            depth_test: true,
        }
    }

    fn sample_layer() -> Layer {
        Layer {
            id: "rope-sim".into(),
            title: "Rope Simulation".into(),
            visible: true,
            pickable: false,
            primitives: vec![
                Primitive::PolylineSequence(sample_sequence()),
                Primitive::Label(Label {
                    id: "lbl:peak".into(),
                    at: Vec3::new(10.0, 2.0, 0.0),
                    text: "Peak 12.4 N".into(),
                    paint: Paint::Role(ColorRole::Warn),
                }),
            ],
        }
    }

    #[test]
    fn valid_layer_and_timeline_pass() {
        let layer = sample_layer();
        let usage = layer.validate().expect("valid layer");
        assert_eq!(usage.vertices, 6);
        assert_eq!(usage.labels, 1);

        let timeline = Timeline {
            duration: 1.0,
            unit: "s".into(),
            looping: true,
            default_speed: 1.0,
            markers: vec![TimelineMarker { time: 0.5, label: "Peak".into(), role: ColorRole::Warn }],
            motion_sync: Some(MotionStudySync { study_name: "Winch".into(), start_step: 0.0, end_step: 10.0 }),
        };
        assert!(timeline.validate().is_ok());
    }

    #[test]
    fn rejects_non_monotonic_times_and_nan() {
        let mut seq = sample_sequence();
        seq.frame_times = vec![0.0, 0.8, 0.4];
        let layer = Layer { id: "l".into(), title: "L".into(), visible: true, pickable: false, primitives: vec![Primitive::PolylineSequence(seq)] };
        assert!(matches!(layer.validate(), Err(HostError::InvalidInput { .. })));

        let mut seq = sample_sequence();
        seq.positions[0] = f32::NAN;
        let layer = Layer { id: "l".into(), title: "L".into(), visible: true, pickable: false, primitives: vec![Primitive::PolylineSequence(seq)] };
        assert!(matches!(layer.validate(), Err(HostError::InvalidInput { .. })));
    }

    #[test]
    fn rejects_length_mismatch_and_out_of_bounds_mesh_index() {
        let mut seq = sample_sequence();
        seq.positions.pop();
        let layer = Layer { id: "l".into(), title: "L".into(), visible: true, pickable: false, primitives: vec![Primitive::PolylineSequence(seq)] };
        assert!(matches!(layer.validate(), Err(HostError::InvalidInput { .. })));

        let mesh = MeshOverlay {
            id: "m".into(),
            positions: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            normals: None,
            indices: vec![0, 1, 3],
            paint: Paint::Rgba(0xFF_FF_FF_FF),
            frame_times: None,
            transforms: None,
            depth_test: true,
        };
        let layer = Layer { id: "l".into(), title: "L".into(), visible: true, pickable: false, primitives: vec![Primitive::Mesh(mesh)] };
        assert!(matches!(layer.validate(), Err(HostError::InvalidInput { .. })));
    }

    #[test]
    fn rejects_over_label_budget() {
        let primitives = (0..=MAX_LABELS)
            .map(|i| {
                Primitive::Label(Label {
                    id: format!("lbl:{i}"),
                    at: Vec3::new(0.0, 0.0, 0.0),
                    text: "x".into(),
                    paint: Paint::Role(ColorRole::Neutral),
                })
            })
            .collect();
        let layer = Layer { id: "l".into(), title: "L".into(), visible: true, pickable: false, primitives };
        assert!(matches!(layer.validate(), Err(HostError::LimitExceeded { .. })));
    }

    #[test]
    fn rejects_invalid_timeline_fields() {
        let bad_speed = Timeline { duration: 1.0, unit: "s".into(), looping: false, default_speed: 0.0, markers: vec![], motion_sync: None };
        assert!(matches!(bad_speed.validate(), Err(HostError::InvalidInput { .. })));

        let bad_dur = Timeline { duration: f32::INFINITY, unit: "s".into(), looping: false, default_speed: 1.0, markers: vec![], motion_sync: None };
        assert!(matches!(bad_dur.validate(), Err(HostError::InvalidInput { .. })));
    }
}
