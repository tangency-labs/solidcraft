//! On-canvas command input: while a feature dialog is open, its main value (extrude distance,
//! fillet radius…) gets a value box in the viewport next to the geometry, and an arrow
//! (extrude, fillet, shell, move) that can be dragged: values snap to round steps (hold Alt or
//! Ctrl for a free drag) and the dialog follows. The box takes the keyboard as soon as the
//! command has its geometry, so typing a number sets the value at once; Enter applies, Tab
//! moves on, Esc cancels.

use crate::ui_kit::BackingTooltipExt as _;
use crate::ui_kit::{Container, Surface};
use egui::{Color32, Pos2, Stroke, vec2};
use solidcore_record::{Vec2, Vec3};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::PatternDistance;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::geom::Mesh;
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::viewport::{Proj, projected_polygon};
use solidcraft_theme::Tokens;

/// Where the dialog's geometry is: a base point and, for values that can be dragged, the
/// direction a growing value points.
pub fn anchor(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Option<Vec3>)> {
    let st = crate::open_meshing::session_world(&app.session);
    let item = anchor_item(app, d);
    let Some(first) = &item else { return stored_plane(d) };
    let (at, normal) = match first {
        Sel::Profile { sketch, index } => {
            let ss = st.sketch(*sketch)?;
            let plane = profile_plane(app, *sketch)?;
            let p = ss.profiles.get(*index)?;
            let centre = if matches!(d.kind, Kind::Extrude { .. }) {
                let regions: Vec<_> = d
                    .inputs
                    .first()?
                    .items
                    .iter()
                    .filter_map(|item| {
                        if let Sel::Profile { sketch: id, index } = item { (*id == *sketch).then(|| ss.profiles.get(*index)).flatten() } else { None }
                    })
                    .map(|p| p.region.clone())
                    .collect();
                let regions = solidcraft_engine::sketch::merge_regions(&regions);
                let points: Vec<_> = regions.iter().flat_map(|r| r.outer.polyline(1e-2)).collect();
                points.iter().fold(solidcore_record::Vec2::default(), |sum, p| sum + *p) * (1.0 / points.len().max(1) as f64)
            } else {
                p.region.interior_point()
            };
            (plane.to_world(centre), Some(plane.normal()))
        }
        Sel::Face { body, index, point } => (*point, crate::dialogs::planar_face(&app.session, body, *index).map(|(_, n)| n)),
        Sel::Edge { body, index, point } => (*point, st.body(body).and_then(|b| edge_bisector(&b.mesh(), *index, *point))),
        Sel::Vertex { point, .. } => (*point, None),
        Sel::SketchCurve { id, sketch } => {
            let ss = match sketch {
                Some(k) => st.sketch(*k)?,
                None => st.sketches.iter().rev().find(|ss| ss.sketch.curve_index(id).is_some())?,
            };
            let pts = ss.sketch.polyline(ss.sketch.curve_index(id)?);
            let (mid, tangent) = poly_mid(&pts)?;
            // An offset's drag arrow: the in-plane direction the distance grows along. The
            // command offsets a picked curve to its left, and the window's Flip row reverses it.
            // Symmetric hides Flip and offsets both ways, so the arrow keeps the left side.
            let dir = match &d.kind {
                Kind::SketchModify(crate::sketch_modify_ui::Mod::Offset { flip, mode, .. }) => {
                    let n = if *flip && !crate::sketch_modify_ui::offset_symmetric(*mode) { -tangent.perp() } else { tangent.perp() };
                    Some(ss.plane.to_world(mid + n) - ss.plane.to_world(mid))
                }
                // A thin extrude's curves extrude along their sketch's normal.
                Kind::Extrude { .. } | Kind::Surface(crate::dialogs_surface::Surf::Extrude { .. }) => Some(ss.plane.normal()),
                _ => None,
            };
            (ss.plane.to_world(mid), dir)
        }
        // A corner picked into a sketch window ("<sketch id>:<point id>", or a bare id when it
        // was selected outside one): the value box sits on the corner itself.
        Sel::SketchPoint { id } => (sketch_point_at(app, &st, id)?, None),
        Sel::Body { name } => (st.body(name)?.mesh().bounds().center(), None),
        // A feature picked as a whole (a pattern or mirror of features): the middle of what it
        // made, as a body sits at the middle of its box.
        Sel::Feature { id } => (crate::viewport::feature_bounds(app, *id)?.center(), None),
        Sel::Plane { name } => {
            let pl = solidcore_record::Plane::named(name)
                .or_else(|| solidcraft_engine::view::construction_planes(&app.session).into_iter().find(|(_, n, _)| n == name).map(|(_, _, pl)| pl))
                .or_else(|| {
                    // A component origin remains a valid Offset Plane input when its folder is hidden.
                    if matches!(d.kind, Kind::OffsetPlane { .. }) && app.session.doc.find_feature(name).is_none() {
                        app.session.origin_plane(name)
                    } else {
                        None
                    }
                })?;
            (pl.origin, Some(pl.normal()))
        }
        _ => return None,
    };
    Some(match &d.kind {
        Kind::Extrude { start, all, taper, taper2, direction, thin, offset_start, symmetric_offset, .. } => {
            let n = normal?;
            let plane = solidcore_record::Plane::from_normal(at, n)?;
            let two_sided = crate::dialogs::two_sided(*direction);
            // The tapers the window sends, as the build gets them: none where it offers none,
            // the second only with two sides.
            let shown = crate::dialogs::extrude_taper_shown(*direction, *thin, *offset_start && *symmetric_offset);
            let tapers = match (shown, two_sided) {
                (false, _) => ["", ""],
                (true, false) => [taper.as_str(), ""],
                (true, true) => [taper.as_str(), taper2.as_str()],
            };
            let from = from_slope_height(app, d, &plane, at, *all, tapers, two_sided)
                .or_else(|| reference_height(app, d, "From Object", &plane, at))
                .unwrap_or(0.0);
            let offset = if start.trim().is_empty() { 0.0 } else { crate::length_input::eval(&app.session.doc, start, ValueKind::Length).ok()? };
            (at + n * (from + offset), Some(n))
        }
        // A hole on a curved face drills against the face's normal where it was picked.
        Kind::Hole { .. } if matches!(first, Sel::Face { .. }) => {
            (at, normal.or_else(|| solidcraft_engine::doc::hole_direction_at(&st, at, &[]).map(|d| -d)))
        }
        // Holes at sketch points go into the part the sketch touches (or away, flipped): the
        // arrow shows which way.
        Kind::Hole { .. } => {
            let mut by_sketch: Vec<(u64, Vec<String>)> = Vec::new();
            for x in &d.inputs.first()?.items {
                if let Sel::SketchPoint { id } = x
                    && let Some((sk, pid)) = id.split_once(':')
                    && let Ok(sk) = sk.parse::<u64>()
                {
                    match by_sketch.iter_mut().find(|(s, _)| *s == sk) {
                        Some((_, v)) => v.push(pid.to_string()),
                        None => by_sketch.push((sk, vec![pid.to_string()])),
                    }
                }
            }
            let flip = d.extra.get("flip").and_then(serde_json::Value::as_bool).unwrap_or(false);
            let dir = by_sketch.first().and_then(|(sk, ids)| solidcraft_engine::doc::sketch_hole_direction(&st, *sk, ids, flip));
            (at, normal.or(dir.map(|d| -d)))
        }
        Kind::OffsetFaces { .. } if d.face_move_mode == 1 => {
            let axis = d.face_move_direction();
            (at, normal.filter(|n| axis.dot(*n).abs() >= 1e-9).map(|_| axis))
        }
        Kind::OffsetFaces { .. } if d.face_move_mode == 2 => (at, None),
        // Read the outward normal of the picked body only, including its cylindrical faces.
        Kind::OffsetFaces { .. } => {
            let Sel::Face { body, .. } = first else { return None };
            (at, normal.or_else(|| solidcraft_engine::doc::hole_direction_at(&st, at, std::slice::from_ref(body)).map(|d| -d)))
        }
        // A section's distance runs against the plane's normal, into the part from a face.
        Kind::Section { .. } => (at, normal.map(|n| -n)),
        Kind::OffsetPlane { .. } => (at, normal),
        // Fillet radii grow the way `blend_grow_dir` gives (into the body on an outside edge,
        // into the open corner on an inside one); shell thickness grows into the body.
        // A chamfer's distance is the setback along each of the two faces at the edge, so its
        // arrow runs along one of those faces, where the edge the distance sets is (#13527).
        Kind::Fillet { .. } if matches!(first, Sel::Edge { .. }) => {
            let Sel::Edge { body, index, .. } = first else { return None };
            let along_face = chamfer_face_dirs(app, d, at).map(|(first_face, _)| first_face);
            (at, along_face.or_else(|| st.body(body).and_then(|b| blend_grow_dir(&b.mesh(), *index, at))))
        }
        Kind::Fillet { .. } | Kind::Shell { .. } => (at, normal.map(|n| -n)),
        // A hem's handle starts on the centre line of its layer and runs to its tip (#5828).
        Kind::Sheet(crate::dialogs_sheet::Sm::Hem { .. }) => match crate::dialogs_sheet::hem_handle(app, d) {
            Some((start, dir)) => (start, Some(dir)),
            None => (at, normal),
        },
        Kind::Sheet(_) => (at, crate::dialogs_sheet::arrow(app, d).or(normal)),
        Kind::Plastic(_) => (at, normal),
        // A surface extrude's profiles stand square to their sketch, as a solid extrude's do.
        Kind::Surface(crate::dialogs_surface::Surf::Extrude { .. }) => (at, normal),
        // The way the first copy goes: Flip turns the arrow round (#8523).
        // A reopened pattern whose first direction is no origin axis keeps it only in `dir1`,
        // as the second keeps `dir2`; a picked direction comes first.
        Kind::PatternRect { .. } => {
            let heading = pattern_heading(&d.extra, 0);
            let dir1 = match d.inputs.get(1).and_then(|i| i.items.first()) {
                Some(x) => crate::dialogs::axis_of(app, x).map(|a| a.1),
                None => d.extra.get("dir1").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map(|a| Vec3::new(a[0], a[1], a[2])),
            };
            (at, dir1.map(|n| n * heading))
        }
        // A sketch move's X Distance grows along the sketch's own x axis, so its drag arrow
        // lies in the sketch plane. Scale has no arrow: a factor is not a length, and the
        // square handle it wants is its own change.
        Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { .. }) => {
            (at, app.session.active_sketch.and_then(|id| st.sketch(id)).and_then(|ss| ss.plane.x.normalized()))
        }
        // The rectangular pattern's spacing grows along the direction it was given, which the
        // module works out per variant. Offset's arrow is already computed above, per picked
        // curve, and `arrow` returns None for it so that one stands.
        Kind::SketchModify(_) => (at, crate::sketch_modify_ui::arrow(app, d).or(normal)),
        _ => (at, None),
    })
}

