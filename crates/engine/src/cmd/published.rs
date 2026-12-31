//! Published references (#44937): what a component offers to the assemblies it is placed in
//! (`published.create`), forwarded through a subassembly under its own name, and put on other
//! geometry (`published.remap`) without anything that uses it noticing. What they are and how a
//! joint follows one is in [`solidcraft_doc::joints::published`].

use serde_json::Value;
use solidcraft_doc::joints::published::{MAX_PUBLISHED, PublishedKind, PublishedRef, PublishedSource};
use solidcraft_doc::joints::{self, JointOrigin, Snap, frame_snap};
use solidcraft_doc::{Document, Mat, ModelState};

use super::joints::{component_of, occurrence_id, origin_param, own_geometry};
use super::{CommandSpec, component};
use crate::params::{bad, bool_, str_};
use crate::schema::joints::WorldFrame;
use crate::schema::published::{
    DeletePublishedParams, FollowedReference, ListPublishedParams, ListPublishedResult, PublishParams, PublishedResult, PublishedRow,
    ReferenceSource, RemapPublishedParams, RenamePublishedParams, ShowPublishedParams, ShownPublished,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Sel, Session};

const CREATE_CONTRACT: TypedContract<PublishParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<ListPublishedParams> = TypedContract::new();
const RENAME_CONTRACT: TypedContract<RenamePublishedParams> = TypedContract::new();
const DELETE_CONTRACT: TypedContract<DeletePublishedParams> = TypedContract::new();
const REMAP_CONTRACT: TypedContract<RemapPublishedParams> = TypedContract::new();
const SHOW_CONTRACT: TypedContract<ShowPublishedParams> = TypedContract::new();

/// The longest name, in characters, once surrounding spaces are cut.
const MAX_NAME_CHARS: usize = 128;
/// A z or x turned by more than this points the other way (degrees).
const REVERSED_DEG: f64 = 90.0;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("published.create", "Publish Reference", crate::checked!("published.create", create))
        .icon("joint_origin")
        .contract(&CREATE_CONTRACT)
        .output(output_schema_for::<PublishedResult>)
        .params(
            "component?: id|name (default: the one the origin is on); name?; kind?: frame|plane|axis|diameter (default frame); origin: as \
             joint.create's a, on the component's own geometry (a frame needs x, a named joint origin or geometry with a turn of its own; a \
             diameter needs a circle), or from: {occurrence, published} to forward a reference of a component placed directly in it → \
             published: its id, name, kind, component",
        ),
    CommandSpec::new("published.list", "List Published References", crate::checked!("published.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<ListPublishedResult>)
        .doc_only()
        .params(
            "component?: id|name, or occurrence?: id|name with path?; kind? → published: [{id, name, kind, component, component_name, source?: \
             {published, name, component, component_name, path, path_names}, frame? (in the world with occurrence), value?, unit?, error?, \
             used_by}]. Read-only",
        ),
    CommandSpec::new("published.rename", "Rename Published Reference", crate::checked!("published.rename", rename))
        .icon("rename")
        .contract(&RENAME_CONTRACT)
        .output(output_schema_for::<PublishedResult>)
        .params("published: id|name, name: the new one. What uses it keeps using it"),
    CommandSpec::new("published.delete", "Delete Published Reference", crate::checked!("published.delete", delete))
        .icon("delete")
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<PublishedResult>)
        .params("published: id|name. Refused while a joint or a forwarding reference uses it"),
    CommandSpec::new("published.remap", "Remap Published Reference", crate::checked!("published.remap", remap))
        .icon("joint_origin")
        .contract(&REMAP_CONTRACT)
        .output(output_schema_for::<PublishedResult>)
        .params(
            "published: id|name; origin or from: as published.create takes them, of the same kind; accept_reversed?: take a frame that points \
             the other way. The reference keeps its id, so what uses it follows → warnings: joints that can't be placed now",
        ),
    CommandSpec::new("published.show", "Show Published Reference", crate::checked!("published.show", show))
        .icon("select")
        .noundo()
        .contract(&SHOW_CONTRACT)
        .output(output_schema_for::<ShownPublished>)
        .params("published: id|name; occurrence?: id|name with path? → selects the geometry it is on; path, path_names: the placements down to it"),
];

