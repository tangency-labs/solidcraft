//! A body kept as it was saved ([`super::open_saved_model`]) hides what the features before it
//! build: a Remove feature takes the rebuilt body away and a base feature brings the saved one in,
//! so an edit of an earlier feature succeeds and the body shown stays as it was. This module finds
//! such bodies in a design (just opened, or saved with them and opened again), tells when an edit
//! changed a body that is hidden that way, and switches to the rebuilt body
//! (`timeline.use_rebuilt`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};
use solidcraft_doc::face_anchor::{KeptFace, KeptPieces};
use solidcraft_doc::{BodyName, Document, Feature, FeatureKind, ModelBody, ModelState};

use super::CommandSpec;
use super::open_saved_model::{REMOVE_OTHERS, difference, lies_in, same_faces, works_on};
use crate::params::bad;
use crate::schema::edit::{TimelineUseRebuiltParams, TimelineUseRebuiltResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "timeline.use_rebuilt";
const CONTRACT: TypedContract<TimelineUseRebuiltParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Use Rebuilt Body", crate::checked!("timeline.use_rebuilt", use_rebuilt))
    .icon("compute")
    .enabled(super::not_in_sketch)
    .contract(&CONTRACT)
    .output(output_schema_for::<TimelineUseRebuiltResult>)
    .params(
        "bodies?: [names of bodies kept as they were saved] (default: every one) → bodies: the bodies shown as rebuilt now; no_longer_built?: saved bodies this version no longer builds, taken away with them (all of them when `bodies` is not given, else those lying wholly in a rebuilt body); still_saved?: bodies still kept as they were saved; deleted: the features that kept them as saved, by id; failing?: [{feature, error}] (later features that worked and now fail). When a design opens and a body comes out differently from the saved one, the saved one is kept by two features (Remove <body>, <body> Saved Model), and edits of earlier features do not show in it. This deletes the two, in one undo step. A body a join keeps as one because it was saved so, though its pieces only touch, is one of these bodies too: its pieces become separate bodies and no feature is deleted. A weld whose bead came out differently is one too, by the weld's name (W1): its bead is shown as rebuilt, and no feature is deleted",
    )];

/// A body kept as it was saved, in a design's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptBody {
    /// The base feature that brings the saved body in.
    pub base: u64,
    /// The Remove feature that takes the rebuilt body away; `None` when the design no longer
    /// built the body, so there is no rebuilt one to use. It may take only other bodies away, which
    /// the saved one contains, and `rebuilt` was not built when it was added.
    pub remove: Option<u64>,
    /// The body's name now.
    pub body: String,
    /// The rebuilt body's name in the features before.
    pub rebuilt: String,
}

/// The bodies `doc` keeps as they were saved, in history order, suppressed features left out. Known
/// by how [`super::open_saved_model`] adds them, since designs saved by earlier versions hold them
/// with no other mark: a base feature called `<body> Saved Model`, or one that was renamed and still
/// follows its `Remove <body>`. Where several are kept at the start of one timeline folder, their
/// Remove features stand together before it and the base features follow in the reverse order
/// (`hide_rebuilt`).
pub fn kept_as_saved(doc: &Document) -> Vec<KeptBody> {
    find_kept(doc, false)
}

/// [`kept_as_saved`], with the bodies whose base feature is suppressed when `suppressed` is set.
fn find_kept(doc: &Document, suppressed: bool) -> Vec<KeptBody> {
    let mut out = Vec::new();
    let mut imports = 0usize;
    for (i, f) in doc.features.iter().enumerate() {
        // The imports directly before this one, whose Remove features stand between it and its own.
        let between = imports;
        imports = if matches!(f.kind, FeatureKind::Import { .. }) { between.saturating_add(1) } else { 0 };
        let FeatureKind::Import { file, step, components, records, body_index: None, .. } = &f.kind else { continue };
        let [body] = f.body_names.as_slice() else { continue };
        if (f.suppressed && !suppressed) || !components.is_empty() || (records.is_none() && step.is_empty()) {
            continue;
        }
        let called = f.name.strip_prefix(file.as_str()).is_some_and(|rest| rest.starts_with(" Saved Model"));
        // What the feature at `at` removes of this body; its pieces are listed with it.
        let removed = |at: usize| {
            let g = doc.features.get(at).filter(|g| !g.suppressed || f.suppressed)?;
            let removes = doc.features.get(at..i.checked_sub(between)?)?;
            if !removes.iter().all(|r| matches!(r.kind, FeatureKind::Remove { .. })) {
                return None;
            }
            let FeatureKind::Remove { bodies, .. } = &g.kind else { return None };
            let names = || bodies.iter().map(|b| b.0.as_str());
            // The rebuilt body may have been renamed since, with the history rolled back to it. Not
            // where a Remove feature further up takes this body: this one is another body's, whose
            // base feature is gone.
            let taken_above = || {
                let above = doc.features.iter().take(at).rev();
                above
                    .map_while(|r| if let FeatureKind::Remove { bodies, .. } = &r.kind { Some(bodies) } else { None })
                    .flatten()
                    .any(|b| b.0 == *body || b.0 == *file)
            };
            let only = || names().next().filter(|_| called && bodies.len() == 1 && between == 0 && !taken_above());
            // Only others the saved body contains: none of them is the rebuilt one (#35653).
            let others = || g.name.strip_prefix(REMOVE_OTHERS).filter(|rest| rest.starts_with(file.as_str())).map(|_| file.as_str());
            let name = names().find(|b| b == body).or_else(|| names().find(|b| b == file)).or_else(others).or_else(only)?;
            Some((g.id, name.to_string(), g.name.strip_prefix("Remove ").is_some_and(|rest| rest.starts_with(file.as_str()))))
        };
        let remove = i.checked_sub(between.saturating_mul(2).saturating_add(1)).and_then(removed).filter(|(_, _, named)| called || *named);
        // `body.remove_history` adds the same two features and calls the base `<body> Base`.
        if !called && (remove.is_none() || f.name.strip_prefix(file.as_str()).is_some_and(|rest| rest.starts_with(" Base"))) {
            continue;
        }
        let (remove, rebuilt) = remove.map_or_else(|| (None, file.clone()), |(id, name, _)| (Some(id), name));
        out.push(KeptBody { base: f.id, remove, body: body.clone(), rebuilt });
    }
    out
}

/// What the features before a kept body built when it was last looked at.
#[derive(Clone, Debug)]
struct Hidden {
    /// The digest of every feature before it.
    inputs: u64,
    /// The rebuilt body and its pieces, as the Remove feature lists them; empty when none is built.
    bodies: Vec<ModelBody>,
    /// Every body they build and every body of the finished model, by name.
    names: BTreeSet<String>,
    /// The bodies they build, by name and the feature that makes them.
    built: BTreeSet<(String, u64)>,
    /// Those features, suppressed ones too.
    steps: BTreeSet<u64>,
    /// The pieces they split off a body, in the order they are built.
    pieces: Vec<Piece>,
    /// The body is what they build, not a stand-in for a result the file left out.
    known: bool,
    /// Those of them that fail and may work on the rebuilt body or its pieces: they name one of
    /// them, or no body at all (they work on the one their picks are found on). The saved body may
    /// still have their work, so one taken out (deleted or suppressed) is an edit the body shown
    /// ignores, though it changes nothing they build. None where no rebuilt body is taken away.
    failing: Vec<u64>,
}

/// Which bodies are hidden with a rebuilt body, and which pieces cut off it are not. Kept while the
/// feature that makes them is suppressed or makes them no longer, so one that comes back is not
/// taken for a new one (#44174).
#[derive(Clone, Debug, Default)]
struct Pieces {
    /// Built now or not: a save writes those that are not ([`Document::kept_pieces`]).
    known: KeptPieces,
    /// The features before the kept body that have been suppressed since it was first looked at:
    /// whether a piece that comes with one of them stood on its own was never seen.
    off: BTreeSet<u64>,
}

/// What a session last saw behind each kept body, and the bodies an edit changed there unseen.
#[derive(Clone, Debug, Default)]
pub(crate) struct Watch {
    hidden: BTreeMap<u64, Hidden>,
    /// The rebuilt body behind each kept one as it was before any edit seen here: the one whose
    /// faces lie where the saved body's do.
    first: BTreeMap<u64, ModelBody>,
    pieces: BTreeMap<u64, Pieces>,
    traversals: u64,
    ignored: Vec<String>,
    /// What saves worked out behind each kept body, by base feature. Shared with the session's
    /// copies, which saves run on.
    noted: Arc<Mutex<BTreeMap<u64, Noted>>>,
    /// The saved faces matched by place for a save.
    #[cfg(test)]
    pub(super) matched: Arc<std::sync::atomic::AtomicUsize>,
}

/// A piece split off a body in the features before a kept one.
#[derive(Clone, Debug)]
struct Piece {
    feature: u64,
    from: String,
    /// It is a body of its own: the Remove feature does not list it.
    stands: bool,
}

