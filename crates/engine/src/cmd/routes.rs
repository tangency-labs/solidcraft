//! `route.create`, `route.list`, `route.edit` and `route.delete`: the design's saved cable
//! routes (part of #3719). A route's anchors are kept as the parts they sit on see them —
//! the exact instance path, the component it expects at the leaf, the point in that
//! component's own frame, and the linked sources the anchor was made against — so a part
//! deleted, suppressed, reparented or replaced leaves the anchor broken, named by its
//! index, and the route is never silently shortened or re-bound to another copy.

use std::cell::OnceCell;
use std::collections::HashMap;

use cad_geom::affine::greatest_shift;
use cad_geom::cable_split::{departure, junction_box, ribbon_radius};
use cad_geom::lean_geom::{GuideProfile, LeanWall, normal_share};
use serde_json::{Value, json};
use solidcraft_doc::routes::{
    AcceptedInstallation, AcceptedSpan, BranchStart, CableRoute, RouteAnchor, RouteBranch, RouteLay, RouteSection, RouteSheath, RouteSupport,
    RouteWire, SheathKind,
};
use solidcraft_feature_route::bundle::MAX_CONDUCTORS;
use solidcraft_feature_route::wire_table::{WireGauge, wire_color};
use solidcraft_geom::{Aabb3, Vec3Geom};
use solidcraft_kernel::{self as kernel, BodyDistance, EdgeCurveKind, FaceSurface};

use crate::params::{bad, unique_reference, vec3};
use crate::schema::route_check::RouteAnchorParam;
use crate::schema::route_check::RouteGuideParam;
use crate::schema::routes::{
    RouteAcceptParams, RouteAccepted, RouteAcceptedListed, RouteAnchorBroken, RouteAnchorShown, RouteBodyParams, RouteBranchListed, RouteBranchParam,
    RouteCreateParams, RouteCreated, RouteDeleteParams, RouteDeleted, RouteEditParams, RouteEdited, RouteGuideReadParams, RouteGuideShown,
    RouteGuided, RouteLayParam, RouteListed, RouteSectionParam, RouteSheathKindParam, RouteSheathParam, RouteShown, RouteSupportShown,
    RouteWireParam,
};
use crate::{Result, Session, Vec3};

use super::route_check::{Bends, anchor_count, radius};

pub(super) const CREATE_DOC: &str = "anchors: [{occurrence: id|name or occurrence path, point: [x,y,z] world point on it, \
     radius?: mm, round?: true}…] (2…64, or 1…63 after the split when `from` is given, in order along the route, as `route.check` takes them); \
     from?: {route: id|name, anchor: index} (start this route as a branch from an existing route's anchor: anchor 0 follows that parent anchor whenever the parent or assembly moves; not one that is `round` or `slides`); \
     name? (default: Route and the first number no route has); od?: the cable's outside diameter (mm, above 0) → route (its id), name, anchors. Each anchor is \
     resolved to the part as shown and kept in that part's local coordinates. A component name must select one placement. If an \
     occurrence has several parent placements, give the full occurrence path. A rounded corner needs its own `radius`. A part under a linked source also keeps the source's \
     fingerprint, so a re-sourced link breaks the anchor instead of silently moving the point. A cable of a set length: lengths?: [mm, one a span] or cut_length?: mm (shared out over the spans as laid at the pose shown), with each anchor's direction?: [x,y,z] (the cable's world direction there, which turns with the part) and slides?: true (a ring or guide, not a tie; corners only); `route.check` then solves the shape the cable takes. A route with lengths passes through every anchor: `round` is refused with them. A flat cable (ribbon): section?: {kind: ribbon, width, thickness} (mm; no `od`, no \
     lengths), with each anchor's normal?: [x,y,z] (the ribbon's face normal there, world, turning with the part): its face is held \
      at those anchors and along each rounded corner (flat around the bend without a normal), and twists evenly between them. \
     guide?: {occurrence, point: [x,y,z] on the edge before rounding, along: [x,y,z] pointing over the edge, normal: [x,y,z] out of \
     the support face, radius: mm} — the rounded corner the installed cable wraps (the guide `route.check` reads): solving, \
     `route.accept` and the Cable body keep the cable around it as the parts move — pushed, never pulled. Needs `od` and \
     `lengths` or `cut_length`; not with a ribbon `section`. A bundle: wires?: [{gauge: \"22 AWG\"|\"0.5 mm2\", id?, insulation?, \
     color?: IEC 60757 code, od_mm?, shielded?}…] (1…1024; the route's thickness then comes from them and `od` is not read), \
     lay?: {kind: parallel|twisted|braided, pitch_mm?}, sheath?: {kind: pet_braid|corrugated_loom|heatshrink|tape|pvc_sleeve|custom, \
     wall_mm?, color?, bare_ends_mm?: [start, end], windows_mm?: [[from, to]…] peeled open, cuff_mm?} (round the wires, or the one \
     cable of `od`) → also effective_od_mm, wire_count. One undo step";

pub(super) const LIST_DOC: &str = "→ routes: [{route, name, od?, effective_od_mm?, wire_count?, wires?, lay?, sheath?, section?, from?, branches?, segment_length_mm?, conductor_length_mm?, anchors: [{state: at, anchor, occurrence: name, path, at: [x,y,z] world, radius?, round, direction?, slides, normal?} | \
     {state: broken, anchor, reason: path|point|component|source|parent}], support?: {state: at, occurrence, path, at, along, normal, radius} | \
     {state: broken, reason}}]: every saved route, each anchor where it sits now or why it cannot be read, its rounded \
     support where it sits, plus breakout parent/child links and per-branch and end-to-end conductor lengths. Use `path` as `occurrence` and `at` as `point` when reusing a listed anchor. Read-only";

pub(super) const EDIT_DOC: &str = "route: id|name; anchors?: [{occurrence, point, radius?, round?}…] (replace them all, \
     `route.create`'s form); from? ({route, anchor} to branch from a parent anchor, null to detach; omit to keep); a branch of this route stays with the place it starts from as anchors are added, taken out or reordered, and goes with that anchor when it is moved; an edit that takes it out, or makes it `round` or `slides`, is refused; name?; od? (null clears the diameter; omit to keep it); lengths? (null clears them; omit to keep \
     them) or cut_length? (shared out over the spans as laid at the pose shown); section? (null clears it; omit to keep it); \
     guide? (null clears the support; omit to keep it; changing it clears the acceptance); \
     wires? (replace them all), lay?, sheath? (`route.create`'s forms; null clears each; omit to keep it) → \
     route (unchanged), name, effective_od_mm?, wire_count?. One undo step";

pub(super) const GUIDE_DOC: &str = "route: id|name; edge: [x,y,z] a world point within 0.001 mm of just one edge as shown. \
     Pick an end arc or tangent edge of an outside quarter round to read its radius, or a sharp convex right angle with \
     radius: mm for a virtual round (the part stays sharp). flip?: true swaps the two face directions, not the obstacle. \
     The guide extends indefinitely along the edge. It does not set a minimum cable bend radius or check the part for \
     interference: use `route.check` with `solved_against`. Needs the route's `od` and `lengths`. \
     → route, name, guide: {occurrence, point, normal, along, radius}. Kept like `route.edit`'s `guide`. One undo step";