/// The direction a rectangular pattern's Spacing 2 grows along (#2462): a solid pattern's picked
/// (or kept) second direction, none until it has one; a sketch pattern's second direction, which
/// is square to the first unless one is picked.
fn pattern_dir2(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    match &d.kind {
        Kind::PatternRect { .. } => match d.inputs.get(2).and_then(|i| i.items.first()) {
            Some(x) => crate::dialogs::axis_of(app, x).map(|a| a.1),
            None => d.extra.get("dir2").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map(|a| Vec3::new(a[0], a[1], a[2])),
        }
        .map(|n| n * pattern_heading(&d.extra, 1)),
        Kind::SketchModify(_) => crate::sketch_modify_ui::arrow2(app, d),
        _ => None,
    }
    .and_then(Vec3::normalized)
}

/// The point halfway along a polyline, with the unit tangent there. Indexing the middle sample
/// instead would land on a two-point line's far end, putting the value box and its arrow on a
/// corner. None for a polyline with no length.
fn poly_mid(poly: &[Vec2]) -> Option<(Vec2, Vec2)> {
    let total: f64 = poly.windows(2).map(|w| w[0].dist(w[1])).sum();
    if !total.is_finite() || total <= 0.0 {
        return None;
    }
    let half = total / 2.0;
    let mut walked = 0.0;
    let mut last = None;
    for w in poly.windows(2) {
        let (a, b) = (w[0], w[1]);
        let Some(dir) = (b - a).normalized() else { continue };
        let len = a.dist(b);
        if walked + len >= half {
            return Some((a + dir * (half - walked), dir));
        }
        walked += len;
        last = Some((b, dir));
    }
    last
}

