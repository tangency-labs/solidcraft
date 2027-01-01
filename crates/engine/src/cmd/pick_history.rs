//! Compare one stored reference with its own input solid at a user checkpoint.
//! The live model is only read. Never restore, apply a replacement or search by distance.
use crate::params::bad;
use crate::schema::edit::{CheckpointId, InspectPickParams, PickEvidence, PickLine};
use crate::{Result, Session};
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::{Document, Feature, FeatureKind, Mat, Model, ModelBody, ModelState, apply_point, naming};

pub const COMMAND: &str = "timeline.inspect_pick";

/// Internal tool checkpoints and checkpoints of a previously open file are not evidence.
pub fn checkpoints(s: &Session) -> impl DoubleEndedIterator<Item = u64> + '_ {
    s.checkpoints.iter().filter(|c| !c.internal && c.document_id == s.document_id).map(|c| c.id)
}

pub fn inputs(f: &Feature) -> Option<(&'static str, usize)> {
    match &f.kind {
        FeatureKind::Fillet { edges, .. } | FeatureKind::Chamfer { edges, .. } if !edges.is_empty() => Some(("edges", edges.len())),
        FeatureKind::Shell { faces, .. } | FeatureKind::Draft { faces, .. } | FeatureKind::Fillet { faces, .. } if !faces.is_empty() => {
            Some(("faces", faces.len()))
        }
        _ => None,
    }
}

struct Pick<'a> {
    input: &'static str,
    name: &'a str,
    point: Vec3,
    owner: Option<&'a str>,
}

fn pick(f: &Feature, index: usize) -> Option<Pick<'_>> {
    let (input, _) = inputs(f)?;
    let (point, owner) = match &f.kind {
        FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. } if input == "edges" => (edges.get(index)?.0, body),
        FeatureKind::Shell { faces, body, .. } | FeatureKind::Draft { faces, body, .. } | FeatureKind::Fillet { faces, body, .. } => {
            (faces.get(index)?.0, body)
        }
        _ => return None,
    };
    let name = if input == "edges" { solidcraft_doc::trusted_edge_name(f, index, point)? } else { f.face_names.get(index)?.as_str() };
    (!name.is_empty()).then_some(Pick { input, name, point, owner: owner.as_deref() })
}

fn single<T>(mut hits: impl Iterator<Item = T>) -> Option<T> {
    let hit = hits.next()?;
    hits.next().is_none().then_some(hit)
}

// Count exact stored names before asking for the location. A convenient point, a
// successor on another solid or a tie broken by enumeration is not evidence.
fn resolve<'a>(doc: &Document, state: &'a ModelState, component: u64, p: &Pick<'_>, outline: bool) -> Result<(&'a ModelBody, usize, Vec3)> {
    let mut found = None;
    for b in &state.bodies {
        if b.body.is_mesh() || doc.model_body_component(b) != component || p.owner.is_some_and(|n| n != b.name.as_str()) {
            continue;
        }
        let edge = p.input == "edges";
        // Edge naming also reads the polylines. Bound that first read, not only the drawing.
        if edge && outline {
            samples(b)?;
        }
        let names = if edge { std::sync::Arc::new(naming::edge_names(b)) } else { naming::face_names(b) };
        let mut hits = names.iter().enumerate().filter(|(_, n)| n.as_str() == p.name);
        let Some((index, _)) = hits.next() else { continue };
        if hits.next().is_some() || found.is_some() {
            return Err(bad(COMMAND, "the checkpoint reference is ambiguous"));
        }
        let point = if edge {
            naming::locate_edge(b, p.name, p.point).ok().filter(|hit| hit.edge == index && hit.verified).map(|hit| hit.point)
        } else {
            naming::face_on_body(b, p.name, p.point).filter(|(i, _)| *i == index && naming::face_name_exact(b, index)).map(|(_, p)| p)
        };
        let point = point.ok_or_else(|| bad(COMMAND, "the checkpoint cannot verify the named reference"))?;
        found = Some((b, index, point));
    }
    found.ok_or_else(|| bad(COMMAND, "the named reference is missing at this checkpoint"))
}

fn world(frame: &Mat, p: Vec3) -> [f64; 3] {
    let p = apply_point(frame, p);
    [p.x, p.y, p.z]
}

type Samples = std::sync::Arc<Vec<(Vec<u32>, Vec<Vec3>)>>;

fn samples(b: &ModelBody) -> Result<Samples> {
    b.body.bounded_edge_faces_and_points(100_000, solidcraft_doc::progress::cancelled).ok_or_else(|| {
        bad(COMMAND, if solidcraft_doc::progress::cancelled() { "comparison cancelled" } else { "cannot sample this outline within the point limit" })
    })
}

fn lines(b: &ModelBody, frame: &Mat, highlight: Option<(&str, usize)>) -> Result<Vec<PickLine>> {
    samples(b)?
        .iter()
        .enumerate()
        .map(|(i, (faces, points))| {
            if solidcraft_doc::progress::cancelled() {
                return Err(bad(COMMAND, "comparison cancelled"));
            }
            let picked = match highlight {
                Some(("edges", index)) => i == index,
                Some((_, index)) => faces.iter().any(|f| *f as usize == index),
                None => false,
            };
            Ok(PickLine { picked, points: points.iter().map(|&p| world(frame, p)).collect() })
        })
        .collect()
}

pub(super) fn run(s: &mut Session, params: &Value) -> Result<Value> {
    let request: InspectPickParams = serde_json::from_value(params.clone()).map_err(|e| bad(COMMAND, e.to_string()))?;
    let result = compare(s, request)?;
    serde_json::to_value(result).map_err(|e| bad(COMMAND, e.to_string()))
}

