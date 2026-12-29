//! Placing a weld-on part with its weld, and changing one: the part, its placements, the weld round their feet and
//! the record that ties them, as one undo step.

use std::collections::BTreeSet;

use cad_geom::prelude::*;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::physical_material::Family;
use solidcraft_doc::weld_on::{Grid, Layout, Row, WeldPart};

use super::seat::seats as seats_for;
use super::{COPPER_PLATED, Dims, LeftOut, Seat, WeldKind, keep, place_sketch};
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

/// The material `asked` for a part of kind `k`, as the design spells it: one the kind comes in, one of the design's own, or
/// a new one made like `material_like`, told in `notes`.
fn material(s: &mut Session, k: &WeldKind, asked: &str, p: &Value, notes: &mut Vec<String>, cmd: &str) -> Result<String> {
    let listed = |name: &str| k.materials.iter().copied().find(|m| m.eq_ignore_ascii_case(name.trim()));
    let refused = |name: &str| bad(cmd, format!("{} is not made of {name}: it comes in {}", k.name, k.materials.join(", ")));
    if let Some(name) = listed(asked) {
        if s.doc.material_name(name).is_none() {
            made_like(s, name, name, cmd)?;
        }
        return Ok(name.to_owned());
    }
    if let Some(own) = s.doc.user_material(asked) {
        let family = own.physical_card.as_ref().map(|card| card.card().family);
        return if matches!(family, Some(Family::Wood | Family::Polymer | Family::Glass)) { Err(refused(&own.name)) } else { Ok(own.name.clone()) };
    }
    // (a built-in one that is not listed: Oak, Glass, the plastics, and metals no stud is sold in)
    if let Some(name) = s.doc.material_name(asked) {
        return Err(refused(&name));
    }
    let like = match str_(p, "material_like") {
        Some(like) => listed(like).ok_or_else(|| bad(cmd, format!("`material_like` must be one of {}", k.materials.join(", "))))?,
        None => k.materials.first().copied().ok_or_else(|| bad(cmd, "this kind has no material"))?,
    };
    let name = made_like(s, asked, like, cmd)?;
    notes.push(format!("{name} is new in this design: it has the density and look of {like}."));
    Ok(name)
}

/// Makes the design material `name` with the density and look of `like`; gives its name as it is kept.
fn made_like(s: &mut Session, name: &str, like: &str, cmd: &str) -> Result<String> {
    // The coat is a few micrometres: it weighs as steel and looks as copper.
    let (weighs, looks) = if like == COPPER_PLATED && s.doc.user_material(like).is_none() { ("Steel", "Copper") } else { (like, like) };
    let density = s.doc.material_density(weighs).ok_or_else(|| bad(cmd, format!("{weighs} has no density")))?;
    let mut create = json!({"name": name, "density_g_cm3": density});
    if let Some(look) = s.doc.material_look(looks) {
        create["color"] = json!(look.color);
        create["opacity"] = json!(look.opacity);
    }
    let made = s.execute("material.create", &create)?;
    made["name"].as_str().map(str::to_owned).ok_or_else(|| bad(cmd, "the material has no name"))
}

/// What the first body of `comp` is made of.
fn made_of(s: &Session, comp: u64) -> Option<String> {
    let state = s.model.state();
    state.bodies.iter().find(|b| s.doc.model_body_component(b) == comp).map(|b| s.doc.body_material(&b.name))
}

/// Told of a part saved in a metal its kind `k` does not come in, before the kinds had theirs: it stays until it is changed.
fn odd(s: &Session, k: &WeldKind, has: &str) -> Option<String> {
    let fits = k.materials.contains(&has) || s.doc.user_material(has).is_some();
    (!fits).then(|| format!("This part is made of {has}. {} comes in {}.", k.name, k.materials.join(", ")))
}

/// Shows or takes away the symbol of the weld of `comp`, where `symbol` says so.
fn show_symbol(s: &mut Session, comp: u64, symbol: Option<bool>) {
    let Some(shown) = symbol else { return };
    let weld = s.doc.weld_parts.get(&comp).and_then(|part| part.weld);
    if let Some(weld) = s.doc_mut().welds.iter_mut().find(|w| Some(w.id) == weld) {
        weld.symbol_deleted = !shown;
    }
}

fn symbol(p: &Value, cmd: &str) -> Result<Option<bool>> {
    given(p, "symbol").map(|v| v.as_bool().ok_or_else(|| bad(cmd, "`symbol` must be true or false"))).transpose()
}

