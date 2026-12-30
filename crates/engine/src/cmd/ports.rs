//! `port.*` and `route.clip.*`: the connector ports and routing clips a design saves on its parts
//! (#32651), and what a route's anchor on one names. Each is kept as its part sees it, as a
//! route's anchors are, so it follows the part and says why when it can no longer be read.

use cad_geom::harness_drc::point_distance;
use serde_json::{Value, json};
use solidcraft_doc::joints::{JointOrigin, Snap, origin_anchor};
use solidcraft_doc::port_library::{CONNECTORS, connector};
use solidcraft_doc::ports::{AnchorOn, ClipKind, Port, RouteClip};
use solidcraft_doc::routes::{RouteAnchor, RouteBranch, RouteSource};
use solidcraft_doc::{Document, FeatureKind};

use crate::params::{bad, vec3};
use crate::schema::ports::{
    ClipFields, LibraryConnector, PortCreateParams, PortDeleteParams, PortDeleted, PortEditParams, PortFields, PortLibraryListed, PortLibraryParams,
    PortListed, PortMateParams, PortOrClipRef, PortPlaced, PortSaved, PortShown, RouteClipBodyParams, RouteClipCreateParams, RouteClipCreated,
    RouteClipDeleteParams, RouteClipDeleted, RouteClipEditParams, RouteClipEdited, RouteClipListed, RouteClipPlaced, RouteClipShown,
};
use crate::{Result, Session, Vec3};

use super::route_check::radius;
use super::routes::{Broken, Host, anchor_at, exact_anchor_path, occurrence_shown, placeless, saved_index, shown_direction};

pub(super) const CREATE_DOC: &str = "occurrence: id|name or occurrence path, point: [x,y,z] world point where the cable meets it, exit_dir: [x,y,z] world direction the cable \
     leaves in, kind: socket|plug|pin|pad|lug (or catalog: a `port.library` id, whose kind, pins, sizes and ratings it starts with; what the call gives itself wins, and null leaves a value out); name? (default: J and the \
     first number no port has); depth_mm? (how far behind `point` the mating plane lies), stub_length_mm?, pin_count?, pin_pitch_mm?, pin_row_dir?: [x,y,z], pad_normal?: [x,y,z], plating?, \
     mate_group?, current_rating_a?, voltage_rating_v?, max_wire_od_mm? → port (its id), name. Kept on the part in its own coordinates, as `route.create` keeps an anchor, so it follows the part. \
     A route's anchor names it as {port: id|name}. One undo step";
pub(super) const EDIT_DOC: &str = "port: id|name; any of `port.create`'s but catalog: what is left out stays, and null clears an optional value. occurrence? or point? attaches it again there, \
     what is not given staying where it is shown → port (unchanged), name. The routes on it follow, and an accepted installation of one that changes is cleared. One undo step";
pub(super) const DELETE_DOC: &str =
    "port: id|name → port (the deleted id). Refused while a route has an anchor on it, naming the route. One undo step";
pub(super) const LIST_DOC: &str = "→ ports: [{port, name, kind, placed?: {occurrence, path, at, exit_dir, pin_row_dir?, pad_normal?} (world, where the parts are shown), broken?: path|point|component|source, \
     depth_mm?, stub_length_mm?, pin_count?, pin_pitch_mm?, catalog?, plating?, mate_group?, current_rating_a?, voltage_rating_v?, max_wire_od_mm?, routes?: [{id, name}]}]. Read-only";
pub(super) const LIBRARY_DOC: &str = "kind?: socket|plug|pin|pad|lug, search?: words of its id, name or mate group → connectors: [{id, name, kind, depth_mm?, stub_length_mm, pin_count?, \
     pin_pitch_mm?, plating, mate_group, current_rating_a?, voltage_rating_v?, max_wire_od_mm}]: the connectors `port.create` takes as `catalog`. The sizes and ratings are nominal: check the datasheet. Read-only";
pub(super) const MATE_DOC: &str = "a: port id|name, b: port id|name, name? → as `joint.create`: a rigid joint that seats the two connectors, their `exit_dir`s opposed on one axis and \
     their mating planes (each `depth_mm` behind its port's point) together, their pin rows running the same way where both state one. A plug or pin goes into a socket and a lug or pin onto a pad; \
     two ports that both name a `mate_group` must name the same. The joint keeps the ports' places as they are now: after a port edit, delete it and mate them again. One undo step";
pub(super) const CLIP_CREATE_DOC: &str = "occurrence: id|name or occurrence path, point: [x,y,z] world middle of the bore, axis: [x,y,z] world direction a cable runs through it, \
     kind: p_clamp|printed_saddle|fir_tree|grommet|cable_tie, bore_id_mm; name? (default: CL_ and the first number no clip has), width_mm? (along the axis; default: the kind's usual), mount_normal?: [x,y,z] \
     (from the panel to the bore), catalog_c_mm? (bore's middle to the panel), is_strain_relief?, slides? (the cable slides through it instead of being held), body?: true (also its Clip feature, top assembly only) \
     → clip (its id), name, body?. Kept on the part in its own coordinates, so it follows the part. A route's anchor names it as {clip: id|name}. One undo step";
