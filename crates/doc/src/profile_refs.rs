//! Exact profile references through analytic offset topology transitions.
use solidcraft_geom::prelude::*;
use std::collections::BTreeSet;

use crate::{CurveSide, DocError, ProfileSel, Result, SidedCurve, SolvedSketch, WholeProfileBoundary};

const MAX_SELECTIONS: usize = 128;
/// An exact model profile may have many independent spline-drawn holes (#18759). Its
/// curve count and per-boundary sizes are still bounded below. A design is read with the same
/// limit (`format_stream.rs`), so what a pick accepts opens again.
pub(crate) const MAX_MODEL_WHOLE_HOLES: usize = 1024;
/// Drawing fills retain their separate 128-hole policy until their own limits are reviewed.
pub(crate) const WHOLE_MAX_HOLES: usize = 128;
pub(crate) const WHOLE_MAX_BOUNDARY_CURVES: usize = 512;
pub(crate) const WHOLE_MAX_TOTAL_CURVES: usize = 20_000;
pub(crate) const WHOLE_MAX_ID_BYTES: usize = 512;

/// The most curves one loop of a whole-source profile reference names: as many as a sketch read
/// from a design may hold, so the outline of a long line of script text or its offset can be
/// picked (it used to stop at 512).
pub(crate) const MAX_WHOLE_LOOP_CURVES: usize = solidcraft_sketch::limits::CEILING_POINTS;
/// The most curves all loops of one whole-source reference name together: a curve bounds at
/// most the regions on its two sides, so twice what one sketch holds.
pub(crate) const MAX_WHOLE_CURVES: usize = 2 * solidcraft_sketch::limits::CEILING_POINTS;

/// What a whole-source profile pick past [`MAX_WHOLE_LOOP_CURVES`] or [`MAX_WHOLE_CURVES`]
/// says. The interface translates it by this exact text.
pub const WHOLE_PROFILE_TOO_MANY_CURVES: &str =
    "the picked profiles have too many curves to keep track of; pick fewer profiles at once, or draw their outlines with fewer curves";

fn whole_boundary(profile: &solidcraft_sketch::Profile) -> Option<WholeProfileBoundary> {
    let (outer, holes) = profile.whole_curve_boundaries()?;
    Some(WholeProfileBoundary { outer, holes })
}

pub(crate) fn validate_whole(profiles: &[WholeProfileBoundary]) -> Result<()> {
    if profiles.is_empty() || profiles.len() > MAX_SELECTIONS {
        return Err(DocError::Invalid("whole-source profile selection needs bounded unique profiles".into()));
    }
    let mut total = 0usize;
    let mut identities = BTreeSet::new();
    for profile in profiles {
        if profile.holes.len() > MAX_MODEL_WHOLE_HOLES {
            return Err(DocError::Invalid(format!("whole-source profile exceeds {MAX_MODEL_WHOLE_HOLES} holes")));
        }
        if !identities.insert((&profile.outer, &profile.holes)) {
            return Err(DocError::Invalid("whole-source profile has a duplicate identity".into()));
        }
        // Holes may share a curve: a curve that splits an island bounds two of its regions, and
        // both are holes of the profile around the island (#17613). No hole shares the outer's.
        let mut outer = BTreeSet::new();
        for (hole, boundary) in std::iter::once(&profile.outer).chain(&profile.holes).enumerate() {
            total = total.saturating_add(boundary.len());
            if boundary.is_empty() {
                return Err(DocError::Invalid("whole-source boundary needs canonical disjoint curve identities".into()));
            }
            if boundary.len() > MAX_WHOLE_LOOP_CURVES || total > MAX_WHOLE_CURVES {
                return Err(DocError::Invalid(WHOLE_PROFILE_TOO_MANY_CURVES.into()));
            }
            let mut previous = None;
            for curve in boundary {
                if curve.is_empty()
                    || curve.len() > WHOLE_MAX_ID_BYTES
                    || curve.chars().any(char::is_control)
                    || previous.is_some_and(|previous| previous >= curve)
                    || if hole == 0 { !outer.insert(curve) } else { outer.contains(curve) }
                {
                    return Err(DocError::Invalid("whole-source boundary needs canonical disjoint curve identities".into()));
                }
                previous = Some(curve);
            }
        }
        if profile.holes.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(DocError::Invalid("whole-source holes need canonical unique identities".into()));
        }
    }
    Ok(())
}

fn whole_profile_indices(ss: &SolvedSketch, profiles: &[WholeProfileBoundary]) -> Result<Vec<usize>> {
    whole_profile_indices_in(&ss.profiles, &ss.name, profiles)
}

/// Exact complete-boundary matching shared by model profiles and sheet fills.
/// The caller must refuse an incomplete profile search before asking for picks.
pub(crate) fn whole_profile_indices_in(solved: &[solidcraft_sketch::Profile], name: &str, profiles: &[WholeProfileBoundary]) -> Result<Vec<usize>> {
    validate_whole(profiles)?;
    let current = solved.iter().map(whole_boundary).collect::<Vec<_>>();
    profiles
        .iter()
        .map(|identity| {
            let mut matches = current.iter().enumerate().filter(|(_, candidate)| candidate.as_ref() == Some(identity));
            let (index, _) = matches.next().ok_or_else(|| DocError::Unknown(format!("complete source profile in {name}")))?;
            if matches.next().is_some() {
                return Err(DocError::Invalid(format!("ambiguous complete source profile in {name}")));
            }
            Ok(index)
        })
        .collect()
}

fn same_ids(a: &[String], b: &[String]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let (mut a, mut b) = (a.iter().collect::<Vec<_>>(), b.iter().collect::<Vec<_>>());
    a.sort();
    b.sort();
    a == b
}

/// A migrated whole projection names its source's entire single loop, independently of the
/// number and kinds of curves used to represent it. Complete graph coverage certifies the
/// regenerated region; a cut loop, holes or multiple loops cannot stand for the saved outline.
/// No mesh, nearest region or shared-identifier score participates in this resolution.
fn projected_boundary(ss: &SolvedSketch, curves: &[String]) -> Option<Result<usize>> {
    use solidcraft_sketch::{CurvePick, LinkKind, LinkSource};

    let mut links = ss.sketch.links.iter().filter(|link| !link.profile_boundary.is_empty() && same_ids(curves, &link.profile_boundary));
    let link = links.next()?;
    let missing = || crate::curve_pick_error(CurvePick::Missing, curves, &ss.name);
    if links.next().is_some() || link.lost || link.kind != LinkKind::Project || !matches!(link.source, LinkSource::Body { .. }) {
        return Some(Err(missing()));
    }
    let output: Vec<String> =
        ss.sketch.curves.iter().filter(|curve| curve.link.as_deref() == Some(link.id.as_str())).map(|curve| curve.id.clone()).collect();
    if output.is_empty() || output.len() > solidcraft_sketch::MAX_LINK_ENTITIES {
        return Some(Err(missing()));
    }
    // Cached profiles do not serialize their complete-coverage certificates. Re-find them
    // from the exact sketch curves, and refuse an incomplete search rather than guessing.
    let search = solidcraft_sketch::find_profiles_checked(&ss.sketch);
    if search.incomplete {
        return Some(Err(missing()));
    }
    let mut matches = search.profiles.iter().filter_map(|profile| {
        let (outer, holes) = profile.whole_curve_boundaries()?;
        (holes.is_empty() && same_ids(&outer, &output)).then_some(outer)
    });
    let Some(boundary) = matches.next() else { return Some(Err(missing())) };
    if matches.next().is_some() {
        return Some(Err(missing()));
    }
    Some(solidcraft_sketch::profile_by_curves(&ss.profiles, &boundary).map_err(|error| crate::curve_pick_error(error, curves, &ss.name)))
}

fn unique_profile(ss: &SolvedSketch, curves: &[String]) -> Result<usize> {
    let mut matches = ss.profiles.iter().enumerate().filter(|(_, profile)| same_ids(curves, &profile.outer_curves));
    let (index, _) = matches.next().ok_or_else(|| DocError::Unknown(format!("profile bounded by {curves:?} in {}", ss.name)))?;
    if matches.next().is_some() {
        return Err(DocError::Invalid(format!("ambiguous profile boundary in {}", ss.name)));
    }
    Ok(index)
}

fn reserved_boundaries(ss: &SolvedSketch) -> Result<std::collections::BTreeMap<Vec<String>, String>> {
    let mut found = std::collections::BTreeMap::new();
    for offset in &ss.sketch.offsets {
        let Some(topology) = &offset.topology else { continue };
        let mut reserved = topology.roles.iter().map(|role| role.output.clone()).collect::<Vec<_>>();
        reserved.sort();
        if found.insert(reserved, topology.id.clone()).is_some() {
            return Err(DocError::Invalid("profile role set belongs to multiple offset associations".into()));
        }
    }
    Ok(found)
}

/// Resolve exact selection identities to the solved sketch's current profile indices.
/// Complete reserved role sets follow their association; partial sets never expand.
pub fn profile_selection_indices(ss: &SolvedSketch, selection: &ProfileSel) -> Result<Vec<usize>> {
    selection_indices(ss, selection, None)
}

/// [`profile_selection_indices`] for evaluating a feature: an ordinary curve loop that no longer
/// bounds a profile exactly (a curve now cuts the region, or a side was deleted and drawn again)
/// falls back to the profiles that best match it (`fallback_loop`) instead of failing, and says
/// so in the returned notes. Commands still check picks with the exact form.
pub fn profile_selection_indices_lenient(ss: &SolvedSketch, selection: &ProfileSel) -> Result<(Vec<usize>, Vec<String>)> {
    let mut notes = Vec::new();
    let indices = selection_indices(ss, selection, Some(&mut notes))?;
    Ok((indices, notes))
}

/// What a feature's profile selection falls back to when evaluated: one note per curve loop that
/// no longer bounds a profile exactly; empty when everything matched exactly (or nothing did).
pub fn profile_fallback_notes(ss: &SolvedSketch, selection: &ProfileSel) -> Vec<String> {
    if !matches!(selection, ProfileSel::Curves { .. } | ProfileSel::SidedCurves { .. } | ProfileSel::Mixed { .. })
        || profile_selection_indices(ss, selection).is_ok()
    {
        return Vec::new();
    }
    profile_selection_indices_lenient(ss, selection).map(|(_, notes)| notes).unwrap_or_default()
}

/// What a feature that takes every profile of a sketch says when a closed loop of the sketch
/// crosses itself (#29849): the loop bounds several regions where one was drawn, and the feature
/// takes each of them, so a change that makes a loop cross itself makes more bodies (or cuts or
/// joins more) with no error. One note per such loop that bounds more than one of the profiles
/// the feature takes; empty for any other selection. Public so that a command's reply can say it
/// too, from the same words.
pub fn crossing_loop_notes(ss: &SolvedSketch, selection: &ProfileSel, feature: &crate::Feature) -> Vec<String> {
    if !matches!(selection, ProfileSel::All) {
        return Vec::new();
    }
    // The profiles "every profile" takes (`select_profiles`).
    let drawn = solidcraft_sketch::find_drawn_profiles(&ss.sketch);
    let taken = solidcraft_sketch::without_text_counters(&ss.sketch, if drawn.is_empty() { ss.profiles.clone() } else { drawn });
    // A note needs a loop that bounds more than one taken profile, so a single simple outline
    // (one profile) needs no search for crossings.
    if taken.len() < 2 {
        return Vec::new();
    }
    let loops = solidcraft_sketch::crossing_loops(&ss.sketch);
    if loops.is_empty() {
        return Vec::new();
    }
    let verb = match &feature.kind {
        crate::FeatureKind::Extrude { .. } => "extrudes",
        crate::FeatureKind::Revolve { .. } => "revolves",
        _ => "takes",
    };
    loops
        .iter()
        .filter_map(|l| {
            let regions = taken.iter().filter(|p| !p.outer_curves.is_empty() && p.outer_curves.iter().all(|c| l.curves.contains(c))).count();
            (regions > 1).then(|| {
                let pairs: Vec<String> = l.crossings.iter().map(|(a, b)| format!("`{a}` and `{b}`")).collect();
                format!(
                    "the outline of `{}` crosses itself ({} cross), so it bounds {regions} regions and `{}` {verb} each of them",
                    ss.name,
                    pairs.join(", "),
                    feature.name
                )
            })
        })
        .collect()
}

/// A curve that is a line, an arc or a circle, and not the output of a free-form offset.
fn is_analytic(sketch: &solidcraft_sketch::Sketch, id: &str) -> bool {
    sketch.curves.iter().any(|curve| {
        curve.id == id
            && matches!(
                curve.kind,
                solidcraft_sketch::CurveKind::Line { .. } | solidcraft_sketch::CurveKind::Arc { .. } | solidcraft_sketch::CurveKind::Circle { .. }
            )
    }) && !is_freeform_offset_output(sketch, id)
}

/// A loop made only of analytic curves: how many pieces each is cut into does not matter.
fn is_analytic_loop(sketch: &solidcraft_sketch::Sketch, curves: &[String]) -> bool {
    !curves.is_empty() && curves.iter().all(|id| is_analytic(sketch, id))
}

/// Whether curve `id` is an output of one of the sketch's free-form offsets.
fn is_freeform_offset_output(sketch: &solidcraft_sketch::Sketch, id: &str) -> bool {
    sketch.is_freeform_offset_output(id)
}

/// Whether curve `id` is an output of one of the sketch's offsets, free-form or analytic.
fn is_offset_output(sketch: &solidcraft_sketch::Sketch, id: &str) -> bool {
    is_freeform_offset_output(sketch, id) || sketch.offsets.iter().any(|offset| offset.owns_output(id))
}

fn quoted(ids: &[String]) -> String {
    ids.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ")
}

/// A saved curve as the kernel reads it for a contact test: its whole drawn extent. `None` for a
/// curve that is not a line, an arc or a circle, or that the sketch cannot place.
fn contact_curve(sketch: &solidcraft_sketch::Sketch, id: &str) -> Option<solidcraft_kernel::planar::PlanarCurve> {
    use solidcraft_kernel::planar::PlanarCurve;
    let ci = sketch.curves.iter().position(|curve| curve.id == id)?;
    match sketch.shape(ci)? {
        solidcraft_sketch::Shape::Line { a, b } => Some(PlanarCurve::Line { a: a.into(), b: b.into() }),
        solidcraft_sketch::Shape::Round { c, r, start, sweep } => Some(PlanarCurve::Round { centre: c.into(), radius: r, start, sweep }),
    }
}

/// Whether the curves `ids`, each over its whole drawn extent, only ever meet end to end in pairs.
/// A curve that cannot be read, or a pair the kernel cannot tell, is not.
fn curves_meet_only_at_ends(sketch: &solidcraft_sketch::Sketch, ids: &[&str]) -> bool {
    use solidcraft_kernel::planar::{self, CurveContact};
    let Some(curves) = ids.iter().map(|id| contact_curve(sketch, id)).collect::<Option<Vec<_>>>() else { return false };
    curves.iter().enumerate().all(|(i, first)| {
        curves.iter().skip(i + 1).all(|second| planar::curves_contact(first, second, solidcraft_sketch::ENDPOINT_JOIN_TOL) == CurveContact::OnlyEnds)
    })
}

