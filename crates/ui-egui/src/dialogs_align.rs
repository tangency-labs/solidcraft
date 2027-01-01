//! The Align dialog's command: what each From and To pick stands for, and the bodies it moves.
pub(crate) mod cumulative;

use serde_json::{Value, json};
use solidcraft_engine::doc::Mat;
use solidcraft_engine::{Sel, Session};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, Vec3, construct_ref, plane_value, sels};
use crate::selection::{SelectionExt as _, point_value as pt};

pub(crate) mod frames;

/// The Align dialog's command and its parameters: `solid.align` for bodies, `occurrence.align`
/// for components.
pub(crate) fn command(app: &SolveApp, d: &Dialog) -> Result<(&'static str, Value), String> {
    let Kind::Align { flip, components, axes, angle } = &d.kind else { return Err("this is not the Align dialog".into()) };
    let s = &app.session;
    let from = sels(d, 1).first().ok_or("select what to move from first")?;
    sels(d, 2).first().ok_or("select where to move it to first")?;
    // Bodies or Components left empty: what the From pick is on moves.
    let owner = match from {
        Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } if !body.is_empty() => Some(body.as_str()),
        _ => None,
    };
    let picked = sels(d, 0);
    let mut moved = Vec::new();
    let mut p = if *components {
        let paths = crate::dialogs::align_components(app, d)?;
        json!({"paths": paths, "flip": flip})
    } else {
        let mut p = json!({"flip": flip});
        if picked.is_empty() {
            moved = vec![owner.ok_or("the From pick is on no body: pick the bodies to move")?.to_string()];
            p["bodies"] = json!(moved);
        } else {
            let explicit_bodies = picked.body_names();
            let features = crate::dialogs::sel_feature_ids(picked);
            // Resolve picked features to live world body names so `moved.contains(...)` and
            // `circle_frame`/`face_frame` treat feature-picked bodies identically to explicit ones.
            moved = match d.editing {
                None => {
                    let st = crate::open_meshing::session_world(s);
                    crate::dialogs::resolve_sel_body_names(&s.doc, &st, picked)
                }
                Some((eid, _)) => {
                    let before = s.model.state_before(eid);
                    let raw = crate::dialogs::resolve_sel_body_names(&s.doc, &before, picked);
                    if s.doc.occurrences.is_empty() {
                        raw
                    } else {
                        let frames = s.placed_document().body_frames_with_source(&before);
                        let mut world_names = Vec::new();
                        for name in raw {
                            let mut matched = false;
                            for (world, own, ..) in &frames {
                                if world == &name || own == &name {
                                    if !world_names.contains(world) {
                                        world_names.push(world.clone());
                                    }
                                    matched = true;
                                }
                            }
                            if !matched && !world_names.contains(&name) {
                                world_names.push(name);
                            }
                        }
                        world_names
                    }
                }
            };
            if !explicit_bodies.is_empty() || features.is_empty() {
                p["bodies"] = json!(explicit_bodies);
            }
            if !features.is_empty() {
                p["body_features"] = json!(features);
            }
        }
        if *axes != [true; 3] && !frames::enabled(d) {
            p["axes"] = json!(axes);
        }
        p
    };
    if frames::enabled(d) {
        if let Some(Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. }) = sels(d, 2).first()
            && moved.contains(body)
        {
            return Err("the To pick is on a body that moves: pick the target on another body".into());
        }
        return frames::command(app, d, p, *components, angle);
    }
    // Round to round (Gabe, round 3): with both picks ends (a rim, or an end face for its rim) the
    // picked ends meet; with a side face on either, coaxial only: the part keeps its place along
    // the axis. Each pick stands for one of its rims either way. Only Auto (and the round snaps)
    // read a pick as round; Center and Joint Origin keep their own meaning.
    let snap_of = |key: &str| match d.extra.get(&format!("{key}_snap")).and_then(Value::as_str) {
        Some("origin" | "plane") if *components => "auto",
        snap => snap.unwrap_or("auto"),
    };
    let round =
        |i: usize, key: &str| sels(d, i).first().filter(|_| matches!(snap_of(key), "auto" | "picked" | "circle")).and_then(|sel| round_pick(s, sel));
    let rounds = [round(1, "from"), round(2, "to")];
    let both_round = rounds.iter().all(Option::is_some);
    let coaxial = both_round && rounds.iter().flatten().any(|r| r.0 == Round::Side);
    for (i, key) in [(1, "from"), (2, "to")] {
        // Auto takes what is under the cursor. Components list no Joint Origin or Onto Plane: a
        // remembered one is Auto there, as the list shows it.
        let snap = snap_of(key);
        let side: Option<Sel> = rounds[i - 1].clone().filter(|_| both_round).map(|(_, rim)| rim).or_else(|| sels(d, i).first().cloned());
        // A round edge is its circle, not its centre point: a point has no direction for the
        // bodies to turn by, nor for Flip to turn them over.
        // The command takes no frame on what moves as a target: a To pick there stays as picked.
        let frame = |sel: &Sel| match snap {
            _ if key == "to" && matches!(sel, Sel::Face { body, .. } | Sel::Edge { body, .. } if moved.contains(body)) => None,
            // A To face stands for its plane (the command takes `to_face` so): the part keeps where
            // it is across it, rather than meeting its centre.
            "auto" if key == "to" => circle_frame(s, sel, &moved),
            "auto" => circle_frame(s, sel, &moved).or_else(|| face_frame(s, sel, &moved)),
            "picked" | "circle" => circle_frame(s, sel, &moved),
            _ => None,
        };
        if !*components && let Some(frame) = side.as_ref().and_then(frame) {
            p[format!("{key}_frame")] = frame;
            continue;
        }
        // A round pick where no frame can be (another component, components): its exact
        // circle's centre and axis, never a point on its rim.
        let on_moved = |sel: &Sel| matches!(sel, Sel::Face { body, .. } | Sel::Edge { body, .. } if moved.contains(body));
        if matches!(snap, "auto" | "picked")
            && let Some(sel @ (Sel::Face { point, .. } | Sel::Edge { point, .. })) = side.as_ref()
            && !(key == "to" && on_moved(sel))
            && is_round(s, sel)
        {
            p[key] = json!({"snap": "circle_center", "at": pt(*point)});
            continue;
        }
        match (side.as_ref(), snap) {
            // Onto Plane sets the bodies on a plane: a planar face or a plane, nothing else.
            (Some(sel), "plane") if key == "to" && !*components && !matches!(sel, Sel::Face { .. } | Sel::Plane { .. }) => {
                return Err("Onto Plane takes a planar face or a plane".into());
            }
            // A sketch point or circle is a frame whatever the snap: the bodies follow it
            // when it moves (#6257).
            (Some(sel @ (Sel::SketchPoint { .. } | Sel::SketchCurve { .. })), _) if !*components => {
                p[format!("{key}_frame")] = construct_ref(app, sel)?
            }
            // The joint origin the Joint dialog makes of the pick, found again by name.
            (Some(sel @ (Sel::Face { .. } | Sel::Edge { .. } | Sel::Vertex { .. })), "origin")
                if !*components && !matches!(sel, Sel::Vertex { body, .. } if body.is_empty()) =>
            {
                p[format!("{key}_frame")] = crate::dialogs_assembly::snap_of(s, sel).ok_or("this pick has no joint origin")?.param;
            }
            (Some(Sel::Face { point, .. }), "center") => p[key] = json!({"snap": "face_center", "at": pt(*point)}),
            (Some(Sel::Face { point, .. } | Sel::Edge { point, .. }), "circle") => p[key] = json!({"snap": "circle_center", "at": pt(*point)}),
            // Onto Plane: the To face as the plane it lies in, so the bodies come onto it
            // along its normal only.
            (Some(sel @ Sel::Face { .. }), "plane") if key == "to" && !*components => {
                p["to_plane"] = plane_value(s, Some(sel)).ok_or("Onto Plane takes a planar face or a plane")?
            }
            (Some(Sel::Face { point, .. }), _) => p[format!("{key}_face")] = pt(*point),
            (Some(Sel::Edge { point, .. }), _) => p[key] = json!({"snap": "edge_mid", "at": pt(*point)}),
            // The origin point (a vertex of no body at the origin) stays the origin; a snap
            // point of no body elsewhere (a sketch line's middle) is where it is.
            (Some(Sel::Vertex { body, point }), _) if body.is_empty() && [point.x, point.y, point.z].iter().all(|v| v.abs() < 1e-9) => {
                p[key] = json!("origin")
            }
            (Some(Sel::Vertex { point, .. }), _) => p[key] = pt(*point),
            // A component's origin, where its placement now stands (#32392).
            (Some(Sel::ConstructionPoint { name, .. }), _) if s.origin_point(name).is_some() => p[key] = json!(s.origin_point(name).map(pt)),
            // A plane stays a plane, so the bodies follow it when it moves.
            (Some(Sel::Plane { name, feature }), _) => p[format!("{key}_plane")] = json!(Sel::pick_key(name, *feature)),
            _ => return Err("pick faces, edges, vertices, planes or sketch points".into()),
        }
    }
    // Coaxial once both sides went out as circles (a circle frame or a circle centre).
    let circle = |key: &str| {
        p.get(format!("{key}_frame")).is_some_and(|f| f.get("circle").is_some())
            || p.get(key).and_then(|v| v.get("snap")).and_then(Value::as_str) == Some("circle_center")
    };
    if coaxial && circle("from") && circle("to") {
        p["coaxial"] = json!(true);
    }
    // A target on what moves would move away with it: say so in the dialog's words.
    if p.get("to_frame").is_some()
        && let Some(Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. }) = sels(d, 2).first()
        && moved.contains(body)
    {
        return Err("the To pick is on a body that moves: pick the target on another body".into());
    }
    // Axes limit a point-to-point move; a face, plane or frame pick has no point to limit, and the
    // command would refuse with its parameter names (#13502). Say it in the dialog's words.
    if p.get("axes").is_some() && (faces_a_way(&p, "from") || faces_a_way(&p, "to")) {
        return Err(
            "X, Y and Z limit a move between points: tick all three for a face, a face or circle center, a round edge, a plane or a frame; or pick vertices or straight edges"
                .into(),
        );
    }
    // Frames and a turn are the bodies' (#6257); components align without them.
    if !*components && !angle.trim().is_empty() {
        p["angle"] = json!(angle.trim());
    }
    // Flip has nothing to turn over between two points: sent off, the ticked value kept for when
    // a side faces a way again.
    if !faces_a_way(&p, "from") && !faces_a_way(&p, "to") {
        p["flip"] = json!(false);
    }
    Ok((if *components { "occurrence.align" } else { "solid.align" }, p))
}

