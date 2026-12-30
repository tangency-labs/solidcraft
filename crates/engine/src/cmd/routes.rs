//! `route.create`, `route.list`, `route.edit` and `route.delete`: the design's saved cable
//! routes (part of #3719). A route's anchors are kept as the parts they sit on see them —
//! the exact instance path, the component it expects at the leaf, the point in that
//! component's own frame, and the linked sources the anchor was made against — so a part
//! deleted, suppressed, reparented or replaced leaves the anchor broken, named by its
//! index, and the route is never silently shortened or re-bound to another copy.

use std::cell::OnceCell;
use std::collections::HashMap;

use cad_geom::Aabb3;
use serde_json::{Value, json};
use solidcraft_doc::ports::AnchorOn;
use solidcraft_doc::routes::{
    AcceptedInstallation, AcceptedSpan, BranchStart, CableRoute, RouteAnchor, RouteBranch, RouteCurve, RouteLay, RouteSection, RouteSheath,
    RouteSource, RouteWire, SheathKind,
};
use solidcraft_feature_route::Sharp;
use solidcraft_geom::Vec3Geom;

use crate::params::{bad, unique_reference, vec3};
use crate::schema::ports::PortOrClipRef;
use crate::schema::route_check::{RouteAnchorOn, RouteAnchorParam};
use crate::schema::routes::{
    RouteAcceptParams, RouteAccepted, RouteAcceptedListed, RouteAnchorBroken, RouteAnchorShown, RouteBodyParams, RouteBranchListed, RouteBranchParam,
    RouteCreateParams, RouteCreated, RouteCurveParam, RouteDeleteParams, RouteDeleted, RouteEditParams, RouteEdited, RouteLayParam, RouteListed,
    RouteSectionParam, RouteSheathKindParam, RouteSheathParam, RouteShown, RouteWireParam,
};
use crate::{Result, Session, Vec3};

use super::route_check::{Bends, anchor_count, radius};

pub(super) const CREATE_DOC: &str = "anchors: [{occurrence: id|name or occurrence path, point: [x,y,z] world point on it, \
     radius?: mm, round?: true}…], or on a saved connector or clip {port: id|name} or {clip: id|name} in place of `occurrence` and `point` (2…64, or 1…63 after the split when `from` is given, in order along the route, as `route.check` takes them); \
     from?: {route: id|name, anchor: index} (start this route as a branch from an existing route's anchor: anchor 0 follows that parent anchor whenever the parent or assembly moves; not one that is `round` or `slides`); \
     name? (default: Route and the first number no route has); od?: the cable's outside diameter (mm, above 0) → route (its id), name, anchors. Each anchor is \
     resolved to the part as shown and kept in that part's local coordinates. A component name must select one placement. If an \
     occurrence has several parent placements, give the full occurrence path. A rounded corner needs its own `radius`. An anchor on a port or clip follows it as it is moved or edited, and is not `round`: with lengths, the cable \
     leaves a port at the route's start along its `exit_dir` and arrives against it at the route's end, and runs through a clip along its axis, sliding where the clip `slides`, \
     unless the anchor gives its own `direction`. A part under a linked source also keeps the source's \
     fingerprint, so a re-sourced link breaks the anchor instead of silently moving the point. A cable of a set length: lengths?: [mm, one a span] or cut_length?: mm (shared out over the spans as laid at the pose shown), with each anchor's direction?: [x,y,z] (the cable's world direction there, which turns with the part) and slides?: true (a ring or guide, not a tie; corners only); `route.check` then solves the shape the cable takes. A route with lengths passes through every anchor: `round` is refused with them. A flat cable (ribbon): section?: {kind: ribbon, width, thickness} (mm; no `od`, no \
     lengths), with each anchor's normal?: [x,y,z] (the ribbon's face normal there, world, turning with the part): its face is held \
     at those anchors and along each rounded corner (flat around the bend without a normal), and twists evenly between them. \
     One undo step";

pub(super) const LIST_DOC: &str = "→ routes: [{route, name, od?, section?, from?, branches?, segment_length_mm?, conductor_length_mm?, anchors: [{state: at, anchor, occurrence: name, path, at: [x,y,z] world, radius?, round, direction?, slides, normal?, port?: {id, name}, clip?: {id, name}} | \
     {state: broken, anchor, reason: path|point|component|source|parent|port|clip, port?, clip?}]}]: every saved route, each anchor where it sits now or why it \
     cannot be read, plus breakout parent/child links and per-branch and end-to-end conductor lengths. Use `path` as `occurrence` and `at` as `point` when reusing a listed anchor, or its `port` or `clip` id to stay on it. Read-only";

pub(super) const EDIT_DOC: &str = "route: id|name; anchors?: [{occurrence, point, radius?, round?} | {port} | {clip}…] (replace them all, \
     `route.create`'s form); from? ({route, anchor} to branch from a parent anchor, null to detach; omit to keep); a branch of this route stays with the place it starts from as anchors are added, taken out or reordered, and goes with that anchor when it is moved; an edit that takes it out, or makes it `round` or `slides`, is refused; name?; od? (null clears the diameter; omit to keep it); lengths? (null clears them; omit to keep \
     them) or cut_length? (shared out over the spans as laid at the pose shown); section? (null clears it; omit to keep it) → \
     route (unchanged), name. One undo step";

pub(super) const BODY_DOC: &str = "route: id|name (a route with its od, or a ribbon section); name?, body_name? → the Cable \
feature: the route's cable swept where the parts are placed, rebuilt as joints move them. A route with lengths lays the shape \
route.check solves; one without, its anchors with their rounded corners; corner_radius? (mm, a route without lengths) also \
rounds every corner it leaves sharp, for the body only, smaller where that does not fit (named in the warning). A ribbon \
sweeps its rectangle, its face turned as its anchors hold it. Top assembly only";
pub(super) const DELETE_DOC: &str = "route: id|name → route (the deleted id). One undo step";
pub(super) const ACCEPT_DOC: &str = "route: id|name (a route with its lengths) → route, name, spans, length_mm: the cable's \
solved shape where the parts are placed now, kept on the route as the installation the user accepted. Route Check's pose chain \
and the Cable body's rebuild are seeded from it, so a cable with two mirror shapes follows the installed side instead of \
whichever side a cold solve lands on; Route Check's reply says which it did (shape.followed_accepted). Editing the route's \
anchors or lengths clears the acceptance. One undo step";

/// Why a saved anchor cannot be read.
pub(super) enum Broken {
    /// The occurrence path no longer resolves.
    Path,
    /// The stored point or its world transform is not finite.
    Point,
    /// The path now places a different component than the anchor was made on.
    Component,
    /// The linked source under the anchor changed.
    Source,
    /// The connector port it sits on is not in the design.
    Port,
    /// The routing clip it runs through is not in the design.
    Clip,
}

impl Broken {
    pub(super) fn word(&self) -> &'static str {
        match self {
            Broken::Path => "its occurrence path no longer resolves",
            Broken::Point => "its world point is not finite",
            Broken::Component => "the path now places a different component than the anchor was made on",
            Broken::Source => "the linked source under it changed or could not be verified: update the link or re-attach the anchor",
            Broken::Port => "the connector port it sits on is gone",
            Broken::Clip => "the routing clip it runs through is gone",
        }
    }

    pub(super) fn reason(&self) -> RouteAnchorBroken {
        match self {
            Broken::Path => RouteAnchorBroken::Path,
            Broken::Point => RouteAnchorBroken::Point,
            Broken::Component => RouteAnchorBroken::Component,
            Broken::Source => RouteAnchorBroken::Source,
            Broken::Port => RouteAnchorBroken::Port,
            Broken::Clip => RouteAnchorBroken::Clip,
        }
    }
}

/// One saved anchor's world point where `t` places its path — the design's own placements
/// for a check, the ones the view shows for drawing — or why it cannot be read. The link
/// guard is read off `t`'s document, which a scratch shares with the design.
pub(super) fn anchor_at(t: &Session, anchor: &RouteAnchor, shown: bool) -> std::result::Result<Vec3, Broken> {
    match anchor.on {
        Some(AnchorOn::Port(id)) if t.doc.port(id).is_none() => return Err(Broken::Port),
        Some(AnchorOn::Clip { id, .. }) if t.doc.route_clip(id).is_none() => return Err(Broken::Clip),
        _ => {}
    }
    if anchor.occurrence.is_empty() {
        if anchor.component != 0 {
            return Err(Broken::Component);
        }
        return anchor.point.is_finite().then_some(anchor.point).ok_or(Broken::Point);
    }
    let placement = if shown { t.shown_occurrence_placement(&anchor.occurrence) } else { t.occurrence_placement(&anchor.occurrence) }
        .map_err(|_| Broken::Path)?;
    if placement.component != anchor.component {
        return Err(Broken::Component);
    }
    let sources = t.doc.route_sources(&anchor.occurrence);
    if sources.iter().any(|source| !source.is_known()) || sources != anchor.sources {
        return Err(Broken::Source);
    }
    let point = solidcraft_doc::apply_point(&placement.world, anchor.point);
    point.is_finite().then_some(point).ok_or(Broken::Point)
}

/// The saved route `key` names (id or name). Borrow it so a hostile stored count is checked
/// before copying any anchors.
pub(super) fn saved_route<'a>(s: &'a Session, key: &Value, cmd: &str) -> Result<&'a CableRoute> {
    s.doc.cable_routes.get(route_index(s, key, cmd)?).ok_or_else(|| bad(cmd, "the route was deleted while it was read"))
}

/// Read a saved anchor, naming the route, anchor index and break when that fails.
pub(super) fn saved_anchor_at(t: &Session, route: &CableRoute, index: usize, anchor: &RouteAnchor, cmd: &str) -> Result<Vec3> {
    anchor_at(t, anchor, false).map_err(|broken| {
        let on = match anchor_refs(&t.doc, anchor) {
            (Some(port), _) => format!(" (port `{}`)", port.name),
            (_, Some(clip)) => format!(" (clip `{}`)", clip.name),
            _ => String::new(),
        };
        bad(cmd, format!("route `{}` anchor {index}{on} is broken: {}", route.name, broken.word()))
    })
}

/// The index in the design's routes of the route `p`'s `route` names (id or name).
fn route_index(s: &Session, key: &Value, cmd: &str) -> Result<usize> {
    saved_index(key, "route", s.doc.cable_routes.iter().map(|route| (route.id, route.name.as_str())), cmd)
}