/// The profiles that best stand for an ordinary curve loop `curves` (the outer loop of a profile
/// when it was picked) that no longer bounds any profile exactly, with a note saying what changed.
/// `None` when nothing plausibly matches.
///
/// 1. All of its curves are still there and still close a loop on their own, but other curves
///    now cut the region inside: the pieces inside that loop that join up with it
///    ([`joined_pieces`]: a piece bounded only by new curves too), whose union is the region that
///    was picked (islands inside it stay holes, as they were).
/// 2. Otherwise the profile whose outer loop shares the most of its curves, at least half of
///    them; a tie goes to the one with the fewest curves the loop did not have, and a tie left
///    after that is not guessed.
///
/// Analytic loops (lines, arcs and circles only) may list a curve more than once, as the pieces a
/// circle was cut into when the loop was saved; the repeats are one curve here, since a sketch
/// edit changes how many pieces a curve has but not the region it bounds. The outputs of an
/// analytic offset (`sketch.offsets`) in a loop of lines, arcs and circles take step 1 only: their
/// loop closes on its own or the pick is lost, a partial match by identifiers never stands for it.
/// Loops with free-form offset outputs, loops with a free curve (a spline, an ellipse, a conic)
/// and an analytic offset output, and graph-span multisets of free curves keep their exact
/// meaning and never fall back (a multiset that lost only hairline spans resolves in
/// [`without_hairline_spans`], one whose curves only have more or fewer pieces each in
/// [`same_curve_runs`]); a loop with no offset output that names its free curves once each
/// (a pick whose curves alone named its profile, or a curve list given by command) falls back as
/// an analytic one does.
fn fallback_loop(ss: &SolvedSketch, curves: &[String], want: Option<&std::collections::BTreeMap<&str, CurveSide>>) -> Option<(Vec<usize>, String)> {
    let sketch = &ss.sketch;
    let analytic_loop = is_analytic_loop(sketch, curves);
    let deduped: Vec<String> = if analytic_loop {
        let mut seen = BTreeSet::new();
        curves.iter().filter(|id| seen.insert(id.as_str())).cloned().collect()
    } else {
        curves.to_vec()
    };
    let curves = deduped.as_slice();
    let stored: BTreeSet<&str> = curves.iter().map(String::as_str).collect();
    if stored.is_empty() || stored.len() != curves.len() || curves.len() > 512 || ss.profiles.len() > 10_000 {
        return None;
    }
    if stored.iter().any(|id| is_freeform_offset_output(sketch, id)) {
        return None;
    }
    let from_offset = stored.iter().any(|id| is_offset_output(sketch, id));
    if from_offset && !analytic_loop {
        return None;
    }
    let drawn = |id: &str| sketch.curves.iter().any(|curve| curve.id == id && !curve.construction && !curve.centerline);
    // 1. The loop alone still closes: take the pieces of the region it bounds.
    if stored.iter().all(|id| drawn(id)) {
        let alone = alone_sketch(sketch, |id| stored.contains(id));
        let loops = solidcraft_sketch::find_profiles(&alone);
        // The same curves can bound another region now (a line moved across a neighbour leaves the
        // piece that was picked without one of its curves and the rest of the disc bounded by all of
        // them): a region lying on the other side of a saved curve is not the one that was picked.
        let other_side = |profile: &solidcraft_sketch::Profile| match (want, piece_sides(&alone, profile)) {
            (Some(want), Some(sides)) => want
                .iter()
                .any(|(id, saved)| sides.get(*id).is_some_and(|side| saved != side && *saved != CurveSide::Both && *side != CurveSide::Both)),
            _ => false,
        };
        if let Ok(index) = solidcraft_sketch::profile_by_curves(&loops, curves)
            && let Some(region) = loops.get(index).filter(|profile| !other_side(profile)).map(|profile| &profile.region)
        {
            let pieces = joined_pieces(ss, |profile| region.outer.contains(profile.region.interior_point()), |id| stored.contains(id));
            if !pieces.is_empty() {
                let note = format!(
                    "the profile of {} bounded by {} is cut by another curve now; using the {} pieces inside it ({ISLANDS})",
                    ss.name,
                    quoted(curves),
                    pieces.len()
                );
                return Some((pieces, note));
            }
        }
    }
    if from_offset {
        return None;
    }
    // 2. The closest loop by the curves it shares.
    let count = |profile: &solidcraft_sketch::Profile, inside: bool| {
        profile.outer_curves.iter().map(String::as_str).filter(|id| stored.contains(id) == inside).collect::<BTreeSet<_>>().len()
    };
    // A region on the other side of a saved curve is not the one that was picked, however many
    // curves it shares: a line that now crosses another splits off a sliver that lies on the other
    // side of both. Dropped before counting. A region whose sides cannot be told stays, and so does
    // a side `Both` (a slit ring's), which is never the other side.
    let found: Vec<Option<std::collections::BTreeMap<String, CurveSide>>> =
        ss.profiles.iter().map(|profile| want.and(piece_sides(sketch, profile))).collect();
    let differs = |saved: &CurveSide, side: &CurveSide| saved != side && *saved != CurveSide::Both && *side != CurveSide::Both;
    fn shared_with<'a>(stored: &BTreeSet<&str>, profile: &'a solidcraft_sketch::Profile) -> BTreeSet<&'a str> {
        profile.outer_curves.iter().map(String::as_str).filter(|id| stored.contains(id)).collect()
    }
    // A region that keeps two or more saved curves, every one on its saved side.
    let faithful: Vec<bool> = ss
        .profiles
        .iter()
        .zip(&found)
        .map(|(profile, sides)| match (want, sides) {
            (Some(want), Some(sides)) => {
                // Only curves whose side is told count: one left out is neither kept nor changed.
                let told: Vec<(&CurveSide, &CurveSide)> =
                    shared_with(&stored, profile).iter().filter_map(|id| want.get(id).zip(sides.get(*id))).collect();
                told.len() >= 2 && told.iter().all(|(saved, side)| !differs(saved, side))
            }
            _ => false,
        })
        .collect();
    let eligible: Vec<bool> = ss
        .profiles
        .iter()
        .zip(&found)
        .enumerate()
        .map(|(index, (profile, sides))| {
            let (Some(want), Some(sides)) = (want, sides) else { return true };
            let known = |id: &&str| want.get(*id).zip(sides.get(*id)).filter(|(saved, side)| **saved != CurveSide::Both && **side != CurveSide::Both);
            let shared = shared_with(&stored, profile);
            if !shared.iter().filter_map(known).any(|(saved, side)| differs(saved, side)) {
                return true;
            }
            // A sketch turned over by a negative size mirrors every line and leaves circles and
            // arcs where they were: keep the region when its lines all changed side and its arcs
            // all kept theirs, every saved curve it lacks is deleted from the sketch, and no other
            // region keeps two saved curves on their saved side.
            let is_line =
                |id: &str| sketch.curves.iter().any(|curve| curve.id == id && matches!(curve.kind, solidcraft_sketch::CurveKind::Line { .. }));
            let mirrored = shared
                .iter()
                .filter_map(known)
                .zip(shared.iter().filter(|id| known(id).is_some()))
                .all(|((saved, side), id)| differs(saved, side) == is_line(id));
            let lacking_deleted = stored.iter().filter(|id| !shared.contains(**id)).all(|id| !sketch.curves.iter().any(|curve| curve.id == **id));
            let rival = faithful.iter().enumerate().any(|(other, kept)| other != index && *kept);
            // Turning a sketch over never makes two of its curves cross, so shared curves that run
            // through each other, end in the middle of one another or lie along each other are not
            // a turn: the crossing already explains why they changed side.
            let ids: Vec<&str> = shared.iter().copied().collect();
            let end_to_end = curves_meet_only_at_ends(sketch, &ids);
            mirrored && lacking_deleted && !rival && end_to_end
        })
        .collect();
    let live = || ss.profiles.iter().zip(&eligible).filter(|(_, ok)| **ok).map(|(profile, _)| profile);
    let best = live().map(|profile| count(profile, true)).max()?;
    if best == 0 || best.saturating_mul(2) < stored.len() {
        return None;
    }
    let fewest = live().filter(|profile| count(profile, true) == best).map(|profile| count(profile, false)).min()?;
    let mut chosen = ss
        .profiles
        .iter()
        .enumerate()
        .filter(|(index, profile)| eligible.get(*index) == Some(&true) && count(profile, true) == best && count(profile, false) == fewest);
    let (index, profile) = chosen.next()?;
    if chosen.next().is_some() {
        return None;
    }
    let now: BTreeSet<&str> = profile.outer_curves.iter().map(String::as_str).collect();
    let gone: Vec<String> = curves.iter().filter(|id| !now.contains(id.as_str())).cloned().collect();
    let new: Vec<String> = solidcraft_sketch::distinct_curves(&profile.outer_curves).into_iter().filter(|id| !stored.contains(id.as_str())).collect();
    let mut changes = Vec::new();
    if !gone.is_empty() {
        changes.push(format!("{} no longer on it", quoted(&gone)));
    }
    if !new.is_empty() {
        changes.push(format!("{} new", quoted(&new)));
    }
    let note = format!(
        "no profile of {} is bounded by exactly {} any more ({}); using the profile that shares {best} of its {} curves",
        ss.name,
        quoted(curves),
        changes.join(", "),
        curves.len()
    );
    Some((vec![index], note))
}

/// The curves of a loop as runs: consecutive pieces of one curve counted once, read round the
/// loop (a run that ends the list and one that starts it are one run when they are one curve).
fn curve_runs(ids: &[String]) -> Vec<&str> {
    let mut runs: Vec<&str> = Vec::new();
    for id in ids {
        if runs.last() != Some(&id.as_str()) {
            runs.push(id.as_str());
        }
    }
    while runs.len() > 1 && runs.first() == runs.last() {
        runs.pop();
    }
    runs
}

/// The profile a saved loop of free curves names when the only change is how many pieces a curve
/// has along it: a spline is kept as several pieces, and a loop lists it once per piece on its
/// edge, so a change that moves the region along the spline changes the count while no other
/// curve cuts it. The runs of the saved loop, in their order round it, must be the runs of exactly
/// one profile's outer loop (both anticlockwise, as profiles are found), so the region across a
/// curve, bounded by the same curves the other way round, never stands for it. Only loops whose
/// repeats are all consecutive, with three runs or more: two runs read the same both ways round.
/// Only while a feature is evaluated: a command's pick is checked by the exact rule.
fn same_curve_runs(ss: &SolvedSketch, curves: &[String]) -> Option<usize> {
    if curves.len() > 512 || ss.profiles.len() > 10_000 {
        return None;
    }
    let saved = curve_runs(curves);
    let distinct = curves.iter().collect::<BTreeSet<_>>().len();
    if saved.len() < 3 || saved.len() != distinct || saved.len() == curves.len() {
        return None;
    }
    // Each saved curve is one run, so the profile's runs line up with them from where the first is.
    let same_cycle = |runs: &[&str]| {
        runs.len() == saved.len()
            && runs
                .iter()
                .position(|run| Some(run) == saved.first())
                .is_some_and(|k| saved.iter().zip(runs.iter().cycle().skip(k)).all(|(a, b)| a == b))
    };
    let mut hits = ss.profiles.iter().enumerate().filter(|(_, profile)| same_cycle(&curve_runs(&profile.outer_curves))).map(|(index, _)| index);
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}

/// The profile a span-by-span loop of free curves `curves` stands for when the only change is
/// that some of its free curves, each one span of it, left the loop while still drawn in the
/// sketch with an end on the loop: a hairline piece of a spline the profile search no longer
/// routes through (#20246, #25597). Every other curve keeps exactly its saved number of spans,
/// and the match must be unique.
fn without_hairline_spans(ss: &SolvedSketch, curves: &[String]) -> Option<(usize, String)> {
    use std::collections::BTreeMap;
    fn counts(ids: &[String]) -> BTreeMap<&str, usize> {
        let mut counts = BTreeMap::new();
        for id in ids {
            *counts.entry(id.as_str()).or_default() += 1;
        }
        counts
    }
    if curves.len() > 512 || ss.profiles.len() > 10_000 {
        return None;
    }
    let saved = counts(curves);
    let sketch = &ss.sketch;
    let hairline = |id: &str, profile: &solidcraft_sketch::Profile| {
        let Some(curve) = sketch.curves.iter().find(|curve| curve.id == id && !curve.construction && !curve.centerline) else { return false };
        let on_loop =
            |p| profile.region.outer.segs.iter().any(|seg| seg.point_at(seg.closest_param(p)).dist(p) <= solidcraft_sketch::ENDPOINT_JOIN_TOL);
        saved.get(id) == Some(&1)
            && !is_analytic(sketch, id)
            && !is_offset_output(sketch, id)
            && curve.kind.ends().is_some_and(|(a, b)| [a, b].into_iter().filter_map(|i| sketch.point(i)).any(on_loop))
    };
    let mut matches = ss.profiles.iter().enumerate().filter_map(|(index, profile)| {
        if profile.outer_curves.len() >= curves.len() {
            return None;
        }
        let now = counts(&profile.outer_curves);
        if now.iter().any(|(id, n)| saved.get(id) != Some(n)) {
            return None;
        }
        let gone: Vec<String> = saved.keys().filter(|id| !now.contains_key(*id)).map(|id| id.to_string()).collect();
        (!gone.is_empty() && gone.len() < saved.len() && gone.iter().all(|id| hairline(id, profile))).then_some((index, gone))
    });
    let (index, gone) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let note = format!(
        "no profile of {} is bounded by exactly {} any more ({} no longer on it, a hairline piece the profile search now leaves out); using the profile with the rest of its curves",
        ss.name,
        quoted(&solidcraft_sketch::distinct_curves(curves)),
        quoted(&gone)
    );
    Some((index, note))
}

/// Whether no curve of loop `curves` is drawn in the sketch any more (each one deleted, or made
/// construction): the region it bounded is gone, and nothing can stand for it.
fn loop_is_gone(sketch: &solidcraft_sketch::Sketch, curves: &[String]) -> bool {
    !curves.is_empty() && curves.iter().all(|id| !sketch.curves.iter().any(|curve| curve.id == *id && !curve.construction && !curve.centerline))
}

fn selection_indices(ss: &SolvedSketch, selection: &ProfileSel, notes: Option<&mut Vec<String>>) -> Result<Vec<usize>> {
    // When evaluating, a curve loop whose curves are all gone is left out with a note; if every
    // loop of the selection is gone, the error for the first one stands.
    let mut gone = None;
    let indices = selection_indices_in(ss, selection, notes, &mut gone)?;
    if let (true, Some(error)) = (indices.is_empty(), gone) {
        return Err(error);
    }
    Ok(indices)
}

