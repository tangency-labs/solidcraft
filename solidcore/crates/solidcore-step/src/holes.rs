//! The holes a STEP file describes for its parts (ISO 10303-242, the record names and relations of
//! its published schema): each with its diameter, depth, bottom, tolerances, place and faces, as
//! the file states them. [`read`] takes them from the parsed [`Exchange`]. Nothing is recognised
//! from the shape, and what a hole's record leaves out stays out.
//!
//! The schema has two forms for a hole, and both are read:
//! - **by attributes**: `BASIC_ROUND_HOLE`, `COUNTERBORE_`, `COUNTERSINK_`, `COUNTERDRILL_` and
//!   `SPOTFACE_HOLE_DEFINITION` (and their `SIMPLIFIED_` subtypes) hold the sizes, a
//!   `ROUND_HOLE_BOTTOM_CONDITION` the bottom, and an occurrence (`BASIC_ROUND_HOLE_OCCURRENCE`,
//!   …) puts the definition on a part;
//! - **by profiles** ([`profiles`]): a `ROUND_HOLE` or `COMPOSITE_HOLE` that is itself on the part
//!   (`INSTANCED_FEATURE`), whose diameter, depth, bottom and taper are records of their own, tied
//!   to it by relationships.
//!
//! Two more statements have two valid forms each. A tolerance is a `TOLERANCE_VALUE` or a
//! `LIMITS_AND_FITS`. A hole's faces are the items of a `GEOMETRIC_ITEM_SPECIFIC_USAGE` (or the
//! `ITEM_IDENTIFIED_REPRESENTATION_USAGE` it is a kind of) of the hole or its definition, or those
//! its own shape representation lists (`PROPERTY_DEFINITION` and `SHAPE_DEFINITION_REPRESENTATION`).
//!
//! A stated diameter is compared with the cylinders the file has for the hole's faces, each in the
//! units of the representation its solid is in, and nothing else of the shape is looked at.
//!
//! The entities are gone over once to find the hole records, and once more for the units of the
//! file's solids when a hole has a cylinder. Input is hostile: every reference is checked and the
//! counts are capped. Nothing here fails: what cannot be read is said in the hole's findings, or
//! in [`FileHoles::not_read`] when there is no hole to say it of.

use std::collections::{BTreeMap, HashMap, HashSet};

pub use solidcore_record::step::holes::{
    BottomKind, HoleBottom, HoleCone, HoleFinding, HoleFindingKind, HoleKind, HolePlacement, HoleSize, HoleStep, HoleTaper, HoleTolerance,
    SAME_LENGTH_MM, StatedHole,
};

use crate::material::part;
use crate::p21::{Entity, Exchange, Param};
use crate::read::{Reader, Units};
use crate::topology::is_solid_item;
use crate::units::{self, UnitKind};

mod profiles;

/// Most holes read from one file.
pub const MAX_HOLES: usize = 100_000;
/// Most counterbores of one hole.
const MAX_STEPS: usize = 64;
/// Most faces, shells and lists followed for a file's holes, in all.
const MAX_FACE_WORK: usize = 5_000_000;
/// Deepest nesting of lists, shells and oriented faces followed to a hole's face; a set of
/// oriented shells of oriented faces has them 6 deep.
const MAX_FACE_DEPTH: usize = 12;
/// Most lines of [`FileHoles::not_read`].
const MAX_NOTES: usize = 200;

/// What a file says of holes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileHoles {
    /// Its holes, by the `PRODUCT_DEFINITION` (entity id) of the part each is on, in the order of
    /// their ids.
    pub holes: Vec<(u64, StatedHole)>,
    /// What of its hole records was not read, one sentence each.
    pub not_read: Vec<String>,
}

/// How a record defines a hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Definition {
    Basic,
    Counterbore,
    Countersink,
    Counterdrill,
    Spotface,
    /// `EXPLICIT_ROUND_HOLE`, also as a `SPOTFACE_DEFINITION`: the wider part of another hole.
    Explicit,
    /// `ROUND_HOLE` alone: its sizes are records of their own.
    Profile,
    /// `COMPOSITE_HOLE` alone: made of two of those.
    Compound,
}

/// The records that define a hole; of a complex entity, the first here that it holds is what it is.
const DEFINITIONS: [(&str, Definition); 13] = [
    ("SPOTFACE_HOLE_DEFINITION", Definition::Spotface),
    ("SIMPLIFIED_SPOTFACE_HOLE_DEFINITION", Definition::Spotface),
    ("COUNTERBORE_HOLE_DEFINITION", Definition::Counterbore),
    ("SIMPLIFIED_COUNTERBORE_HOLE_DEFINITION", Definition::Counterbore),
    ("COUNTERSINK_HOLE_DEFINITION", Definition::Countersink),
    ("SIMPLIFIED_COUNTERSINK_HOLE_DEFINITION", Definition::Countersink),
    ("COUNTERDRILL_HOLE_DEFINITION", Definition::Counterdrill),
    ("SIMPLIFIED_COUNTERDRILL_HOLE_DEFINITION", Definition::Counterdrill),
    ("BASIC_ROUND_HOLE", Definition::Basic),
    ("SPOTFACE_DEFINITION", Definition::Explicit),
    ("EXPLICIT_ROUND_HOLE", Definition::Explicit),
    ("ROUND_HOLE", Definition::Profile),
    ("COMPOSITE_HOLE", Definition::Compound),
];
/// The record of a hole with a placement and no sizes, a kind of `COMPOSITE_HOLE`: what every kind
/// with a wider entry holds, and no kind of hole on its own.
const BARE_COMPOSITE: &str = "EXPLICIT_COMPOSITE_HOLE";

/// The records that put a hole on a part, each also with `_IN_ASSEMBLY` after it.
const OCCURRENCES: [&str; 5] = [
    "BASIC_ROUND_HOLE_OCCURRENCE",
    "COUNTERBORE_HOLE_OCCURRENCE",
    "COUNTERSINK_HOLE_OCCURRENCE",
    "COUNTERDRILL_HOLE_OCCURRENCE",
    "SPOTFACE_OCCURRENCE",
];

/// Whether record `name` puts a hole on a part.
fn is_occurrence(name: &str) -> bool {
    OCCURRENCES.contains(&name.strip_suffix("_IN_ASSEMBLY").unwrap_or(name))
}

