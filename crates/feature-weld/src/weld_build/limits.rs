//! A weld's From and To limits (#24180 W32, [`WeldLimits`]) measured along its path at every build: the
//! numbers are its From/To ([`WeldSettings::extent`]), which every builder lays as if they were typed.
//!
//! The path is the one its builder tells a From/To is laid along, from the end it starts at, so a limit
//! and a typed number are measured from the same place whatever the joint. That is one build more of
//! the whole weld; an open editor keeps most of it ([`super::lengths`]). Of a weld on both sides each
//! side's path is measured: round a corner the outer one is longer than the inner one.

use cad_geom::places::{Along, meetings, nearest_place, plane_crossings, point_at};
use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, Members, point_closest};

use super::lengths::{self, ALONG};
use super::{
    BuiltWeld, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, halves, one_by_one, other_side, other_side_inside, run_length, starting_at,
};
use crate::symbol_drawing::MAX_DIMENSION_MM;
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_limits::{LimitAt, LimitNow, WeldLimit, WeldLimits};

const NEVER: WeldBuildRefusal =
    WeldBuildRefusal::Picks("the From or To limit runs beside the weld's path and never meets it: pick one across the path");
const NOTHING_LEFT: WeldBuildRefusal =
    WeldBuildRefusal::Picks("nothing is left to weld between the From and To limits: pick others, or make their offsets smaller");
const TOO_FAR: WeldBuildRefusal =
    WeldBuildRefusal::Picks("the From or To limit lies more than 100000 mm along the weld's path: pick one nearer its start");
const NOT_READ: WeldBuildRefusal = WeldBuildRefusal::Picks("the plane of the From or To limit is not there: pick another");
const BEHIND_AS_LONG: &str =
    "The From and To picks could not be measured on the other side: its weld starts as far along and is as long as this side's.";
const ARROW_AS_LONG: &str = "The From and To picks could not be measured on the arrow side, whose weld does not fit all along its joint: it starts \
     as far along and is as long as the other side's.";

/// The floating weld `settings`, which `build` lays along its sketch, between its limits among `parts`.
///
/// # Errors
/// `build`'s, and [`WeldBuildRefusal::Picks`] where its limits leave nothing to weld.
pub fn floating_between_limits(
    settings: &WeldSettings,
    parts: &[(&str, &Body)],
    build: impl Fn(&WeldSettings) -> Result<BuiltWeld>,
) -> Result<BuiltWeld> {
    let Some(limits) = &settings.limits else { return build(settings) };
    laid(settings, limits, parts, |s| Ok((build(s)?, None))).map(|(built, _)| built)
}

