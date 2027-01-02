//! Welds copied along with their parts (#24180 W59): a set of parts placed again, moved, turned or
//! mirrored, takes the welds that lie wholly between them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::naming::{edge_names, face_names, strip_edge_piece, strip_piece};
use solidcraft_doc::weld::{FromEdges, WeldPick, WeldRecord, WeldSettings};
use solidcraft_doc::weld_beads::same_motion;
use solidcraft_doc::weld_build::TOUCH;
use solidcraft_doc::weld_follow::{on_sketches, tie_sketch_points};
use solidcraft_doc::weld_tolerance::ACCURACY;
use solidcraft_doc::{Document, Feature, FeatureKind, Mat, ModelBody, ModelState};
use solidcraft_geom::prelude::*;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::weld_along::{WeldAlongParams, WeldsAlong};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const ALONG: TypedContract<WeldAlongParams> = TypedContract::new();
pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("weld.along", "Copy Welds Along", crate::checked!("weld.along", along))
    .begins_edit()
    .icon("weld")
    .contract(&ALONG)
    .output(output_schema_for::<WeldsAlong>)
    .params("copies: [{from: placement, to: its copy}], each a list of occurrence ids from the top: the welds wholly between the parts of the `from` placements are made again between their copies → welds, notes")];

/// Copied bodies: what one part became, and where that is.
pub(crate) struct CopiedBody {
    /// The part, as the world names it (as a weld's picks do).
    from: String,
    /// What may hold its copy's faces, the copy of the same body first: in a mirrored assembly the
    /// left part's image is the copy's right one.
    to: Vec<String>,
    /// From the part to its copy, in the world: a move, or a reflection.
    by: Mat,
    /// The first of `to` is this very part moved by `by`: an instance, or a pattern's copy of the body.
    same: bool,
    /// Whether the part had this copy before the command.
    had: Had,
}

/// Whether a part had its copy in this place before a command. A weld whose parts all had one is there, or was deleted; the
/// greatest of its parts counts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Had {
    Yes,
    /// It had one, but perhaps not all of it, or it is not known.
    Unsure,
    No,
}

/// The bodies of placements copied `from` one path `to` another. `by`: the reflection of a mirror;
/// none for copies placed by a move, read from the two placements.
pub(crate) fn copied_bodies(s: &Session, copies: &[(Vec<u64>, Vec<u64>)], by: Option<Mat>) -> Vec<CopiedBody> {
    if s.doc.welds.is_empty() {
        return Vec::new();
    }
    let doc = s.design_document();
    copied_among(&doc, &doc.body_frames_with_source(&s.model.state()), copies, by)
}

/// A placed body: its name in the world, its own name, its component, its path and where it is.
type Placed = (String, String, u64, Vec<u64>, Mat);

/// A placement copied and its copy, each by its path from the top.
type FromTo = (Vec<u64>, Vec<u64>);

/// Copies, each with the body it is of.
type Pairs = Vec<(String, String)>;

/// [`copied_bodies`] among the placed bodies `frames` of `doc`.
fn copied_among(doc: &Document, frames: &[Placed], copies: &[(Vec<u64>, Vec<u64>)], by: Option<Mat>) -> Vec<CopiedBody> {
    let mut out = Vec::new();
    for (from, to) in copies {
        let there: Vec<&Placed> = frames.iter().filter(|(_, _, _, path, _)| path.starts_with(from)).collect();
        let made: Vec<&Placed> = frames.iter().filter(|(_, _, _, path, _)| path.starts_with(to)).collect();
        // from the one placement to the other, for a copy whose bodies are its own (Paste New)
        let whole = || {
            let (_, at) = doc.path_placement(from)?;
            let (_, now) = doc.path_placement(to)?;
            Some(solidcraft_doc::mat_mul(&now, &solidcraft_doc::mat_inverse(&at)?))
        };
        for (n, (name, source, _, path, at)) in there.iter().copied().enumerate() {
            let Some(inside) = path.strip_prefix(from.as_slice()) else { continue };
            let own = made.iter().copied().find(|(_, of, _, path, _)| of == source && path.strip_prefix(to.as_slice()) == Some(inside));
            let by = match (by, own) {
                (Some(by), _) => Some(by),
                (None, Some((.., now))) => solidcraft_doc::mat_inverse(at).map(|back| solidcraft_doc::mat_mul(now, &back)),
                (None, None) => whole(),
            };
            let Some(by) = by else { continue };
            // The bodies of an independent copy have names of their own, in the order of those copied.
            let twin = own.or_else(|| made.get(n).copied().filter(|_| made.len() == there.len()));
            let mut to: Vec<String> = twin.iter().map(|(name, ..)| name.clone()).collect();
            // an instance puts each body on its own twin; a mirror image may be another body's, and
            // an independent copy's order is a first guess: where the pick lands tells
            if own.is_none() || solidcraft_doc::occurrence_mirror::is_reflection(&by) {
                to.extend(made.iter().map(|(name, ..)| name).filter(|name| twin.is_none_or(|(own, ..)| own != *name)).cloned());
            }
            // (a mirrored placement shows the part turned, which is its image only where the part is symmetric)
            let same = own.is_some() && !solidcraft_doc::occurrence_mirror::is_reflection(&by);
            out.push(CopiedBody { from: name.clone(), to, by, same, had: Had::No });
        }
    }
    out
}

/// What a command did to the copies of component patterns, `before` it and now: the welds between
/// the parts patterned are made again between the parts of each new copy, and those wholly on
/// copies that are gone go with them. A copy that stays keeps its welds as they are, so one the
/// user deleted or changed there is not made again.
pub(crate) fn follow_patterns(s: &mut Session, before: &Document) -> WeldsAlong {
    let mut out = WeldsAlong::default();
    if s.doc.welds.is_empty() {
        return out;
    }
    let copies_of = |doc: &Document| -> Vec<Vec<u64>> {
        let kinds = doc.features.iter().map(|f| &f.kind);
        kinds.filter_map(|k| if let FeatureKind::Pattern { occurrences, .. } = k { Some(occurrences.clone()) } else { None }).collect()
    };
    let is: BTreeSet<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
    let gone: BTreeSet<u64> = copies_of(before).into_iter().flatten().filter(|id| !is.contains(id)).collect();
    if !gone.is_empty() {
        let frames = before.body_frames_with_source(&s.model.state());
        let parts: BTreeSet<&str> =
            frames.iter().filter(|(_, _, _, path, _)| path.iter().any(|id| gone.contains(id))).map(|(name, ..)| name.as_str()).collect();
        take_away(s, before, &parts);
    }
    let was: BTreeSet<u64> = before.occurrences.iter().map(|o| o.id).collect();
    if is.is_subset(&was) {
        return out;
    }
    // the copies of one step of the pattern belong together: the n-th of each part patterned
    let seeds = s.doc.pattern_occurrence_seeds();
    let parents: HashMap<u64, u64> = s.doc.occurrences.iter().map(|o| (o.id, o.parent)).collect();
    // (every place of it: its parent may be placed several times, each with welds of its own; too many to list, the first)
    let mut places: HashMap<u64, Vec<Vec<u64>>> = HashMap::new();
    let mut paths = |id: u64| -> Option<Vec<Vec<u64>>> {
        let parent = *parents.get(&id)?;
        let all = places.entry(parent).or_insert_with(|| {
            s.doc.component_placement_paths(parent).filter(|all| !all.is_empty()).unwrap_or_else(|| vec![s.doc.first_path(parent)])
        });
        Some(all.iter().map(|path| [path.as_slice(), &[id]].concat()).collect())
    };
    // (of each step the copies that are new, then those that were there)
    let mut steps: Vec<[Vec<FromTo>; 2]> = Vec::new();
    for copies in copies_of(&s.doc) {
        let first = steps.len();
        let mut met: BTreeMap<u64, usize> = BTreeMap::new();
        for copy in copies {
            let Some(&seed) = seeds.get(&copy) else { continue };
            let nth = met.entry(seed).or_default();
            if steps.len() <= first + *nth {
                steps.push(Default::default());
            }
            if let (Some(from), Some(to)) = (paths(seed), paths(copy))
                && let Some([new, old]) = steps.get_mut(first + *nth)
            {
                let kind = if was.contains(&copy) { old } else { new };
                kind.extend(from.into_iter().zip(to));
            }
            *nth += 1;
        }
    }
    steps.retain(|[new, _]| !new.is_empty());
    if steps.is_empty() {
        return out;
    }
    // where the bodies are, read once for all copies: a weld moves none of them
    let bodies: Vec<Vec<CopiedBody>> = {
        let doc = s.design_document();
        let frames = doc.body_frames_with_source(&s.model.state());
        let among = |copies: &[FromTo], had: Had| copied_among(&doc, &frames, copies, None).into_iter().map(move |c| CopiedBody { had, ..c });
        steps.iter().map(|[new, old]| among(new, Had::No).chain(among(old, Had::Yes)).collect()).collect()
    };
    let made = carry_all(s, &bodies, "");
    out.welds.extend(made.welds);
    out.notes.extend(made.notes);
    left_out(s, &bodies.iter().flatten().map(|c| c.from.clone()).collect(), &mut out);
    out
}

