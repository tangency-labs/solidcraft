//! The holes an imported STEP file describes (`ImportHoles` of kernel-api, kept in the import's
//! report), found again on the bodies the design has now: the `file_holes` of an import's reply and
//! of `inspect.holes`. The sizes are the file's own words; what the design did to the body since
//! is only said, never worked into them.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use solidcraft_doc::{Feature, FeatureKind, FeatureResult, IDENTITY, Mat, ModelBody, ModelState};
use solidcraft_geom::Aabb3;
use solidcraft_kernel::api::import::BodyHoles;
use solidcraft_kernel::api::record::step::holes::{HoleBottom, HoleCone, HoleFindingKind, HoleSize, HoleStep, HoleTaper, HoleTolerance, StatedHole};
use solidcraft_kernel::{FaceSource, FaceSurface, affine};

use crate::Session;
use crate::schema::holes::{BodyFileHoles, FileHole, FileHoles, StatedBottom, StatedCone, StatedFinding, StatedStep, StatedTaper, StatedTolerance};

/// Most holes one reply lists, and most the bodies of a design have together.
const MAX_HOLES: usize = 200_000;
/// Most faces compared to tell whether a body's faces stayed where they were.
const MAX_COMPARED: usize = 32;
/// Most bodies compared to tell which of them a body took an imported solid's faces from.
const MAX_HOLDERS: usize = 64;
/// Most faces of one hole on a body among which its copies there are told apart.
const MAX_SHARED_FACES: usize = 2_000;
/// A stated axis and a cylinder's are the same when they are this near (mm) and lean this little
/// (radians).
const ON_AXIS_MM: f64 = 1e-3;
const PARALLEL: f64 = 4.5e-4;

/// An import and the solid of its file.
type Solid = (u64, u64);
/// The faces a body has of each imported solid, by the file's face.
type Faces = HashMap<Solid, BTreeMap<u64, Vec<usize>>>;
/// A point on an axis, and its direction.
type Axis = ([f64; 3], [f64; 3]);

/// A hole of an import's file, on a body of the design.
#[derive(Clone)]
struct Held<'a> {
    of: Solid,
    hole: &'a StatedHole,
    /// From where the file has it to the frame its body's moves are kept in
    /// ([`ModelBody::support_frame`]); `None` where that is not known: the design scaled the body,
    /// or made a copy of it elsewhere.
    frame: Option<Mat>,
    /// The body took up more of its faces than copies are told apart among
    /// ([`MAX_SHARED_FACES`]): how often it has the hole is not known.
    uncounted: bool,
}

impl Held<'_> {
    /// Its axis on `body` as the file states it, moved as the body was.
    fn axis(&self, body: &ModelBody) -> Option<Axis> {
        let placement = self.hole.placement?;
        let moved = affine::then(self.frame.as_ref()?, &body.support_frame()).ok()?;
        affine::carried_axis(&moved, placement.point, placement.axis)
    }

    /// The hole on another body, whose frame `between` takes its own to where that is known.
    fn on_another(&self, between: Option<&Mat>) -> Self {
        let frame = self.frame.as_ref().zip(between).and_then(|(own, between)| affine::then(own, between).ok());
        Held { frame, ..self.clone() }
    }

    /// Whether the two are one hole of `body`: both at the same known place.
    fn is_at(&self, other: &Held, body: &ModelBody) -> bool {
        let one = |(a, b): (Axis, Axis)| is_one_axis(a, b) && affine::distance_along(a.0, a.1, b.0).abs() <= ON_AXIS_MM;
        self.axis(body).zip(other.axis(body)).is_some_and(one)
    }
}

/// A body that has holes before a feature and is still there after it.
struct Holder<'a> {
    body: &'a ModelBody,
    had: Faces,
    held: Vec<Held<'a>>,
    region: Option<Aabb3>,
    boxes: OnceCell<Option<Vec<Aabb3>>>,
}

/// A body a feature made or changed, with the faces it had before and has now.
struct Changed<'a> {
    body: &'a ModelBody,
    had: Faces,
    has: Faces,
}

impl Changed<'_> {
    /// The faces of the solid `of` it has more of than before.
    fn gained(&self, of: Solid) -> Vec<u64> {
        let count = |faces: &Faces, face: u64| faces.get(&of).and_then(|f| f.get(&face)).map_or(0, Vec::len);
        let has = self.has.get(&of).into_iter().flat_map(BTreeMap::keys).copied();
        has.filter(|face| count(&self.has, *face) > count(&self.had, *face)).collect()
    }
}