/// The weld `settings`, which runs between `limits`, as `build` lays it with a From/To: its bodies and the
/// start it chose afresh.
pub(super) fn laid(
    settings: &WeldSettings,
    limits: &WeldLimits,
    parts: &[(&str, &Body)],
    build: impl Fn(&WeldSettings) -> Result<(BuiltWeld, Option<WeldPick>)>,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let bare = WeldSettings { limits: None, ..settings.clone() };
    // a limit is gone: the weld stays as last measured (AlexanderMech, 21 Dec)
    let lost = |(to, limit): (bool, &Option<WeldLimit>)| match limit.as_ref()?.now.as_ref()? {
        LimitNow::Lost(why) => Some(WeldNotice::LimitLost { to, why: why.clone() }),
        _ => None,
    };
    let lost: Vec<WeldNotice> = [(false, &limits.from), (true, &limits.to)].into_iter().filter_map(lost).collect();
    if !lost.is_empty() {
        let last = limits.last.or(bare.extent.map(|extent| [extent; 2]));
        let (mut built, start) = build(&laid_at(bare, last))?;
        built.notices.extend(last.map(|[extent, other]| WeldNotice::Limited { extent, other }));
        built.notices.extend(lost);
        return Ok((built, start));
    }
    let (arrow, behind) = sides_whole(&bare, parts);
    let last = bare.extent;
    let along_all = |side: &WeldSettings| read_along(side, last, parts, &build);
    // (where only the arrow side does not fit its joint the other one is laid all the same, and measured in its place: W560)
    let (read, start, behind, by_behind) = match (along_all(&arrow), behind) {
        (Err(why), Some(far)) if other_side::does_not_fit(&why) => {
            let (read, start) = along_all(&far).map_err(|_| why)?;
            (read, start, None, true)
        }
        (read, behind) => {
            let (read, start) = read?;
            (read, start, behind, false)
        }
    };
    let Some(path) = one_course(&read.notices) else {
        if let Some((extent, past_end)) = alike_on_each(limits, if by_behind { behind_of(&bare, parts) } else { arrow }, parts, &read, last) {
            let (mut built, chosen) = build(&laid_at(starting_at(&bare, start.as_ref()), Some([extent; 2])))?;
            built.notices.push(WeldNotice::Limited { extent, other: extent });
            if let Some(length) = past_end.filter(|_| !built.notices.iter().any(|n| matches!(n, WeldNotice::ExtentPastEnd { .. }))) {
                built.notices.push(WeldNotice::ExtentPastEnd { length });
            }
            return Ok((built, chosen.or(start)));
        }
        // (each run as many as its joints: one that turns a corner is no joint by itself)
        let runs = read.notices.iter().find_map(|n| if let WeldNotice::JointPaths { lengths, .. } = n { Some(lengths.len()) } else { None });
        let build: &dyn Fn(&WeldSettings) -> Result<(BuiltWeld, Option<WeldPick>)> = &build;
        let one_run = |one: &WeldSettings| laid(one, limits, parts, build);
        if let Some(each) = runs.and_then(|runs| one_by_one::between_limits(&bare, parts, runs, &one_run)) {
            return Ok(each);
        }
        let (mut built, start) = build(&WeldSettings { extent: None, ..bare })?;
        built.notices.push(WeldNotice::LimitsNotLaid);
        return Ok((built, start));
    };
    let (extent, past_end) = between(limits, bare.extent, parts, &path)?;
    // (both sides are measured from the arrow side's start, as they are laid)
    let far = behind.map(|far| along_all(&starting_at(&far, start.as_ref())).ok().and_then(|(far, _)| one_course(&far.notices)));
    // (along a straight joint both sides end where the limits do)
    let bent = path.len() > 2;
    let (other, untold) = match far {
        None => (extent, (by_behind && bent).then_some(ARROW_AS_LONG)),
        // (the arrow side's own path read back is no other side)
        Some(Some(far)) if lies_along(&far, &path) => (extent, None),
        Some(Some(far)) => behind_between(limits, bare.extent, parts, &far, &path).map_or((extent, Some(BEHIND_AS_LONG)), |own| (own, None)),
        Some(None) => (extent, bent.then_some(BEHIND_AS_LONG)),
    };
    let (mut built, chosen) = build(&laid_at(starting_at(&bare, start.as_ref()), Some([extent, other])))?;
    built.notices.push(WeldNotice::Limited { extent, other });
    // (a side that is not laid at all is told so)
    if let Some(words) = untold.filter(|_| !built.notices.iter().any(|n| other_side::lost(n) || other_side::arrow_lost(n))) {
        built.notices.push(WeldNotice::Curved(words.to_owned()));
    }
    if let Some(length) = past_end.filter(|_| !built.notices.iter().any(|n| matches!(n, WeldNotice::ExtentPastEnd { .. }))) {
        built.notices.push(WeldNotice::ExtentPastEnd { length });
    }
    Ok((built, chosen.or(start)))
}

/// At how many places along a joint a short length of a weld is tried that does not fit all of it, and how long it is (mm).
const TRIED: u32 = 12;
const TRIED_LENGTH: f64 = 5.0;