/// Whether side `key` of command `p` faces a way, as the command decides: a face, a face or
/// circle centre, a plane or a frame does; a point, a vertex or an edge's middle does not.
fn faces_a_way(p: &Value, key: &str) -> bool {
    ["face", "plane", "frame"].iter().any(|k| p.get(format!("{key}_{k}")).is_some())
        || matches!(p.get(key).and_then(|v| v.get("snap")).and_then(Value::as_str), Some("face_center" | "circle_center"))
}

/// The Bodies or Components input's tooltip: what moves when it is left empty.
pub(crate) fn objects_tip(components: bool) -> &'static str {
    if components { "dialog.align_components_tip" } else { "dialog.align_objects_tip" }
}

/// Why Flip has no effect, as a message id: it needs one side that faces a way. `None` while
/// either side is unpicked or the command cannot be built yet (it says why).
pub(crate) fn flip_blocked(app: &SolveApp, d: &Dialog) -> Option<&'static str> {
    if frames::enabled(d) {
        return (!frames::axes(d)[3..].contains(&true)).then_some("align.axes_tip");
    }
    let (_, p) = command(app, d).ok()?;
    (!faces_a_way(&p, "from") && !faces_a_way(&p, "to")).then_some("dialog.align_flip_needs")
}

/// The snaps Align offers under Advanced: only those that change what Auto does. Center puts a
/// face's centre on the other side; Joint Origin takes the Joint dialog's origin of the pick, which
/// follows the part when it changes (bodies only).
pub(crate) const SNAPS: [(&str, &str); 3] = [("Auto", "auto"), ("Center", "center"), ("Joint Origin", "origin")];