/// The holes of the imports' files, followed through the design: which body has each.
struct Followed<'a> {
    /// The first body the file has of each solid with holes.
    solids: HashMap<Solid, &'a BodyHoles>,
    /// The faces the file gives those holes.
    faces: HashSet<(Solid, u64)>,
    /// By the body's name in the design's own state.
    on: HashMap<&'a str, Vec<Held<'a>>>,
    held: usize,
    /// Some were left out: the bodies would have over [`MAX_HOLES`].
    cut: bool,
}

/// The holes imported files describe on `bodies`, each body called what `name` calls it; `None`
/// when there is nothing to say of any. `feature`: one import only, else all of the design's.
/// `whole`: `bodies` are all there are, so what the files say beyond them is said too.
pub(super) fn file_holes<'a>(
    s: &Session,
    bodies: impl Iterator<Item = &'a ModelBody>,
    name: fn(&ModelBody) -> &str,
    feature: Option<u64>,
    whole: bool,
) -> Option<FileHoles> {
    let described = |r: &FeatureResult| feature.is_none_or(|id| r.id == id) && r.import_report.as_ref().is_some_and(|r| !r.holes.is_empty());
    if !s.model.results.iter().any(described) {
        return None;
    }
    let features: HashMap<u64, &Feature> = s.doc.features.iter().map(|f| (f.id, f)).collect();
    let mut out = FileHoles::default();
    let mut followed = Followed { solids: HashMap::new(), faces: HashSet::new(), on: HashMap::new(), held: 0, cut: false };
    let mut before: Option<&ModelState> = None;
    for result in s.model.results.iter().filter(|r| !r.skipped) {
        let now: &ModelState = &result.state;
        let Some(made_by) = features.get(&result.id) else { continue };
        if let Some(before) = before.filter(|before| !std::ptr::eq(*before, now) && !followed.on.is_empty()) {
            followed.follow(before, now, matches!(made_by.kind, FeatureKind::Scale { .. }));
        }
        before = Some(now);
        let Some(holes) = result.import_report.as_ref().filter(|_| described(result)).map(|r| &r.holes) else { continue };
        if whole {
            out.not_read.extend(holes.not_read.iter().cloned());
        }
        // The names its bodies have, by their index in the file.
        let made: Vec<&str> = now.bodies.iter().filter(|b| b.feature == made_by.id).map(|b| b.name.as_str()).collect();
        let names: HashMap<usize, &str> = made_by.body_name_slots(made.len()).into_iter().zip(made).collect();
        for entry in &holes.bodies {
            let of = (made_by.id, entry.item);
            followed.solids.entry(of).or_insert(entry);
            followed.faces.extend(entry.holes.iter().flat_map(|hole| &hole.faces).map(|face| (of, *face)));
            if let Some(body) = names.get(&entry.index) {
                entry.holes.iter().for_each(|hole| followed.give(body, Held { of, hole, frame: Some(IDENTITY), uncounted: false }));
            }
        }
    }
    if followed.cut {
        out.not_read.push(format!("the bodies of the design have over {MAX_HOLES} holes of files: the rest are left out"));
    }
    let mut listed = 0;
    // The holes whose copies are not told apart: the first and its body, and how many.
    let mut crowded: Option<(String, usize)> = None;
    for body in bodies {
        let Some(held) = followed.on.get(body.definition_name()) else { continue };
        let faces = faces_of(body);
        let mut holes = Vec::new();
        for same in same_hole(held) {
            match shares(body, &faces, &same).filter(|_| !same.iter().any(|held| held.uncounted)) {
                Some(shares) => holes.extend(same.iter().zip(shares).map(|(held, faces)| on_body(body, held, Some(faces)))),
                None => {
                    if let Some(held) = same.first() {
                        crowded.get_or_insert_with(|| (format!("{} on `{}`", called(held.hole), name(body)), 0)).1 += 1;
                    }
                    holes.extend(same.iter().map(|held| on_body(body, held, None)));
                }
            }
        }
        listed += holes.len();
        if listed > MAX_HOLES {
            out.not_read.push(format!("the holes of `{}` and the bodies after it: there are over {MAX_HOLES}", name(body)));
            break;
        }
        if !holes.is_empty() {
            out.bodies.push(BodyFileHoles { body: name(body).to_string(), source: "file".into(), holes });
        }
    }
    if let Some((first, n)) = crowded {
        let which = if n == 1 { first } else { format!("{first} and {} more", n - 1) };
        out.not_read.push(format!(
            "which faces are whose, and how many copies there are, of a hole that has, or had, over {MAX_SHARED_FACES} faces with its copies on one body: {which}"
        ));
    }
    out.says_something().then_some(out)
}

/// A hole in words: its name in the file, where it has one, and its number.
fn called(hole: &StatedHole) -> String {
    if hole.name.is_empty() { format!("#{}", hole.id) } else { format!("\"{}\" (#{})", hole.name, hole.id) }
}

