//! What a FreeCAD file hides, and leaving it out of an import before the model is checked, restated
//! and built: a chain of operations keeps the shape after each step as an object of its own, only
//! the last of them shown, and each would be read at the cost of the one that is wanted.
//!
//! A file says what it hides twice: each object's `Visibility` in `Document.xml`, and its view's in
//! `GuiDocument.xml`, which a file saved without a window does not have. cadmpeg (0.7.3) reads the
//! view's alone.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::NativeRecord;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{ProductDefinitionKind, RepresentationContent};
use cadmpeg_ir::tessellation::Meshed;

use crate::{HiddenShapes, LeftOut};

/// The records of a FreeCAD file's native arena `name`; none for another format.
fn arena<'a>(ir: &'a CadIr, name: &str) -> impl Iterator<Item = &'a NativeRecord> + use<'a> {
    ir.native.namespace("fcstd").and_then(|n| n.arenas().get(name)).into_iter().flatten()
}

fn text(record: &NativeRecord, field: &str) -> Option<String> {
    record.field(field).and_then(|v| v.as_str().map(str::to_string))
}

/// What a `Visibility` property says; `None` for another property and for a value that is neither
/// true nor false, which hides nothing.
fn says_visible(property: &NativeRecord) -> Option<bool> {
    if text(property, "name")? != "Visibility" || text(property, "type_name")? != "App::PropertyBool" {
        return None;
    }
    let values = property.field("values")?;
    let value = values.as_array()?.first()?;
    if value.get("tag")?.as_str()? != "Bool" {
        return None;
    }
    let value = value.get("attributes")?.get("value")?.as_str()?;
    match value {
        "1" => Some(true),
        "0" => Some(false),
        v if v.eq_ignore_ascii_case("true") => Some(true),
        v if v.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

/// The object a record of the model was read from, as cadmpeg's ids name it
/// (`fcstd:model:<kind>#<object>:<property>:...`, the object `fcstd:native:object#<object>`).
fn object_key(id: &str) -> Option<&str> {
    let (_, key) = id.strip_prefix("fcstd:model:")?.split_once('#')?;
    key.split(':').next()
}

fn native_key(object: &str) -> &str {
    object.split_once('#').map_or(object, |(_, key)| key)
}

/// Mark hidden in `ir` what a FreeCAD file's `Document.xml` hides and its `GuiDocument.xml` says
/// nothing about, by the rule cadmpeg applies to the latter: a file saved without a window reads as
/// the same file saved with one. A hidden object that a shown link places stays shown, as the link
/// shows it, and what a hidden part or assembly holds is hidden with it, by either statement. Returns
/// the keys ([`object_key`]) of the objects hidden by `Document.xml` alone.
pub(crate) fn mark_hidden_by_document(ir: &mut CadIr) -> HashSet<String> {
    if ir.native.namespace("fcstd").is_none() {
        return HashSet::new();
    }
    // What the views hide first, so that the rest is known to be hidden by the document alone.
    hide_with_holder(ir);
    let views: HashMap<&str, String> = arena(ir, "gui_view_providers").filter_map(|p| Some((p.id(), text(p, "object")?))).collect();
    let said_by_view: HashSet<&str> = arena(ir, "gui_properties")
        .filter(|p| says_visible(p).is_some())
        .filter_map(|p| views.get(text(p, "owner")?.as_str()).map(String::as_str))
        .collect();
    let hidden: HashSet<String> = arena(ir, "properties")
        .filter(|p| says_visible(p) == Some(false))
        .filter_map(|p| text(p, "owner"))
        .filter(|object| !said_by_view.contains(object.as_str()))
        .collect();
    if hidden.is_empty() {
        return HashSet::new();
    }
    let of = |native: &Option<cadmpeg_ir::ids::Identity>| native.as_ref().map(|n| n.as_str().to_string()).filter(|o| hidden.contains(o));
    for occurrence in &mut ir.model.occurrences {
        if of(&occurrence.native_ref).is_some() && occurrence.visible.is_none() {
            occurrence.visible = Some(false);
        }
    }
    // A hidden object's definition that an occurrence of another object, a link, shows.
    let definitions: HashMap<&str, String> = ir.model.product_definitions.iter().filter_map(|d| Some((d.id.as_str(), of(&d.native_ref)?))).collect();
    let linked: HashSet<&str> = ir
        .model
        .occurrences
        .iter()
        .filter(|o| o.visible != Some(false))
        .filter_map(|o| {
            let object = definitions.get(o.prototype.as_str())?;
            (o.native_ref.as_ref().map(|n| n.as_str()) != Some(object.as_str())).then_some(native_key(object))
        })
        .collect();
    let mut marked: HashSet<String> = hidden.iter().map(|o| native_key(o)).filter(|key| !linked.contains(key)).map(str::to_string).collect();
    for body in &mut ir.geometry.bodies {
        if body.visible.is_none() && object_key(body.id.as_str()).is_some_and(|key| marked.contains(key)) {
            body.visible = Some(false);
        }
    }
    for mesh in &mut ir.model.tessellations {
        let object = mesh.source_object.as_ref().map(|s| native_key(s.object_id.as_str()).to_string());
        if let Meshed::Definition { visible: visible @ None, .. } = &mut mesh.of
            && object.is_some_and(|key| marked.contains(&key))
        {
            *visible = Some(false);
        }
    }
    marked.extend(hide_with_holder(ir));
    marked
}

/// Hide in `ir` the shapes of every definition the document places only out of sight, itself or in a
/// part or assembly that is hidden, and return the keys of their objects. A folder is no such holder:
/// hiding it hides none of what it lists, each of which has a visibility of its own.
fn hide_with_holder(ir: &mut CadIr) -> HashSet<String> {
    let definitions = &ir.model.product_definitions;
    let folders: HashSet<&str> = definitions.iter().filter(|d| d.kind == Some(ProductDefinitionKind::Group)).map(|d| d.id.as_str()).collect();
    for occurrence in &mut ir.model.occurrences {
        if folders.contains(occurrence.prototype.as_str()) {
            occurrence.visible = None;
        }
    }
    let occurrences: HashMap<&str, (&str, bool)> =
        ir.model.occurrences.iter().map(|o| (o.id.as_str(), (o.prototype.as_str(), o.visible != Some(false)))).collect();
    if occurrences.values().all(|(_, shown)| *shown) {
        return HashSet::new();
    }
    let held: HashMap<&str, Vec<(&str, bool)>> =
        definitions.iter().map(|d| (d.id.as_str(), d.occurrences.iter().filter_map(|o| occurrences.get(o.as_str()).copied()).collect())).collect();
    let placed: HashSet<&str> = occurrences.values().map(|(definition, _)| *definition).collect();
    // The definitions reached from the document, through every placement or through shown ones alone.
    let reached = |through_hidden: bool| {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut next: Vec<&str> = held.keys().copied().filter(|d| !placed.contains(d)).collect();
        while let Some(definition) = next.pop() {
            if seen.insert(definition) {
                let below = held.get(definition).into_iter().flatten();
                next.extend(below.filter(|(_, shown)| *shown || through_hidden).map(|(d, _)| *d));
            }
        }
        seen
    };
    let (all, shown) = (reached(true), reached(false));
    let unseen: HashSet<String> = all.difference(&shown).map(|d| (*d).to_string()).collect();
    let bodies: HashSet<String> =
        definitions.iter().filter(|d| unseen.contains(d.id.as_str())).flat_map(|d| &d.bodies).map(|b| b.as_str().to_string()).collect();
    let mut hidden = HashSet::new();
    for body in &mut ir.geometry.bodies {
        if body.visible != Some(false) && bodies.contains(body.id.as_str()) {
            body.visible = Some(false);
            hidden.extend(object_key(body.id.as_str()).map(str::to_string));
        }
    }
    for mesh in &mut ir.model.tessellations {
        let object = mesh.source_object.as_ref().map(|s| native_key(s.object_id.as_str()).to_string());
        if let Meshed::Definition { definition, visible, .. } = &mut mesh.of
            && *visible != Some(false)
            && unseen.contains(definition.as_str())
        {
            *visible = Some(false);
            hidden.extend(object);
        }
    }
    hidden
}

/// Leave the hidden shapes of a FreeCAD file out of `ir`, or with [`HiddenShapes::Include`] only
/// `binders`, the reference copies an import never brings in, adding to `warnings` what was left
/// out. `by_document` are the objects [`mark_hidden_by_document`] marked.
///
/// When the file shows no solid or surface at all, nothing is left out: there is no telling which
/// of its shapes is wanted.
pub(crate) fn leave_out(
    name: &str,
    ir: &mut CadIr,
    binders: &HashSet<String>,
    by_document: &HashSet<String>,
    hidden: HiddenShapes,
    warnings: &mut Vec<String>,
) -> LeftOut {
    if ir.native.namespace("fcstd").is_none() {
        return LeftOut::default();
    }
    let pieces = pieces(ir);
    let is_binder = |id: &str| object_key(id).is_some_and(|key| binders.contains(key));
    let gone = |body: &cadmpeg_ir::topology::Body| match hidden {
        HiddenShapes::LeaveOut => body.visible == Some(false),
        HiddenShapes::Include => is_binder(body.id.as_str()),
    };
    if !ir.geometry.bodies.iter().any(|b| pieces.contains_key(b.id.as_str()) && !gone(b)) {
        let mut count = 0;
        if hidden == HiddenShapes::LeaveOut {
            for body in ir.geometry.bodies.iter_mut().filter(|b| !is_binder(b.id.as_str())) {
                if let Some(n) = pieces.get(body.id.as_str()) {
                    body.visible = None;
                    count += n;
                }
            }
        }
        if count > 0 {
            warnings.push(format!("{name}: the file shows no solid or surface, so all {count} it hides were imported"));
        }
        return LeftOut::default();
    }

    let mut left = LeftOut::default();
    let mut objects: HashSet<String> = HashSet::new();
    let mut count = |id: &str, object: Option<&str>, pieces: usize| {
        left.shapes += pieces;
        if object.is_some_and(|key| by_document.contains(key)) {
            left.by_document += pieces;
        }
        objects.insert(object.unwrap_or(id).to_string());
    };
    for body in ir.geometry.bodies.iter().filter(|b| gone(b)) {
        let id = body.id.as_str();
        if let Some(n) = pieces.get(id)
            && !is_binder(id)
        {
            count(id, object_key(id), *n);
        }
    }
    if hidden == HiddenShapes::LeaveOut {
        ir.model.tessellations.retain(|mesh| {
            let gone = matches!(mesh.of, Meshed::Definition { visible: Some(false), .. });
            if gone {
                count(mesh.id.as_str(), mesh.source_object.as_ref().map(|s| native_key(s.object_id.as_str())), 1);
            }
            !gone
        });
    }
    left.objects = objects.len();
    drop_objects(ir, &gone);
    if left.shapes > 0 {
        warnings.push(format!(
            "{name}: {} hidden shape{} of {} object{} left out; import the file with `include_hidden: true` to bring them in, hidden",
            left.shapes,
            if left.shapes == 1 { "" } else { "s" },
            left.objects,
            if left.objects == 1 { "" } else { "s" },
        ));
    }
    left
}

/// How many solids and surfaces each body of `ir` with a face holds, each a body of the import: a
/// compound holds as many as it has regions with a face.
fn pieces(ir: &CadIr) -> HashMap<String, usize> {
    let g = &ir.geometry;
    let shells: HashSet<&str> = g.faces.iter().map(|f| f.shell.as_str()).collect();
    let regions: HashSet<&str> = g.shells.iter().filter(|s| shells.contains(s.id.as_str())).map(|s| s.region.as_str()).collect();
    let mut pieces = HashMap::new();
    for region in g.regions.iter().filter(|r| regions.contains(r.id.as_str())) {
        *pieces.entry(region.body.as_str().to_string()).or_default() += 1;
    }
    pieces
}

/// Take the shapes of each object whose bodies are all `gone` out of `ir`, with what names them in
/// the product structure, the design, the looks and the meshes. An object something else in the
/// model names (a drawing's view, a note, a layer) keeps its shapes, which stay hidden.
fn drop_objects(ir: &mut CadIr, gone: &dyn Fn(&cadmpeg_ir::topology::Body) -> bool) {
    let key = |id: &str| object_key(id).map(str::to_string);
    let mut dropped: HashSet<String> = ir.geometry.bodies.iter().filter(|b| gone(b)).filter_map(|b| key(b.id.as_str())).collect();
    for kept in ir.geometry.bodies.iter().filter(|b| !gone(b)) {
        if let Some(key) = object_key(kept.id.as_str()) {
            dropped.remove(key);
        }
    }
    if dropped.is_empty() {
        return;
    }
    let m = &ir.model;
    let physics = (&m.mass_properties, &m.rigid_bodies, &m.colliders, &m.articulations, &m.physics_scenes, &m.solver_settings);
    let others = (&m.drawings, &m.pmi, &m.attributes, &m.presentation_layers, &m.declared_measures, &m.point_clouds);
    // What cannot be read here keeps every shape.
    let Ok(named) = serde_json::to_string(&(physics, others)) else { return };
    for id in named.split('"').filter_map(object_key) {
        dropped.remove(id);
    }
    let stays = |id: &str| object_key(id).is_none_or(|key| !dropped.contains(key));

    let g = &mut ir.geometry;
    g.bodies.retain(|r| stays(r.id.as_str()));
    g.regions.retain(|r| stays(r.id.as_str()));
    g.shells.retain(|r| stays(r.id.as_str()));
    g.faces.retain(|r| stays(r.id.as_str()));
    g.loops.retain(|r| stays(r.id.as_str()));
    g.coedges.retain(|r| stays(r.id.as_str()));
    g.edges.retain(|r| stays(r.id.as_str()));
    g.vertices.retain(|r| stays(r.id.as_str()));
    g.points.retain(|r| stays(r.id.as_str()));
    g.surfaces.retain(|r| stays(r.id.as_str()));
    g.curves.retain(|r| stays(r.id.as_str()));
    g.subds.retain(|r| stays(r.id.as_str()));
    g.pcurves.retain(|r| stays(r.id.as_str()));
    g.procedural_surfaces.retain(|r| stays(r.id.as_str()));
    g.procedural_curves.retain(|r| stays(r.id.as_str()));

    for definition in &mut ir.model.product_definitions {
        definition.bodies.retain(|b| stays(b.as_str()));
        for instance in &mut definition.instance_bodies {
            instance.bodies.retain(|b| stays(b.as_str()));
        }
        for representation in definition.representations.iter_mut().flatten() {
            if let Some(RepresentationContent::Listed(listed)) = &mut representation.content {
                listed.bodies.retain(|b| stays(b.as_str()));
            }
        }
    }
    ir.model.tessellations.retain(|t| t.of.body().is_none_or(|b| stays(b.as_str())));
    let meshes: HashSet<&str> = ir.model.tessellations.iter().map(|t| t.id.as_str()).collect();
    ir.model.appearance_bindings.retain(|b| match &b.target.entity {
        AppearanceTarget::Body(x) => stays(x.as_str()),
        AppearanceTarget::Face(x) => stays(x.as_str()),
        AppearanceTarget::Edge(x) => stays(x.as_str()),
        AppearanceTarget::Vertex(x) => stays(x.as_str()),
        AppearanceTarget::Surface(x) => stays(x.as_str()),
        AppearanceTarget::Curve(x) => stays(x.as_str()),
        AppearanceTarget::Point(x) => stays(x.as_str()),
        AppearanceTarget::Tessellation(x) | AppearanceTarget::TriangleGroup { tessellation: x, .. } => meshes.contains(x.as_str()),
        _ => true,
    });
    for scope in &mut ir.design.scopes {
        for state in &mut scope.current {
            state.bodies.retain(|b| stays(b.as_str()));
        }
        scope.unproduced.retain(|b| stays(b.as_str()));
    }
    let names: std::collections::BTreeMap<_, _> =
        ir.design.names.entries().iter().filter(|(entity, _)| stays(entity.id())).map(|(e, n)| (e.clone(), n.clone())).collect();
    ir.design.names = names.into();
}