/// Tell of the welds that stay where they are because only some of their parts are among the `copied`: a rib patterned
/// along the plate it stands on.
fn left_out(s: &Session, copied: &BTreeSet<String>, out: &mut WeldsAlong) {
    let converted = s.converted_welds();
    for weld in s.doc.welds.iter().filter(|w| !w.suppressed && w.settings.path.is_none() && !converted.contains(&w.id)) {
        let parts: BTreeSet<&str> = weld.settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
        let (with, without): (Vec<&str>, Vec<&str>) = parts.into_iter().partition(|part| copied.contains(*part));
        if with.is_empty() || without.is_empty() {
            continue;
        }
        let (parts, were) = if without.len() == 1 { ("part", "was") } else { ("parts", "were") };
        let why = format!("its {parts} {} {were} not copied with {}", without.join(" and "), with.join(" and "));
        out.notes.push(format!("{} was not copied along: {why}", weld.name()));
        s.tell_not_copied(weld.name(), why);
    }
}

/// How many bodies feature `f` has names stored for.
fn names_of(f: &Feature) -> usize {
    f.body_names.iter().filter(|name| !name.is_empty()).count()
}

/// Take away the welds that were wholly on `parts` in the design `before`: those parts are gone.
fn take_away(s: &mut Session, before: &Document, parts: &BTreeSet<&str>) {
    let on_them = |w: &&WeldRecord| {
        let mut picked = w.settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).peekable();
        picked.peek().is_some() && picked.all(|b| parts.contains(b))
    };
    let lost: Vec<u64> = before.welds.iter().filter(on_them).map(|w| w.id).collect();
    if s.doc.welds.iter().any(|w| lost.contains(&w.id)) {
        let was = s.doc.clone();
        super::weld::remove(s, &lost);
        s.refresh_render(&was);
    }
}

/// The copies of `f`, a pattern or mirror of features that was `was` before the command, are named one after the other, so with
/// one more or one fewer a name is another copy's, while the faces keep their copy's number (`@F4.2`): each pick on a copy
/// goes to the one that has its face or edge now, and the welds wholly on copies that are not made any more go with them.
// shortcut: by the design's names, so not in the further places of a component placed several times; go by the placed bodies
// when one asks
fn follow_renamed(s: &mut Session, was: &Feature, f: &Feature) {
    let on_copy = |pick: &WeldPick| pick.body.as_ref().is_some_and(|body| was.body_names.contains(body));
    let Some(made) = s.model.result(f.id).map(|r| r.state.clone()) else { return };
    let tag = format!("@F{}.", f.id);
    let number = |name: &str| -> Option<String> {
        let (_, rest) = name.split_once(tag.as_str())?;
        Some(rest.chars().take_while(char::is_ascii_digit).collect())
    };
    let has = |body: &ModelBody, pick: &WeldPick| {
        pick.name.as_deref().is_some_and(|name| match pick.edge {
            Some(_) => edge_names(body).iter().any(|n| strip_edge_piece(n) == strip_edge_piece(name)),
            None => face_names(body).iter().any(|n| strip_piece(n) == strip_piece(name)),
        })
    };
    let not_made = |pick: &WeldPick| {
        let copy = pick.name.as_deref().and_then(number);
        copy.is_some() && !made.bodies.iter().any(|b| face_names(b).iter().any(|n| number(n) == copy))
    };
    let (mut lost, mut renamed) = (Vec::new(), Vec::new());
    for weld in &s.doc.welds {
        let picks: Vec<&WeldPick> = weld.settings.picks.values().flatten().collect();
        if !picks.is_empty() && picks.iter().copied().all(|pick| on_copy(pick) && not_made(pick)) {
            lost.push(weld.id);
            continue;
        }
        let other = |pick: &WeldPick| -> Option<(String, String)> {
            let body = pick.body.as_ref().filter(|_| on_copy(pick))?;
            if made.body(body).is_some_and(|b| has(b, pick)) {
                return None;
            }
            Some((body.clone(), made.bodies.iter().find(|b| has(b, pick))?.name.clone()))
        };
        let names: BTreeMap<String, String> = picks.iter().copied().filter_map(other).collect();
        if !names.is_empty() {
            renamed.push((weld.id, names));
        }
    }
    if lost.is_empty() && renamed.is_empty() {
        return;
    }
    let before = s.doc.clone();
    if !lost.is_empty() {
        super::weld::remove(s, &lost);
    }
    let doc = s.doc_mut();
    for (id, names) in renamed {
        let Some(weld) = doc.welds.iter_mut().find(|w| w.id == id) else { continue };
        for pick in weld.settings.picks.values_mut().flatten() {
            let beside = pick.from_edges.as_mut().and_then(|from| from.beside.as_mut());
            for part in [pick.body.as_mut(), beside].into_iter().flatten() {
                if let Some(now) = names.get(part.as_str()) {
                    part.clone_from(now);
                }
            }
        }
    }
    s.refresh_render(&before);
}

/// What each feature that copies bodies had made before a command: every copy with the body it is of (none while the
/// feature made nothing), and the names stored for its copies.
pub(crate) type CopiesBefore = HashMap<u64, (Option<HashMap<String, String>>, Vec<String>)>;

/// Whether each pattern and mirror of features or bodies made its copies when it was last looked at: none where it did,
/// else the design as it was when it last did, and whether that is known (not where it was opened, or came back by an
/// undo, without its copies).
pub(crate) type CopiesMade = HashMap<u64, Option<(Arc<Document>, bool)>>;

/// The patterns and mirrors of features or bodies, each with whether it makes its copies now.
fn making(s: &Session) -> Vec<(u64, bool)> {
    let limit = s.doc.marker.unwrap_or(s.doc.features.len());
    let makes = |f: &Feature| !f.suppressed && s.model.result(f.id).is_some_and(|r| r.error.is_none() && !r.skipped && !r.stale);
    s.doc.features.iter().enumerate().filter(|(_, f)| copied_from(f).is_some()).map(|(n, f)| (f.id, n < limit && makes(f))).collect()
}

/// Look, before a command, at the patterns not looked at yet: whether they make their copies.
pub(crate) fn look_at_copies(s: &mut Session) {
    if s.doc.welds.is_empty() || s.model.is_stale() {
        return;
    }
    for (id, makes) in making(s) {
        if !s.copies_made.contains_key(&id) {
            let seen = (!makes).then(|| (s.doc.clone(), false));
            s.copies_made.insert(id, seen);
        }
    }
}

/// The welds after a command that may have placed more or fewer copies: those of component patterns (`patterned`:
/// there is one, or was) and those of bodies patterned, mirrored or moved as copies.
pub(crate) fn follow_copies(s: &mut Session, before: &Document, copies: &CopiesBefore, patterned: bool) -> WeldsAlong {
    let mut out = if patterned { follow_patterns(s, before) } else { WeldsAlong::default() };
    let bodies = follow_bodies(s, before, copies);
    out.welds.extend(bodies.welds);
    out.notes.extend(bodies.notes);
    out
}