pub(super) const CLIP_EDIT_DOC: &str = "clip: id|name; any of `route.clip.create`'s but body: what is left out stays, and null puts mount_normal or catalog_c_mm back to the kind's own. occurrence? or point? attaches \
     it again there, what is not given staying where it is shown → clip (unchanged), name. Its body and the routes through it follow, and an accepted installation of a route that changes is cleared. One undo step";
pub(super) const CLIP_DELETE_DOC: &str = "clip: id|name → clip (the deleted id). Refused while a route has an anchor on it, naming the route. A Clip feature of it then fails until it is deleted too. One undo step";
pub(super) const CLIP_LIST_DOC: &str = "→ clips: [{clip, name, kind, placed?: {occurrence, path, at, axis, mount_normal?} (world, where the parts are shown), broken?: path|point|component|source, \
     bore_id_mm, width_mm, catalog_c_mm?, is_strain_relief, slides, features?: [the Clip features of its body], routes?: [{id, name}]}]. Read-only";
pub(super) const CLIP_BODY_DOC: &str = "clip: id|name; name?, body_name? (default: the clip's name) → the Clip feature: the clip's solid where its part is placed, built again as the part or the clip \
     moves. Top assembly only";

/// The index in the design's ports of the one `key` names (id or name).
pub(super) fn port_index(s: &Session, key: &Value, cmd: &str) -> Result<usize> {
    saved_index(key, "port", s.doc.ports.iter().map(|p| (p.id, p.name.as_str())), cmd)
}

/// The index in the design's clips of the one `key` names (id or name).
pub(super) fn clip_index(s: &Session, key: &Value, cmd: &str) -> Result<usize> {
    saved_index(key, "clip", s.doc.route_clips.iter().map(|c| (c.id, c.name.as_str())), cmd)
}

/// Where a port or clip sits: a point on a part, in the part's own frame.
#[derive(Clone)]
struct Seat {
    occurrence: Vec<u64>,
    component: u64,
    sources: Vec<RouteSource>,
    point: Vec3,
}

impl Seat {
    fn port(p: &Port) -> Self {
        Self { occurrence: p.occurrence.clone(), component: p.component, sources: p.sources.clone(), point: p.point }
    }

    fn clip(c: &RouteClip) -> Self {
        Self { occurrence: c.occurrence.clone(), component: c.component, sources: c.sources.clone(), point: c.point }
    }

    /// Where it is shown, or why it cannot be read.
    fn shown(&self, s: &Session) -> std::result::Result<Vec3, Broken> {
        let anchor = RouteAnchor {
            occurrence: self.occurrence.clone(),
            component: self.component,
            sources: self.sources.clone(),
            point: self.point,
            ..placeless()
        };
        anchor_at(s, &anchor, true)
    }
}

/// How a call's world directions are read on the part a port or clip is on now.
struct Turn {
    host: std::result::Result<Host, String>,
    /// The part it was on, whose directions are carried over; `None`: still the same.
    was_on: Option<Vec<u64>>,
}

impl Turn {
    /// The direction `given` names, or `kept` as it lies in the world, in the part's own frame.
    fn direction(&self, s: &Session, given: Option<[f64; 3]>, kept: Option<Vec3>, key: &str, cmd: &str) -> Result<Option<Vec3>> {
        let host = || self.host.as_ref().map_err(|why| bad(cmd, why.clone()));
        let what = format!("`{key}`");
        if let Some(given) = given {
            return host()?.local_direction(given, &what, cmd).map(Some);
        }
        let (Some(was_on), Some(kept)) = (&self.was_on, kept) else { return Ok(kept) };
        let world = shown_direction(s, was_on, kept).ok_or_else(|| bad(cmd, format!("give {what} too: the part it was on is gone")))?;
        host()?.local_direction(world.into(), &what, cmd).map(Some)
    }
}

/// Where the call puts something new.
fn seated(s: &Session, occurrence: Option<&Value>, point: Option<&Value>, what: &str, cmd: &str) -> Result<(Seat, Turn)> {
    let occurrence = occurrence.ok_or_else(|| bad(cmd, "`occurrence` must be an id, a name or an occurrence path"))?;
    let at = point.and_then(vec3).ok_or_else(|| bad(cmd, "`point` must be [x, y, z], a world point"))?;
    let host = Host::shown(s, exact_anchor_path(s, occurrence, cmd)?, cmd)?;
    let seat =
        Seat { point: host.local_point(at, cmd)?, component: host.component, sources: host.sources(s, what, cmd)?, occurrence: host.path.clone() };
    Ok((seat, Turn { host: Ok(host), was_on: None }))
}