/// The weld `whole`, asked to run along all of its path, for the path its builder tells. Where it does not fit all of the
/// joint (a gap that opens past the standard's limit, a section that changes), a short length of it that does: a builder tells
/// the whole path for that too. `last`: the From/To it had, tried first.
///
/// # Errors
/// `build`'s for `whole`.
fn read_along(
    whole: &WeldSettings,
    last: Option<[f64; 2]>,
    parts: &[(&str, &Body)],
    build: &impl Fn(&WeldSettings) -> Result<(BuiltWeld, Option<WeldPick>)>,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    use crate::weld_groove::GrooveRefusal::SectionChanges;
    let why = match build(whole) {
        Err(why) if other_side::does_not_fit(&why) || matches!(why, WeldBuildRefusal::Groove(SectionChanges { .. })) => why,
        built => return built,
    };
    // (a straight joint is no longer than the longest part is across)
    let across = |body: &Body| body.exact_bounds().map_or(0.0, |b| run_length([arr(b.min), arr(b.max)]));
    let reach = parts.iter().map(|(_, body)| across(body)).fold(0.0, f64::max);
    let places = (0..TRIED).map(|k| [reach * (f64::from(k) + 0.5) / f64::from(TRIED), TRIED_LENGTH]);
    last.into_iter()
        .chain(places)
        .filter_map(|extent| build(&WeldSettings { extent: Some(extent), ..whole.clone() }).ok())
        .find(|(read, _)| one_course(&read.notices).is_some())
        .ok_or(why)
}

/// The From/To the weld `s` was laid with: the one its limits measured, as `notices` tell it, else its own.
pub fn laid_extent(s: &WeldSettings, notices: &[WeldNotice]) -> Option<[f64; 2]> {
    if notices.contains(&WeldNotice::LimitsNotLaid) {
        return None;
    }
    measured(notices).or(s.extent)
}

/// The From/To a weld's limits measured, as its builder told it in `notices`: the arrow side's.
pub fn measured(notices: &[WeldNotice]) -> Option<[f64; 2]> {
    sides_measured(notices).map(|[arrow, _]| arrow)
}

/// [`measured`], and the other side's: the same one where it has none of its own.
pub fn sides_measured(notices: &[WeldNotice]) -> Option<[[f64; 2]; 2]> {
    notices.iter().find_map(|n| if let WeldNotice::Limited { extent, other } = n { Some([*extent, *other]) } else { None })
}

/// The other side's From/To where its limits measured another one there than on the arrow side.
pub(crate) fn behind_measured(notices: &[WeldNotice]) -> Option<[f64; 2]> {
    own_behind(sides_measured(notices)?)
}

fn own_behind([arrow, other]: [[f64; 2]; 2]) -> Option<[f64; 2]> {
    arrow.iter().zip(other).any(|(a, b)| (a - b).abs() > TOUCH).then_some(other)
}

/// The weld `s` as it is saved once it is laid: with what its limits measured, told in `notices`, and the
/// number typed at an end without one as it was typed.
pub fn keep_laid(s: &mut WeldSettings, notices: &[WeldNotice]) {
    if notices.contains(&WeldNotice::LimitsNotLaid) {
        // (built whole: only a length typed is still one)
        s.extent = s.extent.filter(|_| s.limits.as_ref().is_some_and(|limits| limits.to.is_none() && !limits.to_end));
    }
    s.keep_measured(sides_measured(notices));
    if let Some(limits) = &mut s.limits {
        limits.last = None;
    }
}

/// `s` with the From/To `sides` of its arrow side and its other side, both as measured ([`turned_behind`] turns none).
fn laid_at(s: WeldSettings, sides: Option<[[f64; 2]; 2]>) -> WeldSettings {
    WeldSettings { extent: sides.map(|[arrow, _]| arrow), other_extent: sides.map(|[_, other]| other), ..s }
}

/// The weld `s` with a From/To of its own for the other side where one typed for both, laid as `near` and `far` tell, put the
/// two beads on other parts of a ring: the edges of that side run round the other way ([`runs_back`]). `None` elsewhere, and
/// where the two sides are measured already.
/// shortcut: not intermittent lengths, whose gaps would have to be turned as well; when they are asked to stand behind each other.
pub(super) fn turned_behind(s: &WeldSettings, near: &[WeldNotice], far: &[WeldNotice]) -> Option<WeldSettings> {
    let extent = s.extent.filter(|_| s.other_extent.is_none() && s.spans.is_none())?;
    let (near, far) = (one_course(near)?, one_course(far)?);
    let length = far.last()?.0;
    runs_back(&far, &near).then(|| WeldSettings { other_extent: Some(turned_back(extent, length)), ..s.clone() })
}

