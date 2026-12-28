//! A weld's path piece by piece (#24180 W33; AlexanderMech, 21 Dec 2026: "Yes, bends and flats too"): every
//! flat and every bend of the path, from corner to corner, is a piece, numbered from the path's start,
//! and a weld leaves out the ones skipped ([`WeldSettings::pieces_left_out`]). Its bead is built whole
//! and cut, as its lengths are, whatever its builder: pieces side by side stay one bead, and beside a
//! piece left out the bead stops at the piece's end (his answer to where: "Stops at the corner"). A piece that a hole or a
//! notch cuts is one piece, laid either side of it: what is told of it is the metal (W587).

use cad_geom::bends::{Stretch, flats_and_bends};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, api::Plane};

use super::{
    Across, CORNER, Cut, Path, Picked, RUNS_ON, TOUCH, across, arr, chosen_start, cut_from_start, dot, first_pick, merged, picked, runs_along,
    starting_at, vadd, vscale, vsub, vunit, whole, whole_of,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_build::{BuiltWeld, Result, WeldBuildRefusal, WeldNotice, WeldTask, side_paths};
use crate::weld_fillet::{PathWay, PlacedSection, Row};

/// A piece of a weld's path, a flat or a bend, for the Weld panel to list, show and leave out: numbered
/// from 1 from the path's start, on over the paths of joints apart.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct JointPiece {
    /// Its number, its ends, where it lies along the path (one over a closed path's start starts before
    /// it, under 0), whether it is left out and whether it is the other side's.
    pub placed: PlacedSection,
    /// The point halfway along it.
    pub middle: [f64; 3],
    pub bend: bool,
}

/// Every piece left out.
const ALL_OUT: WeldBuildRefusal = WeldBuildRefusal::WrongJoint("every piece of the weld's path is left out: tick one in the list of pieces");
/// Pieces left out where the bead is not cut.
const NOT_LEFT_OUT: &str = "The pieces left out could not be cut from this weld: it is built whole.";
const GONE: &str = "The weld's path has no piece";
const NO_CIRCLE: &str = "Pieces of the path are left out: the weld does not run all the way round, so its symbol has no circle.";
const NO_RETURN: &str = "The fillet stops at a corner, beside a piece left out. EN 1993-1-8:2005 4.3.2.1(4) asks for a return round such a corner, \
     full size, of at least twice the leg length, unless access or the joint's shape makes that impracticable.";

/// The weld `s`, some of whose pieces are left out, cut to the others; built with all of them, and told,
/// where they cannot be cut. As [`super::build`].
pub(super) fn build(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    use crate::weld_fillet::{FilletRefusal::Invalid, PAST_END, openings::over_opening};
    // (nothing left to weld is refused, not built whole)
    let none_left = |why: &WeldBuildRefusal| match why {
        WeldBuildRefusal::Fillet(why) => matches!(why, Invalid(PAST_END)) || over_opening(why),
        why => *why == ALL_OUT,
    };
    match cut_from_start(s, parts, task, curved) {
        Err(why) if !none_left(&why) => {
            let (mut built, start) = super::build(&WeldSettings { sections: Vec::new(), ..s.clone() }, parts, Some(task), curved)?;
            built.notices.push(not_left_out());
            Ok((built, start))
        }
        // (every number left out is gone: the weld as it is without them, not with what lies past a mitre's notch, which only
        // lengths run on over)
        Ok((cut, _)) if cut.notices.iter().any(tells_gone) && past_notch(s, parts) && !cut.notices.iter().any(leaves_out) => {
            let (mut built, start) = super::build(&WeldSettings { sections: Vec::new(), ..s.clone() }, parts, Some(task), curved)?;
            built.notices.extend(cut.notices.into_iter().filter(tells_gone));
            Ok((built, start))
        }
        cut => cut,
    }
}

/// Whether the weld `s` is on a mitre's seam that a notch cuts, with a piece past it that nobody picked.
fn past_notch(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    super::notched::row(s, parts).is_some_and(|row| row.on_mitre() && !row.past.is_empty())
}

/// Whether `notice` says that pieces left out are gone.
fn tells_gone(notice: &WeldNotice) -> bool {
    matches!(notice, WeldNotice::Curved(text) if text.starts_with(GONE))
}

