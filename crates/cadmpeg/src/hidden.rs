//! What a FreeCAD file hides, and leaving it out of an import before the model is checked, restated
//! and built: a chain of operations keeps the shape after each step as an object of its own, only
//! the last of them shown, and each would be read at the cost of the one that is wanted.
//!
//! A file says what it hides twice: each object's `Visibility` in `Document.xml`, and its view's in
//! `GuiDocument.xml`, which a file saved without a window does not have. cadmpeg (0.7.13) reads the
//! view's alone, and a file that has views is taken at their word. Without them there is no telling
//! whether a hidden object was switched off or never had a window to be shown in, so only a shape
//! that another one of the file was made from ([`Objects::used_up`]) is taken for hidden. What each
//! object says, and what it was made from, are among the file's own records, which cadmpeg lists at
//! `DecodeDepth::Design` only ([`wants_records`]).

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::NativeRecord;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, RepresentationContent};
use cadmpeg_ir::tessellation::{Meshed, Tessellation};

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

/// The same, where the record is of the object's shape itself: not of a tool a feature made it with,
/// nor of the faces of a sketch.
fn shape_key(id: &str) -> Option<&str> {
    let key = object_key(id)?;
    id.split_once('#')?.1.strip_prefix(key)?.starts_with(":Shape:").then_some(key)
}

fn native_key(object: &str) -> &str {
    object.split_once('#').map_or(object, |(_, key)| key)
}

/// Whether each object of a FreeCAD file is visible, where the file says so: by the views of a file
/// saved with a window (`true`), else by the objects' own properties.
fn stated(ir: &CadIr) -> (HashMap<String, bool>, bool) {
    let views: HashMap<&str, String> = arena(ir, "gui_view_providers").filter_map(|p| Some((p.id(), text(p, "object")?))).collect();
    if views.is_empty() {
        return (arena(ir, "properties").filter_map(|p| Some((text(p, "owner")?, says_visible(p)?))).collect(), false);
    }
    let of = |p: &NativeRecord| Some((views.get(text(p, "owner")?.as_str())?.clone(), says_visible(p)?));
    (arena(ir, "gui_properties").filter_map(of).collect(), true)
}

/// Whether the views of a FreeCAD file put a visibility on something in `ir`: cadmpeg takes none
/// from anywhere else, but for hiding the bodies of a feature's step.
fn has_views(ir: &CadIr) -> bool {
    ir.geometry.bodies.iter().any(|b| b.visible == Some(true))
        || ir.model.occurrences.iter().any(|o| o.visible.is_some())
        || ir.model.tessellations.iter().any(|mesh| matches!(mesh.of, Meshed::Definition { visible: Some(_), .. }))
}

/// Whether [`mark_hidden`] needs the records of a FreeCAD file that `ir`, read at
/// `DecodeDepth::Geometry`, does not hold: no view says what it hides, and it has a shape that
/// another one can be made from, or a place that a hidden link may give one.
pub(crate) fn wants_records(ir: &CadIr, shapes: HiddenShapes) -> bool {
    let count = ir.geometry.bodies.len() + ir.model.tessellations.len();
    let several = count > 1 || shapes == HiddenShapes::Include && !ir.model.occurrences.is_empty();
    ir.native.namespace("fcstd").is_some() && several && !has_views(ir)
}

/// What [`mark_hidden`] found out about what a FreeCAD file hides.
#[derive(Default)]
pub(crate) struct Marked {
    /// The objects ([`object_key`]) that `Document.xml` alone hides.
    pub by_document: HashSet<String>,
    /// The bodies and meshes (ids) that are placed only where a part, an assembly or a link that is
    /// hidden puts them.
    pub held: HashSet<String>,
}

