//! From/To and intermittent lengths on every weld that runs along a path (#24180 W126, AlexanderMech 21
//! Dec: "it needs to follow all welds"): fillets, butt, edge and seam welds, on any geometry.
//!
//! Most straight joints and kernel fillets lay their lengths themselves. Where a builder does not
//! (the curved beads, a foot's own bead all around, a groove round a bend or a tube, an edge weld
//! over several joints, a seam through several points), its bead is built whole as ever, its course
//! is read from the parts' exact edges along it (or from the course the builder tells), and the bead
//! is cut square to the course at each length's two ends. Each cut is a thin plate just outside the
//! length, as large as the bead's own section there: it cannot reach the bead where the course
//! passes by again. What then lies along the lengths is kept.
//!
//! (A seam's lengths round corners and arcs are each a seam of its own instead, with both its round
//! ends: [`stretches`].)
//!
//! The ends cut here are square. A length with tapered or rounded ends on a joint the curved builder
//! lays is sewn on its own instead ([`shaped`]).
//! shortcut: any other builder's bead cut here keeps square ends, told; upgrade when that builder shapes
//! the ends of a part of its path.

mod round_tab;
mod shaped;
mod twice;
mod whole_course;

pub use twice::{LaidRuns, laid_runs};
pub use whole_course::{SymbolCourse, symbol_course};

use std::sync::{Arc, PoisonError};

use cad_geom::track::Track;
use solidcraft_geom::{PlaneGeom as _, Seg2Geom as _};
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::bead::{self, End, JointRead};
use solidcraft_kernel::{Body, BoolOp, EdgeCurveKind, PathSeg, PointClass, edge_circle, extrude_planar_regions, plane_section_regions};

use super::contact::{ModelSnapshot, contact_edges, snapshot};
use super::edge_stack::{notched, tells_not_picked};
use super::{
    BuiltWeld, Picked, Result, TOUCH, WeldBuildRefusal, WeldEdit, WeldNotice, WeldTask, arr, bead_run, bent_end, bent_sides, build_as_set, curved,
    distance_within, dot, edge_joints, far_pick, fillet_in_passes, fillet_joints, fillet_picks_closed, fillet_runs_closed, find_joints, joint_faces,
    mitre_picked, named, nearest, other_side_added, picked, plate, plate_across, rings, rotate_about_m, row_not_shown, row_of, seam_line,
    sections_told, slot_of, start_pick, starting_at, to_segment, touching_mitre, vadd, vscale, vsub, vunit,
};
use super::{halves, merged};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_edge::{EdgeSide, far_joint};
use crate::weld_fillet::{FilletPick, PlacedSection, RowSection, from_start, openings, ring_start, row_round};
use crate::weld_float::{exact_path, path_course, sub_path};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, corners_within};
use crate::weld_tab_slot::TabInSlot;

/// How thick a cut is (mm). It lies outside the length, which so keeps its own.
const KERF: f64 = 0.05;
/// How far a cut reaches past the bead's section all round (mm).
const PAST: f64 = 0.2;
/// The steps a curved edge is read in: under 1.5 degrees each on a whole circle.
const STEPS: u32 = 256;
/// The turn (its cosine, 10 degrees) from which a course has a corner.
const CORNER: f64 = 0.984_807_753_012_208;
/// The turn (its cosine, 5 degrees) up to which an edge runs on into the next.
pub(super) const RUNS_ON: f64 = 0.996_194_698_091_745_5;
/// How near a bead an edge of a part lies along it (mm).
pub(super) const ALONG: f64 = 0.2;
/// How many points of a course the Weld panel is given.
const TOLD: u32 = 144;

const NO_COURSE: WeldBuildRefusal = WeldBuildRefusal::NotBuiltYet("From/To or intermittent lengths on a weld whose path is not read");
pub(super) const NOT_CUT: WeldBuildRefusal =
    WeldBuildRefusal::NotBuiltYet("a From/To or an intermittent length whose end does not cut the bead here");

/// Whether the lengths of `s` are laid here: a weld that runs along a path, on parts. (A weld on
/// both sides apart builds each side as a weld of its own, which comes here again; two crossing
/// bars' bead lays its own round the crossing.)
fn runs_along(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    matches!(s.weld_type.as_str(), "fillet" | "butt" | "edge" | "seam")
        && s.path.is_none()
        && s.sides_apart().is_none()
        && !s.staggered_butt()
        && !(s.weld_type == "fillet" && picked(s, "line", parts).is_ok_and(|line| super::crossing::crossing(&line, parts).is_some()))
}

/// `s` without its From/To and intermittent lengths: the weld whole. Its start is kept where its
/// two ends differ: it says which is which.
pub(super) fn whole_of(s: &WeldSettings) -> WeldSettings {
    let mut whole = WeldSettings {
        extent: None,
        other_extent: None,
        spans: None,
        staggered: false,
        sections: Vec::new(),
        near_way: None,
        near_ways: None,
        ..s.clone()
    };
    let [first, last] = super::end_shapes(s);
    if first == last {
        whole.picks.remove("start");
    }
    whole
}

/// A weld built whole with the courses it runs along: an open editor keeps the last ones, so that a
/// dragged From/To arrow only cuts the bead again.
pub(super) struct Whole {
    settings: WeldSettings,
    model: ModelSnapshot,
    bodies: Vec<Body>,
    notices: Vec<WeldNotice>,
    paths: Vec<Path>,
}

impl Whole {
    fn fits(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
        self.settings == *s
            && self.model.len() == parts.len()
            && self.model.iter().zip(parts).all(|((old, body), &(name, now))| old == name && body.same_shape(now))
    }
}

/// The weld `s`, which has no lengths, with its courses: the one `task`'s editor keeps, else built.
fn whole(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool) -> Result<Arc<Whole>> {
    let kept = {
        let held = task.edit.whole.lock().unwrap_or_else(PoisonError::into_inner);
        held.iter().find(|w| w.fits(s, parts)).cloned()
    };
    if let Some(kept) = kept {
        return Ok(kept);
    }
    let (built, _) = build_as_set(s, parts, Some(task), curved)?;
    let mut paths = paths(s, parts, task, curved, &built);
    if let Some(path) = paths.first_mut().filter(|path| path.closed)
        && let Some(same) = as_with_plain_toes(s, parts, task, curved, path)
    {
        *path = same;
    }
    let made = Arc::new(Whole { settings: s.clone(), model: snapshot(parts), bodies: built.bodies, notices: built.notices, paths });
    let mut held = task.edit.whole.lock().unwrap_or_else(PoisonError::into_inner);
    // (three: a fillet on both sides, and each of its sides as a weld of its own)
    held.truncate(2);
    held.insert(0, made.clone());
    Ok(made)
}

/// The closed course `path` of the fillet `s`, whose toes are blended, begun at the place and run the way round that the
/// builder of plain toes has on the same joint, which lays its lengths itself: a From/To stays where it is when the toes
/// are blended (W126). `None` where that is the same builder, or lays none there.
fn as_with_plain_toes(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool, path: &Path) -> Option<Path> {
    // (round a foot with corners both are laid by the foot's own builder)
    if s.weld_type != "fillet" || !s.blend_toes || (s.all_around && !fillet_runs_closed(s, parts)) {
        return None;
    }
    let plain = WeldSettings { blend_toes: false, overlap: None, extent: Some([0.0, path.length() / 4.0]), ..s.clone() };
    let (built, _) = build_as_set(&plain, parts, Some(task), curved).ok()?;
    let points = built.notices.iter().find_map(|n| if let WeldNotice::PathCourse { points } = n { Some(points) } else { None })?;
    let (from, on) = (points.first()?.1, points.get(points.len() / 4)?.1);
    let (off, at) = path.place(from);
    // (each reads the round in steps of its own: a hundredth of the way round is still the same course)
    (off.sqrt() <= 0.01 * path.length()).then(|| path.begun_at(at).same_way(Some([from, on])))
}

/// [`whole`] for the lengths of `s` (`s` without them): on a mitre's seam that a notch cuts in pieces, with the beads on
/// all of them, each built as if it alone were picked, and one path over the notch (W587).
/// shortcut: put together again at each call; upgrade to keep it with the editor's own when dragging one is slow.
fn whole_in_row(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool) -> Result<Arc<Whole>> {
    let own = whole(s, parts, task, curved)?;
    let Some(row) = notched::row(s, parts).filter(notched::Row::on_mitre) else { return Ok(own) };
    let (mut bodies, mut notices) = (own.bodies.clone(), own.notices.clone());
    for past in &row.past {
        let one = whole(&past.alone(s), parts, task, curved)?;
        bodies.extend(one.bodies.iter().cloned());
        for notice in &one.notices {
            if !notices.contains(notice) {
                notices.push(notice.clone());
            }
        }
    }
    // (they are picked, all but by a click)
    notices.retain(|n| !tells_not_picked(n));
    Ok(Arc::new(Whole { settings: s.clone(), model: own.model.clone(), bodies, notices, paths: row_paths(&row) }))
}

/// The courses along the joints of `row`, the pieces past a notch that nobody picked too.
fn row_paths(row: &notched::Row) -> Vec<Path> {
    let past = row.past.iter().filter_map(|past| Piece::line(past.run[0], past.run[1]));
    over_notches(row.own.iter().filter_map(Piece::joint).chain(past).collect(), None)
}

/// Tells in `built`, an edge weld or one on a mitre's seam that `s` lays whole, the path its From/To and lengths would
/// run along where a notch cuts its joint, and what is laid of it, as [`super::meant::whole_path`] does for a fillet; and
/// the pieces past the notch that nobody picked, where the builder did not.
pub(super) fn whole_row_told(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    let Some(row) = notched::row(s, parts) else { return };
    if !built.notices.iter().any(tells_not_picked) {
        built.notices.extend(row.told());
    }
    if row_of(s, 0.0, false).is_some() {
        return;
    }
    let paths = row_paths(&row);
    if paths.iter().all(|path| path.open.is_empty()) {
        return;
    }
    let length = row.own.iter().filter_map(Piece::joint).map(|piece| piece.length()).sum::<f64>();
    built.notices.retain(|n| !matches!(n, WeldNotice::PathLength { .. } | WeldNotice::JointPaths { .. }));
    built.notices.extend(lengths_told(&paths));
    built.notices.push(WeldNotice::FootLaid { length });
}

/// The weld `s` as set, its lengths laid along its path whatever its builder: by that builder where
/// it lays them, else its bead whole and cut to them.
pub(super) fn build(s: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let _asking = super::Asking::start(parts);
    let lengths = row_of(s, 0.0, false).is_some();
    if (!lengths && task.is_none()) || !runs_along(s, parts) {
        return build_as_set(s, parts, task, curved);
    }
    // (rods picked with a curved joint: each weld lays the lengths on its own joints, as one of several joints does)
    if lengths && let Some(built) = super::one_by_one::beside_rounds(s, parts, task, curved) {
        return built.map(|(mut built, start)| {
            super::lying::left_told(s, parts, &mut built);
            (built, start)
        });
    }
    // (no editor open: what one would keep, kept for this build)
    let own = WeldEdit::with_curved(curved).next_task();
    let task = task.unwrap_or(&own);
    if !lengths {
        // the open Weld panel: the bead kept for the lengths it may ask for next, and how long its
        // path is, which the panel shows and starts From/To from
        let whole = whole(&whole_of(s), parts, task, curved)?;
        let mut notices = whole.notices.clone();
        whole_foot_told(s, &whole.paths, &mut notices);
        if !whole.paths.is_empty() && !notices.iter().any(|n| matches!(n, WeldNotice::PathLength { .. })) {
            notices.push(WeldNotice::PathLength { length: whole.paths.iter().map(Path::length).sum() });
        }
        if !whole.paths.is_empty() && whole.paths.iter().all(|path| path.closed) {
            notices.push(WeldNotice::PathCloses);
        }
        // (over an opening in the joint one path runs on, read here in two: its builder tells it when
        // lengths are laid)
        let told =
            |n: &WeldNotice| matches!(n, WeldNotice::JointPaths { .. } | WeldNotice::Fillet(crate::weld_fillet::FilletNotice::StopsAtGap { .. }));
        if !notices.iter().any(told)
            && let Some(apart) = joint_paths(&whole.paths)
        {
            let all: f64 = whole.paths.iter().map(Path::length).sum();
            notices = notices
                .into_iter()
                .flat_map(|n| {
                    let sum = matches!(n, WeldNotice::PathLength { length } if (length - all).abs() <= TOUCH);
                    std::iter::once(n).chain(sum.then(|| apart.clone()))
                })
                .collect();
        }
        return Ok((BuiltWeld { bodies: whole.bodies.clone(), notices }, None));
    }
    let first = cut_first(s, parts, task, curved);
    if first && let Some(built) = cut_or_refused(s, parts, task, curved) {
        return built;
    }
    let own = build_as_set(s, parts, Some(task), curved);
    if own.as_ref().is_ok_and(|(built, _)| laid(s, &built.notices)) {
        return own.map(|(built, start)| (with_other_side_cut(s, parts, task, curved, built, start.as_ref()), start));
    }
    // (every length over an opening: read below stretch by stretch, the path would end before them)
    let over_opening = match &own {
        Err(WeldBuildRefusal::Fillet(why)) => crate::weld_fillet::openings::over_opening(why),
        Err(WeldBuildRefusal::Picks(why)) => *why == super::seam_openings::ALL_OPEN,
        _ => false,
    };
    if over_opening {
        return own;
    }
    if !first && let Some(built) = cut_or_refused(s, parts, task, curved) {
        return built;
    }
    // built whole: said so, never silently
    own.map(|(mut built, start)| {
        if !laid(s, &built.notices) && !built.notices.iter().any(|n| matches!(n, WeldNotice::ExtentNotShown | WeldNotice::SpansNotShown)) {
            row_not_shown(s, &mut built.notices);
        }
        (built, start)
    })
}

/// Tells in `notices` of the fillet `s`, laid whole along `paths`, the one path its From/To and lengths run along over a
/// notch in a round or bent foot, and what is laid of it, where its builder told a path a piece, or none.
fn whole_foot_told(s: &WeldSettings, paths: &[Path], notices: &mut Vec<WeldNotice>) {
    let told = |of: fn(&WeldNotice) -> bool| notices.iter().any(of);
    let one_path = told(|n| matches!(n, WeldNotice::PathLength { .. })) && !told(|n| matches!(n, WeldNotice::JointPaths { .. }));
    if s.weld_type != "fillet" || s.both_sides || one_path || paths.iter().all(|path| path.open.is_empty()) {
        return;
    }
    notices.retain(|n| !matches!(n, WeldNotice::PathLength { .. } | WeldNotice::JointPaths { .. }));
    notices.extend(lengths_told(paths));
    if !notices.iter().any(|n| stopped_at(n).is_some()) {
        let laid: Vec<f64> = paths.iter().flat_map(|path| path.on_joint([0.0, path.length()])).map(|[from, to]| to - from).collect();
        let stops = crate::weld_fillet::FilletNotice::StopsAtGap { joint: 1, stretches: laid.len(), length: laid.iter().sum() };
        notices.push(WeldNotice::Fillet(stops));
    }
}

/// A fillet on both sides whose builder laid the arrow side's lengths but not the other side's: that side
/// cut to them from its whole bead, where it has one (the heel of a bent sheet's foot, whose bead in the
/// bend's curve is only made whole, B34-2). `built` as it is where that does not build either, or the
/// whole bead is the arrow side's again.
fn with_other_side_cut(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    task: &WeldTask,
    curved: bool,
    built: BuiltWeld,
    start: Option<&WeldPick>,
) -> BuiltWeld {
    if s.weld_type != "fillet" || !s.both_sides || !other_side_lost(&built) {
        return built;
    }
    let side = |name: &str| WeldSettings { both_sides: false, side: name.to_owned(), ..starting_at(s, start) };
    let (arrow, other) = (side("arrow"), side("other"));
    let shift = s.spans.as_ref().filter(|_| s.staggered).map_or(0.0, |r| r.pitch_mm / 2.0);
    let far = || -> Result<Option<BuiltWeld>> {
        let behind = whole(&whole_of(&other), parts, task, curved)?;
        let near = whole(&whole_of(&arrow), parts, task, curved)?;
        let beads = |bodies: &[Body]| BuiltWeld { bodies: bodies.to_vec(), notices: Vec::new() };
        if super::not_twice(&mut beads(&near.bodies), beads(&behind.bodies)).is_none() {
            return Ok(None);
        }
        lay(&other, parts, Some((task, curved)), &behind.bodies, &behind.notices, &behind.paths, shift, true, None).map(Some)
    };
    let Ok(Some(far)) = far() else { return built };
    let mut both = built;
    both.notices.retain(|n| !matches!(n, WeldNotice::OtherSideNotBuilt { .. }));
    other_side_added(&mut both, Ok(far), false);
    both
}

/// [`cut_from_start`], or its refusal where the path is known and no length lies on it (a part made
/// shorter than the weld's start, B38-5): the bead whole would weld what nobody asked for. `None`
/// where the lengths cannot be cut. Refused too where all of them lie over a notch.
fn cut_or_refused(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    use crate::weld_fillet::{FilletRefusal, PAST_END};
    // (a row of spots: a cut goes through one, [`along_curves`])
    if s.seam_pitch.is_some() {
        return None;
    }
    match cut_from_start(s, parts, task, curved) {
        Err(WeldBuildRefusal::Fillet(why))
            if matches!(why, FilletRefusal::Invalid(PAST_END) | FilletRefusal::AllSectionsSkipped) || openings::over_opening(&why) =>
        {
            Some(Err(why.into()))
        }
        cut => cut.ok().map(Ok),
    }
}

/// Whether a builder's `notices` say it laid the lengths of `s` itself, on the whole of its path.
fn laid(s: &WeldSettings, notices: &[WeldNotice]) -> bool {
    if notices.iter().any(|n| matches!(n, WeldNotice::ExtentNotShown | WeldNotice::SpansNotShown)) {
        return false;
    }
    let count = |of: fn(&WeldNotice) -> bool| notices.iter().filter(|n| of(n)).count();
    let runs = count(|n| matches!(n, WeldNotice::PathRun { .. } | WeldNotice::PathCourse { .. }));
    let rows = count(|n| matches!(n, WeldNotice::Sections { .. }));
    // (a From/To alone tells where it runs; a row, its lengths)
    let told = if s.spans.is_some() { rows > 0 } else { runs > 0 };
    // all around asked and only the picked side laid
    let apart = s.all_around && count(|n| matches!(n, WeldNotice::AroundNotBuilt { why } if !why.starts_with(super::through::EACH_WALL))) > 0;
    told && !apart
}

/// Whether the bead of `s` is a builder's that lays no lengths, known before any are tried: curved
/// beads, a foot's own bead all around (it tells its course), passes swept round a foot, and a bead round
/// a bend tighter than its leg. Else a length would be laid with another bead than the whole weld's.
fn cut_first(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool) -> bool {
    // (a mitre's seam that a notch cuts in pieces: its builder lays them on the piece clicked alone)
    if notched::row(s, parts).is_some_and(|row| row.on_mitre()) {
        return true;
    }
    // (a folded corner and the seam up from it: its builder lays them whole, as one)
    if super::corner_fill::one_run(s, parts) {
        return true;
    }
    if s.weld_type != "fillet" || s.stretch.is_some() {
        return false;
    }
    // (one rod or bend with shaped ends: its builder lays them, W378)
    if super::lying::lays_lengths(s, parts) {
        return false;
    }
    if super::tight_bends::cut_from_whole(s, parts) {
        return true;
    }
    // (round a bar's sawn end the bead stops at the bar's sides: its builder lays none, and with another joint
    // picked the lengths would be laid on that one alone)
    if super::sawn::stops_short(s, parts) {
        return true;
    }
    let one = whole_of(&WeldSettings { both_sides: false, ..s.clone() });
    // (nor one whose leg follows the plate's edge)
    if super::plate_edge::picked_so(&one, parts) {
        return true;
    }
    if curved::chosen(&one, parts)
        || super::foot::leans(&one, parts)
        || super::foot::laid_along(&one, parts)
        || (curved && curved::joint(&one, parts, Some(task)).is_some())
    {
        return true;
    }
    // (the gap builder tells its course too, and lays its lengths itself: [`on_joints`])
    let across_gap =
        || picked(&one, "line", parts).is_ok_and(|line| fillet_joints(&line, parts).0.iter().all(|pick| super::stand_apart(pick, parts)));
    one.all_around
        && !fillet_runs_closed(&one, parts)
        && (fillet_in_passes(&one)
            || !across_gap() && whole(&one, parts, task, curved).is_ok_and(|w| w.notices.iter().any(|n| matches!(n, WeldNotice::PathCourse { .. }))))
}