/// Which of the design's `saved` things, each its id and name, `key` names: a number only by its
/// id, text by its id or name.
pub(super) fn saved_index<'a>(key: &Value, what: &str, saved: impl Iterator<Item = (u64, &'a str)>, cmd: &str) -> Result<usize> {
    let (key, numeric) = match key {
        Value::Number(n) => (n.to_string(), true),
        Value::String(x) => (x.clone(), false),
        _ => return Err(bad(cmd, format!("`{what}` must be an id or a name"))),
    };
    let named = saved.enumerate().filter(|(_, (id, name))| id.to_string() == key || (!numeric && *name == key)).map(|(i, (id, _))| (id, i));
    unique_reference(cmd, what, &key, named)?.ok_or_else(|| bad(cmd, format!("no {what} `{key}`")))
}

/// The port and the clip `anchor` sits on, as a reply names them.
fn anchor_refs(doc: &solidcraft_doc::Document, anchor: &RouteAnchor) -> (Option<PortOrClipRef>, Option<PortOrClipRef>) {
    let named = |id: u64, name: Option<&String>| Some(PortOrClipRef { id, name: name.cloned().unwrap_or_default() });
    match anchor.on {
        Some(AnchorOn::Port(id)) => (named(id, doc.port(id).map(|p| &p.name)), None),
        Some(AnchorOn::Clip { id, .. }) => (None, named(id, doc.route_clip(id).map(|c| &c.name))),
        None => (None, None),
    }
}

/// The ports and clips `anchors` (each with its place in the route) sit on, and whether a cable
/// of `od` (or the individual conductors in `max_wire_od`) goes into each.
pub(super) fn ports_and_clips<'a>(
    doc: &solidcraft_doc::Document,
    anchors: impl Iterator<Item = (usize, &'a RouteAnchor)>,
    od: Option<f64>,
    max_wire_od: Option<f64>,
) -> Vec<RouteAnchorOn> {
    anchors
        .filter_map(|(anchor, a)| {
            let (takes_od_mm, checked_od) = match a.on? {
                AnchorOn::Port(id) => {
                    let port = doc.port(id)?;
                    if port.pin_count.is_none_or(|n| n == 1) {
                        (port.max_wire_od_mm, max_wire_od.or(od))
                    } else if max_wire_od.is_some() {
                        (port.max_wire_od_mm, max_wire_od)
                    } else {
                        (None, None)
                    }
                }
                AnchorOn::Clip { id, .. } => (doc.route_clip(id).map(|c| c.bore_id_mm), od),
            };
            let too_thick_mm = checked_od.zip(takes_od_mm).map(|(od, takes)| od - takes).filter(|over| *over > 0.0);
            let (port, clip) = anchor_refs(doc, a);
            Some(RouteAnchorOn { anchor, port, clip, takes_od_mm, too_thick_mm })
        })
        .collect()
}

/// The id of the saved route `key` names (an id or a name), as `route_index` finds it.
pub(crate) fn route_id(s: &Session, key: &Value, cmd: &str) -> Result<u64> {
    route_index(s, key, cmd).map(|i| s.doc.cable_routes[i].id)
}

/// A saved anchor needs one exact placement. An occurrence reference selects that leaf
/// under every placement of its parent. A component reference selects every placement of
/// the component itself, not the first occurrence as in an ad-hoc check.
pub(super) fn exact_anchor_path(s: &Session, given: &Value, cmd: &str) -> Result<Vec<u64>> {
    if let Some(ids) = given.as_array() {
        return ids.iter().map(|v| v.as_u64().ok_or_else(|| bad(cmd, "an occurrence path lists occurrence ids"))).collect();
    }
    let key = match given {
        Value::Number(n) => n.to_string(),
        Value::String(name) => name.clone(),
        _ => return Err(bad(cmd, "an occurrence must be an id or a name")),
    };
    if key == "0" || key.eq_ignore_ascii_case("root") {
        return Ok(Vec::new());
    }
    let doc = &s.doc;
    let id = key.parse::<u64>().ok().filter(|id| id.to_string() == key);
    // A known id takes priority over names even if the occurrence is not active. Never
    // redirect an explicit id to a namesake when the intended part is suppressed.
    let occurrence = if id.is_some_and(|id| doc.occurrences.iter().any(|o| o.id == id)) {
        Some(doc.active_occurrences().find(|o| Some(o.id) == id).ok_or_else(|| bad(cmd, "no active occurrence"))?)
    } else if given.is_string() {
        unique_reference(cmd, "occurrence", &key, doc.active_occurrences().filter(|o| o.name == key).map(|o| (o.id, o)))?
    } else {
        None
    };
    let (owner, leaf) = if let Some(o) = occurrence {
        (o.parent, Some(o.id))
    } else {
        let component =
            doc.resolve_component(&key).map_err(|e| bad(cmd, e.to_string()))?.ok_or_else(|| bad(cmd, format!("no occurrence `{key}`")))?;
        (component, None)
    };
    if owner == 0 {
        return Ok(leaf.into_iter().collect());
    }
    let paths = doc
        .component_placement_paths(owner)
        .ok_or_else(|| bad(cmd, "cannot establish a unique placement; give its full occurrence path in `occurrence`"))?;
    match paths.as_slice() {
        [] => Err(bad(cmd, "the occurrence has no placement in the design")),
        [path] => Ok(path.iter().copied().chain(leaf).collect()),
        _ => Err(bad(cmd, "the occurrence has multiple placements; give its full occurrence path in `occurrence`")),
    }
}

/// One anchor being made, in `route.check`'s form, resolved to what a design saves: the
/// exact placement the point sits on, the component the path's leaf is expected to place,
/// the point in that component's own frame, and the linked sources the anchor is made
/// against. Refuse links whose source and imported bodies cannot be verified.
fn make_anchor(s: &Session, given: &RouteAnchorParam, cmd: &str) -> Result<RouteAnchor> {
    let occurrence = given.occurrence.as_ref().ok_or_else(|| bad(cmd, "each anchor needs `occurrence` and `point`"))?;
    let path = exact_anchor_path(s, occurrence, cmd)?;
    let at = given.point.as_ref().and_then(vec3).ok_or_else(|| bad(cmd, "`point` must be [x, y, z], a world point"))?;
    // Unlike the ad-hoc trace, authoring takes a point on the part as shown. Capturing or
    // discarding a pending move must carry the anchor with the part, not leave it offset.
    let host = Host::shown(s, path, cmd)?;
    let local = host.local_point(at, cmd)?;
    let direction = given.direction.map(|d| host.local_direction(d, "an anchor's `direction`", cmd)).transpose()?;
    let normal = given.normal.map(|d| host.local_direction(d, "an anchor's `normal`", cmd)).transpose()?;
    let sources = host.sources(s, "the anchor", cmd)?;
    Ok(RouteAnchor {
        occurrence: host.path,
        component: host.component,
        point: local,
        on: None,
        radius: given.radius,
        round: given.round,
        direction,
        slides: given.slides.unwrap_or(false),
        normal,
        sources,
    })
}

/// The part an anchor, port or clip is made on, as it is shown: what turns a world point or
/// direction into the part's own.
pub(super) struct Host {
    pub(super) path: Vec<u64>,
    pub(super) component: u64,
    /// From the world into the part's own frame.
    inverse: solidcraft_doc::Mat,
}

impl Host {
    pub(super) fn shown(s: &Session, path: Vec<u64>, cmd: &str) -> Result<Self> {
        if path.is_empty() {
            return Ok(Self { path, component: 0, inverse: solidcraft_doc::IDENTITY });
        }
        let placement = s.shown_occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
        let inverse = solidcraft_doc::mat_inverse(&placement.world)
            .ok_or_else(|| bad(cmd, "cannot convert `point` into the occurrence's local coordinates"))?;
        Ok(Self { path, component: placement.component, inverse })
    }

    pub(super) fn local_point(&self, at: Vec3, cmd: &str) -> Result<Vec3> {
        Some(solidcraft_doc::apply_point(&self.inverse, at))
            .filter(|p| p.is_finite())
            .ok_or_else(|| bad(cmd, "cannot convert `point` into the occurrence's local coordinates"))
    }

    /// The world direction `d` in the part's own frame, of unit length. `what` names it in the
    /// refusal of one that has no length.
    pub(super) fn local_direction(&self, d: [f64; 3], what: &str, cmd: &str) -> Result<Vec3> {
        solidcraft_feature_route::shape::unit_direction(turned(&self.inverse, Vec3::from(d)))
            .ok_or_else(|| bad(cmd, format!("{what} must be [x, y, z] of some length")))
    }

    /// The linked sources the part is under, each verified.
    pub(super) fn sources(&self, s: &Session, what: &str, cmd: &str) -> Result<Vec<RouteSource>> {
        let sources = s.doc.route_sources(&self.path);
        match sources.iter().find(|source| !source.is_known()) {
            None => Ok(sources),
            Some(source) => Err(bad(
                cmd,
                format!(
                    "cannot verify {what}'s linked source and exact imported bodies (component {}): attach it to a local part, or update the link first",
                    source.link
                ),
            )),
        }
    }
}

/// Each anchor is at one place: a point on a part, or a saved port or clip, which the cable passes
/// through.
pub(super) fn one_place_each(anchors: &[RouteAnchorParam], cmd: &str) -> Result<()> {
    for (i, a) in anchors.iter().enumerate() {
        let held = a.port.is_some() || a.clip.is_some();
        if !held && (a.occurrence.is_none() || a.point.is_none()) {
            return Err(bad(cmd, "each anchor needs `occurrence` and `point`, or a `port` or a `clip`"));
        }
        if a.port.is_some() && a.clip.is_some() || held && (a.occurrence.is_some() || a.point.is_some()) {
            return Err(bad(cmd, format!("anchor {i} is at one place: give `occurrence` and `point`, or a `port`, or a `clip`")));
        }
        if held && a.round {
            return Err(bad(cmd, format!("anchor {i} is on a port or clip, which the cable passes through: leave `round` out")));
        }
        if a.port.is_some() && a.slides == Some(true) {
            return Err(bad(cmd, format!("anchor {i} is on a port, which holds the cable: leave `slides` out")));
        }
    }
    Ok(())
}

