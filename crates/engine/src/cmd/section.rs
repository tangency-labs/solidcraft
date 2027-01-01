//! Section Analysis: a view-only cut through the model by up to six planes. Each plane hides
//! what lies on its positive side, so the part kept is what every plane keeps: two square to
//! each other keep a quarter, and three slices, one square to each axis, keep a box
//! ([`crate::section_box`]). It changes no geometry; each change is an undo step of its own.

use std::collections::HashSet;

use cad_geom::plane_geom::same_half_space;
use cad_values::{Plane, Vec3};
use serde_json::{Value, json};
use solidcraft_geom::{Aabb3, prelude::*};
use solidcraft_kernel::Body;

use super::CommandSpec;
use crate::cut_face::SECTION_JOIN;
use crate::params::{bad, bool_, expr, expr_problem, str_, string_list};
use crate::schema::{TypedContract, output_schema_for, section as contract};
use crate::view::MAX_SECTION_PLANES;
use crate::{Result, SLICE_MIN_MM, SectionPlane, SectionState, Session};
use solidcraft_doc::saved_sections::{MAX_SAVED_SECTIONS, SavedSection, SavedSectionPlane, SectionAttachment, SectionScope};

/// How far a box stands off the parts it is put around, unless `space` says otherwise (mm).
pub const BOX_SPACE_MM: f64 = 5.0;

const SECTION: TypedContract<contract::SectionParams> = TypedContract::new();
const SAVE: TypedContract<contract::SectionSaveParams> = TypedContract::new();
const SHOW: TypedContract<contract::SectionShowParams> = TypedContract::new();
const RENAME: TypedContract<contract::SectionRenameParams> = TypedContract::new();
const DELETE: TypedContract<contract::SectionNamedParams> = TypedContract::new();
const MEASURE: TypedContract<contract::SectionMeasureParams> = TypedContract::new();
const LIST: TypedContract<contract::SectionListParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("inspect.section.save", "Save Section Analysis", crate::checked!("inspect.section.save", save))
        .icon("section")
        .contract(&SAVE)
        .output(output_schema_for::<contract::SectionSaved>)
        .params("name: what to call the Section Analysis on show (its planes, hidden ones too, and its hatch); a saved section of that name is replaced. Saved with the design; plane?: a plane's id, to keep only that plane (as one on show)"),
    CommandSpec::new("inspect.section.show", "Show Saved Section Analysis", crate::checked!("inspect.section.show", show))
        .icon("section")
        .contract(&SHOW)
        .output(output_schema_for::<contract::SectionShown>)
        .params("section: a saved section's name; it replaces the section on show, so the planes follow it; add?: bool, add its planes to the section on show instead (coincident fixed planes share a slot; attached planes share only with the same saved source; at most 6 planes). One undo step"),
    CommandSpec::new("inspect.section.rename", "Rename Saved Section Analysis", crate::checked!("inspect.section.rename", rename))
        .icon("rename")
        .contract(&RENAME)
        .output(output_schema_for::<contract::SectionSaved>)
        .params("section: a saved section's name, name: the new one"),
    CommandSpec::new("inspect.section.delete", "Delete Saved Section Analysis", crate::checked!("inspect.section.delete", delete))
        .icon("delete")
        .contract(&DELETE)
        .output(output_schema_for::<contract::SectionDeleted>)
        .params("section: a saved section's name; its planes leave the section on show with it, and other planes on show stay"),
    CommandSpec::new("inspect.section.list", "List Saved Section Analyses", crate::checked!("inspect.section.list", list))
        .icon("list")
        .noundo()
        .contract(&LIST)
        .output(output_schema_for::<contract::SectionListResult>)
        .doc_only()
        .params(
            "no parameters → sections: [{name, planes: [{id, origin, normal, hidden, slice?, scope?}], box?: {min, max, size}, hatch}], the saved sections in the order they were made; \
             shown: the name of the saved section that is on show exactly as saved (its planes shown and hidden, their slices and its hatch), \
             or null, which it is also while the Analysis folder is hidden",
        ),
    CommandSpec::new("inspect.section.measure", "Measure Section", crate::checked!("inspect.section.measure", measure))
        .icon("section")
        .noundo()
        .read_only()
        .contract(&MEASURE)
        .output(output_schema_for::<contract::SectionMeasured>)
        .params(
            "plane: XY|XZ|YZ | construction plane name or id | {origin, normal}; offset?: expr or at?: expr, which move it as in inspect.section; \
             bodies?: [world body names] (default: the visible bodies the plane cuts; a named body is measured hidden or not, and listed with area 0 when \
             the plane misses it) → the area of the cut, from the exact faces: area_mm2 (every body's summed), bodies: [{body, area_mm2, perimeter_mm \
             (outer loops and holes), region_count, centroid?, second_moments?: {ixx_mm4, iyy_mm4, ixy_mm4} (its regions together, about axes through that \
             centroid along the reply's x_axis and y_axis), regions: [{area_mm2, perimeter_mm, centroid: [x,y,z] in the world, holes, second_moments \
             (about its own centroid)}]}], unmeasured: [{body, reason}] (mesh bodies, open bodies and sections that can't be read exactly: they are left out of area_mm2). A plane within 1e-6 mm of a \
             flat face, on either side, measures that face. Shows nothing and changes nothing: the section on show stays",
        ),
    CommandSpec::new("inspect.section", "Section Analysis", crate::checked!("inspect.section", section))
    .contract(&SECTION).output(output_schema_for::<contract::SectionResult>)
    .at("SOLID", "INSPECT").icon("section").params(
        "box: {around?: [body or component names], space?: expr} | {min: [x,y,z], max: [x,y,z]} (hide everything outside a box square to the \
         world axes: around the exact size of the parts named, or of every visible body, with `space` between on every side, default 5 mm; or from \
         corner to corner in mm. It is three slices, one square to each axis, so it uses all 6 planes and replaces the section; with add it is \
         refused while the section has planes; takes hatch and save, and nothing else), or \
         plane: XY|XZ|YZ | construction plane name or id | {origin, normal}; offset?: expr, how far the cut moves against the plane's \
         normal as given (before any flip), so a positive distance cuts more away: into the part from a face's outward plane \
         (XY: -Z, XZ: -Y, YZ: -X; negative moves it the other way); \
         scope?: all (default), {include: [body names]} to cut only these, or {exclude: [body names]} to leave these whole; \
         use placed body names. A moved plane keeps its scope unless given another; \
         at?: expr, the cut's world coordinate on the named plane's axis (XY: Z, XZ: Y, YZ: X), instead of offset; \
         flip?: bool (hide the other side; the plane stays where it is); slice?: expr, a thickness of 0 or more \
         (hide both sides, keeping only a slab that thick centred on the plane, 0 for just the cut; it counts as two planes; without it, \
         a plane made or moved hides one side); hatch?: bool (hatch the cut faces, in each body's colour; default true, or as it was with add or replace); \
         add?: bool (add the plane to the section, starting one if there is none, instead of replacing it: each plane hides what \
         lies on its positive side, so the section keeps only what every plane keeps, a quarter for two square planes; at most 6 planes, hidden ones included; \
         the new plane takes the lowest id no plane has); \
         replace?: a plane's id (move that plane to `plane`, keeping its id and the others; a hidden one is shown); or remove: a plane's id \
         (take that plane out; the last turns the section off); or hide / show: a plane's id or [ids] (a hidden plane stays in the \
         section and cuts nothing until shown); or folder: false (hide the Analysis folder: the planes on show stop cutting and \
         come back with folder: true; while it is hidden, hide and show change only which planes come back, and a plane added or \
         moved shows it again, with them, and so does adding a plane it would bring back, which adds none); or clear: true (all planes); save?: a name, to keep the plane made or moved as a saved \
         section of that name too (one plane, or a box's three; replaces a saved section of that name; saved with the design); save_plane?: with \
         save, the id of the plane of that saved section which this plane takes the place of, its other planes staying. Each change is one \
         undo step; the design is untouched unless `save` is given. \
         follow?: true for a unique named construction plane, {feature,path} for a placed plane or axis, {body,face} or {body,edge} \
         for an exact indexed pick, or {saved,plane} to reuse a support. Requires save. An explicit world plane, x_direction and pivot \
         are kept relative to the support. Omit follow to fix a cut in world space. \
         Returns section: the plane made {id, origin, normal, hatch, scope if restricted, slice if a slice, and for a named plane axis and at} \
         (null when the section is off, or for remove, hide, show and folder), planes: [{id, origin, normal, hidden, slice?, scope?}], every plane \
         of the section by id, box: {min, max, size, around?, note?} when the planes are the three slices of a box (note: no visible part reaches into \
         it), and folder: null, or while the folder is hidden the ids that come back with it",
    )];