pub(crate) fn profile_plane(app: &SolveApp, sketch: u64) -> Option<solidcore_record::Plane> {
    let component = app.session.doc.feature(sketch)?.component;
    let state = app.session.model.state();
    let plane = state.sketch(sketch)?.plane;
    let frame = crate::dialogs::feature_frame(&app.session, component);
    solidcore_record::Plane::new(
        solidcraft_engine::doc::apply_point(&frame, plane.origin),
        solidcraft_engine::doc::apply_vector(&frame, plane.x),
        solidcraft_engine::doc::apply_vector(&frame, plane.y),
    )
}

/// Where an extrude From a flat face at a slant starts above `centre`, on the face, when the
/// build starts it there ([`solidcraft_engine::doc::from_slope_height`], which decides by the
/// same rule as the build: To Object on a flat end, Through All (`all`), a nonzero taper (either
/// of `tapers`), Two Sides (`two_sided`)), and not for an edited extrude kept on its old start
/// at the face's level (`from_level`). `None` otherwise, so the arrow starts at [`reference_height`] as before.
fn from_slope_height(
    app: &SolveApp,
    d: &Dialog,
    plane: &solidcore_record::Plane,
    centre: Vec3,
    all: bool,
    tapers: [&str; 2],
    two_sided: bool,
) -> Option<f64> {
    let to_point = crate::dialogs::object_point(&d.inputs, "To Object").and_then(|point| {
        let p = point.as_array()?;
        Some(Vec3::new(p.first()?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?))
    });
    let tapered = tapers
        .into_iter()
        .any(|taper| !taper.trim().is_empty() && crate::length_input::eval(&app.session.doc, taper, ValueKind::Angle).is_ok_and(|a| a != 0.0));
    // An edit that takes To Object off clears `from_level`, as `timeline.edit` does.
    let has_to = d.inputs.iter().any(|input| input.label == "To Object" && !input.items.is_empty());
    let kept_level = d.editing.and_then(|(id, _)| app.session.doc.feature(id)).is_some_and(
        |f| matches!(&f.kind, solidcraft_engine::doc::FeatureKind::Extrude { extent, .. } if extent.from_level && (has_to || extent.to.is_none())),
    );
    if kept_level {
        return None;
    }
    let point = crate::dialogs::object_point(&d.inputs, "From Object")?;
    let p = point.as_array()?;
    let p = Vec3::new(p.first()?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?);
    let ends = solidcraft_engine::doc::ExtrudeEnds { to: None, through_all: all, tapered, two_sided };
    solidcraft_engine::doc::from_slope_height(&crate::open_meshing::session_world(&app.session), plane, centre, p, to_point, ends)
}

fn reference_height(app: &SolveApp, d: &Dialog, label: &str, plane: &solidcore_record::Plane, centre: Vec3) -> Option<f64> {
    let point = crate::dialogs::object_point(&d.inputs, label)?;
    let p = point.as_array()?;
    let p = Vec3::new(p.first()?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?);
    Some(solidcraft_engine::doc::object_height(&crate::open_meshing::session_world(&app.session), plane, centre, p))
}

/// The two faces at an edge, near `p`: for each, the normal and centroid of its triangle nearest
/// `p`.
fn edge_sides(m: &Mesh, index: usize, p: Vec3) -> Option<Vec<(Vec3, Vec3)>> {
    let faces = m.edge_faces.get(index)?;
    faces
        .iter()
        .map(|f| {
            m.triangles
                .iter()
                .zip(&m.tri_face)
                .filter(|(_, tf)| *tf == f)
                .filter_map(|(t, _)| m.tri(t))
                .min_by(|a, b| ((a[0] + a[1] + a[2]) / 3.0).dist(p).total_cmp(&((b[0] + b[1] + b[2]) / 3.0).dist(p)))
                .and_then(|[a, b, c]| Some(((b - a).cross(c - a).normalized()?, (a + b + c) / 3.0)))
        })
        .collect()
}

/// The outward direction between the two faces at an edge: the mean of their normals.
fn edge_bisector(m: &Mesh, index: usize, p: Vec3) -> Option<Vec3> {
    edge_sides(m, index, p)?.iter().fold(Vec3::ZERO, |sum, (n, _)| sum + *n).normalized()
}

/// The directions into the two faces at an edge, at `p`: square to the edge, one along each
/// face, and into that face's own material. The faces' normals give the directions, and the
/// triangle beside the edge says which way each one goes, so a round edge (a hole's rim) is
/// answered as well as a straight one.
fn edge_face_dirs(sides: &[(Vec3, Vec3)], at: Vec3) -> Option<(Vec3, Vec3)> {
    let [(n1, c1), (n2, c2)] = sides else { return None };
    let along = n1.cross(*n2).normalized()?;
    // Into a face: square to the edge and in the face's plane. The triangle beside the edge
    // says which way that face's own material lies.
    let into = |n: Vec3, c: Vec3| {
        let d = n.cross(along).normalized()?;
        Some(if d.dot(c - at) >= 0.0 { d } else { -d })
    };
    Some((into(*n1, *c1)?, into(*n2, *c2)?))
}