/// Records named after a hole that are not one: a part of a hole's description, or a solid's
/// construction.
fn belongs_to_a_hole(name: &str) -> bool {
    matches!(name, "ROUND_HOLE_BOTTOM_CONDITION" | "HOLE_BOTTOM" | "CONICAL_STEPPED_HOLE_TRANSITION") || name.starts_with("SOLID_WITH_")
}

/// What hole `e` defines, if it does.
fn definition(e: &Entity) -> Option<Definition> {
    let (_, definition) = DEFINITIONS.iter().find(|(n, _)| e.has(n))?;
    (*definition != Definition::Compound || !e.has(BARE_COMPOSITE)).then_some(*definition)
}

/// What a record that refers to others says about them.
#[derive(Clone, Copy)]
enum Link {
    /// The geometry an aspect is made of.
    Usage,
    /// A property of something, its shape among them.
    Property,
    /// The representation given for a property.
    Representation,
    /// An aspect of a shape.
    Aspect,
    /// Two aspects that belong together.
    Relation,
    /// How a hole ends.
    Bottom,
}

fn link(name: &str) -> Option<Link> {
    Some(match name {
        "GEOMETRIC_ITEM_SPECIFIC_USAGE" | "ITEM_IDENTIFIED_REPRESENTATION_USAGE" => Link::Usage,
        "PROPERTY_DEFINITION" | "PRODUCT_DEFINITION_SHAPE" => Link::Property,
        "PROPERTY_DEFINITION_REPRESENTATION" | "SHAPE_DEFINITION_REPRESENTATION" => Link::Representation,
        "SHAPE_ASPECT" | "COMPOSITE_SHAPE_ASPECT" | "COMPOSITE_GROUP_SHAPE_ASPECT" | "CONTINUOUS_SHAPE_ASPECT" => Link::Aspect,
        "SHAPE_ASPECT_RELATIONSHIP" | "SHAPE_DEFINING_RELATIONSHIP" | "FEATURE_COMPONENT_RELATIONSHIP" => Link::Relation,
        "ROUND_HOLE_BOTTOM_CONDITION" => Link::Bottom,
        _ => return None,
    })
}

/// The hole records of a file, by what they are.
#[derive(Default)]
struct Found<'a> {
    definitions: BTreeMap<u64, Definition>,
    /// Occurrences of hole definitions.
    occurrences: Vec<u64>,
    /// Occurrences of anything else that has a definition (`SHAPE_ASPECT_OCCURRENCE`).
    others: Vec<u64>,
    /// Kinds of hole this reader does not know: how many, by record name.
    unknown: BTreeMap<String, usize>,
    /// Threads, by record name.
    threads: BTreeMap<&'static str, usize>,
    /// The records that say what belongs to what: the record's entity and its parameters.
    links: Vec<(Link, u64, &'a [Param])>,
}

impl<'a> Found<'a> {
    /// The one pass over all entities of the file; the rest goes by id.
    fn scan(ex: &'a Exchange) -> Found<'a> {
        let mut out = Found::default();
        for (id, e) in &ex.entities {
            for r in &e.records {
                let name = r.name.as_str();
                if let Some(link) = link(name) {
                    out.links.push((link, *id, &r.params));
                }
                // Nearly every entity of a file is geometry or topology and is done with here.
                if !(name.contains("HOLE") || name.starts_with("SPOTFACE_")) {
                    match name {
                        "SHAPE_ASPECT_OCCURRENCE" if !e.records.iter().any(|r| is_occurrence(&r.name)) => out.others.push(*id),
                        "THREAD" => *out.threads.entry("THREAD").or_default() += 1,
                        "EXTERNALLY_DEFINED_FEATURE_DEFINITION" if text(characterized(e).get(1)) == "thread" => {
                            *out.threads.entry("EXTERNALLY_DEFINED_FEATURE_DEFINITION").or_default() += 1;
                        }
                        _ => {}
                    }
                    continue;
                }
                if out.definitions.contains_key(id) {
                    continue;
                }
                if let Some(definition) = definition(e) {
                    out.definitions.insert(*id, definition);
                } else if is_occurrence(name) {
                    // A subtype's complex entity holds several of these records.
                    if out.occurrences.last() != Some(id) {
                        out.occurrences.push(*id);
                    }
                } else if !belongs_to_a_hole(name) && !(name == "COMPOSITE_HOLE" && e.is_complex()) {
                    *out.unknown.entry(name.to_string()).or_default() += 1;
                }
            }
        }
        out
    }

    fn is_empty(&self) -> bool {
        self.definitions.is_empty() && self.occurrences.is_empty() && self.unknown.is_empty() && self.threads.is_empty()
    }
}

/// What refers to what among the records a hole's description uses.
#[derive(Default)]
struct Index {
    /// Shape aspect or definition → what its geometric item usages identify.
    usages: HashMap<u64, Vec<Param>>,
    /// Anything a property is of → its `PROPERTY_DEFINITION`s and `PRODUCT_DEFINITION_SHAPE`s.
    properties: HashMap<u64, Vec<u64>>,
    /// Property → the representations given for it.
    representations: HashMap<u64, Vec<u64>>,
    /// `PRODUCT_DEFINITION_SHAPE` of a hole's definition → its shape aspects.
    aspects: HashMap<u64, Vec<u64>>,
    /// Shape aspect → the aspects it is related to, as the relating one and as the related one.
    relates: HashMap<u64, Vec<u64>>,
    related_by: HashMap<u64, Vec<u64>>,
    /// Hole definition → its `ROUND_HOLE_BOTTOM_CONDITION`s.
    bottoms: HashMap<u64, Vec<u64>>,
}

impl Index {
    fn new(ex: &Exchange, found: &Found) -> Index {
        let mut out = Index::default();
        let id_at = |p: &[Param], i: usize| p.get(i).and_then(Param::as_ref_id);
        for &(link, id, p) in &found.links {
            match link {
                Link::Usage => {
                    if let (Some(of), Some(item)) = (id_at(p, 2), p.get(4)) {
                        out.usages.entry(of).or_default().push(item.clone());
                    }
                }
                Link::Property => {
                    if let Some(of) = id_at(p, 2) {
                        out.properties.entry(of).or_default().push(id);
                    }
                }
                Link::Representation => {
                    if let (Some(property), Some(representation)) = (id_at(p, 0), id_at(p, 1)) {
                        out.representations.entry(property).or_default().push(representation);
                    }
                }
                Link::Aspect => {
                    // Only the aspects of a hole's own shape are asked for.
                    if let Some(shape) = id_at(p, 2)
                        && let Some(of) = ex.get(shape).and_then(|s| id_at(s.record("PRODUCT_DEFINITION_SHAPE")?, 2))
                        && found.definitions.contains_key(&of)
                    {
                        out.aspects.entry(shape).or_default().push(id);
                    }
                }
                Link::Relation => {
                    if let (Some(relating), Some(related)) = (id_at(p, 2), id_at(p, 3)) {
                        out.relates.entry(relating).or_default().push(related);
                        out.related_by.entry(related).or_default().push(relating);
                    }
                }
                Link::Bottom => {
                    if let Some(target) = id_at(p, 0) {
                        out.bottoms.entry(target).or_default().push(id);
                    }
                }
            }
        }
        out
    }