/// An anchor that says nothing yet: at the root's origin.
pub(super) fn placeless() -> RouteAnchor {
    RouteAnchor {
        occurrence: Vec::new(),
        component: 0,
        point: Vec3::ZERO,
        on: None,
        radius: None,
        round: false,
        direction: None,
        slides: false,
        normal: None,
        sources: Vec::new(),
    }
}

/// An anchor on the saved port or clip `given` names, or `None` for a point on a part. Read where
/// `t` shows the parts, so its own `direction` and `normal` are the host part's.
fn held_anchor(t: &Session, given: &RouteAnchorParam, cmd: &str) -> Result<Option<RouteAnchor>> {
    let (on, what) = if let Some(key) = &given.port {
        let port = &t.doc.ports[super::ports::port_index(t, key, cmd)?];
        (AnchorOn::Port(port.id), format!("port `{}`", port.name))
    } else if let Some(key) = &given.clip {
        let clip = &t.doc.route_clips[super::ports::clip_index(t, key, cmd)?];
        (AnchorOn::Clip { id: clip.id, reversed: false }, format!("clip `{}`", clip.name))
    } else {
        return Ok(None);
    };
    let bare = RouteAnchor { on: Some(on), radius: given.radius, ..placeless() };
    // Its place is read from the port or clip; the direction is only its own if it says one.
    let mut anchor = RouteAnchor { direction: None, slides: false, ..t.doc.anchor_now(&bare, false, false) };
    anchor_at(t, &anchor, true).map_err(|broken| bad(cmd, format!("{what} is broken: {}", broken.word())))?;
    let host = Host::shown(t, anchor.occurrence.clone(), cmd)?;
    anchor.direction = given.direction.map(|d| host.local_direction(d, "an anchor's `direction`", cmd)).transpose()?;
    anchor.normal = given.normal.map(|d| host.local_direction(d, "an anchor's `normal`", cmd)).transpose()?;
    Ok(Some(anchor))
}

/// Run the cable through each clip of `own` the way the route goes, from the anchor before it to
/// the one after. `points`: where each is shown, `None` where it is broken; `start`: where the
/// route's inherited start is.
fn run_through_clips(t: &Session, own: &mut [RouteAnchor], start: Option<Vec3>, points: &[Option<Vec3>]) {
    for (i, anchor) in own.iter_mut().enumerate() {
        let Some(AnchorOn::Clip { id, reversed }) = &mut anchor.on else { continue };
        let Some(clip) = t.doc.route_clip(*id) else { continue };
        let at = points.get(i).copied().flatten();
        let before = if i == 0 { start } else { points.get(i - 1).copied().flatten() }.or(at);
        let after = points.get(i + 1).copied().flatten().or(at);
        let (Some(before), Some(after), Some(axis)) = (before, after, shown_direction(t, &clip.occurrence, clip.axis)) else { continue };
        *reversed = cad_geom::vector::dot((after - before).into(), axis.into()) < 0.0;
    }
}

/// Where each of `own` is shown now, on its port or clip; `None`: broken.
fn shown_points(s: &Session, own: &[RouteAnchor]) -> Vec<Option<Vec3>> {
    own.iter().map(|a| anchor_at(s, &s.doc.anchor_now(a, false, false), true).ok()).collect()
}

/// A route's own anchors as `given`, after the inherited `start` of a branch.
fn make_anchors(s: &Session, given: &[RouteAnchorParam], start: Option<&RouteAnchor>, cmd: &str) -> Result<Vec<RouteAnchor>> {
    let made = |a: &RouteAnchorParam| held_anchor(s, a, cmd)?.map_or_else(|| make_anchor(s, a, cmd), Ok);
    let mut own = given.iter().map(made).collect::<Result<Vec<_>>>()?;
    let points = shown_points(s, &own);
    run_through_clips(s, &mut own, start.and_then(|a| anchor_at(s, a, true).ok()), &points);
    let inherited = usize::from(start.is_some());
    for (i, (anchor, given)) in own.iter().zip(given).enumerate() {
        slides_as_its_clip(s, anchor, given, i + inherited, i + 1 == own.len(), cmd)?;
    }
    Ok(own)
}

/// Refuse an anchor's `slides` that says other than its clip does.
fn slides_as_its_clip(t: &Session, anchor: &RouteAnchor, given: &RouteAnchorParam, index: usize, last: bool, cmd: &str) -> Result<()> {
    let (Some(AnchorOn::Clip { id, .. }), Some(slides)) = (anchor.on, given.slides) else { return Ok(()) };
    if slides == t.doc.anchor_now(anchor, index == 0, last).slides {
        return Ok(());
    }
    if slides && (index == 0 || last) {
        return Err(bad(cmd, format!("anchor {index} is an end of the route: `slides` marks a corner the cable runs through")));
    }
    let name = t.doc.route_clip(id).map(|c| c.name.as_str()).unwrap_or_default();
    let does = if slides { "holds the cable" } else { "lets the cable slide" };
    Err(bad(cmd, format!("anchor {index} is in clip `{name}`, which {does}: change the clip (`route.clip.edit` slides), or leave `slides` out")))
}

/// The anchors of a check's `given` that sit on a port or clip, as the route reads them; `None`
/// for a point on a part, which the check reads itself. `s` is left as it is: a check reads the
/// parts where the design places them.
pub(super) fn check_anchors(s: &Session, given: &[RouteAnchorParam], cmd: &str) -> Result<Vec<Option<RouteAnchor>>> {
    if given.iter().all(|a| a.port.is_none() && a.clip.is_none()) {
        return Ok(vec![None; given.len()]);
    }
    let mut t = s.scratch();
    t.clear_pending_moves();
    let mut own = Vec::with_capacity(given.len());
    for a in given {
        own.push(match held_anchor(&t, a, cmd)? {
            Some(held) => held,
            None => {
                let call = json!({"occurrence": a.occurrence.clone().unwrap_or(Value::Null), "point": a.point.clone().unwrap_or(Value::Null)});
                let (occurrence, point) = super::traced_point(s, &call, cmd)?;
                RouteAnchor { occurrence, point, ..placeless() }
            }
        });
    }
    let points: Vec<Option<Vec3>> =
        own.iter().map(|a| super::path_world(&t, &a.occurrence, cmd).ok().map(|m| solidcraft_doc::apply_point(&m, a.point))).collect();
    run_through_clips(&t, &mut own, None, &points);
    let last = own.len().saturating_sub(1);
    for (i, (anchor, given)) in own.iter().zip(given).enumerate() {
        slides_as_its_clip(&t, anchor, given, i, i == last, cmd)?;
    }
    Ok(own.iter().enumerate().map(|(i, a)| a.on.map(|_| t.doc.anchor_now(a, i == 0, i == last))).collect())
}

/// A direction carried through a placement: the matrix's turn alone, without its move.
pub(super) fn turned(m: &solidcraft_doc::Mat, d: Vec3) -> Vec3 {
    solidcraft_doc::apply_point(m, d) - solidcraft_doc::apply_point(m, Vec3::new(0.0, 0.0, 0.0))
}

/// A direction kept in the frame of the part at `path` as a world direction at the shown
/// placement, if it resolves.
pub(super) fn shown_direction(s: &Session, path: &[u64], d: Vec3) -> Option<Vec3> {
    if path.is_empty() {
        return Some(d);
    }
    s.shown_occurrence_placement(path).ok().map(|placement| turned(&placement.world, d))
}

/// The lengths a route holds: `lengths` as given (one a span, each finite and at least its
/// anchors' distance as shown), or `cut_length` shared out over the spans as laid at the pose
/// shown, or neither. Not both.
fn cable_lengths(s: &Session, anchors: &[RouteAnchor], lengths: Option<Vec<f64>>, cut_length: Option<f64>, cmd: &str) -> Result<Option<Vec<f64>>> {
    let shown = || -> Result<Vec<Vec3>> {
        anchors
            .iter()
            .enumerate()
            .map(|(i, anchor)| anchor_at(s, anchor, true).map_err(|broken| bad(cmd, format!("anchor {i} is broken: {}", broken.word()))))
            .collect()
    };
    match (lengths, cut_length) {
        (Some(_), Some(_)) => Err(bad(cmd, "give `lengths` or `cut_length`, not both")),
        (None, None) => Ok(None),
        (Some(lengths), None) => {
            if lengths.len() + 1 != anchors.len() {
                return Err(bad(
                    cmd,
                    format!("`lengths` lists one length a span: {} for {} anchors", anchors.len().saturating_sub(1), anchors.len()),
                ));
            }
            for (span, l) in lengths.iter().enumerate() {
                if !l.is_finite() || *l < 0.0 || *l >= 1e7 {
                    return Err(bad(cmd, format!("span {span}'s length must be a number of mm, 0 or more (smaller than 1e7)")));
                }
            }
            reaches(anchors, &lengths, &shown()?, cmd)?;
            Ok(Some(lengths))
        }
        (None, Some(cut)) => {
            let cut = radius(Some(cut), cmd, "`cut_length`")?.unwrap_or(0.0);
            let points = shown()?;
            solidcraft_feature_route::shape::lengths_for_cut(&points, cut).map(Some).ok_or_else(|| {
                let reach: f64 = points.windows(2).map(|p| (p[1] - p[0]).len()).sum();
                bad(cmd, format!("`cut_length` {cut} mm is shorter than the anchors are apart as shown ({reach} mm)"))
            })
        }
    }
}

/// Refuse `lengths` that cannot reach the anchors as shown: a tied span shorter than its
/// anchors are apart, or spans joined by sliding anchors shorter together than theirs (length
/// moves through a sliding anchor, so only the sum must reach).
pub(super) fn reaches(anchors: &[RouteAnchor], lengths: &[f64], points: &[Vec3], cmd: &str) -> Result<()> {
    let reach: Vec<f64> = points.windows(2).map(|p| (p[1] - p[0]).len()).collect();
    let mut first = 0;
    for last in 0..lengths.len() {
        // A run ends at a span whose far anchor is tied (or the route's end).
        if anchors.get(last + 1).is_some_and(|a| a.slides) && last + 1 < lengths.len() {
            continue;
        }
        let held: f64 = lengths[first..=last].iter().sum();
        let apart: f64 = reach[first..=last].iter().sum();
        if held + 1e-9 * apart.max(1.0) < apart {
            let spans = if first == last {
                format!("span {first} holds {held} mm, shorter than its")
            } else {
                format!("spans {first} to {last} hold {held} mm, shorter than their")
            };
            return Err(bad(cmd, format!("{spans} anchors are apart as shown ({apart} mm)")));
        }
        first = last + 1;
    }
    Ok(())
}

