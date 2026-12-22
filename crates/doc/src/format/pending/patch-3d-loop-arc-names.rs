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
//!
//! A tangent chain stopped at the first sample that turned more than a chain follows, so a Fillet or
//! Chamfer picked on a line that runs smoothly into an arc took the line and at most a sample at each
//! end. On the exact arc it would run on round the whole outline. Such a feature is saved with
//! `tangent_chain: false`, so it stays on the edges it was picked on.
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

/// An edge of the sampled sheet on the exact one.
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
    for &id in &patches {
        let stem = format!("F{id}:face:0~");
        for (index, feature) in features.iter_mut().enumerate() {
            visit(feature, &mut |s| {
                for n in numbered(s, &stem) {
                    let numbers = picked.entry(id).or_default();
                    if !numbers.iter().any(|m| m == n.number) {
                        numbers.push(n.number.to_owned());
                    }
                    last = last.max(n.maker.and_then(|m| place.get(&m).copied()).unwrap_or(index));
                }
            });
        }
    }
    if picked.is_empty() {
        return Ok(());
    }
    // Deserialize directly: calling the public reader here would reenter upgrades.
    let Ok(mut doc) = serde_json::from_value::<Document>(v.clone()) else {
        return Ok(());
    };
    // Only what that feature was given is needed, nothing after it.
    doc.marker = Some(doc.marker.unwrap_or(usize::MAX).min(last));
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
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let Some(features) = v.get_mut("features").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    for (id, sketch, loops) in jobs {
        let Some(sheets) = picked.get(&id).and_then(|wanted| renumbered(&model.state_before(id), id, sketch, &loops, wanted)) else { continue };
        let stem = format!("F{id}:face:0~");
        // What an edge picked for feature `on` is now. Of loops patched together, the one whose
        // sheet that feature works on counts, or all of them when it names no such sheet.
        let now = |on: u64, number: &str| -> Option<&Now> {
            let before = model.state_before(on);
            let names = used.get(&on);
            let is = |sheet: &ModelBody, named: bool| {
                before.bodies.iter().any(|b| (!named || names.is_some_and(|names| names.contains(&b.name))) && same_edges(b, sheet))
            };
            let named = sheets.iter().any(|(sheet, _)| is(sheet, true));
            let mut found: Option<&Now> = None;
            for (sheet, map) in &sheets {
                if named && !is(sheet, true) {
                    continue;
                }
                let Some(new) = map.get(number) else { continue };
                if !is(sheet, named) || found.is_some_and(|f| f.number != new.number || f.runs_on != new.runs_on) {
                    return None;
                }
                found = Some(new);
            }
            found
        };
        for feature in features.iter_mut() {
            let Some(own) = feature.get("id").and_then(Value::as_u64) else { continue };
            if matches!(feature.get("type").and_then(Value::as_str), Some("fillet" | "chamfer"))
                && let Some(names) = feature.get("edge_names").and_then(Value::as_array)
                && !names.is_empty()
                && names.iter().all(|name| {
                    let picks = name.as_str().map(|s| numbered(s, &stem)).unwrap_or_default();
                    matches!(picks.as_slice(), [n] if now(n.maker.unwrap_or(own), n.number).is_some_and(|now| now.runs_on))
                })
                && let Some(o) = feature.as_object_mut()
            {
                o.insert("tangent_chain".into(), Value::Bool(false));
            }
            visit(feature, &mut |s| {
                let edits: Vec<(usize, usize, String)> = numbered(s, &stem)
                    .into_iter()
                    .filter_map(|n| Some((n.at, n.number.len(), now(n.maker.unwrap_or(own), n.number)?.number.clone())))
                    .collect();
                // From the end, so the places before stay where they are.
                for (at, len, new) in edits.into_iter().rev() {
                    // An edge that is the only one now has no number, nor the mark before it.
                    let from = if new.is_empty() { at.saturating_sub(1) } else { at };
                    s.replace_range(from..at + len, &new);
                }
            });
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
