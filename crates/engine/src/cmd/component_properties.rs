//! Physical properties of an assembly placement, with original body material assignments.
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::{
    BomType, CollisionShape, Component, Document, MAX_DENSITY, MAX_USER_MATERIALS, Mat, OverrideMode, OverrideSource, PhysicalNote, PhysicalOverride,
    UserMaterial, valid_density,
};
use solidcraft_geom::Aabb3;
use solidcraft_geom::inertia::{self, Tensor3};

use super::super::mass_properties::{MassBody, gap_reason, ignored_override, impossible_inertia, overridden};
use crate::params::bad;
use crate::schema::component::{
    BodyProperties, BoundingBox, InertiaAbout, OccurrencePlacement, OccurrencePropertiesResult, PhysicalOverrideSaved, PhysicalProperties,
    PlacementPose, PlacementRow, PropertiesResult, TotalProperties,
};
use crate::schema::mass_properties::IncompleteMassBody;
use crate::{Result, Session};

fn descendants(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("descendants") {
        None => Ok(true),
        Some(Value::Bool(v)) => Ok(*v),
        Some(_) => Err(bad(cmd, "`descendants` must be a boolean")),
    }
}

/// Principal moments this close (a share of the largest) count as equal: a round mesh body's
/// triangles tell its two equal moments apart by about 1e-4, which turns their axes at random.
const EQUAL_MOMENTS: f64 = 1e-3;

/// The point `about` asks for the inertia tensor about, if any.
fn about(p: &Value, cmd: &str) -> Result<Option<Vec3>> {
    match p.get("about") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => crate::params::vec3(v).map(Some).ok_or_else(|| bad(cmd, "`about` must be a point [x, y, z] in mm")),
    }
}

/// The 3 × 3 linear part of a placement, row by row: its turn, and any scale or mirror.
fn linear(m: &Mat) -> Tensor3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| m[j][i]))
}

fn placed_doc(s: &Session) -> Document {
    s.design_document().into_owned()
}

/// A property total must cover the entire assembly. The display traversal intentionally
/// truncates hostile designs, so use an explicit error instead of accepting its prefix.
pub(in crate::cmd) fn placements(doc: &Document, cmd: &str) -> Result<Vec<(u64, Vec<u64>, Mat)>> {
    subtree(doc, (0, Vec::new(), solidcraft_doc::IDENTITY), true, cmd)
}

/// `root` and, with `descendants`, every placement under it, each with its world transform.
/// The occurrences are grouped by parent once: searching all of them at every placement made a
/// large assembly's traversal quadratic.
fn subtree(doc: &Document, root: (u64, Vec<u64>, Mat), descendants: bool, cmd: &str) -> Result<Vec<(u64, Vec<u64>, Mat)>> {
    if !descendants {
        return Ok(vec![root]);
    }
    let (component, path, world) = root;
    doc.placements_below(component, &path, world).map_err(|e| bad(cmd, e.to_string()))
}

pub(super) fn component(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.properties";
    let id = if p.get("component").is_some() { super::component(s, p, "component", cmd)? } else { s.active_component };
    let doc = placed_doc(s);
    let path = doc.first_path(id);
    let name = if id == 0 {
        doc.name.clone()
    } else {
        doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).ok_or_else(|| bad(cmd, "no active component"))?
    };
    let apply = crate::params::apply_overrides(cmd, p)?;
    let properties = measure(s, &doc, &path, descendants(p, cmd)?, about(p, cmd)?, apply, cmd)?;
    let physical_override = doc.components.iter().find(|c| c.id == id).and_then(|c| {
        // An addition is kept apart from `physical_override`; either reads as the component's mass values.
        let (values, mode) = match c.physical_note.as_ref().and_then(|n| n.addition) {
            Some(added) => (added, OverrideMode::Add),
            None => (c.physical_override?, OverrideMode::Replace),
        };
        let (source, reference) = c.mass_provenance();
        Some(PhysicalOverrideSaved {
            mass: values.mass,
            mode: (mode == OverrideMode::Add).then(|| mode.as_str().to_string()),
            source: source.map(|s| s.as_str().to_string()),
            reference: reference.map(str::to_string),
            com: values.com,
            inertia: values.inertia,
        })
    });
    super::reply(PropertiesResult { component: id, name, properties, physical_override, param_warnings: Vec::new() })
}

pub(super) fn occurrence(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.properties";
    let id = super::occurrence(s, p, cmd)?;
    let doc = placed_doc(s);
    let path = if p.get("path").is_some() {
        super::occurrence_path(s, p, id, cmd)?
    } else {
        let paths: Vec<Vec<u64>> =
            placements(&doc, cmd)?.into_iter().filter(|(_, path, _)| path.last() == Some(&id)).map(|(_, path, _)| path).collect();
        match paths.as_slice() {
            [path] => path.clone(),
            [] => return Err(bad(cmd, "occurrence has no placement")),
            _ => return Err(bad(cmd, "occurrence has multiple placements; supply its `path`")),
        }
    };
    let apply = crate::params::apply_overrides(cmd, p)?;
    let with = with_placements(s, p, &path, cmd)?;
    let properties = measure_together(s, &doc, &path, &with, descendants(p, cmd)?, about(p, cmd)?, apply, cmd)?;
    let placements = if with.is_empty() { Vec::new() } else { placement_rows(&doc, &properties, std::iter::once(&path).chain(&with)) };
    let name = doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone());
    // Where the occurrence is shown and measured: pending moves, and inside a flexible occurrence
    // of a linked subassembly the pose that occurrence has its copy in, as `measure` places it.
    let placement = s
        .occurrence_placement_with(&path, &s.uncaptured_moves())
        .ok()
        .map(|p| OccurrencePlacement { in_parent: pose(&p.local), world: pose(&p.world) });
    super::reply(OccurrencePropertiesResult { occurrence: id, name, properties, placement, placements, param_warnings: Vec::new() })
}

/// The most placements `with` takes: a selection, not a design's every placement.
const MAX_WITH: usize = 256;

