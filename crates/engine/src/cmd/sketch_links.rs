//! Managing a sketch's links (projected, intersected and included reference geometry): listing
//! them with their source and status, updating them where their sources are now, freezing and
//! resuming them, pointing one at a new source, hiding them and removing them.
//!
//! A link to another component reads an exact placement (`A:2`) and follows that placement's
//! *captured* position: a move made with `capture: false` (or a drag not yet captured) is
//! pending, and its links report `pending` until it is captured (Capture Position, or Update
//! References with `capture: true`). Every recompute shows links where their sources are; Update
//! References also stores that geometry in the sketch, so a source lost later leaves the last
//! geometry it had.

use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{Link, LinkGeom, LinkKind, LinkSource, Sketch};

use super::sketch::edit;
use super::sketch_store;
use super::{CommandSpec, in_sketch};
use crate::params::{bad, bool_, str_, string_list};
use crate::schema::sketch_links::{
    FailedFeature, FilesUpdate, FreezeLinkResult, LinkUpdate, LinkVisibilityParams, LinkVisibilityResult, LinksParams, PlacementInfo, ReferenceEntry,
    ReferencesParams, ReferencesResult, RemoveLinkResult, RepairLinkParams, RepairLinkResult, ResumeLinkResult, SolveInfo, UnavailableFile,
    UpdateReferencesParams, UpdateReferencesResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const REFERENCES_CONTRACT: TypedContract<ReferencesParams> = TypedContract::new();
const UPDATE_REFERENCES_CONTRACT: TypedContract<UpdateReferencesParams> = TypedContract::new();
const LINKS_CONTRACT: TypedContract<LinksParams> = TypedContract::new();
const REPAIR_LINK_CONTRACT: TypedContract<RepairLinkParams> = TypedContract::new();
const LINK_VISIBILITY_CONTRACT: TypedContract<LinkVisibilityParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sketch.references", "Sketch References", crate::checked!("sketch.references", references))
        .icon("list")
        .noundo()
        .contract(&REFERENCES_CONTRACT)
        .output(output_schema_for::<ReferencesResult>)
        .params(
        "sketch?: id|name (default: the active sketch, else every sketch with links). Each link: its source, the occurrence placement it \
         reads (path and name) and the placement of the sketch's component it was made in, its curves and points, hidden, frozen and \
         status: current; stale (shown where the source is now, but stored where it was: editing the sketch or Update References stores it); pending (a placement it \
         reads has an uncaptured move, which it follows once captured); frozen; lost (with the reason; it keeps its last geometry). \
         Also: stale (what it stores differs from what its source gives now, a frozen projection too); lost; missing_edges (the \
         source edges, by persistent name, its curves were projected from that are gone); stale_curves (its curves whose edge is \
         gone or whose geometry differs from the source now: Update References with reproject brings them up to date)",
    ),
    CommandSpec::new("sketch.update_references", "Update References", crate::checked!("sketch.update_references", update_references))
        .icon("update")
        .contract(&UPDATE_REFERENCES_CONTRACT)
        .output(output_schema_for::<UpdateReferencesResult>)
        .params(
        "sketch?: id|name (default: every sketch with links); capture?: bool (first capture the uncaptured moves of the placements \
         the links read); files?: bool (first update linked designs, one component at a time: a component whose file cannot be read \
         keeps its bodies and is reported unavailable); reproject?: bool (also read the frozen projections once, where their sources \
         are now: a stale or partly orphaned one gets its missing and moved edges back, its healthy curves keep their ids and the \
         constraints on them; they report changed, unchanged or lost (the source is gone: ok is false) and stay frozen). \
         Reads each link where its source is now, solves and stores the sketch, rebuilds what follows. Reports each link changed, unchanged, frozen or lost, and the features that failed (ok: false)",
    ),
    CommandSpec::new("sketch.freeze_link", "Freeze Link", crate::checked!("sketch.freeze_link", freeze_link))
        .icon("ground")
        .contract(&LINKS_CONTRACT)
        .output(output_schema_for::<FreezeLinkResult>)
        .params("link?: id | links?: [ids] | entities?: [curve or point ids]; sketch?: id|name (default: the active sketch). The links keep the geometry they show and stop following their sources until resumed"),
    CommandSpec::new("sketch.resume_link", "Resume Link", crate::checked!("sketch.resume_link", resume_link))
        .icon("play")
        .contract(&LINKS_CONTRACT)
        .output(output_schema_for::<ResumeLinkResult>)
        .params("link?: id | links?: [ids] | entities?: [curve or point ids]; sketch?: id|name (default: the active sketch). Frozen links follow their sources again, from now"),
    CommandSpec::new("sketch.repair_link", "Repair Link", crate::checked!("sketch.repair_link", repair_link))
        .icon("project")
        .enabled(in_sketch)
        .contract(&REPAIR_LINK_CONTRACT)
        .output(output_schema_for::<RepairLinkResult>)
        .params(
        "link: id; ref: a reference as sketch.project takes it (with path?: [occurrence ids]). The link reads the new source; its \
         curves and points keep their ids, and the constraints on them, where the new geometry has the same shape",
    ),
    CommandSpec::new("sketch.remove_link", "Remove Projection", crate::checked!("sketch.remove_link", remove_link))
        .icon("delete")
        .contract(&LINKS_CONTRACT)
        .output(output_schema_for::<RemoveLinkResult>)
        .params(
        "link?: id | links?: [ids] | entities?: [curve or point ids]; sketch?: id|name (default: the active sketch). Removes whole \
         links: their curves, points and 3D curves, and the constraints and dimensions on them (Break Link keeps the geometry instead)",
    ),
    CommandSpec::new("sketch.link_visibility", "Show/Hide Projection", crate::checked!("sketch.link_visibility", link_visibility))
        .icon("eye")
        .contract(&LINK_VISIBILITY_CONTRACT)
        .output(output_schema_for::<LinkVisibilityResult>)
        .params(
        "link?: id | links?: [ids] | entities?: [curve or point ids]; sketch?: id|name (default: the active sketch); visible?: bool \
         (default toggles). Hidden links are not drawn or picked; they still bound profiles, keep their constraints and follow their sources",
    ),
];