/// A round edge or cylindrical face picked for a side of bodies `moved`, as its circle (found
/// from its exact geometry): a joint origin at its centre whose z is its axis, which the bodies
/// turn to meet and Flip turns over. `None` for any other pick, or where the command takes no
/// frame: on another component than the bodies, or on one placed more than once.
pub(crate) fn circle_frame(s: &Session, sel: &Sel, moved: &[String]) -> Option<Value> {
    let (body, point) = match sel {
        Sel::Edge { body, index, point } if is_circle(s, body, *index) => (body, point),
        Sel::Face { body, index, point } if is_cylinder(s, body, *index) => (body, point),
        _ => return None,
    };
    frame_on(s, body, moved, json!({"circle": pt(*point)}))
}

/// A flat face picked for a side, as a frame at its centre whose z is its normal: the faces meet
/// centre on centre. `None` as for [`circle_frame`].
fn face_frame(s: &Session, sel: &Sel, moved: &[String]) -> Option<Value> {
    let Sel::Face { body, index, point } = sel else { return None };
    crate::dialogs::planar_face(s, body, *index)?;
    frame_on(s, body, moved, json!({"face": pt(*point)}))
}

/// What a round pick is, for round to round.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Round {
    /// A circular edge.
    Rim,
    /// A flat face bounded by circles about one centre (a pin's end, a blind hole's floor).
    End,
    /// A cylindrical face (a pin's or a hole's wall).
    Side,
}