/// Where the call leaves something that sat at `old`: attached again where it gives an
/// `occurrence` or a `point`, what it does not give staying where it is shown.
fn reseated(s: &Session, old: &Seat, occurrence: Option<&Value>, point: Option<&Value>, what: &str, cmd: &str) -> Result<(Seat, Turn)> {
    let shown = old.shown(s).map_err(|broken| format!("{what} is broken: {}; give its `occurrence` and `point` to attach it again", broken.word()));
    if occurrence.is_none() && point.is_none() {
        let host = shown.and_then(|_| Host::shown(s, old.occurrence.clone(), cmd).map_err(|e| e.to_string()));
        return Ok((old.clone(), Turn { host, was_on: None }));
    }
    let at = match point {
        Some(given) => vec3(given).ok_or_else(|| bad(cmd, "`point` must be [x, y, z], a world point"))?,
        None => shown.map_err(|why| bad(cmd, why))?,
    };
    let path = occurrence.map_or_else(|| Ok(old.occurrence.clone()), |given| exact_anchor_path(s, given, cmd))?;
    let was_on = (path != old.occurrence).then(|| old.occurrence.clone());
    let host = Host::shown(s, path, cmd)?;
    // The same place on the same part is kept to the bit, so an edit that changes nothing adds no
    // undo step.
    let kept = was_on.is_none() && point.is_none();
    let point = if kept { old.point } else { host.local_point(at, cmd)? };
    let seat = Seat { point, component: host.component, sources: host.sources(s, what, cmd)?, occurrence: host.path.clone() };
    Ok((seat, Turn { host: Ok(host), was_on }))
}

/// A direction `d` turned square to `axis`, which it must not run along. Both of unit length.
fn square(d: Vec3, axis: Vec3, what: &str, axis_name: &str, cmd: &str) -> Result<Vec3> {
    let (d, axis) = (<[f64; 3]>::from(d), <[f64; 3]>::from(axis));
    let apart = cad_geom::vector::length(cad_geom::vector::cross(d, axis));
    cad_geom::least_width::square_to(d, axis)
        .filter(|_| apart > 1e-6)
        .map(Vec3::from)
        .ok_or_else(|| bad(cmd, format!("`{what}` must not run along `{axis_name}`")))
}

/// The name a call gives, which none of the `others` has.
fn free_or_given<'a>(p: &Value, others: impl Iterator<Item = &'a str>, what: &str, cmd: &str) -> Result<Option<String>> {
    let name = super::given_name(p, cmd)?;
    match name.as_deref().filter(|name| others.into_iter().any(|other| other == *name)) {
        Some(taken) => Err(bad(cmd, format!("another {what} is named `{taken}`"))),
        None => Ok(name),
    }
}

/// Whether an anchor is where it was and lets the cable through as it did, to within the
/// roundoff of a direction read in the world and turned back into the part's own frame. An anchor
/// that only reads its clip's axis the other way has not moved.
fn stands_still(was: &RouteAnchor, now: &RouteAnchor) -> bool {
    let near = |a: Vec3, b: Vec3| point_distance(a, b) < 1e-9;
    let same_way = match (was.direction, now.direction) {
        (Some(a), Some(b)) => near(a, b),
        (a, b) => a == b,
    };
    same_way && near(was.point, now.point) && *now == RouteAnchor { point: now.point, direction: now.direction, on: now.on, ..was.clone() }
}

/// `edit` the design's ports or clips, and clear the accepted installation of each route whose
/// anchors that moves: it answered them as they were.
pub(super) fn change(s: &mut Session, edit: impl FnOnce(&mut Document)) {
    let accepted = |doc: &Document| -> Vec<_> {
        doc.cable_routes.iter().filter(|r| r.accepted.is_some()).map(|r| (r.id, doc.route_effective_anchors(r))).collect()
    };
    let before = accepted(&s.doc);
    let doc = s.doc_mut();
    edit(doc);
    let after = accepted(doc);
    for ((_, was), (id, now)) in before.into_iter().zip(after) {
        let still = was.zip(now).is_some_and(|(was, now)| was.len() == now.len() && was.iter().zip(&now).all(|(was, now)| stands_still(was, now)));
        if !still && let Some(route) = doc.cable_routes.iter_mut().find(|r| r.id == id) {
            route.accepted = None;
        }
    }
}

/// The routes with an anchor on `on`, as a reply names them.
fn routes_on(doc: &Document, on: AnchorOn) -> Vec<PortOrClipRef> {
    let named = |id| PortOrClipRef { id, name: doc.cable_route(id).map(|r| r.name.clone()).unwrap_or_default() };
    doc.routes_on(on).into_iter().map(named).collect()
}