impl<'a> Followed<'a> {
    fn give(&mut self, body: &'a str, held: Held<'a>) {
        if self.held >= MAX_HOLES {
            self.cut = true;
            return;
        }
        self.held += 1;
        self.on.entry(body).or_default().push(held);
    }

    fn take(&mut self, body: &str) -> Vec<Held<'a>> {
        let held = self.on.remove(body).unwrap_or_default();
        self.held -= held.len();
        held
    }

    /// What one feature did to the bodies that have holes, `before` and `now`: it split them, took
    /// them up in another body, copied, deleted or (`scales`) scaled them. A move is in the
    /// body's own frame.
    fn follow(&mut self, before: &'a ModelState, now: &'a ModelState, scales: bool) {
        let same = |(a, b): (&ModelBody, &ModelBody)| a.name == b.name && a.body.same_shape(&b.body);
        if before.bodies.len() == now.bodies.len() && before.bodies.iter().zip(&now.bodies).all(same) {
            return;
        }
        let by_name = |state: &'a ModelState| state.bodies.iter().map(|b| (b.name.as_str(), b)).collect::<HashMap<&'a str, &'a ModelBody>>();
        let (was, is) = (by_name(before), by_name(now));
        if scales {
            for (name, held) in &mut self.on {
                if let (Some(a), Some(b)) = (was.get(name), is.get(name))
                    && !a.body.same_shape(&b.body)
                {
                    held.iter_mut().for_each(|h| h.frame = None);
                }
            }
        }
        let mut pieces: BTreeMap<&str, Vec<Changed<'a>>> = BTreeMap::new();
        // The bodies that have faces of holes they had not before, new ones and those that were
        // there: a copy, a body that took up another that stays, one joined to its own copies.
        let mut grown: Vec<Changed<'a>> = Vec::new();
        for body in now.bodies.iter().filter(|b| !was.contains_key(b.name.as_str())) {
            let made = Changed { body, had: Faces::new(), has: faces_of(body) };
            // Off a body that says so, or that changed while this one has faces where it had them.
            let from = |b: &&'a ModelBody| {
                let (Some(held), Some(now)) = (self.on.get(b.name.as_str()), is.get(b.name.as_str())) else { return false };
                let mut solids = held.iter().map(|h| h.of).filter(|of| made.has.contains_key(of));
                !b.body.same_shape(&now.body) && solids.next().is_some_and(|of| between(of, b, &made, &made.gained(of)).is_some())
            };
            let named = body.split_from.as_deref().filter(|from| self.on.contains_key(from));
            match named.or_else(|| before.bodies.iter().find(from).map(|b| b.name.as_str())) {
                Some(from) => pieces.entry(from).or_default().push(made),
                None => grown.push(made),
            }
        }
        grown.retain(|made| made.has.iter().any(|(of, faces)| faces.keys().any(|face| self.faces.contains(&(*of, *face)))));
        for body in &now.bodies {
            if let Some(a) = was.get(body.name.as_str()).filter(|a| !a.body.same_shape(&body.body) && self.gains(a, body)) {
                grown.push(Changed { body, had: faces_of(a), has: faces_of(body) });
            }
        }
        let holders = if grown.is_empty() { Vec::new() } else { self.holders(before, &is, &grown) };
        for (from, pieces) in pieces {
            if let Some(whole) = was.get(from) {
                self.split(whole, is.get(from).copied(), pieces);
            }
        }
        let mut gone: Vec<&str> = self.on.keys().copied().filter(|name| !is.contains_key(name)).collect();
        gone.sort_unstable();
        if !gone.is_empty() {
            let before = |b: &ModelBody| was.get(b.name.as_str()).copied();
            let changed = now.bodies.iter().filter(|b| before(b).is_none_or(|a| !a.body.same_shape(&b.body)));
            let changed: Vec<Changed> =
                changed.map(|body| Changed { body, had: before(body).map(faces_of).unwrap_or_default(), has: faces_of(body) }).collect();
            for name in gone {
                let held = self.take(name);
                if let Some(from) = was.get(name) {
                    self.joined(from, held, &changed);
                }
            }
        }
        for to in grown {
            self.grown(&to, &holders);
        }
    }

    /// Whether `b` has more faces of the files' holes than `a`, some face more often.
    fn gains(&self, a: &ModelBody, b: &ModelBody) -> bool {
        let mut more: HashMap<(Solid, u64), i64> = HashMap::new();
        for (body, one) in [(a, -1), (b, 1)] {
            for (of, face, _) in imported(body).filter(|(of, face, _)| self.faces.contains(&(*of, *face))) {
                *more.entry((of, face)).or_default() += one;
            }
        }
        more.values().any(|n| *n > 0)
    }

    /// The bodies of `before` still in `is` with holes of the solids `grown` have faces of.
    fn holders(&self, before: &'a ModelState, is: &HashMap<&str, &ModelBody>, grown: &[Changed]) -> Vec<Holder<'a>> {
        let solids: HashSet<Solid> = grown.iter().flat_map(|to| to.has.keys().copied()).collect();
        let holder = |body: &'a ModelBody| {
            let held: Vec<Held<'a>> = self.on.get(body.name.as_str())?.iter().filter(|held| solids.contains(&held.of)).cloned().collect();
            (!held.is_empty()).then(|| Holder { body, had: faces_of(body), held, region: body.body.exact_bounds().ok(), boxes: OnceCell::new() })
        };
        before.bodies.iter().filter(|b| is.contains_key(b.name.as_str())).filter_map(holder).collect()
    }

    /// `whole` is now what `stays` of it and `pieces`: each has the holes it has faces of, and one
    /// that none has a face of stays with the first.
    fn split(&mut self, whole: &ModelBody, stays: Option<&'a ModelBody>, pieces: Vec<Changed<'a>>) {
        let held = self.take(&whole.name);
        let stays = stays.map(|body| Changed { body, had: Faces::new(), has: faces_of(body) });
        let pieces: Vec<Changed<'a>> = stays.into_iter().chain(pieces).collect();
        // A piece that says what it is off is in the frame of that body.
        let same_frame = |piece: &ModelBody| piece.name == whole.name || piece.split_from.as_ref() == Some(&whole.name);
        let mut frames: HashMap<(usize, Solid), Option<Mat>> = HashMap::new();
        for same in same_hole(&held) {
            let shares: Vec<Option<Vec<Vec<usize>>>> = pieces.iter().map(|piece| shares(piece.body, &piece.has, &same)).collect();
            // One that no piece is known to have is on the first whose copies are not told apart.
            let mut crowded: Vec<usize> = (0..pieces.len()).filter(|n| shares.get(*n).is_some_and(Option::is_none)).collect();
            let rest = crowded.first().copied().unwrap_or(0);
            let one = same.first().cloned();
            let shares: Vec<Vec<Vec<usize>>> = shares.into_iter().map(Option::unwrap_or_default).collect();
            // Those whose place is not known are alike: as many as the pieces show are there.
            let placed: Vec<bool> = same.iter().map(|held| held.axis(whole).is_some()).collect();
            let shown = shares.iter().flat_map(|share| share.iter().zip(&placed)).filter(|(faces, placed)| !faces.is_empty() && !**placed).count();
            let all_shown = shown >= placed.iter().filter(|placed| !**placed).count();
            for (i, held) in same.into_iter().enumerate() {
                let has = |share: &Vec<Vec<usize>>| share.get(i).is_some_and(|faces| !faces.is_empty());
                let nowhere = !shares.iter().any(has) && (placed.get(i) == Some(&true) || !all_shown);
                for (n, (piece, share)) in pieces.iter().zip(&shares).enumerate() {
                    if has(share) || (nowhere && n == rest) {
                        let frame = frames.entry((n, held.of)).or_insert_with(|| match same_frame(piece.body) {
                            true => Some(IDENTITY),
                            false => between(held.of, whole, piece, &piece.gained(held.of)),
                        });
                        self.give(&piece.body.name, held.on_another(frame.as_ref()));
                        crowded.retain(|m| *m != n);
                    }
                }
            }
            // Each of the others has it too, how often is not known.
            for piece in crowded.into_iter().filter_map(|n| pieces.get(n)) {
                if let Some(held) = &one {
                    self.give(&piece.body.name, Held { uncounted: true, ..held.on_another(None) });
                }
            }
        }
    }

    /// The body `from` is no longer there: its holes are the one's of `changed` that took up its
    /// faces, if one did.
    fn joined(&mut self, from: &ModelBody, held: Vec<Held<'a>>, changed: &[Changed<'a>]) {
        let mut takers: HashMap<Solid, Option<(&'a ModelBody, Option<Mat>)>> = HashMap::new();
        for held in held {
            let taker = takers.entry(held.of).or_insert_with(|| {
                let (to, gained) = changed.iter().map(|to| (to, to.gained(held.of))).find(|(_, gained)| !gained.is_empty())?;
                Some((to.body, between(held.of, from, to, &gained)))
            });
            if let Some((to, between)) = taker {
                self.give(&to.name, held.on_another(between.as_ref()));
            }
        }
    }

    /// `to` has faces of holes it had not before. Those that are where one of `holders` has them
    /// are that one's holes, at their place. Any others are copies a feature made, with no place:
    /// one for each further axis they are about. Copies in line with a hole are not told from its
    /// own wall in parts, and stay with it.
    fn grown(&mut self, to: &Changed<'a>, holders: &[Holder<'a>]) {
        let name = to.body.name.as_str();
        let own = holders.iter().find(|holder| holder.body.name == name);
        let (region, boxes) = (to.body.body.exact_bounds().ok(), OnceCell::new());
        let mut solids: Vec<Solid> = to.has.keys().copied().filter(|of| self.solids.contains_key(of)).collect();
        solids.sort_unstable();
        for of in solids {
            let Some(entry) = self.solids.get(&of).copied() else { continue };
            let gained = to.gained(of);
            let here = |hole: &StatedHole| hole.faces.iter().any(|face| gained.binary_search(face).is_ok());
            if !entry.holes.iter().any(here) {
                continue;
            }
            let had = by_hole(own.map_or(&[], |own| &own.held), of);
            let mut has = by_hole(self.on.get(name).map_or(&[], Vec::as_slice), of);
            let near = |holder: &&Holder| {
                let beside = || holder.region.zip(region).is_some_and(|(a, b)| a.may_penetrate(&b, -ON_AXIS_MM));
                holder.body.name != name && holder.had.contains_key(&of) && beside()
            };
            for holder in holders.iter().filter(near).take(MAX_HOLDERS) {
                let Some(between) = between(of, holder.body, to, &gained) else { continue };
                for held in holder.held.iter().filter(|held| held.of == of && here(held.hole) && holder.shows(held, to, &boxes)) {
                    let held = held.on_another(Some(&between));
                    let known = has.entry(held.hole.id).or_default();
                    if held.axis(to.body).is_some() && !known.iter().any(|known| known.is_at(&held, to.body)) {
                        known.push(held.clone());
                        self.give(name, held);
                    }
                }
            }
            for hole in entry.holes.iter().filter(|hole| here(hole)) {
                let now = has.get(&hole.id).map_or(&[][..], Vec::as_slice);
                let was = had.get(&hole.id).map_or(&[][..], Vec::as_slice);
                let before = own.map_or(Some(0), |own| unheld(own.body, &own.had, hole, of, was));
                let more = unheld(to.body, &to.has, hole, of, now).zip(before).map(|(now, before)| now - before);
                let uncounted = more.is_none();
                // One with no axis to count by is there once.
                let more = more.unwrap_or(0).max(isize::from(now.is_empty()));
                for _ in 0..more {
                    self.give(name, Held { of, hole, frame: None, uncounted });
                }
                if uncounted {
                    let held = self.on.get_mut(name).into_iter().flatten();
                    held.filter(|held| held.of == of && held.hole.id == hole.id).for_each(|held| held.uncounted = true);
                }
            }
        }
    }
}