/// [`cut`] from the weld's saved start; where it has none yet, from the end the builders that lay
/// lengths themselves start at ([`from_start`]), and that start for it to save: else a change of its
/// size or face that hands it from one to the other would move it to its path's other end.
fn cut_from_start(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let start = chosen_start(s, parts, task, curved)?;
    Ok((cut(&starting_at(s, start.as_ref()), parts, task, curved)?, start))
}

/// The start [`cut_from_start`] cuts the weld `s` from, for it to save; none where it has one.
fn chosen_start(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool) -> Result<Option<WeldPick>> {
    Ok(if s.picks.contains_key("start") {
        None
    } else {
        let of = |one: &WeldSettings| -> Result<Option<WeldPick>> {
            Ok(whole_in_row(&whole_of(one), parts, task, curved)?.paths.first().and_then(|path| new_start(s, parts, path)))
        };
        // (both sides, and the other side alone where the arrow side builds: the arrow side's, B11-7)
        let arrow = || of(&WeldSettings { both_sides: false, side: "arrow".to_owned(), ..s.clone() });
        let other = s.side == "other" && !s.all_around && !fillet_runs_closed(s, parts);
        match (s.weld_type == "fillet", s.both_sides) {
            (true, true) => arrow()?,
            (true, false) if other => match arrow() {
                Ok(Some(start)) => Some(start),
                _ => of(s)?,
            },
            _ => of(s)?,
        }
    })
}

/// The start a weld along `path` has where none is saved, as a pick on a part it was picked on: a face
/// at the path's start, chosen as by the builders that lay lengths themselves (T345).
fn new_start(s: &WeldSettings, parts: &[(&str, &Body)], path: &Path) -> Option<WeldPick> {
    start_between(s, parts, path.closed, [path.at(0.0), path.at(path.length())])
}

/// [`new_start`] of a path, `closed` or not, that runs from the first of `ends` to the second.
fn start_between(s: &WeldSettings, parts: &[(&str, &Body)], closed: bool, ends: [[f64; 3]; 2]) -> Option<WeldPick> {
    let all: Vec<Picked> = ["line", "groove", "area"].into_iter().filter_map(|kind| picked(s, kind, parts).ok()).flatten().collect();
    let order = named(&[&all]);
    let bodies: Vec<&Body> = order.iter().filter_map(|&i| parts.get(i).map(|p| p.1)).collect();
    let [at, end] = ends.map(Vec3::from);
    let found = if closed { ring_start(&bodies, at) } else { from_start(None, &bodies, Vec::new(), [at, end]).map(|f| f.1) };
    start_pick(parts, &order, found.ok()??)
}

/// Whether `why` is that an end of a length did not cut the bead.
fn not_cut(why: &WeldBuildRefusal) -> bool {
    *why == NOT_CUT || matches!(why, WeldBuildRefusal::NotCut(_))
}

/// The weld `s` built whole and cut to its lengths, a fillet on both sides each side on its own.
fn cut(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "lengths_cut");
    let one = |s: &WeldSettings, shift: f64, second: bool, from: Option<[f64; 3]>| -> Result<BuiltWeld> {
        let whole = whole_in_row(&whole_of(s), parts, task, curved)?;
        let cut_to =
            |bodies: &[Body], notices: &[WeldNotice]| lay(s, parts, Some((task, curved)), bodies, notices, &whole.paths, shift, second, from);
        // (never by a cut: under a wide cap one goes through the opposite side's too)
        if s.weld_type == "edge"
            && let Some(caps) = round_tab::caps_laid(s, parts, &whole, (shift, second, from))
        {
            return Ok(caps);
        }
        // (a foot's own bead tells its course)
        let round_foot = s.weld_type == "fillet" && s.blend_toes && whole.notices.iter().any(|n| matches!(n, WeldNotice::PathCourse { .. }));
        match cut_to(&whole.bodies, &whole.notices) {
            // (blended toes laid round a foot, which the kernel does not cut here: the same bead in flat strips)
            Err(why) if round_foot && (not_cut(&why) || matches!(why, WeldBuildRefusal::Kernel(_))) => {
                let strips = super::foot::in_strips(|| build_as_set(&whole_of(s), parts, Some(task), curved));
                strips.and_then(|(built, _)| cut_to(&built.bodies, &built.notices)).map_err(|_| why)
            }
            // (round a flush tab, under a cap that reaches the tab's middle from both its sides)
            Err(why) if s.weld_type == "butt" => round_tab::laid(s, parts, (task, curved), &whole).ok_or(why),
            cut => cut,
        }
    };
    // (a mitre's two seams run along one course, cut together unless one is half a pitch on)
    let cap = s.weld_type == "edge" && (s.staggered || mitre_picked(s, parts).is_none());
    if !(s.weld_type == "fillet" || cap) || !s.both_sides {
        return one(s, 0.0, false, None);
    }
    let side = |name: &str| WeldSettings { both_sides: false, side: name.to_owned(), ..s.clone() };
    let shift = s.spans.as_ref().filter(|_| s.staggered).map_or(0.0, |r| r.pitch_mm / 2.0);
    let mut near = one(&side("arrow"), 0.0, false, None)?;
    // the other side's lengths from the same end as these (W114)
    let from = near.notices.iter().find_map(|n| match n {
        WeldNotice::Sections { run, .. } | WeldNotice::PathRun { ends: run } => Some(run[0]),
        WeldNotice::PathCourse { points } => points.first().map(|p| p.1),
        _ => None,
    });
    // (an edge weld has one row of lengths for both its sides, told once)
    let mut behind = WeldSettings { near_way: super::other_side::way_round(&near.notices), ..side("other") };
    behind.near_ways = super::other_side::ways_round(&near.notices).or_else(|| course_ways(&side("arrow"), parts, task, curved, &near.notices));
    let mut far = one(&behind, shift, !cap, from);
    // (a From/To typed for both: beside each other round a ring too)
    if let Some(turned) = far.as_ref().ok().and_then(|far| super::limits::turned_behind(&behind, &near.notices, &far.notices)) {
        far = one(&turned, shift, !cap, from);
    }
    // (its lengths do not come clear of a tight bend: both sides smaller and told, not this one alone)
    if matches!(&far, Err(why) if not_cut(why)) && super::tight_bends::cut_from_whole(s, parts) {
        return Err(NOT_CUT);
    }
    if cap && let Ok(far) = &mut far {
        let of_path = |n: &WeldNotice| {
            matches!(
                n,
                WeldNotice::PathLength { .. }
                    | WeldNotice::JointPaths { .. }
                    | WeldNotice::PathRun { .. }
                    | WeldNotice::PathCourse { .. }
                    | WeldNotice::Sections { .. }
            )
        };
        far.notices.retain(|n| !of_path(n) && !near.notices.contains(n));
    }
    // (round a tube, inside and outside: at one pitch the two rows drift apart)
    let round = shift > 0.0 && s.weld_type == "fillet" && super::path_closes(&near.notices);
    let drift = far.as_ref().ok().filter(|_| round).and_then(|far| super::other_side::drift_told(&near.notices, &far.notices));
    let laid = near.bodies.len();
    other_side_added(&mut near, far, false);
    near.notices.extend(drift.filter(|_| near.bodies.len() > laid));
    // (beads that cross are one, as in the whole weld: both sides of an open corner share the gap in it)
    if s.weld_type == "fillet" && s.merge_crossing {
        near.bodies = super::crossings_joined(std::mem::take(&mut near.bodies));
    }
    Ok(near)
}

/// The way round of each closed course of `near`, the arrow side of a weld with a From/To alone on several, which `told` of
/// the first one's only. `None` for any other: one course is turned by [`super::limits::turned_behind`].
fn course_ways(
    near: &WeldSettings,
    parts: &[(&str, &Body)],
    task: &WeldTask,
    curved: bool,
    told: &[WeldNotice],
) -> Option<Vec<crate::weld_fillet::PathWay>> {
    if near.extent.is_none() || near.spans.is_some() || !told.iter().any(|n| matches!(n, WeldNotice::JointPaths { .. })) {
        return None;
    }
    let start = picked(near, "start", parts).ok()?.into_iter().next();
    let start = start.as_ref().and_then(|p| Some((parts.get(p.part)?.1, p)));
    let whole = whole_in_row(&whole_of(near), parts, task, curved).ok()?;
    let paths = started(&whole.paths, start, first_pick(near, parts), None, None);
    let way = |path: &Path| ([path.at(0.0), path.at(0.25 * path.length())], 0.0);
    let ways: Vec<_> = paths.iter().filter(|path| path.closed).map(way).collect();
    (!ways.is_empty()).then_some(ways)
}

/// A weld along a sketch's curves `segs` (a seam on a sheet), built whole as `built`, cut to the
/// lengths of `s`; whole, with a notice, where they are not cut. A row of spots never is: a cut goes through
/// one, and its symbol would count the ones cut off.
pub(super) fn along_curves(s: &WeldSettings, parts: &[(&str, &Body)], mut built: BuiltWeld, segs: &[PathSeg]) -> BuiltWeld {
    let Some(path) = course(segs) else {
        row_not_shown(s, &mut built.notices);
        return built;
    };
    if row_of(s, 0.0, false).is_none() {
        built.notices.push(WeldNotice::PathLength { length: path.length() });
        built.notices.extend(path.closed.then_some(WeldNotice::PathCloses));
        return built;
    }
    if s.seam_pitch.is_some() {
        row_not_shown(s, &mut built.notices);
        return built;
    }
    match lay(s, parts, None, &built.bodies, &built.notices, std::slice::from_ref(&path), 0.0, false, None) {
        Ok(cut) => cut,
        Err(_) => {
            row_not_shown(s, &mut built.notices);
            built
        }
    }
}

/// The course along the lines and arcs `segs`.
fn course(segs: &[PathSeg]) -> Option<Path> {
    exact_path(segs).and_then(|path| path_course(&path)).ok().and_then(Path::through)
}

/// The closed courses `edges`, each its points in order, make end to end, as the Weld panel is told them;
/// none where one of them does not close.
pub(super) fn closed_courses(edges: &[Vec<[f64; 3]>]) -> Vec<WeldNotice> {
    let piece = |points: &Vec<[f64; 3]>| Piece::through(points, points.windows(2).map(|w| far(w[0], w[1])).sum());
    let paths = chained(edges.iter().filter_map(piece).collect());
    if !paths.iter().all(|path| path.closed) {
        return Vec::new();
    }
    paths.into_iter().map(|path| WeldNotice::PathCourse { points: path.points }).collect()
}

/// The lengths of a weld along a path of lines and arcs ([`stretches`]).
pub(super) struct Stretches {
    /// Each length's own part of the path; the whole path where it is all of it.
    pub(super) runs: Vec<Vec<PathSeg>>,
    /// What the Weld panel is told of the path and its lengths.
    pub(super) notices: Vec<WeldNotice>,
    /// The start chosen afresh, for the weld to save.
    pub(super) start: Option<WeldPick>,
}

/// The lengths of `s` along the lines and arcs `segs`, for a builder that lays each as a weld of its
/// own: placed and told as [`lay`] cuts them. `None` for a weld without lengths. `choose`: a start is
/// chosen where none is saved.
///
/// # Errors
/// [`NO_COURSE`] for a path that is not read, and [`row_round`]'s.
pub(super) fn stretches(s: &WeldSettings, parts: &[(&str, &Body)], segs: &[PathSeg], choose: bool) -> Result<Option<Stretches>> {
    let Some(row) = row_of(s, 0.0, false) else { return Ok(None) };
    let segs = exact_path(segs)?;
    let drawn = course(&segs).ok_or(NO_COURSE)?;
    let chosen = if choose && !s.picks.contains_key("start") { new_start(s, parts, &drawn) } else { None };
    let start = picked(&starting_at(s, chosen.as_ref()), "start", parts)?.into_iter().next();
    let start = start.as_ref().and_then(|p| Some((parts.get(p.part)?.1, p)));
    let path = drawn.started_at(start, first_pick(s, parts));
    let length = path.length();
    let mut said = Vec::new();
    let mut laid = row_round(&row, length, path.closed, 1, &mut said)?;
    // round a closed course a From/To runs on over its start
    if path.closed
        && s.spans.is_none()
        && let [one] = &mut laid[..]
    {
        one.span = [row.offset / length, (row.offset + row.length.min(length)) / length];
        said.clear();
    }
    if path.closed && s.spans.is_some() {
        crate::weld_fillet::row_over_start(&row, length, 1, &mut laid, &mut said);
    }

    // where along `segs` the course starts, and whether it runs the other way
    let from = if path.closed { drawn.place(path.at(0.0)).1 } else { 0.0 };
    let turned = !path.closed && far(path.at(0.0), drawn.at(0.0)) > far(path.at(0.0), drawn.at(length));
    let run = |[a, b]: [f64; 2]| -> Result<Vec<PathSeg>> {
        if b - a >= length - 1e-6 {
            return Ok(segs.clone());
        }
        let [a, b] = if turned { [length - b, length - a] } else { [a + from, b + from] };
        let round = if path.closed && a >= length { length } else { 0.0 };
        let [a, b] = [a - round, b - round];
        let mut run = Vec::new();
        // (over a closed path's start: its end, then its beginning)
        for [a, b] in [[a, b.min(length)], [0.0, b - length]] {
            if b - a > TOUCH {
                run.extend(sub_path(&segs, [a, b])?);
            }
        }
        if run.is_empty() { Err(NOT_CUT) } else { Ok(run) }
    };
    let mm = |span: [f64; 2]| span.map(|t| t * length);
    let runs = laid.iter().filter(|l| !l.skip).map(|l| run(mm(l.span))).collect::<Result<Vec<_>>>()?;

    let mut notices = vec![WeldNotice::PathLength { length }];
    if s.extent.is_some() {
        notices.push(path.told());
    }
    if s.spans.is_some() {
        let placed = |l: &crate::weld_fillet::Laid| {
            let along = mm(l.span);
            PlacedSection { number: l.number, ends: along.map(|t| path.at(t)), skip: l.skip, other_side: false, along }
        };
        notices.push(sections_told([path.at(0.0), path.at(length)], laid.iter().map(placed).collect(), false));
        notices.extend(said.into_iter().map(WeldNotice::Fillet));
    } else if !said.is_empty() {
        notices.push(WeldNotice::ExtentPastEnd { length });
    }
    Ok(Some(Stretches { runs, notices, start: chosen }))
}

/// Whether the butt weld `s`, built whole as `bodies`, runs along a course that turns.
pub(super) fn bends(s: &WeldSettings, parts: &[(&str, &Body)], bodies: &[Body]) -> bool {
    let round = |p: &Picked| parts.get(p.part).is_some_and(|(_, b)| (0..b.face_count()).any(|f| b.planar_face(f).is_none()));
    picked(s, "groove", parts).is_ok_and(|groove| groove.iter().any(round))
        && groove_pieces(s, parts, bodies).is_some_and(|pieces| chained(pieces).iter().any(|p| !p.straight()))
}

/// An edge or a run of a course: points along it, each with how far along it is (mm). Of a fillet's joint, the edge it was read
/// from too, as its part and its place there.
#[derive(Clone)]
struct Piece(Vec<(f64, [f64; 3])>, Option<(usize, usize)>);

impl Piece {
    /// Through `points`, `length` long.
    fn through(points: &[[f64; 3]], length: f64) -> Option<Self> {
        let mut run = 0.0;
        let mut out: Vec<(f64, [f64; 3])> = vec![(0.0, *points.first()?)];
        for pair in points.windows(2) {
            let [p, q] = pair else { continue };
            let step = far(*p, *q);
            if step > 1e-9 {
                run += step;
                out.push((run, *q));
            }
        }
        if !(run > 1e-6 && length.is_finite() && length > 0.0) {
            return None;
        }
        // (read off points on the curve, a hair shorter than it is)
        Some(Self(out.into_iter().map(|(s, p)| (s * length / run, p)).collect(), None))
    }

    fn line(a: [f64; 3], b: [f64; 3]) -> Option<Self> {
        Self::through(&[a, b], far(a, b))
    }

    /// Record edge `edge` of `body`, on its exact curve, as long as the kernel measures it.
    fn edge(body: &Body, edge: usize) -> Option<Self> {
        let curve = body.edge_curve(edge)?;
        let [a, b] = curve.interval();
        let steps = if matches!(curve.kind(), EdgeCurveKind::Line) { 1 } else { STEPS };
        let points = (0..=steps).map(|k| curve.point(a + (b - a) * f64::from(k) / f64::from(steps)).map(arr)).collect::<Option<Vec<_>>>()?;
        Self::through(&points, crate::weld_fillet::edge_length(body, edge).ok()?)
    }

    /// The run of a found joint, its arc round a bend.
    fn joint(joint: &FoundJoint) -> Option<Self> {
        let [a, b] = joint.path;
        let Some(arc) = joint.arc else { return Self::line(a, b) };
        let from = vsub(a, arc.centre);
        let at = |turn: f64| vadd(arc.centre, rotate_about_m(from, arc.axis, turn));
        // (the way round that ends where the run does)
        let turn = [arc.sweep, -arc.sweep].into_iter().min_by(|x, y| far(at(*x), b).total_cmp(&far(at(*y), b)))?;
        let points: Vec<[f64; 3]> = (0..=STEPS).map(|k| at(turn * f64::from(k) / f64::from(STEPS))).collect();
        Self::through(&points, arc.radius * arc.sweep)
    }

    fn length(&self) -> f64 {
        self.0.last().map_or(0.0, |p| p.0)
    }

    fn ends(&self) -> Option<[[f64; 3]; 2]> {
        Some([self.0.first()?.1, self.0.last()?.1])
    }

    fn reversed(&self) -> Self {
        let length = self.length();
        Self(self.0.iter().rev().map(|&(s, p)| (length - s, p)).collect(), self.1)
    }

    /// `next`, which starts where this ends, added to it.
    fn on_into(&mut self, next: &Self) {
        let from = self.length();
        self.0.extend(next.0.iter().skip(1).map(|&(s, p)| (from + s, p)));
    }

    /// The points a quarter, half and three quarters of the way along.
    fn between(&self) -> [[f64; 3]; 3] {
        [0.25, 0.5, 0.75].map(|t| point_at(&self.0, t * self.length()))
    }

    /// The ways it runs where it starts and where it ends.
    fn ways(&self) -> Option<[[f64; 3]; 2]> {
        let last = self.0.len().checked_sub(1)?;
        let way = |i: usize, j: usize| vunit(vsub(self.0.get(j)?.1, self.0.get(i)?.1));
        Some([way(0, 1)?, way(last.checked_sub(1)?, last)?])
    }
}

/// How far apart two points are.
fn far(p: [f64; 3], q: [f64; 3]) -> f64 {
    let d = vsub(p, q);
    dot(d, d).sqrt()
}

/// The point `s` along `points`.
fn point_at(points: &[(f64, [f64; 3])], s: f64) -> [f64; 3] {
    let k = points.partition_point(|p| p.0 < s).clamp(1, points.len().saturating_sub(1).max(1));
    match (points.get(k - 1), points.get(k)) {
        (Some(&(from, p)), Some(&(to, q))) => vadd(p, vscale(vsub(q, p), ((s - from) / (to - from).max(1e-12)).clamp(0.0, 1.0))),
        (Some(&(_, p)), None) => p,
        _ => [0.0; 3],
    }
}