pub(super) fn replay(s: &Session, prefix: &Document) -> Model {
    let mut model = Model::new();
    model.set_validation(s.validation());
    model.cache = s.model.cache.clone();
    model.evaluate(prefix);
    model
}

pub(crate) fn saved(s: &Session, checkpoint: u64) -> Result<&crate::Checkpoint> {
    s.checkpoints
        .iter()
        .find(|c| c.id == checkpoint && !c.internal && c.document_id == s.document_id)
        .ok_or_else(|| bad(COMMAND, "no such user checkpoint of this design"))
}

fn compare(s: &Session, request: InspectPickParams) -> Result<PickEvidence> {
    let saved = saved(s, request.checkpoint.0)?;
    compare_at(s, request, &saved.doc, |id| saved.pending_moves.contains_key(id) || s.pending_moves.contains_key(id))
}

/// The page checks uncaptured moves before sending the two saved documents to its worker.
pub(crate) fn compare_at(s: &Session, request: InspectPickParams, doc: &Document, pending: impl Fn(&u64) -> bool) -> Result<PickEvidence> {
    let InspectPickParams { feature, index, checkpoint: CheckpointId(checkpoint), path, outline } = request;
    let id = super::edit::feature_id(s, Some(&feature.0), COMMAND)?;
    let current = s.doc.feature(id).ok_or_else(|| bad(COMMAND, "feature unavailable"))?;
    let now = pick(current, index).ok_or_else(|| bad(COMMAND, "no named face or edge at this input index"))?;
    let position = doc
        .feature_index(id)
        .filter(|i| doc.marker.is_none_or(|m| *i < m))
        .ok_or_else(|| bad(COMMAND, "the feature was absent or rolled back at this checkpoint"))?;
    let old = doc.feature(id).ok_or_else(|| bad(COMMAND, "feature unavailable at checkpoint"))?;
    let then = pick(old, index).ok_or_else(|| bad(COMMAND, "the checkpoint has no named pick at this index"))?;
    let component = old.component;
    if current.suppressed
        || old.suppressed
        || current.component != component
        || current.kind.type_name() != old.kind.type_name()
        || (now.input, now.name, now.owner) != (then.input, then.name, then.owner)
    {
        return Err(bad(COMMAND, "this is not the same active feature input"));
    }
    if s.doc.marker.is_some_and(|m| s.doc.feature_index(id).is_none_or(|i| i >= m))
        || !s.model.result(id).is_some_and(|r| !r.skipped && !r.stale && r.error.is_some())
    {
        return Err(bad(COMMAND, "select a failed feature before the history marker"));
    }
    let path = match path {
        Some(path) => path,
        None => {
            let at = |d: &Document| single(d.component_placement_paths(component).unwrap_or_default().into_iter());
            at(doc).filter(|p| at(&s.doc).as_ref() == Some(p)).ok_or_else(|| bad(COMMAND, "choose a single occurrence path"))?
        }
    };
    let placement = doc.path_transform(component, &path).ok_or_else(|| bad(COMMAND, "invalid checkpoint occurrence path"))?;
    let current_placement = s.doc.path_transform(component, &path).ok_or_else(|| bad(COMMAND, "the occurrence path has changed"))?;
    if path.iter().any(pending) {
        return Err(bad(COMMAND, "the occurrence has an uncaptured move"));
    }

    // Stop before the consumer. Its result may itself fail because of a different pick.
    let mut prefix = doc.clone();
    prefix.marker = Some(position);
    let model = replay(s, &prefix);
    if solidcraft_doc::progress::cancelled() {
        return Err(bad(COMMAND, "comparison cancelled"));
    }
    let input = model.state();
    let (body, topology_index, point) = resolve(doc, &input, component, &then, outline)?;
    if !model.result(body.feature).is_some_and(|r| !r.skipped && !r.stale && r.error.is_none()) {
        return Err(bad(COMMAND, "the source feature did not build at this checkpoint"));
    }
    if then.input == "edges" && solidcraft_doc::lost_blend_picks(doc, &input, old).map_err(|e| bad(COMMAND, e.to_string()))?.contains(&index) {
        return Err(bad(COMMAND, "this pick was already lost at the checkpoint"));
    }
    let live = s.model.state_before(id);
    let source = single(live.bodies.iter().filter(|b| {
        !b.body.is_mesh()
            && b.feature == body.feature
            && b.name == body.name
            && b.source_name == body.source_name
            && s.doc.model_body_component(b) == component
    }))
    .ok_or_else(|| bad(COMMAND, "the original input body is unavailable or ambiguous"))?;
    if !s.model.result(source.feature).is_some_and(|r| !r.skipped && !r.stale && r.error.is_none()) {
        return Err(bad(COMMAND, "the current source feature did not build"));
    }
    if outline && now.input == "edges" {
        samples(source)?;
    }
    let still_present = if now.input == "edges" {
        !solidcraft_doc::lost_blend_picks(&s.doc, &live, current).map_err(|e| bad(COMMAND, e.to_string()))?.contains(&index)
    } else {
        naming::face_on_body(source, now.name, now.point).is_some()
    };
    if still_present {
        return Err(bad(COMMAND, "this particular pick still resolves"));
    }
    let frame = doc.placed_body_frame(body, &placement);
    let mut result = PickEvidence {
        checkpoint,
        feature: id,
        input: now.input.into(),
        index,
        name: now.name.into(),
        component,
        path,
        body: body.name.clone(),
        source_feature: body.feature,
        topology_index,
        point_mm: world(&frame, point),
        before: Vec::new(),
        now: Vec::new(),
        param_warnings: Vec::new(),
    };
    if outline {
        result.before = lines(body, &frame, Some((now.input, topology_index)))?;
        result.now = lines(source, &s.doc.placed_body_frame(source, &current_placement), None)?;
    }
    Ok(result)
}
