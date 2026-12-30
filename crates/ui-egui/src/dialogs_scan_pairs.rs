//! Align Scan by pairs of points (#14354): the pairs picked so far, the one being picked, and
//! their distances. A pair is a place on the scan and the same place on a part that stays.
//!
//! Two pick boxes hold the pair being picked; [`PairDraft::list`] holds them all. Nothing drops a
//! pair but Remove Pair. The scan is shown where it is while a pair still lacks a point, so both
//! points are picked on what the design holds, and in its new place once every pair is whole.

use std::sync::Arc;

use cad_geom::affine;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::point_cloud::PointCloud;
use solidcraft_engine::doc::{Document, Mat};
use solidcraft_engine::schema::scan_align::ScanAlignResult;
use solidcraft_engine::{Sel, Session};
use solidcraft_ui_intent::form::Readout;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_scan_align::{Method, ScanAlignForm, occurrence_paths, sel_point};
use crate::selection::{Accept, CLOUD_POINTS, CONSTRUCTION_POINTS, ORIGIN, POINTS, SNAP_POINTS, SelInput, VERTICES};
use crate::tool_form::{Accessory, Control, Field};

/// The pick box of the pair's point on the scan.
pub(crate) const SCAN_POINT: &str = "scan_align.scan_point";
/// The pick box of the pair's point on the part that stays.
pub(crate) const FIXED_POINT: &str = "scan_align.fixed_point";

const SCAN_PICKS: Accept = CLOUD_POINTS | VERTICES | SNAP_POINTS;
const FIXED_PICKS: Accept = CLOUD_POINTS | VERTICES | ORIGIN | CONSTRUCTION_POINTS | POINTS | SNAP_POINTS;

/// The fewest pairs that place a scan.
const ENOUGH: usize = 3;

/// A pair: its point on the scan, then the one on the reference.
pub(crate) type Pair = [Option<Sel>; 2];

/// The pairs of an open Align Scan window.
#[derive(Clone, Debug, Default)]
pub(crate) struct PairDraft {
    /// Every pair. The pick boxes hold the one at `current`, and what they hold counts.
    list: Vec<Pair>,
    current: usize,
    /// The last pair was emptied to be picked again: it is still one of the pairs, where a last
    /// pair that never had a point only waits for one.
    emptied: bool,
    /// The tolerance as typed; blank for the command's own.
    tolerance: String,
    /// What each point was picked on, to notice when that moves or changes.
    picked_on: Vec<(Sel, PickedOn)>,
    /// The row under the pointer, marked in the view.
    hovered: Option<usize>,
}

/// What a point was picked on, as it was then.
#[derive(Clone, Debug)]
enum PickedOn {
    /// A body's display triangles and placement. `corner`: for a mesh body, whether the point is
    /// one of its own.
    Body { mesh: Arc<solidcraft_engine::geom::Mesh>, placed: Mat, corner: Option<bool> },
    /// A cloud's point as the cloud stores it, and where a cloud that stays was placed. The scan
    /// that moves may move meanwhile: its points are read again where they are.
    Cloud { point: [f32; 3], origin: Vec3, placed: Option<Mat> },
    /// A place with no owner to ask, like the middle of a sketch line: the design.
    Design(Arc<Document>),
    /// A place that is looked up again by its id each time, or never moves.
    Lasting,
}

impl PickedOn {
    /// `target`: the cloud that the window moves, if it is one.
    fn now(s: &Session, target: Option<ObjectId>, sel: &Sel) -> Option<PickedOn> {
        match sel {
            Sel::PointCloudPoint { cloud, index, .. } => {
                let cloud = s.doc.point_clouds.iter().find(|c| c.id == *cloud)?;
                let placed = (target != Some(cloud.id)).then_some(cloud.transform);
                Some(PickedOn::Cloud { point: cloud.points.get(*index)?, origin: cloud.origin, placed })
            }
            Sel::Vertex { body, point } if !body.is_empty() => {
                let world = crate::open_meshing::session_world(s);
                let body = world.body(body)?;
                let (mesh, placed) = body.mesh_in_place();
                let is_corner = || affine::puts_one_at(&placed, mesh.positions.iter().map(|p| [p.x, p.y, p.z]), [point.x, point.y, point.z], CORNER);
                let corner = body.body.is_mesh().then(is_corner);
                Some(PickedOn::Body { mesh, placed, corner })
            }
            Sel::Vertex { point, .. } if *point == Vec3::ZERO => Some(PickedOn::Lasting),
            Sel::Vertex { .. } => Some(PickedOn::Design(s.doc.clone())),
            _ => Some(PickedOn::Lasting),
        }
    }

