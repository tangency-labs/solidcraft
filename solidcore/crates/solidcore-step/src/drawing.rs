//! The annotations a STEP file draws, read from the public EXPRESS definitions (ISO 10303-42, -46
//! and -101) and the CAx-IF recommended practice for PMI 4.1, §§7 to 9.
//!
//! One annotation is a `DRAUGHTING_CALLOUT` with what it holds, or an annotation occurrence no
//! callout holds. Its geometry is a set of triangles, lines and circles, whose sets may lie in sets
//! and be placed (`REPOSITIONED_TESSELLATED_ITEM`), each placement applied once. The length unit is
//! that of the draughting model it is in: the one for the whole part before a saved view's.
//!
//! This reads what a drawing is, where it lies and what it is linked to. No value is read from
//! its lines. Input is hostile: counts, nesting, text and the work done are capped, and a drawing
//! that breaks a cap or an index is named in [`Drawings::not_read`] while the rest is read.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use solidcore::math::det;
use solidcore_record::step::drawing::{DataKind, Drawing, DrawingData, Drawings, Drawn, DrawnLines};
use solidcore_record::step::model::Frame;

use crate::geom::{Curve, P3, Placement, add, dot, scale, sub};
use crate::p21::{self, Entity, Exchange, Param};
use crate::read::{R, Reader, Units};
use crate::tessellated::{self, Mark};
use crate::units;

mod parts;

use parts::Parts;

/// Most drawings read from one file.
const MAX_DRAWINGS: usize = 10_000;
/// Most points in the drawings of one file: about twelve times the largest public test file's.
const MAX_POINTS: usize = 1_000_000;
/// Most triangles in the drawings of one file.
const MAX_TRIANGLES: usize = 2_000_000;
/// Most straight pieces of line in the drawings of one file, a circle counted as
/// [`CIRCLE_PIECES`].
const MAX_PIECES: usize = 2_000_000;
/// The straight pieces a full circle or ellipse is shown with.
const CIRCLE_PIECES: u32 = 64;
/// Deepest nesting of sets in one drawing.
const MAX_DEPTH: usize = 32;
/// Longest name kept, in characters.
const MAX_TEXT: usize = 1_000;
/// The work one file's drawings may cost, in list entries looked at. Drawings may share what they
/// hold, so the file's size does not bound the work.
const MAX_STEPS: usize = 20_000_000;
/// What one item of a set costs, or one pair a record links, and one view or one face of a drawing.
const ITEM_STEPS: usize = 8;
const LINK_STEPS: usize = 20;
/// Most lines of [`Drawings::not_read`].
const MAX_LINES: usize = 1_000;

/// The occurrence that draws with triangles and tessellated lines.
const TESSELLATED: &str = "TESSELLATED_ANNOTATION_OCCURRENCE";
/// The occurrences an annotation is drawn or placed with.
const OCCURRENCES: [&str; 10] = [
    TESSELLATED,
    "ANNOTATION_CURVE_OCCURRENCE",
    "ANNOTATION_FILL_AREA_OCCURRENCE",
    "ANNOTATION_OCCURRENCE",
    "ANNOTATION_PLACEHOLDER_OCCURRENCE",
    "ANNOTATION_PLACEHOLDER_OCCURRENCE_WITH_LEADER_LINE",
    "ANNOTATION_POINT_OCCURRENCE",
    "ANNOTATION_SYMBOL_OCCURRENCE",
    "ANNOTATION_TEXT_OCCURRENCE",
    "LEADER_CURVE",
];

/// Whether an item is a drawing of triangles and tessellated lines.
pub fn is_tessellated(e: &Entity) -> bool {
    e.has(TESSELLATED)
}

fn is_occurrence(e: &Entity) -> bool {
    e.records.iter().any(|r| OCCURRENCES.contains(&r.name.as_str()))
}

fn is_placeholder(e: &Entity) -> bool {
    e.records.iter().any(|r| r.name.starts_with("ANNOTATION_PLACEHOLDER_OCCURRENCE"))
}

/// The attributes entity type `owner` declares: its record in a complex instance, and in a simple
/// one what follows the `inherited` attributes of its supertypes.
fn own<'a>(e: &'a Entity, owner: &str, inherited: usize) -> &'a [Param] {
    if e.is_complex() { e.record(owner).unwrap_or(&[]) } else { e.params().get(inherited..).unwrap_or(&[]) }
}

fn name_of(e: &Entity) -> &str {
    own(e, if e.has("REPRESENTATION") { "REPRESENTATION" } else { "REPRESENTATION_ITEM" }, 0).first().and_then(Param::as_str).unwrap_or("").trim()
}

/// The entities a reference or a list of references names, a typed list
/// (`SET_REPRESENTATION_ITEM((#1,#2))`) too.
fn refs(p: Option<&Param>) -> impl Iterator<Item = u64> + '_ {
    let list = match p {
        Some(Param::Typed(_, v)) => v.first(),
        _ => p,
    };
    let one = p.and_then(Param::as_ref_id);
    one.into_iter().chain(list.and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_ref_id))
}