impl Session {
    /// The section `inspect.section` with `params` leaves when `on_show` is the section on show,
    /// or `on_show` when it refuses them: an open dialog's cut, worked out at each step of a drag.
    /// It cuts the model as it is shown. Run as a command it reads a model brought up to date
    /// first: a whole evaluation of the design, thrown away with the copy it ran on, at each step.
    pub fn section_preview(&self, on_show: SectionState, params: &Value) -> SectionState {
        let (copy, made) = self.section_tried(&on_show, params);
        if made { copy.section_state() } else { on_show }
    }

    /// The copy [`Session::section_preview`] tries the change on, and whether it was made.
    pub(crate) fn section_tried(&self, on_show: &SectionState, params: &Value) -> (Session, bool) {
        let mut copy = self.scratch();
        copy.set_section_state(on_show.clone());
        let made = apply(&mut copy, params).is_ok();
        (copy, made)
    }

    /// The parts a box goes around, by body name: the world bodies `names` lists, and those of the
    /// components it lists with everything inside them, each once. No names: every visible body.
    pub fn section_box_parts(&self, names: &[String]) -> Result<Vec<(String, Body)>> {
        let cmd = "inspect.section";
        let state = self.world_state()?;
        let mut parts: Vec<&solidcraft_doc::ModelBody> = Vec::new();
        let mut requested = HashSet::new();
        let mut expanded = HashSet::new();
        let mut seen = HashSet::new();
        for name in names.iter().filter(|name| requested.insert(name.as_str())) {
            if let Some(b) = state.body(name) {
                if seen.insert(b.name.as_str()) {
                    parts.push(b);
                }
                continue;
            }
            let component = self.doc.resolve_component(name).map_err(|e| bad(cmd, e.to_string()))?;
            let Some(component) = component else {
                return Err(bad(cmd, super::no_body(name, state.bodies.iter().map(|b| b.name.as_str()))));
            };
            // A component can be named by both its name and its id. Even a component whose
            // bodies were all picked earlier is a valid request.
            if !expanded.insert(component) {
                continue;
            }
            let mut members = state.bodies.iter().filter(|b| in_component(&self.doc, self.doc.model_body_component(b), component)).peekable();
            if members.peek().is_none() {
                return Err(bad(cmd, format!("the component `{name}` has no body to put the box around")));
            }
            parts.extend(members.filter(|b| seen.insert(b.name.as_str())));
        }
        if names.is_empty() {
            parts.extend(state.bodies.iter().filter(|b| self.body_visible(&b.name) && seen.insert(b.name.as_str())));
        }
        Ok(parts.into_iter().map(|b| (b.name.clone(), b.body.clone())).collect())
    }
}

/// The box that just holds `parts` ([`Session::section_box_parts`]): the exact one of the bodies,
/// not of their display meshes. Measuring a large body for the first time can take long.
pub fn box_around(parts: &[(String, Body)]) -> Result<Aabb3> {
    let cmd = "inspect.section";
    let mut around = Aabb3::EMPTY;
    for (name, body) in parts {
        let of = body.exact_bounds().map_err(|e| bad(cmd, format!("the size of `{name}` can't be measured: {e}")))?;
        around = around.union(&of);
    }
    if around.is_empty() || !around.min.is_finite() || !around.max.is_finite() {
        return Err(bad(cmd, "there is no visible body to put the box around"));
    }
    Ok(around)
}

/// Whether one of `parts` reaches into the box `b`, decided on their exact faces: `false` only
/// where none does. A body that can't be read that way (a mesh, an open one) counts by its box.
pub fn box_holds_a_part(parts: &[(String, Body)], b: &Aabb3) -> bool {
    parts.iter().any(|(_, body)| reaches_into(body, b))
}

/// Whether `component` is `of` or lies inside it.
fn in_component(doc: &solidcraft_doc::Document, component: u64, of: u64) -> bool {
    let mut at = component;
    // A parent chain is no longer than the list of components, whatever a file says.
    for _ in 0..=doc.components.len() {
        if at == of {
            return true;
        }
        let Some(c) = doc.components.iter().find(|c| c.id == at) else { return false };
        at = c.parent;
    }
    false
}

/// How far a part must reach into a box to be in it (mm): less is touching it from outside. A side
/// flush with a face, or touching a round, is looked at this far inside the box, as the kernel
/// refuses a section 0.00001 mm beside a face (it does not close).
const BOX_TOUCH_MM: f64 = 0.001;

/// Whether `body` has material inside the box `b`: no side of the box that runs through the body
/// leaves it out, and either there is none, a corner of the body lies between them, or one of them
/// cuts it there. Touching the box from outside is not inside it.
fn reaches_into(body: &Body, b: &Aabb3) -> bool {
    let Ok(of) = body.exact_bounds() else { return true };
    // The inset can be narrower than a drawable slice. Use its six sides directly.
    let inset = b.inflated(-BOX_TOUCH_MM);
    let sides = [
        (1, inset.max, Vec3::X),
        (1, inset.min, -Vec3::X),
        (2, inset.max, Vec3::Y),
        (2, inset.min, -Vec3::Y),
        (3, inset.max, Vec3::Z),
        (3, inset.min, -Vec3::Z),
    ]
    .map(|(id, origin, normal)| SectionPlane { id, origin, normal });
    // The sides are square to the axes, so these two corners are the body's ends across each.
    let ends = [of.min, of.max];
    if sides.iter().any(|side| ends.iter().all(|p| !side.keeps(*p, 0.0))) {
        return false;
    }
    let through: Vec<&SectionPlane> = sides.iter().filter(|side| !ends.iter().all(|p| side.keeps(*p, 2.0 * BOX_TOUCH_MM))).collect();
    if through.is_empty() || body.is_mesh() || body.is_surface() {
        return true;
    }
    let mut corners = (0..body.vertex_count()).filter_map(|v| body.vertex_point(v));
    if corners.any(|p| through.iter().all(|side| side.keeps(p, 0.0))) {
        return true;
    }
    through.iter().enumerate().any(|(i, side)| {
        let others: Vec<(Vec3, Vec3)> = through.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, c)| (c.origin, c.normal)).collect();
        Plane::from_normal(side.origin, side.normal).is_none_or(|at| {
            solidcraft_kernel::plane_section_regions_within(body, &at, &others, SECTION_JOIN).map_or(true, |found| !found.is_empty())
        })
    })
}

/// A box as the section's planes: its slices square to X, Y and Z, by id, with their thickness.
/// They are the planes `YZ`, `XZ` and `XY` moved there, so an older version shows the same cut.
fn box_planes(b: &Aabb3) -> [(SectionPlane, f64); 3] {
    let [x, y, z] = cad_geom::plane_geom::box_slabs(b, SLICE_MIN_MM);
    [(1, x), (2, y), (3, z)].map(|(id, (origin, normal, thickness))| (SectionPlane { id, origin, normal }, thickness))
}

fn section(s: &mut Session, p: &Value) -> Result<Value> {
    let (made, around) = apply(s, p)?;
    let mut answer = reply(s, made);
    if let Some(around) = around
        && let Some(b) = s.section_box()
    {
        let empty = !box_holds_a_part(&s.section_box_parts(&[])?, &b);
        let note = empty.then(|| "The box contains no part.".to_string());
        let shown = contract::SectionBox { around, note, ..box_reply(&b) };
        answer["box"] = serde_json::to_value(shown).map_err(|e| bad("inspect.section", e.to_string()))?;
    }
    Ok(answer)
}