/// Whether the edge is an inside (concave) one: each face near it lies in front of the other's
/// plane, where on an outside edge it lies behind. Only the offset across the edge counts, since
/// each normal is square to the edge.
fn edge_concave(m: &Mesh, index: usize, p: Vec3) -> Option<bool> {
    let sides = edge_sides(m, index, p)?;
    let [(n1, c1), (n2, c2)] = sides.as_slice() else { return None };
    let s = (*c1 - p).dot(*n2) + (*c2 - p).dot(*n1);
    Some(s > 0.0)
}

/// The direction a fillet's radius or a chamfer's distance grows from an edge, along the bisector
/// of its faces: into the body on an outside edge, where the blend takes material away, and out
/// into the open corner on an inside edge, where it adds material (#1384). Dragging along it
/// increases the value either way.
pub(crate) fn blend_grow_dir(m: &Mesh, index: usize, p: Vec3) -> Option<Vec3> {
    let n = edge_bisector(m, index, p)?;
    Some(if edge_concave(m, index, p).unwrap_or(false) { n } else { -n })
}

/// A reopened section or Offset Plane can keep a fixed plane without a selection item. Its
/// arrow uses that saved world plane, just as it would a picked plane.
fn stored_plane(d: &Dialog) -> Option<(Vec3, Option<Vec3>)> {
    let key = match d.kind {
        Kind::Section { .. } => "plane",
        Kind::OffsetPlane { .. } => "base",
        _ => return None,
    };
    let plane = d.extra.get(key)?;
    let point = |key: &str| serde_json::from_value::<[f64; 3]>(plane.get(key)?.clone()).ok().map(|[x, y, z]| Vec3::new(x, y, z));
    let normal = point("normal").or_else(|| Some(point("x_dir")?.cross(point("y_dir")?)))?.normalized()?;
    // A section's distance runs against the plane's normal, into the part from a face.
    let toward = if matches!(d.kind, Kind::Section { .. }) { -normal } else { normal };
    Some((point("origin")?, Some(toward)))
}

/// The pick the dialog's arrow sits on: the first, or for a fillet or chamfer reopened from a
/// click on one of its faces (Press Pull), its edge nearest the click, at the point on it nearest
/// the click (#4986).
fn anchor_item(app: &SolveApp, d: &Dialog) -> Option<Sel> {
    let items = &d.inputs.first()?.items;
    let first = items.first()?.clone();
    let (Some(hint), Kind::Fillet { .. }) = (d.anchor_hint, &d.kind) else { return Some(first) };
    let st = crate::open_meshing::session_world(&app.session);
    let nearest = items
        .iter()
        .filter_map(|s| {
            let Sel::Edge { body, index, .. } = s else { return None };
            let at = nearest_on_polyline(st.body(body)?.mesh().edges.get(*index)?, hint)?;
            Some((at.dist(hint), Sel::Edge { body: body.clone(), index: *index, point: at }))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    Some(nearest.map_or(first, |(_, s)| s))
}

/// The point of the polyline `pts` nearest `p`.
fn nearest_on_polyline(pts: &[Vec3], p: Vec3) -> Option<Vec3> {
    let on = |a: Vec3, b: Vec3| {
        let ab = b - a;
        let len2 = ab.dot(ab);
        a + ab * if len2 > 0.0 { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 }
    };
    pts.windows(2)
        .filter_map(|w| if let [a, b] = w { Some(on(*a, *b)) } else { None })
        .min_by(|x, y| x.dist(p).total_cmp(&y.dist(p)))
        .or_else(|| pts.first().copied())
}

/// How one of a chamfer's two arrows is drawn: as always, in the accent colour and thicker (the
/// distance being edited), or dimmed (the other one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArrowLook {
    Plain,
    Active,
    Dimmed,
}

/// The looks of a two-distance chamfer's Distance 1 and Distance 2 arrows, given the distance
/// being edited (0 or 1; none while neither field has been used: both as always). Flip needs no
/// say here: it swaps which face each arrow runs along ([`chamfer_face_dirs`] hands the faces over
/// already swapped), never which arrow belongs to which distance.
pub(crate) fn chamfer_arrow_looks(editing: Option<usize>) -> [ArrowLook; 2] {
    match editing {
        Some(k) if k < 2 => [0, 1].map(|i| if i == k { ArrowLook::Active } else { ArrowLook::Dimmed }),
        _ => [ArrowLook::Plain; 2],
    }
}

/// The key in a chamfer dialog's `extra` for the distance last focused (0 or 1).
const CHAMFER_EDITING: &str = "chamfer_distance";

/// The distance (0 for Distance 1, 1 for Distance 2) a chamfer of two distances is editing: the
/// one whose field, in the window or on the canvas, last held the keyboard. None for any other
/// dialog, or before either did.
pub(crate) fn chamfer_editing(d: &Dialog) -> Option<usize> {
    let Kind::Fillet { chamfer: true, ctype: 1, .. } = &d.kind else { return None };
    d.extra.get(CHAMFER_EDITING).and_then(serde_json::Value::as_u64).filter(|k| *k < 2).map(|k| k as usize)
}

/// Note that distance `k` of a chamfer is the one being edited.
pub(crate) fn set_chamfer_editing(d: &mut Dialog, k: usize) {
    if matches!(d.kind, Kind::Fillet { chamfer: true, ctype: 1, .. }) {
        note_chamfer_editing(&mut d.extra, k);
    }
}

/// [`set_chamfer_editing`] for a caller that holds the dialog's kind borrowed.
pub(crate) fn note_chamfer_editing(extra: &mut serde_json::Map<String, serde_json::Value>, k: usize) {
    if k < 2 && extra.get(CHAMFER_EDITING).and_then(serde_json::Value::as_u64) != Some(k as u64) {
        extra.insert(CHAMFER_EDITING.into(), serde_json::json!(k));
    }
}

fn chamfer_look(d: &Dialog, distance: usize) -> ArrowLook {
    chamfer_arrow_looks(chamfer_editing(d))[distance.min(1)]
}

/// The directions Distance 1 and Distance 2 of a chamfer run from its edge at `at`: along the
/// face that faces up most, or the other one with Flip, and along the remaining face (the
/// kernel's `chamfer_tool_sides` picks them the same way). None for any other dialog.
pub(crate) fn chamfer_face_dirs(app: &SolveApp, d: &Dialog, at: Vec3) -> Option<(Vec3, Vec3)> {
    let Kind::Fillet { chamfer: true, ctype, flip, .. } = &d.kind else { return None };
    let Some(Sel::Edge { body, index, .. }) = &anchor_item(app, d) else { return None };
    let st = crate::open_meshing::session_world(&app.session);
    let mesh = st.body(body)?.mesh();
    let sides = edge_sides(&mesh, *index, at)?;
    let [(n1, _), (n2, _)] = sides.as_slice() else { return None };
    let (t1, t2) = edge_face_dirs(&sides, at)?;
    // A chamfer with one distance measures it along both faces, so Flip does not move its arrow.
    let flip = if *ctype == 0 { false } else { *flip };
    let up = Vec3::new(1e-6, 1e-3, 1.0);
    Some(if (n2.dot(up) > n1.dot(up)) != flip { (t2, t1) } else { (t1, t2) })
}

/// Whether a dynamically registered canvas handle owns this point before navigation.
pub(crate) fn owns_pointer(app: &SolveApp, proj: &Proj, p: Pos2) -> bool {
    // The triad only registers an egui hit widget after a handle is under the pointer.
    // Test its geometry before navigation, including the first frame entering a handle.
    crate::joint_handles::owns_pointer(app, proj, p)
        || app.dialog.as_ref().and_then(|d| crate::dialogs_move::triad(app, d)).is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, p))
        || app
            .dialog
            .as_ref()
            .and_then(|d| crate::dialogs::transform_face::triad(app, d))
            .is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, p))
        || app.dialog.as_ref().and_then(|d| sketch_move_triad(app, d, anchor(app, d)?.0)).is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, p))
        || app
            .dialog
            .as_ref()
            .and_then(|d| move_rotation(app, d, proj))
            .and_then(|r| proj.to_screen(r.point(r.angle)))
            .is_some_and(|end| egui::Rect::from_center_size(end, vec2(20.0, 20.0)).contains(p))
        || crate::place_gizmo::contains_pointer(app, p)
        || crate::place_gizmo::frame_anchor::contains_pointer(app, p)
        || app.dialog.as_ref().is_some_and(|d| matches!(&d.kind, Kind::Measure { labels, .. } if labels.contains(p)))
}