/// Each anchor's `round` and `slides`.
fn flags(anchors: &[RouteAnchor]) -> Vec<(bool, bool)> {
    anchors.iter().map(|a| (a.round, a.slides)).collect()
}

/// What a route's shape reads must make sense together: only a corner slides, and a route
/// with lengths passes through every anchor, so it rounds none.
pub(super) fn shape_inputs(flags: &[(bool, bool)], lengths: Option<&[f64]>, cmd: &str) -> Result<()> {
    let last = flags.len().saturating_sub(1);
    if let Some(i) = flags.iter().enumerate().position(|(i, &(_, slides))| slides && (i == 0 || i == last)) {
        return Err(bad(cmd, format!("anchor {i} is an end of the route: `slides` marks a corner the cable runs through")));
    }
    if lengths.is_some()
        && let Some(i) = flags.iter().position(|&(round, _)| round)
    {
        return Err(bad(
            cmd,
            format!("anchor {i} is marked `round`: a route with lengths passes through every anchor, so leave `round` out or the lengths off"),
        ));
    }
    Ok(())
}

/// A cross-section as the design saves it: a ribbon's width and thickness each a number of mm
/// above 0 (below 1e6), the width at least the thickness.
fn section_of(given: RouteSectionParam, cmd: &str) -> Result<RouteSection> {
    match given {
        RouteSectionParam::Ribbon { width, thickness } => {
            let ok = |v: f64| v.is_finite() && v > 0.0 && v < 1e6;
            if !ok(width) || !ok(thickness) {
                return Err(bad(cmd, "a ribbon `section`'s `width` and `thickness` must be numbers of mm above 0"));
            }
            if width < thickness {
                return Err(bad(cmd, "a ribbon `section`'s `width` is across its face: at least its `thickness`"));
            }
            Ok(RouteSection::Ribbon { width, thickness })
        }
    }
}

/// The section as a listing or a reply gives it back.
fn section_param(section: RouteSection) -> RouteSectionParam {
    match section {
        RouteSection::Ribbon { width, thickness } => RouteSectionParam::Ribbon { width, thickness },
    }
}

/// Validate and convert wire parameters into saved [`RouteWire`] entries.
pub(super) fn parse_wires(given: Option<Vec<RouteWireParam>>, cmd: &str) -> Result<Vec<RouteWire>> {
    let Some(list) = given else { return Ok(Vec::new()) };
    if list.len() > 128 {
        return Err(bad(cmd, "a route carries at most 128 explicit conductors"));
    }
    list.into_iter()
        .enumerate()
        .map(|(i, w)| {
            if solidcraft_feature_route::wire_table::WireGauge::parse(&w.gauge).is_none() {
                return Err(bad(cmd, format!("wire {}: gauge `{}` is not a recognized AWG or mm² gauge", i + 1, w.gauge)));
            }
            if let Some(od) = w.od_mm
                && !(od.is_finite() && od > 0.0 && od < 1e4)
            {
                return Err(bad(cmd, format!("wire {}: `od_mm` must be above 0 and finite", i + 1)));
            }
            let id = if w.id.trim().is_empty() { format!("W:{}", i + 1) } else { w.id.trim().to_string() };
            let color = w.color.as_deref().map(str::trim).filter(|c| !c.is_empty()).unwrap_or("BK").to_string();
            Ok(RouteWire {
                id,
                gauge: w.gauge.trim().to_string(),
                insulation: w.insulation.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                color,
                od_mm: w.od_mm,
                shielded: w.shielded,
                from_pin: w.from_pin,
                to_pin: w.to_pin,
            })
        })
        .collect()
}

pub(super) fn parse_lay(given: Option<RouteLayParam>, cmd: &str) -> Result<Option<RouteLay>> {
    let Some(lay) = given else { return Ok(None) };
    match lay {
        RouteLayParam::Auto => Ok(Some(RouteLay::Auto)),
        RouteLayParam::Parallel => Ok(Some(RouteLay::Parallel)),
        RouteLayParam::Twisted { pitch_mm } => {
            if let Some(p) = pitch_mm
                && !(p.is_finite() && p > 0.0 && p < 1e5)
            {
                return Err(bad(cmd, "`lay.pitch_mm` must be above 0 and finite"));
            }
            Ok(Some(RouteLay::Twisted { pitch_mm }))
        }
        RouteLayParam::Braided { pitch_mm } => {
            if let Some(p) = pitch_mm
                && !(p.is_finite() && p > 0.0 && p < 1e5)
            {
                return Err(bad(cmd, "`lay.pitch_mm` must be above 0 and finite"));
            }
            Ok(Some(RouteLay::Braided { pitch_mm }))
        }
    }
}

pub(super) fn parse_sheath(given: Option<RouteSheathParam>, cmd: &str) -> Result<Option<RouteSheath>> {
    let Some(s) = given else { return Ok(None) };
    if let Some(w) = s.wall_mm
        && !(0.0..1e4).contains(&w)
    {
        return Err(bad(cmd, "`sheath.wall_mm` must be 0 or more and finite"));
    }
    if s.bare_ends_mm.iter().any(|v| !(0.0..1e6).contains(v)) {
        return Err(bad(cmd, "`sheath.bare_ends_mm` entries must be 0 or more and finite"));
    }
    if !(0.0..1e5).contains(&s.cuff_mm) {
        return Err(bad(cmd, "`sheath.cuff_mm` must be 0 or more and finite"));
    }
    if s.windows_mm.len() > 64 {
        return Err(bad(cmd, "`sheath.windows_mm` lists at most 64 peeled windows"));
    }
    for &[a, b] in &s.windows_mm {
        if !(a.is_finite() && b.is_finite() && a >= 0.0 && a < b && b < 1e6) {
            return Err(bad(cmd, "each `sheath.windows_mm` window must be [from, to] with 0 <= from < to"));
        }
    }
    let kind = match s.kind {
        RouteSheathKindParam::PetBraid => SheathKind::PetBraid,
        RouteSheathKindParam::CorrugatedLoom => SheathKind::CorrugatedLoom,
        RouteSheathKindParam::Heatshrink => SheathKind::Heatshrink,
        RouteSheathKindParam::Tape => SheathKind::Tape,
        RouteSheathKindParam::PvcSleeve => SheathKind::PvcSleeve,
        RouteSheathKindParam::Custom => SheathKind::Custom,
    };
    Ok(Some(RouteSheath {
        kind,
        wall_mm: s.wall_mm,
        color: s.color.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()),
        mpn: s.mpn.map(|m| m.trim().to_string()).filter(|m| !m.is_empty()),
        bare_ends_mm: s.bare_ends_mm,
        windows_mm: s.windows_mm,
        cuff_mm: s.cuff_mm,
    }))
}

fn wire_param(w: &RouteWire) -> RouteWireParam {
    RouteWireParam {
        id: w.id.clone(),
        gauge: w.gauge.clone(),
        insulation: w.insulation.clone(),
        color: Some(w.color.clone()),
        od_mm: w.od_mm,
        shielded: w.shielded,
        from_pin: w.from_pin,
        to_pin: w.to_pin,
    }
}

fn lay_param(lay: RouteLay) -> RouteLayParam {
    match lay {
        RouteLay::Auto => RouteLayParam::Auto,
        RouteLay::Parallel => RouteLayParam::Parallel,
        RouteLay::Twisted { pitch_mm } => RouteLayParam::Twisted { pitch_mm },
        RouteLay::Braided { pitch_mm } => RouteLayParam::Braided { pitch_mm },
    }
}

fn sheath_param(s: &RouteSheath) -> RouteSheathParam {
    RouteSheathParam {
        kind: match s.kind {
            SheathKind::PetBraid => RouteSheathKindParam::PetBraid,
            SheathKind::CorrugatedLoom => RouteSheathKindParam::CorrugatedLoom,
            SheathKind::Heatshrink => RouteSheathKindParam::Heatshrink,
            SheathKind::Tape => RouteSheathKindParam::Tape,
            SheathKind::PvcSleeve => RouteSheathKindParam::PvcSleeve,
            SheathKind::Custom => RouteSheathKindParam::Custom,
        },
        wall_mm: s.wall_mm,
        color: s.color.clone(),
        mpn: s.mpn.clone(),
        bare_ends_mm: s.bare_ends_mm,
        windows_mm: s.windows_mm.clone(),
        cuff_mm: s.cuff_mm,
    }
}

fn curve_from_param(c: RouteCurveParam) -> RouteCurve {
    match c {
        RouteCurveParam::Straight => RouteCurve::Straight,
        RouteCurveParam::Spline => RouteCurve::Spline,
    }
}

fn curve_to_param(c: RouteCurve) -> RouteCurveParam {
    match c {
        RouteCurve::Straight => RouteCurveParam::Straight,
        RouteCurve::Spline => RouteCurveParam::Spline,
    }
}

/// What a route's section asks of the rest: a ribbon's size is its section, not an `od`, and a
/// flat cable of set lengths is not solved yet; an anchor's `normal` given here is a ribbon's.
fn section_inputs(section: Option<&RouteSection>, od: Option<f64>, lengths: Option<&[f64]>, normals_given: bool, cmd: &str) -> Result<()> {
    match section {
        Some(RouteSection::Ribbon { .. }) => {
            if od.is_some() {
                return Err(bad(cmd, "a ribbon route's size is its `section`: leave `od` out (or clear it with `od: null`)"));
            }
            if lengths.is_some() {
                return Err(bad(
                    cmd,
                    "a flat cable of set lengths is not solved yet: a ribbon route lays along its anchors, so leave `lengths` and `cut_length` out (or clear them with `lengths: null`)",
                ));
            }
        }
        None if normals_given => {
            return Err(bad(cmd, "an anchor's `normal` holds a flat cable's face: give the route a ribbon `section`"));
        }
        None => {}
    }
    Ok(())
}