/// Refuse to delete `what` while a route is on it.
fn unused(doc: &Document, on: AnchorOn, what: &str, cmd: &str) -> Result<()> {
    let routes = routes_on(doc, on);
    if routes.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = routes.iter().map(|r| format!("`{}`", r.name)).collect();
    let (noun, verb) = if names.len() == 1 { ("route", "has") } else { ("routes", "have") };
    Err(bad(
        cmd,
        format!(
            "cannot delete {what}: {noun} {} {verb} an anchor on it; re-route or delete {} first",
            names.join(", "),
            if names.len() == 1 { "it" } else { "them" }
        ),
    ))
}

/// A size or rating a call gives as `key`: 0 or more, or above 0 where `positive`.
fn amount(v: Option<f64>, key: &str, positive: bool, cmd: &str) -> Result<Option<f64>> {
    if positive || v != Some(0.0) { radius(v, cmd, format!("`{key}`")) } else { Ok(Some(0.0)) }
}

/// Text without the spaces round it; blank gives none.
fn text(v: Option<String>, key: &str, cmd: &str) -> Result<Option<String>> {
    let v = v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    match &v {
        Some(v) if v.chars().count() > 128 || v.chars().any(char::is_control) => {
            Err(bad(cmd, format!("`{key}` must be at most 128 characters, on one line")))
        }
        _ => Ok(v),
    }
}

/// `port` with what the call gives of it, its directions read by `turn`. `exit_dir` is asked for.
fn with_fields(s: &Session, mut port: Port, given: PortFields, turn: &Turn, cmd: &str) -> Result<Port> {
    let exit = turn.direction(s, given.exit_dir, Some(port.exit_dir), "exit_dir", cmd)?.unwrap_or(port.exit_dir);
    // One that stays as it was is not turned again: that would move its last digits.
    let turned = exit != port.exit_dir;
    port.exit_dir = exit;
    let across = |given: Option<Option<[f64; 3]>>, kept: Option<Vec3>, key: &str| -> Result<Option<Vec3>> {
        let new = match given {
            Some(None) => return Ok(None),
            Some(Some(given)) => turn.direction(s, Some(given), None, key, cmd)?,
            None => turn.direction(s, None, kept, key, cmd)?,
        };
        if new == kept && !turned {
            return Ok(kept);
        }
        new.map(|d| square(d, exit, key, "exit_dir", cmd)).transpose()
    };
    port.pin_row_dir = across(given.pin_row_dir, port.pin_row_dir, "pin_row_dir")?;
    port.pad_normal = across(given.pad_normal, port.pad_normal, "pad_normal")?;
    port.kind = given.kind.unwrap_or(port.kind);
    let size = |slot: &mut Option<f64>, given: Option<Option<f64>>, key: &str, positive: bool| -> Result<()> {
        if let Some(given) = given {
            *slot = amount(given, key, positive, cmd)?;
        }
        Ok(())
    };
    size(&mut port.depth_mm, given.depth_mm, "depth_mm", false)?;
    size(&mut port.stub_length_mm, given.stub_length_mm, "stub_length_mm", false)?;
    size(&mut port.pin_pitch_mm, given.pin_pitch_mm, "pin_pitch_mm", true)?;
    size(&mut port.current_rating_a, given.current_rating_a, "current_rating_a", true)?;
    size(&mut port.voltage_rating_v, given.voltage_rating_v, "voltage_rating_v", true)?;
    size(&mut port.max_wire_od_mm, given.max_wire_od_mm, "max_wire_od_mm", true)?;
    if let Some(count) = given.pin_count {
        if count.is_some_and(|n| !(1..=1000).contains(&n)) {
            return Err(bad(cmd, "`pin_count` must be 1 to 1000"));
        }
        port.pin_count = count;
    }
    if let Some(plating) = given.plating {
        port.plating = text(plating, "plating", cmd)?;
    }
    if let Some(group) = given.mate_group {
        port.mate_group = text(group, "mate_group", cmd)?;
    }
    Ok(port)
}

pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "port.create";
    let params: PortCreateParams = crate::schema::read(cmd, p)?;
    let fields = params.fields;
    let catalog = text(params.catalog, "catalog", cmd)?;
    let preset = catalog
        .map(|id| connector(&id).ok_or_else(|| bad(cmd, format!("no connector `{id}` in the library: `port.library` lists them"))))
        .transpose()?;
    let kind = fields.kind.or(preset.map(|c| c.kind)).ok_or_else(|| bad(cmd, "`kind` must be socket, plug, pin, pad or lug, or give a `catalog`"))?;
    let given_exit = fields.exit_dir.ok_or_else(|| bad(cmd, "`exit_dir` must be [x, y, z], the world direction the cable leaves in"))?;
    let name = free_or_given(p, s.doc.ports.iter().map(|p| p.name.as_str()), "port", cmd)?;
    let (seat, turn) = seated(s, fields.occurrence.as_ref(), fields.point.as_ref(), "the port", cmd)?;
    let exit_dir = turn.direction(s, Some(given_exit), None, "exit_dir", cmd)?.unwrap_or(Vec3::Z);
    let blank = Port {
        id: 0,
        name: name.unwrap_or_else(|| super::free_name("J", s.doc.ports.iter().map(|p| p.name.as_str()))),
        occurrence: seat.occurrence,
        component: seat.component,
        sources: seat.sources,
        point: seat.point,
        exit_dir,
        kind,
        depth_mm: preset.and_then(|c| c.depth_mm),
        stub_length_mm: preset.map(|c| c.stub_length_mm),
        pin_count: preset.and_then(|c| c.pin_count),
        pin_pitch_mm: preset.and_then(|c| c.pin_pitch_mm),
        pin_row_dir: None,
        pad_normal: None,
        catalog_id: preset.map(|c| c.id.to_string()),
        plating: preset.map(|c| c.plating.to_string()),
        mate_group: preset.map(|c| c.mate_group.to_string()),
        current_rating_a: preset.and_then(|c| c.current_rating_a),
        voltage_rating_v: preset.and_then(|c| c.voltage_rating_v),
        max_wire_od_mm: preset.map(|c| c.max_wire_od_mm),
    };
    let mut port = with_fields(s, blank, fields, &turn, cmd)?;
    port.id = s.doc_mut().allocate_id()?;
    let reply = PortSaved { port: port.id, name: port.name.clone(), param_warnings: Vec::new() };
    s.doc_mut().ports.push(port);
    super::typed_reply(cmd, reply)
}

pub(super) fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "port.edit";
    let params: PortEditParams = crate::schema::read(cmd, p)?;
    let key = params.port.ok_or_else(|| bad(cmd, "`port` must be an id or a name"))?;
    let index = port_index(s, &key, cmd)?;
    let old = &s.doc.ports[index];
    let others = s.doc.ports.iter().filter(|p| p.id != old.id).map(|p| p.name.as_str());
    let name = free_or_given(p, others, "port", cmd)?.unwrap_or_else(|| old.name.clone());
    let fields = params.fields;
    let what = format!("port `{}`", old.name);
    let (seat, turn) = reseated(s, &Seat::port(old), fields.occurrence.as_ref(), fields.point.as_ref(), &what, cmd)?;
    let moved = Port { name, occurrence: seat.occurrence, component: seat.component, sources: seat.sources, point: seat.point, ..old.clone() };
    let port = with_fields(s, moved, fields, &turn, cmd)?;
    let reply = PortSaved { port: port.id, name: port.name.clone(), param_warnings: Vec::new() };
    if port != *old {
        change(s, |doc| doc.ports[index] = port);
    }
    super::typed_reply(cmd, reply)
}

pub(super) fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "port.delete";
    let params: PortDeleteParams = crate::schema::read(cmd, p)?;
    let key = params.port.ok_or_else(|| bad(cmd, "`port` must be an id or a name"))?;
    let index = port_index(s, &key, cmd)?;
    let port = &s.doc.ports[index];
    let id = port.id;
    unused(&s.doc, AnchorOn::Port(id), &format!("port `{}`", port.name), cmd)?;
    s.doc_mut().ports.remove(index);
    super::typed_reply(cmd, PortDeleted { port: id, param_warnings: Vec::new() })
}

pub(super) fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let shown = |port: &Port| {
        let direction = |d: Vec3| shown_direction(s, &port.occurrence, d).map(<[f64; 3]>::from);
        let at = Seat::port(port).shown(s);
        let broken = at.as_ref().err().map(Broken::reason);
        let placed = at.ok().zip(direction(port.exit_dir)).map(|(at, exit_dir)| PortPlaced {
            occurrence: occurrence_shown(&s.doc, &port.occurrence),
            path: port.occurrence.clone(),
            at: at.into(),
            exit_dir,
            pin_row_dir: port.pin_row_dir.and_then(direction),
            pad_normal: port.pad_normal.and_then(direction),
        });
        PortShown {
            port: port.id,
            name: port.name.clone(),
            kind: port.kind,
            placed,
            broken,
            depth_mm: port.depth_mm,
            stub_length_mm: port.stub_length_mm,
            pin_count: port.pin_count,
            pin_pitch_mm: port.pin_pitch_mm,
            catalog: port.catalog_id.clone(),
            plating: port.plating.clone(),
            mate_group: port.mate_group.clone(),
            current_rating_a: port.current_rating_a,
            voltage_rating_v: port.voltage_rating_v,
            max_wire_od_mm: port.max_wire_od_mm,
            routes: routes_on(&s.doc, AnchorOn::Port(port.id)),
        }
    };
    let ports = s.doc.ports.iter().map(shown).collect();
    super::typed_reply("port.list", PortListed { ports, param_warnings: Vec::new() })
}

