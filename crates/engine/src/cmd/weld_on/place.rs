//! Placing a weld-on part with its weld, and changing one: the part, its placements, the weld round their feet and
//! the record that ties them, as one undo step.

use cad_geom::prelude::*;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::weld_on::{Grid, Layout, Row, WeldPart};

use super::keep;
use super::seat::seats as seats_for;
use super::{Dims, LeftOut, Seat, WeldKind};
use crate::cmd::{component, parts};
use crate::params::{bad, num, str_, vec3};
use crate::schema::weld_on::WeldPartPlaced;
use crate::{Result, Session};

const PLACE: &str = "weld.part.place (Weld-on Parts)";
const EDIT: &str = "weld.part.edit (Weld-on Parts)";
/// Two points are the same within this (mm).
const TOUCH: f64 = 1e-3;
/// The longest name of a typed thread, in bytes.
const MAX_THREAD_NAME: usize = 32;

/// `weld.part.place`.
///
/// # Errors
/// What the parameters lack, and why no part can stand at any of the places. The design is then as it was.
pub(crate) fn place(s: &mut Session, p: &Value) -> Result<Value> {
    on_scratch(s, p, place_in)
}

/// `weld.part.edit`; `parts.resize` on a weld-on part comes here too.
///
/// # Errors
/// As [`place`], and a component that is no weld-on part.
pub(crate) fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    on_scratch(s, p, edit_in)
}

/// Runs `change` on a scratch session: refused, the design is as it was; done, it is one undo step.
fn on_scratch(s: &mut Session, p: &Value, change: fn(&mut Session, &Value) -> Result<Value>) -> Result<Value> {
    let mut computed = s.scratch();
    let result = change(&mut computed, p)?;
    computed.undo.clear();
    computed.active_component = s.active_component;
    computed.active_occurrence_path = s.active_occurrence_path.clone();
    computed.active_sketch = s.active_sketch.filter(|id| computed.doc.feature(*id).is_some());
    computed.sketching_view = computed.active_sketch.and(s.sketching_view);
    s.accept_computed(computed)?;
    Ok(result)
}

/// The value of `key`, `None` where it is left out or null.
fn given<'a>(p: &'a Value, key: &str) -> Option<&'a Value> {
    p.get(key).filter(|v| !v.is_null())
}

fn typed(p: &Value, cmd: &str) -> Result<Option<Dims>> {
    given(p, "typed").map(|v| serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("`typed`: {e}")))).transpose()
}

fn length(p: &Value, cmd: &str) -> Result<Option<f64>> {
    given(p, "length").map(|_| num(p, "length").ok_or_else(|| bad(cmd, "`length` must be a number"))).transpose()
}

/// The name of a typed thread (`1/4-20 UNC`), which stands where a listed size's name does.
fn thread_name<'a>(p: &'a Value, cmd: &str) -> Result<Option<&'a str>> {
    let Some(name) = str_(p, "thread_name").map(str::trim) else { return Ok(None) };
    if given(p, "size").is_some() {
        return Err(bad(cmd, "`size` names the thread already: give it or `thread_name`"));
    }
    if given(p, "typed").is_none() {
        return Err(bad(cmd, "`thread_name` names a thread whose dimensions are in `typed`: give them too"));
    }
    if name.is_empty() || name.len() > MAX_THREAD_NAME || name.chars().any(char::is_control) {
        return Err(bad(cmd, format!("`thread_name` must be one line of 1 to {MAX_THREAD_NAME} characters")));
    }
    Ok(Some(name))
}

/// The layout asked for; `Some(None)` for `"single"`, one part at each place.
fn layout(p: &Value, cmd: &str) -> Result<Option<Option<Layout>>> {
    let Some(v) = given(p, "layout") else { return Ok(None) };
    if v.as_str() == Some("single") {
        return Ok(Some(None));
    }
    let layout: Layout = serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("`layout`: {e}")))?;
    layout.validate().map_err(|e| bad(cmd, e))?;
    Ok(Some(Some(layout)))
}