/// The other placements `occurrence.properties` measures together with `first` (`with`: each a
/// path of occurrence ids from the top of the design). One given twice, or the same as `first`,
/// counts once; one inside another of them is refused, since its bodies would count twice.
fn with_placements(s: &Session, p: &Value, first: &[u64], cmd: &str) -> Result<Vec<Vec<u64>>> {
    let Some(value) = p.get("with") else { return Ok(Vec::new()) };
    let listed = value.as_array().ok_or_else(|| bad(cmd, "`with` must be a list of placements, each a path of occurrence ids"))?;
    if listed.len() > MAX_WITH {
        return Err(bad(cmd, format!("`with` takes at most {MAX_WITH} placements")));
    }
    let mut with: Vec<Vec<u64>> = Vec::new();
    for item in listed {
        let path = super::path_ids(item).map_err(|e| bad(cmd, format!("`with`: {e}")))?;
        s.occurrence_placement(&path).map_err(|e| bad(cmd, format!("`with`: {e}")))?;
        if path != first && !with.contains(&path) {
            with.push(path);
        }
    }
    let all: Vec<&[u64]> = std::iter::once(first).chain(with.iter().map(Vec::as_slice)).collect();
    for (i, a) in all.iter().enumerate() {
        if all.iter().enumerate().any(|(j, b)| i != j && a.len() > b.len() && a.starts_with(b)) {
            return Err(bad(cmd, format!("`with`: placement {a:?} is inside another of the placements measured, so its bodies would count twice")));
        }
    }
    Ok(with)
}

/// One row per placement measured together: its name and what its bodies add to the totals.
fn placement_rows<'a>(doc: &Document, properties: &PhysicalProperties, paths: impl Iterator<Item = &'a Vec<u64>>) -> Vec<PlacementRow> {
    paths
        .map(|path| {
            let bodies: Vec<&BodyProperties> = properties.bodies.iter().filter(|b| b.path.starts_with(path)).collect();
            let closed = bodies.iter().filter(|b| b.closed);
            PlacementRow {
                occurrence: path.last().copied().unwrap_or(0),
                path: path.clone(),
                name: path.last().and_then(|id| doc.occurrences.iter().find(|o| o.id == *id)).map(|o| o.name.clone()),
                body_count: bodies.len(),
                mass_g: closed.clone().filter_map(|b| b.mass_g).sum::<f64>() + 0.0,
                volume_mm3: closed.filter_map(|b| b.volume_mm3).sum::<f64>() + 0.0,
                area_mm2: bodies.iter().map(|b| b.area_mm2).sum::<f64>() + 0.0,
            }
        })
        .collect()
}

/// One pose, in the form `occurrence.move` takes: position in mm, the rotation's axis and
/// angle, and the row-major 3×4 matrix (translation in the last column).
fn pose(m: &Mat) -> PlacementPose {
    let (axis, angle) = super::matrix::axis_angle(m);
    PlacementPose {
        position: [m[3][0], m[3][1], m[3][2]],
        axis: [axis.x, axis.y, axis.z],
        angle_deg: angle.to_degrees(),
        matrix: [[m[0][0], m[1][0], m[2][0], m[3][0]], [m[0][1], m[1][1], m[2][1], m[3][1]], [m[0][2], m[1][2], m[2][2], m[3][2]]],
    }
}

/// The linear part of `m` is a rotation (no scale, shear or mirror), to rounding.
fn proper_rotation(m: &Mat) -> bool {
    let column = |i: usize| m.get(i).map_or(Vec3::ZERO, |c| Vec3::new(c[0], c[1], c[2]));
    let (x, y, z) = (column(0), column(1), column(2));
    m.iter().flatten().all(|v| v.is_finite())
        && [x, y, z].iter().all(|a| (a.dot(*a) - 1.0).abs() < 1e-9)
        && x.dot(y).abs() < 1e-9
        && x.dot(z).abs() < 1e-9
        && y.dot(z).abs() < 1e-9
        && x.cross(y).dot(z) > 0.0
}

/// Every axis of `m` goes to an axis (a quarter turn, or none): a box turned so stays a box.
fn square_to_axes(m: &Mat) -> bool {
    m.iter().take(3).all(|c| c.iter().take(3).filter(|v| v.abs() > 1e-12).count() == 1)
}

/// The box around the corners of `b` placed by `m`. Also for the commands beside this one that
/// place a body's box (the point a joint reach starts from), so they do not work it out again.
pub(in crate::cmd) fn placed_box(m: &Mat, b: &Aabb3) -> Aabb3 {
    let mut out = Aabb3::EMPTY;
    if b.is_empty() {
        return out;
    }
    for i in 0..8 {
        let pick = |bit: usize, lo: f64, hi: f64| if i & bit == 0 { lo } else { hi };
        out.add(solidcraft_doc::apply_point(m, Vec3::new(pick(1, b.min.x, b.max.x), pick(2, b.min.y, b.max.y), pick(4, b.min.z, b.max.z))));
    }
    out
}

/// A body's measurements where a placement puts it.
struct Placed {
    volume: f64,
    area: f64,
    centroid: Vec3,
    bbox: Aabb3,
    closed: bool,
    faces: usize,
    edges: usize,
    vertices: usize,
}

/// `body` measured where `transform` places it. A rigid placement moves nothing but the centre
/// and the box: the body's own measurement (worked out once and shared by every placement of it,
/// [`solidcraft_doc::ModelBody::measure`]) is reused, where measuring each placed copy again took
/// three fine tessellations per copy and made Properties of a large assembly take minutes
/// (#8706). A placement that turns the body off the axes takes its box from the body's exact
/// bounds placed there. Any other placement (scaled or mirrored) is measured as placed, as before.
fn measure_placed(body: &solidcraft_doc::ModelBody, transform: Mat) -> Result<Placed> {
    if !proper_rotation(&transform) {
        #[cfg(test)]
        work::count(|w| w.placed_measures += 1);
    }
    Ok(measure_placed_body(body, transform)?)
}

fn measure_placed_body(body: &solidcraft_doc::ModelBody, transform: Mat) -> solidcraft_kernel::Result<Placed> {
    if proper_rotation(&transform) {
        let m = body.measure()?;
        let bbox = if square_to_axes(&transform) {
            placed_box(&transform, &m.bbox)
        } else if let Ok(placed) = solidcraft_kernel::transform_matrix(&body.body, transform)
            && let Ok(b) = placed.exact_bounds()
        {
            b
        } else {
            placed_box(&transform, &m.bbox)
        };
        return Ok(Placed {
            volume: m.volume,
            area: m.area,
            centroid: solidcraft_doc::apply_point(&transform, m.centroid),
            bbox,
            closed: body.is_closed(),
            faces: m.merged.faces,
            edges: m.merged.edges,
            vertices: m.merged.vertices,
        });
    }
    let placed = solidcraft_kernel::transform_matrix(&body.body, transform)?;
    let m = solidcraft_kernel::measure(&placed)?;
    Ok(Placed {
        volume: m.volume,
        area: m.area,
        centroid: m.centroid,
        bbox: m.bbox,
        closed: crate::cmd::inspect::encloses_volume(&placed) && !body.is_closed_sheet(),
        faces: m.merged.faces,
        edges: m.merged.edges,
        vertices: m.merged.vertices,
    })
}

