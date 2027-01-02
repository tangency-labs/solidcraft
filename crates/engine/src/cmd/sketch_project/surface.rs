//! Project To Surface expands the picks once, before making any links. The order of the
//! first picks determines the order of the links even when selections overlap.

use super::*;
use crate::cmd::{RefForm, ref_form};
use crate::schema::sketch_project::SurfaceSource;
use solidcraft_doc::{ModelBody, ModelState};
use std::collections::{HashMap, HashSet};

const CMD: &str = "sketch.project_to_surface";
/// A face projected onto: its body (empty: any body the point is on) and a point on it.
type Target = (String, Vec3);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Input {
    Curve(u64, String),
    // A crossing can leave only part of a sketch curve on the boundary.
    Profile(u64, Vec<String>, Vec<solidcraft_doc::SidedCurve>),
    Edge(String, String),
}

impl Input {
    fn on_face(&self, body: String, at: Vec3, direction: SurfaceDirection, past_edge: bool) -> LinkSource {
        match self {
            Self::Curve(sketch, curve) => {
                LinkSource::OnSurface { sketch: *sketch, curve: curve.clone(), body, at, direction, past_edge, whole: false, fitted_turns: false }
            }
            Self::Profile(sketch, boundary, sides) => {
                LinkSource::ProfileOnSurface { sketch: *sketch, boundary: boundary.clone(), sides: sides.clone(), body, at, direction }
            }
            Self::Edge(source_body, edge) => LinkSource::EdgeOnSurface { source_body: source_body.clone(), edge: edge.clone(), body, at },
        }
    }

    fn skipped(self, reason: String) -> SkippedCurve {
        let (sketch, curve) = match self {
            Self::Curve(id, name) => (Some(id), name),
            Self::Profile(id, boundary, _) => (Some(id), format!("profile ({})", boundary.join(", "))),
            Self::Edge(body, edge) => (None, format!("{body} / {edge}")),
        };
        SkippedCurve { sketch, curve, reason }
    }
}

fn model_body<'a>(st: &'a ModelState, name: &str) -> Result<&'a ModelBody> {
    st.body(name).ok_or_else(|| bad(CMD, format!("unknown body `{name}` before the receiving sketch")))
}

fn face_index(b: &ModelBody, at: Vec3) -> Result<usize> {
    b.body.face_within(at, solidcraft_doc::pick_reach(b))?.ok_or_else(|| bad(CMD, format!("no face of {} at the point", b.name)))
}

/// The faces `sketch.project_to_surface` projects onto, each its body (empty: any body the point is
/// on) and a point on it: `face`, on `body`, then the `faces`, each `{face, body?}` (#41886). The
/// same face given twice in the same words counts once.
fn target_faces(p: &Value) -> Result<Vec<Target>> {
    const FACES: &str = "`faces` must list 1…100 faces, each {face: [x,y,z], body?}";
    let mut faces = Vec::new();
    let more = p.get("faces").filter(|v| !v.is_null());
    if more.is_none() || p.get("face").is_some() {
        let at = p.get("face").and_then(vec3).ok_or_else(|| bad(CMD, "`face` must be a point [x,y,z] on the target face"))?;
        faces.push((str_(p, "body").unwrap_or("").to_string(), at));
    }
    if let Some(more) = more {
        let list = more.as_array().filter(|list| (1..=MAX_TARGET_FACES).contains(&list.len())).ok_or_else(|| bad(CMD, FACES))?;
        for v in list {
            let Ok(RefForm::Face { body, at }) = ref_form(v) else { return Err(bad(CMD, FACES)) };
            if !faces.contains(&(body.clone(), at)) {
                faces.push((body, at));
            }
        }
    }
    Ok(faces)
}

/// The `faces` for picked `sources`: one on a named body must be there, and two points on one face
/// count once.
fn picked_targets(st: &ModelState, faces: Vec<Target>) -> Result<Vec<Target>> {
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for (body, at) in faces {
        if body.is_empty() || seen.insert((body.clone(), face_index(model_body(st, &body)?, at)?)) {
            targets.push((body, at));
        }
    }
    Ok(targets)
}