/// The links a command names: `link`, `links`, or the links that own `entities`. Text is not a
/// reference and is left to its own commands.
fn named_links(sk: &Sketch, p: &Value, cmd: &str) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let add = |id: String, out: &mut Vec<String>| {
        if !out.contains(&id) {
            out.push(id);
        }
    };
    for key in ["links", "entities"] {
        if p.get(key).is_some_and(|v| !v.as_array().is_some_and(|a| a.iter().all(Value::is_string))) {
            return Err(bad(cmd, format!("`{key}` must list ids")));
        }
    }
    let mut given: Vec<String> = string_list(cmd, p, "links")?;
    given.extend(str_(p, "link").map(str::to_string));
    if given.len() > 10_000 {
        return Err(bad(cmd, "too many links"));
    }
    for l in given {
        if sk.link(&l).is_none() {
            return Err(bad(cmd, format!("no link `{l}`")));
        }
        add(l, &mut out);
    }
    for e in string_list(cmd, p, "entities")?.into_iter().take(10_000) {
        let l = sk
            .curves
            .iter()
            .find(|c| c.id == e)
            .and_then(|c| c.link.clone())
            .or_else(|| sk.points.iter().find(|q| q.id == e).and_then(|q| q.link.clone()))
            .or_else(|| sk.wires.iter().find(|w| w.id == e).and_then(|w| w.link.clone()))
            .ok_or_else(|| bad(cmd, format!("`{e}` is not linked geometry")))?;
        add(l, &mut out);
    }
    if out.is_empty() {
        return Err(bad(cmd, "give `link`, `links` or `entities`"));
    }
    if out.iter().any(|l| sk.link(l).is_some_and(|l| l.kind == LinkKind::Text)) {
        return Err(bad(cmd, "a text is not a reference (edit or explode the text instead)"));
    }
    Ok(out)
}

/// The sketches a command works on: `sketch`, else the active one, else every sketch with
/// references (when `all`), in timeline order.
fn target_sketches(s: &Session, p: &Value, cmd: &str, all: bool) -> Result<Vec<u64>> {
    if p.get("sketch").is_some_and(|v| !v.is_null()) || s.active_sketch.is_some() || !all {
        return Ok(vec![sketch_store::target(s, p, cmd)?]);
    }
    Ok(s.doc
        .features
        .iter()
        .filter(|f| sketch_store::read(&s.doc, f.id).is_ok_and(|sk| sk.links.iter().any(|l| l.kind != LinkKind::Text)))
        .map(|f| f.id)
        .collect())
}

/// Where each of a link's points is, by id.
fn link_spots(sk: &Sketch, link: &str) -> Vec<(String, Vec2)> {
    sk.link_points(link).iter().filter_map(|p| sk.points.get(*p)).map(|p| (p.id.clone(), p.pos)).collect()
}

fn moved(a: &[(String, Vec2)], b: &[(String, Vec2)]) -> bool {
    a.len() != b.len() || a.iter().zip(b).any(|((ia, pa), (ib, pb))| ia != ib || pa.dist(*pb) > 1e-9)
}

fn placement_info(s: &Session, path: &[u64]) -> PlacementInfo {
    PlacementInfo { path: path.to_vec(), name: solidcraft_doc::project::path_label(&s.doc, path) }
}

/// The solve report `edit` returns (`null` when the sketch wasn't solved), typed.
fn solve_info(info: &Value) -> Option<SolveInfo> {
    Some(SolveInfo { solved: info.get("solved")?.as_bool()?, dof: usize::try_from(info.get("dof")?.as_u64()?).ok()? })
}

/// A command's reply, from its reply type.
fn reply(r: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(r).map_err(|e| EngineError::Other(e.to_string()))
}

/// The links a deletion of `ids` (curve and point ids of `sk`) takes members from: the links
/// owning them, and those owning curves on a point that goes.
pub(super) fn touched_links(sk: &Sketch, ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |link: Option<&String>| {
        if let Some(link) = link
            && !out.contains(link)
        {
            out.push(link.clone());
        }
    };
    for id in ids.iter().take(10_000) {
        if let Some(c) = sk.curves.iter().find(|c| c.id == *id) {
            add(c.link.as_ref());
        } else if let Some(q) = sk.point_index(id) {
            add(sk.points.get(q).and_then(|p| p.link.as_ref()));
            for c in sk.curves.iter().filter(|c| c.kind.point_ids().contains(&q)) {
                add(c.link.as_ref());
            }
        }
    }
    out
}

/// Distance from `p` to the segment `a`–`b`.
fn seg_dist(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    solidcraft_kernel::points::polyline_2d_closest_point([p.x, p.y], &[[a.x, a.y], [b.x, b.y]])
        .ok()
        .flatten()
        .map_or(f64::INFINITY, |(distance, _)| distance)
}

/// Is `p` on curve `ci` of `sk`, within `tol`: on a line's segment, on an arc between its
/// ends (not elsewhere on its circle), on a circle; on the drawn path of any other curve.
fn on_curve(sk: &Sketch, ci: usize, p: Vec2, tol: f64) -> bool {
    match sk.curve_link_geom(ci) {
        Some(LinkGeom::Line(a, b)) => seg_dist(p, a, b) <= tol,
        Some(LinkGeom::Circle(c, r)) => (p.dist(c) - r).abs() <= tol,
        Some(LinkGeom::Arc { c, a, b }) => {
            let r = c.dist(a);
            if (p.dist(c) - r).abs() > tol || r <= tol {
                return false;
            }
            let tau = std::f64::consts::TAU;
            let start = (a - c).angle();
            let sweep = ((b - c).angle() - start).rem_euclid(tau);
            let at = ((p - c).angle() - start).rem_euclid(tau);
            let slack = tol / r;
            at <= sweep + slack || at >= tau - slack
        }
        Some(_) => {
            let path = sk.polyline(ci);
            let size = path.iter().zip(path.iter().skip(1)).map(|(a, b)| a.dist(*b)).sum::<f64>();
            path.windows(2).any(|w| matches!(w, [a, b] if seg_dist(p, *a, *b) <= tol.max(size * 1e-3)))
        }
        None => false,
    }
}