impl Session {
    /// The saved routes the view draws, at the pose the world shows: each healthy route's
    /// centreline — its marked corners' arcs where they construct and fit at that pose,
    /// else its anchors' own polyline — while a route with invalid bend inputs or a broken
    /// anchor is left out until it is repaired, and so is a route the browser hides (its own
    /// eye, or the Cable routes folder's). The anchors ride the placements the view shows, as
    /// component origins do.
    pub fn shown_routes(&self) -> Vec<(String, Vec<Vec3>)> {
        const STEPS: usize = 16;
        let mut out = Vec::with_capacity(self.doc.cable_routes.len());
        // The routes folder's eye hides them all, a route's own eye that route (#3719).
        if self.folder_hidden("c0/routes") {
            return out;
        }
        let mat_of = |occ: &[u64]| self.shown_occurrence_placement(occ).ok().map(|p| p.world);
        let branch_tangents = solidcraft_doc::document_branch_tangents(&self.doc, &mat_of);
        for route in self.doc.cable_routes.iter().filter(|r| !self.visibility.hidden_routes.contains(&r.id)) {
            let Some(effective) = self.doc.route_effective_anchors(route) else { continue };
            let Ok(bends) = Bends::saved(&effective, None, &route.name, "route.show") else { continue };
            // Every anchor resolves, or the route draws nothing: a partial line would stand
            // for a part of the route the design no longer has.
            let points: Option<Vec<Vec3>> = effective.iter().map(|anchor| anchor_at(self, anchor, true).ok()).collect();
            let Some(points) = points else { continue };
            let line = if self.doc.route_uses_spline(route, &effective) {
                let placed: Vec<(Vec3, Option<Vec3>)> =
                    effective.iter().zip(&points).map(|(a, &p)| (p, a.direction.and_then(|d| shown_direction(self, &a.occurrence, d)))).collect();
                match solidcraft_doc::evaluate_route(&self.doc, route, &effective, &placed, &branch_tangents, &mat_of, None, Sharp::Kept) {
                    Ok(eval) => cad_geom::harness_route::sample_path_spans(&eval.spans, STEPS),
                    Err(_) => points,
                }
            } else if bends.corners.is_empty() {
                points
            } else {
                solidcraft_feature_route::centreline(&points, &bends.corners, STEPS).unwrap_or(points)
            };
            out.push((route.name.clone(), line));
        }
        out
    }
}

/// Resolve a `from: {route, anchor}` branch parameter against the design's saved routes,
/// rejecting self-branching, cycles, broken parents and out-of-range anchor indices.
fn resolve_branch_param(s: &Session, given: &RouteBranchParam, self_route: Option<(u64, &str)>, cmd: &str) -> Result<RouteBranch> {
    let key = given.route.as_ref().ok_or_else(|| bad(cmd, "`from.route` must be an id or a name"))?;
    let anchor = given.anchor.ok_or_else(|| bad(cmd, "`from.anchor` must be a whole number (0 first)"))?;
    let parent_idx = route_index(s, key, cmd)?;
    let parent = &s.doc.cable_routes[parent_idx];
    if let Some((self_id, self_name)) = self_route {
        if parent.id == self_id {
            return Err(bad(cmd, format!("route `{self_name}` cannot branch from itself")));
        }
        if s.doc.route_branch_creates_cycle(self_id, parent.id) {
            return Err(bad(cmd, format!("route `{self_name}` cannot branch from `{}`: that would form a cycle", parent.name)));
        }
    }
    let count = s.doc.route_effective_anchor_count(parent);
    if anchor >= count {
        return Err(bad(cmd, format!("route `{}` has {count} anchors (0…{}): no anchor {anchor}", parent.name, count.saturating_sub(1))));
    }
    let branch = RouteBranch { route: parent.id, anchor };
    let split = s
        .doc
        .route_split_anchor(branch)
        .ok_or_else(|| bad(cmd, format!("route `{}` anchor {anchor} cannot be resolved (its own parent branch is broken)", parent.name)))?;
    if let Some(why) = unfixed(&split) {
        return Err(bad(cmd, format!("a branch cannot start at anchor {anchor} of route `{}`: {why}", parent.name)));
    }
    Ok(branch)
}

/// Why no branch can start from `split`, an anchor as its route keeps it: a cable rounds past a
/// `round` corner without reaching it, and slides through a ring, so neither is a fixed place on
/// the cable. `None`: one can.
fn unfixed(split: &RouteAnchor) -> Option<&'static str> {
    if split.round {
        Some(
            "the cable rounds past a `round` corner without reaching it. End that route at the split and start a branch each way from its last anchor",
        )
    } else if split.slides {
        Some("the cable slides through it, so no place on the cable stays there. Tie it (leave `slides` out), or start from another anchor")
    } else {
        None
    }
}

/// Where the branches of `route` start once its effective anchors are `new`, the first of them
/// inherited where `inherited`: each branch whose anchor index changes, and its new one. Each
/// stays with its place on the route; an edit that takes a branch's split out, or makes it a
/// corner the cable does not stay at, is refused.
pub(super) fn carried_splits(s: &Session, route: &CableRoute, new: &[RouteAnchor], inherited: bool, cmd: &str) -> Result<Vec<(u64, usize)>> {
    let mut carried = Vec::new();
    let mut lost = Vec::new();
    for (child, split) in s.doc.route_moved_splits(route, new, inherited) {
        let was = child.from.map_or(0, |b| b.anchor);
        let Some(split) = split else {
            lost.push(format!("`{}` (anchor {was})", child.name));
            continue;
        };
        if let Some(why) = new.get(split).and_then(unfixed) {
            return Err(bad(cmd, format!("route `{}` starts at anchor {split} of route `{}`: {why}", child.name, route.name)));
        }
        if split != was {
            carried.push((child.id, split));
        }
    }
    if !lost.is_empty() {
        return Err(bad(
            cmd,
            format!(
                "the new anchors of route `{}` leave out the place child branches start from: {}. Keep that anchor, or start those branches elsewhere first (`route.edit` from)",
                route.name,
                lost.join(", ")
            ),
        ));
    }
    Ok(carried)
}

/// Build the full effective anchors of a route being authored or edited, prepending the inherited
/// parent start anchor when `from` is present, each as the port or clip it sits on has it.
pub(super) fn combine_effective_anchors(s: &Session, from: Option<RouteBranch>, own: &[RouteAnchor], cmd: &str) -> Result<Vec<RouteAnchor>> {
    let mut out = Vec::with_capacity(own.len() + 1);
    out.extend(inherited_start(s, from, cmd)?);
    let inherited = out.len();
    out.extend(own.iter().enumerate().map(|(i, a)| s.doc.anchor_now(a, i + inherited == 0, i + 1 == own.len())));
    Ok(out)
}

/// The anchor a route starting `from` a branch inherits as its first.
fn inherited_start(s: &Session, from: Option<RouteBranch>, cmd: &str) -> Result<Option<RouteAnchor>> {
    let start = |branch| s.doc.route_branch_anchor(branch).ok_or_else(|| bad(cmd, "the parent route or split anchor in `from` cannot be resolved"));
    from.map(start).transpose()
}

/// A saved route's physical prefix length up to anchor `up_to` (inclusive) at the shown pose,
/// in mm ([`laid_prefix`]). `None` when any anchor is broken or a rounded bend does not fit.
fn shown_prefix_length(s: &Session, route: &CableRoute, up_to: usize) -> Option<f64> {
    let effective = s.doc.route_effective_anchors(route)?;
    let points: Vec<Vec3> = effective.iter().map(|a| anchor_at(s, a, true).ok()).collect::<Option<_>>()?;
    if s.doc.route_uses_spline(route, &effective) {
        if up_to == 0 {
            return Some(0.0);
        }
        let mat_of = |occ: &[u64]| s.shown_occurrence_placement(occ).ok().map(|p| p.world);
        let branch_tangents = solidcraft_doc::route_branch_tangents(&s.doc, route, &mat_of);
        let placed: Vec<(Vec3, Option<Vec3>)> =
            effective.iter().zip(&points).map(|(a, &p)| (p, a.direction.and_then(|d| shown_direction(s, &a.occurrence, d)))).collect();
        let eval = solidcraft_doc::evaluate_route(&s.doc, route, &effective, &placed, &branch_tangents, &mat_of, None, Sharp::Kept).ok()?;
        return eval.anchor_stations.get(up_to).copied();
    }
    let bends = Bends::saved(&effective, None, &route.name, "route.list").ok()?;
    laid_prefix(route, &effective, &points, &bends.corners, up_to)
}

/// How much of `route`'s cable runs from its start to its effective anchor `up_to`, in mm, with
/// its anchors at `pose`: its set lengths where it holds them, else its rounded centreline or
/// straight polyline. `None` where the bends do not fit, and at a corner the cable rounds past or
/// slides through, which is no fixed place on it.
pub(super) fn laid_prefix(route: &CableRoute, effective: &[RouteAnchor], pose: &[Vec3], corners: &[(usize, f64)], up_to: usize) -> Option<f64> {
    if up_to == 0 {
        return Some(0.0);
    }
    match &route.lengths {
        Some(_) if effective.get(up_to)?.slides => None,
        Some(lengths) => Some(lengths.get(..up_to)?.iter().sum()),
        None => solidcraft_feature_route::prefix_length(pose, corners, up_to),
    }
}

/// A saved route's own physical length at the shown pose, in mm.
fn shown_segment_length(s: &Session, route: &CableRoute) -> Option<f64> {
    let last = s.doc.route_effective_anchor_count(route).checked_sub(1)?;
    shown_prefix_length(s, route, last)
}

/// A branch route's end-to-end conductor length from the harness root through every ancestor
/// trunk prefix up to its split anchor, plus this branch's own length, at the shown pose, in mm.
fn shown_conductor_length(s: &Session, route: &CableRoute) -> Option<f64> {
    let mut total = shown_segment_length(s, route)?;
    for (parent_id, split_anchor) in s.doc.route_ancestors(route) {
        let parent = s.doc.cable_route(parent_id)?;
        total += shown_prefix_length(s, parent, split_anchor)?;
    }
    Some(total)
}

/// The parent `route` branches from and the anchor it starts at, as a reply lists them.
pub(super) fn branch_parent(s: &Session, route: &CableRoute) -> Option<RouteBranchListed> {
    route.from.map(|b| RouteBranchListed {
        route: b.route,
        name: s.doc.cable_route(b.route).map(|p| p.name.clone()).unwrap_or_default(),
        anchor: b.anchor,
    })
}

