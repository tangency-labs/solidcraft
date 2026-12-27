//! A Patch of a planar 3D sketch loop takes the loop's exact arcs since #33073. 0.69.0 and older
//! patched the arcs' display samples, so such a patch had an edge per sample, and a later step that
//! picked one of its edges (or the side a Thicken raised on it) saved that edge's number among all
//! of them: `F3:blend(F2:face:0~57)` is the straight side of a half disc of 112 samples. The exact
//! patch has two edges, and the name found nothing (#36574).
//!
//! This step works out both patches, as the old build made it and as this one does, and rewrites
//! each saved number to the edge that lies there now: a straight side to itself, a sample to the arc
//! it was a sample of. Only picks made on the patch as it was built are rewritten; where a feature
//! changed the sheet before the pick, or loops patched together disagree, the name stays as saved.
//! Names kept outside the timeline (a joint on a side, a coloured face) are rewritten the same way. A
//! design saved rolled back, or with the patch suppressed, is worked out as if it weren't. Where such a
//! name outside the timeline changes, the model the old build saved is not shown or kept: it has the
//! faces by their old numbers.
//!
//! The nightly of 2026-12-22 already patched the exact arcs, so its designs are left alone.
//!
//! A tangent chain stopped at the first sample that turned more than a chain follows, so a Fillet or
//! Chamfer picked on a line that runs smoothly into an arc took the line and at most a sample at each
//! end. On the exact arc it would run on round the whole outline. Such a feature is saved with
//! `tangent_chain: false`, so it stays on the edges it was picked on. What else it was picked on may
//! have a chain of its own (the rim of a boss): those edges are added to its picks. Where they can't
//! be (a radius that varies along the chain), the step is left asking for its edges.
//!
//! Designs with no such patch, or no such pick, are left as they are. The last release warns about
//! the newer format number and opens the design; it cannot find the picks by their new names.
use crate::{Document, FeatureKind, ModelBody, ModelState};
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_geom::prelude::*;
use std::collections::BTreeMap;

/// The farthest an old edge's ends lie from the edge that replaced it (mm): the reach the ends of a
/// loop's curves are joined within.
const REACH: f64 = 1e-5;

/// An edge number in a saved name: `F2:face:0~57`, whole or inside the name of the face a feature
/// made on that edge (`F3:blend(F2:face:0~57)`).
struct Numbered<'a> {
    /// The feature the edge was picked for or raised a face in: `None` when the name is the whole
    /// string, so it is the feature that saved it.
    maker: Option<u64>,
    number: &'a str,
    /// Where `number` starts in the string.
    at: usize,
}

/// The numbered edges of patch `stem` (`F2:face:0~`) in `s`. An edge shared with another face
/// (`F1:side|F2:face:0~2`) is numbered among those alone, and is none of them.
fn numbered<'a>(s: &'a str, stem: &str) -> Vec<Numbered<'a>> {
    let mut out = Vec::new();
    for (start, _) in s.match_indices(stem) {
        let at = start + stem.len();
        let (Some(before), Some(rest)) = (s.get(..start), s.get(at..)) else { continue };
        let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        let (Some(number), Some(after)) = (rest.get(..digits), rest.get(digits..)) else { continue };
        if number.is_empty() {
            continue;
        }
        if before.is_empty() && after.is_empty() {
            out.push(Numbered { maker: None, number, at });
        } else if after.starts_with(')')
            && let Some(role) = before.strip_suffix('(')
            && let Some((id, _)) = role.rsplit_once(':')
            && let Some(id) = id.rsplit(|c: char| !c.is_ascii_alphanumeric()).next()
            && let Some(Ok(id)) = id.strip_prefix('F').map(str::parse)
        {
            out.push(Numbered { maker: Some(id), number, at });
        }
    }
    out
}

/// Every string of a feature that can name an edge or a face. A vertex's own number reads the same
/// (`F2:face:0~3`) and counts corners, so names kept as vertices are left alone.
fn visit(v: &mut Value, f: &mut dyn FnMut(&mut String)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => a.iter_mut().for_each(|v| visit(v, f)),
        Value::Object(o) => o.iter_mut().filter(|(k, _)| !k.contains("vert")).for_each(|(_, v)| visit(v, f)),
        _ => {}
    }
}