/// Draw the manipulator and the value box (called by the viewport after the model is drawn).
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) {
    let _tool_window = ToolWindow::enter(app);
    crate::extrude_face_snap::set(None);
    // While OK computes, the inputs hold what it computes: no arrow to drag, no box to type in.
    if app.applying.is_some() {
        return;
    }
    let Some(mut d) = app.dialog.take() else { return };
    own_box_drag(ui.ctx(), d.opened);
    if matches!(d.kind, Kind::Assembly(_)) {
        crate::dialogs_assembly::overlay(app, painter, proj, &mut d);
        app.dialog = Some(d);
        return;
    }
    if matches!(d.kind, Kind::ScanAlign(_)) {
        crate::dialogs_scan_align::overlay(app, painter, proj, &d);
        app.dialog = Some(d);
        return;
    }
    if crate::dialogs_sheet::overlay(app, painter, proj.rect, &d) {
        app.dialog = Some(d);
        return;
    }
    if let Kind::Measure { result, show, labels, dual_units, .. } = &mut d.kind {
        labels.start_frame();
        if !ui.input(|i| i.pointer.primary_down()) {
            labels.grab = None;
        }
        if let Some(r) = result {
            measure_line(app, ui, painter, proj, r, *show, labels, *dual_units);
            app.dialog = Some(d);
            return;
        }
    }
    if matches!(d.kind, Kind::TransformFace { .. }) {
        if let Some(t) = crate::dialogs::transform_face::triad(app, &d)
            && let Some(g) = crate::gizmo::show(ui, painter, proj, egui::Id::unique("sc_transform_face_triad"), &t, snap_step(app.cam.half_height()))
        {
            crate::dialogs::transform_face::drag(app, &mut d, g);
        }
        app.dialog = Some(d);
        return;
    }
    // Move: the triad at the pivot; dragging it sets the distances and angles. Its value box
    // sits beside it and reads the move's main value, so a drag shows its number and typing
    // one sets it. The triad is the manipulator here, so the box comes without the drag arrow
    // every other dialog's value gets (`dir` is None below).
    if matches!(d.kind, Kind::Move { .. }) {
        let mut dragging = false;
        let triad_id = egui::Id::unique("sc_move_triad");
        if let Some(t) = crate::dialogs_move::triad(app, &d) {
            if let Some(g) = crate::gizmo::show(ui, painter, proj, triad_id, &t, snap_step(app.cam.half_height())) {
                crate::dialogs_move::drag(app, &mut d, g);
                dragging = true;
            } else if let Some(handle) = crate::gizmo::take_click(ui, triad_id) {
                // A click on a handle, with no drag, still shows the value it drives.
                crate::dialogs_move::show_handle_value(&mut d, handle);
            }
        }
        // Read the triad again after the drag, so the box follows it in the same frame. Move
        // types with no triad put the box on the picked bodies, or beside Rotate's handle
        // once an axis is selected.
        let triad = crate::dialogs_move::triad(app, &d);
        let rotation = draw_move_rotation(app, ui, painter, proj, &mut d);
        dragging |= rotation.is_some_and(|(_, changed)| changed);
        // The box stays clear of the triad's handles: it is a foreground area, so a box over a
        // handle takes the press and the drag never reaches the model (#6608).
        let mut place = box_place(app, proj);
        if let Some(t) = triad.as_ref() {
            place.handles = crate::gizmo::handles_region(proj, t);
        }
        if let Some((end, _)) = rotation {
            let grip = egui::Rect::from_center_size(end, vec2(20.0, 20.0));
            place.handles = Some(place.handles.map_or(grip, |triad| triad.union(grip)));
        }
        let at = triad.map(|t| t.center).or_else(|| anchor(app, &d).map(|(base, _)| base));
        move_box_tab(ui, &mut d);
        let focus = take_focus(ui.ctx(), &mut d);
        if let Some(bs) = at.and_then(|base| proj.to_screen(base))
            && let Some((label, _, value)) = d.primary()
        {
            // Clear of the triad: its arrows reach LEN_PX and its rings RING of that, so a box
            // beside the centre would cover the handles the user is reaching for.
            let off = if triad.is_some() { vec2(crate::gizmo::LEN_PX as f32 + 16.0, -12.0) } else { vec2(16.0, -30.0) };
            let box_at = rotation.map_or(bs + off, |(end, _)| end + vec2(16.0, -12.0));
            value_box_with(ui, label, value, box_at, focus || dragging, true, place);
        }
        app.dialog = Some(d);
        return;
    }
    // Move Face rotation: the same angular dial as Move, centred on the face/axis hinge.
    if matches!(d.kind, Kind::OffsetFaces { .. }) && d.face_move_mode == 2 {
        if let Some((end, dragged)) = draw_move_rotation(app, ui, painter, proj, &mut d) {
            let focus = take_focus(ui.ctx(), &mut d);
            if let Some((label, _, value)) = d.primary() {
                value_box(ui, label, value, end + vec2(16.0, -12.0), focus || dragged, box_place(app, proj));
            }
        }
        paint_move_face(app, painter, proj, &d);
        app.dialog = Some(d);
        return;
    }
    // Rotate Member: the dial round the member's line sets its Angle.
    if matches!(d.kind, Kind::RotateMember(_)) {
        draw_move_rotation(app, ui, painter, proj, &mut d);
        app.dialog = Some(d);
        return;
    }
    // A cylinder's values are typed in its window; its distances from its reference edges
    // (#6380) are shown and typed on the canvas, as a hole's, then its placement handles drawn.
    if matches!(d.kind, Kind::Primitive { cmd: "solid.cylinder", .. }) {
        let handles = crate::place_gizmo::value_box_obstacles(app, &d);
        let place = BoxPlace { handle_obstacles: &handles, ..box_place(app, proj) };
        crate::hole_refs::canvas(app, ui, painter, proj, &mut d, place);
        app.dialog = Some(d);
        crate::place_gizmo::show(app, ui, painter, proj);
        return;
    }
    if let Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { .. }) = d.kind
        && !app.preferences.sketch_move_classic
        && let Some((pivot, _)) = anchor(app, &d)
    {
        let mut dragging = false;
        // Picking comes first: a click picks sketch geometry even under a handle of the triad.
        let picked = d.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
        let unpicked = match &app.viewport.hover {
            Some(crate::viewport::Hit::SketchCurve { id, .. }) => !picked.iter().any(|s| matches!(s, Sel::SketchCurve { id: p, .. } if p == id)),
            Some(crate::viewport::Hit::SketchPoint { id, .. }) => !picked.iter().any(|s| matches!(s, Sel::SketchPoint { id: p } if p == id)),
            _ => false,
        };
        crate::gizmo::give_way(unpicked);
        let triad_id = egui::Id::unique("sc_sketch_move_triad");
        if let Some(t) = sketch_move_triad(app, &d, pivot) {
            if let Some(g) = crate::gizmo::show(ui, painter, proj, triad_id, &t, snap_step(app.cam.half_height())) {
                sketch_move_drag(app, &mut d, &t, g);
                dragging = true;
            } else if let Some(handle) = crate::gizmo::take_click(ui, triad_id) {
                crate::dialogs_move::show_handle_value(&mut d, handle);
            }
        }
        crate::gizmo::give_way(false);
        let triad = sketch_move_triad(app, &d, pivot);
        let at = triad.as_ref().map_or(pivot, |t| t.center);
        let mut place = box_place(app, proj);
        place.handles = triad.as_ref().and_then(|t| crate::gizmo::handles_region(proj, t));
        move_box_tab(ui, &mut d);
        let focus = std::mem::take(&mut d.focus);
        if let Some(bs) = proj.to_screen(at)
            && let Some((label, _, value)) = d.primary()
        {
            value_box_with(ui, label, value, bs + vec2(crate::gizmo::LEN_PX as f32 + 16.0, -12.0), focus || dragging, true, place);
        }
        app.dialog = Some(d);
        return;
    }
    if let Some((base, dir)) = anchor(app, &d)
        && let Some(bs) = proj.to_screen(base)
    {
        draw(app, ui, painter, proj, &mut d, base, bs, dir);
    }
    paint_move_face(app, painter, proj, &d);
    app.dialog = Some(d);
    // The placement handles (a Single hole's among them), over the depth arrow's stem: a press
    // on a marker moves the feature.
    crate::place_gizmo::show(app, ui, painter, proj);
    // Frame Member's section and its hot points at the first line's start.
    crate::place_gizmo::frame_anchor::show(app, ui, painter, proj);
    crate::hole_place::marks(app, painter, proj);
}