    fn of<T>(map: &HashMap<u64, Vec<T>>, id: u64) -> &[T] {
        map.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The representations given for the properties of `#id`, its shape's among them.
    fn shapes(&self, id: u64) -> impl Iterator<Item = u64> + '_ {
        Self::of(&self.properties, id).iter().flat_map(|property| Self::of(&self.representations, *property)).copied()
    }
}

/// Every hole `ex` describes. `contexts` gives the representation contexts (entity ids) of a part's
/// shape by the id of its `PRODUCT_DEFINITION`: a position given in another one is not a position
/// on the part.
pub fn read(ex: &Exchange, contexts: &mut dyn FnMut(u64) -> Vec<u64>) -> FileHoles {
    let found = Found::scan(ex);
    if found.is_empty() {
        return FileHoles::default();
    }
    let index = Index::new(ex, &found);
    let mut book = Book {
        ex,
        found: &found,
        index: &index,
        contexts,
        uses: HashMap::new(),
        parts: HashMap::new(),
        units: HashMap::new(),
        part_mm: HashMap::new(),
        lengths: None,
        placements: HashMap::new(),
        face_work: 0,
        faces_cut: false,
    };
    let (on_parts, mut not_read) = book.on_parts();
    let mut holes: Vec<(u64, StatedHole)> = Vec::new();
    for on in &on_parts {
        if holes.len() >= MAX_HOLES {
            not_read.push(format!("more than {MAX_HOLES} holes: the rest are left out"));
            break;
        }
        match book.hole(on) {
            Ok(hole) => holes.push((on.part, hole)),
            Err(why) => not_read.push(format!("{}: {why}", called(ex, on.id))),
        }
    }
    if book.faces_cut {
        not_read.push("the holes list more faces than are read: some holes miss some of theirs".into());
    }
    if matches!(book.lengths, Some(Lengths::TooMany)) {
        not_read
            .push("the file's solids are in several length units and have more faces than are read: no diameter is compared with a cylinder".into());
    }
    holes.sort_by_key(|(_, hole)| hole.id);
    note_shared_faces(&mut holes);
    for (name, n) in &found.unknown {
        not_read.push(format!("{n} {name}: a kind of hole this reader does not know"));
    }
    for (name, n) in &found.threads {
        not_read.push(format!("{n} {name}: threads are named here and not read"));
    }
    if not_read.len() > MAX_NOTES {
        let more = not_read.len() - MAX_NOTES;
        not_read.truncate(MAX_NOTES);
        not_read.push(format!("and {more} more"));
    }
    FileHoles { holes, not_read }
}

/// A face two holes of a part list says so on both. Two parts can have one shape, and each its own
/// holes on it.
fn note_shared_faces(holes: &mut [(u64, StatedHole)]) {
    let mut first: HashMap<(u64, u64), usize> = HashMap::new();
    let mut shared: Vec<(usize, usize, u64)> = Vec::new();
    for (i, (part, hole)) in holes.iter().enumerate() {
        for face in &hole.faces {
            match first.get(&(*part, *face)) {
                Some(other) => shared.push((*other, i, *face)),
                None => {
                    first.insert((*part, *face), i);
                }
            }
        }
    }
    // Two holes that share many faces say so once, with how many.
    let mut pairs: BTreeMap<(usize, usize), (u64, usize)> = BTreeMap::new();
    for (a, b, face) in shared {
        pairs.entry((a, b)).or_insert((face, 0)).1 += 1;
    }
    for ((a, b), (face, n)) in pairs {
        let id = |i: usize| holes.get(i).map_or(0, |(_, h)| h.id);
        let (of_a, of_b) = (id(a), id(b));
        let what = if n == 1 { format!("its face #{face} is") } else { format!("{n} of its faces (the first #{face}) are") };
        for (i, other) in [(a, of_b), (b, of_a)] {
            if let Some((_, hole)) = holes.get_mut(i)
                // One is enough: thousands of holes on one face must not list one another.
                && !hole.findings.iter().any(|f| f.kind == HoleFindingKind::SharedFace)
            {
                hole.findings.push(HoleFinding { kind: HoleFindingKind::SharedFace, detail: format!("{what} also listed by hole #{other}") });
            }
        }
    }
}

/// A hole on a part.
struct OnPart {
    /// The record that puts it there.
    id: u64,
    definition: u64,
    kind: Definition,
    part: u64,
}

/// How long the length units of the representations are that the file's solids are in.
enum Lengths {
    /// It has no solids.
    None,
    /// All the same, so many millimetres.
    One(f64),
    /// By face, the millimetres; `None` for a face in several that differ.
    Several(HashMap<u64, Option<f64>>),
    /// They differ, and there are too many faces to say which has which.
    TooMany,
}

/// What reading the holes of one file needs.
struct Book<'a> {
    ex: &'a Exchange,
    found: &'a Found<'a>,
    index: &'a Index,
    contexts: &'a mut dyn FnMut(u64) -> Vec<u64>,
    /// Hole definition → how many holes on parts are of it.
    uses: HashMap<u64, usize>,
    /// Part → the contexts of its shape.
    parts: HashMap<u64, Vec<u64>>,
    /// Context → its units.
    units: HashMap<u64, Units>,
    /// Part → the millimetres of its contexts' length unit, where they have one.
    part_mm: HashMap<u64, Option<f64>>,
    /// What [`Book::lengths_of_solids`] found, once it was asked for.
    lengths: Option<Lengths>,
    /// Representation → what [`Book::placement_in`] found there: many holes can be of one
    /// definition, whose representation can hold anything.
    placements: HashMap<u64, Option<(u64, Option<u64>)>>,
    face_work: usize,
    faces_cut: bool,
}