/// Every such string of a saved feature: its own name is the user's text.
fn visit_feature(feature: &mut Value, f: &mut dyn FnMut(&mut String)) {
    let parts = feature.as_object_mut().into_iter().flatten().filter(|(k, _)| k.as_str() != "name");
    parts.for_each(|(_, v)| visit(v, f));
}

/// Every such string the design keeps outside its timeline: joints, face colours and the like.
fn visit_rest(design: &mut Value, f: &mut dyn FnMut(&mut String)) {
    let text = |k: &str| matches!(k, "features" | "name" | "metadata" | "notes" | "param_comments");
    let parts = design.as_object_mut().into_iter().flatten().filter(|(k, _)| !text(k));
    parts.for_each(|(_, v)| visit(v, f));
}

/// The first `upto` features of `doc` worked out: as saved, and with none of them suppressed where some are.
fn worked_out(mut doc: Document, upto: usize) -> Vec<crate::Model> {
    let work = |doc: &Document| {
        let mut model = crate::Model::new();
        model.evaluate(doc);
        model
    };
    doc.marker = Some(upto);
    let mut out = vec![work(&doc)];
    if doc.features.iter().take(upto).any(|f| f.suppressed) {
        doc.features.iter_mut().for_each(|f| f.suppressed = false);
        out.push(work(&doc));
    }
    out
}

/// One loop as a sheet, with its edges' names as feature `id`'s patch gives them.
fn sheet(id: u64, p: &solidcraft_sketch::Profile3D) -> Option<(ModelBody, Vec<String>)> {
    let body = solidcraft_kernel::patch_region(&p.plane, &p.region).ok()?;
    let body = ModelBody::new(String::new(), body, id);
    let names = crate::naming::edge_names_from(&body, &[format!("F{id}:face:0")]);
    Some((body, names))
}

/// Whether two sheets have the same edges, whatever order they come in.
fn same_edges(a: &ModelBody, b: &ModelBody) -> bool {
    let middles = |b: &ModelBody| {
        let edges = b.body.edge_faces_and_points();
        edges.iter().map(|(_, ps)| ps.iter().fold(Vec3::ZERO, |sum, p| sum + *p) * (1.0 / ps.len().max(1) as f64)).collect::<Vec<_>>()
    };
    let (a, b) = (middles(a), middles(b));
    a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| p.dist(*q) <= REACH))
}

/// The names of the bodies a saved feature works on.
fn bodies_of(feature: &Value) -> Vec<String> {
    let listed = feature.get("bodies").and_then(Value::as_array).into_iter().flatten();
    listed.chain(feature.get("body")).filter_map(Value::as_str).map(str::to_owned).collect()
}

/// Whether `name`, holding the edge number of patch `F{id}` that `n` is, runs along the sheet's
/// outline: the edge itself, the side a feature raised on it, or that side's edge with the sheet or
/// its offset. Another edge of the side (a corner, the rim of a hole) has a chain of its own.
fn along_outline(name: &str, n: &Numbered, id: u64) -> bool {
    let sheet = format!("F{id}:face:0");
    match name.split_once('|') {
        None => true,
        Some((a, b)) => {
            let other = if n.at < a.len() { b } else { a };
            other == sheet || other.strip_suffix(')').is_some_and(|o| o.ends_with(&format!("({sheet}")))
        }
    }
}

/// A Fillet or Chamfer that follows tangent chains, with picks whose chains stopped short.
#[derive(Default)]
struct Short {
    edges: Vec<usize>,
    faces: Vec<usize>,
}

fn strings(feature: &Value, key: &str) -> Vec<String> {
    feature.get(key).and_then(Value::as_array).into_iter().flatten().map(|n| n.as_str().unwrap_or_default().to_owned()).collect()
}

/// The middle of an edge's drawn line, never one of its ends, where other edges are as near.
fn middle(line: &[Vec3]) -> Option<Vec3> {
    let last = line.len().checked_sub(1)?;
    Some((*line.get(last / 2)? + *line.get(line.len() / 2)?) * 0.5)
}