/// [`follow_patterns`] for the features that copy bodies. A copy a feature does not make for now (it is suppressed,
/// rolled back or fails) is not gone.
fn follow_bodies(s: &mut Session, before: &Document, copies: &CopiesBefore) -> WeldsAlong {
    let mut out = WeldsAlong::default();
    if s.doc.welds.is_empty() || s.model.is_stale() {
        return out;
    }
    let doc = s.doc.clone();
    // what each pattern was when it last made its copies: the design before this command, or, where it had failed or was
    // suppressed since, an older one
    // (none: before this command)
    let mut last: HashMap<u64, (Option<Arc<Document>>, bool)> = HashMap::new();
    let mut kept: Option<Arc<Document>> = None;
    for (id, makes) in making(s) {
        let seen = s.copies_made.remove(&id);
        let now = match (makes, seen) {
            (true, Some(seen)) => {
                last.insert(id, seen.map_or((None, true), |(was, known)| (Some(was), known)));
                None
            }
            (true, None) => None,
            (false, Some(Some(was))) => Some(was),
            (false, seen) => {
                let known = seen.is_some() || before.feature(id).is_none();
                Some((kept.get_or_insert_with(|| Arc::new(before.clone())).clone(), known))
            }
        };
        s.copies_made.insert(id, now);
    }
    let deleted = copies.iter().filter(|(id, _)| doc.feature(**id).is_none() && !before.feature(**id).is_some_and(Feature::repeats_features));
    let mut gone: BTreeSet<String> = deleted.flat_map(|(_, (was, _))| was.iter().flat_map(|was| was.keys().cloned())).collect();
    // (each with all its copies and those of them that were there)
    let mut made: Vec<(&Feature, Pairs, BTreeSet<String>)> = Vec::new();
    // (the copies of these are not known one by one)
    let mut spread: Vec<&Feature> = Vec::new();
    let now = s.model.state();
    // (as many names as before: none went, though one may be another now)
    let lost = |was: &Feature| -> Vec<String> {
        let fewer = doc.feature(was.id).is_none_or(|f| names_of(f) < names_of(was));
        was.body_names.iter().filter(|name| fewer && !name.is_empty() && now.body(name).is_none()).cloned().collect()
    };
    gone.extend(before.features.iter().filter(|f| copied_from(f).is_some() && doc.feature(f.id).is_none()).flat_map(lost));
    for f in doc.features.iter().take(doc.marker.unwrap_or(doc.features.len())) {
        if copied_from(f).is_none() && !matches!(f.kind, FeatureKind::Move { copy: true, .. }) {
            continue;
        }
        if f.suppressed || !s.model.result(f.id).is_some_and(|r| r.error.is_none() && !r.skipped && !r.stale) {
            continue;
        }
        // (copies of features are numbered anew when there are more or fewer: the name of an old one may be another's now, so
        // which are new is told by where they are)
        let sources = super::copy_sources_of(s, Some(f.id), &f.kind).filter(|_| !f.repeats_features());
        let known = sources.and_then(|sources| super::copy_pairs_for(s, f.id, &sources));
        let Some(pairs) = known else {
            if let Some(was) = before.feature(f.id) {
                follow_renamed(s, was, f);
            }
            spread.push(f);
            continue;
        };
        let was = copies.get(&f.id);
        if let Some((Some(was), _)) = was {
            let (mut of, mut now): (Vec<&String>, Vec<&String>) = (was.values().collect(), pairs.iter().map(|(_, source)| source).collect());
            of.sort();
            now.sort();
            // as many of each body as before: none came or went, though one may have a new name
            if of == now {
                continue;
            }
            gone.extend(was.keys().filter(|copy| !pairs.iter().any(|(now, _)| now == *copy)).cloned());
        }
        let there = |copy: &String| match was {
            Some((Some(was), _)) => was.contains_key(copy),
            Some((None, names)) => names.contains(copy),
            // (not read before the command: the design tells)
            None => before.feature(f.id).is_some_and(|f| f.body_names.contains(copy)),
        };
        let old: BTreeSet<String> = pairs.iter().filter(|(copy, _)| there(copy)).map(|(copy, _)| copy.clone()).collect();
        if old.len() < pairs.len() {
            made.push((f, pairs, old));
        }
    }
    if !gone.is_empty() {
        take_away(s, before, &gone.iter().map(String::as_str).collect());
    }
    for (f, pairs, old) in made {
        let (steps, unfound) = body_steps(s, f, &pairs, &old);
        let copied: BTreeSet<String> = steps.iter().flatten().map(|c| c.from.clone()).chain(unfound.iter().cloned()).collect();
        let made = carry_all(s, &steps, "");
        out.welds.extend(made.welds);
        out.notes.extend(made.notes);
        left_out(s, &copied, &mut out);
        if unfound.is_empty() {
            continue;
        }
        // (a weld none of whose parts is left has been copied, or told of, above)
        for weld in s.doc.welds.iter().filter(|w| !w.suppressed) {
            let parts: BTreeSet<&str> = weld.settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
            if parts.iter().any(|part| unfound.contains(*part)) && parts.iter().all(|part| copied.contains(*part)) {
                let why = format!("the copies of its parts are not where {} puts them", f.name);
                out.notes.push(format!("{} was not copied along: {why}", weld.name()));
                s.tell_not_copied(weld.name(), why);
            }
        }
    }
    for f in spread {
        let (was, known) = last.get(&f.id).map_or((before, false), |(was, known)| (was.as_deref().unwrap_or(before), *known));
        let (steps, unsure) = spread_steps(s, was, known, last.contains_key(&f.id), f);
        let how = if unsure { "had failed and works again" } else { "copied its parts before too" };
        let doubt = format!("{} {how}, so it is not known whether the weld on its copies was deleted; add it there where it is missing", f.name);
        let made = carry_all(s, &steps, &doubt);
        out.welds.extend(made.welds);
        out.notes.extend(made.notes);
        left_out(s, &steps.iter().flatten().map(|c| c.from.clone()).collect(), &mut out);
    }
    out
}

/// What a pattern or mirror of features or bodies copies; none for one of components, and for any other feature.
fn copied_from(f: &Feature) -> Option<(&[solidcraft_doc::FeatureId], &[solidcraft_doc::BodyName])> {
    match &f.kind {
        FeatureKind::Pattern { features, bodies, components, occurrences, .. } if components.is_empty() && occurrences.is_empty() => {
            Some((features.as_slice(), bodies.as_slice()))
        }
        FeatureKind::Mirror { features, bodies, .. } => Some((features.as_slice(), bodies.as_slice())),
        _ => None,
    }
}

/// How the pattern or mirror `f` moves what it copies, in the world where its component is placed first: once for each
/// copy.
fn motions_of(doc: &Document, model: &ModelState, f: &Feature) -> Vec<Mat> {
    if let FeatureKind::Mirror { plane, .. } = &f.kind {
        let plane = solidcraft_doc::occurrence_mirror::world_plane(doc, Some(model), plane, f.component);
        return plane.iter().map(solidcraft_doc::occurrence_mirror::reflection).collect();
    }
    // (worked out in the pattern's own component)
    let at = doc.component_transform(f.component);
    let Some(back) = solidcraft_doc::mat_inverse(&at) else { return Vec::new() };
    let own = solidcraft_doc::feature_pattern_matrices(doc, model, f).unwrap_or_default();
    own.iter().map(|m| solidcraft_doc::mat_mul(&at, &solidcraft_doc::mat_mul(m, &back))).collect()
}

/// `by`, a motion where something is placed at `from`, as it is where that is placed at `to`.
fn elsewhere(by: &Mat, from: &Mat, to: &Mat) -> Option<Mat> {
    let over = solidcraft_doc::mat_mul(to, &solidcraft_doc::mat_inverse(from)?);
    Some(solidcraft_doc::mat_mul(&over, &solidcraft_doc::mat_mul(by, &solidcraft_doc::mat_inverse(&over)?)))
}