impl Holder<'_> {
    /// Whether a wall of `held` is on `to` where it is on this body, or `held` has no wall to
    /// compare. `boxes`: those of the faces of `to`, read once.
    fn shows(&self, held: &Held, to: &Changed, boxes: &OnceCell<Option<Vec<Aabb3>>>) -> bool {
        let walls = |body: &ModelBody, faces: &Faces| -> Vec<(usize, Axis)> {
            let of = faces.get(&held.of);
            let own = held.hole.faces.iter().filter_map(|face| of?.get(face)).flatten();
            own.take(MAX_SHARED_FACES).filter_map(|face| Some((*face, axis_of(body, *face)?))).collect()
        };
        let own = walls(self.body, &self.had);
        if own.is_empty() {
            return true;
        }
        let (Some(a), Some(b)) = (self.boxes.get_or_init(|| self.body.body.face_boxes()), boxes.get_or_init(|| to.body.body.face_boxes())) else {
            return false;
        };
        let there = walls(to.body, &to.has);
        own.iter().any(|(i, axis)| {
            let same = |(j, other): &(usize, Axis)| {
                is_one_axis(*axis, *other) && a.get(*i).zip(b.get(*j)).is_some_and(|(a, b)| a.may_penetrate(b, ON_AXIS_MM))
            };
            there.iter().any(same)
        })
    }
}

