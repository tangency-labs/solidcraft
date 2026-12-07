//! The volume a solid occupies during the full travel of an independent slider.
//! Only the analysis inputs are saved. The swept solid never enters the model's body list.

use std::sync::Arc;

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_doc::joints::{Joint, JointKind, Params, expressed_limits};
use solidcraft_doc::motion_envelope::{MAX_SAVED_MOTION_ENVELOPE_NAME_CHARS, MAX_SAVED_MOTION_ENVELOPES};
use solidcraft_doc::{Mat, ModelBody, ModelState, MotionEnvelopeBodyRef, SavedMotionEnvelope};
use solidcraft_kernel::api::sweep::SolidMotion;
use solidcraft_kernel::{self as kernel, Body};

use super::CommandSpec;
use super::interference::{OverlapOutcome, impossible_overlap, measure_overlap};
use crate::params::bad;
use crate::schema::motion_envelope::{
    LIST, MotionEnvelopeInput, MotionEnvelopeInterference, MotionEnvelopeInterferenceStatus, MotionEnvelopeList, MotionEnvelopeListInput,
    MotionEnvelopeMesh, MotionEnvelopeResult, MotionEnvelopeSummary, NAMED, NamedMotionEnvelopeInput, PREVIEW, SAVE, SaveMotionEnvelopeInput,
};
use crate::schema::output_schema_for;
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.motion_envelope";
const SAVE_CMD: &str = "inspect.motion_envelope.save";
const SHOW_CMD: &str = "inspect.motion_envelope.show";
const LIST_CMD: &str = "inspect.motion_envelope.list";
const DELETE_CMD: &str = "inspect.motion_envelope.delete";

const REQUEST: &str = "body: the placed solid's name; joint: the name or encoded id of an independent top-level slider to a fixed base; \
     from?, to?: slider values in mm, defaulting to the joint's enabled minimum and maximum; against?: up to 64 placed body names, at the root or in grounded top-level components. \
     The swept volume covers the entire requested travel. Interference reports positive-volume overlap; touching alone does not count. \
     The result includes a display mesh in world coordinates";