fn inputs(s: &Session, st: &ModelState, picks: Vec<SurfaceSource>, target_count: usize) -> Result<Vec<Input>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut names = HashMap::new();
    let mut pairs = 0usize;
    let mut add = |input: Input| -> Result<()> {
        if seen.insert(input.clone()) {
            let curves = match &input {
                Input::Profile(_, boundary, _) => boundary.len(),
                _ => 1,
            };
            pairs = pairs.saturating_add(curves.saturating_mul(target_count));
            out.push(input);
            if pairs > MAX_PROJECTED_ENTITIES {
                return Err(bad(CMD, format!("`sources` onto {target_count} faces: at most {MAX_PROJECTED_ENTITIES} curves times faces")));
            }
        }
        Ok(())
    };
    for pick in picks {
        let (body, indices) = match pick {
            SurfaceSource::Sketch { sketch, curve, profile } => {
                let id = source_sketch(s, &sketch.0, sketch_store::active(s), CMD)?;
                let sk = sketch_store::read(&s.doc, id)?;
                if let Some(curve) = curve {
                    if sk.curve_index(&curve).is_none() && sk.wire_index(&curve).is_none() {
                        return Err(bad(CMD, format!("unknown curve `{curve}` in sketch {id}")));
                    }
                    add(Input::Curve(id, curve))?;
                } else if let Some(index) = profile {
                    let ss = st.sketch(id).ok_or_else(|| bad(CMD, format!("no solved sketch {id}")))?;
                    let profile = ss.profiles.get(index).ok_or_else(|| bad(CMD, format!("unknown profile {index} in sketch {id}")))?;
                    if let Some((outer, holes)) = profile.whole_curve_boundaries() {
                        for curve in outer.into_iter().chain(holes.into_iter().flatten()) {
                            add(Input::Curve(id, curve))?;
                        }
                    } else {
                        let mut boundary = profile.curve_ids();
                        boundary.sort();
                        boundary.dedup();
                        add(Input::Profile(id, boundary, solidcraft_doc::project::profile_sides(ss, index)))?;
                    }
                } else {
                    // Its 3D curves too, but no 3D points or brush strokes.
                    let wires = sk.wires.iter().filter(|w| w.pts.len() > 1 && w.ink_diameter.is_none()).map(|w| &w.id);
                    let mut whole = sk.curves.iter().filter(|c| !c.construction).map(|c| &c.id).chain(wires).peekable();
                    if whole.peek().is_none() {
                        return Err(bad(CMD, format!("sketch {id} has no non-construction curves")));
                    }
                    for curve in whole {
                        add(Input::Curve(id, curve.clone()))?;
                    }
                }
                continue;
            }
            SurfaceSource::Edge { body, edge } => {
                let b = model_body(st, &body)?;
                let (_, index) = solidcraft_kernel::comb_edge_near(&b.body, edge.0)?
                    .filter(|(dist, _)| *dist <= solidcraft_doc::pick_reach(b))
                    .ok_or_else(|| bad(CMD, format!("no edge of {body} at the point")))?;
                (b, vec![index])
            }
            SurfaceSource::Face { body, face } => {
                let b = model_body(st, &body)?;
                let index = face_index(b, face.0)?;
                (b, b.body.rim_edges(&[index])?)
            }
        };
        if indices.is_empty() {
            return Err(bad(CMD, format!("the face of {} has no boundary edges", body.name)));
        }
        let edges = names.entry(body.name.clone()).or_insert_with(|| solidcraft_doc::naming::edge_names(body));
        for index in indices {
            let name = edges
                .get(index)
                .filter(|name| !name.is_empty())
                .ok_or_else(|| bad(CMD, format!("edge {index} of {} has no persistent name", body.name)))?;
            add(Input::Edge(body.name.clone(), name.clone()))?;
        }
    }
    Ok(out)
}

fn individual_curves(s: &Session, p: &Value) -> Result<Vec<Input>> {
    let list = p.get("curves").and_then(Value::as_array).ok_or_else(|| bad(CMD, "`curves` must list {sketch, curve}"))?;
    if list.is_empty() || list.len() > 500 {
        return Err(bad(CMD, "`curves` must list 1…500 curves"));
    }
    let mut out = Vec::with_capacity(list.len());
    for v in list {
        let LinkSource::SketchCurve { sketch, curve } = source(s, v, CMD)? else {
            return Err(bad(CMD, "each entry must be {sketch, curve}"));
        };
        // A curve that is not there is a bad request, not a miss: refused before anything is
        // projected, so it can't be listed as missing the face beside curves that land. A curve
        // of the sketch's plane or a 3D curve of the sketch (a wire) is there.
        let from = sketch_store::read(&s.doc, sketch)?;
        if from.curve_index(&curve).is_none() && from.wire_index(&curve).is_none() {
            return Err(bad(CMD, format!("unknown curve `{curve}` in sketch {sketch}")));
        }
        out.push(Input::Curve(sketch, curve));
    }
    Ok(out)
}

/// Only whole curves of a sketch go on past the face's edge or along the face's normal: a
/// profile's trimmed spans and model edges do not.
fn check_whole_curves(sources: &[Input], direction: SurfaceDirection, past_edge: bool) -> Result<()> {
    if sources.iter().all(|i| matches!(i, Input::Curve(..))) {
        return Ok(());
    }
    let others = "not with model edges, model faces or a profile cut by crossing curves";
    if direction == SurfaceDirection::FaceNormal {
        return Err(bad(CMD, format!("`direction` face_normal works with whole sketch curves only, {others}; use direction sketch for those")));
    }
    if past_edge {
        return Err(bad(CMD, format!("`past_edge` works with whole sketch curves only, {others}")));
    }
    Ok(())
}