/// The copies of feature `f`, a pattern or mirror of features, or one that joins its copies to what they are of: which
/// body is whose copy is not known there, so a weld's picks are looked for on all that `f` made or grew. What it copied
/// `before`, when it last made its copies, had them in the steps that were there: the welds between are there, or were
/// deleted. One more thing copied brings along the welds on it alone; more bodies in the same steps (a sketch with one more
/// profile) are no reason to make a deleted one again. A part that something copied now too adds to may have a weld on what
/// it adds, which had no place: not known. Where it is not `known` that `f` made copies then, and it has names for some now
/// but had none, it never did: all its steps are new, and [`carry`] leaves alone the welds that are there. Where the names
/// cannot tell that (copies joined to what they are of have none) and `f` was `seen` without its copies, none of it is
/// known, and true is given.
fn spread_steps(s: &Session, before: &Document, known: bool, seen: bool, f: &Feature) -> (Vec<Vec<CopiedBody>>, bool) {
    let none = (Vec::new(), false);
    let Some((features, bodies)) = copied_from(f) else { return none };
    let was = before.feature(f.id).and_then(|was| Some((was, copied_from(was)?)));
    // (a named joint value is none of the parameters; what reads one is not built for it while a drag holds it)
    let values_stood = s.joint_value_hold.is_some() || s.doc.joint_values_moved_since(before).is_empty();
    let same = was.is_some_and(|(was, _)| was.kind == f.kind) && before.params == s.doc.params && values_stood;
    let (had, has) = (was.map_or(0, |(was, _)| names_of(was)), names_of(f));
    let repaired = !known && was.is_some() && had == 0 && has > 0;
    let unsure = !known && seen && was.is_some() && !repaired && (has == 0 || (same && has > had));
    if same && !repaired && !unsure {
        return none;
    }
    let (doc, model) = (s.design_document(), s.model.state());
    let Some(after) = s.model.result(f.id).map(|r| r.state.clone()) else { return none };
    let start = s.model.state_before(f.id);
    let parts_of = |features: &[solidcraft_doc::FeatureId], bodies: &[solidcraft_doc::BodyName]| {
        let mut parts: BTreeSet<String> = bodies.iter().map(|b| b.0.clone()).collect();
        for of in features.iter().filter_map(|id| doc.feature(id.0)).filter(|of| !of.suppressed) {
            use solidcraft_doc::Operation::{Join, NewBody};
            match solidcraft_doc::feature_operation(of) {
                Some(NewBody | Join) => parts.extend(start.feature_body_names(of.id).into_iter().map(String::from)),
                // (a cut or a hole copied brings no part along)
                Some(_) => {}
                None => parts.extend(start.bodies.iter().filter(|b| b.feature == of.id).map(|b| b.name.clone())),
            }
        }
        parts
    };
    let sources = parts_of(features, bodies);
    let ours = after.bodies.iter().filter(|b| b.feature == f.id || sources.contains(&b.name) || start.body(&b.name).is_none());
    let made: BTreeSet<&str> = ours.map(|b| b.name.as_str()).collect();
    let (mut old, mut copied, mut grown) = (Vec::new(), BTreeSet::new(), BTreeSet::new());
    if let Some((was, (features_then, bodies_then))) = was.filter(|_| !repaired) {
        let added: Vec<_> = features.iter().filter(|id| !features_then.contains(id)).cloned().collect();
        (old, copied, grown) = (motions_of(before, &model, was), parts_of(features_then, bodies_then), parts_of(&added, &[]));
    }
    let had = |part: &str| match copied.contains(part) {
        false => Had::No,
        true if unsure || grown.contains(part) => Had::Unsure,
        true => Had::Yes,
    };
    let none_new = sources.iter().all(|part| had(part) == Had::Yes);
    let mut motions: Vec<(Mat, bool)> = motions_of(&doc, &model, f).into_iter().map(|by| (by, old.iter().any(|old| same_motion(old, &by)))).collect();
    motions.retain(|(_, there)| !(*there && none_new));
    if sources.is_empty() || motions.is_empty() {
        return none;
    }
    let frames = doc.body_frames_with_source(&model);
    let first = doc.component_transform(f.component);
    let mut steps = Vec::new();
    for (_, path, at) in doc.placements().into_iter().filter(|(of, ..)| *of == f.component) {
        let here: Vec<&Placed> = frames.iter().filter(|(_, _, _, at, _)| at.starts_with(&path)).collect();
        let to: Vec<String> = here.iter().filter(|(_, of, ..)| made.contains(of.as_str())).map(|(name, ..)| name.clone()).collect();
        // (one joined to another here is gone as a body, and the welds picked on it still name it)
        let called = |part: &String| here.iter().find(|(_, of, ..)| of == part).map_or_else(|| part.clone(), |(name, ..)| name.clone());
        let from: Vec<(String, Had)> = sources.iter().map(|part| (called(part), had(part))).collect();
        for (by, there) in motions.iter().filter_map(|(by, there)| Some((elsewhere(by, &first, &at)?, *there))) {
            let body = |(part, had): &(String, Had)| {
                let had = if there { *had } else { Had::No };
                CopiedBody { from: part.clone(), to: to.clone(), by, same: false, had }
            };
            steps.push(from.iter().map(body).collect());
        }
    }
    (steps, unsure)
}

/// A place a body is shown: the path to it, its frame there and its corners in the world.
type Shown<'a> = (&'a [u64], &'a Mat, Vec<Vec3>);

/// The copies `pairs` (each with the body it is of) that feature `f` made, those of one step together: the bodies
/// moved, or mirrored, the same way, wherever their component is placed. And the parts (as the world names them) with a
/// copy that is found where no step puts it, but not for one of the `old` copies, there before the command.
///
/// A body cut or grown since is no longer its copy's image, so what is not found as the bodies are now is looked for as
/// they were when `f` had just made them.
fn body_steps(s: &Session, f: &Feature, pairs: &[(String, String)], old: &BTreeSet<String>) -> (Vec<Vec<CopiedBody>>, BTreeSet<String>) {
    let (doc, model) = (s.design_document(), s.model.state());
    let now = doc.body_frames_with_source(&model);
    // what a body of the design is called in a place, or, gone from there, wherever it is
    let called = |of: &str, path: &[u64]| {
        let there = now.iter().find(|(_, own, _, at, _)| own == of && at.as_slice() == path);
        there.or_else(|| now.iter().find(|(_, own, ..)| own == of)).map_or_else(|| of.to_owned(), |(name, ..)| name.clone())
    };
    let mirror = matches!(f.kind, FeatureKind::Mirror { .. });
    let then = s.model.result(f.id).map(|r| r.state.clone()).filter(|then| !mirror && !Arc::ptr_eq(then, &model));
    let frames_then = then.as_ref().map(|then| doc.body_frames_with_source(then)).unwrap_or_default();
    let states = [Some((&model, &now)), then.as_ref().map(|then| (then, &frames_then))];

    // a mirror's copy is the image of its body while neither was changed since
    let first = s.model.result(f.id).map(|r| r.state.clone());
    let as_made =
        |name: &str| first.as_ref().and_then(|first| first.body(name)).zip(model.body(name)).is_some_and(|(was, is)| was.body.same_shape(&is.body));
    let mut steps: Vec<(Mat, Vec<CopiedBody>)> = Vec::new();
    let mut left: Vec<&(String, String)> = pairs.iter().collect();
    let mut motions = if mirror || copied_from(f).is_some() { motions_of(&doc, &model, f) } else { Vec::new() };
    for (state, frames) in states.into_iter().flatten() {
        let shown = |of: &String| -> Vec<Shown<'_>> {
            let Some(body) = state.body(of) else { return Vec::new() };
            let places = frames.iter().filter(|(_, own, ..)| own == of);
            places.map(|(_, _, _, path, at)| (path.as_slice(), at, corners(body, at))).collect()
        };
        if matches!(f.kind, FeatureKind::Move { .. }) && motions.is_empty() {
            // a Move that leaves the original: one motion, read from a body it copied
            let read = left.iter().find_map(|(copy, source)| {
                let (copy, source) = (shown(copy), shown(source));
                solidcraft_kernel::form_maths::fit_between(&source.first()?.2, &copy.first()?.2)
            });
            if let Some(solidcraft_kernel::form_maths::Fit::Rigid(m)) = read {
                motions.push(m);
            }
        }
        left.retain(|(copy, source)| {
            let (copies, parts) = (shown(copy), shown(source));
            let Some((to, _, there)) = copies.first() else { return true };
            // (a mirror makes one copy, whose corners need not come in the same order)
            let image = |by: &Mat, (_, _, here): &Shown<'_>| {
                mirror
                    || (!here.is_empty()
                        && here.len() == there.len()
                        && here.iter().zip(there).all(|(p, q)| solidcraft_doc::apply_point(by, *p).dist(*q) <= ACCURACY))
            };
            let Some((by, (from, at, _))) = motions.iter().find_map(|by| Some((*by, parts.iter().find(|part| image(by, part))?))) else {
                return true;
            };
            let mut put = |by: Mat, from: &[u64], to: &[u64]| {
                // (one changed since is not its copy moved: that weld's beads are not to be lent)
                let same = if mirror { as_made(copy) && as_made(source) } else { Arc::ptr_eq(state, &model) };
                let had = if old.contains(copy) { Had::Yes } else { Had::No };
                let body = CopiedBody { from: called(source, from), to: vec![called(copy, to)], by, same, had };
                match steps.iter_mut().find(|(step, _)| same_motion(step, &by)) {
                    Some((_, step)) => step.push(body),
                    None => steps.push((by, vec![body])),
                }
            };
            put(by, from, to);
            // both lie in one component: each further place of it shows both
            if from == to {
                for (path, now, _) in parts.iter().filter(|(path, ..)| path != from && copies.iter().any(|(copy, ..)| copy == path)) {
                    if let Some(by) = elsewhere(&by, at, now) {
                        put(by, path, path);
                    }
                }
            }
            false
        });
    }
    let mut steps: Vec<Vec<CopiedBody>> = steps.into_iter().map(|(_, step)| step).collect();
    if mirror {
        // (in a mirrored assembly the left part's image is the copy of the right one)
        for step in &mut steps {
            let all: Vec<String> = step.iter().flat_map(|c| c.to.clone()).collect();
            for part in step {
                let others: Vec<String> = all.iter().filter(|name| !part.to.contains(name)).cloned().collect();
                part.to.extend(others);
            }
        }
    }
    (steps, left.into_iter().filter(|(copy, _)| !old.contains(copy)).map(|(_, source)| called(source, &[])).collect())
}

