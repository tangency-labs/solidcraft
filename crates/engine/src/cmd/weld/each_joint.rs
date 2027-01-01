//! Picks on joints that do not connect are a weld each, with its own symbol (AlexanderMech, 19 Dec): a
//! weld.create or weld.like on several is split here into a request per connected run, by the rules the
//! Weld panel splits its clicks by.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use solidcraft_doc::ModelState;
use solidcraft_doc::weld::{WeldPath, WeldPick, WeldSettings};
use solidcraft_doc::weld_build::{feet_together, studs_by_size, weld_type_for, welds_of_type};
use solidcraft_doc::weld_path::{PathPick, chained_path, connected_runs};
use solidcraft_kernel::Body;

use crate::params::bad;
use crate::{EngineError, Result, Session};

/// The joints weld.create with `p` welds, as [`runs`] gives them. None too where `p` is refused: making it says why.
pub(super) fn of_create(s: &Session, p: &Value) -> Vec<Value> {
    let count = |key: &str| {
        let lists = p.get(key).and_then(Value::as_object).into_iter().flat_map(|of| of.values());
        lists.filter_map(Value::as_array).map(Vec::len).sum::<usize>()
    };
    // (an edited weld is one weld)
    if count("picks").max(count("path")) < 2 || p.get("replace").is_some_and(|old| !old.is_null()) {
        return Vec::new();
    }
    let Ok(Some((settings, world))) = s.weld_preview_plan(p) else { return Vec::new() };
    // the weld the panel shows is one of its rows, split already, but for studs; two round bars made a flare are one joint
    let shown = s.previewed_weld_beads(&settings, &world).is_some()
        || s.drafted_weld_beads(&settings, &world).is_some()
        || s.refused_weld(&settings, &world).is_some();
    if (shown && settings.weld_type != "stud") || p.get("weld_type").and_then(Value::as_str) != Some(settings.weld_type.as_str()) {
        return Vec::new();
    }
    runs(&settings, &world)
}

/// The connected runs the weld `s` lies on, each as the `picks` or the `path` of a request of its own. None
/// where it is one weld as it is asked: on one run, or of a type that runs along no joint. Studs of unlike thickness are a
/// weld each as well: a symbol gives one size.
pub(super) fn runs(s: &WeldSettings, state: &ModelState) -> Vec<Value> {
    let Some(kind) = ["fillet", "tack", "edge", "butt", "stud"].into_iter().find(|kind| *kind == s.weld_type) else { return Vec::new() };
    let found = match &s.path {
        Some(path) if s.picks.values().all(Vec::is_empty) => on_sketch(path, s.tangent_chain, state),
        // (tacks at points of a sketch)
        Some(_) => None,
        None => on_parts(s, kind, state),
    };
    found.filter(|runs| runs.len() > 1).unwrap_or_default()
}

/// [`runs`] of a floating weld along `path`, with the curves a Tangent Chain (`chain`) brings.
fn on_sketch(path: &WeldPath, chain: bool, state: &ModelState) -> Option<Vec<Value>> {
    let solved = state.sketch(path.sketch)?;
    let path = if chain { chained_path(path, &solved.sketch) } else { path.clone() };
    let mut picks: Vec<(u64, PathPick)> = path.curves.iter().map(|id| (path.sketch, PathPick::Curve(id.clone()))).collect();
    for contour in &path.contours {
        let same = |outer: &[String]| outer.len() == contour.len() && contour.iter().all(|id| outer.contains(id));
        picks.push((path.sketch, PathPick::Contour(solved.profiles.iter().position(|p| same(&p.outer_curves))?)));
    }
    let of = |run: Vec<usize>| {
        let curves: Vec<&String> = run.iter().filter_map(|&i| path.curves.get(i)).collect();
        let contours: Vec<&Vec<String>> = run.iter().filter_map(|&i| path.contours.get(i.checked_sub(path.curves.len())?)).collect();
        json!({"path": {"sketch": path.sketch, "curves": curves, "contours": contours}})
    };
    Some(connected_runs(state, &picks).into_iter().map(of).collect())
}