/// The holes of the solid `of` among `held`, by the file's number of the hole.
fn by_hole<'a>(held: &[Held<'a>], of: Solid) -> HashMap<u64, Vec<Held<'a>>> {
    let mut out: HashMap<u64, Vec<Held<'a>>> = HashMap::new();
    for held in held.iter().filter(|held| held.of == of) {
        out.entry(held.hole.id).or_default().push(held.clone());
    }
    out
}

/// How many more axes the walls of `hole`, of the solid `of`, are about on `body` than `held` has
/// of it: an axis counts where none of them is known to be on it, and each held without a place
/// takes one. `None` where it has more than [`MAX_SHARED_FACES`] of the hole's faces.
fn unheld(body: &ModelBody, faces: &Faces, hole: &StatedHole, of: Solid, held: &[Held]) -> Option<isize> {
    let Some(found) = faces.get(&of) else { return Some(0) };
    let walls: Vec<usize> = hole.faces.iter().filter_map(|face| found.get(face)).flatten().copied().collect();
    if walls.len() > MAX_SHARED_FACES {
        return None;
    }
    let (mut axes, mut known, mut taken): (Vec<Axis>, Vec<Axis>, isize) = (Vec::new(), Vec::new(), 0);
    for held in held {
        match held.axis(body) {
            Some(axis) => known.push(axis),
            None => taken += 1,
        }
    }
    for axis in walls.into_iter().filter_map(|face| axis_of(body, face)) {
        if !axes.iter().chain(&known).any(|other| is_one_axis(*other, axis)) {
            axes.push(axis);
        }
    }
    Some(axes.len() as isize - taken)
}