/// One placed body's base measurement. `pre` is the measurement already made on a worker thread,
/// if any. An error is the body's own (it could not be measured); the caller leaves the body out.
/// (A perforation refusal is not measured here: it still fails the command.)
fn measure_base(body: &solidcraft_doc::ModelBody, transform: Mat, pre: Option<solidcraft_kernel::Result<Placed>>) -> Result<Placed> {
    match pre {
        Some(res) => {
            if !proper_rotation(&transform) {
                #[cfg(test)]
                work::count(|w| w.placed_measures += 1);
            }
            Ok(res?)
        }
        None => measure_placed(body, transform),
    }
}

pub(super) const BODY_COLLISION_CONTRACT: crate::schema::TypedContract<crate::schema::component::BodyCollisionParams> =
    crate::schema::TypedContract::new();

/// Set what a body, or every body of a component, looks like to a simulator.
pub(super) fn body_collision(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "body.collision";
    let text = crate::params::str_(p, "shape").ok_or_else(|| bad(cmd, "give `shape`"))?;
    let shape = CollisionShape::parse(text).ok_or_else(|| bad(cmd, "`shape` must be auto, mesh, box, cylinder, sphere or none"))?;
    let state = s.model.state();
    let bodies: Vec<String> = match (crate::params::str_(p, "body"), p.get("component").filter(|v| !v.is_null())) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `body` or `component`, not both")),
        (None, None) => return Err(bad(cmd, "give `body` or `component`")),
        (Some(name), None) => {
            if !state.bodies.iter().any(|b| b.name == name) {
                return Err(bad(cmd, format!("no body `{name}`")));
            }
            vec![name.to_string()]
        }
        (None, Some(_)) => {
            let id = super::component(s, p, "component", cmd)?;
            state.bodies.iter().filter(|b| s.doc.model_body_component(b) == id).map(|b| b.name.clone()).collect()
        }
    };
    if bodies.is_empty() {
        return Err(bad(cmd, "this component has no bodies of its own: set the shape on the components that hold them"));
    }
    let text = text.to_string();
    let doc = s.doc_mut();
    for b in &bodies {
        if shape == CollisionShape::Auto {
            doc.collision_shapes.remove(b);
        } else {
            doc.collision_shapes.insert(b.clone(), shape);
        }
    }
    Ok(json!({"bodies": bodies, "shape": text}))
}

pub(super) const BODY_MASS_CONTRACT: crate::schema::TypedContract<crate::schema::component::BodyMassParams> = crate::schema::TypedContract::new();

/// Count bodies in the mass, or leave them out of it: a body there only to be seen (a cable or
/// tendon drawn along its route) keeps its material and look and weighs nothing.
pub(super) fn body_mass(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "body.mass";
    let include = match p.get("include") {
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`include` must be true or false"))?,
        None => return Err(bad(cmd, "give `include`: false leaves the bodies out of the mass, true counts them")),
    };
    let state = s.model.state();
    // A `body` that is not a name is refused here, not read as missing (which would let a
    // `component` beside it set all of that component's bodies).
    let body = match p.get("body").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => Some(v.as_str().ok_or_else(|| bad(cmd, "`body` must be a body's name"))?),
    };
    let list = p.get("bodies").filter(|v| !v.is_null());
    let component = p.get("component").filter(|v| !v.is_null());
    let bodies: Vec<String> = match (body, list, component) {
        (Some(name), None, None) => vec![name.to_string()],
        (None, Some(list), None) => {
            let list = list.as_array().ok_or_else(|| bad(cmd, "`bodies` must be a list of body names"))?;
            list.iter()
                .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`bodies` must be a list of body names")))
                .collect::<Result<_>>()?
        }
        (None, None, Some(_)) => {
            let id = super::component(s, p, "component", cmd)?;
            let bodies: Vec<String> = state.bodies.iter().filter(|b| s.doc.model_body_component(b) == id).map(|b| b.name.clone()).collect();
            if bodies.is_empty() {
                return Err(bad(cmd, "this component has no bodies of its own: set the components that hold them"));
            }
            bodies
        }
        (None, None, None) => return Err(bad(cmd, "give `body`, `bodies` or `component`")),
        _ => return Err(bad(cmd, "give one of `body`, `bodies` or `component`")),
    };
    if bodies.is_empty() {
        return Err(bad(cmd, "`bodies` is empty"));
    }
    // A body named as another placement of its part shows it is the part's own.
    let bodies = s.own_body_names(bodies);
    // One set of the model's names: a Select All can send tens of thousands of bodies.
    let known: HashSet<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    if let Some(name) = bodies.iter().find(|name| !known.contains(name.as_str())) {
        return Err(bad(cmd, format!("no body `{name}`")));
    }
    let doc = s.doc_mut();
    for b in &bodies {
        if include {
            doc.massless_bodies.remove(b);
        } else {
            doc.massless_bodies.insert(b.clone());
        }
    }
    crate::cmd::component_link::keep_mass_set_here(s, &bodies);
    Ok(json!({"bodies": bodies, "include": include}))
}

pub(super) const BODY_EDGE_LINES_CONTRACT: crate::schema::TypedContract<crate::schema::component::BodyEdgeLinesParams> =
    crate::schema::TypedContract::new();

/// Draw bodies with or without their edge lines, whatever the visual style.
pub(super) fn body_edge_lines(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "body.edge_lines";
    let bodies: Vec<String> = match (crate::params::str_(p, "body"), p.get("bodies").filter(|v| !v.is_null())) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `body` or `bodies`, not both")),
        (None, None) => return Err(bad(cmd, "give `body` or `bodies`")),
        (Some(name), None) => vec![name.to_string()],
        (None, Some(list)) => {
            let list = list.as_array().ok_or_else(|| bad(cmd, "`bodies` must be a list of body names"))?;
            list.iter()
                .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`bodies` must be a list of body names")))
                .collect::<Result<_>>()?
        }
    };
    if bodies.is_empty() {
        return Err(bad(cmd, "`bodies` is empty"));
    }
    // A body named as another placement of its part shows it is the part's own.
    let bodies = s.own_body_names(bodies);
    // One set of the model's names: a Select All can send tens of thousands of bodies.
    let state = s.model.state();
    let known: std::collections::HashSet<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    if let Some(name) = bodies.iter().find(|name| !known.contains(name.as_str())) {
        return Err(bad(cmd, format!("no body `{name}`")));
    }
    let show = match p.get("show").filter(|v| !v.is_null()) {
        None => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`show` must be true or false"))?,
    };
    let doc = s.doc_mut();
    for b in &bodies {
        if show {
            doc.edgeless_bodies.remove(b);
        } else {
            doc.edgeless_bodies.insert(b.clone());
        }
    }
    Ok(json!({"bodies": bodies, "show": show}))
}