/// The From/To `[start, run]` measured round a closed path `length` long, for the same path read the other way round.
fn turned_back([start, run]: [f64; 2], length: f64) -> [f64; 2] {
    let start = (length - start - run.min(length)).rem_euclid(length);
    [if length - start <= TOUCH { 0.0 } else { start }, run]
}

/// The weld `s` with a From/To over all of its path, which its builder then tells: of a weld on both
/// sides the arrow side, and the other side where its bead is one of its own.
fn sides_whole(s: &WeldSettings, parts: &[(&str, &Body)]) -> (WeldSettings, Option<WeldSettings>) {
    let whole =
        |one: WeldSettings| WeldSettings { extent: Some([0.0, MAX_DIMENSION_MM]), spans: None, staggered: false, sections: Vec::new(), ..one };
    if let Some((arrow, other)) = halves(s, parts) {
        let along = matches!(other.weld_type.as_str(), "fillet" | "butt" | "edge" | "seam");
        return (whole(arrow), along.then(|| whole(other)));
    }
    if s.weld_type != "fillet" || !s.both_sides {
        return (whole(s.clone()), None);
    }
    let side = |name: &str| whole(WeldSettings { both_sides: false, side: name.to_owned(), ..s.clone() });
    // (all around, the one bead is on both sides, but for a tube's or a box section's, which has a ring inside)
    let own = !s.all_around || other_side_inside(&side("arrow"), parts);
    (side("arrow"), own.then(|| side("other")))
}

/// Whether the path `far` is the path `near` again, read at its middle.
fn lies_along(far: &[Along], near: &[Along]) -> bool {
    let middle = far.last().and_then(|end| point_at(far, 0.5 * end.0));
    let off = middle.and_then(|p| Some(run_length([p, point_at(near, nearest_place(near, p)?)?])));
    off.is_some_and(|off| off <= ALONG)
}

/// The other side of the weld `s` over all of its path; `s` itself where it has none.
fn behind_of(s: &WeldSettings, parts: &[(&str, &Body)]) -> WeldSettings {
    let (arrow, behind) = sides_whole(s, parts);
    behind.unwrap_or(arrow)
}

/// The From/To between `limits` where it is the same on every run of the weld `side`, laid whole as `read` on several straight
/// ones apart (two ribs as long as each other, between the same two planes), with what [`between`] tells: a builder lays the one
/// From/To along each. `None` where the runs differ ([`one_by_one::between_limits`]), or one of them bends.
fn alike_on_each(
    limits: &WeldLimits,
    side: WeldSettings,
    parts: &[(&str, &Body)],
    read: &BuiltWeld,
    typed: Option<[f64; 2]>,
) -> Option<([f64; 2], Option<f64>)> {
    let first = read.notices.iter().find_map(|n| if let WeldNotice::PathRun { ends } = n { Some(ends[0]) } else { None })?;
    let mut each = lengths::straight_runs(&side, parts, read, first)?.into_iter().map(|run| between(limits, typed, parts, &run).ok());
    let one = each.next()??;
    each.all(|other| other.is_some_and(|(extent, _)| extent.iter().zip(one.0).all(|(a, b)| (a - b).abs() <= TOUCH))).then_some(one)
}

/// The one path a From/To is laid along, from where it starts, as `notices` tell it. `None` for
/// several: the same limit may be at another number on each ([`alike_on_each`]).
fn one_course(notices: &[WeldNotice]) -> Option<Vec<Along>> {
    let course = |n: &WeldNotice| match n {
        WeldNotice::PathRun { ends } => Some(vec![(0.0, ends[0]), (run_length(*ends), ends[1])]),
        WeldNotice::PathCourse { points } => Some(points.clone()),
        _ => None,
    };
    let several = notices.iter().filter(|n| matches!(n, WeldNotice::PathLength { .. })).count() > 1;
    if several || notices.iter().any(|n| matches!(n, WeldNotice::JointPaths { .. })) {
        return None;
    }
    let mut courses = notices.iter().filter_map(course);
    let first = courses.next().filter(|path| path.len() > 1)?;
    courses.all(|other| other == first).then_some(first)
}