/// The faces `body` has of imported solids: the solid, the file's face and the body's.
fn imported(body: &ModelBody) -> impl Iterator<Item = (Solid, u64, usize)> {
    body.body.face_sources().unwrap_or_default().iter().enumerate().filter_map(|(i, source)| match source {
        Some(FaceSource::Imported { item, face, producer: Some(import), .. }) => Some(((*import, *item), *face, i)),
        _ => None,
    })
}

/// The faces `body` has of imported solids.
fn faces_of(body: &ModelBody) -> Faces {
    let mut faces = Faces::new();
    for (of, face, i) in imported(body) {
        faces.entry(of).or_default().entry(face).or_default().push(i);
    }
    faces
}

/// From the frame of `from` to that of `to`, which `gained` faces of the solid `of` it had: `None`
/// where they are not in the same place on both. A part joined to its copies has a face as often as
/// they do, and a piece cut off it may have only the later ones: all of the piece's are then where
/// `from` has one.
fn between(of: Solid, from: &ModelBody, to: &Changed, gained: &[u64]) -> Option<Mat> {
    let region = from.body.exact_bounds().ok()?;
    let had = faces_of(from);
    let surfaces = |body: &ModelBody, faces: &Faces, face: u64, most: usize| -> Vec<FaceSurface> {
        let faces = faces.get(&of).and_then(|f| f.get(&face)).into_iter().flatten();
        faces.take(most).filter_map(|f| solidcraft_kernel::face_surface(&body.body, *f)).collect()
    };
    let same = |a: &FaceSurface, b: &FaceSurface| solidcraft_kernel::same_surface(a, b, ON_AXIS_MM, &region);
    // Each looked for from the last one's place on, as a piece mostly keeps the order of its faces.
    // More than copies are told apart among are not compared.
    let most = MAX_SHARED_FACES + 1;
    let all_on = |there: &[FaceSurface], own: &[FaceSurface]| {
        let mut at = 0;
        let mut found = |b: &FaceSurface| {
            let (before, after) = own.split_at(at.min(own.len()));
            let next = after.iter().chain(before).position(|a| same(a, b));
            next.map(|n| at = (at + n + 1) % own.len().max(1)).is_some()
        };
        (1..most).contains(&there.len()) && own.len() < most && there.iter().all(&mut found)
    };
    let mut compared = 0;
    for face in gained {
        let Some(first) = surfaces(from, &had, *face, 1).pop() else { continue };
        let there = surfaces(to.body, &to.has, *face, MAX_COMPARED);
        if !there.iter().any(|b| same(&first, b)) && !all_on(&surfaces(to.body, &to.has, *face, most), &surfaces(from, &had, *face, most)) {
            return None;
        }
        compared += 1;
        if compared == MAX_COMPARED {
            break;
        }
    }
    let into = affine::inverse(&to.body.support_frame()).ok().filter(|_| compared > 0)?;
    affine::then(&from.support_frame(), &into).ok()
}

/// `held` by hole: a part the file repeats, joined to one body, has each of its holes there as
/// often.
fn same_hole<'a>(held: &[Held<'a>]) -> Vec<Vec<Held<'a>>> {
    let mut at: HashMap<(Solid, u64), usize> = HashMap::new();
    let mut out: Vec<Vec<Held<'a>>> = Vec::new();
    for held in held {
        let i = *at.entry((held.of, held.hole.id)).or_insert(out.len());
        match out.get_mut(i) {
            Some(same) => same.push(held.clone()),
            None => out.push(vec![held.clone()]),
        }
    }
    out
}