/// Whether `notice` tells a piece as left out.
fn leaves_out(notice: &WeldNotice) -> bool {
    matches!(notice, WeldNotice::Pieces { pieces, .. } if pieces.iter().any(|p| p.placed.skip))
}

/// [`super::build`], with the pieces of its path told to the open Weld panel (`task`), and that pieces
/// left out are there where no builder left them out.
pub(in crate::weld_build) fn build_told(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    task: Option<&WeldTask>,
    curved: bool,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let (mut built, start) = super::build(s, parts, task, curved)?;
    let any = |of: fn(&WeldNotice) -> bool| built.notices.iter().any(of);
    let cut = any(|n| matches!(n, WeldNotice::Pieces { .. }));
    // (one straight run is one piece)
    let straight = any(|n| matches!(n, WeldNotice::PathRun { .. })) && !any(|n| matches!(n, WeldNotice::JointPaths { .. }));
    if s.pieces_left_out() && !cut && !any(tells_gone) && !built.notices.contains(&not_left_out()) {
        built.notices.push(not_left_out());
    }
    // (an other side with every piece left out is not laid: its pieces are told all the same, to be ticked)
    let other = built.notices.iter().filter_map(second).any(|side| side);
    let lacks_other = cut && !other && s.both_sides && s.weld_type == "fillet";
    if let Some(task) = task
        && (s.sides_apart().is_some() || lacks_other || !(cut || straight))
    {
        let told = told(&starting_at(s, start.as_ref()), parts, task, curved);
        // (what a side told as it was cut stands)
        let known: Vec<bool> = built.notices.iter().filter_map(second).collect();
        built.notices.extend(told.into_iter().filter(|n| second(n).is_none_or(|side| !known.contains(&side))));
    }
    Ok((built, start))
}

/// What a weld whose pieces left out are not cut from it is told.
pub(in crate::weld_build) fn not_left_out() -> WeldNotice {
    WeldNotice::Curved(NOT_LEFT_OUT.to_owned())
}

/// Which side's pieces `notice` tells.
fn second(notice: &WeldNotice) -> Option<bool> {
    if let WeldNotice::Pieces { pieces, .. } = notice { Some(pieces.first()?.placed.other_side) } else { None }
}

/// The pieces of each side of the weld `s`, for a weld that is not intermittent and a side of more than
/// one: read along the bead built whole, which an open editor keeps.
fn told(s: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool) -> Vec<WeldNotice> {
    let side = |name: &str| WeldSettings { both_sides: false, side: name.to_owned(), ..s.clone() };
    // each side: its weld, whether its sections are the other side's, and whether it is
    let sides = match s.sides_apart() {
        Some((arrow, other)) => vec![(arrow, false, false), (other, false, true)],
        None if s.weld_type == "fillet" && s.both_sides => {
            // (a straight joint's sides are one piece each: not built once more to be read)
            if whole(&whole_of(s), parts, task, curved).is_ok_and(|both| of_courses(s, &both.paths, false).len() < 2) {
                return Vec::new();
            }
            vec![(side("arrow"), false, false), (side("other"), true, true)]
        }
        None => vec![(s.clone(), false, false)],
    };
    let apart = s.sides_apart().is_some();
    let mut out = Vec::new();
    let mut near: Vec<Path> = Vec::new();
    let mut start: Option<WeldPick> = None;
    for (one, of_other, other) in sides {
        if one.spans.is_some() || !runs_along(&one, parts) {
            continue;
        }
        let Ok(whole) = whole(&whole_of(&one), parts, task, curved) else { continue };
        if of_courses(&one, &whole.paths, of_other).len() < 2 {
            continue;
        }
        // where its lengths start, as [`super::cut`] has it: both sides from the arrow side's start
        if apart || !other {
            start = chosen_start(&one, parts, task, curved).ok().flatten();
        }
        let from = near.first().filter(|_| !apart).map(|path| path.at(0.0));
        let Ok(own) = picked(&starting_at(&one, start.as_ref()), "start", parts) else { continue };
        let own = own.first().and_then(|p| Some((parts.get(p.part)?.1, p)));
        let paths = started(&whole.paths, own, from.or_else(|| first_pick(&one, parts)), None, None);
        // (the arrow side's own path read back is no other side)
        let again = paths.iter().any(|b| near.iter().any(|n| n.place(b.at(b.length() / 2.0)).0 <= TOUCH * TOUCH));
        if again {
            continue;
        }
        let mut pieces: Vec<JointPiece> = of_courses(&one, &paths, of_other).into_iter().map(|own| own.piece).collect();
        pieces.iter_mut().for_each(|p| p.placed.other_side = other);
        out.push(WeldNotice::Pieces { pieces, laid: Vec::new() });
        near = paths;
    }
    out
}