/// The process asked for, else `was`, else the kind's first.
fn process(p: &Value, k: &WeldKind, was: Option<&str>, cmd: &str) -> Result<String> {
    let asked = str_(p, "process");
    if let Some(asked) = asked.filter(|a| !k.processes.contains(a)) {
        return Err(bad(cmd, format!("`process` {asked} does not weld this part: {}", k.processes.join(", "))));
    }
    let process = asked.or(was).or(k.processes.first().copied());
    process.map(str::to_owned).ok_or_else(|| bad(cmd, "this kind has no process"))
}

fn place_in(s: &mut Session, p: &Value) -> Result<Value> {
    let id = str_(p, "kind").ok_or_else(|| bad(PLACE, "`kind` is required (weld.part.library)"))?;
    let k = super::kind(id).ok_or_else(|| bad(PLACE, format!("no kind `{id}` (weld.part.library)")))?;
    let typed = typed(p, PLACE)?.unwrap_or_default();
    let (size, thread, length) = (str_(p, "size"), thread_name(p, PLACE)?, length(p, PLACE)?);
    let dims = super::dims(k, size, &typed, length).map_err(|e| bad(PLACE, e))?;
    let m = super::build::made(k, &dims).map_err(|e| bad(PLACE, e))?;
    let process = process(p, k, None, PLACE)?;
    let points = given(p, "at").and_then(Value::as_array).ok_or_else(|| bad(PLACE, "`at` must be a list of points"))?;
    let at: Vec<Vec3> = points.iter().map(|v| vec3(v).ok_or_else(|| bad(PLACE, "each of `at` must be [x, y, z]"))).collect::<Result<_>>()?;
    let layout = layout(p, PLACE)?.flatten();
    let record = WeldPart { weld: None, typed, process, at: at.iter().copied().map(Into::into).collect(), layout };
    record.validate().map_err(|e| bad(PLACE, e))?;
    let (seats, left_out) = seats_for(s, k, &m, &at, record.layout.as_ref())?;
    let mut notes = super::seat::notes(s, k, &m, &seats);
    let mut insert = json!({"family": k.id});
    for key in ["size", "typed", "length", "material", "name"] {
        if let Some(v) = given(p, key) {
            insert[key] = v.clone();
        }
    }
    if let Some(thread) = thread {
        insert["size"] = json!(thread);
    }
    // Made at the origin, then seated by `relay` on the faces found above.
    let part = parts::insert(s, &insert)?;
    let comp = part["component"].as_u64().ok_or_else(|| bad(PLACE, "the part has no component"))?;
    notes.extend(part["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
    // Saved before the weld is laid: `lay` reads the process and the typed sizes from it.
    s.doc_mut().weld_parts.insert(comp, record);
    let placed = keep::relay(s, comp, &seats)?;
    weld(s, comp, &seats, None, placed, left_out, notes)
}

/// Lays the weld of `comp` round its feet at `seats`, in the place of `replace`, saves it with the part and gives the
/// reply. `placed`: the placements and their joints.
fn weld(
    s: &mut Session,
    comp: u64,
    seats: &[Seat],
    replace: Option<u64>,
    placed: (Vec<u64>, Vec<u64>),
    mut left_out: Vec<LeftOut>,
    mut notes: Vec<String>,
) -> Result<Value> {
    let (k, m) = keep::built(s, comp)?;
    let laid = super::weld::lay(s, comp, seats, k, &m, replace)?;
    if let Some(record) = s.doc_mut().weld_parts.get_mut(&comp) {
        record.weld = Some(laid.id);
    }
    // `lay` counts the seats it got: told by the place asked for, those left out before counted too.
    let gone: Vec<usize> = left_out.iter().map(|l| l.place).collect();
    let places: Vec<usize> = (1..).filter(|n| !gone.contains(n)).take(seats.len()).collect();
    for l in laid.left_out {
        let place = l.place.checked_sub(1).and_then(|n| places.get(n)).copied().unwrap_or(l.place);
        left_out.push(LeftOut { place, why: l.why });
    }
    left_out.sort_by_key(|l| l.place);
    notes.extend(laid.notes);
    notes.extend(keep::in_each_other(s, comp)?);
    let (occurrences, joints) = placed;
    let reply = WeldPartPlaced {
        component: comp,
        occurrences,
        joints,
        weld: Some(laid.id),
        number: Some(laid.number),
        left_out,
        notes,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(PLACE, e.to_string()))
}

/// The point a new layout of a part starts from: the place asked for, or, where the plate moved since and took the parts
/// along, the place the first part of a row stands at now, or the middle of a full circle.
pub(super) fn start(old: &WeldPart, origins: &[Vec3]) -> Option<Vec3> {
    let said = old.at.first().copied().map(Vec3::from);
    let all = origins.len() as u64 == old.layout.as_ref().map_or(old.at.len() as u64, Layout::places);
    let stands = said.is_some_and(|said| origins.iter().any(|o| o.dist(said) < TOUCH));
    let now = match &old.layout {
        _ if !all => None,
        Some(Layout::Circle(_)) if origins.len() < 2 => None,
        Some(Layout::Circle(_)) => {
            let sum = origins.iter().fold(Vec3::ZERO, |sum, o| sum + *o);
            Some(sum * (1.0 / origins.len() as f64))
        }
        _ if stands => None,
        _ => origins.first().copied(),
    };
    now.or(said)
}

/// `asked`, where its row runs the way `old` was set out in: the way the first two of its parts, at `origins`, stand in now,
/// for the plate may have been turned since and taken them along.
pub(super) fn turned(asked: Layout, old: &WeldPart, origins: &[Vec3]) -> Layout {
    let was = match &old.layout {
        Some(Layout::Row(row)) if row.count > 1 => row.along,
        Some(Layout::Grid(grid)) if grid.count[0] > 1 => grid.along,
        _ => None,
    };
    // (one was left out or deleted: which two are neighbours is not known)
    let all = old.layout.as_ref().is_some_and(|layout| layout.places() == origins.len() as u64);
    let (true, Some(_), [first, second, ..]) = (all, was, origins) else { return asked };
    let now = Some(<[f64; 3]>::from(*second - *first));
    match asked {
        Layout::Row(row) if row.along == was => Layout::Row(Row { along: now, ..row }),
        Layout::Grid(grid) if grid.along == was => Layout::Grid(Grid { along: now, ..grid }),
        other => other,
    }
}

fn edit_in(s: &mut Session, p: &Value) -> Result<Value> {
    let key = match p.get("component") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(name)) => name.clone(),
        _ => return Err(bad(EDIT, "`component` must be an id or a name")),
    };
    let comp = s.doc.resolve_component(&key).map_err(|e| bad(EDIT, e.to_string()))?.ok_or_else(|| bad(EDIT, format!("no component `{key}`")))?;
    let family = s.doc.parts.get(&comp).map(|part| (part.family.clone(), part.size.clone()));
    let Some((k, was_size)) = family.and_then(|(family, size)| Some((super::kind(&family)?, size))) else {
        return Err(bad(EDIT, "that component is not a weld-on part (weld.part.place)"));
    };
    // What the design has now, read before anything is built again.
    let replace = keep::weld_of(s, comp);
    let origins = keep::origins(s, comp);
    let laid = keep::laid(s, comp);
    let feet = replace.map(|weld| keep::welded_seats(s, comp, weld)).unwrap_or_default();
    let old = s.doc.weld_parts.get(&comp).cloned().unwrap_or_else(|| WeldPart {
        weld: None,
        typed: Dims::new(),
        process: String::new(),
        at: origins.iter().take(solidcraft_doc::weld_on::MAX_PLACES).copied().map(Into::into).collect(),
        layout: None,
    });
    let process = process(p, k, Some(old.process.as_str()).filter(|was| k.processes.contains(was)), EDIT)?;
    let asked = layout(p, EDIT)?.filter(|asked| *asked != old.layout).map(|asked| asked.map(|asked| turned(asked, &old, &laid)));
    let changed = asked.is_some();
    // (nothing asked for but the part: weld it again, with the copies that have no weld yet)
    let again = p.as_object().is_some_and(|p| p.iter().all(|(key, v)| key == "component" || v.is_null())) && feet.len() < origins.len();
    let at: Vec<[f64; 3]> = if changed {
        if old.layout.is_none() && old.at.len() > 1 {
            return Err(bad(EDIT, format!("a row, a grid or a circle starts from exactly one place, and this part was put at {}", old.at.len())));
        }
        start(&old, &laid).into_iter().map(Into::into).collect()
    } else {
        old.at.clone()
    };

    let (size, retyped, length) = (thread_name(p, EDIT)?.or(str_(p, "size")), typed(p, EDIT)?, length(p, EDIT)?);
    let same_size = size.is_none_or(|size| match (super::listed(k.rows, size), super::listed(k.rows, &was_size)) {
        (Some(new), Some(was)) => new.size == was.size,
        _ => size == was_size,
    });
    let resized = size.is_some() || retyped.is_some() || length.is_some();
    // What was typed for another size is gone with it; a new length stands in for a typed one.
    let typed = retyped.unwrap_or_else(|| {
        let mut typed = if same_size { old.typed.clone() } else { Dims::new() };
        if length.is_some() {
            typed.remove("len");
        }
        typed
    });
    if resized {
        // (the function: the command `parts.resize` hands a weld-on part over to this one)
        let mut resize = json!({"component": comp, "typed": typed});
        if let Some(size) = size {
            resize["size"] = json!(size);
        }
        if let Some(length) = length {
            resize["length"] = json!(length);
        }
        parts::resize(s, &resize)?;
    }
    if let Some(material) = str_(p, "material") {
        of_material(s, comp, material)?;
    }
    let record = WeldPart { weld: replace, typed, process, at, layout: asked.unwrap_or_else(|| old.layout.clone()) };
    record.validate().map_err(|e| bad(EDIT, e))?;
    s.doc_mut().weld_parts.insert(comp, record.clone());
    s.refresh();

    // Set out anew, or welded again: the seats are looked for without the part, which covers its own places.
    // (copies made by hand or by a pattern are no part of the layout: their feet stay in the weld)
    let copies = if changed { keep::copied(s, comp, &feet) } else { Vec::new() };
    let (mut seats, left_out, mut notes) = if changed || again || feet.is_empty() {
        let (at, layout): (Vec<Vec3>, Option<&Layout>) =
            if changed { (record.at.iter().copied().map(Vec3::from).collect(), record.layout.as_ref()) } else { (origins, None) };
        let (k, m) = keep::built(s, comp)?;
        let mut bare = s.scratch();
        component::delete_components(&mut bare, &[comp], EDIT)?;
        bare.refresh();
        let (seats, left_out) = seats_for(&bare, k, &m, &at, layout)?;
        let notes = super::seat::notes(&bare, k, &m, &seats);
        (seats, left_out, notes)
    } else {
        (feet, Vec::new(), Vec::new())
    };
    let placed = if changed { keep::relay(s, comp, &seats)? } else { keep::placements(s, comp) };
    let (copies, lost) = keep::still(s, comp, copies)?;
    if lost > 0 {
        let name = s.doc.components.iter().find(|c| c.id == comp).map_or("the part", |c| c.name.as_str());
        notes.push(match lost {
            1 => format!("A copy of {name} has no weld: put it on its plate, then edit the part and press OK to weld it."),
            n => format!("{n} copies of {name} have no weld: put them on their plate, then edit the part and press OK to weld them."),
        });
    }
    seats.extend(copies);
    weld(s, comp, &seats, replace, placed, left_out, notes)
}

/// Gives the bodies of `comp` the material `name`, as `parts.insert` does.
fn of_material(s: &mut Session, comp: u64, name: &str) -> Result<()> {
    let known = s.doc.material_name(name).ok_or_else(|| bad(EDIT, format!("unknown material `{name}` (see material.list)")))?;
    let bodies: Vec<String> = s.model.state().bodies.iter().filter(|b| s.doc.model_body_component(b) == comp).map(|b| b.name.clone()).collect();
    for body in bodies {
        if known == solidcraft_doc::DEFAULT_MATERIAL {
            s.doc_mut().materials.remove(&body);
        } else {
            s.doc_mut().materials.insert(body, known.clone());
        }
    }
    Ok(())
}