pub(super) fn library(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "port.library";
    let params: PortLibraryParams = crate::schema::read(cmd, p)?;
    let search = params.search.unwrap_or_default().to_lowercase();
    let connectors = CONNECTORS
        .iter()
        .filter(|c| params.kind.is_none_or(|kind| kind == c.kind))
        .filter(|c| {
            let said = format!("{} {} {}", c.id, c.name, c.mate_group).to_lowercase();
            search.split_whitespace().all(|word| said.contains(word))
        })
        .map(|c| LibraryConnector {
            id: c.id.to_string(),
            name: c.name.to_string(),
            kind: c.kind,
            depth_mm: c.depth_mm,
            stub_length_mm: c.stub_length_mm,
            pin_count: c.pin_count,
            pin_pitch_mm: c.pin_pitch_mm,
            plating: c.plating.to_string(),
            mate_group: c.mate_group.to_string(),
            current_rating_a: c.current_rating_a,
            voltage_rating_v: c.voltage_rating_v,
            max_wire_od_mm: c.max_wire_od_mm,
        })
        .collect();
    super::typed_reply(cmd, PortLibraryListed { connectors, param_warnings: Vec::new() })
}

pub(super) fn mate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "port.mate";
    let params: PortMateParams = crate::schema::read(cmd, p)?;
    let port = |key: Option<Value>, which: &str| -> Result<&Port> {
        let key = key.ok_or_else(|| bad(cmd, format!("`{which}` must be a port's id or name")))?;
        let port = &s.doc.ports[port_index(s, &key, cmd)?];
        Seat::port(port).shown(s).map_err(|broken| bad(cmd, format!("port `{}` is broken: {}", port.name, broken.word())))?;
        Ok(port)
    };
    let (a, b) = (port(params.a, "a")?, port(params.b, "b")?);
    if a.id == b.id {
        return Err(bad(cmd, format!("`a` and `b` are both port `{}`: give two ports", a.name)));
    }
    if !a.kind.mates_with(b.kind) {
        return Err(bad(
            cmd,
            format!(
                "port `{}` is a {} and `{}` a {}, which do not mate: a plug or a pin goes into a socket, and a lug or a pin onto a pad",
                a.name,
                a.kind.word(),
                b.name,
                b.kind.word()
            ),
        ));
    }
    if let (Some(ga), Some(gb)) = (&a.mate_group, &b.mate_group)
        && ga != gb
    {
        return Err(bad(cmd, format!("port `{}` mates in `{ga}` and `{}` in `{gb}`, which do not go together", a.name, b.name)));
    }
    let origin = |port: &Port| {
        let (occurrence, inside) = origin_anchor(&s.doc, &port.occurrence);
        JointOrigin { occurrence, inside, snap: Snap::Frame { origin: port.point, z: port.exit_dir, x: port.pin_row_dir } }
    };
    let (on_a, on_b) = (origin(a), origin(b));
    // Each mating plane is its depth behind its point, against its exit: b's point ends up that far
    // behind a's.
    let offset = -(a.depth_mm.unwrap_or(0.0) + b.depth_mm.unwrap_or(0.0));
    let rows_agree = a.pin_row_dir.is_some() && b.pin_row_dir.is_some();
    super::super::joints::seat(s, &json!({"name": params.name}), on_a, on_b, offset, rows_agree, cmd)
}

/// Whether a `route.clip.create` adds its Clip feature too.
pub(super) fn makes_body(p: &Value) -> bool {
    p.get("body").and_then(Value::as_bool).unwrap_or(false)
}