/// The corners of `body` in the world, where it is placed `at`; of one with none, a ball, its centre.
fn corners(body: &ModelBody, at: &Mat) -> Vec<Vec3> {
    let mut own: Vec<Vec3> = (0..body.body.vertex_count()).filter_map(|i| body.body.vertex_point(i)).collect();
    if own.is_empty() {
        own.extend(solidcraft_kernel::measure_mass(&body.body).ok().map(|m| m.centroid));
    }
    own.into_iter().map(|p| solidcraft_doc::apply_point(at, p)).collect()
}

/// Every weld whose picked parts are all among `copies` made again between their copies, held to
/// weld.create's checks. One that does not build there is left out and told; one that is there
/// already is left alone, and so is one whose parts all [`Had`] their copies. The parts copied stay copied whatever becomes
/// of their welds.
pub(crate) fn carry(s: &mut Session, copies: &[CopiedBody]) -> WeldsAlong {
    let mut out = WeldsAlong::default();
    carry_step(s, copies, "", &images(&[copies]), &mut HashMap::new(), &mut out);
    out
}

/// [`carry`] for all `steps` of a pattern, one after the other: the beads of a copy may be lent to the next, which lies
/// between copies as it does. `doubt`: what is told, once, of a weld that has none in its place where it is unsure whether
/// one was there.
fn carry_all(s: &mut Session, steps: &[Vec<CopiedBody>], doubt: &str) -> WeldsAlong {
    let mut out = WeldsAlong::default();
    let all: Vec<&[CopiedBody]> = steps.iter().map(Vec::as_slice).collect();
    let (images, mut made) = (images(&all), HashMap::new());
    for step in all {
        carry_step(s, step, doubt, &images, &mut made, &mut out);
    }
    out
}

/// A part, a motion, and the body that is this part moved by it: the part itself, moved by nothing, first.
type Image<'a> = (&'a str, Mat, &'a str);

/// The parts of `steps` and all the copies that are those very parts moved.
fn images<'a>(steps: &[&'a [CopiedBody]]) -> Vec<Image<'a>> {
    // shortcut: past this many a copy that is not lent the beads of the first weld has its parts compared by their faces
    // ([`all_twins`]), as each is looked for among all here; sort them by place when patterns of more parts are slow
    const MOST: usize = 400;
    let mut parts: BTreeSet<&str> = BTreeSet::new();
    let mut out = Vec::new();
    for copy in steps.iter().copied().flatten().filter(|c| c.same) {
        let Some(to) = copy.to.first() else { continue };
        if parts.insert(copy.from.as_str()) {
            out.push((copy.from.as_str(), solidcraft_doc::IDENTITY, copy.from.as_str()));
        }
        out.push((copy.from.as_str(), copy.by, to.as_str()));
    }
    if out.len() > MOST { Vec::new() } else { out }
}

/// Each body of `images` with the one that is it moved by `by`.
fn twins<'a>(images: &[Image<'a>], by: &Mat) -> BTreeMap<&'a str, &'a str> {
    let moved = |(part, at, name): &Image<'a>| {
        let to = solidcraft_doc::mat_mul(by, at);
        images.iter().find(|(of, by, _)| of == part && same_motion(by, &to)).map(|(.., twin)| (*name, *twin))
    };
    images.iter().filter_map(moved).collect()
}

/// `twins`, and for each other part that stands near weld `of` the one that is it moved by `by` ([`is_moved`]): a mirrored
/// placement shows its part turned, and of what a pattern of features made it is not known which is whose copy. None where
/// one of them has none there, a part that grew by copies joined to it among them, or where `twins` has them all.
fn all_twins<'a>(
    s: &Session,
    of: u64,
    by: &Mat,
    twins: &'a BTreeMap<&'a str, &'a str>,
    world: &'a Arc<ModelState>,
) -> Option<BTreeMap<&'a str, &'a str>> {
    let [here, there] = s.weld_beside(of, by, world)?;
    if here.len() != there.len() || here.iter().all(|name| twins.contains_key(name)) {
        return None;
    }
    let twin = |name: &'a str| -> Option<(&'a str, &'a str)> {
        if let Some(twin) = twins.get(name) {
            return Some((name, *twin));
        }
        let part = &world.body(name)?.body;
        let to = there.iter().copied().find(|to| world.body(to).is_some_and(|to| is_moved(part, by, &to.body)))?;
        Some((name, to))
    };
    here.iter().copied().map(twin).collect()
}

/// Whether solid `to` is solid `part` moved, turned or mirrored by `by`: neither has material the other has not, which the
/// kernel tells by their exact faces. Not where it cannot, nor of a mesh.
fn is_moved(part: &solidcraft_kernel::Body, by: &Mat, to: &solidcraft_kernel::Body) -> bool {
    // shortcut: a part of more faces is not compared, as building the weld may be faster; raise it when copies of welds on
    // such parts are slow
    const MOST_FACES: usize = 500;
    if [part, to].iter().any(|body| body.is_mesh() || body.face_count() > MOST_FACES) {
        return false;
    }
    let Ok(moved) = solidcraft_kernel::place_matrix(part, *by) else { return false };
    // (their boxes first: parts of other sizes and places need no more)
    let (Ok(a), Ok(b)) = (moved.exact_bounds(), to.exact_bounds()) else { return false };
    let nothing_left = |of: &solidcraft_kernel::Body, less: &solidcraft_kernel::Body| {
        matches!(solidcraft_kernel::boolean(of, less, solidcraft_kernel::BoolOp::Cut), Ok(None))
    };
    a.min.dist(b.min) <= ACCURACY && a.max.dist(b.max) <= ACCURACY && nothing_left(&moved, to) && nothing_left(to, &moved)
}

/// A built weld whose beads a copy may be lent: its id, the motion from it to the copy, and the bodies moved so.
type Lender<'a> = (u64, Mat, BTreeMap<&'a str, &'a str>);