/// `pieces` end to end: each course they make, through its first piece the way that runs. Where
/// more than two meet, a course goes on into one of them and the others make their own.
fn chained(mut pieces: Vec<Piece>) -> Vec<Path> {
    let near = |p: [f64; 3], q: [f64; 3]| far(p, q) <= TOUCH;
    // the piece that meets a run at `at`: its place, and whether it starts there
    let next = |pieces: &[Piece], at: [f64; 3]| {
        pieces.iter().enumerate().find_map(|(k, p)| {
            let [a, b] = p.ends()?;
            if near(a, at) { Some((k, true)) } else { near(b, at).then_some((k, false)) }
        })
    };
    let mut out = Vec::new();
    while !pieces.is_empty() {
        let mut run = pieces.remove(0);
        while let Some([start, end]) = run.ends() {
            // (come round)
            if near(start, end) && run.length() > 2.0 * TOUCH {
                break;
            }
            if let Some((k, starts)) = next(&pieces, end) {
                let piece = pieces.remove(k);
                run.on_into(&if starts { piece } else { piece.reversed() });
            } else if let Some((k, starts)) = next(&pieces, start) {
                let piece = pieces.remove(k);
                let mut before = if starts { piece.reversed() } else { piece };
                before.on_into(&run);
                run = before;
            } else {
                break;
            }
        }
        out.extend(Path::through(run.0));
    }
    out
}

/// [`chained`], a course running on over the notch between two of `pieces` on one straight line: the lengths of a weld
/// in pieces are one row along the whole joint (W587). Not where another piece goes off at the notch: the weld runs on
/// inside it.
///
/// `foot`, for a fillet: the parts its pieces are edges of. Then on one circle too ([`round_openings`]), and only between pieces
/// of one joint ([`one_joint`]); a course that closes starts just past its widest notch (W677).
/// shortcut: a notch that takes the end of a bend with some of the straight beside it, or lies in a curve that is no circle, still
/// parts two rows; upgrade when a fillet in lengths over one is asked for.
fn over_notches(pieces: Vec<Piece>, foot: Option<&[(&str, &Body)]>) -> Vec<Path> {
    let straight = |p: &&Piece| p.ends().is_some_and(|[from, to]| p.length() - far(from, to) <= 1e-6);
    let runs: Vec<JointRead> = pieces.iter().filter(straight).filter_map(|p| Some(JointRead { ends: p.ends()?, length: p.length() })).collect();
    let ends: Vec<[f64; 3]> = pieces.iter().filter_map(Piece::ends).flatten().collect();
    let goes_off = |at: &[f64; 3]| ends.iter().filter(|&&p| far(p, *at) <= TOUCH).count() > 1;
    let mut open: Vec<Piece> = Vec::new();
    for line in openings::lines(&runs) {
        open.extend(line.windows(2).filter_map(|w| if let [a, b] = w { Piece::line(a[1], b[0]) } else { None }));
    }
    open.extend(foot.map_or_else(Vec::new, |parts| round_openings(&pieces, parts)));
    open.retain(|notch| notch.ends().is_some_and(|ends| !ends.iter().any(goes_off) && foot.is_none_or(|parts| one_joint(&pieces, ends, parts))));
    let mut paths = chained(pieces.iter().chain(&open).cloned().collect());
    for notch in &open {
        if let Some([from, to]) = notch.ends()
            && let Some((k, on, _)) = lying_on(&paths, [from, notch.between()[1], to])
            && let Some(path) = paths.get_mut(k)
        {
            path.open.push(on);
        }
    }
    for path in paths.iter_mut().filter(|path| foot.is_some() && path.closed) {
        let widest = path.open.iter().max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0]))).map(|on| on[1]);
        if let Some(past) = widest {
            *path = path.begun_at(past.rem_euclid(path.length()));
        }
    }
    paths
}

/// The openings between those of `pieces` that lie on one circle, each as the arc over it: a notch in a round part's foot, all
/// the way round where every one is a notch. Only where the part runs on over it: half a tube is open past its two ends.
fn round_openings(pieces: &[Piece], parts: &[(&str, &Body)]) -> Vec<Piece> {
    use std::f64::consts::{PI, TAU};
    let circle = |p: &Piece| -> Option<(Track, f64, &Body, usize)> {
        let (part, edge) = p.1?;
        let body = parts.get(part)?.1;
        let round = edge_circle(body, edge)?;
        let (centre, n) = (arr(round.center), arr(round.axis.vec()));
        Some((Track::OnFlat { centre, n, y: vunit(vsub(p.0.first()?.1, centre))?, radius: round.radius }, round.radius, body, edge))
    };
    let mut taken = vec![false; pieces.len()];
    let mut out = Vec::new();
    for (i, first) in pieces.iter().enumerate() {
        let Some((round, radius, body, edge)) = circle(first).filter(|_| !taken[i]) else { continue };
        // the arcs on it, each from where to where about its axis (radians) from the first one's start
        let mut arcs: Vec<[f64; 2]> = Vec::new();
        for (p, taken) in pieces.iter().zip(&mut taken) {
            let points: Vec<[f64; 3]> = p.0.iter().map(|q| q.1).collect();
            let [from, next, _, ..] = points[..] else { continue };
            if round.length_along(&points, TOUCH).is_none_or(|long| (long - p.length()).abs() > TOUCH) {
                continue;
            }
            *taken = true;
            let ([at, ..], [on, ..], turn) = (round.place(from), round.place(next), p.length() / radius);
            arcs.push(if (on - at).rem_euclid(TAU) < PI { [at, at + turn] } else { [at - turn, at] });
        }
        arcs.sort_by(|a, b| a[0].rem_euclid(TAU).total_cmp(&b[0].rem_euclid(TAU)));
        let next = arcs.iter().cycle().skip(1);
        let mut open: Vec<[f64; 2]> = arcs.iter().zip(next).map(|(arc, next)| [arc[1], arc[1] + (next[0] - arc[1]).rem_euclid(TAU)]).collect();
        // (arcs that meet, read a hair to either side)
        open.retain(|[from, to]| (to - from) * radius > TOUCH && (TAU - (to - from)) * radius > TOUCH);
        if open.is_empty() {
            continue;
        }
        // the part runs on over an opening where an edge of the round wall over the arcs crosses it there: a notch's top, a rim
        let (mut faces, edges) = (beside_edge(body, edge), body.edge_faces_and_points());
        faces.retain(|&face| body.planar_face(face).is_none());
        let runs_on = |at: f64| {
            let turn = |p: &Vec3| (round.place(arr(*p))[0] - at + PI).rem_euclid(TAU) - PI;
            let over = |w: &[Vec3]| matches!(w, [p, q] if turn(p) * turn(q) <= 0.0 && (turn(p) - turn(q)).abs() < PI);
            edges.iter().any(|(on, points)| on.iter().any(|&face| faces.contains(&(face as usize))) && points.windows(2).any(over))
        };
        // (all along it: past the end of a tube open on one side another foot may stand at the middle)
        open.retain(|[from, to]| (1..8).all(|k| runs_on(from + (to - from) * f64::from(k) / 8.0)));
        // (the foot's own edge out past the end of the part under it is no opening: the line across lies on that part, [`begun_off`])
        let under = |p: [f64; 3]| {
            parts.iter().enumerate().any(|(k, (_, other))| first.1.is_some_and(|(part, _)| part != k) && distance_within(other, p, TOUCH) <= TOUCH)
        };
        open.retain(|&[from, to]| {
            let [a, middle, b] = [from, f64::midpoint(from, to), to].map(|at| round.at(at));
            let foot = body.closest_to_point(&[], &[edge], middle).ok().flatten().is_some_and(|foot| far(foot.to, middle) <= TOUCH);
            !foot || [0.25, 0.5, 0.75].into_iter().any(|t| !under(vadd(a, vscale(vsub(b, a), t))))
        });
        out.extend(open.into_iter().filter_map(|[from, to]| {
            let over: Vec<[f64; 3]> = (0..=STEPS).map(|k| round.at(from + (to - from) * f64::from(k) / f64::from(STEPS))).collect();
            Piece::through(&over, (to - from) * radius)
        }));
    }
    out
}

/// The foot edges past the notches in a round wall that lengths on the edges picked in `line` run on to: arcs of the circle of one
/// of them, between the same two parts, which nobody picked. A tube clicked alone names the foot nearest the click only (W677).
pub(super) fn past_round_notch(line: &[Picked], parts: &[(&str, &Body)]) -> Vec<Picked> {
    let mut out: Vec<Picked> = Vec::new();
    for p in line.iter().filter(|p| p.edge) {
        let Some(&(_, body)) = parts.get(p.part) else { continue };
        let middle = |edge: usize| Some(Piece::edge(body, edge)?.between()[1]);
        let stands_on = |q: [f64; 3]| parts.iter().enumerate().position(|(k, (_, other))| k != p.part && distance_within(other, q, TOUCH) <= TOUCH);
        if edge_circle(body, p.index).is_none() {
            continue;
        }
        let Some((own, on)) = middle(p.index).and_then(|q| Some((q, stands_on(q)?))) else { continue };
        let mut walls = beside_edge(body, p.index);
        walls.retain(|&face| body.planar_face(face).is_none());
        let mut arcs: Vec<(usize, [f64; 3])> = Vec::new();
        for (edge, (faces, _)) in body.edge_faces_and_points().iter().enumerate() {
            if faces.iter().any(|&face| walls.contains(&(face as usize)))
                && edge_circle(body, edge).is_some()
                && let Some(q) = middle(edge).filter(|&q| stands_on(q) == Some(on))
            {
                arcs.push((edge, q));
            }
        }
        let mut pieces = Vec::new();
        for &(edge, _) in &arcs {
            add_edge(&mut pieces, parts, p.part, edge);
        }
        let paths = over_notches(pieces, Some(parts));
        let lies = |path: &Path, q: [f64; 3]| path.place(q).0 <= TOUCH * TOUCH;
        let Some(path) = paths.iter().find(|path| !path.open.is_empty() && lies(path, own)) else { continue };
        for (index, at) in arcs {
            let picked = |o: &Picked| o.edge && (o.part, o.index) == (p.part, index);
            if lies(path, at) && !line.iter().any(picked) && !out.iter().any(picked) {
                out.push(Picked { part: p.part, index, at: Some(at), edge: true });
            }
        }
    }
    out
}

/// The faces along record edge `edge` of `body`, a round one in all its pieces.
fn beside_edge(body: &Body, edge: usize) -> Vec<usize> {
    body.topology().edge_faces(edge).into_iter().flat_map(|face| crate::weld_surfacing::whole_face(body, face)).collect()
}

/// Whether the two of `pieces` that an opening between `ends` parts are one joint: edges of one part along one face of it, which
/// runs on past the notch. Two webs in line are two joints.
fn one_joint(pieces: &[Piece], ends: [[f64; 3]; 2], parts: &[(&str, &Body)]) -> bool {
    let beside = |at: [f64; 3]| -> Option<(usize, Vec<usize>, bool)> {
        let own = |p: &&Piece| p.ends().is_some_and(|ends| ends.iter().any(|&end| far(end, at) <= TOUCH));
        let (part, edge) = pieces.iter().find(own)?.1?;
        let body = parts.get(part)?.1;
        Some((part, beside_edge(body, edge), bead::corners(body, edge).is_ok_and(|found| !found.is_empty())))
    };
    let [Some((a, on, corner)), Some((b, other, _))] = ends.map(beside) else { return false };
    let shared = |face: &usize| other.contains(face);
    // (a corner within one part has both its faces there: two ribs in line share their floor)
    a == b && if corner { on.iter().all(shared) } else { on.iter().any(shared) }
}

/// A course along a weld: its points, each with how far along it is (mm), whether it closes, where along it turns a
/// corner, and from where to where a hole or a notch takes it (over a closed one's start: past its length).
#[derive(Clone, Debug)]
struct Path {
    points: Vec<(f64, [f64; 3])>,
    closed: bool,
    corners: Vec<f64>,
    open: Vec<[f64; 2]>,
}

impl Path {
    /// The course through `points`; `None` for no length, or points out of order.
    fn through(mut points: Vec<(f64, [f64; 3])>) -> Option<Self> {
        points.dedup_by(|b, a| b.0 - a.0 <= 1e-9);
        let (&(start, first), &(end, last)) = (points.first()?, points.last()?);
        if !(end > 2.0 * TOUCH && start.abs() < 1e-9 && points.windows(2).all(|w| w[1].0 > w[0].0)) {
            return None;
        }
        let closed = far(first, last) <= TOUCH;
        let ways: Vec<[f64; 3]> = points.windows(2).map(|w| vunit(vsub(w[1].1, w[0].1)).unwrap_or_default()).collect();
        let turns = |a: &[f64; 3], b: &[f64; 3]| dot(*a, *b) < CORNER;
        let mut corners: Vec<f64> = ways.windows(2).zip(points.iter().skip(1)).filter(|(w, _)| turns(&w[0], &w[1])).map(|(_, p)| p.0).collect();
        if closed && ways.last().zip(ways.first()).is_some_and(|(a, b)| turns(a, b)) {
            corners.push(0.0);
        }
        Some(Self { points, closed, corners, open: Vec::new() })
    }

    /// What of the length `from` to `to` along it lies on the joint, a hole or a notch left out.
    fn on_joint(&self, [from, to]: [f64; 2]) -> Vec<[f64; 2]> {
        let rounds = if self.closed { vec![-self.length(), 0.0, self.length()] } else { vec![0.0] };
        let mut open: Vec<[f64; 2]> = rounds.iter().flat_map(|by| self.open.iter().map(move |one| one.map(|s| s + by))).collect();
        open.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let (mut on, mut at) = (Vec::new(), from);
        for [start, end] in open.into_iter().chain([[to, to]]) {
            let until = start.min(to);
            if until - at > TOUCH {
                on.push([at, until]);
            }
            at = at.max(end);
        }
        on
    }

    fn length(&self) -> f64 {
        self.points.last().map_or(0.0, |p| p.0)
    }

    fn at(&self, s: f64) -> [f64; 3] {
        // (the end of a closed course is its start: both are its points)
        let s = if self.closed && !(0.0..=self.length()).contains(&s) { s.rem_euclid(self.length()) } else { s };
        point_at(&self.points, s)
    }

    /// How far apart two places are along it, the shorter way round a closed one.
    fn apart(&self, a: f64, b: f64) -> f64 {
        let d = (a - b).abs();
        if self.closed { d.min((self.length() - d).abs()) } else { d }
    }

    /// The way it runs at `s`: at a corner, the way it goes on (`ahead`) or came.
    fn way(&self, s: f64, ahead: bool) -> Option<[f64; 3]> {
        const LEAST: f64 = 1e-4;
        let mut room = self.corners.iter().map(|&c| self.apart(c, s)).fold(f64::INFINITY, f64::min);
        if !self.closed {
            room = room.min(s.min(self.length() - s));
        }
        if room < LEAST {
            let step = 0.01_f64.min(self.length() / 4.0);
            return if ahead { vunit(vsub(self.at(s + step), self.at(s))) } else { vunit(vsub(self.at(s), self.at(s - step))) };
        }
        let step = (self.length() / 200.0).clamp(LEAST, 1.0).min(0.9 * room);
        vunit(vsub(self.at(s + step), self.at(s - step)))
    }

    /// The place on it nearest `p`: how far off (squared), and how far along.
    fn place(&self, p: [f64; 3]) -> (f64, f64) {
        let mut best = (f64::INFINITY, 0.0);
        for pair in self.points.windows(2) {
            let [(from, a), (to, b)] = pair else { continue };
            let d = vsub(*b, *a);
            let t = (dot(vsub(p, *a), d) / dot(d, d).max(1e-18)).clamp(0.0, 1.0);
            let off = vsub(p, vadd(*a, vscale(d, t)));
            let off = dot(off, off);
            if off < best.0 {
                best = (off, from + (to - from) * t);
            }
        }
        best
    }

    /// Whether it is one straight run.
    fn straight(&self) -> bool {
        self.length() - far(self.at(0.0), self.at(self.length())) <= 0.01 && self.corners.is_empty()
    }

    /// It from its other end.
    fn reversed(&self) -> Self {
        let length = self.length();
        let points = self.points.iter().rev().map(|&(s, p)| (length - s, p)).collect();
        // (a closed course's corner at its start stays there)
        let corners = self.corners.iter().map(|&c| if self.closed && c <= 0.0 { 0.0 } else { length - c }).collect();
        let open = self.open.iter().map(|&[from, to]| [length - to, length - from]).collect();
        Self { points, corners, closed: self.closed, open }
    }

    /// It, a closed one, from the place `s` along it.
    fn begun_at(&self, s: f64) -> Self {
        let length = self.length();
        if self.apart(s, 0.0) <= TOUCH {
            return self.clone();
        }
        let at = self.at(s);
        let mut points = vec![(0.0, at)];
        points.extend(self.points.iter().filter(|p| p.0 > s + 1e-9).map(|&(t, p)| (t - s, p)));
        points.extend(self.points.iter().skip(1).filter(|p| p.0 < s - 1e-9).map(|&(t, p)| (t + length - s, p)));
        points.push((length, at));
        let on = |&[from, to]: &[f64; 2]| {
            let start = (from - s).rem_euclid(length);
            [start, start + to - from]
        };
        let open = self.open.iter().map(on).collect();
        Self::through(points).map_or_else(|| self.clone(), |path| Self { open, ..path })
    }

    /// It from where the weld's saved start is (`start`: the body its pick is on, and the pick), else
    /// from the end nearest the first pick `first`; a closed one from the place nearest the start.
    fn started_at(&self, start: Option<(&Body, &Picked)>, first: Option<[f64; 3]>) -> Self {
        let length = self.length();
        if self.closed {
            return start.and_then(|(_, p)| p.at).map_or_else(|| self.clone(), |p| self.begun_at(self.place(p).1));
        }
        let ends = [self.at(0.0), self.at(length)];
        if let Some((body, p)) = start {
            // the end the start's face touches, as the builders that lay lengths themselves
            let on = |q: [f64; 3]| !p.edge && body.point_lies_on_face(p.index, q.into(), TOUCH).ok().flatten().is_some();
            match ends.map(on) {
                [true, false] => return self.clone(),
                [false, true] => return self.reversed(),
                _ => {}
            }
        }
        match start.and_then(|(_, p)| p.at).or(first) {
            Some(p) if far(p, ends[1]) + TOUCH < far(p, ends[0]) => self.reversed(),
            _ => self.clone(),
        }
    }

    /// It, a closed one, the way round that leads from the first place of `way` to the second by the shorter of the two.
    fn same_way(self, way: Option<[[f64; 3]; 2]>) -> Self {
        let Some([a, b]) = way.filter(|_| self.closed) else { return self };
        let length = self.length();
        let on = (self.place(b).1 - self.place(a).1).rem_euclid(length);
        if on > 0.5 * length { self.reversed() } else { self }
    }

    /// What the Weld panel's From/To arrows stand on: its two ends where it is straight, else
    /// points along it with every corner among them.
    fn told(&self) -> WeldNotice {
        if self.straight() {
            return WeldNotice::PathRun { ends: [self.at(0.0), self.at(self.length())] };
        }
        let mut at: Vec<f64> = (0..=TOLD).map(|k| self.length() * f64::from(k) / f64::from(TOLD)).chain(self.corners.iter().copied()).collect();
        at.sort_by(f64::total_cmp);
        at.dedup_by(|b, a| *b - *a <= 1e-6);
        WeldNotice::PathCourse { points: at.into_iter().map(|s| (s, self.at(s))).collect() }
    }
}

/// What is told of several courses apart, the lengths laid anew on each; `None` for one.
fn joint_paths(paths: &[Path]) -> Option<WeldNotice> {
    let longest = paths.iter().max_by(|a, b| a.length().total_cmp(&b.length())).filter(|_| paths.len() > 1)?;
    Some(WeldNotice::JointPaths { lengths: paths.iter().map(Path::length).collect(), closed: longest.closed })
}

/// What is told of the paths that `joints` and the edges `edges` of parts make end to end.
pub(super) fn paths_told(joints: &[FoundJoint], edges: &[(&Body, usize)]) -> Vec<WeldNotice> {
    let edges = edges.iter().filter_map(|&(body, edge)| Piece::edge(body, edge));
    lengths_told(&chained(joints.iter().filter_map(Piece::joint).chain(edges).collect()))
}

