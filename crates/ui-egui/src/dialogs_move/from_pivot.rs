//! Move from pivot: Free Move's pivot goes to a place picked on another part, and the part takes
//! that place's directions over. The frames, the six switches, Flip, Angle and the U picks are
//! Align's Match frames; only where the starting frame comes from is Move's own: the pivot as Free
//! Move shows it, with the turns already made there. The move is worked out from that pose each
//! time, so changing a switch or the destination never adds up.
//!
//! With no turn left, by the switches or because the destination is a bare point, the pivot goes to
//! the place picked, as Point to Point does.

use super::{
    FROM_PIVOT, Kind, PLACEMENT_POINTS, ang, apply_point, bodies_of, chain, items, live_point, made, moved_pick, on_moved, placements, point_delta,
    sel_point, targets_json, triad, with_transform,
};
use crate::SolveApp;
use crate::dialogs::Dialog;
use crate::dialogs::tool_body::{PickLayout, ToolBody, picks_range, render};
use crate::dialogs_align::frames;
use crate::selection::{FRAME_PICKS, SelInput};
use crate::tool_form::Field;
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{AlignFrame, IDENTITY, Mat, mat_inverse, mat_mul};

/// The pivot taken over from Free Move ([`Source`]). Dialog state, never a command parameter.
const SOURCE: &str = "from_pivot_source";
const FLIP: &str = "from_pivot_flip";
/// The first of the two optional U picks, after Selection, From and To.
pub(crate) const FROM_U: usize = 3;
/// Moves along and turns about every axis: the switches at the start.
const ALL: [bool; 6] = [true; 6];

pub(crate) fn active(d: &Dialog) -> bool {
    d.extra.contains_key(FROM_PIVOT) && d.extra.contains_key(SOURCE)
}

/// How much of a frame a pick gives.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Gives {
    /// A corner or another bare point.
    Place,
    /// A place and the way it faces: a round edge, a face, an axis. Its turn about that direction
    /// is open, and a U pick can set it where `u` is true.
    Direction { u: bool },
    /// A place and all three directions. A plane's own U can still be set by a pick.
    Frame { u: bool },
    /// A pivot that is only a point: it goes with the directions its handles showed.
    Handles,
}

impl Gives {
    fn takes_u(self) -> bool {
        matches!(self, Gives::Direction { u: true } | Gives::Frame { u: true })
    }

    /// What `reference`, the frame [`crate::pick_frame::reference`] made of `pick`, holds.
    fn of(pick: &Sel, reference: &Value) -> Gives {
        let has = |key: &str| reference.get(key).is_some();
        match pick {
            // The middle of a round face's axis, which lies on no edge.
            Sel::Vertex { .. } if has("point") => Gives::Direction { u: false },
            // The point is the pick, also where the frame keeps it by the edge it lies on.
            Sel::Vertex { .. } if !(has("circle") || has("face")) => Gives::Place,
            _ if has("circle") || has("face") || has("axis") => Gives::Direction { u: true },
            _ if has("edge") => Gives::Direction { u: false },
            _ if has("plane") => Gives::Frame { u: true },
            _ if reference.is_string() || has("frame") || has("sketch") => Gives::Frame { u: false },
            _ => Gives::Place,
        }
    }
}

/// A pick's frame where the design has it, and the move that carries it to where it is shown.
#[derive(Clone, Serialize, Deserialize)]
struct Picked {
    reference: Value,
    gives: Gives,
    pose: Mat,
}

/// The pivot as Free Move showed it.
#[derive(Serialize, Deserialize)]
pub(super) struct Source {
    point: [f64; 3],
    /// The handles' directions, for a pivot that is only a point.
    axes: Mat,
    /// The pick the pivot was placed on, when that has a direction.
    picked: Option<Picked>,
}

/// One end of the move.
#[derive(Clone)]
struct Side {
    frame: Mat,
    /// The place itself, as Point to Point takes it.
    at: Vec3,
    gives: Gives,
    /// The turn about the direction it faces is still open.
    open: bool,
    /// It is on what is being moved, or is the pivot itself.
    rides: bool,
}

/// What a side was found from: the window, the design and what the window holds for it.
#[derive(PartialEq)]
struct Key {
    revision: (u64, u64, u64),
    picks: Vec<Vec<Sel>>,
    state: [Option<Value>; 2],
}