fn place_in(s: &mut Session, p: &Value) -> Result<Value> {
    let id = str_(p, "kind").ok_or_else(|| bad(PLACE, "`kind` is required (weld.part.library)"))?;
    let k = super::kind(id).ok_or_else(|| bad(PLACE, format!("no kind `{id}` (weld.part.library)")))?;
    let typed = typed(p, PLACE)?.unwrap_or_default();
    let (size, thread, length) = (str_(p, "size"), thread_name(p, PLACE)?, length(p, PLACE)?);
    let dims = super::dims(k, size, &typed, length).map_err(|e| bad(PLACE, e))?;
    let m = super::build::made(k, &dims).map_err(|e| bad(PLACE, e))?;
    let (process, symbol) = (process(p, k, None, PLACE)?, symbol(p, PLACE)?);
    let points = given(p, "at").and_then(Value::as_array).ok_or_else(|| bad(PLACE, "`at` must be a list of points"))?;
    let mut at: Vec<Vec3> = points.iter().map(|v| vec3(v).ok_or_else(|| bad(PLACE, "each of `at` must be [x, y, z]"))).collect::<Result<_>>()?;
    let (layout, sketch) = (layout(p, PLACE)?.flatten(), place_sketch::asked(s, p)?);
    let mut record = WeldPart { weld: None, typed, process, at: at.iter().copied().map(Into::into).collect(), layout };
    record.validate().map_err(|e| bad(PLACE, e))?;
    let (mut seats, left_out) = seats_for(s, k, &m, &at, record.layout.as_ref())?;
    let mut notes = super::seat::notes(s, k, &m, &seats);
    let asked = str_(p, "material").or(k.materials.first().copied()).ok_or_else(|| bad(PLACE, "this kind has no material"))?;
    let material = material(s, k, asked, p, &mut notes, PLACE)?;
    if let Some(into) = sketch {
        notes.extend(place_sketch::points(s, into, &mut at, &mut seats, &left_out, record.layout.as_ref())?);
        record.at = at.iter().copied().map(Into::into).collect();
    }
    let mut insert = json!({"family": k.id, "material": material});
    for key in ["size", "typed", "length", "thread", "name"] {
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
    // Where it is going to stand before anything is seated: the weld of a part it touched at the origin, or through the plate, would hold it.
    let pose = seats.first().map(|seat| keep::pose(s, seat)).transpose()?.flatten();
    if let Some(pose) = pose {
        for placed in s.doc_mut().occurrences.iter_mut().filter(|o| o.component == comp) {
            placed.transform = pose;
        }
    }
    // Saved before the weld is laid: `lay` reads the process and the typed sizes from it.
    s.doc_mut().weld_parts.insert(comp, record);
    let placed = keep::relay(s, comp, &seats)?;
    let reply = weld(s, comp, &seats, None, placed, left_out, notes)?;
    show_symbol(s, comp, symbol);
    keep::into_folder(s, comp, None)?;
    Ok(reply)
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

/// Makes the placements `out` of the weld-on part `comp`, some of them and not all, a part of their own where they stand, with
/// a weld of their own set as the old one; gives that part. The others stay as they are in the old weld, each a single place now.
fn split(s: &mut Session, comp: u64, out: &BTreeSet<u64>) -> Result<u64> {
    let unwelded = || bad(EDIT, "a part with no weld cannot be changed on its own: edit all of them once, which welds it, then this one");
    let record = s.doc.weld_parts.get(&comp).cloned().ok_or_else(|| bad(EDIT, "that component is not a weld-on part (weld.part.place)"))?;
    let weld = keep::weld_of(s, comp).ok_or_else(unwelded)?;
    let mut set = s.doc.welds.iter().find(|w| w.id == weld).cloned().ok_or_else(unwelded)?;
    let (own, rest): (Vec<_>, Vec<_>) = keep::seats_of(s, comp, weld).into_iter().partition(|(occurrence, _)| out.contains(occurrence));
    let (left, folder) = (rest.len(), keep::folder_of(s, comp));
    let own: Vec<Seat> = own.into_iter().map(|(_, seat)| seat.ok_or_else(unwelded)).collect::<Result<_>>()?;
    let rest: Vec<Seat> = rest.into_iter().filter_map(|(_, seat)| seat).collect();

    // the part once more, with its material, look and properties, under the same name: a new size gives it a new one
    let name = s.doc.components.iter().find(|c| c.id == comp).map_or_else(String::new, |c| c.name.clone());
    let made = s.execute("component.paste_new", &json!({"component": comp, "occurrence": out.first()}))?;
    let new = made["component"].as_u64().ok_or_else(|| bad(EDIT, "the part has no component"))?;
    let doc = s.doc_mut();
    if let Some(c) = doc.components.iter_mut().find(|c| c.id == new) {
        let pasted = std::mem::replace(&mut c.name, name.clone());
        for o in doc.occurrences.iter_mut().filter(|o| o.component == new) {
            if let Some(number) = o.name.strip_prefix(&pasted) {
                o.name = format!("{name}{number}");
            }
        }
        parts::free_placement_names(doc, new, &name);
    }

    keep::take_out(s, out)?;
    s.refresh();
    let now = keep::placements(s, comp).0;
    if now.len() != left || now.iter().any(|occurrence| out.contains(occurrence)) {
        return Err(bad(EDIT, "a pattern makes one of these parts: change the pattern, or all of its parts"));
    }
    let single = |at: Vec<Vec3>, weld| WeldPart { weld, at: at.into_iter().map(Into::into).collect(), layout: None, ..record.clone() };
    let stand: Vec<Vec3> = keep::laid(s, comp).into_iter().take(solidcraft_doc::weld_on::MAX_PLACES).collect();
    let held = (!rest.is_empty()).then_some(weld);
    s.doc_mut().weld_parts.insert(comp, single(stand, held));
    let (k, m) = keep::built(s, comp)?;
    if held.is_some() {
        super::weld::lay(s, comp, &rest, k, &m, held)?;
    } else {
        crate::cmd::weld::remove(s, &[weld]);
    }

    s.doc_mut().weld_parts.insert(new, single(own.iter().map(|seat| seat.at).collect(), None));
    keep::relay(s, new, &own)?;
    let number = solidcraft_doc::weld::next_number(&s.doc.welds).ok_or_else(|| bad(EDIT, "too many weld numbers"))?;
    let id = s.doc_mut().allocate_id()?;
    // (as the old one is set, but what was said or done of that very weld stays with it)
    (set.id, set.number, set.label, set.symbol_place, set.review) = (id, number, None, None, None);
    set.tests.clear();
    set.settings.picks.clear();
    s.doc_mut().welds.push(set);
    if let Some(record) = s.doc_mut().weld_parts.get_mut(&new) {
        record.weld = Some(id);
    }
    super::weld::lay(s, new, &own, k, &m, Some(id))?;
    if folder.is_some() {
        keep::into_folder(s, comp, folder)?;
        keep::into_folder(s, new, None)?;
    }
    s.refresh();
    Ok(new)
}

fn edit_in(s: &mut Session, p: &Value) -> Result<Value> {
    let key = match p.get("component") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(name)) => name.clone(),
        _ => return Err(bad(EDIT, "`component` must be an id or a name")),
    };
    let comp = s.doc.resolve_component(&key).map_err(|e| bad(EDIT, e.to_string()))?.ok_or_else(|| bad(EDIT, format!("no component `{key}`")))?;
    if let Some(asked) = given(p, "occurrences") {
        let asked: BTreeSet<u64> = serde_json::from_value(asked.clone()).map_err(|e| bad(EDIT, format!("`occurrences`: {e}")))?;
        let all: BTreeSet<u64> = keep::placements(s, comp).0.into_iter().collect();
        if asked.is_empty() || !asked.is_subset(&all) {
            return Err(bad(EDIT, "each of `occurrences` must be a placement of that component"));
        }
        if asked != all {
            let own = split(s, comp, &asked)?;
            let mut p = p.clone();
            p["component"] = json!(own);
            p["occurrences"] = Value::Null;
            return edit_in(s, &p);
        }
    }
    let family = s.doc.parts.get(&comp).map(|part| (part.family.clone(), part.size.clone()));
    let Some((k, was_size)) = family.and_then(|(family, size)| Some((super::kind(&family)?, size))) else {
        return Err(bad(EDIT, "that component is not a weld-on part (weld.part.place)"));
    };
    // What the design has now, read before anything is built again.
    let folder = keep::folder_of(s, comp);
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
    let symbol = symbol(p, EDIT)?;
    let asked = layout(p, EDIT)?.filter(|asked| *asked != old.layout).map(|asked| asked.map(|asked| turned(asked, &old, &laid)));
    let changed = asked.is_some();
    // (nothing asked for but the part: weld it again, with the copies that have no weld yet)
    let bare = |(key, v): (&String, &Value)| matches!(key.as_str(), "component" | "occurrences") || v.is_null();
    let again = p.as_object().is_some_and(|p| p.iter().all(bare)) && feet.len() < origins.len();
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
    let cut = given(p, "thread");
    let resized = size.is_some() || retyped.is_some() || length.is_some() || cut.is_some();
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
        if let Some(cut) = cut {
            resize["thread"] = cut.clone();
        }
        parts::resize(s, &resize)?;
    }
    let (mut told, has) = (Vec::new(), made_of(s, comp));
    match (str_(p, "material"), has) {
        (Some(asked), Some(has)) if asked.trim().eq_ignore_ascii_case(&has) => told.extend(odd(s, k, &has)),
        (Some(asked), _) => {
            let name = material(s, k, asked, p, &mut told, EDIT)?;
            of_material(s, comp, &name);
        }
        (None, Some(has)) => told.extend(odd(s, k, &has)),
        (None, None) => {}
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
    notes.extend(told);
    let reply = weld(s, comp, &seats, replace, placed, left_out, notes)?;
    show_symbol(s, comp, symbol);
    // (one the user has ungrouped stays so)
    if folder.is_some() {
        keep::into_folder(s, comp, folder)?;
    }
    Ok(reply)
}

/// Gives the bodies of `comp` the material `name`, which the design knows.
fn of_material(s: &mut Session, comp: u64, name: &str) {
    let bodies: Vec<String> = s.model.state().bodies.iter().filter(|b| s.doc.model_body_component(b) == comp).map(|b| b.name.clone()).collect();
    for body in bodies {
        s.doc_mut().materials.insert(body, name.to_owned());
    }
}