pub(super) const BODY_DOC: &str = "route: id|name (a route with its od or wires, or a ribbon section); name?, body_name? → the Cable \
feature: the route's cable swept where the parts are placed, rebuilt as joints move them. A route with lengths lays the shape \
route.check solves; one without, its anchors with their rounded corners; corner_radius? (mm, a route without lengths) also \
rounds every corner it leaves sharp, for the body only, smaller where that does not fit (named in the warning). A ribbon \
sweeps its rectangle, its face turned as its anchors hold it. A route with wires or a sheath gives one body a wire, in its \
colour, and one each sleeve and cuff; a branch's wires go on from the trunk's of the same id. Top assembly only";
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
}

impl Broken {
    fn word(&self) -> &'static str {
        match self {
            Broken::Path => "its occurrence path no longer resolves",
            Broken::Point => "its world point is not finite",
            Broken::Component => "the path now places a different component than the anchor was made on",
            Broken::Source => "the linked source under it changed or could not be verified: update the link or re-attach the anchor",
        }
    }

    fn reason(&self) -> RouteAnchorBroken {
        match self {
            Broken::Path => RouteAnchorBroken::Path,
            Broken::Point => RouteAnchorBroken::Point,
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
    anchor_at(t, anchor, false).map_err(|broken| bad(cmd, format!("route `{}` anchor {index} is broken: {}", route.name, broken.word())))
}

/// Read a saved support, naming the route and the break when that fails: the same identity
/// guard the listing, the acceptance and the Cable body read.
pub(super) fn saved_support_at(t: &Session, route: &CableRoute, support: &RouteSupport, cmd: &str) -> Result<(Vec3, Vec3, Vec3)> {
    support_at(t, support, false).map_err(|broken| bad(cmd, format!("route `{}`'s rounded guide is broken: {}", route.name, broken.word())))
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
            .cable_routes
            .iter()
            .enumerate()
            .filter(|(_, route)| route.id.to_string() == key || (!numeric && route.name == key))
            .map(|(i, route)| (route.id, i)),
    )?
    .ok_or_else(|| bad(cmd, format!("no route `{key}`")))
}

/// The id of the saved route `key` names (an id or a name), as `route_index` finds it.
pub(crate) fn route_id(s: &Session, key: &Value, cmd: &str) -> Result<u64> {
    route_index(s, key, cmd).map(|i| s.doc.cable_routes[i].id)
}

/// A saved anchor needs one exact placement. An occurrence reference selects that leaf
/// under every placement of its parent. A component reference selects every placement of
/// the component itself, not the first occurrence as in an ad-hoc check.
fn exact_anchor_path(s: &Session, given: &Value, cmd: &str) -> Result<Vec<u64>> {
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
    let direction = given.direction.map(|d| Vec3::new(d[0], d[1], d[2]));
    let normal = given.normal.map(|d| Vec3::new(d[0], d[1], d[2]));
    let (component, local, direction, normal) = if path.is_empty() {
        (0, at, direction, normal)
    } else {
        let placement = s.shown_occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
        let inverse = solidcraft_doc::mat_inverse(&placement.world)
            .ok_or_else(|| bad(cmd, "cannot convert `point` into the occurrence's local coordinates"))?;
        let local = Some(solidcraft_doc::apply_point(&inverse, at))
            .filter(|p| p.is_finite())
            .ok_or_else(|| bad(cmd, "cannot convert `point` into the occurrence's local coordinates"))?;
        (placement.component, local, direction.map(|d| turned(&inverse, d)), normal.map(|d| turned(&inverse, d)))
    };
    let direction = direction
        .map(|d| {
            solidcraft_feature_route::shape::unit_direction(d).ok_or_else(|| bad(cmd, "an anchor's `direction` must be [x, y, z] of some length"))
        })
        .transpose()?;
    let normal = normal
        .map(|d| solidcraft_feature_route::shape::unit_direction(d).ok_or_else(|| bad(cmd, "an anchor's `normal` must be [x, y, z] of some length")))
        .transpose()?;
    let sources = s.doc.route_sources(&path);
    if let Some(source) = sources.iter().find(|source| !source.is_known()) {
        return Err(bad(
            cmd,
            format!(
                "cannot verify the anchor's linked source and exact imported bodies (component {}): attach it to a local part, or update the link first",
                source.link
            ),
        ));
    }
    Ok(RouteAnchor {
        occurrence: path,
        component,
        point: local,
        radius: given.radius,
        round: given.round,
        direction,
        slides: given.slides,
        normal,
        sources,
    })
}

/// A direction carried through a placement: the matrix's turn alone, without its move.
pub(super) fn turned(m: &solidcraft_doc::Mat, d: Vec3) -> Vec3 {
    solidcraft_doc::apply_vector(m, d)
}