/// What a record of the file holds as data, `None` for anything that is no requirement.
fn data_kind(e: &Entity) -> Option<DataKind> {
    let any = |is: fn(&str) -> bool| e.records.iter().any(|r| is(&r.name));
    if any(|n| n.contains("DIMENSIONAL_SIZE") || n.contains("DIMENSIONAL_LOCATION") || matches!(n, "ANGULAR_SIZE" | "ANGULAR_LOCATION")) {
        Some(DataKind::Dimension)
    } else if any(|n| n.ends_with("_TOLERANCE") && n != "PLUS_MINUS_TOLERANCE") {
        Some(DataKind::Tolerance)
    } else if any(|n| matches!(n, "DATUM" | "DATUM_FEATURE" | "DATUM_TARGET" | "PLACED_DATUM_TARGET_FEATURE")) {
        Some(DataKind::Datum)
    } else {
        None
    }
}

/// Whether STEP text `text` has records that draw annotations, by their names alone and without
/// reading it: a name in any case, short or long, as the reader takes them, before its `(`.
#[must_use]
pub fn may_draw(text: &str) -> bool {
    let long = || OCCURRENCES.into_iter().chain(["DRAUGHTING_CALLOUT"]);
    let names: Vec<&[u8]> = long().chain(long().filter_map(p21::short_name)).map(str::as_bytes).collect();
    let of_name = |c: &u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'!');
    text.match_indices('(').any(|(at, _)| {
        let before = text.as_bytes().get(..at).unwrap_or(&[]).trim_ascii_end();
        let from = before.iter().rposition(|c| !of_name(c)).map_or(0, |other| other + 1);
        let name = before.get(from..).unwrap_or(&[]);
        names.iter().any(|n| n.eq_ignore_ascii_case(name))
    })
}

/// The annotations `ex` draws. Their points, lines and triangles are gone through, not kept.
pub fn read(ex: &Exchange) -> Drawings {
    read_with(ex, None)
}

/// The annotations `ex` draws, as [`read`] has them, and the lines and triangles of each.
pub fn read_lines(ex: &Exchange) -> (Drawings, Vec<DrawnLines>) {
    let mut all = Vec::new();
    let drawings = read_with(ex, Some(&mut all));
    (drawings, all)
}

/// [`read`], with the lines of each drawing put into `keep` where there is one.
fn read_with(ex: &Exchange, mut keep: Option<&mut Vec<DrawnLines>>) -> Drawings {
    let mut file = File::new(ex);
    let mut drawings = Vec::new();
    let annotations = std::mem::take(&mut file.annotations);
    if annotations.len() > MAX_DRAWINGS {
        file.say(format!("the file draws {} annotations: only the first {MAX_DRAWINGS} are read", annotations.len()));
    }
    for (at, (id, held)) in annotations.iter().take(MAX_DRAWINGS).enumerate() {
        match file.drawing(*id, held, keep.is_some()) {
            Ok((drawing, lines)) => {
                drawings.push(drawing);
                if let Some(keep) = &mut keep {
                    keep.extend(lines);
                }
            }
            Err(why) => {
                let left = annotations.len().min(MAX_DRAWINGS) - at;
                if file.steps == 0 {
                    file.say(format!(
                        "{}: the file's drawings take too much work to read: this one and the {} after it are left out",
                        file.called(*id),
                        left - 1
                    ));
                    break;
                }
                file.say(format!("{}: {why}", file.called(*id)));
            }
        }
    }
    if file.unsaid > 0 {
        file.not_read.push(format!("{} more lines like these are not listed", file.unsaid));
    }
    Drawings { drawings, parts: file.parts.found, not_read: file.not_read }
}

/// The points, pieces of line and triangles the drawings of one file may still have.
#[derive(Clone, Copy)]
struct Room {
    points: usize,
    pieces: usize,
    triangles: usize,
}

/// A file's records about its drawings, and what may still be read.
struct File<'a> {
    ex: &'a Exchange,
    /// Each annotation, with the occurrences its callout holds (itself when no callout does).
    annotations: BTreeMap<u64, Vec<u64>>,
    /// The saved views that show an annotation, by name.
    views: HashMap<u64, Vec<String>>,
    /// Callout or occurrence → its annotation plane.
    planes: HashMap<u64, u64>,
    /// Item of a draughting model → the representation context it is in.
    contexts: HashMap<u64, u64>,
    /// Annotation → what the file links it to.
    links: HashMap<u64, Vec<u64>>,
    /// Shape aspect → the geometry it is of.
    usages: HashMap<u64, Vec<u64>>,
    /// Shape aspect relationships, relating → related, and those to a datum the other way round.
    related: HashMap<u64, Vec<u64>>,
    datum_features: HashMap<u64, Vec<u64>>,
    parts: Parts,
    /// The units of each context read so far, and of the file's first for a drawing in none.
    units: HashMap<u64, Units>,
    fallback: Option<u64>,
    left: Room,
    steps: usize,
    /// Which points of a tessellated set were gone through, kept so that each set need not start one.
    places: tessellated::Places,
    not_read: Vec<String>,
    /// Lines over [`MAX_LINES`].
    unsaid: usize,
}

