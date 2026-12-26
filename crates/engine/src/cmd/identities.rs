//! `model.identities` (#36632): the lasting ids of a design's parts, faces and requirements, made
//! by the rule in [`solidcraft_doc::ids::lasting`]. The caller gives the design key, because the
//! design saves none yet. Nothing is saved or exported.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::ids::lasting::{
    DesignKey, LastingId, ModelName, NameIds, NoLastingId, Requirement, renumbering_patterns, renumbering_placements,
};
use solidcraft_doc::naming;
use solidcraft_doc::persistent_name::EdgeName;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::identities::{Identities, IdentitiesParams, Identity, IdentityItem, IdentityKind, IdentityOrigin, WithoutIdentity};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "model.identities";
const CONTRACT: TypedContract<IdentitiesParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "List Lasting IDs", crate::checked!("model.identities", identities))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<Identities>)
    .params(
        "key: 26 characters of lowercase Crockford base32, the first 0 to 7 (the same key gives the same ids; the design saves none yet); \
         component?: id (0 the root; default all); kinds?: [product|version|placement|face|edge|frame|datum|dimension] (default all); \
         limit?, offset? (both lists) → items: [{id, origin: own, kind, component, object?, body?, name?, whole?}], without: [the same with reason \
         in place of id], items_total, without_total, truncated. An id is a UUID that stays the same from one export to the next, whatever is \
         renamed. whole is the id a split face had before it was split. A face or edge whose name is not certain to stay with it has a reason. \
         Read-only",
    )];

/// The entries found so far.
#[derive(Default)]
struct Found {
    items: Vec<Identity>,
    without: Vec<WithoutIdentity>,
}

impl Found {
    fn add(&mut self, item: IdentityItem, id: std::result::Result<LastingId, NoLastingId>) {
        match id {
            Ok(id) => self.items.push(Identity { id: id.to_string(), origin: IdentityOrigin::Own, item }),
            Err(reason) => self.without.push(WithoutIdentity { reason: reason.to_string(), item }),
        }
    }
}

/// An entry of `kind` with nothing but its component.
fn item(kind: IdentityKind, component: u64) -> IdentityItem {
    IdentityItem { kind, component, object: None, body: None, name: None, whole: None }
}

