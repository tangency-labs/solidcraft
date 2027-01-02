//! Exact profile references through analytic offset topology transitions.
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

use crate::document::numbered_id;
use crate::{CurveSide, DocError, Loop3d, ProfileSel, Result, SidedCurve, SketchId, SolvedSketch, WholeProfileBoundary};

const MAX_SELECTIONS: usize = 128;
/// Grid cells picked together can number in the hundreds (#33081). Only references
/// that record curve sides use this limit, also read by the command schema.
pub const MAX_SIDED_PROFILES: usize = 1024;
pub(crate) const MAX_SIDED_LOOP_CURVES: usize = 512;
/// Keep the previous worst case (128 loops of 512 curves) for the selection as a whole.
pub(crate) const MAX_SIDED_CURVES: usize = 65_536;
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

/// The sketch's curves that bound profiles, each with the link that draws it.
type LinkOf<'a> = std::collections::HashMap<&'a str, Option<&'a str>>;

fn links_of_curves(ss: &SolvedSketch) -> LinkOf<'_> {
    let mut links = LinkOf::new();
    for curve in ss.sketch.curves.iter().filter(|curve| !curve.construction && !curve.centerline) {
        links.entry(curve.id.as_str()).or_insert(curve.link.as_deref());
    }
    links
}

/// The complete loop that a projection now draws in place of the saved loop `saved`, some of whose
/// curves it no longer draws: a release that projects a face's edge as one curve instead of
/// several, or an edit of the face, gives its outline other curves (#15629). It is the only loop
/// in `now` drawn wholly by one projection and holding every curve left of the saved one, all of
/// them that projection's too. `None` where any of that is in doubt.
fn projected_again<'a>(ss: &SolvedSketch, links: &LinkOf<'_>, saved: &[String], now: &BTreeSet<&'a Vec<String>>) -> Option<&'a Vec<String>> {
    let link_of = |id: &String| links.get(id.as_str()).copied();
    let left: BTreeSet<&String> = saved.iter().filter(|id| link_of(id).is_some()).collect();
    if left.len() == saved.len() {
        return None;
    }
    let link = link_of(left.first()?)??;
    let projects = |link: &solidcraft_sketch::Link| link.kind == solidcraft_sketch::LinkKind::Project && !link.lost;
    if !ss.sketch.links.iter().any(|l| l.id == link && projects(l)) || left.iter().any(|id| link_of(id) != Some(Some(link))) {
        return None;
    }
    let holds_what_is_left = |l: &Vec<String>| l.iter().filter(|id| left.contains(id)).count() == left.len();
    let mut fits = now.iter().filter(|l| holds_what_is_left(l) && l.iter().all(|id| link_of(id) == Some(Some(link))));
    let found = fits.next()?;
    fits.next().is_none().then_some(*found)
}

/// The saved boundary `identity` with each loop that a projection draws again named as it is now
/// ([`projected_again`]). `None` where no loop is.
fn with_projections_now(
    ss: &SolvedSketch,
    links: &LinkOf<'_>,
    identity: &WholeProfileBoundary,
    current: &[Option<WholeProfileBoundary>],
) -> Option<WholeProfileBoundary> {
    let now: BTreeSet<&Vec<String>> = current.iter().flatten().flat_map(|b| std::iter::once(&b.outer).chain(&b.holes)).collect();
    let renamed = |saved: &Vec<String>| {
        let again = if now.contains(saved) { None } else { projected_again(ss, links, saved, &now) };
        again.unwrap_or(saved).clone()
    };
    let mut holes: Vec<Vec<String>> = identity.holes.iter().map(renamed).collect();
    holes.sort();
    let boundary = WholeProfileBoundary { outer: renamed(&identity.outer), holes };
    (boundary != *identity).then_some(boundary)
}

/// Lenient evaluation of [`ProfileSel::WholeBoundaries`] (#35262): matches exact complete
/// boundaries first; when a non-offset profile's outer boundary no longer exists after a sketch
/// edit (trimmed, split, or cut by a chord line), falls back via [`fallback_loop`] with a
/// localized warning note just like [`ProfileSel::Curves`]. A loop that a projection draws with
/// other curves now is that loop ([`projected_again`]). Offset outputs and other hole-only changes
/// remain strictly exact.
fn whole_profile_indices_lenient(
    ss: &SolvedSketch,
    profiles: &[WholeProfileBoundary],
    notes: &mut Vec<String>,
    gone: &mut Option<DocError>,
    starts: &mut Vec<usize>,
) -> Result<Vec<usize>> {
    validate_whole(profiles)?;
    let current = ss.profiles.iter().map(whole_boundary).collect::<Vec<_>>();
    let links = std::cell::OnceCell::new();
    let mut indices = Vec::new();
    for identity in profiles {
        starts.push(indices.len());
        let mut matches = current.iter().enumerate().filter(|(_, candidate)| candidate.as_ref() == Some(identity));
        if let Some((index, _)) = matches.next() {
            if matches.next().is_some() {
                return Err(DocError::Invalid(format!("ambiguous complete source profile in {}", ss.name)));
            }
            if !indices.contains(&index) {
                indices.push(index);
            }
            continue;
        }
        let has_offset_curve = std::iter::once(&identity.outer)
            .chain(&identity.holes)
            .flatten()
            .any(|id| is_offset_output(&ss.sketch, id) || is_freeform_offset_output(&ss.sketch, id));
        if has_offset_curve {
            return Err(DocError::Unknown(format!("complete source profile in {}", ss.name)));
        }
        if let Some(renamed) = with_projections_now(ss, links.get_or_init(|| links_of_curves(ss)), identity, &current) {
            let mut matches = current.iter().enumerate().filter(|(_, candidate)| candidate.as_ref() == Some(&renamed));
            if let (Some((index, _)), None) = (matches.next(), matches.next()) {
                let note = format!("a projection in {} draws a picked profile's outline with other curves now; using that outline", ss.name);
                if !notes.contains(&note) {
                    notes.push(note);
                }
                if !indices.contains(&index) {
                    indices.push(index);
                }
                continue;
            }
        }
        if loop_is_gone(&ss.sketch, &identity.outer) {
            notes.push(format!(
                "no profile of {} is bounded by exactly {} any more (each of those curves deleted or made construction); leaving it out of the feature",
                ss.name,
                quoted(&identity.outer)
            ));
            gone.get_or_insert_with(|| DocError::Unknown(format!("complete source profile in {}", ss.name)));
            continue;
        }
        // More or fewer copies in a sketch pattern, around the profile or as its holes: the same
        // region. Only new copies are nothing to say; saved curves that are gone are.
        let same = match solidcraft_sketch::profile_by_curves(&ss.profiles, &identity.outer) {
            Ok(index) => (!ss.sketch.patterns.is_empty()).then(|| (index, Vec::new())),
            Err(solidcraft_sketch::CurvePick::Missing) => same_but_pattern_count(ss, &identity.outer, None),
            Err(solidcraft_sketch::CurvePick::Ambiguous(_)) => None,
        };
        let same = same.and_then(|(index, mut gone)| {
            gone.extend(same_holes_but_pattern_count(ss, &identity.holes, index, gone.is_empty())?);
            Some((index, gone))
        });
        if let Some((index, gone)) = same {
            if !gone.is_empty() {
                let saved: Vec<String> = std::iter::once(&identity.outer).chain(&identity.holes).flatten().cloned().collect();
                notes.push(fewer_curves_note(ss, &saved, &gone));
            }
            if !indices.contains(&index) {
                indices.push(index);
            }
            continue;
        }
        // If the outer loop itself still uniquely matches a profile, only the holes changed
        // (e.g. a new hole drawn inside the boundary); keep hole-set identity strict.
        if solidcraft_sketch::profile_by_curves(&ss.profiles, &identity.outer).is_ok() {
            return Err(DocError::Unknown(format!("complete source profile in {}", ss.name)));
        }
        let Some((found, note)) = fallback_loop(ss, &identity.outer, &StaysOut::default()) else {
            return Err(DocError::Unknown(format!("complete source profile in {}", ss.name)));
        };
        if !identity.holes.is_empty() {
            let mut holes = Vec::new();
            for index in &found {
                let Some(piece_holes) = ss.profiles.get(*index).and_then(solidcraft_sketch::Profile::whole_hole_boundaries) else {
                    return Err(DocError::Unknown(format!("complete source profile in {}", ss.name)));
                };
                holes.extend(piece_holes.iter().cloned());
            }
            holes.sort();
            if holes != identity.holes {
                return Err(DocError::Unknown(format!("complete source profile in {}", ss.name)));
            }
        }
        notes.push(note);
        for index in found {
            if !indices.contains(&index) {
                indices.push(index);
            }
        }
    }
    Ok(indices)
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

/// Each planar 3D loop's outer boundary as a set of curves, in the order the loops are listed.
fn loop_boundaries(ss: &SolvedSketch) -> Vec<BTreeSet<&str>> {
    ss.profiles_3d.iter().map(|p| p.outer_curves.iter().map(String::as_str).collect()).collect()
}

/// Whether one of two boundaries has all the curves of the other.
fn within(a: &BTreeSet<&str>, b: &BTreeSet<&str>) -> bool {
    !a.is_empty() && !b.is_empty() && (a.is_subset(b) || b.is_subset(a))
}

/// The curves that name the 3D loops at `indices`, to save with a patch; empty when the sketch
/// lacks one of them.
pub fn capture_patch_loops(ss: &SolvedSketch, indices: &[usize]) -> Vec<Loop3d> {
    let now = loop_boundaries(ss);
    let mut last = BTreeMap::new();
    let ids = ss.sketch.curves.iter().map(|c| c.id.as_str()).chain(ss.sketch.wires.iter().map(|w| w.id.as_str()));
    for (letters, n) in ids.filter_map(numbered_id) {
        let highest = last.entry(letters.to_string()).or_insert(n);
        *highest = n.max(*highest);
    }
    let named = indices.iter().map(|&i| {
        let curves = now.get(i)?;
        let nth = now.iter().take(i).filter(|other| *other == curves).count();
        let exact = now.iter().enumerate().any(|(k, other)| k != i && within(other, curves));
        let curves = curves.iter().map(|id| id.to_string()).collect();
        Some(Loop3d { sketch: SketchId(ss.feature), index: i, curves, nth, exact, last: last.clone() })
    });
    named.collect::<Option<Vec<_>>>().unwrap_or_default()
}

/// Where a patch's 3D loops are in the sketch's list now: one entry per index in `indices`, `None`
/// for a loop that is gone. `saved` names the loops by their curves; an index it has no curves for
/// (a design saved or edited by a release before them) stands.
///
/// A loop bounded by exactly the saved curves is it. Failing that, the only loop that has all of
/// them and more (a corner was rounded), or only curves among them (the rounding was taken out),
/// unless such a loop was there beside it from the start (`Loop3d::exact`). Failing that too, the
/// only one [`drawn_again`] with new sides. Anything less could be a neighbour that shares a side,
/// so it is never taken. Where most or all sides are new, the one loop that fits may still be
/// another one drawn since: it is taken, as 0.72.0 rebuilt most of these by the index, and
/// [`patch_loop_mostly_new`] tells, so that the patch says so. It is not taken where it is already
/// another loop of the same patch.
pub fn patch_loops(ss: &SolvedSketch, indices: &[usize], saved: &[Loop3d]) -> Vec<Option<usize>> {
    let now = loop_boundaries(ss);
    let only = |test: &dyn Fn(&BTreeSet<&str>) -> bool| {
        let mut fits = now.iter().enumerate().filter(|(_, l)| test(l)).map(|(i, _)| i);
        (fits.next(), fits.next().is_some())
    };
    let find = |want: &Loop3d| {
        let curves: BTreeSet<&str> = want.curves.iter().map(String::as_str).collect();
        if curves.is_empty() {
            return None;
        }
        let mut same = now.iter().enumerate().filter(|(_, l)| **l == curves).map(|(i, _)| i).peekable();
        if same.peek().is_some() {
            return same.nth(want.nth);
        }
        let near = if want.exact { (None, false) } else { only(&|l| within(l, &curves)) };
        let left = curves_left(ss, &curves);
        match near {
            (None, _) => match only(&|l| drawn_again(want, &curves, &left, l)) {
                (found, false) => found,
                _ => None,
            },
            (found, false) => found,
            _ => None,
        }
    };
    let named = |k: usize, i: usize| saved.get(k).filter(|l| l.names(ss.feature, i));
    let at = |(k, &i): (usize, &usize)| match named(k, i) {
        Some(named) => find(named),
        None => (i < now.len()).then_some(i),
    };
    let found: Vec<Option<usize>> = indices.iter().enumerate().map(at).collect();
    // One loop drawn since is not two of the patch's.
    let twice = |k: usize, at: usize| found.iter().enumerate().any(|(other, f)| other != k && *f == Some(at));
    let unsure = |k: usize, at: usize| indices.get(k).and_then(|&i| named(k, i)).is_some_and(|l| patch_loop_mostly_new(ss, l, at));
    found.iter().enumerate().map(|(k, f)| f.filter(|&at| !(twice(k, at) && unsure(k, at)))).collect()
}

/// Those of `curves` the sketch still has, other than as construction.
fn curves_left<'a>(ss: &SolvedSketch, curves: &BTreeSet<&'a str>) -> BTreeSet<&'a str> {
    let drawn = ss.sketch.curves.iter().filter(|c| !c.construction).map(|c| c.id.as_str());
    let drawn: BTreeSet<&str> = drawn.chain(ss.sketch.wires.iter().map(|w| w.id.as_str())).collect();
    curves.iter().copied().filter(|id| drawn.contains(id)).collect()
}

/// Whether `now` is the loop saved as `want` with some of its sides deleted and drawn again: it has
/// every saved curve (`curves`) the sketch still has (`left`), and its other sides were all drawn
/// since. A neighbour from before has a side from before; one drawn since lacks the saved curves it
/// does not share.
fn drawn_again(want: &Loop3d, curves: &BTreeSet<&str>, left: &BTreeSet<&str>, now: &BTreeSet<&str>) -> bool {
    let mut others = now.difference(curves).peekable();
    left.is_subset(now) && others.peek().is_some() && others.all(|id| want.is_newer(id))
}

/// Whether loop `found` of the sketch, which [`patch_loops`] took for the one saved, has new sides and
/// fewer than half of the saved ones are left: then it may be another loop.
pub fn patch_loop_mostly_new(ss: &SolvedSketch, saved: &Loop3d, found: usize) -> bool {
    let curves: BTreeSet<&str> = saved.curves.iter().map(String::as_str).collect();
    2 * curves_left(ss, &curves).len() < curves.len() && loop_boundaries(ss).get(found).is_some_and(|l| !l.is_subset(&curves))
}

