//! Physical properties of an assembly placement, with original body material assignments.
use std::collections::HashSet;

use serde_json::{Value, json};
use solidcraft_doc::component_properties::{self as properties, About, AboutFigures, BodyFigures, NotMeasured, TotalFigures};
use solidcraft_doc::{CollisionShape, Document, Mat, PhysicalOverride};
use solidcraft_geom::Aabb3;

use super::inertia_about;
use crate::params::bad;
use crate::schema::component::{
    AboutAxis, BodyProperties, BoundingBox, InertiaAbout, OccurrencePlacement, OccurrencePropertiesResult, PhysicalOverrideSaved, PhysicalProperties,
    PlacementPose, PlacementRow, PropertiesResult, TotalProperties,
};
use crate::{Result, Session};

fn descendants(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("descendants") {
        None => Ok(true),
        Some(Value::Bool(v)) => Ok(*v),
        Some(_) => Err(bad(cmd, "`descendants` must be a boolean")),
    }
}

fn placed_doc(s: &Session) -> Document {
    s.design_document().into_owned()
}

/// A property total must cover the entire assembly. The display traversal intentionally
/// truncates hostile designs, so use an explicit error instead of accepting its prefix.
pub(in crate::cmd) fn placements(doc: &Document, cmd: &str) -> Result<Vec<(u64, Vec<u64>, Mat)>> {
    doc.placements_below(0, &[], solidcraft_doc::IDENTITY).map_err(|e| bad(cmd, e.to_string()))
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
    let properties = measure(s, &doc, &path, descendants(p, cmd)?, inertia_about::read(s, p, &path, cmd)?, cmd)?;
    let physical_override = doc.components.iter().find(|c| c.id == id).and_then(|c| c.physical_override).map(|o| PhysicalOverrideSaved {
        mass: o.mass,
        com: o.com,
        inertia: o.inertia,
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
    let with = with_placements(s, p, &path, cmd)?;
    let properties = measure_together(s, &doc, &path, &with, descendants(p, cmd)?, inertia_about::read(s, p, &path, cmd)?, cmd)?;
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
    let include = match p.get("include").filter(|v| !v.is_null()) {
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(cmd, "`include` must be true or false"))?),
        None => None,
    };
    // `mass`: absent keeps the given mass; null takes it off; a number gives it.
    let mass: Option<Option<f64>> = match p.get("mass") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => match v.as_f64() {
            Some(kg) if kg.is_finite() && kg > 0.0 && kg <= solidcraft_doc::Document::MAX_BODY_MASS => Some(Some(kg)),
            _ => {
                return Err(bad(
                    cmd,
                    format!("`mass` must be a mass in kg above 0 and at most {}, or null", solidcraft_doc::Document::MAX_BODY_MASS),
                ));
            }
        },
    };
    if include.is_none() && mass.is_none() {
        return Err(bad(cmd, "give `include` (false leaves the bodies out of the mass, true counts them), `mass` (kg, or null), or both"));
    }
    if include == Some(false) && matches!(mass, Some(Some(_))) {
        return Err(bad(cmd, "a body left out of the mass (`include: false`) weighs nothing: it takes no `mass`"));
    }
    if matches!(mass, Some(Some(_))) && (p.get("bodies").is_some_and(|v| !v.is_null()) || p.get("component").is_some_and(|v| !v.is_null())) {
        return Err(bad(cmd, "give a `mass` with one `body`: each body is given its own"));
    }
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
        match include {
            Some(true) => {
                doc.massless_bodies.remove(b);
            }
            Some(false) => {
                doc.massless_bodies.insert(b.clone());
                doc.body_masses.remove(b);
            }
            None => {}
        }
        match mass {
            Some(Some(kg)) => {
                // A body given a mass weighs it, so it is in the mass.
                doc.massless_bodies.remove(b);
                doc.body_masses.insert(b.clone(), kg);
            }
            Some(None) => {
                doc.body_masses.remove(b);
            }
            None => {}
        }
    }
    crate::cmd::component_link::keep_mass_set_here(s, &bodies);
    let first = bodies.first().map(String::as_str).unwrap_or_default();
    let mut out = json!({"bodies": bodies, "include": s.doc.adds_mass(first)});
    if let Some(kg) = s.doc.body_mass(first) {
        out["mass"] = json!(kg);
    }
    Ok(out)
}

