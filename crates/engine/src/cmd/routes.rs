//! `route.create`, `route.list`, `route.edit` and `route.delete`: the design's saved cable
//! routes (part of #3719). A route's anchors are kept as the parts they sit on see them —
//! the exact instance path, the component it expects at the leaf, the point in that
//! component's own frame, and the linked sources the anchor was made against — so a part
//! deleted, suppressed, reparented or replaced leaves the anchor broken, named by its
//! index, and the route is never silently shortened or re-bound to another copy.

use serde_json::{Value, json};
use solidcore_record::Vec3;
use solidcraft_doc::routes::{CableRoute, RouteAnchor};

use crate::params::{bad, unique_reference};
use crate::schema::route_check::{MAX_ANCHORS, RouteAnchorParam};
use crate::schema::routes::{
    RouteAnchorBroken, RouteAnchorShown, RouteCreateParams, RouteCreated, RouteDeleteParams, RouteDeleted, RouteEditParams, RouteEdited, RouteListed,
    RouteShown,
};
use crate::{Result, Session};

pub(super) const CREATE_DOC: &str = "anchors: [{occurrence: id|name or occurrence path, point: [x,y,z] world point on it, \
     radius?: mm, round?: true}…] (2…64, in order along the route, as `route.check` takes them); name? (default: Route and the \
     first number no route has); od?: the cable's outside diameter (mm, above 0) → route (its id), name, anchors. Each anchor is \
     resolved to the part it sits on and kept as that part sees it; a part under a linked source also keeps the source's \
     fingerprint, so a re-sourced link breaks the anchor instead of silently moving the point. One undo step";

pub(super) const LIST_DOC: &str = "→ routes: [{route, name, od?, anchors: [{state: at, anchor, occurrence, at: [x,y,z] world} | \
     {state: broken, anchor, reason: path|component|source}]}]: every saved route, each anchor where it sits now or why it \
     cannot be read. Read-only";

pub(super) const EDIT_DOC: &str = "route: id|name; anchors?: [{occurrence, point, radius?, round?}…] (replace them all, \
     `route.create`'s form); name?; od? → route (unchanged), name. One undo step";

pub(super) const DELETE_DOC: &str = "route: id|name → route (the deleted id). One undo step";

/// Why a saved anchor cannot be read.
pub(super) enum Broken {
    /// The occurrence path no longer resolves.
    Path,
    /// The path now places a different component than the anchor was made on.
    Component,
    /// The linked source under the anchor changed.
    Source,
}

impl Broken {
    fn word(&self) -> &'static str {
        match self {
            Broken::Path => "its occurrence path no longer resolves",
            Broken::Component => "the path now places a different component than the anchor was made on",
            Broken::Source => "the linked source under it changed: re-attach the anchor to accept the new source",
        }
    }

    fn reason(&self) -> RouteAnchorBroken {
        match self {
            Broken::Path => RouteAnchorBroken::Path,
            Broken::Component => RouteAnchorBroken::Component,
            Broken::Source => RouteAnchorBroken::Source,
        }
    }
}

/// One saved anchor's world point where `t` places its path — the design's own placements
/// for a check, the ones the view shows for drawing — or why it cannot be read. The link
/// guard is read off `t`'s document, which a scratch shares with the design.
pub(super) fn anchor_at(t: &Session, anchor: &RouteAnchor, shown: bool) -> std::result::Result<Vec3, Broken> {
    if anchor.occurrence.is_empty() {
        if anchor.component != 0 {
            return Err(Broken::Component);
        }
        return Ok(anchor.point);
    }
    let placement = if shown { t.shown_occurrence_placement(&anchor.occurrence) } else { t.occurrence_placement(&anchor.occurrence) }
        .map_err(|_| Broken::Path)?;
    if placement.component != anchor.component {
        return Err(Broken::Component);
    }
    if t.doc.route_sources(&anchor.occurrence) != anchor.sources {
        return Err(Broken::Source);
    }
    Ok(solidcraft_doc::apply_point(&placement.world, anchor.point))
}