/// Does piece `g` lie on curve `ci` of `sk` (its ends and middle within `tol` of it)?
fn piece_on(sk: &Sketch, ci: usize, g: &LinkGeom, tol: f64) -> bool {
    // Points on the piece itself: a conic's or a control-point spline's `spot` is a control
    // point, off the curve (a solid's exact Bézier pieces are such splines).
    let probe = match g {
        LinkGeom::Point(p) => vec![*p],
        LinkGeom::Line(a, b) | LinkGeom::Arc { a, b, .. } => vec![g.spot(), *a, *b],
        LinkGeom::Conic { a, apex, b, rho } => vec![solidcraft_sketch::conic_point(*a, *apex, *b, *rho, 0.5), *a, *b],
        LinkGeom::Circle(c, r) => vec![g.spot(), *c - Vec2::X * *r, *c + Vec2::Y * *r],
        LinkGeom::Ellipse { major, .. } => vec![*major],
        LinkGeom::Spline { pts, control, degree, periodic, nurbs } => {
            [0.0, 0.5, 1.0].map(|t| solidcraft_sketch::spline_point_mode(pts, *control, *degree, *periodic, nurbs.as_ref(), t)).to_vec()
        }
    };
    probe.iter().all(|p| on_curve(sk, ci, *p, tol))
}

/// The deleted curves on circle piece (`c`, `r`) of a source edge, and whether they are all of
/// it: a circle about the same centre with the same radius (within `tol`), or arcs on that
/// circle whose angular spans together close the whole turn (a hole's rim saved as two halves,
/// #18250, the edge now read as one circle, #17175). Coverage is by the arcs' spans, not by points
/// sampled on them: no gap between them may be wider than `tol` along the rim, so an arc whose
/// missing part is longer than that is not the whole circle. On a circle no larger than `tol`
/// angles mean nothing, and only a matching circle is all of it.
fn circle_parts(sk: &Sketch, deleted: &[usize], c: Vec2, r: f64, tol: f64) -> (Vec<usize>, bool) {
    let same = |centre: Vec2, radius: f64| centre.dist(c) <= tol && (radius - r).abs() <= tol;
    let (mut parts, mut spans, mut full) = (Vec::new(), Vec::new(), false);
    for &ci in deleted {
        match sk.curve_link_geom(ci) {
            Some(LinkGeom::Circle(centre, radius)) if same(centre, radius) => {
                parts.push(ci);
                full = true;
            }
            Some(LinkGeom::Arc { c: centre, a, b }) if same(centre, centre.dist(a)) && same(centre, centre.dist(b)) => {
                let start = (a - centre).angle();
                parts.push(ci);
                spans.push((start.rem_euclid(std::f64::consts::TAU), ((b - centre).angle() - start).rem_euclid(std::f64::consts::TAU)));
            }
            _ => {}
        }
    }
    // The angle `tol` is along the rim.
    (parts, full || (r > tol && covers_turn(&spans, tol / r)))
}

/// Do the counter-clockwise spans `(start in [0, 2π), sweep)` together cover a whole turn, with
/// no gap wider than `slack` (radians)? A span past 2π goes on from 0. No spans cover nothing.
fn covers_turn(spans: &[(f64, f64)], slack: f64) -> bool {
    let tau = std::f64::consts::TAU;
    if spans.is_empty() || !slack.is_finite() || slack >= tau {
        return false;
    }
    let mut on_turn: Vec<(f64, f64)> = Vec::new();
    for &(start, sweep) in spans {
        let end = start + sweep;
        if end > tau {
            on_turn.push((start, tau));
            on_turn.push((0.0, end - tau));
        } else {
            on_turn.push((start, end));
        }
    }
    on_turn.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut reach = 0.0_f64;
    for (start, end) in on_turn {
        if start > reach + slack {
            return false;
        }
        reach = reach.max(end);
    }
    reach >= tau - slack
}

/// A persistent name as it is written now (the older nested spelling of a blend's name read as the
/// current one), to compare names however they were saved.
fn spelled(name: &str) -> std::borrow::Cow<'_, str> {
    solidcraft_doc::persistent_name::written_now(name)
}