impl Book<'_> {
    /// The holes on parts, and what of the hole records puts none there.
    fn on_parts(&mut self) -> (Vec<OnPart>, Vec<String>) {
        let (ex, definitions) = (self.ex, &self.found.definitions);
        let (mut out, mut not_read) = (Vec::new(), Vec::new());
        // Definitions something uses: an occurrence, or a hole they are part of.
        let mut used: HashSet<u64> = HashSet::new();
        for (id, definition) in definitions {
            match definition {
                Definition::Counterbore | Definition::Spotface | Definition::Counterdrill => {
                    if let Some(e) = ex.get(*id) {
                        used.extend(step_ids(e).take(MAX_STEPS));
                    }
                }
                Definition::Compound => used.extend(self.members(*id)),
                _ => {}
            }
        }
        let of_a_hole = self.found.occurrences.iter().map(|id| (id, true));
        for (id, of_a_hole) in of_a_hole.chain(self.found.others.iter().map(|id| (id, false))) {
            let Some(e) = ex.get(*id) else { continue };
            let aspect = shape_aspect(e);
            let of = e
                .record("SHAPE_ASPECT_OCCURRENCE")
                .filter(|_| e.is_complex())
                .map_or_else(|| aspect.get(4), |p| p.first())
                .and_then(Param::as_ref_id);
            let known = of.and_then(|d| Some((d, *definitions.get(&d)?)));
            let Some((definition, kind)) = known else {
                // An occurrence of something that is no hole is none of this reader's business.
                if of_a_hole {
                    not_read.push(format!("{}: its definition is no hole this reader knows", called(ex, *id)));
                }
                continue;
            };
            used.insert(definition);
            if e.records.iter().any(|r| r.name.ends_with("_IN_ASSEMBLY")) {
                not_read.push(format!("{}: it is made through several parts of an assembly, which is not read", called(ex, *id)));
                continue;
            }
            match aspect.get(2).and_then(Param::as_ref_id).and_then(|shape| part(ex, shape)) {
                Some(part) => out.push(OnPart { id: *id, definition, kind, part }),
                None => not_read.push(format!("{}: it is not on the shape of a part", called(ex, *id))),
            }
        }
        // The form by profiles: the hole is a shape aspect of the part itself. One made of two
        // holes may leave that to them.
        for (id, kind) in definitions.iter().filter(|(_, k)| matches!(k, Definition::Profile | Definition::Compound)) {
            if used.contains(id) {
                continue;
            }
            let own = |id: u64| ex.get(id)?.record("SHAPE_ASPECT")?.get(2)?.as_ref_id().and_then(|shape| part(ex, shape));
            let members = if *kind == Definition::Compound { self.members(*id) } else { Vec::new() };
            if let Some(part) = own(*id).or_else(|| members.iter().find_map(|m| own(*m))) {
                used.insert(*id);
                out.push(OnPart { id: *id, definition: *id, kind: *kind, part });
            }
        }
        for id in definitions.keys().filter(|id| !used.contains(id)) {
            not_read.push(format!("{}: no part has this hole", called(ex, *id)));
        }
        for on in &out {
            *self.uses.entry(on.definition).or_default() += 1;
        }
        (out, not_read)
    }

    /// The hole on a part, as its records state it.
    fn hole(&mut self, on: &OnPart) -> Result<StatedHole, String> {
        let missing = || "its definition is missing".to_string();
        let e = self.ex.get(on.definition).ok_or_else(missing)?;
        let name = [on.id, on.definition].into_iter().map(|id| name_of(self.ex, id)).find(|n| !n.is_empty()).unwrap_or_default();
        let record = DEFINITIONS.iter().find(|(n, _)| e.has(n)).map_or("", |(n, _)| n);
        let mut hole = blank(on.id, name, record.to_string(), HoleKind::Simple);
        // The aspects whose faces are the hole's.
        let mut aspects = vec![on.id];
        match on.kind {
            Definition::Profile => profiles::round(self, on.definition, &mut hole),
            Definition::Compound => aspects.extend(profiles::compound(self, on.definition, &mut hole)?),
            _ => self.attributes(e, on, &mut hole),
        }
        let shared = self.uses.get(&on.definition).copied().unwrap_or(1);
        self.place(on, &aspects, shared, &mut hole);
        // A definition's faces, and its counterbores', are the hole's where no other hole is of
        // that definition.
        if on.definition != on.id && shared == 1 {
            aspects.push(on.definition);
            if matches!(on.kind, Definition::Counterbore | Definition::Spotface | Definition::Counterdrill) {
                aspects.extend(step_ids(e).take(MAX_STEPS));
            }
        }
        self.tie_faces(&aspects, &mut hole);
        self.compare_cylinders(on.part, &mut hole);
        if hole.diameter.is_none() && !hole.findings.iter().any(|f| f.kind == HoleFindingKind::NoUnit) {
            hole.find(HoleFindingKind::NotRead, "the file states no diameter for it");
        }
        Ok(hole)
    }

    /// The hole of a definition that holds its sizes as attributes.
    fn attributes(&self, e: &Entity, on: &OnPart, hole: &mut StatedHole) {
        // The attributes of the kind's own record, after the ones it inherits: name and
        // description, and the placement of a hole with a wider entry.
        let own = |record: &str, inherited: usize| own_attributes(e, record, inherited);
        // The depth, its tolerance, the diameter and its tolerance follow one another in all of them.
        let mut sizes = |p: &[Param], depth: usize| {
            hole.depth = self.size(p.get(depth), p.get(depth + 1), "depth", UnitKind::Length, &mut hole.findings);
            hole.diameter = self.size(p.get(depth + 2), p.get(depth + 3), "diameter", UnitKind::Length, &mut hole.findings);
        };
        // The standard has a depth for a blind hole and none for a through one.
        let ends = |p: &[Param], depth: usize, through: usize, hole: &mut StatedHole| {
            hole.through = p.get(through).and_then(Param::as_bool);
            match (hole.through, given(p.get(depth)).is_some()) {
                (Some(true), true) => hole.find(HoleFindingKind::Contradiction, "it is stated as a through hole and with a depth"),
                (Some(false), false) => hole.find(HoleFindingKind::Contradiction, "it is stated as a blind hole without a depth"),
                _ => {}
            }
        };
        match on.kind {
            Definition::Basic => {
                let p = own("BASIC_ROUND_HOLE", 2);
                sizes(p, 0);
                ends(p, 0, 5, hole);
            }
            Definition::Explicit => sizes(own("EXPLICIT_ROUND_HOLE", 2), 0),
            Definition::Counterbore | Definition::Spotface => {
                let p = own("COUNTERBORE_HOLE_DEFINITION", 3);
                sizes(p, 1);
                ends(p, 1, 5, hole);
                hole.kind = if on.kind == Definition::Spotface { HoleKind::Spotface } else { HoleKind::Counterbore };
                self.steps(e, hole);
            }
            Definition::Counterdrill => {
                let p = own("COUNTERDRILL_HOLE_DEFINITION", 3);
                sizes(p, 3);
                ends(p, 3, 7, hole);
                hole.kind = HoleKind::Counterdrill;
                self.steps(e, hole);
                let angle = self.size(p.get(1), p.get(2), "counterdrill angle", UnitKind::Angle, &mut hole.findings);
                hole.cone = Some(HoleCone { diameter: None, angle, depth: None, taper: None });
            }
            Definition::Countersink => {
                let p = own("COUNTERSINK_HOLE_DEFINITION", 3);
                sizes(p, 4);
                ends(p, 4, 8, hole);
                hole.kind = HoleKind::Countersink;
                let angle = self.size(p.first(), p.get(1), "countersink angle", UnitKind::Angle, &mut hole.findings);
                let diameter = self.size(p.get(2), p.get(3), "countersink diameter", UnitKind::Length, &mut hole.findings);
                hole.cone = Some(HoleCone { diameter, angle, depth: None, taper: None });
            }
            Definition::Profile | Definition::Compound => {}
        }
        self.bottom(on.definition, hole);
        if hole.through == Some(true) && hole.bottom.is_some() {
            hole.find(HoleFindingKind::Contradiction, "it is stated as a through hole and with a bottom");
        }
    }

    /// The wider holes at the entry, which the definition lists.
    fn steps(&self, e: &Entity, hole: &mut StatedHole) {
        let mut ids = step_ids(e);
        for id in ids.by_ref().take(MAX_STEPS) {
            let step = self.ex.get(id).filter(|s| s.has("EXPLICIT_ROUND_HOLE") || s.has("SPOTFACE_DEFINITION"));
            let Some(step) = step else {
                hole.find(HoleFindingKind::NotRead, format!("its counterbore #{id} is no EXPLICIT_ROUND_HOLE"));
                continue;
            };
            let p = own_attributes(step, "EXPLICIT_ROUND_HOLE", 2);
            let f = &mut hole.findings;
            let depth = self.size(p.first(), p.get(1), "counterbore depth", UnitKind::Length, f);
            let diameter = self.size(p.get(2), p.get(3), "counterbore diameter", UnitKind::Length, f);
            let spotface = if step.has("SPOTFACE_DEFINITION") { own_attributes(step, "SPOTFACE_DEFINITION", 7) } else { &[] };
            let spotface_radius = self.size(spotface.first(), spotface.get(1), "spotface radius", UnitKind::Length, f);
            hole.steps.push(HoleStep { diameter, depth, spotface_radius });
        }
        if ids.next().is_some() {
            hole.find(HoleFindingKind::NotRead, format!("it has more than {MAX_STEPS} counterbores: the rest are left out"));
        }
    }

    /// The bottom a `ROUND_HOLE_BOTTOM_CONDITION` gives the definition.
    fn bottom(&self, definition: u64, hole: &mut StatedHole) {
        let bottoms = Index::of(&self.index.bottoms, definition);
        let Some(p) = bottoms.first().and_then(|id| self.ex.get(*id)).and_then(|e| e.record("ROUND_HOLE_BOTTOM_CONDITION")) else { return };
        if bottoms.len() > 1 {
            hole.find(HoleFindingKind::Contradiction, format!("the file gives it {} bottoms: the first is read", bottoms.len()));
        }
        let kind = match p.get(1).and_then(Param::as_enum) {
            Some("FLAT") => BottomKind::Flat,
            Some("FLAT_WITH_RADIUS") => BottomKind::FlatWithRadius,
            Some("FLAT_WITH_TAPER") => BottomKind::FlatWithTaper,
            Some("SPHERICAL") => BottomKind::Spherical,
            Some("CONICAL") => BottomKind::Conical,
            _ => return hole.find(HoleFindingKind::NotRead, "the shape of its bottom is none the standard names"),
        };
        let mut value = |i: usize, what: &str, unit| self.size(p.get(i), None, what, unit, &mut hole.findings).map(|s| s.value);
        let bottom = HoleBottom {
            kind,
            radius: value(2, "bottom radius", UnitKind::Length),
            final_diameter: value(3, "final diameter of the bottom", UnitKind::Length),
            taper_angle: value(4, "taper angle of the bottom", UnitKind::Angle),
            tip_angle: value(5, "tip angle", UnitKind::Angle),
            tip_radius: value(6, "tip radius", UnitKind::Length),
        };
        hole.bottom = Some(bottom);
    }

    /// A size and its tolerance; `None` when the file gives none, or none with a unit.
    fn size(
        &self,
        value: Option<&Param>,
        tolerance: Option<&Param>,
        what: &str,
        unit: UnitKind,
        findings: &mut Vec<HoleFinding>,
    ) -> Option<HoleSize> {
        let v = match self.measure(value?.as_ref_id().or_else(|| given(value))?, unit) {
            Ok(v) if v > 0.0 => v,
            Ok(_) => {
                findings.push(finding(HoleFindingKind::NotRead, format!("its {what} is not a size above zero")));
                return None;
            }
            Err(why) => {
                findings.push(why.of(what));
                return None;
            }
        };
        let tolerance = self.tolerance(tolerance, what, unit, findings);
        Some(HoleSize { value: v, tolerance })
    }

    /// The tolerance of a size, in either form the standard has.
    fn tolerance(&self, of: Option<&Param>, what: &str, unit: UnitKind, findings: &mut Vec<HoleFinding>) -> Option<HoleTolerance> {
        let e = self.ex.get(of?.as_ref_id().or_else(|| given(of))?);
        if let Some(p) = e.and_then(|e| e.record("LIMITS_AND_FITS")) {
            let word = |i: usize| text(p.get(i)).to_string();
            return Some(HoleTolerance::Fit { form: word(0), zone: word(1), grade: word(2), source: word(3) });
        }
        let Some(p) = e.and_then(|e| e.record("TOLERANCE_VALUE")) else {
            findings.push(finding(HoleFindingKind::NotRead, format!("the tolerance of its {what} is no TOLERANCE_VALUE or LIMITS_AND_FITS")));
            return None;
        };
        let mut bound = |i: usize, which: &str| {
            let id = p.get(i).and_then(Param::as_ref_id).unwrap_or(0);
            self.measure(id, unit).map_err(|why| findings.push(why.of(&format!("{which} limit of the {what}")))).ok()
        };
        let (lower, upper) = (bound(0, "lower")?, bound(1, "upper")?);
        if lower > upper {
            findings.push(finding(HoleFindingKind::Contradiction, format!("the lower limit of its {what} is above the upper one")));
        }
        Some(HoleTolerance::Deviations { lower, upper })
    }

    /// The value of measure `#id` in millimetres or radians. Its unit is never guessed.
    fn measure(&self, id: u64, unit: UnitKind) -> Result<f64, Unmeasured> {
        let e = self.ex.get(id).ok_or(Unmeasured::NoMeasure)?;
        let named =
            e.records.iter().find(|r| r.name.ends_with("MEASURE_WITH_UNIT") && r.params.len() >= 2).map(|r| (r.params.first(), r.params.get(1)));
        // A simple representation item has its name first.
        let (value, of) = named.or_else(|| e.record("MEASURE_REPRESENTATION_ITEM").map(|p| (p.get(1), p.get(2)))).ok_or(Unmeasured::NoMeasure)?;
        let value = value.and_then(Param::as_f64).ok_or(Unmeasured::NoMeasure)?;
        let of = of.and_then(Param::as_ref_id).ok_or(Unmeasured::NoUnit(value))?;
        let per = match unit {
            UnitKind::Length => units::length_mm(self.ex, of),
            _ => units::angle_rad(self.ex, of),
        };
        let v = value * per.ok_or(Unmeasured::NoUnit(value))?;
        if v.is_finite() { Ok(v) } else { Err(Unmeasured::NoMeasure) }
    }

    /// Where the hole is: the placement of its own shape (`aspects`' first that has one), else its
    /// definition's.
    fn place(&mut self, on: &OnPart, aspects: &[u64], shared: usize, hole: &mut StatedHole) {
        let index = self.index;
        let own = aspects.iter().flat_map(|a| index.shapes(*a)).find_map(|r| self.placement_in(r));
        let definitions = match on.kind {
            Definition::Profile | Definition::Compound => None,
            _ => self.ex.get(on.definition).and_then(|e| definition_placement(e, on.kind)).and_then(|r| self.placement_in(r)),
        };
        let (at, context) = match (own, definitions) {
            (Some(own), _) => own,
            (None, Some(_)) if shared > 1 => {
                return hole.find(
                    HoleFindingKind::NoPosition,
                    format!("{shared} holes share its definition #{}, whose one position is not each of theirs", on.definition),
                );
            }
            (None, Some(definitions)) => definitions,
            (None, None) => return hole.find(HoleFindingKind::NoPosition, "the file does not say where it is"),
        };
        let Some(context) = context.filter(|c| self.contexts_of(on.part).contains(c)) else {
            return hole.find(HoleFindingKind::NoPosition, "its position is not given in the coordinates of the part's shape");
        };
        let units = self.units_of(context);
        match Reader::new(self.ex, units).placement(at) {
            Ok(p) => hole.placement = Some(HolePlacement { point: p.origin, axis: p.axis }),
            Err(why) => hole.find(HoleFindingKind::NoPosition, format!("its position cannot be read: {why}")),
        }
    }

    /// The contexts of the part's shape.
    fn contexts_of(&mut self, part: u64) -> &[u64] {
        self.parts.entry(part).or_insert_with(|| (self.contexts)(part))
    }

    fn units_of(&mut self, context: u64) -> Units {
        *self.units.entry(context).or_insert_with(|| units::context(self.ex, context).units)
    }

    /// How many millimetres a length unit of face `#face` of `part` is: that of the representation
    /// its solid is in, which need not be the part's first. `None` where it is not known.
    fn face_mm(&mut self, part: u64, face: u64) -> Option<f64> {
        let lengths = match self.lengths.take() {
            Some(lengths) => lengths,
            None => self.lengths_of_solids(),
        };
        let mm = match &lengths {
            Lengths::One(mm) => Some(*mm),
            Lengths::Several(by_face) => by_face.get(&face).copied().flatten(),
            Lengths::TooMany => None,
            // A face that is in no solid is in the units of its part, where that has one.
            Lengths::None => match self.part_mm.get(&part) {
                Some(mm) => *mm,
                None => {
                    let contexts = self.contexts_of(part).to_vec();
                    let mut all = contexts.into_iter().map(|context| self.units_of(context).len);
                    let mm = all.next().filter(|mm| all.all(|other| other == *mm));
                    self.part_mm.insert(part, mm);
                    mm
                }
            },
        };
        self.lengths = Some(lengths);
        mm
    }

    /// The length units of the representations that list the file's solids. Each solid's faces are
    /// gone through only where those differ.
    fn lengths_of_solids(&mut self) -> Lengths {
        let ex = self.ex;
        let solid = |item: &Param| item.as_ref_id().filter(|id| ex.get(*id).is_some_and(|e| is_solid_item(e.name())));
        let mut solids: Vec<(u64, f64)> = Vec::new();
        for e in ex.entities.values() {
            let Some((items, context)) = representation(e) else { continue };
            let mut items = items.iter().filter_map(solid).peekable();
            if items.peek().is_some() {
                let mm = context.map_or(1.0, |context| self.units_of(context).len);
                solids.extend(items.map(|item| (item, mm)));
            }
        }
        let Some(first) = solids.first().map(|(_, mm)| *mm) else { return Lengths::None };
        if solids.iter().all(|(_, mm)| *mm == first) {
            return Lengths::One(first);
        }
        // The work of this is not the holes'.
        let work = (std::mem::take(&mut self.face_work), std::mem::take(&mut self.faces_cut));
        let mut by_face: HashMap<u64, Option<f64>> = HashMap::new();
        let mut seen: HashMap<u64, HashSet<u64>> = HashMap::new();
        for (solid, mm) in solids {
            let seen = seen.entry(mm.to_bits()).or_default();
            let Some(e) = ex.get(solid).filter(|_| seen.insert(solid)) else { continue };
            let mut faces = Vec::new();
            for shells in e.params().iter().skip(1) {
                self.faces_of(shells, seen, &mut faces, 0);
            }
            for face in faces {
                by_face.entry(face).and_modify(|known| *known = known.filter(|known| *known == mm)).or_insert(Some(mm));
            }
        }
        let too_many = std::mem::replace(&mut self.faces_cut, work.1);
        self.face_work = work.0;
        if too_many { Lengths::TooMany } else { Lengths::Several(by_face) }
    }

    /// Says of each cylinder among the hole's faces that is as wide as none of the diameters the
    /// file states for the hole.
    fn compare_cylinders(&mut self, part: u64, hole: &mut StatedHole) {
        let ex = self.ex;
        let radius = |face: u64| {
            let surface = ex.get(ex.get(face)?.params().get(2)?.as_ref_id()?).filter(|s| s.name() == "CYLINDRICAL_SURFACE")?;
            surface.params().get(2)?.as_f64().filter(|r| *r > 0.0)
        };
        let radii: Vec<(u64, f64)> = hole.faces.iter().filter_map(|f| Some((*f, radius(*f)?))).collect();
        let stated: Vec<HoleSize> = hole.diameters().cloned().collect();
        if radii.is_empty() || stated.is_empty() {
            return;
        }
        let mut differing: Vec<(u64, f64)> = Vec::new();
        for (face, radius) in radii {
            let Some(mm) = self.face_mm(part, face) else { continue };
            let d = 2.0 * radius * mm;
            // The halves of one wall say so once.
            let said = differing.iter().any(|(_, other)| (other - d).abs() <= SAME_LENGTH_MM);
            if !said && differing.len() < MAX_STEPS && !stated.iter().any(|s| s.allows(d)) {
                differing.push((face, d));
            }
        }
        let diameters = stated.iter().map(|s| format!("{} mm", shown(s.value))).collect::<Vec<_>>().join(" and ");
        for (face, d) in differing {
            hole.find(
                HoleFindingKind::DiameterDiffers,
                format!("its cylinder, face #{face}, is {} mm wide, and the file states {diameters}", shown(d)),
            );
        }
    }

    /// The one `AXIS2_PLACEMENT_3D` of representation `#id`, and the representation's context.
    fn placement_in(&mut self, id: u64) -> Option<(u64, Option<u64>)> {
        let ex = self.ex;
        let look = || {
            let (items, context) = representation(ex.get(id)?)?;
            let mut placements = items.iter().filter_map(Param::as_ref_id).filter(|i| ex.get(*i).is_some_and(|e| e.name() == "AXIS2_PLACEMENT_3D"));
            let at = placements.next()?;
            placements.next().is_none().then_some((at, context))
        };
        *self.placements.entry(id).or_insert_with(look)
    }

    /// The faces the file ties to the hole: those of `aspects` and of the parts they are made of.
    fn tie_faces(&mut self, aspects: &[u64], hole: &mut StatedHole) {
        let mut seen: HashSet<u64> = HashSet::new();
        let mut deeper = false;
        for aspect in aspects {
            let composite = self.ex.get(*aspect).is_some_and(|e| e.is_complex() && e.has("COMPOSITE_SHAPE_ASPECT"));
            let parts = if composite { Index::of(&self.index.relates, *aspect) } else { &[] };
            for aspect in std::iter::once(aspect).chain(parts) {
                for item in Index::of(&self.index.usages, *aspect) {
                    deeper |= self.faces_of(item, &mut seen, &mut hole.faces, 0);
                }
                for shape in self.index.shapes(*aspect).collect::<Vec<_>>() {
                    for item in self.ex.get(shape).and_then(representation).map_or(&[][..], |(items, _)| items) {
                        deeper |= self.faces_of(item, &mut seen, &mut hole.faces, 0);
                    }
                }
            }
        }
        if deeper {
            hole.find(HoleFindingKind::NotRead, format!("faces of it are nested more than {MAX_FACE_DEPTH} deep: they are left out"));
        }
        if hole.faces.is_empty() {
            hole.find(HoleFindingKind::NoFace, "the file ties no face to it");
        }
    }

    /// The faces `item` is, or holds: a face, a shell, or a list or set of them. Whether some are
    /// nested deeper than is followed.
    fn faces_of(&mut self, item: &Param, seen: &mut HashSet<u64>, out: &mut Vec<u64>, depth: usize) -> bool {
        self.face_work += 1;
        if self.face_work > MAX_FACE_WORK {
            self.faces_cut = true;
            return false;
        }
        let ex = self.ex;
        let held = match item {
            Param::List(items) | Param::Typed(_, items) => items.as_slice(),
            Param::Ref(id) => {
                let Some(e) = ex.get(*id).filter(|_| seen.insert(*id)) else { return false };
                let one = |i: usize| e.params().get(i).map_or(&[][..], std::slice::from_ref);
                match e.name() {
                    "ADVANCED_FACE" | "FACE_SURFACE" => {
                        out.push(*id);
                        return false;
                    }
                    "ORIENTED_FACE" | "ORIENTED_OPEN_SHELL" | "ORIENTED_CLOSED_SHELL" => one(2),
                    "OPEN_SHELL" | "CLOSED_SHELL" | "CONNECTED_FACE_SET" | "CONNECTED_FACE_SUB_SET" => one(1),
                    _ => return false,
                }
            }
            _ => return false,
        };
        if depth >= MAX_FACE_DEPTH {
            return !held.is_empty();
        }
        let mut deeper = false;
        for item in held {
            deeper |= self.faces_of(item, seen, out, depth + 1);
        }
        deeper
    }

    /// The holes a `COMPOSITE_HOLE` is made of.
    fn members(&self, compound: u64) -> Vec<u64> {
        let shapes = Index::of(&self.index.properties, compound).iter();
        let aspects = shapes.flat_map(|shape| Index::of(&self.index.aspects, *shape));
        let composite = aspects.filter(|a| self.ex.get(**a).is_some_and(|e| e.has("COMPOSITE_SHAPE_ASPECT")));
        composite
            .flat_map(|a| Index::of(&self.index.relates, *a))
            .filter(|m| self.found.definitions.get(m) == Some(&Definition::Profile))
            .take(MAX_STEPS)
            .copied()
            .collect()
    }
}