fn selection_indices_in(
    ss: &SolvedSketch,
    selection: &ProfileSel,
    mut notes: Option<&mut Vec<String>>,
    gone: &mut Option<DocError>,
) -> Result<Vec<usize>> {
    let indices = match selection {
        ProfileSel::All => (0..ss.profiles.len()).collect(),
        ProfileSel::Indices { indices } => indices.clone(),
        ProfileSel::Curves { loops, sides, before_two_parts } => {
            let boundaries = reserved_boundaries(ss)?;
            let mut indices = Vec::with_capacity(loops.len());
            for (k, curves) in loops.iter().enumerate() {
                if let Some(index) = projected_boundary(ss, curves) {
                    indices.push(index?);
                    continue;
                }
                let mut key = curves.clone();
                key.sort();
                if let Some(id) = boundaries.get(&key) {
                    if curves.len() > 512 || curves.iter().collect::<BTreeSet<_>>().len() != curves.len() {
                        return Err(DocError::Invalid("offset profile has repeated or excessive curve roles".into()));
                    }
                    indices.push(unique_profile(ss, &ss.sketch.offset_boundary(id)?)?);
                } else {
                    // Every curve of the loop deleted (a hole taken out of the sketch): leave the
                    // loop out and say so; the other loops still build.
                    if let Some(notes) = notes.as_deref_mut()
                        && loop_is_gone(&ss.sketch, curves)
                        && solidcraft_sketch::profile_by_curves(&ss.profiles, curves).is_err()
                    {
                        let distinct = solidcraft_sketch::distinct_curves(curves);
                        // The interface reads this wording back to translate it (`profile_fallback_parts`).
                        notes.push(format!(
                            "no profile of {} is bounded by exactly {} any more (each of those curves deleted or made construction); leaving it out of the feature",
                            ss.name,
                            quoted(&distinct)
                        ));
                        gone.get_or_insert_with(|| crate::curve_pick_error(solidcraft_sketch::CurvePick::Missing, curves, &ss.name));
                        continue;
                    }
                    // Repeated saved IDs of free curves identify exact graph spans. Their
                    // multiplicity must not silently turn into a whole-source certificate on
                    // resize. Lines, arcs and circles are exempt: how many pieces such a curve is
                    // cut into changes with every line drawn across it (#9368).
                    if curves.iter().collect::<BTreeSet<_>>().len() != curves.len()
                        && !is_analytic_loop(&ss.sketch, curves)
                        && !ss.profiles.iter().any(|profile| same_ids(curves, &profile.outer_curves))
                    {
                        // A spline cut into more or fewer pieces along the region: the same region.
                        // Only while a feature is evaluated: a command's pick stays exact.
                        if notes.is_some()
                            && let Some(index) = same_curve_runs(ss, curves)
                        {
                            if !indices.contains(&index) {
                                indices.push(index);
                            }
                            continue;
                        }
                        if let Some(notes) = notes.as_deref_mut()
                            && let Some((index, note)) = without_hairline_spans(ss, curves)
                        {
                            notes.push(note);
                            if !indices.contains(&index) {
                                indices.push(index);
                            }
                            continue;
                        }
                        return Err(crate::curve_pick_error(solidcraft_sketch::CurvePick::Missing, curves, &ss.name));
                    }
                    match solidcraft_sketch::profile_by_curves(&ss.profiles, curves) {
                        Ok(index) => indices.push(index),
                        Err(error) => {
                            // Twins a change made (#23291): the curves bound several profiles
                            // now, and the sides saved with the loop name the one picked.
                            let saved = saved_sides(loops, sides, k);
                            if matches!(error, solidcraft_sketch::CurvePick::Ambiguous(_))
                                && let Some(index) = saved.and_then(|sided| sided_twin(ss, sided))
                            {
                                if !indices.contains(&index) {
                                    indices.push(index);
                                }
                                continue;
                            }
                            // A curve now cuts the region the saved sides name: its pieces, together.
                            let pieces = || {
                                let want = saved?.iter().map(|sided| (sided.curve.as_str(), sided.side)).collect();
                                sided_pieces(ss, &want)
                            };
                            let fallback = match (&error, notes.as_deref_mut()) {
                                (solidcraft_sketch::CurvePick::Missing, Some(notes)) => {
                                    let want = saved.map(|sided| sided.iter().map(|s| (s.curve.as_str(), s.side)).collect());
                                    // Part of the region turned past a corner and left it: what is left of it, or
                                    // a refusal when two parts of it are (a new pick), before any older choice.
                                    match want.as_ref().and_then(|want| turned_region(ss, want, *before_two_parts)) {
                                        Some(Turned::Kept { pieces, note }) => {
                                            notes.push(note);
                                            for index in pieces {
                                                if !indices.contains(&index) {
                                                    indices.push(index);
                                                }
                                            }
                                            continue;
                                        }
                                        Some(Turned::TwoParts(parts)) => return Err(two_parts_error(ss, curves, &parts)),
                                        None => {}
                                    }
                                    // The rules that read the saved sides come first, then the pieces on them; only
                                    // where both find nothing does the choice made before them stand, with its warning.
                                    fallback_loop(ss, curves, want.as_ref())
                                        .or_else(pieces)
                                        .or_else(|| fallback_loop(ss, curves, None))
                                        .map(|found| (found, notes))
                                }
                                (solidcraft_sketch::CurvePick::Ambiguous(_), Some(notes)) => pieces().map(|found| (found, notes)),
                                _ => None,
                            };
                            let Some(((found, note), notes)) = fallback else {
                                return Err(crate::curve_pick_error(error, curves, &ss.name));
                            };
                            notes.push(note);
                            // Two loops that fell back to one piece take it once.
                            for index in found {
                                if !indices.contains(&index) {
                                    indices.push(index);
                                }
                            }
                        }
                    }
                }
            }
            indices
        }
        ProfileSel::OffsetBoundaries { associations } => {
            if associations.is_empty()
                || associations.len() > MAX_SELECTIONS
                || associations.iter().collect::<BTreeSet<_>>().len() != associations.len()
            {
                return Err(DocError::Invalid("offset profile selection needs unique bounded association identities".into()));
            }
            associations.iter().map(|id| unique_profile(ss, &ss.sketch.offset_boundary(id)?)).collect::<Result<Vec<_>>>()?
        }
        ProfileSel::WholeBoundaries { profiles } => whole_profile_indices(ss, profiles)?,
        ProfileSel::TextRegions { links } => text_region_indices(ss, links)?,
        ProfileSel::SidedCurves { loops, before_two_parts } => sided_indices(ss, loops, *before_two_parts, notes)?,
        ProfileSel::LinkedFaces { links } => linked_face_indices(ss, links)?,
        ProfileSel::Mixed { picks } => {
            if picks.is_empty() || picks.len() > MAX_SELECTIONS {
                return Err(DocError::Invalid("a mixed profile selection needs a bounded, non-empty list of picks".into()));
            }
            let mut indices = Vec::with_capacity(picks.len());
            for pick in picks {
                if matches!(pick, ProfileSel::Mixed { .. }) {
                    return Err(DocError::Invalid("a mixed profile selection cannot hold another".into()));
                }
                for index in selection_indices_in(ss, pick, notes.as_deref_mut(), gone)? {
                    // Picks a change of the regions brought into one region name it once.
                    if !indices.contains(&index) {
                        indices.push(index);
                    }
                }
            }
            indices
        }
        ProfileSel::Points { points } => {
            let mut indices = Vec::with_capacity(points.len());
            for point in points {
                let (index, _) = ss
                    .profiles
                    .iter()
                    .enumerate()
                    .filter(|(_, profile)| profile.contains(*point))
                    .min_by(|(_, a), (_, b)| a.area.total_cmp(&b.area))
                    .ok_or_else(|| DocError::Unknown(format!("profile at {:?} in {}", [point.x, point.y], ss.name)))?;
                indices.push(index);
            }
            indices
        }
    };
    if indices.iter().any(|index| *index >= ss.profiles.len()) {
        return Err(DocError::Invalid(format!("out-of-range profile selection in {}", ss.name)));
    }
    Ok(indices)
}

/// The letters of the texts `links` among the profiles of `ss`, in profile order: each profile
/// whose outer loop is made of one of those texts' curves alone, less the letters' counters. A
/// profile whose outer loop mixes a picked text's curves with other curves (a line drawn across a
/// letter, or another picked text that new words run into) is refused: which of its pieces the
/// text meant cannot be told.
fn text_region_indices(ss: &SolvedSketch, links: &[String]) -> Result<Vec<usize>> {
    use solidcraft_sketch::LinkKind;
    if links.is_empty() || links.len() > MAX_SELECTIONS || links.iter().collect::<BTreeSet<_>>().len() != links.len() {
        return Err(DocError::Invalid("a text profile selection needs a bounded list of different texts".into()));
    }
    let sk = &ss.sketch;
    for id in links {
        if !sk.link(id).is_some_and(|link| link.kind == LinkKind::Text && !link.lost) {
            return Err(DocError::Unknown(format!("text {id} in {}", ss.name)));
        }
    }
    let wanted: BTreeSet<&str> = links.iter().map(String::as_str).collect();
    let link_of: std::collections::HashMap<&str, Option<&str>> = sk.curves.iter().map(|curve| (curve.id.as_str(), curve.link.as_deref())).collect();
    let owner = |id: &String| link_of.get(id.as_str()).copied().flatten().filter(|link| wanted.contains(link));
    let counters = solidcraft_sketch::text_counters(sk, &ss.profiles);
    let mut indices = Vec::new();
    for (index, profile) in ss.profiles.iter().enumerate() {
        let Some(text) = profile.outer_curves.iter().find_map(owner) else {
            continue;
        };
        if !profile.outer_curves.iter().all(|id| owner(id) == Some(text)) {
            return Err(DocError::Invalid(format!("other curves of {} now cut into a picked text's letters; pick its profiles again", ss.name)));
        }
        if !counters.get(index).copied().unwrap_or(false) {
            indices.push(index);
        }
    }
    if indices.is_empty() {
        return Err(DocError::Unknown(format!("letters of the picked text in {}", ss.name)));
    }
    Ok(indices)
}

/// A link of the sketch that projects a model face's outline ([`ProfileSel::LinkedFaces`]).
fn is_face_link(link: &solidcraft_sketch::Link) -> bool {
    link.kind == solidcraft_sketch::LinkKind::Project && matches!(link.source, solidcraft_sketch::LinkSource::Face { .. })
}

/// The face the projection `link` outlines now, as regions of its curves alone: its outer loop
/// with its holes. The regions inside its holes are bounded by its curves too, but lie inside its
/// outer loop, so they are not the face. Its curves stand for the face's edges whatever their
/// number, kinds and ids after a change rebuilt them. A projection the sketch could not read again
/// keeps its last outline, and the features built from it say so (`retained_outline_notes`).
fn linked_face_regions(ss: &SolvedSketch, id: &str) -> Result<Vec<solidcraft_sketch::Profile>> {
    let sk = &ss.sketch;
    if !sk.link(id).is_some_and(is_face_link) {
        return Err(DocError::Unknown(format!("projected face {id} in {}", ss.name)));
    }
    if sk.curves.len() > solidcraft_sketch::MAX_LINK_ENTITIES.saturating_mul(4) {
        return Err(DocError::Invalid(format!("{} has too many curves to find the projected face in", ss.name)));
    }
    let mut alone = sk.clone();
    let mut own = 0usize;
    for curve in &mut alone.curves {
        if curve.link.as_deref() == Some(id) {
            curve.construction = false;
            own += 1;
        } else {
            curve.construction = true;
        }
    }
    let search = solidcraft_sketch::find_profiles_checked(&alone);
    if own == 0 || search.incomplete {
        return Err(DocError::Invalid(format!("the outline of the face {} was sketched on makes no profile", ss.name)));
    }
    let outer: Vec<solidcraft_sketch::Profile> = search
        .profiles
        .iter()
        .enumerate()
        .filter(|(k, profile)| {
            let inside = profile.region.interior_point();
            !search.profiles.iter().enumerate().any(|(j, other)| j != *k && other.region.outer.contains(inside))
        })
        .map(|(_, profile)| profile.clone())
        .collect();
    if outer.is_empty() {
        return Err(DocError::Invalid(format!("the outline of the face {} was sketched on makes no profile", ss.name)));
    }
    Ok(outer)
}

/// The profiles of `ss` inside the faces the projections `links` outline
/// ([`ProfileSel::LinkedFaces`]), in profile order. A curve drawn across the face splits it into
/// profiles that are all taken: together they are the face.
fn linked_face_indices(ss: &SolvedSketch, links: &[String]) -> Result<Vec<usize>> {
    if links.is_empty() || links.len() > MAX_SELECTIONS || links.iter().collect::<BTreeSet<_>>().len() != links.len() {
        return Err(DocError::Invalid("a face profile selection needs a bounded list of different projected faces".into()));
    }
    let mut faces = Vec::new();
    for id in links {
        faces.extend(linked_face_regions(ss, id)?);
    }
    let indices: Vec<usize> = ss
        .profiles
        .iter()
        .enumerate()
        .filter(|(_, profile)| {
            let inside = profile.region.interior_point();
            faces.iter().any(|face| face.contains(inside))
        })
        .map(|(index, _)| index)
        .collect();
    if indices.is_empty() {
        return Err(DocError::Invalid(format!("no profile of {} lies inside the face it was sketched on", ss.name)));
    }
    Ok(indices)
}

/// The face projections whose faces are exactly the profiles `checked`, when the sketch's profiles
/// are bounded by those projections' curves alone (a face extrude's sketch, or a sketch on a face
/// with nothing drawn on it) and every projected face is taken whole; otherwise none, and the pick
/// is stored as before. A pick that a drawn curve bounds keeps naming the curves it was picked by.
fn linked_face_capture(ss: &SolvedSketch, checked: &[usize]) -> Option<ProfileSel> {
    let faces: BTreeSet<&str> = ss.sketch.links.iter().filter(|link| is_face_link(link) && !link.lost).map(|link| link.id.as_str()).collect();
    if faces.is_empty() || faces.len() > MAX_SELECTIONS {
        return None;
    }
    let link_of: std::collections::HashMap<&str, Option<&str>> =
        ss.sketch.curves.iter().map(|curve| (curve.id.as_str(), curve.link.as_deref())).collect();
    let mut links = BTreeSet::new();
    for (index, profile) in ss.profiles.iter().enumerate() {
        for id in profile.curve_ids() {
            let owner = link_of.get(id.as_str()).copied().flatten().filter(|link| faces.contains(link))?;
            if checked.contains(&index) {
                links.insert(owner.to_string());
            }
        }
    }
    let links: Vec<String> = links.into_iter().collect();
    let mut found = linked_face_indices(ss, &links).ok()?;
    let mut picked = checked.to_vec();
    found.sort_unstable();
    picked.sort_unstable();
    (found == picked).then_some(ProfileSel::LinkedFaces { links })
}

/// The texts whose letters are exactly the profiles `checked`, when every one of them is a letter
/// of a single text and none of those texts' letters is left out; otherwise none, and the pick is
/// stored as before. A part of a text never grows into the whole text.
fn text_capture(ss: &SolvedSketch, checked: &[usize]) -> Option<ProfileSel> {
    let link_of: std::collections::HashMap<&str, Option<&str>> =
        ss.sketch.curves.iter().map(|curve| (curve.id.as_str(), curve.link.as_deref())).collect();
    let mut links = BTreeSet::new();
    for index in checked {
        let profile = ss.profiles.get(*index)?;
        let mut owners = profile.outer_curves.iter().map(|id| link_of.get(id.as_str()).copied().flatten());
        let owner = owners.next()??;
        if owners.any(|other| other != Some(owner)) {
            return None;
        }
        links.insert(owner.to_string());
    }
    let links: Vec<String> = links.into_iter().collect();
    let mut found = text_region_indices(ss, &links).ok()?;
    let mut picked = checked.to_vec();
    found.sort_unstable();
    picked.sort_unstable();
    (found == picked).then_some(ProfileSel::TextRegions { links })
}

/// How far, relative to its size, a piece of a profile's loop may lie from a curve's line or
/// circle and still be a piece of it: the pieces are made from the curves, so only rounding
/// separates them.
const SIDE_TOL: f64 = 1e-9;