pub(super) fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// The reference that `v` names, by id or by name, among those of `component` when one is given.
/// A name that several bear names none of them.
pub(super) fn find(doc: &Document, v: Option<&Value>, component: Option<u64>, cmd: &str) -> Result<PublishedRef> {
    let of = |r: &&PublishedRef| component.is_none_or(|c| r.component == c);
    let id = match v {
        Some(Value::Number(n)) => n.as_u64().ok_or_else(|| bad(cmd, "a published reference's id is a whole number"))?,
        Some(Value::String(name)) => {
            let named: Vec<&PublishedRef> = doc.assembly.published.iter().filter(of).filter(|r| r.name == *name).collect();
            match (named.as_slice(), name.parse::<u64>()) {
                ([one], _) => one.id,
                ([], Ok(id)) => id,
                ([], Err(_)) => return Err(bad(cmd, format!("no published reference `{name}`{}", owner(doc, component)))),
                (several, _) => {
                    let ids: Vec<String> = several.iter().map(|r| r.id.to_string()).collect();
                    return Err(bad(cmd, format!("several published references are called `{name}` (ids {}): give its id", ids.join(", "))));
                }
            }
        }
        _ => return Err(bad(cmd, "a published reference is given by its id or name")),
    };
    let found = doc.assembly.published_ref(id).map_err(|e| bad(cmd, e.to_string()))?;
    if !of(&found) {
        return Err(bad(cmd, format!("published reference `{}` is not one{}", found.name, owner(doc, component))));
    }
    Ok(found.clone())
}

fn owner(doc: &Document, component: Option<u64>) -> String {
    component.map(|c| format!(" of `{}`", component_name(doc, c))).unwrap_or_default()
}

pub(super) fn component_name(doc: &Document, component: u64) -> String {
    match doc.components.iter().find(|c| c.id == component) {
        Some(c) => c.name.clone(),
        None => "the design".into(),
    }
}

/// A joint's side on a published reference: `{published: id|name, occurrence?, path?}`.
pub(super) fn side(s: &Session, v: &Value, cmd: &str) -> Result<JointOrigin> {
    let (path, item) = placed(s, v, cmd)?;
    let (occurrence, inside) = joints::origin_anchor(&s.doc, &path);
    s.doc.on_published(&s.model.state(), occurrence, inside, item.id).map_err(|e| bad(cmd, e.to_string()))
}

/// The placement and the reference that `published`, `occurrence` and `path` give: without an
/// occurrence, the only placement of the component that publishes it. Empty for the design's own.
fn placed(s: &Session, v: &Value, cmd: &str) -> Result<(Vec<u64>, PublishedRef)> {
    let key = v.get("published");
    let last = v.get("path").and_then(Value::as_array).and_then(|ids| ids.last());
    if let Some(given) = v.get("occurrence").filter(|o| !o.is_null()).or(last) {
        let occurrence = occurrence_id(s, Some(given), cmd)?;
        let item = find(&s.doc, key, Some(component_of(s, occurrence)), cmd)?;
        let path = match occurrence {
            0 => Vec::new(),
            _ if v.get("path").is_some_and(|p| !p.is_null()) => component::occurrence_path(s, v, occurrence, cmd)?,
            _ => s.doc.occurrence_path(occurrence).ok_or_else(|| bad(cmd, "that occurrence is not in the design"))?,
        };
        return Ok((path, item));
    }
    let item = find(&s.doc, key, None, cmd)?;
    if item.component == 0 {
        return Ok((Vec::new(), item));
    }
    let mut places = s.doc.placements_as_designed().into_iter().filter(|(component, ..)| *component == item.component).map(|(_, path, _)| path);
    match (places.next(), places.next()) {
        (Some(path), None) => Ok((path, item)),
        (None, _) => Err(bad(cmd, format!("`{}`, which publishes `{}`, is not placed", component_name(&s.doc, item.component), item.name))),
        (Some(_), Some(_)) => Err(bad(
            cmd,
            format!(
                "`{}`, which publishes `{}`, is placed more than once: give `occurrence` or `path`",
                component_name(&s.doc, item.component),
                item.name
            ),
        )),
    }
}