/// The edges feature `id` of `v` also blends by the tangent chains of its other picks: the point, name
/// and reference of each. `None` when a pick is not found, or the kernel can't tell.
fn others_chains(v: &Value, id: u64, short: &Short) -> Option<Vec<(Vec3, String, Value)>> {
    let feature = v.get("features")?.as_array()?.iter().find(|f| f.get("id").and_then(Value::as_u64) == Some(id))?;
    let (edges, faces) = (strings(feature, "edge_names"), strings(feature, "face_names"));
    if short.edges.len() == edges.len() && short.faces.len() == faces.len() {
        return Some(Vec::new());
    }
    let doc = serde_json::from_value::<Document>(v.clone()).ok()?;
    let place = doc.features.iter().position(|f| f.id == id)?;
    let component = doc.features.get(place)?.component;
    worked_out(doc.clone(), place).iter().find_map(|model| {
        let state = model.state();
        let state = crate::eval::state_in_frame(&doc, &state, component).ok()?;
        chains_in(&state, feature, short)
    })
}

/// [`others_chains`] of `feature` on the bodies of `state`.
fn chains_in(state: &ModelState, feature: &Value, short: &Short) -> Option<Vec<(Vec3, String, Value)>> {
    let (edges, faces) = (strings(feature, "edge_names"), strings(feature, "face_names"));
    let on = bodies_of(feature);
    let mut out = Vec::new();
    let (mut edges_found, mut faces_found) = (0, 0);
    for body in state.bodies.iter().filter(|b| !b.body.is_mesh() && (on.is_empty() || on.contains(&b.name))) {
        let names = crate::naming::edge_names(body);
        let picked: Vec<usize> = (0..names.len()).filter(|&e| names.get(e).is_some_and(|n| edges.contains(n))).collect();
        let lines = body.body.edge_faces_and_points();
        let mut seeds = Vec::new();
        for (k, name) in edges.iter().enumerate() {
            if let Some(e) = picked.iter().copied().find(|&e| names.get(e) == Some(name)) {
                edges_found += 1;
                if !short.edges.contains(&k) {
                    seeds.push(e);
                }
            }
        }
        // A picked face stands for its boundary.
        let mut taken = picked;
        for (f, name) in crate::naming::face_names(body).iter().enumerate() {
            let Some(k) = faces.iter().position(|n| n == name) else { continue };
            faces_found += 1;
            let boundary =
                lines.iter().enumerate().filter(|(_, (of, _))| of.iter().any(|&g| usize::try_from(g).is_ok_and(|g| g == f))).map(|(e, _)| e);
            let boundary: Vec<usize> = boundary.collect();
            if !short.faces.contains(&k) {
                seeds.extend(&boundary);
            }
            taken.extend(boundary);
        }
        for e in seeds {
            let at = middle(&lines.get(e)?.1)?;
            for more in body.blend_chain(e, at) {
                if taken.contains(&more) {
                    continue;
                }
                taken.push(more);
                let near = middle(&lines.get(more)?.1)?;
                let point = *solidcraft_kernel::blend_edge_middles(&body.body, &[near]).ok()?.first()?;
                let reference = crate::edge_refs(state, &Some(crate::BodyName(body.name.clone())), &[point]);
                out.push((point, names.get(more)?.clone(), serde_json::to_value(reference.first()?).ok()?));
            }
        }
    }
    (edges_found == edges.len() && faces_found == faces.len()).then_some(out)
}

/// Whether more edges can be added to what `feature` blends, each blended as the picked ones are.
fn takes_more(feature: &Value) -> bool {
    let plain = |key: &str| feature.get(key).is_none_or(Value::is_null);
    match feature.pointer("/style/type").and_then(Value::as_str) {
        None => plain("distance2") && plain("angle"),
        Some(style) => matches!(style, "constant" | "chord" | "curvature"),
    }
}