/// Mark in `ir` what a FreeCAD file hides. A file saved with a window says it with its views, which
/// cadmpeg has put on the shapes and their placements; of a file without them, the hidden shapes
/// another was made from are marked, unless a shown link, link group or array of links shows them
/// ([`Objects::shown_by_others`]), and, where those are asked for (`shapes`), the places hidden links
/// put a shape at. `records` is the same file read with its records, where `ir` was read without
/// them ([`wants_records`]).
pub(crate) fn mark_hidden(ir: &mut CadIr, records: Option<&CadIr>, shapes: HiddenShapes) -> Marked {
    if ir.native.namespace("fcstd").is_none() {
        return Marked::default();
    }
    let (visible, window) = stated(records.unwrap_or(ir));
    if window || has_views(ir) {
        show_folders(ir);
        return Marked { held: held(ir), ..Marked::default() };
    }
    let hidden = |object: &str| visible.get(object) == Some(&false);
    let objects = Objects::of(ir, records.unwrap_or(ir));
    let used: HashSet<String> = objects.used_up(&hidden).difference(&objects.shown_by_others(&hidden)).cloned().collect();
    for body in &mut ir.geometry.bodies {
        if object_key(body.id.as_str()).is_some_and(|key| used.contains(key)) {
            body.visible = Some(false);
        }
    }
    for mesh in &mut ir.model.tessellations {
        let object = mesh.source_object.as_ref().map(|s| native_key(s.object_id.as_str()).to_string());
        if let Meshed::Definition { visible, .. } = &mut mesh.of
            && object.is_some_and(|key| used.contains(&key))
        {
            *visible = Some(false);
        }
    }
    for occurrence in &mut ir.model.occurrences {
        let link = occurrence.native_ref.as_ref().map(|o| o.as_str()).filter(|o| matches!(objects.kind(o), "App::Link" | "App::LinkElement"));
        if shapes == HiddenShapes::LeaveOut {
            occurrence.visible = None;
        } else if link.is_some_and(hidden) {
            occurrence.visible = Some(false);
        }
    }
    Marked { by_document: used, held: HashSet::new() }
}

/// The definitions of `ir` reached from the document, through every placement or, not
/// `through_hidden`, through shown ones alone.
fn reached(ir: &CadIr, through_hidden: bool) -> HashSet<&str> {
    let occurrences: HashMap<&str, (&str, bool)> =
        ir.model.occurrences.iter().map(|o| (o.id.as_str(), (o.prototype.as_str(), o.visible != Some(false)))).collect();
    let placed: HashSet<&str> = occurrences.values().map(|(definition, _)| *definition).collect();
    let held: HashMap<&str, &ProductDefinition> = ir.model.product_definitions.iter().map(|d| (d.id.as_str(), d)).collect();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut next: Vec<&str> = held.keys().copied().filter(|d| !placed.contains(d)).collect();
    while let Some(definition) = next.pop() {
        if seen.insert(definition) {
            let below = held.get(definition).into_iter().flat_map(|d| &d.occurrences).filter_map(|o| occurrences.get(o.as_str()));
            next.extend(below.filter(|(_, shown)| *shown || through_hidden).map(|(d, _)| *d));
        }
    }
    seen
}

/// Show every folder `ir` places: hiding one hides none of what it lists, each of which has a
/// visibility of its own.
fn show_folders(ir: &mut CadIr) {
    let definitions = &ir.model.product_definitions;
    let folders: HashSet<&str> = definitions.iter().filter(|d| d.kind == Some(ProductDefinitionKind::Group)).map(|d| d.id.as_str()).collect();
    for occurrence in &mut ir.model.occurrences {
        if folders.contains(occurrence.prototype.as_str()) {
            occurrence.visible = None;
        }
    }
}

/// The bodies and meshes of every definition `ir` places only out of sight ([`Marked::held`]).
fn held(ir: &CadIr) -> HashSet<String> {
    if ir.model.occurrences.iter().all(|o| o.visible != Some(false)) {
        return HashSet::new();
    }
    let (all, shown) = (reached(ir, true), reached(ir, false));
    let unseen: HashSet<&str> = all.difference(&shown).copied().collect();
    let definitions = ir.model.product_definitions.iter().filter(|d| unseen.contains(d.id.as_str()));
    let bodies = definitions.flat_map(|d| &d.bodies).map(|b| b.as_str().to_string());
    let meshes = ir.model.tessellations.iter().filter(|mesh| match &mesh.of {
        Meshed::Definition { definition, .. } => unseen.contains(definition.as_str()),
        _ => false,
    });
    bodies.chain(meshes.map(|mesh| mesh.id.as_str().to_string())).collect()
}