/// Make the change `p` asks for: the plane made, or null, and for a `box` the bodies it is around.
fn apply(s: &mut Session, p: &Value) -> Result<(Value, Option<Vec<String>>)> {
    let cmd = "inspect.section";
    let save = match p.get("save").filter(|v| !v.is_null()) {
        Some(_) => {
            let name = name_of(p, "save", cmd)?;
            room_for(s, &name, cmd)?;
            Some(name)
        }
        None => None,
    };
    let before: Vec<u64> = s.section.iter().map(|c| c.id).collect();
    let to_box = p.get("box").filter(|v| !v.is_null() && !flag(p, "clear", cmd).is_ok_and(|c| c == Some(true)));
    let around = to_box.map(|b| cut_to_box(s, p, b)).transpose()?;
    let mut params = std::borrow::Cow::Borrowed(p);
    let attachment = if around.is_some() {
        None
    } else if p.get("follow").is_some_and(|v| !v.is_null() && v.as_bool() != Some(false)) {
        Some(attachment(s, params.to_mut())?)
    } else {
        if p.get("pivot").is_some() || p.get("x_direction").is_some() {
            return Err(bad(cmd, "pivot and x_direction require a reference to follow"));
        }
        None
    };
    // The saved section's other planes, when `save_plane` says which one this plane takes over.
    // Resolved before the change, which forgets where the moved plane came from.
    let over = match p.get("save_plane").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => Some(saved_plane_over(s, save.as_deref(), v)?),
    };
    let made = if around.is_some() { Value::Null } else { change(s, &params)? };
    prune_plane_options(s);
    if let Some(name) = save {
        // The plane made or moved, or a box's three, which follow no reference.
        let id = made.get("id").and_then(Value::as_u64);
        if id.is_none() && around.is_none() {
            return Err(bad(cmd, "`save` keeps the plane made or moved: give it with `plane`"));
        }
        let all = s.section.iter().chain(&s.section_hidden).filter(|c| id.is_none_or(|id| c.id == id));
        let planes: Vec<SavedSectionPlane> = all.map(|c| SavedSectionPlane { attachment: attachment.clone(), ..saved_plane(s, c, false) }).collect();
        if planes.is_empty() {
            return Err(bad(cmd, "no plane to save"));
        }
        match over.zip(planes.first().cloned()) {
            None => keep(s, name, planes)?,
            Some((over, kept)) => keep_over(s, name, over, kept)?,
        }
    }
    // A plane on show shows the folder again, with the planes it hid.
    if !s.section.is_empty()
        && let Some(back) = s.section_folder.take()
    {
        set_shown(s, &back, true);
    }
    if let Some(back) = s.section_folder.as_mut() {
        back.retain(|id| s.section_hidden.iter().any(|c| c.id == *id));
        if s.section_hidden.is_empty() {
            s.section_folder = None;
        }
    }
    s.status_slot(crate::status_items::StatusId::Section, !s.section.is_empty());
    // A plane made or brought on show makes the section the newest effect.
    if !made.is_null() || around.is_some() || s.section.iter().any(|c| !before.contains(&c.id)) {
        s.status_activated(crate::status_items::StatusId::Section);
    }
    Ok((made, around))
}

/// Cut to the box `b` describes: its three slices, in place of the section on show. Its bodies.
fn cut_to_box(s: &mut Session, p: &Value, b: &Value) -> Result<Vec<String>> {
    let cmd = "inspect.section";
    let (add, hatch) = (flag(p, "add", cmd)?.unwrap_or(false), flag(p, "hatch", cmd)?);
    for key in ["clear", "flip"] {
        flag(p, key, cmd)?;
    }
    let given = |v: &Value, key: &str| v.get(key).is_some_and(|v| !v.is_null());
    let others = [
        "plane",
        "offset",
        "at",
        "flip",
        "slice",
        "replace",
        "remove",
        "hide",
        "show",
        "folder",
        "follow",
        "x_direction",
        "pivot",
        "scope",
        "save_plane",
    ];
    if let Some(key) = others.iter().find(|k| given(p, k)) {
        return Err(bad(cmd, format!("`box` makes the whole section: give it without `{key}`")));
    }
    let Some(keys) = b.as_object() else {
        return Err(bad(cmd, "`box` must be {around, space} or {min, max}"));
    };
    if let Some(key) = keys.keys().find(|k| !["around", "space", "min", "max"].contains(&k.as_str())) {
        return Err(bad(cmd, format!("`box` takes `around` and `space`, or `min` and `max`, not `{key}`")));
    }
    if add && !(s.section.is_empty() && s.section_hidden.is_empty()) {
        return Err(bad(cmd, format!("A box uses all {MAX_SECTION_PLANES} cut planes. Remove the other cuts first.")));
    }
    let corner = |key: &str| match b.get(key).filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(v) => crate::params::vec3(v)
            .map(Some)
            .ok_or_else(|| bad(cmd, format!("the box's `{key}` must be a point [x, y, z] of numbers in mm (each below 1e9 in size)"))),
    };
    let (to, around) = match (corner("min")?, corner("max")?) {
        (Some(min), Some(max)) => {
            if given(b, "around") || given(b, "space") {
                return Err(bad(cmd, "give the box either `around` and `space`, or `min` and `max`"));
            }
            let size = max - min;
            if let Some((axis, _)) = [("X", size.x), ("Y", size.y), ("Z", size.z)].into_iter().find(|(_, l)| *l < SLICE_MIN_MM - 1e-9) {
                return Err(bad(
                    cmd,
                    format!("a side of the box can't pass the opposite one: along {axis}, `max` must be at least {SLICE_MIN_MM} mm past `min`"),
                ));
            }
            (Aabb3 { min, max }, Vec::new())
        }
        (None, None) => {
            let names = string_list(cmd, b, "around")?;
            let space = length(s, b, "space", cmd)?.unwrap_or(BOX_SPACE_MM);
            if !(0.0..1e9).contains(&space) {
                return Err(bad(cmd, "the box's `space` must be a length of 0 or more"));
            }
            let parts = s.section_box_parts(&names)?;
            let to = box_around(&parts)?.inflated(space);
            // The whole design has no list of its bodies.
            (to, if names.is_empty() { Vec::new() } else { parts.into_iter().map(|(name, _)| name).collect() })
        }
        _ => return Err(bad(cmd, "give the box both `min` and `max`")),
    };
    let planes = box_planes(&to);
    s.section = planes.iter().map(|(c, _)| *c).collect();
    s.section_hidden.clear();
    s.section_slices = planes.iter().map(|(c, t)| (c.id, *t)).collect();
    // The box stays where it is and cuts every body: none of its planes takes over the reference or
    // the bodies of a plane it replaces.
    s.section_sources.clear();
    s.section_scopes.clear();
    s.section_hatch = hatch.unwrap_or(true);
    s.refresh_display();
    Ok(around)
}

/// A box as the replies give it.
fn box_reply(b: &Aabb3) -> contract::SectionBox {
    contract::SectionBox { min: arr(b.min), max: arr(b.max), size: arr(b.size()), around: Vec::new(), note: None }
}

/// The box a saved section's planes are, hidden ones counted; none where a plane leaves a body whole.
pub fn saved_section_box(planes: &[SavedSectionPlane]) -> Option<Aabb3> {
    if planes.iter().any(|c| !c.scope.is_all()) {
        return None;
    }
    let cuts: Vec<SectionPlane> = planes.iter().map(|c| SectionPlane { id: c.id, origin: c.origin, normal: c.normal }).collect();
    let slices = planes.iter().filter_map(|c| Some((c.id, c.slice?))).collect();
    crate::section_box(&cuts, &slices)
}

/// The saved section `save` names and its plane `save_plane` names, with where its planes are
/// on show (section slot, saved plane id).
struct SavedOver {
    id: u64,
    plane: u64,
    planes: Vec<SavedSectionPlane>,
    on_show: Vec<(u64, u64)>,
}

fn saved_plane_over(s: &Session, save: Option<&str>, plane: &Value) -> Result<SavedOver> {
    let cmd = "inspect.section";
    let name = save.ok_or_else(|| bad(cmd, "`save_plane` needs `save`"))?;
    let plane = plane.as_u64().ok_or_else(|| bad(cmd, "`save_plane` must be the id of one of the saved section's planes"))?;
    let saved = s
        .doc
        .saved_sections
        .iter()
        .find(|x| x.name == name && x.planes.iter().any(|q| q.id == plane))
        .ok_or_else(|| bad(cmd, format!("no saved section `{name}` with a plane {plane}")))?;
    let on_show = s.section_sources.iter().filter(|(_, (id, q))| *id == saved.id && *q != plane).map(|(&slot, &(_, q))| (slot, q)).collect();
    Ok(SavedOver { id: saved.id, plane, planes: saved.planes.clone(), on_show })
}

