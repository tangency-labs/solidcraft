//! Project To Surface expands the picks once, before making any links. The order of the
//! first picks determines the order of the links even when selections overlap.

use super::*;
use crate::schema::sketch_project::{SurfaceSource, SurfaceTarget};
use solidcraft_doc::{ModelBody, ModelState};
use std::collections::{HashMap, HashSet};

const CMD: &str = "sketch.project_to_surface";
const MAX_PAIRS: usize = 500;

#[derive(Clone, PartialEq, Eq, Hash)]
enum Input {
    Curve(u64, String),
    // A crossing can leave only part of a sketch curve on the boundary.
    Profile(u64, Vec<String>, Vec<solidcraft_doc::SidedCurve>),
    Edge(String, String),
}

/// What the sources land on.
enum Target {
    Face(String, Vec3),
    /// An origin or construction plane, as a link names it.
    Plane(LinkSource),
}

impl Input {
    fn on(&self, target: &Target, direction: SurfaceDirection, past_edge: bool) -> Result<LinkSource> {
        match (target, self) {
            (Target::Face(body, at), _) => Ok(self.on_face(body.clone(), *at, direction, past_edge)),
            (Target::Plane(plane), Self::Curve(sketch, curve)) => {
                Ok(LinkSource::OnPlane { sketch: *sketch, curve: curve.clone(), plane: Box::new(plane.clone()), direction })
            }
            (Target::Plane(_), _) => {
                Err(bad(CMD, "a plane takes whole sketch curves only, not model edges, model faces or a profile cut by crossing curves"))
            }
        }
    }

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

fn targets(st: &ModelState, faces: Vec<SurfaceTarget>) -> Result<Vec<(String, Vec3)>> {
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for SurfaceTarget { body, face } in faces {
        let b = model_body(st, &body)?;
        let index = face_index(b, face.0)?;
        if seen.insert((body.clone(), index)) {
            targets.push((body, face.0));
        }
    }
    Ok(targets)
}

fn target_planes(s: &Session, p: &Value) -> Result<Vec<Target>> {
    let mut planes: Vec<LinkSource> = Vec::new();
    for name in ProjectToSurfaceParams::target_planes(p).map_err(|why| bad(CMD, why))?.unwrap_or_default() {
        let plane = plane_source(s, &name.0, CMD)?;
        if matches!(&plane, LinkSource::Plane { name } if cad_values::Plane::named(name).is_none()) {
            return Err(bad(CMD, format!("unknown plane `{}`: XY, XZ, YZ or a construction plane", name.0)));
        }
        if !planes.contains(&plane) {
            planes.push(plane);
        }
    }
    Ok(planes.into_iter().map(Target::Plane).collect())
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
            if pairs > MAX_PAIRS {
                return Err(bad(CMD, "select at most 500 combinations of source curves and target faces"));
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
                    if sk.curve_index(&curve).is_none() {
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
                    if sk.curves.iter().all(|c| c.construction) {
                        return Err(bad(CMD, format!("sketch {id} has no non-construction curves")));
                    }
                    for c in sk.curves.iter().filter(|c| !c.construction) {
                        add(Input::Curve(id, c.id.clone()))?;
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
    if list.is_empty() || list.len() > MAX_PAIRS {
        return Err(bad(CMD, "`curves` must list 1…500 curves"));
    }
    let mut out = Vec::with_capacity(list.len());
    for v in list {
        let LinkSource::SketchCurve { sketch, curve } = source(s, v, CMD)? else {
            return Err(bad(CMD, "each entry must be {sketch, curve}"));
        };
        if sketch_store::read(&s.doc, sketch)?.curve_index(&curve).is_none() {
            return Err(bad(CMD, format!("unknown curve `{curve}` in sketch {sketch}")));
        }
        out.push(Input::Curve(sketch, curve));
    }
    Ok(out)
}

/// A curve goes on past the edge of one face, on that face's surface. On several faces the
/// continuations could overlap on a neighbour, and only whole sketch curves are continued: a
/// profile's trimmed spans and model edges are not.
fn check_past_edge(sources: &[Input], targets: &[Target]) -> Result<()> {
    if !matches!(targets, [Target::Face(..)]) {
        return Err(bad(CMD, "`past_edge` works with one target face; choose one face or leave `past_edge` out"));
    }
    if sources.iter().any(|i| !matches!(i, Input::Curve(..))) {
        return Err(bad(
            CMD,
            "`past_edge` works with whole sketch curves only, not with model edges, model faces or a profile cut by crossing curves",
        ));
    }
    Ok(())
}

pub(super) fn project_to_surface(s: &mut Session, p: &Value) -> Result<Value> {
    let (picks, faces) = ProjectToSurfaceParams::selections(p).map_err(|why| bad(CMD, why))?;
    let id = sketch_store::active(s).ok_or_else(|| EngineError::Other("no sketch is being edited".into()))?;
    let before = s.model.state_before(id);
    let mut bodies = Vec::new();
    for pick in picks.iter().flatten() {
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
    bodies.extend(str_(p, "body"));
    bodies.extend(faces.iter().flatten().map(|t| t.body.as_str()));
    let doc = placed_candidate(s, &s.doc);
    let state = state_for_sketch(s, &doc, id, &before, &bodies)?;
    let planes = target_planes(s, p)?;
    let faces = if let Some(faces) = faces {
        targets(&state, faces)?
    } else if p.get("face").is_none() && !planes.is_empty() {
        Vec::new()
    } else {
        let at = p.get("face").and_then(vec3).ok_or_else(|| bad(CMD, "`face` must be a point [x,y,z] on the target face"))?;
        let body = str_(p, "body").unwrap_or("");
        if picks.is_some() && !body.is_empty() {
            face_index(model_body(&state, body)?, at)?;
        }
        vec![(body.to_string(), at)]
    };
    let targets: Vec<Target> = faces.into_iter().map(|(body, at)| Target::Face(body, at)).chain(planes).collect();
    let direction = match p.get("direction") {
        None => SurfaceDirection::Sketch,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("sketch") => SurfaceDirection::Sketch,
        Some(Value::String(d)) if d.eq_ignore_ascii_case("curve") => SurfaceDirection::Curve,
        Some(_) => return Err(bad(CMD, "`direction` must be sketch or curve")),
    };
    let past_edge = match p.get("past_edge") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(CMD, "`past_edge` must be true or false")),
    };
    let sources = match picks {
        Some(picks) => inputs(s, &state, picks, targets.len())?,
        None => individual_curves(s, p)?,
    };
    if sources.len().saturating_mul(targets.len()) > MAX_PAIRS {
        return Err(bad(CMD, "select at most 500 combinations of source curves and target faces"));
    }
    if past_edge {
        check_past_edge(&sources, &targets)?;
    }
    let count = sources.len();
    let result = sketch_store::update(s, id, |s, doc, sk| {
        refresh(s, doc, id, sk);
        let mut links: Vec<LinkMade> = Vec::new();
        let mut cut_at_edge = Vec::new();
        let mut skipped = Vec::new();
        let mut first_error = None;
        for input in sources {
            let start = links.len();
            let mut miss = None;
            for target in &targets {
                let src = input.on(target, direction, past_edge)?;
                check_link_source(s, id, &src, CMD)?;
                match add_reported_link(s, doc, id, sk, CMD, LinkKind::Project, src) {
                    Ok((made, cut)) => {
                        if cut {
                            cut_at_edge.push(made.link.clone());
                        }
                        links.push(made);
                    }
                    Err(e) if misses_the_face(&e) => {
                        miss.get_or_insert_with(|| e.to_string());
                        first_error.get_or_insert(e);
                    }
                    Err(e) => return Err(e),
                }
            }
            // A curve across a seam need not land on every selected face.
            if links.len() == start
                && let Some(reason) = miss
            {
                skipped.push(input.skipped(reason));
            }
        }
        if links.is_empty() {
            return Err(first_error.unwrap_or_else(|| bad(CMD, "no curves to project")));
        }
        let warning = (!skipped.is_empty()).then(|| {
            let names: Vec<&str> = skipped.iter().map(|c| c.curve.as_str()).collect();
            let what = if targets.len() == 1 { "the face" } else { "all selected faces" };
            format!("{} of {count} curves miss {what} and were left out: {}", skipped.len(), names.join(", "))
        });
        Ok(ProjectToSurfaceResult { links, skipped, warning, cut_at_edge, created: None, param_warnings: Vec::new() })
    })?;
    reply(CMD, result)
}