/// Why a measure gives no value.
enum Unmeasured {
    /// It has this value and no unit that can be read.
    NoUnit(f64),
    NoMeasure,
}

impl Unmeasured {
    fn of(&self, what: &str) -> HoleFinding {
        match self {
            Unmeasured::NoUnit(v) => finding(HoleFindingKind::NoUnit, format!("its {what} ({v}) has no unit that can be read, so it is left out")),
            Unmeasured::NoMeasure => finding(HoleFindingKind::NotRead, format!("its {what} cannot be read")),
        }
    }
}

trait Findings {
    fn find(&mut self, kind: HoleFindingKind, detail: impl Into<String>);
}

impl Findings for StatedHole {
    fn find(&mut self, kind: HoleFindingKind, detail: impl Into<String>) {
        self.findings.push(finding(kind, detail));
    }
}

fn finding(kind: HoleFindingKind, detail: impl Into<String>) -> HoleFinding {
    HoleFinding { kind, detail: detail.into() }
}

/// A hole of which nothing is known yet.
fn blank(id: u64, name: String, record: String, kind: HoleKind) -> StatedHole {
    StatedHole {
        id,
        name,
        record,
        kind,
        diameter: None,
        depth: None,
        through: None,
        bottom: None,
        steps: Vec::new(),
        cone: None,
        taper: None,
        placement: None,
        faces: Vec::new(),
        findings: Vec::new(),
    }
}