impl Hidden {
    /// Whether the body `b` of `state` was there at the last look: under its name or, for a piece
    /// that stood on its own and has another name since, by its place among the pieces its feature
    /// splits off the same body, which is what a piece nobody named is called by (#44280).
    fn had(&self, b: &ModelBody, state: &ModelState) -> bool {
        if self.names.contains(&b.name) {
            return true;
        }
        let Some(from) = b.split_from.as_deref() else { return false };
        let mut now = state.bodies.iter().filter(|p| p.feature == b.feature && p.split_from.as_deref() == Some(from));
        let Some(at) = now.position(|p| p.name == b.name) else { return false };
        let was = self.pieces.iter().filter(|p| p.feature == b.feature && p.from == from).nth(at);
        was.is_some_and(|p| p.stands)
    }
}

/// The pieces split off a body in `state`, of which the Remove feature takes those `listed`.
fn pieces_of(state: &ModelState, listed: &[&str]) -> Vec<Piece> {
    let piece = |b: &ModelBody| {
        let stands = !listed.contains(&b.name.as_str());
        Some(Piece { feature: b.feature, from: b.split_from.clone()?, stands })
    };
    state.bodies.iter().filter_map(piece).collect()
}

/// A body and the names of its faces.
type Named = (solidcraft_kernel::Body, Arc<Vec<String>>);

/// What saves worked out behind one kept body. Good only while the saved body and the rebuilt one
/// from before any edit are the very ones it was worked out from, under the same face names: it
/// is checked at every save, so an edit, an undo, a redo or another design cannot leave it stale.
#[derive(Clone, Debug)]
struct Noted {
    saved: Named,
    first: Named,
    /// The rebuilt body last compared with the first one, and whether it differs.
    differs: Option<(solidcraft_kernel::Body, bool)>,
    /// Each face of the saved body asked about so far, by name, and what a save writes for it.
    faces: BTreeMap<String, Option<KeptFace>>,
}

impl Noted {
    fn read(&self, saved: &Named, first: &Named) -> bool {
        let same = |a: &Named, b: &Named| a.0.same(&b.0) && a.1 == b.1;
        same(&self.saved, saved) && same(&self.first, first)
    }
}

impl Watch {
    fn noted(&self) -> MutexGuard<'_, BTreeMap<u64, Noted>> {
        self.noted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The rebuilt bodies in `first`, by base feature, were there before the edits a design was
    /// kept with.
    pub(super) fn unedited(&mut self, first: BTreeMap<u64, ModelBody>) {
        self.first.extend(first);
    }

    /// What a copy of this session saw behind bodies this one never looked behind, and what it
    /// found changed there: said here, since this session starts from the design with the change.
    pub(crate) fn take_new(&mut self, copy: &Watch) {
        let mut new = false;
        for (base, hidden) in &copy.hidden {
            if !self.hidden.contains_key(base) {
                self.hidden.insert(*base, hidden.clone());
                if let Some(pieces) = copy.pieces.get(base) {
                    self.pieces.insert(*base, pieces.clone());
                }
                new = true;
            }
        }
        for (base, body) in &copy.first {
            self.first.entry(*base).or_insert_with(|| body.clone());
        }
        if new {
            for body in &copy.ignored {
                if !self.ignored.contains(body) {
                    self.ignored.push(body.clone());
                }
            }
        }
    }
}

impl Session {
    /// What a save writes into [`Document::kept_faces`]: once an edit has changed the body behind
    /// a kept one, only this session still has that body as it was, where the saved faces lie. For
    /// each saved face something is on, and not written already, the face of that body it is.
    /// Matching faces by place is slow, so each face is matched once ([`Noted`]).
    pub(crate) fn kept_faces_to_save(&self) -> Vec<(String, KeptFace)> {
        let mut out = Vec::new();
        for k in kept_as_saved(&self.doc) {
            let (Some(remove), Some(first)) = (k.remove, self.kept_watch.first.get(&k.base)) else { continue };
            let Some(base) = self.model.result(k.base).filter(|r| !r.skipped && !r.stale) else { continue };
            let before = self.model.state_before(remove);
            let (Some(saved), Some(now)) = (base.state.body(&k.body), before.body(&k.rebuilt)) else { continue };
            let Ok(Some(named)) = named_faces_of(&self.doc, k.base, false) else { continue };
            let faces = solidcraft_doc::naming::face_names(saved);
            let used: Vec<bool> =
                faces.iter().map(|name| !name.is_empty() && named.has(k.base, name) && !self.doc.kept_faces.contains_key(name)).collect();
            if !used.contains(&true) {
                continue;
            }
            let read_saved = (saved.body.clone(), faces.clone());
            let read_first = (first.body.clone(), solidcraft_doc::naming::face_names(first));
            // Taken out, so the lock is not held over the slow part.
            let held = self.kept_watch.noted().remove(&k.base);
            let mut noted = held.filter(|noted| noted.read(&read_saved, &read_first)).unwrap_or_else(|| Noted {
                saved: read_saved,
                first: read_first,
                differs: None,
                faces: BTreeMap::new(),
            });
            let differs = match &noted.differs {
                Some((body, differs)) if body.same(&now.body) => *differs,
                _ => difference(first, Some(now)).is_some(),
            };
            noted.differs = Some((now.body.clone(), differs));
            if differs {
                let wanted: Vec<bool> = faces.iter().zip(&used).map(|(name, used)| *used && !noted.faces.contains_key(name)).collect();
                if wanted.contains(&true) {
                    #[cfg(test)]
                    self.kept_watch.matched.fetch_add(wanted.iter().filter(|w| **w).count(), std::sync::atomic::Ordering::Relaxed);
                    let names = rebuilt_names(saved, None, first, &wanted);
                    for ((old, new), _) in faces.iter().zip(names).zip(&wanted).filter(|(_, wanted)| **wanted) {
                        let face = new.and_then(|new| self.doc.kept_face(first, &new));
                        let slot = noted.faces.entry(old.clone()).or_default();
                        if face.is_some() {
                            *slot = face;
                        }
                    }
                }
                let known = faces.iter().zip(&used).filter(|(_, used)| **used);
                out.extend(known.filter_map(|(old, _)| Some((old.clone(), noted.faces.get(old)?.clone()?))));
            }
            self.kept_watch.noted().insert(k.base, noted);
        }
        out
    }
}

impl Session {
    /// What a save writes into [`Document::kept_pieces`]: of what this session knows of the bodies
    /// behind each kept one, those not built now. The others can be read from the design.
    pub(crate) fn kept_pieces_to_save(&self) -> BTreeMap<u64, KeptPieces> {
        if self.model.is_stale() {
            return self.doc.kept_pieces.clone();
        }
        let one = |k: KeptBody| {
            let Some(pieces) = self.kept_watch.pieces.get(&k.base) else {
                return self.doc.kept_pieces.get(&k.base).cloned().map(|known| (k.base, known));
            };
            let state = self.model.state_before(k.remove.unwrap_or(k.base));
            let gone = |all: &BTreeSet<(String, u64)>| all.iter().filter(|(name, _)| state.body(name).is_none()).cloned().collect();
            let known = KeptPieces { hidden: gone(&pieces.known.hidden), own: gone(&pieces.known.own) };
            (known != KeptPieces::default()).then_some((k.base, known))
        };
        // One whose base feature is suppressed is not looked behind, and keeps what was saved.
        find_kept(&self.doc, true).into_iter().filter_map(one).collect()
    }
}

/// The name the body `k` brings in is shown under, which `timeline.use_rebuilt` takes: one kept
/// again by a later pair has that one's.
pub fn shown_name<'a>(kept: &'a [KeptBody], k: &'a KeptBody) -> &'a str {
    let at = kept.iter().position(|other| other.base == k.base).unwrap_or(kept.len());
    kept.iter()
        .skip(at + 1)
        .filter(|later| later.remove.is_some())
        .fold(k.body.as_str(), |name, later| if later.rebuilt == name { &later.body } else { name })
}

impl Session {
    /// The bodies this design keeps as they were saved ([`kept_as_saved`]).
    pub fn kept_as_saved(&self) -> Vec<KeptBody> {
        kept_as_saved(&self.doc)
    }