const MAX_OBSTACLES: usize = 64;
const MAX_DISPLAY_VERTICES: usize = 100_000;
const MAX_DISPLAY_TRIANGLES: usize = 100_000;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(CMD, "Motion Envelope", crate::checked!("inspect.motion_envelope", preview))
        .at("SOLID", "ASSEMBLE")
        .icon("interference")
        .noundo()
        .read_only()
        .contract(&PREVIEW)
        .output(output_schema_for::<MotionEnvelopeResult>)
        .params(REQUEST),
    CommandSpec::new(SAVE_CMD, "Save Motion Envelope", crate::checked!("inspect.motion_envelope.save", save))
        .icon("save")
        .contract(&SAVE)
        .output(output_schema_for::<MotionEnvelopeResult>)
        .params(concat!(
            "name: the name of the analysis to save (replaces an analysis of that name); \
             body, joint, from?, to?, against?: as inspect.motion_envelope. ",
            "Saves the inputs in the design and returns the named analysis with its display mesh"
        )),
    CommandSpec::new(SHOW_CMD, "Show Motion Envelope", crate::checked!("inspect.motion_envelope.show", show))
        .icon("eye")
        .noundo()
        .read_only()
        .contract(&NAMED)
        .output(output_schema_for::<MotionEnvelopeResult>)
        .params("name: the name of a saved motion envelope. Recomputes it against its current inputs and returns its display mesh"),
    CommandSpec::new(LIST_CMD, "List Motion Envelopes", crate::checked!("inspect.motion_envelope.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&LIST)
        .output(output_schema_for::<MotionEnvelopeList>)
        .params("Lists the saved motion envelope inputs"),
    CommandSpec::new(DELETE_CMD, "Delete Motion Envelope", crate::checked!("inspect.motion_envelope.delete", delete))
        .icon("delete")
        .contract(&NAMED)
        .output(output_schema_for::<NamedMotionEnvelopeInput>)
        .params("name: the name of the saved motion envelope to delete"),
];

/// A world state and its occurrence paths, with one entry for every placed body.
struct PlacedBodies {
    world: Arc<ModelState>,
    paths: Vec<Vec<u64>>,
}

impl PlacedBodies {
    fn new(s: &Session) -> Result<Self> {
        let world = s.world_state()?;
        let placed = s.placed_document();
        let paths = solidcraft_doc::world_body_paths(&placed, &s.model.state());
        if paths.len() != world.bodies.len() {
            return Err(EngineError::Other("motion envelope: could not match the placed bodies to their occurrence paths".into()));
        }
        Ok(Self { world, paths })
    }

    fn reference(&self, name: &str, cmd: &str) -> Result<MotionEnvelopeBodyRef> {
        let (body, path) = self
            .world
            .bodies
            .iter()
            .zip(&self.paths)
            .find(|(body, _)| body.name == name)
            .ok_or_else(|| bad(cmd, format!("no placed body named `{name}`")))?;
        Ok(MotionEnvelopeBodyRef { name: body.definition_name().to_string(), feature: body.feature, path: path.clone(), missing: false })
    }

    fn body(&self, reference: &MotionEnvelopeBodyRef) -> Option<&ModelBody> {
        if reference.missing {
            return None;
        }
        self.world.bodies.iter().zip(&self.paths).find_map(|(body, path)| {
            (body.feature == reference.feature && body.definition_name() == reference.name && *path == reference.path).then_some(body)
        })
    }
}

fn to_value(cmd: &str, result: impl Serialize) -> Result<Value> {
    serde_json::to_value(result).map_err(|e| bad(cmd, e.to_string()))
}

fn preview(s: &mut Session, p: &Value) -> Result<Value> {
    let request = MotionEnvelopeInput::deserialize(p).map_err(|e| bad(CMD, e.to_string()))?;
    let spec = spec_for(s, String::new(), request, CMD)?;
    to_value(CMD, compute(s, &spec, CMD)?)
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let SaveMotionEnvelopeInput { name, body, joint, from, to, against } =
        SaveMotionEnvelopeInput::deserialize(p).map_err(|e| bad(SAVE_CMD, e.to_string()))?;
    let name = name.trim().to_string();
    if !SavedMotionEnvelope::name_is_valid(&name) {
        return Err(bad(SAVE_CMD, format!("`name` must be 1…{MAX_SAVED_MOTION_ENVELOPE_NAME_CHARS} characters")));
    }
    let existing = s.doc.saved_motion_envelopes.iter().position(|saved| saved.name == name);
    if existing.is_none() && s.doc.saved_motion_envelopes.len() >= MAX_SAVED_MOTION_ENVELOPES {
        return Err(bad(SAVE_CMD, "too many saved motion envelopes"));
    }
    let spec = spec_for(s, name, MotionEnvelopeInput { body, joint, from, to, against }, SAVE_CMD)?;
    let result = to_value(SAVE_CMD, compute(s, &spec, SAVE_CMD)?)?;
    if kernel::watch::cancelled() {
        return Err(EngineError::Cancelled(SAVE_CMD.to_string()));
    }
    let saved = &mut s.doc_mut().saved_motion_envelopes;
    if let Some(index) = existing {
        saved[index] = spec;
    } else {
        saved.push(spec);
    }
    Ok(result)
}

fn show(s: &mut Session, p: &Value) -> Result<Value> {
    let (index, _) = saved_index(s, p, SHOW_CMD)?;
    to_value(SHOW_CMD, compute(s, &s.doc.saved_motion_envelopes[index], SHOW_CMD)?)
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let MotionEnvelopeListInput {} = MotionEnvelopeListInput::deserialize(p).map_err(|e| bad(LIST_CMD, e.to_string()))?;
    if s.doc.saved_motion_envelopes.is_empty() {
        return to_value(LIST_CMD, MotionEnvelopeList { envelopes: Vec::new() });
    }
    let placed = PlacedBodies::new(s).ok();
    let resolve = |r: &MotionEnvelopeBodyRef| placed.as_ref().and_then(|bodies| bodies.body(r));
    let envelopes = s
        .doc
        .saved_motion_envelopes
        .iter()
        .map(|spec| {
            let moving = resolve(&spec.body);
            let mut has_missing_bodies = moving.is_none();
            let against = spec
                .against
                .iter()
                .map(|r| match resolve(r) {
                    Some(body) => body.name.clone(),
                    None => {
                        has_missing_bodies = true;
                        r.name.clone()
                    }
                })
                .collect();
            MotionEnvelopeSummary {
                name: spec.name.clone(),
                body: moving.map_or_else(|| spec.body.name.clone(), |body| body.name.clone()),
                joint: solidcraft_doc::ids::encode(spec.joint),
                from: spec.from,
                to: spec.to,
                against,
                has_missing_bodies,
            }
        })
        .collect();
    to_value(LIST_CMD, MotionEnvelopeList { envelopes })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let (index, name) = saved_index(s, p, DELETE_CMD)?;
    let reply = to_value(DELETE_CMD, NamedMotionEnvelopeInput { name })?;
    s.doc_mut().saved_motion_envelopes.remove(index);
    Ok(reply)
}

fn saved_index(s: &Session, p: &Value, cmd: &str) -> Result<(usize, String)> {
    let NamedMotionEnvelopeInput { name } = NamedMotionEnvelopeInput::deserialize(p).map_err(|e| bad(cmd, e.to_string()))?;
    let find = |name: &str| s.doc.saved_motion_envelopes.iter().enumerate().find(|(_, saved)| saved.name == name);
    find(&name)
        .or_else(|| find(name.trim()))
        .map(|(i, saved)| (i, saved.name.clone()))
        .ok_or_else(|| bad(cmd, format!("no saved motion envelope `{name}`")))
}

fn spec_for(s: &Session, name: String, request: MotionEnvelopeInput, cmd: &str) -> Result<SavedMotionEnvelope> {
    let placed = PlacedBodies::new(s)?;
    let body = placed.reference(&request.body, cmd)?;
    if request.against.len() > MAX_OBSTACLES {
        return Err(bad(cmd, format!("`against` must list at most {MAX_OBSTACLES} bodies")));
    }
    let mut against = Vec::with_capacity(request.against.len());
    for obstacle in request.against {
        let obstacle = placed.reference(&obstacle, cmd)?;
        if !against.contains(&obstacle) {
            against.push(obstacle);
        }
    }
    let joint = match solidcraft_doc::ids::decode(&request.joint).filter(|id| s.doc.assembly.joints.iter().any(|j| j.id == *id)) {
        Some(id) => id,
        None => super::joints::joint_id(s, Some(&Value::String(request.joint)), cmd)?,
    };
    let slider = s.doc.assembly.joints.iter().find(|j| j.id == joint).ok_or_else(|| bad(cmd, "the joint is missing"))?;
    let (from, to) = travel(s, slider, request.from, request.to, cmd)?;
    Ok(SavedMotionEnvelope { name, body, joint, from, to, against })
}

fn travel(s: &Session, joint: &Joint, from: Option<f64>, to: Option<f64>, cmd: &str) -> Result<(f64, f64)> {
    let limits = expressed_limits(&Params::new(&s.doc), joint).map_err(|e| bad(cmd, e.to_string()))?;
    let limit = limits.first().copied().flatten();
    let endpoint = |v: Option<f64>, key: &str, bound: Option<f64>| {
        let v = v.or(bound).ok_or_else(|| bad(cmd, format!("give `{key}` in mm or enable the slider joint's limits")))?;
        if !v.is_finite() || v.abs() >= solidcraft_doc::format::MAX_REAL {
            return Err(bad(cmd, format!("`{key}` must be a finite distance within ±1e9 mm")));
        }
        if limit.is_some_and(|(min, max)| v < min || v > max) {
            return Err(bad(cmd, format!("`{key}` lies outside the slider joint's limits")));
        }
        Ok(v)
    };
    let from = endpoint(from, "from", limit.map(|(min, _)| min))?;
    let to = endpoint(to, "to", limit.map(|(_, max)| max))?;
    if from == to {
        return Err(bad(cmd, "`from` and `to` must describe nonzero travel"));
    }
    Ok((from, to))
}

/// The path is straight for the entire range when only this slider can move the part.
fn moving_occurrence(s: &Session, spec: &SavedMotionEnvelope, cmd: &str) -> Result<u64> {
    let &[moving] = spec.body.path.as_slice() else {
        return Err(bad(cmd, "choose a solid in a top-level moving component"));
    };
    let active = s.doc.active_assembly();
    let assembly = &active.assembly;
    let joint = assembly.joints.iter().find(|j| j.id == spec.joint).ok_or_else(|| bad(cmd, "the saved slider joint is missing or inactive"))?;
    if joint.kind != JointKind::Slider || joint.suppressed || !joint.a.inside.is_empty() || !joint.b.inside.is_empty() {
        return Err(bad(cmd, "choose an active top-level slider joint"));
    }
    let base = match (joint.a.occurrence, joint.b.occurrence) {
        (a, b) if a == moving => b,
        (a, b) if b == moving => a,
        _ => return Err(bad(cmd, "the selected body must be directly on the slider joint's moving side")),
    };
    let occurrence = active
        .occurrences
        .iter()
        .find(|o| o.id == moving && o.parent == 0)
        .ok_or_else(|| bad(cmd, "the selected moving component is no longer in the top-level assembly"))?;
    let fixed_base = base == 0 || active.occurrences.iter().any(|o| o.id == base && o.parent == 0 && o.grounded);
    if moving == base || occurrence.grounded || !fixed_base {
        return Err(bad(cmd, "the slider must connect a free moving component to the root or a grounded top-level component"));
    }
    if assembly.joints.iter().any(|j| !j.suppressed && j.id != joint.id && (j.a.occurrence == moving || j.b.occurrence == moving))
        || assembly.links.iter().any(|link| link.a == joint.id || link.b == joint.id)
        || active.occurrences.iter().any(|o| o.parent == occurrence.component)
        || active.rigid_group_holding(moving).is_some()
    {
        return Err(bad(cmd, "the moving component must have one independent slider and no child components"));
    }
    Ok(moving)
}

fn drive(s: &mut Session, joint: u64, moving: u64, value: f64, cmd: &str) -> Result<Mat> {
    let reply = s.execute("joint.drive", &json!({"joint":joint,"value":value,"quiet":true})).map_err(|e| bad(cmd, e.to_string()))?;
    let reached = s.doc.assembly.joints.iter().find(|j| j.id == joint).and_then(|j| j.values.first());
    if !reached.is_some_and(|at| (at - value).abs() <= 1e-8)
        || reply.get("held").and_then(Value::as_array).is_some_and(|held| !held.is_empty())
        || reply.get("stopped_by_loop").is_some_and(Value::is_object)
    {
        return Err(bad(cmd, format!("the slider could not reach {value} mm")));
    }
    s.doc.occurrences.iter().find(|o| o.id == moving).map(|o| o.transform).ok_or_else(|| bad(cmd, "the moving component is missing"))
}

fn xyz([x, y, z, _]: [f64; 4]) -> [f64; 3] {
    [x, y, z]
}

fn compute(s: &Session, spec: &SavedMotionEnvelope, cmd: &str) -> Result<MotionEnvelopeResult> {
    let moving = moving_occurrence(s, spec, cmd)?;
    let joint = s.doc.assembly.joints.iter().find(|j| j.id == spec.joint).ok_or_else(|| bad(cmd, "the joint is missing"))?;
    let (from, to) = travel(s, joint, Some(spec.from), Some(spec.to), cmd)?;
    if spec.against.len() > MAX_OBSTACLES
        || spec.against.iter().any(|r| match r.path.as_slice() {
            [] => false,
            [id] => s.doc.occurrences.iter().any(|o| o.id == *id && (!o.grounded || o.parent != 0)),
            _ => true,
        })
    {
        return Err(bad(cmd, format!("choose up to {MAX_OBSTACLES} stationary obstacle bodies at the top level")));
    }

    let mut scratch = s.scratch();
    scratch.clear_pending_moves();
    // The volume must include the requested travel even if it crosses another body.
    scratch.doc_mut().assembly.contact_enabled = false;
    let start = drive(&mut scratch, spec.joint, moving, from, cmd)?;
    let placed = PlacedBodies::new(&scratch)?;
    let body = placed.body(&spec.body).ok_or_else(|| bad(cmd, format!("the moving body `{}` is missing or has changed identity", spec.body.name)))?;
    if body.body.is_mesh() || body.body.is_surface() || body.sheet || body.envelope {
        return Err(bad(cmd, "the moving body must be a closed solid"));
    }
    let end = drive(&mut scratch, spec.joint, moving, to, cmd)?;
    let (start_point, end_point) = (xyz(start[3]), xyz(end[3]));
    let displacement =
        kernel::points::point_distance(start_point, end_point).map_err(|e| bad(cmd, format!("could not measure the slider's displacement: {e}")))?;
    let distance = (to - from).abs();
    if !start[..3].iter().flatten().zip(end[..3].iter().flatten()).all(|(a, b)| (a - b).abs() <= 1e-9)
        || (displacement.value - distance).abs() > 1e-8 * distance.max(1.0)
    {
        return Err(bad(cmd, "the joint did not produce a straight slide through the requested distance"));
    }
    let translation =
        kernel::affine::translation_between(start_point, end_point).map_err(|e| bad(cmd, format!("could not place the motion envelope: {e}")))?;
    let [x, y, z] = xyz(translation[3]);
    let by = Vec3::new(x, y, z);
    let swept =
        kernel::swept_volume(&body.body, &SolidMotion::Slide { by }).map_err(|e| bad(cmd, format!("could not build the motion envelope: {e}")))?;
    let measured = kernel::measure_mass(&swept).map_err(|e| bad(cmd, format!("could not measure the motion envelope: {e}")))?;
    if !measured.volume.is_finite() || measured.volume <= 0.0 {
        return Err(bad(cmd, "the motion envelope has no positive volume"));
    }
    let mut interferences = Vec::with_capacity(spec.against.len());
    for obstacle in &spec.against {
        if kernel::watch::cancelled() {
            return Err(EngineError::Cancelled(cmd.to_string()));
        }
        interferences.push(check_obstacle(&placed, obstacle, &swept));
    }
    if kernel::watch::cancelled() {
        return Err(EngineError::Cancelled(cmd.to_string()));
    }
    let mut triangle_budget = MAX_DISPLAY_TRIANGLES;
    let solidcraft_geom::Mesh { positions, triangles, .. } =
        kernel::native_preview_mesh(&swept, 8, &mut triangle_budget).map_err(|e| bad(cmd, format!("could not display the motion envelope: {e}")))?;
    if positions.len() > MAX_DISPLAY_VERTICES {
        return Err(bad(cmd, "the motion envelope is too detailed to display"));
    }
    if triangles.is_empty() || triangles.iter().flatten().any(|&i| i as usize >= positions.len()) {
        return Err(bad(cmd, "the motion envelope could not be meshed for display"));
    }
    if kernel::watch::cancelled() {
        return Err(EngineError::Cancelled(cmd.to_string()));
    }
    Ok(MotionEnvelopeResult {
        name: (!spec.name.is_empty()).then(|| spec.name.clone()),
        body: body.name.clone(),
        joint: joint.name.clone(),
        from,
        to,
        volume_mm3: measured.volume,
        mesh: MotionEnvelopeMesh { vertices: positions.into_iter().map(|v| [v.x, v.y, v.z]).collect(), triangles },
        interferences,
    })
}

fn check_obstacle(placed: &PlacedBodies, obstacle: &MotionEnvelopeBodyRef, swept: &Body) -> MotionEnvelopeInterference {
    use MotionEnvelopeInterferenceStatus::{Clear, Intersects, Unchecked};

    let (body, status, reason) = match placed.body(obstacle) {
        None => (obstacle.name.clone(), Unchecked, Some("the obstacle is missing or has changed identity".into())),
        Some(b) if b.sheet || b.body.is_mesh() || b.body.is_surface() => {
            (b.name.clone(), Unchecked, Some("the obstacle must be a closed solid".into()))
        }
        Some(b) if kernel::interiors_disjoint(swept, &b.body) == Some(true) => (b.name.clone(), Clear, None),
        Some(b) => {
            let (status, reason) = match measure_overlap(
                swept,
                &b.body,
                kernel::measure_mass,
                |m| impossible_overlap(m, swept, &b.body),
                |v| v > 0.0,
                true,
                kernel::watch::cancelled,
            ) {
                OverlapOutcome::Empty => (Clear, None),
                OverlapOutcome::Measured(m) if m.volume > 0.0 => (Intersects, None),
                OverlapOutcome::Measured(_) => (Clear, None),
                OverlapOutcome::Unchecked { reason, .. } => (Unchecked, Some(reason)),
            };
            (b.name.clone(), status, reason)
        }
    };
    MotionEnvelopeInterference { body, status, reason }
}