/// A length to a micrometre, as a sentence says it.
fn shown(mm: f64) -> f64 {
    let rounded = (mm * 1e3).round() / 1e3;
    if rounded.is_finite() { rounded } else { mm }
}

/// `0` (an id no entity has) for something given that is no reference, so that it is said to be
/// unreadable; `None` for nothing given.
fn given(p: Option<&Param>) -> Option<u64> {
    p.filter(|p| !matches!(p, Param::Null | Param::Derived)).map(|_| 0)
}

fn text(p: Option<&Param>) -> &str {
    p.and_then(Param::as_str).map_or("", str::trim)
}

/// The attributes `record` adds to the `inherited` ones before it: a simple entity lists all in one
/// row, a complex one each record's own.
fn own_attributes<'a>(e: &'a Entity, record: &str, inherited: usize) -> &'a [Param] {
    if e.is_complex() { e.record(record).unwrap_or(&[]) } else { e.params().get(inherited..).unwrap_or(&[]) }
}

/// Name and description of a definition (`CHARACTERIZED_OBJECT`).
fn characterized(e: &Entity) -> &[Param] {
    own_attributes(e, "CHARACTERIZED_OBJECT", 0)
}

/// Name, description, shape and `product_definitional` of a shape aspect, and what a simple
/// subtype adds.
fn shape_aspect(e: &Entity) -> &[Param] {
    own_attributes(e, "SHAPE_ASPECT", 0)
}