/// `sel` as a round pick: what it is, and the rim that stands for it (the circular edge itself;
/// an end face's rim; the rim of a side face nearest the pick). `None` for anything not round.
fn round_pick(s: &Session, sel: &Sel) -> Option<(Round, Sel)> {
    use solidcraft_engine::geom::prelude::*;
    use solidcraft_engine::kernel::{self, FaceSurface};
    let (body, index, point) = match sel {
        Sel::Edge { .. } if is_round(s, sel) => return Some((Round::Rim, sel.clone())),
        Sel::Face { body, index, point } => (body, *index, *point),
        _ => return None,
    };
    let st = crate::open_meshing::session_world(s);
    let b = st.body(body)?;
    let found = kernel::guard("align round pick", || {
        let surface = kernel::face_surface(&b.body, index);
        let edges = kernel::face_edge_indices(&b.body, index);
        let circles: Vec<(usize, kernel::EdgeCircle)> = edges.iter().filter_map(|&e| kernel::edge_circle(&b.body, e).map(|c| (e, c))).collect();
        Ok(match surface {
            // A wall: its rim nearest the pick.
            Some(FaceSurface::Cylinder { .. }) => {
                let rims: Vec<usize> = circles.iter().map(|&(e, _)| e).collect();
                if rims.is_empty() { None } else { kernel::circle_edge_at(&b.body, point, f64::MAX, &rims)?.map(|(e, _)| (Round::Side, e)) }
            }
            // A flat face bounded by circles about one centre only.
            Some(FaceSurface::Plane { .. }) if !circles.is_empty() && circles.len() == edges.len() => {
                let c = circles[0].1.center;
                circles.iter().all(|x| x.1.center.dist(c) <= 1e-6 * (1.0 + x.1.radius)).then_some((Round::End, circles[0].0))
            }
            _ => None,
        })
    });
    let (kind, e) = found.ok().flatten()?;
    let rim = *b.mesh().edges.get(e)?.first()?;
    Some((kind, Sel::Edge { body: body.clone(), index: e, point: rim }))
}