/// Settle where a hidden object that a shown link shows is out of sight: its own place, and those
/// other hidden links give it. A STEP file does not say so of one place alone, and shows it there; read
/// from the model (`places`), nothing comes in there, unless something else in `ir` names the place.
fn settle_linked(ir: &mut CadIr, places: bool) {
    let shown = reached(ir, false);
    let objects: HashMap<&str, _> = ir.model.product_definitions.iter().map(|d| (d.id.as_str(), d.native_ref.as_ref())).collect();
    // Whether each definition in sight is shown at a place of its own.
    let mut own: HashMap<&str, bool> = HashMap::new();
    for o in ir.model.occurrences.iter().filter(|o| shown.contains(o.prototype.as_str())) {
        if o.native_ref.is_some() && objects.get(o.prototype.as_str()) == Some(&o.native_ref.as_ref()) {
            *own.entry(o.prototype.as_str()).or_default() |= o.visible != Some(false);
        }
    }
    let of_linked = |o: &&Occurrence| o.visible == Some(false) && own.get(o.prototype.as_str()) == Some(&false);
    let mut settled: HashSet<String> = ir.model.occurrences.iter().filter(of_linked).map(|o| o.id.as_str().to_string()).collect();
    if settled.is_empty() {
        return;
    }
    if !places {
        for occurrence in ir.model.occurrences.iter_mut().filter(|o| settled.contains(o.id.as_str())) {
            occurrence.visible = None;
        }
        return;
    }
    let m = &ir.model;
    let others = (&m.drawings, &m.pmi, &m.attributes, &m.presentation_layers, &m.appearance_bindings);
    let physics = (&m.mass_properties, &m.rigid_bodies, &m.colliders, &m.articulations, &m.physics_scenes, &m.solver_settings);
    // What cannot be read here keeps every place.
    let Ok(named) = serde_json::to_string(&(others, physics, &ir.design)) else { return };
    for id in named.split('"') {
        settled.remove(id);
    }
    ir.model.occurrences.retain(|o| !settled.contains(o.id.as_str()));
    for definition in &mut ir.model.product_definitions {
        definition.occurrences.retain(|o| !settled.contains(o.as_str()));
    }
}

/// The properties [`Objects`] follows from one object to others.
const FOLLOWED: [&str; 10] = ["Base", "Tool", "Shapes", "Links", "Faces", "Source", "BaseFeature", "Group", "LinkedObject", "ElementList"];

/// The objects of a FreeCAD file, by id, with what they name.
struct Objects {
    kinds: HashMap<String, String>,
    /// What the properties [`FOLLOWED`] name, by object: the property, and the objects.
    named: HashMap<String, Vec<(String, Vec<String>)>>,
    /// The objects that keep a solid, a surface or a mesh of their own.
    keeping: HashSet<String>,
    /// The features of PartDesign Bodies, whose shapes are steps of their Body's.
    features: HashSet<String>,
}

