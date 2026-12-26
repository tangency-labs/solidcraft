//! The holes an imported STEP file describes (`ImportHoles` of kernel-api, kept in the import's
//! report), found again on the bodies the design has now: the `file_holes` of an import's reply and
//! of `inspect.holes`. The sizes are the file's own words; what the design did to the body since
//! is only said, never worked into them.

use std::collections::{BTreeMap, HashMap};

use solidcraft_doc::{Feature, FeatureKind, FeatureResult, IDENTITY, Mat, ModelBody, ModelState};
use solidcraft_kernel::api::import::BodyHoles;
use solidcraft_kernel::api::record::step::holes::{HoleBottom, HoleCone, HoleFindingKind, HoleSize, HoleStep, HoleTaper, HoleTolerance, StatedHole};
use solidcraft_kernel::{FaceSource, FaceSurface, affine};

use crate::Session;
use crate::schema::holes::{BodyFileHoles, FileHole, FileHoles, StatedBottom, StatedCone, StatedFinding, StatedStep, StatedTaper, StatedTolerance};

/// Most holes one reply lists, and most the bodies of a design have together.
const MAX_HOLES: usize = 200_000;
/// Most faces compared to tell whether a body's faces stayed where they were.
const MAX_COMPARED: usize = 32;
/// Most faces given out among the holes of a file's repeated part, joined to one body.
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
    let mut followed = Followed { solids: HashMap::new(), on: HashMap::new(), held: 0, cut: false };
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
            if let Some(body) = names.get(&entry.index) {
                entry.holes.iter().for_each(|hole| followed.give(body, Held { of, hole, frame: Some(IDENTITY) }));
            }
        }
    }
    if followed.cut {
        out.not_read.push(format!("the bodies of the design have over {MAX_HOLES} holes of files: the rest are left out"));
    }
    let mut listed = 0;
    for body in bodies {
        let Some(held) = followed.on.get(body.definition_name()) else { continue };
        let faces = faces_of(body);
        let mut holes = Vec::new();
        for same in same_hole(held) {
            let shares = shares(body, &faces, &same);
            holes.extend(same.iter().zip(shares).map(|(held, faces)| on_body(body, held, faces)));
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
    out.says_something().then_some(out)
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
        let same_names = before.bodies.len() == now.bodies.len() && before.bodies.iter().zip(&now.bodies).all(|(a, b)| a.name == b.name);
        if same_names && !scales {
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
        let mut copies: Vec<Changed<'a>> = Vec::new();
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
                None => copies.push(made),
            }
        }
        copies.retain(|copy| copy.has.keys().any(|solid| self.solids.contains_key(solid)));
        // Who had the holes a copy has too.
        let had = if copies.is_empty() { HashMap::new() } else { self.on.clone() };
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
        for copy in copies {
            if !self.on.contains_key(copy.body.name.as_str()) {
                self.copied(&copy, before, &had);
            }
        }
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
            let shares: Vec<Vec<Vec<usize>>> = pieces.iter().map(|piece| shares(piece.body, &piece.has, &same)).collect();
            for (i, held) in same.into_iter().enumerate() {
                let has = |share: &Vec<Vec<usize>>| share.get(i).is_some_and(|faces| !faces.is_empty());
                let nowhere = !shares.iter().any(has);
                for (n, (piece, share)) in pieces.iter().zip(&shares).enumerate() {
                    if has(share) || (nowhere && n == 0) {
                        let frame = frames.entry((n, held.of)).or_insert_with(|| match same_frame(piece.body) {
                            true => Some(IDENTITY),
                            false => between(held.of, whole, piece, &piece.gained(held.of)),
                        });
                        self.give(&piece.body.name, held.on_another(frame.as_ref()));
                    }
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

    /// `copy` is a new body with faces of imported solids: it has the holes those are of.
    fn copied(&mut self, copy: &Changed<'a>, before: &'a ModelState, had: &HashMap<&'a str, Vec<Held<'a>>>) {
        let mut solids: Vec<Solid> = copy.has.keys().copied().filter(|solid| self.solids.contains_key(solid)).collect();
        solids.sort_unstable();
        for of in solids {
            let gained = copy.gained(of);
            let here = |hole: &StatedHole| hole.faces.iter().any(|face| gained.binary_search(face).is_ok());
            let holders = before.bodies.iter().filter_map(|b| Some((b, had.get(b.name.as_str())?)));
            match holders.into_iter().find(|(_, held)| held.iter().any(|h| h.of == of)) {
                Some((from, held)) => {
                    let between = between(of, from, copy, &gained);
                    for held in held.iter().filter(|h| h.of == of && here(h.hole)) {
                        self.give(&copy.body.name, held.on_another(between.as_ref()));
                    }
                }
                None => {
                    let Some(entry) = self.solids.get(&of).copied() else { continue };
                    entry.holes.iter().filter(|h| here(h)).for_each(|hole| self.give(&copy.body.name, Held { of, hole, frame: None }));
                }
            }
        }
    }
}

/// The faces `body` has of imported solids.
fn faces_of(body: &ModelBody) -> Faces {
    let mut faces = Faces::new();
    for (i, source) in body.body.face_sources().unwrap_or_default().iter().enumerate() {
        if let Some(FaceSource::Imported { item, face, producer: Some(import), .. }) = source {
            faces.entry((*import, *item)).or_default().entry(*face).or_default().push(i);
        }
    }
    faces
}

/// From the frame of `from` to that of `to`, which `gained` faces of the solid `of` it had: `None`
/// where they are not in the same place on both.
fn between(of: Solid, from: &ModelBody, to: &Changed, gained: &[u64]) -> Option<Mat> {
    let region = from.body.exact_bounds().ok()?;
    let had = faces_of(from);
    let surfaces = |body: &ModelBody, faces: &Faces, face: u64| -> Vec<FaceSurface> {
        let faces = faces.get(&of).and_then(|f| f.get(&face)).into_iter().flatten();
        faces.take(MAX_COMPARED).filter_map(|f| solidcraft_kernel::face_surface(&body.body, *f)).collect()
    };
    let mut compared = 0;
    for face in gained {
        let Some(a) = surfaces(from, &had, *face).into_iter().next() else { continue };
        if !surfaces(to.body, &to.has, *face).iter().any(|b| solidcraft_kernel::same_surface(&a, b, ON_AXIS_MM, &region)) {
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
/// faces about one axis belong together: they are the hole's that is there, else the next one's
/// whose place is not known.
fn shares(body: &ModelBody, faces: &Faces, same: &[Held]) -> Vec<Vec<usize>> {
    let of = same.first().and_then(|held| Some((held.hole, faces.get(&held.of)?)));
    let mut all: Vec<usize> = of.into_iter().flat_map(|(hole, found)| hole.faces.iter().filter_map(|f| found.get(f)).flatten().copied()).collect();
    all.sort_unstable();
    all.dedup();
    let mut out: Vec<Vec<usize>> = same.iter().map(|_| Vec::new()).collect();
    if same.len() < 2 || all.len() > MAX_SHARED_FACES {
        if let Some(first) = out.first_mut() {
            *first = all;
        }
        return out;
    }
    let mut about: Vec<(Option<Axis>, Vec<usize>)> = Vec::new();
    let mut rest = Vec::new();
    for face in all {
        let Some((axis, _)) = wall(body, face) else {
            rest.push(face);
            continue;
        };
        match about.iter_mut().find(|(a, _)| a.is_some_and(|a| affine::is_one_line(a, axis, ON_AXIS_MM, PARALLEL))) {
            Some((_, faces)) => faces.push(face),
            None => about.push((Some(axis), vec![face])),
        }
    }
    for face in rest {
        let beside = solidcraft_kernel::face_neighbours(&body.body, face);
        match about.iter_mut().find(|(_, faces)| faces.iter().any(|f| beside.contains(f))) {
            Some((_, faces)) => faces.push(face),
            None => about.push((None, vec![face])),
        }
    }
    // Two that are in line have the walls about their axis both.
    let mut given = vec![false; about.len()];
    let mut open = Vec::new();
    for (i, (held, faces)) in same.iter().zip(&mut out).enumerate() {
        let Some(stated) = held.axis(body) else {
            open.push(i);
            continue;
        };
        let there = about.iter().zip(&mut given).find(|((a, _), _)| a.is_some_and(|a| affine::is_one_line(a, stated, ON_AXIS_MM, PARALLEL)));
        if let Some(((_, found), given)) = there {
            faces.clone_from(found);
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
    out
}

/// The axis and the diameter of face `face`, a cylinder.
fn wall(body: &ModelBody, face: usize) -> Option<(Axis, f64)> {
    match solidcraft_kernel::face_surface(&body.body, face)? {
        FaceSurface::Cylinder { origin, axis, radius } => {
            let axis = axis.vec();
            Some((([origin.x, origin.y, origin.z], [axis.x, axis.y, axis.z]), 2.0 * radius))
        }
        _ => None,
    }
}

/// `held` on `body`, whose faces of it are `faces`.
fn on_body(body: &ModelBody, held: &Held, faces: Vec<usize>) -> FileHole {
    let hole = held.hole;
    let mut findings: Vec<StatedFinding> = hole.findings.iter().map(|f| finding(f.kind, f.detail.clone())).collect();
    let said = |kind| hole.findings.iter().any(|f| f.kind == kind);
    if faces.is_empty() && !hole.faces.is_empty() {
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
        && !walls.iter().any(|(axis, _)| affine::is_one_line(*axis, stated, ON_AXIS_MM, PARALLEL))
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