thread_local! {
    /// From and To as last found. The window asks for them many times a frame (the preview, the
    /// picker, the rows and the frames in the view), and finding one walks the whole design.
    static SIDES: std::cell::RefCell<Option<(Key, [Result<Side, String>; 2])>> = const { std::cell::RefCell::new(None) };
}

fn at_point(mut axes: Mat, p: Vec3) -> Mat {
    axes[3] = [p.x, p.y, p.z, 1.0];
    axes
}

/// Does the pick go with what is being moved?
fn rides(app: &SolveApp, d: &Dialog, pick: &Sel) -> bool {
    on_moved(&bodies_of(app, d), pick)
        || crate::pick_frame::owner(&app.session, pick).is_some_and(|path| placements(d).iter().any(|moved| path.starts_with(moved)))
}

/// The frame of a pick with a direction. `None` for a bare point, or where no frame can be found
/// (a mesh's corner): its place still serves.
fn picked(app: &SolveApp, d: &Dialog, input: &SelInput, pick: &Sel) -> Option<Picked> {
    let pose = chain(d).filter(|_| rides(app, d, pick)).unwrap_or(IDENTITY);
    // The pick's point is where the move made so far shows it; the frame is found in the design.
    let own = moved_pick(pick.clone(), &mat_inverse(&pose)?);
    let reference = crate::pick_frame::reference(app, input, &own).ok()?;
    let gives = Gives::of(&own, &reference);
    (gives != Gives::Place).then_some(Picked { reference, gives, pose })
}

/// Free Move's pivot at `point`, for [`begin`].
pub(super) fn source(app: &SolveApp, d: &Dialog, point: Vec3) -> Source {
    let handles = triad(app, d).map(|t| t.frame);
    let axes = handles.map_or(IDENTITY, |frame| {
        let mut axes = IDENTITY;
        for (row, v) in axes.iter_mut().zip(frame) {
            *row = [v.x, v.y, v.z, 0.0];
        }
        axes
    });
    // The pivot goes with the distances and turns typed here, whatever it was picked on.
    let picked = d.inputs.get(1).and_then(|input| picked(app, d, input, input.items.first()?)).and_then(|mut picked| {
        picked.pose = mat_mul(&made(app, d)?, &picked.pose);
        Some(picked)
    });
    Source { point: point.into(), axes, picked }
}

/// Turn the fresh Point to Point into a move from `source`.
pub(super) fn begin(d: &mut Dialog, source: Source) {
    // A bodyless snap point is already in the preview frame, even when the pivot is in empty space.
    let from = Sel::Vertex { body: String::new(), point: source.point.into() };
    for (i, picks) in [(1, vec![from]), (2, Vec::new())] {
        if let Some(input) = d.inputs.get_mut(i) {
            let side = SelInput::frame(input.label);
            *input = SelInput { accept: PLACEMENT_POINTS | FRAME_PICKS, items: picks, ..side };
        }
    }
    d.inputs.extend(frames::u_inputs());
    if let Kind::Move { angle, .. } = &mut d.kind {
        angle.clear();
    }
    d.extra.insert(SOURCE.into(), json!(source));
    d.extra.insert("match_axes".into(), json!(ALL));
}

pub(super) fn clear(d: &mut Dialog) {
    for key in [SOURCE, FLIP, "match_axes"] {
        d.extra.remove(key);
    }
}

/// Can `pick` still be read? A component, a joint origin, a plane or an axis has no point of its own.
pub(super) fn live(app: &SolveApp, d: &Dialog, pick: &Sel) -> bool {
    if live_point(app, d, pick) {
        return true;
    }
    !matches!(pick, Sel::Vertex { .. } | Sel::Face { .. } | Sel::Edge { .. })
        && d.inputs.get(2).and_then(|input| picked(app, d, input, pick)).is_some_and(|p| frames::resolved(&app.session, &p.reference).is_ok())
}

/// The pivot and its destination.
fn sides(app: &SolveApp, d: &Dialog) -> [Result<Side, String>; 2] {
    let s = &app.session;
    let key = Key {
        revision: (d.opened, s.doc_revision(), s.model_revision()),
        picks: d.inputs.iter().map(|input| input.items.clone()).collect(),
        state: [SOURCE, "chain"].map(|key| d.extra.get(key).cloned()),
    };
    if let Some(found) = SIDES.with_borrow(|last| last.as_ref().filter(|(k, _)| *k == key).map(|(_, found)| found.clone())) {
        return found;
    }
    let found = [side(app, d, 1), side(app, d, 2)];
    SIDES.set(Some((key, found.clone())));
    found
}