/// The faces on `body` of each of `same`, one hole of the file as often as the body has it. The
/// faces about one axis belong together, with the flat ones that lead from them (a floor, the
/// flats of a wall): they are the hole's that is there, else the next one's whose place is not
/// known. `None` for copies with more than [`MAX_SHARED_FACES`] together.
fn shares(body: &ModelBody, faces: &Faces, same: &[Held]) -> Option<Vec<Vec<usize>>> {
    let of = same.first().and_then(|held| Some((held.hole, faces.get(&held.of)?)));
    let mut all: Vec<usize> = of.into_iter().flat_map(|(hole, found)| hole.faces.iter().filter_map(|f| found.get(f)).flatten().copied()).collect();
    all.sort_unstable();
    all.dedup();
    let mut out: Vec<Vec<usize>> = same.iter().map(|_| Vec::new()).collect();
    if same.len() < 2 {
        if let Some(first) = out.first_mut() {
            *first = all;
        }
        return Some(out);
    }
    if all.len() > MAX_SHARED_FACES {
        return None;
    }
    let mut about: Vec<(Option<Axis>, Vec<usize>)> = Vec::new();
    let mut rest = BTreeSet::new();
    for face in all {
        let Some(axis) = axis_of(body, face) else {
            rest.insert(face);
            continue;
        };
        match about.iter_mut().find(|(a, _)| a.is_some_and(|a| is_one_axis(a, axis))) {
            Some((_, faces)) => faces.push(face),
            None => about.push((Some(axis), vec![face])),
        }
    }
    // Of the others, a group takes those beside it, then those beside these.
    let spread = |faces: &mut Vec<usize>, rest: &mut BTreeSet<usize>| {
        let mut next = 0;
        while let Some(face) = faces.get(next).copied().filter(|_| !rest.is_empty()) {
            faces.extend(solidcraft_kernel::face_neighbours(&body.body, face).into_iter().filter(|f| rest.remove(f)));
            next += 1;
        }
    };
    for (_, faces) in &mut about {
        spread(faces, &mut rest);
    }
    while let Some(face) = rest.pop_first() {
        let mut faces = vec![face];
        spread(&mut faces, &mut rest);
        about.push((None, faces));
    }
    // Two that are in line have the walls about their axis both.
    let mut given = vec![false; about.len()];
    let mut open = Vec::new();
    for (i, (held, faces)) in same.iter().zip(&mut out).enumerate() {
        let Some(stated) = held.axis(body) else {
            open.push(i);
            continue;
        };
        let there = about.iter().zip(&mut given).find(|((a, _), _)| a.is_some_and(|a| is_one_axis(a, stated)));
        if let Some(((_, found), given)) = there {
            faces.clone_from(found);
            faces.sort_unstable();
            *given = true;
        }
    }
    let mut open = open.into_iter();
    for (_, left) in about.into_iter().zip(given).filter_map(|(about, given)| (!given).then_some(about)) {
        if let Some(faces) = out.get_mut(open.next().unwrap_or(0)) {
            faces.extend(left);
            faces.sort_unstable();
        }
    }
    Some(out)
}

fn is_one_axis(a: Axis, b: Axis) -> bool {
    affine::is_one_line(a, b, ON_AXIS_MM, PARALLEL)
}

/// The axis of face `face`, a cylinder or a cone.
fn axis_of(body: &ModelBody, face: usize) -> Option<Axis> {
    let (on, axis) = match solidcraft_kernel::face_surface(&body.body, face)? {
        FaceSurface::Cylinder { origin, axis, .. } => (origin, axis),
        FaceSurface::Cone { apex, axis, .. } => (apex, axis),
        _ => return None,
    };
    Some((on.into(), axis.vec().into()))
}

/// The axis and the diameter of face `face`, a cylinder.
fn wall(body: &ModelBody, face: usize) -> Option<(Axis, f64)> {
    match solidcraft_kernel::face_surface(&body.body, face)? {
        FaceSurface::Cylinder { origin, axis, radius } => Some(((origin.into(), axis.vec().into()), 2.0 * radius)),
        _ => None,
    }
}