/// The From/To between `limits` along `path`, `typed` its number at an end without one; with how
/// long the path is where a limit lies past an end of it and the weld stops there.
///
/// On an open path the limits are taken in either order; round a closed one the weld runs on from
/// From to To, the way the path runs.
fn between(limits: &WeldLimits, typed: Option<[f64; 2]>, parts: &[(&str, &Body)], path: &[Along]) -> Result<([f64; 2], Option<f64>)> {
    between_beside(limits, typed, parts, path, None)
}

/// [`between`], where `path` meets a limit more than once at the place nearest to where the arrow side's path `near` meets it.
fn between_beside(
    limits: &WeldLimits,
    typed: Option<[f64; 2]>,
    parts: &[(&str, &Body)],
    path: &[Along],
    near: Option<&[Along]>,
) -> Result<([f64; 2], Option<f64>)> {
    let (Some(&(_, first)), Some(&(length, last))) = (path.first(), path.last()) else { return Err(NEVER) };
    let closed = run_length([first, last]) <= TOUCH;
    let at = |limit: &Option<WeldLimit>| -> Result<Option<(f64, f64)>> {
        let beside = |l: &WeldLimit| near.and_then(|near| point_at(near, place(l, parts, near, closes(near), None).ok()?));
        limit.as_ref().map(|l| Ok((place(l, parts, path, closed, beside(l))?, l.offset))).transpose()
    };
    let [start, asked] = typed.unwrap_or([0.0, length]);
    let (from, to) = (at(&limits.from)?, at(&limits.to)?);
    if closed {
        // (from a limit round to itself: all the way)
        let round = |by: f64| if by.rem_euclid(length) <= TOUCH { length } else { by.rem_euclid(length) };
        let (from, left) = from.unwrap_or((start, 0.0));
        let run = match to {
            Some((to, gap)) => round(to - from) - left - gap,
            None if limits.to_end => length - left,
            None => asked,
        };
        if run <= TOUCH {
            return Err(NOTHING_LEFT);
        }
        let start = (from + left).rem_euclid(length);
        // (at the path's start, whichever side of it rounding put it)
        return Ok((saveable([if length - start <= TOUCH { 0.0 } else { start }, run.min(length)])?, None));
    }
    let [low, high] = match (from, to) {
        (Some((a, gap)), Some((b, other))) if a <= b => [a + gap, b - other],
        (Some((b, gap)), Some((a, other))) => [a + other, b - gap],
        (Some((a, gap)), None) => [a + gap, if limits.to_end { length } else { a + gap + asked }],
        (None, Some((b, gap))) => [start, b - gap],
        (None, None) => [start, start + asked],
    };
    let (from, to) = (low.max(0.0), high.min(length));
    if to - from <= TOUCH {
        return Err(NOTHING_LEFT);
    }
    Ok((saveable([from, to - from])?, (low < -TOUCH || high > length + TOUCH).then_some(length)))
}

/// [`between`] along the other side's path `far`: round the same part of a ring as on the arrow side's `path`, though its edges
/// may run round the other way (the bore of a section extruded from a sketch).
fn behind_between(limits: &WeldLimits, typed: Option<[f64; 2]>, parts: &[(&str, &Body)], far: &[Along], path: &[Along]) -> Result<[f64; 2]> {
    let length = far.last().map_or(0.0, |end| end.0);
    if !runs_back(far, path) {
        return between_beside(limits, typed, parts, far, Some(path)).map(|(extent, _)| extent);
    }
    let turned: Vec<Along> = far.iter().rev().map(|&(s, p)| (length - s, p)).collect();
    let (extent, _) = between_beside(limits, typed, parts, &turned, Some(path))?;
    saveable(turned_back(extent, length))
}