/// Keep `made` in place of one plane of a saved section, the others staying as saved.
fn keep_over(s: &mut Session, name: String, over: SavedOver, made: SavedSectionPlane) -> Result<()> {
    let slot = made.id;
    let made = SavedSectionPlane { id: over.plane, ..made };
    let planes = over.planes.into_iter().map(|q| if q.id == over.plane { made.clone() } else { q }).collect();
    keep(s, name, planes)?;
    // The section on show may number its planes otherwise than the saved one does.
    s.section_sources.retain(|_, (id, _)| *id != over.id);
    for (slot, plane) in over.on_show.into_iter().chain([(slot, over.plane)]) {
        if s.saved_section_plane(over.id, plane).is_some_and(|q| q.attachment.is_some()) {
            s.section_sources.insert(slot, (over.id, plane));
        }
    }
    s.sync_section_sources();
    Ok(())
}

/// Move the planes `ids` names between those on show and the hidden ones.
fn set_shown(s: &mut Session, ids: &[u64], shown: bool) {
    let (from, to) = if shown { (&mut s.section_hidden, &mut s.section) } else { (&mut s.section, &mut s.section_hidden) };
    to.extend(from.iter().filter(|c| ids.contains(&c.id)).copied());
    from.retain(|c| !ids.contains(&c.id));
    to.sort_by_key(|c| c.id);
}

/// A non-empty list of placed body names. Resolve only on input: a body suppressed while a
/// saved section is on show should rejoin that section as soon as it comes back.
fn requested_scope(s: &Session, p: &Value, cmd: &str) -> Result<Option<SectionScope>> {
    let Some(value) = p.get("scope").filter(|v| !v.is_null()) else { return Ok(None) };
    if p.get("plane").is_none_or(Value::is_null) || bool_(p, "clear") == Some(true) {
        return Err(bad(cmd, "give `scope` with the plane to make or move"));
    }
    let scope: SectionScope =
        serde_json::from_value(value.clone()).map_err(|_| bad(cmd, "`scope` must be all, {include: [body names]} or {exclude: [body names]}"))?;
    if let SectionScope::Include(names) | SectionScope::Exclude(names) = &scope {
        if names.is_empty() {
            return Err(bad(cmd, "choose at least one body for `scope`"));
        }
        let world = s.world_state()?;
        let known: std::collections::HashSet<_> = world.bodies.iter().map(|b| b.name.as_str()).collect();
        if let Some(name) = names.iter().find(|n| !known.contains(n.as_str())) {
            return Err(bad(cmd, format!("unknown body `{name}` in `scope`")));
        }
    }
    Ok(Some(scope))
}

/// The change `p` asks for; the plane made, or null.
fn change(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.section";
    // Every flag is read before the first return, so a flag that cannot be read is refused whatever else is asked.
    let (clear, add, flip, hatch) = (flag(p, "clear", cmd)?, flag(p, "add", cmd)?.unwrap_or(false), flag(p, "flip", cmd)?, flag(p, "hatch", cmd)?);
    let requested = requested_scope(s, p, cmd)?;
    if clear.unwrap_or(false) {
        s.section.clear();
        s.section_hidden.clear();
        s.section_slices.clear();
        s.section_scopes.clear();
        s.section_sources.clear();
        s.refresh_display();
        return Ok(Value::Null);
    }
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    if given("folder") {
        if ["plane", "replace", "remove", "hide", "show"].iter().any(|k| given(k)) || add {
            return Err(bad(cmd, "`folder` is given alone, without `plane`, `add`, `replace`, `remove`, `hide` or `show`"));
        }
        let shown = bool_(p, "folder").ok_or_else(|| bad(cmd, "`folder` must be true or false"))?;
        match (shown, s.section_folder.take()) {
            (true, Some(back)) => set_shown(s, &back, true),
            (false, None) => {
                let on: Vec<u64> = s.section.iter().map(|c| c.id).collect();
                set_shown(s, &on, false);
                s.section_folder = Some(on);
            }
            (_, back) => s.section_folder = back,
        }
        s.refresh_display();
        return Ok(Value::Null);
    }
    if given("hide") || given("show") {
        if (given("hide") && given("show")) || ["plane", "replace", "remove"].iter().any(|k| given(k)) || add {
            return Err(bad(cmd, "`hide` and `show` take plane ids alone: give one of them without `plane`, `add`, `replace` or `remove`"));
        }
        let (key, hide) = if given("hide") { ("hide", true) } else { ("show", false) };
        let ids = plane_ids(s, p.get(key), key, cmd)?;
        // While the folder is hidden, a plane's eye changes only whether it comes back with it.
        if let Some(back) = s.section_folder.as_mut() {
            back.retain(|id| !ids.contains(id));
            if !hide {
                back.extend(&ids);
                back.sort_unstable();
                back.dedup();
            }
        } else {
            set_shown(s, &ids, !hide);
        }
        s.refresh_display();
        return Ok(Value::Null);
    }
    let id_of = |key: &str| -> Result<Option<u64>> {
        match p.get(key).filter(|v| !v.is_null()) {
            None => Ok(None),
            Some(v) => v.as_u64().map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be the id of one of the section's planes"))),
        }
    };
    let replace = id_of("replace")?;
    if replace.is_some() && (add || given("remove")) {
        return Err(bad(cmd, "`replace` moves one plane: give it without `add` or `remove`"));
    }
    let known = |s: &Session, id: u64| s.section.iter().chain(&s.section_hidden).any(|c| c.id == id);
    if let Some(id) = replace
        && !known(s, id)
    {
        return Err(bad(cmd, format!("the section has no plane {id}")));
    }
    if let Some(v) = p.get("remove").filter(|v| !v.is_null()) {
        if p.get("plane").is_some() || add {
            return Err(bad(cmd, "give either a `plane` to cut with or the `remove` id of one, not both"));
        }
        let id = v.as_u64().ok_or_else(|| bad(cmd, "`remove` must be the id of one of the section's planes"))?;
        if !known(s, id) {
            return Err(bad(cmd, format!("the section has no plane {id}")));
        }
        s.section.retain(|c| c.id != id);
        s.section_hidden.retain(|c| c.id != id);
        s.section_sources.remove(&id);
        s.refresh_display();
        return Ok(Value::Null);
    }
    let (origin, normal, axis) = moved_plane(s, p, cmd)?;
    let normal = if flip.unwrap_or(false) { -normal } else { normal };
    // `+ 0.0` turns a negative zero (a flipped axis, a plane's own cross product) into a plain zero in the reply.
    let normal = Vec3::new(normal.x + 0.0, normal.y + 0.0, normal.z + 0.0);
    let slice = length(s, p, "slice", cmd)?;
    if slice.is_some_and(|t| !t.is_finite() || t < 0.0) {
        return Err(bad(cmd, "`slice` must be a thickness of 0 or more"));
    }
    if !origin.is_finite() || !normal.is_finite() || (normal.len() - 1.0).abs() > 1e-6 {
        return Err(bad(cmd, "the plane must be finite"));
    }
    let hatch = match hatch {
        Some(h) => h,
        None if add || replace.is_some() => s.section_hatch,
        None => true,
    };
    let scope = requested.or_else(|| replace.and_then(|id| s.section_scopes.get(&id).cloned())).filter(|scope| !scope.is_all());
    let same = |c: &SectionPlane| {
        Some(c.id) != replace && s.section_scopes.get(&c.id) == scope.as_ref() && same_half_space((c.origin, c.normal), (origin, normal))
    };
    // The plane is one the hidden Analysis folder brings back: it cuts nothing now, so adding it
    // shows the folder again, with it, and adds nothing (#29123). It stays as it is.
    if add
        && let Some(twin) = s.section_hidden.iter().find(|c| same(c)).copied()
        && s.section_folder.as_ref().is_some_and(|back| back.contains(&twin.id))
    {
        set_shown(s, &[twin.id], true);
        s.section_hatch = hatch;
        s.refresh_display();
        let mut made = json!({"id": twin.id, "origin": twin.origin, "normal": arr(twin.normal), "hatch": hatch});
        if let Some(t) = s.section_slices.get(&twin.id) {
            made["slice"] = json!(t);
        }
        if let Some(i) = axis {
            made["axis"] = json!(["X", "Y", "Z"].get(i).copied().unwrap_or("?"));
            made["at"] = json!(axis_component(twin.origin, i));
        }
        return Ok(made);
    }
    let twice = |s: &Session| s.section.iter().chain(&s.section_hidden).any(same);
    if (add || replace.is_some()) && twice(s) {
        return Err(bad(cmd, "the section already cuts with this plane"));
    }
    // Each slice cuts with two walls; the renderer takes at most MAX_SECTION_PLANES.
    let cuts_without = |s: &Session, id: Option<u64>| {
        s.section
            .iter()
            .chain(&s.section_hidden)
            .filter(|c| Some(c.id) != id)
            .map(|c| if s.section_slices.contains_key(&c.id) { 2 } else { 1 })
            .sum::<usize>()
    };
    let own = if slice.is_some() { 2 } else { 1 };
    let others = match (replace, add) {
        (Some(id), _) => cuts_without(s, Some(id)),
        (None, true) => cuts_without(s, None),
        (None, false) => 0,
    };
    if others + own > MAX_SECTION_PLANES {
        return Err(bad(cmd, format!("a section cuts with at most {MAX_SECTION_PLANES} planes, a slice counting as two; remove one first")));
    }
    let id = if let Some(id) = replace {
        s.section_hidden.retain(|c| c.id != id);
        s.section_sources.remove(&id);
        match s.section.iter_mut().find(|c| c.id == id) {
            Some(c) => (c.origin, c.normal) = (origin, normal),
            None => {
                s.section.push(SectionPlane { id, origin, normal });
                s.section.sort_by_key(|c| c.id);
            }
        }
        id
    } else if add {
        if s.section.len() + s.section_hidden.len() >= MAX_SECTION_PLANES {
            return Err(bad(cmd, format!("a section cuts with at most {MAX_SECTION_PLANES} planes; remove one first")));
        }
        let id = free_id(s);
        s.section.push(SectionPlane { id, origin, normal });
        s.section.sort_by_key(|c| c.id);
        id
    } else {
        s.section.clear();
        s.section_hidden.clear();
        s.section_slices.clear();
        s.section_scopes.clear();
        s.section_sources.clear();
        s.section.push(SectionPlane { id: 1, origin, normal });
        1
    };
    match scope {
        Some(scope) => s.section_scopes.insert(id, scope),
        None => s.section_scopes.remove(&id),
    };
    match slice {
        Some(t) => s.section_slices.insert(id, t),
        None => s.section_slices.remove(&id),
    };
    s.section_hatch = hatch;
    s.refresh_display();
    let mut made = json!({"id": id, "origin": origin, "normal": normal, "hatch": hatch});
    if let Some(t) = slice {
        made["slice"] = json!(t);
    }
    if let Some(i) = axis {
        made["axis"] = json!(["X", "Y", "Z"].get(i).copied().unwrap_or("?"));
        made["at"] = json!(axis_component(origin, i));
    }
    Ok(made)
}