fn frame_of(m: &Mat) -> WorldFrame {
    WorldFrame { origin: [m[3][0], m[3][1], m[3][2]], z: [m[2][0], m[2][1], m[2][2]], x: [m[0][0], m[0][1], m[0][2]] }
}

/// Where reference `id` of the component that `occurrence` places is, in that component's
/// coordinates.
pub(super) fn frame_on(doc: &Document, st: &ModelState, occurrence: u64, id: u64) -> solidcraft_doc::Result<Mat> {
    joints::resolve_origin(doc, st, &doc.published_geometry(occurrence, id)?)
}

pub(super) fn world_frame(m: &Mat) -> WorldFrame {
    frame_of(m)
}

/// The names of the placements `path`.
pub(super) fn names_on(doc: &Document, path: &[u64]) -> Vec<String> {
    let name = |id: &u64| doc.occurrences.iter().find(|o| o.id == *id).map_or_else(|| id.to_string(), |o| o.name.clone());
    path.iter().map(name).collect()
}

/// The reference that a joint's origin follows, for a reply about the joint.
pub(super) fn followed(doc: &Document, o: &JointOrigin) -> Option<FollowedReference> {
    let r = doc.assembly.published_ref(o.published?).ok()?;
    let path = doc.published_trace(r.component, r.id).map(|t| t.path).unwrap_or_default();
    Some(FollowedReference { id: r.id, name: r.name.clone(), kind: r.kind.into(), path_names: names_on(doc, &path) })
}

/// How far a frame moves (mm) and how far its z and its x turn (degrees) from `was` to `now`.
pub(super) fn frame_change(was: &Mat, now: &Mat) -> (f64, f64, f64) {
    // The kernel measures a frame's z: with the rows in another order, that is its x.
    let x_first = |m: &Mat| [m[1], m[2], m[0], m[3]];
    let (shift, z) = solidcraft_kernel::frame_z_deviation(was, now);
    let (_, x) = solidcraft_kernel::frame_z_deviation(&x_first(was), &x_first(now));
    (shift, z, x)
}

/// Which way a frame that changed from `was` to `now` points the other way: `z`, else a frame's
/// `x`. A plane's and an axis's x says nothing, and neither does a diameter's frame.
pub(super) fn reversed(kind: PublishedKind, was: &Mat, now: &Mat) -> Option<&'static str> {
    let (_, z, x) = frame_change(was, now);
    match kind {
        PublishedKind::Diameter => None,
        _ if z > REVERSED_DEG => Some("z"),
        PublishedKind::Frame if x > REVERSED_DEG => Some("x"),
        _ => None,
    }
}

/// The name a reference of `component` gets: the one given, or the kind and the first free number.
fn name_param(s: &Session, p: &Value, component: u64, kind: PublishedKind, cmd: &str) -> Result<String> {
    let taken = |n: &str| s.doc.assembly.published.iter().any(|r| r.component == component && r.name == n);
    let Some(given) = str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) else {
        let label = match kind {
            PublishedKind::Frame => "Frame",
            PublishedKind::Plane => "Plane",
            PublishedKind::Axis => "Axis",
            PublishedKind::Diameter => "Diameter",
        };
        return Ok((1..).map(|k| format!("{label}{k}")).find(|n| !taken(n)).unwrap_or_default());
    };
    if given.chars().count() > MAX_NAME_CHARS {
        return Err(bad(cmd, format!("`name` must be 1…{MAX_NAME_CHARS} characters")));
    }
    if taken(given) {
        return Err(bad(cmd, format!("`{}` already publishes a reference `{given}`", component_name(&s.doc, component))));
    }
    Ok(given.to_string())
}