fn identities(s: &mut Session, p: &Value) -> Result<Value> {
    let request: IdentitiesParams = crate::schema::read(CMD, p)?;
    let key = ObjectId::decode(&request.key).ok_or_else(|| {
        bad(CMD, "`key` must be 26 characters of lowercase Crockford base32 (digits and letters without i, l, o and u), the first 0 to 7")
    })?;
    // A key that stands for a number, which every design could have.
    let key = DesignKey::new(key).map_err(|_| bad(CMD, "`key` must be a random id, not one that stands for a number"))?;
    if let Some(component) = request.component
        && component != 0
        && !s.doc.components.iter().any(|c| c.id == component)
    {
        return Err(bad(CMD, format!("no component {component}")));
    }
    let asked = |component: u64| request.component.is_none_or(|c| c == component);
    let wants = |kind: IdentityKind| request.kinds.as_ref().is_none_or(|kinds| kinds.contains(&kind));

    let mut found = Found::default();
    products(s, &key, &asked, &wants, &mut found);
    if wants(IdentityKind::Placement) {
        let renumbering = renumbering_placements(&s.doc);
        for o in s.doc.occurrences.iter().filter(|o| asked(o.component)) {
            let id = key.placement(ObjectId::numbered(o.id), &renumbering);
            found.add(IdentityItem { object: Some(o.id), name: Some(o.name.clone()), ..item(IdentityKind::Placement, o.component) }, id);
        }
    }
    if wants(IdentityKind::Face) || wants(IdentityKind::Edge) {
        faces_and_edges(s, &key, &asked, &wants, &mut found);
    }
    requirements(s, &key, &asked, &wants, &mut found);

    let (items_total, without_total) = (found.items.len(), found.without.len());
    let (offset, limit) = (request.offset.unwrap_or(0), request.limit.unwrap_or(usize::MAX));
    let reply = Identities {
        items: found.items.into_iter().skip(offset).take(limit).collect(),
        without: found.without.into_iter().skip(offset).take(limit).collect(),
        items_total,
        without_total,
        truncated: offset.saturating_add(limit) < items_total.max(without_total),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

/// The components as products, and their revisions. A linked component is the root of another
/// design, whose key is not this one's.
fn products(s: &Session, key: &DesignKey, asked: &dyn Fn(u64) -> bool, wants: &dyn Fn(IdentityKind) -> bool, found: &mut Found) {
    let root = std::iter::once((0, &s.doc.name, &s.doc.metadata));
    for (component, name, metadata) in root.chain(s.doc.components.iter().map(|c| (c.id, &c.name, &c.metadata))).filter(|(id, ..)| asked(*id)) {
        let id = ObjectId::numbered(component);
        let revision = metadata.revision().unwrap_or_default();
        for (kind, name, id) in
            [(IdentityKind::Product, name.as_str(), key.product(id)), (IdentityKind::Version, revision, key.version(id, revision))]
        {
            if wants(kind) {
                let id = if s.doc.links.contains_key(&component) { Err(NoLastingId::Linked) } else { Ok(id) };
                found.add(IdentityItem { name: Some(name.to_string()), ..item(kind, component) }, id);
            }
        }
    }
}

/// A face or edge as the rule reads it: its body, its name and whether that follows exact history.
struct Named {
    body: String,
    name: String,
    exact: bool,
}

/// The faces and edges of every component asked for, in all its bodies: the rule needs them
/// together, because a name that two bodies of a component share gives no id.
fn faces_and_edges(s: &Session, key: &DesignKey, asked: &dyn Fn(u64) -> bool, wants: &dyn Fn(IdentityKind) -> bool, found: &mut Found) {
    let state = s.model.state();
    let renumbering = renumbering_patterns(&s.doc);
    let mut components: BTreeMap<u64, (Vec<Named>, Vec<Named>)> = BTreeMap::new();
    for (body, component) in state.bodies.iter().zip(s.doc.model_body_components(&state)).filter(|(_, component)| asked(*component)) {
        let (faces, edges) = components.entry(component).or_default();
        let names = naming::face_names(body);
        let named = |name: &String, exact: bool| Named { body: body.name.clone(), name: name.clone(), exact };
        if wants(IdentityKind::Edge) {
            let guessed: BTreeSet<&str> =
                names.iter().enumerate().filter(|(i, _)| !naming::face_name_exact(body, *i)).map(|(_, name)| name.as_str()).collect();
            // An edge is as certain as the faces it is named after.
            let exact = |name: &str| EdgeName::parse(name).is_ok_and(|e| !e.faces.iter().any(|f| guessed.contains(f.to_string().as_str())));
            edges.extend(naming::edge_names(body).iter().map(|name| named(name, exact(name))));
        }
        if wants(IdentityKind::Face) {
            faces.extend(names.iter().enumerate().map(|(i, name)| named(name, naming::face_name_exact(body, i))));
        }
    }
    for (component, (faces, edges)) in components {
        let id = ObjectId::numbered(component);
        for (kind, list) in [(IdentityKind::Face, faces), (IdentityKind::Edge, edges)] {
            let names: Vec<ModelName<'_>> = list.iter().map(|n| ModelName { name: &n.name, exact: n.exact }).collect();
            let ids = if kind == IdentityKind::Face { key.faces(id, &names, &renumbering) } else { key.edges(id, &names, &renumbering) };
            for (Named { body, name, .. }, NameIds { own, whole }) in list.into_iter().zip(ids) {
                let whole = whole.map(|id| id.to_string());
                found.add(IdentityItem { body: Some(body), name: Some(name), whole, ..item(kind, component) }, own);
            }
        }
    }
}

/// The frames, datums and dimensions on the annotation planes.
fn requirements(s: &Session, key: &DesignKey, asked: &dyn Fn(u64) -> bool, wants: &dyn Fn(IdentityKind) -> bool, found: &mut Found) {
    for plane in s.doc.annotations.planes.iter().filter(|plane| asked(plane.component)) {
        let mut add = |kind, object, name: Option<&str>, requirement| {
            if wants(kind) {
                let item = IdentityItem { object: Some(object), name: name.map(str::to_string), ..item(kind, plane.component) };
                found.add(item, key.requirement(requirement));
            }
        };
        for frame in &plane.frames {
            add(IdentityKind::Frame, frame.id, None, Requirement::Frame(ObjectId::numbered(frame.id)));
        }
        for datum in &plane.datums {
            add(IdentityKind::Datum, datum.id, None, Requirement::Datum(ObjectId::numbered(datum.id)));
        }
        for constraint in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
            let requirement = Requirement::Dimension { plane: ObjectId::numbered(plane.id), constraint: &constraint.id };
            add(IdentityKind::Dimension, plane.id, Some(&constraint.id), requirement);
        }
    }
}