/// [`curve_sides`] for comparing a region with a saved pick, where a piece that lies on no curve
/// to the tolerance must not hide the others. Piece `k` of the outer loop belongs to the curve the
/// region builder named for it (`outer_curves[k]`); geometry only says which side of that one
/// curve it is on: first to `SIDE_TOL`, then, for a straight piece longer than `PIECE_LONG`, to
/// `PIECE_MISS` (the builder moves ends by up to 1e-3 to close a corner). A curve with a piece that
/// cannot be told is left out whole: neither kept nor on the other side. When the two lists differ
/// in length, or a curve is not a line, arc or circle, this is [`curve_sides`].
fn piece_sides(sketch: &solidcraft_sketch::Sketch, profile: &solidcraft_sketch::Profile) -> Option<std::collections::BTreeMap<String, CurveSide>> {
    use cad_values::Seg2;
    use solidcraft_kernel::planar;
    use solidcraft_sketch::CurveKind;
    const PIECE_MISS: f64 = 1e-3;
    const PIECE_LONG: f64 = 4e-3;
    let segs = &profile.region.outer.segs;
    if segs.len() != profile.outer_curves.len() || segs.len() > 4096 {
        return curve_sides(sketch, profile);
    }
    let ids = solidcraft_sketch::distinct_curves(&profile.outer_curves);
    if ids.is_empty() || ids.len() > 512 || !ids.iter().all(|id| is_analytic(sketch, id)) {
        return curve_sides(sketch, profile);
    }
    let at = |i: usize| sketch.points.get(i).map(|p| <[f64; 2]>::from(p.pos));
    let mut sides: std::collections::BTreeMap<String, CurveSide> = std::collections::BTreeMap::new();
    let mut untold: BTreeSet<&str> = BTreeSet::new();
    for (seg, id) in segs.iter().zip(&profile.outer_curves) {
        let Some(curve) = sketch.curves.iter().find(|curve| &curve.id == id) else {
            return curve_sides(sketch, profile);
        };
        let side = match (seg, &curve.kind) {
            (Seg2::Line { a, b }, CurveKind::Line { a: p, b: q }) => {
                let (Some(p), Some(q)) = (at(*p), at(*q)) else { return curve_sides(sketch, profile) };
                let length = planar::distance((*a).into(), (*b).into());
                let ask = |tol: f64| planar::left_side_along_line((*a).into(), (*b).into(), p, q, tol);
                ask(SIDE_TOL)
                    .or_else(|| if length > PIECE_LONG { ask(PIECE_MISS) } else { None })
                    .map(|left| if left { CurveSide::Left } else { CurveSide::Right })
            }
            (Seg2::Arc { center, radius, sweep, .. }, CurveKind::Circle { .. } | CurveKind::Arc { .. }) => {
                let (c, r) = match curve.kind {
                    CurveKind::Circle { c, r } => (at(c), Some(r)),
                    CurveKind::Arc { c, a, .. } => match (at(c), at(a)) {
                        (Some(c), Some(a)) => (Some(c), Some(planar::distance(c, a))),
                        _ => (None, None),
                    },
                    _ => (None, None),
                };
                let (Some(c), Some(r)) = (c, r) else { return curve_sides(sketch, profile) };
                planar::left_side_inside_circle((*center).into(), *radius, *sweep, c, r, SIDE_TOL)
                    .map(|inside| if inside { CurveSide::Inside } else { CurveSide::Outside })
            }
            _ => None,
        };
        match side {
            None => {
                untold.insert(id.as_str());
            }
            Some(side) => {
                let found = sides.entry(id.clone()).or_insert(side);
                if *found != side {
                    *found = CurveSide::Both;
                }
            }
        }
    }
    sides.retain(|id, _| !untold.contains(id.as_str()));
    Some(sides)
}

/// The side of each curve of `profile`'s outer loop that the profile lies on. The outer loop
/// runs counter-clockwise, with the region on its left; each piece is matched to the one curve of
/// the loop whose line or circle it lies on, and the kernel says which side of that curve the
/// region is on (`planar::left_side_along_line`, `left_side_inside_circle`). A curve the
/// region lies on both sides of (a line that cuts a ring open runs through its outline twice, once
/// each way) is [`CurveSide::Both`]. `None` when a curve is not a line, an arc or a circle, or
/// a piece lies on no curve of the loop or on several.
fn curve_sides(sketch: &solidcraft_sketch::Sketch, profile: &solidcraft_sketch::Profile) -> Option<std::collections::BTreeMap<String, CurveSide>> {
    use cad_values::Seg2;
    use solidcraft_kernel::planar;
    use solidcraft_sketch::CurveKind;
    enum Carrier {
        Line([f64; 2], [f64; 2]),
        Circle([f64; 2], f64),
    }
    let ids = solidcraft_sketch::distinct_curves(&profile.outer_curves);
    if ids.is_empty() || ids.len() > 512 || profile.region.outer.segs.len() > 4096 {
        return None;
    }
    let at = |i: usize| sketch.points.get(i).map(|p| <[f64; 2]>::from(p.pos));
    let carriers = ids
        .iter()
        .map(|id| {
            if !is_analytic(sketch, id) {
                return None;
            }
            let curve = sketch.curves.iter().find(|curve| &curve.id == id)?;
            let carrier = match curve.kind {
                CurveKind::Line { a, b } => Carrier::Line(at(a)?, at(b)?),
                CurveKind::Circle { c, r } => Carrier::Circle(at(c)?, r),
                CurveKind::Arc { c, a, .. } => {
                    let center = at(c)?;
                    Carrier::Circle(center, planar::distance(center, at(a)?))
                }
                _ => return None,
            };
            Some((id, carrier))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut sides = std::collections::BTreeMap::new();
    for seg in &profile.region.outer.segs {
        let mut on = carriers.iter().filter_map(|(id, carrier)| {
            let side = match (seg, carrier) {
                (Seg2::Line { a, b }, Carrier::Line(p, q)) => {
                    if planar::left_side_along_line((*a).into(), (*b).into(), *p, *q, SIDE_TOL)? {
                        CurveSide::Left
                    } else {
                        CurveSide::Right
                    }
                }
                (Seg2::Arc { center, radius, sweep, .. }, Carrier::Circle(c, r)) => {
                    if planar::left_side_inside_circle((*center).into(), *radius, *sweep, *c, *r, SIDE_TOL)? {
                        CurveSide::Inside
                    } else {
                        CurveSide::Outside
                    }
                }
                _ => return None,
            };
            Some((*id, side))
        });
        let (id, side) = on.next()?;
        if on.next().is_some() {
            return None;
        }
        let found = sides.entry(id.clone()).or_insert(side);
        if *found != side {
            *found = CurveSide::Both;
        }
    }
    (sides.len() == ids.len()).then_some(sides)
}

/// Twins picked by index (regions the curves around them can't tell apart) saved by the sides
/// of those curves each lies on, when every picked region has them and they name it alone.
fn sided_capture(ss: &SolvedSketch, picked: &[usize]) -> Option<ProfileSel> {
    if picked.is_empty() || picked.len() > MAX_SELECTIONS {
        return None;
    }
    let loops = picked
        .iter()
        .map(|index| {
            let sides = curve_sides(&ss.sketch, ss.profiles.get(*index)?)?;
            Some(sides.into_iter().map(|(curve, side)| SidedCurve { curve, side }).collect::<Vec<_>>())
        })
        .collect::<Option<Vec<_>>>()?;
    (sided_indices(ss, &loops, false, None).ok()? == picked).then_some(ProfileSel::SidedCurves { loops, before_two_parts: false })
}

/// The side of each curve every picked profile lies on, one loop per profile, for a pick saved by
/// its curves ([`ProfileSel::Curves`]'s `sides`, #23291), whose loop `k` is `loops[k]`. A loop is
/// left empty when `skip` says so (its curves are offset roles, which their offset renames), when
/// its profile has a free curve, when a piece of its outline lies on two curves, or when its
/// profile's outline is named by other curves than the loop (a drawn side lying on a projected
/// edge is named after the projected curve, #27962): sides that don't name exactly the loop's
/// curves are never read ([`saved_sides`]) and a design saving them would not open again. That
/// loop is then saved by its curves alone. Empty when no loop has sides.
pub fn picked_sides(ss: &SolvedSketch, picked: &[usize], loops: &[Vec<String>], skip: &[bool]) -> Vec<Vec<SidedCurve>> {
    if picked.is_empty() || picked.len() > MAX_SELECTIONS || skip.len() != picked.len() || loops.len() != picked.len() {
        return Vec::new();
    }
    let mut sides: Vec<Vec<SidedCurve>> = picked
        .iter()
        .zip(skip)
        .map(|(index, skip)| {
            let found = if *skip { None } else { ss.profiles.get(*index).and_then(|profile| curve_sides(&ss.sketch, profile)) };
            found.map(|sides| sides.into_iter().map(|(curve, side)| SidedCurve { curve, side }).collect()).unwrap_or_default()
        })
        .collect();
    let named: Vec<bool> = (0..sides.len()).map(|k| saved_sides(loops, &sides, k).is_some()).collect();
    for (sided, named) in sides.iter_mut().zip(named) {
        if !named {
            sided.clear();
        }
    }
    if sides.iter().all(Vec::is_empty) { Vec::new() } else { sides }
}

/// The sides saved for loop `k` of a curve pick, when the pick saved one per loop and they name
/// exactly that loop's curves.
fn saved_sides<'a>(loops: &[Vec<String>], sides: &'a [Vec<SidedCurve>], k: usize) -> Option<&'a [SidedCurve]> {
    if sides.len() != loops.len() {
        return None;
    }
    let curves: BTreeSet<&str> = loops.get(k)?.iter().map(String::as_str).collect();
    sides
        .get(k)
        .map(Vec::as_slice)
        .filter(|sided| !sided.is_empty() && sided.iter().map(|side| side.curve.as_str()).collect::<BTreeSet<_>>() == curves)
}

/// The one profile that lies on the same sides of the same curves as `sided`; none, or several,
/// is no answer.
fn sided_twin(ss: &SolvedSketch, sided: &[SidedCurve]) -> Option<usize> {
    match sided_indices(ss, &[sided.to_vec()], false, None).ok()?.as_slice() {
        [index] => Some(*index),
        _ => None,
    }
}

/// `sketch` with every curve but those `keep` names turned to construction: the regions those
/// curves alone bound.
fn alone_sketch(sketch: &solidcraft_sketch::Sketch, keep: impl Fn(&str) -> bool) -> solidcraft_sketch::Sketch {
    let mut alone = sketch.clone();
    for curve in &mut alone.curves {
        if !keep(curve.id.as_str()) {
            curve.construction = true;
        }
    }
    alone
}

/// What the notes of [`joined_pieces`]' callers say of islands.
const ISLANDS: &str = "islands inside it stay holes";

/// The profiles of `ss` that `inside` places in the region the saved curves alone bound and that
/// join up with those curves: a profile is taken when its outer loop has a saved curve, or a curve
/// of the outer loop of a profile taken. A piece bounded only by new curves (a middle cell where
/// new curves cross) shares them with the pieces around it, so it is taken. An island inside the
/// region (a loop touching none of the curves around it, such as a hole the picked region had)
/// shares no curve with an outer loop outside it, so it and everything inside it stay out: holes
/// stay holes. Only curve ids are compared; the order is the profiles' order.
fn joined_pieces(ss: &SolvedSketch, inside: impl Fn(&solidcraft_sketch::Profile) -> bool, saved: impl Fn(&str) -> bool) -> Vec<usize> {
    use std::collections::BTreeMap;
    let candidates: Vec<usize> = ss.profiles.iter().enumerate().filter(|(_, profile)| inside(profile)).map(|(index, _)| index).collect();
    let outer = |index: usize| ss.profiles.get(index).map(|profile| profile.outer_curves.as_slice()).unwrap_or_default();
    let mut by_curve: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for &index in &candidates {
        for id in outer(index) {
            by_curve.entry(id.as_str()).or_default().push(index);
        }
    }
    let mut queue: Vec<usize> = candidates.iter().copied().filter(|&index| outer(index).iter().any(|id| saved(id))).collect();
    let mut taken = BTreeSet::new();
    let mut reached = BTreeSet::new();
    while let Some(index) = queue.pop() {
        if !taken.insert(index) {
            continue;
        }
        for id in outer(index) {
            if reached.insert(id.as_str())
                && let Some(next) = by_curve.get(id.as_str())
            {
                queue.extend(next.iter().copied().filter(|other| !taken.contains(other)));
            }
        }
    }
    taken.into_iter().collect()
}

/// The pieces a sided pick's region was cut into, with a note saying so: when the curves of
/// `want` are all still drawn and alone bound one region on those sides, the profiles inside it
/// that join up with those curves ([`joined_pieces`]: a middle piece bounded only by new curves is
/// taken, an island inside the region stays a hole, as for [`fallback_loop`]'s step 1). Together
/// they are the region that was picked, even when no piece touches every saved curve; a piece on
/// the other side of a saved curve lies outside it and is never taken. `None` when the curves
/// alone bound no such region, or several, or no profile lies inside it.
fn sided_pieces(ss: &SolvedSketch, want: &std::collections::BTreeMap<&str, CurveSide>) -> Option<(Vec<usize>, String)> {
    let sketch = &ss.sketch;
    if want.is_empty() || want.len() > 512 || ss.profiles.len() > 10_000 {
        return None;
    }
    if !all_drawn(sketch, want) {
        return None;
    }
    let alone = alone_sketch(sketch, |id| want.contains_key(id));
    let loops = solidcraft_sketch::find_profiles(&alone);
    let same = |found: &std::collections::BTreeMap<String, CurveSide>| {
        found.len() == want.len() && found.iter().all(|(id, side)| want.get(id.as_str()) == Some(side))
    };
    let mut regions = loops.iter().filter(|profile| curve_sides(&alone, profile).is_some_and(|found| same(&found)));
    let region = regions.next()?;
    if regions.next().is_some() {
        return None;
    }
    let pieces = joined_pieces(ss, |profile| region.contains(profile.region.interior_point()), |id| want.contains_key(id));
    if pieces.is_empty() {
        return None;
    }
    let note = format!(
        "the profile of {} that lies {} is cut by another curve now; using the {} pieces inside it ({ISLANDS})",
        ss.name,
        sided_names(want),
        pieces.len()
    );
    Some((pieces, note))
}

/// What the rule for a region whose part turned past a corner found.
enum Turned {
    /// One part of the region is left: its pieces, and the note that says what left it.
    Kept { pieces: Vec<usize>, note: String },
    /// Two or more parts are left: no part is the one that was picked. The curves of each part's outline.
    TwoParts(Vec<Vec<String>>),
}

/// The regions the saved curves alone bound, told apart by the sides saved with the pick.
struct Parts {
    /// Regions that lie on the saved side of every saved curve (a side `Both` is never the other),
    /// each with the curves of its outline.
    kept: Vec<(solidcraft_sketch::Profile, BTreeSet<String>)>,
    /// Regions whose lines and arcs all lie on the other side: the piece folded over past a corner.
    /// Whole circles are not asked: a circle's side says nothing of a turn.
    tails: usize,
}

/// [`Parts`] of the saved curves `want` in `sketch`, when they are all still drawn and the kept
/// regions and the tails together use every one of them; otherwise the rule does not apply.
/// Whether every curve of the saved sides `want` is drawn (not construction) in `sketch`.
fn all_drawn(sketch: &solidcraft_sketch::Sketch, want: &std::collections::BTreeMap<&str, CurveSide>) -> bool {
    want.keys().all(|id| sketch.curves.iter().any(|curve| curve.id == *id && !curve.construction && !curve.centerline))
}