/// How much of `joints` the beads `bodies` lie along (mm).
pub(super) fn laid_on(joints: &[FoundJoint], bodies: &[Body]) -> f64 {
    let paths = joints.iter().filter_map(|joint| Path::through(Piece::joint(joint)?.0));
    paths.map(|path| laid_along(&path, bodies)).sum()
}

/// The courses the weld `s`, built whole as `built`, runs along: the ones its builder tells, else
/// read from the parts' edges it was laid on. None where a length means nothing (a relief filled).
fn paths(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool, built: &BuiltWeld) -> Vec<Path> {
    let _span = solidcraft_profile::span("weld", "lengths_course");
    if built.notices.contains(&WeldNotice::NoPath) || built.bodies.is_empty() {
        return Vec::new();
    }
    let told = |n: &WeldNotice| if let WeldNotice::PathCourse { points } = n { Path::through(points.clone()) } else { None };
    let mut told: Vec<Path> = built.notices.iter().filter_map(told).collect();
    if let Some(path) = told.first_mut() {
        // (round a groove that holes interrupt: one course, all of them in it)
        for notice in &built.notices {
            if let WeldNotice::PathOpen { stretches } = notice {
                path.open.extend(stretches);
            }
        }
        return told;
    }
    // (on a stretch of its joint, that stretch: the parts' edges run on past it)
    if s.weld_type == "butt" && s.stretch.is_some() {
        return chained(super::stretch_joint(s, parts).ok().as_ref().and_then(Piece::joint).into_iter().collect());
    }
    let mut pieces = match s.weld_type.as_str() {
        "fillet" => root_pieces(s, parts, task, curved, built),
        "butt" => groove_pieces(s, parts, &built.bodies).unwrap_or_default(),
        "edge" => cap_pieces(s, parts, &built.bodies),
        _ => {
            if let Some((_, segs)) = super::lap::rim(s, parts).or_else(|| super::round_seam::ring(s, parts)) {
                return course(&segs).into_iter().collect();
            }
            let corners: Vec<[f64; 3]> = seam_line(s, parts).map(|(line, _)| line.iter().filter_map(|p| p.at).collect()).unwrap_or_default();
            return chained(corners.windows(2).filter_map(|w| Piece::line(w[0], w[1])).collect());
        }
    };
    // a straight bead on no edge read here (over a groove, in one part's own slit, beside a bar lying
    // on a plate): along itself
    if pieces.is_empty()
        && !rings(&built.bodies)
        && let Some([a, b]) = super::lying::root(s, parts).or_else(|| bead_run(&lengthwise(&built.bodies)))
    {
        pieces.extend(Piece::line(a, b));
    }
    // the piece picked first put first, so that its course is the first one
    if let Some(first) = first_pick(s, parts) {
        let off = |p: &Piece| p.0.windows(2).map(|w| to_segment(first, [w[0].1, w[1].1])).fold(f64::INFINITY, f64::min);
        if let Some(k) = (0..pieces.len()).min_by(|&i, &j| off(&pieces[i]).total_cmp(&off(&pieces[j]))) {
            pieces.swap(0, k);
        }
    }
    over_notches(pieces, (s.weld_type == "fillet").then_some(parts))
}

/// How long the two sides of a weld are, mm ([`side_lengths`]): its arrow side, or its only one, then
/// the other side of a weld on both sides. `None`: not known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideLengths {
    /// The whole path the side runs along, whatever From/To or lengths are laid on it.
    pub joint: [Option<f64>; 2],
    /// What is laid of it: an intermittent row's lengths, a From/To's, else all of it.
    pub deposited: [Option<f64>; 2],
}

/// How long the weld `s` is, laid on `parts` as `built`, for the weld list: as its builder tells it,
/// else read along its bead; never times its passes. Not known for a weld that runs along no path (a
/// spot, a plug, a relief filled), nor where what is laid cannot be told apart: a wrong length in
/// the list is worse than none.
pub fn side_lengths(s: &WeldSettings, parts: &[(&str, &Body)], built: &BuiltWeld) -> SideLengths {
    // (between limits, the From/To they measured)
    let (extent, other_extent) = (super::laid_extent(s, &built.notices), super::behind_measured(&built.notices));
    let s = &WeldSettings { extent, other_extent, ..s.clone() };
    // (the arrow side not laid: the other one is the weld's only side)
    if built.notices.iter().any(super::other_side::arrow_lost)
        && let Some((_, other)) = halves(s, parts).or_else(|| s.sides_alone())
    {
        return side_lengths(&other, parts, built);
    }
    // (a surfacing layer lies along no joint: the length told is one of its rows')
    if s.weld_type == "surfacing" {
        return SideLengths { joint: [None; 2], deposited: [None; 2] };
    }
    if let Some(lengths) = round_crossings(s, parts, built) {
        return lengths;
    }
    let joint = joint_lengths(s, parts, built);
    let mut lengths = SideLengths { joint, deposited: deposited_lengths(s, built, joint) };
    up_to_the_limit(s, parts, built, &mut lengths);
    if other_side_lost(built) {
        (lengths.joint[1], lengths.deposited[1]) = (None, None);
    }
    lengths
}

/// How long each of `runs` ([`WeldSettings::runs_laid`]) of a weld laid as `bodies` is, on its arrow side and on its other
/// one: read on that run's joint, as [`side_lengths`] reads a weld. `whole`: what the weld's sides deposit; none is given
/// for a side whose runs do not add up to it.
pub fn run_lengths(
    runs: &[(WeldSettings, Vec<WeldNotice>)],
    parts: &[(&str, &Body)],
    bodies: &[Body],
    whole: [Option<f64>; 2],
) -> Vec<[Option<f64>; 2]> {
    let alone = |(run, told): &(WeldSettings, Vec<WeldNotice>)| {
        // (what is told of the path is told of the whole weld's)
        let notices = told.iter().filter(|n| !of_path(n)).cloned().collect();
        side_lengths(run, parts, &BuiltWeld { bodies: bodies.to_vec(), notices }).deposited
    };
    let long: Vec<[Option<f64>; 2]> = runs.iter().map(alone).collect();
    let adds_up = [0, 1].map(|side| {
        let all = long.iter().map(|run| run[side]).sum::<Option<f64>>();
        all.zip(whole[side]).is_some_and(|(all, whole): (f64, f64)| (all - whole).abs() <= TOUCH)
    });
    long.iter().map(|run| [0, 1].map(|side| run[side].filter(|_| adds_up[side]))).collect()
}

/// The `lengths` of a fillet with a bead that stops at its standard's gap limit or at a notch, or a length left out (W537): each
/// side's beads read as they lie, along the lines their joints' faces meet in; the path told is the whole joint's. What is
/// laid is not known all around, or where a joint picked is no straight one between two parts.
fn up_to_the_limit(s: &WeldSettings, parts: &[(&str, &Body)], built: &BuiltWeld, lengths: &mut SideLengths) {
    use crate::weld_fillet_apart::FilletNotice as Apart;
    let short = |n: &WeldNotice| match n {
        WeldNotice::FilletApart(Apart::StopsAtLimit { .. } | Apart::CutAway { .. }) => true,
        WeldNotice::Curved(words) => words.contains(super::NO_BEAD_ON),
        _ => false,
    };
    if !built.notices.iter().any(short) {
        return;
    }
    let laid = |one: &WeldSettings| -> Option<f64> {
        if one.weld_type != "fillet" || one.all_around {
            return None;
        }
        let mut length = 0.0;
        for pick in fillet_joints(&picked(one, "line", parts).ok()?, parts).0 {
            let pick = if one.side == "other" { far_pick(&pick, parts)? } else { pick };
            let [a, b] = joint_faces(&pick, parts)?.1.map(|(part, face, _)| (part, face));
            if a.0 == b.0 {
                return None;
            }
            let pair = [parts.get(a.0)?.1, parts.get(b.0)?.1];
            let own = |j: &&FoundJoint| j.arc.is_none() && j.faces.iter().all(|f| f.face == if f.part == 0 { a.1 } else { b.1 });
            let found = corners_within(pair, super::NEIGHBOUR_REACH).ok()?;
            let roots = found.iter().filter(own).filter_map(|j| crate::weld_fillet_apart::root_of(pair, j).ok());
            let paths: Vec<Path> = roots.filter_map(|[p, q]| Path::through(Piece::line(p, q)?.0)).collect();
            if paths.is_empty() {
                return None;
            }
            length += paths.iter().map(|path| read_along(path, &built.bodies)).sum::<f64>();
        }
        (length > TOUCH).then_some(length)
    };
    let read = |one: &WeldSettings| (laid(one), row_of(one, 0.0, false).is_none());
    let sides = if two_beads(s) {
        let side = |name: &str| WeldSettings { both_sides: false, side: name.to_owned(), ..s.clone() };
        let (arrow, other) = halves(s, parts).unwrap_or_else(|| (side("arrow"), side("other")));
        [read(&arrow), read(&other)]
    } else {
        [read(s); 2]
    };
    for (k, (laid, whole)) in sides.into_iter().enumerate() {
        lengths.deposited[k] = laid;
        // (a whole weld is as long as its bead, B14-6)
        if whole && laid.is_some() {
            lengths.joint[k] = laid;
        }
    }
}

fn other_side_lost(built: &BuiltWeld) -> bool {
    built.notices.iter().any(|n| matches!(n, WeldNotice::OtherSideNotBuilt { .. }))
}

/// Whether the two sides of `s` are beads along paths of their own: a fillet's, a staggered butt weld's, or two welds apart.
/// (A groove or an edge weld on both sides runs along one path.)
fn two_beads(s: &WeldSettings) -> bool {
    s.both_sides && (s.weld_type == "fillet" || s.other_side.is_some() || s.staggered_butt())
}

/// The [`side_lengths`] of a fillet round several crossings of round bars, each told apart
/// ([`super::crossing::fillet_round`]): all of them together, the one bead for both sides; of a weld of its own on each side
/// ([`super::crossing::on_each_side`]) the halves on the arrow side, then the others. `None` for any other weld.
fn round_crossings(s: &WeldSettings, parts: &[(&str, &Body)], built: &BuiltWeld) -> Option<SideLengths> {
    let length = |n: &WeldNotice| if let WeldNotice::PathLength { length } = n { Some(*length) } else { None };
    let told: Vec<f64> = built.notices.iter().filter_map(length).collect();
    if s.weld_type != "fillet" || s.path.is_some() || told.len() < 2 {
        return None;
    }
    if super::crossing::crossings(&picked(s, "line", parts).ok()?, parts).len() < 2 {
        return None;
    }
    let all = |told: &[f64]| (!told.is_empty()).then(|| told.iter().sum::<f64>());
    let Some((arrow, other)) = s.sides_apart() else {
        let (joint, laid) = (all(&told), laid_round_each(s, &told, true));
        return Some(SideLengths { joint: [joint, joint.filter(|_| !s.both_sides)], deposited: [laid, laid.filter(|_| !s.both_sides)] });
    };
    if arrow.weld_type != "fillet" || other.weld_type != "fillet" {
        return Some(SideLengths { joint: [None; 2], deposited: [None; 2] });
    }
    // (as many halves on the one side as on the other, unless the other was not laid)
    let (near, far) = told.split_at(if other_side_lost(built) { told.len() } else { told.len() / 2 });
    Some(SideLengths {
        joint: [all(near), all(far)],
        deposited: [laid_round_each(&arrow, near, false), all(far).and(laid_round_each(&other, far, false))],
    })
}

/// What `s` lays round all the crossings of [`round_crossings`] together, whose lengths are `told`: only the first one's row is told, so
/// its From/To or its row is placed round each again, as its builder placed it, `closed` or along a half. All of each for a whole
/// weld.
fn laid_round_each(s: &WeldSettings, told: &[f64], closed: bool) -> Option<f64> {
    let row = row_of(s, 0.0, false);
    let round = |length: f64| -> Option<f64> {
        let Some(row) = &row else { return Some(length) };
        let laid = row_round(row, length, closed, 1, &mut Vec::new()).ok()?;
        Some(laid.iter().filter(|l| !l.skip).map(|l| (l.span[1] - l.span[0]) * length).sum())
    };
    told.iter().map(|&length| round(length)).sum()
}

/// The path lengths of [`side_lengths`].
fn joint_lengths(s: &WeldSettings, parts: &[(&str, &Body)], built: &BuiltWeld) -> [Option<f64>; 2] {
    let length = |n: &WeldNotice| if let WeldNotice::PathLength { length } = n { Some(*length) } else { None };
    let told: Vec<f64> = built.notices.iter().filter_map(length).filter(|l| *l > 0.0).collect();
    if s.path.is_some() {
        // (each contour of a floating weld is told apart)
        let all: f64 = told.iter().sum();
        return [(all > 0.0).then_some(all); 2];
    }
    // (a path is read along whole beads only, never along a row's lengths)
    let not_shown = |n: &WeldNotice| matches!(n, WeldNotice::SpansNotShown | WeldNotice::ExtentNotShown);
    let whole = row_of(s, 0.0, false).is_none() || built.notices.iter().any(not_shown);
    let task = WeldEdit::default().next_task();
    // (round a closed one its openings are read off the bead)
    let opened = built.notices.iter().any(|n| matches!(n, WeldNotice::Fillet(crate::weld_fillet::FilletNotice::StopsAtGap { .. })));
    let along = |paths: &[Path]| {
        let one = |path: &Path| if opened && path.closed { laid_round(path, &built.bodies) } else { laid_along(path, &built.bodies) };
        let length: f64 = paths.iter().map(one).sum();
        (length > 0.0).then_some(length)
    };
    // (over an opening in the joint the path told runs on: a whole weld is as long as its bead, B14-6)
    let gaps = stops_told(s, built);
    let fillet = s.weld_type == "fillet" || (s.both_sides && s.other_side.as_ref().is_some_and(|other| other.weld_type == "fillet"));
    if whole && !fillet {
        match gaps[..] {
            [bead] if !two_beads(s) => return [Some(bead); 2],
            [arrow, other] if two_beads(s) => return [Some(arrow), Some(other)],
            _ => {}
        }
    }
    // (the path told beside such a side is the one in lengths': it runs on over the opening)
    let in_row = |other: bool| s.extent.is_some() || s.spans_of(other).is_some();
    let told = if whole && fillet && !gaps.is_empty() && !in_row(true) { Vec::new() } else { told };
    if let [bead] = gaps[..]
        && whole
        && !two_beads(s)
        && !s.all_around
        && picked(s, "line", parts).is_ok_and(|line| fillet_joints(&line, parts).0.len() == 1)
    {
        return [Some(bead); 2];
    }
    let first = told.first().copied();
    if !two_beads(s) {
        let read = || if whole && runs_along(s, parts) { along(&paths(s, parts, &task, false, built)) } else { None };
        // (all around, a builder may tell only one of the sides it laid)
        let one = if s.all_around { read().or(first.filter(|_| told.len() == 1)) } else { first.or_else(read) };
        return [one; 2];
    }
    if let [arrow, other] = told[..] {
        // (a side welded whole beside one in lengths is as long as its bead)
        let both = if let [near, far] = gaps[..] { [Some(near), Some(far)] } else { [None; 2] };
        let bead = stopped_side(built).unwrap_or(both);
        let long = |other: bool, path: f64| bead[usize::from(other)].filter(|_| !in_row(other)).or(Some(path));
        return [long(false, arrow), long(true, other)];
    }
    let side = |name: &str| WeldSettings { both_sides: false, side: name.to_owned(), ..s.clone() };
    let (arrow, other) = halves(s, parts).unwrap_or_else(|| (side("arrow"), side("other")));
    let in_lengths = |one: &WeldSettings| row_of(one, 0.0, false).is_some() && !built.notices.iter().any(not_shown);
    // one side continuous, the other in lengths: the one path told is the lengths'
    let mixed = in_lengths(&arrow) != in_lengths(&other);
    let row = |one: &WeldSettings| first.filter(|_| mixed && told.len() == 1 && in_lengths(one));
    // each side by its own picks alone: the beads are both sides'
    let read = |one: &WeldSettings| {
        let pieces = match one.weld_type.as_str() {
            _ if in_lengths(one) => Vec::new(),
            "fillet" => root_pieces(one, parts, &task, false, built),
            "butt" => groove_pieces(one, parts, &built.bodies).unwrap_or_default(),
            "edge" => cap_pieces(one, parts, &built.bodies),
            _ => Vec::new(),
        };
        chained(pieces)
    };
    let near = read(&arrow);
    // one bead all the way round, or no other side laid: the one length told is this bead's
    if arrow.all_around || other_side_lost(built) || !runs_along(&arrow, parts) || fillet_runs_closed(s, parts) {
        return [along(&near).or(if mixed { row(&arrow) } else { first }), None];
    }
    let behind = read(&other);
    // (the arrow side's own path read back is no other side)
    let again = behind.iter().any(|b| near.iter().any(|n| n.place(b.at(b.length() / 2.0)).0 <= TOUCH * TOUCH));
    [along(&near).or(row(&arrow)), if again { None } else { along(&behind).or(row(&other)) }]
}

/// How much bead lies on each joint, or row, of `s` that `built` says stops at an opening or on one foot, mm.
fn stops_told(s: &WeldSettings, built: &BuiltWeld) -> Vec<f64> {
    // (a groove filled from both its sides runs along one path, told from each)
    let two = two_beads(s);
    let mut told = false;
    let again = |n: &&WeldNotice| !matches!(n, WeldNotice::BeadsLaid { .. }) || two || !std::mem::replace(&mut told, true);
    built.notices.iter().filter(again).filter_map(stopped_at).collect()
}

/// How much bead `n` says is laid of a joint, or of a row, that an opening stops or that lies on one foot, mm.
pub(super) fn stopped_at(n: &WeldNotice) -> Option<f64> {
    use crate::weld_fillet::FilletNotice::StopsAtGap;
    match n {
        WeldNotice::Fillet(StopsAtGap { length, .. }) | WeldNotice::FootLaid { length } | WeldNotice::BeadsLaid { length, .. } => Some(*length),
        _ => None,
    }
}

/// [`stops_told`] of each side of a weld on both, where that is told of one of them alone ([`WeldNotice::SideSizes`]).
fn stopped_side(built: &BuiltWeld) -> Option<[Option<f64>; 2]> {
    let all = |told: &[WeldNotice]| told.iter().filter_map(stopped_at).reduce(|a, b| a + b);
    built.notices.iter().find_map(|n| match n {
        WeldNotice::SideSizes { arrow, other } => Some([all(arrow), all(other)]).filter(|own| own.iter().any(Option::is_some)),
        _ => None,
    })
}

/// What is laid of the paths `joint` ([`side_lengths`]).
fn deposited_lengths(s: &WeldSettings, built: &BuiltWeld, joint: [Option<f64>; 2]) -> [Option<f64>; 2] {
    let notices = &built.notices;
    // built whole against its settings, or an end moved to a corner: what is told is not what is laid
    let otherwise = |n: &WeldNotice| matches!(n, WeldNotice::SpansNotShown | WeldNotice::ExtentNotShown | WeldNotice::LengthToCorner);
    if notices.iter().any(otherwise) {
        return [None; 2];
    }
    // lengths an opening cuts: the bead as told, each side's (B14-6)
    let cut = stops_told(s, built);
    if (s.spans.is_some() || s.spans_of(true).is_some() || s.extent.is_some()) && !cut.is_empty() {
        if !two_beads(s) {
            return [Some(cut.iter().sum()); 2];
        }
        // (one side alone: the other one as it is laid)
        if let Some([near, far]) = stopped_side(built) {
            let [arrow, other] = rows_deposited(s, built, joint);
            return [near.or(arrow), far.or(other)];
        }
        return if let [arrow, other] = cut[..] { [Some(arrow), Some(other)] } else { [None; 2] };
    }
    rows_deposited(s, built, joint)
}