/// `clip` with what the call gives of it, its directions read by `turn`, checked to be one that
/// can be built.
fn clip_with_fields(s: &Session, mut clip: RouteClip, given: ClipFields, turn: &Turn, cmd: &str) -> Result<RouteClip> {
    let was = clip.kind;
    clip.kind = given.kind.unwrap_or(was);
    let panelled = [("mount_normal", matches!(given.mount_normal, Some(Some(_)))), ("catalog_c_mm", matches!(given.catalog_c_mm, Some(Some(_))))];
    if clip.kind == ClipKind::Grommet {
        if let Some((key, _)) = panelled.iter().find(|(_, given)| *given) {
            return Err(bad(cmd, format!("a grommet sits in the panel's hole, round its bore: leave `{key}` out")));
        }
        (clip.mount_normal, clip.catalog_c_mm) = (None, None);
    }
    let axis = turn.direction(s, given.axis, Some(clip.axis), "axis", cmd)?.unwrap_or(clip.axis);
    let turned = axis != clip.axis;
    clip.axis = axis;
    let mount = match given.mount_normal {
        Some(None) => None,
        Some(Some(given)) => turn.direction(s, Some(given), None, "mount_normal", cmd)?,
        None => turn.direction(s, None, clip.mount_normal, "mount_normal", cmd)?,
    };
    if mount != clip.mount_normal || turned {
        clip.mount_normal = mount.map(|d| square(d, axis, "mount_normal", "axis", cmd)).transpose()?;
    }
    clip.bore_id_mm = given.bore_id_mm.unwrap_or(clip.bore_id_mm);
    clip.width_mm = given.width_mm.unwrap_or(clip.width_mm);
    if let Some(c) = given.catalog_c_mm {
        clip.catalog_c_mm = c;
    }
    clip.is_strain_relief = given.is_strain_relief.unwrap_or(clip.is_strain_relief);
    clip.slides = given.slides.unwrap_or(clip.slides);
    clip.spec().shape(clip.point, clip.axis, clip.mount_normal).map_err(|refused| bad(cmd, solidcraft_doc::clip_refused_why(refused)))?;
    Ok(clip)
}

pub(super) fn create_clip(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.clip.create";
    let params: RouteClipCreateParams = crate::schema::read(cmd, p)?;
    let fields = params.fields;
    let kind = fields.kind.ok_or_else(|| bad(cmd, "`kind` must be p_clamp, printed_saddle, fir_tree, grommet or cable_tie"))?;
    let bore_id_mm = fields.bore_id_mm.ok_or_else(|| bad(cmd, "`bore_id_mm` must be the bore's diameter in mm"))?;
    let given_axis = fields.axis.ok_or_else(|| bad(cmd, "`axis` must be [x, y, z], the world direction a cable runs through it"))?;
    if params.body {
        in_top_assembly(s, cmd)?;
    }
    let name = free_or_given(p, s.doc.route_clips.iter().map(|c| c.name.as_str()), "clip", cmd)?;
    let (seat, turn) = seated(s, fields.occurrence.as_ref(), fields.point.as_ref(), "the clip", cmd)?;
    let axis = turn.direction(s, Some(given_axis), None, "axis", cmd)?.unwrap_or(Vec3::Z);
    let blank = RouteClip {
        id: 0,
        name: name.unwrap_or_else(|| super::free_name("CL_", s.doc.route_clips.iter().map(|c| c.name.as_str()))),
        occurrence: seat.occurrence,
        component: seat.component,
        sources: seat.sources,
        point: seat.point,
        axis,
        mount_normal: None,
        kind,
        bore_id_mm,
        width_mm: kind.shape().usual_width(),
        catalog_c_mm: None,
        is_strain_relief: false,
        slides: false,
    };
    let mut clip = clip_with_fields(s, blank, fields, &turn, cmd)?;
    clip.id = s.doc_mut().allocate_id()?;
    let (id, name) = (clip.id, clip.name.clone());
    s.doc_mut().route_clips.push(clip);
    let body = if params.body { Some(add_body(s, id, &json!({"name": name, "body_name": name}))?) } else { None };
    super::typed_reply(cmd, RouteClipCreated { clip: id, name, body, param_warnings: Vec::new() })
}

pub(super) fn edit_clip(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.clip.edit";
    let params: RouteClipEditParams = crate::schema::read(cmd, p)?;
    let key = params.clip.ok_or_else(|| bad(cmd, "`clip` must be an id or a name"))?;
    let index = clip_index(s, &key, cmd)?;
    let old = &s.doc.route_clips[index];
    let others = s.doc.route_clips.iter().filter(|c| c.id != old.id).map(|c| c.name.as_str());
    let name = free_or_given(p, others, "clip", cmd)?.unwrap_or_else(|| old.name.clone());
    let fields = params.fields;
    let what = format!("clip `{}`", old.name);
    let (seat, turn) = reseated(s, &Seat::clip(old), fields.occurrence.as_ref(), fields.point.as_ref(), &what, cmd)?;
    let moved = RouteClip { name, occurrence: seat.occurrence, component: seat.component, sources: seat.sources, point: seat.point, ..old.clone() };
    let clip = clip_with_fields(s, moved, fields, &turn, cmd)?;
    if clip.slides && !old.slides {
        holds_no_branch(&s.doc, old, cmd)?;
    }
    // A route keeps running through it the way it did, whichever way the new axis is written.
    let world = |c: &RouteClip| shown_direction(s, &c.occurrence, c.axis).map(<[f64; 3]>::from);
    let turned_round = world(old).zip(world(&clip)).is_some_and(|(old, new)| cad_geom::vector::dot(old, new) < 0.0);
    let id = clip.id;
    let reply = RouteClipEdited { clip: id, name: clip.name.clone(), param_warnings: Vec::new() };
    if clip != *old {
        change(s, |doc| {
            doc.route_clips[index] = clip;
            if turned_round {
                for anchor in doc.cable_routes.iter_mut().flat_map(|r| &mut r.anchors) {
                    if let Some(AnchorOn::Clip { id: on, reversed }) = &mut anchor.on
                        && *on == id
                    {
                        *reversed = !*reversed;
                    }
                }
            }
        });
    }
    super::typed_reply(cmd, reply)
}

