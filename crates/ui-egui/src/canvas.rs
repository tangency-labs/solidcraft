//! On-canvas command input: while a feature dialog is open, its main value (extrude distance,
//! fillet radius…) gets a value box in the viewport next to the geometry, and an arrow
//! (extrude, fillet, shell, move) that can be dragged: values snap to round steps (hold Alt or
//! Ctrl for a free drag) and the dialog follows. The box takes the keyboard as soon as the
//! command has its geometry, so typing a number sets the value at once; Enter applies, Tab
//! moves on, Esc cancels.

mod rib;

use crate::ui_kit::BackingTooltipExt as _;
use crate::ui_kit::{Container, Surface};
use cad_geom::axis_drag::{AxisDrag, Screen};
use cad_geom::det::DetMath;
use cad_values::Vec3;
use egui::{Color32, Pos2, Stroke, vec2};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::tolerance::DIAMETER_SIGN;
use solidcraft_engine::doc::{ObjectEnd, PatternDistance};
use solidcraft_engine::geom::Mesh;
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, Shown};
use crate::viewport::{Proj, projected_polygon};
use solidcraft_theme::Tokens;

mod main_size;
#[cfg(test)]
mod main_size_tests;
pub(crate) mod pattern_handles;
pub(crate) mod size_arrows;
mod weld_sizes;

/// The offset handle's exact normal, kept for the one face and model currently drawn.
struct OffsetHandleNormal {
    model: std::sync::Weak<solidcraft_engine::doc::ModelState>,
    body: String,
    face: usize,
    point: Vec3,
    normal: Option<Vec3>,
}

thread_local! {
    static OFFSET_HANDLE_NORMAL: std::cell::RefCell<Option<OffsetHandleNormal>> = const { std::cell::RefCell::new(None) };
}

fn offset_handle_normal(model: &std::sync::Arc<solidcraft_engine::doc::ModelState>, picked: &Sel) -> Option<Vec3> {
    let Sel::Face { body, index, point } = picked else { return None };
    let model_key = std::sync::Arc::downgrade(model);
    OFFSET_HANDLE_NORMAL.with(|slot| {
        if let Some(known) = slot.borrow().as_ref()
            && std::sync::Weak::ptr_eq(&known.model, &model_key)
            && known.body == *body
            && known.face == *index
            && known.point == *point
        {
            return known.normal;
        }
        let geometry = &model.body(body)?.body;
        let at = |point| geometry.face_normal_at(*index, point).ok().flatten();
        let normal = at(*point).or_else(|| {
            let tolerance = geometry.size() * 1e-3 + 1e-6;
            let on_face = geometry.point_lies_on_face(*index, *point, tolerance).ok()??;
            at(on_face)
        });
        *slot.borrow_mut() = Some(OffsetHandleNormal { model: model_key, body: body.clone(), face: *index, point: *point, normal });
        normal
    })
}

/// Where the dialog's geometry is: a base point and, for values that can be dragged, the
/// direction a growing value points.
pub fn anchor(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Option<Vec3>)> {
    if crate::dialogs::one_axis_angle_plane(&app.session, d).is_some() {
        return crate::dialogs::angle_axis(app, d).map(|(origin, _)| (origin, None));
    }
    if main_size::owns(&d.kind) {
        return main_size::anchor(app, d);
    }
    let item = anchor_item(app, d);
    // A section's distance arrow ends where its rings sit (the point it turns about), whatever
    // was picked: it starts that far back, on the plane at no distance.
    if matches!(d.kind, Kind::Section { .. }) {
        let (centre, _) = crate::dialogs::section_shown(app, d)?;
        let (cut, _) = crate::dialogs::section_cut(&app.session, d).ok()?;
        let n = cut.normal();
        return Some((cut.intersect_ray(centre, n)?, Some(-n)));
    }
    let Some(first) = &item else { return stored_plane(d) };
    // Placed only for a dialog with a pick to sit on: a dialog without one (a motion study playing
    // over a drag's frames) would place the whole world again at every frame.
    let st = crate::open_meshing::session_world(&app.session);
    // Move/Copy's triad sits on a picked 3D sketch curve too, at the middle of its box: such a
    // curve is a wire, not one of the sketch's own curves (#26629).
    if let (Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { .. }), Sel::SketchCurve { id, sketch }) = (&d.kind, first)
        && let Some(w) = st
            .sketches
            .iter()
            .filter(|ss| sketch.is_none_or(|k| ss.feature == k))
            .find_map(|ss| ss.sketch.wire_index(id).and_then(|i| ss.sketch.wires.get(i)))
        && !w.pts.is_empty()
    {
        let mut bounds = solidcraft_engine::geom::Aabb3::EMPTY;
        for &p in &w.pts {
            bounds.add(p);
        }
        return Some((bounds.center(), None));
    }
    // Offset Plane from a sketch or a face: the arrow and the plane it shows sit at the middle
    // of the sketch's geometry or of the face, where the plane's origin will be.
    if matches!(d.kind, Kind::OffsetPlane { .. }) {
        match first {
            Sel::Feature { id } => {
                let pl = solidcraft_engine::doc::construct::sketch_centre_plane(&st, *id).ok()?;
                return Some((pl.origin, Some(pl.normal())));
            }
            Sel::Face { body, index, .. } => {
                if let (Some(middle), Some(pl)) = (
                    face_middle(&st, body, *index),
                    crate::dialogs::planar_face(&app.session, body, *index).and_then(|(on, n)| cad_values::Plane::from_normal(on, n)),
                ) {
                    return Some((pl.to_world(pl.to_local(middle)), Some(pl.normal())));
                }
            }
            _ => {}
        }
    }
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
                points.iter().fold(cad_values::Vec2::default(), |sum, p| sum + *p) * (1.0 / points.len().max(1) as f64)
            } else {
                p.region.interior_point()
            };
            (plane.to_world(centre), Some(plane.normal()))
        }
        Sel::Face { body, index, point } => (*point, crate::dialogs::planar_face(&app.session, body, *index).map(|(_, n)| n)),
        Sel::Edge { body, index, point } => (*point, st.body(body).and_then(|b| edge_bisector(&edge_sides(&b.mesh(), *index, *point)?))),
        Sel::Vertex { point, .. } => (*point, None),
        Sel::SketchCurve { id, sketch } => {
            let ss = match sketch {
                Some(k) => st.sketch(*k)?,
                None => st.sketches.iter().rev().find(|ss| ss.sketch.curve_index(id).is_some())?,
            };
            let pts = ss.sketch.polyline(ss.sketch.curve_index(id)?);
            let (mid, tangent) = cad_geom::extrude::poly_mid(&pts)?;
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
        Sel::Plane { name, feature } => {
            let pl = crate::dialogs::plane_of_pick(&app.session, name, *feature)
                .filter(|_| feature.is_some())
                .or_else(|| cad_values::Plane::named(name))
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
            let plane = cad_values::Plane::from_normal(at, n)?;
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
                .or_else(|| reference_height(app, d, ObjectEnd::From, &plane, at))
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
        // The picked face's own outward normal gives the direction of its offset.
        Kind::OffsetFaces { .. } => (at, normal.or_else(|| offset_handle_normal(&st, first))),
        // A section's distance runs against the plane's normal, into the part from a face.
        Kind::Section { .. } => (at, crate::dialogs::section_cut(&app.session, d).ok().map(|(cut, _)| -cut.normal())),
        Kind::OffsetPlane { .. } => (at, normal),
        // Fillet radii grow the way `blend_grow_dir` gives (into the body on an outside edge,
        // into the open corner on an inside one).
        // A chamfer's distance is the setback along each of the two faces at the edge, so its
        // arrow runs along one of those faces, where the edge the distance sets is (#13527).
        Kind::Fillet { .. } if matches!(first, Sel::Edge { .. }) => {
            let Sel::Edge { body, index, .. } = first else { return None };
            let along_face = chamfer_face_dirs(app, d, at).map(|(first_face, _)| first_face);
            (at, along_face.or_else(|| st.body(body).and_then(|b| blend_grow_dir(&b.mesh(), *index, at))))
        }
        Kind::Fillet { .. } => (at, normal.map(|n| -n)),
        // A thread's length runs along its axis from where it starts, beside the pick (#41268).
        Kind::Thread { .. } => match crate::dialogs_thread::start(app, d) {
            Some((start, into)) => (start, Some(into)),
            None => (at, None),
        },
        // A hem's handle starts on the centre line of its layer and runs to its tip (#5828).
        Kind::Sheet(crate::dialogs_sheet::Sm::Hem { .. }) => match crate::dialogs_sheet::hem_handle(app, d) {
            Some((start, dir)) => (start, Some(dir)),
            None => (at, normal),
        },
        Kind::Sheet(_) => (at, crate::dialogs_sheet::arrow(app, d).or(normal)),
        Kind::Plastic(_) => (at, normal),
        // A surface extrude's profiles stand square to their sketch, as a solid extrude's do.
        // The arrow starts where the walls do, at the start offset.
        Kind::Surface(crate::dialogs_surface::Surf::Extrude { start, .. }) => {
            let offset = if start.trim().is_empty() { 0.0 } else { crate::length_input::eval(&app.session.doc, start, ValueKind::Length).ok()? };
            // From Object starts them at the object's level first.
            let from = normal
                .and_then(|n| cad_values::Plane::from_normal(at, n))
                .and_then(|plane| reference_height(app, d, ObjectEnd::From, &plane, at))
                .unwrap_or(0.0);
            (normal.map_or(at, |n| at + n * (from + offset)), normal)
        }
        // The way the first copy goes: Flip turns the arrow round (#8523).
        // A reopened pattern whose first direction is no origin axis keeps it only in `dir1`,
        // as the second keeps `dir2`; a picked direction comes first.
        Kind::PatternRect { .. } => {
            let heading = pattern_heading(&d.extra, 0);
            let dir1 = match d.inputs.get(1).and_then(|i| i.items.first()) {
                Some(x) => crate::dialogs::picked_axis(app, x).map(|a| a.1),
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
        // A sketch corner's radius or distance grows into the corner, from its point (#38923).
        Kind::SketchModify(crate::sketch_modify_ui::Mod::Corner { .. }) => match crate::sketch_modify_ui::corner_handle(app, d) {
            Some((corner, into)) => (corner, Some(into)),
            None => (at, normal),
        },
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
        Kind::PatternRect { .. } if d.pattern_reference_input(1).is_some() => None,
        Kind::PatternRect { .. } => match d.inputs.get(2).and_then(|i| i.items.first()) {
            Some(x) => crate::dialogs::picked_axis(app, x).map(|a| a.1),
            None => d.extra.get("dir2").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map(|a| Vec3::new(a[0], a[1], a[2])),
        }
        .map(|n| n * pattern_heading(&d.extra, 1)),
        Kind::SketchModify(_) => crate::sketch_modify_ui::arrow2(app, d),
        _ => None,
    }
    .and_then(Vec3::normalized)
}

pub(crate) fn profile_plane(app: &SolveApp, sketch: u64) -> Option<cad_values::Plane> {
    let component = app.session.doc.feature(sketch)?.component;
    let state = app.session.model.state();
    let plane = state.sketch(sketch)?.plane;
    let frame = crate::dialogs::feature_frame(&app.session, component);
    cad_values::Plane::new(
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
    plane: &cad_values::Plane,
    centre: Vec3,
    all: bool,
    tapers: [&str; 2],
    two_sided: bool,
) -> Option<f64> {
    use crate::dialogs::ObjectPlace;
    let to_point = match crate::dialogs::object_place(&app.session, &d.inputs, "To Object") {
        Some(ObjectPlace::Point(p)) => Some(p),
        _ => None,
    };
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
    // A From plane starts the arrow where it meets the line through the profiles' middle
    // ([`reference_height`]).
    let Some(ObjectPlace::Point(p)) = crate::dialogs::object_place(&app.session, &d.inputs, "From Object") else { return None };
    let ends = solidcraft_engine::doc::ExtrudeEnds { to: None, through_all: all, tapered, two_sided };
    solidcraft_engine::doc::from_slope_height(&crate::open_meshing::session_world(&app.session), plane, centre, p, to_point, ends)
}

/// The height above `plane` along its normal through `centre` of the To or From Object pick at
/// `end`: a point's, or where a plane meets that line (#8527).
pub(crate) fn reference_height(app: &SolveApp, d: &Dialog, end: ObjectEnd, plane: &cad_values::Plane, centre: Vec3) -> Option<f64> {
    let label = match end {
        ObjectEnd::From => "From Object",
        ObjectEnd::To => "To Object",
    };
    match crate::dialogs::object_place(&app.session, &d.inputs, label)? {
        crate::dialogs::ObjectPlace::Point(p) => Some(object_height(&crate::open_meshing::session_world(&app.session), end, plane, centre, p)),
        crate::dialogs::ObjectPlace::Plane(to) => solidcraft_engine::doc::kernel::level_on_plane(plane, centre, &to).ok(),
    }
}

/// What [`object_height`] was asked: the model, the end, and the bits of the plane and points.
type HeightAsked = (std::sync::Weak<solidcraft_engine::doc::ModelState>, ObjectEnd, [u64; 15]);

thread_local! {
    /// The last answers of [`object_height`], the last asked first: an extrude's window asks for
    /// its From end and its To end in turn. The models are held weakly, so one gone since is not
    /// kept alive by them.
    static OBJECT_HEIGHTS: std::cell::RefCell<Vec<(HeightAsked, f64)>> = const { std::cell::RefCell::new(Vec::new()) };
    #[cfg(test)]
    static HEIGHTS_FOUND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`ObjectEnd::height`] in `st`, kept for the frames that ask the same again: it fires the
/// kernel's exact rays at every face of the picked body, seconds of work where those are complex
/// blends (#30787).
pub(crate) fn object_height(
    st: &std::sync::Arc<solidcraft_engine::doc::ModelState>,
    end: ObjectEnd,
    plane: &cad_values::Plane,
    centre: Vec3,
    p: Vec3,
) -> f64 {
    /// The two ends of an extrude, each before and after what was last changed.
    const KEPT: usize = 4;
    let [o, x, y, c, p3] = [plane.origin, plane.x, plane.y, centre, p].map(|v| [v.x, v.y, v.z].map(f64::to_bits));
    let mut bits = [0; 15];
    bits.iter_mut().zip([o, x, y, c, p3].iter().flatten()).for_each(|(to, from)| *to = *from);
    let known = OBJECT_HEIGHTS.with(|kept| {
        let mut kept = kept.borrow_mut();
        let same = |(model, e, b): &HeightAsked| *e == end && *b == bits && model.upgrade().is_some_and(|m| std::sync::Arc::ptr_eq(&m, st));
        let at = kept.iter().position(|(asked, _)| same(asked))?;
        kept.get_mut(..=at)?.rotate_right(1);
        kept.first().map(|(_, height)| *height)
    });
    if let Some(height) = known {
        return height;
    }
    #[cfg(test)]
    HEIGHTS_FOUND.with(|n| n.set(n.get() + 1));
    let height = end.height(st, plane, centre, p);
    OBJECT_HEIGHTS.with(|kept| {
        let mut kept = kept.borrow_mut();
        kept.insert(0, ((std::sync::Arc::downgrade(st), end, bits), height));
        kept.truncate(KEPT);
    });
    height
}

/// How many heights [`object_height`] had to work out on this thread.
#[cfg(test)]
pub(crate) fn heights_found() -> usize {
    HEIGHTS_FOUND.with(std::cell::Cell::get)
}

/// The two faces at an edge, near `p`: for each, the normal and centroid of its triangle nearest
/// `p`, the first of equally near ones.
///
/// One pass over the triangles serves every face of the edge, and each triangle's distance is
/// worked out once (#28115). Each face sees the same triangles in the same order as a scan of
/// its own would, and keeps the one it has unless a later one is strictly nearer under
/// `total_cmp`: that is `Iterator::min_by`'s rule, so ties, NaN and infinite distances pick
/// the same triangle, and its distance is the same expression, so the same bits.
fn edge_sides(m: &Mesh, index: usize, p: Vec3) -> Option<Vec<(Vec3, Vec3)>> {
    let faces = m.edge_faces.get(index)?;
    if faces.is_empty() {
        return Some(Vec::new());
    }
    // Per face of the edge, in its order: the nearest triangle so far and its distance.
    let mut nearest: Vec<Option<(f64, [Vec3; 3])>> = vec![None; faces.len()];
    for (t, tf) in m.triangles.iter().zip(&m.tri_face) {
        #[cfg(test)]
        EDGE_SIDE_TRIANGLES.with(|n| n.set(n.get() + 1));
        // Only a skip: each face below still checks that the triangle is its own.
        if !faces.contains(tf) {
            continue;
        }
        let Some(corners) = m.tri(t) else { continue };
        #[cfg(test)]
        EDGE_SIDE_DISTANCES.with(|n| n.set(n.get() + 1));
        let d = ((corners[0] + corners[1] + corners[2]) / 3.0).dist(p);
        for (best, f) in nearest.iter_mut().zip(faces) {
            if f == tf && best.is_none_or(|(near, _)| near.total_cmp(&d).is_gt()) {
                *best = Some((d, corners));
            }
        }
    }
    nearest
        .into_iter()
        .map(|best| {
            let (_, [a, b, c]) = best?;
            Some(((b - a).cross(c - a).normalized()?, (a + b + c) / 3.0))
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    // Triangles `edge_sides` looked at, and centroid distances it worked out, on this thread.
    static EDGE_SIDE_TRIANGLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static EDGE_SIDE_DISTANCES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The outward direction between the two faces at an edge ([`edge_sides`]): the mean of their
/// normals.
fn edge_bisector(sides: &[(Vec3, Vec3)]) -> Option<Vec3> {
    sides.iter().fold(Vec3::ZERO, |sum, (n, _)| sum + *n).normalized()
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
fn edge_concave(sides: &[(Vec3, Vec3)], p: Vec3) -> Option<bool> {
    let [(n1, c1), (n2, c2)] = sides else { return None };
    let s = (*c1 - p).dot(*n2) + (*c2 - p).dot(*n1);
    Some(s > 0.0)
}

/// The direction a fillet's radius or a chamfer's distance grows from an edge, along the bisector
/// of its faces: into the body on an outside edge, where the blend takes material away, and out
/// into the open corner on an inside edge, where it adds material (#1384). Dragging along it
/// increases the value either way. One look at the faces serves the bisector and its side.
pub(crate) fn blend_grow_dir(m: &Mesh, index: usize, p: Vec3) -> Option<Vec3> {
    let sides = edge_sides(m, index, p)?;
    let n = edge_bisector(&sides)?;
    Some(if edge_concave(&sides, p).unwrap_or(false) { n } else { -n })
}

type FaceMiddle = (std::sync::Weak<solidcraft_engine::doc::ModelState>, String, usize, Option<Vec3>);

thread_local! {
    /// The last face [`face_middle`] found the middle of, until the model changes. The model is
    /// held weakly, so a model gone since is not kept alive by it.
    static FACE_MIDDLE: std::cell::RefCell<Option<FaceMiddle>> = const { std::cell::RefCell::new(None) };
}

/// The middle (area centroid) of face `index` of `body` as `st` has it: where an Offset Plane
/// from that face has its origin. Kept for the frames that draw the same pick again.
fn face_middle(st: &std::sync::Arc<solidcraft_engine::doc::ModelState>, body: &str, index: usize) -> Option<Vec3> {
    let known = FACE_MIDDLE.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|(k, b, i, _)| k.upgrade().is_some_and(|k| std::sync::Arc::ptr_eq(&k, st)) && b == body && *i == index)
            .map(|(.., middle)| *middle)
    });
    if let Some(middle) = known {
        return middle;
    }
    let middle = st.body(body).and_then(|b| solidcraft_engine::doc::face_anchor::face_centroid(b, &[index]));
    FACE_MIDDLE.with(|c| *c.borrow_mut() = Some((std::sync::Arc::downgrade(st), body.to_string(), index, middle)));
    middle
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
/// the click (#4986). Plane at Angle with Plane empty, where a sketch line (#17274) or a body
/// edge (#20233) alone places the plane: the axis, so the angle box stands beside it.
fn anchor_item(app: &SolveApp, d: &Dialog) -> Option<Sel> {
    let items = &d.inputs.first()?.items;
    let first = match items.first() {
        Some(first) => first.clone(),
        None if matches!(d.kind, Kind::AnglePlane { .. }) => d.inputs.get(1)?.items.first()?.clone(),
        None => return None,
    };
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
        // Edit Canvas's image and grips: a press there drags the image, also where a preset's
        // left drag on empty space orbits (OpenSCAD).
        || crate::browser_canvas::owns_pointer(app, proj, p)
        || app.dialog.as_ref().and_then(|d| crate::dialogs_move::handles(app, d, proj)).is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, p))
        || app.dialog.as_ref().and_then(|d| crate::dialogs::section_triad(app, d)).is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, p))
        || app.dialog.as_ref().and_then(|d| crate::dialogs_capture::triad(app, d)).is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, p))
        || crate::tspline_edit::triad(app).is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, p))
        || crate::tspline_edit::owns_pointer(app, proj, p)
        || crate::dialogs_tspline::owns_pointer(app, proj, p)
        || app
            .dialog
            .as_ref()
            .and_then(|d| crate::dialogs::transform_face::triad(app, d))
            .is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, p))
        || app
            .dialog
            .as_ref()
            .and_then(|d| {
                if crate::sketch_move_ui::enabled(&d.extra) {
                    crate::sketch_move_ui::triad(app, d)
                } else {
                    sketch_move_triad(app, d, anchor(app, d)?.0)
                }
            })
            .is_some_and(|t| crate::gizmo::contains_pointer(proj, &t, p))
        || app
            .dialog
            .as_ref()
            .and_then(|d| move_rotation(app, d, proj))
            .and_then(|r| proj.to_screen(r.point(r.angle)))
            .is_some_and(|end| egui::Rect::from_center_size(end, vec2(20.0, 20.0)).contains(p))
        || crate::place_gizmo::contains_pointer(app, p)
        || crate::place_gizmo::frame_anchor::contains_pointer(app, p)
        || app.dialog.as_ref().is_some_and(|d| matches!(&d.kind, Kind::Measure { labels, .. } if labels.contains(p)))
        || app.dialog.as_ref().is_some_and(|d| crate::loft_handles::owns_pointer(d, p))
        || app.dialog.as_ref().and_then(|d| d.handle_grip).is_some_and(|grip| grip.contains(p))
        || app.dialog.as_ref().is_some_and(|d| matches!(&d.kind, Kind::Weld(state) if state.extent_grips.iter().any(|grip| grip.contains(p))))
        || weld_section_at(app, proj, p)
        || weld_corner_at(app, proj, p)
        || app.quick_measure.details().is_some() && app.quick_measure.labels.contains(p)
}

/// Quick measurement's open X, Y and Z distances (#24308): the measured line and its X, Y and Z
/// path with their labels, drawn and dragged as the Measure tool's are.
fn quick_measure_paths(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) {
    let Some(r) = app.quick_measure.details().cloned() else { return };
    let mut labels = std::mem::take(&mut app.quick_measure.labels);
    labels.start_frame();
    if !ui.input(|i| i.pointer.primary_down()) {
        labels.grab = None;
    }
    measure_line(app, ui, painter, proj, &r, None, &mut labels, false);
    app.quick_measure.labels = labels;
}

/// Draw the manipulator and the value box (called by the viewport after the model is drawn).
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) {
    let _tool_window = ToolWindow::enter(app);
    let grid_ctx = grid_draw_context(app, proj);
    crate::extrude_face_snap::set(None);
    // A path's or a pattern's handle owns the pointer only where this frame draws it.
    if let Some(d) = app.dialog.as_mut() {
        d.handle_grip = None;
    }
    // While OK computes, the inputs hold what it computes: no arrow to drag, no box to type in.
    let sketch_move_id = egui::Id::unique(crate::sketch_move_ui::TRIAD_ID);
    let cancel_triads = |ctx: &egui::Context| {
        crate::gizmo::cancel(ctx, sketch_move_id);
        for id in ["sc_move_triad", crate::dialogs_capture::TRIAD_ID] {
            crate::gizmo::cancel(ctx, egui::Id::unique(id));
        }
    };
    if app.applying.is_some() {
        cancel_triads(ui.ctx());
        // The dialog comes back when OK fails: a drag that was under way must not go on then.
        if let Some(d) = app.dialog.as_mut() {
            if matches!(d.kind, Kind::Move { .. }) {
                crate::dialogs_move::end_drag(d);
            }
            crate::dialogs_capture::end_drag(d);
        }
        return;
    }
    quick_measure_paths(app, ui, painter, proj);
    let Some(mut d) = app.dialog.take() else {
        cancel_triads(ui.ctx());
        return;
    };
    own_box_drag(ui.ctx(), d.opened);
    if matches!(d.kind, Kind::Assembly(_)) {
        crate::dialogs_assembly::overlay(app, painter, proj, &mut d);
        app.dialog = Some(d);
        return;
    }
    if let Kind::CheckBody(k) = &d.kind {
        crate::dialogs_check_body::overlay(app, painter, proj, k);
        app.dialog = Some(d);
        return;
    }
    if matches!(d.kind, Kind::TsplineEdit(_)) {
        app.dialog = Some(d);
        crate::tspline_edit::canvas(app, ui, painter, proj);
        crate::tspline_edit::marks_menu(app, ui, proj);
        return;
    }
    if matches!(d.kind, Kind::Align { .. }) && crate::dialogs_align::frames::enabled(&d) {
        crate::dialogs_align::frames::overlay(app, painter, proj, &d);
    }
    if matches!(d.kind, Kind::ScanAlign(_)) {
        crate::dialogs_scan_align::overlay(app, painter, proj, &d);
        app.dialog = Some(d);
        return;
    }
    // An Opening's layout, from its preview's reply: over the canvas, as the other picks show.
    if matches!(d.kind, Kind::Tspline(_)) {
        crate::dialogs_tspline::overlay(app, ui, painter, proj, &mut d);
        app.dialog = Some(d);
        crate::dialogs_tspline::marks_menu(app, ui);
        match app.dialog.take() {
            Some(open) => d = open,
            None => return,
        }
    }
    if crate::dialogs_sheet::overlay(app, painter, proj.rect, &d) {
        app.dialog = Some(d);
        return;
    }
    draw_normal_arrows(app, painter, proj, &d);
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
    if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
        crate::dialogs_move::paint_preview(app, &d, painter, proj, pos);
    }
    if matches!(d.kind, Kind::TransformFace { .. }) {
        if let Some(t) = crate::dialogs::transform_face::triad(app, &d)
            && let Some(g) =
                crate::gizmo::show(ui, painter, proj, egui::Id::unique("sc_transform_face_triad"), &t, snap_step(app.cam.half_height(), grid_ctx))
        {
            crate::dialogs::transform_face::drag(app, &mut d, g, grid_ctx);
        }
        app.dialog = Some(d);
        return;
    }
    // Capture Position: Move/Copy's triad on the part, where the feature puts it.
    if matches!(d.kind, Kind::CapturePosition(_)) {
        let id = egui::Id::unique(crate::dialogs_capture::TRIAD_ID);
        if let Some(t) = crate::dialogs_capture::triad(app, &d) {
            if let Some(g) = crate::gizmo::show(ui, painter, proj, id, &t, snap_step(app.cam.half_height(), grid_ctx)) {
                crate::dialogs_capture::drag(app, &mut d, g, grid_ctx);
            }
        } else {
            crate::gizmo::cancel(ui.ctx(), id);
            crate::dialogs_capture::end_drag(&mut d);
        }
        app.dialog = Some(d);
        return;
    }
    // Move: the triad at the pivot; dragging it sets the distances and angles. Its value box
    // sits beside it and reads the move's main value, so a drag shows its number and typing
    // one sets it. The triad is the manipulator here, so the box comes without the drag arrow
    // every other dialog's value gets (`dir` is None below).
    if matches!(d.kind, Kind::Move { .. }) {
        // A handle with a value of its own (an arrow, a ring) dragged this frame, and one let go
        // or clicked with no drag. The ball and the plane squares drive no one value, so they
        // leave the keyboard where it was.
        let (mut dragged, mut released) = (false, false);
        let triad_id = egui::Id::unique("sc_move_triad");
        if let Some(t) = crate::dialogs_move::handles(app, &d, proj) {
            let steps = crate::dialogs_move::increments(app, &d);
            let step = steps.travel(snap_step(app.cam.half_height(), grid_ctx));
            if let Some(g) = crate::gizmo::show_move(ui, painter, proj, triad_id, &t, step, steps.rotation()) {
                dragged = crate::dialogs_move::handle_value_field(app, &d, g.handle).is_some();
                released = dragged && g.done;
                if g.started {
                    crate::dialogs_move::hold_handles(app, &mut d, &t);
                }
                crate::dialogs_move::drag(app, &mut d, g, grid_ctx);
            } else if let Some(handle) = crate::gizmo::take_click(ui, triad_id) {
                // A click on a handle, with no drag, still shows the value it drives.
                released = crate::dialogs_move::show_handle_value(app, &mut d, handle);
            }
        } else {
            crate::gizmo::cancel(ui.ctx(), triad_id);
            crate::dialogs_move::end_drag(&mut d);
        }
        // Read the triad again after the drag, so the box follows it in the same frame. Move
        // types with no triad put the box on the picked bodies, or beside Rotate's handle
        // once an axis is selected.
        let triad = crate::dialogs_move::handles(app, &d, proj);
        let rotation = draw_move_rotation(app, ui, painter, proj, &mut d);
        dragged |= rotation.is_some_and(|(_, changed)| changed);
        let handled = dragged || released;
        box_takes_keyboard(ui.ctx(), &mut d, dragged, released);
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
        if crate::dialogs_move::can_edit_values(app, &d)
            && let Some(bs) = at.and_then(|base| proj.to_screen(base))
            && let Some((label, _, value)) = d.primary()
        {
            // Clear of the triad: its arrows reach LEN_PX and its rings RING of that, so a box
            // beside the centre would cover the handles the user is reaching for.
            let off = if triad.is_some() { vec2(crate::gizmo::LEN_PX as f32 + 16.0, -12.0) } else { vec2(16.0, -30.0) };
            let box_at = rotation.map_or(bs + off, |(end, _)| end + vec2(16.0, -12.0));
            value_box_with(ui, label, value, box_at, focus || handled, true, place);
        }
        app.dialog = Some(d);
        return;
    }
    // Rotate Member: the dial round the member's line sets its Angle.
    if matches!(d.kind, Kind::RotateMember(_)) {
        draw_move_rotation(app, ui, painter, proj, &mut d);
        app.dialog = Some(d);
        return;
    }
    // A base shape: an arrow for each size (#41195).
    let size_arrows = size_arrows::show(app, ui, painter, proj, &mut d, grid_ctx);
    // A cylinder's (or a cone's) distances from its reference edges (#6380) are shown and typed on
    // the canvas, as a hole's, then its placement handles drawn.
    if matches!(d.kind, Kind::Primitive { cmd, .. } if crate::hole_refs::stands(cmd)) {
        let mut handles = crate::place_gizmo::value_box_obstacles(app, &d);
        handles.extend(size_arrows);
        let place = BoxPlace { handle_obstacles: &handles, ..box_place(app, proj) };
        crate::hole_refs::canvas(app, ui, painter, proj, &mut d, place);
        app.dialog = Some(d);
        crate::place_gizmo::show(app, ui, painter, proj);
        return;
    }
    let spatial = crate::sketch_move_ui::enabled(&d.extra);
    if let Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { .. }) = d.kind
        && (spatial || !app.preferences.sketch_move_classic)
    {
        let pivot = (!spatial).then(|| anchor(app, &d).map(|(p, _)| p)).flatten();
        if spatial || pivot.is_some() {
            let mode = serde_json::json!([spatial, crate::sketch_move_ui::anchor_mode(&d.extra)]);
            if d.extra.get("spatial_triad_mode") != Some(&mode) {
                crate::gizmo::cancel(ui.ctx(), sketch_move_id);
                d.extra.remove("spatial_drag_start");
                d.extra.remove("drag0");
                d.extra.insert("spatial_triad_mode".into(), mode);
            }
            let anchor_mode = spatial && crate::sketch_move_ui::anchor_mode(&d.extra);
            let triad = |d: &Dialog| {
                if spatial { crate::sketch_move_ui::triad(app, d) } else { sketch_move_triad(app, d, pivot?) }
            };
            let (mut dragged, mut released) = (false, false);
            // An entity pick comes first, except when the anchor is being placed.
            let picked = d.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
            let unpicked = match &app.viewport.hover {
                Some(crate::viewport::Hit::SketchCurve { id, .. }) => !picked.iter().any(|s| matches!(s, Sel::SketchCurve { id: p, .. } if p == id)),
                Some(crate::viewport::Hit::SketchPoint { id, .. }) => !picked.iter().any(|s| matches!(s, Sel::SketchPoint { id: p } if p == id)),
                _ => false,
            };
            crate::gizmo::give_way(!anchor_mode && unpicked);
            if let Some(t) = triad(&d) {
                let drag = if spatial {
                    let step = crate::sketch_move_ui::grid_step(app, grid_ctx);
                    crate::gizmo::show_with_snap(ui, painter, proj, sketch_move_id, &t, (step > 0.0).then_some(step))
                } else {
                    crate::gizmo::show(ui, painter, proj, sketch_move_id, &t, snap_step(app.cam.half_height(), grid_ctx))
                };
                if let Some(g) = drag {
                    dragged = !anchor_mode && crate::dialogs_move::show_handle_value(app, &mut d, g.handle);
                    released = dragged && g.done;
                    if spatial {
                        let pos = ui.input(|input| {
                            g.done
                                .then(|| {
                                    input.events.iter().find_map(|e| match e {
                                        egui::Event::PointerButton { pos, pressed: false, .. } => Some(*pos),
                                        _ => None,
                                    })
                                })
                                .flatten()
                                .or_else(|| input.pointer.interact_pos())
                        });
                        crate::sketch_move_ui::drag(app, &mut d, proj, pos, g);
                    } else {
                        sketch_move_drag(app, &mut d, &t, g, grid_ctx);
                    }
                } else if !anchor_mode && let Some(handle) = crate::gizmo::take_click(ui, sketch_move_id) {
                    released = crate::dialogs_move::show_handle_value(app, &mut d, handle);
                }
            }
            crate::gizmo::give_way(false);
            let handled = dragged || released;
            box_takes_keyboard(ui.ctx(), &mut d, dragged, released);
            let triad = triad(&d);
            let at = triad.as_ref().map(|t| t.center).or(pivot);
            let mut place = box_place(app, proj);
            place.handles = triad.as_ref().and_then(|t| crate::gizmo::handles_region(proj, t));
            if !anchor_mode && let Some(bs) = at.and_then(|at| proj.to_screen(at)) {
                move_box_tab(ui, &mut d);
                let focus = std::mem::take(&mut d.focus);
                let box_at = bs + vec2(crate::gizmo::LEN_PX as f32 + 16.0, -12.0);
                if spatial {
                    let field = crate::dialogs_move::value_field(&d);
                    let (label, mut value) = crate::sketch_move_ui::canvas_field(&d.extra, field);
                    let before = value.clone();
                    value_box_with(ui, label, &mut value, box_at, focus || handled, true, place);
                    if value != before {
                        crate::sketch_move_ui::write_canvas_field(&mut d.extra, field, value);
                    }
                } else if let Some((label, _, value)) = d.primary() {
                    value_box_with(ui, label, value, box_at, focus || handled, true, place);
                }
            }
            app.dialog = Some(d);
            return;
        }
    }
    crate::gizmo::cancel(ui.ctx(), sketch_move_id);
    // Loft and Surface Loft: the connectors' dots and the end arrows (#16528).
    if crate::loft_handles::applies(&d) {
        crate::loft_handles::show(app, ui, painter, proj, &mut d);
    }
    if crate::dialogs::section_box::on(&d.kind) {
        crate::dialogs::section_box::show(app, ui, painter, proj, &mut d);
    } else if matches!(d.kind, Kind::Section { .. }) {
        section_references(app, &d, painter, proj);
    }
    // Section Analysis: orbit rings turn the plane (its X and Y Angle); the distance arrow and
    // box below then run along the turned normal. While a ring turns, its angle is beside the
    // pointer.
    if let Some(t) = crate::dialogs::section_triad(app, &d)
        && let Some(g) =
            crate::gizmo::show_sticky_rings(ui, painter, proj, egui::Id::unique("sc_section_triad"), &t, snap_step(app.cam.half_height(), grid_ctx))
    {
        crate::dialogs::section_ring_drag(app, &mut d, g);
        if let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
            crate::dialogs::section_pivot_drag(app, &mut d, g, proj.ray(p));
        }
        if let (crate::gizmo::Change::Rotate { axis, .. }, false, Kind::Section { rx, ry, .. }, Some(p)) =
            (g.change, g.done, &d.kind, ui.input(|i| i.pointer.hover_pos()))
        {
            note_at(painter, p, &if axis == 0 { rx } else { ry }.replace(" deg", "°"));
        }
    }
    if matches!(d.kind, Kind::Rib { .. }) {
        crate::place_gizmo::clear_drawn();
        if rib::show(app, ui, painter, proj, &mut d).is_some() {
            app.dialog = Some(d);
            return;
        }
    }
    weld_extent_arrows(app, ui, painter, proj, &mut d);
    weld_sizes::show(app, ui, painter, proj, &mut d);
    weld_sections_view(app, ui, painter, proj, &mut d);
    weld_corners_view(ui, painter, proj, &mut d);
    if let Some((base, dir)) = anchor(app, &d)
        && let Some(bs) = proj.to_screen(base)
    {
        draw(app, ui, painter, proj, &mut d, base, bs, dir);
    } else if path_position(&mut d.kind).is_some() {
        // A path the box has no anchor for (a 3D sketch wire) still gets its handle (#26900).
        let focus = take_focus(ui.ctx(), &mut d);
        draw_path_plane(app, ui, painter, proj, &mut d, None, focus);
    }
    app.dialog = Some(d);
    // The placement handles (a Single hole's among them), over the depth arrow's stem: a press
    // on a marker moves the feature.
    crate::place_gizmo::show(app, ui, painter, proj);
    // Frame Member's section and its hot points at the first line's start.
    crate::place_gizmo::frame_anchor::show(app, ui, painter, proj);
    crate::hole_place::marks(app, painter, proj);
}

/// A move's box keeps the keyboard for the value of the arrow or ring dragged or clicked, so a number
/// typed straight after edits that axis (#31989). The press on the handle queued giving the
/// keyboard back to the field that had it before (X after a pick) once the pointer is idle; the
/// box takes it at every frame of a drag instead. A handle let go where it was pressed (a click:
/// the handle senses drags only, so its press starts one at once) or clicked with no drag
/// (`released`) loses the keyboard to the click while the click is still handled, in a later pass
/// of the frame, so the queued hand-back goes to the box. Without boxes in this view the form's
/// field still gets it.
fn box_takes_keyboard(ctx: &egui::Context, d: &mut Dialog, dragged: bool, released: bool) {
    field_takes_keyboard(ctx, d, egui::Id::unique("sc_canvas_value"), dragged, released);
}

/// [`box_takes_keyboard`] for the value box whose field is `field`.
fn field_takes_keyboard(ctx: &egui::Context, d: &mut Dialog, field: egui::Id, dragged: bool, released: bool) {
    if !(boxes_shown(ctx) && TOOL_WINDOW.get()) {
        return;
    }
    if released {
        d.give_keyboard(field);
    } else if dragged {
        d.restore_value_focus = false;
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
        self.centre + (e1 * angle.det_cos() + e2 * angle.det_sin()) * self.radius
    }
}

/// Move's turn about its picked axis, or Rotate Member's about the member's line.
fn move_rotation(app: &SolveApp, d: &Dialog, proj: &Proj) -> Option<MoveRotation> {
    let (angle, (centre, axis)) = match &d.kind {
        Kind::Move { angle, .. } => (angle, crate::dialogs_move::rotation_axis(app, d)?),
        Kind::RotateMember(c) => (&c.angle, crate::dialogs_rotate_member::dial(app, &d.inputs)?),
        _ => return None,
    };
    let angle = crate::length_input::eval(&app.session.doc, angle, ValueKind::Angle).ok().filter(|a| a.is_finite()).unwrap_or(0.0);
    Some(MoveRotation { centre, axis, radius: crate::gizmo::ring_radius(proj, centre)?, angle })
}

/// Reuse the angular handle's snapping and edge-on projection for Move's selected axis and Rotate
/// Member's line.
fn draw_move_rotation(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) -> Option<(Pos2, bool)> {
    let r = move_rotation(app, d, proj)?;
    let steps = crate::dialogs_move::increments(app, d);
    let points: Vec<_> = (0..=64).filter_map(|i| proj.to_screen(r.point(i as f64 / 64.0 * std::f64::consts::TAU))).collect();
    painter.add(egui::Shape::line(points, Stroke::new(1.8, Tokens::get().manipulator)));
    let (angle, name) = match &mut d.kind {
        Kind::Move { angle, .. } => (angle, "move_rotate"),
        Kind::RotateMember(c) => (&mut c.angle, "rotate_member"),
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
        steps,
        angle,
        size_arrows::first_inks(),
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
    let (sin, cos) = turn.det_sin_cos();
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

/// Whether `handle` can translate along triad `axis` (0 = X, 1 = Y, 2 = Z).
pub(crate) fn handle_moves_axis(handle: crate::gizmo::Handle, axis: usize) -> bool {
    match handle {
        crate::gizmo::Handle::Axis(a) => a == axis,
        crate::gizmo::Handle::Plane(normal) => normal != axis,
        crate::gizmo::Handle::Ball => true,
        crate::gizmo::Handle::Ring(_) => false,
    }
}

/// A triad drag on Move/Copy Sketch Entities, added to the values it had when the drag began.
fn sketch_move_drag(
    app: &SolveApp,
    d: &mut Dialog,
    t: &crate::gizmo::Triad,
    g: crate::gizmo::Drag,
    grid_ctx: solidcraft_engine::view::GridDrawContext,
) {
    crate::dialogs_move::show_handle_value(app, d, g.handle);
    let Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { x, y, z, angle, .. }) = &d.kind else { return };
    if g.started || !d.extra.contains_key("drag0") {
        let len = |v: &String| sketch_move_len(app, v);
        let deg = crate::length_input::eval(&app.session.doc, angle, ValueKind::Angle).ok().filter(|v| v.is_finite()).unwrap_or(0.0).to_degrees();
        d.extra.insert("drag0".into(), serde_json::json!([len(x), len(y), len(z), deg]));
        d.extra.insert("drag0_fields".into(), serde_json::json!([x, y, z]));
    }
    let v0: [f64; 4] = d.extra.get("drag0").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let f0: Option<[String; 3]> = d.extra.get("drag0_fields").and_then(|v| serde_json::from_value(v.clone()).ok());
    let arrow_from = match g.handle {
        crate::gizmo::Handle::Axis(axis) if axis < 3 => v0.get(axis).copied(),
        _ => None,
    };
    let fmt_drag = |mm: f64| {
        if crate::tool_modifiers::manipulator_free() {
            return format_len(&app.session.doc, mm);
        }
        let step = snap_step(app.cam.half_height(), grid_ctx);
        match arrow_from {
            Some(from) => format_len_arrow_drag(&app.session.doc, from, mm, step, app.preferences.length_decimals),
            None => format_len_triad_drag(&app.session.doc, mm, step, app.preferences.length_decimals),
        }
    };
    let Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { x, y, z, angle, three_d, .. }) = &mut d.kind else { return };
    match g.change {
        crate::gizmo::Change::Translate(v) => {
            let apply_axis = |i: usize, slot: &mut String, delta: f64| {
                if !handle_moves_axis(g.handle, i) || delta == 0.0 {
                    if let Some(orig) = f0.as_ref().map(|f| &f[i])
                        && slot != orig
                    {
                        slot.clone_from(orig);
                    }
                } else {
                    *slot = fmt_drag(v0[i] + delta);
                }
            };
            apply_axis(0, x, v.dot(t.frame[0]));
            apply_axis(1, y, v.dot(t.frame[1]));
            if *three_d {
                apply_axis(2, z, v.dot(t.frame[2]));
            }
        }
        crate::gizmo::Change::Rotate { angle: a, .. } => {
            let deg = v0[3] + a.to_degrees();
            *angle = format!("{} deg", (deg * 100.0).round() / 100.0);
        }
    }
    if g.done {
        for key in ["drag0", "drag0_fields"] {
            d.extra.remove(key);
        }
    }
}

/// Grid draw and snap settings for this viewport frame.
pub(crate) fn grid_draw_context(app: &SolveApp, proj: &Proj) -> solidcraft_engine::view::GridDrawContext {
    let viewport_px = f64::from(proj.rect.height().max(1.0)) * f64::from(app.viewport.pixels_per_point());
    crate::prefs::grid_draw_context(&app.preferences, &app.session.doc.units, viewport_px)
}

/// Length snap step for 3D manipulator drags at this zoom, in model millimetres: the lines on screen.
pub fn snap_step(half_height: f64, ctx: solidcraft_engine::view::GridDrawContext) -> f64 {
    solidcraft_engine::view::manipulator_snap_step(half_height, ctx)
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

/// [`format_len_drag`] with redundant trailing decimal zeros dropped ("20 mm" instead of
/// "20.00 mm", while rounding fractional values like "-192.76 mm" to `Length decimals`), matching
/// Move triad distance fields (#32468).
pub(crate) fn format_len_triad_drag(doc: &solidcraft_engine::doc::Document, v: f64, step: f64, decimals: u8) -> String {
    let formatted = format_len_drag(doc, v, step, decimals);
    let Some((number, unit)) = formatted.split_once(' ') else {
        return formatted;
    };
    if !number.contains('.') {
        return formatted;
    }
    let trimmed = number.trim_end_matches('0').trim_end_matches('.');
    let clean = if trimmed == "-0" || trimmed.is_empty() { "0" } else { trimmed };
    format!("{clean} {unit}")
}

/// [`format_len_triad_drag`] for a drag along one arrow from `from`. A start with more digits than
/// that writes (a typed distance) keeps them: the drag adds whole steps to it (#44496).
pub(crate) fn format_len_arrow_drag(doc: &solidcraft_engine::doc::Document, from: f64, v: f64, step: f64, decimals: u8) -> String {
    let start = format_len_triad_drag(doc, from, step, decimals);
    let kept = doc.eval(&start, ValueKind::Length).is_ok_and(|mm| (mm - from).abs() < 1e-9);
    if kept { format_len_triad_drag(doc, v, step, decimals) } else { format_len(doc, v) }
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

/// The offset plane preview: a square of half side `h` around `c`, square to `n`.
/// Where an Offset Plane window's new plane will be, from its base at `base` along the base's
/// normal `dir`: at the distance, or through the picked point; and the way it will face, the
/// base's way or, with Reverse normal, the other way (#30164).
fn offset_plane_shown(app: &SolveApp, d: &Dialog, base: Vec3, dir: Option<Vec3>) -> Option<(Vec3, Vec3)> {
    let (Kind::OffsetPlane { offset }, Some(n)) = (&d.kind, dir) else { return None };
    // A vertex, a sketch point or a construction point (one Edit Feature finds saved).
    let through = crate::dialogs::offset_through_point(d).and_then(|p| crate::dialogs_cell_grid::anchor_point(app, p));
    let height = |p| cad_geom::symmetry::MirrorPlane::through(base, n).map(|plane| plane.height(p));
    let off = through.and_then(height).or_else(|| crate::length_input::eval(&app.session.doc, offset, ValueKind::Length).ok())?;
    Some((base + n * off, if d.reverse { -n } else { n }))
}

/// The part of a reference's axis Section Analysis draws: none of it in the half cut away.
pub(crate) fn section_axis(app: &SolveApp, d: &Dialog, (o, axis): (Vec3, Vec3)) -> Option<(Vec3, Vec3)> {
    let (a, b) = crate::viewport::axis_span(app, &crate::viewport::view_bounds(app), o, axis);
    crate::view_pick::section_kept_part(&crate::viewport::section_preview_cuts(app, d), a, b)
}

/// Draw the inferred axes even before a plane exists. The arrow into the retained
/// half-space follows Keep. Only the confirmed frame owns the drag handles.
fn section_references(app: &SolveApp, d: &Dialog, painter: &egui::Painter, proj: &Proj) {
    use crate::dialogs::section::{self, Reference};
    let t = Tokens::get();
    let mark = |item: &Sel, col: Color32| match section::reference(&app.session, item) {
        Some(Reference::Axis(line)) => {
            if let Some((a, b)) = section_axis(app, d, line)
                && let (Some(a), Some(b)) = (proj.to_screen(a), proj.to_screen(b))
            {
                painter.extend(crate::ui_kit::dashed_line(&[a, b], painter.clip_rect(), Stroke::new(1.7, col), 9.0, 5.0));
            }
        }
        Some(Reference::Point(p)) => {
            if let Some(at) = proj.to_screen(p) {
                painter.circle_stroke(at, 6.0, Stroke::new(2.0, col));
            }
        }
        _ => {}
    };
    for item in crate::selection::items(&d.inputs, 0) {
        mark(item, t.sel_edge);
    }
    let Some(item) = section::hover(app, d) else { return };
    mark(&item, t.hover_edge);
    if d.extra.get("planes_hidden").and_then(serde_json::Value::as_bool) == Some(true) {
        return;
    }
    let Some((mut plane, slice)) = section::ghost(&app.session, d, &item) else { return };
    let n = plane.normal();
    if matches!(d.kind, Kind::Section { ref placement, .. } if placement.target == 0) {
        let Some(centre) = plane.intersect_ray(app.cam.target, n) else { return };
        plane.origin = centre;
    }
    let c = plane.origin;
    let size = app.cam.half_height() * 0.4;
    if let Some(q) = offset_plane_quad(proj, c, n, size) {
        painter.extend(projected_polygon(&q, t.construction_plane, Stroke::new(1.4, t.hover_edge)));
    }
    if !slice && let (Some(a), Some(b)) = (proj.to_screen(c), proj.to_screen(plane.offset(-size * 0.55).origin)) {
        arrow(painter, a, b, t.hover_edge);
    }
}

/// A value beside the pointer while a handle that has no box of its own is dragged.
pub(crate) fn note_at(painter: &egui::Painter, p: Pos2, text: &str) {
    let tk = solidcraft_theme::Tokens::get();
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::monospace(tk.font_small), tk.text);
    let rect = egui::Rect::from_min_size(p + vec2(18.0, -18.0 - galley.size().y), galley.size()).expand(4.0);
    painter.rect_filled(rect, 4.0, tk.panel);
    painter.galley(rect.min + vec2(4.0, 4.0), galley, tk.text);
}

fn offset_plane_quad(proj: &Proj, c: Vec3, n: Vec3, h: f64) -> Option<Vec<Pos2>> {
    let u = n.cross(if n.z.abs() < 0.9 { Vec3::Z } else { Vec3::X }).normalized()?;
    let v = n.cross(u);
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].iter().map(|(a, b)| proj.to_screen(c + u * (a * h) + v * (b * h))).collect()
}

#[allow(clippy::too_many_arguments)]
fn draw(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog, base: Vec3, bs: Pos2, dir: Option<Vec3>) {
    let t = Tokens::get();
    let to_span = dir.and_then(|n| {
        let plane = cad_values::Plane::from_normal(base, n)?;
        reference_height(app, d, ObjectEnd::To, &plane, base)
    });
    let all_on = matches!(d.kind, Kind::Extrude { all: true, .. });
    let all_span = if all_on {
        dir.and_then(|n| {
            let state = crate::open_meshing::session_world(&app.session);
            let plane = match d.inputs.first()?.items.first()? {
                Sel::Profile { sketch, .. } => profile_plane(app, *sketch)?,
                _ => cad_values::Plane::from_normal(base, n)?,
            };
            let targets: Vec<String> = d
                .extra
                .get("targets")
                .and_then(serde_json::Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            let reach = solidcraft_engine::doc::through_all_distance(&state, &plane, 0.0, &targets).ok()?;
            // On the side the extrude goes: the kept Distance's sign picks it, as in the model,
            // unless the extrude edited is an older design's, whose side is Direction's alone.
            let kept = match &d.kind {
                Kind::Extrude { distance, .. } => crate::length_input::eval(&app.session.doc, distance, ValueKind::Length).ok(),
                _ => None,
            };
            let kept = match d.editing.and_then(|(id, _)| app.session.doc.feature(id)).map(|f| &f.kind) {
                Some(solidcraft_engine::doc::FeatureKind::Extrude { extent, .. }) => solidcraft_engine::doc::through_all_kept_distance(extent, kept),
                _ => kept,
            };
            Some(solidcraft_engine::doc::through_all_side(reach, kept))
        })
    } else {
        None
    };
    let sign = match (to_span, &d.kind) {
        (Some(span), _) => {
            if span < 0.0 {
                -1.0
            } else {
                1.0
            }
        }
        (_, Kind::Extrude { direction: 1 | crate::dialogs::TWO_SIDES_REVERSED, .. }) => -1.0,
        // Surface Extrude's sides are One Side, Symmetric, Flipped (`EXTRUDE_SIDES`).
        (_, Kind::Surface(crate::dialogs_surface::Surf::Extrude { direction: 2, .. })) => -1.0,
        _ => 1.0,
    };
    // Quantity and Extent: the canvas value is the extent, which a centred pattern spreads half
    // each way from the original (#8523).
    let pattern_extent = matches!(d.kind, Kind::PatternRect { .. }) && crate::dialogs::pattern_distance(&d.extra, 0) == PatternDistance::CountExtent;
    // How much of it lies ahead of the original and behind, when not all ahead: centred, the
    // copies go both ways (an even quantity one step further ahead).
    let pattern_split = match &d.kind {
        Kind::PatternRect { count, .. } if pattern_extent => Some(extent_sides(&app.session.doc, &d.extra, 0, count)),
        _ => None,
    }
    .filter(|(_, behind)| *behind > 0.0);
    let symmetric = pattern_split.is_some()
        || main_size::both_ways(d)
        || (to_span.is_none()
            && matches!(d.kind, Kind::Extrude { direction: 2, .. } | Kind::Surface(crate::dialogs_surface::Surf::Extrude { direction: 1, .. })));
    let symmetric_scale = if let Some((ahead, _)) = pattern_split {
        ahead
    } else if symmetric {
        d.extra
            .get("convention")
            .cloned()
            .and_then(|v| serde_json::from_value::<solidcraft_engine::doc::ExtrudeConvention>(v).ok())
            .unwrap_or(solidcraft_engine::doc::ExtrudeConvention::TotalDistance)
            .symmetric_half_distance(1.0)
    } else {
        1.0
    };
    // Extrudes, moves, pattern spacings and one-sided sketch offsets go either way (#5497);
    // radii, thicknesses, depths and heights stay positive. A symmetric offset takes the
    // distance's size only, so a drag past its curve would just turn the arrow round.
    let signed = match &d.kind {
        Kind::Extrude { .. }
        | Kind::Surface(crate::dialogs_surface::Surf::Extrude { .. })
        | Kind::Move { .. }
        | Kind::Section { .. }
        | Kind::OffsetPlane { .. }
        | Kind::OffsetFaces { .. } => true,
        // An extent is a length, never below zero.
        Kind::PatternRect { .. } => !pattern_extent,
        Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { .. }) => true,
        Kind::SketchModify(k @ crate::sketch_modify_ui::Mod::PatternRect { .. }) => k.pattern_arrow_signed(false),
        Kind::SketchModify(crate::sketch_modify_ui::Mod::Offset { mode, .. }) => !crate::sketch_modify_ui::offset_symmetric(*mode),
        _ => false,
    };
    let mut focus = take_focus(ui.ctx(), d);
    let scale = arrow_scale(ui.ctx());
    let half_height = app.cam.half_height();
    let grid_ctx = grid_draw_context(app, proj);
    let decimals = app.preferences.length_decimals;
    let axis = revolve_axis(app, d);
    if matches!(d.kind, Kind::Revolve { .. }) {
        if let Some(axis) = axis {
            draw_revolve(app, ui, painter, proj, d, base, bs, axis, focus);
        }
        return;
    }
    // Plane at Angle: a handle on the preview square's edge turns the plane about its axis,
    // and the angle box stays beside it for typing an exact value (#17290).
    if matches!(d.kind, Kind::AnglePlane { .. }) {
        draw_angle_plane(app, ui, painter, proj, d, bs, focus);
        return;
    }
    // Plane and Point Along Path: a handle on the path slides the plane or point along it, and the
    // position box stays beside it for typing an exact value (#26900, #20225).
    if path_position(&mut d.kind).is_some() {
        draw_path_plane(app, ui, painter, proj, d, Some(bs), focus);
        return;
    }
    // Circular Pattern and Pattern on Path: a handle turns the total angle, or slides a copy along
    // the path (#41262). Without one the value has its box alone, below.
    if pattern_handles::show(app, ui, painter, proj, d, base, focus) {
        return;
    }
    // A box is placed after all arrows are drawn, so it clears the other direction too.
    let mut handles = crate::place_gizmo::value_box_obstacles(app, d);
    handles.extend(crate::dialogs::section_triad(app, d).and_then(|t| crate::gizmo::handles_region(proj, &t)));
    let mut secondary_boxes = Vec::new();
    // Two sides: the second distance gets its own arrow, the other way from the first side.
    // A second side through all or to an object has no distance to drag.
    let second_is_distance = !crate::dialogs::object_on(&d.inputs, crate::dialogs::TO_OBJECT2) && !matches!(d.kind, Kind::Extrude { all2: true, .. });
    // An extrude whose base dot offsets it (#25590): the first arrow leaves the dot its presses.
    let base_dot = second_is_distance && matches!(d.kind, Kind::Extrude { direction, .. } if direction < 2 || crate::dialogs::two_sided(direction));
    // Where Distance 2's arrow is on screen, which the first arrow gives way to along it.
    let mut second_line = None;
    // Distance 2 stays on the side Direction gives it, whatever the sign of Distance 1. With
    // All the first side is the through-all reach, and the model sends the second side the
    // other way from it. (To Object's side is already in `sign`, and All is off with it.)
    let second_dir =
        dir.map(|n| n * solidcraft_engine::doc::second_side(all_span.map_or(sign, |reach| sign * reach), sign < 0.0, all_span.is_some()));
    if let (Kind::Extrude { direction: crate::dialogs::TWO_SIDES | crate::dialogs::TWO_SIDES_REVERSED, distance2, .. }, Some(n2)) =
        (&mut d.kind, second_dir)
        && second_is_distance
    {
        let before = distance2.clone();
        // While its text does not evaluate (cleared, or a `-` typed first) there is no arrow,
        // but the box stays below the base so the typing can be finished there.
        let ts = crate::length_input::eval(&app.session.doc, distance2, ValueKind::Length).ok().filter(|v| v.is_finite()).and_then(|l2| {
            drag_arrow(
                &app.session.doc,
                ui,
                painter,
                proj,
                base,
                bs,
                n2,
                l2,
                true,
                egui::Id::unique("sc_manipulator2"),
                half_height,
                grid_ctx,
                0.0,
                decimals,
                distance2,
            )
        });
        if let Some(tip) = ts {
            handles.push(arrow_grab(bs, tip, scale));
        }
        second_line = ts.map(|tip| (bs, tip));
        secondary_boxes.push(SecondaryCanvasBox {
            field: SecondaryCanvasField::ExtrudeDistance2,
            ids: (egui::Id::unique("sc_canvas_area2"), egui::Id::unique("sc_canvas_value2")),
            label: "Distance 2",
            at: (ts.unwrap_or(bs + vec2(16.0, 14.0)) + vec2(14.0, 8.0), egui::Align2::LEFT_TOP),
            select_all: *distance2 != before,
        });
    }
    // A fillet's or chamfer's arrows end on their sizes' points, by the edge when a size is
    // small ([`arrow_ends`]): the dot on the edge goes under them, not over their heads.
    let dot_under = matches!(d.kind, Kind::Fillet { .. }) && dir.is_some();
    if dot_under {
        measure_end(painter, bs);
    }
    // A chamfer of two distances: Distance 2 gets its own arrow along the other face.
    let faces = chamfer_face_dirs(app, d, base);
    let look2 = chamfer_look(d, 1);
    let mut dragged2 = false;
    let mut tip2 = None;
    if let (Kind::Fillet { chamfer: true, ctype: 1, distance2, .. }, Some((_, t2))) = (&mut d.kind, faces)
        && let Some(l2) = crate::length_input::eval(&app.session.doc, distance2, ValueKind::Length).ok().filter(|v| v.is_finite())
    {
        let before = distance2.clone();
        tip2 = drag_arrow_looked(
            &app.session.doc,
            ui,
            painter,
            proj,
            (base, bs, t2),
            (l2, false, 0.0, true),
            egui::Id::unique("sc_manipulator2"),
            (half_height, decimals, grid_ctx),
            look2,
            distance2,
        );
        dragged2 = *distance2 != before || crate::motion::primary_dragging(ui.ctx(), egui::Id::unique("sc_manipulator2"));
    }
    if let Some(tip) = tip2 {
        handles.push(arrow_grab(bs, tip, scale));
    }
    if dragged2 {
        set_chamfer_editing(d, 1);
    }
    // A rectangular pattern's second direction gets its own arrow for Spacing 2 (#2462), as the
    // first direction's arrow sets Spacing.
    // Its distance type decides which: Spacing 2, Extent 2 or both, Extent 2 in the second arrow
    // colour beside Spacing 2 and halved each way when the direction is centred (#8523).
    let distance2 = crate::dialogs::pattern_distance(&d.extra, 1);
    let sides2 = match &d.kind {
        Kind::PatternRect { count2, .. } => extent_sides(&app.session.doc, &d.extra, 1, count2),
        _ => (1.0, 0.0),
    };
    if let Some(n2) = pattern_dir2(app, d)
        && let Kind::PatternRect { extent2, .. } = &mut d.kind
        && distance2.uses_extent()
    {
        let (id, ink) = if distance2.uses_spacing() {
            (egui::Id::unique("sc_manipulator2_extent"), second_inks())
        } else {
            (egui::Id::unique("sc_manipulator2"), [t.manipulator, t.accent])
        };
        let before = extent2.clone();
        let ts = extent_arrow(&app.session.doc, ui, painter, proj, (base, bs, n2), sides2, id, half_height, grid_ctx, decimals, ink, extent2);
        // Text that is no length yet has no tip: the box stays beside the base, as Extent's
        // does, so typing goes on in it.
        if let Some(tip) = ts {
            handles.push(arrow_grab(bs, tip, scale));
        }
        secondary_boxes.push(SecondaryCanvasBox {
            field: SecondaryCanvasField::PatternExtent2,
            ids: (egui::Id::unique("sc_canvas_area_extent2"), egui::Id::unique("sc_canvas_value_extent2")),
            label: "ui.pattern_extent_2",
            at: (ts.unwrap_or(bs + vec2(16.0, 44.0)) + vec2(14.0, 8.0), egui::Align2::LEFT_TOP),
            select_all: *extent2 != before,
        });
    }
    if let Some(n2) = pattern_dir2(app, d) {
        let solid_pattern = matches!(d.kind, Kind::PatternRect { .. });
        // A sketch pattern's Extent 2 stays above zero; its Spacing 2 may reverse (#5497).
        let signed2 = match &d.kind {
            Kind::SketchModify(k) => k.pattern_arrow_signed(true),
            _ => true,
        };
        let spacing2 = match &mut d.kind {
            Kind::PatternRect { spacing2, .. } if distance2.uses_spacing() => Some(spacing2),
            // A sketch pattern's second arrow sets the length its distance type shows (#23878).
            Kind::SketchModify(k) => k.pattern_length2(),
            _ => None,
        };
        if let Some(spacing2) = spacing2 {
            let before = spacing2.clone();
            // Text that is no length yet has no arrow to draw.
            let l2 = crate::length_input::eval(&app.session.doc, spacing2, ValueKind::Length).ok().filter(|v| v.is_finite());
            let ts = l2.and_then(|l2| {
                drag_arrow(
                    &app.session.doc,
                    ui,
                    painter,
                    proj,
                    base,
                    bs,
                    n2,
                    l2,
                    signed2,
                    egui::Id::unique("sc_manipulator2"),
                    half_height,
                    grid_ctx,
                    0.0,
                    decimals,
                    spacing2,
                )
            });
            if let Some(tip) = ts {
                handles.push(arrow_grab(bs, tip, scale));
            }
            // A solid pattern's Spacing 2 has its box at the tip, as Spacing has (#8523); with
            // no tip it stays beside the base, below Extent 2's, so typing goes on in it.
            if solid_pattern {
                secondary_boxes.push(SecondaryCanvasBox {
                    field: SecondaryCanvasField::PatternSpacing2,
                    ids: (egui::Id::unique("sc_canvas_area_spacing2"), egui::Id::unique("sc_canvas_value_spacing2")),
                    label: "ui.pattern_pitch_2",
                    at: (ts.map_or(bs + vec2(30.0, 82.0), |ts| ts + vec2(14.0, -30.0)), egui::Align2::LEFT_TOP),
                    select_all: *spacing2 != before,
                });
            }
        }
    }
    // An offset plane shows where it will be: at the distance, or through the picked point.
    if !d.previews()
        && let Some((at, n)) = offset_plane_shown(app, d, base, dir)
        && let Some(q) = offset_plane_quad(proj, at, n, half_height * 0.25)
    {
        painter.extend(projected_polygon(&q, t.construction_plane, Stroke::new(1.2, t.origin_plane_edge)));
    }
    // A section shows the plane it places or moves as a see-through white square where it cuts,
    // centred on the rings; a slice shows its two walls. Show Planes off hides them.
    let slice = match &d.kind {
        Kind::Section { slice: true, thickness, .. } => {
            crate::length_input::eval(&app.session.doc, thickness, ValueKind::Length).ok().filter(|t| t.is_finite() && *t >= 0.0)
        }
        _ => None,
    };
    let planes_shown = d.extra.get("planes_hidden").and_then(serde_json::Value::as_bool) != Some(true);
    if planes_shown && let Some((centre, n)) = crate::dialogs::section_shown(app, d) {
        let walls = match slice {
            Some(t) => {
                let half = t.max(solidcraft_engine::SLICE_MIN_MM) / 2.0;
                vec![half, -half]
            }
            None => vec![0.0],
        };
        for wall in walls {
            if let Some(q) = offset_plane_quad(proj, centre + n * wall, n, half_height * 0.4) {
                painter.extend(projected_polygon(&q, t.text.gamma_multiply(0.09), Stroke::new(1.2, t.text.gamma_multiply(0.43))));
            }
        }
    }
    // A slice: a dimension arrow beside the Distance arrow, from wall to wall, drags its
    // thickness; both walls move, the slab staying centred on the plane.
    if let Some(t_mm) = slice
        && let Some((centre, n)) = crate::dialogs::section_shown(app, d)
        && let Kind::Section { thickness, .. } = &mut d.kind
        && let Some(area) = thickness_arrow(app, ui, painter, proj, (centre, n), t_mm, (half_height, snap_step(half_height, grid_ctx)), thickness)
    {
        handles.push(area);
    }
    // Holes: the depth arrow points into the material (empty depth: through all); the
    // diameter is typed in the box.
    let mut dir = dir;
    // Shell, Dome and Bounding Solid: one arrow for the one size, where this view shows its line.
    let main_arrow = main_size::owns(&d.kind);
    let wall = main_size::wall(&d.kind);
    if main_arrow {
        let held = crate::motion::primary_dragging(ui.ctx(), egui::Id::unique("sc_manipulator"));
        dir = dir.filter(|n| held || main_size::faces_view(proj, half_height, base, bs, *n, scale));
    }
    let dot_under = dot_under || main_arrow;
    // Extrude taper: a handle beside the arrow tip; dragging it sideways tilts the walls.
    let mut taper_grabbed = false;
    let cam_right = app.cam.basis().0;
    if let (Kind::Extrude { direction: 0 | 1, distance, taper, taper_present, to_offset, smart, .. }, Some(n)) = (&mut d.kind, dir) {
        let n = n * sign;
        let span =
            to_span.map(|span| span.abs() + crate::length_input::eval(&app.session.doc, to_offset, ValueKind::Length).unwrap_or(0.0)).or(all_span);
        if let Ok(l) = span.map(Ok).unwrap_or_else(|| crate::length_input::eval(&app.session.doc, distance, ValueKind::Length))
            && l.is_finite()
            && l.abs() > 1e-9
            && let Some(e) = (cam_right - n * cam_right.dot(n)).normalized()
        {
            let px = 2.0 * half_height / f64::from(proj.rect.height().max(1.0));
            let ang = crate::length_input::eval(&app.session.doc, taper, ValueKind::Angle).ok().filter(|v| v.is_finite()).unwrap_or(0.0);
            let before = taper.clone();
            let st = crate::open_meshing::session_world(&app.session);
            let regions: Vec<&cad_values::Region2> = d
                .inputs
                .first()
                .map(|i| &i.items[..])
                .unwrap_or(&[])
                .iter()
                .filter_map(|x| match x {
                    Sel::Profile { sketch, index } => st.sketch(*sketch).and_then(|ss| ss.profiles.get(*index)).map(|pr| &pr.region),
                    _ => None,
                })
                .collect();
            let limits = taper_limits(taper_radii_kept(&mut smart.taper_radii, &regions), l.abs());
            taper_grabbed = taper_handle(ui, painter, proj, base - e * (40.0 * px), n * l, -e, ang, limits, taper, &mut handles);
            if taper_grabbed {
                ui.ctx().data_mut(|m| m.insert_temp(taper_box_id(d.opened), true));
            }
            if *taper != before {
                *taper_present = true;
            }
        }
    }
    // The Depth arrow stands, unless it gives way to the handle of the value being edited.
    let mut depth_shown = true;
    let mut bore_tip = None;
    if let (Kind::Hole { .. }, Some(n)) = (&d.kind, dir) {
        // The bore and its recess (#41261). The bore's value is the Diameter box's, which takes the
        // keyboard.
        let sizes = size_arrows::hole::show(app, ui, painter, proj, d, (base, n), grid_ctx);
        handles.extend(sizes.covered);
        box_takes_keyboard(ui.ctx(), d, sizes.held, sizes.released);
        focus |= sizes.held;
        (depth_shown, bore_tip) = (!sizes.no_depth, sizes.bore_tip);
    }
    let hole_depth = crate::hole_params::depth(&app.session.doc, &d.kind).unwrap_or(0.0);
    if let (Kind::Hole { depth, opts, .. }, Some(n)) = (&mut d.kind, dir) {
        let before = depth.clone();
        if depth_shown
            && let Some(tip) = drag_arrow(
                &app.session.doc,
                ui,
                painter,
                proj,
                base,
                bs,
                -n,
                hole_depth,
                false,
                egui::Id::unique("sc_manipulator_depth"),
                half_height,
                grid_ctx,
                0.0,
                decimals,
                depth,
            )
        {
            handles.push(arrow_grab(bs, tip, scale));
        }
        // Dragging the depth turns "through all" into a distance.
        if *depth != before {
            opts.all = false;
        }
        dir = None;
        // A Single hole's distances from its reference edges (#37); a newly picked edge's box
        // takes the keyboard.
        let place = BoxPlace { handle_obstacles: &handles, ..box_place(app, proj) };
        if crate::hole_refs::canvas(app, ui, painter, proj, d, place) {
            focus = false;
        }
    }
    // A fillet with a radius spline is shaped by its handles along the edge; the arrow would sit
    // on one of them.
    if radius_spline_handles(app, ui, painter, proj, d, &mut handles) {
        dir = None;
    }
    // Two-sided sketch offset: Distance 2 is its own dimension, the other way from Distance.
    // One Side and Symmetric keep the single Distance box.
    if let Kind::SketchModify(crate::sketch_modify_ui::Mod::Offset { distance2, mode, .. }) = &mut d.kind
        && crate::sketch_modify_ui::offset_two_sides(*mode)
        && let Some(n) = dir
    {
        let before = distance2.clone();
        // While its text does not evaluate (cleared, or a `-` typed first) there is no arrow,
        // but the box stays below the base so the typing can be finished there.
        let ts = app.session.doc.eval(distance2, ValueKind::Length).ok().filter(|v| v.is_finite()).and_then(|l2| {
            drag_arrow(
                &app.session.doc,
                ui,
                painter,
                proj,
                base,
                bs,
                -n,
                l2.abs(),
                false,
                egui::Id::unique("sc_manipulator_offset2"),
                half_height,
                grid_ctx,
                0.0,
                decimals,
                distance2,
            )
        });
        if let Some(tip) = ts {
            handles.push(arrow_grab(bs, tip, scale));
        }
        // Its own area and field, including while incomplete text has no arrow.
        secondary_boxes.push(SecondaryCanvasBox {
            field: SecondaryCanvasField::SketchOffsetDistance2,
            ids: (egui::Id::unique("sc_canvas_area2"), egui::Id::unique("sc_canvas_value2")),
            label: "Distance 2",
            at: (ts.unwrap_or(bs + vec2(16.0, 14.0)) + vec2(14.0, 8.0), egui::Align2::LEFT_TOP),
            select_all: *distance2 != before,
        });
    }
    // Spacing and Extent: Extent has its own arrow and box beside Spacing's, in the second
    // arrow colour (#8523).
    let sides1 = extent_sides(&app.session.doc, &d.extra, 0, "");
    if matches!(d.kind, Kind::PatternRect { .. })
        && crate::dialogs::pattern_distance(&d.extra, 0) == PatternDistance::SpacingExtent
        && let (Kind::PatternRect { extent, .. }, Some(n)) = (&mut d.kind, dir)
    {
        let before = extent.clone();
        let doc = &app.session.doc;
        let id = egui::Id::unique("sc_manipulator_extent");
        let ts = extent_arrow(doc, ui, painter, proj, (base, bs, n), sides1, id, half_height, grid_ctx, decimals, second_inks(), extent);
        if let Some(tip) = ts {
            handles.push(arrow_grab(bs, tip, scale));
        }
        secondary_boxes.push(SecondaryCanvasBox {
            field: SecondaryCanvasField::PatternExtent1,
            ids: (egui::Id::unique("sc_canvas_area_extent"), egui::Id::unique("sc_canvas_value_extent")),
            label: "ui.pattern_extent",
            at: (ts.unwrap_or(bs + vec2(16.0, 14.0)) + vec2(14.0, 8.0), egui::Align2::LEFT_TOP),
            select_all: *extent != before,
        });
    }
    // Quantity and List: no value to drag, so a faded arrow shows the way the copies go
    // and how far they reach, each side its own when centred.
    if let Kind::PatternRect { count, count2, list, list2, .. } = &d.kind {
        let doc = &app.session.doc;
        for (index, n, count, list) in [(0, dir, count, list), (1, pattern_dir2(app, d), count2, list2)] {
            if crate::dialogs::pattern_distance(&d.extra, index) != PatternDistance::CountList {
                continue;
            }
            let (Some(n), Some((ahead, behind))) = (n, list_reach(doc, &d.extra, index, count, list)) else { continue };
            let ink = behind_ink(t.manipulator);
            for (along, length) in [(1.0, ahead), (-1.0, behind)] {
                if length > 0.0
                    && let Some(tip) = proj.to_screen(base + n * (along * length))
                {
                    arrow(painter, bs, tip, ink);
                }
            }
        }
    }
    // A placement marker at the base: the arrow stands above it and the base dot is the marker's.
    // A sketch corner's arrow starts past the corner point, which a click still picks or lets go (#38923).
    let clear = match &d.kind {
        Kind::SketchModify(crate::sketch_modify_ui::Mod::Corner { .. }) => ARROW_TIP * scale,
        _ => crate::place_gizmo::arrow_clearance(app, d),
    };
    // While an extrude's arrow is dragged, the flat faces it can stop at (#2398).
    let arrow_id = egui::Id::unique("sc_manipulator");
    let stops = match dir {
        Some(n) if crate::motion::primary_dragging(ui.ctx(), arrow_id) => crate::extrude_face_snap::stops(app, d, base, n * sign),
        _ => Vec::new(),
    };
    // With To Object picked the box holds To Offset, which is used, whatever All says: the
    // engine takes To Object first.
    let names_all = all_on && !d.inputs.iter().any(|input| input.label == "To Object");
    // A chamfer of two distances: the box shows and edits the distance whose field was used last
    // (a copy, written back below), and names it.
    let look1 = chamfer_look(d, 0);
    let two_distances = matches!(d.kind, Kind::Fillet { chamfer: true, ctype: 1, .. });
    let mut on_second = two_distances && chamfer_editing(d) == Some(1);
    let second_before = match &d.kind {
        Kind::Fillet { distance2, .. } if on_second => Some(distance2.clone()),
        _ => None,
    };
    let mut second = second_before.clone();
    let one_size = one_size_blend(d);
    let blend_cap = blend_drag_cap(app, d);
    // A fillet's or chamfer's arrow ends on its size's point ([`arrow_ends`]), as a shell's on the
    // wall's face and a dome's on its top.
    let head_on_value = matches!(d.kind, Kind::Fillet { .. }) || main_arrow;
    // What the arrow last wrote into this window's value: a drag let go past the largest size
    // that fits, before a preview could name it, ends there once one does (#18722).
    let left_by_drag = arrow_id.with(("left by drag", d.opened));
    // Read before `primary` borrows the dialog. Extrude, and Section which already did this, put
    // the box past the arrow. Other tools keep the old step up and to the right (#25902).
    let section = matches!(d.kind, Kind::Section { .. });
    let along_arrow = main_arrow || section || matches!(d.kind, Kind::Extrude { .. } | Kind::Surface(crate::dialogs_surface::Surf::Extrude { .. }));
    let rests = main_arrow && d.drag_undo.rests();
    // The taper handle grabbed after the distance arrow: the box shows and edits Taper Angle (a
    // copy, written back below) until the arrow is grabbed again (#31135).
    let taper_box = taper_box_id(d.opened);
    let taper_before = match &d.kind {
        Kind::Extrude { direction: 0 | 1, taper, .. } if ui.ctx().data(|m| m.get_temp::<bool>(taper_box)) == Some(true) => Some(taper.clone()),
        _ => None,
    };
    let keep_clear = matches!(d.kind, Kind::SketchModify(crate::sketch_modify_ui::Mod::Corner { .. }));
    let Some((label, kind, value)) = d.primary() else {
        draw_secondary_boxes(ui, d, secondary_boxes, BoxPlace { handle_obstacles: &handles, ..box_place(app, proj) });
        return;
    };
    let mut label = match (two_distances, on_second) {
        (true, true) => "Distance 2",
        (true, false) => "Distance 1",
        _ => label,
    };
    let len = all_span.or_else(|| {
        if to_span.is_some() && value.trim().is_empty() {
            Some(0.0)
        } else {
            crate::length_input::eval(&app.session.doc, value, kind).ok().filter(|v| v.is_finite())
        }
    });
    let before = value.clone();
    // Where the box is, and what it hangs from: the arrow's tip, or the base when there is no
    // arrow. A hole's arrow is the Diameter's (#41261), drawn above: a box beside the hole would lie
    // on it, and step aside over the edges near the hole that are picked for its distances.
    let (mut box_at, mut anchor) = bore_tip.map_or((bs + vec2(16.0, -30.0), bs), |tip| (tip + vec2(14.0, -12.0), tip));
    let mut reverse = false;
    // Extrude, and Section which already did this, put the box past the arrow's tip, along the
    // arrow. A fixed step up and to the right of the tip lands on the arrow or the taper handle
    // when the arrow does not point up, and clearing that overlap flung the box across the view
    // to the command window (#25902). Other tools keep that step: their box was not reported wrong.
    let mut past_tip = None;
    let mut dot_drawn = false;
    if let (Some(n), Some(l)) = (dir, len.filter(|_| kind == ValueKind::Length)) {
        let n = n * sign;
        let baseline = to_span.map(f64::abs).unwrap_or(0.0);
        // Through All already supplies a reach per side; dragging switches to an entered distance.
        let half = if all_span.is_some() { l } else { l * symmetric_scale };
        let mut shown_value = format_len(&app.session.doc, half + baseline);
        let original_shown = shown_value.clone();
        let dragged = if to_span.is_some() || symmetric_scale != 1.0 { &mut shown_value } else { &mut *value };
        if main_arrow && wall.is_none() && proj.to_screen(base + n * (half + baseline)).is_some_and(|tip| main_size::shows_dot(bs, tip, scale)) {
            measure_end(painter, bs);
        }
        let drawn = drag_arrow_to(
            &app.session.doc,
            ui,
            painter,
            proj,
            ArrowLine {
                base,
                bs,
                n,
                l: half + baseline,
                signed,
                clear_px: clear,
                keep_clear,
                look: look1,
                max: blend_cap,
                head_on_value,
                give_way: second_line,
                base_dot: base_dot && clear == 0.0 && !dot_under,
                rests,
                wall,
                by_travel: section,
            },
            arrow_id,
            half_height,
            grid_ctx,
            &stops,
            decimals,
            dragged,
            [t.manipulator, t.accent],
        );
        if let Some((_, Some(stop), _)) = &drawn {
            crate::extrude_face_snap::outline(app, painter, proj, stop);
        }
        crate::extrude_face_snap::set(drawn.as_ref().and_then(|(_, stop, _)| stop.clone()));
        reverse = matches!(drawn, Some((_, _, true)));
        if let Some((ts, stop, _)) = drawn {
            if (to_span.is_some() || symmetric_scale != 1.0)
                && shown_value != original_shown
                && let Ok(v) = crate::length_input::eval(&app.session.doc, &shown_value, ValueKind::Length)
            {
                let v = (v - baseline) / symmetric_scale;
                // A free pull, and one that stopped at a face, keeps its exact size, as the arrow wrote it.
                *value = if crate::tool_modifiers::manipulator_free() || stop.is_some() {
                    format_len(&app.session.doc, v)
                } else {
                    format_len_drag(&app.session.doc, v, snap_step(half_height, grid_ctx), decimals)
                };
            }
            let behind = pattern_split.map_or(half, |(_, behind)| l * behind);
            // A wall thinner than the arrow is long: the one arrow crosses all of it.
            let crossed = main_arrow && l < px_length(proj, half_height, ARROW_SHORTEST * scale);
            if symmetric
                && !crossed
                && let Some(bt) = proj.to_screen(base - n * behind)
            {
                let ink = if pattern_split.is_some() { behind_ink(t.manipulator) } else { t.manipulator };
                arrow(painter, bs, bt, ink);
            }
            if clear == 0.0 && !dot_under {
                measure_end(painter, bs);
                dot_drawn = true;
            }
            handles.push(arrow_grab(bs, ts, scale));
            if along_arrow {
                anchor = ts;
                past_tip = Some((bs, ts));
            } else if proj.rect.contains(ts) {
                // Tip on screen: hang the box just past it, up and to the right of the arrow.
                anchor = ts;
                box_at = ts + vec2(14.0, -12.0);
            }
            // A tip that left the view (#27166) would drag the box off-screen with it, where the
            // keep-in-view clamp parks the field at a viewport edge, under the floating controls and
            // out of reach. Leave the box at its base instead, over the geometry being offset.
        }
    }
    if one_size {
        settle_dragged_blend(ui.ctx(), &app.session.doc, left_by_drag, arrow_id, blend_cap, value);
    }
    // Drag ownership also matters within a snap interval, where the text stays identical.
    let dragged1 = two_distances && crate::motion::primary_dragging(ui.ctx(), arrow_id);
    // A primary drag may have replaced a previously active Distance 2. Select the primary
    // text now, rather than focusing the old secondary text until the following frame.
    if two_distances && (dragged1 || *value != before) {
        on_second = false;
        second = None;
        label = "Distance 1";
    }
    // The distance arrow grabbed or moved: the box goes back to Distance.
    let arrow_moved = crate::motion::primary_dragging(ui.ctx(), arrow_id) || *value != before;
    if arrow_moved {
        ui.ctx().data_mut(|m| m.remove::<bool>(taper_box));
    }
    let taper_before = taper_before.filter(|_| !arrow_moved);
    let mut taper_shown = taper_before.clone();
    if taper_shown.is_some() {
        label = "Taper Angle";
    }
    if on_second && let Some(t2) = tip2 {
        box_at = t2 + vec2(14.0, -12.0);
        anchor = t2;
        past_tip = None;
    }
    let note = crate::drag_extrude::step_note(app);
    // Also without an arrow (the value does not evaluate yet): the box still keeps off the handles.
    // Clear of the command window first, then off the placement handles: the handles have the
    // last word, as a box over a grip takes the press meant for it (#6608).
    let mut place = BoxPlace { handle_obstacles: &handles, ..box_place(app, proj) };
    let size = box_size(ui, egui::Id::unique("sc_canvas_area"), label, note.as_deref());
    let rect = match past_tip {
        Some((from, ts)) => {
            place.handles = Some(arrow_grab(from, ts, scale));
            keep_in_view(past_arrow(from, ts, size, scale), place.view)
        }
        None => rect_at(box_at, egui::Align2::LEFT_TOP, size),
    };
    let box_at = clear_of_dialog(rect, place).min;
    let box_at = crate::place_gizmo::yield_box(ui, anchor, box_at);
    // Extent Type All (#18765): the depth of the Distance kept from before is not what the
    // extrude reaches, so the field is empty and its hint names the extent. Text typed there is
    // the new Distance. Like any empty box it has no number to step (Up, Down, the wheel).
    let shows_all = names_all && *value == before;
    // Distance 2's arrow changed its value before the canvas copy was taken. Either arrow
    // must give this field the keyboard, or the previously focused form row takes it back.
    let changed = dragged1
        || dragged2
        || taper_grabbed
        || *value != before
        || match (&second, &second_before) {
            (Some(now), Some(was)) => now != was,
            _ => false,
        };
    let select_all = focus || changed;
    if main_arrow {
        main_size::pulled(ui.ctx(), &app.session.doc, d, arrow_id, &before);
    }
    let Some((_, _, value)) = d.primary() else { return };
    let mut typed = String::new();
    let shown = match (taper_shown.as_mut(), second.as_mut()) {
        (Some(taper), _) => taper,
        (None, Some(second)) => second,
        (None, None) if shows_all => &mut typed,
        (None, None) => &mut *value,
    };
    let hint = if shows_all && taper_before.is_none() { "All" } else { "" };
    value_box_noted(ui, label, shown, box_at, select_all, hint, note.as_deref(), BoxPlace { dialog: None, ..place });
    // The box's distance, or the arrow's, is the one being edited now.
    let box_has_keyboard = ui.ctx().memory(|m| m.has_focus(egui::Id::unique("sc_canvas_value")));
    let editing_now = if two_distances && (dragged1 || *value != before) {
        Some(0)
    } else if two_distances && box_has_keyboard {
        Some(usize::from(on_second))
    } else {
        None
    };
    // Spaces alone are not an entry: the field has the keyboard as the dialog opens.
    let entered = !typed.trim().is_empty();
    if entered {
        value.clone_from(&typed);
    }
    // A text typed that equals the kept Distance ends All too.
    if (*value != before || entered)
        && let Kind::Extrude { all, .. } = &mut d.kind
    {
        *all = false;
    }
    if let (Some(text), Some(was)) = (second, second_before)
        && text != was
        && let Kind::Fillet { distance2, .. } = &mut d.kind
    {
        *distance2 = text;
    }
    if let (Some(text), Some(was)) = (taper_shown, taper_before)
        && text != was
        && let Kind::Extrude { taper, taper_present, .. } = &mut d.kind
    {
        *taper = text;
        *taper_present = true;
    }
    if let Some(k) = editing_now {
        set_chamfer_editing(d, k);
    }
    if (two_distances || taper_grabbed) && changed && box_has_keyboard && boxes_shown(ui.ctx()) && TOOL_WINDOW.get() {
        // The viewport press queued restoring the old form field after release. The canvas
        // editor now has the keyboard, so that stale restoration must not take it back.
        d.restore_value_focus = false;
    }
    // Double-clicking the arrow reverses the direction, as the window's Reverse Direction does
    // (#17402). Symmetric has no direction to reverse.
    if reverse
        && let Kind::Extrude { direction, smart, auto_op, .. } = &mut d.kind
        && let Some(reversed) = reversed_direction(*direction)
    {
        *direction = reversed;
        smart.manual_dir = true;
        *auto_op = false;
    }
    // A double-click that just reversed the direction leaves Distance 2's side to the next frame.
    if dot_drawn
        && !reverse
        && let Some(n2) = second_dir.filter(|_| second_is_distance)
    {
        drag_base_dot(&app.session.doc, ui, proj, &mut d.kind, (base, bs, n2), half_height, grid_ctx, decimals);
    }
    draw_secondary_boxes(ui, d, secondary_boxes, place);
}

fn draw_secondary_boxes(ui: &mut egui::Ui, d: &mut Dialog, secondary_boxes: Vec<SecondaryCanvasBox>, place: BoxPlace<'_>) {
    // Draw after the primary box so Tab follows the values in order. The placement still
    // knows every arrow, including the primary arrow drawn after the secondary direction.
    for field in secondary_boxes {
        let value = match (field.field, &mut d.kind) {
            (SecondaryCanvasField::ExtrudeDistance2, Kind::Extrude { distance2, .. })
            | (SecondaryCanvasField::SketchOffsetDistance2, Kind::SketchModify(crate::sketch_modify_ui::Mod::Offset { distance2, .. })) => distance2,
            (SecondaryCanvasField::PatternExtent1, Kind::PatternRect { extent, .. }) => extent,
            (SecondaryCanvasField::PatternSpacing2, Kind::PatternRect { spacing2, .. }) => spacing2,
            (SecondaryCanvasField::PatternExtent2, Kind::PatternRect { extent2, .. }) => extent2,
            _ => continue,
        };
        value_box_in(ui, field.ids, field.label, value, field.at, field.select_all, false, place);
    }
}

enum SecondaryCanvasField {
    ExtrudeDistance2,
    PatternExtent1,
    PatternSpacing2,
    PatternExtent2,
    SketchOffsetDistance2,
}

struct SecondaryCanvasBox {
    field: SecondaryCanvasField,
    ids: (egui::Id, egui::Id),
    label: &'static str,
    at: (Pos2, egui::Align2),
    select_all: bool,
}

/// Where a value box may sit on the canvas: clear of the command window and of the
/// manipulator's handles, inside the drawing area.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BoxPlace<'a> {
    /// The command window's rectangle: a box that would cover it moves out of it (#6608).
    pub dialog: Option<egui::Rect>,
    /// The drawing area the box stays in.
    pub view: Option<egui::Rect>,
    /// The manipulator's handles: a box that would cover them moves out of them (#6608).
    pub handles: Option<egui::Rect>,
    /// Separate actual hit regions, so space between independent arrows remains available.
    pub handle_obstacles: &'a [egui::Rect],
    /// The open part of the drawing area: the view less the ribbon, the panels and bars over it
    /// and its own controls ([`open_area`]). A box that would sit on any of them moves clear of
    /// them (#32697).
    pub open: Option<&'a crate::panel_runtime::HostUsableRegion>,
}

/// The place the value boxes of a command may take: clear of the command window, inside the
/// drawing area. The handles are added by the caller that draws a manipulator.
pub(crate) fn box_place(app: &SolveApp, proj: &Proj) -> BoxPlace<'static> {
    BoxPlace { dialog: app.viewport.dialog_rect, view: Some(proj.rect), ..Default::default() }
}

fn boxes_shown_id() -> egui::Id {
    egui::Id::unique("sc_canvas_value_boxes")
}

/// Show commands' values in boxes in the view or not, from the preference (the app calls this
/// every frame).
pub(crate) fn set_boxes_shown(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(boxes_shown_id(), on));
}

/// Whether a command's values have boxes in the view. Off (Preferences), they are typed in the
/// command window only, and the view stays clear for picking (#9479).
pub(crate) fn boxes_shown(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(boxes_shown_id())).unwrap_or(true)
}

/// Whether the command's value box takes the keyboard this frame: as the window opens, and after
/// a pick. Without boxes in the view, it is left for the command window's value field (#9479).
/// Only the window that shows the command has value boxes (see [`ToolWindow`]). A required pick
/// still missing keeps the keyboard from every value box (#25925). While the pointer is still
/// pressing or letting go (the double-click on a face that opened the window to edit it), the box
/// waits for it to be idle: the click being handled would take the keyboard straight back, and the
/// value would open unselected (T-7754).
fn take_focus(ctx: &egui::Context, d: &mut Dialog) -> bool {
    let pointer_busy = ctx.input(|i| i.pointer.any_down() || i.pointer.any_pressed() || i.pointer.any_released());
    if d.focus && pointer_busy {
        ctx.request_repaint();
        return false;
    }
    boxes_shown(ctx) && TOOL_WINDOW.get() && !d.awaits_required_pick() && std::mem::take(&mut d.focus)
}

thread_local! {
    /// Whether the window being drawn shows the open command (always, with one window).
    static TOOL_WINDOW: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// The open part of the view being drawn ([`open_area`]), while [`ToolWindow`] lives.
    static OPEN_AREA: std::cell::RefCell<Option<crate::panel_runtime::HostUsableRegion>> = const { std::cell::RefCell::new(None) };
}

/// The view being drawn less what a value box must not sit on: the ribbon, the panels and bars
/// over the view, and its own controls (the navigation bar, the axis view, OK and Cancel). A box
/// there was out of reach or hidden (#32697). Floating windows are left out: a box that would
/// cover the command window already moves out of it, by the shortest slide (#6608, #25902).
/// None without the panel layout's region.
fn open_area(app: &SolveApp) -> Option<crate::panel_runtime::HostUsableRegion> {
    use crate::panel_runtime::{logical_rect, resolve_usable_region};
    let usable = app.viewport.layout.as_ref()?.usable.as_ref()?;
    let windows: Vec<_> = app.viewport.host_windows.iter().flatten().map(|r| logical_rect(*r)).collect();
    let obstacles: Vec<_> = usable.obstacles.iter().copied().filter(|o| !windows.contains(o)).collect();
    resolve_usable_region(usable.domain, &obstacles).ok()
}

/// While it lives, value boxes are drawn only if the window being drawn shows the open command,
/// and there only in its focused view. The keyboard is in that view. Views of the design in other
/// windows, and the unfocused views tiled beside it (cards), draw the manipulator alone: their box
/// would share its field's text state, and its keyboard, with the real one, so each key would go
/// in once per view (#25029).
struct ToolWindow;

impl ToolWindow {
    fn enter(app: &SolveApp) -> ToolWindow {
        TOOL_WINDOW.set(crate::view_windows::shows_tool(app) && !app.viewport.card);
        OPEN_AREA.set(open_area(app));
        ToolWindow
    }
}

impl Drop for ToolWindow {
    fn drop(&mut self) {
        TOOL_WINDOW.set(true);
        OPEN_AREA.set(None);
    }
}

/// The command's main value in the viewport, next to the geometry: the keyboard goes here while
/// the window is open, so a number typed straight after a pick sets the value. `at` is its
/// top-left corner. `select_all` re-selects the whole field, both right after a pick and on every
/// frame a drag is changing the value underneath it: without the latter, a drag that grows the
/// text (e.g. "4 mm" -> "15 mm") would leave the stale, shorter selection from the pick in place,
/// covering only part of the new text. With wheel stepping on, the box stays where it is while
/// the pointer is over it: the wheel steps its value (`value_step`), which moves the arrow tip
/// the box follows, and a box sliding out from under the pointer would hand the next notch to
/// the camera.
fn value_box(ui: &mut egui::Ui, label: &str, value: &mut String, at: Pos2, select_all: bool, place: BoxPlace<'_>) {
    value_box_with(ui, label, value, at, select_all, false, place);
}

/// [`value_box`]; with `keep_tab` Tab stays in the box for the caller (the Move box steps
/// through its values with it).
fn value_box_with(ui: &mut egui::Ui, label: &str, value: &mut String, at: Pos2, select_all: bool, keep_tab: bool, place: BoxPlace<'_>) {
    let ids = (egui::Id::unique("sc_canvas_area"), egui::Id::unique("sc_canvas_value"));
    value_box_in(ui, ids, label, value, (at, egui::Align2::LEFT_TOP), select_all, keep_tab, place);
}

/// [`value_box`] with a note after the field (a pull's step size) and a `hint` for the empty
/// field (`""` for none).
fn value_box_noted(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    at: Pos2,
    select_all: bool,
    hint: &str,
    note: Option<&str>,
    place: BoxPlace<'_>,
) {
    let ids = (egui::Id::unique("sc_canvas_area"), egui::Id::unique("sc_canvas_value"));
    value_box_full(ui, ids, label, value, (at, egui::Align2::LEFT_TOP), (select_all, false), (hint, note), place);
}

fn typed_box_id() -> egui::Id {
    egui::Id::unique("sc_canvas_typed_box")
}

/// The label of the value box in the view that has the keyboard, untranslated. The form's row for the
/// same value mostly has it too (`dialogs::row_of_box`).
pub(crate) fn typed_box(ctx: &egui::Context) -> Option<String> {
    let (id, label) = ctx.data(|d| d.get_temp::<(egui::Id, String)>(typed_box_id()))?;
    ctx.memory(|m| m.has_focus(id)).then_some(label)
}

fn box_dropped_id() -> egui::Id {
    egui::Id::unique("sc_canvas_box_dropped")
}

/// Every frame. A dropped box keeps its place only while shown, so the next opens by its handle.
pub(crate) fn share_box_drag(ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr();
    let shown_last = ctx.data(|d| d.get_temp::<u64>(box_dropped_id().with("shown"))).is_some_and(|f| f.saturating_add(1) >= frame);
    if !shown_last {
        ctx.data_mut(|d| d.insert_temp(box_dropped_id(), None::<Pos2>));
    }
}

/// The main box belongs to the open dialog (`opened`, [`Dialog::opened`]): where another opening's
/// box was dropped is forgotten, even when it closed only the frame before (#22388).
fn own_box_drag(ctx: &egui::Context, opened: u64) {
    let owner = box_dropped_id().with("opened");
    if ctx.data(|d| d.get_temp::<u64>(owner)) != Some(opened) {
        ctx.data_mut(|d| {
            d.insert_temp(owner, opened);
            d.insert_temp(box_dropped_id(), None::<Pos2>);
        });
    }
}

fn dropped(ctx: &egui::Context) -> Option<Pos2> {
    ctx.data(|d| d.get_temp::<Option<Pos2>>(box_dropped_id())).flatten().filter(|p| p.is_finite())
}

/// How near the navigation bar (px, edge to edge) a dropped value box docks to it (#25568).
const DOCK_SNAP: f32 = 24.0;
/// The gap between a docked value box or command dialog and the navigation bar (px).
const DOCK_GAP: f32 = 8.0;

/// The side of the navigation bar a value box (#25568) or a command dialog is docked to. The
/// value box's is kept in the `value_box_dock` preference, a dialog's per command in
/// `dialog_dock`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarDock {
    Left,
    Right,
}

impl BarDock {
    pub(crate) fn from_pref(s: &str) -> Option<BarDock> {
        match s {
            "left" => Some(BarDock::Left),
            "right" => Some(BarDock::Right),
            _ => None,
        }
    }

    pub(crate) fn pref(dock: Option<BarDock>) -> &'static str {
        match dock {
            Some(BarDock::Left) => "left",
            Some(BarDock::Right) => "right",
            None => "",
        }
    }

    fn other(self) -> BarDock {
        match self {
            BarDock::Left => BarDock::Right,
            BarDock::Right => BarDock::Left,
        }
    }

    /// The side `rect` was dropped beside `bar` on: its edge facing the bar within `snap` of the
    /// bar's end (a little over it too), and level with the bar give or take `snap`.
    pub(crate) fn beside(bar: egui::Rect, rect: egui::Rect, snap: f32) -> Option<BarDock> {
        if !bar.is_positive() || !rect.is_finite() {
            return None;
        }
        let (side, gap) =
            if rect.center().x < bar.center().x { (BarDock::Left, bar.left() - rect.right()) } else { (BarDock::Right, rect.left() - bar.right()) };
        let level = rect.bottom() + snap >= bar.top() && rect.top() <= bar.bottom() + snap;
        (gap.abs() <= snap && level).then_some(side)
    }

    /// The side a box dropped at `rect` docks to, when it was dropped beside `bar`.
    fn near(bar: egui::Rect, rect: egui::Rect) -> Option<BarDock> {
        BarDock::beside(bar, rect, DOCK_SNAP)
    }

    /// Where a box of `size` sits docked to `bar` on this side, inside `view`, with the point of
    /// it that faces the bar: a value that grows keeps that edge in place.
    fn place(self, bar: egui::Rect, size: egui::Vec2, view: egui::Rect) -> (egui::Rect, egui::Align2) {
        let (at, pivot) = match self {
            BarDock::Left => (egui::pos2(bar.left() - DOCK_GAP, bar.center().y), egui::Align2::RIGHT_CENTER),
            BarDock::Right => (egui::pos2(bar.right() + DOCK_GAP, bar.center().y), egui::Align2::LEFT_CENTER),
        };
        (keep_in_view(pivot.anchor_size(at, size), Some(view)), pivot)
    }

    /// The docked place: this side, or the other one when this side would cover the bar (a bar in
    /// a corner, a narrow view), the command window or the manipulator's handles. None: neither
    /// is clear, and the box takes its usual place this frame.
    fn clear_place(self, bar: egui::Rect, size: egui::Vec2, view: egui::Rect, place: BoxPlace<'_>) -> Option<(egui::Rect, egui::Align2)> {
        let blocked = |r: egui::Rect| {
            r.intersects(bar)
                || place.dialog.is_some_and(|d| r.intersects(d))
                || place.handles.is_some_and(|h| r.intersects(h))
                || place.handle_obstacles.iter().any(|h| r.intersects(*h))
        };
        [self, self.other()].into_iter().map(|side| side.place(bar, size, view)).find(|(r, _)| !blocked(*r))
    }
}

fn box_dock_id() -> egui::Id {
    egui::Id::unique("sc_canvas_box_dock")
}

/// The docked side from the preference (the app calls this every frame, like
/// [`set_boxes_shown`]).
pub(crate) fn set_box_dock(ctx: &egui::Context, dock: Option<BarDock>) {
    ctx.data_mut(|d| d.insert_temp(box_dock_id(), dock));
}

fn box_dock(ctx: &egui::Context) -> Option<BarDock> {
    ctx.data(|d| d.get_temp::<Option<BarDock>>(box_dock_id())).flatten()
}

/// A drop that docked or undocked the box, for the app to keep in the preference.
pub(crate) fn take_box_dock_change(ctx: &egui::Context) -> Option<Option<BarDock>> {
    ctx.data_mut(|d| d.remove_temp::<Option<BarDock>>(box_dock_id().with("changed")))
}

/// The navigation bar drawn at `rect` this frame: a value box dropped near it docks to it.
pub(crate) fn note_nav_bar(ctx: &egui::Context, rect: egui::Rect) {
    let frame = ctx.cumulative_frame_nr();
    let id = box_dock_id().with(("bars", ctx.viewport_id()));
    ctx.data_mut(|d| {
        let bars = d.get_temp_mut_or_default::<Vec<(u64, egui::Rect)>>(id);
        bars.retain(|(f, _)| f.saturating_add(1) >= frame);
        bars.push((frame, rect));
    });
}

/// The navigation bar in `view` drawn this frame or the last (the latest), if any. The bar is
/// drawn after the value boxes, so mostly the last frame's.
pub(crate) fn nav_bar_in(ctx: &egui::Context, view: egui::Rect) -> Option<egui::Rect> {
    let frame = ctx.cumulative_frame_nr();
    let bars = ctx.data(|d| d.get_temp::<Vec<(u64, egui::Rect)>>(box_dock_id().with(("bars", ctx.viewport_id())))).unwrap_or_default();
    bars.into_iter().rev().find(|(f, r)| f.saturating_add(1) >= frame && r.is_positive() && view.intersects(*r)).map(|(_, r)| r)
}

/// How near the navigation bar (px, edge to edge) a command dialog dropped by its title docks
/// beside it.
pub(crate) const DIALOG_DOCK_SNAP: f32 = 32.0;

/// Where a command dialog of `size` docked to `side` of `bar` sits: beside the bar, level with
/// the bar's outer edge (its bottom for a bar at the bottom of `view`, its top for one at the
/// top), growing away from it. The other side when this one has no room in `view`; None when
/// neither has.
pub(crate) fn dialog_by_bar(bar: egui::Rect, view: egui::Rect, side: BarDock, size: egui::Vec2) -> Option<egui::Rect> {
    let top = bar.center().y < view.center().y;
    [side, side.other()].into_iter().find_map(|s| {
        let (x, pivot) = match (s, top) {
            (BarDock::Left, false) => (bar.left() - DOCK_GAP, egui::Align2::RIGHT_BOTTOM),
            (BarDock::Right, false) => (bar.right() + DOCK_GAP, egui::Align2::LEFT_BOTTOM),
            (BarDock::Left, true) => (bar.left() - DOCK_GAP, egui::Align2::RIGHT_TOP),
            (BarDock::Right, true) => (bar.right() + DOCK_GAP, egui::Align2::LEFT_TOP),
        };
        let r = pivot.anchor_size(egui::pos2(x, if top { bar.top() } else { bar.bottom() }), size);
        (r.left() >= view.left() && r.right() <= view.right()).then_some(r)
    })
}

fn box_grip(ui: &mut egui::Ui, area: egui::Id, view: egui::Rect) {
    let ctx = ui.ctx().clone();
    let shown = ctx.memory(|m| m.area_rect(area));
    // Registered before the label and field, so the field keeps its own presses. Inset: the box
    // is placed edge to edge with a handle's reach (#6608), and that edge is the handle's.
    let grip = crate::motion::handle(ui, shown.map_or(egui::Rect::NOTHING, |r| r.shrink(2.0)), area.with("grip"), egui::Sense::drag())
        .on_hover_cursor(egui::CursorIcon::Grab);
    // By where the pointer is, not by each frame's motion: the box moves a frame after it.
    let pointer = grip.interact_pointer_pos();
    let held = area.with("grip_held");
    if grip.drag_started()
        && let (Some(r), Some(p)) = (shown, pointer)
    {
        ctx.data_mut(|d| d.insert_temp(held, p - r.min));
    }
    if grip.dragged() || grip.drag_stopped() {
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        let to = pointer.zip(ctx.data(|d| d.get_temp::<egui::Vec2>(held))).map(|(p, by)| p - by);
        if let Some(to) = to {
            ctx.data_mut(|d| d.insert_temp(box_dropped_id(), Some(to)));
            ctx.request_repaint();
        }
        // With the bar hidden, a drop leaves the docked side as it was.
        if grip.drag_stopped()
            && let (Some(to), Some(r), Some(bar)) = (to, shown, nav_bar_in(&ctx, view))
        {
            let dock = BarDock::near(bar, egui::Rect::from_min_size(to, r.size()));
            let changed = dock != box_dock(&ctx);
            ctx.request_repaint();
            ctx.data_mut(|d| {
                if dock.is_some() {
                    d.insert_temp(box_dropped_id(), None::<Pos2>);
                }
                if changed {
                    d.insert_temp(box_dock_id().with("changed"), dock);
                }
                d.insert_temp(box_dock_id(), dock);
            });
        }
    }
}

/// [`value_box_with`] under its own ids (its area's and its field's), for a value beside the main
/// one (a hole's reference distances), with the point of the box that sits at `at`. Returns where
/// the field is.
pub(crate) fn value_box_in(
    ui: &mut egui::Ui,
    ids: (egui::Id, egui::Id),
    label: &str,
    value: &mut String,
    at: (Pos2, egui::Align2),
    select_all: bool,
    keep_tab: bool,
    place: BoxPlace<'_>,
) -> Option<egui::Rect> {
    value_box_full(ui, ids, label, value, at, (select_all, keep_tab), ("", None), place)
}

/// [`value_box_in`] with a short dimmed note after the field (a pull's step size) and a hint
/// shown in the field while it is empty.
fn value_box_full(
    ui: &mut egui::Ui,
    (area, id): (egui::Id, egui::Id),
    label: &str,
    value: &mut String,
    (at, pivot): (Pos2, egui::Align2),
    (select_all, keep_tab): (bool, bool),
    (hint, note): (&str, Option<&str>),
    place: BoxPlace<'_>,
) -> Option<egui::Rect> {
    // Off in Preferences: the value is typed in the command window only (#9479).
    if !boxes_shown(ui.ctx()) || !TOOL_WINDOW.get() {
        return None;
    }
    let t = Tokens::get();
    let main = area == egui::Id::unique("sc_canvas_area");
    if main {
        let frame = ui.ctx().cumulative_frame_nr();
        ui.ctx().data_mut(|d| d.insert_temp(box_dropped_id().with("shown"), frame));
    }
    let view = place.view.unwrap_or_else(|| ui.clip_rect());
    let pinned = main.then(|| dropped(ui.ctx())).flatten().map(|p| {
        let size = box_size(ui, area, label, note);
        (p.clamp(view.min, (view.max - size).max(view.min)), egui::Align2::LEFT_TOP)
    });
    let pinned = pinned.or_else(|| {
        let (dock, bar) = (main.then(|| box_dock(ui.ctx())).flatten()?, nav_bar_in(ui.ctx(), view)?);
        let (r, pivot) = dock.clear_place(bar, box_size(ui, area, label, note), view, place)?;
        Some((pivot.pos_in_rect(&r), pivot))
    });
    // Held in place while the pointer is over it and the wheel can step it (see `value_box`): by
    // its pivot, the point of the box that sits at `at`, which is not always its top-left corner.
    let pointer = ui.ctx().pointer_hover_pos();
    let held =
        ui.ctx().memory(|m| m.area_rect(area)).filter(|r| pointer.is_some_and(|p| r.contains(p)) && crate::value_step::holds_box(ui.ctx(), id));
    let at = held.map_or(at, |r| pivot.pos_in_rect(&r));
    let place = if held.is_some() { BoxPlace { handles: None, handle_obstacles: &[], ..place } } else { place };
    // #6608: the box moves out of the command window it would otherwise cover, and out of the
    // manipulator's handles: it keeps its place by its geometry, but a box that would cover
    // either of them moves out of it.
    // Always inside the drawing area too: a box hung from a handle that has left the window
    // (a far drag) would be cut off at its edge, out of reach (#18722).
    let at = if pinned.is_some() {
        at
    } else if place.dialog.is_some() || place.handles.is_some() || !place.handle_obstacles.is_empty() || place.view.is_some() {
        let kept = clear_of_dialog(rect_at(at, pivot, box_size(ui, area, label, note)), place);
        pivot.pos_in_rect(&kept)
    } else {
        at
    };
    let (at, pivot) = pinned.unwrap_or((at, pivot));
    let mut field = None;
    // Background: under Preferences, Report a bug and other system windows (#9016). The box is
    // already kept clear of the command window (#6608), which floats at Middle with Features.
    Container::new(ui.ctx(), Surface::Canvas).area(area).fixed_pos(at).pivot(pivot).order(egui::Order::Background).show(ui.ctx(), |ui| {
        let frame = Container::popup_frame(ui.style()).inner_margin(egui::Margin::symmetric(6, 3));
        Container::show_backing(ui, frame, |ui| {
            ui.horizontal(|ui| {
                if main {
                    box_grip(ui, area, view);
                }
                let caption =
                    egui::RichText::new(solidcraft_ui_text::tr_label(label)).color(t.text_dim).size(solidcraft_theme::Tokens::get().font_caption);
                if main {
                    // Its label drags the box rather than selecting its text.
                    ui.add(egui::Label::new(caption).selectable(false));
                } else {
                    ui.label(caption);
                }
                let r = crate::ui_kit::canvas_value_field(ui, id, value, keep_tab, hint);
                crate::params_dialog::complete(ui, &r, value);
                if select_all {
                    // At every step of a drag (#25765).
                    crate::ui_kit::hold_focus(&r);
                    let n = value.chars().count();
                    let mut st = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                    st.cursor.set_char_range(Some(egui::text_selection::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                    st.store(ui.ctx(), id);
                }
                if ui.memory(|m| m.has_focus(id)) {
                    ui.data_mut(|d| d.insert_temp(typed_box_id(), (id, label.to_owned())));
                }
                if let Some(note) = note {
                    ui.label(egui::RichText::new(note).color(t.text_dim).size(solidcraft_theme::Tokens::get().font_caption));
                }
                field = Some(r.rect);
            });
        });
    });
    field
}

/// The gap left between a value box and what it must not cover (px).
const DIALOG_GAP: f32 = 4.0;

/// Where a value box goes so it does not cover the command window nor the manipulator's
/// handles: whole, beside what it would cover (leaving a gap of `DIALOG_GAP`), and inside the
/// drawing area (`view`) clear of what covers it (`open`), like a box kept in view (#6608). Of
/// the one-axis slides that leave the box clear of every obstacle, the shortest one wins, so a
/// box that only overlaps a nearby handle stays next to that handle. Sliding it to the command window's far side
/// first flung it across the view (#25902). A box that misses them keeps its place (inside
/// the drawing area). If no one-axis slide clears them, gaps requiring both axes are tried
/// before the handle-priority fallback: a box over a handle takes the press the user meant
/// for the handle.
fn clear_of_dialog(rect: egui::Rect, place: BoxPlace<'_>) -> egui::Rect {
    // Every placement of a box knows the open part of the view, the one with the command
    // window too: a box placed without it and then moved into it could land under the window.
    let open = OPEN_AREA.with_borrow(Clone::clone);
    let place = BoxPlace { open: place.open.or(open.as_ref()), ..place };
    // A box beyond the drawing area comes back inside it before anything else (#18722), clear
    // of the ribbon, panels and controls over it (#32697).
    let rect = keep_in_open(rect, place);
    let mut obstacles: Vec<egui::Rect> = Vec::new();
    if let Some(dialog) = place.dialog {
        obstacles.push(dialog);
    }
    if let Some(handles) = place.handles {
        obstacles.push(handles);
    }
    obstacles.extend_from_slice(place.handle_obstacles);
    if obstacles.iter().all(|o| !rect.intersects(*o)) {
        return rect;
    }
    // Each slide moves the box whole, just past one edge of one obstacle. The shortest slide
    // that clears everything wins. A longer slide that also clears (the command window's far
    // side) must not beat a short one off a handle the box actually covers.
    let shift = |moved: egui::Rect| {
        let dx = f64::from(moved.left()) - f64::from(rect.left());
        let dy = f64::from(moved.top()) - f64::from(rect.top());
        dx * dx + dy * dy
    };
    let mut best: Option<(f64, egui::Rect)> = None;
    let mut free: Option<(f64, egui::Rect)> = None;
    for o in &obstacles {
        let sides = [
            egui::vec2(o.left() - DIALOG_GAP - rect.right(), 0.0),
            egui::vec2(o.right() + DIALOG_GAP - rect.left(), 0.0),
            egui::vec2(0.0, o.top() - DIALOG_GAP - rect.bottom()),
            egui::vec2(0.0, o.bottom() + DIALOG_GAP - rect.top()),
        ];
        for d in sides {
            let moved = keep_in_open(rect.translate(d), place);
            let distance = shift(moved);
            if obstacles.iter().all(|o| !moved.intersects(*o)) {
                if best.as_ref().is_none_or(|(old, _)| distance < *old) {
                    best = Some((distance, moved));
                }
            // A box that still covers the command window but leaves the handles free is
            // better than one over a handle: the handle takes the press (#6608).
            } else if (place.handles.is_some() || !place.handle_obstacles.is_empty())
                && place.handles.is_none_or(|h| !moved.intersects(h))
                && place.handle_obstacles.iter().all(|h| !moved.intersects(*h))
                && free.as_ref().is_none_or(|(old, _)| distance < *old)
            {
                free = Some((distance, moved));
            }
        }
    }
    if let Some((_, moved)) = best {
        return moved;
    }
    // The search in both axes keeps off what covers the view too: its short move up could
    // otherwise land on the ribbon (#32697).
    let mut around = obstacles;
    if let Some(open) = place.open {
        around.extend(open.obstacles.iter().map(|o| crate::panel_runtime::egui_rect(*o)));
    }
    clear_in_two_axes(rect, &around, place.view).or_else(|| free.map(|(_, moved)| moved)).unwrap_or(rect)
}

/// A field may need to move both ways: above a window and beside another arrow. Keep the
/// existing one-axis choices first; only their failure reaches this search. At each obstacle
/// edge's x, sort the occupied y bands and find the nearest gap. There are O(n) x positions,
/// each with O(n log n) sorting and a linear scan, rather than testing every x/y pair against
/// every obstacle. Band endpoints leave `DIALOG_GAP`, so they are legal gap boundaries.
fn clear_in_two_axes(rect: egui::Rect, obstacles: &[egui::Rect], view: Option<egui::Rect>) -> Option<egui::Rect> {
    let size = rect.size();
    if !rect.is_finite() || !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 || obstacles.iter().any(|o| !o.is_finite()) {
        return None;
    }
    if view.is_some_and(|v| !v.is_finite() || size.x > v.width() || size.y > v.height()) {
        return None;
    }
    let (top, bottom) = view.map_or((f32::NEG_INFINITY, f32::INFINITY), |v| (v.top(), (v.bottom() - size.y).max(v.top())));
    let mut xs = vec![rect.left()];
    if let Some(v) = view {
        xs.extend([v.left(), v.right() - size.x]);
    }
    for o in obstacles {
        xs.extend([o.left() - DIALOG_GAP - size.x, o.right() + DIALOG_GAP]);
    }
    xs.retain(|x| x.is_finite());
    if let Some(v) = view {
        for x in &mut xs {
            *x = x.clamp(v.left(), (v.right() - size.x).max(v.left()));
        }
    }
    xs.sort_unstable_by(f32::total_cmp);
    xs.dedup();
    let mut best: Option<(f64, egui::Rect)> = None;
    let mut gap = |x: f32, low: f32, high: f32| {
        if low <= high {
            let y = rect.top().clamp(low, high);
            let candidate = egui::Rect::from_min_size(egui::pos2(x, y), size);
            if candidate.is_finite() {
                let dx = f64::from(x) - f64::from(rect.left());
                let dy = f64::from(y) - f64::from(rect.top());
                let distance = dx * dx + dy * dy;
                if best.as_ref().is_none_or(|(old, _)| distance < *old) {
                    best = Some((distance, candidate));
                }
            }
        }
    };
    let mut bands = Vec::new();
    for x in xs {
        bands.clear();
        for o in obstacles {
            if x + size.x > o.left() - DIALOG_GAP && x < o.right() + DIALOG_GAP {
                bands.push((o.top() - DIALOG_GAP - size.y, o.bottom() + DIALOG_GAP));
            }
        }
        bands.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        let mut low = top;
        for &(start, end) in &bands {
            if end < low {
                continue;
            }
            if start > bottom {
                break;
            }
            gap(x, low, start.min(bottom));
            low = low.max(end);
            if low > bottom {
                break;
            }
        }
        gap(x, low, bottom);
    }
    best.map(|(_, candidate)| candidate).filter(|candidate| obstacles.iter().all(|o| !candidate.intersects(*o)))
}

/// [`keep_in_view`], then clear of what covers the view ([`BoxPlace::open`]): a box that would
/// sit on the ribbon, a panel or bar, or one of the view's controls moves to the nearest place
/// clear of them all, `DIALOG_GAP` from each (#32697). Where there is none (a view too small for
/// the box), it stays where the view keeps it.
fn keep_in_open(rect: egui::Rect, place: BoxPlace<'_>) -> egui::Rect {
    use crate::panel_runtime::{egui_rect, logical_rect};
    use solidcraft_engine::panels::{Point, Size};
    let kept = keep_in_view(rect, place.view);
    let Some(open) = place.open else { return kept };
    if !kept.is_finite() || !kept.is_positive() || open.contains_rect(logical_rect(kept)) {
        return kept;
    }
    let centre = kept.center();
    open.place_footprint(Size { width: kept.width(), height: kept.height() }, Point { x: centre.x, y: centre.y }, DIALOG_GAP)
        .map_or(kept, |moved| keep_in_view(egui_rect(moved), place.view))
}

/// A rectangle kept inside the drawing area: one that would leave it moves back to its edge.
fn keep_in_view(rect: egui::Rect, view: Option<egui::Rect>) -> egui::Rect {
    let Some(view) = view else { return rect };
    let size = rect.size();
    let min = rect.min.clamp(view.min, (view.max - size).max(view.min));
    egui::Rect::from_min_size(min, size)
}

/// The rectangle a value box of `size` takes when its pivot sits at `at`.
fn rect_at(at: Pos2, pivot: egui::Align2, size: egui::Vec2) -> egui::Rect {
    let offset = pivot.pos_in_rect(&egui::Rect::from_min_size(Pos2::ZERO, size));
    egui::Rect::from_min_size(at - egui::vec2(offset.x, offset.y), size)
}

/// The size of a value box: the one it had last frame, or measured from the fonts when it is
/// new (its label, its field, and the margin the popup frame puts around them).
pub(crate) fn box_size(ui: &egui::Ui, area: egui::Id, label: &str, note: Option<&str>) -> egui::Vec2 {
    if let Some(r) = ui.ctx().memory(|m| m.area_rect(area)) {
        let size = r.size();
        if size.is_finite() && size.x > 0.0 && size.y > 0.0 {
            return size;
        }
    }
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_caption);
    let width = |text: String| ui.painter().layout_no_wrap(text, font.clone(), t.text_dim).size().x;
    let mut w = width(solidcraft_ui_text::tr_label(label).to_string()) + t.space_24 * 3.0;
    let mut parts = 1;
    if let Some(note) = note {
        w += width(note.to_string());
        parts += 1;
    }
    // The gap between the row's parts, and the popup frame's margin around them.
    let gap = ui.spacing().item_spacing.x;
    let height = ui.fonts_mut(|fonts| fonts.row_height(&font));
    let size = egui::vec2(w + gap * parts as f32 + 12.0, height + 6.0);
    if size.is_finite() && size.x > 0.0 && size.y > 0.0 { size } else { crate::sketch_dims::BOX }
}

/// The `drag_arrow_scale` values Preferences › Tools offers and the arrows honour (#38924).
pub(crate) const ARROW_SCALES: std::ops::RangeInclusive<f32> = 1.0..=2.0;

/// Where the frame's `drag_arrow_scale` is kept for the code that draws and takes the arrows.
fn arrow_scale_id() -> egui::Id {
    egui::Id::unique("sc_drag_arrow_scale")
}

/// Sets how large this frame's drag arrows are drawn and taken, a multiple of their usual size.
/// A value outside [`ARROW_SCALES`] (a hand-edited settings file) is brought into it.
pub(crate) fn set_arrow_scale(ctx: &egui::Context, scale: f32) {
    let scale = if scale.is_finite() { scale.clamp(*ARROW_SCALES.start(), *ARROW_SCALES.end()) } else { 1.0 };
    ctx.data_mut(|d| d.insert_temp(arrow_scale_id(), scale));
}

/// How large drag arrows are drawn and taken ([`set_arrow_scale`]).
pub(crate) fn arrow_scale(ctx: &egui::Context) -> f32 {
    ctx.data(|d| d.get_temp(arrow_scale_id())).unwrap_or(1.0)
}

/// How far (logical points) from an arrow's stem a press still takes the arrow, at the usual size.
const ARROW_STEM_REACH: f32 = 6.0;

/// The shortest an arrow is drawn however small its value (logical points), at the usual size.
const ARROW_SHORTEST: f32 = 40.0;

/// The ring round the tip of an arrow under the pointer, at the usual size.
const ARROW_HOT_RING: f32 = 8.0;

/// Where a press takes an extrude's base dot at `bs`, with arrows drawn at `scale`.
fn base_dot_area(bs: Pos2, scale: f32) -> egui::Rect {
    egui::Rect::from_center_size(bs, egui::Vec2::splat(2.0 * ARROW_STEM_REACH * scale))
}

/// An extrude's base dot offsets it along `n2` (#25590): One Side becomes Two Sides with the
/// drag as Distance 2, and back on the sketch it is One Side again. The dot itself stays put.
fn drag_base_dot(
    doc: &solidcraft_engine::doc::Document,
    ui: &mut egui::Ui,
    proj: &Proj,
    kind: &mut Kind,
    (base, bs, n2): (Vec3, Pos2, Vec3),
    half_height: f64,
    grid_ctx: solidcraft_engine::view::GridDrawContext,
    decimals: u8,
) {
    use crate::dialogs::{TWO_SIDES, TWO_SIDES_REVERSED};
    let Kind::Extrude { direction, distance2, smart, .. } = kind else { return };
    let one_side = matches!(*direction, 0 | 1);
    if !one_side && !crate::dialogs::two_sided(*direction) {
        return;
    }
    // Like the arrows: hovered or pressed on (a finger or pen has no hover before its press), and
    // only the primary button, so a pan or orbit that starts on the dot moves the view.
    let id = egui::Id::unique("sc_base_dot");
    let hit = base_dot_area(bs, crate::motion::reach_scale(ui.ctx(), id, crate::motion::Reach::Area(base_dot_area(bs, 1.0)), arrow_scale(ui.ctx())));
    let pressed_on = ui.input(|i| i.pointer.press_origin()).is_some_and(|p| hit.contains(p));
    let area = if pressed_on || ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| hit.contains(p)) { hit } else { egui::Rect::NOTHING };
    let r = crate::motion::primary_only(take_press(ui, crate::motion::handle(ui, area, id, egui::Sense::DRAG), pressed_on));
    crate::scenario::publish_handle("base_dot", bs);
    if r.hovered() || r.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    // A press alone changes nothing; the drag counts from where the press was.
    let (origin, moved) = ui.input(|i| (i.pointer.press_origin(), i.pointer.is_decidedly_dragging()));
    let Some(v) = r
        .interact_pointer_pos()
        .filter(|_| r.dragged() && moved)
        .zip(origin)
        .and_then(|(p, o)| Some(along(proj, p, base, n2)? - along(proj, o, base, n2)?))
    else {
        return;
    };
    crate::tool_modifiers::set_manipulator_dragging(true);
    let free = crate::tool_modifiers::manipulator_free();
    let step = snap_step(half_height, grid_ctx);
    let snapped = (v / step).round() * step;
    if snapped.abs() < step * 0.5 {
        if !one_side {
            *direction = if *direction == TWO_SIDES { 0 } else { 1 };
            smart.manual_dir = true;
        }
        return;
    }
    if one_side {
        *direction = if *direction == 0 { TWO_SIDES } else { TWO_SIDES_REVERSED };
        smart.manual_dir = true;
    }
    *distance2 = if free { format_len(doc, v) } else { format_len_drag(doc, snapped, step, decimals) };
}

/// An extrude direction turned the other way: One Side and Two Sides swap with their reversed
/// forms; Symmetric has none.
fn reversed_direction(direction: usize) -> Option<usize> {
    match direction {
        0 => Some(1),
        1 => Some(0),
        crate::dialogs::TWO_SIDES => Some(crate::dialogs::TWO_SIDES_REVERSED),
        crate::dialogs::TWO_SIDES_REVERSED => Some(crate::dialogs::TWO_SIDES),
        _ => None,
    }
}

/// The square about an arrow's tip a press takes the arrow in (logical points), at the usual size.
const ARROW_TIP: f32 = 20.0;

/// Where a press takes an arrow by its tip at `ts`, with arrows drawn at `scale`.
fn arrow_tip_area(ts: Pos2, scale: f32) -> egui::Rect {
    egui::Rect::from_center_size(ts, egui::Vec2::splat(ARROW_TIP * scale))
}

/// The room a value box placed past an arrow leaves around where a press takes the arrow.
const ARROW_BOX_GAP: f32 = 12.0;

/// Where a press takes the arrow from `from` to its tip `ts`: the tip's square and the stem's
/// reach, as one rectangle, with arrows drawn at `scale`.
fn arrow_grab(from: Pos2, ts: Pos2, scale: f32) -> egui::Rect {
    arrow_tip_area(ts, scale).union(egui::Rect::from_two_pos(from, ts).expand(ARROW_STEM_REACH * scale))
}

/// Where a value box of `size` goes past the tip of the arrow from `from` to `ts`: beyond the
/// end the arrow points at, centred on its line, and [`ARROW_BOX_GAP`] clear of
/// [`arrow_grab`].
fn past_arrow(from: Pos2, ts: Pos2, size: egui::Vec2, scale: f32) -> egui::Rect {
    let u = Some((ts - from).normalized()).filter(|u| u.is_finite() && u.length() > 0.5).unwrap_or(vec2(0.0, -1.0));
    let pivot = match (u.x.abs() > u.y.abs(), u.x > 0.0, u.y > 0.0) {
        (true, true, _) => egui::Align2::LEFT_CENTER,
        (true, false, _) => egui::Align2::RIGHT_CENTER,
        (false, _, true) => egui::Align2::CENTER_TOP,
        (false, _, false) => egui::Align2::CENTER_BOTTOM,
    };
    let grab = arrow_grab(from, ts, scale).expand(ARROW_BOX_GAP);
    let mut rect = rect_at(ts + u * (ARROW_TIP * scale * 0.5 + ARROW_BOX_GAP), pivot, size);
    for _ in 0..16 {
        if !rect.intersects(grab) {
            break;
        }
        rect = rect.translate(u * 4.0);
    }
    rect
}

/// Take a press that lands on a newly registered handle before egui has its rectangle.
/// A finger or a pen without hover first supplies its position with the press itself.
fn take_press(ui: &egui::Ui, r: egui::Response, hit: bool) -> egui::Response {
    let fresh = ui.input(|i| i.pointer.primary_pressed() && i.pointer.primary_down());
    let origin_visible =
        ui.input(|i| i.pointer.press_origin()).is_some_and(|p| ui.clip_rect().contains(p) && ui.ctx().layer_id_at(p) == Some(ui.layer_id()));
    if !hit || !origin_visible || !r.enabled() || r.dragged() || !fresh || ui.ctx().dragged_id().is_some() || !ui.rect_contains_pointer(r.rect) {
        return r;
    }
    ui.ctx().set_dragged_id(r.id);
    ui.ctx().read_response(r.id).unwrap_or(r)
}

/// The distance from `p` to the segment from `a` to `b` on screen.
pub(crate) fn to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let v = b - a;
    let t = if v.length_sq() > 0.0 { ((p - a).dot(v) / v.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + v * t)
}

/// A draggable arrow from `base` along `n` showing `l` (at least a short stub); dragging writes
/// the snapped length into `value`. The tip and the stem take the drag (#1740): pressed on the
/// stem, the arrow keeps its length until the pointer moves, and then moves with it as far as the
/// pointer does. Returns the tip's screen position. `clear_px` keeps that many screen points at
/// the base free: the arrow starts past them and its shortest length grows by them, so it stands
/// above a placement marker drawn at the base instead of through it.
#[allow(clippy::too_many_arguments)]
fn drag_arrow(
    doc: &solidcraft_engine::doc::Document,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    base: Vec3,
    bs: Pos2,
    n: Vec3,
    l: f64,
    signed: bool,
    id: egui::Id,
    half_height: f64,
    grid_ctx: solidcraft_engine::view::GridDrawContext,
    clear_px: f32,
    decimals: u8,
    value: &mut String,
) -> Option<Pos2> {
    drag_arrow_looked(
        doc,
        ui,
        painter,
        proj,
        (base, bs, n),
        (l, signed, clear_px, false),
        id,
        (half_height, decimals, grid_ctx),
        ArrowLook::Plain,
        value,
    )
}

/// The colour of a second arrow beside one drawn in `ink` (a pattern's extent beside its
/// spacing, #8523): `ink` a sixth of the way round the colour wheel, so it follows the theme's
/// manipulator colour; a grey `ink`, which has no hue to turn, is made lighter or darker.
pub(crate) fn second_ink(ink: Color32) -> Color32 {
    let mut hsva = egui::ecolor::Hsva::from(ink);
    if hsva.s < 0.15 {
        hsva.v = if hsva.v > 0.5 { hsva.v * 0.65 } else { (hsva.v + 0.35).min(1.0) };
    } else {
        hsva.h = (hsva.h + 1.0 / 6.0).fract();
    }
    Color32::from(hsva)
}

/// A second arrow's colours at rest and while hovered or dragged, beside an arrow in the theme's
/// manipulator and accent colours (#8523).
pub(crate) fn second_inks() -> [Color32; 2] {
    let t = Tokens::get();
    [second_ink(t.manipulator), second_ink(t.accent)]
}

/// An arrow that only shows how far the copies reach the other way and can't be dragged: its
/// colour, faded (#8523).
fn behind_ink(ink: Color32) -> Color32 {
    ink.gamma_multiply(0.4)
}

/// A rectangular pattern direction's (`index` 0 or 1) alignment and Flip, from the dialog's
/// extra parameters.
fn pattern_layout(extra: &serde_json::Map<String, serde_json::Value>, index: usize) -> (solidcraft_engine::sketch::PatternAlignment, bool) {
    let (alignment, reversed) = if index == 0 { ("alignment", "reversed") } else { ("alignment2", "reversed2") };
    let alignment = extra.get(alignment).cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    (alignment, extra.get(reversed).and_then(serde_json::Value::as_bool).unwrap_or(false))
}

/// The way a rectangular pattern direction's first copy goes along its picked direction: 1, or
/// -1 when Flip (or Left) sends it back.
fn pattern_heading(extra: &serde_json::Map<String, serde_json::Value>, index: usize) -> f64 {
    let (alignment, reversed) = pattern_layout(extra, index);
    if alignment.multiplier(1, reversed) < 0.0 { -1.0 } else { 1.0 }
}

/// How much of a rectangular pattern direction's extent lies ahead of the original (the way its
/// first copy goes) and behind it, as fractions (#8523): all ahead, unless the direction is
/// centred. Centred with Quantity and Extent, each side has its own share: Quantity 4 puts two
/// steps ahead and one behind. Centred with Spacing and Extent, half is on each side.
fn extent_sides(doc: &solidcraft_engine::doc::Document, extra: &serde_json::Map<String, serde_json::Value>, index: usize, count: &str) -> (f64, f64) {
    let (alignment, reversed) = pattern_layout(extra, index);
    if alignment != solidcraft_engine::sketch::PatternAlignment::Center {
        return (1.0, 0.0);
    }
    if crate::dialogs::pattern_distance(extra, index) != PatternDistance::CountExtent {
        return (0.5, 0.5);
    }
    let heading = pattern_heading(extra, index);
    let n = doc.eval(count.trim(), ValueKind::Unitless).ok().filter(|n| n.is_finite() && (2.0..=10_000.0).contains(n)).map(|n| n as usize);
    let Some(n) = n else { return (1.0, 0.0) };
    let steps = (n - 1) as f64;
    let along = (0..n).map(|i| alignment.multiplier(i, reversed) * heading);
    let ahead = along.clone().fold(0.0_f64, f64::max) / steps;
    let behind = -along.fold(0.0_f64, f64::min) / steps;
    (ahead, behind)
}

/// How far a rectangular pattern direction (`index` 0 or 1) set by a spacing list reaches ahead
/// of the original (the way its first copy goes) and behind it, in mm, worked out as the pattern
/// places its copies. None while the quantity or the list doesn't evaluate.
fn list_reach(
    doc: &solidcraft_engine::doc::Document,
    extra: &serde_json::Map<String, serde_json::Value>,
    index: usize,
    count: &str,
    list: &str,
) -> Option<(f64, f64)> {
    use solidcraft_engine::doc::{Expr, PatternRowValues};
    let (alignment, reversed) = pattern_layout(extra, index);
    let gaps: Vec<Expr> = crate::dialogs::spacing_list_values(doc, list).into_iter().map(Expr::from).collect();
    let given = PatternRowValues {
        distance: PatternDistance::CountList,
        count: Some(count.trim()),
        spacing: None,
        extent: None,
        spacing_list: &gaps,
        copy_at_end: false,
    };
    let row = solidcraft_engine::doc::pattern_row(&doc.evaluation_values(), given, alignment).ok()?;
    let heading = pattern_heading(extra, index);
    let along = row.offsets(alignment, reversed).into_iter().map(|o| o * heading);
    Some((along.clone().fold(0.0_f64, f64::max), -along.fold(0.0_f64, f64::min)))
}

/// A rectangular pattern's extent arrow along `n`, drawn in `ink` (#8523): the share of the
/// extent ahead of the base (see [`extent_sides`]), which a drag sets, and the share behind it
/// the other way. Returns the tip of the arrow that can be dragged.
#[allow(clippy::too_many_arguments)]
fn extent_arrow(
    doc: &solidcraft_engine::doc::Document,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    (base, bs, n): (Vec3, Pos2, Vec3),
    (ahead, behind): (f64, f64),
    id: egui::Id,
    half_height: f64,
    grid_ctx: solidcraft_engine::view::GridDrawContext,
    decimals: u8,
    ink: [Color32; 2],
    value: &mut String,
) -> Option<Pos2> {
    let l = crate::length_input::eval(doc, value, ValueKind::Length).ok().filter(|v| v.is_finite())?;
    let scale = if ahead > 0.0 { ahead } else { 1.0 };
    let line = ArrowLine {
        base,
        bs,
        n,
        l: l * scale,
        signed: false,
        clear_px: 0.0,
        keep_clear: false,
        look: ArrowLook::Plain,
        max: None,
        head_on_value: false,
        give_way: None,
        base_dot: false,
        rests: false,
        wall: None,
        by_travel: false,
    };
    let ts = if scale != 1.0 || behind > 0.0 {
        let mut shown = format_len(doc, l * scale);
        let original = shown.clone();
        let drawn = drag_arrow_to(doc, ui, painter, proj, line, id, half_height, grid_ctx, &[], decimals, &mut shown, ink);
        if shown != original
            && let Ok(v) = crate::length_input::eval(doc, &shown, ValueKind::Length)
        {
            *value = format_len_drag(doc, v / scale, snap_step(half_height, grid_ctx), decimals);
        }
        if behind > 0.0
            && let Some(bt) = proj.to_screen(base - n * (l * behind))
        {
            arrow(painter, bs, bt, behind_ink(ink[0]));
        }
        drawn
    } else {
        drag_arrow_to(doc, ui, painter, proj, line, id, half_height, grid_ctx, &[], decimals, value, ink)
    };
    ts.map(|(ts, _, _)| ts)
}

/// [`drag_arrow`] drawn with `look` (a chamfer's two arrows tell which distance is being edited),
/// its head on the value's point when `head_on_value` (see [`arrow_ends`]).
#[allow(clippy::too_many_arguments)]
fn drag_arrow_looked(
    doc: &solidcraft_engine::doc::Document,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    (base, bs, n): (Vec3, Pos2, Vec3),
    (l, signed, clear_px, head_on_value): (f64, bool, f32, bool),
    id: egui::Id,
    (half_height, decimals, grid_ctx): (f64, u8, solidcraft_engine::view::GridDrawContext),
    look: ArrowLook,
    value: &mut String,
) -> Option<Pos2> {
    let line = ArrowLine {
        base,
        bs,
        n,
        l,
        signed,
        clear_px,
        keep_clear: false,
        look,
        max: None,
        head_on_value,
        give_way: None,
        base_dot: false,
        rests: false,
        wall: None,
        by_travel: false,
    };
    let t = Tokens::get();
    drag_arrow_to(doc, ui, painter, proj, line, id, half_height, grid_ctx, &[], decimals, value, [t.manipulator, t.accent]).map(|(ts, _, _)| ts)
}

/// The Weld panel's From/To arrows (6a), along the straight run its preview's builder told, from
/// the end the start is measured from. The first ends where the weld starts and drags its start
/// (its head on the value, so at 0 it stands before the run's end, not over the second arrow);
/// the second, in the second arrow colour, runs on from there and drags its length.
fn weld_extent_arrows(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    let Kind::Weld(state) = &mut d.kind else { return };
    // either arrow held: the preview is lit while it is dragged (W87)
    let held = |name: &str| ui.ctx().is_being_dragged(egui::Id::unique(name));
    state.arrow_dragged = held("sc_weld_extent_start") || held("sc_weld_extent_length");
    let p = &mut state.panel;
    state.extent_grips.clear();
    if p.extent && p.extent_built() && p.section_picked.is_none() && !p.path_course.is_empty() {
        state.extent_grips = weld_extent_on_path(app, ui, painter, proj, p);
        return;
    }
    // a length picked on its own (6d) has its own arrows instead
    let Some([a, b]) = p.path_run.filter(|_| p.extent && p.extent_built() && p.section_picked.is_none()) else { return };
    let (a, b) = (Vec3::new(a[0], a[1], a[2]), Vec3::new(b[0], b[1], b[2]));
    let Some(n) = (b - a).normalized() else { return };
    let Some(bs) = proj.to_screen(a) else { return };
    let doc = &app.session.doc;
    let (half_height, decimals, grid_ctx) = (app.cam.half_height(), app.preferences.length_decimals, grid_draw_context(app, proj));
    // an empty start is the run's end, as the panel saves it
    let length_of =
        |v: &str| crate::length_input::eval(doc, if v.trim().is_empty() { "0" } else { v }, ValueKind::Length).ok().filter(|v| v.is_finite());
    // (an end between limits has no arrow: what was picked there gives it, W32)
    if p.limits.from.picked.is_none()
        && let Some(start) = length_of(&p.extent_start)
    {
        let id = egui::Id::unique("sc_weld_extent_start");
        drag_arrow_looked(
            doc,
            ui,
            painter,
            proj,
            (a, bs, n),
            (start, true, 0.0, true),
            id,
            (half_height, decimals, grid_ctx),
            ArrowLook::Plain,
            &mut p.extent_start,
        );
        // the weld starts on its path: a drag back past the run's end stops there
        if length_of(&p.extent_start).is_some_and(|v| v < 0.0) {
            p.extent_start = "0".into();
        }
    }
    let base = a + n * length_of(&p.extent_start).unwrap_or(0.0).max(0.0);
    if p.limits.to.picked.is_none()
        && let (Some(length), Some(ls)) = (length_of(&p.extent_length), proj.to_screen(base))
    {
        let line = ArrowLine {
            base,
            bs: ls,
            n,
            l: length,
            signed: false,
            clear_px: 0.0,
            keep_clear: false,
            look: ArrowLook::Plain,
            max: None,
            head_on_value: false,
            give_way: None,
            base_dot: false,
            rests: false,
            wall: None,
            by_travel: false,
        };
        let id = egui::Id::unique("sc_weld_extent_length");
        let drawn = drag_arrow_to(doc, ui, painter, proj, line, id, half_height, grid_ctx, &[], decimals, &mut p.extent_length, second_inks());
        // (the size's arrow takes the shared name after this)
        if let Some((head, ..)) = drawn {
            crate::scenario::publish_handle("sc_weld_extent_length", head);
        }
    }
}

/// How near (px) the pointer takes a corner of the Weld panel's preview (pg2 W2).
const CORNER_REACH: f32 = 9.0;

/// The box round a corner of the Weld panel's preview on screen that takes the pointer.
fn corner_box(at: Pos2) -> egui::Rect {
    egui::Rect::from_center_size(at, vec2(2.0 * CORNER_REACH, 2.0 * CORNER_REACH))
}

/// The corners of the Weld panel's preview on screen: each one's place in the list and point.
fn weld_corner_points(p: &crate::weld_panel::WeldPanelState, proj: &Proj) -> Vec<(usize, Pos2)> {
    p.preview_corners.iter().enumerate().filter_map(|(k, c)| Some((k, proj.to_screen(Vec3::new(c.0[0], c.0[1], c.0[2]))?))).collect()
}

/// Is `p` on the handle of a corner of the open Weld panel's preview that a click turns?
fn weld_corner_at(app: &SolveApp, proj: &Proj, p: Pos2) -> bool {
    let Some(Kind::Weld(state)) = app.dialog.as_ref().map(|d| &d.kind) else { return false };
    let corners = &state.panel.preview_corners;
    weld_corner_points(&state.panel, proj).iter().any(|&(k, at)| corners.get(k).is_some_and(|c| c.2) && corner_box(at).contains(p))
}

/// The ghost corners of the Weld panel's preview (pg2 W2, decided 13 Dec): at each outside corner
/// that turns either way, the shape a click gives drawn see-through white with its edges dashed,
/// and a round handle; a click turns the corner so, saved with the weld. A corner that turns one
/// way only has no handle: the pointer over it says why.
fn weld_corners_view(ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    let Kind::Weld(state) = &mut d.kind else { return };
    if state.panel.preview_corners.is_empty() {
        return;
    }
    let t = Tokens::get();
    for line in crate::dialogs_weld::ghost_edges(state) {
        let points: Vec<Pos2> = line.iter().filter_map(|q| proj.to_screen(Vec3::new(q[0], q[1], q[2]))).collect();
        // a line partly behind the camera is left out, not drawn short
        if points.len() == line.len() {
            painter.extend(egui::Shape::dashed_line(&points, Stroke::new(1.5, t.text), 4.0, 3.0));
        }
    }
    let p = &mut state.panel;
    let hover = ui.input(|i| i.pointer.hover_pos()).filter(|_| ui.ctx().dragged_id().is_none());
    let mut told = None;
    for (k, at) in weld_corner_points(p, proj) {
        let Some(&(point, now, swaps, rounds)) = p.preview_corners.get(k) else { continue };
        let over = hover.is_some_and(|h| corner_box(at).contains(h));
        if !swaps {
            if over {
                told = Some((at, tr!("ui.weld.corner.only_wrapped").to_string()));
            }
            continue;
        }
        let r = crate::motion::handle(ui, corner_box(at), egui::Id::unique("sc_weld_corner").with(k), egui::Sense::click());
        if r.clicked() {
            p.turn_corner(point, now, rounds);
        }
        painter.circle(at, 6.0, t.panel, Stroke::new(1.5, if over { t.accent } else { t.text }));
        if over {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            let next = match p.corner_next(now, rounds) {
                "mitred" => tr!("ui.weld.corner.to_mitred"),
                "rounded" => tr!("ui.weld.corner.to_rounded"),
                _ => tr!("ui.weld.corner.to_wrapped"),
            };
            told = Some((at, next.to_string()));
        }
    }
    if let Some((at, text)) = told {
        let galley = painter.layout_no_wrap(text, egui::FontId::proportional(t.font_small), t.text);
        let rect = egui::Rect::from_min_size(at + vec2(18.0, -18.0 - galley.size().y), galley.size()).expand(4.0);
        painter.rect_filled(rect, 4.0, t.panel);
        painter.galley(rect.min + vec2(4.0, 4.0), galley, t.text);
    }
}

/// The From/To arrows ([`weld_extent_arrows`]) on a sketch path that turns (T79): each has its head on the path, where the
/// weld starts and where it ends, and points along the path there. A drag moves it to the path's
/// point nearest the pointer, in the view's round steps unless the manipulators run free; the end
/// stops at the path's. Returns where their heads are.
fn weld_extent_on_path(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    p: &mut crate::weld_panel::WeldPanelState,
) -> Vec<egui::Rect> {
    let Some(total) = p.path_course.last().map(|(s, _)| *s).filter(|s| *s > 0.0) else { return Vec::new() };
    // points off screen (behind the eye) keep their place, so no segment bridges them
    let screen: Vec<(f64, Option<Pos2>)> =
        p.path_course.iter().map(|(s, q)| (*s, proj.to_screen(Vec3::new(q[0], q[1], q[2])).filter(|q| q.x.is_finite() && q.y.is_finite()))).collect();
    let doc = &app.session.doc;
    let (step, decimals) = (snap_step(app.cam.half_height(), grid_draw_context(app, proj)), app.preferences.length_decimals);
    // an empty start is the path's start, as the panel saves it
    let length_of =
        |v: &str| crate::length_input::eval(doc, if v.trim().is_empty() { "0" } else { v }, ValueKind::Length).ok().filter(|v| v.is_finite());
    let mut grips = Vec::new();
    let scale = arrow_scale(ui.ctx());
    // an arrow with its head `at` mm along: how far along a drag takes it, and whether it runs free
    let mut arrow = |name: &str, at: f64, [rest, hot]: [Color32; 2]| -> Option<(f64, bool)> {
        let at = at.clamp(0.0, total);
        let head = path_point_at(&screen, at).filter(|q| proj.rect.contains(*q))?;
        let near = total / 128.0;
        let way = (path_point_at(&screen, at + near)? - path_point_at(&screen, at - near)?).normalized();
        // a path seen end on has no direction on screen
        let way = if way == egui::Vec2::ZERO { vec2(1.0, 0.0) } else { way };
        let id = egui::Id::unique(name);
        let grip = arrow_tip_area(head, crate::motion::reach_scale(ui.ctx(), id, crate::motion::Reach::Area(arrow_tip_area(head, 1.0)), scale));
        let r = crate::motion::handle(ui, grip, id, egui::Sense::DRAG);
        crate::scenario::publish_handle(name, head);
        grips.push(arrow_tip_area(head, scale));
        let lit = r.hovered() || r.dragged();
        let colour = if lit { hot } else { rest };
        arrow_wide(painter, head - way * (ARROW_SHORTEST * scale), head, colour, 2.0);
        if lit {
            painter.circle_stroke(head, ARROW_HOT_RING * scale, Stroke::new(1.5, colour));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if !r.dragged() {
            return None;
        }
        // a drag, not a click: its release picks nothing
        crate::tool_modifiers::set_manipulator_dragging(true);
        // a press that has not moved keeps what was typed
        let pointer = r.interact_pointer_pos().filter(|_| ui.input(|i| i.pointer.total_drag_delta()).is_some_and(|d| d != egui::Vec2::ZERO))?;
        let to = path_drag_to(&screen, at, total / 4.0, pointer)?;
        let free = crate::tool_modifiers::manipulator_free();
        // the path's very end is taken exactly
        Some((if free || total - to < step / 2.0 { to } else { ((to / step).round() * step).min(total) }, free))
    };
    let worded = |v: f64, free: bool| if free { format_len(doc, v) } else { format_len_drag(doc, v, step, decimals) };
    let t = Tokens::get();
    if p.limits.from.picked.is_none()
        && let Some(start) = length_of(&p.extent_start)
        && let Some((to, free)) = arrow("sc_weld_extent_start", start, [t.manipulator, t.accent])
    {
        // something of the path is left to weld
        p.extent_start = worded(to.min(total - step).max(0.0), free);
    }
    let start = length_of(&p.extent_start).unwrap_or(0.0).max(0.0);
    if p.limits.to.picked.is_none()
        && let Some(length) = length_of(&p.extent_length)
        && let Some((to, free)) = arrow("sc_weld_extent_length", start + length, second_inks())
    {
        p.extent_length = worded((to - start).max(if free { 1e-3 } else { step }), free);
    }
    grips
}

/// How far along the screen path `screen` the pointer drags an arrow now `at`: the path's nearest
/// point, of the part within `reach` of it. Where a closed path's ends meet, or a path passes
/// itself, the arrow then goes on along its own stretch and does not jump to the other.
pub(crate) fn path_drag_to(screen: &[(f64, Option<Pos2>)], at: f64, reach: f64, pointer: Pos2) -> Option<f64> {
    let near: Vec<(f64, Option<Pos2>)> = screen.iter().copied().filter(|(s, _)| (s - at).abs() <= reach).collect();
    path_position_near(&near, pointer)
}

/// How near (px) the pointer lights up and picks a length of a weld's intermittent row (6d).
const SECTION_REACH: f32 = 8.0;
/// How near (px) a run of the row a click still counts as on the weld: its arrows and the
/// checkboxes above its lengths.
const RUN_REACH: f32 = 28.0;

/// A length of the Weld panel's intermittent row on screen (6d): (other side, number), its ends,
/// its own start and length where set, and whether it is left out.
type SectionLine = ((bool, u32), Pos2, Pos2, bool);

/// The [`SectionLine`]s of the Weld panel's row, both sides'.
fn weld_section_lines(p: &crate::weld_panel::WeldPanelState, proj: &Proj) -> Vec<SectionLine> {
    p.section_runs
        .iter()
        .flat_map(|(_, row)| row.iter())
        .filter_map(|s| {
            let edit = p.sections.iter().find(|e| e.number == s.number && e.other_side == s.other_side);
            let skip = edit.map_or(s.skip, |e| e.skip);
            let point = |q: [f64; 3]| proj.to_screen(Vec3::new(q[0], q[1], q[2]));
            // where the preview laid it (over corners too, #24180 W10); moved by its own start or
            // length along the run (shortcut: a straight run; upgrade when a row over corners
            // shows its edits)
            if edit.is_none_or(|e| e.start.is_none() && e.length.is_none()) {
                return Some(((s.other_side, s.number), point(s.ends[0])?, point(s.ends[1])?, skip));
            }
            let span = p.section_span(s.other_side, s.number)?;
            let [a, b] = span.run.map(|q| Vec3::new(q[0], q[1], q[2]));
            let n = (b - a).normalized()?;
            Some(((s.other_side, s.number), proj.to_screen(a + n * span.start)?, proj.to_screen(a + n * (span.start + span.length))?, skip))
        })
        .collect()
}

/// The Instances to skip checkbox of the length from `a` to `b` on screen: above its centre.
fn section_checkbox(a: Pos2, b: Pos2) -> egui::Rect {
    egui::Rect::from_center_size(a.lerp(b, 0.5) - vec2(0.0, 18.0), vec2(14.0, 14.0))
}

/// Is `p` on a length of the open Weld panel's intermittent row, or on its checkbox?
fn weld_section_at(app: &SolveApp, proj: &Proj, p: Pos2) -> bool {
    let Some(Kind::Weld(state)) = app.dialog.as_ref().map(|d| &d.kind) else { return false };
    let skipping = state.panel.skipping;
    weld_section_lines(&state.panel, proj)
        .iter()
        .any(|&(_, a, b, _)| to_segment(p, a, b) <= SECTION_REACH || (skipping && section_checkbox(a, b).contains(p)))
}

/// The lengths of the Weld panel's intermittent row in the view (6d). The beads are one body per
/// pair of end shapes, not one per length, so a length shows as a line along its joint: the one
/// under the pointer lights up with "Section n of N · length", and a click picks it. The picked
/// one has two drag arrows like From/To's, its start from the run's first end and its length,
/// which stop at its neighbours and set its own start and length. A length left out is a faint
/// line; while the Instances to skip field is active, a checkbox above each length's centre
/// leaves it out.
fn weld_sections_view(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    let Kind::Weld(state) = &mut d.kind else { return };
    // a length's arrows held light the preview too (W87), after the From/To arrows' ([`weld_extent_arrows`])
    let held = |name: &str| ui.ctx().is_being_dragged(egui::Id::unique(name));
    state.arrow_dragged |= held("sc_weld_section_start") || held("sc_weld_section_length");
    let p = &mut state.panel;
    if p.section_runs.is_empty() {
        return;
    }
    let doc = &app.session.doc;
    let t = Tokens::get();
    let lines = weld_section_lines(p, proj);
    // nothing lights up while a handle is dragged, or over a placement handle
    let hover = ui.input(|i| i.pointer.hover_pos()).filter(|h| ui.ctx().dragged_id().is_none() && !crate::place_gizmo::drawn_at(*h));
    let under = hover.and_then(|h| {
        lines
            .iter()
            .map(|l| (to_segment(h, l.1, l.2), l.0))
            .filter(|(gap, key)| *gap <= SECTION_REACH && Some(*key) != p.section_picked)
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, key)| key)
    });
    for &(key, a, b, skip) in &lines {
        let (col, width) = if p.section_picked == Some(key) {
            (t.accent, 4.0)
        } else if under == Some(key) {
            (t.accent, 5.0)
        } else if skip {
            (t.text.gamma_multiply(0.35), 1.5)
        } else {
            continue;
        };
        painter.line_segment([a, b], Stroke::new(width, col));
    }
    if let (Some(h), Some(key)) = (hover, under) {
        // a click on the picked one goes to its arrows, so it takes none
        let r = crate::motion::handle(
            ui,
            egui::Rect::from_center_size(h, vec2(2.0 * SECTION_REACH, 2.0 * SECTION_REACH)),
            egui::Id::unique("sc_weld_section"),
            egui::Sense::click(),
        );
        // a tack or a spot has no start or length of its own to drag (pg2-4)
        let instances = p.instances_built();
        if r.clicked() && !instances {
            p.section_picked = Some(key);
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if let Some(span) = p.section_span(key.0, key.1) {
            let text = match p.weld_type {
                crate::weld_panel::WeldType::Tack => format!("Tack {} of {}", key.1, span.of),
                crate::weld_panel::WeldType::Spot => format!("Spot {} of {}", key.1, span.of),
                _ => format!("Section {} of {} · {}", key.1, span.of, format_len(doc, span.length)),
            };
            let galley = painter.layout_no_wrap(text, egui::FontId::proportional(t.font_small), t.text);
            let rect = egui::Rect::from_min_size(h + vec2(18.0, -18.0 - galley.size().y), galley.size()).expand(4.0);
            painter.rect_filled(rect, 4.0, t.panel);
            painter.galley(rect.min + vec2(4.0, 4.0), galley, t.text);
        }
    }
    // a click in the view off the weld (on no other length, nor along its runs, where the
    // arrows and checkboxes stand): back to the whole row.
    // shortcut: "off" is by screen distance to the runs, not by what the click hits; upgrade
    // if a drag arrow's value box ever stands farther out
    let clicked = ui.input(|i| i.pointer.primary_clicked().then(|| i.pointer.interact_pos()).flatten());
    if let Some(c) = clicked.filter(|c| ui.ctx().layer_id_at(*c) == Some(ui.layer_id()) && ui.clip_rect().contains(*c))
        && (p.section_picked.is_some() || p.skipping)
        && under.is_none()
        && !p.section_runs.iter().any(|(run, _)| {
            let [a, b] = run.map(|q| proj.to_screen(Vec3::new(q[0], q[1], q[2])));
            a.zip(b).is_none_or(|(a, b)| to_segment(c, a, b) <= RUN_REACH)
        })
        // (tacks round a ring lie off the line from the first to the last: a box ticked there ended the ticking)
        && lines.iter().all(|&(_, a, b, _)| to_segment(c, a, b) > RUN_REACH)
    {
        (p.section_picked, p.skipping) = (None, false);
    }
    if p.skipping {
        for &(key, a, b, skip) in &lines {
            let rect = section_checkbox(a, b);
            let label = tr!("ui.weld.skip_instance", number = &key.1.to_string());
            let mut ticked = skip;
            ui.push_id(("sc_weld_section_skip", key), |ui| crate::ui_kit::checkbox_at(ui, rect, &label, &mut ticked));
            if ticked != skip {
                p.section_mut(key.0, key.1).skip = ticked;
            }
        }
    }
    let Some((side, number)) = p.section_picked else { return };
    let Some(span) = p.section_span(side, number) else { return };
    let [a, b] = span.run.map(|q| Vec3::new(q[0], q[1], q[2]));
    let (Some(n), Some(bs)) = ((b - a).normalized(), proj.to_screen(a)) else { return };
    let (half_height, decimals, grid_ctx) = (app.cam.half_height(), app.preferences.length_decimals, grid_draw_context(app, proj));
    let [low, high] = span.room;
    let length_of = |v: &str| crate::length_input::eval(doc, v, ValueKind::Length).ok().filter(|v| v.is_finite());
    // the start, from the run's first end: its length kept, it stops at its neighbours
    let mut start = format_len(doc, span.start);
    let shown = start.clone();
    let id = egui::Id::unique("sc_weld_section_start");
    drag_arrow_looked(
        doc,
        ui,
        painter,
        proj,
        (a, bs, n),
        (span.start, true, 0.0, true),
        id,
        (half_height, decimals, grid_ctx),
        ArrowLook::Plain,
        &mut start,
    );
    if start != shown
        && let Some(v) = length_of(&start)
    {
        p.section_mut(side, number).start = Some(v.clamp(low, (high - span.length).max(low)));
    }
    // the length, on from the start: it stops at the next one
    let begin = p.section_span(side, number).map_or(span.start, |s| s.start);
    let base = a + n * begin;
    let Some(ls) = proj.to_screen(base) else { return };
    let mut length = format_len(doc, span.length);
    let shown = length.clone();
    let line = ArrowLine {
        base,
        bs: ls,
        n,
        l: span.length,
        signed: false,
        clear_px: 0.0,
        keep_clear: false,
        look: ArrowLook::Plain,
        max: Some(high - begin),
        head_on_value: false,
        give_way: None,
        base_dot: false,
        rests: false,
        wall: None,
        by_travel: false,
    };
    drag_arrow_to(
        doc,
        ui,
        painter,
        proj,
        line,
        egui::Id::unique("sc_weld_section_length"),
        half_height,
        grid_ctx,
        &[],
        decimals,
        &mut length,
        second_inks(),
    );
    if length != shown
        && let Some(v) = length_of(&length)
    {
        p.section_mut(side, number).length = Some(v.min(high - begin));
    }
}

/// Where a drag arrow stands: from `base` (on screen `bs`) along `n`, showing `l`; `signed` lets
/// it go below zero, `clear_px` keeps that much of the base free (see [`drag_arrow`]).
#[derive(Clone, Copy, Debug)]
struct ArrowLine {
    base: Vec3,
    bs: Pos2,
    n: Vec3,
    l: f64,
    signed: bool,
    clear_px: f32,
    /// The head stays past `clear_px` on screen in a slanted view too: the arrow is drawn longer.
    keep_clear: bool,
    look: ArrowLook,
    /// The most a drag may reach: a blend's largest size that fits ([`blend_drag_cap`]).
    max: Option<f64>,
    /// A value shorter than the arrow's shortest length keeps the head on the value's point and
    /// the shortest length behind it (a fillet's or chamfer's arrow, [`arrow_ends`]), instead of
    /// the tail on the base and the head past the value.
    head_on_value: bool,
    /// A shorter arrow along this one (base, tip on screen) keeps its line and head (#25589).
    give_way: Option<(Pos2, Pos2)>,
    /// The base dot takes presses at the base ([`drag_base_dot`]).
    base_dot: bool,
    /// Esc took the pull back: the value stays until the button comes up.
    rests: bool,
    /// The arrow stands on the wall its value moves (a base shape's size, #41195), always at its
    /// shortest length, instead of running from the base to the value's point.
    wall: Option<Wall>,
    /// The drag goes by the pointer's travel since the press ([`HeldArrow`]), and an arrow that
    /// points almost at the viewer is drawn up and to the left and dragged that way (a section's
    /// Distance). Otherwise the arrow's end goes to the pointer.
    by_travel: bool,
}

/// The wall a size arrow stands on: `share` of the value from the arrow's base. The wall follows
/// the pointer from wherever the arrow is pressed, once the press is no click any more: a click
/// is the view's ([`size_arrows::pass_click`]).
#[derive(Clone, Copy, Debug)]
struct Wall {
    share: f64,
    range: crate::place_gizmo::primitive::sizes::Range,
    /// The arrow runs to the wall from its base, as a depth's does, instead of standing on it (the
    /// floor of a hole's counterbore, #41261).
    runs: bool,
    /// The name the arrow is published under ([`crate::scenario::publish_handle`]).
    handle: &'static str,
}

/// `px` screen points at the model's depth, in model space.
fn px_length(proj: &Proj, half_height: f64, px: f32) -> f64 {
    f64::from(px) * 2.0 * half_height / f64::from(proj.rect.height().max(1.0))
}

/// The sine of the angle from the view direction within which an arrow counts as pointing at the
/// viewer: 10 degrees. One pixel of a drag is then never worth more than 5.8 across the view.
const FACING: f64 = 0.173_648_177_666_930_36;

/// Where an arrow that points at the viewer starts and ends, in screen points from its base. The
/// gap leaves the base to the marker or handle there.
const FACING_SPAN: [f32; 2] = [14.0, 64.0];

/// How a drag takes the point `at` along `n` in this view. An arrow that points almost at the
/// viewer is dragged up and to the left, as Move's are ([`crate::gizmo::HEAD_ON`]).
fn axis_drag(proj: &Proj, at: Vec3, n: Vec3) -> Option<AxisDrag> {
    let screen = Screen { matrix: proj.vp.0, size: [proj.rect.width().into(), proj.rect.height().into()] };
    let [x, y]: [f32; 2] = crate::gizmo::HEAD_ON.into();
    AxisDrag::new(&screen, at, n, FACING, [x.into(), y.into()])
}

/// An arrow held by the pointer that goes by the pointer's travel. All a drag does is settled at
/// the press: a press beside the tip adds nothing, nothing changes on the way, and back at the
/// press the value is the one from before it, as it was written.
#[derive(Clone, Debug)]
struct HeldArrow {
    drag: AxisDrag,
    /// Where the dragged point and the pointer were on screen at the press.
    origin: Pos2,
    from: Pos2,
    /// How much the value grows for a length along the axis.
    gain: f64,
    value: f64,
    text: String,
}

impl HeldArrow {
    /// The arrow held under `id`, forgotten once the drag is over.
    fn get(ui: &egui::Ui, id: egui::Id) -> Option<HeldArrow> {
        let key = id.with("held");
        if !ui.ctx().is_being_dragged(id) {
            ui.data_mut(|d| d.remove::<HeldArrow>(key));
        }
        ui.data(|d| d.get_temp(key))
    }

    fn hold(self, ui: &egui::Ui, id: egui::Id) {
        ui.data_mut(|d| d.insert_temp(id.with("held"), self));
    }

    /// The value with the pointer at `p`, not snapped.
    fn at(&self, p: Pos2) -> Option<f64> {
        let along = |p: Pos2| {
            let travel = p - self.origin;
            self.drag.along([travel.x.into(), travel.y.into()])
        };
        let v = self.value + self.gain * (along(p) - along(self.from));
        v.is_finite().then_some(v)
    }

    /// Whether `v` is less than half a `step` from the value at the press (without a step, that
    /// very value), so the value from before the press stands.
    fn back_at_start(&self, v: f64, step: Option<f64>) -> bool {
        v == self.value || step.is_some_and(|step| (v - self.value).abs() < step * 0.5)
    }
}

/// A slice's thickness arrow, from wall to wall of the slab `t_mm` thick about `centre` along `n`,
/// just above the Distance arrow. Dragging an end takes that wall with the pointer and the other
/// one the other way, the slab staying centred on the plane; it goes by the pointer's travel, as
/// the Distance arrow does ([`HeldArrow`]). Returns where a press takes it.
fn thickness_arrow(
    app: &SolveApp,
    ui: &egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    (centre, n): (Vec3, Vec3),
    t_mm: f64,
    (half_height, step): (f64, f64),
    value: &mut String,
) -> Option<egui::Rect> {
    /// The shortest half of the arrow (screen points), so a thin slice's can still be grabbed.
    const HALF: f32 = 20.0;
    /// How far from the arrow a press still takes it.
    const REACH: f32 = 8.0;
    let id = egui::Id::unique("sc_slice_thickness");
    let held = HeldArrow::get(ui, id);
    let drag = held.as_ref().map(|h| h.drag).or_else(|| axis_drag(proj, centre, n))?;
    let cs = proj.to_screen(centre)?;
    let [x, y] = drag.toward();
    let toward = vec2(x as f32, y as f32);
    // Shifted square to the Distance arrow on screen, upwards.
    let side = vec2(-toward.y, toward.x);
    let side = (if side.y > 0.0 { -side } else { side }) * 22.0;
    let (a, b) = if drag.facing() {
        (cs + toward * HALF, cs - toward * HALF)
    } else {
        let min = f64::from(HALF) * 2.0 * half_height / f64::from(proj.rect.height().max(1.0));
        let half = (t_mm / 2.0).max(min);
        (proj.to_screen(centre + n * half)?, proj.to_screen(centre - n * half)?)
    };
    let (a, b) = (a + side, b + side);
    let area = egui::Rect::from_two_pos(a, b).expand(REACH);
    // Aslant beside the rings' centre, a square around the arrow would cover that centre. As a drag
    // arrow's stem, it answers where the pointer is on it, and takes a press that comes with the move.
    let on = |p: Pos2| !crate::place_gizmo::drawn_at(p) && to_segment(p, a, b) <= REACH;
    let (hover, press) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.press_origin()));
    let under = hover.filter(|p| on(*p)).map(|p| egui::Rect::from_center_size(p, egui::Vec2::splat(REACH)));
    let response = crate::motion::handle(ui, under.unwrap_or(egui::Rect::NOTHING), id, egui::Sense::DRAG);
    let r = crate::motion::primary_only(take_press(ui, response, under.is_some() && press.is_some_and(on)));
    if r.drag_started()
        && let Some(from) = ui.input(|i| i.pointer.press_origin()).or(r.interact_pointer_pos())
    {
        // The wall on the pressed side of the middle goes with the pointer: outwards is thicker.
        let gain = if from.distance_sq(a) <= from.distance_sq(b) { 2.0 } else { -2.0 };
        HeldArrow { drag, origin: cs + side, from, gain, value: t_mm, text: value.clone() }.hold(ui, id);
    }
    if r.dragged()
        && let Some(held) = HeldArrow::get(ui, id)
        && let Some(thick) = r.interact_pointer_pos().and_then(|p| held.at(p))
    {
        crate::tool_modifiers::set_manipulator_dragging(true);
        let free = crate::tool_modifiers::manipulator_free();
        *value = if held.back_at_start(thick, (!free).then_some(step)) {
            held.text
        } else {
            let thick = if free { thick } else { (thick / step).round() * step };
            // In the design's unit, as the Distance arrow beside it writes.
            let thick = thick.max(0.0);
            if free {
                crate::length_input::model(&app.session.doc, (thick * 1e4).round() / 1e4)
            } else {
                format_len_triad_drag(&app.session.doc, thick, step, app.preferences.length_decimals)
            }
        };
    }
    crate::scenario::publish_handle("arrow_thickness", a);
    let t = Tokens::get();
    let ink = if r.hovered() || r.dragged() { t.accent } else { t.manipulator };
    painter.line_segment([a, b], Stroke::new(2.0, ink));
    for (tip, from) in [(a, b), (b, a)] {
        let dir = tip - from;
        if dir.length() > 1e-3 {
            let dir = dir / dir.length();
            let across = vec2(-dir.y, dir.x) * 5.0;
            painter.add(egui::Shape::convex_polygon(vec![tip, tip - dir * 10.0 + across, tip - dir * 10.0 - across], ink, Stroke::NONE));
        }
    }
    Some(area)
}

/// Where a drag arrow from `base` along `n` showing `l` stands, as (tail, head) in model space,
/// with `min` its shortest drawn length. A longer value runs from the base to the value's point.
/// A shorter one is drawn at `min`: from the base, or, with `head_on_value`, ending on the value's
/// point with `min` behind it. A fillet's or chamfer's small default size then keeps the head
/// where the size is, on the edge's round or setback, and the stub out of the part, as an
/// extrude's head sits on its end face; from the edge, the stub ran into the part and its head
/// stood a stub's length past the size it sets.
pub(crate) fn arrow_ends(base: Vec3, n: Vec3, l: f64, min: f64, head_on_value: bool) -> (Vec3, Vec3) {
    let sign = if l < 0.0 { -1.0 } else { 1.0 };
    if l.abs() >= min {
        (base, base + n * l)
    } else if head_on_value {
        let head = base + n * l;
        (head - n * (min * sign), head)
    } else {
        (base, base + n * (min * sign))
    }
}

/// Where the arrow drawn from `tail` to its tip `ts` starts: at the tail, or past what it leaves
/// clear there.
fn arrow_start(tail: Pos2, ts: Pos2, clear_px: f32) -> Pos2 {
    let length = (ts - tail).length();
    if clear_px > 0.0 && length > clear_px { tail.lerp(ts, clear_px / length) } else { tail }
}

/// Whether the window is a Fillet or Chamfer of one size, which its main arrow drags (a variable
/// or spline fillet has several radii).
fn one_size_blend(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Fillet { .. })
        && !matches!(d.extra.get("type").and_then(serde_json::Value::as_str), Some("variable" | "spline" | "two_distance" | "full_round"))
}

/// The most the main arrow of a Fillet or Chamfer window may be dragged to: the largest size
/// that fits, once a preview of the same picks and options was refused with it (#18722). A typed
/// size is not limited: the window then names the size that fits and offers it.
fn blend_drag_cap(app: &SolveApp, d: &Dialog) -> Option<f64> {
    one_size_blend(d).then(|| app.preview.largest_fit()).flatten().and_then(solidcraft_engine::kernel::BlendFit::length_mm)
}

/// While the arrow `arrow` is dragged, notes the value it writes (under `left`). Afterwards, a
/// value the drag left past `cap` comes back to `cap`: a fling off the window ends before the
/// preview can name the largest size that fits, and the drag stops there once it does (#18722).
/// A value typed since differs from the noted one and is not limited.
fn settle_dragged_blend(
    ctx: &egui::Context,
    doc: &solidcraft_engine::doc::Document,
    left: egui::Id,
    arrow: egui::Id,
    cap: Option<f64>,
    value: &mut String,
) {
    if crate::motion::primary_dragging(ctx, arrow) {
        ctx.data_mut(|d| d.insert_temp(left, value.clone()));
        return;
    }
    let Some(cap) = cap.filter(|c| c.is_finite() && *c > 0.0) else { return };
    if ctx.data(|d| d.get_temp::<String>(left)).as_deref() != Some(value.as_str()) {
        return;
    }
    if crate::length_input::eval(doc, value, ValueKind::Length).is_ok_and(|v| v > cap) {
        *value = format_len(doc, cap);
        ctx.data_mut(|d| d.insert_temp(left, value.clone()));
    }
}

/// [`drag_arrow`] that also stops at `stops` (#2398): a drag whose tip comes near a stop's
/// plane takes its distance exactly instead of a round step. Returns the tip's screen position,
/// the stop it took this frame and whether the arrow was double-clicked.
#[allow(clippy::too_many_arguments)]
fn drag_arrow_to(
    doc: &solidcraft_engine::doc::Document,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    line: ArrowLine,
    id: egui::Id,
    half_height: f64,
    grid_ctx: solidcraft_engine::view::GridDrawContext,
    stops: &[crate::extrude_face_snap::Stop],
    decimals: u8,
    value: &mut String,
    ink: [Color32; 2],
) -> Option<(Pos2, Option<crate::extrude_face_snap::Stop>, bool)> {
    let ArrowLine { base, bs, n, l, signed, clear_px, keep_clear, look, max, head_on_value, give_way, base_dot, rests, wall, by_travel } = line;
    let scale = arrow_scale(ui.ctx());
    let mut stopped = None;
    // By travel: what the drag under way does, or what one from here would. From the value's
    // point, or from the base while that point is behind the viewer.
    let travel = if by_travel {
        let held = HeldArrow::get(ui, id).map(|h| h.drag);
        Some(held.or_else(|| axis_drag(proj, base + n * l, n)).or_else(|| axis_drag(proj, base, n))?)
    } else {
        None
    };
    // The shortest arrow, longer when the arrows are drawn larger, so that its head fits on it.
    let shortest = ARROW_SHORTEST * scale + clear_px;
    let mut min = px_length(proj, half_height, shortest);
    // Seen at a slant the shortest arrow is shorter on screen, and its head would cover what it is
    // to keep clear: it is drawn as long as it would be seen square on, or not at all end on.
    if keep_clear {
        let seen = f64::from((proj.to_screen(base + n * min)? - bs).length() / shortest);
        if seen < 0.05 {
            return None;
        }
        min /= seen.min(1.0);
    }
    let share = wall.map_or(1.0, |w| w.share);
    // The arrow's tail and head on screen for a value.
    let ends = |length: f64| {
        if travel.is_some_and(|drag| drag.facing()) {
            return Some(FACING_SPAN.map(|along| bs + crate::gizmo::HEAD_ON * (along * scale)).into());
        }
        if wall.is_some_and(|w| !w.runs) {
            let tail = base + n * (length * share);
            return Some((proj.to_screen(tail)?, proj.to_screen(tail + n * min)?));
        }
        let (tail, head) = arrow_ends(base, n, length, min, head_on_value);
        let tail = if head_on_value && length.abs() < min { proj.to_screen(tail)? } else { bs };
        Some((tail, proj.to_screen(head)?))
    };
    let (mut tail, mut ts) = ends(l)?;
    // Where the drawn arrow starts: the tail, or past the cleared marker at the base.
    let start = |tail: Pos2, ts: Pos2| arrow_start(tail, ts, clear_px);
    // Where the larger reach would take a press from a handle under the pointer, it is the usual one.
    let usual = crate::motion::Reach::Arrow { from: start(tail, ts), to: ts, stem: ARROW_STEM_REACH, tip: ARROW_TIP * 0.5 };
    let taken_at = crate::motion::reach_scale(ui.ctx(), id, usual, scale);
    let reach = ARROW_STEM_REACH * taken_at;
    let at_tip = arrow_tip_area(ts, taken_at);
    // Over the stem, the arrow answers where the pointer is. A placement handle the arrow crosses
    // (the turn ring's grip) keeps the pointer: the arrow then answers nowhere.
    let hover = ui.input(|i| i.pointer.hover_pos());
    // A shorter arrow along this one (its tip on this arrow's line, so the same way) keeps its line
    // and head, unless this one is being dragged.
    let other = give_way.filter(|(from, to)| {
        (*to - *from).length() < (ts - tail).length() && to_segment(*to, tail, ts) <= ARROW_STEM_REACH && !ui.ctx().is_being_dragged(id)
    });
    // Past this arrow's usual reach, another's larger one has the press only where it is as near.
    let shared = |p: Pos2, away: f32| !usual.contains(p) && away <= to_segment(p, start(tail, ts), ts);
    let on_other = |p: Pos2| {
        other.is_some_and(|(from, to)| {
            let away = to_segment(p, from, to);
            let taken = |scale: f32| arrow_tip_area(to, scale).contains(p) || away <= ARROW_STEM_REACH * scale;
            taken(1.0) || (shared(p, away) && taken(scale))
        })
    };
    let on_dot =
        |p: Pos2| base_dot && (base_dot_area(bs, 1.0).contains(p) || (shared(p, to_segment(p, bs, bs)) && base_dot_area(bs, scale).contains(p)));
    let on_handle = hover.is_some_and(|p| crate::place_gizmo::drawn_at(p) || on_other(p) || on_dot(p));
    let on_stem = hover.filter(|p| !on_handle && !at_tip.contains(*p) && to_segment(*p, start(tail, ts), ts) <= reach);
    let area =
        if on_handle { egui::Rect::NOTHING } else { on_stem.map_or(at_tip, |p| egui::Rect::from_center_size(p, egui::Vec2::splat(2.0 * reach))) };
    let press_on_stem = ui
        .input(|i| i.pointer.press_origin())
        .is_some_and(|p| !crate::place_gizmo::drawn_at(p) && !on_dot(p) && !at_tip.contains(p) && to_segment(p, start(tail, ts), ts) <= reach);
    // Taken presses are the primary button's; what egui reads back for them is filtered again.
    let r = crate::motion::primary_only(take_press(ui, crate::motion::handle(ui, area, id, egui::Sense::DRAG), on_stem.is_some() && press_on_stem));
    let double = r.contains_pointer() && ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
    // How far along the arrow the press was short of its end: the drag keeps that gap.
    let grab = id.with("stem grab");
    let moved = id.with("stem moved");
    if r.drag_started() {
        let press = ui.input(|i| i.pointer.press_origin()).or(r.interact_pointer_pos());
        if let Some((drag, from)) = travel.zip(press) {
            HeldArrow { drag, origin: from, from, gain: 1.0, value: l, text: value.clone() }.hold(ui, id);
        }
        let gap =
            press.filter(|p| !by_travel && (wall.is_some() || !at_tip.contains(*p))).and_then(|p| along(proj, p, base, n)).map(|v| v / share - l);
        ui.data_mut(|d| {
            d.insert_temp(moved, false);
            if let Some(g) = gap.filter(|g| g.is_finite()) {
                d.insert_temp(grab, g);
            } else {
                d.remove::<f64>(grab);
            }
        });
    }
    let pressed = by_travel.then(|| HeldArrow::get(ui, id)).flatten();
    // A pull Esc took back stays the arrow's until the button comes up, so the press does nothing
    // else either.
    if rests && r.dragged() {
        crate::tool_modifiers::set_manipulator_dragging(true);
    }
    if r.dragged()
        && !rests
        && let Some(p) = r.interact_pointer_pos()
        && (ui.input(|i| i.pointer.press_origin() != Some(p) && (wall.is_none() || i.pointer.is_decidedly_dragging()))
            || ui.data(|d| d.get_temp::<bool>(moved)).unwrap_or(false))
        && let Some(v) = if by_travel { pressed.as_ref().and_then(|h| h.at(p)) } else { along(proj, p, base, n) }
    {
        ui.data_mut(|d| d.insert_temp(moved, true));
        crate::tool_modifiers::set_manipulator_dragging(true);
        let v = v / share - ui.data(|d| d.get_temp::<f64>(grab)).unwrap_or(0.0);
        let free = crate::tool_modifiers::manipulator_free();
        // A wall that goes further than its value (a coil's top, by its pitch) snaps as finely.
        let step = snap_step(half_height / share.abs().max(1.0), grid_ctx);
        stopped = if free { None } else { crate::extrude_face_snap::nearest(proj, base, n, v, stops).cloned() };
        let start = pressed.as_ref().filter(|h| stopped.is_none() && h.back_at_start(v, (!free).then_some(step)));
        let mut v = match (start, &stopped) {
            (Some(h), _) => h.value,
            (None, Some(stop)) => stop.distance,
            (None, None) if free => v,
            (None, None) => (v / step).round() * step,
        };
        let least = if free { 1e-3 } else { step };
        let mut held = false;
        if let Some(wall) = wall {
            (v, held) = wall.range.hold(v, least);
        } else if !signed {
            v = v.max(least);
        }
        // A blend's size stops at the largest that fits, exactly: a pointer far past it (off the
        // window) would otherwise ask for a radius of metres (#18722).
        let capped = max.filter(|m| m.is_finite() && *m > 0.0 && v > *m);
        if let Some(m) = capped {
            v = m;
        }
        // A stop on a face keeps its exact depth, not a rounded one.
        *value = match start {
            Some(h) => h.text.clone(),
            None if free || held || stopped.is_some() || capped.is_some() => format_len(doc, v),
            None => format_len_drag(doc, v, step, decimals),
        };
        (tail, ts) = ends(v)?;
    }
    // Paint the value just read from this frame's pointer, including the value box anchor.
    // Using the old distance here made both trail the drag by another frame.
    let handle = if let Some(wall) = wall {
        wall.handle
    } else if id == egui::Id::unique("sc_manipulator") {
        "arrow"
    } else if id == egui::Id::unique("sc_manipulator_extent") {
        "arrow_extent"
    } else if id == egui::Id::unique("sc_manipulator2_extent") {
        "arrow2_extent"
    } else {
        "arrow2"
    };
    crate::scenario::publish_handle(handle, ts);
    let hot = r.hovered() || r.dragged();
    // Its own colour at rest and while hovered or dragged; a chamfer's arrow being edited is
    // wider and the other one faded.
    let [rest, hot_ink] = ink;
    let (col, width) = match look {
        _ if hot => (hot_ink, 2.0),
        ArrowLook::Plain => (rest, 2.0),
        ArrowLook::Active => (hot_ink, 3.5),
        ArrowLook::Dimmed => (rest.gamma_multiply(0.4), 2.0),
    };
    arrow_wide(painter, start(tail, ts), ts, col, width);
    if hot {
        painter.circle_stroke(ts, ARROW_HOT_RING * scale, Stroke::new(1.5, col));
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    Some((ts, stopped, double))
}

/// A fillet's radius spline on each of its edges (a spline fillet, or the splines a taper gave
/// them): the radius curve drawn into the body from the edge, and a handle per control radius at
/// its Greville position, that far from the edge. Dragging a handle sets its control radius
/// (snapped unless Alt/Ctrl); double-clicking the curve adds a control radius there without
/// changing it, double-clicking a handle between the ends removes it. A spline fillet's edges
/// share one spline, so every edge's handles edit it. A taper's handles show on a single edge
/// only: the first edit makes the fillet a spline fillet starting from that edge's taper, which
/// would put the same radius on every other edge. Whether the handles are shown.
fn radius_spline_handles(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    handles: &mut Vec<egui::Rect>,
) -> bool {
    use serde_json::{Value, json};
    use solidcraft_engine::doc::kernel::RadiusSpline;
    enum Edit {
        /// Control index, radius mm, free (Alt) drag, snap step used when not free.
        Set(usize, f64, bool, f64),
        Insert(f64),
        Remove(usize),
    }
    let t = Tokens::get();
    let Kind::Fillet { chamfer: false, .. } = d.kind else { return false };
    let st = crate::open_meshing::session_world(&app.session);
    let picks: &[Sel] = d.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
    let edge_of = |body: &str, index: usize| -> Option<(std::sync::Arc<Mesh>, usize, Vec3, Vec3)> {
        let m = st.body(body)?.mesh();
        let (a, b) = m.edges.get(index).and_then(|e| Some((*e.first()?, *e.last()?)))?;
        Some((m, index, a, b))
    };
    let mut edges: Vec<(std::sync::Arc<Mesh>, usize, Vec3, Vec3)> = picks
        .iter()
        .filter_map(|x| match x {
            Sel::Edge { body, index, .. } => edge_of(body, *index),
            _ => None,
        })
        .collect();
    // A spline fillet on faces alone: the edges they round, the first face's first one holding
    // the start (as the dialog sends it), so its curve and handles show where it starts and Swap
    // Ends moves them (#34073).
    if edges.is_empty() && d.extra.get("type").and_then(Value::as_str) == Some("spline") {
        for x in picks {
            if let Sel::Face { body, index, .. } = x
                && let Some(b) = st.body(body)
            {
                edges.extend(crate::dialogs::face_round_edges(b, *index).into_iter().filter_map(|e| edge_of(body, e)));
            }
        }
    }
    let Some(&(_, _, a0, b0)) = edges.first() else { return false };
    let eval = |e: &str| crate::length_input::eval(&app.session.doc, e, ValueKind::Length).ok().filter(|v| v.is_finite());
    let style = d.extra.get("type").and_then(Value::as_str).unwrap_or("constant").to_string();
    // Each edge's spline with the end its positions start from; the spline the handles edit,
    // whether it starts at the first edge's far end, and whether it is still the taper's.
    let (laws, base, swap, taper): (Vec<Option<(RadiusSpline, Vec3)>>, Option<RadiusSpline>, bool, bool) = if style == "spline" {
        let Kind::Fillet { radius, .. } = &d.kind else { return false };
        let knots: Vec<f64> = d.extra.get("knots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_f64).collect();
        let exprs: Vec<String> =
            d.extra.get("radii").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        let Some(radii) = std::iter::once(radius.as_str()).chain(exprs.iter().map(String::as_str)).map(eval).collect::<Option<Vec<f64>>>() else {
            return false;
        };
        let spline = solidcraft_engine::doc::FilletStyle::spline(&knots, radii);
        let swap = d.extra.get("swap_ends").and_then(Value::as_bool).unwrap_or(false);
        // Where the command starts it: an edited fillet's saved start at neither end too (#34073).
        let start = crate::dialogs::fillet_start(d, Some((a0, b0))).unwrap_or(a0);
        // Each edge runs from its end nearest the start, as the fillet builds it.
        let laws = edges.iter().map(|(_, _, a, b)| Some((spline.clone(), if start.dist(*a) <= start.dist(*b) { *a } else { *b }))).collect();
        (laws, Some(spline), swap, false)
    } else if style == "constant" && d.extra.get("fit").and_then(Value::as_str) == Some("taper") {
        // The taper of an edge: its point lies on the edge's chord. An edge that fits has none.
        let on_edge = |a: Vec3, b: Vec3, p: Vec3| {
            let ab = b - a;
            let s = ((p - a).dot(ab) / ab.dot(ab).max(1e-300)).clamp(0.0, 1.0);
            (a + ab * s).dist(p) <= 1e-6 * (1.0 + ab.len())
        };
        let laws: Vec<Option<(RadiusSpline, Vec3)>> = edges
            .iter()
            .map(|(_, _, a, b)| app.preview.tapered.iter().find(|(p, _)| on_edge(*a, *b, *p)).map(|(_, tp)| (tp.spline.clone(), tp.start)))
            .collect();
        let base = laws.first().cloned().flatten().filter(|_| edges.len() == 1);
        let swap = base.as_ref().is_some_and(|(_, s)| s.dist(b0) < s.dist(a0));
        (laws, base.map(|(l, _)| l), swap, true)
    } else {
        return false;
    };
    // Each drawn edge: its spline, the ends its positions run between, the direction into the
    // body, and the curve on screen with its positions.
    struct Drawn<'a> {
        spline: &'a RadiusSpline,
        start: Vec3,
        other: Vec3,
        n: Vec3,
        curve: Vec<(f64, Pos2)>,
    }
    let drawn: Vec<Drawn> = edges
        .iter()
        .zip(&laws)
        .filter_map(|((mesh, index, a, b), law)| {
            let (spline, start) = law.as_ref()?;
            let other = if start.dist(*a) <= start.dist(*b) { *b } else { *a };
            let mid = *start + (other - *start) * 0.5;
            // Between the two faces, the way this edge's radius grows: into the body on an outside
            // edge, into the corner on an inside one (the edge is straight between planar faces).
            let n = blend_grow_dir(mesh, *index, mid)?;
            let curve = (0..=48)
                .filter_map(|k| {
                    let u = f64::from(k) / 48.0;
                    Some((u, proj.to_screen(*start + (other - *start) * u + n * spline.eval(u))?))
                })
                .collect();
            Some(Drawn { spline, start: *start, other, n, curve })
        })
        .collect();
    for e in &drawn {
        painter.add(egui::Shape::line(e.curve.iter().map(|c| c.1).collect(), Stroke::new(1.5, t.manipulator)));
    }
    let Some(base) = base.filter(|_| !drawn.is_empty()) else { return false };
    let decimals = app.preferences.length_decimals;
    let mut edit = None;
    // Double-clicking the curve adds a control radius at the nearest position along it. Under
    // the handles, which are registered after it and so take the pointer first.
    let near = ui.input(|i| i.pointer.hover_pos()).and_then(|p| {
        drawn
            .iter()
            .flat_map(|e| e.curve.windows(2))
            .map(|w| {
                let ((u0, p0), (u1, p1)) = (w[0], w[1]);
                let seg = p1 - p0;
                let s = ((p - p0).dot(seg) / seg.length_sq().max(1e-6)).clamp(0.0, 1.0);
                (p0.lerp(p1, s).distance(p), u0 + (u1 - u0) * f64::from(s))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .filter(|(dist, _)| *dist < 6.0)
            .map(|(_, u)| (p, u))
    });
    if let Some((p, u)) = near {
        crate::scenario::publish_handle("fillet_curve", p);
        if crate::motion::over_views(ui, egui::Rect::from_center_size(p, vec2(12.0, 12.0)), egui::Id::unique("sc_fillet_curve"), egui::Sense::click())
            .double_clicked()
        {
            edit = Some(Edit::Insert(u));
        }
    }
    let half_height = app.cam.half_height();
    let grid_ctx = grid_draw_context(app, proj);
    let last = base.radii.len().saturating_sub(1);
    for (i, e) in drawn.iter().enumerate() {
        let at = |u: f64| e.start + (e.other - e.start) * u;
        let g = e.spline.greville();
        let tips: Vec<Option<Pos2>> = g.iter().zip(&e.spline.radii).map(|(u, r)| proj.to_screen(at(*u) + e.n * *r)).collect();
        painter.extend(crate::ui_kit::dashed_line(
            &tips.iter().flatten().copied().collect::<Vec<_>>(),
            painter.clip_rect(),
            Stroke::new(1.0, t.manipulator),
            4.0,
            3.0,
        ));
        for (k, (u, ts)) in g.iter().zip(&tips).enumerate() {
            let Some(ts) = *ts else { continue };
            crate::scenario::publish_handle(&if i == 0 { format!("fillet_r{k}") } else { format!("fillet_e{i}_r{k}") }, ts);
            let r = crate::motion::handle(
                ui,
                egui::Rect::from_center_size(ts, vec2(16.0, 16.0)),
                egui::Id::unique(("sc_fillet_r", i, k)),
                egui::Sense::click_and_drag(),
            );
            handles.push(r.rect);
            let hot = r.hovered() || r.dragged();
            let col = if hot { t.accent } else { t.manipulator };
            if let Some(fs) = proj.to_screen(at(*u)) {
                painter.line_segment([fs, ts], Stroke::new(1.0, col));
            }
            painter.circle(ts, if hot { 6.5 } else { 5.0 }, t.overlay, Stroke::new(2.0, col));
            if hot {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            if r.double_clicked() {
                edit = Some(Edit::Remove(k));
            } else if r.dragged()
                && let Some(p) = r.interact_pointer_pos()
                && let Some(v) = along(proj, p, at(*u), e.n)
            {
                crate::tool_modifiers::set_manipulator_dragging(true);
                let free = crate::tool_modifiers::manipulator_free();
                let step = snap_step(half_height, grid_ctx);
                let v = if free { v } else { (v / step).round() * step };
                // Zero only at an end, where the round closes to a point.
                let floor = if k == 0 || k == last {
                    0.0
                } else if free {
                    1e-3
                } else {
                    step
                };
                edit = Some(Edit::Set(k, v.max(floor), free, step));
            }
        }
    }
    // A dragged radius on a spline fillet changes its own expression; anything else writes the
    // whole spline (inserting or removing a knot moves its neighbours too).
    let whole = match edit {
        Some(Edit::Set(k, v, free, step)) if !taper => {
            let text = if free { format_len(&app.session.doc, v) } else { format_len_drag(&app.session.doc, v, step, decimals) };
            if k == 0 {
                if let Kind::Fillet { radius, .. } = &mut d.kind {
                    *radius = text;
                }
            } else if let Some(Value::Array(rs)) = d.extra.get_mut("radii")
                && let Some(slot) = rs.get_mut(k - 1)
            {
                *slot = json!(text);
            }
            None
        }
        Some(Edit::Set(k, v, ..)) => {
            let mut law = base.clone();
            if let Some(r) = law.radii.get_mut(k) {
                *r = v;
            }
            Some(law)
        }
        Some(Edit::Insert(u)) => base.insert(u),
        Some(Edit::Remove(k)) => base.remove(k),
        None => None,
    };
    if let Some(law) = whole {
        d.extra.insert("type".into(), json!("spline"));
        d.extra.remove("fit");
        d.extra.insert("knots".into(), json!(law.knots));
        d.extra.insert("swap_ends".into(), json!(swap));
        d.extra.insert("radii".into(), json!(law.radii.iter().skip(1).map(|r| format_len(&app.session.doc, *r)).collect::<Vec<_>>()));
        if let Kind::Fillet { radius, .. } = &mut d.kind {
            *radius = format_len(&app.session.doc, law.radii.first().copied().unwrap_or(0.0));
        }
    }
    true
}

/// The labels a pair's measurement has: the distance's, then X, Y and Z's.
const PAIR_LABELS: usize = 4;
/// The most gap labels a spacing measurement has: one a gap, and a bolt circle of the most
/// items `inspect.measure` takes has as many gaps as items.
const GAP_LABELS: usize = 64;

/// The Measure labels in the view the user dragged away from the part (#8510): the distance's,
/// then X, Y and Z's, then each gap's of a spacing measurement (#10170). They last while the
/// measurement does; another one starts them over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeasureLabels {
    /// How far each of a pair's labels was dragged from its own place, in points.
    offset: [egui::Vec2; PAIR_LABELS],
    /// Where each was drawn in the last frame, so a press on one drags it instead of picking
    /// under it or navigating.
    drawn: [Option<egui::Rect>; PAIR_LABELS],
    /// The same for the gaps of a spacing measurement, as far as there are gaps: labels
    /// `PAIR_LABELS` and up.
    gap_offset: Vec<egui::Vec2>,
    gap_drawn: Vec<Option<egui::Rect>>,
    /// The dragged label's offset when the button went down (while it is held).
    grab: Option<egui::Vec2>,
    /// The offset the pointer is on in the panel (X, Y or Z as 0, 1, 2): the view then draws
    /// only that one of the three.
    pub(crate) hovered_axis: Option<usize>,
}

impl MeasureLabels {
    /// Whether `p` is on one of the labels drawn in the last frame.
    pub(crate) fn contains(&self, p: Pos2) -> bool {
        self.drawn.iter().chain(&self.gap_drawn).flatten().any(|r| r.contains(p))
    }

    /// How far label `i` was dragged (zero: in its own place).
    pub(crate) fn offset(&self, i: usize) -> egui::Vec2 {
        let offset = if i < PAIR_LABELS { self.offset.get(i) } else { self.gap_offset.get(i - PAIR_LABELS) };
        offset.copied().unwrap_or(egui::Vec2::ZERO)
    }

    /// Label `i`'s offset, to drag it; none past the last label a measurement can have.
    fn offset_mut(&mut self, i: usize) -> Option<&mut egui::Vec2> {
        if i < PAIR_LABELS {
            return self.offset.get_mut(i);
        }
        let gap = i - PAIR_LABELS;
        if gap < GAP_LABELS && self.gap_offset.len() <= gap {
            self.gap_offset.resize(gap + 1, egui::Vec2::ZERO);
        }
        self.gap_offset.get_mut(gap)
    }

    /// Label `i` was drawn at `rect` in this frame.
    fn set_drawn(&mut self, i: usize, rect: egui::Rect) {
        if i < PAIR_LABELS {
            if let Some(drawn) = self.drawn.get_mut(i) {
                *drawn = Some(rect);
            }
        } else if i - PAIR_LABELS < GAP_LABELS {
            let gap = i - PAIR_LABELS;
            if self.gap_drawn.len() <= gap {
                self.gap_drawn.resize(gap + 1, None);
            }
            if let Some(drawn) = self.gap_drawn.get_mut(gap) {
                *drawn = Some(rect);
            }
        }
    }

    /// Nothing is drawn yet in this frame.
    fn start_frame(&mut self) {
        self.drawn = Default::default();
        self.gap_drawn.clear();
    }
}

/// Label `i`, drawn at `rect`, follows a drag of the pointer; a double-click puts it back.
fn drag_label(ui: &mut egui::Ui, labels: &mut MeasureLabels, i: usize, rect: egui::Rect) {
    labels.set_drawn(i, rect);
    let r = crate::motion::handle(ui, rect, egui::Id::unique(("sc_measure_label", i)), egui::Sense::click_and_drag());
    if r.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    let Some(now) = labels.offset_mut(i).map(|offset| *offset) else { return };
    let mut to_offset = None;
    if r.double_clicked() {
        to_offset = Some(egui::Vec2::ZERO);
    } else if r.dragged()
        && let (Some(from), Some(to)) = (ui.input(|i| i.pointer.press_origin()), r.interact_pointer_pos())
    {
        // Where it was at the press, plus how far the pointer went since: the label stays under
        // the pointer where it was grabbed.
        let start = *labels.grab.get_or_insert(now);
        let moved = start + (to - from);
        // Far enough to leave any view, finite whatever the pointer reports.
        if moved.is_finite() {
            to_offset = Some(moved.clamp(egui::Vec2::splat(-10_000.0), egui::Vec2::splat(10_000.0)));
        }
    }
    if let (Some(value), Some(offset)) = (to_offset, labels.offset_mut(i)) {
        *offset = value;
    }
}

/// `rect` moved by a dragged label's `offset`, kept inside the view so it can be dragged back.
fn moved_label(proj: &Proj, rect: egui::Rect, offset: egui::Vec2) -> egui::Rect {
    if offset == egui::Vec2::ZERO { rect } else { label_in_view(proj, rect.translate(offset)) }
}

/// The label `moved`, pushed back inside the view where it left it.
fn label_in_view(proj: &Proj, moved: egui::Rect) -> egui::Rect {
    let bounds = proj.rect.shrink(4.0);
    let min = egui::pos2(
        moved.left().clamp(bounds.left(), (bounds.right() - moved.width()).max(bounds.left())),
        moved.top().clamp(bounds.top(), (bounds.bottom() - moved.height()).max(bounds.top())),
    );
    egui::Rect::from_min_size(min, moved.size())
}

/// The measured distance: a line between the ends of the shown measure (the centres for
/// centre to centre, the closest or farthest points) with its length. A single circle's chosen
/// size is drawn the same way (#37719): its diameter across it, its radius from the centre to the
/// rim, the label past the rim. The labels can be dragged away from the part; a moved one keeps a
/// leader to what it measures.
fn measure_line(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    r: &serde_json::Value,
    show: Option<crate::dialogs::Shown>,
    labels: &mut MeasureLabels,
    dual: bool,
) {
    let t = Tokens::get();
    if let Some(sp) = r.get("spacing").filter(|sp| sp.is_object()) {
        measure_spacing(app, ui, painter, proj, sp, labels, dual);
        return;
    }
    let circle = crate::dialogs::shown_circle(r, show);
    let Some((which, d, a, b)) = circle.or_else(|| crate::dialogs::shown_distance(r, show)) else { return };
    if !a.is_finite() || !b.is_finite() || !d.is_finite() {
        return;
    }
    let (Some(sa), Some(sb)) = (proj.to_screen(a), proj.to_screen(b)) else { return };
    if !sa.is_finite() || !sb.is_finite() {
        return;
    }
    painter.line_segment([sa, sb], Stroke::new(2.0, t.manipulator));
    for s in [sa, sb] {
        measure_end(painter, s);
    }
    let sign = match which {
        Shown::Diameter => DIAMETER_SIGN,
        Shown::Radius => "R",
        Shown::Centre | Shown::Min | Shown::Max => "",
    };
    let galley = painter.layout_no_wrap(
        format!("{sign}{}", crate::prefs::show_measure(app, d, 1, dual)),
        egui::FontId::proportional(solidcraft_theme::Tokens::get().font_label),
        t.text,
    );
    let size = galley.size() + vec2(10.0, 6.0);
    let along = sb - sa;
    // Where the label belongs, and its own place there: beside the middle of a distance, past the
    // rim of a circle, which stays clear.
    let (at, beside) = if circle.is_some() {
        let out = vec2(along.x.signum(), along.y.signum());
        (sb, egui::Rect::from_center_size(sb + out * (size * 0.5 + vec2(6.0, 6.0)), size))
    } else {
        let mid = sa + along * 0.5;
        (mid, egui::Rect::from_min_size(mid + vec2(10.0, -14.0), size))
    };
    // Close up, a circle's rim can be near the view's edge or past it: its label stays in the view,
    // and is dragged from where it shows.
    let own = if circle.is_some() { label_in_view(proj, beside) } else { beside };
    let rect = moved_label(proj, own, labels.offset(0));
    if circle.is_none() {
        pick_numbers(painter, sa, sb, rect);
    }
    crate::scenario::publish_target("measure:label", rect);
    if circle.is_none() && app.preferences.measure_axis_distances {
        measure_components(app, ui, painter, proj, a, b, rect, labels, dual);
    }
    if rect != beside {
        painter.line_segment([at, rect.clamp(at)], Stroke::new(1.0, t.manipulator));
    }
    painter.rect(rect, t.radius_sm.saturating_sub(1), t.overlay, t.control_border_stroke(t.border), egui::StrokeKind::Inside);
    painter.galley(rect.min + vec2(5.0, 3.0), galley, t.text);
    drag_label(ui, labels, 0, rect);
}

/// The dot at an end of a measured line, and on the edge under a fillet's or chamfer's arrow.
fn measure_end(painter: &egui::Painter, at: Pos2) {
    painter.circle(at, 3.5, Tokens::get().manipulator, Stroke::new(1.0, Color32::WHITE));
}

/// The spacing of three or more round items (#10170): a line between each neighbouring pair of
/// centres with the gap's length (a gap that differs from the pitch in the warning colour), and
/// each centre numbered as the panel lists the items. A gap's label can be dragged away, as a
/// distance's can.
fn measure_spacing(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    sp: &serde_json::Value,
    labels: &mut MeasureLabels,
    dual: bool,
) {
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_label);
    let order: Vec<u64> = sp["order"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_u64).collect();
    let odd = |g: usize| sp["odd_gaps"].as_array().is_some_and(|o| o.iter().any(|v| v.as_u64() == Some(g as u64)));
    let gaps = sp["gaps"].as_array().into_iter().flatten().zip(sp["gap_points"].as_array().into_iter().flatten());
    for (g, (gap, ends)) in gaps.enumerate().take(GAP_LABELS) {
        let (Some(d), Some(a), Some(b)) = (gap.as_f64(), crate::dialogs::vec3_of(&ends[0]), crate::dialogs::vec3_of(&ends[1])) else { continue };
        let (Some(sa), Some(sb)) = (proj.to_screen(a), proj.to_screen(b)) else { continue };
        if !d.is_finite() || !sa.is_finite() || !sb.is_finite() {
            continue;
        }
        let colour = if odd(g) { t.warning } else { t.manipulator };
        painter.line_segment([sa, sb], Stroke::new(2.0, colour));
        for s in [sa, sb] {
            measure_end(painter, s);
        }
        // The first centre of each gap takes its item's number; a row's last centre, which
        // starts no gap, takes its own below.
        let number = |k: usize, at: Pos2| {
            let Some(n) = order.get(k).map(|i| (i + 1).to_string()) else { return };
            let rect = crate::icons::markers::pick_number(painter, &t, at + vec2(0.0, 16.0), &n);
            crate::scenario::publish_target(&format!("measure:item:{n}"), rect);
        };
        number(g, sa);
        if g + 1 == order.len().saturating_sub(1) && sp["pattern"].as_str() != Some("circle") {
            number(g + 1, sb);
        }
        let mid = sa + (sb - sa) * 0.5;
        let galley = painter.layout_no_wrap(crate::prefs::show_measure(app, d, 1, dual), font.clone(), t.text);
        let own = egui::Rect::from_center_size(mid + vec2(0.0, -16.0), galley.size() + vec2(10.0, 6.0));
        let rect = moved_label(proj, own, labels.offset(PAIR_LABELS + g));
        crate::scenario::publish_target(&format!("measure:gap:{}", g + 1), rect);
        if rect != own {
            painter.line_segment([mid, rect.clamp(mid)], Stroke::new(1.0, colour));
        }
        painter.rect(
            rect,
            t.radius_sm.saturating_sub(1),
            t.overlay,
            t.control_border_stroke(if odd(g) { t.warning } else { t.border }),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.min + vec2(5.0, 3.0), galley, t.text);
        drag_label(ui, labels, PAIR_LABELS + g, rect);
    }
}

/// "1" and "2" beside the measured line's ends (#6020), as the panel lists the picks: each just
/// past its end, away from the line and from the distance `label`.
fn pick_numbers(painter: &egui::Painter, sa: Pos2, sb: Pos2, label: egui::Rect) {
    let t = Tokens::get();
    let galleys = ["1", "2"].map(|n| painter.layout_no_wrap(n.to_string(), egui::FontId::proportional(t.font_label), t.text));
    let size = galleys.iter().map(|g| g.size()).fold(egui::Vec2::ZERO, |a, b| a.max(b)) + vec2(8.0, 4.0);
    let rects = pick_number_rects(sa, sb, size, label);
    for ((n, galley), rect) in ["1", "2"].into_iter().zip(galleys).zip(rects) {
        painter.rect(rect, t.radius_sm.saturating_sub(1), t.overlay, Stroke::new(1.0, t.manipulator), egui::StrokeKind::Inside);
        painter.galley(rect.center() - galley.size() * 0.5, galley, t.text);
        crate::scenario::publish_target(&format!("measure:item:{n}"), rect);
    }
}

/// Where "1" and "2" go, each `size` (text and padding): just past its end of the line, away
/// from it. Where that would cover the distance `label` or the other number (ends on one spot or
/// a few pixels apart, as two faces measured at their shared corner, #11833), the first free spot
/// around its end instead, so the two never hide each other.
fn pick_number_rects(sa: Pos2, sb: Pos2, size: egui::Vec2, label: egui::Rect) -> [egui::Rect; 2] {
    let side = size.x.max(size.y);
    let reach = side * 0.5 + 8.0;
    let along = (sb - sa).normalized();
    // Ends on one spot (or one behind the other): side by side above it.
    let (out_a, out_b) = if along.is_finite() && along.length_sq() > 0.5 { (-along, along) } else { (vec2(-0.7, -0.7), vec2(0.7, -0.7)) };
    // Below, left, then the other ways round; the distance label sits up and to the right.
    let around =
        [vec2(0.0, 1.0), vec2(-1.0, 0.0), vec2(-0.7, 0.7), vec2(0.0, -1.0), vec2(-0.7, -0.7), vec2(1.0, 0.0), vec2(0.7, 0.7), vec2(0.7, -0.7)];
    let place = |at: Pos2, out: egui::Vec2, taken: Option<egui::Rect>| {
        let towards = |d: egui::Vec2| egui::Rect::from_center_size(at + d * reach, vec2(side, size.y));
        let first = towards(out);
        std::iter::once(first)
            .chain(around.iter().map(|d| towards(*d)))
            .chain(around.iter().map(|d| towards(*d * 2.0)))
            .find(|r| !r.intersects(label) && taken.is_none_or(|t| !r.intersects(t)))
            .unwrap_or(first)
    };
    let a = place(sa, out_a, None);
    let b = place(sb, out_b, Some(a));
    [a, b]
}

/// A world-axis-aligned chain between the same two measured points. Zero-length and
/// view-aligned legs still get a label; labels move apart when their projections coincide, and
/// the user can drag each away (`labels` 1 to 3).
#[allow(clippy::too_many_arguments)]
fn measure_components(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    a: Vec3,
    b: Vec3,
    total: egui::Rect,
    labels: &mut MeasureLabels,
    dual: bool,
) {
    let t = Tokens::get();
    let x = Vec3::new(b.x, a.y, a.z);
    let y = Vec3::new(b.x, b.y, a.z);
    let mut occupied = vec![total];
    for (i, (axis, start, end, color)) in [("x", a, x, t.axis_x), ("y", x, y, t.axis_y), ("z", y, b, t.axis_z)].into_iter().enumerate() {
        let color = color.lerp_to_gamma(t.text, 0.25);
        let distance = start.dist(end);
        if !distance.is_finite() {
            continue;
        }
        // Another offset is hovered in the panel: this one keeps its place but is not drawn.
        let shown = labels.hovered_axis.is_none_or(|hovered| hovered == i);
        let screen =
            proj.to_screen(start).zip(proj.to_screen(end)).filter(|(sa, sb)| sa.is_finite() && sb.is_finite() && (*sb - *sa).length_sq().is_finite());
        let (at, offset) = if let Some((sa, sb)) = screen {
            let leg = sb - sa;
            if leg.length_sq() > 1.0 {
                let normal = vec2(-leg.y, leg.x).normalized();
                if shown {
                    painter.extend(crate::ui_kit::dashed_line(&[sa, sb], painter.clip_rect(), Stroke::new(1.5, color), 5.0, 3.0));
                    for p in [sa, sb] {
                        painter.line_segment([p - normal * 3.0, p + normal * 3.0], Stroke::new(1.0, color));
                    }
                }
                (sa + leg * 0.5, normal * 20.0)
            } else {
                (sa, vec2(20.0, 20.0))
            }
        } else {
            (total.center(), vec2(20.0, 20.0))
        };
        let text = format!("{}: {}", axis.to_uppercase(), crate::prefs::show_measure(app, distance, 1, dual));
        let galley = painter.layout_no_wrap(text, egui::FontId::proportional(solidcraft_theme::Tokens::get().font_label), t.text);
        let size = galley.size() + vec2(10.0, 6.0);
        let bounds = proj.rect.shrink(4.0);
        let clamp = |rect: egui::Rect| {
            egui::Rect::from_min_size(
                egui::pos2(
                    rect.left().clamp(bounds.left(), (bounds.right() - size.x).max(bounds.left())),
                    rect.top().clamp(bounds.top(), (bounds.bottom() - size.y).max(bounds.top())),
                ),
                size,
            )
        };
        let preferred = clamp(egui::Rect::from_center_size(at + offset, size));
        let mut rect = preferred;
        // Four labels at most. Search both sides of the anchor, including at viewport edges.
        'place: for row in 0..12 {
            for side in [1.0, -1.0] {
                let candidate = clamp(preferred.translate(vec2(0.0, side * row as f32 * (size.y + 4.0))));
                if occupied.iter().all(|other| !other.expand(3.0).intersects(candidate)) {
                    rect = candidate;
                    break 'place;
                }
            }
        }
        let rect = moved_label(proj, rect, labels.offset(i + 1));
        occupied.push(rect);
        if !shown {
            continue;
        }
        painter.line_segment([at, rect.center()], Stroke::new(0.8, color));
        painter.rect(rect, t.radius_sm.saturating_sub(1), t.overlay, Stroke::new(1.0, color), egui::StrokeKind::Inside);
        painter.galley(rect.min + vec2(5.0, 3.0), galley, t.text);
        let handle = format!("measure:label:{axis}");
        crate::scenario::publish_target(&handle, rect);
        drag_label(ui, labels, i + 1, rect);
    }
}

/// The tapers (degrees, least and most) a drag of the taper handle may reach for profiles of
/// `radii` ([`taper_radii`]) extruded `height` (#1602): going in, the sides close the material
/// where they have moved its inradius; going out, they close the smallest hole. Each stops just
/// short, so the drag ends at the largest taper that builds instead of one that fails. A typed
/// angle is not limited.
pub(crate) fn taper_limits((inward, outward): (f64, f64), height: f64) -> (f64, f64) {
    const MAX: f64 = 89.0;
    if !(height > 1e-9) {
        return (-MAX, MAX);
    }
    let at = |r: f64| (0.99 * r / height).det_atan().to_degrees().min(MAX);
    (if inward.is_finite() { -at(inward) } else { -MAX }, if outward.is_finite() { at(outward) } else { MAX })
}

/// The smallest inradius of `regions` and of their holes (infinite for none), which
/// [`taper_limits`] turns into angles. A grid search over every side of every loop, so the
/// extrude window keeps it while its profiles stay the same ([`taper_radii_kept`]).
pub(crate) fn taper_radii(regions: &[&cad_values::Region2]) -> (f64, f64) {
    #[cfg(test)]
    TAPER_RADII_WORKED_OUT.with(|n| n.set(n.get() + 1));
    let inward = regions.iter().map(|r| r.inradius(1e-3)).fold(f64::INFINITY, f64::min);
    let outward = regions.iter().flat_map(|r| &r.holes).map(|h| h.inradius(1e-3)).fold(f64::INFINITY, f64::min);
    (inward, outward)
}

/// [`taper_radii`] of `regions`, worked out again only when they differ from the ones `kept`
/// holds: the extrude window draws its taper handle every frame, and only the height changes.
fn taper_radii_kept(kept: &mut Option<(Vec<cad_values::Region2>, (f64, f64))>, regions: &[&cad_values::Region2]) -> (f64, f64) {
    if let Some((was, radii)) = kept
        && was.len() == regions.len()
        && was.iter().zip(regions).all(|(a, b)| a == *b)
    {
        return *radii;
    }
    let radii = taper_radii(regions);
    *kept = Some((regions.iter().map(|r| (*r).clone()).collect(), radii));
    radii
}

#[cfg(test)]
thread_local! {
    static TAPER_RADII_WORKED_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How often the taper handle's radii were worked out on this thread.
#[cfg(test)]
pub(crate) fn taper_radii_worked_out() -> usize {
    TAPER_RADII_WORKED_OUT.with(std::cell::Cell::get)
}

/// The taper handle: a line from `foot` along the extrude (`span`) leaning by `angle` towards
/// `e`, with a ring at its end; dragging the ring sideways sets the angle (1° steps, Alt/Ctrl:
/// free), within `limits` ([`taper_limits`]).
#[allow(clippy::too_many_arguments)]
fn taper_handle(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    foot: Vec3,
    span: Vec3,
    e: Vec3,
    angle: f64,
    limits: (f64, f64),
    value: &mut String,
    handles: &mut Vec<egui::Rect>,
) -> bool {
    let t = Tokens::get();
    let l = span.len();
    let end = foot + span + e * (l * angle.det_tan().clamp(-10.0, 10.0));
    let (Some(fs), Some(es)) = (proj.to_screen(foot), proj.to_screen(end)) else { return false };
    let r = crate::motion::handle(ui, egui::Rect::from_center_size(es, vec2(16.0, 16.0)), egui::Id::unique("sc_taper"), egui::Sense::DRAG);
    handles.push(r.rect);
    crate::scenario::publish_handle("taper", es);
    let hot = r.hovered() || r.dragged();
    let col = if hot { t.accent } else { t.manipulator };
    painter.extend(crate::ui_kit::dashed_line(&[fs, es], painter.clip_rect(), Stroke::new(1.2, col), 5.0, 3.0));
    painter.circle(es, if hot { 6.5 } else { 5.0 }, t.overlay, Stroke::new(2.0, col));
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if r.dragged()
        && let Some(p) = r.interact_pointer_pos()
        && let Some(s) = along(proj, p, foot + span, e)
    {
        crate::tool_modifiers::set_manipulator_dragging(true);
        let mut deg = s.det_atan2(l).to_degrees();
        let (lo, hi) = limits;
        if crate::tool_modifiers::manipulator_free() {
            deg = deg.clamp(lo, hi);
        } else {
            // Whole degrees, rounded towards zero at a limit so they stay inside it.
            deg = deg.round().clamp(lo.ceil().min(0.0), hi.floor().max(0.0));
        }
        let txt = format!("{deg:.1}");
        *value = format!("{}°", txt.trim_end_matches('0').trim_end_matches('.'));
    }
    // A press by another button is the view's (its menu, the camera), not a grab.
    (r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())) || r.dragged()
}

/// Whether the extrude window opened as `opened` ([`Dialog::opened`]) shows Taper Angle in the
/// view's box: its taper handle was grabbed after its distance arrow (#31135).
fn taper_box_id(opened: u64) -> egui::Id {
    egui::Id::unique("sc_taper_in_box").with(opened)
}

/// The revolve axis (a point on it and its unit direction).
pub(crate) fn revolve_axis(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Vec3)> {
    if !matches!(d.kind, Kind::Revolve { .. }) {
        return None;
    }
    if let Some(selected) = d.inputs.get(1)?.items.first() {
        if let Sel::Axis { name, .. } = selected
            && matches!(name.as_str(), "x" | "y")
            && let Sel::Profile { sketch, .. } = d.inputs.first()?.items.first()?
        {
            let plane = profile_plane(app, *sketch)?;
            return Some((plane.origin, if name == "x" { plane.x } else { plane.y }));
        }
        // A revolve takes a construction axis the way its definition points it, before its
        // Reverse direction (#30164), as the model does: its handles turn the way the solid does.
        let feature = match selected {
            Sel::Axis { feature: Some(id), .. } => app.session.doc.feature(*id),
            Sel::Axis { name, .. } => app.session.doc.find_feature(name),
            _ => None,
        };
        let reversed = feature.is_some_and(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::ConstructionAxis { reverse: true, .. }));
        return crate::dialogs::axis_of(app, selected).map(|(o, dir)| if reversed { (o, -dir) } else { (o, dir) });
    }
    let Kind::Revolve { axis: Some(axis), .. } = &d.kind else { return None };
    let vector = |key: &str| -> Option<Vec3> {
        let p = axis.get(key)?.as_array()?;
        Some(Vec3::new(p.first()?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?))
    };
    Some((vector("origin")?, vector("dir")?.normalized()?))
}

/// Draw angular extents in the same clockwise sense as the modeled solid.
#[allow(clippy::too_many_arguments)]
fn draw_revolve(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    base: Vec3,
    bs: Pos2,
    axis: (Vec3, Vec3),
    focus: bool,
) {
    let to_mode = d.inputs.iter().any(|input| input.label == "To Object");
    let extent = revolve_display_extent(app, d, axis).unwrap_or(solidcraft_engine::doc::RevolveExtent {
        start: 0.0,
        sweep: f64::NAN,
        rotation_axis: axis.1,
        display_start: 0.0,
        curved_to: false,
    });
    let mut box_at = bs + vec2(16.0, -30.0);
    let mut handles = Vec::new();
    let angle_before = if let Kind::Revolve { angle, .. } = &d.kind { angle.clone() } else { String::new() };
    if !extent.curved_to && extent.sweep.is_finite() {
        let (origin, direction) = axis;
        let centre = origin + direction * (base - origin).dot(direction);
        let radius = (base - centre).len();
        if radius > 1e-9 {
            let e1 = (base - centre) / radius;
            let e2 = extent.rotation_axis.cross(e1);
            let handed = match revolve_convention(d) {
                solidcraft_engine::doc::RevolveConvention::LegacyAxisStart => -direction.dot(extent.rotation_axis),
                solidcraft_engine::doc::RevolveConvention::SketchNormal => 1.0,
            };
            let at = |angle: f64| centre + (e1 * angle.det_cos() + e2 * angle.det_sin()) * radius;
            let points: Vec<_> = (0..=48).filter_map(|i| proj.to_screen(at(extent.display_start + extent.sweep * i as f64 / 48.0))).collect();
            painter.add(egui::Shape::line(points, Stroke::new(2.0, Tokens::get().manipulator)));
            if let Some(end) = proj.to_screen(at(extent.display_start + extent.sweep)) {
                box_at = end + vec2(14.0, -12.0);
            }
            if !to_mode {
                let symmetric = !d.extra.contains_key("angle2") && d.extra.get("direction").and_then(serde_json::Value::as_str) == Some("symmetric");
                let other_angle = d
                    .extra
                    .get("angle2")
                    .and_then(|value| value.as_str())
                    .and_then(|value| crate::length_input::eval(&app.session.doc, value, ValueKind::Angle).ok())
                    .unwrap_or(0.0);
                let range = if extent.sweep < 0.0 { (-std::f64::consts::TAU, 0.0) } else { (0.0, std::f64::consts::TAU) };
                if let Kind::Revolve { angle, .. } = &mut d.kind {
                    let boundary = extent.display_start + extent.sweep;
                    if let Some(end) = rotation_handle(
                        ui,
                        painter,
                        proj,
                        centre,
                        e1,
                        e2,
                        direction,
                        radius,
                        boundary,
                        if symmetric { 1.0 / (1.0 - handed * 0.5) } else { 1.0 },
                        if symmetric { 0.0 } else { -other_angle * (1.0 - handed) },
                        (range.0 - other_angle, range.1 - other_angle),
                        "revolve",
                        crate::dialogs_move::Increments::Automatic,
                        angle,
                        size_arrows::first_inks(),
                    ) {
                        box_at = end + vec2(14.0, -12.0);
                        handles.push(egui::Rect::from_center_size(end, vec2(20.0, 20.0)));
                    }
                    if symmetric
                        && let Some(end) = rotation_handle(
                            ui,
                            painter,
                            proj,
                            centre,
                            e1,
                            e2,
                            direction,
                            radius,
                            extent.display_start,
                            -2.0 * handed,
                            0.0,
                            range,
                            "revolve2",
                            crate::dialogs_move::Increments::Automatic,
                            angle,
                            size_arrows::first_inks(),
                        )
                    {
                        handles.push(egui::Rect::from_center_size(end, vec2(20.0, 20.0)));
                    }
                }
                if let Some(other) = d.extra.get_mut("angle2") {
                    let mut value = other.as_str().map(str::to_owned).unwrap_or_else(|| other.to_string());
                    let before = value.clone();
                    let first_angle = extent.sweep - other_angle;
                    if let Some(end) = rotation_handle(
                        ui,
                        painter,
                        proj,
                        centre,
                        e1,
                        e2,
                        direction,
                        radius,
                        extent.display_start,
                        -handed,
                        0.0,
                        (range.0 - first_angle, range.1 - first_angle),
                        "revolve2",
                        crate::dialogs_move::Increments::Automatic,
                        &mut value,
                        size_arrows::first_inks(),
                    ) {
                        handles.push(egui::Rect::from_center_size(end, vec2(20.0, 20.0)));
                    }
                    if value != before {
                        *other = serde_json::Value::String(value);
                    }
                }
            }
        }
    }
    if to_mode {
        // This badge is read-only. Its placement follows the model and can overlap the
        // command dialog, whose buttons must keep receiving clicks.
        let area = Container::new(ui.ctx(), Surface::Canvas)
            .area(egui::Id::unique("sc_canvas_area"))
            .fixed_pos(box_at)
            .order(egui::Order::Background)
            .interactable(false);
        area.show(ui.ctx(), |ui| {
            let frame = Container::popup_frame(ui.style()).inner_margin(egui::Margin::symmetric(6, 3));
            Container::show_backing(ui, frame, |ui| {
                let text = if extent.curved_to {
                    "To surface".into()
                } else if extent.sweep.is_finite() {
                    format!("Sweep {:.1}°", extent.sweep.to_degrees())
                } else {
                    "Choose target".into()
                };
                ui.label(text)
                    .backing_on_hover_text(solidcraft_ui_text::tr_label("Determined by To Object. Choose Angle to edit the angular extent."));
            });
        });
    } else if let Kind::Revolve { angle, .. } = &mut d.kind {
        let dragging = *angle != angle_before;
        let place = BoxPlace { handle_obstacles: &handles, ..box_place(app, proj) };
        value_box(ui, "Angle", angle, box_at, focus || dragging, place);
    }
}

/// The half side of the square the preview draws for a new plane, in millimetres: the preview
/// draws the plane's own axes at ten times their length.
const PREVIEW_PLANE_HALF: f64 = 10.0;

/// What Plane at Angle turns about: the axis, and the circle its handle rides.
struct AngleTurn {
    /// The point on the axis the circle is centred on.
    centre: Vec3,
    /// The circle's own axes: where the handle stands at the angle 0, and a quarter turn on.
    e1: Vec3,
    e2: Vec3,
    /// The axis the plane turns about, as a unit vector.
    axis: Vec3,
    /// How far the handle stands from the axis.
    radius: f64,
    /// The angle the plane stands at now, in radians.
    angle: f64,
}

/// Plane at Angle's turn: the axis the plane turns about, and the circle its handle rides.
///
/// The base plane and the axis are read as the command reads them: the base is an origin
/// plane or a construction plane by name, the axis a picked axis, a sketch line or an edge.
/// A face as the base is captured by the engine in the authoring frame, so the square the
/// preview draws is not one the handle can stand on: the angle box types the angle instead.
/// With Plane empty, a sketch line alone places the plane (#17274): it turns from the plane
/// through the line square to the line's sketch ([`one_line_turn`]). An axis alone uses the
/// engine's inferred base, aligned onto the axis.
fn angle_plane_turn(app: &SolveApp, d: &Dialog) -> Option<AngleTurn> {
    let Kind::AnglePlane { angle, direction_only, through_axis } = &d.kind else { return None };
    let (base, (axis_origin, axis_dir)) = if let Some(xy) = crate::dialogs::one_axis_angle_plane(&app.session, d) {
        if *direction_only {
            return None;
        }
        let axis = crate::dialogs::angle_axis(app, d)?;
        (solidcraft_engine::doc::angle_axis_plane(xy, axis.0, axis.1).ok()?, axis)
    } else if crate::dialogs::one_line_angle_plane(&app.session, d) {
        // Use axis direction only needs a plane to project the axis onto: the command refuses it.
        if *direction_only {
            return None;
        }
        one_line_turn(app, d)?
    } else {
        // "Through the axis" moves the plane onto the axis first, so the square the preview draws
        // is not the base's: the angle box types the angle, as for a face base.
        if *through_axis && !*direction_only {
            return None;
        }
        let base = d.inputs.first().and_then(|i| i.items.first()).and_then(|sel| match sel {
            Sel::Plane { name, feature } => crate::dialogs::plane_of_pick(&app.session, name, *feature),
            _ => None,
        })?;
        (base, crate::dialogs::angle_axis(app, d)?)
    };
    // "Use axis direction only": the plane turns about a line in the base plane, through the
    // pivot (the base's own origin when none is picked), as the engine reads it.
    let (pivot, dir) = if *direction_only {
        let n = base.normal();
        let dir = (axis_dir - n * n.dot(axis_dir)).normalized()?;
        let pivot = angle_pivot_point(app, d).unwrap_or(base.origin);
        (pivot - n * n.dot(pivot - base.origin), dir)
    } else {
        (axis_origin, axis_dir.normalized()?)
    };
    let rad = crate::length_input::eval(&app.session.doc, angle, ValueKind::Angle).ok().filter(|v| v.is_finite())?;
    // The square the preview draws: half a side of ten millimetres round the plane's origin,
    // along the plane's own axes. The handle stands on the middle of one of its edges: the
    // edge whose middle stands farthest from the axis, whose circle is the biggest and so
    // the finest to drag. An edge along the axis would not move at all.
    let mut best: Option<(f64, Vec3)> = None;
    for edge in [base.x, base.y] {
        let p = base.origin + edge * PREVIEW_PLANE_HALF;
        let r = (p - pivot - dir * (p - pivot).dot(dir)).len();
        if r > 1e-3 && best.is_none_or(|(old, _)| r > old) {
            best = Some((r, p));
        }
    }
    let (radius, p) = best?;
    let centre = pivot + dir * (p - pivot).dot(dir);
    let e1 = (p - centre) / radius;
    Some(AngleTurn { centre, e1, e2: dir.cross(e1), axis: dir, radius, angle: rad })
}

/// Plane at Angle from one sketch line (#17274): the plane it turns from and the axis it turns
/// about, read as the saved plane reads them (`PlaneRef::from_one_line`): at 0 degrees the plane
/// goes through the line square to the line's sketch, and it turns about the line, the way an
/// edited plane keeps on it (#38476), else pointing as a model edge does.
pub(crate) fn one_line_turn(app: &SolveApp, d: &Dialog) -> Option<(solidcraft_kernel::api::Plane, (Vec3, Vec3))> {
    use solidcraft_engine::doc::construct::{GeoRef, model_axis_in, sketch_line_plane};
    let pick = d.inputs.get(1)?.items.first()?;
    let Sel::SketchCurve { id, sketch } = pick else { return None };
    let sketch = sketch.or_else(|| crate::dialogs::picks_sketch(app, std::slice::from_ref(pick), None))?;
    let st = crate::open_meshing::session_world(&app.session);
    let line = GeoRef::SketchCurve { sketch, curve: id.clone() };
    let (origin, dir) = model_axis_in(Some(&app.session.doc), &st, &line, 0).ok()?;
    let axis = match crate::dialogs::axis_of(app, pick) {
        Some((_, drawn)) => (origin, crate::dialogs::turning_dir(app, d, pick, drawn)),
        None => (origin, dir),
    };
    let square = solidcraft_engine::doc::PlaneRef::Perpendicular { plane: Box::new(sketch_line_plane(&st, &line).ok()?), line: Box::new(line) };
    let base = app.session.doc.resolve_plane_in(&Default::default(), &square, 0, 0, Some(&st)).ok()?;
    Some((base, axis))
}

/// The point the Plane at Angle dialog takes as the pivot, in world coordinates.
fn angle_pivot_point(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    match crate::dialogs::angle_pivot(d)? {
        Sel::Vertex { point, .. } => Some(*point),
        Sel::SketchPoint { id } => {
            let st = crate::open_meshing::session_world(&app.session);
            sketch_point_at(app, &st, id)
        }
        Sel::ConstructionPoint { name, feature } => solidcraft_engine::view::construction_points(&app.session)
            .into_iter()
            .find(|(f, n, _)| feature.map_or(n == name, |id| *f == id))
            .map(|(_, _, p)| p),
        _ => None,
    }
}

/// Plane at Angle: the handle that turns the plane about its axis (#17290). It stands on the
/// edge of the square the preview draws, so the plane turns as the handle is dragged. The angle
/// box stays where it was, beside the plane, for typing an exact value.
fn draw_angle_plane(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog, bs: Pos2, focus: bool) {
    let turn = angle_plane_turn(app, d);
    let Kind::AnglePlane { angle, .. } = &mut d.kind else { return };
    let before = angle.clone();
    // The angle box stays where it has always been, beside the base anchor: the handle is
    // added beside it, not in place of it (#17290).
    let box_at = bs + vec2(16.0, -30.0);
    let mut handle = None;
    if let Some(turn) = turn {
        // The circle the handle rides, so the sweep the plane makes is seen.
        let points: Vec<Pos2> = (0..=48)
            .filter_map(|i| {
                let a = i as f64 * std::f64::consts::TAU / 48.0;
                proj.to_screen(turn.centre + (turn.e1 * a.det_cos() + turn.e2 * a.det_sin()) * turn.radius)
            })
            .collect();
        if points.len() > 1 {
            painter.add(egui::Shape::line(points, Stroke::new(1.0, Tokens::get().origin_plane_edge.linear_multiply(0.35))));
        }
        handle = rotation_handle(
            ui,
            painter,
            proj,
            turn.centre,
            turn.e1,
            turn.e2,
            turn.axis,
            turn.radius,
            turn.angle,
            1.0,
            0.0,
            (-std::f64::consts::TAU, std::f64::consts::TAU),
            "angle_plane",
            crate::dialogs_move::Increments::Automatic,
            angle,
            size_arrows::first_inks(),
        );
    }
    // A box over a handle takes the press meant for the handle (#6608): the box moves aside.
    let mut place = box_place(app, proj);
    if let Some(end) = handle {
        place.handles = Some(egui::Rect::from_center_size(end, vec2(28.0, 28.0)));
    }
    let dragging = *angle != before;
    value_box(ui, "Angle", angle, box_at, focus || dragging, place);
}

/// The position of a command that puts something along a path, Plane or Point Along Path; none for
/// any other command.
fn path_position(kind: &mut Kind) -> Option<&mut String> {
    match kind {
        Kind::PathPlane { t, .. } => Some(t),
        Kind::Construct { command: "construct.point.along_path", t, .. } => t.as_mut(),
        _ => None,
    }
}

/// How many even steps of position a Plane or Point Along Path's handle samples its path in.
const PATH_PLANE_STEPS: u32 = 64;

/// The samples a Plane or Point Along Path's handle stands on, kept for one path, chain, component
/// and model in one slot for the window, so memory stays bounded. The model is held weakly: it is
/// not kept alive for this, and while the slot holds it no later model can take its place in
/// memory and match by chance. A path that gave no samples is kept too.
#[derive(Clone)]
struct PathPlaneSamples {
    path: solidcraft_engine::doc::construct::GeoRef,
    chain: bool,
    /// The component of the plane or point edited, whose frame a saved edge's point is in.
    component: u64,
    world: std::sync::Weak<solidcraft_engine::doc::ModelState>,
    samples: Option<std::sync::Arc<Vec<(f64, Vec3)>>>,
}

/// The sketch of a picked sketch curve that doesn't name one, as Point Along Path finds it.
fn holding_sketch(app: &SolveApp, curve: &Sel) -> Option<u64> {
    crate::dialogs::construct_ref(app, curve).ok()?.get("sketch")?.as_u64()
}

/// Where a Plane or Point Along Path's handle can stand: the point on its path at each of
/// [`PATH_PLANE_STEPS`] even steps of position, with the position, as the saved plane or point
/// reads the path (Tangent chain included). The path is resolved once per path, chain and model, and
/// the answer kept in the context's memory.
fn path_plane_samples(app: &SolveApp, ctx: &egui::Context, d: &Dialog) -> Option<std::sync::Arc<Vec<(f64, Vec3)>>> {
    use solidcraft_engine::doc::construct::GeoRef;
    let (sketch, chain) = match &d.kind {
        Kind::PathPlane { sketch, chain, .. } => (*sketch, *chain),
        Kind::Construct { command: "construct.point.along_path", chain, .. } => (None, *chain == Some(true)),
        _ => return None,
    };
    // A reopened plane or point keeps its saved edge, name included, until another is picked.
    let saved = d
        .extra
        .get("path")
        .and_then(|saved| serde_json::from_value::<GeoRef>(saved.clone()).ok())
        .filter(|saved| matches!(saved, GeoRef::Edge { .. }));
    let sel = d.inputs.first()?.items.first()?;
    let path = match sel {
        Sel::Edge { point, .. } => saved.clone().unwrap_or(GeoRef::Edge { at: *point, name: None }),
        Sel::SketchCurve { id, sketch: named } => {
            GeoRef::SketchCurve { sketch: named.or(sketch).or_else(|| holding_sketch(app, sel))?, curve: id.clone() }
        }
        _ => return None,
    };
    let component = d.editing.and_then(|(id, _)| app.session.doc.feature(id)).map_or(0, |f| f.component);
    let world = crate::open_meshing::session_world(&app.session);
    let slot = egui::Id::unique("sc_path_plane_samples");
    if let Some(kept) = ctx.data(|m| m.get_temp::<PathPlaneSamples>(slot))
        && kept.path == path
        && kept.chain == chain
        && kept.component == component
        && std::sync::Weak::ptr_eq(&kept.world, &std::sync::Arc::downgrade(&world))
    {
        return kept.samples;
    }
    // The saved edge's point is in its plane's component's frame, and the handle reads the
    // model placed in the world.
    let mut found = path.clone();
    if saved.is_some()
        && component != 0
        && let GeoRef::Edge { at, .. } = &mut found
    {
        *at = solidcraft_engine::doc::apply_point(&crate::dialogs::feature_frame(&app.session, component), *at);
    }
    let positions: Vec<f64> = (0..=PATH_PLANE_STEPS).map(|k| f64::from(k) / f64::from(PATH_PLANE_STEPS)).collect();
    let samples = solidcraft_engine::doc::construct::along_path_points(&app.session.doc, &world, &found, chain, &positions)
        .ok()
        .filter(|s| s.len() > 1)
        .map(std::sync::Arc::new);
    let kept = PathPlaneSamples { path, chain, component, world: std::sync::Arc::downgrade(&world), samples: samples.clone() };
    ctx.data_mut(|m| m.insert_temp(slot, kept));
    samples
}

/// The point on the screen path `screen` (position, point where it is on screen) at position
/// `t`, between the two samples either side of it; none where either of them is off screen.
fn path_point_at(screen: &[(f64, Option<Pos2>)], t: f64) -> Option<Pos2> {
    let (first, last) = (screen.first()?, screen.last()?);
    if t <= first.0 {
        return first.1;
    }
    for w in screen.windows(2) {
        let [(a, pa), (b, pb)] = w else { continue };
        if t <= *b && b > a {
            let f = (t - a) / (b - a);
            return match (*pa, *pb) {
                (Some(pa), Some(pb)) => Some(pa + (pb - pa) * (f as f32)),
                // On a sample itself, that sample alone decides.
                (None, Some(pb)) if f >= 1.0 => Some(pb),
                _ => None,
            };
        }
    }
    last.1
}

/// The position on the screen path `screen` nearest `pointer`: the nearest point of the
/// nearest of its segments on screen, as a position between that segment's two samples.
fn path_position_near(screen: &[(f64, Option<Pos2>)], pointer: Pos2) -> Option<f64> {
    let mut best: Option<(f32, f64)> = None;
    for w in screen.windows(2) {
        let [(a, Some(pa)), (b, Some(pb))] = w else { continue };
        // The screen helpers the other handles find the pointer on a segment with.
        let gap = to_segment(pointer, *pa, *pb);
        if gap.is_finite() && best.is_none_or(|(old, _)| gap < old) {
            best = Some((gap, a + (b - a) * f64::from(crate::view_pick::seg_param(pointer, *pa, *pb))));
        }
    }
    best.map(|(_, t)| t).filter(|t| t.is_finite())
}

/// The point of the screen path `screen` at position `t`, while it is in the view.
fn path_point_in_view(proj: &Proj, screen: &[(f64, Option<Pos2>)], t: f64) -> Option<Pos2> {
    path_point_at(screen, t).filter(|at| proj.rect.contains(*at))
}

/// A path (`samples`, each a position along it and its point) as this view shows it. Samples off
/// screen (behind the eye) keep their place, so no segment bridges them.
fn path_on_screen(proj: &Proj, samples: &[(f64, Vec3)]) -> Vec<(f64, Option<Pos2>)> {
    samples.iter().map(|(s, p)| (*s, proj.to_screen(*p).filter(|q| q.x.is_finite() && q.y.is_finite()))).collect()
}

/// A mark on a path as [`path_mark`] drew it.
struct PathMark {
    at: Pos2,
    /// Where a press takes it.
    grip: egui::Rect,
    /// The pointer that drags it, once it moved since the press: [`path_position_near`] reads it. A
    /// press that has not moved keeps what was typed, though the pointer moved on its way to it.
    moved: Option<Pos2>,
}

/// A mark that a drag slides along the path `screen`, at position `now` on it: the path is drawn
/// faintly so its run is seen, and the mark while its point is in the view. `name` publishes it for
/// scenarios and the control channel. The caller writes the position it is dragged to.
fn path_mark(
    ui: &egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    screen: &[(f64, Option<Pos2>)],
    now: f64,
    id: egui::Id,
    name: &str,
) -> Option<PathMark> {
    let tokens = Tokens::get();
    for run in screen.split(|(_, q)| q.is_none()).filter(|run| run.len() > 1) {
        let line = run.iter().filter_map(|(_, q)| *q).collect();
        painter.add(egui::Shape::line(line, Stroke::new(1.0, tokens.origin_plane_edge.linear_multiply(0.35))));
    }
    let at = path_point_in_view(proj, screen, now)?;
    crate::scenario::publish_handle(name, at);
    let grip = egui::Rect::from_center_size(at, vec2(20.0, 20.0));
    let response = crate::motion::handle(ui, grip, id, egui::Sense::DRAG);
    let hot = response.hovered() || response.dragged();
    let color = if hot { tokens.accent } else { tokens.manipulator };
    painter.circle(at, if hot { 7.0 } else { 5.5 }, color, Stroke::new(1.5, Color32::WHITE));
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if response.dragged() {
        // A handle drag, not a click: its release picks nothing and it is one undo step.
        crate::tool_modifiers::set_manipulator_dragging(true);
    }
    let moved = response.dragged() && ui.input(|i| i.pointer.total_drag_delta()).is_some_and(|delta| delta != egui::Vec2::ZERO);
    let moved = response.interact_pointer_pos().filter(|_| moved);
    Some(PathMark { at, grip, moved })
}

/// Plane and Point Along Path: the handle that slides the plane or point along its path (#26900,
/// #20225), as a [`path_mark`] in steps of 0.01 unless the manipulators run free. The position box
/// sits beside the handle (beside the pick at `bs` while there is none) for typing an exact value.
fn draw_path_plane(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog, bs: Option<Pos2>, focus: bool) {
    let samples = path_plane_samples(app, ui.ctx(), d);
    let Some(t) = path_position(&mut d.kind) else { return };
    let before = t.clone();
    let mut handle = None;
    // A position the command refuses (outside 0 to 1) shows no handle.
    let now = crate::length_input::eval(&app.session.doc, t, ValueKind::Unitless).ok().filter(|v| (0.0..=1.0).contains(v));
    if let (Some(samples), Some(now)) = (samples, now) {
        let screen = path_on_screen(proj, &samples);
        if let Some(mark) = path_mark(ui, painter, proj, &screen, now, egui::Id::unique("sc_path_plane_handle"), "path_plane") {
            if let Some(moved) = mark.moved.and_then(|pointer| path_position_near(&screen, pointer)) {
                let digits: usize = if crate::tool_modifiers::manipulator_free() { 5 } else { 2 };
                let typed = format!("{moved:.digits$}").trim_end_matches('0').trim_end_matches('.').to_string();
                // A position whose point would leave the view is not written, so the handle stays
                // to carry on the drag.
                if typed.parse::<f64>().ok().and_then(|t| path_point_in_view(proj, &screen, t)).is_some() {
                    *t = typed;
                }
            }
            handle = Some((mark.at, mark.grip));
        }
    }
    let changed = *t != before;
    // While the typed position has no handle (half typed, or past an end), the box stays where
    // the handle last was, so it keeps the keyboard.
    let box_at = handle.map(|(at, _)| at).or(d.handle_box).or(bs);
    if let Some(box_at) = box_at {
        box_beside(app, ui, proj, "Position (0 to 1)", t, box_at, handle.map(|(at, _)| at), focus || changed);
    }
    d.handle_grip = handle.map(|(_, grip)| grip);
    d.handle_box = box_at;
}

/// A value box up and to the right of `at`, clear of the round `handle` it belongs to: a box over a
/// handle takes the press meant for the handle (#6608).
#[allow(clippy::too_many_arguments)]
fn box_beside(app: &SolveApp, ui: &mut egui::Ui, proj: &Proj, label: &str, value: &mut String, at: Pos2, handle: Option<Pos2>, select_all: bool) {
    let mut place = box_place(app, proj);
    place.handles = handle.map(|at| egui::Rect::from_center_size(at, vec2(28.0, 28.0)));
    value_box(ui, label, value, at + vec2(16.0, -30.0), select_all, place);
}

fn revolve_convention(d: &Dialog) -> solidcraft_engine::doc::RevolveConvention {
    d.extra
        .get("convention")
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or(solidcraft_engine::doc::RevolveConvention::SketchNormal)
}

fn revolve_display_extent(app: &SolveApp, d: &Dialog, axis: (Vec3, Vec3)) -> Option<solidcraft_engine::doc::RevolveExtent> {
    let Sel::Profile { sketch, .. } = d.inputs.first()?.items.first()? else { return None };
    let state = crate::open_meshing::session_world(&app.session);
    let ss = state.sketch(*sketch)?;
    let regions: Vec<_> = d
        .inputs
        .first()?
        .items
        .iter()
        .filter_map(|item| match item {
            Sel::Profile { sketch: id, index } if id == sketch => ss.profiles.get(*index).map(|profile| profile.region.clone()),
            _ => None,
        })
        .collect();
    let regions = solidcraft_engine::sketch::merge_regions(&regions);
    let plane = profile_plane(app, *sketch)?;
    let to_mode = d.inputs.iter().any(|input| input.label == "To Object");
    let to = if to_mode {
        // A construction point is where it is; a plane gives no one point to show the sweep to.
        match crate::dialogs::object_place(&app.session, &d.inputs, "To Object")? {
            crate::dialogs::ObjectPlace::Point(point) => Some(point),
            crate::dialogs::ObjectPlace::Plane(_) => return None,
        }
    } else {
        None
    };
    let Kind::Revolve { angle, .. } = &d.kind else { return None };
    let angles = if to_mode {
        (0.0, None)
    } else {
        let angle = crate::length_input::eval(&app.session.doc, angle, ValueKind::Angle).ok()?;
        let other = d
            .extra
            .get("angle2")
            .map(|value| crate::length_input::eval(&app.session.doc, value.as_str().unwrap_or_default(), ValueKind::Angle))
            .transpose()
            .ok()?;
        (angle, other)
    };
    // The solid refuses 0° and a sweep past a full turn, and the dialog says so. The handle
    // still uses that boundary, so the grab point stays and the angle can be dragged back.
    solidcraft_engine::doc::revolve_extent_for_handle(
        &state,
        &plane,
        &regions,
        axis,
        angles,
        d.extra.get("direction").and_then(serde_json::Value::as_str) == Some("symmetric"),
        to,
        revolve_convention(d),
    )
    .ok()
}

#[allow(clippy::too_many_arguments)]
fn rotation_handle(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    centre: Vec3,
    e1: Vec3,
    e2: Vec3,
    axis: Vec3,
    radius: f64,
    boundary: f64,
    scale: f64,
    offset: f64,
    range: (f64, f64),
    name: &str,
    steps: crate::dialogs_move::Increments,
    value: &mut String,
    [rest, hot_ink]: [Color32; 2],
) -> Option<Pos2> {
    let end = proj.to_screen(centre + (e1 * boundary.det_cos() + e2 * boundary.det_sin()) * radius)?;
    crate::scenario::publish_handle(name, end);
    let response =
        crate::motion::handle(ui, egui::Rect::from_center_size(end, vec2(20.0, 20.0)), egui::Id::unique(("sc_rotator", name)), egui::Sense::DRAG);
    let hot = response.hovered() || response.dragged();
    let color = if hot { hot_ink } else { rest };
    painter.circle(end, if hot { 7.0 } else { 5.5 }, color, Stroke::new(1.5, Color32::WHITE));
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let (origin, direction) = proj.ray(pointer);
        let den = direction.dot(axis);
        let (a, b) = ((range.0 - offset) / scale, (range.1 - offset) / scale);
        let bounds = (a.min(b), a.max(b));
        // Near edge-on, a plane intersection magnifies subpixel pointer error.
        let raw = if den.abs() > 0.05 {
            let point = origin + direction * ((centre - origin).dot(axis) / den) - centre;
            Some(point.dot(e2).det_atan2(point.dot(e1)))
        } else {
            projected_rotation_angle(proj, pointer, centre, e1, e2, radius, boundary, bounds)
        };
        if let Some(raw) = raw {
            let boundary_angle = (-4..=4)
                .map(|k| raw + k as f64 * std::f64::consts::TAU)
                .filter(|angle| *angle >= bounds.0 - 1e-4 && *angle <= bounds.1 + 1e-4)
                .min_by(|a, b| (a - boundary).abs().total_cmp(&(b - boundary).abs()))
                .unwrap_or_else(|| raw.clamp(bounds.0, bounds.1));
            let mut angle = (boundary_angle.clamp(bounds.0, bounds.1) * scale + offset).to_degrees();
            let increment = steps.rotation().to_degrees();
            if increment > 0.0 && !crate::tool_modifiers::manipulator_free() {
                angle = (angle / increment).round() * increment;
            }
            if steps == crate::dialogs_move::Increments::Automatic {
                if angle.abs() < 0.05 {
                    angle = 0.0;
                }
                let text = format!("{angle:.1}");
                *value = format!("{} deg", text.trim_end_matches('0').trim_end_matches('.'));
            } else {
                *value = crate::dialogs_move::step_degrees(angle.to_radians());
            }
        }
    }
    Some(end)
}

/// An edge-on ring has two equally valid depths; retain the branch nearest the current handle.
#[allow(clippy::too_many_arguments)]
pub(crate) fn projected_rotation_angle(
    proj: &Proj,
    pointer: Pos2,
    centre: Vec3,
    e1: Vec3,
    e2: Vec3,
    radius: f64,
    current: f64,
    (lo, hi): (f64, f64),
) -> Option<f64> {
    let distance = |angle: f64| {
        proj.to_screen(centre + (e1 * angle.det_cos() + e2 * angle.det_sin()) * radius)
            .map(|point| f64::from(point.distance_sq(pointer)))
            .unwrap_or(f64::INFINITY)
    };
    let step = (hi - lo) / 720.0;
    let mut best = None;
    for i in 0..=720 {
        let angle = lo + step * i as f64;
        let score = distance(angle);
        if !score.is_finite() {
            continue;
        }
        if best.is_none_or(|(old_angle, old_score): (f64, f64)| {
            score < old_score - 1e-4 || (score - old_score).abs() <= 1e-4 && (angle - current).abs() < (old_angle - current).abs()
        }) {
            best = Some((angle, score));
        }
    }
    let (angle, _) = best?;
    let (mut a, mut b) = ((angle - step).max(lo), (angle + step).min(hi));
    for _ in 0..24 {
        let (left, right) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
        if distance(left) <= distance(right) {
            b = right;
        } else {
            a = left;
        }
    }
    Some((a + b) / 2.0)
}
/// The normal arrows of Reverse Normal and Thicken (#24925): one on each picked surface face, from
/// a point on it, the way it will face once Reverse Normal turns it over, or the way Thicken
/// grows the wall (both ways when Symmetric, against the normal for a negative thickness). The
/// mesh only places the arrow on the face; the direction is the face's exact normal there.
pub(crate) fn normal_arrows(app: &SolveApp, d: &Dialog) -> Vec<(Vec3, Vec3)> {
    use crate::dialogs_surface::Surf;
    // A construction plane's or axis's dialog: the way each plane it makes or moves faces, or
    // each axis points, so Reverse normal or Reverse direction shows what it turns (#30164).
    if d.command().is_some_and(crate::dialogs::reversible) {
        // A plain Offset Plane has no model preview. Its new plane is drawn from the window's
        // values (`draw`), and its arrow from the same.
        // Its arrow stands beside the Distance arrow, inside the outline, toward the left of the
        // screen: the Distance box sits right of the plane's point, so the two never overlap.
        if matches!(d.kind, Kind::OffsetPlane { .. }) && !d.previews() {
            let shown = anchor(app, d).and_then(|(base, dir)| offset_plane_shown(app, d, base, dir));
            return shown
                .and_then(|(at, n)| {
                    // The camera's left along the plane: shorter as the plane turns edge-on, as its
                    // outline does.
                    let left = cad_geom::symmetry::MirrorPlane::through(at, n)
                        .and_then(|plane| plane.along(-app.cam.basis().0))
                        .or_else(|| cad_values::Plane::from_normal(at, n).map(|p| p.x))?;
                    Some((at + left * (app.cam.half_height() * 0.15), n))
                })
                .into_iter()
                .collect();
        }
        if !app.preview.active || app.preview.rolled_back {
            return Vec::new();
        }
        // A plane's arrow stands on its origin; an axis's at the head of the line the view draws
        // it as, past the model, where the edge or face it was picked from can't hide it.
        let heads = crate::viewport::preview_axis_spans(app).into_iter().zip(&app.preview.axes).map(|((_, head), (_, dir))| (head, *dir));
        return app.preview.directions.iter().copied().chain(heads).collect();
    }
    let sides: &[f64] = match &d.kind {
        Kind::Surface(Surf::ReverseNormal) => &[-1.0],
        Kind::Surface(Surf::Thicken { symmetric: true, .. }) => &[1.0, -1.0],
        Kind::Surface(Surf::Thicken { thickness, .. }) => match crate::length_input::eval(&app.session.doc, thickness, ValueKind::Length) {
            Ok(t) if t < 0.0 => &[-1.0],
            _ => &[1.0],
        },
        _ => return Vec::new(),
    };
    let st = crate::open_meshing::session_world(&app.session);
    let mut out = Vec::new();
    // Thicken's surfaces, and the faces of solids beside them.
    let faces =
        d.inputs.iter().skip(1).filter(|i| matches!(d.kind, Kind::Surface(Surf::Thicken { .. })) && i.label == crate::dialogs_surface::THICKEN_FACES);
    for item in d.inputs.first().into_iter().chain(faces).flat_map(|i| i.items.iter()) {
        let (name, picks) = match item {
            Sel::Face { body, index, point } => (body, vec![(*index, *point)]),
            Sel::Body { name } => (name, st.body(name).map(|b| face_spots(&b.body)).unwrap_or_default()),
            _ => continue,
        };
        let Some(b) = st.body(name) else { continue };
        if b.body.is_mesh() {
            continue;
        }
        for (face, at) in picks {
            // A face pick (`Sel::Face`) carries the ray hit on the display mesh, which on a curved
            // face can sit outside the kernel's modelling tolerance (#32410). Project onto the
            // exact face when `face_normal_at` does not recognise the raw mesh point.
            let exact = match b.body.face_normal_at(face, at) {
                Ok(Some(n)) => Some((at, n)),
                Ok(None) => b.body.closest_to_point(&[face], &[], [at.x, at.y, at.z]).ok().flatten().and_then(|hit| {
                    let on = Vec3::from(hit.to);
                    b.body.face_normal_at(face, on).ok().flatten().map(|n| (on, n))
                }),
                Err(_) => None,
            };
            if let Some((origin, n)) = exact {
                out.extend(sides.iter().map(|s| (origin, n * *s)));
            }
        }
    }
    out
}

/// A body's faces drawn with a normal arrow at most: past this many, a body is no surface a
/// Reverse Normal or a Thicken is read on, and each arrow costs the kernel a solve every frame.
const NORMAL_ARROW_FACES: usize = 64;

/// Where to draw on each face of a body: the point of the face nearest the face's centroid, by the
/// kernel's exact closest-point solve, so it lies on the face even where the face is curved or
/// its centroid falls outside it.
fn face_spots(body: &solidcraft_engine::kernel::Body) -> Vec<(usize, Vec3)> {
    let Ok(faces) = body.faces(body.size() * 1e-3) else { return Vec::new() };
    faces
        .iter()
        .take(NORMAL_ARROW_FACES)
        .filter_map(|f| {
            let c = f.centroid;
            let on = body.closest_to_point(&[f.index], &[], [c.x, c.y, c.z]).ok().flatten()?;
            Some((f.index, Vec3::from(on.to)))
        })
        .collect()
}

fn draw_normal_arrows(app: &SolveApp, painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let arrows = normal_arrows(app, d);
    if arrows.is_empty() {
        return;
    }
    // A construction's arrow shows which way it faces, in the construction colour, apart from
    // the blue arrows that drag a value.
    let t = Tokens::get();
    let ink = if d.command().is_some_and(crate::dialogs::reversible) { t.construction_geom } else { t.manipulator };
    let step = app.cam.half_height() * 0.01;
    for (at, n) in arrows {
        let (Some(a), Some(b)) = (proj.to_screen(at), proj.to_screen(at + n * step)) else { continue };
        // The arrow is 48 points long on screen, whatever the zoom.
        let pixels = (b - a).length();
        if pixels < 1e-3 {
            continue;
        }
        arrow(painter, a, a + (b - a) * (48.0 / pixels), ink);
    }
}

fn arrow(painter: &egui::Painter, a: Pos2, b: Pos2, col: Color32) {
    arrow_wide(painter, a, b, col, 2.0);
}

/// [`arrow`] with a stem `width` points wide at the usual size, drawn at [`arrow_scale`].
pub(crate) fn arrow_wide(painter: &egui::Painter, a: Pos2, b: Pos2, col: Color32, width: f32) {
    let v = b - a;
    let l = v.length();
    if l < 1.0 {
        return;
    }
    let u = v / l;
    let n = vec2(-u.y, u.x);
    let scale = arrow_scale(painter.ctx());
    painter.line_segment([a, b], Stroke::new(width * scale, col));
    let head = (11.0 * scale).min(l * 0.6);
    painter.add(egui::Shape::convex_polygon(vec![b, b - u * head + n * head * 0.45, b - u * head - n * head * 0.45], col, Stroke::NONE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    #[test]
    fn a_new_handle_takes_only_an_unclaimed_press_on_its_own_layer() {
        for (pressed, hit, claimed, clipped, disabled, takes) in [
            (true, true, false, false, false, true),
            (false, true, false, false, false, false),
            (true, false, false, false, false, false),
            (true, true, true, false, false, false),
            (true, true, false, true, false, false),
            (true, true, false, false, true, false),
        ] {
            let ctx = egui::Context::default();
            let rect = egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
            let p = egui::pos2(400.0, 300.0);
            let id = egui::Id::unique("test arrow");
            let other = egui::Id::unique("other drag");
            ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |_| {}).textures_delta.clear();
            let mut events = vec![egui::Event::PointerMoved(p)];
            if pressed {
                events.push(egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            ctx.run_ui(egui::RawInput { screen_rect: Some(rect), events, ..Default::default() }, |ui| {
                if claimed {
                    ctx.set_dragged_id(other);
                }
                if disabled {
                    ui.disable();
                }
                if clipped {
                    ui.set_clip_rect(egui::Rect::from_min_max(Pos2::ZERO, egui::pos2(100.0, 100.0)));
                }
                let response = ui.interact(egui::Rect::from_center_size(p, vec2(12.0, 12.0)), id, egui::Sense::DRAG);
                let response = take_press(ui, response, hit);
                assert_eq!(response.drag_started(), takes, "pressed={pressed}, hit={hit}, claimed={claimed}, clipped={clipped}, disabled={disabled}");
                assert_eq!(ctx.is_being_dragged(id), takes);
                if claimed {
                    assert!(ctx.is_being_dragged(other), "the existing drag keeps ownership");
                }
            })
            .textures_delta
            .clear();
        }
    }

    /// "1" and "2" never cover each other or the distance (#11833): ends on one spot (two faces
    /// measured at their shared corner, a distance of 0), a few pixels apart, and a line long
    /// enough that both keep their own place past their ends.
    #[test]
    fn pick_numbers_stay_apart_and_off_the_distance() {
        let size = vec2(16.0, 18.0);
        let label_at = |sa: Pos2, sb: Pos2| egui::Rect::from_min_size(sa + (sb - sa) * 0.5 + vec2(10.0, -14.0), vec2(70.0, 22.0));
        let corner = egui::pos2(400.0, 300.0);
        let mut cases = vec![(corner, corner)];
        for d in [vec2(1.0, 0.0), vec2(0.5, -0.5), vec2(3.0, 2.0), vec2(-2.0, -4.0), vec2(6.0, 0.0), vec2(0.0, 7.0)] {
            cases.push((corner, corner + d));
        }
        for (sa, sb) in cases {
            let label = label_at(sa, sb);
            let [a, b] = pick_number_rects(sa, sb, size, label);
            assert!(!a.intersects(b), "{sa:?} {sb:?}: 1 {a:?} and 2 {b:?} overlap");
            for (n, r, own) in [("1", a, sa), ("2", b, sb)] {
                assert!(!r.intersects(label), "{sa:?} {sb:?}: {n} {r:?} covers the distance {label:?}");
                assert!(r.center().distance(own) < 80.0, "{sa:?} {sb:?}: {n} strays from its end");
            }
        }
        // A long line: each number just past its own end, as before.
        let (sa, sb) = (egui::pos2(100.0, 400.0), egui::pos2(300.0, 200.0));
        let [a, b] = pick_number_rects(sa, sb, size, label_at(sa, sb));
        let along = (sb - sa).normalized();
        assert!((a.center() - (sa - along * 17.0)).length() < 1e-3 && (b.center() - (sb + along * 17.0)).length() < 1e-3, "{a:?} {b:?}");
    }

    /// The arrow's point on a picked edge: one point, a zero-length piece, a click past the end.
    #[test]
    fn nearest_on_polyline_handles_short_edges_and_clicks_past_the_end() {
        let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        assert_eq!(nearest_on_polyline(&[], p(1.0, 1.0)), None);
        assert_eq!(nearest_on_polyline(&[p(2.0, 3.0)], p(9.0, 9.0)), Some(p(2.0, 3.0)));
        assert_eq!(nearest_on_polyline(&[p(2.0, 3.0), p(2.0, 3.0)], p(9.0, 9.0)), Some(p(2.0, 3.0)));
        let edge = [p(0.0, 0.0), p(0.0, 0.0), p(10.0, 0.0)];
        assert_eq!(nearest_on_polyline(&edge, p(4.0, 2.0)), Some(p(4.0, 0.0)));
        assert_eq!(nearest_on_polyline(&edge, p(15.0, 1.0)), Some(p(10.0, 0.0)));
        assert_eq!(nearest_on_polyline(&edge, p(-3.0, -1.0)), Some(p(0.0, 0.0)));
    }

    /// A circle's rim 5 points from the right edge of a view 800 wide: its label has no room past the
    /// rim and rests inside the view. A pull of 50 to the left moves it by 50 from there, and its
    /// leader still starts at the rim.
    #[test]
    fn a_circles_label_at_the_views_edge_follows_a_pull_from_where_it_rests() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.cylinder", serde_json::json!({"radius": 2, "height": 5, "base": [0, 0, 0], "body_name": "Pin"})).unwrap();
        let items = serde_json::json!([{"type": "edge", "body": "Pin", "point": [2, 0, 5]}]);
        let r = h.app.run("inspect.measure", serde_json::json!({ "items": items })).unwrap();
        for show in [Shown::Diameter, Shown::Radius] {
            let (.., rim) = crate::dialogs::shown_circle(&r, Some(show)).unwrap();
            let view = egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
            let mut cam = solidcraft_viewport::Camera::default().looking_from(Vec3::Z);
            let proj = |cam: solidcraft_viewport::Camera| Proj { cam, vp: cam.view_proj(4.0 / 3.0, 100.0), rect: view, bounds: None };
            // Move the view until the rim is at x = 795.
            let (at, right) = (proj(cam).to_screen(rim).unwrap(), cam.basis().0);
            let px = f64::from(proj(cam).to_screen(rim + right).unwrap().x - at.x);
            cam.target += right * (f64::from(at.x - 795.0) / px);
            let proj = proj(cam);
            let rim = proj.to_screen(rim).unwrap();
            assert!((rim.x - 795.0).abs() < 0.01, "{rim:?}");

            let ctx = egui::Context::default();
            let mut labels = MeasureLabels::default();
            let mut frame = |events: Vec<egui::Event>| {
                let input = egui::RawInput { screen_rect: Some(view), events, ..Default::default() };
                let mut output = ctx.run_ui(input, |ui| {
                    let painter = ui.painter().clone();
                    measure_line(&h.app, ui, &painter, &proj, &r, Some(show), &mut labels, false);
                });
                output.textures_delta.clear();
                let leader = output.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::LineSegment { points, stroke } if stroke.width == 1.0 => Some(*points),
                    _ => None,
                });
                (crate::scenario::rect_of("measure:label").unwrap(), leader.unwrap())
            };
            let button =
                |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            frame(vec![]);
            let (rest, leader) = frame(vec![]);
            assert!((rest.right() - 796.0).abs() < 0.01 && leader[0].distance(rim) < 0.01, "in the view: {rest:?}, {leader:?}");
            let from = rest.center();
            frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
            let to = from - vec2(50.0, 0.0);
            frame(vec![egui::Event::PointerMoved(to)]);
            frame(vec![button(to, false)]);
            let (moved, leader) = frame(vec![]);
            assert!((moved.min - rest.min - vec2(-50.0, 0.0)).length() < 0.01, "pulled by 50: {rest:?} to {moved:?}");
            assert!(leader[0].distance(rim) < 0.01 && leader[1].distance(moved.clamp(rim)) < 0.01, "{leader:?} from {rim:?} to {moved:?}");
        }
    }

    #[test]
    fn offset_plane_preview_stays_within_its_square() {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let mut worst = f32::NEG_INFINITY;
        for n in [Vec3::X, Vec3::Y, Vec3::Z] {
            for dir in crate::viewport::orbit_directions() {
                let cam = solidcraft_viewport::Camera::default().looking_from(dir);
                let proj = Proj { cam, vp: cam.view_proj(4.0 / 3.0, 100.0), rect, bounds: None };
                let h = cam.half_height() * 0.25;
                let (Some(q), Some(c), Some(side)) =
                    (offset_plane_quad(&proj, Vec3::ZERO, n, h), proj.to_screen(Vec3::ZERO), proj.to_screen(cam.basis().0 * h))
                else {
                    continue;
                };
                // The square's half diagonal on screen (an orthographic view), plus stroke and feathering.
                let limit = c.distance(side) * 2f32.sqrt() + 3.0;
                for p in crate::viewport::drawn_points(projected_polygon(&q, Color32::GRAY, Stroke::new(1.2, Color32::BLACK))) {
                    worst = worst.max(p.distance(c) - limit);
                }
            }
        }
        assert!(worst <= 0.0, "a vertex {worst} px past the square");
    }

    /// The manipulator snaps to the lines on screen. Through both halves of the 1 mm to 10 mm
    /// cross-fade that step is 1 mm, and clear of a fade it is `grid_step`'s minor.
    #[test]
    fn manipulator_snaps_follow_the_lines_on_screen() {
        let ctx = solidcraft_engine::view::GridDrawContext::default();
        let check = |hh: f64, label: &str| {
            let (drawn, fine) = solidcraft_engine::view::sketch_grid_step_with(hh, ctx);
            let snap = snap_step(hh, ctx);
            let (step, _) = ctx.grid_step(hh);
            assert!(
                (snap - drawn).abs() < 1e-12 && (fine - drawn).abs() < 1e-12,
                "{label}: half height {hh}, snap {snap}, drawn {drawn}, lattice {fine}, grid_step minor {step}"
            );
            (drawn, step)
        };
        let (drawn, step) = check(40.0, "clear of a fade");
        assert!((drawn - step).abs() < 1e-9 && (drawn - 1.0).abs() < 1e-9, "half height 40 draws the 1 mm lines, snap landed on {drawn}");
        let (drawn, step) = check(400.0, "clear of a fade");
        assert!((drawn - step).abs() < 1e-9 && (drawn - 10.0).abs() < 1e-9, "half height 400 draws the 10 mm lines, snap landed on {drawn}");
        let half = |coarse: bool| {
            (1..400).map(|h| h as f64).find(|hh| {
                let levels = solidcraft_engine::view::grid_levels(*hh);
                let partial = |minor: f64| levels.iter().any(|g| (g.minor - minor).abs() < 1e-6 && g.weight > 0.2 && g.weight < 0.8);
                let (step, _) = ctx.grid_step(*hh);
                partial(1.0) && partial(10.0) && (step - if coarse { 10.0 } else { 1.0 }).abs() < 1e-6
            })
        };
        let early = half(false).expect("the early half of the 1 mm and 10 mm cross-fade");
        let late = half(true).expect("the late half of the 1 mm and 10 mm cross-fade");
        let (drawn, step) = check(early, "early half");
        assert!((drawn - 1.0).abs() < 1e-6 && (step - 1.0).abs() < 1e-6, "early half height {early}: drawn {drawn}, grid_step minor {step}");
        let (drawn, step) = check(late, "late half");
        assert!((drawn - 1.0).abs() < 1e-6 && (step - 10.0).abs() < 1e-6, "late half height {late}: drawn {drawn}, grid_step minor {step}");
        let ladder = solidcraft_engine::view::GridLadder::sanitized(1.0, 5);
        let custom = solidcraft_engine::view::GridDrawContext { ladder, viewport_height_px: 0.0 };
        let (drawn, fine) = solidcraft_engine::view::sketch_grid_step_with(40.0, custom);
        let snap = snap_step(40.0, custom);
        let (step, _) = custom.grid_step(40.0);
        assert!(
            (snap - drawn).abs() < 1e-12 && (drawn - step).abs() < 1e-9 && (fine - drawn).abs() < 1e-12,
            "radix 5, half height 40: snap {snap}, drawn {drawn}, grid_step minor {step}"
        );
        assert!((snap - step / 5.0).abs() > 1e-6, "radix 5, half height 40: snap {snap} is minor/5");
    }

    #[test]
    fn length_fields_format_without_binary_noise() {
        assert_eq!(format_len(&solidcraft_engine::doc::Document::default(), 12.0), "12 mm");
        assert_eq!(format_len(&solidcraft_engine::doc::Document::default(), -2.5), "-2.5 mm");
        assert_eq!(format_len(&solidcraft_engine::doc::Document::default(), -0.0001), "-0.0001 mm");
        // A free drag or a variable radius writes no binary noise into the field (#15195).
        assert_eq!(format_len(&solidcraft_engine::doc::Document::default(), 2.8000000000000003), "2.8 mm");
        assert_eq!(format_len(&solidcraft_engine::doc::Document::default(), 0.1 + 0.2), "0.3 mm");
        assert_eq!(format_len(&solidcraft_engine::doc::Document::default(), 123456.78912), "123456.78912 mm");
        // Snapped drag residue and Length decimals (#9035, #9036).
        let noisy = (1.2_f64 / 0.2).round() * 0.2;
        assert_ne!(format!("{noisy}"), "1.2");
        assert_eq!(format_len_drag(&solidcraft_engine::doc::Document::default(), noisy, 0.2, 2), "1.20 mm");
        assert_eq!(format_len_drag(&solidcraft_engine::doc::Document::default(), noisy, 0.2, 1), "1.2 mm");
        // 0.125 and 0.254 are not powers of ten: one place fewer would write 0.13 and 0.25.
        assert_eq!(format_len_drag(&solidcraft_engine::doc::Document::default(), 0.125, 0.125, 2), "0.125 mm");
        assert_eq!(format_len_drag(&solidcraft_engine::doc::Document::default(), 0.254, 0.254, 2), "0.254 mm");
    }

    /// #6608: a canvas value box never covers the command window: it moves out of it.
    #[test]
    fn a_value_box_keeps_clear_of_the_command_window() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", serde_json::json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.step(&serde_json::json!({"start": "solid.move"})).unwrap();
        h.frames(6);
        let box_rect = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box");
        let window = h.app.viewport.dialog_rect.expect("the command window");
        // Drag the command window over the value box: the box must move out of it.
        let title = crate::scenario::handle_at("dialog:title").expect("the window's title");
        let dx = box_rect.center().x - 20.0 - window.left();
        h.call("ui.drag", serde_json::json!({"x0": title.x, "y0": title.y, "x1": title.x + dx, "y1": title.y, "steps": 8}));
        h.frames(6);
        let window = h.app.viewport.dialog_rect.unwrap();
        assert!(window.contains(box_rect.center()), "the window {window:?} did not reach the value box {box_rect:?}");
        let kept = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box");
        assert!(!kept.intersects(window), "the value box {kept:?} covers the command window {window:?}");
    }

    /// #6608: a value box that has to move out of the command window does not cover the
    /// manipulator's handles: when it covered a handle it took the press and the drag on a ring
    /// never reached the model.
    #[test]
    fn a_value_box_keeps_clear_of_the_handles() {
        let mut h = crate::scenario::Harness::new();
        h.run(&serde_json::json!([
            {"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 20, "width": 30, "height": 10}}},
            {"call": "ui.view", "params": {"view": "iso"}},
            {"start": "solid.move"},
            {"click": {"world": [10, 15, 10]}},
            {"key": "Enter"},
            {"start": "solid.move"},
            {"click": {"world": [10, 15, 10]}},
            {"drag": [{"gizmo": "x"}, {"gizmo": "x", "by": [20, 0, 0]}]},
            {"key": "Enter"},
            {"start": "solid.move"},
            {"click": {"world": [30, 15, 10]}}
        ]))
        .unwrap();
        let box_rect = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box");
        let handles = crate::scenario::handles("move_");
        assert!(!handles.is_empty(), "the triad drew no handles");
        for (name, p) in &handles {
            // A press takes a handle a few px off its line (the ball's is the widest).
            assert!(!box_rect.expand(crate::gizmo::HIT_TOLERANCE).contains(*p), "the value box {box_rect:?} covers the handle {name} at {p:?}");
        }
    }

    /// A box that lands on the command window moves out of it, whole, and a box that misses it
    /// stays where it is (#6608). A box that lands on the handles moves off them too, and one
    /// that cannot clear both keeps off the handles.
    #[test]
    fn a_value_box_moves_out_of_the_command_window() {
        let dialog = egui::Rect::from_min_size(egui::pos2(700.0, 200.0), egui::vec2(280.0, 300.0));
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let on_the_window = egui::Rect::from_min_size(egui::pos2(800.0, 350.0), egui::vec2(140.0, 24.0));
        let kept = clear_of_dialog(on_the_window, BoxPlace { dialog: Some(dialog), view: Some(view), handles: None, ..Default::default() });
        assert!(!kept.intersects(dialog), "the box {kept:?} still covers the window {dialog:?}");
        assert_eq!(kept.size(), on_the_window.size(), "the box keeps its size");
        let clear = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(140.0, 24.0));
        let place = BoxPlace { dialog: Some(dialog), view: Some(view), handles: None, ..Default::default() };
        assert_eq!(clear_of_dialog(clear, place), clear, "a box that misses the window stays");
    }

    /// #18722: a value box hung from a handle that left the drawing area is brought back inside
    /// it, whole, with no command window or handles to clear; one already inside stays.
    #[test]
    fn a_value_box_beyond_the_drawing_area_comes_back_inside() {
        let view = egui::Rect::from_min_size(egui::pos2(100.0, 40.0), egui::vec2(1000.0, 700.0));
        let place = BoxPlace { dialog: None, view: Some(view), handles: None, ..Default::default() };
        let size = egui::vec2(140.0, 24.0);
        for far in [egui::pos2(5000.0, 3000.0), egui::pos2(-900.0, -400.0), egui::pos2(1050.0, 300.0), egui::pos2(300.0, 735.0)] {
            let kept = clear_of_dialog(egui::Rect::from_min_size(far, size), place);
            assert!(view.contains_rect(kept), "the box at {far:?} stayed at {kept:?}, outside {view:?}");
            assert_eq!(kept.size(), size, "the box keeps its size");
        }
        let inside = egui::Rect::from_min_size(egui::pos2(300.0, 300.0), size);
        assert_eq!(clear_of_dialog(inside, place), inside, "a box inside stays where it is");
    }

    /// #32697: a value box hung from an edge out of view, or one that would sit on the ribbon, a
    /// panel or the History bar, comes back into the open part of the view, clear of them all,
    /// instead of to the window's edge under them, where it was out of reach. One in the open
    /// stays where it is.
    #[test]
    fn a_value_box_keeps_clear_of_the_ribbon_and_panels() {
        use crate::panel_runtime::{logical_rect, resolve_usable_region};
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        let ribbon = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1280.0, 160.0));
        let browser = egui::Rect::from_min_max(egui::pos2(8.0, 165.0), egui::pos2(256.0, 382.0));
        let history = egui::Rect::from_min_max(egui::pos2(8.0, 670.0), egui::pos2(1000.0, 712.0));
        let covers = [ribbon, browser, history];
        let open = resolve_usable_region(logical_rect(view), &covers.map(logical_rect)).expect("the open part of the view");
        let place = BoxPlace { view: Some(view), open: Some(&open), ..Default::default() };
        let size = egui::vec2(120.0, 26.0);
        // Over the ribbon, off the bottom left and the right of the window, on the Browser, on
        // the History bar.
        for at in [egui::pos2(180.0, 70.0), egui::pos2(-1500.0, 800.0), egui::pos2(1500.0, 300.0), egui::pos2(100.0, 300.0), egui::pos2(400.0, 690.0)]
        {
            let kept = clear_of_dialog(egui::Rect::from_min_size(at, size), place);
            assert!(view.contains_rect(kept), "the box at {at:?} stayed at {kept:?}, outside {view:?}");
            for cover in covers {
                assert!(!kept.intersects(cover), "the box at {at:?} went to {kept:?}, on {cover:?}");
            }
            assert_eq!(kept.size(), size, "the box keeps its size");
        }
        // Moved no further than it must: off the ribbon, just below it.
        let kept = clear_of_dialog(egui::Rect::from_min_size(egui::pos2(500.0, 140.0), size), place);
        assert_eq!(kept.min, egui::pos2(500.0, 160.0 + DIALOG_GAP), "the box went to {kept:?}");
        let open_box = egui::Rect::from_min_size(egui::pos2(500.0, 300.0), size);
        assert_eq!(clear_of_dialog(open_box, place), open_box, "a box in the open stays where it is");
    }

    /// Clearing a window next to an arrow must not clamp the field back onto that arrow,
    /// whichever viewport wall the window touches.
    #[test]
    fn a_value_box_clears_a_window_and_arrow_near_either_viewport_wall() {
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let dialog = egui::Rect::from_min_max(egui::pos2(720.0, 200.0), egui::pos2(1000.0, 500.0));
        let arrow = arrow_grab(egui::pos2(650.0, 330.0), egui::pos2(690.0, 350.0), 1.0);
        let field = egui::Rect::from_min_size(egui::pos2(704.0, 338.0), egui::vec2(140.0, 24.0));
        for mirror in [false, true] {
            let reflected = |r: egui::Rect| {
                if mirror {
                    egui::Rect::from_min_max(egui::pos2(view.right() - r.right(), r.top()), egui::pos2(view.right() - r.left(), r.bottom()))
                } else {
                    r
                }
            };
            let (dialog, arrow, field) = (reflected(dialog), reflected(arrow), reflected(field));
            assert!(field.intersects(dialog));
            let kept = clear_of_dialog(field, BoxPlace { dialog: Some(dialog), view: Some(view), handles: Some(arrow), ..Default::default() });
            assert!(view.contains_rect(kept), "viewport clamp: {kept:?}");
            assert!(!kept.intersects(dialog), "window clearance: {kept:?}, {dialog:?}");
            assert!(!kept.intersects(arrow), "tip/stem clearance: {kept:?}, {arrow:?}");
            assert_eq!(kept.size(), field.size());
        }
    }

    /// Opposite diagonal arrows can span the viewport as a union while leaving room between
    /// their actual hit regions. Clearing each separately keeps a visible tip draggable.
    #[test]
    fn opposite_arrow_regions_leave_usable_space_in_a_narrow_view() {
        let view = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1000.0, 700.0));
        let base = egui::pos2(500.0, 350.0);
        let tips = [egui::pos2(50.0, 5.0), egui::pos2(950.0, 695.0)];
        let handles = tips.map(|tip| arrow_grab(base, tip, 1.0));
        let field = egui::Rect::from_min_size(tips[1] + egui::vec2(14.0, -12.0), egui::vec2(140.0, 24.0));
        let kept = clear_of_dialog(field, BoxPlace { view: Some(view), handle_obstacles: &handles, ..Default::default() });
        assert!(view.contains_rect(kept), "field remains in the viewport: {kept:?}");
        for handle in handles {
            assert!(!kept.intersects(handle), "field {kept:?} covers actual arrow region {handle:?}");
        }
        assert_eq!(kept.size(), field.size());
    }

    /// Independent Chamfer/Pattern directions can leave space above the window only after
    /// moving left of the second arrow too. Every one-axis candidate is blocked here, while
    /// (750, 372)..(890, 396) leaves 4 px to that arrow and to the window. These are not
    /// opposite sides of one straight Extrude arrow.
    #[test]
    fn a_value_box_finds_corner_space_between_the_window_and_independent_arrows() {
        let view = egui::Rect::from_min_max(egui::pos2(320.0, 200.0), egui::pos2(1000.0, 700.0));
        let dialog = egui::Rect::from_min_max(egui::pos2(420.0, 400.0), egui::pos2(780.0, 700.0));
        let base = egui::pos2(900.0, 350.0);
        let tips = [egui::pos2(350.0, 205.0), egui::pos2(990.0, 695.0)];
        let handles = tips.map(|tip| arrow_grab(base, tip, 1.0));
        let field = egui::Rect::from_min_size(tips[1] + egui::vec2(14.0, -12.0), egui::vec2(140.0, 24.0));
        let kept = clear_of_dialog(field, BoxPlace { dialog: Some(dialog), view: Some(view), handle_obstacles: &handles, ..Default::default() });
        assert!(view.contains_rect(kept), "field remains in the viewport: {kept:?}");
        assert!(!kept.intersects(dialog), "field {kept:?} is hidden by the window {dialog:?}");
        for handle in handles {
            assert!(!kept.intersects(handle), "field {kept:?} covers an actual arrow region {handle:?}");
        }
        assert_eq!(kept.size(), field.size());
    }

    /// A dropped box stays while it is shown; once it is gone for a frame the next opens by its
    /// handle.
    #[test]
    fn a_dropped_box_is_forgotten_when_it_closes() {
        let ctx = egui::Context::default();
        let frame = |shown: bool| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                share_box_drag(ui.ctx());
                if shown {
                    let f = ui.ctx().cumulative_frame_nr();
                    ui.ctx().data_mut(|d| d.insert_temp(box_dropped_id().with("shown"), f));
                }
            });
            out.textures_delta.clear();
            dropped(&ctx)
        };
        frame(true);
        ctx.data_mut(|d| d.insert_temp(box_dropped_id(), Some(egui::pos2(300.0, 120.0))));
        assert_eq!(frame(true), Some(egui::pos2(300.0, 120.0)), "stays where dropped while shown");
        assert_eq!(frame(true), Some(egui::pos2(300.0, 120.0)));
        frame(false);
        assert_eq!(frame(true), None, "the next box opens by its handle");
    }

    /// Canvas value boxes sit under Preferences and Report a bug (#9016).
    #[test]
    fn a_value_box_draws_under_system_windows() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", serde_json::json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.step(&serde_json::json!({"start": "solid.move"})).unwrap();
        h.frames(6);
        let order = |h: &crate::scenario::Harness| {
            h.ctx.memory(|m| m.areas().visible_layer_ids().into_iter().find(|l| l.id == egui::Id::unique("sc_canvas_area")).map(|l| l.order))
        };
        assert_eq!(order(&h), Some(egui::Order::Background), "the value box belongs under system windows");
        h.call("ui.prefs", serde_json::json!({"open": "General"}));
        h.frames(3);
        let window = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_prefs"))).expect("Preferences");
        let box_rect = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box");
        assert!(order(&h) < Some(egui::Order::Middle), "Preferences draws over the value box");
        if window.intersects(box_rect) {
            assert!(
                h.ctx.memory(|m| m.layer_id_at(box_rect.center())).is_some_and(|l| l.id == egui::Id::unique("sc_prefs")),
                "Preferences covers the Distance box where they overlap"
            );
        }
    }

    fn moving_body() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", serde_json::json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.step(&serde_json::json!({"start": "solid.move"})).unwrap();
        h.frames(6);
        h
    }

    fn main_box(h: &crate::scenario::Harness) -> egui::Rect {
        h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box")
    }

    /// The value box drags by its frame, and stays.
    #[test]
    fn a_value_box_drags_by_its_frame_and_stays() {
        let mut h = moving_body();
        let first = main_box(&h);
        let from = egui::pos2(first.left() + 4.0, first.center().y);
        h.step(&serde_json::json!({"drag": [[from.x, from.y], [from.x - 80.0, from.y - 120.0]], "steps": 8})).unwrap();
        h.frames(10);
        let by = main_box(&h).min - first.min;
        assert!((by - egui::vec2(-80.0, -120.0)).length() < 3.0, "moved with the pointer: {by:?}");
        h.frames(10);
        assert!((main_box(&h).min - first.min - by).length() < 0.5, "and stays there");
    }

    /// #25569: dragging a value box quickly over the navigation bar or view compass keeps the
    /// bar idle and keeps buttons, compass tips, and tooltips quiet.
    #[test]
    fn dragging_a_value_box_over_the_navigation_bar_and_compass_keeps_them_idle() {
        let t = Tokens::get();
        let mut h = moving_body();
        h.app.preferences.navigation_bar.idle = crate::ui_kit::NavigationIdle::Fade;
        h.frame_with(vec![egui::Event::PointerMoved(egui::pos2(10.0, 10.0))]);

        let nav_outer = crate::scenario::rect_of("nav:outer").expect("navigation bar outer rect");
        let surface_rect = nav_outer;
        let display_rect = crate::scenario::rect_of("nav:slot:display").expect("Display button");
        let axis_x = crate::scenario::handle_at("axis_view:x").expect("view compass X tip");

        let nav_surface_alpha = |shapes: &[egui::epaint::ClippedShape]| -> u8 {
            let mut alpha = 0;
            for clipped in shapes {
                crate::ui_kit::test_support::each_shape(&clipped.shape, &mut |shape| {
                    if let egui::Shape::Rect(r) = shape
                        && r.rect == surface_rect
                        && r.fill.a() > 0
                    {
                        alpha = r.fill.a();
                    }
                });
            }
            alpha
        };
        let display_hovered_or_tipped = |shapes: &[egui::epaint::ClippedShape]| -> (bool, bool) {
            let mut hover_fill = false;
            let mut tip_text = false;
            for clipped in shapes {
                crate::ui_kit::test_support::each_shape(&clipped.shape, &mut |shape| {
                    if let egui::Shape::Rect(r) = shape
                        && r.rect == display_rect
                        && r.fill == t.nav_hover
                    {
                        hover_fill = true;
                    }
                    if let egui::Shape::Text(text) = shape
                        && text.galley.job.text == "Display"
                    {
                        tip_text = true;
                    }
                });
            }
            (hover_fill, tip_text)
        };

        let idle_alpha = nav_surface_alpha(&h.shapes);
        assert!(idle_alpha > 0, "navigation bar surface should be painted at idle opacity");

        // Grab the value box by its frame.
        let first = main_box(&h);
        let from = egui::pos2(first.left() + 4.0, first.center().y);
        h.frame_with(crate::ui_kit::test_support::pointer(from, true));

        // Jump straight onto the Display button and hold: the bar must not flash brighter and the
        // button must not highlight or open its tip.
        h.frame_with(vec![egui::Event::PointerMoved(display_rect.center())]);
        assert_eq!(nav_surface_alpha(&h.shapes), idle_alpha, "fast jump onto nav bar must keep idle opacity");
        assert_eq!(display_hovered_or_tipped(&h.shapes), (false, false));
        assert_eq!(h.output.cursor_icon, egui::CursorIcon::Grabbing);

        for _ in 0..60 {
            h.frame();
            assert_eq!(nav_surface_alpha(&h.shapes), idle_alpha, "holding drag over nav bar must stay idle");
            assert_eq!(display_hovered_or_tipped(&h.shapes), (false, false));
        }

        // Jump straight onto the view compass X tip: it must not highlight or wake the nav bar.
        h.frame_with(vec![egui::Event::PointerMoved(axis_x)]);
        assert_eq!(crate::scenario::count_of("axis_view_highlights"), Some(0.0), "compass tip must not highlight while dragging");
        assert_eq!(nav_surface_alpha(&h.shapes), idle_alpha, "dragging over compass must keep nav bar idle");
        assert_eq!(h.output.cursor_icon, egui::CursorIcon::Grabbing);

        // Jump back to Display and release on the same frame before the box catches up.
        h.frame_with(crate::ui_kit::test_support::pointer(display_rect.center(), false));
        assert_eq!(nav_surface_alpha(&h.shapes), idle_alpha, "release frame must not flash the nav bar");
        assert_eq!(display_hovered_or_tipped(&h.shapes), (false, false));
        assert_ne!(h.output.cursor_icon, egui::CursorIcon::PointingHand);
    }

    /// #25568: a value box dropped near the navigation bar docks to it. The next command's box
    /// opens there, it follows the bar when the window is resized, and dragged away it undocks.
    #[test]
    fn a_value_box_dropped_by_the_navigation_bar_docks_there_for_the_next_command() {
        let mut h = moving_body();
        let first = main_box(&h);
        let bar = crate::scenario::rect_of("nav:outer").expect("the navigation bar");
        let drag = |h: &mut crate::scenario::Harness, from: egui::Rect, to_min: egui::Pos2| {
            let at = egui::pos2(from.left() + 4.0, from.center().y);
            let to = at + (to_min - from.min);
            h.step(&serde_json::json!({"drag": [[at.x, at.y], [to.x, to.y]], "steps": 8})).unwrap();
            h.frames(10);
        };
        let docked_left =
            |b: egui::Rect, bar: egui::Rect| (b.right() - (bar.left() - DOCK_GAP)).abs() < 1.0 && (b.center().y - bar.center().y).abs() < 1.0;
        // Dropped a little left of the bar and above its middle: it snaps beside it.
        drag(&mut h, first, egui::pos2(bar.left() - first.width() - 14.0, bar.top() - 20.0));
        let docked = main_box(&h);
        assert_eq!(h.app.preferences.value_box_dock, "left", "docked by the bar's left side");
        assert!(docked_left(docked, bar), "beside the bar {bar:?}, level with it: {docked:?}");

        // The next command's box opens docked: another Move, then a Fillet, whose box is wider.
        let next = fresh_move_box(&mut h);
        assert!(docked_left(next, bar), "the next box opens docked by the bar {bar:?}: {next:?}");
        crate::dialogs::cancel(&mut h.app);
        h.frames(4);
        let st = h.app.session.world_state().unwrap();
        let p = Vec3::new(20.0, 0.0, 20.0);
        let index =
            st.body("Body1").unwrap().mesh().edges.iter().position(|e| e.windows(2).any(|w| p.dist_to_segment(w[0], w[1]) < 1e-9)).expect("an edge");
        h.app.session.selection = vec![Sel::Edge { body: "Body1".into(), index, point: p }];
        h.app.start("solid.fillet");
        h.frames(10);
        let fillet = main_box(&h);
        assert!(docked_left(fillet, bar) && !fillet.intersects(bar), "the Fillet box opens docked by the bar {bar:?}: {fillet:?}");
        crate::dialogs::cancel(&mut h.app);
        h.frames(4);
        let b = fresh_move_box(&mut h);
        assert!(docked_left(b, bar), "and Move again: {b:?}");

        // It follows the bar when the window changes size.
        h.call("ui.resize", serde_json::json!({"width": 1100, "height": 650}));
        h.frames(10);
        let (bar, b) = (crate::scenario::rect_of("nav:outer").expect("the navigation bar"), main_box(&h));
        assert!(docked_left(b, bar), "the docked box follows the bar {bar:?}: {b:?}");

        // Dragged away from the bar, it undocks and stays where it was dropped, and the next opens
        // by its handle again.
        let away = b.min - egui::vec2(150.0, 200.0);
        drag(&mut h, b, away);
        assert_eq!(h.app.preferences.value_box_dock, "", "undocked");
        assert!((main_box(&h).min - away).length() < 3.0, "where it was dropped: {:?}", main_box(&h));
        let next = fresh_move_box(&mut h);
        assert!(!docked_left(next, bar) && (next.min - away).length() > 3.0, "opens by its handle: {next:?}");
    }

    /// #25568: a docked side that would put the box over the bar (the bar in a corner of the
    /// view) or over the command window gives way to a clear side.
    #[test]
    fn a_docked_box_never_covers_the_bar_or_the_command_window() {
        let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 700.0));
        let size = egui::vec2(120.0, 30.0);
        let in_corner = egui::Rect::from_min_size(egui::pos2(8.0, 650.0), egui::vec2(400.0, 40.0));
        let (r, _) = BarDock::Left.clear_place(in_corner, size, view, BoxPlace::default()).expect("a clear side");
        assert!(!r.intersects(in_corner) && view.contains_rect(r), "{r:?}");
        let centred = egui::Rect::from_min_size(egui::pos2(300.0, 650.0), egui::vec2(400.0, 40.0));
        let (left, _) = BarDock::Left.place(centred, size, view);
        let dialog = left.expand(10.0);
        let (r, _) = BarDock::Left.clear_place(centred, size, view, BoxPlace { dialog: Some(dialog), ..Default::default() }).expect("a clear side");
        assert!(!r.intersects(dialog) && !r.intersects(centred), "{r:?}");
    }

    /// A dialog docked beside a bar at the bottom of the view sits level with its bottom and grows
    /// upward; beside a bar at the top, level with its top, growing downward; without room on its
    /// side it takes the other one, and with room on neither it is not docked.
    #[test]
    fn a_docked_dialog_sits_level_with_the_bars_outer_edge_on_a_side_with_room() {
        let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1200.0, 800.0));
        let size = egui::vec2(300.0, 400.0);
        let bottom = egui::Rect::from_min_size(egui::pos2(400.0, 740.0), egui::vec2(400.0, 40.0));
        let r = dialog_by_bar(bottom, view, BarDock::Left, size).unwrap();
        assert_eq!((r.right(), r.bottom(), r.size()), (bottom.left() - DOCK_GAP, bottom.bottom(), size));
        let r = dialog_by_bar(bottom, view, BarDock::Right, size).unwrap();
        assert_eq!((r.left(), r.bottom()), (bottom.right() + DOCK_GAP, bottom.bottom()));
        let top = egui::Rect::from_min_size(egui::pos2(400.0, 20.0), egui::vec2(400.0, 40.0));
        let r = dialog_by_bar(top, view, BarDock::Left, size).unwrap();
        assert_eq!((r.right(), r.top()), (top.left() - DOCK_GAP, top.top()));
        let in_corner = egui::Rect::from_min_size(egui::pos2(100.0, 740.0), egui::vec2(400.0, 40.0));
        let r = dialog_by_bar(in_corner, view, BarDock::Left, size).unwrap();
        assert_eq!(r.left(), in_corner.right() + DOCK_GAP, "no room on the left: the right");
        let narrow = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(700.0, 800.0));
        assert!(dialog_by_bar(egui::Rect::from_min_size(egui::pos2(150.0, 740.0), egui::vec2(400.0, 40.0)), narrow, BarDock::Left, size).is_none());
        assert_eq!(BarDock::from_pref("inward"), None, "only the bar's sides");
    }

    /// One frame in which `key` is pressed, with no frame of its own before or after it.
    fn press(h: &mut crate::scenario::Harness, key: egui::Key, modifiers: egui::Modifiers) {
        h.frame_with(vec![egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers }]);
    }

    /// Where the Move box opens on the selected body when nothing was dragged: Move started
    /// after a few frames with no box.
    fn fresh_move_box(h: &mut crate::scenario::Harness) -> egui::Rect {
        crate::dialogs::cancel(&mut h.app);
        h.frames(4);
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("solid.move");
        h.frames(6);
        main_box(h)
    }

    /// #22388: a dragged value box keeps its place only while its dialog is open. A box whose
    /// dialog closes and is replaced on the very next frame (Enter, then Move again at once; or
    /// Cancel and a new start between two frames) opens by its handle, not where the last was
    /// dropped.
    #[test]
    fn a_dragged_value_box_is_forgotten_when_the_next_opens_on_the_next_frame() {
        // Committed with Enter, then Move started again on the very next frame.
        let mut h = moving_body();
        let first = main_box(&h);
        let from = egui::pos2(first.left() + 4.0, first.center().y);
        h.step(&serde_json::json!({"drag": [[from.x, from.y], [from.x - 80.0, from.y - 120.0]], "steps": 8})).unwrap();
        h.frames(10);
        assert!((main_box(&h).min - first.min - egui::vec2(-80.0, -120.0)).length() < 3.0, "dragged: {first:?} -> {:?}", main_box(&h));
        let field = main_box(&h);
        h.step(&serde_json::json!({"click": [field.right() - 20.0, field.center().y]})).unwrap();
        h.step(&serde_json::json!({"key": "A", "cmd": true})).unwrap();
        h.step(&serde_json::json!({"text": "5"})).unwrap();
        press(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
        for _ in 0..120 {
            if h.app.dialog.is_none() {
                break;
            }
            h.frame();
        }
        assert!(h.app.dialog.is_none(), "Enter commits the move");
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("solid.move");
        h.frames(6);
        let next = main_box(&h);
        let docked = fresh_move_box(&mut h);
        assert!((next.min - docked.min).length() < 1.0, "the next box opens by its handle {docked:?}, not where the last was dropped: {next:?}");

        // Closed and started again between two frames: no frame without a box.
        let mut h = moving_body();
        let first = main_box(&h);
        let from = egui::pos2(first.left() + 4.0, first.center().y);
        h.step(&serde_json::json!({"drag": [[from.x, from.y], [from.x - 80.0, from.y - 120.0]], "steps": 8})).unwrap();
        h.frames(10);
        assert!((main_box(&h).min - first.min - egui::vec2(-80.0, -120.0)).length() < 3.0, "dragged");
        crate::dialogs::cancel(&mut h.app);
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("solid.move");
        h.frames(6);
        let next = main_box(&h);
        assert!((next.min - first.min).length() < 1.0, "the next box opens by its handle {first:?}, not where the last was dropped: {next:?}");
    }

    /// A press in the value field focuses it rather than dragging the box.
    #[test]
    fn a_click_in_the_value_field_focuses_it() {
        let mut h = moving_body();
        let first = main_box(&h);
        h.step(&serde_json::json!({"click": [first.right() - 20.0, first.center().y]})).unwrap();
        h.frames(4);
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_canvas_value")));
        assert_eq!(dropped(&h.ctx), None, "not dragged");
        assert!((main_box(&h).min - first.min).length() < 0.5);
    }

    /// #25029: with a second view open (Ctrl+T), a value typed in a command's box goes in once,
    /// with the views in sub-tabs or side by side. Every tile draws the manipulator, but only the
    /// focused one has the box: a second box would share the field's id and take each key again.
    #[test]
    fn a_value_box_types_once_with_a_second_view_open() {
        use solidcraft_engine::doc::naming;
        // The top face's middle, and the edge along the top's front.
        let (top, front) = (Vec3::new(20.0, 15.0, 20.0), Vec3::new(20.0, 0.0, 20.0));
        let cases = [("solid.offset_face", "-5"), ("solid.fillet", "3"), ("solid.extrude", "-5")];
        let mut doubled = Vec::new();
        for ((cmd, typed), tiled) in cases.into_iter().flat_map(|c| [(c, false), (c, true)]) {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", serde_json::json!({"length": 40, "width": 30, "height": 20})).unwrap();
            h.app.run("tab.view.open", serde_json::json!({"kind": "model"})).unwrap();
            if tiled {
                crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide);
            }
            h.settle();
            let case = format!("{cmd}, {}", if tiled { "side by side" } else { "in sub-tabs" });
            assert_eq!(h.app.viewport.cards.len(), usize::from(tiled), "{case}: the other view is a card beside the focused one when tiled");
            let state = h.app.session.model.state();
            let body = state.body("Body1").unwrap();
            h.app.session.selection = if cmd == "solid.fillet" {
                let m = body.mesh();
                let index = m.edges.iter().position(|e| e.windows(2).any(|w| front.dist_to_segment(w[0], w[1]) < 1e-9)).unwrap();
                vec![Sel::Edge { body: "Body1".into(), index, point: front }]
            } else {
                let name = naming::face_name_at_body(body, top).unwrap();
                let (index, _) = naming::face_on_body(body, &name, top).unwrap();
                vec![Sel::Face { body: "Body1".into(), index, point: top }]
            };
            h.step(&serde_json::json!({"start": cmd})).unwrap();
            h.frames(6);
            if h.ctx.memory(|m| m.focused()) != Some(egui::Id::unique("sc_canvas_value")) {
                doubled.push(format!("{case}: the box does not take the keyboard"));
                continue;
            }
            h.step(&serde_json::json!({"text": typed})).unwrap();
            h.frames(2);
            let d = h.app.dialog.as_mut().expect("the command window");
            let value = d.primary().map(|(_, _, v)| v.clone());
            if value.as_deref() != Some(typed) {
                doubled.push(format!("{case}: typed {typed:?}, got {value:?}"));
            }
        }
        assert!(doubled.is_empty(), "each key goes in once: {doubled:#?}");
    }

    /// #25902: a distance box that overlaps a small handle stays next to that handle. It must
    /// not slide across the view to sit against the command window, which is what happened
    /// when the window's far side was tried before the short slide off the handle.
    #[test]
    fn a_value_box_overlapping_a_small_handle_stays_next_to_it() {
        let view = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1600.0, 1000.0));
        let dialog = egui::Rect::from_min_max(egui::pos2(1280.0, 80.0), egui::pos2(1560.0, 820.0));
        let from = egui::pos2(420.0, 520.0);
        let tip = egui::pos2(640.0, 400.0);
        let size = vec2(180.0, 28.0);
        let field = egui::Rect::from_min_size(tip + vec2(14.0, -12.0), size);
        // The taper handle, 40 px to the screen-right of the tip, inside the old box.
        let taper = egui::Rect::from_center_size(tip + vec2(36.0, 0.0), vec2(16.0, 16.0));
        let grab = arrow_grab(from, tip, 1.0);
        assert!(field.intersects(taper), "the case overlaps the handle: {field:?} {taper:?}");
        assert!(!field.intersects(dialog));
        let handles = [grab, taper];
        let kept = clear_of_dialog(field, BoxPlace { dialog: Some(dialog), view: Some(view), handle_obstacles: &handles, ..Default::default() });
        assert!(view.contains_rect(kept), "{kept:?}");
        assert!(!kept.intersects(dialog), "the box {kept:?} sits on the command window {dialog:?}");
        assert!(!kept.intersects(taper), "the box {kept:?} still covers the handle {taper:?}");
        assert!(!kept.intersects(grab), "the box {kept:?} still covers the arrow {grab:?}");
        assert!(kept.center().distance(tip) < 220.0, "the box {kept:?} left the arrow tip {tip:?}");
        assert_eq!(kept.size(), size);
    }

    /// #25902: on the top, front and right planes, in an angled view and in perspective, the
    /// extrude distance box stays by the arrow tip rather than against the command window.
    #[test]
    fn the_extrude_distance_box_stays_by_the_arrow_on_every_origin_plane() {
        for plane in ["XY", "XZ", "YZ"] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("sketch.create", serde_json::json!({"plane": plane, "name": "Disc"})).unwrap();
            h.app.run("sketch.circle.center", serde_json::json!({"center": [0, 0], "radius": 15})).unwrap();
            h.app.run("sketch.finish", serde_json::json!({})).unwrap();
            h.app.run("solid.extrude", serde_json::json!({"sketch": "Disc", "distance": "40 mm", "operation": "new", "name": "Depth"})).unwrap();
            h.frames(4);
            h.step(&serde_json::json!({"call": "ui.editFeature", "params": {"feature": "Depth"}})).unwrap();
            for (fov, back) in [(0.0, Vec3::new(1.0, -1.0, 1.0)), (0.6, Vec3::new(1.0, -0.25, 0.35)), (0.0, Vec3::new(-0.3, -1.0, 0.45))] {
                let mut cam = h.app.cam.looking_from(back);
                cam.target = Vec3::ZERO;
                cam.distance = 180.0;
                cam.fov = fov;
                h.app.cam = cam;
                h.frames(4);
                let tip = crate::scenario::handle_at("arrow").unwrap_or_else(|| panic!("{plane} from {back:?}: no arrow"));
                let field = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).unwrap_or_else(|| panic!("{plane}: no distance box"));
                let base = h.at(&serde_json::json!({"world": [0, 0, 0]})).map(|p| egui::pos2(p[0] as f32, p[1] as f32)).unwrap();
                let grab = arrow_grab(base, tip, 1.0);
                assert!(!field.intersects(grab.expand(4.0)), "{plane} fov {fov} from {back:?}: the box {field:?} covers the arrow {grab:?}");
                assert!(field.center().distance(tip) < 260.0, "{plane} fov {fov} from {back:?}: the box {field:?} is far from the tip {tip:?}");
                if let Some(window) = h.app.viewport.dialog_rect {
                    assert!(!field.intersects(window), "{plane}: the box {field:?} covers the command window {window:?}");
                }
            }
        }
    }

    /// A box placed past an arrow keeps clear of where a press takes the arrow, whichever way the
    /// arrow points on screen, however long it is.
    #[test]
    fn a_box_past_an_arrow_keeps_clear_of_its_grab() {
        let size = vec2(132.0, 24.0);
        let ts = egui::pos2(500.0, 400.0);
        for k in 0..32 {
            let a = k as f32 * std::f32::consts::TAU / 32.0;
            for (len, scale) in [0.0, 40.0, 120.0].into_iter().flat_map(|len| [(len, 1.0), (len, 2.0)]) {
                let from = ts - vec2(a.det_cos(), a.det_sin()) * len;
                let rect = past_arrow(from, ts, size, scale);
                assert!((rect.size() - size).length() < 1e-3, "{rect:?}");
                let grab = arrow_grab(from, ts, scale).expand(ARROW_BOX_GAP - 0.5);
                assert!(!rect.intersects(grab), "angle {a}, length {len}, scale {scale}: the box {rect:?} meets the arrow's grab {grab:?}");
            }
        }
    }

    /// #8717: Section Analysis's distance box sits clear of its arrow, so a press meant for the
    /// arrow takes the arrow: at close, typical and far zooms, from the side and at a slant.
    #[test]
    fn the_section_box_keeps_clear_of_its_arrow() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.session.selection = vec![Sel::Plane { name: "XY".into(), feature: None }];
        h.app.start("inspect.section");
        for view in [cad_values::Vec3::new(1.0, -1.0, 1.0), cad_values::Vec3::new(0.0, -1.0, 0.0), cad_values::Vec3::new(-1.0, -0.3, 0.4)] {
            for distance in [60.0, 150.0, 400.0, 1200.0] {
                let mut cam = h.app.cam.looking_from(view);
                cam.target = cad_values::Vec3::ZERO;
                cam.distance = distance;
                h.app.cam = cam;
                h.frames(4);
                let tip = crate::scenario::handle_at("arrow").expect("the section's arrow");
                let base = h.at(&serde_json::json!({"world": [0, 0, 0]})).map(|p| egui::pos2(p[0] as f32, p[1] as f32)).unwrap();
                let field = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the distance box");
                let grab = arrow_grab(base, tip, 1.0);
                assert!(!field.intersects(grab.expand(ARROW_STEM_REACH)), "view {view:?} at {distance}: the box {field:?} meets the arrow {grab:?}");
            }
        }
    }

    /// A box that would cover a handle moves off it, and one that cannot clear both the window
    /// and the handles keeps off the handles: the handle takes the press (#6608).
    #[test]
    fn a_value_box_moves_out_of_the_handles() {
        let dialog = egui::Rect::from_min_size(egui::pos2(700.0, 200.0), egui::vec2(280.0, 300.0));
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let handles = egui::Rect::from_min_size(egui::pos2(500.0, 300.0), egui::vec2(120.0, 120.0));
        let on_the_handles = egui::Rect::from_min_size(egui::pos2(540.0, 340.0), egui::vec2(140.0, 24.0));
        let kept = clear_of_dialog(on_the_handles, BoxPlace { dialog: Some(dialog), view: Some(view), handles: Some(handles), ..Default::default() });
        assert!(!kept.intersects(handles), "the box {kept:?} still covers the handles {handles:?}");
        assert_eq!(kept.size(), on_the_handles.size(), "the box keeps its size");
        // The window and the handles side by side: no side clears both, so the box keeps off
        // the handles and covers the window instead.
        let side_by_side = egui::Rect::from_min_size(egui::pos2(560.0, 340.0), egui::vec2(280.0, 24.0));
        let kept = clear_of_dialog(side_by_side, BoxPlace { dialog: Some(dialog), view: Some(view), handles: Some(handles), ..Default::default() });
        assert!(!kept.intersects(handles), "the box {kept:?} still covers the handles {handles:?}");
    }

    #[test]
    fn the_path_plane_handle_reads_and_finds_positions_along_its_screen_path() {
        // An L on the screen: right from (0, 0) to (100, 0) for positions 0 to 0.5, then down to
        // (100, 100) for 0.5 to 1 (#26900).
        let path = [(0.0, Some(egui::pos2(0.0, 0.0))), (0.5, Some(egui::pos2(100.0, 0.0))), (1.0, Some(egui::pos2(100.0, 100.0)))];
        assert_eq!(path_point_at(&path, 0.25), Some(egui::pos2(50.0, 0.0)));
        assert_eq!(path_point_at(&path, 0.75), Some(egui::pos2(100.0, 50.0)));
        // Past either end, the handle stays on that end.
        assert_eq!(path_point_at(&path, -1.0), Some(egui::pos2(0.0, 0.0)));
        assert_eq!(path_point_at(&path, 2.0), Some(egui::pos2(100.0, 100.0)));
        // The pointer finds the nearest point of the nearest segment, as a position between that
        // segment's samples, and off an end it finds that end.
        assert_eq!(path_position_near(&path, egui::pos2(50.0, -20.0)), Some(0.25));
        assert_eq!(path_position_near(&path, egui::pos2(130.0, 50.0)), Some(0.75));
        assert_eq!(path_position_near(&path, egui::pos2(-30.0, -30.0)), Some(0.0));
        // A path of fewer than two samples has no segment to find a position on.
        assert_eq!(path_position_near(&path[..1], egui::pos2(0.0, 0.0)), None);
        assert_eq!(path_point_at(&[], 0.5), None);
        // With the corner sample off screen (behind the eye), neither leg is drawn through it:
        // no handle along either leg, and the pointer finds nothing there.
        let hidden = [path[0], (0.5, None), path[2]];
        assert_eq!(path_point_at(&hidden, 0.25), None);
        assert_eq!(path_point_at(&hidden, 0.75), None);
        assert_eq!(path_point_at(&hidden, 0.0), Some(egui::pos2(0.0, 0.0)));
        // A sample on screen is its own point, though the one before it is hidden.
        assert_eq!(path_point_at(&hidden, 1.0), Some(egui::pos2(100.0, 100.0)));
        assert_eq!(path_position_near(&hidden, egui::pos2(50.0, -20.0)), None);
        // A weld's From/To arrow on a closed square, 400 round, stays on its own side of the seam:
        // at the path's end it does not jump to the start under the same pointer, and back.
        let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0), (0.0, 0.0)];
        let square: Vec<(f64, Option<Pos2>)> = corners.iter().enumerate().map(|(k, (x, y))| (100.0 * k as f64, Some(egui::pos2(*x, *y)))).collect();
        let seam = egui::pos2(0.0, 0.0);
        assert_eq!(path_drag_to(&square, 390.0, 100.0, seam), Some(400.0));
        assert_eq!(path_drag_to(&square, 10.0, 100.0, seam), Some(0.0));
        // The box to skip a tack is on the weld: 18 + 7 up and 7 across is 26 from the tack's middle.
        let tack = egui::pos2(50.0, 50.0);
        let tick = section_checkbox(tack, tack);
        assert!([tick.left_top(), tick.right_top()].into_iter().all(|c| to_segment(c, tack, tack) <= RUN_REACH));
    }
}

#[cfg(test)]
mod taper_limit_tests {
    use super::{taper_limits, taper_radii};
    use cad_geom::det::DetMath;
    use cad_values::{Loop2, Region2, Vec2};
    use solidcraft_engine::geom::prelude::*;

    /// #1602: a drag stops just short of the taper that closes the profile, either way.
    #[test]
    fn a_taper_drag_stops_before_the_profile_closes() {
        let close = |a: f64, b: f64| (a - b).abs() < 0.05;
        let deg = |r: f64, h: f64| (0.99 * r / h).det_atan().to_degrees();
        // A 10 × 4 rectangle 26 high: going in closes at its half width; going out never does.
        let rect = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 4.0), Vec2::new(0.0, 4.0)]),
            holes: Vec::new(),
        };
        let (lo, hi) = taper_limits(taper_radii(&[&rect]), 26.0);
        assert!(close(lo, -deg(2.0, 26.0)) && hi == 89.0, "{lo} {hi}");
        // A ring 10 to 6, 10 high: in, its 4 mm wall; out, its hole of radius 6.
        let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, 10.0), holes: vec![Loop2::circle(Vec2::ZERO, 6.0).reversed()] };
        let (lo, hi) = taper_limits(taper_radii(&[&ring]), 10.0);
        assert!(close(lo, -deg(2.0, 10.0)) && close(hi, deg(6.0, 10.0)), "{lo} {hi}");
        // The tightest of several profiles; no profile or no height, no limit.
        let (lo, _) = taper_limits(taper_radii(&[&ring, &rect]), 10.0);
        assert!(close(lo, -deg(2.0, 10.0)));
        assert_eq!(taper_limits(taper_radii(&[]), 10.0), (-89.0, 89.0));
        assert_eq!(taper_limits(taper_radii(&[&rect]), 0.0), (-89.0, 89.0));
    }
}

/// The extent arrows of a rectangular pattern's directions and their colours (#8523).
#[cfg(test)]
mod pattern_arrow_tests {
    use super::*;

    /// A pattern direction's extent arrows (#8523): all ahead unless centred; centred with
    /// Quantity and Extent each side shows its own share (Quantity 4: two steps ahead, one
    /// behind), with Spacing and Extent half each way; Flip and Left turn the arrows round.
    #[test]
    fn pattern_extent_arrows_show_each_sides_share() {
        use serde_json::json;
        let doc = solidcraft_engine::doc::Document::new("Arrows");
        let extra = |v: serde_json::Value| v.as_object().cloned().unwrap_or_default();
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-12 && (a.1 - b.1).abs() < 1e-12;
        let count_extent = extra(json!({"distance1": "count_extent"}));
        assert_eq!(extent_sides(&doc, &count_extent, 0, "4"), (1.0, 0.0));
        let centred = extra(json!({"distance1": "count_extent", "alignment": "center"}));
        assert!(near(extent_sides(&doc, &centred, 0, "4"), (2.0 / 3.0, 1.0 / 3.0)));
        assert!(near(extent_sides(&doc, &centred, 0, "5"), (0.5, 0.5)));
        // Flip sends the extra step the other way, and the arrow with it: still two ahead.
        let flipped = extra(json!({"distance1": "count_extent", "alignment": "center", "reversed": true}));
        assert!(near(extent_sides(&doc, &flipped, 0, "4"), (2.0 / 3.0, 1.0 / 3.0)));
        assert_eq!(pattern_heading(&flipped, 0), -1.0);
        assert_eq!(pattern_heading(&extra(json!({"alignment": "left"})), 0), -1.0);
        assert_eq!(pattern_heading(&extra(json!({})), 0), 1.0);
        // A count that doesn't read yet keeps the whole arrow ahead.
        assert_eq!(extent_sides(&doc, &centred, 0, "nope"), (1.0, 0.0));
        let spacing_extent = extra(json!({"distance2": "spacing_extent", "alignment2": "center"}));
        assert_eq!(extent_sides(&doc, &spacing_extent, 1, ""), (0.5, 0.5));
        assert_eq!(extent_sides(&doc, &spacing_extent, 0, ""), (1.0, 0.0));
    }

    /// A spacing list's arrow reaches the last copy on each side: 10; 20; 30 mm with Quantity 5
    /// reach 70 mm ahead, centred 30 mm each way; Flip keeps it ahead of the turned arrow.
    #[test]
    fn a_spacing_list_arrow_reaches_the_last_copy_each_way() {
        use serde_json::json;
        let doc = solidcraft_engine::doc::Document::new("Arrows");
        let extra = |v: serde_json::Value| v.as_object().cloned().unwrap_or_default();
        let list = "10 mm; 20 mm; 30 mm";
        assert_eq!(list_reach(&doc, &extra(json!({"distance1": "count_list"})), 0, "5", list), Some((70.0, 0.0)));
        assert_eq!(list_reach(&doc, &extra(json!({"distance1": "count_list", "reversed": true})), 0, "5", list), Some((70.0, 0.0)));
        let centred = extra(json!({"distance2": "count_list", "alignment2": "center"}));
        assert_eq!(list_reach(&doc, &centred, 1, "5", list), Some((30.0, 30.0)));
        assert_eq!(list_reach(&doc, &centred, 1, "4", list), Some((30.0, 10.0)));
        assert_eq!(list_reach(&doc, &centred, 1, "5", ""), None);
        assert_eq!(list_reach(&doc, &centred, 1, "nope", list), None);
    }

    /// The second arrow's colour follows the theme's: another hue at the same lightness, and a
    /// grey made lighter or darker; the arrow the other way is the same colour, faded.
    #[test]
    fn a_second_arrow_takes_its_colour_from_the_first() {
        let blue = Color32::from_rgb(40, 110, 220);
        let second = second_ink(blue);
        assert_ne!(second, blue);
        let (a, b) = (egui::ecolor::Hsva::from(blue), egui::ecolor::Hsva::from(second));
        assert!((a.v - b.v).abs() < 0.02 && (a.s - b.s).abs() < 0.02, "{a:?} {b:?}");
        for grey in [Color32::from_gray(60), Color32::from_gray(200)] {
            assert_ne!(second_ink(grey), grey);
        }
        assert!(behind_ink(blue).a() < blue.a());
    }
}

#[cfg(test)]
#[path = "canvas_edge_sides_tests.rs"]
mod edge_sides_tests;