/// Keep feature `id` to the edges it blended (see the module's text).
fn stay(v: &mut Value, id: u64, short: &Short) {
    let more = others_chains(v, id, short);
    let features = v.get_mut("features").and_then(Value::as_array_mut);
    let Some(feature) = features.into_iter().flatten().find(|f| f.get("id").and_then(Value::as_u64) == Some(id)) else { return };
    let more = more.filter(|more| more.is_empty() || takes_more(feature));
    let Some(o) = feature.as_object_mut() else { return };
    o.insert("tangent_chain".into(), Value::Bool(false));
    let mut add = |key: &str, value: Value| {
        if let Some(list) = o.entry(key).or_insert_with(|| Value::Array(Vec::new())).as_array_mut() {
            list.push(value);
        }
    };
    let Some(more) = more else {
        // A name nothing has: the step says it lost an edge and asks for it.
        add("edges", serde_json::json!([0.0, 0.0, 0.0]));
        add("edge_names", Value::from(format!("F{id}:lost-tangent-chain")));
        o.remove("edge_refs");
        return;
    };
    for (point, name, reference) in more {
        add("edges", serde_json::json!([point.x, point.y, point.z]));
        add("edge_names", Value::from(name));
        add("edge_refs", reference);
    }
}

/// An edge of the sampled sheet on the exact one.
#[derive(Clone, PartialEq)]
struct Now {
    /// Its number there, empty when it is the only edge.
    number: String,
    /// Its tangent chain stopped short of what the chain takes now.
    runs_on: bool,
}

/// The exact sheets patch `id` makes of the sketch's loops, each with what the edges of the sampled
/// sheet are on it (by their old numbers, for the numbers in `wanted`).
fn renumbered(st: &ModelState, id: u64, sketch: u64, loops: &[usize], wanted: &[String]) -> Option<Vec<(ModelBody, BTreeMap<String, Now>)>> {
    let ss = st.sketch(sketch)?;
    let mut sampled = ss.sketch.clone();
    for wire in &mut sampled.wires {
        wire.arc = None;
    }
    let sampled = solidcraft_sketch::find_planar_3d_profiles(&sampled, ss.plane);
    let curves = |p: &solidcraft_sketch::Profile3D| {
        let mut ids: Vec<String> = p.outer_curves.iter().chain(p.hole_curves.iter().flatten()).cloned().collect();
        ids.sort_unstable();
        ids
    };
    let stem = format!("F{id}:face:0~");
    let mut out = Vec::new();
    for &i in loops {
        let now = ss.profiles_3d.get(i)?;
        let then = sampled.get(i).filter(|then| curves(then) == curves(now))?;
        let (new, new_names) = sheet(id, now)?;
        let (old, old_names) = sheet(id, then)?;
        let old_edges = old.body.edge_faces_and_points();
        let mut map = BTreeMap::new();
        // The new edge an old one lies on: both its ends do, and of two such (an arc and its chord)
        // the one its middle is on.
        let lies_on = |edge: usize| {
            let (_, points) = old_edges.get(edge)?;
            let (&a, &b) = (points.first()?, points.last()?);
            let middle = (a + b) * 0.5;
            let off = |e: usize, p: Vec3| solidcraft_kernel::edge_distance(&new.body, e, p).ok().flatten().unwrap_or(f64::INFINITY);
            (0..new_names.len()).filter(|&e| off(e, a) <= REACH && off(e, b) <= REACH).min_by(|&x, &y| off(x, middle).total_cmp(&off(y, middle)))
        };
        let places: Vec<Option<usize>> = (0..old_names.len()).map(lies_on).collect();
        for number in wanted {
            let Some(edge) = old_names.iter().position(|n| n.strip_prefix(&stem) == Some(number)) else { continue };
            let Some(on) = places.get(edge).copied().flatten() else { continue };
            let Some(name) = new_names.get(on) else { continue };
            let (then, now) = (old.curve_chain(edge), new.curve_chain(on));
            let runs_on = now.len() > 1 && places.iter().enumerate().any(|(e, place)| place.is_some_and(|p| now.contains(&p)) && !then.contains(&e));
            map.insert(number.clone(), Now { number: name.strip_prefix(&stem).unwrap_or_default().to_owned(), runs_on });
        }
        out.push((new, map));
    }
    Some(out)
}