/// Before curves and points of a sketch are deleted: each link that keeps some of its members
/// records the source edges of the members going ([`solidcraft_sketch::Link::omit_edges`], by
/// their persistent names), so exactly those stay deleted when it is next updated, however
/// its source moves or is resized. A curve on a point that goes, goes too. Returns the links
/// that stay linked that way.
///
/// Only whole source edges of a face's boundary can be told apart that way. A link whose deleted
/// part is not, or cannot be (part of one source edge, one of several edges between the same two
/// faces that are numbered by where they lie, an edge whose faces' names are not exact, a
/// silhouette, a section, a mesh body), is not returned, with the reason: the delete breaks off
/// what remains of it where it is (#5098).
pub(super) fn omit_removed(
    sk: &mut Sketch,
    pieces: &std::collections::BTreeMap<String, std::result::Result<Vec<solidcraft_doc::project::EdgePieces>, String>>,
    curves: &[usize],
    points: &[usize],
    cmd: &str,
) -> Result<(std::collections::BTreeSet<String>, Vec<(String, String)>)> {
    let going: std::collections::BTreeSet<usize> = sk
        .curves
        .iter()
        .enumerate()
        .filter(|(i, c)| curves.contains(i) || c.kind.point_ids().iter().any(|q| points.contains(q)))
        .map(|(i, _)| i)
        .collect();
    let scale = sk.points.iter().fold(1.0_f64, |m, p| m.max(p.pos.x.abs()).max(p.pos.y.abs()));
    let tol = scale * 1e-7;
    let mut add: Vec<(String, Vec<String>)> = Vec::new();
    let mut broken = Vec::new();
    for l in sk.links.iter().filter(|l| l.kind != LinkKind::Text) {
        let link_curves = sk.link_curves(&l.id);
        let on_curves: std::collections::BTreeSet<usize> =
            link_curves.iter().filter_map(|c| sk.curves.get(*c)).flat_map(|c| c.kind.point_ids()).collect();
        let lone: Vec<usize> = sk.link_points(&l.id).into_iter().filter(|q| !on_curves.contains(q)).collect();
        let deleted: Vec<usize> = link_curves.iter().copied().filter(|c| going.contains(c)).collect();
        let lone_gone = lone.iter().any(|q| points.contains(q));
        let survives = link_curves.iter().any(|c| !going.contains(c)) || lone.iter().any(|q| !points.contains(q));
        if !survives || (deleted.is_empty() && !lone_gone) {
            continue;
        }
        // The names of the source edges (families) that stay out, or why they cannot be told apart.
        let families = || -> std::result::Result<Vec<String>, String> {
            if lone_gone {
                return Err("its points belong to it".into());
            }
            let edges = match pieces.get(&l.id) {
                Some(Ok(edges)) => edges,
                Some(Err(why)) => return Err(why.clone()),
                None => return Err("its source edges are not known".into()),
            };
            // The deleted curves on each piece of each source edge, and whether they are all of
            // it: the one deleted curve it lies on; for a circle, the circle or the arcs on it
            // that close the turn ([`circle_parts`]). Empty: no deleted curve touches it.
            let mut on: Vec<Vec<(Vec<usize>, bool)>> = edges
                .iter()
                .map(|e| {
                    e.geom
                        .iter()
                        .map(|g| match *g {
                            LinkGeom::Circle(c, r) => circle_parts(sk, &deleted, c, r, tol),
                            _ => match deleted.iter().copied().find(|c| piece_on(sk, *c, g, tol)) {
                                Some(c) => (vec![c], true),
                                None => (Vec::new(), false),
                            },
                        })
                        .collect()
                })
                .collect();
            // The persistent name recorded for a curve of the link ([`solidcraft_sketch::Link::curve_edges`]:
            // one name per curve in `link_curves` order, only while they stand one for one; empty
            // for a curve no edge names exactly).
            // Only a Project link keeps them current: an Include link is given them when it is made
            // and its refresh never updates them, so they go stale and are not trusted.
            let recorded = |c: usize| -> Option<&String> {
                if l.kind != LinkKind::Project || l.curve_edges.len() != link_curves.len() {
                    return None;
                }
                link_curves.iter().position(|x| *x == c).and_then(|k| l.curve_edges.get(k)).filter(|n| !n.is_empty())
            };
            // A match by place is only as good as the curve is current: a stale deleted curve may lie
            // along another live edge's piece. A curve found on an edge of another family than the
            // one recorded for it is not that edge's when the recorded family is on the face and the
            // curve is on none of its edges: that edge is not taken by place at all, and its curves
            // go by name below. A recorded family that is not on the face (an edge renamed upstream)
            // says nothing against the place.
            let family = |name: &str| solidcraft_doc::project::omit_name(name);
            let mut other_edges = Vec::new();
            for (i, e) in edges.iter().enumerate() {
                let here = family(&e.name);
                let other = on.get(i).is_some_and(|pieces| {
                    pieces.iter().flat_map(|(cs, _)| cs.iter()).any(|c| {
                        recorded(*c).is_some_and(|n| {
                            let want = family(n);
                            want != here
                                && edges.iter().any(|x| family(&x.name) == want)
                                && !edges
                                    .iter()
                                    .enumerate()
                                    .any(|(j, x)| family(&x.name) == want && on.get(j).is_some_and(|ps| ps.iter().any(|(cs, _)| cs.contains(c))))
                        })
                    })
                });
                if other {
                    other_edges.push(i);
                }
            }
            for i in other_edges {
                if let Some(pieces) = on.get_mut(i) {
                    pieces.iter_mut().for_each(|piece| *piece = (Vec::new(), false));
                }
            }
            let covered_by_place = |i: usize| on.get(i).is_some_and(|pieces| !pieces.is_empty() && pieces.iter().all(|(_, whole)| *whole));
            if on.iter().enumerate().any(|(i, pieces)| pieces.iter().any(|(cs, _)| !cs.is_empty()) && !covered_by_place(i)) {
                return Err("one source edge gives more curves than the ones deleted".into());
            }
            // A deleted curve no source edge is found under by place: a curve that is out of date
            // (its source edge moved or was resized since the sketch last read it, #24125). It is
            // told by the persistent name recorded for it. No geometry is compared here.
            let unplaced: Vec<usize> = deleted
                .iter()
                .copied()
                .filter(|c| !on.iter().enumerate().any(|(i, pieces)| covered_by_place(i) && pieces.iter().any(|(cs, _)| cs.contains(c))))
                .collect();
            let mut covered_by_name = std::collections::BTreeSet::new();
            let mut vanished = false;
            for c in &unplaced {
                let name = recorded(*c).ok_or("a deleted curve is not one of its face's source edges")?;
                // The edge gives more curves than the ones deleted: it is not all of it that goes.
                if link_curves.iter().any(|x| !deleted.contains(x) && recorded(*x).is_some_and(|n| spelled(n) == spelled(name))) {
                    return Err("one source edge gives more curves than the ones deleted".into());
                }
                let hits: Vec<usize> = edges.iter().enumerate().filter(|(_, e)| spelled(&e.name) == spelled(name)).map(|(i, _)| i).collect();
                match hits.as_slice() {
                    // The face has no edge of that name now: the source edge may be gone. Nothing is
                    // recorded for it then, on purpose: a name in `omit_edges` that no edge has makes
                    // the link lost when it is next updated (`omitted_edges` in
                    // `solidcraft_doc::project` fails on it), where leaving it out lets the update
                    // simply not make the curve, as the face has no such edge to make it from. But
                    // an edge of the same family is the edge renumbered, not gone: it is not told
                    // apart from its family; and it is only gone when every edge the face has
                    // now is accounted for below.
                    [] => {
                        let family = solidcraft_doc::project::omit_name(name);
                        if edges.iter().any(|e| solidcraft_doc::project::omit_name(&e.name) == family) {
                            return Err("its source edge is one of several told apart only by number or piece".into());
                        }
                        vanished = true;
                    }
                    [only] => {
                        covered_by_name.insert(*only);
                    }
                    _ => return Err("its source edge is one of several told apart only by number or piece".into()),
                }
            }
            let covered = |i: usize| covered_by_place(i) || covered_by_name.contains(&i);
            // The edge a deleted curve came from is gone only when every other edge of the face is
            // its own: deleted with it, or the edge of a curve that stays (found under it by place,
            // or by its recorded name). An edge nothing accounts for may be the one renamed.
            if vanished {
                let kept_curves: Vec<usize> = link_curves.iter().copied().filter(|x| !deleted.contains(x)).collect();
                let accounted = |i: usize, e: &solidcraft_doc::project::EdgePieces| {
                    covered(i)
                        || kept_curves
                            .iter()
                            .any(|k| e.geom.iter().any(|g| piece_on(sk, *k, g, tol)) || recorded(*k).is_some_and(|n| spelled(n) == spelled(&e.name)))
                };
                if edges.iter().enumerate().any(|(i, e)| !accounted(i, e)) {
                    return Err("a deleted curve's source edge cannot be told apart from the face's edges now".into());
                }
            }
            let mut out = Vec::new();
            for (i, e) in edges.iter().enumerate().filter(|(i, _)| covered(*i)) {
                if !e.exact {
                    return Err("its source edge's name is not exact".into());
                }
                let family = solidcraft_doc::project::omit_name(&e.name);
                // One of a family of edges told apart only by numbers (several edges between the
                // same two faces, or the pieces of a split face, such as a hole's two halves): the
                // numbers may pass between them, so only the whole family is kept out.
                if edges.iter().enumerate().any(|(j, other)| j != i && solidcraft_doc::project::omit_name(&other.name) == family && !covered(j)) {
                    return Err("its source edge is one of several told apart only by number".into());
                }
                out.push(family);
            }
            Ok(out)
        };
        match families() {
            Ok(names) => add.push((l.id.clone(), names)),
            Err(why) => broken.push((l.id.clone(), why)),
        }
    }
    let mut kept = std::collections::BTreeSet::new();
    for (id, names) in add {
        let Some(l) = sk.links.iter_mut().find(|l| l.id == id) else { continue };
        for name in names {
            if l.omit_edges.contains(&name) {
                continue;
            }
            if l.omit_edges.len() >= solidcraft_sketch::MAX_LINK_OMIT {
                return Err(bad(cmd, "too many deleted members of one projection"));
            }
            l.omit_edges.push(name);
        }
        kept.insert(id);
    }
    Ok((kept, broken))
}