/// The geometry `origin` gives as a reference of `kind`, and the component it is on.
fn geometry(s: &Session, v: &Value, kind: PublishedKind, cmd: &str) -> Result<(u64, Snap)> {
    let origin = origin_param(s, Some(v), cmd)?;
    own_geometry(&origin, cmd)?;
    let part = origin.part();
    let on = component_of(s, part);
    // Whether something says how the frame is turned about z: a face or a circle alone gets a turn
    // too, but one that nobody chose and that another part would not have.
    let named = v.as_str().is_some_and(|n| s.doc.assembly.origins.iter().any(|o| o.name == n));
    let turned = named || v.get("x").is_some_and(|x| !x.is_null()) || origin.snap.has_its_own_turn();
    let mut snap = origin.snap;
    // An origin plane or axis of the part itself stands still in the part: kept as the frame it
    // is, not through the placement it was picked on.
    if super::joints::datum_path(&mut snap).is_some_and(|path| path.last().copied().unwrap_or(0) == part) {
        snap = match (kind, joints::resolve_origin(&s.doc, &s.model.state(), &JointOrigin::new(part, snap.clone()))) {
            (_, Ok(m)) => frame_snap(&m),
            (_, Err(e)) => return Err(bad(cmd, e.to_string())),
        };
    }
    if let Some(why) = snap.not_the_components_own(on) {
        return Err(bad(cmd, format!("this can't be published: {why}")));
    }
    let fits = match kind {
        PublishedKind::Frame => turned,
        PublishedKind::Plane => {
            matches!(snap, Snap::FaceCenter { .. } | Snap::Plane { .. } | Snap::BetweenFaces { .. } | Snap::SketchPoint { .. } | Snap::Frame { .. })
        }
        PublishedKind::Axis => matches!(snap, Snap::CircleCenter { .. } | Snap::Axis { .. } | Snap::Frame { .. }),
        PublishedKind::Diameter => matches!(snap, Snap::CircleCenter { .. }),
    };
    if !fits {
        return Err(bad(
            cmd,
            match kind {
                PublishedKind::Frame => "a published frame needs a turn about z: give `x`, or a named joint origin",
                PublishedKind::Plane => "a published plane needs a planar face or a plane",
                PublishedKind::Axis => "a published axis needs a round face, a circle or an axis",
                PublishedKind::Diameter => "a published diameter needs a round face (`circle`)",
            },
        ));
    }
    Ok((on, snap))
}

/// Where a reference of `kind` comes from, as `origin` or `from` gives it, and the component that
/// would publish it: `component`, when one is given.
fn source(s: &Session, p: &Value, component: Option<u64>, kind: Option<PublishedKind>, cmd: &str) -> Result<(u64, PublishedKind, PublishedSource)> {
    let present = |k: &str| p.get(k).filter(|v| !v.is_null());
    match (present("origin"), present("from")) {
        (Some(v), None) => {
            let kind = kind.unwrap_or(PublishedKind::Frame);
            let (on, snap) = geometry(s, v, kind, cmd)?;
            let component = component.unwrap_or(on);
            if on != component {
                return Err(bad(
                    cmd,
                    format!(
                        "that geometry is in `{}`, not in `{}`: publish it there, then forward it with `from`",
                        component_name(&s.doc, on),
                        component_name(&s.doc, component)
                    ),
                ));
            }
            Ok((component, kind, PublishedSource::Geometry { snap }))
        }
        (None, Some(v)) => {
            let occurrence = occurrence_id(s, v.get("occurrence"), cmd)?;
            let placed = s
                .doc
                .occurrences
                .iter()
                .find(|o| o.id == occurrence)
                .ok_or_else(|| bad(cmd, "`from` needs an occurrence placed in the component"))?;
            let component = component.unwrap_or(placed.parent);
            if s.doc.published_ring(component).contains(&placed.component) {
                return Err(bad(
                    cmd,
                    format!("`{}` can't forward a reference of `{}`: that would go in a circle", component_name(&s.doc, component), placed.name),
                ));
            }
            if placed.parent != component {
                return Err(bad(
                    cmd,
                    format!(
                        "`{}` is not placed directly in `{}`: forward the reference in `{}` first",
                        placed.name,
                        component_name(&s.doc, component),
                        component_name(&s.doc, placed.parent)
                    ),
                ));
            }
            let item = find(&s.doc, v.get("published"), Some(placed.component), cmd)?;
            if let Some(kind) = kind.filter(|k| *k != item.kind) {
                return Err(bad(cmd, format!("published reference `{}` is {}, not {}", item.name, item.kind.with_article(), kind.with_article())));
            }
            Ok((component, item.kind, PublishedSource::Placement { occurrence, item: item.id }))
        }
        _ => Err(bad(cmd, "give either `origin` or `from`")),
    }
}