impl Objects {
    /// The objects whose shapes `ir` holds, by the `records` of the file.
    fn of(ir: &CadIr, records: &CadIr) -> Self {
        let kinds: HashMap<String, String> = arena(records, "objects").filter_map(|r| Some((r.id().to_string(), text(r, "type_name")?))).collect();
        let mut named: HashMap<String, Vec<(String, Vec<String>)>> = HashMap::new();
        for property in arena(records, "properties") {
            let (Some(name), Some(owner)) = (text(property, "name"), text(property, "owner")) else { continue };
            if !FOLLOWED.contains(&name.as_str()) {
                continue;
            }
            let links = property.field("links").and_then(|l| l.as_array().cloned()).unwrap_or_default();
            // Not an object of another file.
            let object = |link: &serde_json::Value| {
                let here = link.get("document").is_none_or(serde_json::Value::is_null);
                link.get("object").and_then(|o| o.as_str()).filter(|o| here && !o.is_empty()).map(str::to_string)
            };
            named.entry(owner).or_default().push((name, links.iter().filter_map(object).collect()));
        }
        // An element a link group switches off, the first being the last bit of its list.
        for property in arena(records, "properties").filter(|p| text(p, "name").as_deref() == Some("VisibilityList")) {
            let Some(bits) = property.field("values").and_then(|v| v.pointer("/0/attributes/value")?.as_str().map(str::to_string)) else { continue };
            let elements = text(property, "owner").and_then(|o| named.get_mut(&o)).into_iter().flatten().filter(|(name, _)| name == "ElementList");
            for (_, elements) in elements {
                let mut on = bits.bytes().rev().map(|bit| bit != b'0');
                elements.retain(|_| on.next().unwrap_or(true));
            }
        }
        let pieces = pieces(ir);
        let shapes: HashSet<&str> = pieces.keys().filter_map(|b| shape_key(b)).collect();
        let whole = ir.model.tessellations.iter().filter(|mesh| matches!(mesh.of, Meshed::Definition { .. }));
        let meshes: HashSet<&str> = whole.filter_map(|mesh| Some(native_key(mesh.source_object.as_ref()?.object_id.as_str()))).collect();
        let keeps = |object: &&String| shapes.contains(native_key(object)) || meshes.contains(native_key(object));
        let keeping = kinds.keys().filter(keeps).cloned().collect();
        let of_bodies = named.iter().filter(|(object, _)| kinds.get(*object).is_some_and(|kind| kind == "PartDesign::Body"));
        let features = of_bodies.flat_map(|(_, named)| named).filter(|(property, _)| property == "Group").flat_map(|(_, o)| o.clone()).collect();
        Self { kinds, named, keeping, features }
    }

    fn kind(&self, object: &str) -> &str {
        self.kinds.get(object).map_or("", String::as_str)
    }

