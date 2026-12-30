//! A place on a named face, edge or vertex of a body where `solid.hole` takes a point (#41261):
//! `{point, face, body}`, `{point, edge, body}` or `{point, vertex, body}`. The point was picked
//! before a change of the design that the command runs after: one parameter can size the hole and
//! the part under it. The name finds what was picked, and the place goes with it, before the
//! command reads its picks: from there on it is a point like any other.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::{ModelBody, ModelState, naming};
use solidcraft_kernel::{Members, point_closest};

use crate::params::{bad, vec3};
use crate::{Result, Session, frames};

const HOLE: &str = "solid.hole";

/// What a named place lies on, by its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum On {
    Face,
    Edge,
    Vertex,
}

/// A place as given: the point, what it lies on, that one's name and its body's.
pub(crate) struct NamedPick<'a> {
    point: Vec3,
    pub(crate) on: On,
    name: &'a str,
    body: &'a str,
}

/// What `v` says a place lies on, by its key. None when it has none of the keys: a point, a plane
/// or another reference.
fn named(v: &Value) -> Option<(On, &Value)> {
    v.get("point")?;
    [("face", On::Face), ("edge", On::Edge), ("vertex", On::Vertex)].into_iter().find_map(|(key, on)| Some((on, v.get(key)?)))
}

/// `v` as a named place, without the design. None when it is something else.
pub(crate) fn named_pick(v: &Value) -> Option<std::result::Result<NamedPick<'_>, &'static str>> {
    let (on, name) = named(v)?;
    let text = |v: &'_ Value| v.as_str().is_some_and(|text| (1..=512).contains(&text.len()));
    let read = || {
        let point = v.get("point").and_then(vec3).ok_or("`point` must be [x, y, z] of numbers")?;
        let name = Some(name).filter(|name| text(name)).and_then(Value::as_str).ok_or("a name is 1…512 characters")?;
        let body = v.get("body").filter(|body| text(body)).and_then(Value::as_str).ok_or("it needs `body`, the name of the body picked on")?;
        Ok(NamedPick { point, on, name, body })
    };
    Some(read())
}

/// The keys of a hole's reference that hold its pick.
const REFERENCES: [&str; 2] = ["edge", "circle"];

/// The hole's parameters `given` hold a named place.
fn any(given: &Value) -> bool {
    let place = |v: Option<&Value>| v.and_then(named).is_some();
    let references = given.get("references").and_then(Value::as_array).into_iter().flatten();
    place(given.get("position")) || place(given.get("to")) || references.flat_map(|r| REFERENCES.map(|key| r.get(key))).any(place)
}

/// The parameters of a hole, a new or an edited one, with each named place the point it is at in
/// the design as it is now. None when there is none.
pub(crate) fn follow(s: &Session, id: &str, params: &Value) -> Result<Option<Value>> {
    let edit = id == "timeline.redefine" && params.get("command").and_then(Value::as_str).is_some_and(|c| c.trim().eq_ignore_ascii_case(HOLE));
    let given = if edit { params.get("params") } else { (id == HOLE).then_some(params) };
    let Some(given) = given.filter(|given| any(given)) else { return Ok(None) };
    // An edit reads the model its feature is made on.
    let st = if edit { frames::edited_world(s, params)? } else { None };
    let st = match st {
        Some(st) => st,
        None => s.world_state()?,
    };
    let mut hole = given.clone();
    let axis = given.get("direction").and_then(vec3);
    let set = |v: Option<&mut Value>, key: &str, find: &dyn Fn(&ModelBody, &NamedPick) -> std::result::Result<Vec3, String>| -> Result<()> {
        let Some(v) = v else { return Ok(()) };
        let Some(pick) = named_pick(v) else { return Ok(()) };
        let at = pick.map_err(str::to_owned).and_then(|pick| {
            let body = st.body(pick.body).ok_or_else(|| format!("there is no body `{}`", pick.body))?;
            find(body, &pick)
        });
        let at = at.map_err(|why| bad(HOLE, format!("`{key}`: {why}")))?;
        *v = Value::from(vec![at.x, at.y, at.z]);
        Ok(())
    };
    set(hole.get_mut("position"), "position", &|_, pick| start(&st, pick, axis))?;
    set(hole.get_mut("to"), "to", &|body, pick| object(&st, body, pick))?;
    for (i, reference) in hole.get_mut("references").and_then(Value::as_array_mut).into_iter().flatten().enumerate() {
        for key in REFERENCES {
            set(reference.get_mut(key), &format!("references[{i}].{key}"), &|body, pick| match pick.on {
                On::Edge => naming::locate_edge(body, pick.name, pick.point).map(|hit| hit.point),
                _ => Err("it is a place on an edge".into()),
            })?;
        }
    }
    if !edit {
        return Ok(Some(hole));
    }
    let mut out = params.clone();
    if let Some(params) = out.get_mut("params") {
        *params = hole;
    }
    Ok(Some(out))
}

/// The face `pick` names.
fn face(st: &ModelState, pick: &NamedPick) -> std::result::Result<naming::FaceHit, String> {
    let gone = || format!("`{}` has no face `{}` now: pick the face again", pick.body, pick.name);
    naming::locate_level_face_on_body(st, Some(pick.body), pick.name, pick.point).ok_or_else(gone)
}

/// Where a hole picked on a face starts: straight across from its place to where the face is now,
/// along the hole's `axis` when it has one, never sideways to the face's nearest point.
fn start(st: &ModelState, pick: &NamedPick, axis: Option<Vec3>) -> std::result::Result<Vec3, String> {
    if pick.on != On::Face {
        return Err("the hole starts at a place on a face".into());
    }
    let hit = face(st, pick)?;
    if hit.exact_pick(st, pick.point) == Some(pick.point) {
        return Ok(pick.point);
    }
    let across = || {
        let body = &st.bodies.get(hit.body)?.body;
        let nearest = point_closest(pick.point, body, Members::Faces(&[hit.face])).ok()??;
        body.face_normal_at(hit.face, nearest.to).ok()?
    };
    let met = axis.or_else(across).map_or(Ok(None), |axis| hit.along(st, pick.point, axis));
    met.map_err(|e| e.to_string())?.ok_or_else(|| format!("the face `{}` is not under the hole's place now: pick the place again", pick.name))
}

/// Where the hole is drilled to: the place on the face, edge or vertex as it is now.
fn object(st: &ModelState, body: &ModelBody, pick: &NamedPick) -> std::result::Result<Vec3, String> {
    match pick.on {
        On::Face => {
            let hit = face(st, pick)?;
            Ok(if hit.exact_pick(st, pick.point) == Some(pick.point) { pick.point } else { hit.pick_point(st, pick.point) })
        }
        On::Edge => {
            let hit = naming::locate_edge(body, pick.name, pick.point)?;
            let nearest = point_closest(pick.point, &body.body, Members::Edges(&[hit.edge])).map_err(|e| e.to_string())?;
            Ok(nearest.map_or(hit.point, |nearest| nearest.to))
        }
        On::Vertex => naming::locate_vertex(body, pick.name, pick.point).map(|hit| hit.point),
    }
}