/// A true-or-false parameter: left out or null is `None`; anything but a boolean is refused, not
/// read as left out.
fn flag(p: &Value, key: &str, cmd: &str) -> Result<Option<bool>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be true or false"))),
    }
}

/// Forget the options of planes the section no longer has.
fn prune_plane_options(s: &mut Session) {
    let known: Vec<u64> = s.section.iter().chain(&s.section_hidden).map(|c| c.id).collect();
    s.section_slices.retain(|id, _| known.contains(id));
    s.section_scopes.retain(|id, _| known.contains(id));
    s.section_sources.retain(|id, _| known.contains(id));
}

/// The lowest id no plane of the section has (a section with room for one more always has one):
/// ids stay within 1 to [`MAX_SECTION_PLANES`], so no two planes share a hatch angle
/// (`solidcraft_viewport::section_hatch_of`).
fn free_id(s: &Session) -> u64 {
    (1..=MAX_SECTION_PLANES as u64).find(|id| !s.section.iter().chain(&s.section_hidden).any(|c| c.id == *id)).unwrap_or(1)
}

/// The ids `hide` or `show` names: one id or a list, each one of the section's planes.
fn plane_ids(s: &Session, v: Option<&Value>, key: &str, cmd: &str) -> Result<Vec<u64>> {
    let one = |v: &Value| v.as_u64().ok_or_else(|| bad(cmd, format!("`{key}` must be a plane's id or a list of them")));
    let ids = match v {
        Some(Value::Array(a)) => a.iter().map(one).collect::<Result<Vec<u64>>>()?,
        Some(v) => vec![one(v)?],
        None => Vec::new(),
    };
    match ids.iter().find(|id| !s.section.iter().chain(&s.section_hidden).any(|c| c.id == **id)) {
        Some(id) => Err(bad(cmd, format!("the section has no plane {id}"))),
        None => Ok(ids),
    }
}

/// The reply: the plane made (or null) and every plane of the section, by id.
fn reply(s: &Session, mut made: Value) -> Value {
    if let Some(scope) = made.get("id").and_then(Value::as_u64).and_then(|id| s.section_scopes.get(&id)) {
        made["scope"] = json!(scope);
    }
    let mut all: Vec<(&SectionPlane, bool)> = s.section.iter().map(|c| (c, false)).chain(s.section_hidden.iter().map(|c| (c, true))).collect();
    all.sort_by_key(|(c, _)| c.id);
    let planes: Vec<Value> = all
        .iter()
        .map(|(c, hidden)| {
            let mut v = json!({"id": c.id, "origin": c.origin, "normal": arr(c.normal), "hidden": hidden});
            if let Some(scope) = s.section_scopes.get(&c.id) {
                v["scope"] = json!(scope);
            }
            if let Some(t) = s.section_slices.get(&c.id) {
                v["slice"] = json!(t);
            }
            v
        })
        .collect();
    let made = if s.section.is_empty() && s.section_hidden.is_empty() { Value::Null } else { made };
    let mut answer = json!({"section": made, "planes": planes, "folder": s.section_folder});
    if let Some(b) = s.section_box() {
        answer["box"] = json!(box_reply(&b));
    }
    answer
}

/// A construction plane (name or id) as it stands in the world, with its own x and y axes.
pub(super) fn construction_plane(s: &Session, v: &Value, cmd: &str) -> Result<Plane> {
    let r = super::features::plane_param(s, Some(v), cmd)?;
    let solidcraft_doc::PlaneRef::Construction { feature, .. } = &r else { return Err(bad(cmd, "`plane` must be a plane")) };
    let st = s.world_state()?;
    let c = st
        .construct
        .iter()
        .find(|c| c.feature == feature.0)
        .ok_or_else(|| bad(cmd, format!("construction plane `{feature}` is not built (rolled back, suppressed or failed)")))?;
    let solidcraft_doc::construct::ConstructGeom::Plane(pl) = &c.geom else {
        return Err(bad(cmd, format!("construction plane `{}` is not built (rolled back, suppressed or failed)", c.name)));
    };
    Ok(*pl)
}

/// What an `{origin, normal}` plane's `origin` and `normal` may be: three numbers, each below 1e9
/// in size, as every other place and direction (`params::vec3`).
const PLANE_ORIGIN: &str = "the plane's `origin` must be a point [x, y, z] of numbers (each below 1e9 in size)";
const PLANE_NORMAL: &str = "the plane's `normal` must be a direction [x, y, z] of numbers (each below 1e9 in size)";

/// The `plane` parameter: a point on it, its unit normal and, for a named plane, the world axis
/// along its normal.
pub(super) fn plane(s: &Session, p: &Value, cmd: &str) -> Result<(Vec3, Vec3, Option<usize>)> {
    Ok(match p.get("plane") {
        Some(Value::String(n)) if Plane::named(n.trim()).is_some() => {
            // Apply the same ambiguity check as modelling commands before treating a name as an origin alias.
            super::features::plane_param(s, p.get("plane"), cmd)?;
            let pl = Plane::named(n.trim()).ok_or_else(|| bad(cmd, format!("unknown plane `{n}`")))?;
            let normal = pl.normal();
            let axis = [normal.x, normal.y, normal.z].iter().position(|c| c.abs() > 0.5);
            (pl.origin, normal, axis)
        }
        // A construction plane (name or id): where it stands in the world, its component placed,
        // as the viewport draws it. The cut and the reply are in the world.
        Some(v @ (Value::String(_) | Value::Number(_))) => {
            let pl = construction_plane(s, v, cmd)?;
            (pl.origin, pl.normal(), None)
        }
        Some(o @ Value::Object(_)) => {
            let origin = match o.get("origin") {
                None => Vec3::ZERO,
                Some(v) => crate::params::vec3(v).ok_or_else(|| bad(cmd, PLANE_ORIGIN))?,
            };
            // A normal that is not three numbers within the limit is not called zero.
            let given = o.get("normal").and_then(crate::params::vec3).ok_or_else(|| bad(cmd, PLANE_NORMAL))?;
            let n = given.normalized().ok_or_else(|| bad(cmd, "the plane needs a non-zero `normal`"))?;
            (origin, n, None)
        }
        _ => return Err(bad(cmd, "`plane` must be XY, XZ, YZ, a construction plane name or id, or {origin, normal}")),
    })
}

