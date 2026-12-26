//! Point clouds in Move/Copy (#8609): what the Object row's Point Clouds picks, moves, shows and
//! runs. A cloud moves by its placement, so it has no Move feature and is never copied.

use std::ops::ControlFlow;

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::{Mat, apply_point, is_identity, mat_inverse, mat_mul};
use solidcraft_engine::geom::Aabb3;

use super::{
    OBJECT_CLOUDS, PLACEMENT_POINTS, ROTATE, check_no_inline_defs, items, made, matrix_rows, object, params, sel_point, set_object, transform,
    typed_pivot,
};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::selection::{BODY_OR_FEATURE, CLOUD_POINTS, ORIGIN};

/// Whether an input takes [`PLACEMENT_POINTS`], with a scan's points or without (`set_accepts`).
pub(crate) fn takes_placement_points(accept: crate::selection::Accept) -> bool {
    accept & !CLOUD_POINTS == PLACEMENT_POINTS
}

/// What the inputs take with Object on `o`. Selection takes a cloud's points only while point
/// clouds move: otherwise a scan in front of a body would take the click meant for the body.
pub(super) fn set_accepts(d: &mut Dialog, o: usize) {
    if let Some(input) = d.inputs.first_mut() {
        input.accept = if o == OBJECT_CLOUDS { CLOUD_POINTS } else { BODY_OR_FEATURE };
    }
    // So do the points a cloud is moved by (From, To, Point and the pivots, which all take the
    // origin): a cloud has no vertex of its own to pick.
    for input in d.inputs.iter_mut().skip(1).filter(|i| i.accept & ORIGIN != 0) {
        if o == OBJECT_CLOUDS {
            input.accept |= CLOUD_POINTS;
        } else {
            input.accept &= !CLOUD_POINTS;
        }
    }
}

/// The point clouds picked, by id, each once (a pick of any of its points stands for it).
pub(crate) fn clouds(d: &Dialog) -> Vec<ObjectId> {
    let mut out = Vec::new();
    for s in items(d, 0) {
        if let Sel::PointCloudPoint { cloud, .. } = s
            && !out.contains(cloud)
        {
            out.push(*cloud);
        }
    }
    out
}

/// Whether point clouds are what moves, and then alone: any other pick goes. While anything else
/// moves the clouds picked go instead. Asked at every frame, as a new move type's Selection starts
/// on bodies (`inputs`).
pub(super) fn alone(d: &mut Dialog) -> bool {
    let picks = items(d, 0);
    let point_clouds = picks.iter().any(|s| matches!(s, Sel::PointCloudPoint { .. }));
    let others = picks.iter().any(|s| matches!(s, Sel::Occurrence { .. } | Sel::Body { .. } | Sel::Feature { .. }));
    let move_clouds = object(d) == OBJECT_CLOUDS || (point_clouds && !others);
    if let Some(input) = d.inputs.first_mut() {
        input.items.retain(|s| matches!(s, Sel::PointCloudPoint { .. }) == move_clouds);
    }
    if move_clouds {
        set_object(d, OBJECT_CLOUDS);
    }
    move_clouds
}

/// What a pick into Selection becomes where a point cloud is picked or moves (`Break`), or the
/// pick, for the other kinds to answer. A cloud is picked once, by whichever of its points; it
/// moves only beside other clouds. Another point of a picked cloud stands for the pick it already
/// has, so the click takes the cloud out, as a second click on a body does.
pub(super) fn admit(d: &Dialog, sel: Sel) -> ControlFlow<Option<Sel>, Sel> {
    if let Sel::PointCloudPoint { cloud, .. } = &sel {
        let picks = items(d, 0);
        if picks.iter().any(|p| !matches!(p, Sel::PointCloudPoint { .. })) {
            return ControlFlow::Break(None);
        }
        let had = picks.iter().find(|p| matches!(p, Sel::PointCloudPoint { cloud: c, .. } if c == cloud)).cloned();
        return ControlFlow::Break(had.or(Some(sel)));
    }
    if object(d) == OBJECT_CLOUDS || !clouds(d).is_empty() { ControlFlow::Break(None) } else { ControlFlow::Continue(sel) }
}

/// Clouds and bodies don't stand for each other: switching Object to or from clouds starts empty.
pub(super) fn start_empty(d: &mut Dialog, o: usize) {
    if (o == OBJECT_CLOUDS || object(d) == OBJECT_CLOUDS)
        && let Some(input) = d.inputs.first_mut()
    {
        input.items.clear();
    }
}

/// Adds the picked clouds to `bb`, in the world, where they are before this move.
pub(super) fn add_bounds(app: &SolveApp, d: &Dialog, bb: &mut Aabb3) {
    for id in clouds(d) {
        let corners = app.session.doc.point_clouds.iter().find(|c| c.id == id).and_then(|c| c.world_corners());
        for p in corners.into_iter().flatten() {
            bb.add(p);
        }
    }
}

/// Rotate's typed Pivot X, Y and Z, by label, as typed; none while a picked Pivot stands in for
/// them (`super::rotate_pivot`).
fn typed_pivot_fields(app: &SolveApp, d: &Dialog) -> Vec<(&'static str, String)> {
    if !matches!(d.kind, Kind::Move { mode: ROTATE, .. }) || sel_point(app, d, items(d, 2).first()).is_some() {
        return Vec::new();
    }
    ["Pivot X", "Pivot Y", "Pivot Z"].into_iter().zip(typed_pivot(&d.extra)).collect()
}