/// [`deposited_lengths`] where no opening cuts the lengths.
fn rows_deposited(s: &WeldSettings, built: &BuiltWeld, joint: [Option<f64>; 2]) -> [Option<f64>; 2] {
    let notices = &built.notices;
    // (a part standing in the row, a gusset, took a piece of its beads: they are shorter than the row told)
    let cut = notices.contains(&WeldNotice::LengthsCut);
    // the lengths as laid: the ones left out not counted, the ones set on their own as set, cut
    // at the path's end, overlapping ones as the one they are built as
    let rows: Vec<(bool, f64)> = notices
        .iter()
        .filter_map(|n| if let WeldNotice::Sections { sections, .. } = n { Some(sections) } else { None })
        .map(|row| {
            let laid = row.iter().filter(|l| !l.skip).map(|l| (l.along[1] - l.along[0]).abs()).sum();
            (row.iter().any(|l| l.other_side), laid)
        })
        .collect();
    // each side its own: in lengths by its row, continuous as such a weld on both sides
    if s.other_row().is_some() {
        let whole = rows_deposited(&WeldSettings { spans: None, other_side: None, ..s.clone() }, built, joint);
        let row = |other: bool| rows.iter().filter(|r| r.0 == other).map(|r| r.1).reduce(|a, b| a + b);
        return [false, true].map(|other| if s.spans_of(other).is_some() { row(other).filter(|_| !cut) } else { whole[usize::from(other)] });
    }
    if s.spans.is_some() {
        // (a floating weld's row is laid along each contour, but only the first is told)
        let contours = notices.iter().filter(|n| matches!(n, WeldNotice::PathLength { .. })).count();
        if cut || rows.is_empty() || (s.path.is_some() && contours > 1) {
            return [None; 2];
        }
        if !two_beads(s) {
            return [Some(rows.iter().map(|r| r.1).sum()); 2];
        }
        return match rows[..] {
            // (the arrow side's row is told first)
            [(_, arrow), (second, other)] if second || s.other_side.is_some() => [Some(arrow), Some(other)],
            [(false, arrow)] if s.other_side.is_none() || other_side_lost(built) => [Some(arrow), None],
            _ => [None; 2],
        };
    }
    let Some([start, length]) = s.extent else { return joint };
    let past =
        |n: &WeldNotice| matches!(n, WeldNotice::ExtentPastEnd { .. } | WeldNotice::Fillet(crate::weld_fillet::FilletNotice::RowPastJoint { .. }));
    // (past the path's end it stops there; round a closed one it runs on over the start)
    // (a side shorter than the other ends at its own end untold)
    let stops = notices.iter().any(past) || !super::path_closes(notices);
    // several paths apart get the From/To each, and only the first one's run is told
    let one_path = |joint: f64| {
        notices.iter().any(|n| match n {
            WeldNotice::PathRun { ends: [a, b] } => (far(*a, *b) - joint).abs() <= TOUCH,
            WeldNotice::PathCourse { points } => points.last().is_some_and(|p| (p.0 - joint).abs() <= TOUCH),
            _ => false,
        })
    };
    [(joint[0], [start, length]), (joint[1], s.other_extent.unwrap_or([start, length]))].map(|(joint, [start, length])| {
        let joint = joint.filter(|&j| one_path(j))?;
        Some(if stops { length.min(joint - start).max(0.0) } else { length.min(joint) })
    })
}

/// How much of `path` the beads `bodies` lie along (mm): a part's edge can run on past the joint
/// welded on it, and a part standing across the joint cuts the bead in two.
fn laid_along(path: &Path, bodies: &[Body]) -> f64 {
    let laid = read_along(path, bodies);
    // (all of it round a closed course, or where no edge of a bead lies on the path to read it by)
    if path.closed || laid <= TOUCH { path.on_joint([0.0, path.length()]).iter().map(|[from, to]| to - from).sum() } else { laid }
}

/// How much of the closed course `path` the beads `bodies`, which stop at openings in it, lie along (mm): read along each
/// of their edges on it, over its start too. All of it where none lies there.
fn laid_round(path: &Path, bodies: &[Body]) -> f64 {
    let laid: f64 = stretches_round(path, bodies).iter().map(|[from, to]| to - from).sum();
    if laid > TOUCH { laid } else { laid_along(path, bodies) }
}

/// The stretches of the closed course `path` that edges of the beads `bodies` lie on; one over its start ends past the
/// course's end.
fn stretches_round(path: &Path, bodies: &[Body]) -> Vec<[f64; 2]> {
    let long = path.length();
    let mut on: Vec<(f64, f64)> = Vec::new();
    for (_, points) in bodies.iter().flat_map(|bead| bead.edge_faces_and_points()) {
        for pair in points.windows(2) {
            let [p, q] = pair else { continue };
            let [p, q] = [arr(*p), arr(*q)];
            let places = [p, openings::between([p, q], 0.5), q].map(|at| path.place(at));
            if places.iter().any(|(off, _)| *off > ALONG * ALONG) {
                continue;
            }
            // (the short way round from the one to the other)
            let [(_, from), _, (_, to)] = places;
            let way = (to - from + 0.5 * long).rem_euclid(long) - 0.5 * long;
            let start = if way < 0.0 { to } else { from };
            let end = start + way.abs();
            on.push((start, end.min(long)));
            if end > long {
                on.push((0.0, end - long));
            }
        }
    }
    let mut laid = merged(on);
    if let [[start, over], .., [_, end]] = laid[..]
        && start <= TOUCH
        && end >= long - TOUCH
    {
        laid.remove(0);
        if let Some(last) = laid.last_mut() {
            last[1] = long + over;
        }
    }
    laid
}