    /// Whether the point is still where it was picked, on what it was picked on.
    fn holds(&self, s: &Session, sel: &Sel) -> bool {
        match (self, sel) {
            (PickedOn::Lasting, _) => true,
            (PickedOn::Design(doc), _) => Arc::ptr_eq(doc, &s.doc),
            (PickedOn::Cloud { point, origin, placed }, Sel::PointCloudPoint { cloud, index, .. }) => {
                let same = |c: &PointCloud| c.origin == *origin && c.points.get(*index) == Some(*point) && placed.is_none_or(|at| at == c.transform);
                s.doc.point_clouds.iter().any(|c| c.id == *cloud && same(c))
            }
            (PickedOn::Body { mesh, placed, .. }, Sel::Vertex { body, .. }) => crate::open_meshing::session_world(s).body(body).is_some_and(|b| {
                let (now, at) = b.mesh_in_place();
                at == *placed && (Arc::ptr_eq(&now, mesh) || now.positions == mesh.positions)
            }),
            _ => false,
        }
    }
}

/// How near (mm) a pick lies to a mesh's corner to be that corner: the view hands corners over
/// as they are, so only rounding parts the two.
const CORNER: f64 = 1e-6;

/// The pick boxes of one pair, shown under Align By.
pub(crate) fn inputs() -> Vec<SelInput> {
    vec![
        SelInput::new(SCAN_POINT, SCAN_PICKS, false).tip("scan_align.scan_point_tip").follows_control(),
        SelInput::new(FIXED_POINT, FIXED_PICKS, false).tip("scan_align.fixed_point_tip").follows_control(),
    ]
}

/// Where the two pick boxes stand among the window's inputs.
fn boxes(d: &Dialog) -> Option<usize> {
    d.inputs.iter().position(|i| i.label == SCAN_POINT)
}

/// Every pair, the one being picked as its boxes have it now. A last pair that waits for its first
/// point is none yet.
fn pairs(d: &Dialog, draft: &PairDraft) -> Vec<Pair> {
    let mut list = draft.list.clone();
    if let Some(at) = boxes(d) {
        let held = |i: usize| d.inputs.get(i).and_then(|input| input.items.first().cloned());
        if list.len() <= draft.current {
            list.resize(draft.current + 1, [None, None]);
        }
        if let Some(pair) = list.get_mut(draft.current) {
            *pair = [held(at), held(at + 1)];
        }
    }
    if !draft.emptied {
        list.pop_if(|pair| pair.iter().all(Option::is_none));
    }
    list
}

/// Whether the pair in the boxes still lacks a point, or its point on the scan is asked for again:
/// the view then shows the scan where it is.
pub(crate) fn picking(d: &Dialog, form: &ScanAlignForm) -> bool {
    form.method == Method::Pairs && boxes(d).is_some_and(|at| d.active == at || d.inputs.iter().skip(at).take(2).any(|i| i.items.is_empty()))
}

/// Whether `sel` lies on what the window moves: on the scan picked for it, or `anywhere` that goes
/// along with it. A part's placement is one for all copies of the assembly it stands in, so the
/// part in another copy moves too.
fn moves(s: &Session, d: &Dialog, form: &ScanAlignForm, sel: &Sel, anywhere: bool) -> bool {
    match (form.target_cloud, sel) {
        (Some(target), Sel::PointCloudPoint { cloud, .. }) => target == *cloud,
        (None, Sel::Vertex { body, .. } | Sel::Body { name: body }) if !body.is_empty() => {
            let targets = occurrence_paths(s, d.inputs.first().map_or(&[], |i| i.items.as_slice()));
            let path = crate::dialogs::body_placement_path(s, body).unwrap_or_default();
            targets.iter().any(|target| if anywhere { target.last().is_some_and(|id| path.contains(id)) } else { path.starts_with(target) })
        }
        _ => false,
    }
}

/// Why a click gives the active box nothing. The notes stay while Tolerance has the keyboard, as it
/// has from the start.
pub(crate) const REFUSALS: [&str; 3] = ["scan_align.err_not_on_scan", "scan_align.err_on_scan", "scan_align.err_solid"];

/// Whether a click may give the active box `sel`: the scan's point lies on the scan that moves,
/// the other point does not. If not, why, as a message id.
pub(crate) fn refused(s: &Session, d: &Dialog, form: &ScanAlignForm, sel: &Sel) -> Option<&'static str> {
    let label = d.active_input()?.label;
    if label != SCAN_POINT && label != FIXED_POINT {
        return crate::dialogs_scan_fit::refused(s, label, sel, |anywhere| moves(s, d, form, sel, anywhere));
    }
    let scan = label == SCAN_POINT;
    match (scan, moves(s, d, form, sel, !scan)) {
        (true, false) => Some(REFUSALS[0]),
        (false, true) => Some(REFUSALS[1]),
        _ => None,
    }
}