    fn named<'a>(&'a self, object: &str) -> impl Iterator<Item = (&'a str, &'a [String])> + use<'a> {
        self.named.get(object).into_iter().flatten().map(|(property, objects)| (property.as_str(), objects.as_slice()))
    }

    /// Whether `object` brings a shape of its own into an import: neither a binder's copy nor a step
    /// of a PartDesign Body is one.
    fn brings(&self, object: &str) -> bool {
        self.keeping.contains(object) && !self.features.contains(object) && !is_binder(self.kind(object))
    }

    /// The objects the shape of `object` was made from and holds or replaces: what a boolean, a
    /// compound, a dress-up, an extrusion, a revolution, a hollowed solid or an array was given and
    /// what a PartDesign Body starts from and is built of. A binder, a clone, a mirror image and an
    /// offset leave what they copy as it is.
    fn made_from<'a>(&'a self, object: &str) -> impl Iterator<Item = &'a str> + use<'a> {
        let kind = self.kind(object);
        let used = move |property: &str| match property {
            "Base" | "Tool" | "Shapes" | "Links" => kind.starts_with("Part::") && !kind.starts_with("Part::Part2D"),
            "Faces" => kind == "Part::Thickness",
            "Source" => kind == "Part::Revolution",
            "BaseFeature" => kind.starts_with("PartDesign::"),
            "Group" => matches!(kind, "PartDesign::Body" | "PartDesign::Boolean"),
            _ => false,
        };
        self.named(object).filter(move |(property, _)| used(property)).flat_map(|(_, objects)| objects).map(String::as_str)
    }

    /// The keys of the objects `hidden` whose shape went into another one of the file, by any number
    /// of steps, that is not itself used up: that one is there in its place. Objects made from each
    /// other in a circle are not used up.
    fn used_up(&self, hidden: &dyn Fn(&str) -> bool) -> HashSet<String> {
        let keeping = || self.keeping.iter().map(String::as_str).filter(|o| !is_binder(self.kind(o)));
        let used: HashSet<&str> = keeping().flat_map(|o| self.made_from(o).filter(move |from| *from != o)).collect();
        let mut next: Vec<&str> = keeping().filter(|o| !self.features.contains(*o) && (!hidden(o) || !used.contains(o))).collect();
        let (mut seen, mut found): (HashSet<&str>, HashSet<String>) = (next.iter().copied().collect(), HashSet::new());
        while let Some(object) = next.pop() {
            for from in self.made_from(object).filter(|from| self.keeping.contains(*from)) {
                if seen.insert(from) {
                    next.push(from);
                    if hidden(from) {
                        found.insert(native_key(from).to_string());
                    }
                }
            }
        }
        found
    }

    /// The objects in sight: those not `hidden`, in a part, assembly or link group that is in sight.
    fn in_sight(&self, hidden: &dyn Fn(&str) -> bool) -> HashSet<&str> {
        let held = |object: &str| {
            let holds = matches!(self.kind(object), "App::Part" | "Assembly::AssemblyObject" | "Assembly::AssemblyLink" | "PartDesign::Body");
            let held = self.named(object).filter(move |(property, _)| *property == "ElementList" || holds && *property == "Group");
            held.flat_map(|(_, objects)| objects).map(String::as_str)
        };
        let below: HashSet<&str> = self.kinds.keys().flat_map(|o| held(o)).collect();
        let mut next: Vec<&str> = self.kinds.keys().map(String::as_str).filter(|o| !below.contains(o)).collect();
        let mut seen = HashSet::new();
        while let Some(object) = next.pop() {
            if !hidden(object) && seen.insert(object) {
                next.extend(held(object));
            }
        }
        seen
    }

    /// The keys of the objects that a link, a link group or an array of links in sight shows, through
    /// any number of others that are `hidden` or not. An array of links keeps no shape itself and
    /// names what it repeats as its `Base`.
    fn shown_by_others(&self, hidden: &dyn Fn(&str) -> bool) -> HashSet<String> {
        let mut seen: HashSet<&str> = self.in_sight(hidden).into_iter().filter(|o| !self.keeping.contains(*o)).collect();
        let mut next: Vec<(&str, bool)> = seen.iter().map(|o| (*o, false)).collect();
        let mut found = HashSet::new();
        while let Some((object, linked)) = next.pop() {
            for (property, objects) in self.named(object) {
                let follows = match property {
                    "LinkedObject" | "ElementList" => true,
                    "Base" => self.kind(object) == "Part::FeaturePython",
                    // What a linked part holds, each member with a visibility of its own.
                    "Group" => linked,
                    _ => false,
                };
                for named in objects.iter().map(String::as_str).filter(|o| follows && (property != "Group" || !hidden(o))) {
                    if self.brings(named) {
                        found.insert(native_key(named).to_string());
                    } else if seen.insert(named) {
                        next.push((named, true));
                    }
                }
            }
        }
        found
    }
}

/// Whether `kind` is a FreeCAD binder's: a reference copy of other geometry for sketches to use.
pub(crate) fn is_binder(kind: &str) -> bool {
    kind.ends_with("ShapeBinder")
}