/// Where the `beads` of the lengths `spans` along `paths` (each its course and its two ends along it) lie, for lengths that
/// their builder stopped at an opening the course runs on over: read by the beads' edges on the course; a length with no edge
/// on it as asked, but for its notches.
fn as_they_lie(paths: &[Path], spans: &[(usize, [f64; 2])], beads: &[Body]) -> Vec<(usize, [f64; 2])> {
    let lumps: Vec<Body> = beads.iter().flat_map(|b| b.lumps().ok().filter(|l| !l.is_empty()).unwrap_or_else(|| vec![b.clone()])).collect();
    let mut out = Vec::new();
    for &(k, [from, to]) in spans {
        let Some(path) = paths.get(k) else { continue };
        let round = path.length();
        // (a length over a closed course's start counts on past its end)
        let rounds: &[f64] = if path.closed { &[0.0, 1.0, -1.0, 2.0] } else { &[0.0] };
        let along = |p: [f64; 3]| {
            let (_, s) = Some(path.place(p)).filter(|(off, _)| *off <= ALONG * ALONG)?;
            let s = rounds.iter().map(|turns| s + turns * round).find(|s| (from - ALONG..=to + ALONG).contains(s))?;
            Some(s.clamp(from, to))
        };
        let stretch = |lump: &Body| {
            let points = lump.edge_faces_and_points().into_iter().flat_map(|(_, points)| points);
            let ends = points.filter_map(|p| along(arr(p))).map(|s| (s, s)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
            let (lo, hi) = ends.filter(|(lo, hi)| hi - lo > TOUCH)?;
            Some((if lo > from + TOUCH { lo } else { from }, if hi < to - TOUCH { hi } else { to }))
        };
        let whole = path.closed && to - from >= round - 1e-6;
        let read = if whole { stretches_round(path, &lumps) } else { merged(lumps.iter().filter_map(stretch).collect()) };
        let read = if read.is_empty() { path.on_joint([from, to]) } else { read };
        out.extend(read.into_iter().map(|one| (k, one)));
    }
    out
}

/// [`laid_along`] by the edges of the beads that lie on `path` alone: 0 where none does.
fn read_along(path: &Path, bodies: &[Body]) -> f64 {
    let stretch = |body: &Body| {
        let points = body.edge_faces_and_points().into_iter().flat_map(|(_, points)| points);
        let mut on = points.map(|p| path.place(arr(p))).filter(|(off, _)| *off <= ALONG * ALONG).map(|(_, s)| s);
        let first = on.next()?;
        let (lo, hi) = on.fold((first, first), |(lo, hi), s| (lo.min(s), hi.max(s)));
        // (a bead that ends a hair inside the parts' end faces, as a mitre's does, ends with them)
        let length = path.length();
        Some((if lo > TOUCH { lo } else { 0.0 }, if hi < length - TOUCH { hi } else { length }))
    };
    // (each lump: one body may lie on both sides of an opening)
    let lumps: Vec<Body> = bodies.iter().flat_map(|b| b.lumps().ok().filter(|l| !l.is_empty()).unwrap_or_else(|| vec![b.clone()])).collect();
    merged(lumps.iter().filter_map(stretch).collect()).iter().map(|[lo, hi]| hi - lo).sum()
}

/// The ends of the courses the weld `s`, built whole as `built`, runs along; a closed one has none.
pub(super) fn ends(s: &WeldSettings, parts: &[(&str, &Body)], built: &BuiltWeld) -> Vec<[f64; 3]> {
    let paths = paths(s, parts, &WeldEdit::default().next_task(), false, built);
    // (and where it stops at a hole or a notch)
    let stops = paths.iter().flat_map(|p| p.open.iter().flatten().map(|&s| p.at(s)));
    paths.iter().filter(|p| !p.closed).flat_map(|p| [p.at(0.0), p.at(p.length())]).chain(stops).collect()
}

/// The runs apart the weld `s`, laid whole as `built`, has, each from the end its From/To starts at: the one nearest `first`,
/// where the first one's does. `None` where one of them bends, or they are not the ones its builder told of.
pub(super) fn straight_runs(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    built: &BuiltWeld,
    first: [f64; 3],
) -> Option<Vec<Vec<cad_geom::places::Along>>> {
    let told: &Vec<f64> = built.notices.iter().find_map(|n| if let WeldNotice::JointPaths { lengths, .. } = n { Some(lengths) } else { None })?;
    let runs = paths(s, parts, &WeldEdit::default().next_task(), false, built);
    let long: f64 = runs.iter().map(Path::length).sum();
    if runs.len() != told.len() || (long - told.iter().sum::<f64>()).abs() > TOUCH {
        return None;
    }
    let run = |path: &Path| {
        let path = path.started_at(None, Some(first));
        (!path.closed && path.open.is_empty() && path.straight()).then(|| vec![(0.0, path.at(0.0)), (path.length(), path.at(path.length()))])
    };
    runs.iter().map(run).collect()
}

/// The courses the weld `s`, built whole as `built`, runs along, as the Weld panel is told them: for a builder that
/// lays it on other parts than the model's, on whose edges they are not found again.
pub(super) fn courses(s: &WeldSettings, parts: &[(&str, &Body)], curved: bool, built: &BuiltWeld) -> Vec<WeldNotice> {
    let paths = paths(s, parts, &WeldEdit::default().next_task(), curved, built);
    paths.into_iter().map(|path| WeldNotice::PathCourse { points: path.points }).collect()
}

/// Tells in `built`, one side of a weld on both, how long the courses are that its builder told: each side has its own.
pub(super) fn courses_measured(built: &mut BuiltWeld) {
    let course = |n: &WeldNotice| if let WeldNotice::PathCourse { points } = n { Path::through(points.clone()) } else { None };
    let paths: Vec<Path> = built.notices.iter().filter_map(course).collect();
    if !paths.is_empty() && !built.notices.iter().any(|n| matches!(n, WeldNotice::PathLength { .. })) {
        built.notices.extend(lengths_told(&paths));
    }
}

/// The point of the weld's first pick.
fn first_pick(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<[f64; 3]> {
    ["line", "groove", "area"].into_iter().find_map(|kind| picked(s, kind, parts).ok()?.iter().find_map(|p| p.at))
}

/// The end of the straight `run` that the weld `s` starts at: as [`build`] starts its lengths.
pub(super) fn starts_at(s: &WeldSettings, parts: &[(&str, &Body)], run: [[f64; 3]; 2]) -> Option<[f64; 3]> {
    let path = Path::through(Piece::line(run[0], run[1])?.0)?;
    let fresh = if s.picks.contains_key("start") { None } else { new_start(s, parts, &path) };
    let s = starting_at(s, fresh.as_ref());
    let start = picked(&s, "start", parts).ok()?.into_iter().next();
    let start = start.as_ref().and_then(|p| Some((parts.get(p.part)?.1, p)));
    Some(path.started_at(start, first_pick(&s, parts)).at(0.0))
}

/// `bodies` but the ones that run across the first, which is the bead of the joint picked: the beads
/// across a bar's two ends lie past the ends of the beads along it, each kept by the length that reaches
/// its end. (Not across the longest: the ones across a short bar's ends are longer than the bar.)
fn lengthwise(bodies: &[Body]) -> Vec<Body> {
    let run = |b: &Body| bead_run(std::slice::from_ref(b)).and_then(|[p, q]| vunit(vsub(q, p)));
    let main = bodies.iter().find_map(run);
    let across = |b: &Body| run(b).zip(main).is_some_and(|(u, v)| dot(u, v).abs() < RUNS_ON);
    bodies.iter().filter(|&b| !across(b)).cloned().collect()
}

/// How near the nearest of `bodies` lies to `p`, 0 inside one.
pub(super) fn off_bead(bodies: &[Body], p: [f64; 3]) -> f64 {
    let one = |b: &Body| {
        let off = distance_within(b, p, ALONG);
        if off > ALONG && off.is_finite() && matches!(b.classify_point(p.into()), Ok(PointClass::Inside)) { 0.0 } else { off }
    };
    bodies.iter().map(one).fold(f64::INFINITY, f64::min)
}

/// Whether all of `piece` lies along the bead (`some`: any of it).
fn on_bead(bodies: &[Body], piece: &Piece, some: bool) -> bool {
    let along = |p: [f64; 3]| off_bead(bodies, p) <= ALONG;
    if some { piece.between().into_iter().any(along) } else { piece.between().into_iter().all(along) }
}

/// Adds record edge `edge` of part `part` to `out`, but not one that lies on a piece already there: two
/// parts that meet along the same line each have an edge on it.
fn add_edge(out: &mut Vec<Piece>, parts: &[(&str, &Body)], part: usize, edge: usize) {
    let Some(piece) = parts.get(part).and_then(|(_, body)| Piece::edge(body, edge)) else { return };
    let piece = Piece(piece.0, Some((part, edge)));
    let twin = |p: &Piece| {
        let (q, new) = (p.between(), piece.between());
        far(q[1], new[1]) <= TOUCH && (far(q[0], new[0]) <= TOUCH || far(q[0], new[2]) <= TOUCH)
    };
    if !out.iter().any(twin) {
        out.push(piece);
    }
}

/// The edges `pieces` each shortened to its joint where it runs on past the part it lies on: a straight one by the joints
/// found on it ([`along_joint`]), a curved one by where it leaves that part ([`off_free_ends`]).
fn along_joints(pieces: &mut [Piece], parts: &[(&str, &Body)], bodies: &[Body]) {
    pieces.iter_mut().for_each(|p| along_joint(p, parts, bodies));
    for k in 0..pieces.len() {
        let short = pieces.get(k).and_then(|p| off_free_ends(p, pieces, parts, bodies));
        if let (Some(short), Some(piece)) = (short, pieces.get_mut(k)) {
            *piece = short;
        }
    }
}

/// The curved edge `piece` without its ends that lie on no other part, by no bead of `bodies`, and run on into none of `all`
/// that has one: a From/To is measured from where the part under it ends. `None` where it has no such end. An opening further
/// along it stays in it, as the lengths run on over one.
fn off_free_ends(piece: &Piece, all: &[Piece], parts: &[(&str, &Body)], bodies: &[Body]) -> Option<Piece> {
    let (part, _) = piece.1?;
    let ends = piece.ends()?;
    if piece.length() - far(ends[0], ends[1]) <= 1e-6 {
        return None;
    }
    let of_edge = piece;
    let off_others = |p: [f64; 3]| {
        let others = parts.iter().enumerate().filter(|&(k, _)| k != part);
        others.map(|(_, (_, other))| distance_within(other, p, TOUCH)).fold(f64::INFINITY, f64::min)
    };
    let on = |p: [f64; 3]| off_others(p) <= TOUCH;
    let runs_on = |p: [f64; 3]| {
        let meets = |q: &&Piece| !std::ptr::eq(*q, of_edge) && q.ends().is_some_and(|ends| ends.iter().any(|&end| far(end, p) <= TOUCH));
        all.iter().filter(meets).any(|q| on_bead(bodies, q, true))
    };
    let begun = begun_off(piece, &on);
    let piece = begun.as_ref().unwrap_or(piece);
    let free = piece.ends()?.map(|p| !on(p) && off_bead(bodies, p) > ALONG && !runs_on(p));
    if free == [false; 2] {
        return None;
    }
    // (the first place on the other part, from either end: between the last step off it and the first on it, halved down)
    let first_on = |steps: &mut dyn Iterator<Item = f64>| -> Option<f64> {
        let mut off = steps.next()?;
        for s in steps {
            if !on(point_at(&piece.0, s)) {
                off = s;
                continue;
            }
            // (as near that part as the step on it: not a hair out past its end, where [`round_openings`] takes the rest for a notch)
            let near = off_others(point_at(&piece.0, s)) + 1e-3;
            let mut lies = s;
            for _ in 0..30 {
                let middle = 0.5 * (off + lies);
                if off_others(point_at(&piece.0, middle)) <= near {
                    lies = middle;
                } else {
                    off = middle;
                }
            }
            return Some(lies);
        }
        None
    };
    let places = || piece.0.iter().map(|p| p.0);
    let from = if free[0] { first_on(&mut places())? } else { 0.0 };
    let to = if free[1] { first_on(&mut places().rev())? } else { piece.length() };
    if to - from <= 2.0 * TOUCH {
        return None;
    }
    let mut points = vec![(0.0, point_at(&piece.0, from))];
    points.extend(piece.0.iter().filter(|(s, _)| *s > from + 1e-6 && *s < to - 1e-6).map(|&(s, p)| (s - from, p)));
    points.push((to - from, point_at(&piece.0, to)));
    Some(Piece(points, piece.1))
}

/// The closed edge `piece`, which starts on another part (`on`), from the middle of the one stretch of it that hangs out past
/// that part's end. `None` where it has none or several, and over an opening, which the straight line across it runs over too:
/// past a plate's end that line lies on the plate.
fn begun_off(piece: &Piece, on: &dyn Fn([f64; 3]) -> bool) -> Option<Piece> {
    let [first, last] = piece.ends()?;
    // (one that hangs out for less than a thirtieth of its way round stays as it is: every step asked costs)
    if far(first, last) > TOUCH || !on(first) || piece.0.iter().step_by(8).all(|p| on(p.1)) {
        return None;
    }
    let off: Vec<usize> = piece.0.iter().enumerate().filter(|(_, p)| !on(p.1)).map(|(k, _)| k).collect();
    let (from, to) = (*off.first()?, *off.last()?);
    if to - from + 1 != off.len() {
        return None;
    }
    let (a, b) = (piece.0.get(from.checked_sub(1)?)?.1, piece.0.get(to + 1)?.1);
    if [0.25, 0.5, 0.75].into_iter().any(|t| !on(vadd(a, vscale(vsub(b, a), t)))) {
        return None;
    }
    let (length, start) = (piece.length(), piece.0.get(usize::midpoint(from, to))?.0);
    let after = piece.0.iter().filter(|p| p.0 >= start).map(|&(s, p)| (s - start, p));
    let before = piece.0.iter().skip(1).filter(|p| p.0 <= start).map(|&(s, p)| (s + length - start, p));
    Some(Piece(after.chain(before).collect(), piece.1))
}

/// Shortens `piece`, a straight edge of a part that runs on past the part it lies on, to the joints on it that the beads
/// `bodies` lie along: a length is measured from the joint's end, as the builders that lay lengths themselves have it (T345).
/// Left as it is where both its ends lie on another part, or no such joint is found.
fn along_joint(piece: &mut Piece, parts: &[(&str, &Body)], bodies: &[Body]) {
    let (Some((part, _)), Some(ends)) = (piece.1, piece.ends()) else { return };
    if piece.length() - far(ends[0], ends[1]) > 1e-6 {
        return;
    }
    let own = parts[part].1;
    let others = || parts.iter().enumerate().filter(move |&(k, _)| k != part).map(|(_, p)| p.1);
    if ends.into_iter().all(|p| others().any(|b| distance_within(b, p, TOUCH) <= TOUCH)) {
        return;
    }
    let Some(course) = Path::through(piece.0.clone()) else { return };
    let mut on: Option<[f64; 2]> = None;
    for other in others().filter(|b| !super::boxes_beyond(own, b, TOUCH)) {
        for joint in find_joints([own, other], DEFAULT_REACH_MM).unwrap_or_default() {
            let [(off, a), (too, b)] = joint.path.map(|p| course.place(p));
            let lies = joint.kind == JointKind::InsideCorner && joint.arc.is_none() && off.max(too) <= TOUCH * TOUCH;
            if lies && Piece::joint(&joint).is_some_and(|run| on_bead(bodies, &run, true)) {
                let [from, to] = on.unwrap_or([f64::INFINITY, f64::NEG_INFINITY]);
                on = Some([from.min(a).min(b), to.max(a).max(b)]);
            }
        }
    }
    if let Some([a, b]) = on.map(|on| on.map(|s| course.at(s)))
        && let Some(run) = Piece::line(a, b)
    {
        piece.0 = run.0;
    }
}

/// The root edges a fillet's bead was laid along: the curved builder's own, else the edges of one
/// part that lie on another at its picks (on the far side for the other side), the joints across a
/// gap, or the edges picked themselves (one part's own inside corners).
fn root_pieces(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool, built: &BuiltWeld) -> Vec<Piece> {
    let bodies = &built.bodies;
    let mut out = Vec::new();
    if (curved || curved::chosen(s, parts))
        && let Some(joint) = curved::joint(s, parts, Some(task))
    {
        for root in &joint.roots {
            add_edge(&mut out, parts, root.rest, root.edge);
        }
        along_joints(&mut out, parts, bodies);
        out.retain(|p| on_bead(bodies, p, true));
        return out;
    }
    // round the corners between bends that lie on a flat face (a tray's foot), as the bead runs: each
    // bend's own line stops at its relief, and the bead between two would belong to neither (B32-10)
    if let Some(lines) = super::lying::course(s, parts, &built.notices) {
        return lines.into_iter().filter_map(|[a, b]| Piece::line(a, b)).collect();
    }
    let Ok(line) = picked(s, "line", parts) else { return out };
    // the other side: the corners behind the standing part, each as its two faces
    let groups: Vec<Vec<Picked>> = if s.side == "other" {
        let behind = |pick: FilletPick| {
            let ([p, q], [a, b]) = joint_faces(&far_pick(&pick, parts)?, parts)?;
            let on = |(part, index, _): (usize, usize, [f64; 3]), at: [f64; 3]| Picked { part, index, at: Some(at), edge: false };
            Some(vec![on(a, p), on(b, q)])
        };
        fillet_joints(&line, parts).0.into_iter().filter_map(behind).collect()
    } else {
        vec![line.clone()]
    };
    let around = s.all_around && !fillet_picks_closed(s, parts);
    for edge in groups.iter().filter_map(|group| contact_edges(group, parts, around, true)).flatten() {
        add_edge(&mut out, parts, edge.part, edge.edge);
    }
    along_joints(&mut out, parts, bodies);
    // (and the joints across a gap beside them)
    if s.side != "other" {
        out.extend(super::gapped::found(s, parts).iter().flat_map(|f| &f.1).filter_map(|(_, joint)| Piece::joint(joint)));
    }
    out.retain(|p| on_bead(bodies, p, true));
    // (a sheet's bend or a bar shares no edge with the flat face it lies along: the root of its bead, where no edge of it
    // was read above. Only a weld of nothing else had it: beside a sheet's ends the bends were left out, W852)
    let roots = super::lying::roots(s, parts);
    let every = roots.iter().all(Option::is_some);
    let read = |(part, face): (usize, usize)| {
        out.iter().any(|p| p.1.is_some_and(|(of, edge)| of == part && parts[part].1.topology().edge_faces(edge).contains(&face)))
    };
    let lying = roots.into_iter().flatten().filter(|(_, round)| !read(*round)).filter_map(|([a, b], _)| Piece::line(a, b));
    let lying: Vec<Piece> = lying.filter(|p| on_bead(bodies, p, true)).collect();
    if !out.is_empty() || (every && !lying.is_empty()) {
        out.extend(lying);
        return out;
    }
    // across a gap: the found corner of each two faces picked
    if let [a, b] = named(&[&line])[..]
        && line.iter().all(|p| !p.edge)
        && let Ok(joints) = find_joints([parts[a].1, parts[b].1], super::joint_reach(s, [parts[a].1, parts[b].1]))
    {
        let mut seen: Vec<[[f64; 3]; 2]> = Vec::new();
        for joint in line.chunks(2).filter_map(|group| nearest(&joints, Some(JointKind::InsideCorner), group, a)) {
            if !seen.contains(&joint.path) {
                seen.push(joint.path);
                out.extend(Piece::joint(joint));
            }
        }
    }
    if out.is_empty() {
        for p in line.iter().filter(|p| p.edge) {
            add_edge(&mut out, parts, p.part, p.index);
        }
        along_joints(&mut out, parts, bodies);
    }
    out.retain(|p| on_bead(bodies, p, true));
    out.extend(lying);
    out
}

/// The slot's rim on the plate's top, round which a tab's weld runs.
fn rim_pieces(slot: &TabInSlot) -> Vec<Piece> {
    let (plane, rim) = slot.rim();
    let place = |p: Vec2| vadd(arr(plane.origin), vadd(vscale(arr(plane.x), p.x), vscale(arr(plane.y), p.y)));
    let piece = |seg: &Seg2| {
        let steps = if matches!(seg, Seg2::Line { .. }) { 1 } else { STEPS };
        let points: Vec<[f64; 3]> = (0..=steps).map(|k| place(seg.point_at(f64::from(k) / f64::from(steps)))).collect();
        Piece::through(&points, seg.length())
    };
    rim.segs.iter().filter_map(piece).collect()
}

/// The edges of `body` that lie along the bead, from the longest of `seeds` on over every edge
/// beside one of `faces` that it runs on into without a corner: a plate's toe round its bends, a
/// tube's rim, a mitre's seam. (An edge across a plate's end turns off it.)
fn toe_pieces(body: &Body, faces: &[usize], seeds: &[usize], bodies: &[Body]) -> Vec<Piece> {
    let edges = body.edge_faces_and_points();
    let beside = |e: usize| edges.get(e).is_some_and(|(fs, _)| fs.iter().any(|&f| faces.contains(&(f as usize))));
    let read = |e: usize| Piece::edge(body, e).filter(|p| on_bead(bodies, p, false));
    let seed = seeds.iter().filter_map(|&e| Some((e, read(e)?))).max_by(|a, b| a.1.length().total_cmp(&b.1.length()));
    let Some((first, seed)) = seed else { return Vec::new() };
    let mut left: Vec<Piece> = (0..edges.len()).filter(|&e| e != first && beside(e)).filter_map(read).collect();
    // whether one piece runs on into the other: ends that meet, the ways there in line (against each
    // other where both start or both end there)
    let runs_on = |one: &Piece, p: &Piece| {
        let (Some([a, b]), Some([u, v]), Some([c, d]), Some([w, z])) = (one.ends(), one.ways(), p.ends(), p.ways()) else { return false };
        [(a, c, -dot(u, w)), (a, d, dot(u, z)), (b, c, dot(v, w)), (b, d, -dot(v, z))]
            .into_iter()
            .any(|(p, q, on)| far(p, q) <= TOUCH && on > RUNS_ON)
    };
    let mut out = vec![seed];
    let mut k = 0;
    while let Some(one) = out.get(k) {
        match left.iter().position(|p| runs_on(one, p)) {
            Some(i) => out.push(left.remove(i)),
            None => k += 1,
        }
    }
    out
}

/// The edges of a mitre's cut face `face` of `body` that its seam's bead lies along.
fn seam_pieces(body: &Body, face: usize, bodies: &[Body]) -> Vec<Piece> {
    // (a box section's runs on over its sharp corners, where a plate's toe stops: W118)
    if let Some(round) = crate::weld_mitre::sharp_ring(body, face) {
        return round.into_iter().filter_map(|e| Piece::edge(body, e)).filter(|p| on_bead(bodies, p, false)).collect();
    }
    let round: Vec<usize> =
        body.edge_faces_and_points().iter().enumerate().filter(|(_, (fs, _))| fs.iter().any(|&f| f as usize == face)).map(|(e, _)| e).collect();
    toe_pieces(body, &[face], &round, bodies)
}

/// The edges a butt weld's groove runs along: the rim of a tab's slot, else a plate's toe on its
/// arrow side ([`toe_pieces`]), read as the groove was. `None` for picks that name no two plates.
fn groove_pieces(s: &WeldSettings, parts: &[(&str, &Body)], bodies: &[Body]) -> Option<Vec<Piece>> {
    // both seams of two half shells: an edge of each
    if let Some(seams) = super::shell::each_seam(s, parts) {
        let along = |one: &WeldSettings| super::shell::toe(one, parts).and_then(|(part, toe)| Piece::edge(parts[part].1, toe));
        return seams.iter().map(along).collect();
    }
    let mut groove = picked(s, "groove", parts).ok()?;
    let (tabs, _) = super::round_groove::butt_slots(parts, &groove);
    if !tabs.is_empty() {
        return Some(super::slots::once(&tabs).flat_map(|(slot, _)| rim_pieces(slot)).collect());
    }
    // on a mitre's seam, clicked on any of its faces or edges, the bead lies along it
    if let Some((cuts, _)) = super::mitre::butt_seam(&groove, parts) {
        let [(part, cut), _] = cuts;
        return Some(seam_pieces(parts[part].1, cut, super::mitre::first_beads(s, parts, cuts, bodies)));
    }
    // on a hollow section's end, a hopper's too, the bead lies along the walls' own edges
    if let Some((part, toe)) = super::leaning::course(s, &groove, parts) {
        return Some(toe.into_iter().filter_map(|e| Piece::edge(parts[part].1, e)).collect());
    }
    if let Some(toe) = super::tube_groove::course(s, &groove, parts) {
        return Some(toe.into_iter().filter_map(|(part, e)| Piece::edge(parts[part].1, e)).collect());
    }
    if let Some((part, toe)) = super::hollow::course(s, &groove, parts) {
        return Some(toe.into_iter().filter_map(|e| Piece::edge(parts[part].1, e)).collect());
    }
    // a touching mitre has no groove: its bead lies along the seam
    if let [a, b] = groove[..]
        && !a.edge
        && !b.edge
        && touching_mitre(parts[a.part].1, a.index, parts[b.part].1, b.index)
    {
        let cuts = [(a.part, a.index), (b.part, b.index)];
        return Some(seam_pieces(parts[a.part].1, a.index, super::mitre::first_beads(s, parts, cuts, bodies)));
    }
    if let Some((part, index)) = plate_across(&groove, parts) {
        groove.push(Picked { part, index, at: None, edge: false });
    }
    let [a, b] = named(&[&groove])[..] else { return None };
    let area = picked(s, "area", parts).ok()?;
    let other_side = s.side == "other" && !s.both_sides;
    // (round an axis: from the outside a welder measures, whichever face is clicked)
    let round = || {
        let near = groove.iter().find_map(|p| p.at);
        if area.is_empty() { super::round_groove::sides_round([parts[a].1, parts[b].1], near, other_side) } else { None }
    };
    let read = bent_sides(parts, &groove, [a, b], other_side).or_else(|| round().map(|[(oa, ga), (ob, gb)]| ((vec![oa], ga), (vec![ob], gb))));
    // (read a plate at a time: neither round bends nor round an axis)
    let apart = read.is_none();
    let mut sides: Vec<(usize, Vec<usize>, Vec<usize>)> = match read {
        Some(((oa, ga), (ob, gb))) => vec![(a, oa, ga), (b, ob, gb)],
        None => [(a, b), (b, a)]
            .into_iter()
            .filter_map(|(i, j)| {
                let outer: Vec<usize> = area.iter().filter(|p| p.part == i).map(|p| p.index).collect();
                let (outer, faces) = plate(parts[i].1, &groove, i, outer, parts[j].1, other_side).ok()?;
                let (outer, faces) = bent_end(parts[i].1, &faces, &outer).unwrap_or((outer, faces));
                Some((i, outer, faces))
            })
            .collect(),
    };
    // (the side the bead was laid from, settled as [`super::butt_read`] does)
    if apart
        && area.is_empty()
        && let [(_, oa, ga), (_, ob, gb)] = &mut sides[..]
    {
        let read = [(std::mem::take(oa), std::mem::take(ga)), (std::mem::take(ob), std::mem::take(gb))];
        let ([left, right], _) = super::arrow_side::settled(parts, &groove, [a, b], read, other_side, s.penetration == "partial");
        ((*oa, *ga), (*ob, *gb)) = (left, right);
    }
    sides.into_iter().find_map(|(i, outer, faces)| {
        let body = parts[i].1;
        // the edges between the groove and the arrow side; none on the plate another stands on
        let toes: Vec<usize> = body
            .edge_faces_and_points()
            .iter()
            .enumerate()
            .filter(|(_, (fs, _))| {
                let has = |of: &[usize], but: &[usize]| fs.iter().any(|&f| of.contains(&(f as usize)) && !but.contains(&(f as usize)));
                has(&faces, &outer) && has(&outer, &faces)
            })
            .map(|(e, _)| e)
            .collect();
        Some(toe_pieces(body, &faces, &toes, bodies)).filter(|pieces| !pieces.is_empty())
    })
}

/// The edge of the mitre cut `face` of `body` that the beads `bodies` lie along, as far as the stretch of its joint
/// the weld `s` is made on goes.
fn seam_stretch(s: &WeldSettings, parts: &[(&str, &Body)], (body, face): (&Body, usize), bodies: &[Body]) -> Option<Piece> {
    let stretch = super::stretch_joint(s, parts).ok()?.path;
    let [a, b] = bead_run(bodies)?;
    let middle = vscale(vadd(a, b), 0.5);
    let edges = body.edge_faces_and_points();
    let rim = edges.iter().filter(|(faces, _)| faces.iter().any(|&f| f as usize == face));
    let ends = rim.filter_map(|(_, points)| Some([arr(*points.first()?), arr(*points.last()?)]));
    let [from, to] = ends.min_by(|x, y| to_segment(middle, *x).total_cmp(&to_segment(middle, *y)))?;
    let way = vunit(vsub(to, from))?;
    let [p, q] = stretch.map(|p| vadd(from, vscale(way, dot(vsub(p, from), way))));
    Piece::line(p, q)
}

/// The runs an edge weld's cap lies along: the rim of a tab's slot, a mitre's seam, the flush joints
/// its picks name, else the edge picked itself.
fn cap_pieces(s: &WeldSettings, parts: &[(&str, &Body)], bodies: &[Body]) -> Vec<Piece> {
    let (Ok(line), Ok(area)) = (picked(s, "line", parts), picked(s, "area", parts)) else { return Vec::new() };
    let tops: Vec<Picked> = line.iter().chain(&area).copied().collect();
    let (tabs, _) = super::slots::slots_of(parts, &tops, slot_of);
    if !tabs.is_empty() {
        return super::slots::once(&tabs).flat_map(|(slot, _)| rim_pieces(slot)).collect();
    }
    if let Some((slot, _)) = super::let_in::capped(s, parts, &tops) {
        return rim_pieces(&slot);
    }
    if let Some(([(part, face), _], _)) = mitre_picked(s, parts) {
        if s.stretch.is_some() {
            return seam_stretch(s, parts, (parts[part].1, face), bodies).into_iter().collect();
        }
        return seam_pieces(parts[part].1, face, bodies);
    }
    // (the other side's bead alone lies along the plates' far ends)
    let side = if s.side == "other" && !s.both_sides { EdgeSide::Other } else { EdgeSide::Arrow };
    let joints: Vec<FoundJoint> = match super::edge_stack::caps(s, parts, &tops) {
        Some(caps) if side == EdgeSide::Other => caps.iter().flat_map(|c| c.behind(parts)).filter_map(|c| c.seam_on(parts, side).ok()).collect(),
        Some(caps) => caps.iter().map(|c| c.seam().clone()).collect(),
        None => match edge_joints(s, parts, "an edge weld joins two plates") {
            Ok((pair, joints, ..)) if side == EdgeSide::Other => {
                let clear = joints.iter().flat_map(|j| super::edge_stack::clear_of_notches(pair, j));
                clear.filter_map(|j| far_joint(pair, &j).ok()).collect()
            }
            Ok((_, joints, ..)) => joints,
            Err(_) => Vec::new(),
        },
    };
    let mut out: Vec<Piece> = joints.iter().filter_map(Piece::joint).filter(|p| on_bead(bodies, p, true)).collect();
    if out.is_empty() {
        for p in line.iter().filter(|p| p.edge) {
            add_edge(&mut out, parts, p.part, p.index);
        }
        out.retain(|p| on_bead(bodies, p, true));
        // the edges of two walls either side of one bead are one run, not two (B31-U9)
        let mut runs: Vec<Piece> = Vec::new();
        for p in out {
            if !runs.iter().any(|q| beside_on_bead(bodies, q, &p)) {
                runs.push(p);
            }
        }
        out = runs;
    }
    out
}

/// Whether two straight pieces run side by side along one bead: its two toes.
fn beside_on_bead(bodies: &[Body], a: &Piece, b: &Piece) -> bool {
    let (Some(ends), Some([u, _]), Some([v, _])) = (a.ends(), a.ways(), b.ways()) else { return false };
    let straight = |p: &Piece| p.ends().is_some_and(|[from, to]| p.length() - far(from, to) <= 1e-6);
    let off = vsub(point_at(&b.0, b.length() / 2.0), ends[0]);
    let off = vsub(off, vscale(u, dot(off, u)));
    let one = |body: &Body| [a, b].iter().all(|p| on_bead(std::slice::from_ref(body), p, true));
    straight(a) && straight(b) && dot(u, v).abs() > RUNS_ON && dot(off, off) > TOUCH * TOUCH && bodies.iter().any(one)
}

/// One region of the bead's section where a length ends: the body it is of, its box in the cut's
/// plane from the course's point, and how far that point lies outside the box.
struct Across {
    body: usize,
    size: [[f64; 2]; 2],
    off: f64,
}

impl Across {
    /// How far it reaches from corner to corner.
    fn wide(&self) -> f64 {
        let [[x0, x1], [y0, y1]] = self.size;
        ((x1 - x0) * (x1 - x0) + (y1 - y0) * (y1 - y0)).sqrt()
    }

    fn middle(&self, plane: &Plane) -> [f64; 3] {
        let [x, y] = self.size.map(|[a, b]| (a + b) / 2.0);
        vadd(arr(plane.origin), vadd(vscale(arr(plane.x), x), vscale(arr(plane.y), y)))
    }
}

/// The box of each part of `bead` in the slice a cut at `plane`, looking `out`, takes of it: for a
/// section the kernel does not read.
fn sliced(bead: &Body, plane: &Plane, out: [f64; 3]) -> Result<Vec<[[f64; 2]; 2]>> {
    let at = arr(plane.origin);
    let span = bead.exact_bounds()?;
    let half = far(arr(span.min), arr(span.max)) + far(at, arr(span.min));
    let rim = Loop2::polygon(&[Vec2::new(-half, -half), Vec2::new(half, -half), Vec2::new(half, half), Vec2::new(-half, half)]);
    let slab = extrude_planar_regions(
        &Plane { origin: vadd(at, vscale(out, 0.25 * KERF)).into(), ..*plane },
        &[Region2 { outer: rim, holes: Vec::new() }],
        0.0,
        0.5 * KERF,
    )?;
    let Some(slice) = solidcraft_kernel::boolean(bead, &slab, BoolOp::Intersect)? else { return Ok(Vec::new()) };
    let boxed = |lump: &Body| {
        let mut size = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
        for curve in (0..lump.edge_count()).filter_map(|e| lump.edge_curve(e)) {
            let [a, b] = curve.interval();
            for p in (0..=32).filter_map(|k| curve.point(a + (b - a) * f64::from(k) / 32.0)) {
                let w = vsub(arr(p), at);
                for (reach, way) in size.iter_mut().zip([plane.x, plane.y]) {
                    let d = dot(w, arr(way));
                    *reach = [reach[0].min(d), reach[1].max(d)];
                }
            }
        }
        size
    };
    Ok(slice.lumps()?.iter().map(boxed).filter(|size| size.iter().all(|[lo, hi]| lo <= hi)).collect())
}

/// The beads' sections in the plane at `at` looking `out`, the nearest first; `None` where there is
/// no bead. A section that cannot be read is refused, never taken for none.
fn across(bodies: &[Body], at: [f64; 3], out: [f64; 3]) -> Result<Option<(Plane, Vec<Across>)>> {
    let Some(plane) = Plane::from_normal(at.into(), Vec3::from(out)) else { return Ok(None) };
    let mut found = Vec::new();
    for (body, bead) in bodies.iter().enumerate() {
        // (inside the cut, not on its face: a bead may have an edge or an end just there)
        let mut refused = false;
        let regions = [0.5, 0.3, 0.8].into_iter().find_map(|t| {
            let within = Plane { origin: vadd(at, vscale(out, t * KERF)).into(), ..plane };
            let read = plane_section_regions(bead, &within, 1e-6);
            refused |= read.is_err();
            read.ok().filter(|r| !r.is_empty())
        });
        let mut sizes: Vec<[[f64; 2]; 2]> = Vec::new();
        for region in regions.iter().flatten() {
            let reach = |d: Vec2| solidcraft_kernel::affine::region_extent_along(region, d, 1e-6);
            let (Some((x0, x1)), Some((y0, y1))) = (reach(Vec2::new(1.0, 0.0)), reach(Vec2::new(0.0, 1.0))) else { return Err(NOT_CUT) };
            sizes.push([[x0, x1], [y0, y1]]);
        }
        if regions.is_none() && refused {
            sizes = sliced(bead, &plane, out)?;
        }
        for size in sizes {
            let [dx, dy] = size.map(|[lo, hi]| lo.max(-hi).max(0.0));
            found.push(Across { body, size, off: (dx * dx + dy * dy).sqrt() });
        }
    }
    found.sort_by(|a, b| a.off.total_cmp(&b.off));
    Ok((!found.is_empty()).then_some((plane, found)))
}

/// A cut across the beads: the course it is on, whether it is a length's `end` or its start, its plane, facing out of the
/// length, and the bead's sections it takes.
struct Cut {
    on: usize,
    end: bool,
    plane: Plane,
    out: [f64; 3],
    across: Vec<Across>,
}

impl Cut {
    /// Whether `p` lies on it.
    fn holds(&self, p: [f64; 3]) -> bool {
        let w = vsub(p, arr(self.plane.origin));
        let (d, x, y) = (dot(w, self.out), dot(w, arr(self.plane.x)), dot(w, arr(self.plane.y)));
        let within = |[lo, hi]: [f64; 2], v: f64| v >= lo - PAST && v <= hi + PAST;
        (-0.02..=KERF + 0.02).contains(&d) && self.across.iter().any(|a| within(a.size[0], x) && within(a.size[1], y))
    }
}

/// The cut where a length of the course `on` (among `paths`) starts, or ends (`end`), `s` along it,
/// and where that is: at a corner the bead fills from the inside, a square cut nearer it than the
/// bead is wide would run along the bead's next side, so the length ends in the corner's mitre
/// there; and so it does right at a corner where the square cut, just past it, has no bead (a flat fill
/// round a tab ends at its slot's rim, W570). No cut where there is no bead.
fn cut_at(bodies: &[Body], paths: &[Path], on: usize, s: f64, end: bool) -> Result<(f64, Option<Cut>)> {
    let path = paths.get(on).ok_or(NOT_CUT)?;
    let away = |way: [f64; 3]| if end { way } else { vscale(way, -1.0) };
    let mut place = s;
    let mut out = away(path.way(s, !end).ok_or(NOT_CUT)?);
    let mut found = across(bodies, path.at(s), out)?;
    let wide = found.as_ref().and_then(|(_, f)| f.first()).map(Across::wide);
    if let Some(&corner) = path.corners.iter().min_by(|a, b| path.apart(**a, s).total_cmp(&path.apart(**b, s)))
        && path.apart(corner, s) <= wide.unwrap_or(KERF)
        && let (Some(came), Some(goes)) = (path.way(corner, false), path.way(corner, true))
        && let Some(mitre) = vunit(vadd(came, goes))
        && let Some((plane, other)) = across(bodies, path.at(corner), away(mitre))?
        && let Some(narrow) = other.first().map(Across::wide)
        && wide.is_none_or(|wide| narrow < 0.8 * wide)
        && path.apart(corner, s) <= narrow
    {
        place = corner;
        out = away(mitre);
        found = Some((plane, other));
    }
    let Some((plane, mut sections)) = found else { return Ok((place, None)) };
    let (least, wide) = sections.first().map(|f| (f.off, f.wide())).ok_or(NOT_CUT)?;
    // the section at the course, and those of other beads beside it there (passes, the other side):
    // not where the course passes by again
    let beside = |a: &Across| {
        let middle = a.middle(&plane);
        let nearest = paths.iter().enumerate().map(|(k, p)| (k, p.place(middle))).min_by(|x, y| x.1.0.total_cmp(&y.1.0));
        nearest.is_some_and(|(k, (_, t))| k == on && path.apart(t, place) <= 1.5 * wide + 1.0)
    };
    sections.retain(|a| a.off <= least + 1e-6 || beside(a));
    Ok((place, Some(Cut { on, end, plane, out, across: sections })))
}

/// The knife of `cut` over the section `a` of a bead, moved `by` along the way out.
fn knife(cut: &Cut, a: &Across, by: f64) -> Result<Body> {
    let [[x0, x1], [y0, y1]] = a.size;
    let [lo, hi] = [Vec2::new(x0 - PAST, y0 - PAST), Vec2::new(x1 + PAST, y1 + PAST)];
    let rim = Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]);
    let rim = Region2 { outer: rim, holes: Vec::new() };
    Ok(extrude_planar_regions(&cut.plane, std::slice::from_ref(&rim), by, by + KERF)?)
}