/// From (1) or To (2).
fn side(app: &SolveApp, d: &Dialog, i: usize) -> Result<Side, String> {
    let invalid = || tr!("move.from_pivot_invalid").to_string();
    let source: Source = d.extra.get(SOURCE).and_then(|v| serde_json::from_value(v.clone()).ok()).ok_or_else(invalid)?;
    let input = d.inputs.get(i).ok_or_else(invalid)?;
    let pick = input.items.first().ok_or(tr!("move.from_pivot_missing"))?;
    let shown = Vec3::from(source.point);
    let own = i == 1 && matches!(pick, Sel::Vertex { body, point } if body.is_empty() && *point == shown);
    let rides = own || rides(app, d, pick);
    let place = sel_point(app, d, Some(pick));
    let Some(found) = (if own { source.picked } else { picked(app, d, input, pick) }) else {
        let at = place.ok_or_else(invalid)?;
        let (axes, gives) = if i == 1 { (source.axes, Gives::Handles) } else { (IDENTITY, Gives::Place) };
        return Ok(Side { frame: at_point(axes, at), at, gives, open: false, rides });
    };
    let u = items(d, i + 2).first().filter(|_| found.gives.takes_u());
    let open = matches!(found.gives, Gives::Direction { .. }) && u.is_none();
    let reference = frames::with_u(&app.session, found.reference, u)?;
    let frame = mat_mul(&found.pose, &frames::resolved(&app.session, &reference)?);
    let [x, y, z, _] = frame[3];
    let at = place.unwrap_or(Vec3::new(x, y, z));
    // The pivot is the point Free Move shows, or the one picked here, and its pick only gives the
    // directions: a flat face's own frame stands on the face's middle. A spot on a round face
    // picked here is no place to turn about, so the part goes by the face's axis, as in Align.
    let round = || matches!(pick, Sel::Face { body, index, .. } if crate::dialogs::planar_face(&app.session, body, *index).is_none());
    let frame = if i == 1 && (own || !round()) { at_point(frame, at) } else { frame };
    Ok(Side { frame, at, gives: found.gives, open, rides })
}

/// The switches that count: a destination that is only a point turns nothing.
fn axes(d: &Dialog, to: &Side) -> [bool; 6] {
    let [x, y, z, turns @ ..] = frames::axes(d);
    let [u, v, w] = turns.map(|on| on && to.gives != Gives::Place);
    [x, y, z, u, v, w]
}

fn flipped(d: &Dialog) -> bool {
    d.extra.get(FLIP).and_then(Value::as_bool).unwrap_or(false)
}

/// The move from the pivot to its destination, as solid.move's parameters.
pub(super) fn placed(app: &SolveApp, d: &Dialog, mut p: Value) -> Result<Value, String> {
    let [from, to] = sides(app, d);
    let (from, to) = (from?, to?);
    let on = axes(d, &to);
    let handles = from.gives == Gives::Handles;
    let turn = |angle: &str| {
        // The move is kept as numbers, so a parameter here would lose its link.
        if !super::is_fixed(angle) {
            return Err(tr!("move.from_pivot_parameters").to_string());
        }
        ang(app, angle)
    };
    let motion = |from: &Mat, to: &Mat, angle: f64| {
        if !on.contains(&true) {
            return Err(tr!("align.enable_axis").to_string());
        }
        // A picked rim or face lies on the destination, face to face, as in Align. The handles stand
        // for no side of the part: they go onto the destination's own axes, so the part stays upright.
        let same_way = flipped(d) != handles;
        AlignFrame::motion(from, to, same_way, angle, on).map_err(|e| e.to_string())
    };
    match on {
        [true, true, true, false, false, false] => p["translate"] = point_delta(to.at - from.at),
        [.., false, false, false] => {
            let [x, y, z, _] = motion(&at_point(from.frame, from.at), &at_point(to.frame, to.at), 0.0)?[3];
            p["translate"] = point_delta(Vec3::new(x, y, z));
        }
        _ => {
            let Kind::Move { angle, .. } = &d.kind else { return Err(tr!("move.from_pivot_invalid").into()) };
            let m = motion(&from.frame, &to.frame, turn(angle)?)?;
            let [x, y, z, _] = m[3];
            p = with_transform(targets_json(app, d), &m);
            p["translate"] = point_delta(Vec3::new(x, y, z));
        }
    }
    Ok(p)
}