impl<'a> File<'a> {
    fn new(ex: &'a Exchange) -> Self {
        let mut file = File {
            ex,
            annotations: BTreeMap::new(),
            views: HashMap::new(),
            planes: HashMap::new(),
            contexts: HashMap::new(),
            links: HashMap::new(),
            usages: HashMap::new(),
            related: HashMap::new(),
            datum_features: HashMap::new(),
            parts: Parts::default(),
            units: HashMap::new(),
            fallback: None,
            left: Room { points: MAX_POINTS, pieces: MAX_PIECES, triangles: MAX_TRIANGLES },
            steps: MAX_STEPS,
            places: tessellated::Places::default(),
            not_read: Vec::new(),
            unsaid: 0,
        };
        let (mut callouts, mut occurrences) = (Vec::new(), Vec::new());
        for (&id, e) in &ex.entities {
            if e.has("DRAUGHTING_CALLOUT") {
                callouts.push((id, refs(own(e, "DRAUGHTING_CALLOUT", 1).first()).collect::<Vec<_>>()));
            } else if is_occurrence(e) {
                occurrences.push(id);
            }
        }
        if callouts.is_empty() && occurrences.is_empty() {
            return file;
        }
        let (mut models, mut linked) = (Vec::new(), Vec::new());
        // Draughting model → the view that names it, and what it is called there.
        let mut view_names: BTreeMap<u64, (u64, &str)> = BTreeMap::new();
        for (&id, e) in &ex.entities {
            file.parts.take(ex, e);
            if e.has("DRAUGHTING_MODEL") {
                models.push(id);
            } else if e.has("ANNOTATION_PLANE") {
                for element in refs(own(e, "ANNOTATION_PLANE", 3).first()) {
                    file.planes.entry(element).or_insert(id);
                }
            } else if e.has("MODEL_GEOMETRIC_VIEW") {
                // (name, description, the view's camera, its draughting model)
                if let (Some(name), Some(model)) = (e.params().first().and_then(Param::as_str), e.params().get(3).and_then(Param::as_ref_id)) {
                    view_names.insert(model, (id, name.trim()));
                }
            } else if e.has("DRAUGHTING_MODEL_ITEM_ASSOCIATION") || e.has("DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER") {
                linked.push(id);
            } else if e.has("GEOMETRIC_ITEM_SPECIFIC_USAGE") || e.has("ITEM_IDENTIFIED_REPRESENTATION_USAGE") {
                let p = own(e, "ITEM_IDENTIFIED_REPRESENTATION_USAGE", 0);
                // Over the limit it is left out; the first drawing says so.
                if file.pairs(p.get(2), p.get(4)).is_ok() {
                    for aspect in refs(p.get(2)) {
                        file.usages.entry(aspect).or_default().extend(refs(p.get(4)));
                    }
                }
            } else if e.has("GLOBAL_UNIT_ASSIGNED_CONTEXT") {
                file.fallback = file.fallback.or(Some(id));
            } else if data_kind(e).is_none()
                && e.records.iter().any(|r| {
                    r.name == "FEATURE_FOR_DATUM_TARGET_RELATIONSHIP" || (r.name.starts_with("SHAPE_ASPECT_") && r.name.ends_with("RELATIONSHIP"))
                })
            {
                let p = own(e, "SHAPE_ASPECT_RELATIONSHIP", 0);
                if let (Some(a), Some(b)) = (p.get(2).and_then(Param::as_ref_id), p.get(3).and_then(Param::as_ref_id)) {
                    // A datum is of every feature that establishes it: one feature's drawing does
                    // not point to the others.
                    if ex.get(b).is_some_and(|e| e.has("DATUM")) {
                        file.datum_features.entry(b).or_default().push(a);
                    } else {
                        file.related.entry(a).or_default().push(b);
                    }
                }
            }
        }
        // The annotation of each callout and each occurrence: the callout that holds it.
        let mut annotation: HashMap<u64, u64> = HashMap::new();
        for (id, held) in &callouts {
            annotation.insert(*id, *id);
            for occurrence in held {
                annotation.entry(*occurrence).or_insert(*id);
            }
        }
        let mut parts = std::mem::take(&mut file.parts);
        // Over the limit nothing is read, which is said once.
        let _ = parts.follow(ex, |n| file.step(n));
        file.parts = parts;
        file.read_models(&models, &view_names, &mut annotation);
        file.read_links(&linked, &mut annotation);
        file.annotations = callouts.into_iter().collect();
        for id in occurrences {
            // One that nothing places on a model is part of a 2D drawing sheet.
            if file.planes.contains_key(&id) {
                annotation.entry(id).or_insert(id);
            }
            if annotation.get(&id) == Some(&id) {
                file.annotations.insert(id, vec![id]);
            }
        }
        file
    }