/// Is `l` a projection somebody froze? One that only keeps what a dimension measured
/// ([`Link::kept_from`]) has no reading of its own.
fn held_on_purpose(l: &Link) -> bool {
    l.frozen && l.kind == LinkKind::Project && l.kept_from().is_none()
}

/// Refuse link `id` of `sk` for `cmd` when it only keeps what a dimension measured: it goes back to
/// its projection by itself.
fn refuse_kept(sk: &Sketch, id: &str, cmd: &str) -> Result<()> {
    match sk.link(id).and_then(Link::kept_from) {
        Some(from) => Err(bad(cmd, format!("`{id}` keeps what a lost dimension measured until `{from}` has it again; it can't be read by itself"))),
        None => Ok(()),
    }
}

/// Reads the links of `sk` (sketch `id`) where their sources are now, the `held` frozen ones too
/// (they are left frozen for the caller to decide). Returns the warnings, and the held links whose
/// named face, edge or vertex is gone: the sketch fails for those, so they are frozen again and
/// the rest is read as if they had not been held, with the solve that follows.
fn read_holding(s: &Session, id: u64, sk: &mut Sketch, held: &[String]) -> Result<(Vec<String>, Vec<solidcraft_doc::LostProjection>)> {
    for l in held {
        sk.set_link_frozen(l, false)?;
    }
    let mut lost = Vec::new();
    let warnings = super::sketch_project::refresh_for_edit(s, &s.doc, id, sk, &mut lost);
    let gone: Vec<solidcraft_doc::LostProjection> = lost.into_iter().filter(|p| held.contains(&p.link)).collect();
    if gone.is_empty() {
        return Ok((warnings, gone));
    }
    for p in &gone {
        sk.set_link_frozen(&p.link, true)?;
    }
    Ok((super::sketch_project::refresh(s, &s.doc, id, sk), gone))
}

/// Sketch `id` (stored as `stored`) with its frozen projections read where their sources are now,
/// as Update References with `reproject` would store them, and the frozen projections whose source
/// is gone; `None` when none is frozen. A live link is read by every evaluation, a frozen one by
/// nothing until it is resumed.
fn frozen_reread(s: &Session, id: u64, stored: &Sketch) -> Option<(Sketch, Vec<solidcraft_doc::LostProjection>)> {
    let frozen: Vec<String> = stored.links.iter().filter(|l| held_on_purpose(l)).map(|l| l.id.clone()).collect();
    if frozen.is_empty() {
        return None;
    }
    let mut probe = stored.clone();
    let (_, gone) = read_holding(s, id, &mut probe, &frozen).ok()?;
    Some((probe, gone))
}

/// What projection `link` of `stored` holds that its source no longer gives: the persistent names
/// of the source edges its curves were projected from that are gone, and the ids of its curves
/// that stand for those edges, or that read differently in `fresh` (the sketch with the
/// link read where its source is now) or are not in it. `edges` are the source edges of a projected
/// face now, when they could be read. A lost edge link names its edge. Nothing for a link that is
/// not a projection.
fn link_drift(
    stored: &Sketch,
    fresh: Option<&Sketch>,
    link: &Link,
    edges: Option<&[solidcraft_doc::project::EdgePieces]>,
    lost: bool,
) -> (Vec<String>, Vec<String>) {
    if link.kind != LinkKind::Project {
        return (Vec::new(), Vec::new());
    }
    let mut missing: Vec<String> = Vec::new();
    let mut curves: Vec<String> = fresh.map(|f| stored.link_curves_differing(f, &link.id)).unwrap_or_default();
    let held = stored.link_curves(&link.id);
    // `curve_edges` names the edge of each curve, in the order of the link's curves; it is only
    // trusted when it names them all (as a link read again does).
    if let Some(edges) = edges.filter(|_| link.curve_edges.len() == held.len()) {
        for (name, ci) in link.curve_edges.iter().zip(held) {
            if name.is_empty() || edges.iter().any(|e| e.name == *name) {
                continue;
            }
            if !missing.contains(name) {
                missing.push(name.clone());
            }
            if let Some(curve) = stored.curves.get(ci)
                && !curves.contains(&curve.id)
            {
                curves.push(curve.id.clone());
            }
        }
    } else if edges.is_none() && lost && matches!(link.source, LinkSource::Edge { .. }) {
        missing.extend(link.edge_name.clone());
    }
    (missing, curves)
}