/// What a pick in the boxes is called: on a mesh, whether it is a corner of its triangles or a
/// place between them, which is no more exact than the scan is there.
pub(crate) fn label(d: &Dialog, sel: &Sel) -> Option<String> {
    let Kind::ScanAlign(form) = &d.kind else { return None };
    let Sel::Vertex { body, point } = sel else { return None };
    let corner = form.pairs.picked_on.iter().find_map(|(x, on)| match on {
        PickedOn::Body { corner, .. } if x == sel => *corner,
        _ => None,
    })?;
    let place = crate::snap_wake::label(*point);
    Some(if corner {
        tr!("scan_align.mesh_corner", body = body, place = &place)
    } else {
        tr!("scan_align.surface_point", body = body, place = &place)
    })
}

/// Where a point is now, or that it moved or changed since it was picked.
fn now(app: &SolveApp, draft: &PairDraft, number: usize, sel: &Sel) -> Result<[f64; 3], String> {
    let changed = || tr!("scan_align.err_changed", number = &(number + 1).to_string());
    if draft.picked_on.iter().any(|(x, on)| x == sel && !on.holds(&app.session, sel)) {
        return Err(changed());
    }
    if let Sel::PointCloudPoint { cloud, index, .. } = sel {
        let cloud = app.session.doc.point_clouds.iter().find(|c| c.id == *cloud).ok_or_else(changed)?;
        return cloud.world_point(*index).map(|p| [p.x, p.y, p.z]).ok_or_else(changed);
    }
    sel_point(app, sel).ok_or_else(changed)
}

/// The command's `pairs` and `tolerance`, or what is still missing. No pair is left out.
pub(crate) fn params(app: &SolveApp, d: &Dialog, form: &ScanAlignForm, p: &mut Value) -> Result<(), String> {
    let list = pairs(d, &form.pairs);
    let mut points = Vec::with_capacity(list.len());
    for (number, pair) in list.iter().enumerate() {
        let shown = (number + 1).to_string();
        let [scan, fixed] = pair;
        let scan = scan.as_ref().ok_or_else(|| tr!("scan_align.err_needs_scan", number = &shown))?;
        let fixed = fixed.as_ref().ok_or_else(|| tr!("scan_align.err_needs_fixed", number = &shown))?;
        let (from, to) = (now(app, &form.pairs, number, scan)?, now(app, &form.pairs, number, fixed)?);
        // The parts to move can be picked after the points.
        for (sel, on_scan, why) in [(scan, true, "scan_align.err_not_on_scan"), (fixed, false, "scan_align.err_on_scan")] {
            if moves(&app.session, d, form, sel, !on_scan) != on_scan {
                let name = tr!("scan_align.pair_name", number = &shown);
                return Err(format!("{name}: {}", solidcraft_ui_text::tr_by_id(why)));
            }
        }
        points.push(json!({"scan": from, "fixed": to}));
    }
    if points.len() < ENOUGH {
        return Err(tr!("scan_align.err_need_pairs").to_string());
    }
    p["pairs"] = json!(points);
    let typed = form.pairs.tolerance.trim();
    if !typed.is_empty() {
        let tolerance = crate::length_input::eval(&app.session.doc, typed, solidcraft_engine::doc::expr::Kind::Length)
            .map_err(|e| format!("{}: {e}", solidcraft_ui_text::tr_label("Tolerance")))?;
        p["tolerance"] = json!(tolerance);
    }
    Ok(())
}

/// Everything the preview hangs on, for its key.
pub(crate) fn key(d: &Dialog, draft: &PairDraft) -> String {
    format!("{:?} {}", pairs(d, draft), draft.tolerance)
}

/// Put pair `at` in the boxes and wait for the first point it lacks. A whole pair waits at its
/// point on the reference, so that the view keeps showing the scan in its new place.
fn open(d: &mut Dialog, at: usize) {
    let Kind::ScanAlign(form) = &mut d.kind else { return };
    let [scan, fixed] = form.pairs.list.get(at).cloned().unwrap_or_default();
    form.pairs.current = at;
    let Some(first) = boxes(d) else { return };
    let waits = if scan.is_some() { first + 1 } else { first };
    for (input, item) in d.inputs.iter_mut().skip(first).zip([scan, fixed]) {
        input.items = item.into_iter().collect();
    }
    d.active = waits;
}