/// Whether `sel` is a circular edge or a cylindrical face, by its exact geometry.
fn is_round(s: &Session, sel: &Sel) -> bool {
    match sel {
        Sel::Edge { body, index, .. } => is_circle(s, body, *index),
        Sel::Face { body, index, .. } => is_cylinder(s, body, *index),
        _ => false,
    }
}

/// Whether edge `index` of `body` is a circle by its exact curve, whatever the display mesh draws.
pub(crate) fn is_circle(s: &Session, body: &str, index: usize) -> bool {
    use solidcraft_engine::kernel;
    let st = crate::open_meshing::session_world(s);
    st.body(body).is_some_and(|b| matches!(kernel::guard("align edge circle", || Ok(kernel::edge_circle(&b.body, index))), Ok(Some(_))))
}

fn is_cylinder(s: &Session, body: &str, index: usize) -> bool {
    use solidcraft_engine::kernel::{self, FaceSurface};
    let st = crate::open_meshing::session_world(s);
    st.body(body).is_some_and(|b| {
        matches!(kernel::guard("align face surface", || Ok(kernel::face_surface(&b.body, index))), Ok(Some(FaceSurface::Cylinder { .. })))
    })
}

/// `param` as a frame on `body`, with the placement it was picked on, when the command takes a
/// frame there for bodies `moved`.
fn frame_on(s: &Session, body: &str, moved: &[String], mut param: Value) -> Option<Value> {
    let st = crate::open_meshing::session_world(s);
    let component = |name: &str| st.body(name).map(|b| s.doc.model_body_component(b));
    let on = component(body)?;
    if moved.iter().any(|m| component(m) != Some(on)) || (on != 0 && s.doc.occurrences.iter().filter(|o| o.component == on).count() != 1) {
        return None;
    }
    if let (Some(path), Value::Object(m)) = (crate::dialogs_assembly::placement_of_body(s, body), &mut param)
        && let Some(last) = path.last()
    {
        m.insert("occurrence".into(), json!(last));
        m.insert("path".into(), json!(path));
    }
    Some(param)
}

/// The open Align dialog's From and To faces and edges, each with the colour the view draws it in.
pub(crate) fn coloured_picks(app: &SolveApp) -> Vec<(Sel, egui::Color32)> {
    let Some(d) = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Align { .. })) else { return Vec::new() };
    let t = solidcraft_theme::Tokens::get();
    let geometry = |sel: &&Sel| matches!(sel, Sel::Face { .. } | Sel::Edge { .. });
    [(1, t.bend_down), (2, t.bend_up)]
        .into_iter()
        .flat_map(|(i, colour)| sels(d, i).iter().filter(geometry).map(move |sel| (sel.clone(), colour)))
        .collect()
}

/// Whether Align's active input is its From or To, taking faces: there a face's centre or an
/// edge's middle that snaps under the pointer stands for the face ([`snap_as_face`]).
pub(crate) fn faces_over_snaps(app: &SolveApp) -> bool {
    app.dialog
        .as_ref()
        .filter(|d| matches!(d.kind, Kind::Align { .. }) && matches!(d.active, 1 | 2))
        .and_then(|d| d.active_input())
        .is_some_and(|i| i.accept & crate::selection::FACES != 0)
}