fn region_parts(sketch: &solidcraft_sketch::Sketch, want: &std::collections::BTreeMap<&str, CurveSide>) -> Option<Parts> {
    if want.is_empty() || want.len() > 512 {
        return None;
    }
    if !all_drawn(sketch, want) {
        return None;
    }
    let alone = alone_sketch(sketch, |id| want.contains_key(id));
    let loops = solidcraft_sketch::find_profiles(&alone);
    if loops.len() > 10_000 {
        return None;
    }
    let differs = |saved: &CurveSide, side: &CurveSide| saved != side && *saved != CurveSide::Both && *side != CurveSide::Both;
    let walks = |id: &str| {
        sketch
            .curves
            .iter()
            .any(|curve| curve.id == id && matches!(curve.kind, solidcraft_sketch::CurveKind::Line { .. } | solidcraft_sketch::CurveKind::Arc { .. }))
    };
    let mut kept = Vec::new();
    let mut tails = 0usize;
    let mut used: BTreeSet<String> = BTreeSet::new();
    for profile in loops {
        let Some(sides) = piece_sides(&alone, &profile) else { continue };
        let told: Vec<(&str, &CurveSide, &CurveSide)> =
            sides.iter().filter_map(|(id, side)| want.get(id.as_str()).map(|saved| (id.as_str(), saved, side))).collect();
        if told.len() != sides.len() {
            continue;
        }
        if told.iter().all(|(_, saved, side)| !differs(saved, side)) {
            used.extend(sides.keys().cloned());
            kept.push((profile, sides.keys().cloned().collect()));
        } else if told.iter().any(|(id, ..)| walks(id)) && told.iter().filter(|(id, ..)| walks(id)).all(|(_, saved, side)| differs(saved, side)) {
            used.extend(sides.keys().cloned());
            tails += 1;
        }
    }
    want.keys().all(|id| used.contains(*id)).then_some(Parts { kept, tails })
}

/// Whether, in `sketch`, the region the saved sides `want` name has a part folded over past a
/// corner ([`Parts::tails`]) and the saved curve `id` lies on no kept region: the sketch where the
/// rule below would warn that `id` turned past a corner and left the region.
fn has_tail(sketch: &solidcraft_sketch::Sketch, want: &std::collections::BTreeMap<&str, CurveSide>, id: &str) -> bool {
    region_parts(sketch, want).is_some_and(|parts| parts.tails > 0 && !parts.kept.iter().any(|(_, curves)| curves.contains(id)))
}

/// The rule for a region a size edit turned past a corner: the saved curves alone bound the region
/// as a kept part and a folded tail (every curve in one or the other). One kept part is what is
/// left of the region; two or more are a refusal, unless the pick comes from a design saved before
/// that (`before_two_parts`), which keeps the older choice of one of them ([`turned_region`]'s
/// match) or goes on to the rules after this one. `None` where the rule does
/// not apply.
fn turned_region(ss: &SolvedSketch, want: &std::collections::BTreeMap<&str, CurveSide>, before_two_parts: bool) -> Option<Turned> {
    if ss.profiles.len() > 10_000 {
        return None;
    }
    let parts = region_parts(&ss.sketch, want)?;
    if parts.tails == 0 {
        return None;
    }
    // One kept region is what is left. Where several are, the outline fell apart into parts and the
    // geometry does not say which one was meant: a pick made now is refused, naming the parts. A
    // pick from an older design keeps the choice it had: the one part that lacks at most one saved
    // curve (a side that ran out past a corner takes one curve away) when no other does.
    let chosen = match parts.kept.as_slice() {
        [] => return None,
        [one] => one,
        _ if !before_two_parts => return Some(Turned::TwoParts(parts.kept.iter().map(|(_, curves)| curves.iter().cloned().collect()).collect())),
        many => {
            let mut near = many.iter().filter(|(_, curves)| curves.len() + 1 >= want.len());
            match (near.next(), near.next()) {
                (Some(one), None) => one,
                _ => return None,
            }
        }
    };
    let (region, curves) = chosen;
    let gone: Vec<String> = want.keys().filter(|id| !curves.contains(**id)).map(|id| (*id).to_string()).collect();
    if gone.is_empty() {
        return None;
    }
    let pieces = joined_pieces(ss, |profile| region.contains(profile.region.interior_point()), |id| want.contains_key(id));
    if pieces.is_empty() {
        return None;
    }
    let all: Vec<String> = want.keys().map(|id| (*id).to_string()).collect();
    let note = format!(
        "no profile of {} is bounded by exactly {} any more ({} turned past a corner and left it); using the part of it that is left ({ISLANDS})",
        ss.name,
        quoted(&all),
        quoted(&gone)
    );
    Some(Turned::Kept { pieces, note })
}

/// The refusal of a pick that two parts of its region are left of: the pick's curves, and the
/// curves that bound each part.
fn two_parts_error(ss: &SolvedSketch, curves: &[String], parts: &[Vec<String>]) -> DocError {
    let parts: Vec<String> = parts.iter().map(|part| quoted(part)).collect();
    DocError::Invalid(format!(
        "two parts of the region of {} bounded by {} are left after the change, one bounded by {}; pick again",
        ss.name,
        quoted(&solidcraft_sketch::distinct_curves(curves)),
        parts.join(", the other by ")
    ))
}

/// For a feature's profile pick, whether the region it names shows the turn of a line that a size
/// edit turned round (`turned`, curve ids): the region has a part folded over past a corner, with the
/// line off every kept part, before the edit or after it, not both. `None` when the pick has no saved
/// sides or no curve it names is one of `turned`. Every turned line a loop names must show it, and
/// a pick of several loops shows it when every loop that names a turned line does.
pub fn pick_shows_turn(
    before: &solidcraft_sketch::Sketch,
    after: &solidcraft_sketch::Sketch,
    selection: &ProfileSel,
    turned: &[String],
) -> Option<bool> {
    pick_shows_turn_of(before, after, selection, turned, &[], false)
}

/// [`pick_shows_turn`] where the lines in `read_off` are ones only the finished sketches say turned
/// (the solve named none): one of them counts for a pick whose saved curves are all drawn
/// before the edit and after it. A pick that lost a curve is left to the rules that decide it
/// without the turn (a sketch turned over by a negative size), so it is no refusal here.
/// `older_too` asks the picks of a design saved before the turn rule as well.
pub fn pick_shows_turn_of(
    before: &solidcraft_sketch::Sketch,
    after: &solidcraft_sketch::Sketch,
    selection: &ProfileSel,
    turned: &[String],
    read_off: &[String],
    older_too: bool,
) -> Option<bool> {
    let mut asked: Option<bool> = None;
    let mut ask = |sided: &[SidedCurve]| {
        let turned_here = |s: &&SidedCurve| turned.contains(&s.curve);
        if !sided.iter().any(|s| turned_here(&s)) {
            return;
        }
        let want: std::collections::BTreeMap<&str, CurveSide> = sided.iter().map(|s| (s.curve.as_str(), s.side)).collect();
        // Each line of this loop that turned must show it: past a corner in one state, not both.
        let missing = || !all_drawn(before, &want) || !all_drawn(after, &want);
        let shown = sided
            .iter()
            .filter(turned_here)
            .all(|s| has_tail(before, &want, &s.curve) != has_tail(after, &want, &s.curve) || (read_off.contains(&s.curve) && missing()));

        asked = Some(asked.unwrap_or(true) && shown);
    };
    each_saved_loop_of(selection, !older_too, &mut ask);
    asked
}

/// For a feature's profile pick, whether the line a size edit turned round has come back: every
/// loop of the pick that names `line` has it past a corner before the edit and not after it. The
/// pick saved the line as it was drawn, so a line that is no longer past a corner is as it was
/// saved and the turn that put it there is undone. `None` when no loop of the pick names `line`.
pub fn pick_shows_turn_undone(
    before: &solidcraft_sketch::Sketch,
    after: &solidcraft_sketch::Sketch,
    selection: &ProfileSel,
    line: &str,
) -> Option<bool> {
    let mut undone: Option<bool> = None;
    each_saved_loop(selection, &mut |sided: &[SidedCurve]| {
        if sided.iter().any(|s| s.curve == line) {
            let want: std::collections::BTreeMap<&str, CurveSide> = sided.iter().map(|s| (s.curve.as_str(), s.side)).collect();
            let back = all_drawn(before, &want) && all_drawn(after, &want) && has_tail(before, &want, line) && !has_tail(after, &want, line);
            undone = Some(undone.unwrap_or(true) && back);
        }
    });
    undone
}

/// `selection` with left and right exchanged on the lines `reversed`, whose ends a size edit
/// carried past each other. A line's side is told from the way it points, so the other word names
/// the side of the sketch that was picked. A line whose turn the region's tail already shows keeps
/// its word. `older_too` takes in the picks of a design saved before the turn rule. `None` when no
/// word changes, or when the exchanged words would not name a region of `after`.
pub fn pick_following_reversed_lines(
    before: &solidcraft_sketch::Sketch,
    after: &solidcraft_sketch::Sketch,
    selection: &ProfileSel,
    reversed: &[String],
    older_too: bool,
) -> Option<ProfileSel> {
    let mut followed = selection.clone();
    let (mut changed, mut holds) = (false, true);
    each_saved_loop_mut(&mut followed, !older_too, &mut |sided: &mut [SidedCurve]| {
        let want: std::collections::BTreeMap<&str, CurveSide> = sided.iter().map(|s| (s.curve.as_str(), s.side)).collect();
        let exchange: BTreeSet<String> = sided
            .iter()
            .filter(|s| reversed.contains(&s.curve) && matches!(s.side, CurveSide::Left | CurveSide::Right))
            .filter(|s| has_tail(before, &want, &s.curve) == has_tail(after, &want, &s.curve))
            .map(|s| s.curve.clone())
            .collect();
        if exchange.is_empty() {
            return;
        }
        for s in sided.iter_mut().filter(|s| exchange.contains(&s.curve)) {
            s.side = if s.side == CurveSide::Left { CurveSide::Right } else { CurveSide::Left };
        }
        let want = sided.iter().map(|s| (s.curve.as_str(), s.side)).collect();
        holds &= exchange.iter().all(|line| names_region_on(after, &want, line));
        changed = true;
    });
    (changed && holds).then_some(followed)
}

/// Whether the saved sides `want` name a region of `sketch` as far as `line` goes: a kept region
/// of the saved curves lies on it, or it bounds none of their regions (it no longer cuts them).
fn names_region_on(sketch: &solidcraft_sketch::Sketch, want: &std::collections::BTreeMap<&str, CurveSide>, line: &str) -> bool {
    if let Some(parts) = region_parts(sketch, want) {
        return parts.kept.iter().any(|(_, curves)| curves.contains(line));
    }
    let alone = alone_sketch(sketch, |id| want.contains_key(id));
    let loops = solidcraft_sketch::find_profiles(&alone);
    loops.len() <= 10_000 && loops.iter().all(|profile| piece_sides(&alone, profile).is_none_or(|sides| !sides.contains_key(line)))
}

/// [`each_saved_loop_of`], to change the words.
fn each_saved_loop_mut(selection: &mut ProfileSel, new_only: bool, change: &mut dyn FnMut(&mut [SidedCurve])) {
    match selection {
        ProfileSel::Curves { before_two_parts, .. } | ProfileSel::SidedCurves { before_two_parts, .. } if new_only && *before_two_parts => {}
        ProfileSel::Curves { loops, sides, .. } => {
            for k in 0..loops.len() {
                if saved_sides(loops, sides, k).is_some()
                    && let Some(sided) = sides.get_mut(k)
                {
                    change(sided);
                }
            }
        }
        ProfileSel::SidedCurves { loops, .. } => loops.iter_mut().for_each(|sided| change(sided)),
        ProfileSel::Mixed { picks } => picks.iter_mut().for_each(|pick| each_saved_loop_mut(pick, new_only, change)),
        _ => {}
    }
}

/// Each loop of a pick that saved the sides of its curves.
fn each_saved_loop(selection: &ProfileSel, ask: &mut dyn FnMut(&[SidedCurve])) {
    each_saved_loop_of(selection, false, ask);
}

/// [`each_saved_loop`], leaving out the picks of a design saved before the turn rule
/// (`before_two_parts`) when `new_only`: those keep the result they had where the edit was taken then.
fn each_saved_loop_of(selection: &ProfileSel, new_only: bool, ask: &mut dyn FnMut(&[SidedCurve])) {
    match selection {
        ProfileSel::Curves { before_two_parts, .. } | ProfileSel::SidedCurves { before_two_parts, .. } if new_only && *before_two_parts => {}
        ProfileSel::Curves { loops, sides, .. } => {
            for k in 0..loops.len() {
                if let Some(sided) = saved_sides(loops, sides, k) {
                    ask(sided);
                }
            }
        }
        ProfileSel::SidedCurves { loops, .. } => loops.iter().for_each(|sided| ask(sided)),
        ProfileSel::Mixed { picks } => picks.iter().for_each(|pick| each_saved_loop_of(pick, new_only, ask)),
        _ => {}
    }
}

fn sided_names(want: &std::collections::BTreeMap<&str, CurveSide>) -> String {
    let side = |side: &CurveSide| match side {
        CurveSide::Inside => "inside",
        CurveSide::Outside => "outside",
        CurveSide::Left => "left of",
        CurveSide::Right => "right of",
        CurveSide::Both => "on both sides of",
    };
    want.iter().map(|(curve, s)| format!("{} `{curve}`", side(s))).collect::<Vec<_>>().join(", ")
}

/// The profiles saved by the sides of their curves ([`ProfileSel::SidedCurves`]). Each saved loop
/// takes the one profile with the same curves on the same sides. When there is none (the
/// regions changed) and `notes` is given (evaluating a feature), the pieces a curve cut the saved
/// region into, when the saved curves alone still bound it ([`sided_pieces`]); otherwise the
/// profile that shares the most of the saved curves on the same sides, at least half of them, and
/// lies on the other side of none; of those, the one with the fewest curves the loop did not have.
/// A tie is an error. Two loops that land in one profile take it once.
fn sided_indices(ss: &SolvedSketch, loops: &[Vec<SidedCurve>], before_two_parts: bool, mut notes: Option<&mut Vec<String>>) -> Result<Vec<usize>> {
    use std::collections::BTreeMap;
    if loops.is_empty() || loops.len() > MAX_SELECTIONS || ss.profiles.len() > 10_000 {
        return Err(DocError::Invalid("a sided profile selection needs 1 to 128 profiles".into()));
    }
    let sides: Vec<Option<BTreeMap<String, CurveSide>>> = ss.profiles.iter().map(|profile| curve_sides(&ss.sketch, profile)).collect();
    let mut indices = Vec::with_capacity(loops.len());
    for stored in loops {
        let want: BTreeMap<&str, CurveSide> = stored.iter().map(|sided| (sided.curve.as_str(), sided.side)).collect();
        if want.is_empty() || want.len() != stored.len() || want.len() > 512 {
            return Err(DocError::Invalid("a sided profile lists no curve, or a curve twice".into()));
        }
        let same =
            |found: &BTreeMap<String, CurveSide>| found.len() == want.len() && found.iter().all(|(id, side)| want.get(id.as_str()) == Some(side));
        let exact: Vec<usize> = sides.iter().enumerate().filter(|(_, found)| found.as_ref().is_some_and(same)).map(|(index, _)| index).collect();
        let index = match exact.as_slice() {
            [index] => *index,
            [] => {
                let lost = || DocError::Unknown(format!("profile {} in {}", sided_names(&want), ss.name));
                let Some(notes) = notes.as_deref_mut() else { return Err(lost()) };
                // A curve now cuts the region: its pieces, together.
                if let Some((pieces, note)) = sided_pieces(ss, &want) {
                    notes.push(note);
                    for index in pieces {
                        if !indices.contains(&index) {
                            indices.push(index);
                        }
                    }
                    continue;
                }
                // Part of the region turned past a corner: what is left of it.
                match turned_region(ss, &want, before_two_parts) {
                    Some(Turned::Kept { pieces, note }) => {
                        notes.push(note);
                        for index in pieces {
                            if !indices.contains(&index) {
                                indices.push(index);
                            }
                        }
                        continue;
                    }
                    Some(Turned::TwoParts(parts)) => {
                        return Err(two_parts_error(ss, &want.keys().map(|id| (*id).to_string()).collect::<Vec<_>>(), &parts));
                    }
                    None => {}
                }
                let (index, shared) = sided_fallback(&sides, &want).ok_or_else(lost)?;
                notes.push(format!(
                    "no profile of {} lies {} any more; using the profile that lies the same way on {shared} of those {} curves",
                    ss.name,
                    sided_names(&want),
                    want.len()
                ));
                index
            }
            more => {
                return Err(DocError::Invalid(format!(
                    "{} profiles of {} lie {}; pick by point, or add a curve that tells them apart",
                    more.len(),
                    ss.name,
                    sided_names(&want)
                )));
            }
        };
        if !indices.contains(&index) {
            indices.push(index);
        }
    }
    Ok(indices)
}