pub fn step(v: &mut Value) -> crate::Result<()> {
    if v.get(crate::format::PATCH_LOOPS_EXACT).and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    let Some(features) = v.get_mut("features").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    // Which patches of 3D loops have numbered edges picked, and the last feature they were picked for.
    let patches: Vec<u64> = features
        .iter()
        .filter(|f| f.get("profiles_3d").and_then(Value::as_array).is_some_and(|loops| !loops.is_empty()))
        .filter_map(|f| f.get("id")?.as_u64())
        .collect();
    let place: BTreeMap<u64, usize> = features.iter().enumerate().filter_map(|(i, f)| Some((f.get("id")?.as_u64()?, i))).collect();
    let mut picked: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let mut last = 0;
    let mut note = |id: u64, stem: &str, s: &str, index: usize| {
        for n in numbered(s, stem) {
            let numbers = picked.entry(id).or_default();
            if !numbers.iter().any(|m| m == n.number) {
                numbers.push(n.number.to_owned());
            }
            last = last.max(n.maker.and_then(|m| place.get(&m).copied()).unwrap_or(index));
        }
    };
    for &id in &patches {
        let stem = format!("F{id}:face:0~");
        for (index, feature) in features.iter_mut().enumerate() {
            visit_feature(feature, &mut |s| note(id, &stem, s, index));
        }
    }
    let end = features.len();
    for &id in &patches {
        let stem = format!("F{id}:face:0~");
        visit_rest(v, &mut |s| note(id, &stem, s, end));
    }
    if picked.is_empty() {
        return Ok(());
    }
    // Deserialize directly: calling the public reader here would reenter upgrades.
    let Ok(doc) = serde_json::from_value::<Document>(v.clone()) else {
        return Ok(());
    };
    let has_arcs = |sketch: u64| {
        doc.features
            .iter()
            .any(|f| f.id == sketch && matches!(&f.kind, FeatureKind::Sketch { sketch, .. } if sketch.wires.iter().any(|w| w.arc.is_some())))
    };
    let jobs: Vec<(u64, u64, Vec<usize>)> = doc
        .features
        .iter()
        .filter(|f| picked.contains_key(&f.id))
        .filter_map(|f| match &f.kind {
            FeatureKind::Patch { sketch: Some(sketch), profiles_3d, .. } if has_arcs(sketch.0) => Some((f.id, sketch.0, profiles_3d.clone())),
            _ => None,
        })
        .collect();
    if jobs.is_empty() {
        return Ok(());
    }
    let used: BTreeMap<u64, Vec<String>> =
        v.get("features").and_then(Value::as_array).into_iter().flatten().filter_map(|f| Some((f.get("id")?.as_u64()?, bodies_of(f)))).collect();
    // Only what that feature was given is needed, nothing after it.
    let models = worked_out(doc, last);
    let mut shorts: BTreeMap<u64, Short> = BTreeMap::new();
    for (id, sketch, loops) in jobs {
        let Some(wanted) = picked.get(&id) else { continue };
        let built: Vec<_> = models.iter().filter_map(|m| Some((m, renumbered(&m.state_before(id), id, sketch, &loops, wanted)?))).collect();
        let (stem, whole) = (format!("F{id}:face:0~"), format!("F{id}:face:0"));
        // What an edge picked for feature `on` is now (`None`: picked on the finished design). Of loops patched
        // together, the one whose sheet that feature works on counts, or all of them when it names no such sheet.
        let now_in = |model: &crate::Model, sheets: &[(ModelBody, BTreeMap<String, Now>)], on: Option<u64>, number: &str| -> Option<Now> {
            let before = on.map_or_else(|| model.state(), |on| model.state_before(on));
            let names = on.and_then(|on| used.get(&on));
            let named = |b: &ModelBody| names.is_some_and(|names| names.contains(&b.name));
            let is = |sheet: &ModelBody, by_name: bool| before.bodies.iter().any(|b| (!by_name || named(b)) && same_edges(b, sheet));
            let by_name = sheets.iter().any(|(sheet, _)| is(sheet, true));
            // It works on the patch's sheet, which a feature changed: another body with the old outline is not meant.
            if !by_name && before.bodies.iter().any(|b| named(b) && crate::naming::face_names(b).contains(&whole)) {
                return None;
            }
            let mut found: Option<&Now> = None;
            for (sheet, map) in sheets {
                if by_name && !is(sheet, true) {
                    continue;
                }
                let Some(new) = map.get(number) else { continue };
                if !is(sheet, by_name) || found.is_some_and(|f| f != new) {
                    return None;
                }
                found = Some(new);
            }
            found.cloned()
        };
        let now = |on: Option<u64>, number: &str| built.iter().find_map(|(model, sheets)| now_in(model, sheets, on, number));
        let rewrite = |s: &mut String, own: Option<u64>| {
            let edits: Vec<(usize, usize, String)> =
                numbered(s, &stem).into_iter().filter_map(|n| Some((n.at, n.number.len(), now(n.maker.or(own), n.number)?.number))).collect();
            // From the end, so the places before stay where they are.
            for (at, len, new) in edits.into_iter().rev() {
                // An edge that is the only one now has no number, nor the mark before it.
                let from = if new.is_empty() { at.saturating_sub(1) } else { at };
                s.replace_range(from..at + len, &new);
            }
        };
        let mut renumbered = false;
        visit_rest(v, &mut |s| {
            let saved = s.clone();
            rewrite(s, None);
            renumbered |= *s != saved;
        });
        if renumbered && let Some(design) = v.as_object_mut() {
            design.insert(crate::format::FACES_RENUMBERED.into(), Value::Bool(true));
        }
        for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
            let Some(own) = feature.get("id").and_then(Value::as_u64) else { continue };
            if matches!(feature.get("type").and_then(Value::as_str), Some("fillet" | "chamfer"))
                && feature.get("tangent_chain").and_then(Value::as_bool) != Some(false)
            {
                let short = |key: &str| -> Vec<usize> {
                    let stops = |name: &String| {
                        matches!(numbered(name, &stem).as_slice(), [n] if along_outline(name, n, id)
                            && now(n.maker.or(Some(own)), n.number).is_some_and(|now| now.runs_on))
                    };
                    strings(feature, key).iter().enumerate().filter(|(_, name)| stops(name)).map(|(k, _)| k).collect()
                };
                let (edges, faces) = (short("edge_names"), short("face_names"));
                if !edges.is_empty() || !faces.is_empty() {
                    let all = shorts.entry(own).or_default();
                    all.edges.extend(edges);
                    all.faces.extend(faces);
                }
            }
            visit_feature(feature, &mut |s| rewrite(s, Some(own)));
        }
    }
    // In the order they are built: each is worked out on what the ones before it leave.
    let mut order: Vec<u64> = shorts.keys().copied().collect();
    order.sort_by_key(|id| place.get(id));
    for id in order {
        if let Some(short) = shorts.get(&id) {
            stay(v, id, short);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_patch_s_own_numbered_edges_are_read() {
        let read = |s: &str| numbered(s, "F2:face:0~").iter().map(|n| (n.maker, n.number.to_owned())).collect::<Vec<_>>();
        assert_eq!(read("F2:face:0~57"), [(None, "57".to_owned())]);
        assert_eq!(read("F3:blend(F2:face:0~57)|F3:inner(F2:face:0)"), [(Some(3), "57".to_owned())]);
        assert_eq!(read("F4:blend(F3:blend(F2:face:0~5)|F3:blend(F2:face:0~6)~1)"), [(Some(3), "5".to_owned()), (Some(3), "6".to_owned())]);
        // An edge between two faces is numbered among those between the same two; F12 is another feature.
        assert_eq!(read("F1:side|F2:face:0~2"), []);
        assert_eq!(read("F3:blend(F1:side|F2:face:0~2)"), []);
        assert_eq!(read("F12:face:0~2"), []);
        assert_eq!(read("F2:face:0"), []);
    }
}