/// The saved route `key` names (id or name), with every anchor readable where the design
/// places it: a broken anchor refuses the load, named with its index and reason.
pub(super) fn saved_route(s: &Session, key: &Value, cmd: &str) -> Result<CableRoute> {
    let route = s.doc.assembly.routes.get(route_index(s, key, cmd)?).cloned().ok_or_else(|| bad(cmd, "the route was deleted while it was read"))?;
    let mut t = s.scratch();
    t.clear_pending_moves();
    for (i, anchor) in route.anchors.iter().enumerate() {
        anchor_at(&t, anchor, false).map_err(|broken| bad(cmd, format!("route `{}` anchor {i} is broken: {}", route.name, broken.word())))?;
    }
    Ok(route)
}

/// A saved route's radii and rounded corners, with the same words as ad-hoc anchors: the
/// corners `round` marks only between two spans, each with a radius of its own or the
/// default the call gives.
pub(super) fn saved_rounding(route: &CableRoute, default_radius: Option<f64>, cmd: &str) -> Result<(Vec<Option<f64>>, Vec<(usize, f64)>)> {
    if route.anchors.len() < 2 || route.anchors.len() > MAX_ANCHORS {
        return Err(bad(cmd, format!("route `{}` lists 2…{MAX_ANCHORS} anchors along it", route.name)));
    }
    let radii = route.anchors.iter().map(|anchor| anchor.radius.or(default_radius)).collect::<Vec<_>>();
    let mut corners = Vec::new();
    for (i, anchor) in route.anchors.iter().enumerate() {
        if !anchor.round {
            continue;
        }
        if i == 0 || i + 1 == route.anchors.len() {
            return Err(bad(cmd, format!("route `{}` anchor {i} is an end of the route: `round` marks a corner between two spans", route.name)));
        }
        let Some(r) = radii.get(i).copied().flatten() else {
            return Err(bad(cmd, format!("route `{}` anchor {i} is marked `round` with no bend radius: give `radius` for the route", route.name)));
        };
        corners.push((i, r));
    }
    Ok((radii, corners))
}

/// The index in the design's routes of the route `p`'s `route` names (id or name).
fn route_index(s: &Session, key: &Value, cmd: &str) -> Result<usize> {
    let (key, numeric) = match key {
        Value::Number(n) => (n.to_string(), true),
        Value::String(x) => (x.clone(), false),
        _ => return Err(bad(cmd, "`route` must be an id or a name")),
    };
    unique_reference(
        cmd,
        "route",
        &key,
        s.doc
            .assembly
            .routes
            .iter()
            .enumerate()
            .filter(|(_, route)| route.id.to_string() == key || (!numeric && route.name == key))
            .map(|(i, route)| (route.id, i)),
    )?
    .ok_or_else(|| bad(cmd, format!("no route `{key}`")))
}

/// One anchor being made, in `route.check`'s form, resolved to what a design saves: the
/// exact placement the point sits on, the component the path's leaf is expected to place,
/// the point in that component's own frame, and the linked sources the anchor is made
/// against — a link whose source carries no fingerprint is refused, for want of anything to
/// check it against.
fn make_anchor(s: &Session, given: &RouteAnchorParam, cmd: &str) -> Result<RouteAnchor> {
    let call = json!({
        "occurrence": given.occurrence.clone().unwrap_or(Value::Null),
        "point": given.point.clone().unwrap_or(Value::Null),
    });
    let (path, local) = super::traced_point(s, &call, cmd)?;
    let mut t = s.scratch();
    t.clear_pending_moves();
    let component = if path.is_empty() { 0 } else { t.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?.component };
    let sources = s.doc.route_sources(&path);
    if let Some(source) = sources.iter().find(|source| source.fingerprint.is_none()) {
        return Err(bad(
            cmd,
            format!(
                "the anchor sits under a linked source that carries no fingerprint (component {}): attach it to a native part, or update the link first",
                source.link
            ),
        ));
    }
    Ok(RouteAnchor { occurrence: path, component, point: local, radius: given.radius, round: given.round, sources })
}