/// The length `key` gives. A bare number is in the design's length unit, as the Section Analysis
/// dialog shows it.
pub(super) fn length(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<Option<f64>> {
    // Left out or null is no distance; a value no distance can take is refused, not read as left
    // out (the plane would be made at the origin).
    let Some(e) = expr(p, key) else {
        return match p.get(key) {
            None | Some(Value::Null) => Ok(None),
            other => Err(bad(cmd, format!("`{key}` {}", expr_problem(other)))),
        };
    };
    let kind = solidcraft_doc::expr::Kind::Length;
    let typed: solidcraft_doc::Expr = s.doc.with_design_unit(&e, kind).into();
    crate::cmd::features::typed_value(&s.doc, &typed, kind).map(Some).map_err(|e| bad(cmd, format!("{key}: {e}")))
}

/// The `plane` parameter ([`plane`]) moved by `offset` or to `at`.
pub(super) fn moved_plane(s: &Session, p: &Value, cmd: &str) -> Result<(Vec3, Vec3, Option<usize>)> {
    let (origin, normal, axis) = plane(s, p, cmd)?;
    let (offset, at) = (length(s, p, "offset", cmd)?, length(s, p, "at", cmd)?);
    let offset = match (offset, at, axis) {
        (Some(_), Some(_), _) => return Err(bad(cmd, "give either `offset` (along the normal) or `at` (a world coordinate), not both")),
        (_, Some(_), None) => return Err(bad(cmd, "`at` needs a named plane (XY, XZ, YZ); move an {origin, normal} plane by its origin")),
        // The named planes pass through the world origin, and the offset runs against the normal.
        (_, Some(at), Some(i)) => -at * axis_component(normal, i).signum(),
        (offset, None, _) => offset.unwrap_or(0.0),
    };
    Ok((origin - normal * offset, normal, axis))
}

/// Whether the command was cancelled: a reading of many cuts asks before each.
pub(super) fn cancelled() -> bool {
    solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) || solidcraft_kernel::watch::cancelled()
}