/// The routes that branch from `route`, each with the anchor it starts at.
pub(super) fn branch_children(s: &Session, route: &CableRoute) -> Vec<RouteBranchListed> {
    let children = s.doc.route_branch_children(route.id).into_iter();
    children.map(|child| RouteBranchListed { route: child.id, name: child.name.clone(), anchor: child.from.map_or(0, |b| b.anchor) }).collect()
}

pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.create";
    let params: RouteCreateParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let from = params.from.as_ref().map(|b| resolve_branch_param(s, b, None, cmd)).transpose()?;
    one_place_each(&params.anchors, cmd)?;
    let od = radius(params.od, cmd, "`od`")?;
    // Counted before any is read: a list of any length is refused at once.
    anchor_count(params.anchors.len().saturating_add(usize::from(from.is_some())), None, cmd)?;
    let own_anchors = make_anchors(s, &params.anchors, inherited_start(s, from, cmd)?.as_ref(), cmd)?;
    let effective = combine_effective_anchors(s, from, &own_anchors, cmd)?;
    Bends::saved_effective(&effective, None, None, cmd)?;
    let section = params.section.map(|given| section_of(given, cmd)).transpose()?;
    let wires = parse_wires(params.wires, cmd)?;
    let lay = parse_lay(params.lay, cmd)?;
    let sheath = parse_sheath(params.sheath, cmd)?;
    if section.is_some() && (!wires.is_empty() || lay.is_some() || sheath.is_some()) {
        return Err(bad(cmd, "a flat (ribbon) route cannot carry round `wires`, `lay` or `sheath`"));
    }
    let normals_given = params.anchors.iter().any(|anchor| anchor.normal.is_some());
    let given_lengths = (params.lengths.is_some() || params.cut_length.is_some()).then_some(&[][..]);
    section_inputs(section.as_ref(), od, given_lengths, normals_given, cmd)?;
    let lengths = cable_lengths(s, &effective, params.lengths, params.cut_length, cmd)?;
    shape_inputs(&flags(&effective), lengths.as_deref(), cmd)?;
    if let Some(mbf) = params.min_bend_factor
        && !(1.0..=50.0).contains(&mbf)
    {
        return Err(bad(cmd, "`min_bend_factor` must be between 1 and 50"));
    }
    let count = effective.len();
    let id = s.doc_mut().allocate_id()?;
    let name = params.name.clone().unwrap_or_else(|| super::free_name("Route", s.doc.cable_routes.iter().map(|route| route.name.as_str())));
    s.doc_mut().cable_routes.push(CableRoute {
        id,
        name: name.clone(),
        anchors: own_anchors,
        from,
        od,
        lengths,
        section,
        accepted: None,
        wires,
        lay,
        sheath,
        is_dynamic: params.is_dynamic,
        min_bend_factor: params.min_bend_factor,
        curve: params.curve.map(curve_from_param),
    });
    super::typed_reply(cmd, RouteCreated { route: id, name, anchors: count, param_warnings: Vec::new() })
}

/// The name of the occurrence at the end of `path`, as a listing gives it.
pub(super) fn occurrence_shown(doc: &solidcraft_doc::Document, path: &[u64]) -> String {
    match path.last() {
        None => "root".to_string(),
        Some(id) => doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.name.clone()).unwrap_or_default(),
    }
}