/// Whether the snap point at `at` (where it shows) is picked as `face`, the face under the
/// pointer: in Align's From or To, a face's centre woken by that face, or the middle of an edge of
/// the same body that bounds that face. A point there would only slide the part, never turn it to
/// the face. A vertex, a hole's centre, an edge's end and a sketch curve's points
/// stay points, as does a centre or middle that another face or body woke.
pub(crate) fn snap_as_face(app: &SolveApp, at: Vec3, kind: solidcraft_engine::snap::SnapKind, face: &crate::viewport::Hit) -> bool {
    use solidcraft_engine::snap::SnapKind;
    let crate::viewport::Hit::Face { body, index, .. } = face else { return false };
    if !matches!(kind, SnapKind::FaceCentre | SnapKind::Middle) || !faces_over_snaps(app) {
        return false;
    }
    match crate::snap_wake::snapped(app, at).map(|(item, _)| item) {
        Some(Sel::Face { body: b, index: i, .. }) => kind == SnapKind::FaceCentre && b == body && i == index,
        Some(Sel::Edge { body: b, index: edge, .. }) if kind == SnapKind::Middle && b == body => {
            let st = crate::open_meshing::session_world(&app.session);
            st.body(body).is_some_and(|b| b.mesh().edge_faces.get(*edge).is_some_and(|faces| faces.iter().any(|f| *f as usize == *index)))
        }
        _ => false,
    }
}

/// Whether the open Align has both its picks: the preview then shows the part where it lands, so
/// its From and To picks are no longer lit.
pub(crate) fn picked_both(app: &SolveApp) -> bool {
    app.preview.active
        && app.preview.error.is_none()
        && app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Align { .. })).is_some_and(|d| !sels(d, 1).is_empty() && !sels(d, 2).is_empty())
}

/// The move a previewed `solid.align` (`cmds`, run on `s` into `p`) makes of its bodies in the
/// world: the feature's own ([`solidcraft_engine::doc::align_motion`]) taken out of the bodies'
/// frame. `None` for other commands.
pub(crate) fn world_motion(s: &Session, p: &solidcraft_engine::Preview, cmds: &[(String, Value)]) -> Option<Mat> {
    use solidcraft_engine::doc::{align_motion, mat_inverse, mat_mul};
    let [(command, params)] = cmds else { return None };
    if command != "solid.align" {
        return None;
    }
    let id = p.replies.first()?.get("feature")?.as_u64()?;
    let f = p.doc.feature(id)?;
    let (vals, _) = p.doc.param_values();
    let before = p.model.state_before(id);
    let local = align_motion(&p.doc, &vals, &f.kind, f.component, &before).ok()?;
    let frames = s.placed_document().body_frames_with_source(&s.model.state());
    let own_of = |body: &str| -> String {
        frames.iter().find(|(world, own, ..)| world == body || own == body).map_or_else(|| body.to_string(), |(_, own, ..)| own.clone())
    };
    let mut bodies: Vec<String> = Vec::new();
    if let Some(arr) = params.get("bodies").and_then(Value::as_array) {
        for name in arr.iter().filter_map(Value::as_str) {
            let own = own_of(name);
            if !bodies.contains(&own) {
                bodies.push(own);
            }
        }
    }
    if let Some(arr) = params.get("body_features").and_then(Value::as_array) {
        for fid in arr.iter().filter_map(Value::as_u64) {
            if p.doc.feature(fid).is_some_and(|f| !f.suppressed) {
                for name in before.feature_body_names(fid) {
                    if !bodies.iter().any(|b| b == name) {
                        bodies.push(name.to_string());
                    }
                }
            }
        }
    }
    let frame_of =
        |body: &str| frames.iter().find(|(world, own, ..)| world == body || own == body).map_or(solidcraft_engine::doc::IDENTITY, |(.., m)| *m);
    // Bodies in differently placed frames each move otherwise in the world: no one move to ease.
    let frame = frame_of(bodies.first()?);
    if bodies.iter().any(|b| frame_of(b) != frame) || p.replies.first()?.get("changed_bodies")?.as_array()?.len() != bodies.len() {
        return None;
    }
    Some(mat_mul(&mat_mul(&frame, &local), &mat_inverse(&frame)?))
}