fn references(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.references";
    let mut out = Vec::new();
    // A placement the exploded view shows has no move to capture.
    let moves = s.uncaptured_moves().into_owned();
    for id in target_sketches(s, p, cmd, true)? {
        let stored = sketch_store::read(&s.doc, id)?;
        let result = s.model.result(id);
        let evaluated = result.and_then(|r| r.state.sketch(id)).map(|ss| &ss.sketch);
        let name = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
        // What the frozen projections would read now, and the source edges of the projected faces.
        let reread = frozen_reread(s, id, stored);
        let gone_frozen: &[solidcraft_doc::LostProjection] = reread.as_ref().map_or(&[], |(_, gone)| gone.as_slice());
        let face_links: Vec<String> = stored
            .links
            .iter()
            .filter(|l| l.kind == LinkKind::Project && matches!(l.source, LinkSource::Face { .. }))
            .map(|l| l.id.clone())
            .collect();
        let source_edges = if face_links.is_empty() { Default::default() } else { super::sketch_project::link_pieces(s, &s.doc, id, &face_links) };
        for l in stored.links.iter().filter(|l| l.kind != LinkKind::Text) {
            let shown = evaluated.and_then(|sk| sk.link(&l.id));
            let lost = shown.map_or(l.lost, |x| x.lost);
            let paths = l.placement.iter().flat_map(|p| p.source.iter().chain(&p.author));
            let pending = paths.clone().any(|o| moves.contains_key(o));
            let moved_now = evaluated.is_some_and(|sk| moved(&link_spots(stored, &l.id), &link_spots(sk, &l.id)));
            // A live link is read in the evaluation; a frozen one is not, so it is read again here.
            let edges = source_edges.get(&l.id).and_then(|e| e.as_ref().ok()).map(Vec::as_slice);
            let (mut missing_edges, mut stale_curves) =
                link_drift(stored, if l.frozen { reread.as_ref().map(|(sk, _)| sk) } else { evaluated }, l, edges, lost);
            // A frozen projection whose named source is gone: all of it is orphaned.
            let gone = gone_frozen.iter().find(|p| p.link == l.id);
            if let Some(p) = gone {
                missing_edges = vec![p.name.clone()];
                stale_curves = p.curves.clone();
            }
            let drifted = moved_now || gone.is_some() || !missing_edges.is_empty() || !stale_curves.is_empty();
            let status = if l.frozen {
                "frozen"
            } else if lost {
                "lost"
            } else if pending {
                "pending"
            } else if moved_now {
                "stale"
            } else {
                "current"
            };
            let curves: Vec<String> = stored.link_curves(&l.id).iter().filter_map(|c| stored.curves.get(*c)).map(|c| c.id.clone()).collect();
            let points: Vec<String> = stored.link_points(&l.id).iter().filter_map(|q| stored.points.get(*q)).map(|q| q.id.clone()).collect();
            let construction = !curves.is_empty() && stored.link_curves(&l.id).iter().all(|c| stored.curves.get(*c).is_some_and(|c| c.construction));
            let reason = if lost && let Some(w) = result.and_then(|r| r.warning.clone().or_else(|| r.error.clone())) {
                // The sketch's warnings, each once.
                let mut parts: Vec<&str> = Vec::new();
                for part in w.split("; ") {
                    if !parts.contains(&part) {
                        parts.push(part);
                    }
                }
                Some(parts.join("; "))
            } else if status == "stale" {
                // What the model shows already follows the source; only the saved copy is behind.
                Some("the model shows where the source is now; the sketch stores it when it is next edited or Update References runs".into())
            } else if l.frozen && gone.is_some() {
                Some("its source no longer exists (Update References with reproject reports it lost): repair or remove the projection".into())
            } else if l.frozen && drifted {
                Some(
                    "its source has changed since it was frozen: Update References with reproject reads it once, resume_link makes it follow again"
                        .into(),
                )
            } else {
                None
            };
            out.push(ReferenceEntry {
                sketch: id,
                sketch_name: name.clone(),
                link: l.id.clone(),
                kind: serde_json::to_value(l.kind).ok().and_then(|k| k.as_str().map(str::to_string)).unwrap_or_default(),
                source: l.source.describe(),
                bodies: l.source.bodies().into_iter().map(str::to_string).collect(),
                occurrence: l.placement.as_ref().map(|p| placement_info(s, &p.source)),
                author: l.placement.as_ref().map(|p| placement_info(s, &p.author)),
                status: status.into(),
                hidden: l.hidden,
                frozen: l.frozen,
                construction,
                omitted: l.omit_edges.clone(),
                curves,
                points,
                reason,
                stale: drifted,
                lost: lost || gone.is_some(),
                missing_edges,
                stale_curves,
            });
        }
    }
    reply(ReferencesResult { references: out, param_warnings: Vec::new() })
}