pub(super) fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let cmd = "route.list";
    let anchor_shown = |route: &CableRoute, i: usize, anchor: &RouteAnchor| match anchor_at(s, anchor, true) {
        Ok(at) => RouteAnchorShown::At {
            anchor: i,
            occurrence: occurrence_shown(&s.doc, &anchor.occurrence),
            path: anchor.occurrence.clone(),
            at: [at.x, at.y, at.z],
            radius: anchor.radius,
            round: anchor.round,
            direction: anchor.direction.and_then(|d| shown_direction(s, &anchor.occurrence, d)).map(|d| [d.x, d.y, d.z]),
            slides: anchor.slides,
            // A round route reads no normals: one kept from a ribbon it was stays saved, unlisted.
            normal: anchor
                .normal
                .filter(|_| route.section.is_some())
                .and_then(|d| shown_direction(s, &anchor.occurrence, d))
                .map(|d| [d.x, d.y, d.z]),
            port: anchor_refs(&s.doc, anchor).0,
            clip: anchor_refs(&s.doc, anchor).1,
        },
        Err(broken) => {
            let (port, clip) = anchor_refs(&s.doc, anchor);
            RouteAnchorShown::Broken { anchor: i, reason: broken.reason(), port, clip }
        }
    };
    let routes = s
        .doc
        .cable_routes
        .iter()
        .map(|route| {
            let eff_count = s.doc.route_effective_anchor_count(route);
            anchor_count(eff_count, Some(&route.name), cmd)?;
            let mut anchors = Vec::with_capacity(eff_count);
            let offset = match s.doc.route_start_anchor(route) {
                BranchStart::None => 0,
                BranchStart::Anchor(start) => {
                    anchors.push(anchor_shown(route, 0, &start));
                    1
                }
                BranchStart::Broken => {
                    anchors.push(RouteAnchorShown::Broken { anchor: 0, reason: RouteAnchorBroken::Parent, port: None, clip: None });
                    1
                }
            };
            for (j, anchor) in route.anchors.iter().enumerate() {
                let now = s.doc.anchor_now(anchor, j + offset == 0, j + 1 == route.anchors.len());
                anchors.push(anchor_shown(route, j + offset, &now));
            }
            let from = branch_parent(s, route);
            let branches = branch_children(s, route);
            let segment_length_mm = shown_segment_length(s, route);
            let conductor_length_mm = route.from.and_then(|_| shown_conductor_length(s, route));
            let spans = s.doc.route_span_conductors(route);
            let wire_count = spans.iter().map(|sp| sp.conductors.len()).max().unwrap_or(0);
            let eff_od = s.doc.effective_route_od(route);
            let effective_od_mm = eff_od.filter(|e| route.od.is_none_or(|o| (*e - o).abs() > 1e-6));
            Ok(RouteShown {
                route: route.id,
                name: route.name.clone(),
                od: route.od,
                anchors,
                lengths: route.lengths.clone(),
                section: route.section.map(section_param),
                accepted: route.accepted.as_ref().map(|accepted| RouteAcceptedListed {
                    spans: accepted.spans.len(),
                    length_mm: accepted.spans.iter().map(|span| span.length_mm).sum(),
                }),
                from,
                branches,
                segment_length_mm,
                conductor_length_mm,
                effective_od_mm,
                wire_count,
                wires: route.wires.iter().map(wire_param).collect(),
                lay: route.lay.map(lay_param),
                sheath: route.sheath.as_ref().map(sheath_param),
                is_dynamic: route.is_dynamic,
                min_bend_factor: route.min_bend_factor,
                curve: route.curve.map(curve_to_param),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    super::typed_reply(cmd, RouteListed { routes, param_warnings: Vec::new() })
}

pub(super) fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.edit";
    let params: RouteEditParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let key = params.route.clone().ok_or_else(|| bad(cmd, "`route` must be an id or a name"))?;
    let index = route_index(s, &key, cmd)?;
    // What the edit replaces, read before the params are moved: an acceptance answers the
    // anchors and lengths as they were.
    let (re_anchored, re_lengthed) = (params.anchors.is_some(), params.lengths.is_some() || params.cut_length.is_some());
    let od = params.od.map(|od| radius(od, cmd, "`od`")).transpose()?;
    let section = params.section.map(|given| given.map(|given| section_of(given, cmd)).transpose()).transpose()?;
    let normals_given = params.anchors.as_ref().is_some_and(|anchors| anchors.iter().any(|anchor| anchor.normal.is_some()));
    let route_id = s.doc.cable_routes[index].id;
    let route_name = s.doc.cable_routes[index].name.clone();
    let new_from = match &params.from {
        None => s.doc.cable_routes[index].from,
        Some(None) => None,
        Some(Some(branch)) => Some(resolve_branch_param(s, branch, Some((route_id, &route_name)), cmd)?),
    };
    let own_anchors = params
        .anchors
        .map(|anchors| {
            one_place_each(&anchors, cmd)?;
            anchor_count(anchors.len().saturating_add(usize::from(new_from.is_some())), Some(&route_name), cmd)?;
            make_anchors(s, &anchors, inherited_start(s, new_from, cmd)?.as_ref(), cmd)
        })
        .transpose()?;
    let route = &s.doc.cable_routes[index];
    let re_branched = new_from != route.from;
    let replaced = own_anchors.is_some() || re_branched;
    let own_anchors = match own_anchors {
        Some(made) => made,
        None => {
            let mut kept = route.anchors.clone();
            if re_branched {
                let start = inherited_start(s, new_from, cmd)?.and_then(|a| anchor_at(s, &a, true).ok());
                let points = shown_points(s, &kept);
                run_through_clips(s, &mut kept, start, &points);
            }
            kept
        }
    };
    let effective = combine_effective_anchors(s, new_from, &own_anchors, cmd)?;
    Bends::saved_effective(&effective, None, Some(&route.name), cmd)?;
    let carried = if replaced { carried_splits(s, route, &effective, new_from.is_some(), cmd)? } else { Vec::new() };
    let lengths = match (params.lengths, params.cut_length) {
        (Some(Some(_)), Some(_)) => return Err(bad(cmd, "give `lengths` or `cut_length`, not both")),
        (Some(None), Some(_)) => return Err(bad(cmd, "`lengths: null` clears the lengths: leave `cut_length` out")),
        (Some(Some(given)), None) => cable_lengths(s, &effective, Some(given), None, cmd)?,
        (None, Some(cut)) => cable_lengths(s, &effective, None, Some(cut), cmd)?,
        (Some(None), None) => None,
        // Kept: they must still be one a span of the new anchors, and reach them as shown. A
        // name or diameter edit checks nothing: a motion may well have taken the cable past
        // its reach, and Route Check reports that.
        (None, None) => match &route.lengths {
            Some(kept) if kept.len() + 1 != effective.len() => {
                return Err(bad(cmd, "the route holds one length a span: give `lengths` or `cut_length` for the new anchors, or `lengths: null`"));
            }
            Some(kept) if replaced => {
                let shown = effective
                    .iter()
                    .enumerate()
                    .map(|(i, anchor)| anchor_at(s, anchor, true).map_err(|broken| bad(cmd, format!("anchor {i} is broken: {}", broken.word()))))
                    .collect::<Result<Vec<_>>>()?;
                reaches(&effective, kept, &shown, cmd)?;
                Some(kept.clone())
            }
            kept => kept.clone(),
        },
    };
    shape_inputs(&flags(&effective), lengths.as_deref(), cmd)?;
    let section = section.unwrap_or(route.section);
    let od = od.unwrap_or(route.od);
    let wires = match params.wires {
        None => route.wires.clone(),
        Some(None) => Vec::new(),
        Some(Some(w)) => parse_wires(Some(w), cmd)?,
    };
    let lay = match params.lay {
        None => route.lay,
        Some(None) => None,
        Some(Some(l)) => parse_lay(Some(l), cmd)?,
    };
    let sheath = match params.sheath {
        None => route.sheath.clone(),
        Some(None) => None,
        Some(Some(sh)) => parse_sheath(Some(sh), cmd)?,
    };
    let is_dynamic = params.is_dynamic.unwrap_or(route.is_dynamic);
    let min_bend_factor = match params.min_bend_factor {
        None => route.min_bend_factor,
        Some(None) => None,
        Some(Some(mbf)) => {
            if !(1.0..=50.0).contains(&mbf) {
                return Err(bad(cmd, "`min_bend_factor` must be between 1 and 50"));
            }
            Some(mbf)
        }
    };
    let curve = match params.curve {
        None => route.curve,
        Some(None) => None,
        Some(Some(c)) => Some(curve_from_param(c)),
    };
    if section.is_some() && (!wires.is_empty() || lay.is_some() || sheath.is_some()) {
        return Err(bad(cmd, "a flat (ribbon) route cannot carry round `wires`, `lay` or `sheath`"));
    }
    section_inputs(section.as_ref(), od, lengths.as_deref(), normals_given, cmd)?;
    // An acceptance answers the route's anchors and lengths as they were: replacing either
    // clears it (a name or diameter edit keeps it, and so does an edit that changes nothing).
    let accepted = if re_anchored || re_lengthed || re_branched { None } else { route.accepted.clone() };
    let updated = CableRoute {
        id: route.id,
        name: params.name.filter(|name| !name.trim().is_empty()).unwrap_or_else(|| route.name.clone()),
        anchors: own_anchors,
        from: new_from,
        od,
        lengths,
        section,
        accepted,
        wires,
        lay,
        sheath,
        is_dynamic,
        min_bend_factor,
        curve,
    };
    let reply = RouteEdited { route: updated.id, name: updated.name.clone(), param_warnings: Vec::new() };
    // An identical edit must leave the document shared, or it adds an empty undo step.
    if updated != *route {
        let descendants = if re_anchored || re_branched { s.doc.route_descendants(route.id) } else { Vec::new() };
        let doc = s.doc_mut();
        doc.cable_routes[index] = updated;
        for (child_id, split) in carried {
            if let Some(from) = doc.cable_routes.iter_mut().find(|r| r.id == child_id).and_then(|r| r.from.as_mut()) {
                from.anchor = split;
            }
        }
        for desc_id in descendants {
            if let Some(desc) = doc.cable_routes.iter_mut().find(|r| r.id == desc_id) {
                desc.accepted = None;
            }
        }
    }
    super::typed_reply(cmd, reply)
}

/// `route.accept`: solve the route's cable where the parts are placed now and keep that
/// installation on the route, for later solves to follow.
pub(super) fn accept(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.accept";
    let params: RouteAcceptParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let key = params.route.clone().ok_or_else(|| bad(cmd, "`route` must be an id or a name"))?;
    let index = route_index(s, &key, cmd)?;
    let (solved, placed) = solidcraft_doc::installation_now(&s.doc, &s.doc.cable_routes[index])?;
    let length_mm: f64 = solved.spans.iter().map(|span| span.length_mm).sum();
    let accepted = AcceptedInstallation {
        spans: solved.spans.iter().map(|span| AcceptedSpan { length_mm: span.length_mm, points: span.points.clone() }).collect(),
        anchors: placed.iter().map(|&(point, _)| point).collect(),
        directions: placed.iter().map(|&(_, direction)| direction).collect(),
    };
    let route = &s.doc.cable_routes[index];
    let reply = RouteAccepted { route: route.id, name: route.name.clone(), spans: accepted.spans.len(), length_mm, param_warnings: Vec::new() };
    if route.accepted.as_ref() != Some(&accepted) {
        s.doc_mut().cable_routes[index].accepted = Some(accepted);
    }
    super::typed_reply(cmd, reply)
}

pub(super) fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.delete";
    let params: RouteDeleteParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let key = params.route.clone().ok_or_else(|| bad(cmd, "`route` must be an id or a name"))?;
    let index = route_index(s, &key, cmd)?;
    let route = &s.doc.cable_routes[index];
    let children = s.doc.route_branch_children(route.id);
    if !children.is_empty() {
        let names: Vec<String> = children.iter().map(|c| format!("`{}`", c.name)).collect();
        let noun = if children.len() == 1 { "branch" } else { "branches" };
        let verb = if children.len() == 1 { "starts" } else { "start" };
        return Err(bad(
            cmd,
            format!("cannot delete route `{}`: child {noun} still {verb} from it ({}); delete or detach them first", route.name, names.join(", ")),
        ));
    }
    let id = route.id;
    s.doc_mut().cable_routes.remove(index);
    s.visibility.hidden_routes.retain(|h| *h != id);
    super::typed_reply(cmd, RouteDeleted { route: id, param_warnings: Vec::new() })
}

/// `route.body`: a Cable feature for a saved route, in the top assembly's timeline.
pub(super) fn body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.body";
    let params: RouteBodyParams = crate::schema::read(cmd, p)?;
    let key = params.route.clone().ok_or_else(|| bad(cmd, "`route` must be an id or a name"))?;
    let index = route_index(s, &key, cmd)?;
    let route = &s.doc.cable_routes[index];
    if s.active_component != 0 {
        return Err(bad(cmd, "a cable's body is made in the top assembly: activate it first"));
    }
    if route.section.is_none() && s.doc.effective_route_od(route).is_none() {
        return Err(bad(cmd, format!("route `{}` has no outside diameter or conductors: give it `od` or `wires` first", route.name)));
    }
    if let Some(r) = params.corner_radius {
        if !(r.is_finite() && r > 0.0 && r <= solidcraft_doc::format::MAX_REAL) {
            return Err(bad(
                cmd,
                format!(
                    "`corner_radius` must be a radius above 0 mm and at most {:e} (what a design file holds), not {r:e}",
                    solidcraft_doc::format::MAX_REAL
                ),
            ));
        }
        if route.lengths.is_some() {
            return Err(bad(
                cmd,
                format!(
                    "route `{}` holds its cable's lengths, so its body is the cable's solved shape: `corner_radius` rounds only a route without lengths",
                    route.name
                ),
            ));
        }
    }
    let kind = solidcraft_doc::FeatureKind::CableBody { route: route.id, corner_radius: params.corner_radius };
    super::super::features::add_feature(s, p, kind)
}

/// Where the Cable bodies of a harness are meant to touch, for `inspect.interference` and
/// `inspect.clearance`: a branch's body overlaps its trunk's where it leaves it, and a cable fills
/// the bore of a clip its route runs through, while the two meeting anywhere else is a clash.
pub(crate) struct CableJunctions<'a> {
    s: &'a Session,
    st: &'a solidcraft_doc::ModelState,
    /// Each live Cable body by name; empty where no route branches or runs through a clip.
    bodies: HashMap<String, CableLine>,
    /// Each live Clip body by name, with its clip's id; empty as `bodies` is.
    clips: HashMap<String, u64>,
    /// The occurrence path each body is shown at, by name, read once when a port first asks.
    paths: OnceCell<HashMap<String, Vec<u64>>>,
}

/// The cable a Cable body is swept along.
struct CableLine {
    feature: u64,
    route: u64,
    corner_radius: Option<f64>,
    /// Its centreline as the body lays it, read once when a pair first asks; `None` within: the
    /// route cannot be laid.
    line: OnceCell<Option<Vec<Vec3>>>,
}

/// Where two Cable bodies, or one and a clip, meet: what to call it, and the box that holds all of
/// it.
struct Junction {
    label: String,
    bounds: Aabb3,
    /// How far outside the box is still in it, for the straight pieces the centrelines and the
    /// bodies are read as, in mm.
    margin: f64,
}

impl Junction {
    fn holds(&self, min: [f64; 3], max: [f64; 3], margin: f64) -> bool {
        let room = self.bounds.inflated(self.margin + margin);
        room.contains(min.into()) && room.contains(max.into())
    }
}

impl<'a> CableJunctions<'a> {
    pub(crate) fn new(s: &'a Session, st: &'a solidcraft_doc::ModelState) -> Self {
        use solidcraft_doc::FeatureKind::{CableBody, RouteClip};
        let (mut bodies, mut clips) = (HashMap::new(), HashMap::new());
        let has_cable_feature = s.doc.features.iter().any(|f| !f.suppressed && matches!(f.kind, CableBody { .. }));
        if has_cable_feature {
            for b in &st.bodies {
                match s.doc.feature(b.feature).map(|f| &f.kind) {
                    Some(CableBody { route, corner_radius }) => {
                        bodies.insert(
                            b.name.clone(),
                            CableLine { feature: b.feature, route: *route, corner_radius: *corner_radius, line: OnceCell::new() },
                        );
                    }
                    Some(RouteClip { clip }) => {
                        clips.insert(b.name.clone(), *clip);
                    }
                    _ => {}
                }
            }
        }
        Self { s, st, bodies, clips, paths: OnceCell::new() }
    }

    /// Whether `a` and `b` are conductors/sheath bodies produced by the same `CableBody` feature
    /// (always intended intra-bundle contact, never a clash).
    pub(crate) fn intra_bundle_reason(&self, a: &str, b: &str) -> Option<String> {
        let (ba, bb) = (self.bodies.get(a)?, self.bodies.get(b)?);
        if ba.feature == bb.feature && ba.route == bb.route {
            let name = self.s.doc.cable_route(ba.route).map_or("cable", |r| r.name.as_str());
            return Some(format!("intra-bundle conductors/sheath ({name})"));
        }
        None
    }