/// The curves and edges of the picked `sources` and the faces they go onto, read in the model as it
/// is before the receiving sketch `id`.
fn picked(s: &Session, id: u64, picks: Vec<SurfaceSource>, faces: Vec<Target>) -> Result<(Vec<Input>, Vec<Target>)> {
    let before = s.model.state_before(id);
    let mut bodies = Vec::new();
    for pick in &picks {
        if let SurfaceSource::Edge { body, .. } | SurfaceSource::Face { body, .. } = pick {
            bodies.push(body.as_str());
        }
    }
    // An in-place edit can show a later revision of a source. Its pick point alone
    // cannot identify an edge or face on the earlier shape, even within pick reach.
    // Check the definitions before framing the picks or expanding a face into edges.
    if s.sketch_restore_marker().is_none() && s.doc.features.last().is_some_and(|f| f.id != id) {
        let shown = s.model.state();
        for &name in &bodies {
            let placed = world_body(s, name, None);
            let own = placed.as_ref().map_or(name, |b| b.own.as_str());
            if !shown.body(own).zip(before.body(own)).is_some_and(|(now, then)| now.body.same_shape(&then.body)) {
                return Err(bad(
                    CMD,
                    format!(
                        "The displayed geometry of {name} comes after the sketch in the timeline. Choose an earlier body or edit the sketch with the timeline rolled back."
                    ),
                ));
            }
        }
    }
    bodies.extend(faces.iter().map(|(body, _)| body.as_str()).filter(|body| !body.is_empty()));
    let doc = placed_candidate(s, &s.doc);
    let state = state_for_sketch(s, &doc, id, &before, &bodies)?;
    let targets = picked_targets(&state, faces)?;
    let sources = inputs(s, &state, picks, targets.len())?;
    Ok((sources, targets))
}

pub(super) fn project_to_surface(s: &mut Session, p: &Value) -> Result<Value> {
    let picks = ProjectToSurfaceParams::sources(p).map_err(|why| bad(CMD, why))?;
    let faces = target_faces(p)?;
    let direction = match p.get("direction") {
        None => SurfaceDirection::Sketch,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("sketch") => SurfaceDirection::Sketch,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("curve") => SurfaceDirection::Curve,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("face_normal") => SurfaceDirection::FaceNormal,
        Some(_) => return Err(bad(CMD, "`direction` must be sketch, curve or face_normal")),
    };
    let past_edge = match p.get("past_edge") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(CMD, "`past_edge` must be true or false")),
    };
    let editing = || sketch_store::active(s).ok_or_else(|| EngineError::Other("no sketch is being edited".into()));
    let (sources, faces) = match picks {
        Some(picks) => picked(s, editing()?, picks, faces)?,
        None => (individual_curves(s, p)?, faces),
    };
    if sources.len() * faces.len() > MAX_PROJECTED_ENTITIES {
        return Err(bad(CMD, format!("{} curves onto {} faces: at most {MAX_PROJECTED_ENTITIES} curves times faces", sources.len(), faces.len())));
    }
    check_whole_curves(&sources, direction, past_edge)?;
    let id = editing()?;
    // Each curve goes onto each face, so one that runs over several faces gets its piece on each.
    // A curve that misses every face (it lies beside them, seen along the direction) is left out and
    // named, so the curves that do land are still projected: a logo wider than the face, or a
    // rectangle whose sides run past it. Only when none lands is the command refused, with the
    // first curve's reason. Any other failure (a lost face, a projection that failed on a curve
    // that does land) refuses the command with its own reason: a curve is never dropped as a miss
    // when it did not miss.
    let mut out = Vec::new();
    let mut cut_at_edge = Vec::new();
    let mut skipped = Vec::new();
    let mut landed = 0;
    // One change to the sketch for them all: its other links are worked out again once, not once for
    // each curve and face.
    sketch_store::update(s, id, |s, doc, sk| {
        refresh(s, doc, id, sk);
        let mut first_error = None;
        for input in sources {
            let mut missed = None;
            let before = out.len();
            for (body, at) in &faces {
                let src = input.on_face(body.clone(), *at, direction, past_edge);
                check_link_source(s, id, &src, CMD)?;
                let src = own_part_source(s, src);
                let what = src.describe();
                match add_link_noting_cut(s, doc, id, sk, LinkKind::Project, src, None).map_err(|e| bad(CMD, format!("{what}: {e}"))) {
                    Ok((link, cut)) => {
                        if cut {
                            cut_at_edge.push(link.clone());
                        }
                        out.push(link_made(sk, link));
                    }
                    Err(e) if misses_the_face(&e) => {
                        missed.get_or_insert(e);
                    }
                    Err(e) => return Err(e),
                }
            }
            if out.len() > before {
                landed += 1;
            } else if let Some(e) = missed {
                skipped.push(input.skipped(e.to_string()));
                first_error.get_or_insert(e);
            }
        }
        match first_error {
            Some(e) if out.is_empty() => Err(e),
            _ => Ok(()),
        }
    })?;
    let warning = (!skipped.is_empty()).then(|| {
        let names: Vec<&str> = skipped.iter().map(|c| c.curve.as_str()).collect();
        let target = if faces.len() == 1 { "the face" } else { "the faces" };
        format!("{} of {} curves miss {target} and were left out: {}", skipped.len(), skipped.len() + landed, names.join(", "))
    });
    reply(CMD, ProjectToSurfaceResult { links: out, skipped, warning, cut_at_edge, created: None, param_warnings: Vec::new() })
}