/// `extent` as measured, where a design can keep it: past the longest From/To a weld may have ([`WeldSettings::validate`]) its
/// file would not open again.
fn saveable(extent: [f64; 2]) -> Result<[f64; 2]> {
    if extent.iter().all(|mm| *mm <= MAX_DIMENSION_MM) { Ok(extent) } else { Err(TOO_FAR) }
}

/// Whether `path` ends where it starts.
fn closes(path: &[Along]) -> bool {
    matches!((path.first(), path.last()), (Some(a), Some(b)) if run_length([a.1, b.1]) <= TOUCH)
}

/// Whether the closed path `far` runs round the other way than the closed path `path`: the places on it nearest to three
/// points of `path`, a third of it apart, go round it backwards.
fn runs_back(far: &[Along], path: &[Along]) -> bool {
    if !closes(far) || !closes(path) {
        return false;
    }
    let long = path.last().map_or(0.0, |end| end.0);
    let at = |sixths: f64| nearest_place(far, point_at(path, long * sixths / 6.0)?);
    let (Some(a), Some(b), Some(c)) = (at(1.0), at(3.0), at(5.0)) else { return false };
    [(a, b), (b, c), (c, a)].iter().filter(|(one, next)| next < one).count() == 2
}

/// How far along `path` the `limit` is: below 0 or past the path's length where it lies past an end of
/// it, straight on. Where the path meets it more than once, the place nearest the click, a plane's
/// the first after the path's start; the place nearest `beside`, where that is given.
fn place(limit: &WeldLimit, parts: &[(&str, &Body)], path: &[Along], closed: bool, beside: Option<[f64; 3]>) -> Result<f64> {
    let click = match (&limit.now, &limit.at) {
        (_, LimitAt::Vertex { point, .. }) => return nearest_place(path, *point).ok_or(NEVER),
        (_, LimitAt::Face(pick)) => beside.or(pick.face),
        _ => beside,
    };
    let found = match (&limit.now, &limit.at) {
        (Some(LimitNow::Plane { point, normal }), _) => plane_crossings(path, *point, *normal, !closed),
        (_, LimitAt::Face(pick)) => {
            let name = pick.body.as_deref().unwrap_or_default();
            let (_, body) = parts.iter().find(|(part, _)| *part == name).ok_or_else(|| WeldBuildRefusal::PartMissing(name.to_owned()))?;
            let face = pick.index.filter(|&face| face < body.face_count()).ok_or(NEVER)?;
            match body.planar_face(face) {
                Some(plane) => plane_crossings(path, arr(plane.origin), arr(plane.normal()), !closed),
                None => meets_face(body, face, path, closed)?,
            }
        }
        _ => return Err(NOT_READ),
    };
    let length = path.last().map_or(0.0, |p| p.0);
    // (on the path first, then the one past its end by the least)
    let past = |s: f64| if closed { 0.0 } else { (-s).max(s - length).max(0.0) };
    let off = |s: f64| match (click, point_at(path, s)) {
        (Some(click), Some(at)) => run_length([click, at]),
        _ => s,
    };
    let nearer = |a: &f64, b: &f64| {
        let [x, y] = [*a, *b].map(|s| if past(s) <= TOUCH { 0.0 } else { past(s) });
        x.total_cmp(&y).then(off(*a).total_cmp(&off(*b)))
    };
    found.into_iter().min_by(nearer).ok_or(NEVER)
}