    /// Why an overlap of bodies `a` and `b` bounded by `[min, max]` is intra-bundle contact, the
    /// split where two cables join, the bore of a clip the cable runs through, or the local port
    /// entry where a cable terminates on a connector body; `None`: they share none of these, or
    /// the overlap reaches past it.
    pub(crate) fn why_overlap(&self, a: &str, b: &str, min: [f64; 3], max: [f64; 3]) -> Option<String> {
        if let Some(reason) = self.intra_bundle_reason(a, b) {
            return Some(reason);
        }
        self.junctions(a, b).into_iter().find(|j| j.holds(min, max, 0.0)).map(|j| j.label)
    }

    /// Why bodies `a` and `b` being `distance_mm` apart between `from` and `to` is intra-bundle
    /// contact, the split where two cables join, the bore of a clip the cable runs through, or
    /// the local port entry where a cable terminates on a connector body; `None`: none of these.
    pub(crate) fn why_near(&self, a: &str, b: &str, from: [f64; 3], to: [f64; 3], distance_mm: f64) -> Option<String> {
        if let Some(reason) = self.intra_bundle_reason(a, b) {
            return Some(reason);
        }
        let near = distance_mm.max(0.0);
        self.junctions(a, b).into_iter().find(|j| j.holds(from, from, near) && j.holds(to, to, near)).map(|j| j.label)
    }

    /// Every place bodies `a` and `b` are meant to meet: where their cables join, a clip's bore,
    /// or the entry into the part a port is on.
    fn junctions(&self, a: &str, b: &str) -> Vec<Junction> {
        match (self.clips.get(a), self.clips.get(b), self.bodies.get(a), self.bodies.get(b)) {
            (Some(clip), None, _, Some(cable)) | (None, Some(clip), Some(cable), _) => self.through(cable, *clip).into_iter().collect(),
            (None, None, Some(cable), Some(other)) => self.joined(cable, other),
            (None, None, Some(cable), None) => self.entries(cable, b),
            (None, None, None, Some(cable)) => self.entries(cable, a),
            _ => Vec::new(),
        }
    }

    /// Where `cable`'s route ends at a port on body `host`: the box of the cable's end there. A
    /// body beside the port that the port is not on gives none, so the cable running into it is a
    /// clash however near the port it is.
    fn entries(&self, cable: &CableLine, host: &str) -> Vec<Junction> {
        let doc = &self.s.doc;
        let Some((route, anchors)) = doc.cable_route(cable.route).and_then(|r| Some((r, doc.route_effective_anchors(r)?))) else {
            return Vec::new();
        };
        let radius = 0.5 * doc.effective_route_od(route).unwrap_or(0.0);
        let entry = |anchor: &RouteAnchor| {
            let Some(AnchorOn::Port(id)) = anchor.on else { return None };
            let port = doc.port(id)?;
            let centre = anchor_at(self.s, anchor, false).ok()?;
            if !self.is_host(port, centre, host) {
                return None;
            }
            let pins = port.pin_count.filter(|&n| n > 1).map_or(0.0, |n| 0.5 * f64::from(n - 1) * port.pin_pitch_mm.unwrap_or(3.0));
            let reach = (radius + pins + 4.0).clamp(5.0, 18.0);
            let mut bounds = Aabb3::EMPTY;
            bounds.add(centre);
            Some(Junction { label: format!("cable termination at port `{}`", port.name), bounds: bounds.inflated(reach), margin: 0.0 })
        };
        let ends = if anchors.len() > 1 { anchors.last() } else { None };
        anchors.first().into_iter().chain(ends).filter_map(entry).collect()
    }

    /// Whether `port`, now at `centre`, is on body `host`: a body of the placed part the port was
    /// made on, or, where the port is on no part of its own, one whose material reaches it. A body
    /// placed elsewhere is not, even where it runs into the port: that is a clash.
    fn is_host(&self, port: &solidcraft_doc::ports::Port, centre: Vec3, host: &str) -> bool {
        if !port.occurrence.is_empty() {
            // The design's own bodies: placed ones would be placed, and named, a second time.
            let read = || self.s.doc.body_frames(&self.s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
            match self.paths.get_or_init(read).get(host) {
                Some(path) if *path == port.occurrence => return true,
                Some(path) if !path.starts_with(&port.occurrence) => return false,
                // A part inside the assembly the port is on, or one that cannot be told.
                Some(_) | None => {}
            }
        }
        let Some(body) = self.st.body(host) else { return false };
        body.body.classify_point(centre).is_ok_and(|class| class != solidcraft_kernel::PointClass::Outside)
    }

    /// Whether `a` and `b` have a place they are meant to meet worth checking against an
    /// overlap's box during motion sweeps.
    pub(crate) fn has_junction_candidate(&self, a: &str, b: &str) -> bool {
        self.intra_bundle_reason(a, b).is_some() || !self.junctions(a, b).is_empty()
    }

    /// The centreline of `body`'s cable, as the body is swept along it.
    fn line<'l>(&self, body: &'l CableLine) -> Option<&'l [Vec3]> {
        const STEPS: usize = 64;
        let laid = || solidcraft_doc::cable_centreline_now(&self.s.doc, self.s.doc.cable_route(body.route)?, body.corner_radius, STEPS).ok();
        body.line.get_or_init(laid).as_deref()
    }

    /// The bore of clip `clip`, where `cable`'s route runs through it: the box of what a cable up
    /// to a little thicker than the bore, squeezed by it, shares with the clip. `None`: the route
    /// has no anchor on the clip.
    fn through(&self, cable: &CableLine, clip: u64) -> Option<Junction> {
        let doc = &self.s.doc;
        let route = doc.cable_route(cable.route)?;
        let anchors = doc.route_effective_anchors(route)?;
        let on = anchors.iter().find(|a| matches!(a.on, Some(AnchorOn::Clip { id, .. }) if id == clip))?;
        let clip = doc.route_clip(clip)?;
        let centre = anchor_at(self.s, on, false).ok()?;
        let axis = if clip.occurrence.is_empty() { clip.axis } else { turned(&self.s.occurrence_placement(&clip.occurrence).ok()?.world, clip.axis) };
        let eff_od = doc.effective_route_od(route).unwrap_or(clip.bore_id_mm);
        let bore = clip.bore_id_mm.max(eff_od.min(clip.bore_id_mm * 1.15));
        let squeeze = 0.05 + 0.025 * bore;
        let [min, max] = cad_geom::clip_shape::bore_box(centre, axis, bore, clip.width_mm, squeeze)?;
        Some(Junction { label: format!("cable through clip `{}`", clip.name), bounds: Aabb3 { min, max }, margin: 0.0 })
    }

    /// Where the cables of `a` and `b` join: a branch and the route it starts from, two branches
    /// that start from one place, or two cables of which one ends where the other does, at a port
    /// or in a clip. Two cables that both run on through one clip fill the same bore: a clash.
    fn joined(&self, a: &CableLine, b: &CableLine) -> Vec<Junction> {
        let doc = &self.s.doc;
        let (Some(ra), Some(rb)) = (doc.cable_route(a.route), doc.cable_route(b.route)) else { return Vec::new() };
        let half_width = |r: &CableRoute| match r.section {
            Some(RouteSection::Ribbon { width, thickness }) => 0.5 * cad_geom::vector::length([width, thickness, 0.0]),
            None => doc.effective_route_od(r).unwrap_or(0.0) * 0.5,
        };
        let (wa, wb) = (half_width(ra), half_width(rb));
        let meet = |at: Vec3, label: String, margin: f64| {
            let (min, max) = solidcraft_feature_route::junction_box(self.line(a)?, self.line(b)?, wa, wb, at)?;
            Some(Junction { label, bounds: Aabb3 { min, max }, margin })
        };
        // A bundle's conductors and cuffs leave the centreline where they fan out; a plain cable
        // does not.
        let bundled = |r: &CableRoute| !r.wires.is_empty() || r.sheath.is_some() || (r.section.is_none() && !doc.route_netlist.is_empty());
        let fan = if bundled(ra) || bundled(rb) { 0.5 * (wa + wb) + 3.0 } else { 0.0 };

        let split_of = |r: &CableRoute| r.from.and_then(|f| doc.route_resolved_split(f));
        let split = match (split_of(ra), split_of(rb)) {
            (_, Some(split)) if split.0 == ra.id => Some(split),
            (Some(split), _) if split.0 == rb.id => Some(split),
            (Some(x), Some(y)) if x == y => Some(x),
            _ => None,
        };
        let at_split = split.and_then(|(route, anchor)| {
            let parent = doc.cable_route(route)?;
            let at = anchor_at(self.s, &doc.route_split_anchor(RouteBranch { route, anchor })?, false).ok()?;
            meet(at, format!("cable branch junction ({} anchor {anchor})", parent.name), 0.02 * (wa + wb) + fan)
        });
        let mut found: Vec<Junction> = at_split.into_iter().collect();

        let (Some(ends_a), Some(ends_b)) = (doc.route_effective_anchors(ra), doc.route_effective_anchors(rb)) else { return found };
        let is_end = |anchors: &[RouteAnchor], i: usize| i == 0 || i + 1 == anchors.len();
        for (i, one) in ends_a.iter().enumerate() {
            for (k, other) in ends_b.iter().enumerate() {
                let shared = match (one.on, other.on) {
                    (Some(AnchorOn::Clip { id, .. }), Some(AnchorOn::Clip { id: same, .. }))
                        if id == same && (is_end(&ends_a, i) || is_end(&ends_b, k)) =>
                    {
                        doc.route_clip(id).map(|c| (format!("cable transition at clip `{}`", c.name), 0.5 * c.width_mm))
                    }
                    (Some(AnchorOn::Port(id)), Some(AnchorOn::Port(same))) if id == same => {
                        doc.port(id).map(|p| (format!("cable fan-out at port `{}`", p.name), p.stub_mm()))
                    }
                    _ => None,
                };
                if let Some((label, reach)) = shared
                    && let Ok(at) = anchor_at(self.s, one, false)
                {
                    found.extend(meet(at, label, reach + 0.25 * (wa + wb) + 1.5));
                }
            }
        }
        found
    }
}