/// Leave the hidden shapes of a FreeCAD file out of `ir`, or with [`HiddenShapes::Include`] only
/// `binders`, the reference copies an import never brings in, adding to `warnings` what was left
/// out. `marked` is what [`mark_hidden`] found; what is only held out of sight comes in and starts
/// hidden, as does every other place a hidden link gives a shown object. `meshes`: whether the import
/// reads `ir` itself, not a STEP file made from it: the meshes that are parts of their own too, which
/// count as shapes then, and what each place hides.
///
/// When the file shows no shape at all, nothing is left out, and all of them start hidden.
///
/// Also returns the bodies (ids) that were to be left out and are still in `ir`, since something
/// else there names them ([`drop_objects`]).
pub(crate) fn leave_out(
    name: &str,
    ir: &mut CadIr,
    binders: &HashSet<String>,
    marked: &Marked,
    hidden: HiddenShapes,
    meshes: bool,
    warnings: &mut Vec<String>,
) -> (LeftOut, HashSet<String>) {
    if ir.native.namespace("fcstd").is_none() {
        return Default::default();
    }
    let pieces = pieces(ir);
    let is_binder = |id: &str| object_key(id).is_some_and(|key| binders.contains(key));
    // Each shape the import can bring in: its id, how many of the import's bodies it is and whether it is in sight.
    let bodies = ir.geometry.bodies.iter().map(|b| (b.id.as_str(), pieces.get(b.id.as_str()).copied().unwrap_or(0), b.visible));
    let whole = ir.model.tessellations.iter().filter(|_| meshes).filter_map(|mesh| match &mesh.of {
        Meshed::Definition { visible, .. } => Some((mesh.id.as_str(), 1, *visible)),
        _ => None,
    });
    let (mut count, mut in_sight) = (0, false);
    for (id, pieces, visible) in bodies.filter(|(id, pieces, _)| *pieces > 0 && !is_binder(id)).chain(whole) {
        count += pieces;
        in_sight |= visible != Some(false) && !marked.held.contains(id);
    }
    if count == 0 {
        return Default::default();
    }
    let all = hidden == HiddenShapes::Include || !in_sight;
    if hidden == HiddenShapes::LeaveOut && !in_sight {
        // All alike, so that none of them is taken for one left out.
        for body in ir.geometry.bodies.iter_mut().filter(|b| marked.held.contains(b.id.as_str())) {
            body.visible = Some(false);
        }
        let shapes = if meshes { "solid, surface or mesh" } else { "solid or surface" };
        let every = if count == 1 { "the one it hides was".to_string() } else { format!("all {count} it hides were") };
        warnings.push(format!("{name}: the file shows no {shapes}, so {every} imported, hidden"));
    } else if hidden == HiddenShapes::LeaveOut {
        settle_linked(ir, meshes);
    }
    let gone = |body: &cadmpeg_ir::topology::Body| is_binder(body.id.as_str()) || !all && body.visible == Some(false);
    let mesh_gone = |mesh: &Tessellation| !all && matches!(mesh.of, Meshed::Definition { visible: Some(false), .. });
    let mut left = LeftOut::default();
    let mut objects: HashSet<String> = HashSet::new();
    let mut count = |id: &str, object: Option<&str>, pieces: usize| {
        left.shapes += pieces;
        if object.is_some_and(|key| marked.by_document.contains(key)) {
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
    ir.model.tessellations.retain(|mesh| {
        let gone = mesh_gone(mesh);
        if gone && meshes {
            count(mesh.id.as_str(), mesh.source_object.as_ref().map(|s| native_key(s.object_id.as_str())), 1);
        }
        !gone
    });
    left.objects = objects.len();
    drop_objects(ir, &gone);
    let kept = ir.geometry.bodies.iter().filter(|b| gone(b)).map(|b| b.id.as_str().to_string()).collect();
    if left.shapes > 0 {
        warnings.push(format!(
            "{name}: {} hidden shape{} of {} object{} left out; import the file with Include hidden shapes (`include_hidden: true`) to bring them in, hidden",
            left.shapes,
            if left.shapes == 1 { "" } else { "s" },
            left.objects,
            if left.objects == 1 { "" } else { "s" },
        ));
    }
    (left, kept)
}

/// The names of the placements of a FreeCAD file that are hidden, for a STEP file, whose reader
/// knows a placement by its name. One that a shown placement has too is not among them.
pub(crate) fn hidden_places(ir: &CadIr) -> HashSet<String> {
    if ir.native.namespace("fcstd").is_none() {
        return HashSet::new();
    }
    let named = |shown: bool| ir.model.occurrences.iter().filter(move |o| (o.visible != Some(false)) == shown).filter_map(|o| o.name.clone());
    let shown: HashSet<String> = named(true).collect();
    named(false).filter(|name| !shown.contains(name)).collect()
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