/// The rows after From and To: a note where the picks leave a turn open or allow none, the U picks
/// that apply, Flip, the six switches and Angle. True when Enter was pressed in Angle.
pub(crate) fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    let [from, to] = sides(app, d);
    let no_turns = to.as_ref().is_ok_and(|to| to.gives == Gives::Place).then_some(tr!("move.from_pivot_point"));
    let typed = matches!(&d.kind, Kind::Move { angle, .. } if !angle.trim().is_empty());
    let open = matches!((&from, &to), (Ok(from), Ok(to)) if from.open || to.open) && !typed && frames::axes(d)[5];
    // Right under the picks it speaks of, where a small window shows it without scrolling.
    if let Some(why) = no_turns {
        render(host, [Field::hint("from_pivot_point", why)]);
    } else if open {
        render(host, [Field::hint("from_pivot_open", tr!("move.from_pivot_open"))]);
    }
    // A side that refuses its U pick keeps the row, so the pick can be changed. Without a turn
    // neither side needs one.
    let takes_u = |side: &Result<Side, String>, i: usize| side.as_ref().map_or(!items(d, i).is_empty(), |s| s.gives.takes_u());
    for (i, shown) in [(FROM_U, takes_u(&from, FROM_U)), (FROM_U + 1, takes_u(&to, FROM_U + 1))] {
        if shown && no_turns.is_none() {
            picks_range(host, d, &app.session, i..i + 1, PickLayout::Inline);
        } else if d.active == i {
            d.active = 2;
        }
    }
    let turns = no_turns.is_none() && frames::axes(d)[3..].contains(&true);
    let blocked = no_turns.or((!turns).then_some(tr!("align.axes_tip")));
    let mut flip = flipped(d);
    frames::flip_row(host, &mut flip, blocked);
    d.extra.insert(FLIP.into(), json!(flip));
    frames::axis_rows(host, d, no_turns);
    let Kind::Move { angle, .. } = &mut d.kind else { return false };
    render(host, [Field::expr("angle", "Angle", angle, solidcraft_ui_text::tr_label("none")).enabled(turns)])
}

/// Where the From frame shows: on the part, where the preview shows it moved, as Align's goes along
/// (`frames::from_move`), and otherwise where the part stands. `None` where that is not known.
fn shown_from(app: &SolveApp, d: &Dialog, from: &Side) -> Option<Mat> {
    // A From on another part leaves it only with a preview that is made for it.
    if !from.rides && (app.preview.busy || app.preview.effective_replaced().is_empty()) {
        return Some(from.frame);
    }
    // The preview's move is the whole one, with what was made here before Move from pivot.
    let rest = mat_mul(&mat_inverse(&chain(d).unwrap_or(IDENTITY))?, &from.frame);
    Some(mat_mul(&frames::from_move(app, d, || true)?, &rest))
}

/// Whether the open window is a Move from pivot, whose picked edges the view lights on the part
/// where it shows ([`shown_move`]).
pub(crate) fn open(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(active)
}

/// The move the view shows `body` at: the preview's, or none while it shows the body where it
/// stands. `None` where the body is shown moved but its move is not known.
pub(crate) fn shown_move(app: &SolveApp, body: &str) -> Option<Mat> {
    if app.preview.effective_replaced().iter().any(|name| name == body) { app.preview.align_body_at(body) } else { Some(IDENTITY) }
}

/// Where the design has a point that a pick keeps on a moved body, which is where the moves made
/// before Move from pivot left it.
pub(crate) fn resting_point(app: &SolveApp, p: Vec3) -> Vec3 {
    app.dialog.as_ref().and_then(chain).and_then(|m| mat_inverse(&m)).map_or(p, |back| apply_point(&back, p))
}

/// Both frames in the view, as Align's Match frames draws them.
pub(crate) fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj, d: &Dialog) {
    if !active(d) {
        return;
    }
    let [from, to] = sides(app, d).map(Result::ok);
    let allowed = to.as_ref().map_or_else(|| frames::axes(d), |to| axes(d, to));
    let to = to.filter(|to| to.gives != Gives::Place);
    let shown = from.as_ref().and_then(|from| shown_from(app, d, from));
    let marked = usize::from(from.is_some() && shown.is_none());
    frames::draw(app, painter, proj, ([shown, to.map(|to| to.frame)], marked), allowed);
}

/// Where the From frame of the open window is drawn.
#[cfg(test)]
pub(super) fn shown_frame(app: &SolveApp) -> Option<Mat> {
    let d = app.dialog.as_ref()?;
    let [from, _] = sides(app, d);
    shown_from(app, d, &from.ok()?)
}