/// `paths`, each from the end its lengths start at: the first from the weld's saved `start` (the body its
/// pick is on, and the pick), else from its end nearest `first`, the others from their end nearest its start. `way`:
/// the way round it runs where it is closed ([`Path::same_way`]). `ways`: the way round of each path of the arrow side, for
/// the other side's: each closed one takes the nearest's, and from the second on it starts where that one does, as the
/// builders that lay lengths themselves have it (W888).
pub(super) fn started(
    paths: &[Path],
    start: Option<(&Body, &Picked)>,
    first: Option<[f64; 3]>,
    way: Option<[[f64; 3]; 2]>,
    ways: Option<&[PathWay]>,
) -> Vec<Path> {
    let mut started: Vec<Path> = Vec::with_capacity(paths.len());
    for path in paths {
        let off = |(ends, _): &PathWay| path.place(ends[0]).0;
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

/// A piece with the course it is of, its place among the courses, and where it lies along that one.
struct Own {
    on: usize,
    span: [f64; 2],
    piece: JointPiece,
}

/// The pieces of the courses `paths` of the weld `s`, numbered on over them; `second`: by the other
/// side's sections.
fn of_courses(s: &WeldSettings, paths: &[Path], second: bool) -> Vec<Own> {
    let left_out = |number: u32| s.sections.iter().any(|e| e.skip && e.number == number && e.other_side == second);
    let mut out: Vec<Own> = Vec::new();
    let mut run = 0.0;
    for (on, path) in paths.iter().enumerate() {
        for Stretch { span, bend } in flats_and_bends(&path.points, path.closed, CORNER, RUNS_ON) {
            let number = u32::try_from(out.len() + 1).unwrap_or(u32::MAX);
            let ends = span.map(|t| path.at(t));
            let placed = PlacedSection { number, ends, skip: left_out(number), other_side: second, along: span.map(|t| t + run) };
            out.push(Own { on, span, piece: JointPiece { placed, middle: path.at(f64::midpoint(span[0], span[1])), bend } });
        }
        run += path.length();
    }
    out
}

/// The whole of each of `paths` as the one length of a row, for a weld that has none but the pieces it
/// leaves out: cut at the end of a path shorter than the longest.
pub(super) fn whole_row(s: &WeldSettings, paths: &[Path]) -> Option<Row> {
    let longest = paths.iter().map(Path::length).reduce(f64::max).filter(|_| s.pieces_left_out())?;
    Some(Row { count: 1, length: longest, pitch: longest, offset: 0.0, reach: None, sections: Vec::new() })
}

/// Takes the pieces the weld `s` leaves out of its lengths `spans` along `paths` (each its course and its
/// two ends along it, shaped as its place in `ends`), and says what was left out; nothing for a weld that
/// leaves none out.
///
/// # Errors
/// [`ALL_OUT`] where no length is left.
pub(super) fn leave_out(
    s: &WeldSettings,
    second: bool,
    paths: &[Path],
    spans: &mut Vec<(usize, [f64; 2])>,
    ends: &mut Vec<[End; 2]>,
) -> Result<Vec<WeldNotice>> {
    if !s.pieces_left_out() {
        return Ok(Vec::new());
    }
    let pieces = of_courses(s, paths, second);
    let mut left: Vec<((usize, [f64; 2]), [End; 2])> = std::mem::take(spans).into_iter().zip(std::mem::take(ends)).collect();
    for (k, path) in paths.iter().enumerate() {
        let out: Vec<[f64; 2]> = pieces.iter().filter(|p| p.on == k && p.piece.placed.skip).map(|p| p.span).collect();
        let Some(first) = out.first() else { continue };
        let length = path.length();
        // (laid all the way round, it is read from a piece left out on, so that what runs on over the
        // course's start is one length)
        for ((on, span), _) in &mut left {
            if *on == k && path.closed && span[1] - span[0] >= length - 1e-6 {
                *span = [first[1], first[1] + length];
            }
        }
        // (a length over a closed course's start counts on past its end)
        let rounds = if path.closed { vec![-length, 0.0, length, 2.0 * length] } else { vec![0.0] };
        for [a, b] in out.iter().flat_map(|&[a, b]| rounds.iter().map(move |by| [a + by, b + by])) {
            left = left
                .into_iter()
                .flat_map(|((on, [from, to]), shapes)| {
                    let kept = if on != k || b <= from || a >= to { vec![[from, to]] } else { vec![[from, a], [b, to]] };
                    kept.into_iter().filter(|[p, q]| q - p > TOUCH).map(move |span| ((on, span), shapes))
                })
                .collect();
        }
    }
    (*spans, *ends) = left.into_iter().unzip();
    if spans.is_empty() {
        return Err(ALL_OUT);
    }

    let mut notices = Vec::new();
    let runs: Vec<f64> = (0..paths.len()).map(|k| paths.iter().take(k).map(Path::length).sum()).collect();
    // (what a hole or a notch takes of one is not laid)
    let on = spans.iter().filter_map(|&(k, span)| Some((*runs.get(k)?, paths.get(k)?.on_joint(span))));
    let laid = on.flat_map(|(run, on)| on.into_iter().map(move |one| one.map(|t| t + run))).collect();
    let skipped = pieces.iter().any(|p| p.piece.placed.skip);
    let gone: Vec<String> = s
        .sections
        .iter()
        .filter(|e| e.skip && e.other_side == second && usize::try_from(e.number).is_ok_and(|n| n > pieces.len()))
        .map(|e| e.number.to_string())
        .collect();
    notices.push(WeldNotice::Pieces { pieces: pieces.into_iter().map(|own| own.piece).collect(), laid });
    if !gone.is_empty() {
        notices.push(WeldNotice::Curved(format!("{GONE} {} any more: nothing is left out for it.", gone.join(", "))));
    }
    if skipped && s.all_around {
        notices.push(WeldNotice::Curved(NO_CIRCLE.to_owned()));
    }
    Ok(notices)
}

/// Where the `beads` of the lengths `spans` along `paths` (each its course and its two ends along it) lie, for lengths that
/// their builder stopped at an opening the course runs on over: read by the beads' edges on the course; a length with no edge
/// on it as asked, but for its notches.
pub(super) fn as_they_lie(paths: &[Path], spans: &[(usize, [f64; 2])], beads: &[Body]) -> Vec<(usize, [f64; 2])> {
    let lumps: Vec<Body> = beads.iter().flat_map(|b| b.lumps().ok().filter(|l| !l.is_empty()).unwrap_or_else(|| vec![b.clone()])).collect();
    let mut out = Vec::new();
    for &(k, [from, to]) in spans {
        let Some(path) = paths.get(k) else { continue };
        let round = path.length();
        // (a length over a closed course's start counts on past its end)
        let rounds: &[f64] = if path.closed { &[0.0, 1.0, -1.0, 2.0] } else { &[0.0] };
        let along = |p: [f64; 3]| {
            let (_, s) = Some(path.place(p)).filter(|(off, _)| *off <= super::ALONG * super::ALONG)?;
            let s = rounds.iter().map(|turns| s + turns * round).find(|s| (from - super::ALONG..=to + super::ALONG).contains(s))?;
            Some(s.clamp(from, to))
        };
        let stretch = |lump: &Body| {
            let points = lump.edge_faces_and_points().into_iter().flat_map(|(_, points)| points);
            let ends = points.filter_map(|p| along(arr(p))).map(|s| (s, s)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
            let (lo, hi) = ends.filter(|(lo, hi)| hi - lo > TOUCH)?;
            Some((if lo > from + TOUCH { lo } else { from }, if hi < to - TOUCH { hi } else { to }))
        };
        let whole = path.closed && to - from >= round - 1e-6;
        let read = if whole { super::stretches_round(path, &lumps) } else { merged(lumps.iter().filter_map(stretch).collect()) };
        let read = if read.is_empty() { path.on_joint([from, to]) } else { read };
        out.extend(read.into_iter().map(|one| (k, one)));
    }
    out
}

/// Puts in `told` ([`leave_out`]) the lengths as they lie `there` along `paths` ([`as_they_lie`]).
pub(super) fn read_anew(told: &mut [WeldNotice], paths: &[Path], there: &[(usize, [f64; 2])]) {
    let run = |k: usize| paths.iter().take(k).map(Path::length).sum::<f64>();
    for notice in told {
        if let WeldNotice::Pieces { laid, .. } = notice {
            *laid = there.iter().map(|&(k, one)| one.map(|t| t + run(k))).collect();
        }
    }
}

/// Whether `why` says that nothing of the weld is left.
pub(in crate::weld_build) fn all_left_out(why: &WeldBuildRefusal) -> bool {
    *why == ALL_OUT
}

/// Whether one of the `beads` lies on a piece that `notices` tell as left out; so taken where they tell of none.
pub(in crate::weld_build) fn left_out_on(notices: &[WeldNotice], beads: &[Body]) -> bool {
    let told = notices.iter().filter_map(|n| if let WeldNotice::Pieces { pieces, .. } = n { Some(pieces) } else { None });
    let mut out = told.flatten().filter(|p| p.placed.skip).peekable();
    out.peek().is_none() || out.any(|p| super::off_bead(beads, p.middle) <= super::ALONG)
}

/// Takes out of the lengths told of a weld with pieces left out the ones `beads` no longer have: on a foot nobody
/// clicked ([`crate::weld_build::one_foot::only_clicked`]).
pub(in crate::weld_build) fn still_there(notices: &mut [WeldNotice], beads: &[Body]) {
    for notice in notices {
        let WeldNotice::Pieces { pieces, laid } = notice else { continue };
        laid.retain(|&[from, to]| {
            let within = pieces.iter().filter(|p| p.placed.along[0] < to - TOUCH && p.placed.along[1] > from + TOUCH);
            let own = |p: &JointPiece| {
                let ([a, b], ends) = (p.placed.along, p.placed.ends);
                if p.bend || b - a <= TOUCH {
                    return [ends[0], p.middle, ends[1]];
                }
                // (two feet in line are one flat: of the length alone, not of the whole flat)
                let (from, to) = (from.max(a), to.min(b));
                [from, f64::midpoint(from, to), to].map(|t| super::openings::between(ends, (t - a) / (b - a)))
            };
            let at: Vec<[f64; 3]> = within.flat_map(own).collect();
            at.is_empty() || at.iter().any(|&p| super::off_bead(beads, p) <= super::ALONG)
        });
    }
}

/// What a fillet that stops at a corner ([`corner_cut`]) is told.
pub(super) fn no_return() -> WeldNotice {
    WeldNotice::Curved(NO_RETURN.to_owned())
}

/// The cut where a length of the course `on` (among `paths`) starts, or ends (`end`), at a corner `s` along
/// it whose outside the bead runs round, beside a piece left out: square to the piece kept, in the plane of
/// the side left out, so that this side is bare and the corner's wrap goes with it. `None` for any other
/// place, and in a corner the bead fills from the inside: there [`super::cut_at`] ends it in the mitre.
pub(super) fn corner_cut(bodies: &[Body], paths: &[Path], on: usize, s: f64, end: bool) -> Result<Option<Cut>> {
    let Some(path) = paths.get(on).filter(|path| path.corners.iter().any(|&c| path.apart(c, s) <= 1e-6)) else { return Ok(None) };
    let (Some(came), Some(goes)) = (path.way(s, false), path.way(s, true)) else { return Ok(None) };
    let (Some(mitre), Some(turned)) = (vunit(vadd(came, goes)), vunit(vsub(goes, came))) else { return Ok(None) };
    let at = path.at(s);
    let Some((plane, half)) = across(bodies, at, mitre)? else { return Ok(None) };
    // (the middle of a fillet of equal legs lies 0.41 of its section there out from the corner)
    let Some(wide) = half.first().filter(|a| dot(vsub(a.middle(&plane), at), turned) < -0.1 * a.wide()).map(Across::wide) else { return Ok(None) };
    let out = if end { came } else { vscale(goes, -1.0) };
    let Some((plane, mut sections)) = across(bodies, at, out)? else { return Ok(None) };

    // the section at the corner, which runs along the whole side left out where that lies in the plane, and
    // those of other beads there (passes): not of another piece the plane meets
    let next = flats_and_bends(&path.points, path.closed, CORNER, RUNS_ON)
        .iter()
        .find(|p| path.apart(p.span[usize::from(!end)], s) <= 1e-6)
        .map_or(0.0, |p| p.span[1] - p.span[0]);
    let beside = 1.5 * wide + 1.0;
    let least = sections.first().map_or(0.0, |a| a.off);
    let along = |plane: &Plane, a: &Across| {
        let middle = a.middle(plane);
        let nearest = paths.iter().enumerate().map(|(k, p)| (k, p.place(middle))).min_by(|x, y| x.1.0.total_cmp(&y.1.0));
        nearest.is_some_and(|(k, (_, t))| {
            let by = if end { t - s } else { s - t };
            let by = if path.closed { by.rem_euclid(path.length()) } else { by };
            k == on && ((0.0..=next).contains(&by) || path.apart(t, s) <= beside)
        })
    };
    sections.retain(|a| a.off <= least + 1e-6 || along(&plane, a));
    // (a hundredth in where it does not cut just there, never on: a skin of the side left out would stay)
    Ok(Some(Cut { plane, out, across: sections, by: [0.0, -0.01, -0.02] }))
}

/// `cut` without the sections one of `cuts` takes already: both ends of a side left out between two that
/// run the same way lie in one plane.
pub(super) fn not_cut_yet(mut cut: Cut, cuts: &[Cut]) -> Cut {
    let same = |a: &Across, c: &Cut, b: &Across| {
        let off = vsub(a.middle(&cut.plane), b.middle(&c.plane));
        a.body == b.body && dot(off, off) <= TOUCH * TOUCH && (a.wide() - b.wide()).abs() <= TOUCH
    };
    let taken = |a: &Across| cuts.iter().filter(|c| dot(c.out, cut.out) > RUNS_ON).any(|c| c.across.iter().any(|b| same(a, c, b)));
    let left: Vec<bool> = cut.across.iter().map(|a| !taken(a)).collect();
    let mut left = left.into_iter();
    cut.across.retain(|_| left.next().unwrap_or(true));
    cut
}

/// Whether `p` lies past one of the `cuts` made at the point `at` of a course: at the outside of a corner,
/// what is past the cut is nearest the corner too.
pub(super) fn past_cut(cuts: &[Cut], at: [f64; 3], p: [f64; 3]) -> bool {
    cuts.iter().any(|c| {
        let origin = arr(c.plane.origin);
        super::far(at, origin) <= super::KERF && dot(vsub(p, origin), c.out) > super::KERF
    })
}

/// In how many lengths a weld with pieces left out is laid and how long they are together, on its arrow
/// side (or its only one) and on the other, as `notices` tell it. `None` where nothing was left out.
pub(crate) fn pieces_laid(notices: &[WeldNotice]) -> Option<[(usize, f64); 2]> {
    let side = |other: bool| {
        notices.iter().find_map(|n| match n {
            WeldNotice::Pieces { laid, .. } if !laid.is_empty() && second(n) == Some(other) => {
                Some((laid.len(), laid.iter().map(|[a, b]| b - a).sum::<f64>()))
            }
            _ => None,
        })
    };
    let told = [side(false), side(true)];
    // (the arrow side not built: the other one is the weld's only side)
    if notices.iter().any(crate::weld_build::other_side::arrow_lost) {
        return told[1].or(told[0]).map(|only| [only; 2]);
    }
    // (a side that leaves none out, laid by itself, is its whole path)
    let paths = side_paths(notices);
    let whole = |k: usize| paths.get(k).map(|&length| (1, length));
    match told {
        [None, None] => None,
        [Some(arrow), other] => Some([arrow, other.or_else(|| whole(1)).unwrap_or(arrow)]),
        [None, Some(other)] => Some([whole(0).unwrap_or(other), other]),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::weld_motion_tests::block;

    /// Round a post of 40 x 40, a path of 160, its front left out and a hole that takes 10 of the right side: 20 + 10 of that
    /// side, the back's 40 and the left's 40, 110 in 2 lengths, wherever the path starts. Another path of 100 with a hole of
    /// 20 has 80 in 2, whatever a third one, left out whole, is long: no length is asked of it.
    #[test]
    fn beads_that_stop_at_a_hole_are_read_round_a_closed_path_too_w33() {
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