fn update_references(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.update_references";
    let targets = target_sketches(s, p, cmd, true)?;
    let mut files: Option<FilesUpdate> = None;
    if bool_(p, "files").unwrap_or(false) {
        let update = super::find_command("component.update_links").ok_or_else(|| bad(cmd, "component.update_links is missing"))?;
        let (mut updated, mut unchanged, mut unavailable) = (Vec::new(), Vec::new(), Vec::new());
        let linked: Vec<u64> = s.doc.links.keys().copied().collect();
        for comp in linked {
            // The host decides on the file update as if it were asked for it directly: a refusal
            // reads nothing and changes nothing, and the outer command fails with it.
            let params = json!({"component": comp});
            s.check_command(update, &params)?;
            match update.run_nested(s, &params) {
                Ok(v) => {
                    let names = |k: &str| v[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
                    updated.extend(names("updated"));
                    unchanged.extend(names("unchanged"));
                }
                // Its bodies stay as they were: usable, but not known to be current.
                Err(e) => unavailable.push(UnavailableFile { component: comp, error: e.to_string() }),
            }
        }
        files = Some(FilesUpdate { updated, unchanged, unavailable });
    }
    let reproject = bool_(p, "reproject").unwrap_or(false);
    let mut captured: Vec<u64> = Vec::new();
    if bool_(p, "capture").unwrap_or(false) {
        let read: std::collections::BTreeSet<u64> = targets
            .iter()
            .filter_map(|id| sketch_store::read(&s.doc, *id).ok())
            .flat_map(|sk| sk.links.iter().filter_map(|l| l.placement.clone()))
            .flat_map(|p| p.source.into_iter().chain(p.author))
            .collect();
        // The exploded view is shown, never captured (as component.capture_position does).
        let moves: Vec<(u64, solidcraft_doc::Mat)> = s.uncaptured_moves().iter().filter(|(o, _)| read.contains(o)).map(|(o, m)| (*o, *m)).collect();
        for (o, _) in &moves {
            s.clear_pending_move(*o);
        }
        let doc = s.doc_mut();
        for (o, m) in &moves {
            if let Some(x) = doc.occurrences.iter_mut().find(|x| x.id == *o) {
                x.transform = *m;
            }
        }
        captured = moves.into_iter().map(|(o, _)| o).collect();
    }
    s.refresh();
    let mut links = Vec::new();
    let mut lost = false;
    for id in &targets {
        let mut doc = (*s.doc).clone();
        let before = sketch_store::read(&doc, *id)?.clone();
        let mut sk = before.clone();
        // With `reproject`, the frozen projections are read once like the others, then frozen again.
        let held: Vec<String> =
            if reproject { before.links.iter().filter(|l| held_on_purpose(l)).map(|l| l.id.clone()).collect() } else { Vec::new() };
        // A held link whose named source is gone is lost (and left as it was); the rest of the
        // sketch is read as it is without `reproject`.
        let (read, gone) = read_holding(s, *id, &mut sk, &held)?;
        let mut warnings: Vec<String> = gone.iter().map(solidcraft_doc::LostProjection::warning).collect();
        warnings.extend(read);
        for l in sk.links.iter().filter(|l| l.kind != LinkKind::Text) {
            let status = if gone.iter().any(|p| p.link == l.id) {
                lost = true;
                "lost"
            } else if l.frozen {
                "frozen"
            } else if l.lost {
                lost = true;
                "lost"
            } else if moved(&link_spots(&before, &l.id), &link_spots(&sk, &l.id))
                || before.link(&l.id).map(|b| &b.source) != Some(&l.source)
                || (held.contains(&l.id) && !before.link_curves_differing(&sk, &l.id).is_empty())
            {
                "changed"
            } else {
                "unchanged"
            };
            links.push(LinkUpdate::Link { sketch: *id, link: l.id.clone(), source: l.source.describe(), status: status.into() });
        }
        // A frozen projection is not read, so it is never lost: one whose source could not be read
        // keeps its geometry and stays as it was (it was reported lost above).
        for l in &held {
            sk.set_link_frozen(l, true)?;
            if sk.link(l).is_some_and(|x| x.lost) {
                sk.set_link_lost(l, before.link(l).is_some_and(|b| b.lost));
            }
        }
        if sk != before {
            sketch_store::write(&mut doc, *id, sk)?;
            keep_followers(&mut doc, &s.doc, *id, &held);
            s.set_doc(doc);
            s.refresh();
        }
        if !warnings.is_empty() {
            links.push(LinkUpdate::Warnings { sketch: *id, warnings });
        }
    }
    // What follows the first updated sketch is rebuilt by the refresh; report what failed.
    let first = targets.iter().filter_map(|id| s.doc.features.iter().position(|f| f.id == *id)).min();
    let failed: Vec<FailedFeature> = match first {
        Some(at) => s
            .doc
            .features
            .iter()
            .skip(at)
            .filter_map(|f| {
                s.model.result(f.id).and_then(|r| r.error.clone()).map(|error| FailedFeature { feature: f.id, name: f.name.clone(), error })
            })
            .collect(),
        None => Vec::new(),
    };
    let unavailable = files.as_ref().is_some_and(|f| !f.unavailable.is_empty());
    let ok = failed.is_empty() && !lost && !unavailable;
    reply(UpdateReferencesResult { links, captured, files, failed, ok, param_warnings: Vec::new() })
}

fn freeze_link(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.freeze_link";
    // Frozen where the model shows it now: `edit` reads the links first.
    let before = s.doc.clone();
    let design_sketch = (!s.sheet_sketching()).then(|| sketch_store::target(s, p, cmd)).transpose()?;
    let (links, info) = edit(s, p, cmd, false, |sk, doc| {
        let links = named_links(sk, p, cmd)?;
        for l in &links {
            sk.set_link_frozen(l, true)?;
        }
        // One whose source can't be read stays as it was stored, though that may have been reversed.
        if let Some(id) = design_sketch {
            sketch_store::write(doc, id, sk.clone())?;
            keep_followers(doc, &before, id, &links);
        }
        Ok(links)
    })?;
    reply(FreezeLinkResult { frozen: links, sketch: solve_info(&info), param_warnings: Vec::new() })
}

/// The links `links` of sketch `id` were frozen in `before` or are now, and may have been read again:
/// what is taken from them keeps its place ([`solidcraft_doc::project::turn_followers_since`]). A
/// reversal of the source left that alone while they were frozen, as they stayed as they were. It can
/// only do so where they say what they were made from ([`solidcraft_doc::project::turn_followers`]), so
/// frozen ones that didn't aren't asked.
fn keep_followers(doc: &mut solidcraft_doc::Document, before: &solidcraft_doc::Document, id: u64, links: &[String]) {
    let Ok(was) = sketch_store::read(before, id) else { return };
    let followed = |l: &&String| was.link(l).is_some_and(|link| !link.frozen) || was.made_from(l).is_some();
    let links: Vec<String> = links.iter().filter(followed).cloned().collect();
    solidcraft_doc::project::turn_followers_since(doc, before, id, &links);
}

fn resume_link(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.resume_link";
    let id = sketch_store::target(s, p, cmd)?;
    let mut doc = (*s.doc).clone();
    let mut sk = sketch_store::read(&doc, id)?.clone();
    let links = named_links(&sk, p, cmd)?;
    for l in &links {
        refuse_kept(&sk, l, cmd)?;
        sk.set_link_frozen(l, false)?;
    }
    let warnings = super::sketch_project::refresh(s, &doc, id, &mut sk);
    sketch_store::write(&mut doc, id, sk)?;
    keep_followers(&mut doc, &s.doc, id, &links);
    s.set_doc(doc);
    reply(ResumeLinkResult { resumed: links, warnings, param_warnings: Vec::new() })
}

fn repair_link(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.repair_link";
    let id = sketch_store::active(s).ok_or_else(|| EngineError::Other("no sketch is being edited".into()))?;
    let link = str_(p, "link").ok_or_else(|| bad(cmd, "`link` must name the link to repair"))?.to_string();
    let reference = p.get("ref").ok_or_else(|| bad(cmd, "`ref` must give the new source"))?;
    let mut doc = (*s.doc).clone();
    let mut sk = sketch_store::read(&doc, id)?.clone();
    let old = sk.link(&link).cloned().ok_or_else(|| bad(cmd, format!("no link `{link}`")))?;
    if old.kind == LinkKind::Text {
        return Err(bad(cmd, "a text is not a reference"));
    }
    refuse_kept(&sk, &link, cmd)?;
    // The new source, resolved as a new link of its own in a scratch copy of the sketch.
    let mut others = sk.clone();
    others.links.retain(|l| l.id != link);
    let (src, placement) = super::sketch_project::pick(s, &doc, id, &others, reference, cmd, true, super::sketch_project::PickedIn::Component)?;
    super::sketch_project::refresh(s, &doc, id, &mut sk);
    let mut scratch = sk.clone();
    let what = src.describe();
    let fresh = super::sketch_project::add_link(s, &doc, id, &mut scratch, old.kind, src, placement).map_err(|e| bad(cmd, format!("{what}: {e}")))?;
    let new = scratch.link(&fresh).cloned().ok_or_else(|| bad(cmd, "the new source gave nothing"))?;
    let curves = scratch.link_curves(&fresh);
    let used: std::collections::BTreeSet<usize> = curves.iter().filter_map(|c| scratch.curves.get(*c)).flat_map(|c| c.kind.point_ids()).collect();
    let mut geom: Vec<LinkGeom> = curves.iter().filter_map(|c| scratch.curve_link_geom(*c)).collect();
    geom.extend(scratch.link_points(&fresh).into_iter().filter(|q| !used.contains(q)).filter_map(|q| scratch.point(q)).map(LinkGeom::Point));
    let wires: Vec<Vec<cad_values::Vec3>> = scratch.link_wires(&fresh).iter().filter_map(|w| scratch.wires.get(*w).map(|w| w.pts.clone())).collect();
    if let Some(l) = sk.links.iter_mut().find(|l| l.id == link) {
        l.source = new.source;
        l.face_name = new.face_name;
        l.edge_name = new.edge_name;
        l.read_planes = new.read_planes;
        l.vertex_name = new.vertex_name;
        l.placement = new.placement;
        // The new source's captured sketch frames (#17980), none when it is not another sketch.
        l.sketch_placements = new.sketch_placements;
        // The new source is a link of its own, not the attachment face's border.
        l.auto_face = new.auto_face;
        l.scan_fit = new.scan_fit;
        l.lost = false;
        l.frozen = false;
        // Deleted members were edges of the old source.
        l.omit_edges.clear();
        l.curve_edges.clear();
    }
    sk.set_link_wires(&link, &wires)?;
    sk.source_now.0 = scratch.made_from(&fresh).map(|made| made.source.clone());
    sk.named_outside = doc.named_outside(id);
    let update = sk.relink(&link, &geom, &new.curve_edges)?;
    sketch_store::write(&mut doc, id, sk)?;
    solidcraft_doc::project::turn_followers_since(&mut doc, &s.doc, id, std::slice::from_ref(&link));
    s.set_doc(doc);
    let sk = sketch_store::read(&s.doc, id)?;
    let curves: Vec<String> = sk.link_curves(&link).iter().filter_map(|c| sk.curves.get(*c)).map(|c| c.id.clone()).collect();
    let points: Vec<String> = sk.link_points(&link).iter().filter_map(|q| sk.points.get(*q)).map(|q| q.id.clone()).collect();
    reply(RepairLinkResult { link, rebuilt: update.rebuilt, dropped_constraints: update.dropped, curves, points, param_warnings: Vec::new() })
}

fn remove_link(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.remove_link";
    let (removed, info) = edit(s, p, cmd, false, |sk, doc| {
        let links = named_links(sk, p, cmd)?;
        for l in &links {
            let wires: Vec<String> = sk.link_wires(l).iter().filter_map(|w| sk.wires.get(*w).map(|w| w.id.clone())).collect();
            sk.remove_wires(&wires);
            let points: Vec<String> = sk.link_points(l).iter().filter_map(|q| sk.points.get(*q).map(|q| q.id.clone())).collect();
            let curves = sk.link_curves(l);
            sk.remove_curves(&curves);
            let points: Vec<usize> = points.iter().filter_map(|q| sk.point_index(q)).collect();
            sk.remove_points(&points);
            // A link left without entities (only 3D curves, say) goes too.
            sk.links.retain(|x| x.id != *l);
        }
        doc.prune_model_params();
        Ok(links)
    })?;
    s.doc_mut().prune_model_params();
    reply(RemoveLinkResult { removed, sketch: solve_info(&info), param_warnings: Vec::new() })
}

fn link_visibility(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.link_visibility";
    let want = bool_(p, "visible");
    let (out, info) = edit(s, p, cmd, false, |sk, _| {
        let links = named_links(sk, p, cmd)?;
        let visible = want.unwrap_or_else(|| links.iter().any(|l| sk.link(l).is_some_and(|l| l.hidden)));
        for l in sk.links.iter_mut().filter(|l| links.contains(&l.id)) {
            l.hidden = !visible;
        }
        Ok((links, visible))
    })?;
    let (links, visible) = out;
    reply(LinkVisibilityResult { links, visible, sketch: solve_info(&info), param_warnings: Vec::new() })
}

#[cfg(test)]
#[path = "sketch_link_manage_tests.rs"]
mod manage_tests;