/// Follow the pick boxes: keep the pair they hold, note what its points were picked on, and go on
/// to the next pair while there are too few to place anything.
fn sync(app: &SolveApp, d: &mut Dialog) {
    let list = {
        let Kind::ScanAlign(form) = &d.kind else { return };
        pairs(d, &form.pairs)
    };
    let is_whole = |pair: &Pair| pair.iter().all(Option::is_some);
    let whole = list.iter().filter(|pair| is_whole(pair)).count();
    let scan_box = boxes(d);
    let Kind::ScanAlign(form) = &mut d.kind else { return };
    let target = form.target_cloud;
    let draft = &mut form.pairs;
    let filled = list.get(draft.current).is_some_and(is_whole);
    // A whole pair with another point on the scan is done: back to the scan in its new place.
    let scan_again =
        filled && draft.list.get(draft.current).is_some_and(|was| is_whole(was) && list.get(draft.current).is_some_and(|pair| pair[0] != was[0]));
    let rows = draft.list.len().max(draft.current + 1);
    draft.list = list;
    draft.list.resize(rows, [None, None]);
    let newest = draft.current + 1 == rows;
    let sels: Vec<Sel> = draft.list.iter().flatten().flatten().cloned().collect();
    draft.picked_on.retain(|(sel, _)| sels.contains(sel));
    for sel in sels {
        if !draft.picked_on.iter().any(|(x, _)| *x == sel)
            && let Some(on) = PickedOn::now(&app.session, target, &sel)
        {
            draft.picked_on.push((sel, on));
        }
    }
    if filled && newest && whole < ENOUGH {
        draft.list.push([None, None]);
        draft.emptied = false;
        open(d, rows);
    } else if let Some(at) = scan_box.filter(|at| scan_again && d.active == *at) {
        d.active = at + 1;
    }
}

/// The pairs' part of the window, under Align By and its two pick boxes.
pub(crate) fn fields(host: &mut impl ToolBody, app: &SolveApp, d: &mut Dialog) {
    sync(app, d);
    crate::dialogs_scan_align::refresh_preview(app, d);
    let Kind::ScanAlign(form) = &mut d.kind else { return };
    let solved = form.cached.as_ref().and_then(|(_, r)| r.as_ref().ok()).cloned();
    let error = form.cached.as_ref().and_then(|(_, r)| r.as_ref().err()).cloned();
    let draft = &mut form.pairs;
    let shown = |mm: f64| crate::length_input::model_drag(&app.session.doc, mm, 0.001, 3);

    let rows: Vec<Readout> = draft
        .list
        .iter()
        .enumerate()
        .map(|(at, _)| {
            // Only a last pair that waits for its first point is not among the solved ones.
            let info = solved.as_ref().and_then(|sol| sol.pairs.get(at));
            let value = info.map_or_else(|| "—".to_string(), |i| shown(i.distance_mm));
            Readout {
                key: format!("pair_{}", at + 1),
                name: (at + 1).to_string(),
                copy_text: value.clone(),
                value,
                secondary: Some(info.and_then(|i| i.rms_without_mm).map_or_else(|| "—".to_string(), shown)),
                selected: Some(at == draft.current),
                copy: false,
                flagged: false,
            }
        })
        .collect();
    let held = draft.list.get(draft.current).is_some_and(|pair| pair.iter().any(Option::is_some));
    let whole = draft.list.iter().all(|pair| pair.iter().all(Option::is_some));
    let (mut add, mut again, mut remove) = (false, false, false);
    host.show([Field::control(
        "scan_align_pair_actions",
        Control::Actions {
            buttons: vec![
                ("scan_align_pair_add", tr!("scan_align.pair_add"), whole, &mut add),
                ("scan_align_pair_again", tr!("scan_align.pair_again"), held, &mut again),
                ("scan_align_pair_remove", tr!("scan_align.pair_remove"), held || draft.list.len() > 1, &mut remove),
            ],
        },
    )]);

    match (&solved, error) {
        (Some(sol), _) => outcome(host, sol, &shown),
        (None, Some(why)) => {
            host.show([Field::warning("preview_error", &why)]);
        }
        (None, None) => {}
    }
    let (mut chosen, mut hovered) = (None, None);
    host.show([Field::accessory(
        "scan_align_pairs",
        Accessory::Readouts {
            namespace: "scan_align",
            heads: Some([tr!("scan_align.pair"), tr!("scan_align.distance")]),
            secondary_label: Some(tr!("scan_align.without")),
            wrapped: false,
            rows,
            chosen: &mut chosen,
            hovered: &mut hovered,
        },
    )]);
    draft.hovered = hovered;

    let hint = shown(solidcraft_engine::SCAN_PAIR_TOLERANCE_MM);
    host.show([Field::expr("scan_align_tolerance", "Tolerance", &mut draft.tolerance, &hint).with_help(tr!("scan_align.tolerance_tip"))]);

    let current = draft.current;
    let count = draft.list.len();
    if let Some(at) = chosen {
        open(d, at);
    } else if add {
        draft.list.push([None, None]);
        draft.emptied = false;
        open(d, count);
    } else if again {
        if let Some(pair) = draft.list.get_mut(current) {
            *pair = [None, None];
            draft.emptied |= current + 1 == count;
        }
        open(d, current);
    } else if remove {
        draft.emptied &= current + 1 < count;
        draft.list.remove(current.min(count.saturating_sub(1)));
        let last = draft.list.len().saturating_sub(1);
        open(d, current.min(last));
    }
    if chosen.is_some() || add || again || remove {
        d.error = None;
        host.request_repaint();
    }
}