/// [`runs`] of the weld `s` of type `kind` picked on parts. `None` where a pick cannot be read.
fn on_parts(s: &WeldSettings, kind: &'static str, state: &ModelState) -> Option<Vec<Value>> {
    // (one backing strip is picked for one joint)
    if s.picks.contains_key("backing") {
        return None;
    }
    let parts: Vec<(&str, &Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let picks: Vec<(&str, &WeldPick)> = s.picks.iter().flat_map(|(group, picks)| picks.iter().map(move |p| (group.as_str(), p))).collect();
    let clicks: Vec<_> = picks.iter().map(|&(group, pick)| click(group, pick, state)).collect::<Option<_>>()?;
    let mut welds = match s.size.get("d") {
        Some(&typed) if kind == "stud" && s.on_part.is_none() => studs_by_size(&parts, &clicks, typed),
        _ => welds_of_type(&parts, &clicks, kind),
    };
    // all around, a From/To and lengths run on over the openings of one joint, its feet one weld
    let runs_on = s.all_around || s.extent.is_some() || s.spans_of(false).is_some() || s.spans_of(true).is_some();
    if runs_on && let Some(whole) = feet_together(&parts, &clicks, &welds) {
        welds = whole;
    }
    let of = |taken: &[usize]| {
        let mut own: BTreeMap<&str, Vec<&WeldPick>> = BTreeMap::new();
        for &(group, pick) in taken.iter().filter_map(|&i| picks.get(i)) {
            own.entry(group).or_default().push(pick);
        }
        // (a side of a bent corner for each pick goes with it, in the groups' order)
        let mut sides: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
        for (&(group, _), side) in taken.iter().filter_map(|&i| Some((picks.get(i)?, s.corner_sides.get(i)?))) {
            sides.entry(group).or_default().push(side);
        }
        let sides: Vec<&String> = sides.into_values().flatten().collect();
        if s.corner_sides.len() > 1 { json!({"picks": own, "corner_sides": sides}) } else { json!({"picks": own}) }
    };
    // (never a pick left out untold)
    let all = (0..picks.len()).all(|i| welds.iter().any(|(_, taken)| taken.contains(&i)));
    all.then(|| welds.iter().map(|(_, taken)| of(taken)).collect())
}

/// `pick` of `group` as a click in the view: its part, face or edge, whether an edge, and where; one without a
/// place in the middle of it. The start of a From/To is read as a point, which goes with the joint nearest it.
fn click<'a>(group: &str, pick: &'a WeldPick, state: &ModelState) -> Option<(&'a str, usize, bool, [f64; 3])> {
    let (Some(name), Some(index)) = (&pick.body, pick.index) else { return pick.point.map(|at| ("", 0, false, at)) };
    let body = &state.body(name)?.body;
    let face = pick.face.is_some() || (pick.edge.is_none() && ["groove", "area", "start"].contains(&group));
    let count = if face { body.face_count() } else { body.edge_count() };
    if body.is_mesh() || index >= count {
        return None;
    }
    let middle = || {
        let at = if face { body.face_centroid(index).ok()?.map(|(_, at)| at) } else { solidcraft_kernel::edge_middle(body, index).ok()? };
        at.map(|at| [at.x, at.y, at.z])
    };
    let at = pick.face.or(pick.edge).or_else(middle)?;
    Some(if group == "start" { ("", 0, false, at) } else { (name.as_str(), index, !face, at) })
}

/// The type of weld the clicks of the request `one` name, where it is not the fillet, edge or butt weld asked.
fn other_type(s: &Session, one: &Value) -> Option<&'static str> {
    let (settings, state) = s.weld_preview_plan(one).ok()??;
    let parts: Vec<(&str, &Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let picks = settings.picks.iter().flat_map(|(group, picks)| picks.iter().map(move |p| (group.as_str(), p)));
    let clicks: Vec<_> = picks.map(|(group, pick)| click(group, pick, &state)).collect::<Option<_>>()?;
    let asked = settings.weld_type.as_str();
    weld_type_for(&parts, &clicks).filter(|kind| ["fillet", "edge", "butt"].contains(&asked) && *kind != asked)
}

/// The welds of `p` on its several `joints`, each made by `make`: the first one's reply, with the ids of all and
/// each note under its weld's number. All or none: a refusal ends the command, which leaves the design as it was. But a joint
/// whose clicks name another type of weld is left out and told (#24180 W7: what it cannot weld is left out with the reason, SY26).
pub(super) fn each(s: &mut Session, cmd: &str, p: &Value, joints: Vec<Value>, make: fn(&mut Session, &Value) -> Result<Value>) -> Result<Value> {
    let count = joints.len();
    let (mut first, mut all, mut notes) = (None, Vec::new(), Vec::new());
    let (mut left, mut refused) = (Vec::new(), None);
    for (k, joint) in (1_usize..).zip(joints) {
        let mut one = p.clone();
        if let (Some(one), Value::Object(joint)) = (one.as_object_mut(), joint) {
            one.extend(joint);
        }
        let had = s.doc.welds.len();
        let made = match make(s, &one) {
            Ok(made) => made,
            Err(e) => {
                let why = if let EngineError::BadParams { msg, .. } = e { msg } else { e.to_string() };
                let why = bad(cmd, format!("no weld is made: the one on joint {k} of {count} is refused, {why}"));
                // (left out only where nothing of it is in the design)
                let Some(kind) = other_type(s, &one).filter(|_| s.doc.welds.len() == had) else { return Err(why) };
                left.push(format!("joint {k} of {count} has no weld: this type does not fit there. Make a weld of type {kind} on it"));
                refused = refused.or(Some(why));
                continue;
            }
        };
        let number = made["number"].as_str().unwrap_or_default();
        let told = made["notes"].as_array().into_iter().flatten().filter_map(Value::as_str);
        if let Some(own) = made["all"].as_array() {
            // (one on a plate that steps back is several, its notes numbered already)
            notes.extend(told.map(str::to_owned));
            all.extend(own.iter().filter_map(Value::as_u64));
        } else {
            notes.extend(told.map(|note| format!("{number}: {note}")));
            all.extend(made["id"].as_u64());
        }
        first = first.or(Some(made));
    }
    let mut first = first.ok_or_else(|| refused.unwrap_or_else(|| bad(cmd, super::NO_PLACE)))?;
    first["all"] = json!(all);
    notes.extend(left);
    if !notes.is_empty() {
        first["notes"] = json!(notes);
    }
    Ok(first)
}