/// Refuses a reference that leads nowhere, and one that does not give what its kind says.
fn check(s: &Session, r: &PublishedRef, cmd: &str) -> Result<()> {
    s.doc.published_trace(r.component, r.id).map_err(|e| bad(cmd, e.to_string()))?;
    let Some(on) = placement_of(&s.doc, r.component) else { return Ok(()) };
    let st = s.model.state();
    frame_on(&s.doc, &st, on, r.id).map_err(|e| bad(cmd, e.to_string()))?;
    if r.kind == PublishedKind::Diameter {
        s.doc.published_diameter(&st, on, r.id).map_err(|e| bad(cmd, e.to_string()))?;
    }
    Ok(())
}

/// A placement of `component` to read its geometry at: any does, as a reference is in the
/// component's own coordinates. The design's own is 0.
fn placement_of(doc: &Document, component: u64) -> Option<u64> {
    if component == 0 { Some(0) } else { doc.occurrence_of(component).map(|o| o.id) }
}

fn result(cmd: &str, r: &PublishedRef, warnings: Vec<String>) -> Result<Value> {
    reply(
        cmd,
        PublishedResult { published: r.id, name: r.name.clone(), kind: r.kind.into(), component: r.component, warnings, param_warnings: Vec::new() },
    )
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "published.create";
    if s.doc.assembly.published.len() >= MAX_PUBLISHED {
        return Err(bad(cmd, format!("a design keeps at most {MAX_PUBLISHED} published references")));
    }
    let component = component_param(s, p, cmd)?;
    let kind =
        str_(p, "kind").map(|k| PublishedKind::parse(k).ok_or_else(|| bad(cmd, "`kind` must be frame, plane, axis or diameter"))).transpose()?;
    let (component, kind, source) = source(s, p, component, kind, cmd)?;
    let name = name_param(s, p, component, kind, cmd)?;
    let id = s.doc_mut().allocate_id()?;
    let made = PublishedRef { id, component, name, kind, source };
    s.doc_mut().assembly.published.push(made.clone());
    check(s, &made, cmd)?;
    result(cmd, &made, Vec::new())
}