/// The pieces of `bead`, a ring, cut with all the knives of `across`, those that come near no other taken together: first as many
/// as that holds for, then as many of the rest. One after the other, each cut is made on what the one before left, which is
/// measured and checked anew every time (8 cuts on a leaning tube took 0.8 s).
///
/// They come in the order those cuts one by one give, because the beads are numbered by it: the first cut opens the ring, and
/// each one after it divides the last piece. So it is the order of the cut each piece follows on.
///
/// `None` where the kernel refuses a round, where no two knives are apart, and for a bead that is no ring (a cut more or less than
/// pieces): the cuts are then made one by one, from the whole bead.
fn cut_together(bead: &Body, across: &[(&Cut, &Across)]) -> Option<Vec<Body>> {
    let mut waiting = across.iter().map(|(cut, a)| knife(cut, a, 0.0).ok()).collect::<Option<Vec<Body>>>()?;
    let mut left = bead.clone();
    while !waiting.is_empty() {
        let (mut knives, mut boxes, mut later) = (Vec::new(), Vec::new(), Vec::new());
        for knife in waiting {
            let room = knife.exact_bounds().ok()?;
            if boxes.iter().all(|other| room.distance_to_box(other) > TOUCH) {
                boxes.push(room);
                knives.push(knife);
            } else {
                later.push(knife);
            }
        }
        // (no two apart in the first round: nothing is won)
        if knives.len() < 2 && knives.len() + later.len() == across.len() {
            return None;
        }
        let knives = solidcraft_kernel::ops::join_pieces(knives).ok()??;
        left = solidcraft_kernel::boolean(&left, &knives, BoolOp::Cut).ok()??;
        waiting = later;
    }
    let mut pieces = left.lumps().ok()?;
    if pieces.len() != across.len() {
        return None;
    }
    let mut placed = Vec::with_capacity(pieces.len());
    for (cut, a) in across {
        let next = pieces.iter().position(|piece| follows(piece, cut, a))?;
        placed.push(pieces.swap_remove(next));
    }
    Some(placed)
}

/// Whether `piece` begins at `cut` over the section `a`: has an edge on the side of the knife the course goes on from, which is the
/// length's at its start and the other one at its end.
fn follows(piece: &Body, cut: &Cut, a: &Across) -> bool {
    let side = if cut.end { KERF } else { 0.0 };
    let on = |p: Vec3| {
        let at = cut.plane.to_local(p);
        let within = |[lo, hi]: [f64; 2], v: f64| v >= lo - PAST && v <= hi + PAST;
        (cut.plane.height(p) - side).abs() <= 0.1 * KERF && within(a.size[0], at.x) && within(a.size[1], at.y)
    };
    (0..piece.edge_count()).any(|e| {
        piece.edge_curve(e).is_some_and(|curve| {
            let [from, to] = curve.interval();
            [0.0, 0.25, 0.5, 0.75, 1.0].iter().all(|t| curve.point(from + (to - from) * t).is_some_and(on))
        })
    })
}

/// `beads` cut at `cuts` into the pieces between them.
fn pieces(beads: &[Body], cuts: &[Cut]) -> Result<Vec<Body>> {
    let mut out = Vec::new();
    for (k, bead) in beads.iter().enumerate() {
        let across: Vec<_> = cuts.iter().flat_map(|cut| cut.across.iter().filter(|a| a.body == k).map(move |a| (cut, a))).collect();
        // (a bead that not every cut of its course crosses is no ring)
        let ring = across.first().is_some_and(|(cut, _)| cuts.iter().filter(|other| other.on == cut.on).count() == across.len());
        if let Some(pieces) = ring.then(|| cut_together(bead, &across)).flatten() {
            super::keep_of_bead(bead, &pieces);
            out.extend(pieces);
            continue;
        }
        let mut left = Some(bead.clone());
        for (cut, a) in across {
            let Some(whole) = left.take() else { break };
            // (a bead with a seam just there: the cut a hundredth on, then a hundredth in)
            let (mut done, mut failed) = (None, None);
            for by in [0.0, 0.01, -0.01] {
                let knife = knife(cut, a, by)?;
                match solidcraft_kernel::boolean(&whole, &knife, BoolOp::Cut) {
                    Ok(rest) => {
                        done = Some(rest);
                        break;
                    }
                    Err(why) => failed = failed.or(Some(why)),
                }
            }
            left = done.ok_or_else(|| failed.map_or(NOT_CUT, WeldBuildRefusal::NotCut))?;
        }
        let Some(left) = left else { continue };
        let left = match left.lumps() {
            Ok(lumps) if !lumps.is_empty() => lumps,
            _ => vec![left],
        };
        // (a length of a pass is of the bead the pass is of)
        super::keep_of_bead(bead, &left);
        out.extend(left);
    }
    Ok(out)
}

/// How much of `piece` lies along the lengths `spans` (each its course and its two ends along it), 0 to 1. Read at three points of each
/// of its edges, the long edges the most: those on the course itself, for a toe can stand so far off it that its nearest place lies past
/// a corner, on the next side (W241). Where the piece has none there, as of a pass over another one, the others but the ones on the
/// `cuts`, and those whose nearest place is a length's own end, which is the gap's too.
fn share_along(piece: &Body, paths: &[Path], spans: &[(usize, [f64; 2])], cuts: &[Cut]) -> f64 {
    // by what the point tells (on the course, off it, on a cut or an end), then whether it lies along a length
    let mut share = [[0.0; 2]; 3];
    for e in 0..piece.edge_count() {
        let Some(curve) = piece.edge_curve(e) else { continue };
        let [a, b] = curve.interval();
        let at = |t: f64| curve.point(a + (b - a) * t).map(arr);
        let [Some(p), Some(q), Some(r), Some(u), Some(v)] = [0.0, 0.25, 0.5, 0.75, 1.0].map(at) else { continue };
        let long = far(p, q) + far(q, r) + far(r, u) + far(u, v);
        for x in [q, r, u] {
            let nearest = paths.iter().enumerate().map(|(k, path)| (k, path, path.place(x))).min_by(|x, y| x.2.0.total_cmp(&y.2.0));
            let Some((k, path, (off, s))) = nearest else { continue };
            let own = || spans.iter().filter(|(on, _)| *on == k).map(|(_, span)| *span);
            let round = if path.closed { path.length() } else { 0.0 };
            // (within half the cut: a piece past it starts farther off)
            let holds = |[from, to]: [f64; 2], s: f64| s >= from - 0.5 * KERF && s <= to + 0.5 * KERF;
            let inside = own().any(|span| [0.0, round, -round].into_iter().any(|by| holds(span, s + by)));
            let tells = if cuts.iter().any(|c| c.holds(x)) || own().flatten().any(|end| path.apart(end, s) <= 0.5 * KERF) {
                2
            } else {
                usize::from(off > TOUCH * TOUCH)
            };
            share[tells][usize::from(inside)] += long;
        }
    }
    // (each kind counts only where there is none before it)
    share.into_iter().find(|[out, within]| out + within > 0.0).map_or(0.0, |[out, within]| within / (out + within))
}

/// Where a joint lies on the courses `paths`, read by its start, its middle and its end: its course, from where to
/// where along it, and whether it runs the other way.
fn lying_on(paths: &[Path], points: [[f64; 3]; 3]) -> Option<(usize, [f64; 2], bool)> {
    let off = |path: &Path| path.place(points[1]).0;
    let (k, path) = paths.iter().enumerate().min_by(|a, b| off(a.1).total_cmp(&off(b.1)))?;
    let [from, middle, to] = points.map(|p| path.place(p).1);
    let (lo, hi) = (from.min(to), from.max(to));
    // (else over a closed course's start)
    Some(if (lo..=hi).contains(&middle) { (k, [lo, hi], from > to) } else { (k, [hi, lo + path.length()], from < to) })
}

/// A stretch of a joint that a length takes ([`shares`]).
struct Share {
    /// How far along the course it starts, and how long it is (mm).
    place: f64,
    long: f64,
    joint: usize,
    /// From where to where on the joint, as fractions of it, the way the course runs.
    on: [f64; 2],
}

/// What the length `from` to `to` on course `k`, `path`, takes of the joints `along` it ([`lying_on`]), in the
/// joints' order.
fn shares(along: &[(usize, [f64; 2], bool)], path: &Path, k: usize, [from, to]: [f64; 2]) -> Vec<Share> {
    let rounds = if path.closed { vec![-path.length(), 0.0, path.length()] } else { vec![0.0] };
    let mut out = Vec::new();
    for (joint, &(_, [a, b], back)) in along.iter().enumerate().filter(|(_, at)| at.0 == k) {
        for by in &rounds {
            let (lo, hi) = ((from + by).max(a), (to + by).min(b));
            if hi - lo > TOUCH {
                let [t, u] = [lo, hi].map(|s| (s - a) / (b - a));
                out.push(Share { place: lo - by, long: hi - lo, joint, on: if back { [1.0 - t, 1.0 - u] } else { [t, u] } });
            }
        }
    }
    out
}

/// The lengths of a fillet across a gap ([`on_joints`]).
pub(super) struct OnJoints {
    /// Each length: the stretches it takes, in order along it (a stretch's place among all the joints', and from
    /// where to where on it as fractions, the way the length runs), and its end shapes. None for a weld built whole.
    pub(super) lengths: Vec<(Vec<(usize, [f64; 2])>, [End; 2])>,
    /// What the Weld panel is told of the path and its lengths.
    pub(super) notices: Vec<WeldNotice>,
    /// The start chosen afresh, for the weld to save.
    pub(super) start: Option<WeldPick>,
}

/// The lengths of the fillet `s` across a gap between the two parts `order` names, along the joints `joints`, each its stretches
/// with an opening between each two, whose faces' planes meet along `roots`. Its builder makes each length of its own stretches, as it
/// makes the whole bead: a corner is wrapped only where a length runs round it (W511). `shift` and `second` as
/// [`row_of`]'s.
///
/// # Errors
/// [`NO_COURSE`] for joints of no length, [`row_round`]'s, and the refusal of lengths that all lie over an opening.
pub(super) fn on_joints(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    order: &[usize],
    joints: &[Vec<FoundJoint>],
    roots: &[Vec<[[f64; 3]; 2]>],
    shift: f64,
    second: bool,
) -> Result<OnJoints> {
    // (a notch that cuts a joint in two, faces and all, is no end of the path either: a lap's edge, W677)
    let over = |(own, joint): (&Vec<[[f64; 3]; 2]>, &Vec<FoundJoint>)| {
        let (part, edge) = joint.first()?.edge;
        Some(Piece(Piece::line(own.first()?[0], own.last()?[1])?.0, order.get(part).map(|&part| (part, edge))))
    };
    let paths = over_notches(roots.iter().zip(joints).filter_map(over).collect(), Some(parts));
    if row_of(s, shift, second).is_none() {
        let mut notices = lengths_told(&paths);
        notices.extend(paths.iter().map(|path| WeldNotice::PathCourse { points: path.points.clone() }));
        return Ok(OnJoints { lengths: Vec::new(), notices, start: None });
    }
    let main = paths.first().ok_or(NO_COURSE)?;
    let ends = [main.at(0.0), main.at(main.length())];
    // (the path runs a gap off the part's own edge: the end of that edge says which face a start is on)
    let foot = |p: [f64; 3]| {
        let ends = roots.iter().flatten().zip(joints.iter().flatten()).flat_map(|(root, joint)| [0, 1].map(|i| (far(root[i], p), joint.path[i])));
        ends.min_by(|a, b| a.0.total_cmp(&b.0)).map_or(p, |end| end.1)
    };
    let chosen = if s.picks.contains_key("start") { None } else { start_between(s, parts, main.closed, ends.map(foot)) };
    let mut start = picked(&starting_at(s, chosen.as_ref()), "start", parts)?.into_iter().next();
    if let Some(p) = &mut start
        && !p.edge
        && !main.closed
        && let Some((_, body)) = parts.get(p.part)
    {
        let index = p.index;
        match ends.map(|end| body.point_lies_on_face(index, foot(end).into(), TOUCH).ok().flatten().is_some()) {
            [true, false] => p.at = Some(ends[0]),
            [false, true] => p.at = Some(ends[1]),
            _ => {}
        }
    }
    let start = start.as_ref().and_then(|p| Some((parts.get(p.part)?.1, p)));
    let laid = placement(s, &paths, start, first_pick(s, parts), shift, second)?;

    let read = |root: &[[f64; 3]; 2]| lying_on(&laid.paths, [root[0], openings::between(*root, 0.5), root[1]]);
    let along = roots.iter().flatten().map(read).collect::<Option<Vec<_>>>().ok_or(NO_COURSE)?;
    let (mut lengths, mut asked, mut metal) = (Vec::new(), 0.0, Vec::new());
    for (&(k, span), &ends) in laid.spans.iter().zip(&laid.ends) {
        let Some(path) = laid.paths.get(k) else { continue };
        asked += span[1] - span[0];
        // (all the way round: the joints whole, not one of them in two at the start)
        let round = path.closed && span[1] - span[0] >= path.length() - 1e-6;
        let whole = |(joint, &(_, [a, b], _)): (usize, &(usize, [f64; 2], bool))| Share { place: a, long: b - a, joint, on: [0.0, 1.0] };
        let mut own: Vec<Share> =
            if round { along.iter().enumerate().filter(|(_, at)| at.0 == k).map(whole).collect() } else { shares(&along, path, k, span) };
        own.sort_by(|a, b| a.place.total_cmp(&b.place));
        metal.extend(own.iter().map(|one| JointRead { ends: [path.at(one.place), path.at(one.place + one.long)], length: one.long }));
        // (all of it over an opening: told below)
        if !own.is_empty() {
            lengths.push((own.iter().map(|one| (one.joint, one.on)).collect(), ends));
        }
    }
    let stops = openings::told(1, asked, &metal)?;
    let mut notices = path_told(s, &laid.paths, laid.sections, laid.told, second);
    notices.extend(stops.map(WeldNotice::Fillet));
    Ok(OnJoints { lengths, notices, start: chosen })
}