/// [`sided_indices`]'s match after a change of the regions: the profile index and how many of the
/// saved curves it shares on the same sides.
fn sided_fallback(
    sides: &[Option<std::collections::BTreeMap<String, CurveSide>>],
    want: &std::collections::BTreeMap<&str, CurveSide>,
) -> Option<(usize, usize)> {
    // (index, curves shared on the same side, curves the saved loop did not have); none when the
    // profile lies on the other side of a saved curve.
    let scored: Vec<(usize, usize, usize)> = sides
        .iter()
        .enumerate()
        .filter_map(|(index, found)| {
            let found = found.as_ref()?;
            let mut shared = 0usize;
            for (id, side) in found {
                match want.get(id.as_str()) {
                    Some(saved) if saved != side => return None,
                    Some(_) => shared += 1,
                    None => {}
                }
            }
            Some((index, shared, found.len() - shared))
        })
        .collect();
    let best = scored.iter().map(|(_, shared, _)| *shared).max()?;
    if best == 0 || best.saturating_mul(2) < want.len() {
        return None;
    }
    let fewest = scored.iter().filter(|(_, shared, _)| *shared == best).map(|(_, _, new)| *new).min()?;
    let mut chosen = scored.iter().filter(|(_, shared, new)| *shared == best && *new == fewest);
    let (index, ..) = *chosen.next()?;
    if chosen.next().is_some() {
        return None;
    }
    Some((index, best))
}

/// The curves of a loop, once each, when the loop has a free curve (a conic, an ellipse, a spline)
/// and no offset output and those curves alone name its profile.
fn free_loop_curves(ss: &SolvedSketch, index: usize, curves: &[String]) -> Option<Vec<String>> {
    let distinct = solidcraft_sketch::distinct_curves(curves);
    (distinct.len() != curves.len()
        && !is_analytic_loop(&ss.sketch, curves)
        && !curves.iter().any(|id| is_offset_output(&ss.sketch, id))
        && solidcraft_sketch::profile_by_curves(&ss.profiles, &distinct) == Ok(index))
    .then_some(distinct)
}

/// Whether the curve form of a pick names this profile in a way a resize of the sketch keeps: no
/// other profile has the same curves around it, and no count of the spans a free curve is
/// flattened into is saved with them.
fn named_without_spans(ss: &SolvedSketch, index: usize) -> bool {
    let Some(curves) = ss.profiles.get(index).map(|profile| &profile.outer_curves) else { return false };
    let alone = !curves.is_empty() && ss.profiles.iter().filter(|profile| same_ids(curves, &profile.outer_curves)).count() == 1;
    let counted = curves.iter().collect::<BTreeSet<_>>().len() != curves.len() && !is_analytic_loop(&ss.sketch, curves);
    alone && (!counted || free_loop_curves(ss, index, curves).is_some())
}