    /// The draughting models: their items' units, and the saved views (a model with a camera).
    /// `annotation` gets each occurrence a model lists that no callout holds.
    fn read_models(&mut self, models: &[u64], view_names: &BTreeMap<u64, (u64, &str)>, annotation: &mut HashMap<u64, u64>) {
        let ex = self.ex;
        for (model, (view, name)) in view_names.iter().filter(|(model, _)| ex.get(**model).is_none()) {
            let name: String = name.chars().take(MAX_TEXT).collect();
            self.say(format!("view `{name}` (#{view}): its draughting model #{model} is not in the file"));
        }
        let mut views = Vec::new();
        for id in models {
            let Some(e) = ex.get(*id) else { continue };
            // (name, items, context)
            let p = own(e, "REPRESENTATION", 0);
            let items: Vec<u64> = refs(p.get(1)).collect();
            for item in &items {
                if ex.get(*item).is_some_and(is_occurrence) {
                    annotation.entry(*item).or_insert(*item);
                }
            }
            let camera = items
                .iter()
                .find_map(|i| ex.get(*i).filter(|e| e.records.iter().any(|r| r.name.starts_with("CAMERA_MODEL_D3"))))
                .map(|camera| own(camera, "REPRESENTATION_ITEM", 0).first().and_then(Param::as_str).unwrap_or("").trim());
            let missing = items.iter().find(|i| ex.get(**i).is_none());
            let given = [view_names.get(id).map(|(_, name)| *name), Some(name_of(e)), camera].into_iter().flatten().find(|n| !n.is_empty());
            // A named model that lost an item and has no camera is a view that lost its camera.
            let is_view = camera.is_some() || view_names.contains_key(id) || (missing.is_some() && given.is_some());
            if let Some(missing) = missing {
                let what = if is_view { "view" } else { "draughting model" };
                let camera = if is_view && camera.is_none() { "it has no camera: " } else { "" };
                let given: String = given.unwrap_or("").chars().take(MAX_TEXT).collect();
                self.say(format!("{what} `{given}` (#{id}): {camera}#{missing} is not in the file"));
            }
            let context = p.get(2).and_then(Param::as_ref_id);
            if is_view {
                let name = given.map_or_else(|| format!("#{id}"), str::to_owned);
                let name = self.text(&format!("view #{id}"), &name);
                views.push((name, items, context));
            } else if let Some(context) = context {
                for item in items {
                    self.contexts.entry(item).or_insert(context);
                }
            }
        }
        if views.is_empty() {
            return;
        }
        let mut on_plane: HashMap<u64, Vec<u64>> = HashMap::new();
        for (element, plane) in &self.planes {
            on_plane.entry(*plane).or_default().push(*element);
        }
        for (name, items, context) in views {
            if let Some(context) = context {
                for item in &items {
                    self.contexts.entry(*item).or_insert(context);
                }
            }
            let mut shown: BTreeSet<u64> = items.iter().filter_map(|i| annotation.get(i)).copied().collect();
            // A plane a view lists shows the annotations that lie on it. Many views can list one
            // plane, so its annotations count before they are gone through.
            let planes: BTreeSet<u64> = items.iter().copied().filter(|i| on_plane.contains_key(i)).collect();
            let on_planes: usize = planes.iter().filter_map(|i| on_plane.get(i)).map(Vec::len).sum();
            // Over the limit nothing is read, which is said once.
            if self.step(on_planes.saturating_mul(ITEM_STEPS)).is_err() {
                return;
            }
            shown.extend(planes.iter().filter_map(|i| on_plane.get(i)).flatten().map(|e| annotation.get(e).copied().unwrap_or(*e)));
            if self.step(shown.len().saturating_mul(LINK_STEPS + name.len())).is_err() {
                return;
            }
            for id in shown {
                self.views.entry(id).or_default().push(name.clone());
            }
        }
    }

    /// What the file links each annotation to: (name, description, what it draws, the draughting
    /// model, the annotation).
    fn read_links(&mut self, linked: &[u64], annotation: &mut HashMap<u64, u64>) {
        let ex = self.ex;
        let mut lost_models: BTreeMap<u64, usize> = BTreeMap::new();
        for id in linked {
            let Some(e) = ex.get(*id) else { continue };
            let p = own(e, "ITEM_IDENTIFIED_REPRESENTATION_USAGE", 0);
            let model = p.get(3).and_then(Param::as_ref_id);
            if let Some(model) = model.filter(|m| ex.get(*m).is_none()) {
                *lost_models.entry(model).or_default() += 1;
            }
            let context = model.and_then(|m| ex.get(m)).and_then(|m| own(m, "REPRESENTATION", 0).get(2)).and_then(Param::as_ref_id);
            // Over the limit it is left out; the first drawing says so.
            if self.pairs(p.get(2), p.get(4)).is_err() {
                continue;
            }
            for item in refs(p.get(4)) {
                match ex.get(item) {
                    None => self.say(format!("link #{id}: the annotation it names, #{item}, is not in the file")),
                    Some(e) if e.has("DRAUGHTING_CALLOUT") || is_occurrence(e) => {
                        let owner = *annotation.entry(item).or_insert(item);
                        self.links.entry(owner).or_default().extend(refs(p.get(2)));
                        if let Some(context) = context {
                            self.contexts.entry(item).or_insert(context);
                        }
                    }
                    Some(_) => {}
                }
            }
        }
        for (model, links) in lost_models {
            self.say(format!("draughting model #{model} is not in the file: {links} of the file's links name it"));
        }
    }

    fn say(&mut self, line: String) {
        if self.not_read.len() < MAX_LINES {
            self.not_read.push(line);
        } else {
            self.unsaid += 1;
        }
    }