impl Session {
    /// The saved routes the view draws, at the pose the world shows: each healthy route's
    /// centreline — its marked corners' arcs where they construct and fit at that pose,
    /// else its anchors' own polyline — while a route with a broken anchor is left out
    /// until it is repaired. The anchors ride the placements the view shows, as the
    /// component origins do.
    pub fn shown_routes(&self) -> Vec<(String, Vec<Vec3>)> {
        const STEPS: usize = 16;
        let mut out = Vec::with_capacity(self.doc.assembly.routes.len());
        for route in &self.doc.assembly.routes {
            // Every anchor resolves, or the route draws nothing: a partial line would stand
            // for a part of the route the design no longer has.
            let points: Option<Vec<Vec3>> = route.anchors.iter().map(|anchor| anchor_at(self, anchor, true).ok()).collect();
            let Some(points) = points else { continue };
            let corners: Vec<(usize, f64)> = route
                .anchors
                .iter()
                .enumerate()
                .filter_map(|(i, anchor)| anchor.round.then_some(anchor.radius).flatten().map(|radius| (i, radius)))
                .collect();
            let line = solidcraft_feature_route::centreline(&points, &corners, STEPS).unwrap_or(points);
            out.push((route.name.clone(), line));
        }
        out
    }
}

pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.create";
    let params: RouteCreateParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    super::route_check::anchors_and_corners(&params.anchors, None, cmd)?;
    let od = super::route_check::radius(params.od, cmd, "`od`")?;
    let anchors = params.anchors.iter().map(|anchor| make_anchor(s, anchor, cmd)).collect::<Result<Vec<_>>>()?;
    let count = anchors.len();
    let id = s.doc_mut().allocate_id()?;
    let name = params.name.clone().unwrap_or_else(|| super::free_name("Route", s.doc.assembly.routes.iter().map(|route| route.name.as_str())));
    s.doc_mut().assembly.routes.push(CableRoute { id, name: name.clone(), anchors, od });
    super::typed_reply(cmd, RouteCreated { route: id, name, anchors: count, param_warnings: Vec::new() })
}

pub(super) fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let cmd = "route.list";
    let mut t = s.scratch();
    t.clear_pending_moves();
    let routes = s
        .doc
        .assembly
        .routes
        .iter()
        .map(|route| RouteShown {
            route: route.id,
            name: route.name.clone(),
            od: route.od,
            anchors: route
                .anchors
                .iter()
                .enumerate()
                .map(|(i, anchor)| match anchor_at(&t, anchor, false) {
                    Ok(at) => RouteAnchorShown::At {
                        anchor: i,
                        occurrence: if anchor.occurrence.is_empty() {
                            "root".to_string()
                        } else {
                            t.doc.occurrences.iter().find(|o| Some(&o.id) == anchor.occurrence.last()).map(|o| o.name.clone()).unwrap_or_default()
                        },
                        at: [at.x, at.y, at.z],
                    },
                    Err(broken) => RouteAnchorShown::Broken { anchor: i, reason: broken.reason() },
                })
                .collect(),
        })
        .collect();
    super::typed_reply(cmd, RouteListed { routes, param_warnings: Vec::new() })
}

pub(super) fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.edit";
    let params: RouteEditParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let key = params.route.clone().ok_or_else(|| bad(cmd, "`route` must be an id or a name"))?;
    let index = route_index(s, &key, cmd)?;
    if let Some(anchors) = &params.anchors {
        super::route_check::anchors_and_corners(anchors, None, cmd)?;
        let made = anchors.iter().map(|anchor| make_anchor(s, anchor, cmd)).collect::<Result<Vec<_>>>()?;
        let route = &mut s.doc_mut().assembly.routes[index];
        route.anchors = made;
    }
    if let Some(name) = params.name.as_deref().filter(|name| !name.trim().is_empty()) {
        s.doc_mut().assembly.routes[index].name = name.to_string();
    }
    if let Some(od) = params.od {
        s.doc_mut().assembly.routes[index].od = super::route_check::radius(Some(od), cmd, "`od`")?;
    }
    let route = &s.doc.assembly.routes[index];
    super::typed_reply(cmd, RouteEdited { route: route.id, name: route.name.clone(), param_warnings: Vec::new() })
}

pub(super) fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.delete";
    let params: RouteDeleteParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let key = params.route.clone().ok_or_else(|| bad(cmd, "`route` must be an id or a name"))?;
    let index = route_index(s, &key, cmd)?;
    let id = s.doc.assembly.routes[index].id;
    s.doc_mut().assembly.routes.remove(index);
    super::typed_reply(cmd, RouteDeleted { route: id, param_warnings: Vec::new() })
}