/// `held` on `body`, whose faces of it are `faces`; `None` where they are not told from its copies'.
fn on_body(body: &ModelBody, held: &Held, faces: Option<Vec<usize>>) -> FileHole {
    let hole = held.hole;
    let mut findings: Vec<StatedFinding> = hole.findings.iter().map(|f| finding(f.kind, f.detail.clone())).collect();
    let said = |kind| hole.findings.iter().any(|f| f.kind == kind);
    let (untold, faces) = (faces.is_none(), faces.unwrap_or_default());
    if untold {
        findings.push(finding(
            HoleFindingKind::NotRead,
            format!(
                "it and its copies have, or had, over {MAX_SHARED_FACES} faces on one body: which are its own, and how many copies there are, is not worked out"
            ),
        ));
    } else if faces.is_empty() && !hole.faces.is_empty() {
        findings.push(finding(
            HoleFindingKind::FaceGone,
            "none of the faces the file gives it is on the body: an edit cut the hole away or made its faces anew".into(),
        ));
    }
    let walls: Vec<(Axis, f64)> = faces.iter().filter_map(|face| wall(body, *face)).collect();
    // What the file has wrong itself, the reader has said.
    if !said(HoleFindingKind::DiameterDiffers) && !said(HoleFindingKind::ScaledPart) && hole.diameters().next().is_some() {
        let changed = walls.iter().find(|(_, d)| !hole.diameters().any(|s| s.allows(*d)));
        if let Some((_, d)) = changed {
            let detail = format!("its cylinder on the body is {} mm wide, which the file states nowhere", round(*d));
            findings.push(finding(HoleFindingKind::DiameterDiffers, detail));
        }
    }
    let mut place = held.axis(body);
    if let Some(stated) = place
        && !walls.is_empty()
        && !walls.iter().any(|(axis, _)| is_one_axis(*axis, stated))
    {
        let [x, y, z] = stated.0.map(round);
        let detail = format!("none of its cylinders on the body is on the axis the file states, through ({x}, {y}, {z})");
        findings.push(finding(HoleFindingKind::PositionDiffers, detail));
        place = None;
    } else if place.is_none() && hole.placement.is_some() {
        let detail = "the design scaled the body, or copied it or joined it to another: where the hole is on it now is not worked out";
        findings.push(finding(HoleFindingKind::PositionDiffers, detail.into()));
    }
    let (diameter, diameter_tolerance) = length(hole.diameter.as_ref());
    let (depth, depth_tolerance) = length(hole.depth.as_ref());
    FileHole {
        id: hole.id,
        name: hole.name.clone(),
        kind: word(&hole.kind),
        record: hole.record.clone(),
        center: place.map(|(point, _)| point.map(round)),
        axis: place.map(|(_, axis)| axis.map(round)),
        diameter,
        diameter_tolerance,
        depth,
        depth_tolerance,
        through: hole.through,
        bottom: hole.bottom.as_ref().map(bottom),
        steps: hole.steps.iter().map(step).collect(),
        cone: hole.cone.as_ref().map(cone),
        taper: hole.taper.as_ref().map(taper),
        faces,
        findings,
    }
}

fn step(s: &HoleStep) -> StatedStep {
    let (diameter, diameter_tolerance) = length(s.diameter.as_ref());
    let (depth, depth_tolerance) = length(s.depth.as_ref());
    let (spotface_radius, spotface_radius_tolerance) = length(s.spotface_radius.as_ref());
    StatedStep { diameter, diameter_tolerance, depth, depth_tolerance, spotface_radius, spotface_radius_tolerance }
}

fn cone(c: &HoleCone) -> StatedCone {
    let (diameter, diameter_tolerance) = length(c.diameter.as_ref());
    let (angle_deg, angle_tolerance) = stated(c.angle.as_ref(), degrees);
    let (depth, depth_tolerance) = length(c.depth.as_ref());
    StatedCone { diameter, diameter_tolerance, angle_deg, angle_tolerance, depth, depth_tolerance, taper: c.taper.as_ref().map(taper) }
}

fn taper(t: &HoleTaper) -> StatedTaper {
    StatedTaper { angle_deg: t.angle.map(degrees), final_diameter: t.final_diameter.map(round) }
}

fn bottom(b: &HoleBottom) -> StatedBottom {
    StatedBottom {
        kind: word(&b.kind),
        radius: b.radius.map(round),
        final_diameter: b.final_diameter.map(round),
        taper_angle_deg: b.taper_angle.map(degrees),
        tip_angle_deg: b.tip_angle.map(degrees),
        tip_radius: b.tip_radius.map(round),
    }
}

fn length(size: Option<&HoleSize>) -> (Option<f64>, Option<StatedTolerance>) {
    stated(size, round)
}

/// A size and its tolerance, each value as `shown` gives it.
fn stated(size: Option<&HoleSize>, shown: fn(f64) -> f64) -> (Option<f64>, Option<StatedTolerance>) {
    let tolerance = size.and_then(|s| s.tolerance.as_ref()).map(|t| match t {
        HoleTolerance::Deviations { lower, upper } => {
            StatedTolerance { lower: Some(shown(*lower)), upper: Some(shown(*upper)), fit: None, fit_source: None }
        }
        HoleTolerance::Fit { form, grade, source, .. } => StatedTolerance {
            lower: None,
            upper: None,
            fit: Some(format!("{form}{grade}")),
            fit_source: Some(source.clone()).filter(|s| !s.trim().is_empty()),
        },
    });
    (size.map(|s| shown(s.value)), tolerance)
}

fn finding(kind: HoleFindingKind, detail: String) -> StatedFinding {
    StatedFinding { kind: word(&kind), detail }
}

/// The word a kind is saved as.
fn word(kind: &impl serde::Serialize) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn round(x: f64) -> f64 {
    super::holes::round(x)
}

fn degrees(radians: f64) -> f64 {
    round(radians.to_degrees())
}