    /// Takes `n` steps of the work one file may cost. Once it is used up, nothing more is read.
    fn step(&mut self, n: usize) -> R<()> {
        match self.steps.checked_sub(n).filter(|_| self.steps > 0) {
            Some(left) => {
                self.steps = left;
                Ok(())
            }
            None => {
                self.steps = 0;
                Err("the file's drawings take too much work to read".into())
            }
        }
    }

    /// Takes the work of putting each entity `a` names with each one `b` names, before it is done.
    fn pairs(&mut self, a: Option<&Param>, b: Option<&Param>) -> R<()> {
        self.step(refs(a).count().saturating_mul(refs(b).count()).saturating_mul(ITEM_STEPS))
    }

    /// `text` as it is kept: cut, and said so, when it is longer than [`MAX_TEXT`] characters.
    fn text(&mut self, what: &str, text: &str) -> String {
        match text.char_indices().nth(MAX_TEXT) {
            None => text.to_owned(),
            Some((end, _)) => {
                self.say(format!("{what}: a name longer than {MAX_TEXT} characters is cut"));
                text.get(..end).unwrap_or_default().to_owned()
            }
        }
    }

    /// The name and number of annotation `id`, for a message.
    fn called(&self, id: u64) -> String {
        let name: String = self.ex.get(id).map(name_of).unwrap_or_default().chars().take(MAX_TEXT).collect();
        if name.is_empty() { format!("drawing #{id}") } else { format!("drawing `{name}` (#{id})") }
    }

    /// The first of an annotation, its occurrences and its plane that a draughting model holds
    /// gives the context.
    fn context_of(&self, id: u64, held: &[u64], plane: Option<u64>) -> Option<u64> {
        std::iter::once(&id).chain(held).chain(&plane).find_map(|i| self.contexts.get(i)).copied()
    }

    /// The units of `context`; the file's first context gives them for a drawing in no model.
    fn units_of(&mut self, context: Option<u64>) -> Units {
        let Some(context) = context.or(self.fallback) else { return Units::default() };
        *self.units.entry(context).or_insert_with(|| units::context(self.ex, context).units)
    }

    /// Annotation `id`, and its lines where they are asked for (`keep`).
    fn drawing(&mut self, id: u64, held: &[u64], keep: bool) -> R<(Drawing, Option<DrawnLines>)> {
        let ex = self.ex;
        let plane = std::iter::once(&id).chain(held).find_map(|i| self.planes.get(i)).copied();
        let context = self.context_of(id, held, plane);
        let units = self.units_of(context);
        let mut frame = None;
        if let Some(plane) = plane {
            match plane_frame(&Reader::new(ex, units), ex, plane) {
                Ok(f) => frame = Some(f),
                Err(why) => self.say(format!("{}: its annotation plane #{plane} cannot be read: {why}", self.called(id))),
            }
        }
        let before = self.left;
        let mut walk = Walk {
            reader: Reader::new(ex, units),
            file: self,
            path: Vec::new(),
            placed: Vec::new(),
            look: Look { extent: Extent::new(frame), shape: keep.then(DrawnLines::default) },
            lines: 0,
            circles: 0,
        };
        let (mut name, mut kind, mut place) = (ex.get(id).map(name_of).unwrap_or(""), "", None);
        let mut has_drawing = false;
        let mut read = Ok(());
        for occurrence in held {
            let Some(e) = ex.get(*occurrence) else {
                read = Err(format!("#{occurrence} is not in the file"));
                break;
            };
            if name.is_empty() {
                name = name_of(e);
            }
            // (styles, item)
            let Some(set) = own(e, "STYLED_ITEM", 1).get(1).and_then(Param::as_ref_id) else {
                read = Err(format!("#{occurrence} names no geometry"));
                break;
            };
            if kind.is_empty() {
                kind = ex.get(set).map(name_of).unwrap_or("");
            }
            if is_placeholder(e) {
                if place.is_some() {
                    continue;
                }
                let elements = ex.get(set).map_or(0, |e| refs(own(e, "GEOMETRIC_SET", 1).first()).count());
                read = walk.file.step(elements.saturating_mul(ITEM_STEPS));
                if read.is_err() {
                    break;
                }
                match placeholder_frame(&walk.reader, ex, set) {
                    Ok(at) => place = at,
                    Err(why) => {
                        let line = format!("{}: its place cannot be read: {why}", walk.file.called(id));
                        walk.file.say(line);
                    }
                }
                continue;
            }
            has_drawing = true;
            read = walk.item(set);
            if read.is_err() {
                break;
            }
        }
        let Walk { look: Look { extent, shape }, lines, circles, .. } = walk;
        if let Err(why) = read {
            // What a drawing left out used is free again; the work it took is not.
            self.left = before;
            return Err(why);
        }
        let drawn = match (has_drawing, extent.boxed()) {
            (false, _) => None,
            (true, None) => {
                self.left = before;
                return Err("it has no lines and no triangles".into());
            }
            (true, Some((min, max, size))) => {
                let (points, triangles) = (before.points - self.left.points, before.triangles - self.left.triangles);
                Some(Drawn { points, lines, circles, triangles, min, max, size })
            }
        };
        let what = format!("drawing #{id}");
        let (name, kind) = (self.text(&what, name), self.text(&what, kind));
        let linked = self.links.remove(&id).unwrap_or_default();
        let (faces, on) = self.faces(&linked)?;
        let part = self.parts.of(context, &on);
        let mut data: Vec<DrawingData> = Vec::new();
        let mut said = HashSet::new();
        for item in linked.into_iter().filter(|item| said.insert(*item)) {
            match ex.get(item) {
                None => self.say(format!("{}: what it is linked to, #{item}, is not in the file", self.called(id))),
                Some(e) => data.extend(data_kind(e).map(|kind| DrawingData { item, kind })),
            }
        }
        let plane = if drawn.is_some() { frame } else { place.or(frame) };
        let views = self.views.remove(&id).unwrap_or_default();
        Ok((Drawing { item: id, name, kind, views, part, plane, drawn, faces, data }, shape))
    }