/// Draw the boundary the selected planar face would have after Move Face. The exact
/// feature preview can stay off while these already-meshed edges are translated or rotated.
fn paint_move_face(app: &SolveApp, painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    use solidcore_record::brep::Loop;

    let Kind::OffsetFaces { distance } = &d.kind else { return };
    if d.preview_enabled {
        return;
    }
    let Some(input) = d.inputs.first() else { return };
    let mode = d.face_move_mode;
    if mode != 0 && input.items.len() != 1 {
        return;
    }
    let (text, kind) = if mode == 2 { (&d.face_move_angle, ValueKind::Angle) } else { (distance, ValueKind::Length) };
    let Ok(value) = crate::length_input::eval(&app.session.doc, text, kind) else { return };
    if !value.is_finite() || value.abs() < 1e-9 {
        return;
    }
    let state = crate::open_meshing::session_world(&app.session);
    let axis = d.face_move_direction();
    let (sin, cos) = value.sin_cos();
    let stroke = Stroke::new(2.0, Tokens::get().manipulator);
    let mut remaining = 2048usize;

    for pick in &input.items {
        let Sel::Face { body: name, index, point } = pick else { continue };
        let Some(body) = state.body(name) else { continue };
        let Some(face) = body.body.record().faces.get(*index) else { continue };
        let Some((origin, normal)) = crate::dialogs::planar_face(&app.session, name, *index) else { continue };
        let component = axis.dot(normal);
        if (mode == 1 && component.abs() < 1e-9) || (mode == 2 && component.abs() > 1e-9) {
            continue;
        }
        // Translate moves the support plane by the component of the chosen world axis along
        // its normal; Offset uses the normal itself. Rotate hinges on the chosen world axis.
        let shift = normal * if mode == 1 { value * component } else { value };
        let hinge = *point - normal * (*point - origin).dot(normal);
        let mesh = body.mesh();
        let edges = face.loops.iter().filter_map(|item| match item {
            Loop::Edges { edges } => Some(edges.as_slice()),
            Loop::Vertex { .. } => None,
        });
        for edge in edges.flatten() {
            if remaining < 2 {
                return;
            }
            let Some(line) = mesh.edges.get(edge.edge as usize) else { continue };
            let stride = line.len().div_ceil(remaining.min(256)).max(1);
            let mut last: Option<Pos2> = None;
            for local in line.iter().step_by(stride).chain(line.last().filter(|_| line.len().saturating_sub(1) % stride != 0)) {
                // ModelBody::mesh() returns this placement's world-space mesh, so no second
                // transform is needed here.
                let moved = if mode == 2 {
                    let v = *local - hinge;
                    hinge + v * cos + axis.cross(v) * sin + axis * (axis.dot(v) * (1.0 - cos))
                } else {
                    *local + shift
                };
                let next = proj.to_screen(moved);
                if let (Some(a), Some(b)) = (last, next) {
                    painter.line_segment([a, b], stroke);
                }
                remaining = remaining.saturating_sub(1);
                last = next;
            }
        }
    }
}