pub(super) const BODY_VISUAL_STYLE_CONTRACT: crate::schema::TypedContract<crate::schema::component::BodyVisualStyleParams> =
    crate::schema::TypedContract::new();

pub(super) fn body_visual_style(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::schema::component::{BodyVisualStyleParams, BodyVisualStyleResult};
    let cmd = "body.visual_style";
    let request: BodyVisualStyleParams = crate::schema::read(cmd, p)?;
    let bodies = match (request.body, request.bodies) {
        (Some(name), None) => vec![name],
        (None, Some(names)) => names,
        _ => return Err(bad(cmd, "give exactly one of `body` or `bodies`")),
    };
    let bodies = s.body_style_targets(&bodies);
    check_display_bodies(s, cmd, &bodies)?;
    let styles = &mut s.doc_mut().body_visual_styles;
    for body in &bodies {
        if let Some(style) = request.style {
            styles.insert(body.clone(), style);
        } else {
            styles.remove(body);
        }
    }
    let style = request.style.map_or("inherit", solidcraft_doc::BodyVisualStyle::name);
    super::reply(BodyVisualStyleResult { bodies, style, param_warnings: Vec::new() })
}

/// Check the whole selection before changing any body's display settings.
fn check_display_bodies(s: &Session, cmd: &str, bodies: &[String]) -> Result<()> {
    if bodies.is_empty() {
        return Err(bad(cmd, "`bodies` is empty"));
    }
    // One set of the model's names: a Select All can send tens of thousands of bodies.
    let state = s.model.state();
    let known: HashSet<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    if let Some(name) = bodies.iter().find(|name| !known.contains(name.as_str())) {
        return Err(bad(cmd, format!("no body `{name}`")));
    }
    Ok(())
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
    // A body named as another placement of its part shows it is the part's own.
    let bodies = s.own_body_names(bodies);
    check_display_bodies(s, cmd, &bodies)?;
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
    let saved = match crate::params::num(p, "mass") {
        Some(mass) => {
            let o = PhysicalOverride { mass, com, inertia };
            if !o.is_sane() {
                return Err(bad(
                    cmd,
                    format!(
                        "`mass` must be above 0 and at most {}, and `com` and `inertia` usable numbers of at most {} either way, with the inertia's first three above 0",
                        PhysicalOverride::MAX_MASS,
                        solidcraft_doc::format::MAX_REAL
                    ),
                ));
            }
            if inertia.is_none() && !solidcraft_io::urdf::has_mass(&s.doc, &s.model.state(), id).map_err(|e| bad(cmd, e.to_string()))? {
                return Err(bad(cmd, "this component has no closed body to work the inertia out from: give `inertia` too"));
            }
            Some(o)
        }
        None if com.is_some() || inertia.is_some() => return Err(bad(cmd, "give `mass` with `com` or `inertia`")),
        None => None,
    };
    let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == id) else { return Err(bad(cmd, format!("no component `{id}`"))) };
    c.physical_override = saved;
    Ok(json!({"component": id, "mass": saved.map(|o| o.mass)}))
}

fn measure(s: &Session, doc: &Document, selected: &[u64], descendants: bool, about: Option<About>, cmd: &str) -> Result<PhysicalProperties> {
    measure_together(s, doc, selected, &[], descendants, about, cmd)
}