/// The counterbores a definition lists: a list of them, or the one of a counterdrill.
fn step_ids(e: &Entity) -> impl Iterator<Item = u64> + '_ {
    let p = if e.is_complex() {
        ["COUNTERBORE_HOLE_DEFINITION", "COUNTERDRILL_HOLE_DEFINITION"].iter().find_map(|r| e.record(r)).unwrap_or(&[])
    } else {
        e.params().get(3..).unwrap_or(&[])
    };
    let first = p.first();
    first.and_then(Param::as_list).unwrap_or(&[]).iter().chain(first.filter(|p| p.as_ref_id().is_some())).filter_map(Param::as_ref_id)
}

/// The representation that holds a definition's placement.
fn definition_placement(e: &Entity, kind: Definition) -> Option<u64> {
    let p = match kind {
        Definition::Basic => own_attributes(e, "BASIC_ROUND_HOLE", 2).get(4),
        Definition::Explicit => own_attributes(e, "EXPLICIT_ROUND_HOLE", 2).get(4),
        _ => own_attributes(e, "EXPLICIT_COMPOSITE_HOLE", 2).first(),
    };
    p?.as_ref_id()
}

/// The items and the context of a representation, `SHAPE_REPRESENTATION_WITH_PARAMETERS` too.
fn representation(e: &Entity) -> Option<(&[Param], Option<u64>)> {
    let p = if e.is_complex() {
        e.record("REPRESENTATION")
            .or_else(|| e.records.iter().find(|r| r.name.contains("REPRESENTATION") && r.params.len() >= 3).map(|r| r.params.as_slice()))?
    } else {
        e.name().contains("REPRESENTATION").then_some(e.params())?
    };
    Some((p.get(1)?.as_list()?, p.get(2).and_then(Param::as_ref_id)))
}

/// The name the file gives a hole or its definition.
fn name_of(ex: &Exchange, id: u64) -> String {
    let Some(e) = ex.get(id) else { return String::new() };
    let first = if e.is_complex() {
        [e.record("SHAPE_ASPECT"), e.record("CHARACTERIZED_OBJECT")].into_iter().flatten().map(|p| text(p.first())).find(|t| !t.is_empty())
    } else {
        Some(text(e.params().first()))
    };
    first.unwrap_or("").chars().take(256).collect()
}

/// A hole in words: its name where it has one, its record and its id.
fn called(ex: &Exchange, id: u64) -> String {
    let record = ex.get(id).map_or("", |e| DEFINITIONS.iter().map(|(n, _)| *n).chain(OCCURRENCES).find(|n| e.has(n)).unwrap_or_else(|| e.name()));
    match name_of(ex, id) {
        name if name.is_empty() => format!("{record} #{id}"),
        name => format!("{record} #{id} \"{name}\""),
    }
}

#[cfg(test)]
#[path = "holes_tests.rs"]
mod tests;