/// Tab and Shift+Tab in a move's box show the next or previous value (Y after X; #4776),
/// keeping the keyboard in the box.
fn move_box_tab(ui: &mut egui::Ui, d: &mut Dialog) {
    // egui moves the keyboard on with Tab before this runs: the box had it last frame.
    let id = egui::Id::unique("sc_canvas_value");
    let boxed = ui.ctx().memory(|m| m.has_focus(id) || m.had_focus_last_frame(id));
    let back = boxed && ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab));
    let tab = boxed && !back && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab));
    if tab || back {
        crate::dialogs_move::step_value_field(d, if back { -1 } else { 1 });
        d.focus = true;
    }
}

struct MoveRotation {
    centre: Vec3,
    axis: Vec3,
    radius: f64,
    angle: f64,
}

impl MoveRotation {
    fn point(&self, angle: f64) -> Vec3 {
        let e1 = self.axis.any_perp();
        let e2 = self.axis.cross(e1);
        self.centre + (e1 * angle.cos() + e2 * angle.sin()) * self.radius
    }
}

/// Move's turn about its picked axis, or Rotate Member's about the member's line.
fn move_rotation(app: &SolveApp, d: &Dialog, proj: &Proj) -> Option<MoveRotation> {
    let (angle, (centre, axis)) = match &d.kind {
        Kind::Move { angle, .. } => (angle, crate::dialogs_move::rotation_axis(app, d)?),
        Kind::RotateMember(c) => (&c.angle, crate::dialogs_rotate_member::dial(app, &d.inputs)?),
        Kind::OffsetFaces { .. } if d.face_move_mode == 2 => {
            let [Sel::Face { body, index, point }] = d.inputs.first()?.items.as_slice() else { return None };
            let (origin, normal) = crate::dialogs::planar_face(&app.session, body, *index)?;
            let axis = d.face_move_direction();
            if normal.dot(axis).abs() > 1e-9 {
                return None;
            }
            let hinge = *point - normal * (*point - origin).dot(normal);
            (&d.face_move_angle, (hinge, axis))
        }
        _ => return None,
    };
    let angle = crate::length_input::eval(&app.session.doc, angle, ValueKind::Angle).ok().filter(|a| a.is_finite()).unwrap_or(0.0);
    Some(MoveRotation { centre, axis, radius: crate::gizmo::ring_radius(proj, centre)?, angle })
}

/// Reuse the angular handle's snapping and edge-on projection for Move's selected axis and Rotate
/// Member's line.
fn draw_move_rotation(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) -> Option<(Pos2, bool)> {
    let r = move_rotation(app, d, proj)?;
    let points: Vec<_> = (0..=64).filter_map(|i| proj.to_screen(r.point(i as f64 / 64.0 * std::f64::consts::TAU))).collect();
    painter.add(egui::Shape::line(points, Stroke::new(1.8, Tokens::get().manipulator)));
    let (angle, name) = match &mut d.kind {
        Kind::Move { angle, .. } => (angle, "move_rotate"),
        Kind::RotateMember(c) => (&mut c.angle, "rotate_member"),
        Kind::OffsetFaces { .. } if d.face_move_mode == 2 => (&mut d.face_move_angle, "move_face_rotate"),
        _ => return None,
    };
    let before = angle.clone();
    let e1 = r.axis.any_perp();
    // Keep full turns in the expression while the shared handle works near zero.
    let boundary = r.angle % std::f64::consts::TAU;
    let offset = r.angle - boundary;
    let span = 2.0 * std::f64::consts::TAU;
    let end = rotation_handle(
        ui,
        painter,
        proj,
        r.centre,
        e1,
        r.axis.cross(e1),
        r.axis,
        r.radius,
        boundary,
        1.0,
        offset,
        (offset - span, offset + span),
        name,
        angle,
    )?;
    Some((end, *angle != before))
}