fn component_param(s: &Session, p: &Value, cmd: &str) -> Result<Option<u64>> {
    match p.get("component").filter(|c| !c.is_null()) {
        None => Ok(None),
        Some(Value::Number(n)) if n.as_u64() == Some(0) => Ok(Some(0)),
        Some(_) => component::component(s, p, "component", cmd).map(Some),
    }
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "published.list";
    let doc = &s.doc;
    let st = s.model.state();
    let kind = str_(p, "kind").and_then(PublishedKind::parse);
    // The placement asked for, and where it stands.
    let place = match p.get("occurrence").filter(|o| !o.is_null()) {
        None => None,
        Some(o) => {
            let id = occurrence_id(s, Some(o), cmd)?;
            let world = match id {
                0 => solidcraft_doc::IDENTITY,
                _ if p.get("path").is_some_and(|x| !x.is_null()) => {
                    let path = component::occurrence_path(s, p, id, cmd)?;
                    doc.path_placement(&path).map(|(_, m)| m).ok_or_else(|| bad(cmd, "that occurrence path is not in the design"))?
                }
                _ => joints::occurrence_world(doc, id),
            };
            Some((id, world))
        }
    };
    let component = match place {
        Some((id, _)) => Some(component_of(s, id)),
        None => component_param(s, p, cmd)?,
    };
    let users = doc.all_published_users();
    let rows = doc.assembly.published.iter().filter(|r| component.is_none_or(|c| r.component == c) && kind.is_none_or(|k| r.kind == k)).map(|r| {
        let on = place.map(|(id, _)| id).or_else(|| placement_of(doc, r.component));
        let found = doc.published_trace(r.component, r.id);
        let source = found.as_ref().ok().map(|t| ReferenceSource {
            published: t.source.id,
            name: t.source.name.clone(),
            component: t.source.component,
            component_name: component_name(doc, t.source.component),
            path_names: names_on(doc, &t.path),
            path: t.path.clone(),
        });
        let frame = found.and_then(|_| match on {
            Some(on) => frame_on(doc, &st, on, r.id),
            None => Err(solidcraft_doc::DocError::Invalid("its component is not placed".into())),
        });
        let value = (r.kind == PublishedKind::Diameter).then(|| on.and_then(|on| doc.published_diameter(&st, on, r.id).ok())).flatten();
        let (frame, error) = match frame {
            Ok(m) => (Some(frame_of(&place.map_or(m, |(_, world)| solidcraft_doc::mat_mul(&world, &m)))), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let error = error.or_else(|| {
            (r.kind == PublishedKind::Diameter && value.is_none()).then(|| format!("published reference `{}`: its round face can't be found", r.name))
        });
        let mut used_by: Vec<String> = users.iter().filter(|u| u.chain.contains(&r.id)).map(|u| u.label()).collect();
        used_by.dedup();
        PublishedRow {
            id: r.id,
            name: r.name.clone(),
            kind: r.kind.into(),
            component: r.component,
            component_name: component_name(doc, r.component),
            source,
            frame,
            unit: value.map(|_| "mm"),
            value,
            error,
            used_by,
        }
    });
    reply(cmd, ListPublishedResult { published: rows.collect(), param_warnings: Vec::new() })
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "published.rename";
    let mut r = find(&s.doc, p.get("published"), None, cmd)?;
    let given =
        str_(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, format!("`name` must be 1…{MAX_NAME_CHARS} characters")))?;
    if given != r.name {
        r.name = name_param(s, p, r.component, r.kind, cmd)?;
        if let Some(kept) = s.doc_mut().assembly.published.iter_mut().find(|x| x.id == r.id) {
            kept.name.clone_from(&r.name);
        }
    }
    result(cmd, &r, Vec::new())
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "published.delete";
    let r = find(&s.doc, p.get("published"), None, cmd)?;
    let mut users: Vec<String> = s.doc.published_users(r.id).iter().map(|u| u.label()).collect();
    users.dedup();
    if !users.is_empty() {
        return Err(bad(cmd, format!("published reference `{}` is used by {}: remap it, or change what uses it first", r.name, users.join(", "))));
    }
    s.doc_mut().assembly.published.retain(|x| x.id != r.id);
    result(cmd, &r, Vec::new())
}

fn remap(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "published.remap";
    let mut r = find(&s.doc, p.get("published"), None, cmd)?;
    let (_, _, source) = source(s, p, Some(r.component), Some(r.kind), cmd)?;
    let on = placement_of(&s.doc, r.component);
    let was = on.and_then(|on| frame_on(&s.doc, &s.model.state(), on, r.id).ok());
    r.source = source;
    if let Some(kept) = s.doc_mut().assembly.published.iter_mut().find(|x| x.id == r.id) {
        *kept = r.clone();
    }
    check(s, &r, cmd)?;
    let now = on.and_then(|on| frame_on(&s.doc, &s.model.state(), on, r.id).ok());
    if bool_(p, "accept_reversed") != Some(true)
        && let (Some(was), Some(now)) = (was, now)
        && let Some(axis) = reversed(r.kind, &was, &now)
    {
        return Err(bad(cmd, reversed_message(&r.name, axis)));
    }
    let before = super::failing_joint_ids(s);
    super::joints::resolve(s);
    let warnings = super::newly_failing_joints(s, &before).into_iter().map(|j| format!("joint {}: {}", j.name, j.why)).collect();
    result(cmd, &r, warnings)
}

pub(super) fn reversed_message(name: &str, axis: &str) -> String {
    format!("published reference `{name}` would be reversed: its {axis} points the other way. Pick another, or give accept_reversed: true")
}

fn show(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "published.show";
    let (path, item) = placed(s, p, cmd)?;
    let frame = s.published_frame(&path, item.id)?;
    let (items, path) = s.published_source(&path, item.id)?;
    s.selection = items;
    reply(
        cmd,
        ShownPublished {
            published: item.id,
            name: item.name,
            kind: item.kind.into(),
            path_names: names_on(&s.doc, &path),
            path,
            frame: frame_of(&frame),
            selected: s.selection.len(),
            param_warnings: Vec::new(),
        },
    )
}

impl Session {
    /// Where published reference `id` stands in the world on the placement `path` (empty for the
    /// design's own), with parts moved and not captured yet where they show.
    pub fn published_frame(&self, path: &[u64], id: u64) -> Result<Mat> {
        let placed = self.placed_document();
        let on = path.last().copied().unwrap_or(0);
        let world = match path {
            [] => solidcraft_doc::IDENTITY,
            _ => placed.path_placement(path).map(|(_, m)| m).ok_or_else(|| bad("published", "that placement is not in the design"))?,
        };
        let r = placed.assembly.published_ref(id).map_err(|e| bad("published", e.to_string()))?;
        if r.component != component_of(self, on) {
            return Err(bad("published", format!("that placement does not publish `{}`", r.name)));
        }
        let own = frame_on(&placed, &self.model.state(), on, id).map_err(|e| bad("published", e.to_string()))?;
        Ok(solidcraft_doc::mat_mul(&world, &own))
    }

    /// Whether the placement `path` (empty for the design itself) is one of a component that
    /// publishes the reference `id`, wherever that reference leads.
    pub(crate) fn publishes(&self, path: &[u64], id: u64) -> bool {
        let on = if path.is_empty() { Some(0) } else { self.occurrence_placement(path).ok().map(|o| o.component) };
        self.doc.assembly.published_ref(id).is_ok_and(|r| Some(r.component) == on)
    }

    /// The geometry that published reference `id` comes from on the placement `path`: the faces it
    /// is on, or the placed part where it is on none, and the placements down to that part.
    pub fn published_source(&self, path: &[u64], id: u64) -> Result<(Vec<Sel>, Vec<u64>)> {
        let doc = &self.doc;
        let item = doc.assembly.published_ref(id).map_err(|e| bad("published", e.to_string()))?;
        let trace = doc.published_trace(item.component, id).map_err(|e| bad("published", e.to_string()))?;
        let frame = self.published_frame(path, id)?;
        let mut path = path.to_vec();
        path.extend(&trace.path);
        let mut items = faces_at(self, &path, trace.snap, &frame)?;
        if items.is_empty() && !path.is_empty() {
            items.push(Sel::Occurrence { path: path.clone() });
        }
        Ok((items, path))
    }
}

/// The faces a snap is on, on the bodies of the placement `path`, as the view selects them.
fn faces_at(s: &Session, path: &[u64], snap: &Snap, frame: &Mat) -> Result<Vec<Sel>> {
    let faces = snap.own_faces();
    if faces.is_empty() {
        return Ok(Vec::new());
    }
    let shown = s.world_state()?;
    let bodies = if path.is_empty() { None } else { Some(s.occurrence_bodies_shared(path, false)?) };
    let ours = |name: &String| match &bodies {
        Some(bodies) => bodies.contains(name),
        None => s.doc.body_components.get(name).is_none_or(|c| *c == 0),
    };
    let near = cad_values::Vec3::new(frame[3][0], frame[3][1], frame[3][2]);
    let mut out = Vec::new();
    for body in shown.bodies.iter().filter(|b| ours(&b.name)) {
        for face in &faces {
            if let Some((index, point)) = solidcraft_doc::naming::face_on_body(body, face, near) {
                out.push(Sel::Face { body: body.name.clone(), index, point });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "published_tests.rs"]
mod tests;