/// A saved anchor's direction as a world direction at the shown placement, if it resolves.
fn shown_direction(s: &Session, anchor: &RouteAnchor, d: Vec3) -> Option<Vec3> {
    if anchor.occurrence.is_empty() {
        return Some(d);
    }
    s.shown_occurrence_placement(&anchor.occurrence).ok().map(|placement| turned(&placement.world, d))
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
fn reaches(anchors: &[RouteAnchor], lengths: &[f64], points: &[Vec3], cmd: &str) -> Result<()> {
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

/// A colour code as the design saves it, refused when it names no colour.
fn color_code(given: &str, cmd: &str, what: impl std::fmt::Display) -> Result<String> {
    let code = given.trim();
    if wire_color(code).is_none() {
        return Err(bad(cmd, format!("{what} must be an IEC 60757 colour code such as `RD`, `BK` or `GNYE`, not `{code}`")));
    }
    Ok(code.to_string())
}

/// The wires a route carries, as the design saves them.
fn wires_of(given: Vec<RouteWireParam>, cmd: &str) -> Result<Vec<RouteWire>> {
    if given.len() > MAX_CONDUCTORS {
        return Err(bad(cmd, format!("a route carries at most {MAX_CONDUCTORS} `wires`")));
    }
    let mut ids = std::collections::BTreeSet::new();
    given
        .into_iter()
        .enumerate()
        .map(|(i, wire)| {
            let id = wire.id.as_deref().map(str::trim).filter(|id| !id.is_empty()).map_or_else(|| format!("W{}", i + 1), str::to_string);
            if !ids.insert(id.clone()) {
                return Err(bad(cmd, format!("two `wires` are called `{id}`: give each its own `id`")));
            }
            let gauge = wire.gauge.trim().to_string();
            if WireGauge::parse(&gauge).is_none() {
                return Err(bad(cmd, format!("wire `{id}`'s `gauge` must be 0 to 36 AWG, or above 0 and at most 60 mm2, not `{gauge}`")));
            }
            if wire.od_mm.is_some_and(|od| !(od > 0.0 && od <= 1000.0)) {
                return Err(bad(cmd, format!("wire `{id}`'s `od_mm` must be above 0 and at most 1000 mm")));
            }
            let color = match wire.color.as_deref() {
                Some(given) => color_code(given, cmd, format_args!("wire `{id}`'s `color`"))?,
                None => RouteWire::black(),
            };
            let insulation = wire.insulation.map(|name| name.trim().to_string()).filter(|name| !name.is_empty());
            Ok(RouteWire { id, gauge, insulation, color, od_mm: wire.od_mm, shielded: wire.shielded })
        })
        .collect()
}

/// How a route's wires run, as the design saves it.
fn lay_of(given: RouteLayParam, cmd: &str) -> Result<RouteLay> {
    let pitch = |pitch_mm: Option<f64>| match pitch_mm {
        Some(pitch) if !(pitch > 0.0 && pitch <= 1e6) => Err(bad(cmd, "`lay`'s `pitch_mm` must be above 0 and at most 1e6 mm")),
        pitch => Ok(pitch),
    };
    Ok(match given {
        RouteLayParam::Parallel => RouteLay::Parallel,
        RouteLayParam::Twisted { pitch_mm } => RouteLay::Twisted { pitch_mm: pitch(pitch_mm)? },
        RouteLayParam::Braided { pitch_mm } => RouteLay::Braided { pitch_mm: pitch(pitch_mm)? },
    })
}

/// A route's sheath, as the design saves it.
fn sheath_of(given: RouteSheathParam, cmd: &str) -> Result<RouteSheath> {
    const MOST_WINDOWS: usize = 64;
    let length = |mm: f64| (0.0..=1e6).contains(&mm);
    if given.wall_mm.is_some_and(|wall| !(0.0..=100.0).contains(&wall)) {
        return Err(bad(cmd, "`sheath`'s `wall_mm` must be 0 to 100 mm"));
    }
    if !given.bare_ends_mm.into_iter().all(length) || !length(given.cuff_mm) {
        return Err(bad(cmd, "`sheath`'s `bare_ends_mm` and `cuff_mm` must be 0 to 1e6 mm"));
    }
    if given.windows_mm.len() > MOST_WINDOWS {
        return Err(bad(cmd, format!("`sheath` takes at most {MOST_WINDOWS} `windows_mm`")));
    }
    if !given.windows_mm.iter().all(|&[from, to]| length(from) && length(to) && from < to) {
        return Err(bad(cmd, "each of `sheath`'s `windows_mm` must be [from, to] along the route, 0 to 1e6 mm, `from` before `to`"));
    }
    let kind = match given.kind {
        RouteSheathKindParam::PetBraid => SheathKind::PetBraid,
        RouteSheathKindParam::CorrugatedLoom => SheathKind::CorrugatedLoom,
        RouteSheathKindParam::Heatshrink => SheathKind::Heatshrink,
        RouteSheathKindParam::Tape => SheathKind::Tape,
        RouteSheathKindParam::PvcSleeve => SheathKind::PvcSleeve,
        RouteSheathKindParam::Custom => SheathKind::Custom,
    };
    let color = given.color.map(|code| color_code(&code, cmd, "`sheath`'s `color`")).transpose()?;
    Ok(RouteSheath { kind, wall_mm: given.wall_mm, color, bare_ends_mm: given.bare_ends_mm, windows_mm: given.windows_mm, cuff_mm: given.cuff_mm })
}

/// A saved wire as a listing gives it back.
fn wire_param(wire: &RouteWire) -> RouteWireParam {
    let RouteWire { id, gauge, insulation, color, od_mm, shielded } = wire.clone();
    RouteWireParam { id: Some(id), gauge, insulation, color: Some(color), od_mm, shielded }
}

/// How the saved wires run, as a listing gives it back.
fn lay_param(lay: RouteLay) -> RouteLayParam {
    match lay {
        RouteLay::Parallel => RouteLayParam::Parallel,
        RouteLay::Twisted { pitch_mm } => RouteLayParam::Twisted { pitch_mm },
        RouteLay::Braided { pitch_mm } => RouteLayParam::Braided { pitch_mm },
    }
}

/// A saved sheath as a listing gives it back.
fn sheath_param(sheath: &RouteSheath) -> RouteSheathParam {
    let RouteSheath { kind, wall_mm, color, bare_ends_mm, windows_mm, cuff_mm } = sheath.clone();
    let kind = match kind {
        SheathKind::PetBraid => RouteSheathKindParam::PetBraid,
        SheathKind::CorrugatedLoom => RouteSheathKindParam::CorrugatedLoom,
        SheathKind::Heatshrink => RouteSheathKindParam::Heatshrink,
        SheathKind::Tape => RouteSheathKindParam::Tape,
        SheathKind::PvcSleeve => RouteSheathKindParam::PvcSleeve,
        SheathKind::Custom => RouteSheathKindParam::Custom,
    };
    RouteSheathParam { kind, wall_mm, color, bare_ends_mm, windows_mm, cuff_mm }
}

/// What a reply says of a route with wires or a sheath: how thick it is, and its count of wires.
pub(super) fn bundle_size(route: &CableRoute) -> (Option<f64>, Option<usize>) {
    let wires = route.wires.len();
    (route.effective_od().filter(|_| route.is_bundle()), (wires > 0).then_some(wires))
}

/// What a route as it would be saved asks of its wires and sheath.
fn bundle_inputs(route: &CableRoute, cmd: &str) -> Result<()> {
    if route.section.is_some() && (route.is_bundle() || route.lay.is_some()) {
        return Err(bad(cmd, "a flat (ribbon) route carries no `wires`, `lay` or `sheath`: leave them out, or the `section` off"));
    }
    if !route.wires.is_empty() {
        route.core_od().map_err(|e| bad(cmd, format!("the `wires` cannot be laid: {e}")))?;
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
        for route in self.doc.cable_routes.iter().filter(|r| !self.visibility.hidden_routes.contains(&r.id)) {
            let Some(effective) = self.doc.route_effective_anchors(route) else { continue };
            let Ok(bends) = Bends::saved(&effective, None, &route.name, "route.show") else { continue };
            // Every anchor resolves, or the route draws nothing: a partial line would stand
            // for a part of the route the design no longer has.
            let points: Option<Vec<Vec3>> = effective.iter().map(|anchor| anchor_at(self, anchor, true).ok()).collect();
            let Some(points) = points else { continue };
            let line = if bends.corners.is_empty() {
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
    if let Some(why) = unfixed(split) {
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
fn carried_splits(s: &Session, route: &CableRoute, new: &[RouteAnchor], inherited: bool, cmd: &str) -> Result<Vec<(u64, usize)>> {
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
/// parent start anchor when `from` is present.
fn combine_effective_anchors(s: &Session, from: Option<RouteBranch>, own: &[RouteAnchor], cmd: &str) -> Result<Vec<RouteAnchor>> {
    match from {
        None => Ok(own.to_vec()),
        Some(branch) => {
            let start = s.doc.route_branch_anchor(branch).ok_or_else(|| bad(cmd, "the parent route or split anchor in `from` cannot be resolved"))?;
            let mut out = Vec::with_capacity(own.len() + 1);
            out.push(start);
            out.extend(own.iter().cloned());
            Ok(out)
        }
    }
}

/// A saved route's physical prefix length up to anchor `up_to` (inclusive) at the shown pose,
/// in mm ([`laid_prefix`]). `None` when any anchor is broken or a rounded bend does not fit.
fn shown_prefix_length(s: &Session, route: &CableRoute, up_to: usize) -> Option<f64> {
    let effective = s.doc.route_effective_anchors(route)?;
    let points: Vec<Vec3> = effective.iter().map(|a| anchor_at(s, a, true).ok()).collect::<Option<_>>()?;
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
    if params.anchors.iter().any(|a| a.occurrence.is_none() || a.point.is_none()) {
        return Err(bad(cmd, "each anchor needs `occurrence` and `point`"));
    }
    let od = radius(params.od, cmd, "`od`")?;
    // Counted before any is read: a list of any length is refused at once.
    anchor_count(params.anchors.len().saturating_add(usize::from(from.is_some())), None, cmd)?;
    let own_anchors = params.anchors.iter().map(|anchor| make_anchor(s, anchor, cmd)).collect::<Result<Vec<_>>>()?;
    let effective = combine_effective_anchors(s, from, &own_anchors, cmd)?;
    Bends::saved_effective(&effective, None, None, cmd)?;
    let section = params.section.map(|given| section_of(given, cmd)).transpose()?;
    let guide = params.guide.map(|given| make_support(s, given, cmd)).transpose()?;
    let normals_given = params.anchors.iter().any(|anchor| anchor.normal.is_some());
    let given_lengths = (params.lengths.is_some() || params.cut_length.is_some()).then_some(&[][..]);
    section_inputs(section.as_ref(), od, given_lengths, normals_given, cmd)?;
    let lengths = cable_lengths(s, &effective, params.lengths, params.cut_length, cmd)?;
    shape_inputs(&flags(&effective), lengths.as_deref(), cmd)?;
    let count = effective.len();
    let name = params.name.clone().unwrap_or_else(|| super::free_name("Route", s.doc.cable_routes.iter().map(|route| route.name.as_str())));
    let mut route = CableRoute {
        id: 0,
        name: name.clone(),
        anchors: own_anchors,
        from,
        od,
        lengths,
        section,
        support: guide,
        accepted: None,
        wires: params.wires.map(|given| wires_of(given, cmd)).transpose()?.unwrap_or_default(),
        lay: params.lay.map(|given| lay_of(given, cmd)).transpose()?,
        sheath: params.sheath.map(|given| sheath_of(given, cmd)).transpose()?,
    };
    bundle_inputs(&route, cmd)?;
    guide_inputs(&route, cmd)?;
    let (effective_od_mm, wire_count) = bundle_size(&route);
    let id = s.doc_mut().allocate_id()?;
    route.id = id;
    s.doc_mut().cable_routes.push(route);
    super::typed_reply(cmd, RouteCreated { route: id, name, anchors: count, effective_od_mm, wire_count, param_warnings: Vec::new() })
}

/// A support as the design saves it, from `route.check`'s guide form: resolved to the part
/// as shown, like an anchor — the exact placement, the point and directions in the
/// occurrence's own frame, and the linked sources the support is made against.
fn make_support(s: &Session, given: RouteGuideParam, cmd: &str) -> Result<RouteSupport> {
    let occurrence = given.occurrence.as_ref().ok_or_else(|| bad(cmd, "a `guide` needs `occurrence` and `point`"))?;
    let path = exact_anchor_path(s, occurrence, cmd)?;
    let at = given.point.as_ref().and_then(vec3).ok_or_else(|| bad(cmd, "`point` must be [x, y, z], a world point"))?;
    let unit = |field: &str, d: [f64; 3]| -> Result<Vec3> {
        solidcraft_feature_route::shape::unit_direction(Vec3::new(d[0], d[1], d[2]))
            .ok_or_else(|| bad(cmd, format!("a `guide`'s `{field}` must be [x, y, z] of some length")))
    };
    let along = unit("along", given.along.ok_or_else(|| bad(cmd, "a `guide` needs its `along`"))?)?;
    let normal = unit("normal", given.normal.ok_or_else(|| bad(cmd, "a `guide` needs its `normal`"))?)?;
    let radius = radius(given.radius, cmd, "a `guide`'s `radius`")?.unwrap_or(0.0);
    if !radius.is_finite() || radius <= 0.0 || radius > 1e6 {
        return Err(bad(cmd, "a `guide`'s `radius` must be above 0 and at most 1e6 mm"));
    }
    let (component, point, along, normal) = if path.is_empty() {
        (0, at, along, normal)
    } else {
        let placement = s.shown_occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
        let inverse = solidcraft_doc::mat_inverse(&placement.world)
            .ok_or_else(|| bad(cmd, "cannot convert the `guide` into the occurrence's local coordinates"))?;
        let point = Some(solidcraft_doc::apply_point(&inverse, at))
            .filter(|p| p.is_finite())
            .ok_or_else(|| bad(cmd, "cannot convert the `guide` into the occurrence's local coordinates"))?;
        (placement.component, point, turned(&inverse, along), turned(&inverse, normal))
    };
    let sources = s.doc.route_sources(&path);
    if let Some(source) = sources.iter().find(|source| !source.is_known()) {
        return Err(bad(
            cmd,
            format!(
                "cannot verify the `guide`'s linked source and exact imported bodies (component {}): attach it to a local part, or update the link first",
                source.link
            ),
        ));
    }
    Ok(RouteSupport { occurrence: path, component, point, along, normal, radius, sources })
}

/// What a route's guide asks of the rest: the support holds the solved shape, so the route
/// needs its diameter and its lengths, and a ribbon (whose shape is not solved) takes none.
fn guide_inputs(route: &CableRoute, cmd: &str) -> Result<()> {
    let Some(guide) = &route.support else { return Ok(()) };
    let od = route.effective_od();
    if route.section.is_none() && od.is_none() {
        return Err(bad(cmd, "a `guide` holds the centreline a cable radius off the surface: give the route its `od`"));
    }
    if route.lengths.is_none() {
        return Err(bad(cmd, "a `guide` holds the solved shape: give the route `lengths` or `cut_length`"));
    }
    if route.section.is_some() {
        return Err(bad(cmd, "a ribbon route's shape is not solved yet: leave `guide` out, or the `section` off"));
    }
    // The guide as the solve will build it: the directions' relationship and the radius are
    // checked here, so nothing is saved that `route.check` and `route.accept` would refuse.
    GuideProfile::over_edge(guide.point, guide.along, guide.normal, guide.radius, od.unwrap_or(0.0) / 2.0)
        .ok_or_else(|| bad(cmd, "a `guide`'s `along` must be perpendicular to its `normal`"))?;
    Ok(())
}

/// A saved support's corner and directions in the world at the shown placement, or why it
/// cannot be read.
fn support_at(t: &Session, support: &RouteSupport, shown: bool) -> std::result::Result<(Vec3, Vec3, Vec3), Broken> {
    if support.occurrence.is_empty() {
        if support.component != 0 {
            return Err(Broken::Component);
        }
        let ok = |p: Vec3| p.is_finite();
        return match (ok(support.point), ok(support.along), ok(support.normal)) {
            (true, true, true) => Ok((support.point, support.along, support.normal)),
            _ => Err(Broken::Point),
        };
    }
    let placement = if shown { t.shown_occurrence_placement(&support.occurrence) } else { t.occurrence_placement(&support.occurrence) }
        .map_err(|_| Broken::Path)?;
    if placement.component != support.component {
        return Err(Broken::Component);
    }
    let sources = t.doc.route_sources(&support.occurrence);
    if sources.iter().any(|source| !source.is_known()) || sources != support.sources {
        return Err(Broken::Source);
    }
    let point = solidcraft_doc::apply_point(&placement.world, support.point);
    let turned = |d: Vec3| turned(&placement.world, d);
    let (along, normal) = (turned(support.along), turned(support.normal));
    match (point.is_finite(), along.is_finite(), normal.is_finite()) {
        (true, true, true) => Ok((point, along, normal)),
        _ => Err(Broken::Point),
    }
}

pub(super) fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let cmd = "route.list";
    let anchor_shown = |route: &CableRoute, i: usize, anchor: &RouteAnchor| match anchor_at(s, anchor, true) {
        Ok(at) => RouteAnchorShown::At {
            anchor: i,
            occurrence: if anchor.occurrence.is_empty() {
                "root".to_string()
            } else {
                s.doc.occurrences.iter().find(|o| Some(&o.id) == anchor.occurrence.last()).map(|o| o.name.clone()).unwrap_or_default()
            },
            path: anchor.occurrence.clone(),
            at: [at.x, at.y, at.z],
            radius: anchor.radius,
            round: anchor.round,
            direction: anchor.direction.and_then(|d| shown_direction(s, anchor, d)).map(|d| [d.x, d.y, d.z]),
            slides: anchor.slides,
            // A round route reads no normals: one kept from a ribbon it was stays saved, unlisted.
            normal: anchor.normal.filter(|_| route.section.is_some()).and_then(|d| shown_direction(s, anchor, d)).map(|d| [d.x, d.y, d.z]),
        },
        Err(broken) => RouteAnchorShown::Broken { anchor: i, reason: broken.reason() },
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
                    anchors.push(RouteAnchorShown::Broken { anchor: 0, reason: RouteAnchorBroken::Parent });
                    1
                }
            };
            for (j, anchor) in route.anchors.iter().enumerate() {
                anchors.push(anchor_shown(route, j + offset, anchor));
            }
            let from = branch_parent(s, route);
            let branches = branch_children(s, route);
            let segment_length_mm = shown_segment_length(s, route);
            let conductor_length_mm = route.from.and_then(|_| shown_conductor_length(s, route));
            let (effective_od_mm, wire_count) = bundle_size(route);
            Ok(RouteShown {
                route: route.id,
                name: route.name.clone(),
                od: route.od,
                anchors,
                lengths: route.lengths.clone(),
                section: route.section.map(section_param),
                support: route.support.as_ref().map(|support| match support_at(s, support, true) {
                    Ok((at, along, normal)) => RouteSupportShown::At {
                        occurrence: if support.occurrence.is_empty() {
                            "root".to_string()
                        } else {
                            s.doc.occurrences.iter().find(|o| Some(&o.id) == support.occurrence.last()).map(|o| o.name.clone()).unwrap_or_default()
                        },
                        path: support.occurrence.clone(),
                        at: [at.x, at.y, at.z],
                        along: [along.x, along.y, along.z],
                        normal: [normal.x, normal.y, normal.z],
                        radius: support.radius,
                    },
                    Err(broken) => RouteSupportShown::Broken { reason: broken.reason() },
                }),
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
    let re_anchored = params.anchors.is_some();
    let re_lengthed = params.lengths.is_some() || params.cut_length.is_some();
    let od = params.od.map(|od| radius(od, cmd, "`od`")).transpose()?;
    let section = params.section.map(|given| given.map(|given| section_of(given, cmd)).transpose()).transpose()?;
    let guide = params.guide.map(|given| given.map(|given| make_support(s, given, cmd)).transpose()).transpose()?;
    let wires = params.wires.map(|given| wires_of(given.unwrap_or_default(), cmd)).transpose()?;
    let lay = params.lay.map(|given| given.map(|given| lay_of(given, cmd)).transpose()).transpose()?;
    let sheath = params.sheath.map(|given| given.map(|given| sheath_of(given, cmd)).transpose()).transpose()?;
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
            if anchors.iter().any(|a| a.occurrence.is_none() || a.point.is_none()) {
                return Err(bad(cmd, "each anchor needs `occurrence` and `point`"));
            }
            anchor_count(anchors.len().saturating_add(usize::from(new_from.is_some())), Some(&route_name), cmd)?;
            anchors.iter().map(|anchor| make_anchor(s, anchor, cmd)).collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    let route = &s.doc.cable_routes[index];
    let re_branched = new_from != route.from;
    let replaced = own_anchors.is_some() || re_branched;
    let own_anchors = own_anchors.unwrap_or_else(|| route.anchors.clone());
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
    section_inputs(section.as_ref(), od, lengths.as_deref(), normals_given, cmd)?;
    let guide = guide.unwrap_or_else(|| route.support.clone());
    // An acceptance answers the route's anchors and lengths as they were: replacing either
    // clears it, and so does a changed support (the acceptance was solved against the old
    // one). A name or diameter edit keeps it, and so does an edit that changes nothing.
    let accepted = if re_anchored || re_lengthed || re_branched || guide != route.support { None } else { route.accepted.clone() };
    let updated = CableRoute {
        id: route.id,
        name: params.name.filter(|name| !name.trim().is_empty()).unwrap_or_else(|| route.name.clone()),
        anchors: own_anchors,
        from: new_from,
        od,
        lengths,
        support: guide,
        section,
        accepted,
        wires: wires.unwrap_or_else(|| route.wires.clone()),
        lay: lay.unwrap_or(route.lay),
        sheath: sheath.unwrap_or_else(|| route.sheath.clone()),
    };
    bundle_inputs(&updated, cmd)?;
    guide_inputs(&updated, cmd)?;
    let (effective_od_mm, wire_count) = bundle_size(&updated);
    let reply = RouteEdited { route: updated.id, name: updated.name.clone(), effective_od_mm, wire_count, param_warnings: Vec::new() };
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

/// `route.guide`: read the rounded guide off an edge the parts have, and keep it the way
/// `route.edit` keeps one given in full.
pub(super) fn guide(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.guide";
    let params: RouteGuideReadParams = crate::schema::read(cmd, p)?;
    let key = params.route.ok_or_else(|| bad(cmd, "`route` must be an id or a name"))?;
    let route = saved_route(s, &key, cmd)?;
    let at = Vec3::from(params.edge);
    if !at.is_finite() {
        return Err(bad(cmd, "`edge` must be [x, y, z], a world point on the edge"));
    }
    if params.radius.is_some_and(|r| !(r > 0.0 && r <= 1e6)) {
        return Err(bad(cmd, "`radius` must be above 0 and at most 1e6 mm"));
    }
    let state = s.model.state();
    let hit = edge_hit(s, &state, at, cmd)?;
    let guide = guide_of_hit(&hit, params.radius, params.flip.unwrap_or(false), cmd)?;
    let reply = RouteGuided { route: route.id, name: route.name.clone(), guide };
    s.execute(
        "route.edit",
        &json!({"route": reply.route, "guide": {"occurrence": hit.path, "point": reply.guide.point,
            "along": reply.guide.along, "normal": reply.guide.normal, "radius": reply.guide.radius}}),
    )?;
    super::typed_reply(cmd, reply)
}

/// One exact edge and its closest point in the body's frame. The frame includes any body
/// offset, even for a body of the root; the path alone does not recover it.
struct EdgeHit<'a> {
    occurrence: String,
    path: Vec<u64>,
    frame: solidcraft_doc::Mat,
    body: &'a kernel::Body,
    edge: usize,
    local: Vec3,
}

fn edge_hit<'a>(s: &Session, state: &'a solidcraft_doc::ModelState, at: Vec3, cmd: &str) -> Result<EdgeHit<'a>> {
    // World coordinates, not a screen pick: allow rounding to the nearest micron, not a
    // fraction of the entire part. A second edge in that band makes the pick ambiguous.
    const SNAP_MM: f64 = 1e-3;
    let mut bodies = std::collections::HashMap::<u64, Vec<_>>::new();
    for (body, owner) in state.bodies.iter().zip(s.doc.model_body_components(state)) {
        if !body.body.is_mesh() {
            bodies.entry(owner).or_default().push(body);
        }
    }
    // A partial walk cannot establish uniqueness. Resolve each full path as shown, including
    // pending moves and a joint drag, just as make_support will when saving the pick.
    let placements = s.doc.all_placements_within(0).ok_or_else(|| bad(cmd, "too many placements to identify one edge"))?;
    let mut hit = None;
    for (component, path, _) in placements {
        let Some(placed) = bodies.get(&component) else { continue };
        let (occurrence, world) = if path.is_empty() {
            ("root".to_string(), solidcraft_doc::IDENTITY)
        } else {
            let placement = s.shown_occurrence_placement(&path)?;
            (placement.name, placement.world)
        };
        for model in placed {
            let body = &model.body;
            let frame = s.doc.placed_body_frame(model, &world);
            let pick = solidcraft_doc::mat_inverse(&frame)
                .map(|inverse| solidcraft_doc::apply_point(&inverse, at))
                .filter(|p| p.is_finite())
                .ok_or_else(|| bad(cmd, "cannot transform the pick into the body's frame"))?;
            if let Ok((bounds, _)) = body.conservative_bounds()
                && !bounds.inflated_outward(SNAP_MM).contains(pick)
            {
                continue;
            }
            for edge in 0..body.topology().edge_count() {
                let Some(local) = kernel::edge_closest_point(body, edge, pick)? else { continue };
                if local.dist(pick) > SNAP_MM {
                    continue;
                }
                if hit.is_some() {
                    return Err(bad(cmd, "more than one edge at the pick: pick a point along just one edge, away from vertices and other parts"));
                }
                hit = Some(EdgeHit { occurrence: occurrence.clone(), path: path.clone(), frame, body, edge, local });
            }
        }
    }
    hit.ok_or_else(|| bad(cmd, format!("no edge at [{}, {}, {}]: pick a point on an edge of a part", at.x, at.y, at.z)))
}

/// The guide an edge's faces make, in world mm at the pose shown: the corner's point, the face
/// the cable leans on, the face beyond the corner and the radius. The corner's own maths lives
/// in `GuideProfile` (solidcore); this reads the body's faces and asks it.
fn guide_of_hit(hit: &EdgeHit<'_>, radius: Option<f64>, flip: bool, cmd: &str) -> Result<RouteGuideShown> {
    use FaceSurface::{Cylinder, Plane};
    let body = hit.body;
    let unsupported = || bad(cmd, "pick a convex right angle or an end arc or tangent edge of an outside quarter round");
    let faces = body.topology().edge_faces(hit.edge);
    let &[a, b] = faces.as_slice() else { return Err(unsupported()) };
    let kind = body.edge_curve_kind(hit.edge);
    if a == b || !matches!(kind, EdgeCurveKind::Line | EdgeCurveKind::Circle { .. }) {
        return Err(unsupported());
    }
    let (point, normal, along, radius) = match (kernel::face_surface(body, a), kernel::face_surface(body, b)) {
        (Some(Plane { normal: n1, .. }), Some(Plane { normal: n2, .. })) if matches!(kind, EdgeCurveKind::Line) => {
            let radius = radius.ok_or_else(|| bad(cmd, "a straight corner needs its `radius`, in mm"))?;
            if kernel::query::Query::of(body).sharp_edge_side(hit.edge, 1e-5, body.tolerance()) != Some(true) {
                return Err(unsupported());
            }
            (hit.local, n1.vec(), n2.vec(), radius)
        }
        (Some(Cylinder { .. }), Some(Plane { .. })) => rounded_guide(hit, a, radius, cmd)?,
        (Some(Plane { .. }), Some(Cylinder { .. })) => rounded_guide(hit, b, radius, cmd)?,
        _ => return Err(unsupported()),
    };
    let (normal, along) = if flip { (along, normal) } else { (normal, along) };
    Ok(RouteGuideShown {
        occurrence: hit.occurrence.clone(),
        point: solidcraft_doc::apply_point(&hit.frame, point).into(),
        normal: solidcraft_doc::apply_vector(&hit.frame, normal).into(),
        along: solidcraft_doc::apply_vector(&hit.frame, along).into(),
        radius,
    })
}

/// A line common to a cylinder and a plane is not necessarily a tangent: a radial cut
/// shares one too. The axis must be a radius behind both outward-facing planes.
fn rounded_guide(hit: &EdgeHit<'_>, face: usize, given: Option<f64>, cmd: &str) -> Result<(Vec3, Vec3, Vec3, f64)> {
    use kernel::pull_side::{NormalsPast, Pull};
    let body = hit.body;
    let unsupported = || bad(cmd, "the corner must be an outside quarter round tangent to two perpendicular flat faces");
    let cylinder = kernel::exact_cylinder_face(body, face).filter(|c| !c.internal).ok_or_else(unsupported)?;
    let (origin, axis, radius) = (cylinder.axis_point, cylinder.axis.vec(), cylinder.radius);
    if given.is_some_and(|r| (r - radius).abs() > 1e-6 * radius.max(1.0)) {
        return Err(bad(cmd, format!("the corner's own radius is {radius} mm: leave `radius` out")));
    }
    let mut flats = Vec::new();
    for edge in kernel::face_edge_indices(body, face) {
        if !matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line) {
            continue;
        }
        let neighbours = body.topology().edge_faces(edge);
        let &[a, b] = neighbours.as_slice() else { return Err(unsupported()) };
        let other = if a == face { b } else { a };
        if flats.iter().any(|&(seen, _)| seen == other) {
            continue;
        }
        let Some(FaceSurface::Plane { point, normal }) = kernel::face_surface(body, other) else { return Err(unsupported()) };
        let normal = normal.vec();
        let plane = LeanWall::Plane { point, normal };
        if normal_share(axis, normal).abs() > 1e-9 || (plane.clearance(origin) + radius).abs() > body.tolerance().min(radius * 1e-6) {
            return Err(unsupported());
        }
        flats.push((other, normal));
    }
    let &[(_, n1), (_, n2)] = flats.as_slice() else { return Err(unsupported()) };
    // The two tangent lines alone also bound the complementary 270° arc. Prove that the
    // entire trimmed face stays in the quarter facing both normals, even on split rims.
    for direction in [n1, n2] {
        let pull = Pull { origin, direction, on_plane: 0.0 };
        let past = kernel::normals_past(body, &[face], &pull, std::f64::consts::FRAC_PI_2 + 1e-8)?;
        if !matches!(past.as_slice(), [NormalsPast::Nowhere]) {
            return Err(unsupported());
        }
    }
    // As with a sharp corner, guide_inputs checks the two directions are perpendicular.
    let point = GuideProfile::rounded_corner_point(origin, axis, radius, hit.local, n1, n2).ok_or_else(unsupported)?;
    Ok((point, n1, n2, radius))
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
    if route.section.is_none()
        && let Err(reason) = route.core_od()
    {
        return Err(bad(
            cmd,
            match route.wires.is_empty() {
                true => format!("route `{}` has no outside diameter: give it one with route.edit od, or its `wires`", route.name),
                false => format!("route `{}`'s wires cannot be laid: {reason}", route.name),
            },
        ));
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

/// Where Cable bodies are meant to touch, for `inspect.interference` and `inspect.clearance`: the
/// wires and sheath of one bundle all along it, and the bodies of a branching harness at the split
/// where a branch leaves its trunk. Two cables that meet anywhere else clash.
pub(crate) struct CableJunctions<'a> {
    s: &'a Session,
    /// Each live Cable body by name; empty where no route branches or is a bundle.
    bodies: HashMap<String, CableLine>,
}

/// The cable a Cable body is swept along.
struct CableLine {
    /// The Cable feature that made it. The bodies of a bundle share one.
    feature: u64,
    /// Whether the body still has the shape its route laid, wherever it stands.
    as_laid: bool,
    body: kernel::Body,
    route: u64,
    corner_radius: Option<f64>,
    /// Where the body stands from where its route lays it: the Moves made of it since. `None`:
    /// that cannot be told.
    moved: Option<solidcraft_doc::Mat>,
    /// Its centreline where the body stands, read once when a pair first asks; `None` within: the
    /// route cannot be laid.
    line: OnceCell<Option<Vec<Vec3>>>,
}

/// Whether two bodies of one Cable feature stand to each other as it laid them: no point of
/// either is further than rounding from where it would be had it moved with the other. `None`
/// where that cannot be told.
fn moved_together(a: &CableLine, b: &CableLine) -> Option<bool> {
    /// How far that may be, in mm: moves made alike round less than this.
    const ROUNDING: f64 = 1e-6;
    let (moved_a, moved_b) = (a.moved.as_ref()?, b.moved.as_ref()?);
    if moved_a == moved_b {
        return Some(true);
    }
    let apart = solidcraft_doc::mat_mul(moved_a, &solidcraft_doc::mat_inverse(moved_b)?);
    let both = a.body.exact_bounds().ok()?.union(&b.body.exact_bounds().ok()?);
    Some(greatest_shift(&apart, &solidcraft_doc::IDENTITY, both.min.into(), both.max.into()) <= ROUNDING)
}

/// Two Cable bodies that share a split: what to call it, where it is, and each one's centreline
/// and radius.
struct Joined<'l> {
    label: String,
    split: Vec3,
    lines: [&'l [Vec3]; 2],
    radii: [f64; 2],
    /// How far off its centreline each body may run: a wire of a bundle stays within the bundle.
    off_line: [f64; 2],
}

impl Joined<'_> {
    /// The box that holds all of the overlap at the split, `None` where the two do not part there.
    fn junction(&self) -> Option<Aabb3> {
        let ([a, b], [ra, rb]) = (self.lines, self.radii);
        Some(junction_box(a, b, ra, rb, self.split)?.inflated(self.margin()))
    }

    /// How far off the straight pieces the centrelines and the bodies are read as may be, in mm.
    fn margin(&self) -> f64 {
        let [ra, rb] = self.radii;
        0.02 * (ra + rb)
    }
}

/// Whether two Cable bodies that join at a split come near each other away from it.
pub(crate) enum Elsewhere {
    Clear,
    /// They do: how near, from the first body to the second.
    Near(BodyDistance),
    /// It could not be measured, and why.
    Unknown(String),
}

impl<'a> CableJunctions<'a> {
    pub(crate) fn new(s: &'a Session, st: &solidcraft_doc::ModelState) -> Self {
        let mut bodies = HashMap::new();
        if s.doc.cable_routes.iter().any(|r| r.from.is_some() || r.is_bundle()) {
            for b in &st.bodies {
                if let Some(solidcraft_doc::FeatureKind::CableBody { route, corner_radius }) = s.doc.feature(b.feature).map(|f| &f.kind) {
                    let moved = solidcraft_doc::mat_inverse(&b.source_transform).map(|laid| solidcraft_doc::mat_mul(&b.support_frame(), &laid));
                    bodies.insert(
                        b.name.clone(),
                        CableLine {
                            feature: b.feature,
                            as_laid: b.as_laid,
                            body: b.body.clone(),
                            route: *route,
                            corner_radius: *corner_radius,
                            moved,
                            line: OnceCell::new(),
                        },
                    );
                }
            }
        }
        Self { s, bodies }
    }

    /// What to call bodies `a` and `b` touching as the wires and sheath of one bundle; `None`:
    /// they are not, one was moved from where the other still is, or a later feature changed the
    /// shape of one.
    fn same_bundle(&self, a: &str, b: &str) -> Option<String> {
        let (body_a, body_b) = (self.bodies.get(a)?, self.bodies.get(b)?);
        let route = self.s.doc.cable_route(body_a.route).filter(|r| r.is_bundle())?;
        let whole = body_a.feature == body_b.feature && body_a.as_laid && body_b.as_laid;
        (whole && moved_together(body_a, body_b)?).then(|| format!("wires and sheath of one bundle ({})", route.name))
    }

    /// Why an overlap of bodies `a` and `b` bounded by `[min, max]` is meant to be there: they are
    /// of one bundle, or it is the split where the two cables join. `None`: neither, or the overlap
    /// reaches past the split (a branch that loops back into its trunk).
    pub(crate) fn why_overlap(&self, a: &str, b: &str, min: [f64; 3], max: [f64; 3]) -> Option<String> {
        if let Some(bundle) = self.same_bundle(a, b) {
            return Some(bundle);
        }
        let joined = self.joined(a, b)?;
        let junction = joined.junction()?;
        (junction.contains(min.into()) && junction.contains(max.into())).then_some(joined.label)
    }

    /// Why bodies `a` and `b` being `distance_mm` apart between `from` and `to` is meant, as
    /// [`CableJunctions::why_overlap`]; `None`: it is not.
    pub(crate) fn why_near(&self, a: &str, b: &str, from: [f64; 3], to: [f64; 3], distance_mm: f64) -> Option<String> {
        if let Some(bundle) = self.same_bundle(a, b) {
            return Some(bundle);
        }
        let joined = self.joined(a, b)?;
        let junction = joined.junction()?.inflated(distance_mm.max(0.0));
        (junction.contains(from.into()) && junction.contains(to.into())).then_some(joined.label)
    }

    /// Whether bodies `a` and `b`, which join at a split, come nearer than `gap` to each other
    /// again away from it; those of one bundle have no such place. The centrelines say whether they
    /// may; how near they come is measured on the bodies' own faces that are clear of the split.
    pub(crate) fn elsewhere(&self, (a, body_a): (&str, &kernel::Body), (b, body_b): (&str, &kernel::Body), gap: f64) -> Elsewhere {
        let unknown = |why: &str| Elsewhere::Unknown(format!("the cables join at a split, and whether they come near each other away from it {why}"));
        if self.same_bundle(a, b).is_some() {
            return Elsewhere::Clear;
        }
        let Some(joined) = self.joined(a, b) else {
            return unknown("cannot be told: their routes cannot be laid");
        };
        let ([line_a, line_b], [ra, rb], margin) = (joined.lines, joined.radii, joined.margin());
        let (Some(from_a), Some(from_b)) =
            (departure(line_a, line_b, (ra, rb), (gap, margin), joined.split), departure(line_b, line_a, (rb, ra), (gap, margin), joined.split))
        else {
            return unknown("cannot be told: their centrelines cannot be read");
        };
        if from_a.again.is_empty() && from_b.again.is_empty() {
            return Elsewhere::Clear;
        }
        let (Some(boxes_a), Some(boxes_b)) = (body_a.face_boxes(), body_b.face_boxes()) else {
            return unknown("cannot be told: their faces cannot be told apart");
        };
        // The faces that take part in the split, and those clear of it.
        let sides = |boxes: &[Aabb3], leaving: &Aabb3| -> (Vec<usize>, Vec<usize>) {
            let (at, clear): (Vec<_>, Vec<_>) = boxes.iter().enumerate().partition(|(_, face)| face.meets(leaving));
            let index = |faces: Vec<(usize, &Aabb3)>| faces.into_iter().map(|(i, _)| i).collect();
            (index(at), index(clear))
        };
        let ((at_a, clear_a), (at_b, clear_b)) = (sides(&boxes_a, &from_a.leaving), sides(&boxes_b, &from_b.leaving));
        let (all_a, all_b): (Vec<usize>, Vec<usize>) = ((0..boxes_a.len()).collect(), (0..boxes_b.len()).collect());
        let mut nearest: Option<BodyDistance> = None;
        for (faces, to) in [(&clear_a, &all_b), (&all_a, &clear_b)] {
            if faces.is_empty() || to.is_empty() {
                continue;
            }
            let Ok(Some(found)) = kernel::faces_closest(body_a, faces, body_b, to) else {
                return unknown("could not be measured");
            };
            if nearest.is_none_or(|n| found.distance < n.distance) {
                nearest = Some(found);
            }
        }
        if let Some(found) = nearest.filter(|n| n.distance < gap) {
            return Elsewhere::Near(found);
        }
        // Two faces that both take part in the split touch there, so they do not say how near they
        // come anywhere else.
        let within =
            |p: Vec3, faces: &[usize], boxes: &[Aabb3], by: f64| faces.iter().filter_map(|&i| boxes.get(i)).any(|b| b.inflated(by).contains(p));
        let [off_a, off_b] = joined.off_line;
        let hidden = [(&from_a, ra, off_a), (&from_b, rb, off_b)].iter().any(|(from, radius, off)| {
            let (own, reach) = (off + from.step + margin, radius + gap + from.step + margin);
            let (in_a, in_b) = if std::ptr::eq(*from, &from_a) { (own, reach) } else { (reach, own) };
            from.again.iter().any(|&p| within(p, &at_a, &boxes_a, in_a) && within(p, &at_b, &boxes_b, in_b))
        });
        if hidden { unknown("cannot be measured: it is between faces that also meet at the split") } else { Elsewhere::Clear }
    }

    /// The centreline of `body`'s cable, where the body stands.
    fn line<'l>(&self, body: &'l CableLine) -> Option<&'l [Vec3]> {
        const STEPS: usize = 64;
        let laid = || {
            let moved = body.moved?;
            let line = solidcraft_doc::cable_centreline_now(&self.s.doc, self.s.doc.cable_route(body.route)?, body.corner_radius, STEPS).ok()?;
            Some(line.into_iter().map(|p| solidcraft_doc::apply_point(&moved, p)).collect())
        };
        body.line.get_or_init(laid).as_deref()
    }

    /// The split the cables of bodies `a` and `b` share, where the bodies stand: a branch and the
    /// route it starts from, or two branches that start from one place. `None` as well where the
    /// bodies were moved apart, so the split is not one place any more.
    fn joined(&self, a: &str, b: &str) -> Option<Joined<'_>> {
        /// How near the two bodies' splits must be, in mm: moves made alike round less than this.
        const SAME_SPLIT: f64 = 1e-6;
        let (body_a, body_b) = (self.bodies.get(a)?, self.bodies.get(b)?);
        let doc = &self.s.doc;
        let (ra, rb) = (doc.cable_route(body_a.route)?, doc.cable_route(body_b.route)?);
        let split_of = |r: &CableRoute| r.from.and_then(|f| doc.route_resolved_split(f));
        let (from_a, from_b) = (split_of(ra), split_of(rb));
        let (route, anchor) = match (from_a, from_b) {
            (_, Some(split)) if split.0 == ra.id => split,
            (Some(split), _) if split.0 == rb.id => split,
            (Some(x), Some(y)) if x == y => x,
            _ => return None,
        };
        let parent = doc.cable_route(route)?;
        let laid = anchor_at(self.s, doc.route_split_anchor(RouteBranch { route, anchor })?, false).ok()?;
        let split = solidcraft_doc::apply_point(body_a.moved.as_ref()?, laid);
        if split.dist(solidcraft_doc::apply_point(body_b.moved.as_ref()?, laid)) > SAME_SPLIT {
            return None;
        }
        let radius = |r: &CableRoute| match r.section {
            Some(RouteSection::Ribbon { width, thickness }) => ribbon_radius(width, thickness),
            None => solidcraft_doc::cable_widest_od_now(doc, r).unwrap_or(0.0) * 0.5,
        };
        let off_line = |r: &CableRoute| if r.is_bundle() { radius(r) } else { 0.0 };
        Some(Joined {
            label: format!("cable branch junction ({} anchor {anchor})", parent.name),
            split,
            lines: [self.line(body_a)?, self.line(body_b)?],
            radii: [radius(ra), radius(rb)],
            off_line: [off_line(ra), off_line(rb)],
        })
    }
}