    /// The faces the shape aspects and requirements `linked` are on, a group's members' too, and
    /// the parts that have those aspects.
    fn faces(&mut self, linked: &[u64]) -> R<(Vec<u64>, BTreeSet<u64>)> {
        let ex = self.ex;
        let (mut faces, mut on) = (BTreeSet::new(), BTreeSet::new());
        let mut seen = HashSet::new();
        let mut queue = linked.to_vec();
        while let Some(id) = queue.pop() {
            if !seen.insert(id) {
                continue;
            }
            let geometry = self.usages.get(&id).map_or(0, Vec::len);
            let next: usize = [&self.related, &self.datum_features].into_iter().filter_map(|m| m.get(&id)).map(Vec::len).sum();
            self.step((1 + geometry + next).saturating_mul(LINK_STEPS))?;
            let geometry = self.usages.get(&id).map_or(&[][..], Vec::as_slice);
            faces.extend(geometry.iter().filter(|g| ex.get(**g).is_some_and(|g| g.name().ends_with("FACE"))));
            queue.extend([&self.related, &self.datum_features].into_iter().filter_map(|m| m.get(&id)).flatten());
            if let Some(e) = ex.get(id) {
                on.extend(parts::part_of(ex, e));
                match data_kind(e) {
                    // (name, description, magnitude, what it is on)
                    Some(DataKind::Tolerance) => queue.extend(refs(own(e, "GEOMETRIC_TOLERANCE", 0).get(3))),
                    // A location is between two aspects; a size is on one.
                    Some(DataKind::Dimension) => {
                        let relation = own(e, "SHAPE_ASPECT_RELATIONSHIP", 0);
                        queue.extend(refs(relation.get(2)).chain(refs(relation.get(3))));
                        queue.extend(refs(own(e, "DIMENSIONAL_SIZE", 0).first()));
                    }
                    _ => {}
                }
            }
        }
        Ok((faces.into_iter().collect(), on))
    }
}

fn frame_of(p: Placement) -> Frame {
    Frame { origin: p.origin, x: p.ref_direction, y: p.y(), z: p.axis }
}

/// Where a `PLANE` or a `PLANAR_BOX` lies.
fn position_of(e: &Entity) -> Option<u64> {
    match e.name() {
        "PLANE" => e.params().get(1),
        "PLANAR_BOX" => e.params().get(3),
        _ => None,
    }
    .and_then(Param::as_ref_id)
}

/// The placement of annotation plane `id`.
fn plane_frame(reader: &Reader, ex: &Exchange, id: u64) -> R<Frame> {
    let on = ex.get(id).and_then(|e| own(e, "STYLED_ITEM", 1).get(1)).and_then(Param::as_ref_id).ok_or("it names no plane")?;
    let e = ex.get(on).ok_or_else(|| format!("#{on} is not in the file"))?;
    let at = position_of(e).ok_or_else(|| format!("#{on} is a {}", e.name()))?;
    reader.frame(at).map(frame_of)
}

/// Where a placeholder's set `id` puts it: the first placement in it that reads. `None` when it
/// holds none, and why when the ones it holds do not read.
fn placeholder_frame(reader: &Reader, ex: &Exchange, id: u64) -> R<Option<Frame>> {
    let e = ex.get(id).ok_or_else(|| format!("#{id} is not in the file"))?;
    let mut broken = None;
    for i in refs(own(e, "GEOMETRIC_SET", 1).first()) {
        let at = match ex.get(i) {
            None => Err(format!("#{i} is not in the file")),
            Some(e) if e.name() == "AXIS2_PLACEMENT_3D" => reader.frame(i),
            Some(e) => match position_of(e) {
                Some(at) => reader.frame(at),
                None => continue,
            },
        };
        match at {
            Ok(at) => return Ok(Some(frame_of(at))),
            Err(why) => broken = broken.or(Some(why)),
        }
    }
    broken.map_or(Ok(None), Err)
}

/// The box of a drawing in the part's axes, and its extent on its plane.
struct Extent {
    plane: Option<Frame>,
    space: Range<3>,
    flat: Range<2>,
}

/// The least and the greatest of `N` coordinates.
struct Range<const N: usize> {
    min: [f64; N],
    max: [f64; N],
}