pub(super) const BODY_TRIANGLE_EDGES_CONTRACT: crate::schema::TypedContract<crate::schema::component::BodyTriangleEdgesParams> =
    crate::schema::TypedContract::new();

/// Draw mesh bodies with or without each side of their triangles as a faint line (set per body,
/// saved in the design): a mesh being inspected shows its triangles, the others keep their look.
pub(super) fn body_triangle_edges(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "body.triangle_edges";
    let bodies: Vec<String> = match (crate::params::str_(p, "body"), p.get("bodies").filter(|v| !v.is_null())) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `body` or `bodies`, not both")),
        (None, None) => return Err(bad(cmd, "give `body` or `bodies`")),
        (Some(name), None) => vec![name.to_string()],
        (None, Some(list)) => {
            let list = list.as_array().ok_or_else(|| bad(cmd, "`bodies` must be a list of body names"))?;
            list.iter()
                .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(cmd, "`bodies` must be a list of body names")))
                .collect::<Result<_>>()?
        }
    };
    if bodies.is_empty() {
        return Err(bad(cmd, "`bodies` is empty"));
    }
    let bodies = s.own_body_names(bodies);
    // One map of the model's bodies: a Select All can send tens of thousands of names.
    let state = s.model.state();
    let mesh: std::collections::HashMap<&str, bool> = state.bodies.iter().map(|b| (b.name.as_str(), b.body.is_mesh())).collect();
    for name in &bodies {
        match mesh.get(name.as_str()) {
            None => return Err(bad(cmd, format!("no body `{name}`"))),
            Some(false) => return Err(bad(cmd, format!("`{name}` is not a mesh body: only a mesh is drawn from triangles"))),
            Some(true) => {}
        }
    }
    let show = match p.get("show").filter(|v| !v.is_null()) {
        None => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`show` must be true or false"))?,
    };
    let doc = s.doc_mut();
    for b in &bodies {
        if show {
            doc.triangle_edge_bodies.insert(b.clone());
        } else {
            doc.triangle_edge_bodies.remove(b);
        }
    }
    Ok(json!({"bodies": bodies, "show": show}))
}

pub(super) const PHYSICAL_OVERRIDE_CONTRACT: crate::schema::TypedContract<crate::schema::component::PhysicalOverrideParams> =
    crate::schema::TypedContract::new();