/// Where a preview of Align (`cmds`, run on `s` into `p`) puts each of the bodies `replaced` that it
/// stands in for: the body's name in the view and its move in the world, read from the placements
/// before and after. Components have no [`world_motion`], and neither do the copies of a part that
/// each go their own way. A Move too large for `move_preview` moves its bodies by its own values.
pub(crate) fn shown_moves(s: &Session, p: &solidcraft_engine::Preview, cmds: &[(String, Value)], replaced: &[String]) -> Vec<(String, Mat)> {
    use solidcraft_engine::doc::{IDENTITY, align_motion, mat_inverse, mat_mul};
    let (Some((command, params)), Some(reply)) = (cmds.first().filter(|_| cmds.len() == 1), p.replies.first()) else { return Vec::new() };
    // The feature's own move, in its bodies' frame. Components only get another placement. A Move's
    // values are in the world.
    let mut whole = None;
    let local = match command.as_str() {
        "occurrence.align" => IDENTITY,
        // Without an origin and an axis, a turn is about each body's own frame.
        "solid.move" if params.get("angle").is_none() || (params.get("origin").is_some() && params.get("axis").is_some()) => {
            whole = crate::dialogs_move::transform_in(&s.doc, params).ok();
            if whole.is_none() {
                return Vec::new();
            }
            IDENTITY
        }
        "solid.align" => {
            let feature = reply.get("feature").and_then(Value::as_u64).and_then(|id| p.doc.feature(id));
            let (vals, _) = p.doc.param_values();
            match feature.and_then(|f| align_motion(&p.doc, &vals, &f.kind, f.component, &p.model.state_before(f.id)).ok()) {
                Some(m) => m,
                None => return Vec::new(),
            }
        }
        _ => return Vec::new(),
    };
    let changed: std::collections::HashSet<&str> =
        reply.get("changed_bodies").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    let shown: std::collections::HashSet<&str> = replaced.iter().map(String::as_str).collect();
    let after = p.shown_doc.body_frames_with_source(&p.model.state());
    let after: std::collections::HashMap<(&str, &[u64]), &Mat> =
        after.iter().map(|(_, own, _, path, frame)| ((own.as_str(), path.as_slice()), frame)).collect();
    let before = s.placed_document().body_frames_with_source(&s.model.state());
    before
        .iter()
        .filter(|(world, ..)| shown.contains(world.as_str()))
        .filter_map(|(world, own, _, path, frame)| {
            let now = after.get(&(own.as_str(), path.as_slice()))?;
            let moved = changed.contains(own.as_str()) || changed.contains(world.as_str());
            if let Some(whole) = whole.filter(|_| moved) {
                return Some((world.clone(), whole));
            }
            let lands = if moved { mat_mul(now, &local) } else { **now };
            Some((world.clone(), mat_mul(&lands, &mat_inverse(frame)?)))
        })
        .collect()
}

/// The part of the way from move `from` to move `to` (both in the world) that Align's eased move
/// shows at `t` (0 to 1 of its time), eased out: the turn by the shortest arc, `centre` (the moved
/// bodies' middle) along a straight line. At 1, `to` itself.
pub(crate) fn eased_pose(from: &Mat, to: &Mat, centre: Vec3, t: f64) -> Mat {
    solidcraft_kernel::affine::eased_pose(from, to, centre.into(), t)
}

/// Whether moves `a` and `b` differ too little to be seen moving between (0.01 mm, 1e-4 per
/// rotation entry).
pub(crate) fn near_pose(a: &Mat, b: &Mat) -> bool {
    (0..4).all(|c| (0..3).all(|r| (a[c][r] - b[c][r]).abs() <= if c == 3 { 1e-2 } else { 1e-4 }))
}

#[cfg(test)]
#[path = "dialogs_align_tests.rs"]
pub(crate) mod tests;