impl<const N: usize> Range<N> {
    fn new() -> Self {
        Range { min: [f64::INFINITY; N], max: [f64::NEG_INFINITY; N] }
    }
    /// Takes in `middle`, `reach` to either side.
    fn add(&mut self, middle: [f64; N], reach: [f64; N]) {
        for ((min, max), (at, by)) in self.min.iter_mut().zip(&mut self.max).zip(middle.iter().zip(&reach)) {
            *min = min.min(at - by);
            *max = max.max(at + by);
        }
    }
}

impl Extent {
    fn new(plane: Option<Frame>) -> Self {
        Extent { plane, space: Range::new(), flat: Range::new() }
    }

    /// Takes in the ellipse round `c` with the half axes `a` and `b`, or the point `c` where both
    /// are zero. Along a unit direction `d` an ellipse reaches `√((a·d)² + (b·d)²)` from its centre.
    fn add(&mut self, c: P3, a: P3, b: P3) {
        let [ax, ay, az] = a;
        let [bx, by, bz] = b;
        self.space.add(c, [ax.hypot(bx), ay.hypot(by), az.hypot(bz)]);
        if let Some(Frame { origin, x, y, .. }) = self.plane {
            let from = sub(c, origin);
            self.flat.add([dot(from, x), dot(from, y)], [dot(a, x).hypot(dot(b, x)), dot(a, y).hypot(dot(b, y))]);
        }
    }

    /// The least and greatest coordinates and the size on the plane; `None` with nothing taken in.
    fn boxed(self) -> Option<(P3, P3, Option<[f64; 2]>)> {
        let ([x0, y0], [x1, y1]) = (self.flat.min, self.flat.max);
        let first = self.space.min.first().is_some_and(|x| x.is_finite());
        first.then(|| (self.space.min, self.space.max, self.plane.map(|_| [x1 - x0, y1 - y0])))
    }
}

/// What a drawing looks like, in the part's axes: how far it reaches, and its points, lines and
/// triangles only where they are asked for. The list and the import's line do without them.
struct Look {
    extent: Extent,
    shape: Option<DrawnLines>,
}

impl Look {
    /// The place the next point gets among those kept. The limits keep it in range.
    fn next(&self) -> u32 {
        self.shape.as_ref().map_or(0, |shape| u32::try_from(shape.points.len()).unwrap_or(u32::MAX))
    }

    /// Takes `mark` of an item in the sets `placed`, whose points get the places from `first` on.
    fn take(&mut self, placed: &[Placement], first: u32, mark: Mark) {
        let shape = self.shape.as_mut();
        match mark {
            Mark::Point(p) => {
                let p = place(placed, p);
                self.extent.add(p, [0.0; 3], [0.0; 3]);
                shape.map(|s| s.points.push(p))
            }
            Mark::Line(ends) => shape.map(|s| s.lines.push(ends.map(|i| first.saturating_add(i)))),
            Mark::Triangle(corners) => shape.map(|s| s.triangles.push(corners.map(|i| first.saturating_add(i)))),
        };
    }
}

/// Walks the geometry of one annotation.
struct Walk<'a, 'f> {
    reader: Reader<'a>,
    file: &'f mut File<'a>,
    /// The items being read, the outermost first.
    path: Vec<u64>,
    /// The placements of the sets being read, the outermost first.
    placed: Vec<Placement>,
    look: Look,
    /// Lines and circles so far, as the file gives them.
    lines: usize,
    circles: usize,
}

impl Walk<'_, '_> {
    fn item(&mut self, id: u64) -> R<()> {
        if self.path.contains(&id) {
            return Err(format!("#{id} holds itself"));
        }
        if self.path.len() >= MAX_DEPTH {
            return Err(format!("its sets are nested more than {MAX_DEPTH} deep"));
        }
        self.file.step(ITEM_STEPS)?;
        let e = self.file.ex.get(id).ok_or_else(|| format!("#{id} is not in the file"))?;
        let placed = self.placed.len();
        if e.has("REPOSITIONED_TESSELLATED_ITEM") {
            let at = own(e, "REPOSITIONED_TESSELLATED_ITEM", 1).first().and_then(Param::as_ref_id).ok_or_else(|| format!("#{id} has no place"))?;
            self.placed.push(self.reader.frame(at)?);
        }
        self.path.push(id);
        let read = self.content(id, e);
        self.path.pop();
        self.placed.truncate(placed);
        read
    }