/// Set or clear what robot exports use for a component's own bodies.
pub(super) fn physical_override(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.physical_override";
    let id = super::component(s, p, "component", cmd)?;
    if id == 0 {
        return Err(bad(cmd, "the root design is not a component: move its bodies into a component to give them a mass override"));
    }
    let numbers = |key: &str| -> Option<Vec<f64>> { p.get(key)?.as_array()?.iter().map(Value::as_f64).collect() };
    let com = numbers("com").and_then(|v| <[f64; 3]>::try_from(v).ok());
    let inertia = numbers("inertia").and_then(|v| <[f64; 6]>::try_from(v).ok());
    if p.get("com").is_some_and(|v| !v.is_null()) && com.is_none() {
        return Err(bad(cmd, "`com` must be [x, y, z]"));
    }
    if p.get("inertia").is_some_and(|v| !v.is_null()) && inertia.is_none() {
        return Err(bad(cmd, "`inertia` must be [xx, yy, zz, xy, xz, yz]"));
    }
    if p.get("mass").is_some_and(|v| !v.is_null()) && crate::params::num(p, "mass").is_none() {
        return Err(bad(cmd, "`mass` must be a usable number"));
    }
    let words = |key: &str, what: &str| bad(cmd, format!("`{key}` must be {what}"));
    let mode = match p.get("mode") {
        None | Some(Value::Null) => OverrideMode::Replace,
        Some(Value::String(word)) => OverrideMode::parse(word).ok_or_else(|| words("mode", "replace or add"))?,
        Some(_) => return Err(words("mode", "replace or add")),
    };
    let source = match p.get("source") {
        None | Some(Value::Null) => None,
        Some(Value::String(word)) => Some(OverrideSource::parse(word).ok_or_else(|| words("source", "catalogue, weighed or computed"))?),
        Some(_) => return Err(words("source", "catalogue, weighed or computed")),
    };
    let reference = match p.get("reference") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if !PhysicalNote::reference_ok(text) => {
            return Err(bad(
                cmd,
                format!("`reference` must be text of at most {} characters without control characters", PhysicalNote::MAX_REFERENCE_CHARS),
            ));
        }
        Some(Value::String(text)) if text.trim().is_empty() => None,
        Some(Value::String(text)) => Some(text.trim().to_string()),
        Some(_) => {
            return Err(bad(
                cmd,
                format!("`reference` must be text of at most {} characters without control characters", PhysicalNote::MAX_REFERENCE_CHARS),
            ));
        }
    };
    let fit_material = match p.get("fit_material") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if !name.trim().is_empty() && name.trim().chars().count() <= 128 => Some(name.trim().to_string()),
        Some(_) => return Err(bad(cmd, "`fit_material` must be the name of a new material, 1–128 characters")),
    };
    let fit_density = match p.get("fit_density") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`fit_density` must be true or false")),
    };
    let fit = fit_density || fit_material.is_some();
    let extras = p.get("mode").is_some_and(|v| !v.is_null()) || source.is_some() || reference.is_some() || fit;
    let saved = match crate::params::num(p, "mass") {
        Some(mass) => {
            let o = PhysicalOverride { mass, com, inertia };
            // Which of the values is wrong: each is judged with the others in order.
            let held = PhysicalOverride { mass: 1.0, com: None, inertia: None };
            if !(PhysicalOverride { mass, ..held }).is_sane() {
                return Err(bad(cmd, format!("`mass` must be above 0 and at most {}", PhysicalOverride::MAX_MASS)));
            }
            if !(PhysicalOverride { com, ..held }).is_sane() {
                return Err(bad(cmd, format!("`com` must be usable numbers of at most {} either way", solidcraft_doc::format::MAX_REAL)));
            }
            if !(PhysicalOverride { inertia, ..held }).is_sane() {
                return Err(bad(
                    cmd,
                    format!("`inertia` must be usable numbers of at most {} either way, the first three above 0", solidcraft_doc::format::MAX_REAL),
                ));
            }
            if !o.inertia_is_possible() {
                return Err(bad(
                    cmd,
                    "`inertia` is not one a body can have: it gives a negative moment about some axis. Check `xy`, `xz` and `yz` against `xx`, `yy` and `zz`",
                ));
            }
            // A linked subassembly's parts are weighed on their own: a mass standing for all of it
            // would count them twice (#5526 made such components; reports leave one saved before out).
            if mode == OverrideMode::Replace && s.doc.keeps_linked_components(id) {
                let name = s.doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default();
                return Err(bad(
                    cmd,
                    format!(
                        "{name} keeps the components of its linked design, each weighed by its own bodies: a replacing mass would count them twice. Give the mass to its parts here (component.physical_override on each; overrides in the linked design affect reports run on that design), save what comes on top with mode add, or make it one component (component.link_mode with structure: false)"
                    ),
                ));
            }
            // An addition is a point mass without an inertia of its own; only a replacement needs the bodies'.
            if mode == OverrideMode::Replace
                && inertia.is_none()
                && !solidcraft_io::urdf::has_mass(&s.doc, &s.model.state(), id).map_err(|e| bad(cmd, e.to_string()))?
            {
                return Err(bad(cmd, "this component has no closed body to work the inertia out from: give `inertia` too"));
            }
            if fit && mode == OverrideMode::Add {
                return Err(bad(cmd, "`fit_density` and `fit_material` fit the bodies to a replacing mass: use mode replace"));
            }
            Some(o)
        }
        None if com.is_some() || inertia.is_some() => return Err(bad(cmd, "give `mass` with `com` or `inertia`")),
        None if extras => return Err(bad(cmd, "give `mass` with `mode`, `source`, `reference`, `fit_density` or `fit_material`")),
        None => None,
    };
    // The density one material would need to weigh `mass` over the component's closed bodies.
    let mut fitted: Option<(f64, f64, Vec<String>)> = None;
    if fit && let Some(o) = saved {
        let state = s.model.state();
        let mut volume = 0.0;
        let mut bodies = Vec::new();
        for (body, owner) in state.bodies.iter().zip(s.doc.model_body_components(&state)) {
            if owner != id || !body.is_closed() {
                continue;
            }
            let scale = s.doc.model_body_offset(body).map_or(1.0, solidcraft_doc::mat_volume_scale);
            let mut model_volume = body.volume();
            // A sheet's perforation holes are not in the model's volume: they come off it, as the
            // properties take them off (#732), so the density fits the mass the reports weigh.
            if let Some(sheet) = state.surface_sheets.iter().find(|sheet| sheet.body == body.definition_name() && !sheet.perforations.is_empty()) {
                let mut measured = body.measure()?;
                sheet.correct_perforation_properties(&mut measured, &solidcraft_doc::IDENTITY)?;
                model_volume = Some(measured.volume);
            }
            if let Some(v) = model_volume.map(|v| v * scale).filter(|v| v.is_finite() && *v > 0.0) {
                volume += v;
                bodies.push(body.name.to_string());
            }
        }
        if !(volume > 0.0 && volume.is_finite()) {
            return Err(bad(cmd, "this component has no closed solid body to fit a density to"));
        }
        // kg over mm³ in g/cm³: ×1000 g/kg, ×1000 mm³/cm³.
        let density = o.mass * 1e6 / volume;
        if !valid_density(density) {
            return Err(bad(
                cmd,
                format!("the equivalent density, {density} g/cm³, is not one a material can have (above 0, at most {MAX_DENSITY})"),
            ));
        }
        fitted = Some((volume, density, bodies));
    }
    if let Some(name) = &fit_material {
        if s.doc.material_name(name).is_some() {
            return Err(bad(cmd, format!("there is a material `{name}` already: `fit_material` names a new one")));
        }
        if s.doc.user_materials.len() >= MAX_USER_MATERIALS {
            return Err(bad(cmd, format!("a design defines at most {MAX_USER_MATERIALS} materials")));
        }
    }
    {
        let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == id) else { return Err(bad(cmd, format!("no component `{id}`"))) };
        let note = PhysicalNote { addition: saved.filter(|_| mode == OverrideMode::Add), source, reference: reference.clone() };
        c.physical_override = saved.filter(|_| mode == OverrideMode::Replace);
        // A component with nothing to say beyond a replacing mass saves no note, as before.
        c.physical_note = (!note.is_empty()).then_some(note);
    }
    if let (Some(name), Some((_, density, bodies))) = (&fit_material, &fitted) {
        let doc = s.doc_mut();
        doc.user_materials.push(UserMaterial { name: name.clone(), density: *density, origin: None, appearance: None, physical_card: None });
        for body in bodies {
            doc.materials.insert(body.clone(), name.clone());
        }
    }
    let mut out = json!({"component": id, "mass": saved.map(|o| o.mass)});
    if saved.is_some() && mode == OverrideMode::Add {
        out["mode"] = json!(mode.as_str());
    }
    if let Some(source) = source {
        out["source"] = json!(source.as_str());
    }
    if let Some(reference) = &reference {
        out["reference"] = json!(reference);
    }
    if let Some((volume, density, bodies)) = fitted {
        out["closed_volume_mm3"] = json!(volume);
        out["equivalent_density_g_cm3"] = json!(density);
        if let Some(name) = fit_material {
            out["fit_material"] = json!(name);
            out["fitted_bodies"] = json!(bodies);
        }
    }
    Ok(out)
}

fn measure(
    s: &Session,
    doc: &Document,
    selected: &[u64],
    descendants: bool,
    about: Option<Vec3>,
    apply_overrides: bool,
    cmd: &str,
) -> Result<PhysicalProperties> {
    measure_together(s, doc, selected, &[], descendants, about, apply_overrides, cmd)
}