/// Move/Copy Sketch Entities' triad at `pivot` moved so far, in the sketch's x, y and normal.
pub(crate) fn sketch_move_triad(app: &SolveApp, d: &Dialog, pivot: Vec3) -> Option<crate::gizmo::Triad> {
    if app.preferences.sketch_move_classic {
        return None;
    }
    let Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { x, y, z, angle, three_d, .. }) = &d.kind else { return None };
    let st = crate::open_meshing::session_world(&app.session);
    let plane = app.session.active_sketch.and_then(|id| st.sketch(id))?.plane;
    let (px, py, pn) = (plane.x, plane.y, plane.normal());
    let len = |v: &String| sketch_move_len(app, v);
    let dz = if *three_d { len(z) } else { 0.0 };
    let turn = crate::length_input::eval(&app.session.doc, angle, ValueKind::Angle).ok().filter(|v| v.is_finite()).unwrap_or(0.0);
    let centre = d
        .inputs
        .get(1)
        .and_then(|i| i.items.first())
        .and_then(|sel| crate::sketch_modify_ui::point_id(&app.session, sel))
        .and_then(|id| sketch_point_at(app, &st, id))
        .unwrap_or(plane.origin);
    // The command turns the in-plane part about the centre, then moves it.
    let from = pivot - centre;
    let (u, v) = (from.dot(px), from.dot(py));
    let (sin, cos) = turn.sin_cos();
    let turned = pivot + px * ((u * cos - v * sin) - u) + py * ((u * sin + v * cos) - v);
    Some(crate::gizmo::Triad {
        center: turned + px * len(x) + py * len(y) + pn * dz,
        translate: true,
        rotate: true,
        frame: [px, py, pn],
        axes: [true, true, *three_d],
        rings: [false, false, true],
    })
}

/// A Move/Copy Sketch Entities distance field in mm, read as the command reads it (design units).
fn sketch_move_len(app: &SolveApp, text: &str) -> f64 {
    crate::length_input::eval(&app.session.doc, text, ValueKind::Length).ok().filter(|v| v.is_finite()).unwrap_or(0.0)
}

/// A triad drag on Move/Copy Sketch Entities, added to the values it had when the drag began.
fn sketch_move_drag(app: &SolveApp, d: &mut Dialog, t: &crate::gizmo::Triad, g: crate::gizmo::Drag) {
    crate::dialogs_move::show_handle_value(d, g.handle);
    let Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { x, y, z, angle, .. }) = &d.kind else { return };
    if g.started || !d.extra.contains_key("drag0") {
        let len = |v: &String| sketch_move_len(app, v);
        let deg = crate::length_input::eval(&app.session.doc, angle, ValueKind::Angle).ok().filter(|v| v.is_finite()).unwrap_or(0.0).to_degrees();
        d.extra.insert("drag0".into(), serde_json::json!([len(x), len(y), len(z), deg]));
    }
    let v0: [f64; 4] = d.extra.get("drag0").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { x, y, z, angle, three_d, .. }) = &mut d.kind else { return };
    match g.change {
        crate::gizmo::Change::Translate(v) => {
            *x = format_len(&app.session.doc, v0[0] + v.dot(t.frame[0]));
            *y = format_len(&app.session.doc, v0[1] + v.dot(t.frame[1]));
            if *three_d {
                *z = format_len(&app.session.doc, v0[2] + v.dot(t.frame[2]));
            }
        }
        crate::gizmo::Change::Rotate { angle: a, .. } => {
            let deg = v0[3] + a.to_degrees();
            *angle = format!("{} deg", (deg * 100.0).round() / 100.0);
        }
    }
    if g.done {
        d.extra.remove("drag0");
    }
}

/// A round step for dragged values at this zoom (1, 2 or 5 times a power of ten).
pub fn snap_step(half_height: f64) -> f64 {
    let raw = (half_height / 40.0).max(1e-4);
    let p = 10f64.powf(raw.log10().floor());
    if raw / p < 2.0 {
        p
    } else if raw / p < 5.0 {
        2.0 * p
    } else {
        5.0 * p
    }
}

/// Parameter along the line `base + dir * t` closest to the view ray through `pos`.
pub(crate) fn along(proj: &Proj, pos: Pos2, base: Vec3, dir: Vec3) -> Option<f64> {
    let (o, r) = proj.ray(pos);
    let w0 = base - o;
    let (b, d, e) = (dir.dot(r), dir.dot(w0), r.dot(w0));
    let den = 1.0 - b * b;
    // Looking straight along the line: nothing to drag.
    if den.abs() < 1e-6 {
        return None;
    }
    Some((b * e - d) / den)
}

/// Snapped drag write: Length decimals, but enough places for `step` (#9035).
pub(crate) fn format_len_drag(doc: &solidcraft_engine::doc::Document, v: f64, step: f64, decimals: u8) -> String {
    crate::length_input::model_drag(doc, v, step, decimals)
}

pub(crate) fn format_len(doc: &solidcraft_engine::doc::Document, v: f64) -> String {
    crate::length_input::model(doc, v)
}

/// Where a sketch point picked as "<sketch id>:<point id>" (or a bare id of the active sketch) is.
pub(crate) fn sketch_point_at(app: &SolveApp, st: &solidcraft_engine::doc::ModelState, id: &str) -> Option<Vec3> {
    let (sketch, point) = match id.split_once(':') {
        Some((sketch, point)) => (sketch.parse().ok()?, point),
        None => (app.session.active_sketch?, id),
    };
    let ss = st.sketch(sketch)?;
    // A drawn 3D point, `<wire>@<index>` (Move/Copy in a 3D sketch picks these).
    if let Some((wire, index)) = point.split_once('@') {
        let fit = &ss.sketch.wires.iter().find(|w| w.id == wire)?.fit;
        return fit.get(index.parse::<usize>().ok()?).copied();
    }
    Some(ss.plane.to_world(ss.sketch.point(ss.sketch.resolve_point(point)?)?))
}