/// What a feature's profile selection falls back to when evaluated: one note per curve loop that
/// no longer bounds a profile exactly; empty when everything matched exactly (or nothing did).
pub fn profile_fallback_notes(ss: &SolvedSketch, selection: &ProfileSel) -> Vec<String> {
    if !matches!(
        selection,
        ProfileSel::Curves { .. } | ProfileSel::WholeBoundaries { .. } | ProfileSel::SidedCurves { .. } | ProfileSel::Mixed { .. }
    ) || profile_selection_indices(ss, selection).is_ok()
    {
        return Vec::new();
    }
    profile_selection_indices_lenient(ss, selection).map(|(_, notes)| notes).unwrap_or_default()
}

/// The profiles a solid feature takes when `profiles` is left out: even-odd nesting over what was
/// drawn, so a loop inside an outline is its hole and a loop inside that hole is material again
/// (#5172), and a gap that crossing loops close off without holding it stays out (#19963) unless an
/// outline holds them, where it is that outline's material ([`material_profiles`]).
/// Projected reference geometry neither adds to it nor cuts it, as for `All` (#15521), unless
/// the drawn curves make no profile. Without nesting or gaps this is `All`, and so it is for a
/// sketch past the limits the nesting is worked out within, as before. Otherwise the material
/// profiles, by index where they are the solved sketch's own profiles and by their outer curves
/// where projected references cut the drawn profiles into more; [`ProfileSel::DrawnMaterialFilled`]
/// where no such name finds them again.
///
/// A feature saves [`ProfileSel::DrawnMaterialFilled`] for this, so the pick is worked out again from
/// the sketch on every evaluation and follows an outline drawn again with new curves (#33362).
pub fn default_profile_selection(ss: &SolvedSketch) -> ProfileSel {
    default_profile_selection_within(ss, MAX_DEFAULT_PROFILES, true)
}

/// The most profiles whose nesting a feature made without `profiles` works out.
const MAX_DEFAULT_PROFILES: usize = 10_000;

/// [`default_profile_selection`] for a sketch of at most `max_profiles` drawn profiles, with the
/// gap search's own curve limit (`gap_limit`) or none.
fn default_profile_selection_within(ss: &SolvedSketch, max_profiles: usize, gap_limit: bool) -> ProfileSel {
    let (ps, searched) = drawn_geometry(ss);
    if ps.len() > max_profiles {
        return ProfileSel::All;
    }
    let sketch = searched.as_ref().unwrap_or(&ss.sketch);
    let gaps = if gap_limit { solidcraft_sketch::enclosed_gaps(sketch, &ps) } else { solidcraft_sketch::every_enclosed_gap(sketch, &ps, true) };
    let Some(material) = material_of(ss, &ps, &gaps) else { return ProfileSel::All };
    // Profiles of the solved sketch itself are named by index; drawn profiles of a sketch with
    // projected references by curves.
    let same = ps.len() == ss.profiles.len() && ps.iter().zip(&ss.profiles).all(|(a, b)| a.outer_curves == b.outer_curves);
    let sel = if same {
        let indices = ps.iter().enumerate().filter(|(_, p)| material.iter().any(|m| std::ptr::eq(*m, *p))).map(|(i, _)| i).collect();
        ProfileSel::Indices { indices }
    } else {
        let loops = material.iter().map(|p| p.outer_curves.clone()).collect();
        ProfileSel::Curves { loops, sides: Vec::new(), holes: hole_lists(material.iter().copied()), beside: Vec::new() }
    };
    match profile_selection_indices(ss, &sel) {
        Ok(found) if found.len() == material.len() && material.iter().all(|p| !p.outer_curves.is_empty()) => sel,
        _ => ProfileSel::DrawnMaterialFilled,
    }
}

/// The profiles the default pick works from, and the sketch they were found in where that is not
/// `ss.sketch`: what was drawn, found with the projected references left out (so the gaps are
/// looked for among the drawn loops alone, and a projected edge meeting a drawn corner never
/// hides one), or the solved profiles, references and all, where nothing drawn makes one.
fn drawn_geometry(ss: &SolvedSketch) -> (Vec<solidcraft_sketch::Profile>, Option<solidcraft_sketch::Sketch>) {
    let drawn_only = solidcraft_sketch::drawn_sketch(&ss.sketch);
    let drawn = solidcraft_sketch::find_profiles(drawn_only.as_ref().unwrap_or(&ss.sketch));
    if drawn.is_empty() { (ss.profiles.clone(), None) } else { (drawn, drawn_only) }
}

/// The material of `ps` (the drawn profiles, `gaps` theirs): `None` where that is every profile
/// "every profile" takes (no loop inside another and no gap, or text, whose counters `All` keeps
/// as holes too).
fn material_of<'a>(ss: &SolvedSketch, ps: &'a [solidcraft_sketch::Profile], gaps: &[bool]) -> Option<Vec<&'a solidcraft_sketch::Profile>> {
    if ps.iter().all(|p| p.region.holes.is_empty()) && !gaps.iter().any(|g| *g) {
        return None;
    }
    let material = material_profiles(ps, gaps);
    let all = solidcraft_sketch::without_text_counters(&ss.sketch, ps.to_vec());
    if material.iter().map(|p| &p.outer_curves).eq(all.iter().map(|p| &p.outer_curves)) {
        return None;
    }
    Some(material)
}

/// What a saved default pick ([`ProfileSel::is_drawn_material`]) takes on a rebuild: the rule of
/// [`default_profile_selection`] with no limit, so that a sketch growing past one never changes
/// which regions are holes, and with no naming, so that the regions are the same whether or not
/// curve ids find them (#33362).
pub(crate) enum DrawnPick {
    /// Every profile, as [`ProfileSel::All`] takes it.
    Every,
    /// The drawn material profiles, as they are.
    Material(Vec<solidcraft_sketch::Profile>),
}

pub(crate) fn drawn_pick(ss: &SolvedSketch, selection: &ProfileSel) -> DrawnPick {
    let (ps, searched) = drawn_geometry(ss);
    let fill_twice_covered = *selection != ProfileSel::DrawnMaterial;
    let gaps = solidcraft_sketch::every_enclosed_gap(searched.as_ref().unwrap_or(&ss.sketch), &ps, fill_twice_covered);
    match material_of(ss, &ps, &gaps) {
        None => DrawnPick::Every,
        Some(material) => DrawnPick::Material(material.into_iter().cloned().collect()),
    }
}

/// The profiles of `ss` that make up what "every profile" builds ([`crate::select_profiles`] with
/// [`ProfileSel::All`]): what was drawn, projected reference geometry only where the drawn curves
/// make no profile, letters without their counters. Used for the default pick once the sketch has
/// no loop inside another (#33362), so its regions in an editor and a preview are the ones the
/// feature builds.
fn drawn_profile_indices(ss: &SolvedSketch) -> Vec<usize> {
    let drawn = solidcraft_sketch::find_drawn_profiles(&ss.sketch);
    let chosen = solidcraft_sketch::without_text_counters(&ss.sketch, if drawn.is_empty() { ss.profiles.clone() } else { drawn });
    profiles_inside(ss, &chosen)
}

/// The profiles of `ss` whose inside lies in one of `regions`: drawn profiles are found without
/// projected references, so they are not entries of `ss.profiles`, and this also takes every
/// piece of a drawn region that a projected edge cuts in two (#15521).
pub(crate) fn profiles_inside(ss: &SolvedSketch, regions: &[solidcraft_sketch::Profile]) -> Vec<usize> {
    ss.profiles
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            let probe = p.region.interior_point();
            regions.iter().any(|d| d.contains(probe))
        })
        .map(|(i, _)| i)
        .collect()
}

/// The profiles of `ps` that are material. With no `gaps` flag set, those inside an even number
/// of the others' holes. A gap (`gaps`, by index; none when empty) is a region inside none of the
/// drawn loops that close it off: empty on its own, and part of the material around it where an
/// outline holds those loops (#19963, #37589). So is a region that holes touching only at their
/// corners close off ([`enclosed_between`]). Such a region adds no level of nesting: a loop drawn
/// inside one that is material is a hole in it.
pub fn material_profiles<'a>(ps: &'a [solidcraft_sketch::Profile], gaps: &[bool]) -> Vec<&'a solidcraft_sketch::Profile> {
    // Only a profile with holes has others inside it: each hole's polyline (as `Loop2::contains`
    // builds it) and box once, by the profile it is a hole of.
    let holes: Vec<(usize, Vec<_>)> = ps
        .iter()
        .enumerate()
        .filter(|(_, other)| !other.region.holes.is_empty())
        .map(|(owner, other)| {
            let rings = other
                .region
                .holes
                .iter()
                .map(|hole| {
                    let ring = hole.polyline(1e-3);
                    let bounds = ring.bounds();
                    (ring, bounds)
                })
                .collect();
            (owner, rings)
        })
        .collect();
    // The profiles whose holes each profile lies in.
    let around: Vec<Vec<usize>> = ps
        .iter()
        .map(|p| {
            let probe = p.region.interior_point();
            holes
                .iter()
                .filter(|(_, of)| of.iter().any(|(ring, bounds)| bounds.contains(probe) && ring.contains(probe)))
                .map(|(owner, _)| *owner)
                .collect()
        })
        .collect();
    let between = if gaps.is_empty() { Vec::new() } else { enclosed_between(ps, &around, gaps) };
    let flagged = |flags: &[bool], i: usize| flags.get(i).copied().unwrap_or(false);
    // Outermost first, so that every profile around one is decided before it.
    let mut order: Vec<usize> = (0..ps.len()).collect();
    order.sort_by_key(|i| around.get(*i).map_or(0, Vec::len));
    let mut filled = vec![false; ps.len()];
    let mut material = vec![false; ps.len()];
    for i in order {
        let Some(of) = around.get(i) else { continue };
        let odd = of.iter().filter(|owner| !flagged(&filled, **owner)).count() % 2 == 1;
        let enclosed = flagged(gaps, i) || flagged(&between, i);
        if let Some(slot) = material.get_mut(i) {
            *slot = odd == enclosed;
        }
        if let Some(slot) = filled.get_mut(i) {
            *slot = odd && enclosed;
        }
    }
    ps.iter().zip(material).filter(|(_, m)| *m).map(|(p, _)| p).collect()
}

/// The curves of profile `i`'s outer loop, where it runs along whole curves only.
fn outer_curve_set(ps: &[solidcraft_sketch::Profile], i: usize) -> Option<BTreeSet<&str>> {
    Some(ps.get(i)?.whole_outer_curves()?.iter().map(String::as_str).collect())
}

/// The regions that holes touching only at their corners close off inside a plate, as four squares
/// in a ring do (#37589): four curve ends meet at such a corner, so no drawn loop says which side
/// is the hole. Such a region lies in a hole of a plate (`around`, the profiles whose holes hold
/// each profile) and every curve of it also bounds a region on the outline, one that has a curve no
/// other region has. Those regions on the outline share no curve among themselves: separate holes
/// all round it. Regions joined by shared curves are judged together, so one hole drawn split in
/// two says nothing about another. Only whole curves count, so a region that crossing curves cut
/// out is left to the drawn loops (`gaps`).
fn enclosed_between(ps: &[solidcraft_sketch::Profile], around: &[Vec<usize>], gaps: &[bool]) -> Vec<bool> {
    let depth = |i: usize| around.get(i).map_or(0, Vec::len);
    // The regions directly in each plate's holes: a plate is material by nesting alone.
    let mut inside: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, of) in around.iter().enumerate() {
        if let Some(&plate) = of.iter().max_by_key(|owner| depth(**owner))
            && depth(plate) % 2 == 0
            && !gaps.get(plate).copied().unwrap_or(false)
        {
            inside.entry(plate).or_default().push(i);
        }
    }
    let mut found = vec![false; ps.len()];
    for regions in inside.into_values() {
        // How many of the regions each curve bounds, and which of them are joined by one.
        let mut joined: Vec<usize> = (0..regions.len()).collect();
        let mut used: std::collections::BTreeMap<&str, (usize, usize)> = std::collections::BTreeMap::new();
        for (k, i) in regions.iter().enumerate() {
            let curves: BTreeSet<&str> = ps.get(*i).into_iter().flat_map(|p| &p.outer_curves).map(String::as_str).collect();
            for id in curves {
                let (first, count) = used.entry(id).or_insert((k, 0));
                *count += 1;
                let (a, b) = (root(&mut joined, *first), root(&mut joined, k));
                if let Some(slot) = joined.get_mut(b) {
                    *slot = a;
                }
            }
        }
        let outer = |id: &str| used.get(id).is_some_and(|(_, count)| *count == 1);
        // The curves of the regions on the outline, and the joined sets where two of them share one.
        let mut ring: BTreeSet<&str> = BTreeSet::new();
        let mut split: BTreeSet<usize> = BTreeSet::new();
        for (k, i) in regions.iter().enumerate() {
            let Some(curves) = outer_curve_set(ps, *i).filter(|c| c.iter().any(|id| outer(id))) else { continue };
            for id in curves {
                if !ring.insert(id) {
                    split.insert(root(&mut joined, k));
                }
            }
        }
        for (k, i) in regions.iter().enumerate() {
            if !split.contains(&root(&mut joined, k))
                && outer_curve_set(ps, *i).is_some_and(|c| !c.is_empty() && c.iter().all(|id| !outer(id) && ring.contains(id)))
                && let Some(slot) = found.get_mut(*i)
            {
                *slot = true;
            }
        }
    }
    found
}

/// The set `k` is joined into, by its first member in `joined`, shortening the way there.
fn root(joined: &mut [usize], mut k: usize) -> usize {
    while let Some(&up) = joined.get(k) {
        if up == k {
            break;
        }
        let above = joined.get(up).copied().unwrap_or(up);
        if let Some(slot) = joined.get_mut(k) {
            *slot = above;
        }
        k = above;
    }
    k
}