/// How well the pairs fit, which to look at again, and where the scan goes.
fn outcome(host: &mut impl ToolBody, sol: &ScanAlignResult, shown: &dyn Fn(f64) -> String) {
    let (rms, max) = (shown(sol.rms_mm.unwrap_or_default()), shown(sol.max_mm.unwrap_or_default()));
    let residuals = tr!("scan_align.pairs_residuals", rms = &rms, max = &max);
    let check = sol.check.as_deref().unwrap_or_default();
    if sol.within_tolerance == Some(false) {
        let tolerance = shown(sol.tolerance_mm.unwrap_or_default());
        host.show([Field::warning("residuals", &tr!("scan_align.pairs_over", residuals = &residuals, tolerance = &tolerance))]);
    } else {
        host.show([Field::hint("residuals", &residuals).with_help(tr!("scan_align.pairs_meaning"))]);
    }
    if !check.is_empty() {
        let numbers = check.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
        host.show([Field::warning("scan_align.check", &tr!("scan_align.pairs_check", numbers = &numbers))]);
    }
    if sol.pairs.len() == ENOUGH {
        host.show([Field::hint("scan_align.three", tr!("scan_align.pairs_three"))]);
    }
    host.show([Field::hint("scan_align.motion", &motion(sol, shown))]);
}

/// How the scan moves.
pub(crate) fn motion(sol: &ScanAlignResult, shown: &dyn Fn(f64) -> String) -> String {
    let [_, _, _, [x, y, z, _]] = sol.world_transform;
    let by = [x, y, z].map(shown).join(", ");
    let turn = format!("{:.3}°", sol.turn_deg.unwrap_or_default());
    tr!("scan_align.motion", names = &sol.moved_names.join(", "), turn = &turn, by = &by)
}

/// A pair as the view marks it.
pub(crate) struct Mark {
    /// Its number, counted from 1.
    pub number: usize,
    /// Its point on the scan, where the scan is shown.
    pub scan: Option<Vec3>,
    /// Its point on the reference.
    pub fixed: Option<Vec3>,
    /// It is in the boxes, or its row is under the pointer.
    pub lit: bool,
}

/// The pairs to mark in the view, with the scan's points where the scan is shown now.
pub(crate) fn marks(app: &SolveApp, d: &Dialog, form: &ScanAlignForm) -> Vec<Mark> {
    let moved = match &form.cached {
        Some((_, Ok(sol))) if !picking(d, form) => Some(sol.world_transform),
        _ => None,
    };
    let at = |number: usize, sel: &Option<Sel>| {
        let [x, y, z] = now(app, &form.pairs, number, sel.as_ref()?).ok()?;
        Some(Vec3::new(x, y, z))
    };
    pairs(d, &form.pairs)
        .into_iter()
        .enumerate()
        .map(|(number, [scan, fixed])| {
            let scan = at(number, &scan);
            Mark {
                number: number + 1,
                scan: moved.map_or(scan, |m| scan.map(|p| solidcraft_engine::doc::apply_point(&m, p))),
                fixed: at(number, &fixed),
                lit: number == form.pairs.current || form.pairs.hovered == Some(number),
            }
        })
        .collect()
}

/// Another scan is to move: the pairs picked on the one before are no use.
pub(crate) fn forget(d: &mut Dialog) {
    let Kind::ScanAlign(form) = &mut d.kind else { return };
    form.pairs = PairDraft { tolerance: std::mem::take(&mut form.pairs.tolerance), ..PairDraft::default() };
    if form.method == Method::Pairs {
        open(d, 0);
    } else {
        form.stowed.insert(Method::Pairs, inputs());
    }
}