    /// The bodies shown as they were saved that have a rebuilt one to use, by the name shown: those
    /// kept whole, and those a join keeps as one body ([`super::piece_names`]).
    pub fn rebuilt_to_use(&self) -> Vec<String> {
        let kept = kept_as_saved(&self.doc);
        let mut names: Vec<String> = Vec::new();
        for k in kept.iter().filter(|k| k.remove.is_some()) {
            let name = shown_name(&kept, k);
            if !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
        for (_, name) in super::piece_names::kept_as_one(self) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        for (_, name) in self.beads_as_saved() {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    /// The bodies kept as saved that an edit since the last call should have changed and did not,
    /// for the window to say so.
    pub fn take_ignored_edits(&mut self) -> Vec<String> {
        self.hide_split_pieces();
        self.watch_kept_bodies(false);
        std::mem::take(&mut self.kept_watch.ignored)
    }

    /// Keep what the Remove features of kept bodies take away as opening listed it
    /// ([`super::open_saved_model`]): the rebuilt body and the pieces a cut splits off it. A piece an
    /// edit has just split off would stand in the kept body, and one that is gone would fail the
    /// Remove, which leaves the whole rebuilt body there. A piece that was a body of its own before
    /// the edit stays one, as does one that an earlier edit took away and this one brings back.
    /// Where the design was opened with a feature suppressed, that was never seen: a piece that comes
    /// back with it is hidden only where it lies in the kept body, since hiding any other would lose
    /// it. Part of the edit's own undo step, so called with the edit evaluated and before anything
    /// else is done.
    ///
    /// A hidden body that an earlier edit took away and this one brings back is hidden again: the
    /// kept body contains it (#44254). Where neither this session nor the file knows it, one that comes
    /// from a feature that was there is hidden where it lies in the kept body and not in the rebuilt
    /// one, so where the saved material would be there twice. A body that a feature added since makes
    /// under a listed name is the user's, and is taken off the list, unless it is a piece cut off a
    /// listed body.
    pub(crate) fn hide_split_pieces(&mut self) {
        if self.provisional || self.live_links.is_some() || self.model.is_stale() || self.kept_watch.traversals != self.history_traversals {
            return;
        }
        self.hide_built_again();
        let mut lists: Vec<(u64, Vec<BodyName>)> = Vec::new();
        for k in kept_as_saved(&self.doc) {
            let (Some(remove), Some(seen)) = (k.remove, self.kept_watch.hidden.get(&k.base)) else { continue };
            let Some(FeatureKind::Remove { bodies: listed, body_features }) = self.doc.feature(remove).map(|f| &f.kind) else { continue };
            if !body_features.is_empty() || self.model.result(remove).is_none_or(|r| r.skipped || r.stale) {
                continue;
            }
            let state = self.model.state_before(remove);
            let pieces = self.kept_watch.pieces.get(&k.base);
            let saved = self.model.result(k.base).filter(|r| !r.skipped && !r.stale).and_then(|r| r.state.body(&k.body));
            let brought_back = pieces.is_some_and(|p| p.off.iter().any(|id| self.model.result(*id).is_some_and(|r| !r.skipped)));
            let stands = |b: &ModelBody| {
                pieces.is_some_and(|p| p.known.own.contains(&(b.name.clone(), b.feature)))
                    || brought_back && saved.is_some_and(|saved| !lies_in(&b.body, &saved.body))
            };
            // With the rebuilt body gone there is nothing its Remove could keep out.
            let Some(rebuilt) = state.body(&k.rebuilt) else { continue };
            let made = |b: &ModelBody| (b.name.clone(), b.feature);
            let was_hidden = |b: &ModelBody| pieces.is_some_and(|p| p.known.hidden.contains(&made(b)));
            // One of the bodies its feature made is not there under its name any more: this is it, renamed.
            let renamed = |own: &(String, u64), b: &ModelBody| {
                own.1 == b.feature && seen.built.contains(own) && state.body(&own.0).is_none_or(|now| now.feature != own.1)
            };
            let back = |b: &ModelBody| {
                if was_hidden(b) {
                    return true;
                }
                if seen.built.contains(&made(b)) || pieces.is_some_and(|p| p.known.own.iter().any(|own| *own == made(b) || renamed(own, b))) {
                    return false;
                }
                seen.steps.contains(&b.feature) && saved.is_some_and(|saved| lies_in(&b.body, &saved.body)) && !lies_in(&b.body, &rebuilt.body)
            };
            let users = |b: &ModelBody| {
                let of_listed = || self.split_from(b).is_some_and(|parent| listed.iter().any(|n| n.0 == parent));
                b.name != k.rebuilt && !seen.built.contains(&made(b)) && !was_hidden(b) && !seen.steps.contains(&b.feature) && !of_listed()
            };
            let mut now: Vec<BodyName> = listed.iter().filter(|b| state.body(&b.0).is_some_and(|b| !users(b))).cloned().collect();
            // Built again, where only others were taken away.
            if !now.iter().any(|b| b.0 == k.rebuilt) {
                now.push(BodyName(k.rebuilt.clone()));
            }
            for body in &state.bodies {
                if !now.iter().any(|n| n.0 == body.name) && back(body) {
                    now.push(BodyName(body.name.clone()));
                }
            }
            loop {
                let split = state.bodies.iter().find(|b| {
                    !seen.had(b, &state)
                        && !now.iter().any(|n| n.0 == b.name)
                        && self.split_from(b).is_some_and(|parent| now.iter().any(|n| n.0 == *parent))
                        && !stands(b)
                });
                let Some(split) = split else { break };
                now.push(BodyName(split.name.clone()));
            }
            if now != *listed {
                lists.push((remove, now));
            }
        }
        if lists.is_empty() {
            return;
        }
        for (remove, now) in lists {
            if let Some(FeatureKind::Remove { bodies, .. }) = self.doc_mut().feature_mut(remove).map(|f| &mut f.kind) {
                *bodies = now;
            }
        }
        self.refresh();
    }

    /// The Remove feature of `k` where it is suppressed: `k.remove` leaves it out.
    fn suppressed_remove(&self, k: &KeptBody) -> Option<u64> {
        let before = self.doc.features.get(..self.doc.feature_index(k.base)?)?;
        let removes = before.iter().rev().skip_while(|f| matches!(f.kind, FeatureKind::Import { .. }));
        let mut removes = removes.map_while(|f| if let FeatureKind::Remove { bodies, .. } = &f.kind { Some((f, bodies)) } else { None });
        removes.find(|(f, bodies)| f.suppressed && bodies.iter().any(|b| b.0 == k.rebuilt || b.0 == k.body)).map(|(f, _)| f.id)
    }

    /// The body that `piece` was cut off. A later feature that joins to a piece or moves it does not
    /// carry that on (#40814), so where it is gone it is read where the piece was made.
    fn split_from(&self, piece: &ModelBody) -> Option<String> {
        let made = || self.model.result(piece.feature)?.state.body(&piece.name).filter(|b| b.feature == piece.feature)?.split_from.clone();
        piece.split_from.clone().or_else(made)
    }

    /// A saved body the features before it no longer built has no Remove feature. When an edit makes
    /// them build it again, it gets one: the two would stand in one place.
    fn hide_built_again(&mut self) {
        let mut built: Vec<(u64, String)> = Vec::new();
        for k in kept_as_saved(&self.doc) {
            let unbuilt = k.remove.is_none() && self.kept_watch.hidden.get(&k.base).is_some_and(|seen| seen.known && seen.bodies.is_empty());
            if unbuilt
                && self.model.result(k.base).is_some_and(|r| !r.skipped && !r.stale)
                && self.model.state_before(k.base).body(&k.rebuilt).is_some()
            {
                built.push((k.base, k.rebuilt));
            }
        }
        self.hide_rebuilt(built);
    }

    /// Give each saved body (its base feature, and the name of the rebuilt body in its place) a
    /// Remove feature for the rebuilt one, as [`super::open_saved_model`] adds it. One that takes
    /// only others away gets it too, and loses those that are gone: they would fail it. A new one goes
    /// outside a timeline folder the saved body is in: suppressed with that folder, it would leave the
    /// rebuilt body there. For that the base feature becomes the folder's first, where that changes no body
    /// and every saved body is still found with its Remove feature ([`find_kept`]): one found without
    /// it would be deleted by `timeline.use_rebuilt` as no longer built, its rebuilt body still hidden.
    fn hide_rebuilt(&mut self, built: Vec<(u64, String)>) {
        if built.is_empty() {
            return;
        }
        let pairs = |doc: &Document| -> Vec<(u64, u64)> { find_kept(doc, true).iter().filter_map(|k| Some((k.base, k.remove?))).collect() };
        let mut doc = (*self.doc).clone();
        let kept = find_kept(&self.doc, true);
        for (base, name) in built {
            if let Some(remove) = kept.iter().find(|k| k.base == base).and_then(|k| k.remove) {
                let state = self.model.state_before(remove);
                if let Some(FeatureKind::Remove { bodies, .. }) = doc.feature_mut(remove).map(|f| &mut f.kind) {
                    bodies.retain(|b| state.body(&b.0).is_some());
                    bodies.push(BodyName(name));
                }
                continue;
            }
            let first = self.first_in_folder(&doc, base, &name);
            remove_rebuilt(&mut doc, base, &name);
            if let Some((mut first, folder)) = first {
                remove_rebuilt(&mut first, base, &name);
                // The same feature in both, so with the same id.
                let found = pairs(&first);
                if pairs(&doc).iter().all(|pair| found.contains(pair)) && self.builds_the_same(&doc, &first, &folder) {
                    doc = first;
                }
            }
        }
        self.set_doc(doc);
        self.refresh();
    }

    /// `doc` with the base feature `base` moved to the start of the outermost timeline folder that
    /// holds it and not the feature that builds the body `rebuilt`, and what that folder holds.
    /// The folders inside it move with it. `None` when nothing has to move.
    fn first_in_folder(&self, doc: &Document, base: u64, rebuilt: &str) -> Option<(Document, Vec<u64>)> {
        let maker = self.model.state_before(base).body(rebuilt)?.feature;
        let mut next = doc.clone();
        let mut folder = doc.timeline_groups.iter().find(|g| g.features.contains(&base)).map(|g| g.id);
        let (mut at, mut moving) = (doc.feature_index(base)?, 1usize);
        let mut holds = Vec::new();
        // No more steps than there are folders, should they be nested in a ring.
        for _ in 0..doc.timeline_groups.len() {
            let Some(id) = folder else { break };
            let (held, _) = next.timeline_group_contents(id);
            if held.contains(&maker) {
                break;
            }
            let start = next.feature_index(*held.first()?)?;
            let end = at.checked_add(moving)?;
            if next.marker.is_some_and(|marker| marker < end) {
                return None;
            }
            next.features.get_mut(start..end)?.rotate_right(moving);
            (at, moving) = (start, held.len());
            folder = next.timeline_group(id).and_then(|g| g.parent);
            holds = held;
        }
        if next.features.iter().map(|f| f.id).eq(doc.features.iter().map(|f| f.id)) {
            return None;
        }
        super::edit::sort_group_features(&mut next);
        // A folder moved with the base feature may hold what uses a feature it would then come before.
        let whole = solidcraft_doc::non_contiguous_timeline_group(&next.features, &next.timeline_groups).is_none();
        (whole && super::edit::ahead_of_what_they_use(doc, &next).is_empty()).then_some((next, holds))
    }

    /// Whether `after`, `before` with its features in another order, builds the same bodies with no
    /// more failures or warnings (a sketch that lost a link only warns). Asked with the features
    /// `shown` not suppressed: what they build counts too.
    fn builds_the_same(&self, before: &Document, after: &Document, shown: &[u64]) -> bool {
        let built = |doc: &Document| {
            let mut doc = doc.clone();
            for f in doc.features.iter_mut().filter(|f| shown.contains(&f.id)) {
                f.suppressed = false;
            }
            let mut model = self.model.clone();
            model.evaluate(&doc);
            model
        };
        let (was, now) = (built(before), built(after));
        let as_before = |now: &solidcraft_doc::FeatureResult| {
            let was = was.result(now.id);
            (now.error.is_none() || was.is_some_and(|r| r.error.is_some()))
                && (now.warning.is_none() || was.is_some_and(|r| r.warning == now.warning))
        };
        let (bodies, state) = (was.state(), now.state());
        now.results.iter().all(as_before)
            && bodies.bodies.len() == state.bodies.len()
            && bodies.bodies.iter().all(|body| difference(body, state.body(&body.name)).is_none())
    }

    /// Look behind the kept bodies, and return those whose rebuilt body changed since the last
    /// look: an edit that the body shown ignores. Undo, redo and a restored checkpoint (`quiet`)
    /// bring back what the user had, so they change nothing unseen. A design that is not evaluated,
    /// or not up to the kept body (its history rolled back, a sketch being edited), is looked at
    /// once it is.
    pub(crate) fn watch_kept_bodies(&mut self, quiet: bool) -> Vec<String> {
        if self.provisional || self.live_links.is_some() || self.model.is_stale() {
            return Vec::new();
        }
        let kept = kept_as_saved(&self.doc);
        if kept.is_empty() {
            self.kept_watch.hidden.clear();
            self.kept_watch.first.clear();
            self.kept_watch.pieces.clear();
            self.kept_watch.ignored.clear();
            self.kept_watch.noted().clear();
            return Vec::new();
        }
        let quiet = quiet || self.kept_watch.traversals != self.history_traversals;
        self.kept_watch.traversals = self.history_traversals;
        self.kept_watch.hidden.retain(|base, _| kept.iter().any(|k| k.base == *base));
        self.kept_watch.first.retain(|base, _| kept.iter().any(|k| k.base == *base));
        self.kept_watch.pieces.retain(|base, _| kept.iter().any(|k| k.base == *base));
        self.kept_watch.ignored.retain(|body| kept.iter().any(|k| k.body == *body));
        self.kept_watch.noted().retain(|base, _| kept.iter().any(|k| k.base == *base));
        // One that any of them hides does not stand on its own behind another. By name and maker: a
        // name can be another cut's piece while its own is not built. A Remove feature that is
        // suppressed hides them again when it is back.
        let made = |b: &ModelBody| (b.name.clone(), b.feature);
        let mut hidden = BTreeSet::new();
        for remove in kept.iter().filter_map(|k| k.remove.or_else(|| self.suppressed_remove(k))) {
            let Some(FeatureKind::Remove { bodies, .. }) = self.doc.feature(remove).map(|f| &f.kind) else { continue };
            let state = self.model.state_before(remove);
            hidden.extend(bodies.iter().filter_map(|b| state.body(&b.0)).map(made));
        }
        let mut changed = Vec::new();
        for k in &kept {
            // With no rebuilt body to use, there is nothing to switch to, until an edit builds one.
            let remove = k.remove.unwrap_or(k.base);
            if self.model.result(k.base).is_none_or(|r| r.skipped || r.stale) {
                continue;
            }
            let Some(at) = self.model.results.iter().position(|r| r.id == remove) else { continue };
            let earlier = self.model.results.get(..at).unwrap_or_default();
            let Some(inputs) = earlier.last().map(solidcraft_doc::FeatureResult::fingerprint) else { continue };
            let listed: Vec<&str> = match self.doc.feature(remove).map(|f| &f.kind) {
                Some(FeatureKind::Remove { bodies, .. }) => bodies.iter().map(|b| b.0.as_str()).collect(),
                _ => vec![k.rebuilt.as_str()],
            };
            // Looked at even where nothing before the body changed: the Remove's list may have.
            let state = self.model.state_before(remove);
            let (with, others): (Vec<&ModelBody>, Vec<&ModelBody>) = state.bodies.iter().partition(|b| listed.contains(&b.name.as_str()));
            let own: Vec<_> = others.into_iter().map(made).filter(|one| !hidden.contains(one)).collect();
            let put_aside = k.remove.is_none() && self.suppressed_remove(k).is_some();
            let off = || earlier.iter().filter(|r| r.skipped).map(|r| r.id).collect();
            let pieces = self
                .kept_watch
                .pieces
                .entry(k.base)
                .or_insert_with(|| Pieces { known: self.doc.kept_pieces.get(&k.base).cloned().unwrap_or_default(), off: off() });
            pieces.off.retain(|id| earlier.iter().any(|r| r.id == *id && r.skipped));
            // With the Remove feature suppressed nothing is hidden, and what it hid is known until it is back.
            if !put_aside {
                // Without the rebuilt body the list is not kept up: one that shows then is still a hidden one.
                if k.remove.is_none() || state.body(&k.rebuilt).is_some() {
                    pieces.known.hidden.retain(|one| !own.contains(one));
                }
                pieces.known.own.retain(|one| !hidden.contains(one));
                let new: Vec<_> = own.into_iter().filter(|one| !pieces.known.hidden.contains(one)).collect();
                pieces.known.own.extend(new);
                pieces.known.hidden.extend(with.into_iter().map(made));
            }
            if self.kept_watch.hidden.get(&k.base).is_some_and(|seen| seen.inputs == inputs && seen.known) {
                continue;
            }
            let shown = self.model.state();
            let known = !earlier.iter().rev().find(|r| !r.skipped).is_some_and(|r| r.is_unkept());
            let on_hidden = |r: &&solidcraft_doc::FeatureResult| {
                let Some(f) = self.doc.feature(r.id) else { return false };
                let named = works_on(&f.kind, &self.model.state_before(r.id));
                named.is_empty() || named.iter().any(|name| listed.contains(&name.as_str()))
            };
            let failed = |r: &&solidcraft_doc::FeatureResult| k.remove.is_some() && !r.skipped && r.error.is_some();
            let now = Hidden {
                inputs,
                pieces: pieces_of(&state, &listed),
                failing: earlier.iter().filter(failed).filter(on_hidden).map(|r| r.id).collect(),
                bodies: listed.iter().filter_map(|name| state.body(name)).cloned().collect(),
                names: state.bodies.iter().chain(&shown.bodies).map(|b| b.name.clone()).collect(),
                built: state.bodies.iter().map(made).collect(),
                steps: earlier.iter().map(|r| r.id).collect(),
                known,
            };
            if known && let Some(body) = state.body(&k.rebuilt) {
                self.kept_watch.first.entry(k.base).or_insert_with(|| body.clone());
            }
            let Some(seen) = self.kept_watch.hidden.insert(k.base, now.clone()) else { continue };
            if quiet || seen.inputs == inputs {
                continue;
            }
            let same = seen.known
                && now.known
                && seen.bodies.len() == now.bodies.len()
                && seen.bodies.iter().all(|a| difference(a, now.bodies.iter().find(|b| b.name == a.name)).is_none())
                && seen.failing.iter().all(|id| now.failing.contains(id));
            let name = shown_name(&kept, k).to_string();
            if same {
                continue;
            }
            // Where the rebuild gave the body's name to another piece (#37253), the body kept as
            // that piece was saved is the one the edit doesn't show in: both are said.
            let saved = |k: &KeptBody| self.model.result(k.base).and_then(|r| r.state.body(&k.body));
            let was = seen.bodies.iter().find(|b| b.name == k.rebuilt);
            let other = was
                .filter(|was| saved(k).is_some_and(|own| !same_size(own, was)))
                .into_iter()
                .flat_map(|was| kept.iter().filter(move |other| other.base != k.base && saved(other).is_some_and(|b| same_size(b, was))))
                .map(|other| shown_name(&kept, other).to_string());
            for name in std::iter::once(name).chain(other) {
                if !changed.contains(&name) {
                    changed.push(name);
                }
            }
        }
        for body in &changed {
            if !self.kept_watch.ignored.contains(body) {
                self.kept_watch.ignored.push(body.clone());
            }
        }
        changed
    }
}

/// Add to `doc` a Remove feature for the rebuilt body `name`, directly before the base feature `base`.
fn remove_rebuilt(doc: &mut Document, base: u64, name: &str) {
    let Some(at) = doc.feature_index(base) else { return };
    let (component, marker) = (doc.features.get(at).map_or(0, |f| f.component), doc.marker);
    let taken = |n: &str| doc.features.iter().any(|f| f.name == n);
    let called = format!("Remove {name}");
    let called = if taken(&called) { solidcraft_doc::copy_name(&called, taken) } else { called };
    doc.marker = Some(at);
    let added = doc.add_remove_for_open(vec![BodyName(name.to_string())], &called);
    doc.marker = marker.map(|m| if added.is_ok() && m > at { m + 1 } else { m });
    if let Some(f) = added.ok().and_then(|id| doc.feature_mut(id)) {
        f.component = component;
    }
}

/// Whether nothing takes the rebuilt body of `k` away if the features before it build one: the saved
/// body has no Remove feature, or one that takes only others away, which it contains (#35653).
pub(super) fn rebuilt_not_removed(doc: &Document, k: &KeptBody) -> bool {
    let remove = k.remove.and_then(|id| doc.feature(id)).map(|f| &f.kind);
    !matches!(remove, Some(FeatureKind::Remove { bodies, .. }) if bodies.iter().any(|b| b.0 == k.rebuilt))
}

/// The bodies `doc` keeps as they were saved because the version that saved it last (`saved`, its
/// model) could not build them, and that `model` builds again: a newer version's feature an older
/// one can't read (#38762). Both would stand in one place. Only a body whose own feature did not
/// build there counts: with two bodies in the saved model, both are meant. One whose base feature is
/// suppressed counts too: the design was saved without the body, and has both once a configuration
/// brings the saved one back.
pub(super) fn built_again(doc: &Document, model: &solidcraft_doc::Model, saved: &solidcraft_doc::SavedModel) -> Vec<KeptBody> {
    let mut kept = find_kept(doc, true);
    let left_out = |k: &KeptBody| is_suppressed(doc, k.base) && doc.marker.is_none_or(|m| doc.feature_index(k.base).is_some_and(|at| at < m));
    let there = |k: &KeptBody| model.result(k.base).is_some_and(|r| if r.skipped { left_out(k) } else { r.error.is_none() });
    kept.retain(|k| rebuilt_not_removed(doc, k) && there(k));
    if kept.is_empty() {
        return kept;
    }
    let built = saved.built_features();
    kept.retain(|k| model.state_before(k.base).body(&k.rebuilt).is_some_and(|body| !built.contains(&body.feature)));
    kept
}

/// Whether the feature `id` of `doc` is suppressed.
fn is_suppressed(doc: &Document, id: u64) -> bool {
    doc.feature(id).is_some_and(|f| f.suppressed)
}

/// Whether `model`, one kept for the design `doc` when it was opened here before, holds a body kept
/// as saved beside the same body built again, or would with the saved one not suppressed. A build
/// that did not leave one of them out may have kept it: the design is compared with its file's own
/// model again ([`built_again`]).
pub(super) fn holds_both(doc: &Document, model: &solidcraft_doc::SavedModel) -> bool {
    let kept = find_kept(doc, true);
    if !kept.iter().any(|k| rebuilt_not_removed(doc, k)) {
        return false;
    }
    let built = model.built_features();
    kept.iter().filter(|k| rebuilt_not_removed(doc, k) && (built.contains(&k.base) || is_suppressed(doc, k.base))).any(|k| {
        let before = doc.features.iter().take_while(|f| f.id != k.base);
        before.filter(|f| built.contains(&f.id)).any(|f| f.body_names.contains(&k.rebuilt))
    })
}

/// What the saved body `k` was called when the design was saved. Opened with the rebuilt body in
/// its place, it got another name (`Block (2)`), as the rebuilt one had taken its own.
fn name_before_the_clash(k: &KeptBody, saved: &solidcraft_doc::SavedModel) -> String {
    let state = saved.final_state().ok();
    let then = state.as_ref().and_then(|s| s.bodies.iter().find(|b| b.feature == k.base && b.split_from.is_none()));
    // One a later feature used up is not in the saved model.
    let numbered = || k.body.strip_prefix(k.rebuilt.as_str()).is_some_and(|rest| rest.starts_with(" ("));
    then.map(|b| b.name.clone()).unwrap_or_else(|| if numbered() { k.rebuilt.clone() } else { k.body.clone() })
}

/// Give the features after the first of the bodies `again` the body names their file has. Opened with
/// both bodies there, a later one whose name the kept body had taken was pinned under another: the
/// copy a pattern called `Block (2)` as `Block (2) (2)`, and what was done to `Block (2)` failed.
fn names_from_the_file(s: &mut Session, again: &[KeptBody]) {
    let Some((file, pinned)) = s.names_in_file.take() else { return };
    let Some(first) = again.iter().filter_map(|k| s.doc.feature_index(k.base)).min() else { return };
    let later: Vec<u64> = s.doc.features.iter().skip(first).map(|f| f.id).collect();
    let doc = s.doc_mut();
    for id in later {
        let (Some(f), Some(was), Some(then)) = (doc.feature_mut(id), file.feature(id), pinned.feature(id)) else { continue };
        // A name given since stays.
        if f.body_names == then.body_names {
            f.body_names.clone_from(&was.body_names);
            f.pattern_names_by_place = was.pattern_names_by_place;
            f.pattern_names_in_order = was.pattern_names_in_order;
        } else if f.body_names.len() == then.body_names.len() && then.body_names.len() == was.body_names.len() {
            // Of several bodies, the ones not renamed get theirs back.
            for ((name, then), was) in f.body_names.iter_mut().zip(&then.body_names).zip(&was.body_names) {
                if name == then {
                    name.clone_from(was);
                }
            }
        }
        if f.kept_names == then.kept_names {
            f.kept_names.clone_from(&was.kept_names);
        }
    }
    if doc.reserved_body_names == pinned.reserved_body_names {
        doc.reserved_body_names.clone_from(&file.reserved_body_names);
    }
}

/// Whether anything in `doc`, its drawings included, still names the feature `id`, which is gone: a
/// drawing's dimension on an edge of the body it made ([`use_rebuilt`] moves none of those).
fn still_named(doc: &Document, id: u64) -> bool {
    let Ok(text) = serde_json::to_string(doc) else { return true };
    let after = |mark: &str, ends: fn(char) -> bool| text.split(mark).skip(1).any(|rest| rest.starts_with(ends));
    after(&format!("F{id}"), |c| c == ':')
        || ["origin_feature", "feature"].iter().any(|key| after(&format!("\"{key}\":{id}"), |c| !c.is_ascii_digit()))
}

/// Leave one body of each pair [`built_again`] finds in the design `s`, rebuilt since it opened as
/// `opened`. A rebuilt body of the same shape as the saved one is used, and what was put on the saved
/// one since moves to it. Where the shapes differ, or later work would fail on the rebuilt one or lose
/// what it is on (a drawing's dimension, a configuration that suppresses the copy or colours a face of
/// it), the saved body stays and hides it, as for any body that came out differently. So does one that
/// is suppressed now. It is part of opening the design: no undo step. Returns what to say: nothing when
/// there is no such pair.
pub(super) fn settle_built_again(s: &mut Session, saved: &solidcraft_doc::SavedModel, opened: &Document) -> Vec<String> {
    let again = built_again(&s.doc, &s.model, saved);
    if again.is_empty() {
        return Vec::new();
    }
    let clean = !s.document_differs();
    // What each is called before the features that kept it go.
    let named: Vec<(KeptBody, String, String)> = again
        .into_iter()
        .map(|mut k| {
            // A name given since the design opened stays.
            let names = |doc: &Document| doc.feature(k.base).map(|f| f.body_names.clone());
            if names(&s.doc) == names(opened) {
                k.body = name_before_the_clash(&k, saved);
            }
            let by = s.model.state_before(k.base).body(&k.rebuilt).map(|b| b.feature);
            let name = |id: u64| s.doc.feature(id).map_or_else(|| format!("F{id}"), |f| f.name.clone());
            let (by, base) = (by.map(name).unwrap_or_default(), name(k.base));
            (k, by, base)
        })
        .collect();
    names_from_the_file(s, &named.iter().map(|(k, _, _)| k.clone()).collect::<Vec<_>>());
    for (k, _, _) in &named {
        if let Some(f) = s.doc_mut().feature_mut(k.base) {
            f.body_names = vec![k.body.clone()];
        }
    }
    s.hide_rebuilt(named.iter().map(|(k, _, _)| (k.base, k.rebuilt.clone())).collect());
    // A configuration that suppresses the copy leaves the design without the body: the rebuilt one
    // has no such column, and the Remove feature takes it away in every configuration.
    let configured = s.doc.configuration_suppression_targets();
    let mut said = Vec::new();
    for (k, by, base) in named {
        if is_suppressed(&s.doc, k.base) {
            said.push(format!(
                "{by} builds {} again, which the version that saved this design last could not. The copy that version kept, {base}, is suppressed, so the rebuilt body is left out too",
                k.body
            ));
            continue;
        }
        let rebuilt = s.model.state_before(k.base);
        let hidden = kept_as_saved(&s.doc).into_iter().find(|now| now.base == k.base);
        let was = hidden.as_ref().and_then(|now| now.remove).map(|remove| s.model.state_before(remove)).unwrap_or(rebuilt);
        // One whose surface is only divided into other faces is no copy: what names a face of the saved
        // body could have none like it on the rebuilt one.
        let copy_of = |body: &ModelBody, now: &ModelBody| body.body.face_count() == now.body.face_count() && difference(body, Some(now)).is_none();
        let same = s.model.result(k.base).and_then(|r| r.state.body(&k.body)).zip(was.body(&k.rebuilt)).is_some_and(|(body, now)| copy_of(body, now));
        if same && !configured.contains(&k.base) {
            let (doc, kept) = (s.doc.clone(), s.kept_as_saved());
            let shown = shown_name(&kept, &k).to_string();
            let used = use_rebuilt_bodies(s, &json!({ "bodies": [shown] }));
            // The column of a face that was not found on the rebuilt body goes with the copy.
            let columns_stay = s.doc.configs.columns.len() == doc.configs.columns.len();
            if used.is_ok_and(|reply| reply.get("failing").is_none_or(Value::is_null)) && columns_stay && !still_named(&s.doc, k.base) {
                said.push(format!(
                    "{by} builds {} again, which the version that saved this design last could not: the copy it kept, {base}, is left out",
                    k.body
                ));
                continue;
            }
            s.set_doc((*doc).clone());
            s.refresh();
        }
        said.push(format!(
            "{by} builds {} again, which the version that saved this design last could not. The body as it was saved is kept, as the base feature {base}, and hides the rebuilt one; {CMD} shows the rebuilt one instead",
            k.body
        ));
    }
    if s.read_only && clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    said
}

/// [`settle_built_again`] for a design linked into another one, just opened from its file's `bytes`:
/// the assembly gets the body once, as the design has it when it is opened itself. The file is not
/// changed. Returns what to say.
pub(super) fn settle_linked(part: &mut Session, bytes: &[u8]) -> Vec<String> {
    if !find_kept(&part.doc, true).iter().any(|k| rebuilt_not_removed(&part.doc, k)) {
        return Vec::new();
    }
    let saved = solidcraft_io::read_stale_model(bytes).filter(|model| !model.is_unchecked());
    saved.map(|saved| part.leave_out_doubled(&saved)).unwrap_or_default()
}

/// Whether two bodies have as many faces and edges and the same volume, wherever they are.
fn same_size(a: &ModelBody, b: &ModelBody) -> bool {
    a.body.face_count() == b.body.face_count()
        && a.body.edge_count() == b.body.edge_count()
        && a.volume().zip(b.volume()).is_some_and(|(a, b)| (a - b).abs() <= 1e-6 * a.abs().max(b.abs()))
}

/// Say in the reply of command `id` that `bodies` did not take its change: with the warnings it has.
pub(crate) fn warn(id: &str, reply: &mut Value, doc: &Document, bodies: &[String]) {
    let Some(out) = reply.as_object_mut() else { return };
    let kept = kept_as_saved(doc);
    let warnings = out.entry("warnings").or_insert_with(|| json!([]));
    let Some(warnings) = warnings.as_array_mut() else { return };
    for body in bodies {
        let text = format!(
            "{body} is kept as it was saved, so this change to the features before it does not show in it; {CMD} {{\"bodies\": [{}]}} shows the rebuilt body instead",
            json!(body)
        );
        // `parameters.change` and `timeline.edit` list their warnings by feature.
        let base = kept.iter().find(|k| k.body == *body).and_then(|k| doc.feature(k.base));
        warnings.push(match base.filter(|_| matches!(id, "parameters.change" | "timeline.edit")) {
            Some(base) => json!({ "feature": base.name, "warning": text }),
            None => json!(text),
        });
    }
}

/// What `doc.open` says of the bodies the design was saved with kept as they were saved (their base
/// features `saved_with`; one the open keeps itself it says itself): each one shown, with a rebuilt
/// one to use ([`rebuilt_built`]), is still kept, and Use Rebuilt Body still shows the rebuilt one.
pub(crate) fn said_on_open(s: &Session, saved_with: &[u64]) -> Vec<String> {
    let kept = kept_as_saved(&s.doc);
    let worked = |id: u64| s.model.result(id).is_some_and(|r| !r.skipped && r.error.is_none());
    let finished = s.model.state();
    let mut said = Vec::new();
    for (at, k) in kept.iter().enumerate() {
        // Not shown where a later pair takes it away (not one rolled back behind the history marker),
        // or a later step uses it up or removes it.
        let again = kept.iter().skip(at + 1).any(|later| later.remove.is_some_and(worked) && later.rebuilt == k.body);
        let shown = !again && worked(k.base) && finished.body(&k.body).is_some();
        let to_use = shown && saved_with.contains(&k.base) && rebuilt_built(&s.model, k);
        let Some(base) = s.doc.feature(k.base).filter(|_| to_use) else { continue };
        said.push(format!(
            "{} is shown as it was saved. The body as it was saved is kept, as the base feature {}, so edits of earlier features will not change it; Use Rebuilt Body shows the rebuilt one instead",
            k.body, base.name
        ));
    }
    said
}

/// Whether the features before the kept body `k` build the rebuilt body its Remove feature takes
/// away in `model`: what Use Rebuilt Body switches to. One with no Remove, or whose Remove takes
/// only others away, has none.
fn rebuilt_built(model: &solidcraft_doc::Model, k: &KeptBody) -> bool {
    k.remove.is_some_and(|remove| model.state_before(remove).body(&k.rebuilt).is_some())
}

/// Take out of a reply's `errors` what the Remove feature of a kept body gave before its list was
/// put right ([`Session::hide_split_pieces`]), after the command had read the errors.
pub(crate) fn drop_mended_errors(reply: &mut Value, doc: &Document, model: &solidcraft_doc::Model) {
    let Some(errors) = reply.get_mut("errors").and_then(Value::as_array_mut).filter(|errors| !errors.is_empty()) else { return };
    let mended: BTreeSet<&str> = kept_as_saved(doc)
        .iter()
        .filter_map(|k| k.remove)
        .filter(|id| model.result(*id).is_some_and(|r| r.error.is_none()))
        .filter_map(|id| doc.feature(id).map(|f| f.name.as_str()))
        .collect();
    errors.retain(|e| !e.get("feature").and_then(Value::as_str).is_some_and(|name| mended.contains(name)));
}

/// The names of the rebuilt bodies hidden behind the kept ones: what the Remove features take away.
fn hidden_names(doc: &Document) -> BTreeSet<String> {
    kept_as_saved(doc).into_iter().filter(|k| k.remove.is_some()).map(|k| k.rebuilt).collect()
}

/// An edit of feature `id` asks for its bodies to be called `asked`, by place. The Remove feature
/// finds a hidden body by name, so that one keeps its name ([`pin_hidden_names`]) and the body
/// shown for it, the kept one, takes the new name instead. Whether the feature makes a hidden body.
pub(super) fn name_kept_instead(s: &mut Session, cmd: &str, id: u64, asked: &[&str]) -> Result<bool> {
    let Some(f) = s.doc.feature(id).filter(|f| !f.keep_removed) else { return Ok(false) };
    let made = f.body_names.clone();
    let kept: Vec<KeptBody> = kept_as_saved(&s.doc).into_iter().filter(|k| k.remove.is_some() && made.contains(&k.rebuilt)).collect();
    for k in &kept {
        let name = made.iter().position(|n| *n == k.rebuilt).and_then(|at| asked.get(at)).map(|n| n.trim());
        let Some(name) = name.filter(|n| !n.is_empty() && *n != k.rebuilt && *n != k.body) else { continue };
        // The kept body is there to rename only once the whole history is built.
        let marker = s.doc.marker;
        super::browser::set_marker(s, None);
        super::browser::rename_one(s, cmd, &k.body, name, false)?;
        super::browser::set_marker(s, marker);
    }
    Ok(!kept.is_empty())
}

/// Give the bodies of `new` that are hidden behind a kept one the names `old` made them with.
/// Under any other, the Remove feature would miss them, and the edited body would stand in the
/// kept one.
pub(super) fn pin_hidden_names(doc: &Document, old: &Feature, new: &mut Feature) {
    let hidden = hidden_names(doc);
    for (at, name) in old.body_names.iter().enumerate().filter(|(_, n)| hidden.contains(*n)) {
        if new.body_names.len() <= at {
            new.body_names.resize(at + 1, String::new());
        }
        if let Some(stored) = new.body_names.get_mut(at) {
            stored.clone_from(name);
        }
        new.set_requested_body_name(at, old.requested_body_names.get(at).map_or("", String::as_str));
    }
}

/// The faces of a base feature that a design names.
enum NamedFaces {
    /// Those of these numbers (`F5:face:2`).
    Numbered(BTreeSet<usize>),
    /// Any of them: a name was not read.
    Any,
}

impl NamedFaces {
    /// Whether the face called `name` is one; a name of another form always is.
    fn has(&self, base: u64, name: &str) -> bool {
        let number = name.strip_prefix(&format!("F{base}:face:")).and_then(face_number);
        match (self, number) {
            (NamedFaces::Numbered(numbers), Some(number)) => numbers.contains(&number),
            _ => true,
        }
    }
}

/// The number `text` starts with.
fn face_number(text: &str) -> Option<usize> {
    text.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// The faces of the base feature `base` that anything in `doc` after it, or beside the history,
/// names; `None` when nothing does. Without `projected_edges`, the faces a sketch names only as the
/// other side of an edge it projected are left out: nothing is on them, and a face with many holes
/// has as many of them.
fn named_faces_of(doc: &Document, base: u64, projected_edges: bool) -> Result<Option<NamedFaces>> {
    let at = doc.feature_index(base).unwrap_or(usize::MAX);
    let mut rest = doc.clone();
    rest.features = doc.features.iter().skip(at.saturating_add(1)).cloned().collect();
    // What a save noted of the faces is nothing put on them.
    rest.kept_faces.clear();
    if !projected_edges {
        for feature in &mut rest.features {
            if let FeatureKind::Sketch { sketch, .. } = &mut feature.kind {
                sketch.links.iter_mut().for_each(|link| link.curve_edges.clear());
            }
        }
    }
    let text = serde_json::to_string(&rest).map_err(|e| bad(CMD, e.to_string()))?;
    if !text.contains(&format!("F{base}:face")) {
        return Ok(None);
    }
    // Without the `F`, so that a face named in another spelling is not missed.
    let numbers =
        text.split(&format!("{base}:face")).skip(1).map(|after| after.strip_prefix(':').and_then(face_number)).collect::<Option<BTreeSet<usize>>>();
    Ok(Some(numbers.map_or(NamedFaces::Any, NamedFaces::Numbered)))
}

/// The name each face of the saved body has on the rebuilt body `now`. An edit since may have moved
/// the rebuilt faces off the saved ones, so they are matched by place on the rebuilt body from
/// before it (`first`), and found by name on this one; by place on this one where that finds none.
/// Only the `wanted` faces are looked for: matching every face of a large body takes minutes.
fn rebuilt_names(saved: &ModelBody, first: Option<&ModelBody>, now: &ModelBody, wanted: &[bool]) -> Vec<Option<String>> {
    let named = solidcraft_doc::naming::face_names(now);
    let mut out = vec![None; saved.body.face_count()];
    if let Some(first) = first {
        let before = solidcraft_doc::naming::face_names(first);
        for (slot, j) in out.iter_mut().zip(same_faces(&saved.body, &first.body, wanted)) {
            let name = j.and_then(|j| before.get(j)).filter(|n| !n.is_empty());
            *slot = name.filter(|name| named.iter().filter(|n| n == name).count() == 1).cloned();
        }
    }
    let left: Vec<bool> = out.iter().zip(wanted).map(|(found, wanted)| *wanted && found.is_none()).collect();
    if !left.contains(&true) {
        return out;
    }
    for (slot, j) in out.iter_mut().zip(same_faces(&saved.body, &now.body, &left)) {
        if slot.is_none() {
            *slot = j.and_then(|j| named.get(j)).filter(|n| !n.is_empty()).cloned();
        }
    }
    out
}

/// The kept bodies to switch (`names`: those shown under these names, or every one) and the saved
/// bodies that go with them: the ones the features before them no longer build. Switching every
/// body takes all of those; switching some takes the ones that lie wholly in a rebuilt body, which
/// that body has taken over.
fn chosen_bodies(kept: &[KeptBody], names: Option<&Value>, model: &solidcraft_doc::Model) -> Result<(Vec<KeptBody>, Vec<KeptBody>)> {
    let built = |k: &&KeptBody| k.remove.is_some();
    let unbuilt = || kept.iter().filter(|k| k.remove.is_none());
    let list = |names: Vec<&str>| names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    let no_longer = |names: Vec<&str>| {
        format!(
            "this version of SolidCraft no longer builds {} from the features before it, so there is no rebuilt body to use; deleting its Saved Model feature takes the saved body away",
            list(names)
        )
    };
    let Some(names) = names else {
        let chosen: Vec<KeptBody> = kept.iter().filter(built).cloned().collect();
        if chosen.is_empty() {
            let left: Vec<&str> = unbuilt().map(|k| k.body.as_str()).collect();
            return Err(bad(CMD, if left.is_empty() { "no body of this design is kept as it was saved".to_string() } else { no_longer(left) }));
        }
        return Ok((chosen, unbuilt().cloned().collect()));
    };
    let names: Vec<&str> = names
        .as_array()
        .filter(|a| !a.is_empty())
        .and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
        .ok_or_else(|| bad(CMD, "`bodies` must be a list of body names"))?;
    let mut bases = BTreeSet::new();
    for name in names {
        let mut shown = kept.iter().filter(|k| shown_name(kept, k) == name).peekable();
        if shown.peek().is_none() {
            return Err(bad(CMD, format!("`{name}` is not a body kept as it was saved")));
        }
        // One kept twice is switched whole: each of its pairs ignores edits.
        let pairs: Vec<u64> = shown.filter(built).map(|k| k.base).collect();
        if pairs.is_empty() {
            return Err(bad(CMD, no_longer(vec![name])));
        }
        bases.extend(pairs);
    }
    let chosen: Vec<KeptBody> = kept.iter().filter(|k| bases.contains(&k.base)).cloned().collect();
    let rebuilt: Vec<ModelBody> = chosen.iter().filter_map(|k| model.state_before(k.remove?).body(&k.rebuilt).cloned()).collect();
    let taken_over = |k: &&KeptBody| {
        let state = model.result(k.base).map(|r| r.state.clone());
        state.as_ref().and_then(|s| s.body(&k.body)).is_some_and(|saved| rebuilt.iter().any(|body| lies_in(&saved.body, &body.body)))
    };
    Ok((chosen, unbuilt().filter(taken_over).cloned().collect()))
}

/// Separate the bodies of `names` (every one when `None`) that a join keeps as one because they
/// were saved so. Gives what is left to switch, as `bodies` is given (null: every one), or `None`
/// when that is nothing, and the bodies separated. Refused before anything changes.
fn separate_joined(s: &mut Session, names: Option<&Value>) -> Result<(Option<Value>, Vec<String>)> {
    let kept = s.kept_as_saved();
    let asked = names.and_then(Value::as_array);
    let is_asked = |name: &str| names.is_none() || asked.is_some_and(|a| a.iter().any(|n| n.as_str() == Some(name)));
    let joined: Vec<(u64, String)> = super::piece_names::kept_as_one(s).into_iter().filter(|(_, name)| is_asked(name)).collect();
    let is_joined =
        |n: &Value| n.as_str().is_some_and(|n| joined.iter().any(|(_, body)| body == n) && !kept.iter().any(|k| shown_name(&kept, k) == n));
    let left = match asked {
        _ if joined.is_empty() => Some(names.cloned().unwrap_or(Value::Null)),
        None => kept.iter().any(|k| k.remove.is_some()).then_some(Value::Null),
        Some(asked) => {
            let left: Vec<Value> = asked.iter().filter(|n| !is_joined(n)).cloned().collect();
            (!left.is_empty()).then_some(Value::Array(left))
        }
    };
    if joined.is_empty() {
        return Ok((left, Vec::new()));
    }
    if let Some(left) = &left {
        chosen_bodies(&kept, Some(left).filter(|v| !v.is_null()), &s.model)?;
    }
    super::piece_names::separate(s, &joined.iter().map(|(id, _)| *id).collect());
    let bodies: BTreeSet<String> = joined.into_iter().map(|(_, body)| body).collect();
    Ok((left, bodies.into_iter().collect()))
}

/// `timeline.use_rebuilt`: [`use_rebuilt_bodies`], and the beads of welds kept as they were saved
/// ([`Session::beads_as_saved`]), by the weld's name: those are shown as rebuilt from here on.
fn use_rebuilt(s: &mut Session, p: &Value) -> Result<Value> {
    let given = p.get("bodies").filter(|v| !v.is_null());
    let asked = given.and_then(Value::as_array);
    let is_asked = |name: &str| given.is_none() || asked.is_some_and(|a| a.iter().any(|n| n.as_str() == Some(name)));
    let (chosen, staying): (Vec<_>, Vec<_>) = s.beads_as_saved().into_iter().partition(|(_, name)| is_asked(name));
    let kept = s.kept_as_saved();
    let is_body = |name: &str| kept.iter().any(|k| shown_name(&kept, k) == name) || super::piece_names::kept_as_one(s).iter().any(|(_, n)| n == name);
    let is_bead = |n: &Value| n.as_str().is_some_and(|n| chosen.iter().any(|(_, weld)| weld == n) && !is_body(n));
    let left = match asked {
        _ if chosen.is_empty() => Some(p.clone()),
        None => (kept.iter().any(|k| k.remove.is_some()) || !super::piece_names::kept_as_one(s).is_empty()).then(|| p.clone()),
        Some(asked) => {
            let left: Vec<&Value> = asked.iter().filter(|n| !is_bead(n)).collect();
            (!left.is_empty()).then(|| json!({ "bodies": left }))
        }
    };
    let still: Vec<String> = kept.iter().map(|k| shown_name(&kept, k).to_string()).collect();
    // Refused before any bead changes.
    let mut out = match left {
        Some(left) => use_rebuilt_bodies(s, &left)?,
        None => serde_json::to_value(TimelineUseRebuiltResult {
            bodies: Vec::new(),
            no_longer_built: Vec::new(),
            still_saved: still,
            deleted: Vec::new(),
            failing: None,
            param_warnings: Vec::new(),
        })
        .map_err(|e| bad(CMD, e.to_string()))?,
    };
    let mut add = |list: &str, welds: &[(u64, String)]| {
        if let Some(out) = out.as_object_mut().filter(|_| !welds.is_empty())
            && let Some(names) = out.entry(list).or_insert_with(|| json!([])).as_array_mut()
        {
            names.extend(welds.iter().map(|(_, name)| json!(name)));
        }
    };
    add("bodies", &chosen);
    add("still_saved", &staying);
    if !chosen.is_empty() {
        let mut doc = (*s.doc).clone();
        doc.beads_rebuilt.extend(chosen.iter().map(|(id, _)| *id));
        s.set_doc(doc);
    }
    Ok(out)
}

/// `timeline.use_rebuilt` for bodies: delete the two features that keep a body as saved, and the saved bodies
/// the features before them no longer build. What was built or put on the saved body's faces since
/// (later features, joints, face appearances) moves to the same faces of the rebuilt body, where it
/// has them. A body a join keeps as one because it was saved so becomes the bodies its pieces are.
fn use_rebuilt_bodies(s: &mut Session, p: &Value) -> Result<Value> {
    let worked = super::working_features(s);
    let (names, separated) = separate_joined(s, p.get("bodies").filter(|v| !v.is_null()))?;
    if !separated.is_empty() && names.is_none() {
        let kept = s.kept_as_saved();
        let still_saved = kept.iter().map(|k| shown_name(&kept, k).to_string()).collect();
        let failing = super::newly_failing_features(s, &worked);
        let out = TimelineUseRebuiltResult {
            bodies: separated,
            no_longer_built: Vec::new(),
            still_saved,
            deleted: Vec::new(),
            failing: (!failing.is_empty()).then_some(failing),
            param_warnings: Vec::new(),
        };
        return serde_json::to_value(out).map_err(|e| bad(CMD, e.to_string()));
    }
    let rolled_back = s.doc.marker.is_some().then(|| (s.doc.clone(), s.model.clone()));
    // What names the saved faces may be past the history marker: read with the whole history built.
    s.watch_kept_bodies(false);
    let (whole, model) = match s.doc.marker {
        None => (s.doc.clone(), s.model.clone()),
        Some(_) => {
            let mut doc = (*s.doc).clone();
            doc.marker = None;
            let mut model = s.model.clone();
            model.evaluate(&doc);
            (std::sync::Arc::new(doc), model)
        }
    };
    let kept = s.kept_as_saved();
    let (chosen, mut dropped) = chosen_bodies(&kept, names.as_ref().filter(|v| !v.is_null()), &model)?;
    // One whose Remove takes only others away goes, and those come back.
    let (chosen, unbuilt): (Vec<_>, Vec<_>) = chosen.into_iter().partition(|k| rebuilt_built(&model, k));
    dropped.extend(unbuilt);
    let gone: BTreeSet<u64> = chosen.iter().chain(&dropped).flat_map(|k| [Some(k.base), k.remove]).flatten().collect();
    let staying: Vec<String> = kept.iter().filter(|k| !gone.contains(&k.base)).map(|k| shown_name(&kept, k).to_string()).collect();
    s.pin_body_names();
    let state = model.state();
    let probe = std::cell::OnceCell::new();
    let without = || {
        let mut doc = (*whole).clone();
        for f in doc.features.iter_mut().filter(|f| gone.contains(&f.id)) {
            f.suppressed = true;
        }
        let mut model = model.clone();
        model.evaluate(&doc);
        model
    };
    let mut doc = (*s.doc).clone();
    // The last first: the faces of a body kept twice become those of the first saved one, and then
    // the rebuilt one's.
    for k in chosen.iter().rev() {
        let (Some(remove), Some(base)) = (k.remove, model.result(k.base)) else { continue };
        let before = model.state_before(remove);
        let (Some(saved), Some(rebuilt)) = (base.state.body(&k.body), before.body(&k.rebuilt)) else { continue };
        let Some(named) = named_faces_of(&doc, k.base, true)? else { continue };
        let faces = solidcraft_doc::naming::face_names(saved);
        let wanted: Vec<bool> = faces.iter().map(|name| named.has(k.base, name)).collect();
        let mut map: BTreeMap<String, Option<String>> = BTreeMap::new();
        let names = rebuilt_names(saved, s.kept_watch.first.get(&k.base), rebuilt, &wanted);
        for (old, new) in faces.iter().zip(names) {
            // A face a save noted is that one: by place, an edit since may give another.
            let new = doc.kept_faces.get(old).map(|face| face.name.clone()).or(new);
            if !old.is_empty() && new.is_some() {
                map.entry(old.clone()).and_modify(|previous| *previous = None).or_insert(new);
            }
        }
        map.retain(|_, new| new.is_some());
        if map.is_empty() {
            continue;
        }
        let renamed: BTreeMap<String, String> = map.iter().filter_map(|(old, new)| Some((old.clone(), new.clone()?))).collect();
        // A sketch on a face of the saved body is on that face of the rebuilt one, whatever a later
        // feature cuts out of it. Its place on the face is read on the rebuilt body from before any
        // edit, whose faces lie where the saved ones do; from there it follows the edited face as a
        // sketch drawn on the rebuilt body would.
        let unedited = s.kept_watch.first.get(&k.base).map(|first| {
            let mut then = (*before).clone();
            if let Some(b) = then.bodies.find_mut(|b| b.name == k.rebuilt) {
                let (name, source_name) = (b.name.clone(), b.source_name.clone());
                *b = first.clone();
                (b.name, b.source_name) = (name, source_name);
            }
            then
        });
        let mut called = vec![k.body.as_str()];
        if shown_name(&kept, k) != k.body {
            called.push(shown_name(&kept, k));
        }
        for body in called {
            let mut from = (*base.state).clone();
            if let Some(b) = from.bodies.find_mut(|b| b.name == k.body) {
                b.name = body.to_string();
            }
            for after in unedited.iter().chain([&*before]) {
                let _ = doc.rebind_unfrozen_faces_with(&whole, body, k.base, &k.rebuilt, &renamed, &from, solidcraft_doc::After::Now(after));
            }
        }
        // One on a piece a later cut left of a face is found where the history ends. What it cannot
        // move is what `failing` reports.
        if let Some(then) = &unedited {
            let _ = doc.rebind_unfrozen_faces_with(&whole, &k.body, k.base, &k.rebuilt, &renamed, &state, solidcraft_doc::After::Now(then));
        }
        let _ = doc.rebind_unfrozen_faces_with(
            &whole,
            &k.body,
            k.base,
            &k.rebuilt,
            &renamed,
            &state,
            solidcraft_doc::After::Later(&|| probe.get_or_init(without).state()),
        );
        super::remove_history::move_faces(&mut doc, k.base, &k.body, &map)?;
    }
    drop(probe);
    doc.kept_faces.retain(|name, _| !gone.iter().any(|base| name.starts_with(&format!("F{base}:face:"))));
    let mut deleted = Vec::new();
    for id in &gone {
        if doc.feature(*id).is_some() {
            deleted.extend(doc.delete_feature(*id)?);
        }
    }
    s.set_doc(doc);
    s.clear_selection();
    s.refresh();
    // A body renamed since keeps its name.
    let mut bodies: Vec<String> = separated;
    for k in &chosen {
        let name = shown_name(&kept, k).to_string();
        if k.rebuilt != name && s.model.state().body(&k.rebuilt).is_some() && s.model.state().body(&name).is_none() {
            // A used-up body that can't move aside doesn't stop this command, as it never did.
            if super::browser::rename_one(s, CMD, &k.rebuilt, &name, true).is_err() {
                super::browser::rename_one(s, CMD, &k.rebuilt, &name, false)?;
            }
        }
        if !bodies.contains(&name) {
            bodies.push(name);
        }
    }
    s.refresh();
    let failing = match &rolled_back {
        Some((before_doc, before)) => super::newly_failing_in_history(s, before_doc, before),
        None => super::newly_failing_features(s, &worked),
    };
    let out = TimelineUseRebuiltResult {
        bodies,
        no_longer_built: dropped.into_iter().map(|k| k.body).collect(),
        still_saved: staying,
        deleted,
        failing: (!failing.is_empty()).then_some(failing),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(out).map_err(|e| bad(CMD, e.to_string()))
}