/// Where along `path`, run on straight past the ends of an open one, it meets the curved face `face` of
/// `body`.
fn meets_face(body: &Body, face: usize, path: &[Along], closed: bool) -> Result<Vec<f64>> {
    let (Some(&(_, first)), Some(&(length, last))) = (path.first(), path.last()) else { return Err(NEVER) };
    let on = [face];
    let distance = |s: f64| Some(point_closest(Vec3::from(point_at(path, s)?), body, Members::Faces(&on)).ok()??.distance);
    // far enough on to pass the whole part
    let bounds = body.exact_bounds()?;
    let across = run_length([arr(bounds.min), arr(bounds.max)]);
    let reach = |end: [f64; 3]| if closed { 0.0 } else { run_length([end, arr(bounds.min)]) + across };
    meetings([-reach(first), length + reach(last)], TOUCH, distance).ok_or(NEVER)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A limit at the corner `point`, `offset` left at it.
    fn at(point: [f64; 3], offset: f64) -> Option<WeldLimit> {
        Some(WeldLimit { at: LimitAt::Vertex { point, body: "Rib".into(), name: "F3:+x|F3:+y|F3:+z".into() }, offset, now: None })
    }

    /// A limit at the plane x = `x`.
    fn plane(x: f64, normal: [f64; 3]) -> Option<WeldLimit> {
        let now = Some(LimitNow::Plane { point: [x, 5.0, 5.0], normal });
        Some(WeldLimit { at: LimitAt::Origin("YZ".into()), offset: 0.0, now })
    }

    fn close(got: Result<([f64; 2], Option<f64>)>, want: [f64; 2], past: bool) {
        let (extent, past_end) = got.unwrap();
        let same = extent.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9);
        assert!(same && past_end.is_some() == past, "{extent:?} {past_end:?}, not {want:?}");
    }

    /// Along x from 0 to 100, limits at 30 and 70: the weld lies between them whichever is From, each
    /// offset at its own; one alone runs to the end, or as long as typed, or from the start typed. A plane
    /// at 130 is past the end: the weld ends at 100, told; from there nothing is left. One the path runs
    /// beside is never met.
    /// A From/To a design cannot keep is refused where it is measured: saved, its file would not open again.
    #[test]
    fn a_limit_past_the_longest_from_to_is_refused() {
        let straight = |long: f64| vec![(0.0, [0.0; 3]), (long, [long, 0.0, 0.0])];
        let whole = |long: f64| between(&WeldLimits { from: None, to: None, to_end: true, last: None }, None, &[], &straight(long));
        assert_eq!(whole(90_000.0).unwrap().0, [0.0, 90_000.0]);
        assert!(whole(110_000.0).unwrap_err().to_string().contains("100000 mm"));
    }

    #[test]
    fn a_weld_lies_between_its_limits_on_an_open_path() {
        let path = [(0.0, [0.0; 3]), (100.0, [100.0, 0.0, 0.0])];
        let (low, high) = ([30.0, 4.0, 0.0], [70.0, 0.0, 9.0]);
        let run = |from, to, to_end, typed| between(&WeldLimits { from, to, to_end, last: None }, typed, &[], &path);
        close(run(at(low, 0.0), at(high, 10.0), false, None), [30.0, 30.0], false);
        close(run(at(high, 5.0), at(low, 0.0), false, None), [30.0, 35.0], false);
        close(run(at(low, -4.0), None, true, Some([1.0, 2.0])), [26.0, 74.0], false);
        close(run(at(low, 0.0), None, false, Some([1.0, 20.0])), [30.0, 20.0], false);
        close(run(None, at(high, 0.0), false, Some([10.0, 5.0])), [10.0, 60.0], false);
        let across = [1.0, 0.0, 0.0];
        close(run(at(low, 0.0), plane(130.0, across), false, None), [30.0, 70.0], true);
        assert_eq!(run(plane(130.0, across), None, true, None), Err(NOTHING_LEFT));
        assert_eq!(run(at(low, 0.0), at(low, 0.0), false, None), Err(NOTHING_LEFT));
        assert_eq!(run(at(low, 0.0), plane(0.0, [0.0, 1.0, 0.0]), false, None), Err(NEVER));
    }

    /// Round a square 25 a side, limits at 10 and 70 along it: From to To the way the path runs is 60 long, the
    /// other two about 40, over the start. From alone goes all the way round, less what is left at it.
    #[test]
    fn round_a_closed_path_the_weld_runs_on_from_from_to_to() {
        let corners = [[0.0; 3], [25.0, 0.0, 0.0], [25.0, 25.0, 0.0], [0.0, 25.0, 0.0], [0.0; 3]];
        let path: Vec<Along> = (0..).map(|k| 25.0 * f64::from(k)).zip(corners).collect();
        let (one, two) = ([10.0, 0.0, 0.0], [5.0, 25.0, 0.0]);
        let run = |from, to, to_end| between(&WeldLimits { from, to, to_end, last: None }, None, &[], &path);
        close(run(at(one, 0.0), at(two, 0.0), false), [10.0, 60.0], false);
        close(run(at(two, 0.0), at(one, 0.0), false), [70.0, 40.0], false);
        close(run(at(one, 4.0), None, true), [14.0, 96.0], false);
    }

    /// Rings of radius 20 and 17 in 144 chords, From the plane y = 0 and To x = 0: outside from 0 a quarter of 125.65, 31.41. The
    /// inner ring starts 0.01 rad past that plane, so the first crossing after its start is on the far side; it runs from just
    /// before its start, 17 x 0.01 = 0.17, a quarter of 106.81, 26.70. Read the other way round, that is from 80.27 on.
    #[test]
    fn both_rings_meet_a_plane_on_the_same_side_w32() {
        use cad_geom::det::DetMath as _;
        let ring = |radius: f64, from: f64, way: f64| -> Vec<Along> {
            let long = 2.0 * radius * (std::f64::consts::PI / 144.0).det_sin();
            let at = |k: u32| (from + way * std::f64::consts::TAU * f64::from(k % 144) / 144.0).det_sin_cos();
            (0..=144).map(|k| (f64::from(k) * long, [radius * at(k).1, radius * at(k).0, 0.0])).collect()
        };
        let through = |normal: [f64; 3]| {
            let now = Some(LimitNow::Plane { point: [0.0; 3], normal });
            Some(WeldLimit { at: LimitAt::Origin("XZ".into()), offset: 0.0, now })
        };
        let limits = WeldLimits { from: through([0.0, 1.0, 0.0]), to: through([1.0, 0.0, 0.0]), ..WeldLimits::default() };
        let outside = ring(20.0, 0.0, 1.0);
        let near = |got: [f64; 2], want: [f64; 2]| assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01), "{got:?}, not {want:?}");
        near(between(&limits, None, &[], &outside).unwrap().0, [0.0, 31.41]);
        near(behind_between(&limits, None, &[], &ring(17.0, 0.01, 1.0), &outside).unwrap(), [106.635, 26.70]);
        near(behind_between(&limits, None, &[], &ring(17.0, 0.01, -1.0), &outside).unwrap(), [80.27, 26.70]);
    }

    /// A post of radius 10 stands on the path's plane, 6 beside it at x 50: the path meets its wall at 50 -+ 8
    /// (6, 8, 10), and the click tells which. At x 130 it is met past the end, at 122.
    #[test]
    fn a_curved_face_limits_where_the_path_meets_it() {
        let path = [(0.0, [0.0; 3]), (100.0, [100.0, 0.0, 0.0])];
        for (x, click, want) in [(50.0, [40.1, 5.0, 20.0], 42.0), (50.0, [59.9, 5.0, 20.0], 58.0), (130.0, [120.0, 6.0, 20.0], 122.0)] {
            let post = solidcraft_kernel::cylinder([x, 6.0, 0.0].into(), [0.0, 0.0, 1.0].into(), 10.0, 40.0).unwrap();
            let wall = (0..post.face_count()).find(|&f| post.planar_face(f).is_none()).unwrap();
            let pick = WeldPick {
                point: None,
                edge: None,
                face: Some(click),
                body: Some("Post".into()),
                index: Some(wall),
                name: None,
                from_edges: None,
                source: None,
            };
            let limit = WeldLimit { at: LimitAt::Face(Box::new(pick)), offset: 0.0, now: None };
            let met = place(&limit, &[("Post", &post)], &path, false, None).unwrap();
            assert!((met - want).abs() < 1e-4, "{met}, not {want}");
        }
    }
}