/// What OK runs for the point clouds picked: each is placed anew (`pointcloud.edit`'s `matrix`),
/// moved by the whole move from where it stands. The placement is numbers, so a value that names
/// a parameter is refused rather than kept as its value now. Nothing when the move moves nothing.
pub(super) fn commands(app: &SolveApp, d: &Dialog) -> Result<Vec<(String, Value)>, String> {
    check_no_inline_defs(d)?;
    let pivot = typed_pivot_fields(app, d);
    for (label, text) in &pivot {
        crate::length_input::no_definition(text, label)?;
    }
    // Read as typed: Point to Position and a turn about two axes are worked out into numbers. What
    // the move type doesn't read holds a plain zero.
    let Kind::Move { x, y, z, rx, ry, rz, angle, .. } = &d.kind else { return Err("not a move".into()) };
    let mut typed = [x, y, z, rx, ry, rz, angle].into_iter().chain(pivot.iter().map(|(_, text)| text));
    if typed.any(|text| !solidcraft_engine::doc::expr::references(text).is_empty()) {
        return Err(solidcraft_ui_text::tr_by_id("move.cloud_no_parameters").to_string());
    }
    let p = params(app, d)?;
    let m = transform(app, &p)?;
    if is_identity(&m) {
        return Ok(Vec::new());
    }
    Ok(clouds(d)
        .into_iter()
        .filter_map(|id| app.session.doc.point_clouds.iter().find(|c| c.id == id))
        .map(|c| ("pointcloud.edit".to_string(), json!({ "cloud": c.id, "matrix": matrix_rows(&mat_mul(&m, &c.transform)), "tolerance": 1e-6 })))
        .collect())
}

/// Whether the open Move/Copy dialog moves point cloud `id`.
pub(crate) fn moves_cloud(app: &SolveApp, id: ObjectId) -> bool {
    app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Move { .. }) && clouds(d).contains(&id))
}

/// [`super::current_move`] for point cloud `id`, which Move/Copy alone moves: Align has no clouds.
fn current_cloud_move(app: &SolveApp, id: ObjectId) -> Option<Mat> {
    let d = app.dialog.as_ref().filter(|_| moves_cloud(app, id))?;
    made(app, d)
}

/// [`super::from_shown`] for a point picked on a cloud this dialog moves.
pub(super) fn from_shown(app: &SolveApp, sel: Sel) -> Sel {
    let Sel::PointCloudPoint { cloud, index, point } = sel else { return sel };
    let back = current_cloud_move(app, cloud).and_then(|m| mat_inverse(&m));
    Sel::PointCloudPoint { cloud, index, point: back.map_or(point, |back| apply_point(&back, point)) }
}

/// Whether `s` is a point that stands for a whole cloud the open Move/Copy dialog moves (a pick in
/// Selection), so the view marks no point. One picked to move by (From, To, Point or a pivot) is
/// marked where it was kept, as a body's vertex is (see [`super::from_shown`]).
pub(crate) fn stands_for_cloud(app: &SolveApp, s: &Sel) -> bool {
    let Sel::PointCloudPoint { cloud, .. } = s else { return false };
    moves_cloud(app, *cloud) && !app.dialog.as_ref().is_some_and(|d| d.inputs.iter().skip(1).any(|i| i.items.contains(s)))
}

/// The item a row of input `input` lights in the view while the pointer is over it: a moved
/// cloud's row in Selection, the point it was picked by where the view shows the cloud now.
pub(crate) fn row_item(app: &SolveApp, input: usize, item: &Sel) -> Sel {
    if input == 0
        && let Sel::PointCloudPoint { cloud, index, .. } = item
        && moves_cloud(app, *cloud)
        && let Some(c) = app.session.doc.point_clouds.iter().find(|c| c.id == *cloud)
        && let Some(point) = crate::point_clouds::shown(app, c).world_point(*index)
    {
        return Sel::PointCloudPoint { cloud: *cloud, index: *index, point };
    }
    item.clone()
}

/// Where the open Move/Copy dialog shows point cloud `id` while it moves it: its placement moved
/// by the move as it stands (the earlier types' and the current one's), or `None` when the dialog
/// doesn't move it or the move doesn't evaluate. The view draws the cloud there (`point_clouds`).
pub(crate) fn cloud_preview(app: &SolveApp, id: ObjectId) -> Option<Mat> {
    if !moves_cloud(app, id) {
        return None;
    }
    let d = app.dialog.as_ref()?;
    let m = transform(app, &params(app, d).ok()?).ok()?;
    let c = app.session.doc.point_clouds.iter().find(|c| c.id == id)?;
    Some(mat_mul(&m, &c.transform))
}

/// Move/Copy opened on point cloud `id` (from its Browser menu): Object is Point Clouds, and the
/// cloud is picked by its first point.
pub(crate) fn open_on_cloud(app: &mut SolveApp, id: ObjectId) {
    let Some(point) = app.session.doc.point_clouds.iter().find(|c| c.id == id).and_then(|c| c.world_point(0)) else { return };
    crate::dialogs::cancel(app);
    app.tool = None;
    let Some(mut d) = crate::dialogs::Dialog::for_command(app, "solid.move") else { return };
    set_object(&mut d, OBJECT_CLOUDS);
    if let Some(input) = d.inputs.first_mut() {
        input.items = vec![Sel::PointCloudPoint { cloud: id, index: 0, point }];
    }
    d.active = 0;
    let _ = app.session.execute("select.clear", &json!({}));
    app.dialog = Some(d);
}