/// Persist selected complete offset boundaries by association identity. Mixed selections
/// retain ordinary loops (one with a free curve and no offset output, whose curves alone name its
/// profile, is saved as those curves once each) and the complete reserved role set of each offset
/// boundary.
pub fn capture_profile_selection(ss: &SolvedSketch, indices: &[usize]) -> Result<ProfileSel> {
    let checked = profile_selection_indices(ss, &ProfileSel::Indices { indices: indices.to_vec() })?;
    if checked.is_empty() || checked.iter().collect::<BTreeSet<_>>().len() != checked.len() {
        return Ok(ProfileSel::Indices { indices: indices.to_vec() });
    }
    if let Some(texts) = text_capture(ss, &checked) {
        return Ok(texts);
    }
    if let Some(faces) = linked_face_capture(ss, &checked) {
        return Ok(faces);
    }
    // Capture adaptive free-form boundaries only with complete source provenance,
    // including every hole. Ordinary analytic captures keep their historical form.
    let adaptive = checked.iter().any(|index| {
        ss.profiles.get(*index).is_some_and(|profile| {
            std::iter::once(&profile.outer_curves)
                .chain(&profile.hole_curves)
                .any(|curves| curves.iter().collect::<BTreeSet<_>>().len() != curves.len())
        })
    });
    if adaptive {
        let identities = checked.iter().map(|index| ss.profiles.get(*index).and_then(whole_boundary)).collect::<Option<Vec<_>>>();
        if let Some(profiles) = identities {
            // Dynamic analytic offset groups need their own association identities.
            // Do not silently flatten a mixed selection into current active curve IDs.
            let mut dynamic = false;
            for profile in &profiles {
                for boundary in std::iter::once(&profile.outer).chain(&profile.holes) {
                    dynamic |= ss.sketch.offset_boundary_for_curves(boundary)?.is_some();
                }
            }
            // A whole-source pick names at most `MAX_SELECTIONS` profiles. A larger pick is saved
            // by its curves below, as a pick of that many circles is, instead of being refused
            // (#7715), when those curves name each of its profiles without a count of spans.
            // Where they do not (the offset of an ellipse), the pick is refused as before.
            let by_curves = checked.len() > MAX_SELECTIONS && checked.iter().all(|index| named_without_spans(ss, *index));
            if !dynamic && !by_curves && whole_profile_indices(ss, &profiles)? == checked {
                return Ok(ProfileSel::WholeBoundaries { profiles });
            }
        }
    }
    let mut associations = Vec::new();
    let mut loops = Vec::new();
    let mut offset_loops = Vec::new();
    let picked = checked.clone();
    for index in checked {
        let curves = &ss.profiles.get(index).ok_or_else(|| DocError::Invalid("profile index changed during capture".into()))?.outer_curves;
        if curves.is_empty() {
            return Ok(ProfileSel::Indices { indices: indices.to_vec() });
        }
        // Ordinary free-form loops retain one curve ID per exact span (unless
        // their curves alone name the profile, below). That historical multiset
        // is valid profile identity, but is not a candidate for the unique
        // reserved-role set of a topology-aware association.
        let association =
            if curves.iter().collect::<BTreeSet<_>>().len() == curves.len() { ss.sketch.offset_boundary_for_curves(curves)? } else { None };
        if let Some(id) = association {
            unique_profile(ss, curves)?;
            let offset = ss
                .sketch
                .offsets
                .iter()
                .filter_map(|offset| offset.topology.as_ref())
                .find(|topology| topology.id == id)
                .ok_or_else(|| DocError::Unknown(format!("offset association {id}")))?;
            loops.push(offset.roles.iter().map(|role| role.output.clone()).collect());
            offset_loops.push(true);
            associations.push(id);
        } else {
            if ss.profiles.iter().filter(|profile| same_ids(curves, &profile.outer_curves)).count() != 1 {
                // Twins: the curves can't tell them apart, the sides of those curves may (#22548).
                return Ok(sided_capture(ss, &picked).unwrap_or_else(|| ProfileSel::Indices { indices: indices.to_vec() }));
            }
            // A loop with a free curve (a conic, an ellipse, a spline) and no offset output whose
            // curves alone name its profile is saved as those curves, once each, as an analytic
            // loop is read: how many spans a free curve is flattened into follows its size, so a
            // span count saved with the loop would lose the pick when a parameter resizes the
            // sketch, although the same curves still bound one region. The counts are kept where
            // they are what tells the profile from another bounded by the same curves.
            loops.push(free_loop_curves(ss, index, curves).unwrap_or_else(|| curves.clone()));
            offset_loops.push(false);
        }
    }
    if associations.len() > MAX_SELECTIONS {
        return Err(DocError::Invalid("too many offset association profiles".into()));
    }
    if associations.len() == loops.len() {
        return Ok(ProfileSel::OffsetBoundaries { associations });
    }
    // Loops of offset associations keep their saved form alone: their roles are renamed by the
    // offset, so sides saved against today's names could name other curves later.
    let sides = picked_sides(ss, &picked, &loops, &offset_loops);
    Ok(ProfileSel::Curves { loops, sides, before_two_parts: false })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use cad_geom::det::DetMath;
    use cad_values::{Plane, Vec2};
    use serde_json::json;
    use solidcraft_sketch::{Sketch, find_profiles, solve};

    fn rounded_source(sketch: &mut Sketch, radius: f64) -> Vec<(String, bool)> {
        let endpoints = [
            Vec2::new(-37., -32. - radius),
            Vec2::new(37., -32. - radius),
            Vec2::new(37. + radius, -32.),
            Vec2::new(37. + radius, 32.),
            Vec2::new(37., 32. + radius),
            Vec2::new(-37., 32. + radius),
            Vec2::new(-37. - radius, 32.),
            Vec2::new(-37. - radius, -32.),
        ];
        let points: Vec<_> =
            endpoints.iter().enumerate().map(|(index, point)| sketch.add_point(*point, Some(&format!("source-p{index}"))).unwrap()).collect();
        let centers = [Vec2::new(37., -32.), Vec2::new(37., 32.), Vec2::new(-37., 32.), Vec2::new(-37., -32.)];
        for index in 0..8 {
            let id = format!("source-edge{index}");
            if index % 2 == 0 {
                sketch.add_line_pts(points[index], points[(index + 1) % 8], Some(&id)).unwrap();
            } else {
                let center = centers[index / 2];
                sketch
                    .add_arc(
                        center,
                        endpoints[index],
                        endpoints[(index + 1) % 8],
                        [None, Some(points[index]), Some(points[(index + 1) % 8])],
                        Some(&id),
                    )
                    .unwrap();
            }
        }
        for point in &mut sketch.points {
            point.fixed = true;
        }
        (0..8).map(|index| (format!("source-edge{index}"), true)).collect()
    }

    fn set_source_radius(sketch: &mut Sketch, radius: f64) {
        let points = [
            Vec2::new(-37., -32. - radius),
            Vec2::new(37., -32. - radius),
            Vec2::new(37. + radius, -32.),
            Vec2::new(37. + radius, 32.),
            Vec2::new(37., 32. + radius),
            Vec2::new(-37., 32. + radius),
            Vec2::new(-37. - radius, 32.),
            Vec2::new(-37. - radius, -32.),
        ];
        for (index, value) in points.into_iter().enumerate() {
            sketch.points.iter_mut().find(|point| point.id == format!("source-p{index}")).unwrap().pos = value;
        }
    }

    #[test]
    fn captured_sharp_offset_profile_survives_arc_resurrection_and_reopen() {
        let mut sketch = Sketch::new();
        let sources = rounded_source(&mut sketch, 1.);
        let created = sketch.add_convex_offset(sources, 1.4).unwrap();
        assert_eq!(created.curves.len(), 4);
        let mut document = crate::Document::new("selected logical inner boundary");
        let feature =
            document.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&document);
        let state = model.state();
        let solved = state.sketch(feature).unwrap();
        let index = unique_profile(solved, &created.curves).unwrap();
        let selection = capture_profile_selection(solved, &[index]).unwrap();
        assert_eq!(selection, ProfileSel::OffsetBoundaries { associations: vec![created.association.clone()] });
        let original_roles = solved.sketch.offsets[0].topology.as_ref().unwrap().roles.iter().map(|role| role.output.clone()).collect::<Vec<_>>();
        let sharp_area = crate::select_profiles(solved, &selection).unwrap()[0].area();
        assert!((sharp_area - 73.2 * 63.2).abs() < 1e-7, "{sharp_area}");
        document
            .add_feature(
                crate::FeatureKind::Extrude {
                    thin: None,
                    sketch: crate::SketchId(feature),
                    profiles: selection.clone(),
                    extent: crate::Extent {
                        convention: crate::ExtrudeConvention::LegacyPerSide,
                        distance: "2".into(),
                        direction: crate::Direction::Positive,
                        distance2: None,
                        start_offset: None,
                        symmetric_offset: false,
                        through_all: false,
                        second_follows_first: false,
                        through_all_to_corner: false,
                        through_all_by_direction: false,
                        taper: None,
                        taper2: None,
                        corner: Default::default(),
                        to: None,
                        to_offset: None,
                        from: None,
                        to_body_apart: false,
                        through_all2: false,
                        to2: None,
                        to_offset2: None,
                        from_level: false,
                        pick_clamped: false,
                        from_curved_level: false,
                        picked_placements: Vec::new(),
                        one_sided_direction: None,
                        to_ref: None,
                        from_ref: None,
                        to2_ref: None,
                        extend_to_face: false,
                        to_snapped_face: false,
                        to_next: false,
                    },
                    operation: crate::Operation::NewBody,
                    targets: vec![],
                },
                None,
            )
            .unwrap();
        model.evaluate(&document);
        let volume = solidcraft_kernel::measure(&model.state().bodies[0].body).unwrap().volume;
        assert!((volume - 2. * 73.2 * 63.2).abs() < 1e-6, "{volume}");
        let reopened = crate::Document::from_json(&document.to_json()).unwrap();
        assert_eq!(reopened, document);
        let mut cold = crate::Model::new();
        cold.evaluate(&reopened);
        assert!((solidcraft_kernel::measure(&cold.state().bodies[0].body).unwrap().volume - volume).abs() < 1e-6);
        let crate::FeatureKind::Sketch { sketch, .. } = &mut document.features[0].kind else { panic!("sketch") };
        set_source_radius(sketch, 2.);
        model.evaluate(&document);
        assert!(model.results.iter().all(|result| result.error.is_none()), "{:?}", model.results);
        let state = model.state();
        let solved = state.sketch(feature).unwrap();
        let active = solved.sketch.offset_boundary(&created.association).unwrap();
        assert_eq!(active, original_roles);
        let rounded_area = 75.2 * 65.2 - (4. - std::f64::consts::PI) * 0.6 * 0.6;
        assert!((crate::select_profiles(solved, &selection).unwrap()[0].area() - rounded_area).abs() < 1e-7);
        let volume = solidcraft_kernel::measure(&model.state().bodies[0].body).unwrap().volume;
        // Kernel volume integrates the curved display mesh; the analytic region above
        // checks the exact rounded geometry independently of that tessellation.
        assert!((volume - 2. * rounded_area).abs() < 0.002, "{volume}");
        assert!(
            crate::select_profiles(solved, &ProfileSel::Curves { loops: vec![created.curves.clone()], sides: Vec::new(), before_two_parts: false })
                .is_err(),
            "partial old active set must not expand after resurrection"
        );
        assert_eq!(
            profile_selection_indices(solved, &ProfileSel::Curves { loops: vec![original_roles], sides: Vec::new(), before_two_parts: false })
                .unwrap(),
            profile_selection_indices(solved, &selection).unwrap()
        );
        let reopened = crate::Document::from_json(&document.to_json()).unwrap();
        cold.evaluate(&reopened);
        assert!((solidcraft_kernel::measure(&cold.state().bodies[0].body).unwrap().volume - volume).abs() < 1e-5);
    }

    #[test]
    fn ordinary_profile_selection_keeps_legacy_large_and_duplicate_semantics() {
        let mut sketch = Sketch::new();
        sketch.add_circle(Vec2::new(0., 0.), 3., None, Some("circle")).unwrap();
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        let ss = SolvedSketch {
            feature: 1,
            name: "ordinary circle".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        assert_eq!(ss.profiles.len(), 1);
        let indices = vec![0; 600];
        let selection = ProfileSel::Indices { indices: indices.clone() };
        assert_eq!(profile_selection_indices(&ss, &selection).unwrap(), indices);
        assert_eq!(capture_profile_selection(&ss, &indices).unwrap(), selection);
        let points = ProfileSel::Points { points: vec![Vec2::new(0., 0.); 600] };
        assert_eq!(profile_selection_indices(&ss, &points).unwrap(), indices);
        let curves = ProfileSel::Curves { loops: vec![vec!["circle".into()]; 600], sides: Vec::new(), before_two_parts: false };
        let regions = crate::select_profiles(&ss, &curves).unwrap();
        assert_eq!(regions.len(), 600);
        assert!(regions.iter().all(|region| (region.area() - std::f64::consts::PI * 9.).abs() < 1e-9));
        assert!(profile_selection_indices(&ss, &ProfileSel::Indices { indices: vec![1] }).is_err());
    }

    /// An SVG-traced sketch can have hundreds of spline-bounded holes. The total curve
    /// budget still bounds the validator, and drawing fills keep their separate limit. #18759: an
    /// extrude of a disc with 129 holes drawn as splines was refused ("invalid whole-source profile
    /// holes or duplicate identity"); 129 and the report's 707 are accepted.
    #[test]
    fn whole_source_accepts_many_spline_holes_within_curve_budget() {
        let profile = |count: usize, edges: usize| WholeProfileBoundary {
            outer: vec!["outer".to_string()],
            holes: (0..count).map(|i| (0..edges).map(|edge| format!("h{i:04}-{edge:03}")).collect()).collect(),
        };
        assert_eq!(WHOLE_MAX_HOLES, 128, "the drawing-fill hole cap stays unchanged");
        for count in [128, 129, 707, MAX_MODEL_WHOLE_HOLES] {
            let large = profile(count, 4);
            validate_whole(std::slice::from_ref(&large)).unwrap_or_else(|e| panic!("{count} holes should be accepted: {e}"));
            let duplicate = validate_whole(&[large.clone(), large]).unwrap_err().to_string();
            assert!(duplicate.contains("duplicate identity"), "{duplicate}");
        }
        // What a pick accepts, a design reads back: the reader stopped at 128 holes, so a design
        // with such an extrude was saved and then refused as damaged.
        for count in [129, 707, MAX_MODEL_WHOLE_HOLES] {
            let saved = serde_json::to_string(&ProfileSel::WholeBoundaries { profiles: vec![profile(count, 4)] }).unwrap();
            crate::format::validate_profile_selection(&saved).unwrap_or_else(|e| panic!("{count} holes should be read back: {e}"));
        }
        let exceeded = validate_whole(&[profile(MAX_MODEL_WHOLE_HOLES + 1, 4)]).unwrap_err().to_string();
        assert!(exceeded.contains("1024 holes"), "{exceeded}");
        assert!(validate_whole(&[profile(MAX_MODEL_WHOLE_HOLES, 20)]).is_ok(), "20 curves per hole is far under the curve budget");
        let edges = MAX_WHOLE_CURVES / MAX_MODEL_WHOLE_HOLES + 1;
        let too_many_curves = validate_whole(&[profile(MAX_MODEL_WHOLE_HOLES, edges)]).unwrap_err().to_string();
        assert_eq!(too_many_curves, DocError::Invalid(WHOLE_PROFILE_TOO_MANY_CURVES.into()).to_string());
    }

    /// #7715: more than 128 profiles drawn with free curves (ellipses, splines, letters picked one
    /// by one) were refused in one pick: "whole-source profile selection needs bounded unique
    /// profiles". A whole-source pick names at most 128 profiles, so a larger pick is saved by its
    /// curves, as a pick of that many circles is.
    #[test]
    fn more_free_curve_profiles_than_a_whole_source_pick_names_are_saved_by_their_curves() {
        let count = MAX_SELECTIONS + 1;
        let mut sketch = Sketch::new();
        for k in 0..count {
            let centre = Vec2::new(10. * (k % 15) as f64, 10. * (k / 15) as f64);
            let c = sketch.add_point(centre, None).unwrap();
            let m = sketch.add_point(centre + Vec2::new(4., 0.), None).unwrap();
            sketch.add_curve(solidcraft_sketch::CurveKind::Ellipse { c, m, r: 2. }, Some(&format!("e{k:03}"))).unwrap();
        }
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        let ss = SolvedSketch {
            feature: 1,
            name: "S".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        assert_eq!(ss.profiles.len(), count);
        let all: Vec<usize> = (0..count).collect();
        // Up to the limit the pick names whole outlines, as before.
        let within = capture_profile_selection(&ss, &all[..MAX_SELECTIONS]).unwrap();
        assert!(matches!(&within, ProfileSel::WholeBoundaries { profiles } if profiles.len() == MAX_SELECTIONS), "{within:?}");
        // One more is saved by its curves, one ellipse a profile, and names the same profiles.
        let beyond = capture_profile_selection(&ss, &all).unwrap();
        let ProfileSel::Curves { loops, sides, .. } = &beyond else { panic!("{beyond:?}") };
        assert!(loops.len() == count && loops.iter().all(|curves| curves.len() == 1) && sides.is_empty(), "{beyond:?}");
        assert_eq!(profile_selection_indices(&ss, &beyond).unwrap(), all);
        let regions = crate::select_profiles(&ss, &beyond).unwrap();
        assert_eq!(regions.len(), count);
        assert!(regions.iter().all(|region| (region.area() - std::f64::consts::PI * 8.).abs() < 0.5), "each region is one 4 by 2 ellipse");
        // The saved pick is one a design reads back.
        crate::format::validate_profile_selection(&serde_json::to_string(&beyond).unwrap()).unwrap();
    }

    /// A pick past that limit is still refused when its curves would not name one of its profiles
    /// without a count of spans. The offset of an ellipse is saved by how many spans it is
    /// flattened into, and a resize changes that count and loses the pick (the legacy form in
    /// `periodic_offset_ring_whole_source_survives_adaptive_spans_and_reopen`).
    #[test]
    fn a_pick_past_the_whole_source_limit_is_not_saved_by_span_counts() {
        let mut sketch = Sketch::new();
        let major = sketch.add_point(Vec2::new(10., 0.), None).unwrap();
        let ellipse = sketch.add_curve(solidcraft_sketch::CurveKind::Ellipse { c: 0, m: major, r: 5. }, None).unwrap();
        sketch.add_freeform_offset(ellipse, true, -1.).unwrap();
        for k in 0..MAX_SELECTIONS {
            let centre = Vec2::new(30. + 10. * (k % 16) as f64, 10. * (k / 16) as f64);
            let c = sketch.add_point(centre, None).unwrap();
            let m = sketch.add_point(centre + Vec2::new(4., 0.), None).unwrap();
            sketch.add_curve(solidcraft_sketch::CurveKind::Ellipse { c, m, r: 2. }, None).unwrap();
        }
        let mut document = crate::Document::new("offset ring in a large pick");
        let feature =
            document.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&document);
        let state = model.state();
        let solved = state.sketch(feature).unwrap();
        assert_eq!(solved.profiles.len(), MAX_SELECTIONS + 2);
        // The ring between the ellipse and its offset, then the small ellipses.
        let ring = solved.profiles.iter().position(|profile| profile.region.contains(Vec2::new(10.5, 0.))).unwrap();
        let source = solved.profiles.iter().position(|profile| profile.region.contains(Vec2::new(0., 0.))).unwrap();
        let mut pick = vec![ring];
        pick.extend((0..solved.profiles.len()).filter(|index| *index != ring && *index != source));
        assert_eq!(pick.len(), MAX_SELECTIONS + 1);
        let within = capture_profile_selection(solved, &pick[..MAX_SELECTIONS]).unwrap();
        assert!(matches!(&within, ProfileSel::WholeBoundaries { profiles } if profiles.len() == MAX_SELECTIONS), "{within:?}");
        let beyond = capture_profile_selection(solved, &pick);
        assert!(matches!(&beyond, Err(DocError::Invalid(message)) if message.contains("whole-source")), "{beyond:?}");
    }

    #[test]
    fn a_whole_source_selection_loads_in_any_curve_order() {
        let ss = solved_square(&[]);
        assert_eq!(ss.profiles.len(), 1);
        let canonical = ProfileSel::WholeBoundaries {
            profiles: vec![WholeProfileBoundary { outer: ["a", "b", "c", "d"].map(str::to_string).to_vec(), holes: Vec::new() }],
        };
        assert_eq!(profile_selection_indices(&ss, &canonical).unwrap(), vec![0]);
        // The same loop written from another corner, or the other way round, names the same
        // region: a design saved that way opens instead of being refused as damaged (#6499).
        for order in [["b", "c", "d", "a"], ["d", "c", "b", "a"], ["c", "d", "a", "b"]] {
            let written = json!({"type":"whole_boundaries","profiles":[{"outer":order,"holes":[]}]});
            let loaded: ProfileSel = serde_json::from_value(written).unwrap();
            assert_eq!(loaded, canonical, "the loaded identity is canonical");
            assert_eq!(profile_selection_indices(&ss, &loaded).unwrap(), vec![0]);
            assert_eq!(crate::select_profiles(&ss, &loaded).unwrap().len(), 1);
        }
    }

    #[test]
    fn a_whole_source_profile_with_hundreds_of_curves_can_be_picked() {
        // The outline of a line of script text, or its offset, has hundreds of curves around one
        // profile. Picking it used to fail with "whole-source boundary exceeds its identity
        // budget" past 512 curves.
        let mut sketch = Sketch::new();
        let sides = 600;
        let points: Vec<_> = (0..sides)
            .map(|index| {
                let angle = std::f64::consts::TAU * index as f64 / sides as f64;
                sketch.add_point(Vec2::new(50. * angle.det_cos(), 50. * angle.det_sin()), None).unwrap()
            })
            .collect();
        for index in 0..sides {
            sketch.add_line_pts(points[index], points[(index + 1) % sides], Some(&format!("side{index:03}"))).unwrap();
        }
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        let ss = SolvedSketch {
            feature: 1,
            name: "S".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        assert_eq!(ss.profiles.len(), 1);
        let (outer, holes) = ss.profiles[0].whole_curve_boundaries().unwrap();
        assert_eq!(outer.len(), sides);
        let picked = ProfileSel::WholeBoundaries { profiles: vec![WholeProfileBoundary { outer, holes }] };
        assert_eq!(profile_selection_indices(&ss, &picked).unwrap(), vec![0]);
        // Past what a sketch may hold, the refusal says what to do in words the interface translates.
        let huge = (0..=MAX_WHOLE_LOOP_CURVES).map(|index| format!("c{index:06}")).collect::<Vec<_>>();
        let refused = ProfileSel::WholeBoundaries { profiles: vec![WholeProfileBoundary { outer: huge, holes: Vec::new() }] };
        assert_eq!(profile_selection_indices(&ss, &refused).unwrap_err().to_string(), WHOLE_PROFILE_TOO_MANY_CURVES);
    }

    fn solved_square(extra: &[(&str, [f64; 4])]) -> SolvedSketch {
        let mut sketch = Sketch::new();
        let corners = [Vec2::new(0., 0.), Vec2::new(10., 0.), Vec2::new(10., 10.), Vec2::new(0., 10.)];
        let points: Vec<_> = corners.iter().map(|corner| sketch.add_point(*corner, None).unwrap()).collect();
        for (index, id) in ["a", "b", "c", "d"].iter().enumerate() {
            sketch.add_line_pts(points[index], points[(index + 1) % 4], Some(id)).unwrap();
        }
        for (id, [x0, y0, x1, y1]) in extra {
            let p = sketch.add_point(Vec2::new(*x0, *y0), None).unwrap();
            let q = sketch.add_point(Vec2::new(*x1, *y1), None).unwrap();
            sketch.add_line_pts(p, q, Some(id)).unwrap();
        }
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        SolvedSketch { feature: 1, name: "S".into(), plane: Plane::XY, sketch, report, profiles, profiles_3d: Vec::new(), ends: Default::default() }
    }

    /// A closed polygon of lines `l1`.. drawn one after the other.
    fn solved_polygon(corners: &[[f64; 2]]) -> SolvedSketch {
        let mut sketch = Sketch::new();
        let points: Vec<_> = corners.iter().map(|c| sketch.add_point(Vec2::new(c[0], c[1]), None).unwrap()).collect();
        for index in 0..corners.len() {
            sketch.add_line_pts(points[index], points[(index + 1) % corners.len()], Some(&format!("l{}", index + 1))).unwrap();
        }
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        SolvedSketch { feature: 1, name: "S".into(), plane: Plane::XY, sketch, report, profiles, profiles_3d: Vec::new(), ends: Default::default() }
    }

    /// A pick of the whole polygon of `n` lines drawn counter-clockwise: the region lies left of each.
    fn left_of_all(n: usize, before_two_parts: bool) -> ProfileSel {
        let ids: Vec<String> = (1..=n).map(|i| format!("l{i}")).collect();
        let sided = ids.iter().map(|id| SidedCurve { curve: id.clone(), side: CurveSide::Left }).collect();
        ProfileSel::Curves { loops: vec![ids], sides: vec![sided], before_two_parts }
    }

    #[test]
    fn a_line_turned_past_a_corner_leaves_the_part_that_is_left_with_a_warning() {
        // The lowered end of a plate: the top edge now crosses the bottom edge, and the part
        // folded over below it carries the end line. Of the two parts only one lies on the saved sides.
        let plate = solved_polygon(&[[0., 0.], [20., 0.], [20., -5.], [0., 10.]]);
        let pick = left_of_all(4, false);
        let (indices, notes) = profile_selection_indices_lenient(&plate, &pick).unwrap();
        let area: f64 = crate::select_profiles(&plate, &pick).unwrap().iter().map(|region| region.area()).sum();
        assert!((area - 0.5 * 10.0 * (20.0 * 10.0 / 15.0)).abs() < 1e-6, "{area} {indices:?}");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("past a corner") && notes[0].contains("`l2`") && !notes[0].contains("`l4` turned"), "{}", notes[0]);
        // An older pick takes it the same way.
        let (_, older) = profile_selection_indices_lenient(&plate, &left_of_all(4, true)).unwrap();
        assert_eq!(older, notes);
        // A sketch that did not turn has no note.
        let straight = solved_polygon(&[[0., 0.], [20., 0.], [20., 10.], [0., 10.]]);
        assert!(profile_fallback_notes(&straight, &pick).is_empty());
    }

    #[test]
    fn a_region_with_two_parts_left_is_refused_for_a_new_pick_and_built_for_an_older_one() {
        let waist = [[60., 60.], [100., 60.], [74., 80.], [100., 100.], [60., 100.], [75., 80.]];
        let pulled = solved_polygon(&waist);
        let refused = profile_selection_indices_lenient(&pulled, &left_of_all(6, false)).unwrap_err().to_string();
        assert!(refused.contains("two parts") && refused.contains("pick again"), "{refused}");
        let (indices, notes) = profile_selection_indices_lenient(&pulled, &left_of_all(6, true)).unwrap();
        assert!(!indices.is_empty() && notes.iter().all(|n| n.contains("any more")), "{indices:?} {notes:?}");
        // Before the lines crossed, the same pick is found exactly.
        let apart = solved_polygon(&[[60., 60.], [100., 60.], [85., 80.], [100., 100.], [60., 100.], [75., 80.]]);
        assert!(profile_fallback_notes(&apart, &left_of_all(6, false)).is_empty());
    }

    #[test]
    fn a_new_pick_is_refused_the_same_however_an_edge_is_split() {
        // The same outline with the fifth edge cut in two: six lines and seven give the same answer.
        let six = [[10., 7.], [4., 8.], [3., 0.], [9., 7.], [9., 6.], [2., 6.]];
        let seven = [[10., 7.], [4., 8.], [3., 0.], [9., 7.], [9., 6.], [5.5, 6.], [2., 6.]];
        for (corners, n) in [(&six[..], 6), (&seven[..], 7)] {
            let sketch = solved_polygon(corners);
            let refused = profile_selection_indices_lenient(&sketch, &left_of_all(n, false)).unwrap_err().to_string();
            assert!(refused.contains("two parts") && refused.contains("pick again"), "{n} lines: {refused}");
        }
    }

    #[test]
    fn a_pick_that_shows_a_turn_is_told_from_one_that_does_not() {
        let before = solved_polygon(&[[0., 0.], [20., 0.], [20., 10.], [0., 10.]]);
        let after = solved_polygon(&[[0., 0.], [20., 0.], [20., -5.], [0., 10.]]);
        let pick = left_of_all(4, false);
        let turned = vec!["l2".to_string()];
        assert_eq!(pick_shows_turn(&before.sketch, &after.sketch, &pick, &turned), Some(true));
        assert_eq!(pick_shows_turn(&after.sketch, &before.sketch, &pick, &turned), Some(true), "the way back shows it too");
        assert_eq!(pick_shows_turn(&before.sketch, &before.sketch, &pick, &turned), Some(false), "no part is folded over before or after");
        assert_eq!(pick_shows_turn(&after.sketch, &after.sketch, &pick, &turned), Some(false), "folded over in both states is not shown");
        // Each turned line must show it: `l4` stays on the kept part, so naming it too fails the pick.
        let two = vec!["l2".to_string(), "l4".to_string()];
        assert_eq!(pick_shows_turn(&before.sketch, &after.sketch, &pick, &two), Some(false));
        assert_eq!(pick_shows_turn(&before.sketch, &after.sketch, &pick, &["other".to_string()]), None, "a line that is in no pick is not asked");
        let without = ProfileSel::Curves { loops: vec![vec!["l1".into(), "l2".into()]], sides: Vec::new(), before_two_parts: false };
        assert_eq!(pick_shows_turn(&before.sketch, &after.sketch, &without, &turned), None, "no saved sides, no tail");
    }

    #[test]
    fn a_split_loop_falls_back_to_its_pieces_only_when_evaluating() {
        let loops =
            ProfileSel::Curves { loops: vec![vec!["a".into(), "b".into(), "c".into(), "d".into()]], sides: Vec::new(), before_two_parts: false };
        let split = solved_square(&[("cut", [4., 0., 4., 10.])]);
        assert_eq!(split.profiles.len(), 2);
        assert!(profile_selection_indices(&split, &loops).is_err(), "a command's pick stays exact");
        let (indices, notes) = profile_selection_indices_lenient(&split, &loops).unwrap();
        assert_eq!(indices.len(), 2);
        assert!(notes[0].contains("cut by another curve now"), "{notes:?}");
        assert_eq!(profile_fallback_notes(&split, &loops), notes);
        let area: f64 = crate::select_profiles(&split, &loops).unwrap().iter().map(|region| region.area()).sum();
        assert!((area - 100.).abs() < 1e-9, "{area}");
        // Exact matches have no note; a loop sharing under half its curves matches nothing.
        let whole = solved_square(&[]);
        assert!(profile_fallback_notes(&whole, &loops).is_empty());
        let few = ProfileSel::Curves {
            loops: vec![vec!["a".into(), "x".into(), "y".into(), "z".into(), "w".into()]],
            sides: Vec::new(),
            before_two_parts: false,
        };
        assert!(crate::select_profiles(&whole, &few).is_err());
    }

    #[test]
    fn a_loop_whose_curves_are_all_deleted_is_left_out_only_when_evaluating() {
        let square = || vec!["a".to_string(), "b".into(), "c".into(), "d".into()];
        let ss = solved_square(&[]);
        // A circle saved as its two pieces, then deleted.
        let gone = vec!["e".to_string(), "e".into()];
        let both = ProfileSel::Curves { loops: vec![gone.clone(), square()], sides: Vec::new(), before_two_parts: false };
        assert!(profile_selection_indices(&ss, &both).is_err(), "a command's pick stays exact");
        let (indices, notes) = profile_selection_indices_lenient(&ss, &both).unwrap();
        assert_eq!(indices, vec![0]);
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0],
            "no profile of S is bounded by exactly `e` any more (each of those curves deleted or made construction); leaving it out of the feature"
        );
        assert_eq!(crate::profile_fallback_parts(&notes[0]).map(|note| note.kind), Some(crate::ProfileFallbackKind::Gone));
        assert_eq!(profile_fallback_notes(&ss, &both), notes);
        let mixed = ProfileSel::Mixed {
            picks: vec![
                ProfileSel::Curves { loops: vec![gone.clone()], sides: Vec::new(), before_two_parts: false },
                ProfileSel::Curves { loops: vec![square()], sides: Vec::new(), before_two_parts: false },
            ],
        };
        assert_eq!(profile_selection_indices_lenient(&ss, &mixed).unwrap().0, vec![0]);
        // Nothing left: the error for the deleted loop stands.
        let alone = ProfileSel::Curves { loops: vec![gone], sides: Vec::new(), before_two_parts: false };
        let error = crate::select_profiles(&ss, &alone).unwrap_err().to_string();
        assert!(error.contains("no profile of S is bounded by exactly the curves"), "{error}");
    }

    #[test]
    fn periodic_offset_ring_whole_source_survives_adaptive_spans_and_reopen() {
        let mut sketch = Sketch::new();
        let major = sketch.add_point(Vec2::new(10., 0.), None).unwrap();
        let ellipse = sketch.add_curve(solidcraft_sketch::CurveKind::Ellipse { c: 0, m: major, r: 5. }, None).unwrap();
        let first = sketch.add_freeform_offset(ellipse, true, -1.).unwrap();
        sketch.add_freeform_offset(first, true, -0.5).unwrap();
        let mut document = crate::Document::new("periodic offset ring multiset");
        let feature =
            document.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&document);
        let state = model.state();
        let solved = state.sketch(feature).unwrap();
        assert_eq!(solved.profiles.len(), 3);
        let (index, profile) = solved.profiles.iter().enumerate().min_by(|(_, a), (_, b)| a.area.total_cmp(&b.area)).unwrap();
        assert!(profile.outer_curves.len() > 1);
        assert_eq!(profile.outer_curves.iter().collect::<BTreeSet<_>>().len(), 1);
        assert!(solved.sketch.offset_boundary_for_curves(&profile.outer_curves).is_err(), "strict association identity still refuses repeated roles");
        let selection = capture_profile_selection(solved, &[index]).unwrap();
        assert!(matches!(&selection, ProfileSel::WholeBoundaries { profiles } if profiles.len() == 1 && profiles[0].holes.len() == 1));
        let legacy_spans = ProfileSel::Curves { loops: vec![profile.outer_curves.clone()], sides: Vec::new(), before_two_parts: false };
        assert_eq!(profile_selection_indices(solved, &legacy_spans).unwrap(), vec![index]);
        let legacy_roundtrip: ProfileSel = serde_json::from_str(&serde_json::to_string(&legacy_spans).unwrap()).unwrap();
        assert_eq!(legacy_roundtrip, legacy_spans, "ordinary legacy span multiplicities remain serialized exactly");
        assert_eq!(profile_selection_indices(solved, &selection).unwrap(), vec![index]);
        let selected = crate::select_profiles(solved, &selection).unwrap();
        assert_eq!(selected.len(), 1);
        assert!((selected[0].area() - profile.area).abs() < 1e-10);
        assert!(selected[0].contains(Vec2::new(11.25, 0.)));
        assert!(!selected[0].contains(Vec2::new(10.5, 0.)));
        assert!(!selected[0].contains(Vec2::new(11.75, 0.)));
        let saved = serde_json::to_string(&selection).unwrap();
        let reopened: ProfileSel = serde_json::from_str(&saved).unwrap();
        let reopened_doc = crate::Document::from_json(&document.to_json()).unwrap();
        let mut cold = crate::Model::new();
        cold.evaluate(&reopened_doc);
        let cold_state = cold.state();
        let regions = crate::select_profiles(cold_state.sketch(feature).unwrap(), &reopened).unwrap();
        assert_eq!(regions, selected);

        // An identical complete identity in two profiles is ambiguous, even when
        // their boundary geometry and graph coverage certificates are identical.
        let mut ambiguous = cold_state.sketch(feature).unwrap().clone();
        ambiguous.profiles.push(ambiguous.profiles[index].clone());
        assert!(profile_selection_indices(&ambiguous, &reopened).is_err());

        document
            .add_feature(
                crate::FeatureKind::Extrude {
                    thin: None,
                    sketch: crate::SketchId(feature),
                    profiles: selection.clone(),
                    extent: crate::Extent {
                        convention: crate::ExtrudeConvention::LegacyPerSide,
                        distance: "2".into(),
                        direction: crate::Direction::Positive,
                        distance2: None,
                        start_offset: None,
                        symmetric_offset: false,
                        through_all: false,
                        second_follows_first: false,
                        through_all_to_corner: false,
                        through_all_by_direction: false,
                        taper: None,
                        taper2: None,
                        corner: Default::default(),
                        to: None,
                        to_offset: None,
                        from: None,
                        to_body_apart: false,
                        through_all2: false,
                        to2: None,
                        to_offset2: None,
                        from_level: false,
                        pick_clamped: false,
                        from_curved_level: false,
                        picked_placements: Vec::new(),
                        one_sided_direction: None,
                        to_ref: None,
                        from_ref: None,
                        to2_ref: None,
                        extend_to_face: false,
                        to_snapped_face: false,
                        to_next: false,
                    },
                    operation: crate::Operation::NewBody,
                    targets: vec![],
                },
                None,
            )
            .unwrap();
        model.evaluate(&document);
        let initial_volume = solidcraft_kernel::measure(&model.state().bodies[0].body).unwrap().volume;
        // Kernel measurement integrates the curved mesh. Scale the established
        // periodic-ring tolerance (0.05 mm³ at height3) to this height2 extrusion.
        // Exact profile identity and cold/warm equality below remain strict.
        let volume_tolerance = 0.05 * 2. / 3.;
        assert!(
            (initial_volume - 2. * profile.area).abs() < volume_tolerance,
            "initial kernel volume {initial_volume}, analytic area {}",
            profile.area
        );
        let crate::FeatureKind::Sketch { sketch, .. } = &mut document.features[0].kind else { panic!("sketch") };
        sketch.points[major].pos.x = 12.;
        model.evaluate(&document);
        assert!(model.results.iter().all(|result| result.error.is_none()), "{:?}", model.results);
        let updated_state = model.state();
        let updated = updated_state.sketch(feature).unwrap();
        assert!(profile_selection_indices(updated, &legacy_spans).is_err(), "legacy tessellation-span multiplicity intentionally remains exact");
        let updated_index = profile_selection_indices(updated, &selection).unwrap()[0];
        let updated_region = &updated.profiles[updated_index].region;
        // Probe away from exact spline-span seams, using the independent analytic
        // ellipse point and unit outward gradient rather than a stored profile sample.
        let parameter = 0.2_f64;
        let source_point = Vec2::new(12. * parameter.det_cos(), 5. * parameter.det_sin());
        let normal = Vec2::new(parameter.det_cos() / 12., parameter.det_sin() / 5.).normalized().unwrap();
        let ring_point = source_point + normal * 1.25;
        assert!(updated_region.contains(ring_point));
        assert!(!updated_region.contains(source_point + normal * 0.5));
        assert!(!updated_region.contains(source_point + normal * 1.75));
        let updated_volume = solidcraft_kernel::measure(&updated_state.bodies[0].body).unwrap().volume;
        assert!(updated_volume > initial_volume);
        assert!(
            (updated_volume - 2. * updated_region.area()).abs() < volume_tolerance,
            "updated kernel volume {updated_volume}, analytic area {}",
            updated_region.area()
        );
        let reopened_document = crate::Document::from_json(&document.to_json()).unwrap();
        cold.evaluate(&reopened_document);
        assert!(cold.results.iter().all(|result| result.error.is_none()));
        assert!((solidcraft_kernel::measure(&cold.state().bodies[0].body).unwrap().volume - updated_volume).abs() < 1e-6);

        // A new hole is a semantic boundary change, not the old ring. Whole-source
        // identities include holes and must not silently absorb the new material cutout.
        let crate::FeatureKind::Sketch { sketch, .. } = &mut document.features[0].kind else { panic!("sketch") };
        sketch.add_circle(ring_point, 0.1, None, Some("new-hole")).unwrap();
        model.evaluate(&document);
        let changed = model.state();
        assert!(profile_selection_indices(changed.sketch(feature).unwrap(), &selection).is_err());
        assert!(model.results.last().unwrap().error.is_some());
    }
    fn square_with_a_side_off(by: f64) -> (Sketch, solidcraft_sketch::Profile) {
        let mut sketch = Sketch::new();
        let corners = [Vec2::new(0., 0.), Vec2::new(20., 0.), Vec2::new(20., 10.), Vec2::new(0., 10.)];
        let points: Vec<_> =
            corners.iter().enumerate().map(|(index, corner)| sketch.add_point(*corner, Some(&format!("p{index}"))).unwrap()).collect();
        for index in 0..4 {
            sketch.add_line_pts(points[index], points[(index + 1) % 4], Some(&format!("e{index}"))).unwrap();
        }
        let profile = find_profiles(&sketch).into_iter().next().unwrap();
        // The curve `e1` (the right side) is carried `by` mm off the piece the region builder cut from it.
        for point in &mut sketch.points {
            if point.id == "p1" || point.id == "p2" {
                point.pos = Vec2::new(20. + by, point.pos.y);
            }
        }
        (sketch, profile)
    }

    /// A curve whose piece lies on no curve to the tolerance gets no side, and is not on the other
    /// side either: the curves the region builder named for the other pieces keep theirs.
    #[test]
    fn a_curve_with_a_piece_that_cannot_be_told_is_left_out_whole() {
        let (sketch, profile) = square_with_a_side_off(0.1);
        let sides = piece_sides(&sketch, &profile).unwrap();
        assert!(!sides.contains_key("e1"), "{sides:?}");
        assert_eq!(sides.len(), 3, "{sides:?}");
        // A straight piece that is only a hair off is told, on its own side.
        let (sketch, profile) = square_with_a_side_off(2e-4);
        assert!(piece_sides(&sketch, &profile).unwrap().contains_key("e1"));
    }
}