/// Refuse to let the cable slide through `clip` where a branch starts in it: the split would be
/// no fixed place on the cable.
fn holds_no_branch(doc: &Document, clip: &RouteClip, cmd: &str) -> Result<()> {
    let starts_here =
        |from: RouteBranch| doc.route_split_anchor(from).is_some_and(|split| matches!(split.on, Some(AnchorOn::Clip { id, .. }) if id == clip.id));
    match doc.cable_routes.iter().find(|r| r.from.is_some_and(starts_here)) {
        None => Ok(()),
        Some(branch) => Err(bad(
            cmd,
            format!(
                "route `{}` branches off in clip `{}`, so the clip must hold the cable: leave `slides` out, or start the branch elsewhere first",
                branch.name, clip.name
            ),
        )),
    }
}

pub(super) fn delete_clip(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.clip.delete";
    let params: RouteClipDeleteParams = crate::schema::read(cmd, p)?;
    let key = params.clip.ok_or_else(|| bad(cmd, "`clip` must be an id or a name"))?;
    let index = clip_index(s, &key, cmd)?;
    let clip = &s.doc.route_clips[index];
    let id = clip.id;
    unused(&s.doc, AnchorOn::Clip { id, reversed: false }, &format!("clip `{}`", clip.name), cmd)?;
    s.doc_mut().route_clips.remove(index);
    super::typed_reply(cmd, RouteClipDeleted { clip: id, param_warnings: Vec::new() })
}

pub(super) fn list_clips(s: &mut Session, _p: &Value) -> Result<Value> {
    let shown = |clip: &RouteClip| {
        let direction = |d: Vec3| shown_direction(s, &clip.occurrence, d).map(<[f64; 3]>::from);
        let at = Seat::clip(clip).shown(s);
        let broken = at.as_ref().err().map(Broken::reason);
        let placed = at.ok().zip(direction(clip.axis)).map(|(at, axis)| RouteClipPlaced {
            occurrence: occurrence_shown(&s.doc, &clip.occurrence),
            path: clip.occurrence.clone(),
            at: at.into(),
            axis,
            mount_normal: clip.mount_normal.and_then(direction),
        });
        let builds = |kind: &FeatureKind| matches!(kind, FeatureKind::RouteClip { clip: of } if *of == clip.id);
        RouteClipShown {
            clip: clip.id,
            name: clip.name.clone(),
            kind: clip.kind,
            placed,
            broken,
            bore_id_mm: clip.bore_id_mm,
            width_mm: clip.width_mm,
            catalog_c_mm: clip.catalog_c_mm,
            is_strain_relief: clip.is_strain_relief,
            slides: clip.slides,
            features: s.doc.features.iter().filter(|f| builds(&f.kind)).map(|f| f.id).collect(),
            routes: routes_on(&s.doc, AnchorOn::Clip { id: clip.id, reversed: false }),
        }
    };
    let clips = s.doc.route_clips.iter().map(shown).collect();
    super::typed_reply("route.clip.list", RouteClipListed { clips, param_warnings: Vec::new() })
}

fn in_top_assembly(s: &Session, cmd: &str) -> Result<()> {
    if s.active_component == 0 { Ok(()) } else { Err(bad(cmd, "a clip's body is made in the top assembly: activate it first")) }
}

/// The Clip feature of clip `clip`, with the names `p` gives it.
fn add_body(s: &mut Session, clip: u64, p: &Value) -> Result<Value> {
    super::super::features::add_feature(s, p, FeatureKind::RouteClip { clip })
}

/// `route.clip.body`: a Clip feature for a saved clip, in the top assembly's timeline.
pub(super) fn body_of_clip(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.clip.body";
    let params: RouteClipBodyParams = crate::schema::read(cmd, p)?;
    let key = params.clip.ok_or_else(|| bad(cmd, "`clip` must be an id or a name"))?;
    let index = clip_index(s, &key, cmd)?;
    in_top_assembly(s, cmd)?;
    let clip = &s.doc.route_clips[index];
    let mut p = p.clone();
    if let Some(p) = p.as_object_mut()
        && params.common.body_name.is_none()
        && params.common.body_names.is_none()
    {
        p.insert("body_name".into(), json!(clip.name));
    }
    add_body(s, clip.id, &p)
}