/// One step of [`carry`]. `made`: the copies made before of each weld that came out as its picks say, with their motions.
fn carry_step(
    s: &mut Session,
    copies: &[CopiedBody],
    doubt: &str,
    images: &[Image<'_>],
    made: &mut HashMap<u64, Vec<(u64, Mat)>>,
    out: &mut WeldsAlong,
) {
    if copies.iter().all(|c| c.had == Had::Yes) {
        return;
    }
    let by_part: BTreeMap<&str, &CopiedBody> = copies.iter().map(|c| (c.from.as_str(), c)).collect();
    let converted = s.converted_welds();
    let welds: Vec<_> = s.doc.welds.iter().filter(|w| !w.suppressed && w.settings.path.is_none() && !converted.contains(&w.id)).cloned().collect();
    for weld in welds {
        let parts: BTreeSet<&str> = weld.settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
        let Some(first) = parts.first().and_then(|p| by_part.get(p)) else { continue };
        if !parts.iter().all(|p| by_part.contains_key(p)) {
            continue;
        }
        let had = parts.iter().filter_map(|p| by_part.get(p)).map(|c| c.had).max();
        if had == Some(Had::Yes) {
            continue;
        }
        let done = s.world_state().map_err(|e| e.to_string()).and_then(|state| {
            let settings = placed(&on_sketches(&weld.settings, &state), &by_part, &first.by, &state)?;
            if super::weld::place_taken(s, &settings, &state).is_some() {
                return Ok(None);
            }
            if had == Some(Had::Unsure) {
                return Err(doubt.to_owned());
            }
            let along = copies.iter().filter(|c| c.same && same_motion(&c.by, &first.by));
            let own: BTreeMap<&str, &str> = along.filter_map(|c| Some((c.from.as_str(), c.to.first()?.as_str()))).collect();
            let with = |by: &Mat| if images.is_empty() { BTreeMap::new() } else { twins(images, by) };
            let mut lenders: Vec<Lender<'_>> = vec![(weld.id, first.by, if images.is_empty() { own } else { with(&first.by) })];
            // the copies before it: one that has copies on both sides of it, as this one, has other neighbours than the first
            for (id, at) in made.get(&weld.id).into_iter().flatten().rev().take(2) {
                if let Some(back) = solidcraft_doc::mat_inverse(at) {
                    let by = solidcraft_doc::mat_mul(&first.by, &back);
                    lenders.push((*id, by, with(&by)));
                }
            }
            make(s, weld.id, settings, weld.symbol.clone(), &first.by, &lenders, &state).map(Some).map_err(|e| e.to_string())
        });
        match done {
            Ok(None) => {}
            Ok(Some((number, notes, as_picked))) => {
                made.entry(weld.id).or_default().extend(as_picked.map(|id| (id, first.by)));
                out.notes.extend(notes.iter().map(|note| format!("{number}: {note}")));
                out.welds.push(number);
            }
            Err(why) => {
                let note = format!("{} was not copied along: {why}", weld.name());
                // (a doubt once for each weld, not for each copy)
                if had == Some(Had::Unsure) && out.notes.contains(&note) {
                    continue;
                }
                out.notes.push(note);
                s.tell_not_copied(weld.name(), why);
            }
        }
    }
}

/// `settings` where the copied parts are: each pick followed to where its part is now, placed as
/// its part was, and its face or edge found again there by the exact geometry.
fn placed(settings: &WeldSettings, parts: &BTreeMap<&str, &CopiedBody>, by: &Mat, state: &ModelState) -> std::result::Result<WeldSettings, String> {
    let bodies: Vec<&ModelBody> = state.bodies.iter().collect();
    let mut copy = solidcraft_doc::weld_follow::follow_picks(settings, &bodies).map_err(|_| String::from("it is not where its picks were made"))?;
    onto(&mut copy, &|name| parts.get(name).map(|p| (p.to.as_slice(), p.by)), by, state)?;
    // (an id from another system names one spot only)
    copy.picks.values_mut().flatten().for_each(|pick| pick.source = None);
    Ok(copy)
}

/// The picks of `weld`, followed to where they are, put on what stands for their parts on `state`: `made` gives the names
/// that may hold a part's faces and edges now, and from where it was to there; `by` is for what lies on no part. The face
/// or edge is found again there by the exact geometry and has no name yet. Where nothing moves, a pick on a part that
/// `made` does not know stays as it is.
fn onto<'a>(
    weld: &mut WeldSettings,
    made: &dyn Fn(&str) -> Option<(&'a [String], Mat)>,
    by: &Mat,
    state: &ModelState,
) -> std::result::Result<(), String> {
    let stays = *by == solidcraft_doc::IDENTITY;
    for pick in weld.picks.values_mut().flatten() {
        let on = pick.body.clone().or_else(|| pick.from_edges.as_ref()?.part.clone());
        let part = on.as_deref().and_then(made);
        if part.is_none() && stays {
            continue;
        }
        (pick.name, pick.from_edges) = (None, None);
        let by = part.map_or(*by, |(_, by)| by);
        for at in [&mut pick.point, &mut pick.edge, &mut pick.face].into_iter().flatten() {
            *at = solidcraft_doc::apply_point(&by, Vec3::from(*at)).into();
        }
        let (Some(name), Some((to, _))) = (pick.body.clone(), part) else { continue };
        let found = to.iter().find_map(|name| Some((name, landed(pick, state.body(name)?)?)));
        let (now, index) = found.ok_or_else(|| format!("a pick on {name} lands on nothing of its copy"))?;
        (pick.body, pick.index) = (Some(now.clone()), Some(index));
    }
    if !stays || weld.corners_from.iter().any(|from| from.part.as_deref().and_then(made).is_some()) {
        for corner in &mut weld.corners_at {
            corner.at = solidcraft_doc::apply_point(by, Vec3::from(corner.at)).into();
        }
        weld.corners_from.clear();
    }
    Ok(())
}

/// Name the picks of `settings` that [`onto`] left without, and tie its corners and points to the parts they lie on, as
/// weld.create saves them.
fn name_picks(settings: &mut WeldSettings, state: &ModelState) {
    let parts: Vec<&ModelBody> = state.bodies.iter().collect();
    solidcraft_doc::weld_follow::name_new_picks(settings, &parts);
    let loose = settings.picks.values().flatten().any(|p| p.point.is_some() && p.from_edges.is_none());
    if settings.path.is_none() && (loose || settings.corners_from.len() != settings.corners_at.len()) {
        solidcraft_doc::weld_follow::tie_points(settings, &[], &parts);
    }
    settings.over.clear();
    settings.halves.clear();
}

/// The welds picked on bodies that others now stand for in the same place, a component's that became its link's or those of
/// a link that became its history's again: the faces and edges have other names there, so each pick goes to the one in its
/// place. `was`: the world before, of which `gone` tells the bodies that went; `new` tells those that stand for them, and
/// `renamed` what each is called now where that is known to be another name: two plates that touch both have a face where
/// a joint is, so the right one is tried first. A weld that finds no such place stays as it is, and tells of its lost joint.
pub(crate) fn onto_new_bodies(
    s: &mut Session,
    was: &ModelState,
    gone: &dyn Fn(&ModelBody) -> bool,
    new: &dyn Fn(&ModelBody) -> bool,
    renamed: &BTreeMap<String, String>,
) {
    if s.doc.welds.is_empty() {
        return;
    }
    let Ok(world) = s.world_state() else { return };
    let made: Vec<String> = world.bodies.iter().filter(|b| new(b)).map(|b| b.name.clone()).collect();
    let to = |name: &str| -> Vec<String> {
        let name = renamed.get(name).map_or(name, String::as_str);
        let (same, others): (Vec<&String>, Vec<&String>) = made.iter().partition(|now| now.as_str() == name);
        same.into_iter().chain(others).cloned().collect()
    };
    let swapped: BTreeMap<&str, Vec<String>> = was.bodies.iter().filter(|b| gone(b)).map(|b| (b.name.as_str(), to(&b.name))).collect();
    let before: Vec<&ModelBody> = was.bodies.iter().collect();
    let on_them = |part: Option<&String>| part.is_some_and(|part| swapped.contains_key(part.as_str()));
    let mut settled = Vec::new();
    for weld in &s.doc.welds {
        let from = weld.settings.picks.values().flatten().filter_map(|p| p.from_edges.as_ref());
        let tied = from.chain(&weld.settings.corners_from).any(|from| on_them(from.part.as_ref()));
        if !tied && !weld.settings.picks.values().flatten().any(|p| on_them(p.body.as_ref())) {
            continue;
        }
        let Ok(mut settings) = solidcraft_doc::weld_follow::follow_picks(&weld.settings, &before) else { continue };
        let there = |name: &str| swapped.get(name).map(|to| (to.as_slice(), solidcraft_doc::IDENTITY));
        if onto(&mut settings, &there, &solidcraft_doc::IDENTITY, &world).is_ok() {
            name_picks(&mut settings, &world);
            settled.push((weld.id, settings));
        }
    }
    if settled.is_empty() {
        return;
    }
    for weld in &mut s.doc_mut().welds {
        if let Some(at) = settled.iter().position(|(id, _)| *id == weld.id) {
            weld.settings = settled.swap_remove(at).1;
        }
    }
}

/// The welds of the design `part`, whose history came into component `comp` of `s` as `copied` tells: each is made here
/// where the component is placed, with its number and label where they are free. One converted to bodies has them among
/// the features that came. One that lies here already, or whose bodies this design's own weld holds, is not made twice.
/// What to tell of them.
pub(super) fn bring(s: &mut Session, part: &Session, comp: u64, copied: &super::component_clone::Copied) -> Vec<String> {
    use solidcraft_doc::weld::{MAX_WELDS, WeldBody, WeldRecord, next_number, source_taken};
    if part.doc.welds.is_empty() {
        return Vec::new();
    }
    let (Ok(theirs), Ok(world)) = (part.world_state(), s.world_state()) else { return Vec::new() };
    let their_frames = part.design_document().body_frames_with_source(&part.model.state());
    let (frames, places) = {
        let doc = s.design_document();
        (doc.body_frames_with_source(&s.model.state()), doc.placements())
    };
    let places: Vec<(Vec<u64>, Mat)> = places.into_iter().filter(|(of, ..)| *of == comp).map(|(_, path, at)| (path, at)).collect();
    let bodies: Vec<&ModelBody> = theirs.bodies.iter().collect();
    let converted = part.converted_welds();
    let (mut names, mut told) = (Vec::new(), Vec::new());
    for weld in &part.doc.welds {
        let of_it = part.doc.weld_bodies.iter().filter(|b| b.weld == weld.id);
        let beads: Vec<(u64, BTreeSet<String>)> = of_it
            .filter_map(|b| {
                Some((
                    *copied.config_maps.features.get(&b.feature)?,
                    b.touched.iter().filter_map(|t| copied.config_maps.bodies.get(t).cloned()).collect(),
                ))
            })
            .collect();
        if s.doc.weld_bodies.iter().any(|b| beads.iter().any(|(feature, _)| *feature == b.feature)) {
            continue;
        }
        let on_points = weld.settings.picks.values().flatten().any(|p| p.from_edges.as_ref().is_some_and(|from| from.sketch.is_some()));
        let Ok(followed) = solidcraft_doc::weld_follow::follow_picks(&on_sketches(&weld.settings, &theirs), &bodies) else {
            told.push(format!("weld {} did not come along: its joint is not found in the linked design", weld.name()));
            continue;
        };
        let solid = converted.contains(&weld.id);
        for (nth, (path, by)) in places.iter().enumerate().take(if solid { 1 } else { places.len() }) {
            // what each part of the linked design may be called in this placement, its own copy first, and of a part placed
            // more than once the copy that is where it was
            let made: BTreeMap<&str, Vec<String>> = their_frames
                .iter()
                .map(|(name, source, .., was)| {
                    let own = copied.config_maps.bodies.get(source);
                    let there = solidcraft_doc::mat_mul(by, was);
                    let (mut same, others): (Vec<_>, Vec<_>) =
                        frames.iter().filter(|(_, _, _, at, _)| at.starts_with(path)).partition(|(_, of, ..)| Some(of) == own);
                    same.sort_by_key(|(.., now)| !same_place(now, &there));
                    (name.as_str(), same.into_iter().chain(others).map(|(name, ..)| name.clone()).collect())
                })
                .collect();
            let mut settings = followed.clone();
            let sketch = settings.path.as_ref().map(|path| path.sketch);
            let drawn = sketch.map(|id| copied.config_maps.features.get(&id).copied());
            let there = |name: &str| made.get(name).map(|to| (to.as_slice(), *by));
            let placed = if drawn == Some(None) { Err("its sketch stayed behind".to_owned()) } else { onto(&mut settings, &there, by, &world) };
            if let Err(why) = placed {
                told.push(format!("weld {} did not come along: {why}", weld.name()));
                continue;
            }
            if let (Some(path), Some(Some(sketch))) = (settings.path.as_mut(), drawn) {
                path.sketch = sketch;
            }
            // (its sketch points are the ones here: the numbers of the other design's sketches are other features')
            for pick in settings.picks.values_mut().flatten().filter(|_| on_points) {
                if let Some(from) = &mut pick.from_edges {
                    from.sketch = None;
                }
                pick.from_edges.take_if(|from| *from == FromEdges::default());
            }
            name_picks(&mut settings, &world);
            if on_points {
                tie_sketch_points(&mut settings, &world);
            }
            if super::weld::place_taken(s, &settings, &world).is_some() {
                continue;
            }
            // (an id from another system names one spot of the design)
            if source_taken(&s.doc.welds, &settings).is_some() {
                settings.picks.values_mut().flatten().for_each(|pick| pick.source = None);
            }
            let number = if s.doc.welds.iter().any(|w| w.number == weld.number) { next_number(&s.doc.welds) } else { Some(weld.number) };
            let label = weld.label.clone().filter(|label| !s.doc.welds.iter().any(|w| w.label.as_ref() == Some(label)));
            let room = s.doc.welds.len() < MAX_WELDS;
            let (Some(number), true, Ok(id)) = (number, room, s.doc_mut().allocate_id()) else {
                told.push(format!("weld {} did not come along: too many welds", weld.name()));
                continue;
            };
            let record = WeldRecord { id, number, label, settings, ..weld.clone() };
            names.push(record.name());
            let doc = s.doc_mut();
            doc.welds.push(record);
            if nth == 0 {
                doc.weld_bodies.extend(beads.iter().map(|(feature, touched)| WeldBody { weld: id, feature: *feature, touched: touched.clone() }));
                // the weld-on part it holds
                for (of, _) in part.doc.weld_parts.iter().filter(|(_, held)| held.weld == Some(weld.id)) {
                    if let Some(held) = copied.config_maps.components.get(of).and_then(|now| doc.weld_parts.get_mut(now)) {
                        held.weld = Some(id);
                    }
                }
            }
            if !solid && !weld.suppressed {
                keep_side(s, id, part, weld.id, by);
            }
        }
    }
    if !names.is_empty() {
        told.insert(0, format!("welds that came with the history: {}", names.join(", ")));
    }
    told
}

/// Whether two frames are one, but for what a calculation loses.
fn same_place(a: &Mat, b: &Mat) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// Weld `id`, weld `of` of the design `part` moved by `by`, on the side it had there: which one is the arrow's can hang on
/// which way is up, so where the part is turned its beads are looked at, and the other side taken where only that is it.
/// One with a bead of its own on each side has them change places ([`other_way`]).
fn keep_side(s: &mut Session, id: u64, part: &Session, of: u64, by: &Mat) {
    let upright = by.iter().zip(&solidcraft_doc::IDENTITY).take(3).all(|(a, b)| a.iter().zip(b).take(3).all(|(a, b)| (a - b).abs() < 1e-12));
    if upright {
        return;
    }
    let Some(saved) = s.doc.welds.iter().find(|w| w.id == id).map(|w| (w.settings.clone(), w.symbol.clone())) else { return };
    let Some(other) = other_way(&saved.0, &saved.1) else { return };
    let built = |s: &Session| {
        if let Ok(world) = s.world_state() {
            drop(s.with_weld_beads(world));
        }
    };
    built(part);
    let Some(image) = centres(part, of).map(|at| at.into_iter().map(|p| solidcraft_doc::apply_point(by, p)).collect::<Vec<_>>()) else { return };
    let put = |s: &mut Session, way: (WeldSettings, Option<solidcraft_feature_weld::symbol_drawing::Weld>)| {
        if let Some(weld) = s.doc_mut().welds.iter_mut().find(|w| w.id == id) {
            (weld.settings, weld.symbol) = way;
        }
    };
    built(s);
    if off(s, id, &image) {
        put(s, other);
        built(s);
        // (neither is: as it was saved)
        if centres(s, id).is_none() || off(s, id, &image) {
            put(s, saved);
        }
    }
}

/// The weld `settings` with its `symbol` as they are where the arrow's side is the other one: what it has on the one side is
/// on the other. The symbol goes along where it is the weld's own. None: the same on both sides.
fn other_way(
    settings: &WeldSettings,
    symbol: &Option<solidcraft_feature_weld::symbol_drawing::Weld>,
) -> Option<(WeldSettings, Option<solidcraft_feature_weld::symbol_drawing::Weld>)> {
    let turned = if settings.both_sides {
        settings.sides_swapped()?
    } else {
        WeldSettings { side: if settings.side == "other" { "arrow" } else { "other" }.into(), ..settings.clone() }
    };
    let symbol = if super::weld::is_built(settings, symbol.as_ref()) {
        let mut mark = turned.symbol().ok();
        if let (Some(mark), Some(old)) = (mark.as_mut(), symbol.as_ref()) {
            let [arrow, other] = old.groove_depths();
            mark.keep_groove_depths([other, arrow]);
        }
        mark
    } else {
        symbol.clone()
    };
    Some((turned, symbol))
}

/// The edge or face of `part` the placed `pick` lies on, within the weld tolerance.
fn landed(pick: &WeldPick, part: &ModelBody) -> Option<usize> {
    if let Some(at) = pick.edge {
        return (0..part.body.edge_count())
            .filter_map(|e| solidcraft_kernel::picks::edge_distance(&part.body, e, at.into()).ok().flatten().map(|d| (e, d)))
            .filter(|(_, d)| *d <= TOUCH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(e, _)| e);
    }
    part.body.face_within(pick.face?.into(), TOUCH).ok().flatten()
}

/// Whether `by` turns about the vertical alone and mirrors nothing: up is up there too, and with it a joint's side.
fn upright(by: &Mat) -> bool {
    let alike = |a: f64, b: f64| (a - b).abs() < 1e-12;
    let [x, y, z, _] = by;
    alike(z[2], 1.0) && [z[0], z[1], x[2], y[2]].iter().all(|v| alike(*v, 0.0)) && alike(x[0], y[1]) && alike(x[1], -y[0])
}

/// Whether the weld is the same counted from either end of its joint: which end is the first can hang on where in the
/// design the joint lies.
fn the_same_from_either_end(s: &WeldSettings) -> bool {
    s.extent.is_none() && s.spans.is_none() && s.sections.is_empty() && s.last_end.is_none() && s.penetration != "partial"
}

/// Whether the weld `s` is a fillet, on both its sides if it has two: its beads lie in the corners its picks name, and
/// nothing about them hangs on which way is up. (A groove's or a tack's arrow side may: `arrow_up` in the builder.)
fn only_fillets(s: &WeldSettings) -> bool {
    s.weld_type == "fillet" && s.other_side.as_ref().is_none_or(|other| other.weld_type == "fillet")
}

/// Whether `by` leaves every height as it is: a turn about the vertical, or a mirror in an upright plane.
fn keeps_up(by: &Mat) -> bool {
    let alike = |a: f64, b: f64| (a - b).abs() < 1e-12;
    let [x, y, z, _] = by;
    alike(z[2], 1.0) && [z[0], z[1], x[2], y[2]].iter().all(|v| alike(*v, 0.0))
}

/// Whether the groove weld or tack `s` is the same on both sides of its joint, so that it does not matter which is the arrow's.
fn both_the_same(s: &WeldSettings) -> bool {
    s.both_sides && s.sides_swapped().is_none() && !s.staggered && !s.add_fillet && s.root == "as_welded"
}

/// Of each part the beads of weld `of` touch, whether it is a plate that lies, one side higher than the other. None where one
/// is no plate: where its third largest face is over half as large as the smaller of its two sides (a box section, a bar).
fn plates_lie(s: &Session, of: u64, world: &ModelState) -> Option<Vec<bool>> {
    let lies = |name: &String| {
        let body = &world.body(name)?.body;
        let mut faces: Vec<(f64, usize)> = (0..body.face_count()).filter_map(|f| Some((body.face_area(f).ok().flatten()?, f))).collect();
        faces.sort_by(|a, b| b.0.total_cmp(&a.0));
        let [(_, one), (least, other), rest @ ..] = faces.as_slice() else { return None };
        if rest.first().is_some_and(|(area, _)| *area > 0.5 * least) {
            return None;
        }
        let steep = |f: usize| Some(body.face_plane_normal(f).ok().flatten()?.value[2].abs() > 0.5);
        Some(steep(*one)? && steep(*other)?)
    };
    let parts = s.weld_touches(of).filter(|parts| parts.len() > 1)?;
    parts.iter().map(lies).collect()
}

/// Whether the arrow side of weld `of`, laid by `settings`, is moved by `by` with all the rest, whatever its builder takes it
/// from. Of a groove it is the side clicked or the one the groove opens to, else the upper one, and between plates that stand
/// upright the one farther along x or y: so it stays between lying plates where heights stay, and anywhere where both sides
/// are the same. A tack where one plate stands on another lies in the corner picked.
fn side_stays(s: &Session, of: u64, settings: &WeldSettings, by: &Mat, world: &ModelState) -> bool {
    if only_moves(by) {
        return true;
    }
    if !the_same_from_either_end(settings) {
        return false;
    }
    let tack = settings.weld_type == "tack";
    if only_fillets(settings) || !(tack || settings.weld_type == "butt") {
        return only_fillets(settings) || upright(by);
    }
    let Some(lie) = plates_lie(s, of, world) else { return false };
    both_the_same(settings) || (keeps_up(by) && (lie.iter().all(|lies| *lies) || (tack && lie.contains(&true))))
}

/// Whether `by` only moves, and turns or mirrors nothing: up is up, the side stays, and there is nothing to measure.
fn only_moves(by: &Mat) -> bool {
    by.iter().take(3).enumerate().all(|(i, row)| row.iter().take(3).enumerate().all(|(j, v)| (v - f64::from(u8::from(i == j))).abs() < 1e-12))
}

/// The weld `settings` saved, as the image by `by` of weld `of`: its number, what was told, and its id where it was made as
/// its picks say, not on the other side.
///
/// Which side of a joint is the arrow's can hang on which way is up, so a copy turned over or
/// mirrored may come out on the other side: it is made there where that is the image. One moved and
/// not turned, or only turned about the vertical (a circular pattern on a floor), takes the original's beads, moved, where
/// nothing else shapes them there: many copies need no build. A fillet does so however it is turned, and mirrored too; a
/// groove weld or a tack where its side cannot change ([`side_stays`]).
/// `lenders`: the welds it may have them from, the first that lies as it does. Where it is not known which part is whose
/// copy, their faces tell ([`all_twins`]).
fn make(
    s: &mut Session,
    of: u64,
    settings: WeldSettings,
    symbol: Option<solidcraft_feature_weld::symbol_drawing::Weld>,
    by: &Mat,
    lenders: &[Lender<'_>],
    world: &Arc<ModelState>,
) -> Result<(String, Vec<String>, Option<u64>)> {
    let way = if only_moves(by) { None } else { other_way(&settings, &symbol) };
    let image: Option<Vec<Vec3>> =
        if way.is_some() { centres(s, of).map(|c| c.into_iter().map(|p| solidcraft_doc::apply_point(by, p)).collect()) } else { None };
    let alike = |by: &Mat| side_stays(s, of, &settings, by, world);
    // (the first that lends its beads: what it lent is kept for the weld laid next)
    let _lent = lenders.iter().any(|(from, by, twins)| {
        let lend = |twins: &BTreeMap<&str, &str>| s.lend_weld_beads(*from, &settings, by, twins, world);
        alike(by) && (lend(twins) || all_twins(s, *from, by, twins, world).is_some_and(|all| lend(&all)))
    });
    let mut as_picked = true;
    let mut reply = laid(s, settings.clone(), symbol.clone(), None)?;
    let id = reply.get("id").and_then(Value::as_u64).ok_or_else(|| bad("weld.along", "the copy has no id"))?;
    if let (Some(image), Some((turned, mark))) = (image, way)
        && off(s, id, &image)
    {
        match laid(s, turned, mark, Some(id)) {
            Ok(other) if !off(s, id, &image) => (reply, as_picked) = (other, false),
            // neither side is the exact image (a neighbouring bead shapes it): as the picks say
            Ok(_) => reply = laid(s, settings, symbol, Some(id))?,
            Err(_) => {}
        }
    }
    let number = reply.get("number").and_then(Value::as_str).unwrap_or_default().to_string();
    let notes = reply.get("notes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    Ok((number, notes, as_picked.then_some(id)))
}

/// weld.create, with the parts kept as placed: a weld moves none, and placing all of them again for
/// every weld is what made many copies slow.
fn laid(
    s: &mut Session,
    settings: WeldSettings,
    symbol: Option<solidcraft_feature_weld::symbol_drawing::Weld>,
    replace: Option<u64>,
) -> Result<Value> {
    let before: Arc<Document> = s.doc.clone();
    let given = symbol.is_some();
    let made = super::weld::create_parsed_with(s, settings, symbol, given, replace, &[]);
    s.refresh_render(&before);
    made
}

/// The centres of weld `id`'s beads; none where it has no beads now.
fn centres(s: &Session, id: u64) -> Option<Vec<Vec3>> {
    s.built_weld_beads(id).ok()?.iter().map(|b| solidcraft_kernel::measure_mass(&b.body).ok().map(|m| m.centroid)).collect()
}

/// Whether a bead of `image` has none of weld `id`'s in its place.
fn off(s: &Session, id: u64, image: &[Vec3]) -> bool {
    centres(s, id).is_some_and(|now| image.iter().any(|p| !now.iter().any(|q| q.dist(*p) <= ACCURACY)))
}

/// Several parts copied one at a time (a paste of a selection): the welds between them, which no
/// single copy could take along.
fn along(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.along";
    let params: WeldAlongParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let copies: Vec<(Vec<u64>, Vec<u64>)> = params.copies.into_iter().map(|c| (c.from, c.to)).collect();
    let placements = s.doc.placements();
    let there = |path: &Vec<u64>| !path.is_empty() && placements.iter().any(|(_, at, _)| at == path);
    if let Some(gone) = copies.iter().flat_map(|(from, to)| [from, to]).find(|path| !there(path)) {
        return Err(bad(CMD, format!("no placement {gone:?}")));
    }
    let bodies = copied_bodies(s, &copies, None);
    serde_json::to_value(carry(s, &bodies)).map_err(|e| bad(CMD, e.to_string()))
}

#[cfg(test)]
#[path = "weld_along_tests.rs"]
mod tests;