/// `inspect.section.measure`: the area, perimeter and centroid of each region where a plane cuts
/// each body, on the exact faces. Reads only: the section on show stays as it is.
fn measure(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.section.measure";
    // A length that can't be read is refused: read as left out, it would measure another plane.
    for key in ["offset", "at"] {
        if p.get(key).is_some_and(|v| !v.is_null()) && expr(p, key).is_none() {
            return Err(bad(cmd, format!("`{key}` must be a length or an expression")));
        }
    }
    let (origin, normal, _) = moved_plane(s, p, cmd)?;
    // The plane's own axes are the ones the second moments are about.
    let cut = super::measure_moments::axes_on(normal.into(), None)
        .map(|[x, y]| Plane { origin, x: x.into(), y: y.into() })
        .filter(|c| c.origin.is_finite() && c.x.is_finite() && c.y.is_finite())
        .ok_or_else(|| bad(cmd, "the plane must be finite"))?;
    let named = string_list(cmd, p, "bodies")?;
    let state = s.world_state()?;
    if let Some(name) = named.iter().find(|n| !state.bodies.iter().any(|b| b.name == **n)) {
        return Err(bad(cmd, format!("unknown body name `{name}`")));
    }
    let (mut bodies, mut unmeasured, mut area) = (Vec::new(), Vec::new(), 0.0);
    for b in state.bodies.iter().filter(|b| if named.is_empty() { s.body_visible(&b.name) } else { named.contains(&b.name) }) {
        if cancelled() {
            return Err(crate::EngineError::Cancelled(cmd.into()));
        }
        let left_out = |reason: String| contract::SectionUnmeasured { body: b.name.clone(), reason };
        if b.body.is_mesh() {
            unmeasured.push(left_out("mesh body: it has no exact faces to section".into()));
            continue;
        }
        if b.body.is_surface() {
            unmeasured.push(left_out("open body: its section encloses no area".into()));
            continue;
        }
        match solidcraft_kernel::section_measure(&b.body, &cut, SECTION_JOIN) {
            // A body the plane misses is listed only when asked for by name.
            Ok(regions) if regions.is_empty() && named.is_empty() => {}
            Ok(regions) => {
                let Some((moments, whole)) = super::measure_moments::of_regions(regions.iter().map(|r| &r.region)) else {
                    unmeasured.push(left_out("the second moments of area of its section are not finite".into()));
                    continue;
                };
                let body = contract::SectionBody {
                    body: b.name.clone(),
                    area_mm2: regions.iter().map(|r| r.area).sum(),
                    perimeter_mm: regions.iter().map(|r| r.perimeter).sum(),
                    region_count: regions.len(),
                    centroid: whole.map(|(c, _)| arr(cut.to_world(c.into()))),
                    second_moments: whole.map(|(_, m)| m),
                    regions: regions
                        .iter()
                        .zip(moments)
                        .map(|(r, second_moments)| contract::SectionRegion {
                            area_mm2: r.area,
                            perimeter_mm: r.perimeter,
                            centroid: arr(r.centroid),
                            holes: r.holes,
                            second_moments,
                        })
                        .collect(),
                };
                area += body.area_mm2;
                bodies.push(body);
            }
            // A stop inside the kernel ends the command: the body is not one it can't measure.
            Err(_) if cancelled() => return Err(crate::EngineError::Cancelled(cmd.into())),
            Err(e) => unmeasured.push(left_out(e.to_string())),
        }
    }
    // `+ 0.0` turns a negative zero into a plain zero.
    let reply = contract::SectionMeasured {
        origin: arr(origin).map(|v| v + 0.0),
        normal: arr(normal).map(|v| v + 0.0),
        x_axis: arr(cut.x),
        y_axis: arr(cut.y),
        area_mm2: area,
        bodies,
        unmeasured,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn axis_component(v: Vec3, i: usize) -> f64 {
    match i {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

/// A vector as the replies give it, with plain zeros: `+ 0.0` turns a negative zero (one a plane
/// of an older version kept) into 0.
fn arr(v: Vec3) -> [f64; 3] {
    [v.x + 0.0, v.y + 0.0, v.z + 0.0]
}

/// Every plane of the section by id, hidden ones included.
fn plane_states(s: &Session) -> Vec<contract::SectionPlaneState> {
    let mut all: Vec<(&SectionPlane, bool)> = s.section.iter().map(|c| (c, false)).chain(s.section_hidden.iter().map(|c| (c, true))).collect();
    all.sort_by_key(|(c, _)| c.id);
    all.iter()
        .map(|(c, hidden)| contract::SectionPlaneState {
            id: c.id,
            origin: arr(c.origin),
            normal: arr(c.normal),
            hidden: *hidden,
            stale: active_attachment(s, c.id).map(|a| a.stale),
            reference: active_attachment(s, c.id).map(|a| s.section_support_label(&a.support)),
            slice: s.section_slices.get(&c.id).copied(),
            scope: s.section_scopes.get(&c.id).cloned(),
        })
        .collect()
}

/// A name from the parameter `key`: trimmed, 1 to 128 characters.
fn name_of(p: &Value, key: &str, cmd: &str) -> Result<String> {
    let name = str_(p, key).map(str::trim).unwrap_or_default();
    if SavedSection::name_is_valid(name) { Ok(name.to_string()) } else { Err(bad(cmd, format!("`{key}` must be 1…128 characters"))) }
}

/// The index of the saved section called `name`.
fn saved_index(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    let name = str_(p, "section").ok_or_else(|| bad(cmd, "`section` must be the name of a saved section"))?;
    s.doc.saved_sections.iter().position(|x| x.name == name).ok_or_else(|| bad(cmd, format!("no saved section `{name}`")))
}

/// A saved section with its attached planes where the view shows their supports.
fn shown_section(s: &Session, saved: &SavedSection) -> SavedSection {
    let mut shown = saved.clone();
    shown.planes = s.shown_section_planes(shown.planes);
    shown
}

/// What a saved section shows, or why it can't be shown (a design file can hold anything).
fn state_of(saved: &SavedSection) -> std::result::Result<crate::SectionState, String> {
    if saved.planes.len() > MAX_SECTION_PLANES {
        return Err(format!("the saved section `{}` has more than {MAX_SECTION_PLANES} planes", saved.name));
    }
    let mut state = crate::SectionState { hatch: saved.hatch, ..Default::default() };
    for (i, c) in saved.planes.iter().enumerate() {
        let id_ok = c.id >= 1 && c.id <= MAX_SECTION_PLANES as u64 && !saved.planes.iter().take(i).any(|o| o.id == c.id);
        if !id_ok || !c.origin.is_finite() || !c.normal.is_finite() || (c.normal.len() - 1.0).abs() > 1e-6 {
            return Err(format!("the saved section `{}` holds a plane that can't be shown", saved.name));
        }
        let plane = SectionPlane { id: c.id, origin: c.origin, normal: c.normal };
        if let Some(t) = c.slice {
            if !t.is_finite() || t < 0.0 {
                return Err(format!("the saved section `{}` holds a plane that can't be shown", saved.name));
            }
            state.slices.insert(c.id, t);
        }
        if !c.scope.is_all() {
            state.scopes.insert(c.id, c.scope.clone());
        }
        if c.attachment.is_some() {
            state.sources.insert(c.id, (saved.id, c.id));
        }
        if c.hidden { state.hidden.push(plane) } else { state.planes.push(plane) }
    }
    state.planes.sort_by_key(|c| c.id);
    state.hidden.sort_by_key(|c| c.id);
    Ok(state)
}

/// The plane Look At faces for `view.normal_to`'s `section`, with the bodies it cuts: a plane of the
/// section by its id, hidden or not, or a saved section's first plane by the section's name.
pub(super) fn faced_plane(s: &Session, section: &Value, cmd: &str) -> Result<(SectionPlane, SectionScope)> {
    let with_scope = |c: SectionPlane, scopes: &crate::SectionScopes| (c, scopes.get(&c.id).cloned().unwrap_or_default());
    if let Some(id) = section.as_u64() {
        let plane = s.section.iter().chain(&s.section_hidden).find(|c| c.id == id).copied();
        return plane.map(|c| with_scope(c, &s.section_scopes)).ok_or_else(|| bad(cmd, format!("the section has no plane {id}")));
    }
    let name = section.as_str().ok_or_else(|| bad(cmd, "`section` must be the id of one of the section's planes or the name of a saved section"))?;
    let saved = s.doc.saved_sections.iter().find(|x| x.name == name).ok_or_else(|| bad(cmd, format!("no saved section `{name}`")))?;
    let state = state_of(saved).map_err(|why| bad(cmd, why))?;
    let plane = state.planes.first().or(state.hidden.first()).copied();
    plane.map(|c| with_scope(c, &state.scopes)).ok_or_else(|| bad(cmd, format!("the saved section `{name}` has no plane")))
}

/// A saved plane can be shown through another point on the same oriented plane.
fn same_planes(a: &[SectionPlane], b: &[SectionPlane]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.id == b.id && same_half_space((a.origin, a.normal), (b.origin, b.normal)))
}

fn saved_plane(s: &Session, c: &SectionPlane, hidden: bool) -> SavedSectionPlane {
    SavedSectionPlane {
        attachment: active_attachment(s, c.id).cloned().map(Box::new),
        id: c.id,
        origin: c.origin,
        normal: c.normal,
        hidden,
        slice: s.section_slices.get(&c.id).copied(),
        scope: s.section_scopes.get(&c.id).cloned().unwrap_or_default(),
    }
}

/// Keep the section on show under a name, replacing a saved section of that name.
fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.section.save";
    let name = name_of(p, "name", cmd)?;
    // While the folder is hidden, the planes that come back with it are the ones that show.
    let back: Vec<u64> = s.section_folder.clone().unwrap_or_default();
    let mut planes: Vec<SavedSectionPlane> = s
        .section
        .iter()
        .map(|c| (c, false))
        .chain(s.section_hidden.iter().map(|c| (c, !back.contains(&c.id))))
        .map(|(c, hidden)| saved_plane(s, c, hidden))
        .collect();
    planes.sort_by_key(|c| c.id);
    // One plane of the section, kept as one on show.
    if let Some(v) = p.get("plane").filter(|v| !v.is_null()) {
        let id = v.as_u64().ok_or_else(|| bad(cmd, "`plane` must be the id of one of the section's planes"))?;
        planes.retain(|c| c.id == id);
        if planes.is_empty() {
            return Err(bad(cmd, format!("the section has no plane {id}")));
        }
        for c in &mut planes {
            c.hidden = false;
        }
    }
    if planes.is_empty() {
        return Err(bad(cmd, "there is no Section Analysis to save: make a section first"));
    }
    room_for(s, &name, cmd)?;
    let count = planes.len();
    keep(s, name.clone(), planes)?;
    serde_json::to_value(contract::SectionSaved { section: name, planes: count, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}

/// Whether a saved section called `name` can be kept: one of that name is replaced, else there
/// must be room for one more.
fn room_for(s: &Session, name: &str, cmd: &str) -> Result<()> {
    if !s.doc.saved_sections.iter().any(|x| x.name == name) && s.doc.saved_sections.len() >= MAX_SAVED_SECTIONS {
        return Err(bad(cmd, "too many saved sections"));
    }
    Ok(())
}

/// Keep `planes` as the saved section `name` (checked by [`room_for`]), with the section's hatch,
/// replacing one of that name. They come as the view shows them, and the design keeps an attached
/// one by its own placements.
fn keep(s: &mut Session, name: String, planes: Vec<SavedSectionPlane>) -> Result<()> {
    let planes = s.kept_section_planes(planes);
    let id = match s.doc.saved_sections.iter().find(|x| x.name == name).map(|x| x.id) {
        Some(id) if id != 0 => id,
        _ => s.doc_mut().allocate_id()?,
    };
    s.section_sources.retain(|_, (saved, _)| *saved != id);
    for p in &planes {
        if p.attachment.is_some() {
            // Save As copies the binding without taking the original's live slot.
            s.section_sources.entry(p.id).or_insert((id, p.id));
        }
    }
    let saved = SavedSection { id, name, planes, hatch: s.section_hatch };
    let d = s.doc_mut();
    match d.saved_sections.iter().position(|x| x.name == saved.name) {
        Some(i) => {
            if let Some(slot) = d.saved_sections.get_mut(i) {
                *slot = saved;
            }
        }
        None => d.saved_sections.push(saved),
    }
    s.sync_section_sources();
    Ok(())
}

/// Show a saved section in place of the one on show.
fn show(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.section.show";
    let i = saved_index(s, p, cmd)?;
    let saved = shown_section(s, s.doc.saved_sections.get(i).ok_or_else(|| bad(cmd, "no such saved section"))?);
    let state = state_of(&saved).map_err(|m| bad(cmd, m))?;
    if flag(p, "add", cmd)?.unwrap_or(false) {
        add_planes(s, &state, cmd)?;
        s.section_hatch = saved.hatch;
        s.refresh_display();
        s.status_slot(crate::status_items::StatusId::Section, !s.section.is_empty());
        s.status_activated(crate::status_items::StatusId::Section);
    } else {
        s.set_section_state(state);
    }
    serde_json::to_value(contract::SectionShown {
        section: saved.name,
        planes: plane_states(s),
        to_box: s.section_box().map(|b| box_reply(&b)),
        hatch: s.section_hatch,
        param_warnings: Vec::new(),
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

/// Show the saved cuts alongside the current ones. Reuse an existing cut even
/// if its point moved along the plane. Keep different saved sources separate.
fn add_planes(s: &mut Session, state: &crate::SectionState, cmd: &str) -> Result<()> {
    if let Some(back) = s.section_folder.take() {
        set_shown(s, &back, true);
    }
    for c in &state.planes {
        let slice = state.slices.get(&c.id).copied();
        let width = |s: &Session, id: u64| if s.section_slices.contains_key(&id) { 2 } else { 1 };
        let cuts: usize = s.section.iter().chain(&s.section_hidden).map(|c| width(s, c.id)).sum();
        // A plain plane can still become a slice or vice versa. Two slices
        // of different thicknesses are separate cuts, even at the same centre.
        let found = s
            .section
            .iter()
            .chain(&s.section_hidden)
            .find(|o| {
                s.section_sources.get(&o.id) == state.sources.get(&c.id)
                    && s.section_scopes.get(&o.id) == state.scopes.get(&c.id)
                    && same_half_space((o.origin, o.normal), (c.origin, c.normal))
                    && s.section_slices.get(&o.id).zip(slice).is_none_or(|(&old, new)| old == new)
            })
            .map(|o| o.id);
        // A plane already there counts once: as it is now, or as the slice it becomes.
        let was = found.map_or(0, |id| width(s, id));
        if cuts - was + if slice.is_some() { 2 } else { 1 } > MAX_SECTION_PLANES
            || (found.is_none() && s.section.len() + s.section_hidden.len() >= MAX_SECTION_PLANES)
        {
            return Err(bad(cmd, format!("a section cuts with at most {MAX_SECTION_PLANES} planes, a slice counting as two; hide one first")));
        }
        if let Some(id) = found {
            set_shown(s, &[id], true);
            match slice {
                Some(t) => s.section_slices.insert(id, t),
                None => s.section_slices.remove(&id),
            };
            continue;
        }
        let id = free_id(s);
        if let Some(scope) = state.scopes.get(&c.id) {
            s.section_scopes.insert(id, scope.clone());
        }
        if let Some(source) = state.sources.get(&c.id) {
            s.section_sources.insert(id, *source);
        }
        s.section.push(SectionPlane { id, origin: c.origin, normal: c.normal });
        s.section.sort_by_key(|c| c.id);
        if let Some(t) = slice {
            s.section_slices.insert(id, t);
        }
    }
    Ok(())
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.section.rename";
    let i = saved_index(s, p, cmd)?;
    let name = name_of(p, "name", cmd)?;
    if s.doc.saved_sections.iter().enumerate().any(|(j, x)| j != i && x.name == name) {
        return Err(bad(cmd, format!("another saved section is called `{name}`")));
    }
    let mut count = 0;
    if let Some(x) = s.doc_mut().saved_sections.get_mut(i) {
        x.name = name.clone();
        count = x.planes.len();
    }
    serde_json::to_value(contract::SectionSaved { section: name, planes: count, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.section.delete";
    let i = saved_index(s, p, cmd)?;
    let gone = s.doc_mut().saved_sections.remove(i);
    // Its planes leave the section on show with it (#32599): left there, the cut stayed on the
    // model with no saved section to name it. A plane of the section is the saved one as the
    // browser tells it: the same half-space and the same slice.
    let is_saved = |s: &Session, c: &SectionPlane| {
        if let Some((saved, _)) = s.section_sources.get(&c.id) {
            return *saved == gone.id;
        }
        gone.planes.iter().any(|p| {
            p.attachment.is_none()
                && !p.hidden
                && same_half_space((c.origin, c.normal), (p.origin, p.normal))
                && p.slice == s.section_slices.get(&c.id).copied()
                && s.section_scopes.get(&c.id).unwrap_or(&SectionScope::All) == &p.scope
        })
    };
    let off: Vec<u64> = s.section.iter().chain(&s.section_hidden).filter(|c| is_saved(s, c)).map(|c| c.id).collect();
    if !off.is_empty() {
        s.section.retain(|c| !off.contains(&c.id));
        s.section_hidden.retain(|c| !off.contains(&c.id));
        prune_plane_options(s);
        s.refresh_display();
    }
    serde_json::to_value(contract::SectionDeleted { deleted: gone.name, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let cmd = "inspect.section.list";
    let on = (s.section_folder.is_none() && !(s.section.is_empty() && s.section_hidden.is_empty())).then(|| s.section_state());
    let shown = on.and_then(|on| {
        s.doc
            .saved_sections
            .iter()
            .find(|x| {
                state_of(&shown_section(s, x)).is_ok_and(|st| {
                    st.sources == on.sources
                        && st.hatch == on.hatch
                        && same_planes(&st.planes, &on.planes)
                        && same_planes(&st.hidden, &on.hidden)
                        && st.slices == on.slices
                        && st.scopes == on.scopes
                })
            })
            .map(|x| x.name.clone())
    });
    let sections = s
        .doc
        .saved_sections
        .iter()
        .map(|x| contract::SectionEntry {
            id: x.id,
            name: x.name.clone(),
            planes: x
                .planes
                .iter()
                .map(|c| contract::SectionPlaneState {
                    stale: c.attachment.as_ref().map(|a| a.stale),
                    reference: c.attachment.as_ref().map(|a| s.section_support_label(&a.support)),
                    id: c.id,
                    origin: arr(c.origin),
                    normal: arr(c.normal),
                    hidden: c.hidden,
                    slice: c.slice,
                    scope: (!c.scope.is_all()).then(|| c.scope.clone()),
                })
                .collect(),
            to_box: saved_section_box(&x.planes).map(|b| box_reply(&b)),
            hatch: x.hatch,
        })
        .collect();
    serde_json::to_value(contract::SectionListResult { sections, shown, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}

fn active_attachment(s: &Session, slot: u64) -> Option<&SectionAttachment> {
    let &(saved, plane) = s.section_sources.get(&slot)?;
    s.saved_section_plane(saved, plane)?.attachment.as_deref()
}

/// Resolve before changing the view, so a failed replacement cannot detach the old cut.
fn attachment(s: &Session, p: &mut Value) -> Result<Box<SectionAttachment>> {
    use contract::SectionReference;
    let cmd = "inspect.section";
    let value = p.get("follow").ok_or_else(|| bad(cmd, "missing reference"))?;
    if str_(p, "save").is_none() || p.get("at").is_some() {
        return Err(bad(cmd, "follow needs save and a relative offset, not a world coordinate"));
    }
    let mut pick: SectionReference = serde_json::from_value(value.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if !matches!(pick, SectionReference::Named(true)) && p.get("plane").is_some_and(|v| !v.is_object()) {
        return Err(bad(cmd, "with an explicit reference, omit plane or give a world origin and normal"));
    }
    if matches!(pick, SectionReference::Named(true)) {
        let solidcraft_doc::PlaneRef::Construction { feature, .. } = super::features::plane_param(s, p.get("plane"), cmd)? else {
            return Err(bad(cmd, "choose a construction plane to follow"));
        };
        let f = s.doc.feature(feature.0).ok_or_else(|| bad(cmd, "missing construction plane"))?;
        let paths = s.doc.component_placement_paths(f.component).unwrap_or_default();
        let [path] = paths.as_slice() else { return Err(bad(cmd, "specify the exact occurrence path for this plane")) };
        pick = SectionReference::Construction { feature: feature.0, path: path.clone() };
    }
    let invalid = || bad(cmd, "choose an unambiguous plane, axis, face or edge to follow");
    let (support, frame) = s.section_support(&pick).ok_or_else(invalid)?;
    let base = if p.get("plane").is_some_and(Value::is_object) {
        let (origin, normal, _) = plane(s, p, cmd)?;
        Plane::from_normal(origin, normal).ok_or_else(invalid)?
    } else {
        let base = solidcraft_doc::map_plane(&frame, &Plane::named("XY").ok_or_else(invalid)?).ok_or_else(invalid)?;
        p["plane"] = json!({"origin":arr(base.origin),"normal":arr(base.normal())});
        base
    };
    let base = if let Some(v) = p.get("x_direction") {
        let x = crate::params::vec3(v).ok_or_else(invalid)?;
        let [x, y, _] = cad_geom::frame::z_frame(base.normal().into(), Some(x.into())).map_err(|_| invalid())?;
        Plane { x: x.into(), y: y.into(), ..base }
    } else {
        base
    };
    let inverse = solidcraft_doc::mat_inverse(&frame).ok_or_else(invalid)?;
    let local = solidcraft_doc::map_plane(&inverse, &base).ok_or_else(invalid)?;
    let pivot = p.get("pivot").map(|v| crate::params::vec3(v).map(|p| solidcraft_doc::apply_point(&inverse, p)).ok_or_else(invalid)).transpose()?;
    let offset = expr(p, "offset").map_or_else(|| "0 mm".into(), |e| s.doc.with_design_unit(&e, solidcraft_doc::expr::Kind::Length));
    Ok(Box::new(SectionAttachment { support, local, pivot, offset, flip: flag(p, "flip", cmd)?.unwrap_or(false), last_support: frame, stale: false }))
}