/// What a feature that takes every profile of a sketch says when a closed loop of the sketch
/// crosses itself (#29849): the loop bounds several regions where one was drawn, and the feature
/// takes each of them, so a change that makes a loop cross itself makes more bodies (or cuts or
/// joins more) with no error. One note per such loop that bounds more than one of the profiles
/// the feature takes; empty for any other selection. Public so that a command's reply can say it
/// too, from the same words.
pub fn crossing_loop_notes(ss: &SolvedSketch, selection: &ProfileSel, feature: &crate::Feature) -> Vec<String> {
    // The default pick takes every profile too while the sketch has no loop inside another.
    let every = match selection {
        ProfileSel::All => true,
        ProfileSel::DrawnMaterial | ProfileSel::DrawnMaterialFilled => matches!(drawn_pick(ss, selection), DrawnPick::Every),
        _ => false,
    };
    if !every {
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

/// The profiles that best stand for an ordinary curve loop `curves` (the outer loop of a profile
/// when it was picked) that no longer bounds any profile exactly, with a note saying what changed.
/// `None` when nothing plausibly matches.
///
/// 1. All of its curves are still there and still close a loop on their own, but other curves
///    now cut the region inside: the pieces inside that loop that join up with it
///    ([`joined_pieces`]: a piece bounded only by new curves too), whose union is the region that
///    was picked (islands inside it stay holes, as they were). A piece inside one of the picked
///    profile's holes, or inside an outline that was beside it, stays out too
///    ([`without_outlines`]).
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
fn fallback_loop(ss: &SolvedSketch, curves: &[String], out: &StaysOut) -> Option<(Vec<usize>, String)> {
    let curves = fallback_curves(ss, curves)?;
    closed_alone(ss, &curves)
        .ok()
        .and_then(|region| pieces_inside(ss, &curves, &region, out, |_| true))
        .or_else(|| closest_profile(ss, &curves).map(|(index, note)| (vec![index], note)))
}

/// Step 2 of [`fallback_loop`].
fn closest_profile(ss: &SolvedSketch, curves: &[String]) -> Option<(usize, String)> {
    if curves.iter().any(|id| is_offset_output(&ss.sketch, id)) {
        return None;
    }
    let stored: BTreeSet<&str> = curves.iter().map(String::as_str).collect();
    let count = |profile: &solidcraft_sketch::Profile, inside: bool| {
        profile.outer_curves.iter().map(String::as_str).filter(|id| stored.contains(id) == inside).collect::<BTreeSet<_>>().len()
    };
    let best = ss.profiles.iter().map(|profile| count(profile, true)).max()?;
    if best == 0 || best.saturating_mul(2) < stored.len() {
        return None;
    }
    let tied: Vec<&solidcraft_sketch::Profile> = ss.profiles.iter().filter(|profile| count(profile, true) == best).collect();
    let fewest = tied.iter().map(|profile| count(profile, false)).min()?;
    let mut chosen = ss.profiles.iter().enumerate().filter(|(_, profile)| count(profile, true) == best && count(profile, false) == fewest);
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
    Some((index, shared_curves_note(ss, curves, &changes.join(", "), best)))
}

/// The note for a profile that shares `shared` of the saved `curves`, with what changed.
/// The interface reads this wording back to translate it ([`crate::profile_fallback_parts`]).
fn shared_curves_note(ss: &SolvedSketch, curves: &[String], changes: &str, shared: usize) -> String {
    format!(
        "no profile of {} is bounded by exactly {} any more ({changes}); using the profile that shares {shared} of its {} curves",
        ss.name,
        quoted(curves),
        curves.len()
    )
}

/// The curves of a saved loop that may fall back, each once; `None` for a loop that keeps its exact
/// meaning ([`fallback_loop`]).
fn fallback_curves(ss: &SolvedSketch, curves: &[String]) -> Option<Vec<String>> {
    let sketch = &ss.sketch;
    let analytic_loop = is_analytic_loop(sketch, curves);
    let deduped: Vec<String> = if analytic_loop {
        let mut seen = BTreeSet::new();
        curves.iter().filter(|id| seen.insert(id.as_str())).cloned().collect()
    } else {
        curves.to_vec()
    };
    let stored: BTreeSet<&str> = deduped.iter().map(String::as_str).collect();
    if stored.is_empty() || stored.len() != deduped.len() || deduped.len() > 512 || ss.profiles.len() > 10_000 {
        return None;
    }
    if stored.iter().any(|id| is_freeform_offset_output(sketch, id)) {
        return None;
    }
    let from_offset = stored.iter().any(|id| is_offset_output(sketch, id));
    if from_offset && !analytic_loop {
        return None;
    }
    Some(deduped)
}

/// The region that the saved `curves` bound on their own. `Missing` when they bound none, or one of
/// them is not drawn any more.
fn closed_alone(ss: &SolvedSketch, curves: &[String]) -> std::result::Result<cad_values::Region2, solidcraft_sketch::CurvePick> {
    let sketch = &ss.sketch;
    let stored: BTreeSet<&str> = curves.iter().map(String::as_str).collect();
    let drawn = |id: &str| sketch.curves.iter().any(|curve| curve.id == id && !curve.construction && !curve.centerline);
    if !stored.iter().all(|id| drawn(id)) {
        return Err(solidcraft_sketch::CurvePick::Missing);
    }
    let mut loops = solidcraft_sketch::find_profiles(&alone_sketch(sketch, |id| stored.contains(id)));
    solidcraft_sketch::profile_by_curves(&loops, curves).map(|index| loops.swap_remove(index).region)
}

/// Step 1 of [`fallback_loop`]: the pieces of the `region` that `curves` alone close, where `fits`
/// takes the ones found inside it, those that stay `out` among them.
fn pieces_inside(
    ss: &SolvedSketch,
    curves: &[String],
    region: &cad_values::Region2,
    out: &StaysOut,
    fits: impl Fn(&[usize]) -> bool,
) -> Option<(Vec<usize>, String)> {
    let stored: BTreeSet<&str> = curves.iter().map(String::as_str).collect();
    let pieces = joined_pieces(ss, |profile| region.outer.contains(profile.region.interior_point()), |id| stored.contains(id));
    if !fits(&pieces) {
        return None;
    }
    let (pieces, left_out) = without_outlines(ss, pieces, out);
    if pieces.is_empty() {
        return None;
    }
    let note = format!(
        "the profile of {} bounded by {} is cut by another curve now; using the {} pieces inside it ({ISLANDS}){}",
        ss.name,
        quoted(curves),
        pieces.len(),
        left_out
    );
    Some((pieces, note))
}

/// The profiles of a saved loop that names curves drawn twice and may be a crumb between the two
/// drawings ([`solidcraft_sketch::DrawnTwicePick::Crumb`]), or an area that changed (#42752). Its
/// names don't tell which, the outline they close does: a crumb is as thin as a hairline.
/// [`fallback_loop`]'s steps, each only where it can't take the area beside a crumb: the pieces
/// have to fill the outline, as one that reaches past it is another area now that the second
/// drawing divides nothing; and where lines, arcs and circles close no outline any more, as after a
/// corner is rounded, each of them has to be on the closest profile by its own name or by that of a
/// curve in exactly its place, and no two of them in one place. Splines that overlap leave crumbs
/// with the names of the whole outline, so a pick with one is refused there.
fn changed_beside_a_second_drawing(ss: &SolvedSketch, curves: &[String], out: &StaysOut) -> Option<(Vec<usize>, String)> {
    let curves = fallback_curves(ss, curves)?;
    let outline = match closed_alone(ss, &curves) {
        Ok(outline) => outline,
        Err(solidcraft_sketch::CurvePick::Missing) if is_analytic_loop(&ss.sketch, &curves) => {
            let (index, note) = closest_profile(ss, &curves)?;
            let on_it = &ss.profiles.get(index)?.outer_curves;
            let on_outline = |id: &String| on_it.contains(id) || on_it.iter().any(|other| in_one_place(&ss.sketch, id, other));
            // The area between two curves that an edit has laid on each other is gone.
            let gone = curves.iter().enumerate().any(|(i, id)| curves.iter().skip(i + 1).any(|other| in_one_place(&ss.sketch, id, other)));
            return (!gone && curves.iter().all(on_outline)).then(|| (vec![index], note));
        }
        Err(_) => return None,
    };
    pieces_inside(ss, &curves, &outline, out, |pieces| {
        let regions: Vec<_> = pieces.iter().filter_map(|&index| ss.profiles.get(index)).map(|profile| &profile.region).collect();
        // Up to their outer loops, so that an island counts as filled, whether it is picked or not.
        let in_a_hole = |p: cad_values::Vec2| regions.iter().any(|other| other.holes.iter().any(|hole| hole.contains(p)));
        let filled: f64 = regions.iter().filter(|region| !in_a_hole(region.interior_point())).map(|region| region.outer.signed_area().abs()).sum();
        let (area, crumb) = (outline.outer.signed_area().abs(), solidcraft_sketch::crumb_area(&outline.outer));
        area > crumb && (filled - area).abs() <= crumb
    })
}

/// Whether two lines, arcs or circles of the sketch are the same one, drawn twice in one place.
fn in_one_place(sketch: &solidcraft_sketch::Sketch, id: &str, other: &str) -> bool {
    use solidcraft_sketch::CurveKind::{Arc, Circle, Line};
    let kind = |id: &str| sketch.curves.iter().find(|curve| curve.id == id).map(|curve| &curve.kind);
    let same = |p: usize, q: usize| p == q || matches!((sketch.points.get(p), sketch.points.get(q)), (Some(p), Some(q)) if p.pos.dist(q.pos) <= 1e-9);
    match (kind(id), kind(other)) {
        (Some(&Line { a, b }), Some(&Line { a: c, b: d })) => (same(a, c) && same(b, d)) || (same(a, d) && same(b, c)),
        (Some(&Arc { c, a, b }), Some(&Arc { c: d, a: e, b: f })) => same(c, d) && same(a, e) && same(b, f),
        (Some(&Circle { c, r }), Some(&Circle { c: d, r: s })) => same(c, d) && (r - s).abs() <= 1e-9,
        _ => false,
    }
}

/// The note for a profile found by [`same_but_pattern_count`] without the saved curves `gone`.
fn fewer_curves_note(ss: &SolvedSketch, curves: &[String], gone: &[String]) -> String {
    let curves = solidcraft_sketch::distinct_curves(curves);
    shared_curves_note(ss, &curves, &format!("{} no longer on it", quoted(gone)), curves.len().saturating_sub(gone.len()))
}

/// The profile a saved loop `curves` names when only the number of copies in a sketch pattern
/// changed (#29098): a gear picked with 10 teeth is the same region with 13 or 3. Exactly one
/// profile must have around it every saved curve the sketch still has, and nothing else but copies
/// of curves the loop already repeats. With `sides`, it lies on the saved side of each saved curve.
/// Only while a feature is evaluated: a command's pick is checked by the exact rule.
///
/// Returned with it are the saved curves that are gone from the sketch, for a warning: a copy that
/// went away with a lower count and a deleted curve look the same, since the pick does not say which
/// of its curves were copies. `None` when curves are gone and new ones come in too: that is also
/// what a deleted line between two halves of a patterned outline does, and the whole is not the
/// half that was picked. So a count that went down and up again is not found either: the copies made
/// again are new curves.
///
/// It is asked before [`fallback_loop`], which takes the region the saved curves bound on their own:
/// a disc notched by a pattern would keep the notches it was picked with and fill the new ones.
fn same_but_pattern_count(ss: &SolvedSketch, curves: &[String], sides: Option<&[SidedCurve]>) -> Option<(usize, Vec<String>)> {
    let sketch = &ss.sketch;
    if sketch.patterns.is_empty() || ss.profiles.len() > 10_000 || curves.iter().any(|id| is_offset_output(sketch, id)) {
        return None;
    }
    let saved: BTreeSet<&str> = curves.iter().map(String::as_str).collect();
    let left: BTreeSet<&str> = sketch.curves.iter().map(|c| c.id.as_str()).filter(|id| saved.contains(id)).collect();
    if left.is_empty() {
        return None;
    }
    let sources = sketch.pattern_copy_sources();
    // The drawn curves the patterns repeat (one with a count of 1 has no copies yet) that the saved
    // loop runs along, or along a copy of.
    let seeds: BTreeSet<&str> = sketch.patterns.iter().flat_map(|pattern| &pattern.entities).map(String::as_str).collect();
    let repeated: BTreeSet<&str> =
        left.iter().filter(|id| seeds.contains(*id) || sources.contains_key(*id)).map(|id| sources.get(id).copied().unwrap_or(id)).collect();
    if repeated.is_empty() {
        return None;
    }
    let mut found = ss.profiles.iter().enumerate().filter(|(_, profile)| {
        let now: BTreeSet<&str> = profile.outer_curves.iter().map(String::as_str).collect();
        left.is_subset(&now)
            && (left.len() == saved.len() || now.is_subset(&saved))
            && now.difference(&saved).all(|id| sources.get(id).is_some_and(|source| repeated.contains(source)))
    });
    let (index, profile) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    if let Some(sides) = sides {
        let now = curve_sides(sketch, profile)?;
        if sides.iter().any(|saved| now.get(&saved.curve).is_some_and(|side| *side != saved.side)) {
            return None;
        }
    }
    let gone = solidcraft_sketch::distinct_curves(curves).into_iter().filter(|id| !left.contains(id.as_str())).collect();
    Some((index, gone))
}

/// The curves of the saved `holes` that are gone, when profile `index` has these holes but for the
/// number of copies in a sketch pattern (see [`same_but_pattern_count`]): a new hole repeats a saved
/// one, and a saved hole that is not there went with all its curves. `None` when it has other holes,
/// or new ones without `may_add`.
fn same_holes_but_pattern_count(ss: &SolvedSketch, holes: &[Vec<String>], index: usize, may_add: bool) -> Option<Vec<String>> {
    let now = ss.profiles.get(index).and_then(solidcraft_sketch::Profile::whole_hole_boundaries)?;
    let sources = ss.sketch.pattern_copy_sources();
    let drawn = |hole: &[String]| -> BTreeSet<String> {
        hole.iter().map(|id| sources.get(id.as_str()).map_or_else(|| id.clone(), |source| (*source).to_string())).collect()
    };
    let kept: BTreeSet<&Vec<String>> = holes.iter().filter(|hole| now.contains(hole)).collect();
    let repeated: BTreeSet<BTreeSet<String>> = kept.iter().map(|hole| drawn(hole)).collect();
    let curves: BTreeSet<&str> = ss.sketch.curves.iter().map(|c| c.id.as_str()).collect();
    let copied = |hole: &[String]| may_add && hole.iter().all(|id| sources.contains_key(id.as_str())) && repeated.contains(&drawn(hole));
    let gone: Vec<String> = holes.iter().filter(|hole| !kept.contains(hole)).flatten().cloned().collect();
    (now.iter().all(|hole| kept.contains(hole) || copied(hole)) && !gone.iter().any(|id| curves.contains(id.as_str())))
        .then(|| solidcraft_sketch::distinct_curves(&gone))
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
/// A loop may have any number of pieces: the offset of one spline alone can be more than 500
/// (#4126), and reading each loop once is all this takes.
fn same_curve_runs(ss: &SolvedSketch, curves: &[String]) -> Option<usize> {
    if ss.profiles.len() > 10_000 {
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
    let indices = selection_indices_in(ss, selection, notes, &mut gone, &mut Vec::new())?;
    if let (true, Some(error)) = (indices.is_empty(), gone) {
        return Err(error);
    }
    Ok(indices)
}

/// The sketch profiles each pick of `selection` takes when evaluated, pick by pick, a profile that
/// several picks take under the first of them: none for a pick whose curves are all deleted. `None`
/// for a selection that does not name its profiles one by one ([`ProfileSel::pick_count`]).
pub(crate) fn profiles_by_pick(ss: &SolvedSketch, selection: &ProfileSel) -> Option<Result<Vec<Vec<usize>>>> {
    let count = selection.pick_count()?;
    let mut starts = Vec::with_capacity(count);
    let indices = match selection_indices_in(ss, selection, Some(&mut Vec::new()), &mut None, &mut starts) {
        Ok(indices) => indices,
        Err(error) => return Some(Err(error)),
    };
    if starts.len() != count {
        return None;
    }
    let mut seen = BTreeSet::new();
    let ends = starts.iter().skip(1).copied().chain([indices.len()]);
    let picks = starts.iter().zip(ends).map(|(&from, to)| {
        let own = indices.get(from..to).unwrap_or_default();
        own.iter().copied().filter(|index| seen.insert(*index)).collect()
    });
    Some(Ok(picks.collect()))
}

/// `starts` takes, for each profile picked by itself, how many indices the picks before it gave.
fn selection_indices_in(
    ss: &SolvedSketch,
    selection: &ProfileSel,
    mut notes: Option<&mut Vec<String>>,
    gone: &mut Option<DocError>,
    starts: &mut Vec<usize>,
) -> Result<Vec<usize>> {
    let indices = match selection {
        ProfileSel::All => (0..ss.profiles.len()).collect(),
        ProfileSel::Indices { indices } => indices.clone(),
        ProfileSel::DrawnMaterial | ProfileSel::DrawnMaterialFilled => match drawn_pick(ss, selection) {
            DrawnPick::Every => drawn_profile_indices(ss),
            DrawnPick::Material(material) => profiles_inside(ss, &material),
        },
        ProfileSel::Curves { loops, sides, holes, beside } => {
            if !sides.is_empty() {
                validate_sided_size(sides)?;
                if loops.len() != sides.len() {
                    return Err(DocError::Invalid("a curve selection needs one side list per loop".into()));
                }
            }
            let boundaries = reserved_boundaries(ss)?;
            let mut indices = Vec::with_capacity(loops.len());
            // `holes` is a hint: a release before it keeps the list as it was beside other loops,
            // so it is used only with one entry per loop. The loops as sets, made when one needs them.
            let holes = if holes.len() == loops.len() { holes.as_slice() } else { &[] };
            let mut picked = None;
            let mut stays_out = |k: usize, curves: &[String]| {
                let holes = holes.get(k).map(Vec::as_slice).unwrap_or_default();
                if holes.is_empty() && beside.is_empty() {
                    return StaysOut::default();
                }
                let picked = picked.get_or_insert_with(|| curve_sets(loops));
                StaysOut { holes: holes_of_loop(curves, holes, picked), beside: holes_of_loop(curves, beside, picked) }
            };
            for (k, curves) in loops.iter().enumerate() {
                starts.push(indices.len());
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
                    // A saved walk can name both pieces at a touch even when its set of
                    // curves names just one (#40159). Check it before discarding repeats.
                    let repeated = curves.iter().collect::<BTreeSet<_>>().len() != curves.len();
                    if repeated
                        && notes.is_some()
                        && let Some(pieces) = solidcraft_sketch::split_profile_by_curves(&ss.profiles, curves)
                        && is_analytic_loop(&ss.sketch, curves)
                    {
                        for index in pieces {
                            if !indices.contains(&index) {
                                indices.push(index);
                            }
                        }
                        continue;
                    }
                    // An outline drawn twice, a hair apart (#38512): its area is bounded by the first
                    // drawing now, where the saved loop changed between the two at each crossing.
                    // Only while a feature is evaluated: a command's pick stays exact.
                    if notes.is_some()
                        && !ss.profiles.iter().any(|profile| same_ids(curves, &profile.outer_curves))
                        && let Some(pick) = solidcraft_sketch::pick_drawn_twice(&ss.profiles, curves)
                    {
                        let mut add = |index: usize| {
                            if !indices.contains(&index) {
                                indices.push(index);
                            }
                        };
                        match pick {
                            solidcraft_sketch::DrawnTwicePick::Profile(index) => add(index),
                            solidcraft_sketch::DrawnTwicePick::Divided(parts) => parts.into_iter().for_each(add),
                            solidcraft_sketch::DrawnTwicePick::Crumb => {
                                if let Some((pieces, note)) = changed_beside_a_second_drawing(ss, curves, &stays_out(k, curves)) {
                                    if let Some(notes) = notes.as_deref_mut() {
                                        notes.push(note);
                                    }
                                    pieces.into_iter().for_each(add);
                                    continue;
                                }
                                gone.get_or_insert_with(|| crate::curve_pick_error(solidcraft_sketch::CurvePick::Missing, curves, &ss.name));
                            }
                        }
                        continue;
                    }
                    // More or fewer copies in a sketch pattern: the same region. Only new copies are
                    // nothing to say; saved curves that are gone are.
                    if let Some(notes) = notes.as_deref_mut()
                        && matches!(solidcraft_sketch::profile_by_curves(&ss.profiles, curves), Err(solidcraft_sketch::CurvePick::Missing))
                        && let Some((index, gone)) = same_but_pattern_count(ss, curves, saved_sides(loops, sides, k))
                    {
                        if !gone.is_empty() {
                            notes.push(fewer_curves_note(ss, curves, &gone));
                        }
                        if !indices.contains(&index) {
                            indices.push(index);
                        }
                        continue;
                    }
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
                    if repeated && !is_analytic_loop(&ss.sketch, curves) && !ss.profiles.iter().any(|profile| same_ids(curves, &profile.outer_curves))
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
                            let out = stays_out(k, curves);
                            // A curve now cuts the region the saved sides name: its pieces, together.
                            let pieces = || {
                                let want = saved?.iter().map(|sided| (sided.curve.as_str(), sided.side)).collect();
                                sided_pieces(ss, &want, &out)
                            };
                            let fallback = match (&error, notes.as_deref_mut()) {
                                (solidcraft_sketch::CurvePick::Missing, Some(notes)) => {
                                    fallback_loop(ss, curves, &out).or_else(pieces).map(|found| (found, notes))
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
        ProfileSel::WholeBoundaries { profiles } => match notes.as_deref_mut() {
            Some(notes) => whole_profile_indices_lenient(ss, profiles, notes, gone, starts)?,
            None => whole_profile_indices(ss, profiles)?,
        },
        ProfileSel::TextRegions { links } => text_region_indices(ss, links)?,
        ProfileSel::SidedCurves { loops } => sided_indices(ss, loops, notes, starts)?,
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
                // Each pick names one profile; the default pick is a rule for the whole sketch.
                if pick.is_drawn_material() {
                    return Err(DocError::Invalid("a mixed profile selection cannot hold the default pick (`drawn_material`)".into()));
                }
                starts.push(indices.len());
                for index in selection_indices_in(ss, pick, notes.as_deref_mut(), gone, &mut Vec::new())? {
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
    if ids.is_empty() || ids.len() > MAX_SIDED_LOOP_CURVES || profile.region.outer.segs.len() > 4096 {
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
    if picked.is_empty() || picked.len() > MAX_SIDED_PROFILES {
        return None;
    }
    let mut remaining = MAX_SIDED_CURVES;
    let loops = picked
        .iter()
        .map(|index| {
            let sides = curve_sides(&ss.sketch, ss.profiles.get(*index)?)?;
            remaining = remaining.checked_sub(sides.len())?;
            Some(sides.into_iter().map(|(curve, side)| SidedCurve { curve, side }).collect::<Vec<_>>())
        })
        .collect::<Option<Vec<_>>>()?;
    (sided_indices(ss, &loops, None, &mut Vec::new()).ok()? == picked).then_some(ProfileSel::SidedCurves { loops })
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
    if picked.is_empty() || picked.len() > MAX_SIDED_PROFILES || skip.len() != picked.len() || loops.len() != picked.len() {
        return Vec::new();
    }
    let mut remaining = MAX_SIDED_CURVES;
    let mut sides = Vec::with_capacity(picked.len());
    for (index, skip) in picked.iter().zip(skip) {
        let found = if *skip { None } else { ss.profiles.get(*index).and_then(|profile| curve_sides(&ss.sketch, profile)) };
        let Some(left) = remaining.checked_sub(found.as_ref().map_or(0, std::collections::BTreeMap::len)) else {
            return Vec::new();
        };
        remaining = left;
        sides.push(found.map(|sides| sides.into_iter().map(|(curve, side)| SidedCurve { curve, side }).collect()).unwrap_or_default());
    }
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

/// Whether a design with this curve id in a pick would not be read.
fn unreadable_id(id: &str) -> bool {
    id.is_empty() || id.len() > WHOLE_MAX_ID_BYTES || id.chars().any(char::is_control)
}

/// The curves of the holes each of `profiles` has, one entry per profile, for
/// [`ProfileSel::Curves`]'s `holes`. Empty when none has a hole, and when they are more than a
/// design is read with: a pick is never refused for them.
fn hole_lists<'a>(profiles: impl IntoIterator<Item = &'a solidcraft_sketch::Profile>) -> Vec<Vec<Vec<String>>> {
    let mut remaining = MAX_SIDED_CURVES;
    let mut lists = Vec::new();
    for profile in profiles {
        if lists.len() >= MAX_SIDED_PROFILES || profile.hole_curves.len() > MAX_MODEL_WHOLE_HOLES {
            return Vec::new();
        }
        let mut holes = Vec::with_capacity(profile.hole_curves.len());
        for hole in &profile.hole_curves {
            let curves: Vec<String> = hole.iter().collect::<BTreeSet<_>>().into_iter().cloned().collect();
            let Some(left) = remaining.checked_sub(curves.len()) else { return Vec::new() };
            if curves.is_empty() || curves.len() > MAX_SIDED_LOOP_CURVES || curves.iter().any(|id| unreadable_id(id)) {
                return Vec::new();
            }
            remaining = left;
            holes.push(curves);
        }
        // Holes that overlap give one set of curves several times.
        holes.sort();
        holes.dedup();
        lists.push(holes);
    }
    if lists.iter().all(Vec::is_empty) { Vec::new() } else { lists }
}

/// [`hole_lists`] of the profiles at `picked`, one entry per index.
pub fn picked_holes(ss: &SolvedSketch, picked: &[usize]) -> Vec<Vec<Vec<String>>> {
    let profiles: Vec<&solidcraft_sketch::Profile> = picked.iter().filter_map(|index| ss.profiles.get(*index)).collect();
    if profiles.len() != picked.len() {
        return Vec::new();
    }
    hole_lists(profiles)
}

/// The curves of each loop of a pick, as sets.
fn curve_sets(loops: &[Vec<String>]) -> BTreeSet<BTreeSet<&str>> {
    loops.iter().map(|curves| curves.iter().map(String::as_str).collect()).collect()
}

/// Those saved `holes` of the loop `curves` (or outlines beside the pick) that can be holes of it: not one with a curve of the
/// loop's own outline (a list saved for other loops), and not one that is picked as a profile too
/// (`picked`, [`curve_sets`] of the pick).
fn holes_of_loop<'a>(curves: &[String], holes: &'a [Vec<String>], picked: &BTreeSet<BTreeSet<&str>>) -> Vec<&'a Vec<String>> {
    let outline: BTreeSet<&str> = curves.iter().map(String::as_str).collect();
    holes
        .iter()
        .filter(|hole| {
            let set: BTreeSet<&str> = hole.iter().map(String::as_str).collect();
            set.is_disjoint(&outline) && !picked.contains(&set)
        })
        .collect()
}

/// The outlines saved with a curve pick that can hold pieces of one of its loops: the holes the
/// loop's profile had, and the closed outlines that were beside it.
#[derive(Default)]
struct StaysOut<'a> {
    holes: Vec<&'a Vec<String>>,
    beside: Vec<&'a Vec<String>>,
}

/// `pieces` without those inside the holes, then without those inside the outlines beside
/// ([`without_holes`]), and what a note of the pieces adds to say so.
fn without_outlines(ss: &SolvedSketch, pieces: Vec<usize>, out: &StaysOut) -> (Vec<usize>, String) {
    let (pieces, holes) = without_holes(ss, pieces, &out.holes);
    let (pieces, beside) = without_holes(ss, pieces, &out.beside);
    (pieces, holes_stay_out(&holes) + &beside_stays_out(&beside))
}

/// The most outlines a pick saves as beside it. With more, it saves none.
const MAX_BESIDE: usize = MAX_MODEL_WHOLE_HOLES;

/// The curves of each closed outline beside the profiles at `picked`, for [`ProfileSel::Curves`]'s
/// `beside`: the outer loops of the other profiles, and each closed curve alone (a circle other
/// curves cut bounds no profile by itself). Left out are the outlines that
/// * hold a picked profile, or are the outline of one: a change of those keeps its pieces, as before;
/// * are a hole of one, saved with it already;
/// * share a curve with every picked profile's own outline: no loop could use them;
/// * have a projected reference curve, which cuts no picked profile (#5302).
///
/// Empty when they are more than a design is read with: a pick is never refused for them.
fn outlines_beside(ss: &SolvedSketch, picked: &BTreeSet<usize>) -> Vec<Vec<String>> {
    if picked.is_empty() || ss.profiles.len() > 10_000 {
        return Vec::new();
    }
    let without_references = solidcraft_sketch::drawn_sketch(&ss.sketch);
    let sketch = without_references.as_ref().unwrap_or(&ss.sketch);
    let drawn: BTreeMap<&str, usize> =
        sketch.curves.iter().enumerate().filter(|(_, c)| !c.construction && !c.centerline).map(|(at, c)| (c.id.as_str(), at)).collect();
    let set = |curves: &[String]| curves.iter().cloned().collect::<BTreeSet<String>>();
    let chosen: Vec<&solidcraft_sketch::Profile> = picked.iter().filter_map(|index| ss.profiles.get(*index)).collect();
    let own: BTreeSet<BTreeSet<String>> = chosen.iter().map(|profile| set(&profile.outer_curves)).collect();
    let of_holes: BTreeSet<&str> = chosen.iter().flat_map(|profile| profile.hole_curves.iter().flatten()).map(String::as_str).collect();
    let probes: Vec<_> = chosen.iter().enumerate().map(|(k, profile)| (k, profile.region.interior_point())).collect();
    let others = ss.profiles.iter().enumerate().filter(|(index, _)| !picked.contains(index)).map(|(_, profile)| set(&profile.outer_curves));
    let closed = sketch.curves.iter().filter(|curve| curve.kind.ends().is_none()).map(|curve| BTreeSet::from([curve.id.clone()]));
    let candidates: BTreeSet<BTreeSet<String>> = others.chain(closed).collect();
    let mut alone = alone_sketch(sketch, |_| false);
    let mut remaining = MAX_SIDED_CURVES;
    let mut found = Vec::new();
    for outline in candidates {
        if outline.is_empty()
            || outline.len() > MAX_SIDED_LOOP_CURVES
            || outline.iter().any(|id| unreadable_id(id) || of_holes.contains(id.as_str()))
            || own.iter().all(|curves| !curves.is_disjoint(&outline))
        {
            continue;
        }
        let Some(at) = outline.iter().map(|id| drawn.get(id.as_str()).copied()).collect::<Option<Vec<usize>>>() else { continue };
        set_construction(&mut alone, &at, false);
        let loops = solidcraft_sketch::find_profiles_without_closing_lines(&alone);
        set_construction(&mut alone, &at, true);
        if loops.is_empty() || !probes_inside(&loops, &probes).is_empty() {
            continue;
        }
        let Some(left) = remaining.checked_sub(outline.len()).filter(|_| found.len() < MAX_BESIDE) else { return Vec::new() };
        remaining = left;
        found.push(outline.into_iter().collect());
    }
    found
}

/// Saves the closed outlines beside a pick with it ([`outlines_beside`]): on a curve pick, and on
/// each curve pick of a mixed list, where they are beside every profile the list picks. The other
/// kinds of pick have no place for them.
pub fn keep_outlines_beside(ss: &SolvedSketch, selection: &mut ProfileSel) {
    let curves = |pick: &ProfileSel| matches!(pick, ProfileSel::Curves { .. });
    let holders = match &*selection {
        ProfileSel::Mixed { picks } => picks.iter().filter(|pick| curves(pick)).count(),
        pick => usize::from(curves(pick)),
    };
    if holders == 0 {
        return;
    }
    let Ok(picked) = profile_selection_indices(ss, selection) else { return };
    let mut found = outlines_beside(ss, &picked.into_iter().collect());
    // Each entry of a mixed list has its own copy.
    if found.iter().map(Vec::len).sum::<usize>().saturating_mul(holders) > MAX_SIDED_CURVES {
        found.clear();
    }
    let picks = match selection {
        ProfileSel::Mixed { picks } => picks.as_mut_slice(),
        pick => std::slice::from_mut(pick),
    };
    for pick in picks {
        if let ProfileSel::Curves { beside, .. } = pick {
            beside.clone_from(&found);
        }
    }
}

/// Those of `probes` (a number and a point) inside the outer loop of one of `loops`, by number.
fn probes_inside(loops: &[solidcraft_sketch::Profile], probes: &[(usize, cad_values::Vec2)]) -> BTreeSet<usize> {
    let mut inside = BTreeSet::new();
    for found in loops {
        let ring = found.region.outer.polyline(1e-3);
        let bounds = ring.bounds();
        inside.extend(probes.iter().filter(|(_, probe)| bounds.contains(*probe) && ring.contains(*probe)).map(|(index, _)| *index));
    }
    inside
}

/// Sets the construction flag of the curves at `at`.
fn set_construction(sketch: &mut solidcraft_sketch::Sketch, at: &[usize], construction: bool) {
    for &k in at {
        if let Some(curve) = sketch.curves.get_mut(k) {
            curve.construction = construction;
        }
    }
}

/// `pieces` without those inside a hole the picked profile had (`holes`, the curves of each), and
/// the holes that had a piece. A hole counts while its curves are all drawn: it is every region
/// they alone bound (holes that overlap bound several, and stay holes when they move apart). All
/// the pieces are kept when the holes would leave none.
fn without_holes<'a>(ss: &SolvedSketch, pieces: Vec<usize>, holes: &[&'a Vec<String>]) -> (Vec<usize>, Vec<&'a Vec<String>>) {
    use std::collections::BTreeMap;
    if holes.is_empty() {
        return (pieces, Vec::new());
    }
    let taken = || pieces.iter().filter_map(|&index| ss.profiles.get(index).map(|profile| (index, profile)));
    // Only a hole with a curve on a piece's outline can hold a piece: the others are not searched
    // for, however many there are.
    let outlines: BTreeSet<&str> = taken().flat_map(|(_, profile)| profile.outer_curves.iter().map(String::as_str)).collect();
    let probes: Vec<_> = taken().map(|(index, profile)| (index, profile.region.interior_point())).collect();
    let drawn: BTreeMap<&str, usize> = ss
        .sketch
        .curves
        .iter()
        .enumerate()
        .filter(|(_, curve)| !curve.construction && !curve.centerline)
        .map(|(at, curve)| (curve.id.as_str(), at))
        .collect();
    // One copy of the sketch, with the curves of one hole at a time drawn.
    let mut alone = alone_sketch(&ss.sketch, |_| false);
    let mut inside = BTreeSet::new();
    let mut left_out = Vec::new();
    for &hole in holes {
        if !hole.iter().any(|id| outlines.contains(id.as_str())) {
            continue;
        }
        let Some(at) = hole.iter().map(|id| drawn.get(id.as_str()).copied()).collect::<Option<Vec<usize>>>() else { continue };
        set_construction(&mut alone, &at, false);
        let loops = solidcraft_sketch::find_profiles(&alone);
        set_construction(&mut alone, &at, true);
        let before = inside.len();
        inside.extend(probes_inside(&loops, &probes));
        if inside.len() > before {
            left_out.push(hole);
        }
    }
    if inside.len() >= pieces.len() {
        return (pieces, Vec::new());
    }
    (pieces.into_iter().filter(|index| !inside.contains(index)).collect(), left_out)
}

/// What a note of pieces adds when holes of the picked profile took some of them away.
fn holes_stay_out(holes: &[&Vec<String>]) -> String {
    let curves: Vec<String> = holes.iter().flat_map(|hole| hole.iter().cloned()).collect();
    match holes.len() {
        0 => String::new(),
        1 => format!("; the hole of {} stays out", quoted(&curves)),
        count if curves.len() > 12 => format!("; {count} holes stay out"),
        _ => format!("; the holes of {} stay out", quoted(&curves)),
    }
}

/// What a note of pieces adds when outlines beside the picked profile took some of them away.
fn beside_stays_out(outlines: &[&Vec<String>]) -> String {
    let curves: Vec<String> = outlines.iter().flat_map(|outline| outline.iter().cloned()).collect();
    match outlines.len() {
        0 => String::new(),
        count if curves.len() > 12 => format!("; what is inside {count} outlines beside it stays out"),
        _ => format!("; what is inside {} stays out", quoted(&curves)),
    }
}

/// The one profile that lies on the same sides of the same curves as `sided`; none, or several,
/// is no answer.
fn sided_twin(ss: &SolvedSketch, sided: &[SidedCurve]) -> Option<usize> {
    match sided_indices(ss, &[sided.to_vec()], None, &mut Vec::new()).ok()?.as_slice() {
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
fn sided_pieces(ss: &SolvedSketch, want: &std::collections::BTreeMap<&str, CurveSide>, out: &StaysOut) -> Option<(Vec<usize>, String)> {
    let sketch = &ss.sketch;
    if want.is_empty() || want.len() > MAX_SIDED_LOOP_CURVES || ss.profiles.len() > 10_000 {
        return None;
    }
    let drawn = |id: &str| sketch.curves.iter().any(|curve| curve.id == id && !curve.construction && !curve.centerline);
    if !want.keys().all(|id| drawn(id)) {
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
    let (pieces, left_out) = without_outlines(ss, pieces, out);
    if pieces.is_empty() {
        return None;
    }
    let note = format!(
        "the profile of {} that lies {} is cut by another curve now; using the {} pieces inside it ({ISLANDS}){}",
        ss.name,
        sided_names(want),
        pieces.len(),
        left_out
    );
    Some((pieces, note))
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
fn sided_indices(ss: &SolvedSketch, loops: &[Vec<SidedCurve>], mut notes: Option<&mut Vec<String>>, starts: &mut Vec<usize>) -> Result<Vec<usize>> {
    use std::collections::BTreeMap;
    validate_sided_size(loops)?;
    if ss.profiles.len() > 10_000 {
        return Err(DocError::Invalid("a sided profile selection needs a sketch with at most 10000 profiles".into()));
    }
    let sides: Vec<Option<BTreeMap<String, CurveSide>>> = ss.profiles.iter().map(|profile| curve_sides(&ss.sketch, profile)).collect();
    let mut indices = Vec::with_capacity(loops.len());
    for stored in loops {
        starts.push(indices.len());
        let want: BTreeMap<&str, CurveSide> = stored.iter().map(|sided| (sided.curve.as_str(), sided.side)).collect();
        if want.is_empty() || want.len() != stored.len() {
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
                let shared_note = |shared: usize| {
                    format!(
                        "no profile of {} lies {} any more; using the profile that lies the same way on {shared} of those {} curves",
                        ss.name,
                        sided_names(&want),
                        want.len()
                    )
                };
                // More or fewer copies in a sketch pattern: the same region. Only new copies are
                // nothing to say; saved curves that are gone are.
                let curves: Vec<String> = stored.iter().map(|sided| sided.curve.clone()).collect();
                if let Some((index, gone)) = same_but_pattern_count(ss, &curves, Some(stored)) {
                    if !gone.is_empty() {
                        notes.push(shared_note(want.len().saturating_sub(gone.len())));
                    }
                    if !indices.contains(&index) {
                        indices.push(index);
                    }
                    continue;
                }
                // A curve now cuts the region: its pieces, together.
                if let Some((pieces, note)) = sided_pieces(ss, &want, &StaysOut::default()) {
                    notes.push(note);
                    for index in pieces {
                        if !indices.contains(&index) {
                            indices.push(index);
                        }
                    }
                    continue;
                }
                let (index, shared) = sided_fallback(&sides, &want).ok_or_else(lost)?;
                notes.push(shared_note(shared));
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

/// Both forms can store curve sides. Bound them before constructing any lookup maps.
fn validate_sided_size(loops: &[Vec<SidedCurve>]) -> Result<()> {
    if loops.is_empty() || loops.len() > MAX_SIDED_PROFILES {
        return Err(DocError::Invalid(format!("a sided profile selection needs 1 to {MAX_SIDED_PROFILES} profiles")));
    }
    if loops.iter().any(|entry| entry.len() > MAX_SIDED_LOOP_CURVES) || loops.iter().map(Vec::len).sum::<usize>() > MAX_SIDED_CURVES {
        return Err(DocError::Invalid("a sided profile selection has too many curves".into()));
    }
    Ok(())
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
/// boundary. The outlines beside the profiles are added by [`keep_outlines_beside`], once the whole
/// pick is known.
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
    let holes = picked_holes(ss, &picked);
    Ok(ProfileSel::Curves { loops, sides, holes, beside: Vec::new() })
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
                    target_features: Vec::new(),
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
                        to_guessed_end: false,
                        to_next: false,
                        profile_offset: None,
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
            crate::select_profiles(
                solved,
                &ProfileSel::Curves { loops: vec![created.curves.clone()], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() }
            )
            .is_err(),
            "partial old active set must not expand after resurrection"
        );
        assert_eq!(
            profile_selection_indices(
                solved,
                &ProfileSel::Curves { loops: vec![original_roles], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() }
            )
            .unwrap(),
            profile_selection_indices(solved, &selection).unwrap()
        );
        let reopened = crate::Document::from_json(&document.to_json()).unwrap();
        cold.evaluate(&reopened);
        assert!((solidcraft_kernel::measure(&cold.state().bodies[0].body).unwrap().volume - volume).abs() < 1e-5);
    }

    /// #33081: 19 by 7 unit cells give 133 distinct regions. A separate bisected
    /// circle gives two regions with identical curve IDs but opposite sides of the line.
    #[test]
    fn sided_profile_picks_survive_133_cells_and_reopen() {
        let mut sketch = Sketch::new();
        for x in 0..=19 {
            sketch.add_line(Vec2::new(x as f64, 0.), Vec2::new(x as f64, 7.), None, None, None).unwrap();
        }
        for y in 0..=7 {
            sketch.add_line(Vec2::new(0., y as f64), Vec2::new(19., y as f64), None, None, None).unwrap();
        }
        sketch.add_circle(Vec2::new(24., 3.), 2., None, None).unwrap();
        sketch.add_line(Vec2::new(24., 0.), Vec2::new(24., 6.), None, None, None).unwrap();
        let mut doc = crate::Document::new("grid");
        let feature = doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let ss = state.sketch(feature).unwrap();
        let at = |x, y| ss.profiles.iter().position(|p| p.contains(Vec2::new(x, y))).unwrap();
        let mut cells = Vec::new();
        for x in 0..19 {
            for y in 0..7 {
                cells.push(at(x as f64 + 0.5, y as f64 + 0.5));
            }
        }
        assert_eq!(cells.iter().collect::<BTreeSet<_>>().len(), 133);
        let grid = capture_profile_selection(ss, &cells).unwrap();
        assert!(matches!(&grid, ProfileSel::Curves { sides, .. } if sides.len() == 133 && sides.iter().all(|s| s.len() == 4)));
        let mut with_twin = cells.clone();
        with_twin[0] = at(23., 3.);
        let twin = capture_profile_selection(ss, &with_twin).unwrap();
        assert!(matches!(&twin, ProfileSel::SidedCurves { loops } if loops.len() == 133));
        for (profiles, picked) in [(grid, cells), (twin, with_twin)] {
            assert_eq!(profile_selection_indices(ss, &profiles).unwrap(), picked);
            let id = doc
                .add_feature(
                    crate::FeatureKind::Extrude {
                        thin: None,
                        sketch: crate::SketchId(feature),
                        profiles,
                        extent: serde_json::from_value(json!({"distance":"2"})).unwrap(),
                        operation: crate::Operation::NewBody,
                        targets: vec![],
                        target_features: Vec::new(),
                    },
                    None,
                )
                .unwrap();
            let opened = crate::Document::from_json(&doc.to_json()).unwrap();
            let crate::FeatureKind::Extrude { profiles, .. } = &opened.feature(id).unwrap().kind else { panic!("missing extrude") };
            assert_eq!(profile_selection_indices(ss, profiles).unwrap(), picked);
        }
    }

    #[test]
    fn sided_profile_limits_apply_to_both_picks_but_not_plain_curves() {
        let ss = solved_square(&[]);
        let curves = ss.profiles[0].outer_curves.clone();
        let sides = picked_sides(&ss, &[0], std::slice::from_ref(&curves), &[false]);
        assert_eq!(sides.len(), 1);
        for count in [1024, 1025] {
            let loops = vec![curves.clone(); count];
            let sides = vec![sides[0].clone(); count];
            let twins = ProfileSel::SidedCurves { loops: sides.clone() };
            let named = ProfileSel::Curves { loops: loops.clone(), sides, holes: Vec::new(), beside: Vec::new() };
            for pick in [twins, named] {
                assert_eq!(profile_selection_indices(&ss, &pick).is_ok(), count == 1024);
                assert_eq!(crate::format::validate_profile_selection(&serde_json::to_string(&pick).unwrap()).is_ok(), count == 1024);
            }
            let plain = ProfileSel::Curves { loops, sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
            assert_eq!(profile_selection_indices(&ss, &plain).unwrap(), vec![0; count]);
            crate::format::validate_profile_selection(&serde_json::to_string(&plain).unwrap()).unwrap();
        }
        let mismatched = ProfileSel::Curves { loops: vec![curves; 2], sides, holes: Vec::new(), beside: Vec::new() };
        assert!(profile_selection_indices(&ss, &mismatched).is_err());
    }

    #[test]
    fn ordinary_profile_selection_keeps_legacy_large_and_duplicate_semantics() {
        let mut sketch = Sketch::new();
        sketch.add_circle(Vec2::new(0., 0.), 3., None, Some("circle")).unwrap();
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        let ss = SolvedSketch {
            guessed_side_names: false,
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
        let curves = ProfileSel::Curves { loops: vec![vec!["circle".into()]; 600], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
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
            guessed_side_names: false,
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
            guessed_side_names: false,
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
        SolvedSketch {
            guessed_side_names: false,
            feature: 1,
            name: "S".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
        }
    }

    /// [`solved_square`] with these circles (id, centre, radius).
    fn square_and_circles(circles: &[(&str, [f64; 2], f64)]) -> SolvedSketch {
        let mut ss = solved_square(&[]);
        for (id, [x, y], r) in circles {
            ss.sketch.add_circle(Vec2::new(*x, *y), *r, None, Some(id)).unwrap();
        }
        ss.profiles = find_profiles(&ss.sketch);
        ss
    }

    fn picked_at(ss: &SolvedSketch, points: &[[f64; 2]]) -> ProfileSel {
        let points: Vec<Vec2> = points.iter().map(|[x, y]| Vec2::new(*x, *y)).collect();
        let indices = profile_selection_indices(ss, &ProfileSel::Points { points }).unwrap();
        let mut pick = capture_profile_selection(ss, &indices).unwrap();
        keep_outlines_beside(ss, &mut pick);
        pick
    }

    fn saved_beside(pick: &ProfileSel) -> Vec<Vec<String>> {
        let ProfileSel::Curves { beside, .. } = pick else { panic!("{pick:?}") };
        beside.clone()
    }

    fn picked_area(ss: &SolvedSketch, pick: &ProfileSel) -> f64 {
        crate::select_profiles(ss, pick).unwrap().iter().map(|region| region.area()).sum()
    }

    /// The part of a disc of radius `r` past a line at the distance `d` from its centre.
    fn cap(r: f64, d: f64) -> f64 {
        r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt()
    }

    #[test]
    fn an_outline_beside_the_pick_stays_out_when_it_grows_in() {
        let hole = ("f", [6., 5.], 1.);
        let at = |r: f64| square_and_circles(&[("e", [-5., 5.], r), hole]);
        let square = 100. - std::f64::consts::PI;
        let pick = picked_at(&at(3.), &[[9., 9.]]);
        // The hole is saved as one, not as an outline beside.
        assert_eq!(saved_beside(&pick), [["e"]]);
        assert!((picked_area(&at(3.), &pick) - square).abs() < 1e-6);
        let grown = at(7.);
        assert!((picked_area(&grown, &pick) - (square - cap(7., 5.))).abs() < 1e-6, "{}", picked_area(&grown, &pick));
        let notes = profile_fallback_notes(&grown, &pick);
        assert!(notes[0].ends_with("using the 1 pieces inside it (islands inside it stay holes); what is inside `e` stays out"), "{notes:?}");
        // Saved without the hint, as an older design is: both pieces, as before.
        let mut old = pick;
        if let ProfileSel::Curves { beside, .. } = &mut old {
            beside.clear();
        }
        assert!((picked_area(&grown, &old) - square).abs() < 1e-6);
        assert!(!profile_fallback_notes(&grown, &old)[0].contains("stays out"));
    }

    #[test]
    fn an_outline_that_is_picked_or_holds_the_pick_is_not_beside_it() {
        // Both picked: what they share when the circle grows is still in the pick.
        let at = |r: f64| square_and_circles(&[("e", [-5., 5.], r)]);
        let both = picked_at(&at(3.), &[[5., 5.], [-5., 5.]]);
        assert!(saved_beside(&both).is_empty());
        let union = 100. + 49. * std::f64::consts::PI - cap(7., 5.);
        assert!((picked_area(&at(7.), &both) - union).abs() < 1e-6);
        // A square inside a large disc: the disc is around it, not beside it.
        let around = square_and_circles(&[("e", [5., 5.], 20.)]);
        assert!(saved_beside(&picked_at(&around, &[[5., 5.]])).is_empty());
        // The ring around a square: the square is its hole.
        assert!(saved_beside(&picked_at(&around, &[[20., 5.]])).is_empty());
    }

    #[test]
    fn a_circle_other_curves_cut_is_beside_the_pick_by_itself() {
        // Two circles that overlap beside the square, one of them picked in part.
        let at = |r: f64| square_and_circles(&[("e", [-5., 5.], r), ("g", [-8., 5.], 2.)]);
        let pick = picked_at(&at(4.), &[[5., 5.]]);
        assert!(saved_beside(&pick).contains(&vec!["e".to_string()]), "{pick:?}");
        assert!((picked_area(&at(7.), &pick) - (100. - cap(7., 5.))).abs() < 1e-6);
    }

    #[test]
    fn a_mixed_pick_keeps_the_outlines_beside_all_of_it() {
        let at = |r: f64| square_and_circles(&[("e", [-5., 5.], r), ("g", [15., 5.], 2.)]);
        let small = at(3.);
        let curves = picked_at(&small, &[[5., 5.]]);
        assert_eq!(saved_beside(&curves), [["e"], ["g"]]);
        let mut mixed = ProfileSel::Mixed { picks: vec![curves, ProfileSel::Points { points: vec![Vec2::new(-7., 5.)] }] };
        keep_outlines_beside(&small, &mut mixed);
        let ProfileSel::Mixed { picks } = &mixed else { panic!("{mixed:?}") };
        assert_eq!(saved_beside(&picks[0]), [["g"]]);
    }

    /// A sketch with planar 3D loops bounded by these curves, one id a letter.
    fn with_3d_loops(loops: &[&str]) -> SolvedSketch {
        let mut ss = solved_square(&[]);
        let shape = ss.profiles[0].clone();
        // Curve `a` is the sketch's `w1`, `b` its `w2` and so on: a later letter was drawn later.
        let id = |c: char| format!("w{}", u32::from(c) - u32::from('a') + 1);
        let ids = |l: &str| l.chars().map(id).collect();
        for c in loops.concat().chars().collect::<BTreeSet<_>>() {
            ss.sketch.add_drawn_wire(&[Plane::XY.origin, Plane::XY.origin + Plane::XY.x]).unwrap();
            ss.sketch.wires.last_mut().unwrap().id = id(c);
        }
        ss.profiles_3d = loops
            .iter()
            .map(|l| solidcraft_sketch::Profile3D {
                plane: Plane::XY,
                region: shape.region.clone(),
                outer_curves: ids(l),
                hole_curves: Vec::new(),
                outer_whole: true,
                holes_whole: Vec::new(),
                area: shape.area,
                centroid: Plane::XY.origin,
            })
            .collect();
        ss
    }

    #[test]
    fn a_patchs_3d_loop_is_found_by_its_curves() {
        let saved = |loops: &[&str], i: usize| capture_patch_loops(&with_3d_loops(loops), &[i]);
        let found = |loops: &[&str], i: usize, saved: &[Loop3d]| patch_loops(&with_3d_loops(loops), &[i], saved)[0];
        let own = saved(&["abcd", "efgh"], 1);
        assert_eq!(found(&["abcd", "efgh"], 1, &own), Some(1));
        assert_eq!(found(&["ghef", "ijkl"], 1, &own), Some(0), "listed elsewhere, from another curve on");
        assert_eq!(found(&["abcd", "efghr"], 1, &own), Some(1), "a corner rounded");
        assert_eq!(found(&["abcd", "efgh"], 1, &saved(&["abcd", "efghr"], 1)), Some(1), "the rounding taken out");
        assert_eq!(found(&["abcd"], 1, &own), None, "its curves are gone");
        assert_eq!(found(&["abcd", "ijkl"], 1, &own), Some(1), "all four sides drawn again");
        assert_eq!(found(&["abcd", "hijk"], 1, &own), Some(1), "three sides drawn again");
        assert_eq!(found(&["abcd", "ijkl", "mnop"], 1, &own), None, "two loops drawn since");
        assert_eq!(found(&["abcd", "hijk", "hlmn"], 1, &own), None, "two drawn since on the side left");
        assert_eq!(found(&["abcd", "aijk"], 1, &own), None, "a cell drawn since on another loop's side");
        let in_a_grid = saved(&["abcd", "efgh", "fghi"], 1);
        assert_eq!(found(&["abcd", "fghi"], 1, &in_a_grid), None, "the next cell of a grid shares three sides");
        assert_eq!(found(&["fghi", "fghj"], 1, &in_a_grid), Some(1), "a side drawn again");
        assert_eq!(found(&["ghjk"], 1, &in_a_grid), Some(0), "two sides drawn again");
        // This may be another cell, drawn since on the last side left. It is what the loop with
        // three sides drawn again looks like, so it is taken and `patch_loop_mostly_new` tells.
        assert_eq!(found(&["hjkl"], 1, &in_a_grid), Some(0), "the only cell on its last side, drawn since");
        assert!(patch_loop_mostly_new(&with_3d_loops(&["hjkl"]), &in_a_grid[0], 0));
        assert_eq!(found(&["ghjk", "fklm"], 1, &in_a_grid), None, "a cell drawn since while a side is left elsewhere");
        assert_eq!(found(&["efhx", "fghx"], 1, &own), None, "cut in two");
        assert_eq!(found(&["efghr", "efghs"], 1, &own), None, "two could be it");
        // A patch of two loops: one loop drawn since is not both of them.
        let both = capture_patch_loops(&with_3d_loops(&["abcd", "efgh"]), &[0, 1]);
        let two = |loops: &[&str]| patch_loops(&with_3d_loops(loops), &[0, 1], &both);
        assert_eq!(two(&["efgh", "ijkl"]), [Some(1), Some(0)], "the first drawn again");
        assert_eq!(two(&["ijkl"]), [None, None], "both gone, one drawn");
        assert_eq!(two(&["dijk", "hlmn"]), [Some(0), Some(1)], "three sides of each drawn again");
        // The sketch's only loop: any number of sides drawn again.
        let alone = saved(&["abcd"], 0);
        assert_eq!(found(&["defg"], 0, &alone), Some(0), "three sides drawn again");
        assert_eq!(found(&["efgh"], 0, &alone), Some(0), "all four drawn again");
        assert_eq!(found(&["defg", "hijk"], 0, &alone), Some(0), "three sides drawn again beside a new loop");
        assert_eq!(found(&["efgh", "ijkl"], 0, &alone), None, "two new loops");
        assert_eq!(found(&["efgh"], 0, &saved(&["abcd", "efgh"], 0)), None, "the loop left was there beside it");
        assert_eq!(found(&["a"], 0, &saved(&["ab", "ab"], 0)), None, "part of it");
        for (now, mostly_new) in [("efgh", true), ("defg", true), ("cdef", false), ("abcde", false), ("a", false)] {
            assert_eq!(patch_loop_mostly_new(&with_3d_loops(&[now]), &alone[0], 0), mostly_new, "{now}");
        }
        // A curve that crosses itself bounds loops only their order tells apart.
        let second = saved(&["abcd", "w", "w"], 2);
        assert_eq!(found(&["w", "w"], 2, &second), Some(1));
        assert_eq!(found(&["w", "abcd"], 2, &second), None);
        // A loop that had another's curves and one more: without that one, the other is not it.
        let wider = saved(&["w", "wx"], 1);
        assert_eq!(found(&["wx"], 1, &wider), Some(0));
        assert_eq!(found(&["w"], 1, &wider), None);
        assert_eq!(found(&["w", "wy"], 1, &wider), Some(1), "drawn again");
        // Two loops of the same curves (a closed curve with a line across it): neither is the whole.
        assert_eq!(found(&["w"], 0, &saved(&["wx", "wx"], 0)), None);
        assert_eq!(found(&["wx"], 0, &saved(&["w", "wx"], 0)), None);
        // Without curves saved for it the index stands: an older design, or one whose patch a
        // release that does not know them gave another loop.
        assert_eq!(found(&["abcd", "efgh"], 1, &[]), Some(1));
        assert_eq!(found(&["abcd", "efgh"], 2, &[]), None);
        assert_eq!(found(&["abcd", "efgh"], 0, &own), Some(0));
        let mut other_sketch = with_3d_loops(&["efgh", "abcd"]);
        other_sketch.feature += 1;
        assert_eq!(patch_loops(&other_sketch, &[1], &own), [Some(1)], "given a loop of another sketch");
        assert!(capture_patch_loops(&with_3d_loops(&["abcd"]), &[0, 1]).is_empty(), "a loop the sketch lacks has no curves to save");
    }

    /// A sketch of closed loops through shared corners, solved, then `construction` construction
    /// lines and `circles` drawn circles r1 far away added, as a sketch grows after a feature saved
    /// its default pick.
    fn solved_loops(loops: &[&[[f64; 2]]], construction: usize, circles: usize) -> SolvedSketch {
        let mut sketch = Sketch::new();
        for corners in loops {
            let points: Vec<_> = corners.iter().map(|[x, y]| sketch.add_point(Vec2::new(*x, *y), None).unwrap()).collect();
            for index in 0..points.len() {
                sketch.add_line_pts(points[index], points[(index + 1) % points.len()], None).unwrap();
            }
        }
        let report = solve(&mut sketch);
        if construction > 0 {
            // More curves than a sketch takes by default: one read from a design made with the
            // limit raised (Preferences › Sketch › Largest sketch), as adding them would refuse.
            let p = sketch.add_point(Vec2::new(0., 1000.), None).unwrap();
            let q = sketch.add_point(Vec2::new(1., 1000.), None).unwrap();
            let line = sketch.add_line_pts(p, q, Some("k0")).unwrap();
            sketch.curves[line].construction = true;
            let mut saved = serde_json::to_value(&sketch).unwrap();
            let curves = saved["curves"].as_array_mut().unwrap();
            let template = curves.last().unwrap().clone();
            for k in 1..construction {
                let mut copy = template.clone();
                copy["id"] = json!(format!("k{k}"));
                curves.push(copy);
            }
            sketch = serde_json::from_value(saved).unwrap();
            assert_eq!(sketch.curves.iter().filter(|c| c.construction).count(), construction);
        }
        for k in 0..circles {
            sketch.add_circle(Vec2::new(-1000. - 3. * (k % 100) as f64, 3. * (k / 100) as f64), 1., None, None).unwrap();
        }
        let profiles = find_profiles(&sketch);
        SolvedSketch {
            guessed_side_names: false,
            feature: 1,
            name: "S".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
        }
    }

    fn built_area(ss: &SolvedSketch, sel: &ProfileSel) -> f64 {
        crate::select_profiles(ss, sel).unwrap().iter().map(|r| r.area()).sum()
    }

    fn named_area(ss: &SolvedSketch, sel: &ProfileSel) -> f64 {
        profile_selection_indices(ss, sel).unwrap().iter().map(|i| ss.profiles[*i].region.area()).sum()
    }

    /// Four strips 12 x 1 laid out as a #, which close off a 6 x 6 gap (#19963), and a 10 x 10
    /// square with a 4 x 4 hole.
    const STRIPS: [&[[f64; 2]]; 4] = [
        &[[-6., 3.], [6., 3.], [6., 4.], [-6., 4.]],
        &[[-6., -4.], [6., -4.], [6., -3.], [-6., -3.]],
        &[[-4., -6.], [-3., -6.], [-3., 6.], [-4., 6.]],
        &[[3., -6.], [4., -6.], [4., 6.], [3., 6.]],
    ];
    const HOLED: [&[[f64; 2]]; 2] = [&[[0., 0.], [10., 0.], [10., 10.], [0., 10.]], &[[3., 3.], [7., 3.], [7., 7.], [3., 7.]]];

    /// A saved default pick (#33362) means the same regions however large the sketch grows: the
    /// gap of the # stays out (44, not 80 with it filled) and the hole stays open (84, not 100),
    /// past the gap search's curve limit and past the profile limit a feature is made within,
    /// where a feature made now takes every profile, as before. The regions an editor names are
    /// the ones built.
    #[test]
    fn the_default_pick_means_the_same_regions_however_large_the_sketch_grows() {
        for (loops, material) in [(&STRIPS[..], 44.), (&HOLED[..], 84.)] {
            for (construction, circles) in [(0, 0), (0, 1), (20_001, 0), (0, 10_001)] {
                let ss = solved_loops(loops, construction, circles);
                let extra = circles as f64 * std::f64::consts::PI;
                let built = built_area(&ss, &ProfileSel::DrawnMaterial);
                let named = named_area(&ss, &ProfileSel::DrawnMaterial);
                let case = format!("{material} with {construction} construction lines, {circles} circles");
                assert!((built - material - extra).abs() < 1e-6 * (1. + extra), "{case}: built {built}");
                assert!((named - built).abs() < 1e-6 * (1. + extra), "{case}: named {named}, built {built}");
            }
        }
        // Past the limits, a feature made now takes every profile, as before: the limits were crossed.
        assert_eq!(default_profile_selection(&solved_loops(&STRIPS, 20_001, 0)), ProfileSel::All);
        assert_eq!(default_profile_selection(&solved_loops(&HOLED, 0, 10_001)), ProfileSel::All);
        assert_ne!(default_profile_selection(&solved_loops(&STRIPS, 0, 0)), ProfileSel::All);
        // The # beside the holed square, past the gap search's limit: a feature made now finds
        // the hole but not the gap, so it saves the default pick, which builds without the gap
        // from the first evaluation on, as under the limit (44 + 84).
        let loops: Vec<Vec<[f64; 2]>> =
            STRIPS.iter().map(|l| l.to_vec()).chain(HOLED.iter().map(|l| l.iter().map(|[x, y]| [x + 20., *y]).collect())).collect();
        let moved: Vec<&[[f64; 2]]> = loops.iter().map(Vec::as_slice).collect();
        for construction in [0, 20_001] {
            let ss = solved_loops(&moved, construction, 0);
            assert_ne!(default_profile_selection(&ss), ProfileSel::All, "{construction}");
            let built = built_area(&ss, &ProfileSel::DrawnMaterial);
            assert!((built - 128.).abs() < 1e-6, "{construction}: {built}");
        }
        for loops in [&STRIPS[..], &HOLED[..]] {
            let ss = solved_loops(loops, 0, 0);
            assert_eq!(default_profile_selection_within(&ss, 0, true), ProfileSel::All);
            assert_ne!(default_profile_selection_within(&ss, usize::MAX, false), ProfileSel::All);
        }
    }

    #[test]
    fn a_split_loop_falls_back_to_its_pieces_only_when_evaluating() {
        let loops = ProfileSel::Curves {
            loops: vec![vec!["a".into(), "b".into(), "c".into(), "d".into()]],
            sides: Vec::new(),
            holes: Vec::new(),
            beside: Vec::new(),
        };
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
            holes: Vec::new(),
            beside: Vec::new(),
        };
        assert!(crate::select_profiles(&whole, &few).is_err());
    }

    /// A star of `count` teeth between radius 6 and 10, its two lines `up` and `down` repeated by a
    /// pattern, solved. `count` teeth of a star have the area count * 6 * 10 * sin(π / count).
    fn solved_star(sketch: &mut Sketch, count: usize) -> SolvedSketch {
        let kind = |sketch: &Sketch| solidcraft_sketch::SketchPatternKind::Circular {
            center: sketch.points[0].id.clone(),
            count,
            angle: 360.,
            alignment: Default::default(),
            reversed: false,
        };
        // A new sketch has its origin, the star's center.
        if sketch.patterns.is_empty() {
            let ends: Vec<_> = (1..4).map(|x| sketch.add_point(Vec2::new(f64::from(x), 0.), None).unwrap()).collect();
            sketch.add_line_pts(ends[0], ends[1], Some("up")).unwrap();
            sketch.add_line_pts(ends[1], ends[2], Some("down")).unwrap();
            sketch.patterns.push(solidcraft_sketch::SketchPattern {
                id: "teeth".into(),
                entities: vec!["up".into(), "down".into()],
                kind: kind(sketch),
                count_expression: None,
                instances: Vec::new(),
                expressions: Default::default(),
                groups: Vec::new(),
            });
        }
        for (index, (radius, half)) in [(6., 0.), (10., 1.), (6., 2.)].into_iter().enumerate() {
            let angle = half * std::f64::consts::PI / count as f64;
            sketch.points[index + 1].pos = Vec2::new(radius * angle.det_cos(), radius * angle.det_sin());
        }
        let kind = kind(sketch);
        sketch.update_pattern(0, kind).unwrap();
        resolved(sketch)
    }

    fn resolved(sketch: &Sketch) -> SolvedSketch {
        SolvedSketch {
            feature: 1,
            name: "S".into(),
            plane: Plane::XY,
            sketch: sketch.clone(),
            report: solve(&mut sketch.clone()),
            profiles: find_profiles(sketch),
            profiles_3d: Vec::new(),
            ends: Default::default(),
            guessed_side_names: false,
        }
    }

    /// The same star, picked at 10 teeth, at any other count (#29098), whether the pick is saved by
    /// its curves or by their sides too. Only while a feature is evaluated.
    #[test]
    fn a_loop_follows_the_number_of_copies_in_a_sketch_pattern_only_when_evaluating() {
        let mut sketch = Sketch::new();
        let ten = solved_star(&mut sketch, 10);
        assert_eq!(ten.profiles.len(), 1);
        let picked = capture_profile_selection(&ten, &[0]).unwrap();
        let ProfileSel::Curves { loops, .. } = &picked else { panic!("{picked:?}") };
        let plain = ProfileSel::Curves { loops: loops.clone(), sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
        let sided = sided_capture(&ten, &[0]).unwrap();
        assert!(matches!(sided, ProfileSel::SidedCurves { .. }), "{sided:?}");
        // Copies that went away are said: they could be curves somebody deleted.
        for (count, said) in [(13, 0), (24, 0), (10, 0), (7, 1), (4, 1), (3, 1)] {
            let star = solved_star(&mut sketch, count);
            for pick in [&picked, &plain, &sided] {
                let (found, notes) = profile_selection_indices_lenient(&star, pick).unwrap();
                assert_eq!((found.as_slice(), notes.len()), ([0].as_slice(), said), "{count} teeth: {notes:?}");
                assert!(notes.iter().all(|note| crate::profile_fallback_parts(note).is_some()), "{count} teeth: {notes:?}");
                let area = built_area(&star, pick);
                let want = 60. * count as f64 * (std::f64::consts::PI / count as f64).det_sin();
                assert!((area - want).abs() < 1e-9 * want, "{count} teeth: {area} mm², {want} by hand");
                if count != 10 {
                    assert!(profile_selection_indices(&star, pick).is_err(), "{count} teeth: a command's pick stays exact");
                }
            }
        }
    }

    /// Another change of the outline than the number of copies still says so: a curve drawn by hand
    /// in place of a copy is no copy, and two regions that could be the saved one are not told apart.
    #[test]
    fn a_change_of_a_patterned_loop_that_is_not_its_count_keeps_its_warning() {
        let mut sketch = Sketch::new();
        let picked = capture_profile_selection(&solved_star(&mut sketch, 10), &[0]).unwrap();
        // The pattern is broken up, as deleting a copy does: its lines are lines like others.
        let copy = sketch.patterns[0].instances[4].curves[0].clone();
        let at = sketch.curves.iter().position(|curve| curve.id == copy).unwrap();
        let Some(solidcraft_sketch::Shape::Line { a, b }) = sketch.shape(at) else { panic!("{copy}") };
        let mut broken = sketch.clone();
        broken.remove_curves(&[at]);
        broken.prune_patterns();
        assert!(broken.patterns.is_empty());
        let ends = [a, b].map(|end| broken.add_point(end, None).unwrap());
        broken.add_line_pts(ends[0], ends[1], Some("by-hand")).unwrap();
        let (found, notes) = profile_selection_indices_lenient(&resolved(&broken), &picked).unwrap();
        assert_eq!((found, notes.len()), (vec![0], 1), "{notes:?}");
        assert!(notes[0].contains("`by-hand` new"), "{notes:?}");
        // A line drawn across the star beside a new count: neither half is the region picked.
        solved_star(&mut sketch, 12);
        let ends = [sketch.patterns[0].instances[2].points[0].1.clone(), sketch.patterns[0].instances[8].points[0].1.clone()];
        let ends = ends.map(|id| sketch.resolve_point(&id).unwrap());
        sketch.add_line_pts(ends[0], ends[1], Some("across")).unwrap();
        let halves = resolved(&sketch);
        assert_eq!(halves.profiles.len(), 2);
        assert_eq!(same_but_pattern_count(&halves, &loops_of(&picked)[0], None), None);
    }

    fn loops_of(selection: &ProfileSel) -> &[Vec<String>] {
        match selection {
            ProfileSel::Curves { loops, .. } => loops,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_loop_whose_curves_are_all_deleted_is_left_out_only_when_evaluating() {
        let square = || vec!["a".to_string(), "b".into(), "c".into(), "d".into()];
        let ss = solved_square(&[]);
        // A circle saved as its two pieces, then deleted.
        let gone = vec!["e".to_string(), "e".into()];
        let both = ProfileSel::Curves { loops: vec![gone.clone(), square()], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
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
                ProfileSel::Curves { loops: vec![gone.clone()], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() },
                ProfileSel::Curves { loops: vec![square()], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() },
            ],
        };
        assert_eq!(profile_selection_indices_lenient(&ss, &mixed).unwrap().0, vec![0]);
        // Nothing left: the error for the deleted loop stands.
        let alone = ProfileSel::Curves { loops: vec![gone], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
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
        let legacy_spans = ProfileSel::Curves { loops: vec![profile.outer_curves.clone()], sides: Vec::new(), holes: Vec::new(), beside: Vec::new() };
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
                    target_features: Vec::new(),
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
                        to_guessed_end: false,
                        to_next: false,
                        profile_offset: None,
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

    /// #35262: a non-offset `WholeBoundaries` profile whose outer loop is edited (trimmed/split
    /// by a new curve, or cut across by a line) falls back under `profile_selection_indices_lenient`
    /// with a localized warning note just like `ProfileSel::Curves`, while strict
    /// `profile_selection_indices` still requires an exact match.
    #[test]
    fn whole_boundaries_falls_back_through_sketch_trim_and_split_like_curves() {
        // 1. Trimmed corner of rectangle `a, b, c, d` replaced with diagonal `e` (`a, b, c, d, e`).
        let mut sketch = Sketch::new();
        let p0 = sketch.add_point(Vec2::new(0., 0.), None).unwrap();
        let p1 = sketch.add_point(Vec2::new(70., 0.), None).unwrap();
        let p2 = sketch.add_point(Vec2::new(100., 30.), None).unwrap();
        let p3 = sketch.add_point(Vec2::new(100., 60.), None).unwrap();
        let p4 = sketch.add_point(Vec2::new(0., 60.), None).unwrap();
        sketch.add_line_pts(p0, p1, Some("l1")).unwrap();
        sketch.add_line_pts(p1, p2, Some("l5")).unwrap();
        sketch.add_line_pts(p2, p3, Some("l2")).unwrap();
        sketch.add_line_pts(p3, p4, Some("l3")).unwrap();
        sketch.add_line_pts(p4, p0, Some("l4")).unwrap();
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        let ss = SolvedSketch {
            guessed_side_names: false,
            feature: 1,
            name: "Sketch1".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        let sel = ProfileSel::WholeBoundaries {
            profiles: vec![WholeProfileBoundary { outer: vec!["l1".into(), "l2".into(), "l3".into(), "l4".into()], holes: Vec::new() }],
        };
        assert!(profile_selection_indices(&ss, &sel).is_err(), "strict lookup stays exact");
        let (indices, notes) = profile_selection_indices_lenient(&ss, &sel).expect("lenient fallback finds trimmed profile");
        assert_eq!(indices, vec![0]);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("shares 4 of its 4 curves"), "{notes:?}");
        assert_eq!(profile_fallback_notes(&ss, &sel), notes);

        // 2. Two-curve spline loop `["s1", "s2"]` where `s2` was trimmed/split into `s3, l1, s4`.
        let mut sp = Sketch::new();
        let a = sp.add_point(Vec2::new(0., 0.), None).unwrap();
        let b = sp.add_point(Vec2::new(10., 10.), None).unwrap();
        let c = sp.add_point(Vec2::new(20., 0.), None).unwrap();
        let d = sp.add_point(Vec2::new(15., -8.), None).unwrap();
        let e = sp.add_point(Vec2::new(5., -8.), None).unwrap();
        let fit = |pts: Vec<usize>| solidcraft_sketch::CurveKind::Spline {
            pts,
            control: false,
            degree: 3,
            periodic: false,
            nurbs: None,
            handles: Vec::new(),
        };
        sp.add_curve(fit(vec![a, b, c]), Some("s1")).unwrap();
        sp.add_curve(fit(vec![c, d]), Some("s3")).unwrap();
        sp.add_line_pts(d, e, Some("l1")).unwrap();
        sp.add_curve(fit(vec![e, a]), Some("s4")).unwrap();
        let sp_report = solve(&mut sp);
        let sp_profiles = find_profiles(&sp);
        let sp_ss = SolvedSketch {
            guessed_side_names: false,
            feature: 2,
            name: "SplineSketch".into(),
            plane: Plane::XY,
            sketch: sp,
            report: sp_report,
            profiles: sp_profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        let sp_sel =
            ProfileSel::WholeBoundaries { profiles: vec![WholeProfileBoundary { outer: vec!["s1".into(), "s2".into()], holes: Vec::new() }] };
        let (sp_indices, sp_notes) = profile_selection_indices_lenient(&sp_ss, &sp_sel).expect("lenient fallback finds split spline profile");
        assert_eq!(sp_indices, vec![0]);
        assert_eq!(sp_notes.len(), 1, "{sp_notes:?}");
        assert!(sp_notes[0].contains("shares 1 of its 2 curves"), "{sp_notes:?}");

        // 3. Outer loop cut across by a new chord line: takes both pieces inside it.
        let split = solved_square(&[("cut", [5., 0., 5., 10.])]);
        let cut_sel = ProfileSel::WholeBoundaries {
            profiles: vec![WholeProfileBoundary { outer: vec!["a".into(), "b".into(), "c".into(), "d".into()], holes: Vec::new() }],
        };
        let (cut_indices, cut_notes) = profile_selection_indices_lenient(&split, &cut_sel).expect("lenient fallback takes split pieces");
        assert_eq!(cut_indices.len(), 2, "{cut_indices:?}");
        assert_eq!(cut_notes.len(), 1, "{cut_notes:?}");
        assert!(cut_notes[0].contains("is cut by another curve now"), "{cut_notes:?}");

        // 4. Ellipse with a circular hole split by a chord not touching the hole: neither piece
        // has a complete outer boundary and only one holds the hole, yet the saved hole is intact
        // across the pieces. Adding a second hole still refuses.
        let mut ell = Sketch::new();
        let ec = ell.add_point(Vec2::new(0., 0.), None).unwrap();
        let em = ell.add_point(Vec2::new(20., 0.), None).unwrap();
        ell.add_curve(solidcraft_sketch::CurveKind::Ellipse { c: ec, m: em, r: 10. }, Some("e1")).unwrap();
        ell.add_circle(Vec2::new(-8., 0.), 2., None, Some("h1")).unwrap();
        let cp0 = ell.add_point(Vec2::new(4., -12.), None).unwrap();
        let cp1 = ell.add_point(Vec2::new(4., 12.), None).unwrap();
        ell.add_line_pts(cp0, cp1, Some("chord")).unwrap();
        let ell_report = solve(&mut ell);
        let ell_profiles = find_profiles(&ell);
        let ell_ss = SolvedSketch {
            guessed_side_names: false,
            feature: 3,
            name: "EllipseSketch".into(),
            plane: Plane::XY,
            sketch: ell.clone(),
            report: ell_report,
            profiles: ell_profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        let ell_sel =
            ProfileSel::WholeBoundaries { profiles: vec![WholeProfileBoundary { outer: vec!["e1".into()], holes: vec![vec!["h1".into()]] }] };
        let (ell_indices, ell_notes) = profile_selection_indices_lenient(&ell_ss, &ell_sel).expect("holed ellipse split by chord falls back");
        assert_eq!(ell_indices.len(), 2, "{ell_indices:?}");
        assert_eq!(ell_notes.len(), 1, "{ell_notes:?}");
        assert!(ell_notes[0].contains("is cut by another curve now"), "{ell_notes:?}");

        ell.add_circle(Vec2::new(10., 0.), 1.5, None, Some("h2")).unwrap();
        let ell_report2 = solve(&mut ell);
        let ell_profiles2 = find_profiles(&ell);
        let ell_ss2 = SolvedSketch {
            guessed_side_names: false,
            feature: 3,
            name: "EllipseSketch".into(),
            plane: Plane::XY,
            sketch: ell,
            report: ell_report2,
            profiles: ell_profiles2,
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        assert!(profile_selection_indices_lenient(&ell_ss2, &ell_sel).is_err(), "changed hole set must still be refused");
    }

    /// A sketch of curves by name: two points a line, three an arc (centre first), four a cubic.
    fn solved_curves(curves: &[(&str, &[[f64; 2]])]) -> SolvedSketch {
        let mut sketch = Sketch::new();
        for (id, points) in curves {
            let points: Vec<Vec2> = points.iter().map(|[x, y]| Vec2::new(*x, *y)).collect();
            match points.as_slice() {
                [a, b] => sketch.add_line(*a, *b, None, None, Some(id)).unwrap(),
                [center, a, b] => sketch.add_arc(*center, *a, *b, [None; 3], Some(id)).unwrap(),
                _ => {
                    let pts = points.iter().map(|p| sketch.add_point(*p, None).unwrap()).collect();
                    let kind =
                        solidcraft_sketch::CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
                    sketch.add_curve(kind, Some(id)).unwrap()
                }
            };
        }
        let report = solve(&mut sketch);
        let profiles = find_profiles(&sketch);
        SolvedSketch {
            feature: 1,
            name: "S".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles,
            profiles_3d: Vec::new(),
            ends: Default::default(),
            guessed_side_names: false,
        }
    }

    fn area_by_names(ss: &SolvedSketch, pick: &[&str]) -> Result<f64> {
        let loops = vec![pick.iter().map(|id| id.to_string()).collect()];
        let (found, _) =
            profile_selection_indices_lenient(ss, &ProfileSel::Curves { loops, sides: Vec::new(), holes: Vec::new(), beside: Vec::new() })?;
        Ok(found.iter().map(|&index| ss.profiles[index].area).sum())
    }

    /// #42752: the segment between a line and an arc, one of them drawn twice, picked by any of the
    /// names, is its pieces when another curve cuts it.
    #[test]
    fn a_pick_by_a_side_drawn_twice_takes_the_pieces_of_a_cut_area() {
        let l1: (&str, &[[f64; 2]]) = ("l1", &[[10., 30.], [-10., 30.]]);
        let arc: &[[f64; 2]] = &[[0., 54.], [-10., 30.], [10., 30.]];
        let (a1, a2) = (("a1", arc), ("a2", arc));
        let long: (&str, &[[f64; 2]]) = ("l1", &[[10., 30.], [-2., 30.]]);
        let overlap: (&str, &[[f64; 2]]) = ("l2", &[[2., 30.], [-10., 30.]]);
        let whole = 26.0 * 26.0 * (10.0_f64 / 26.0).det_asin() - 10.0 * 24.0;
        let middle: (&str, &[[f64; 2]]) = ("c1", &[[0., 31.], [0., 27.]]);
        let right: (&str, &[[f64; 2]]) = ("c1", &[[5., 31.], [5., 27.]]);
        let left: (&str, &[[f64; 2]]) = ("c2", &[[-5., 31.], [-5., 27.]]);
        let across: (&str, &[[f64; 2]]) = ("c1", &[[-12., 29.2], [12., 29.2]]);
        let twice = [l1, a1, a2];
        for (drawn, pick) in [
            (&twice[..], &["l1", "a1"][..]),
            (&twice, &["l1", "a2"]),
            (&twice, &["l1", "a1", "a2"]),
            (&[long, overlap, a1], &["l1", "l2", "a1"]),
            (&[long, overlap, a1, a2], &["l1", "l2", "a2"]),
        ] {
            for cuts in [&[][..], &[middle], &[right], &[right, left], &[across]] {
                let curves = [drawn, cuts].concat();
                let area = area_by_names(&solved_curves(&curves), pick);
                assert!(matches!(area, Ok(area) if (area - whole).abs() < 1e-3), "{pick:?} cut by {cuts:?}: {area:?} for {whole}");
            }
        }
        // An island in the area stays a hole, and doesn't keep the pieces from filling it.
        let island: [(&str, &[[f64; 2]]); 4] = [
            ("h1", &[[3., 28.8], [3.5, 28.8]]),
            ("h2", &[[3.5, 28.8], [3.5, 29.3]]),
            ("h3", &[[3.5, 29.3], [3., 29.3]]),
            ("h4", &[[3., 29.3], [3., 28.8]]),
        ];
        let area = area_by_names(&solved_curves(&[&twice[..], &island, &[middle]].concat()), &["l1", "a2"]);
        assert!(matches!(area, Ok(area) if (area - (whole - 0.25)).abs() < 1e-3), "with an island: {area:?} for {whole} - 0.25");
        // The island saved as a hole, and the cut goes through it: its pieces stay out, and still count
        // as filling the outline.
        let ss = solved_curves(&[&twice[..], &island, &[("c1", &[[3.2, 31.], [3.2, 27.]])]].concat());
        let names = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| id.to_string()).collect() };
        let pick = ProfileSel::Curves {
            loops: vec![names(&["l1", "a2"])],
            sides: Vec::new(),
            holes: vec![vec![names(&["h1", "h2", "h3", "h4"])]],
            beside: Vec::new(),
        };
        let (found, _) = profile_selection_indices_lenient(&ss, &pick).unwrap();
        let area: f64 = found.iter().map(|&index| ss.profiles[index].area).sum();
        assert!((area - (whole - 0.25)).abs() < 1e-3, "with a hole that is cut: {area} for {whole} - 0.25");
    }

    /// #42752: a corner of the picked area is cut off, so the curves of the pick close nothing on their
    /// own. The top is two lines that overlap, or one line drawn twice in one place; the area with
    /// all of the curves is the one picked.
    #[test]
    fn a_pick_by_overlapping_lines_follows_a_corner_that_is_cut_off() {
        let sides: [(&str, &[[f64; 2]]); 3] = [("d", &[[0., 10.], [0., 0.]]), ("c", &[[20., 10.], [8., 10.]]), ("c2", &[[12., 10.], [0., 10.]])];
        let whole: [(&str, &[[f64; 2]]); 2] = [("a", &[[0., 0.], [20., 0.]]), ("b", &[[20., 0.], [20., 10.]])];
        let cut: [(&str, &[[f64; 2]]); 3] = [("a", &[[0., 0.], [17., 0.]]), ("b", &[[20., 3.], [20., 10.]]), ("e", &[[17., 0.], [20., 3.]])];
        for (more, want) in [(&whole[..], 200.), (&cut, 195.5)] {
            let area = area_by_names(&solved_curves(&[&sides[..], more].concat()), &["a", "b", "c", "c2", "d"]);
            assert!(matches!(area, Ok(area) if (area - want).abs() < 1e-9), "{area:?} for {want}");
            let twice: [(&str, &[[f64; 2]]); 3] = [("d", &[[0., 10.], [0., 0.]]), ("c", &[[20., 10.], [0., 10.]]), ("c2", &[[0., 10.], [20., 10.]])];
            for top in ["c", "c2"] {
                let area = area_by_names(&solved_curves(&[&twice[..], more].concat()), &["a", "b", top, "d"]);
                assert!(matches!(area, Ok(area) if (area - want).abs() < 1e-9), "{top}: {area:?} for {want}");
            }
        }
    }

    /// The other side of #42752: a saved sliver between the second drawing and a line, which is
    /// part of the area beside it now, is refused. It never becomes that area. Where the second
    /// drawing divides an area, a pick of one part takes that part alone.
    #[test]
    fn a_pick_of_a_sliver_beside_a_side_drawn_twice_never_becomes_the_area_beside_it() {
        let corner = solved_curves(&[
            ("l", &[[0., 0.], [20., 0.]]),
            ("r", &[[20., 0.], [20., 10.]]),
            ("s1", &[[0., 0.], [8., 0.], [16., 0.], [20., 10.]]),
            ("s2", &[[0., 0.], [8., -0.008], [16., 0.], [20., 10.]]),
        ]);
        let cubic = |middle: f64| {
            let control = 2. * middle - 0.1;
            let y = (0.1 + 2. * control) / 3.;
            [[0., 0.1], [20. / 3., y], [40. / 3., y], [20., 0.1]]
        };
        let plate = solved_curves(&[
            ("l", &[[0., 0.], [20., 0.]]),
            ("r", &[[20., 0.], [20., 0.1]]),
            ("t", &[[0., 0.1], [0., 0.]]),
            ("s1", &cubic(0.0005)),
            ("s2", &cubic(-0.004)),
        ]);
        for pick in [&["l", "s2"][..], &["l", "s1", "s2"]] {
            let area = area_by_names(&corner, pick);
            assert!(area.is_err(), "{pick:?}: {area:?} of {:?}", corner.profiles.iter().map(|p| p.area).collect::<Vec<_>>());
        }
        // `s2` cuts the plate into areas of their own: what it closes under the line, 2/3 · 0.004 · 3.92
        // by its curves, and the corner to the left of that. Each pick takes its own, not one beside it.
        for (pick, want) in [(&["l", "s2"][..], 0.0105), (&["l", "s2", "t"], 0.3119)] {
            let area = area_by_names(&plate, pick);
            let areas = plate.profiles.iter().map(|p| p.area).collect::<Vec<_>>();
            assert!(matches!(area, Ok(area) if (area - want).abs() < 0.004), "{pick:?}: {area:?} for {want} of {areas:?}");
        }

        // The triangle between `c` and `c2` is gone once the end of `c2` is moved onto the corner.
        for (y, want) in [(13., Some(30.)), (10., None)] {
            let triangle = solved_curves(&[
                ("a", &[[0., 0.], [20., 0.]]),
                ("b", &[[20., 0.], [20., 13.]]),
                ("d", &[[0., 10.], [0., 0.]]),
                ("c", &[[0., 10.], [20., 10.]]),
                ("c2", &[[0., 10.], [20., y]]),
            ]);
            let area = area_by_names(&triangle, &["c", "c2", "b"]).ok();
            assert!(area.is_some() == want.is_some() && area.zip(want).is_none_or(|(a, b)| (a - b).abs() < 1e-9), "{y}: {area:?}");
        }

        // A plate whose top is four splines that overlap. `s1` and `s2` close three crumbs on their own
        // and are both on its outline by their own names.
        let overlapping = solved_curves(&[
            ("a", &[[0., 0.], [20., 0.]]),
            ("b", &[[20., 0.], [20., 10.]]),
            ("d", &[[0., 10.], [0., 0.]]),
            ("s1", &[[0., 10.], [3.15986, 6.84013], [6.31973, 5.17798], [9.47959, 5.01353]]),
            ("s2", &[[4.4276, 6.55258], [8.88137, 4.07076], [13.33513, 4.56435], [17.7889, 8.03335]]),
            ("s3", &[[14.07886, 5.83184], [15.3801, 6.36261], [16.68133, 7.14736], [17.98256, 8.18608]]),
            ("s4", &[[15.64301, 6.59219], [17.09534, 7.41172], [18.54767, 8.54767], [20., 10.]]),
        ]);
        let area = area_by_names(&overlapping, &["s1", "s2"]);
        assert!(area.is_err(), "{area:?} of {:?}", overlapping.profiles.iter().map(|p| p.area).collect::<Vec<_>>());

        // A plate of 150 whose top, drawn twice, comes within 0.001 of the bottom and past it, so that
        // the second drawing divides it there: into 133.28 and 16.65 by its curves.
        let plate: [(&str, &[[f64; 2]]); 5] = [
            ("l", &[[0., 0.], [30., 0.]]),
            ("r", &[[30., 0.], [30., 5.]]),
            ("t", &[[0., 20.], [0., 0.]]),
            ("s1", &[[0., 20.], [10., 0.0015], [20., -4.9985], [30., 5.]]),
            ("s2", &[[0., 20.], [10., -0.0045], [20., -5.0045], [30., 5.]]),
        ];
        // The large half has a hole of 30.
        let hole: [(&str, &[[f64; 2]]); 4] =
            [("h1", &[[2., 1.], [7., 1.]]), ("h2", &[[7., 1.], [7., 7.]]), ("h3", &[[7., 7.], [2., 7.]]), ("h4", &[[2., 7.], [2., 1.]])];
        // The small half is cut: its two pieces are taken, and nothing of the large half.
        let cut: [(&str, &[[f64; 2]]); 1] = [("c1", &[[28., -1.], [28., 8.]])];
        for (more, pick, want) in [(&hole[..], ["l", "s2", "t"], 103.28), (&cut, ["l", "s2", "r"], 16.65)] {
            let ss = solved_curves(&[&plate[..], more].concat());
            let area = area_by_names(&ss, &pick);
            let areas = ss.profiles.iter().map(|p| p.area).collect::<Vec<_>>();
            assert!(matches!(area, Ok(area) if (area - want).abs() < 0.02), "{pick:?}: {area:?} for {want} of {areas:?}");
        }
    }
}