/// [`measure`] of the placement `selected` and the placements `with` as one: every body under
/// any of them once, the totals over them all.
fn measure_together(
    s: &Session,
    doc: &Document,
    selected: &[u64],
    with: &[Vec<u64>],
    descendants: bool,
    about: Option<Vec3>,
    apply_overrides: bool,
    cmd: &str,
) -> Result<PhysicalProperties> {
    let state = s.model.state();
    let mut bodies = Vec::new();
    let (mut volume, mut area, mut mass) = (0.0, 0.0, 0.0);
    let mut moment = Vec3::ZERO;
    let mut bounds = Aabb3::EMPTY;
    let (mut faces, mut edges, mut vertices) = (0, 0, 0);
    let mut placement_count = 0;
    let mut skipped = 0;
    let mut warnings: Vec<String> = Vec::new();
    // Bodies the kernel could not measure: left out, named here and in `warnings`.
    let mut unmeasured: Vec<String> = Vec::new();
    // Closed bodies whose inertia is unknown (a mesh body whose mesh does not close, or a failed
    // exact integration): they leave the total's null.
    let mut inertia_omitted: Vec<String> = Vec::new();
    // The placement (an index of `active_paths`) each of `inertia_omitted` belongs to.
    let mut omitted_placement: Vec<usize> = Vec::new();
    // Set when saved mass values leave a placement's inertia unknown: the total then has no
    // partial tensor, as no tensor of the bodies alone completes it.
    let mut partial_unknown = false;
    // Each placement with how long the path of the placement it was asked under is.
    let mut selected_placements: Vec<(u64, Vec<u64>, Mat, usize)> = Vec::new();
    if selected.is_empty() {
        selected_placements
            .extend(subtree(doc, (0, Vec::new(), solidcraft_doc::IDENTITY), descendants, cmd)?.into_iter().map(|(c, p, m)| (c, p, m, 0)));
    } else {
        let moves = s.uncaptured_moves();
        for root in std::iter::once(selected).chain(with.iter().map(Vec::as_slice)) {
            let placement = s.occurrence_placement_with(root, &moves).map_err(|e| bad(cmd, e.to_string()))?;
            let under = subtree(doc, (placement.component, root.to_vec(), placement.world), descendants, cmd)?;
            selected_placements.extend(under.into_iter().map(|(c, p, m)| (c, p, m, root.len())));
        }
    }
    // As in the bill of materials, a placement that counts as a reference adds nothing, nor does
    // anything inside it; the one measured counts whatever its type.
    let reference: HashSet<u64> =
        doc.occurrences.iter().zip(doc.occurrence_bom_types()).filter(|(_, t)| *t == BomType::Reference).map(|(o, _)| o.id).collect();
    // Each component's bodies (with their index in the model), the timeline looked up once rather
    // than for every body at every placement.
    let mut by_component: std::collections::HashMap<u64, Vec<(usize, &solidcraft_doc::ModelBody)>> = std::collections::HashMap::new();
    // A body left out of the mass (`body.mass`) is left out here, as a reference placement is.
    for (index, (body, component)) in state.bodies.iter().zip(doc.model_body_components(&state)).enumerate() {
        if doc.adds_mass(&body.name) {
            by_component.entry(component).or_default().push((index, body));
        }
    }
    // A window waiting for the result (the Properties window) sees how far it is and can stop it.
    let watch = solidcraft_kernel::watch::current();
    if watch.as_ref().is_some_and(|w| w.cancelled()) {
        return Err(bad(cmd, "cancelled"));
    }
    // How each closed body's volume spreads about its centre of mass (#8095): measured once
    // however often it is placed, which each placement then turns; on the exact surfaces, or the
    // mesh of a body the kernel does not integrate (#27197).
    let components: BTreeSet<u64> = selected_placements.iter().map(|(component, _, _, _)| *component).collect();
    let spread_bodies: Vec<usize> =
        components.iter().filter_map(|c| by_component.get(c)).flatten().filter(|(_, b)| b.is_closed()).map(|(i, _)| *i).collect();
    #[cfg(test)]
    work::count(|w| w.spreads += spread_bodies.len());
    let spreads = solidcraft_kernel::map_on_threads(&spread_bodies, 16, |&i| {
        if watch.as_ref().is_some_and(|w| w.cancelled()) {
            return None;
        }
        let body = state.bodies.get(i)?;
        let mut measured = solidcraft_io::inertia_properties(&body.body).ok().flatten()?;
        if let Some(sheet) = state.surface_sheets.iter().find(|sheet| sheet.body == body.definition_name()) {
            sheet.correct_perforation_mass_properties(&mut measured, &solidcraft_doc::IDENTITY).ok()?;
        }
        measured.gyration()
    });
    if watch.as_ref().is_some_and(|w| w.cancelled()) {
        return Err(bad(cmd, "cancelled"));
    }
    let spread: BTreeMap<usize, Tensor3> = spread_bodies.into_iter().zip(spreads).filter_map(|(i, g)| Some((i, g.flatten()?))).collect();
    // Collect active (non-reference) placements and per-body tasks in exact traversal order.
    struct BodyTask<'a> {
        component: u64,
        path_index: usize,
        body_index: usize,
        body: &'a solidcraft_doc::ModelBody,
        transform: Mat,
    }
    let mut active_paths: Vec<Vec<u64>> = Vec::new();
    // Each active placement's component and world transform, as `active_paths` lists them.
    let mut active_placements: Vec<(u64, Mat)> = Vec::new();
    let mut tasks: Vec<BodyTask<'_>> = Vec::new();
    for (component, path, transform, asked) in selected_placements {
        if path.iter().skip(asked).any(|id| reference.contains(id)) {
            continue;
        }
        placement_count += 1;
        let path_index = active_paths.len();
        active_paths.push(path);
        active_placements.push((component, transform));
        for &(index, body) in by_component.get(&component).into_iter().flatten() {
            let transform: Mat = doc.model_body_offset(body).map(|offset| solidcraft_doc::mat_mul(&transform, offset)).unwrap_or(transform);
            tasks.push(BodyTask { component, path_index, body_index: index, body, transform });
        }
    }
    let total_bodies = tasks.len();
    if let Some(w) = &watch {
        w.progress("measuring", 0, total_bodies);
    }
    // Phase 1: warm exact measurements of distinct uncached bodies used by rigid placements in
    // parallel, so every placement reuses one parallelized measurement.
    let mut seen_measure = HashSet::new();
    let cold_bodies: Vec<&solidcraft_doc::ModelBody> = tasks
        .iter()
        .filter(|t| proper_rotation(&t.transform) && !t.body.has_cached_measure() && seen_measure.insert(t.body_index))
        .map(|t| t.body)
        .collect();
    let parallel_done = std::sync::atomic::AtomicUsize::new(0);
    if cold_bodies.len() > 1 {
        let cold_total = cold_bodies.len();
        solidcraft_kernel::for_each_on_threads(&cold_bodies, 16, |body| {
            if !watch.as_ref().is_some_and(|w| w.cancelled()) {
                let _ = body.measure();
                let _ = body.is_closed();
                if let Some(w) = &watch {
                    let n = parallel_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    w.progress("measuring", n, cold_total);
                }
            }
        });
    }
    if watch.as_ref().is_some_and(|w| w.cancelled()) {
        return Err(bad(cmd, "cancelled"));
    }
    // Phase 2: measure off-axis rigid placements (needing per-placement exact bounds) and
    // non-rigid placements (needing full transformed measurement) in parallel.
    let expensive: Vec<usize> =
        tasks.iter().enumerate().filter(|(_, t)| !proper_rotation(&t.transform) || !square_to_axes(&t.transform)).map(|(i, _)| i).collect();
    let mut precomputed: Vec<Option<solidcraft_kernel::Result<Placed>>> = std::iter::repeat_with(|| None).take(tasks.len()).collect();
    if expensive.len() > 1 {
        let exp_total = expensive.len();
        parallel_done.store(0, std::sync::atomic::Ordering::Relaxed);
        let computed = solidcraft_kernel::map_on_threads(&expensive, 16, |&ti| {
            if watch.as_ref().is_some_and(|w| w.cancelled()) {
                return Err(solidcraft_kernel::KernelError::Failed("cancelled".into()));
            }
            let Some(task) = tasks.get(ti) else {
                return Err(solidcraft_kernel::KernelError::Internal("missing body task".into()));
            };
            let res = measure_placed_body(task.body, task.transform);
            if let Some(w) = &watch {
                let n = parallel_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                w.progress("measuring", n, exp_total);
            }
            res
        });
        for (ti, res) in expensive.into_iter().zip(computed) {
            if let Some(slot) = precomputed.get_mut(ti) {
                *slot = Some(res.unwrap_or_else(|| Err(solidcraft_kernel::KernelError::Internal("measuring this body failed".into()))));
            }
        }
    }
    if watch.as_ref().is_some_and(|w| w.cancelled()) {
        return Err(bad(cmd, "cancelled"));
    }
    // Phase 3: accumulate totals and per-body entries in exact deterministic traversal order.
    let mut done = 0;
    // Closed bodies' (mass, centre of mass, inertia about it), all in world axes.
    let mut parts: Vec<(f64, Vec3, Option<Tensor3>)> = Vec::new();
    // The placement (an index of `active_placements`) each of `parts` belongs to.
    let mut part_placement: Vec<usize> = Vec::new();
    for (task, pre) in tasks.into_iter().zip(precomputed) {
        if let Some(w) = &watch {
            if w.cancelled() {
                return Err(bad(cmd, "cancelled"));
            }
            w.progress("measuring", done, total_bodies);
        }
        done += 1;
        let BodyTask { component, path_index, body_index: index, body, transform } = task;
        // A body that cannot be measured (a degenerate or zero-volume import: "nonpositive mass
        // or volume") is left out, as `assembly.mass_properties` leaves it out: it adds nothing
        // to the totals and does not fail the others' measurement.
        let mut measured = match measure_base(body, transform, pre) {
            Ok(measured) => measured,
            Err(err) => {
                if watch.as_ref().is_some_and(|w| w.cancelled()) {
                    return Err(bad(cmd, "cancelled"));
                }
                unmeasured.push(body.name.to_string());
                warnings.push(format!("body `{}` could not be measured ({err}): it adds no mass", body.name));
                continue;
            }
        };
        // The volume the bill of materials weighs too, measured once for the model; the area,
        // the centre, the box and the counts are the placed body's.
        let mut body_volume = body.volume().map_or(measured.volume, |v| v * solidcraft_doc::mat_volume_scale(&transform));
        // A sheet's perforation fields (#732): their holes, which the body does not have,
        // come off what it measures.
        if let Some(sheet) = state.surface_sheets.iter().find(|sheet| sheet.body == body.definition_name() && !sheet.perforations.is_empty()) {
            let mut corrected = body.measure()?;
            corrected.volume = measured.volume;
            corrected.area = measured.area;
            corrected.centroid = measured.centroid;
            sheet.correct_perforation_properties(&mut corrected, &transform)?;
            measured.volume = corrected.volume;
            measured.area = corrected.area;
            measured.centroid = corrected.centroid;
            // A perforated sheet's holes are not in the model's volume.
            body_volume = measured.volume;
        }
        let density = doc.density(&body.name);
        let body_mass = body_volume * density / 1000.0;
        let closed = measured.closed;
        // The body's spread with the exact mass, so the tensor agrees with the mass shown.
        let body_inertia = spread
            .get(&index)
            .filter(|_| closed)
            .map(|g| inertia::from_gyration(&inertia::transformed(g, &linear(&transform)), body_mass))
            .filter(|i| i.iter().flatten().all(|x| x.is_finite()));
        if closed {
            volume += body_volume;
            mass += body_mass;
            moment += measured.centroid * body_mass;
            parts.push((body_mass, measured.centroid, body_inertia));
            part_placement.push(path_index);
            if body_inertia.is_none() {
                inertia_omitted.push(body.name.to_string());
                omitted_placement.push(path_index);
            }
        } else {
            skipped += 1;
        }
        area += measured.area;
        bounds = bounds.union(&measured.bbox);
        faces += measured.faces;
        edges += measured.edges;
        vertices += measured.vertices;
        let path = active_paths.get(path_index).cloned().unwrap_or_default();
        bodies.push(BodyProperties {
            name: body.name.to_string(),
            component,
            path,
            material: doc.body_material(&body.name),
            closed,
            density_g_cm3: closed.then_some(density),
            mass_g: closed.then_some(body_mass),
            volume_mm3: closed.then_some(body_volume),
            area_mm2: measured.area,
            center_of_mass: closed.then_some(measured.centroid),
            inertia_g_mm2: body_inertia,
            bbox: BoundingBox { min: measured.bbox.min, max: measured.bbox.max },
        });
    }
    if let Some(w) = &watch {
        w.progress("measuring", done, total_bodies);
    }
    // Mass values saved for a placed component (`component.physical_override`), for a call that
    // asks for them: at each of its placements they replace what its own bodies gave, or come on
    // top of it, at the saved centre of mass (else the bodies') and with the saved inertia.
    let mut mass_gaps: Vec<IncompleteMassBody> = Vec::new();
    if apply_overrides {
        let records: HashMap<u64, &Component> = doc.components.iter().map(|c| (c.id, c)).collect();
        // Each placement's parts, sorted out in one pass: an override reads and replaces its own
        // placement's alone, however many placements there are.
        let mut by_placement: Vec<Vec<(f64, Vec3, Option<Tensor3>)>> = vec![Vec::new(); active_placements.len()];
        for (part, at) in parts.drain(..).zip(&part_placement) {
            if let Some(bucket) = by_placement.get_mut(*at) {
                bucket.push(part);
            }
        }
        let omitted: HashSet<usize> = omitted_placement.iter().copied().collect();
        // Placements whose bodies of unknown inertia a replacing mass with a saved inertia stands for.
        let mut stood_for: HashSet<usize> = HashSet::new();
        let mut changed = false;
        for (at, ((component, transform), bucket)) in active_placements.iter().zip(&mut by_placement).enumerate() {
            let Some((values, mode)) = records.get(component).copied().and_then(|c| doc.mass_values_of(c)) else { continue };
            let own: Vec<MassBody> =
                bucket.iter().map(|(mass, center, spread)| MassBody { mass: *mass, center: *center, inertia: *spread }).collect();
            // Grams and g·mm², as every figure of this reply.
            let new = overridden(&values, mode, MassBody::combine(&own), transform, 1000.0)
                .ok_or_else(|| bad(cmd, "mass override exceeds supported numeric range"))?;
            *bucket = vec![(new.mass, new.center, new.inertia)];
            changed = true;
            // Its bodies whose inertia is unknown: a replacing mass with a saved inertia stands for
            // them (as in `assembly.mass_properties`); otherwise the total's inertia stays unknown.
            if omitted.contains(&at) {
                if mode == OverrideMode::Replace && values.inertia.is_some() {
                    stood_for.insert(at);
                } else {
                    partial_unknown = true;
                }
            }
            // A replacing mass whose inertia is unknown (none saved, and no closed body to scale one
            // from) is not a body whose tensor is just missing: no tensor of the others completes it.
            if mode == OverrideMode::Replace && new.inertia.is_none() {
                partial_unknown = true;
            }
        }
        // Back in placement order.
        parts = by_placement.into_iter().flatten().collect();
        if !stood_for.is_empty() {
            let mut kept = omitted_placement.iter().map(|at| !stood_for.contains(at));
            inertia_omitted.retain(|_| kept.next().unwrap_or(true));
        }
        if changed {
            mass = parts.iter().map(|part| part.0).sum();
            moment = parts.iter().fold(Vec3::ZERO, |sum, part| sum + part.1 * part.0);
        }
        let counted: HashSet<u64> = active_placements.iter().map(|(component, _)| *component).collect();
        // A linked subassembly's component counted here whose saved replacing mass is left out.
        warnings.extend(doc.ignored_replacing_masses().filter(|c| counted.contains(&c.id)).map(|c| ignored_override(&c.name)));
        warnings.extend(doc.impossible_inertias().filter(|c| counted.contains(&c.id)).map(|c| impossible_inertia(&c.name)));
        mass_gaps = doc
            .mass_gaps(&state, |component| counted.contains(&component))
            .into_iter()
            .map(|gap| IncompleteMassBody { component: gap.component, body: gap.body, reason: gap_reason(gap.reason).to_string() })
            .collect();
    }
    if !(volume.is_finite() && area.is_finite() && mass.is_finite() && moment.is_finite()) {
        return Err(bad(cmd, "physical properties exceed supported numeric range"));
    }
    let centroid = if mass > 0.0 { Some(moment / mass) } else { None };
    if centroid.is_some_and(|point| !point.is_finite()) {
        return Err(bad(cmd, "center of mass exceeds supported numeric range"));
    }
    // About the centre of mass: each body's own tensor, plus its mass at its distance from that
    // centre (parallel axes). Unknown when any closed body's inertia is.
    let at_centre = centroid.and_then(|c| {
        parts.iter().try_fold([[0.0f64; 3]; 3], |sum, (m, at, i)| {
            let i = inertia::shifted(&(*i)?, *m, *at - c);
            Some([0, 1, 2].map(|r| [0, 1, 2].map(|k| sum[r][k] + i[r][k])))
        })
    });
    let at_centre = at_centre.filter(|i| i.iter().flatten().all(|x| x.is_finite()));
    // With some closed body's inertia unknown: the tensor of the others about the same centre of
    // mass (that of all the closed bodies), each moved there by the parallel-axis theorem.
    let partial_inertia = centroid.filter(|_| !inertia_omitted.is_empty() && !partial_unknown).and_then(|c| {
        let mut sum = [[0.0f64; 3]; 3];
        let mut any = false;
        for (m, at, i) in &parts {
            let Some(own) = i else { continue };
            let moved = inertia::shifted(own, *m, *at - c);
            sum = [0, 1, 2].map(|r| [0, 1, 2].map(|k| sum[r][k] + moved[r][k]));
            any = true;
        }
        (any && sum.iter().flatten().all(|x| x.is_finite())).then_some(sum)
    });
    let principal = at_centre.and_then(|i| inertia::principal(&i, EQUAL_MOMENTS));
    let bbox = (!bodies.is_empty()).then_some(BoundingBox { min: bounds.min, max: bounds.max });
    let inertia_about = about.map(|point| {
        let shifted =
            centroid.zip(at_centre).map(|(c, i)| inertia::shifted(&i, mass, point - c)).filter(|i| i.iter().flatten().all(|x| x.is_finite()));
        InertiaAbout { point, inertia_g_mm2: shifted }
    });
    Ok(PhysicalProperties {
        path: selected.to_vec(),
        coordinate_frame: "world".to_string(),
        descendants,
        placement_count,
        body_count: bodies.len(),
        bodies,
        warnings,
        unmeasured_bodies: unmeasured,
        total: TotalProperties {
            open_bodies_skipped: skipped,
            volume_mm3: volume,
            area_mm2: area,
            mass_g: mass,
            center_of_mass: centroid,
            first_moment_g_mm: moment,
            inertia_g_mm2: at_centre,
            partial_inertia_g_mm2: partial_inertia,
            inertia_omitted_bodies: inertia_omitted,
            principal_moments_g_mm2: principal.map(|(moments, _)| moments),
            principal_axes: principal.map(|(_, axes)| axes),
            bbox,
            faces,
            edges,
            vertices,
            inertia_about,
            mass_complete: (!mass_gaps.is_empty()).then_some(false),
            incomplete_mass_bodies: mass_gaps,
        },
    })
}

/// The tessellating work a properties command did on this thread, for tests: placed copies
/// measured afresh (transformed, then tessellated) and bodies whose inertia spread was
/// tessellated. Counted where the work is asked for, on the command's own thread.
#[cfg(test)]
pub(super) mod work {
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Work {
        pub placed_measures: usize,
        pub spreads: usize,
    }

    thread_local! {
        static WORK: Cell<Work> = const { Cell::new(Work { placed_measures: 0, spreads: 0 }) };
    }

    pub(super) fn count(f: impl FnOnce(&mut Work)) {
        WORK.with(|w| {
            let mut work = w.get();
            f(&mut work);
            w.set(work);
        });
    }

    /// `f`'s result and the work it did.
    pub fn capture<T>(f: impl FnOnce() -> T) -> (T, Work) {
        let before = WORK.with(Cell::get);
        let out = f();
        let after = WORK.with(Cell::get);
        (
            out,
            Work {
                placed_measures: after.placed_measures.saturating_sub(before.placed_measures),
                spreads: after.spreads.saturating_sub(before.spreads),
            },
        )
    }
}

#[cfg(test)]
#[path = "component_properties_tests.rs"]
mod tests;