/// The lengths `spans` of a fillet round a bend tighter than its leg, each of its own stretches of the beads
/// of `joints`: cut out of the whole bead, a length that ends just before such a bend is cut lengthwise through
/// the next wall's bead, and keeps a strip of it (W507). `None` where the joints are not the whole of `paths`.
fn of_own_beads(joints: &super::tight_bends::Apart, parts: &[(&str, &Body)], paths: &[Path], spans: &[(usize, [f64; 2])]) -> Option<Vec<Body>> {
    let along = joints.places().into_iter().map(|points| lying_on(paths, points)).collect::<Option<Vec<_>>>()?;
    let laid: f64 = along.iter().map(|(_, [a, b], _)| b - a).sum();
    let whole: f64 = paths.iter().map(Path::length).sum();
    // (a sharp corner of the path is closed by the whole bead alone)
    if (laid - whole).abs() > TOUCH || paths.iter().any(|path| !path.corners.is_empty()) {
        return None;
    }
    let mut out = Vec::new();
    for &(k, span) in spans {
        let bead = |one: Share| joints.bead(parts, one.joint, [one.on[0].min(one.on[1]), one.on[0].max(one.on[1])]);
        let own = shares(&along, paths.get(k)?, k, span).into_iter().map(bead).collect::<Option<Vec<Body>>>()?;
        out.extend(super::tight_bends::united(own.iter()));
    }
    Some(out)
}

/// Where the lengths of a weld lie ([`placement`]).
struct Placement {
    /// The courses, each from where its lengths are measured.
    paths: Vec<Path>,
    /// The lengths laid, each its course and its two ends along it (mm), and their end shapes.
    spans: Vec<(usize, [f64; 2])>,
    ends: Vec<[End; 2]>,
    /// The lengths as the Weld panel is told them, the ones left out too, and what else is told.
    sections: Vec<PlacedSection>,
    told: Vec<WeldNotice>,
}

/// `paths`, each from the end its lengths start at: the first from the weld's saved `start` (the body its
/// pick is on, and the pick), else from its end nearest `first`, the others from their end nearest its start. `way`:
/// the way round it runs where it is closed ([`Path::same_way`]). `ways`: the way round of each path of the arrow side, for
/// the other side's: each closed one takes the nearest's, and from the second on it starts where that one does, as the
/// builders that lay lengths themselves have it (W888).
fn started(
    paths: &[Path],
    start: Option<(&Body, &Picked)>,
    first: Option<[f64; 3]>,
    way: Option<[[f64; 3]; 2]>,
    ways: Option<&[crate::weld_fillet::PathWay]>,
) -> Vec<Path> {
    let mut started: Vec<Path> = Vec::with_capacity(paths.len());
    for path in paths {
        let off = |(ends, _): &crate::weld_fillet::PathWay| path.place(ends[0]).0;
        let own = ways.into_iter().flatten().min_by(|a, b| off(a).total_cmp(&off(b)));
        let path = match started.first().map(|main| main.at(0.0)) {
            None => path.started_at(start, first).same_way(own.map(|own| own.0).or(way)),
            main => match own.filter(|_| path.closed) {
                Some(&(ends, on)) => {
                    let path = path.clone().same_way(Some(ends));
                    let length = path.length();
                    let from = (path.place(ends[0]).1 - on * length).rem_euclid(length);
                    // (a hair off its own start is that start)
                    if from.min(length - from) <= TOUCH { path } else { path.begun_at(from) }
                }
                None => path.started_at(None, main),
            },
        };
        started.push(path);
    }
    started
}

/// The lengths of `s` along the courses `paths`, laid anew on each: the first from the weld's saved `start` (the
/// body its pick is on, and the pick), else from its end nearest `first`. `shift` and `second` as [`row_of`]'s.
fn placement(
    s: &WeldSettings,
    paths: &[Path],
    start: Option<(&Body, &Picked)>,
    first: Option<[f64; 3]>,
    shift: f64,
    second: bool,
) -> Result<Placement> {
    let row = row_of(s, shift, second).ok_or(NO_COURSE)?;
    // (the saved start is the first course's, the others from their end nearest its start, as the
    // builders that lay lengths themselves have it)
    // (a tube's bore may run the other way round than its outside, by how the tube was made: its lengths go the outside's
    // way)
    let in_row = s.spans.is_some();
    let paths = started(paths, start, first, s.near_way.filter(|_| in_row), s.near_ways.as_deref());
    if paths.is_empty() {
        return Err(NO_COURSE);
    }

    let mut told = Vec::new();
    let mut spans: Vec<(usize, [f64; 2])> = Vec::new();
    // (each length's ends: its own, else the weld's)
    let mut ends = Vec::new();
    let of_weld = super::end_shapes(s);
    let mut sections: Vec<PlacedSection> = Vec::new();
    let (mut numbered, mut run) = (0, 0.0);
    let mut missed = None;
    for (k, path) in paths.iter().enumerate() {
        let length = path.length();
        // this course's own settings, numbered from 1: the row's numbers run on over the courses
        let mut own = row.clone();
        let mine = |e: &RowSection| Some(RowSection { number: e.number.checked_sub(numbered).filter(|n| (1..=row.count).contains(n))?, ..*e });
        own.sections = row.sections.iter().filter_map(mine).collect();
        let mut said = Vec::new();
        let mut laid = match row_round(&own, length, path.closed, k + 1, &mut said) {
            Ok(laid) => laid,
            // a shorter course the lengths start past the end of: told, and the others laid (B11-5)
            Err(refused) if crate::weld_fillet::starts_past(&refused) => {
                let past = crate::weld_fillet::FilletNotice::RowPastJoint { joint: k + 1, length, built: 0, saved: own.count as usize };
                told.push(WeldNotice::Fillet(past));
                missed.get_or_insert(refused);
                run += length;
                continue;
            }
            Err(refused) if k == 0 => return Err(refused.into()),
            Err(_) => continue,
        };
        // round a closed course a From/To runs on over its start
        if path.closed
            && s.spans.is_none()
            && let [one] = &mut laid[..]
        {
            one.span = [row.offset / length, (row.offset + row.length.min(length)) / length];
            // (one typed longer than once round stays told)
            if row.length <= length + 1e-5 {
                said.clear();
            }
        }
        if path.closed && s.spans.is_some() {
            crate::weld_fillet::row_over_start(&own, length, k + 1, &mut laid, &mut said);
        }
        if s.spans.is_some() {
            told.extend(said.into_iter().map(WeldNotice::Fillet));
        } else if !said.is_empty() && k == 0 {
            told.push(WeldNotice::ExtentPastEnd { length });
        }
        for l in &laid {
            let [from, to] = l.span.map(|t| t * length);
            sections.push(PlacedSection {
                number: l.number + numbered,
                ends: [path.at(from), path.at(to)],
                skip: l.skip,
                other_side: second,
                along: [from + run, to + run],
            });
            if !l.skip {
                spans.push((k, [from, to]));
                ends.push([0, 1].map(|i| l.ends[i].unwrap_or(of_weld[i])));
            }
        }
        numbered += laid.iter().map(|l| l.number).max().unwrap_or(0);
        run += length;
    }

    if let Some(refused) = missed.filter(|_| spans.is_empty()) {
        return Err(refused.into());
    }
    Ok(Placement { paths, spans, ends, sections, told })
}

/// What the Weld panel is told of how long the courses `paths` are.
fn lengths_told(paths: &[Path]) -> Vec<WeldNotice> {
    std::iter::once(WeldNotice::PathLength { length: paths.iter().map(Path::length).sum() }).chain(joint_paths(paths)).collect()
}

/// What the Weld panel is told of the courses `paths` and the lengths `sections` on them, with what [`placement`]
/// `told`.
fn path_told(s: &WeldSettings, paths: &[Path], sections: Vec<PlacedSection>, told: Vec<WeldNotice>, second: bool) -> Vec<WeldNotice> {
    let mut notices = lengths_told(paths);
    if let Some(main) = paths.first() {
        if s.extent.is_some() {
            notices.push(main.told());
        }
        if s.spans.is_some() {
            notices.push(sections_told([main.at(0.0), main.at(main.length())], sections, second));
        }
    }
    notices.extend(told);
    notices
}

/// Whether one of the lengths `spans` (each its course and its two ends along it) runs on over the corner at `at`.
fn turns_at(paths: &[Path], spans: &[(usize, [f64; 2])], at: [f64; 3]) -> bool {
    let nearest = paths.iter().enumerate().map(|(k, path)| (k, path.place(at))).min_by(|x, y| x.1.0.total_cmp(&y.1.0));
    let Some((k, (_, s))) = nearest else { return false };
    let round = paths.get(k).filter(|p| p.closed).map_or(0.0, Path::length);
    // (laid all the way round, the corner a closed course starts at too)
    let over = |[from, to]: [f64; 2]| {
        (round > 0.0 && to - from >= round - TOUCH) || [s, s + round, s - round].iter().any(|s| s - from > TOUCH && to - s > TOUCH)
    };
    spans.iter().any(|&(on, span)| on == k && over(span))
}

/// Whether `n` tells of a weld's path, or of what is laid of it, as its builder laid it whole.
fn of_path(n: &WeldNotice) -> bool {
    matches!(
        n,
        WeldNotice::AllAround
            | WeldNotice::FootLaid { .. }
            | WeldNotice::BeadsLaid { .. }
            | WeldNotice::PathOpen { .. }
            | WeldNotice::PathLength { .. }
            | WeldNotice::JointPaths { .. }
            | WeldNotice::PathRun { .. }
            | WeldNotice::PathCourse { .. }
            | WeldNotice::Sections { .. }
            | WeldNotice::ExtentNotShown
            | WeldNotice::SpansNotShown
            | WeldNotice::Fillet(crate::weld_fillet::FilletNotice::StopsAtGap { .. })
    )
}

/// The beads `bodies` of the weld `s`, built whole and running along `paths`, cut to its lengths;
/// `notices` what their builder told. `by`: the editor they were built for and whether only by the curved
/// builder, for the lengths whose ends that builder shapes ([`shaped`]). `shift` and `second` as [`row_of`]'s;
/// `from`: where the arrow side's lengths start, for the other side's.
fn lay(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    by: Option<(&WeldTask, bool)>,
    bodies: &[Body],
    notices: &[WeldNotice],
    paths: &[Path],
    shift: f64,
    second: bool,
    from: Option<[f64; 3]>,
) -> Result<BuiltWeld> {
    let start = picked(s, "start", parts)?.into_iter().next();
    let start = start.as_ref().and_then(|p| Some((parts.get(p.part)?.1, p)));
    let first = from.or_else(|| first_pick(s, parts));
    let Placement { paths, mut spans, mut ends, mut sections, told } = placement(s, paths, start, first, shift, second)?;
    // what a notch leaves of them: none, and there is nothing to weld
    let notched = paths.iter().any(|path| !path.open.is_empty());
    let on_joint = |spans: &[(usize, [f64; 2])]| -> Vec<f64> {
        let on = spans.iter().filter_map(|&(k, span)| Some(paths.get(k)?.on_joint(span)));
        on.flatten().map(|[from, to]| to - from).collect()
    };
    let all = spans.clone();
    if notched && !spans.is_empty() && on_joint(&spans).is_empty() {
        openings::told(1, 0.0, &[])?;
    }
    // the lengths whose ends are shaped, sewn on their own; the others are cut
    let (mut kept, on_their_own) = by.map_or((Vec::new(), 0.0), |by| shaped::laid(s, parts, by, notices, &paths, &mut spans, &mut ends));
    let on_their_own_at: Vec<(usize, [f64; 2])> = all.into_iter().filter(|span| !spans.contains(span)).collect();
    // round a bend tighter than the leg: of the joints' own beads
    let mut own = false;
    if let Some(joints) = by.and_then(|_| super::tight_bends::Apart::of(s, parts)) {
        // (not where the whole bead was made another size or face than asked)
        let changed = |n: &WeldNotice| {
            matches!(
                n,
                WeldNotice::SizeReduced { .. }
                    | WeldNotice::LegCapped { .. }
                    | WeldNotice::FaceHeightReduced { .. }
                    | WeldNotice::FaceDepthReduced { .. }
            )
        };
        let made = if notices.iter().any(changed) { None } else { of_own_beads(&joints, parts, &paths, &spans) };
        // an end so near such a bend that a cut there may run on along the next wall's bead
        let near = |path: &Path, t: f64| {
            let inside = path.closed || (t > 1e-6 && t < path.length() - 1e-6);
            inside && joints.bends.iter().any(|&(axis, leg)| far(path.at(t), axis) <= leg)
        };
        match made {
            Some(beads) => {
                kept.extend(super::out_of_parts(beads, parts).0);
                own = true;
            }
            None if spans.iter().any(|(k, span)| paths.get(*k).is_some_and(|path| span.iter().any(|&t| near(path, t)))) => return Err(NOT_CUT),
            None => {}
        }
    }
    let mut cuts = Vec::new();
    let mut in_corner = false;
    for (k, span) in &mut spans {
        let Some(path) = paths.get(*k) else { continue };
        let length = path.length();
        // (the whole way, or made to its length: nothing to cut)
        if own || span[1] - span[0] >= length - 1e-6 {
            continue;
        }
        for end in [false, true] {
            let asked = span[usize::from(end)];
            // an open course's own end is the bead's
            if !path.closed && (asked <= 1e-6 || asked >= length - 1e-6) {
                continue;
            }
            let s = if path.closed { asked.rem_euclid(length) } else { asked };
            // (over a notch, or at its edge, the bead has an end of its own, and the plane there may cross it on the path's far side)
            let beside = [s - TOUCH, s + TOUCH];
            if path.on_joint(beside) != [beside] {
                continue;
            }
            let (place, cut) = cut_at(bodies, &paths, *k, s, end)?;
            let mut moved = place - s;
            // (over a closed course's start, the short way)
            if path.closed && moved.abs() > 0.5 * length {
                moved -= length * moved.signum();
            }
            if moved.abs() > 1e-6 {
                in_corner = true;
                // (its mark is drawn to where it ends; its fields keep what was asked)
                let along = asked + paths.iter().take(*k).map(Path::length).sum::<f64>();
                let i = usize::from(end);
                if let Some(mark) = sections.iter_mut().find(|l| !l.skip && (l.along[i] - along).abs() <= 1e-6) {
                    mark.ends[i] = path.at(asked + moved);
                }
            }
            span[usize::from(end)] += moved;
            cuts.extend(cut);
        }
        if span[1] - span[0] <= TOUCH {
            return Err(WeldBuildRefusal::NotBuiltYet(
                "a length that lies within a corner of the weld's path: make it longer, or move it off the corner",
            ));
        }
    }

    let cut_from: &[Body] = if own || spans.is_empty() { &[] } else { bodies };
    for piece in pieces(cut_from, &cuts)? {
        let share = share_along(&piece, &paths, &spans, &cuts);
        // a piece on both sides of a length's end was not cut there: never shown as if it were
        if (0.25..0.75).contains(&share) {
            return Err(NOT_CUT);
        }
        if share >= 0.75 {
            kept.push(piece);
        }
    }
    if kept.is_empty() {
        return Err(NOT_CUT);
    }
    // a length whose bead was there and is not among these would be missing without a word
    let lost = |(k, [from, to]): &(usize, [f64; 2])| {
        paths.get(*k).is_some_and(|path| {
            let middle = path.at(0.5 * (from + to));
            let there = |beads: &[Body]| off_bead(beads, middle) <= ALONG;
            !there(&kept) && there(bodies)
        })
    };
    if spans.iter().any(lost) {
        return Err(NOT_CUT);
    }

    // what the builder told of the bead, but of its path as this lays it
    // (a bead that stops at an opening: told again only where that cuts one of the lengths)
    let asked: f64 = on_their_own + spans.iter().map(|(_, [from, to])| to - from).sum::<f64>();
    let gaps = notices.iter().any(|n| matches!(n, WeldNotice::Fillet(crate::weld_fillet::FilletNotice::StopsAtGap { .. })));
    // (each length by the beads along it, round a closed path too)
    let there = if gaps { as_they_lie(&paths, &[on_their_own_at, spans.clone()].concat(), &kept) } else { Vec::new() };
    let bead: f64 = if gaps { there.iter().map(|(_, [from, to])| to - from).sum() } else { asked };
    let (bead, stretches) = if notched {
        let left = on_joint(&spans);
        (on_their_own + left.iter().sum::<f64>(), left.len())
    } else {
        (bead, there.len())
    };
    // (nor that the whole bead has no ends: a length cut from it has two)
    let two_ends = !cuts.is_empty() || on_their_own > 0.0;
    let no_ends = |n: &WeldNotice| two_ends && matches!(n, WeldNotice::Curved(why) if why == curved::NO_ENDS || why == super::ROUND_THE_PLATES);
    let of_whole = |n: &WeldNotice| super::broken_round::tells(n) || super::edge_stack::tells_behind(n);
    let mut notices: Vec<WeldNotice> = notices.iter().filter(|n| !of_path(n) && !no_ends(n) && !of_whole(n)).cloned().collect();
    if asked - bead > ALONG {
        notices.push(WeldNotice::Fillet(crate::weld_fillet::FilletNotice::StopsAtGap { joint: 1, stretches, length: bead }));
    }
    notices.extend(path_told(s, &paths, sections, told, second));
    if !cuts.is_empty() && matches!(s.weld_type.as_str(), "fillet" | "edge") && ends.iter().any(shaped::asked) {
        notices.push(WeldNotice::LengthEndsSquare);
    }
    if in_corner {
        notices.push(WeldNotice::LengthToCorner);
    }
    // (counted over the whole bead: only the corners a length turns)
    if notices.iter().any(super::tells_sharp) {
        notices.retain(|n| !super::tells_sharp(n));
        super::sharp_told(s, &mut notices, |at| turns_at(&paths, &spans, at));
    }
    Ok(BuiltWeld { bodies: kept, notices })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::weld_motion_tests::block;

    /// Round a post of 40 x 40, a path of 160, a length over all but its front and a hole that takes 10 of the right side:
    /// 20 + 10 of that side, the back's 40 and the left's 40, 110 in 2 lengths, wherever the path starts. Another path of 100
    /// with a hole of 20 has 80 in 2, whatever a third one is long: no length is asked of it.
    #[test]
    fn beads_that_stop_at_a_hole_are_read_round_a_closed_path_too() {
        let beads = [
            block([20.0, -20.0, 0.0], [25.0, 0.0, 5.0]),
            block([20.0, 10.0, 0.0], [25.0, 20.0, 5.0]),
            block([-20.0, 20.0, 0.0], [20.0, 25.0, 5.0]),
            block([-25.0, -20.0, 0.0], [-20.0, 20.0, 5.0]),
        ];
        // (from the front's start, then from the back's)
        let ring = |first: usize| {
            let corners = [[-20.0, -20.0, 0.0], [20.0, -20.0, 0.0], [20.0, 20.0, 0.0], [-20.0, 20.0, 0.0]];
            Path::through((0..=4_usize).map(|k| (40.0 * k as f64, corners[(first + k) % 4])).collect()).unwrap()
        };
        // (the last two: a From/To all the way round, N2)
        let (from_front, from_back) = ([[40.0, 60.0], [70.0, 160.0]], [[120.0, 140.0], [150.0, 240.0]]);
        let round = [0.0, 160.0];
        for (first, span, want) in [(0, [40.0, 160.0], from_front), (2, [120.0, 240.0], from_back), (0, round, from_front), (2, round, from_back)] {
            let got = as_they_lie(&[ring(first)], &[(0, span)], &beads);
            let near = got.iter().zip(&want).all(|((_, a), b)| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6);
            assert!(got.len() == 2 && near, "{first}: {got:?}");
        }
        let line = |y: f64| Path::through(vec![(0.0, [0.0, y, 0.0]), (100.0, [100.0, y, 0.0])]).unwrap();
        let beads = [block([0.0, 100.0, 0.0], [30.0, 105.0, 5.0]), block([50.0, 100.0, 0.0], [100.0, 105.0, 5.0])];
        let got = as_they_lie(&[line(100.0), line(300.0)], &[(0, [0.0, 100.0])], &beads);
        assert!(got.len() == 2 && (got.iter().map(|(_, [a, b])| b - a).sum::<f64>() - 80.0).abs() < 1e-6, "{got:?}");
    }
}