    fn content(&mut self, id: u64, e: &Entity) -> R<()> {
        let ex = self.file.ex;
        let len = self.reader.units().len;
        if e.has("TESSELLATED_CURVE_SET") {
            let p = own(e, "TESSELLATED_CURVE_SET", 1);
            self.entries(p.get(1))?;
            let lines = p.get(1).and_then(Param::as_list).unwrap_or(&[]);
            let pieces = lines.iter().filter_map(Param::as_list).map(|line| line.len().saturating_sub(1)).fold(0, usize::saturating_add);
            self.count(0, pieces, 0)?;
            let Walk { file, placed, look, .. } = self;
            let first = look.next();
            let each = |mark| look.take(placed, first, mark);
            let points = tessellated::drawn_lines((ex, len), p, &mut file.places, each).map_err(|why| format!("#{id}: {why}"))?;
            self.count(points, 0, 0)?;
            self.lines += lines.len();
            return Ok(());
        }
        let surfaces = [("TRIANGULATED_SURFACE_SET", false), ("COMPLEX_TRIANGULATED_SURFACE_SET", true)];
        if let Some((set, runs)) = surfaces.into_iter().find(|(set, _)| e.has(set)) {
            let (common, of_set) = (own(e, "TESSELLATED_SURFACE_SET", 1), own(e, set, 4));
            for p in of_set {
                self.entries(Some(p))?;
            }
            let Walk { file, placed, look, .. } = self;
            let first = look.next();
            let each = |mark| look.take(placed, first, mark);
            let read = tessellated::drawn_triangles((ex, len), (common, of_set), runs, &mut file.places, each);
            let (points, triangles) = read.map_err(|why| format!("#{id}: {why}"))?;
            self.count(points, 0, triangles)?;
            return Ok(());
        }
        let members = [("TESSELLATED_GEOMETRIC_SET", 1), ("GEOMETRIC_SET", 1), ("GEOMETRIC_CURVE_SET", 1), ("ANNOTATION_FILL_AREA", 1)]
            .into_iter()
            .filter(|(set, _)| e.has(set))
            .find_map(|(set, inherited)| own(e, set, inherited).first())
            .and_then(Param::as_list);
        if let Some(members) = members {
            for member in members {
                self.item(member.as_ref_id().ok_or_else(|| format!("#{id} holds something that is no entity of the file"))?)?;
            }
            return Ok(());
        }
        match e.name() {
            "CARTESIAN_POINT" => {
                let p = self.reader.point(id)?;
                self.count(1, 0, 0)?;
                self.look.take(&self.placed, 0, Mark::Point(p));
            }
            "POLYLINE" if !e.is_complex() => {
                self.entries(e.params().get(1))?;
                let points = self.reader.polyline(e)?;
                let count = points.len();
                let first = self.look.next();
                for (p, i) in points.zip(0..) {
                    self.look.take(&self.placed, first, Mark::Point(p?));
                    if i > 0 {
                        self.look.take(&self.placed, first, Mark::Line([i - 1, i]));
                    }
                }
                self.count(count, count.saturating_sub(1), 0)?;
                self.lines += 1;
            }
            "CIRCLE" | "ELLIPSE" => {
                let curve = self.reader.curve(id)?;
                let (at, a, b) = match curve.as_ref() {
                    Curve::Circle { position, radius } => (position, *radius, *radius),
                    Curve::Ellipse { position, semi_axis_1, semi_axis_2 } => (position, *semi_axis_1, *semi_axis_2),
                    _ => return Err(format!("#{id} is no circle")),
                };
                let middle = place(&self.placed, at.origin);
                let half = |p: P3| sub(place(&self.placed, p), middle);
                let (a, b) = (half(at.at(a, 0.0, 0.0)), half(at.at(0.0, b, 0.0)));
                self.count(0, CIRCLE_PIECES as usize, 0)?;
                self.look.extent.add(middle, a, b);
                let first = self.look.next();
                if let Some(shape) = &mut self.look.shape {
                    shape.points.extend((0..CIRCLE_PIECES).map(|i| {
                        let (sin, cos) = det::sin_cos(std::f64::consts::TAU * f64::from(i) / f64::from(CIRCLE_PIECES));
                        add(middle, add(scale(a, cos), scale(b, sin)))
                    }));
                    shape.lines.extend((0..CIRCLE_PIECES).map(|i| [first + i, first + (i + 1) % CIRCLE_PIECES]));
                }
                self.circles += 1;
            }
            // Where a set lies, not what it draws.
            "AXIS2_PLACEMENT_3D" | "PLANAR_BOX" | "PLANE" => {}
            other => return Err(format!("#{id} is a {other}: drawings made of it are not read yet")),
        }
        Ok(())
    }

    /// Takes the work of the entries of list `p`, and of the lists in it.
    fn entries(&mut self, p: Option<&Param>) -> R<()> {
        let list = p.and_then(Param::as_list).unwrap_or(&[]);
        self.file.step(list.len())?;
        for inner in list.iter().filter_map(Param::as_list) {
            self.file.step(inner.len())?;
        }
        Ok(())
    }

    /// Takes room for `points`, `pieces` of line and `triangles`.
    fn count(&mut self, points: usize, pieces: usize, triangles: usize) -> R<()> {
        let left = &mut self.file.left;
        for (left, n, most, what) in [
            (&mut left.points, points, MAX_POINTS, "points"),
            (&mut left.pieces, pieces, MAX_PIECES, "pieces of line"),
            (&mut left.triangles, triangles, MAX_TRIANGLES, "triangles"),
        ] {
            *left = left.checked_sub(n).ok_or_else(|| format!("the file's drawings have more than {most} {what}"))?;
        }
        Ok(())
    }
}

/// `p` of an item in the sets `placed`, the outermost first, in the part's axes.
fn place(placed: &[Placement], p: P3) -> P3 {
    placed.iter().rev().fold(p, |[x, y, z], at| at.at(x, y, z))
}

#[cfg(test)]
#[path = "drawing_tests.rs"]
mod tests;