/// [`measure`] of the placement `selected` and the placements `with` as one: every body under
/// any of them once, the totals over them all.
fn measure_together(
    s: &Session,
    doc: &Document,
    selected: &[u64],
    with: &[Vec<u64>],
    descendants: bool,
    about: Option<About>,
    cmd: &str,
) -> Result<PhysicalProperties> {
    let under = |root| properties::under(doc, root, descendants).map_err(|e| bad(cmd, e.to_string()));
    let mut placements = Vec::new();
    if selected.is_empty() {
        placements = under((0, Vec::new(), solidcraft_doc::IDENTITY))?;
    } else {
        let moves = s.uncaptured_moves();
        for root in std::iter::once(selected).chain(with.iter().map(Vec::as_slice)) {
            let placement = s.occurrence_placement_with(root, &moves).map_err(|e| bad(cmd, e.to_string()))?;
            placements.extend(under((placement.component, root.to_vec(), placement.world))?);
        }
    }
    // A body its kernel has no exact integral for has the inertia of its display mesh.
    let unit = |body: &solidcraft_kernel::Body| solidcraft_io::inertia_properties(body).ok().flatten();
    let measured = properties::measure_bodies(doc, &s.model.state(), placements, true, &unit).map_err(|e| match e {
        NotMeasured::Cancelled => bad(cmd, "cancelled"),
        NotMeasured::OutOfRange(why) => bad(cmd, why),
        NotMeasured::Holes(e) => e.into(),
    })?;
    Ok(PhysicalProperties {
        path: selected.to_vec(),
        coordinate_frame: "world".to_string(),
        descendants,
        placement_count: measured.placement_count,
        body_count: measured.bodies.len(),
        bodies: measured.bodies.into_iter().map(body_row).collect(),
        warnings: measured.warnings,
        unmeasured_bodies: measured.unmeasured,
        total: total_row(measured.total, about),
    })
}

fn box_row(b: &Aabb3) -> BoundingBox {
    BoundingBox { min: b.min, max: b.max }
}

fn body_row(b: BodyFigures) -> BodyProperties {
    BodyProperties {
        name: b.name,
        component: b.component,
        path: b.path,
        material: b.material,
        closed: b.closed,
        density_g_cm3: b.density_g_cm3,
        mass_g: b.mass_g,
        volume_mm3: b.volume_mm3,
        area_mm2: b.area_mm2,
        center_of_mass: b.center_of_mass,
        inertia_g_mm2: b.inertia_g_mm2,
        bbox: box_row(&b.bbox),
    }
}

fn total_row(t: TotalFigures, about: Option<About>) -> TotalProperties {
    TotalProperties {
        inertia_about: about.map(|about| match t.about(about) {
            AboutFigures::Point { point, inertia_g_mm2 } => InertiaAbout::Point { point, inertia_g_mm2 },
            AboutFigures::Axis { origin, direction, moment_g_mm2, radius_of_gyration_mm } => {
                InertiaAbout::Axis { axis: AboutAxis { origin, direction }, moment_g_mm2, radius_of_gyration_mm }
            }
        }),
        open_bodies_skipped: t.open_bodies_skipped,
        volume_mm3: t.volume_mm3,
        area_mm2: t.area_mm2,
        mass_g: t.mass_g,
        center_of_mass: t.center_of_mass,
        center_of_volume: t.center_of_volume,
        first_moment_g_mm: t.first_moment_g_mm,
        inertia_g_mm2: t.inertia_g_mm2,
        partial_inertia_g_mm2: t.partial_inertia_g_mm2,
        inertia_omitted_bodies: t.inertia_omitted_bodies,
        principal_moments_g_mm2: t.principal_moments_g_mm2,
        principal_axes: t.principal_axes,
        radii_of_gyration_mm: t.radii_of_gyration_mm,
        bbox: t.bbox.as_ref().map(box_row),
        faces: t.faces,
        edges: t.edges,
        vertices: t.vertices,
    }
}

#[cfg(test)]
#[path = "component_properties_tests.rs"]
mod tests;
