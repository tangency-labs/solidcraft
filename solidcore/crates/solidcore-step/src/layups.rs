//! The layups a STEP file describes for its composite parts (ISO 10303-242, the record names and
//! relations of its published schema, and the CAx-IF recommended practices for composite materials):
//! which ply lies where, of what material, how thick and at what angle to which direction, and the
//! areas with a rule of their own. [`read`] takes them from the parsed [`Exchange`]. Nothing is
//! worked out from the shape, and what the file leaves out stays out.
//!
//! A part is made from its tables (`MAKE_FROM_USAGE_OPTION`), and shares its
//! `PRODUCT_DEFINITION_FORMATION` with them. Two kinds of table are read:
//! - `PLY_LAMINATE_TABLE`, the part's plies: a chain of `NEXT_ASSEMBLY_USAGE_OCCURRENCE`s runs from
//!   the table to its first `PLY_LAMINATE_SEQUENCE_DEFINITION`, the layer on the base surface, and
//!   on from layer to layer. Each layer has its plies hanging from it in the same way.
//! - `THICKNESS_LAMINATE_TABLE`, the plies found in one zone: the chain runs through the plies
//!   themselves. Zones share plies, so a link says by its description which table it is of.
//!
//! The other kinds are named and not read. What each ply says of itself is read in [`plies`], and
//! the areas in [`areas`]. The counts a file states (`composite validation property`, the CAx-IF
//! practice for composite validation properties) are compared with what was read.
//!
//! Input is hostile: every reference is checked, a chain that comes back to itself ends there, and
//! the rows and the work are capped. Nothing here fails: what cannot be read is said in the findings
//! of the row, table or part it is of, or in [`FileLayups::not_read`] when there is none.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

pub use solidcore_record::step::layups::{
    AngleReference, AreaExtent, AreaPlace, ConstituentKind, LayupArea, LayupDocument, LayupFinding, LayupFindingKind, LayupMaterial, LayupPly,
    LayupTable, LayupTableKind, ReferenceKind, StatedCount, StatedLayup,
};

use crate::p21::{self, Entity, Exchange, Param};
use crate::read::Units;
use crate::units;

mod areas;
mod plies;

/// Most rows read from one file, in all its tables. A layer without a ply counts as one.
pub const MAX_ROWS: usize = 100_000;
/// Most areas read from one file.
pub const MAX_AREAS: usize = 100_000;
/// Most tables read from one file.
const MAX_TABLES: usize = 10_000;
/// Most references followed for a file's layups, in all.
const MAX_WORK: usize = 2_000_000;
/// Most lines of [`FileLayups::not_read`].
const MAX_NOTES: usize = 200;
/// Most characters of a name kept.
const MAX_NAME: usize = 256;
/// Most characters of a reason why something cannot be read.
const MAX_REASON: usize = 400;
/// Most counts read of what a file states for one part, table or layer.
const MAX_COUNTS: usize = 20;
/// Most categories read of one product.
const MAX_CATEGORIES: usize = 20;

/// The records that are a table; of a complex entity, the first here that it holds is what it is.
const TABLES: [(&str, LayupTableKind); 8] = [
    ("PLY_LAMINATE_TABLE", LayupTableKind::Plies),
    ("THICKNESS_LAMINATE_TABLE", LayupTableKind::Zone),
    ("PERCENTAGE_LAMINATE_TABLE", LayupTableKind::Percentage),
    ("COMPOSITE_ASSEMBLY_TABLE", LayupTableKind::Assembly),
    ("SMEARED_MATERIAL_DEFINITION", LayupTableKind::Smeared),
    ("ZONE_STRUCTURAL_MAKEUP", LayupTableKind::Unstated),
    ("PART_LAMINATE_TABLE", LayupTableKind::Unstated),
    ("LAMINATE_TABLE", LayupTableKind::Unstated),
];
/// A layer of a `PLY_LAMINATE_TABLE`.
const LAYER: &str = "PLY_LAMINATE_SEQUENCE_DEFINITION";
/// A layer of a `COMPOSITE_ASSEMBLY_TABLE`.
const ASSEMBLY_LAYER: &str = "COMPOSITE_ASSEMBLY_SEQUENCE_DEFINITION";
/// How the first edition of the standard gives a ply's direction.
const OLD_DIRECTIONS: [&str; 2] = ["LAID_DEFINED_TRANSFORMATION", "DRAPED_DEFINED_TRANSFORMATION"];
/// The name of the properties that hold what a reader can check itself by.
const VALIDATION: &str = "composite validation property";

/// What a file says of layups.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileLayups {
    /// The parts it describes one for, in the order of their ids. A layup the file ties to no part
    /// comes last, with no `part`.
    pub parts: Vec<StatedLayup>,
    /// What of its layup records is in none of them, one sentence each.
    pub not_read: Vec<String>,
}

impl FileLayups {
    /// The file describes no layup.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.not_read.is_empty()
    }
}

/// Whether the text of a file has a record this module reads: a quick look that saves parsing the
/// many files that have none.
#[must_use]
pub fn mentioned(text: &str) -> bool {
    let names: Vec<&str> = TABLES.iter().map(|(n, _)| *n).chain([LAYER, ASSEMBLY_LAYER]).chain(areas::RECORDS.iter().map(|(n, _)| *n)).collect();
    p21::names_any(text, &names)
}

/// Whether `e` is a layup's table or layer. What it is made of are plies, not the parts of an
/// assembly.
#[must_use]
pub fn holds_plies(e: &Entity) -> bool {
    e.records.iter().any(|r| [LAYER, ASSEMBLY_LAYER].contains(&r.name.as_str()) || TABLES.iter().any(|(t, _)| *t == r.name))
}

/// Whether this module reads the property `name` that `representation` gives, one of a ply or of a
/// table: an angle, the direction angles start from, a thickness or a stated count.
#[must_use]
pub fn reads_property(name: &str, representation: &Entity) -> bool {
    representation.has("PLY_ANGLE_REPRESENTATION")
        || representation.has("REINFORCEMENT_ORIENTATION_BASIS")
        || name.to_ascii_lowercase().contains("thickness")
        || states_counts(name)
}

/// Whether the property `name`, of a part or of a table, holds counts a reader can check itself by.
#[must_use]
pub fn states_counts(name: &str) -> bool {
    name.eq_ignore_ascii_case(VALIDATION)
}

/// Every layup `ex` describes.
#[must_use]
pub fn read(ex: &Exchange) -> FileLayups {
    let found = Found::scan(ex);
    if found.is_empty() {
        return FileLayups::default();
    }
    let index = Index::new(ex, &found);
    let mut book = Book::new(ex, &found, &index);
    let mut out = FileLayups::default();
    let mut layups: BTreeMap<Owner, StatedLayup> = BTreeMap::new();
    let mut tables: Vec<Chain> = Vec::new();
    for (id, (kind, record)) in &found.tables {
        if tables.len() >= MAX_TABLES {
            out.not_read.push(format!("the file has {} tables, and only the first {MAX_TABLES} are read", found.tables.len()));
            break;
        }
        tables.push(book.table(*id, *kind, record));
    }
    book.layers_left_over(&mut tables, &mut out.not_read);
    book.index_rows(&tables);
    for id in found.areas.iter().take(MAX_AREAS) {
        let (owner, area) = book.area(*id);
        layups.entry(owner).or_default().areas.push(area);
    }
    if found.areas.len() > MAX_AREAS {
        out.not_read.push(format!("the file has {} areas with a rule, and only the first {MAX_AREAS} are read", found.areas.len()));
    }
    let mut by_owner: BTreeMap<Owner, Vec<Chain>> = BTreeMap::new();
    for table in tables {
        layups.entry(table.owner).or_default();
        by_owner.entry(table.owner).or_default().push(table);
    }
    for (owner, layup) in &mut layups {
        let tables = by_owner.remove(owner).unwrap_or_default();
        if let Owner::Part(id) = owner {
            book.part_counts(*id, &tables, layup);
            layup.part = Some(*id);
        }
        layup.name = book.owner_name(*owner);
        layup.tables = tables.into_iter().map(|chain| chain.table).collect();
        if *owner == Owner::Unknown {
            layup.findings.push(finding(LayupFindingKind::NotTied, "the file does not say which part this layup is of"));
        }
    }
    out.parts = layups.into_values().collect();
    if book.work_done() {
        out.not_read.push("the layup's records refer to one another more often than is followed: some of it is missing".into());
    }
    if out.not_read.len() > MAX_NOTES {
        let more = out.not_read.len() - MAX_NOTES;
        out.not_read.truncate(MAX_NOTES);
        out.not_read.push(format!("and {more} more"));
    }
    out
}

/// What a layup is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    /// The `PRODUCT_DEFINITION` of a part.
    Part(u64),
    /// A `PRODUCT` with no definition but the layup's own.
    Product(u64),
    Unknown,
}

/// The layup records of a file, by what they are.
#[derive(Default)]
struct Found {
    tables: BTreeMap<u64, (LayupTableKind, &'static str)>,
    /// The layers of ply tables.
    layers: BTreeSet<u64>,
    /// The layers of assembly tables.
    assembly_layers: BTreeSet<u64>,
    areas: BTreeSet<u64>,
    /// A record that gives directions as the first edition does.
    old_directions: Option<&'static str>,
}

impl Found {
    fn scan(ex: &Exchange) -> Found {
        enum Is {
            Table,
            Layer,
            AssemblyLayer,
            Area,
            OldDirection(&'static str),
        }
        // Nearly every entity of a file is geometry or topology and is done with after this lookup.
        let mut names: HashMap<&str, Is> = HashMap::new();
        names.extend(TABLES.iter().map(|(n, _)| (*n, Is::Table)));
        names.extend(areas::RECORDS.iter().map(|(n, _)| (*n, Is::Area)));
        names.extend(OLD_DIRECTIONS.iter().map(|n| (*n, Is::OldDirection(n))));
        names.extend([(LAYER, Is::Layer), (ASSEMBLY_LAYER, Is::AssemblyLayer)]);
        let mut out = Found::default();
        for (id, e) in &ex.entities {
            for r in &e.records {
                match names.get(r.name.as_str()) {
                    Some(Is::Table) => {
                        if let Some((record, kind)) = TABLES.iter().find(|(n, _)| e.has(n)) {
                            out.tables.insert(*id, (*kind, record));
                        }
                    }
                    Some(Is::Layer) => {
                        out.layers.insert(*id);
                    }
                    Some(Is::AssemblyLayer) => {
                        out.assembly_layers.insert(*id);
                    }
                    Some(Is::Area) => {
                        out.areas.insert(*id);
                    }
                    Some(Is::OldDirection(name)) => out.old_directions = out.old_directions.or(Some(name)),
                    None => {}
                }
            }
        }
        out
    }

    fn is_empty(&self) -> bool {
        self.tables.is_empty() && self.layers.is_empty() && self.assembly_layers.is_empty() && self.areas.is_empty()
    }

    /// `#id` is a record of a layup itself, not a part, a ply or a material.
    fn is_own(&self, id: u64) -> bool {
        self.tables.contains_key(&id) || self.layers.contains(&id) || self.assembly_layers.contains(&id) || self.areas.contains(&id)
    }
}

/// A link of an assembly.
struct Link {
    id: u64,
    related: u64,
    description: String,
}

/// What refers to what among the records a layup uses.
#[derive(Default)]
struct Index {
    /// Definition → the links to what it holds (`NEXT_ASSEMBLY_USAGE_OCCURRENCE`).
    links: HashMap<u64, Vec<Link>>,
    /// Definition → what it is made from, and what is made from it (`MAKE_FROM_USAGE_OPTION`).
    made_from: HashMap<u64, Vec<u64>>,
    made_into: HashMap<u64, Vec<u64>>,
    /// Definition → every other one some relationship ties to it.
    related: HashMap<u64, Vec<u64>>,
    /// Anything a property is of → its `PROPERTY_DEFINITION`s and `PRODUCT_DEFINITION_SHAPE`s.
    properties: HashMap<u64, Vec<u64>>,
    /// Property → the representations given for it, and those given as a shape.
    representations: HashMap<u64, Vec<u64>>,
    shapes: HashMap<u64, Vec<u64>>,
    /// `PLY_ANGLE_REPRESENTATION` → the bases its angle is from.
    bases: HashMap<u64, Vec<u64>>,
    /// Shape of an area → its shape aspects.
    aspects: HashMap<u64, Vec<u64>>,
    /// Shape aspect → what its geometric item usages identify, with the representation it is in.
    usages: HashMap<u64, Vec<(Option<u64>, Param)>>,
    /// Definition → the documents that apply to it.
    documents: HashMap<u64, Vec<u64>>,
    /// Product → its categories, in lower case with underscores.
    categories: HashMap<u64, Vec<String>>,
    /// Definition → the name a `NAME_ATTRIBUTE` gives it.
    names: HashMap<u64, String>,
    /// Guide curve → the other items of the representations that list it.
    curve_settings: HashMap<u64, Vec<u64>>,
    /// Formation → the definition of the part it is of: the first with a shape, else the first.
    parts: HashMap<u64, u64>,
}

impl Index {
    fn new(ex: &Exchange, found: &Found) -> Index {
        let mut out = Index::default();
        let id_at = |p: &[Param], i: usize| p.get(i).and_then(Param::as_ref_id);
        let area_shape = |shape: u64| {
            let of = ex.get(shape).and_then(|s| id_at(s.record("PRODUCT_DEFINITION_SHAPE").or_else(|| s.record("PROPERTY_DEFINITION"))?, 2));
            of.is_some_and(|of| found.areas.contains(&of))
        };
        for (id, e) in &ex.entities {
            if let Some(p) = relationship(e) {
                if let (Some(relating), Some(related)) = (id_at(p, 3), id_at(p, 4)) {
                    if e.has("NEXT_ASSEMBLY_USAGE_OCCURRENCE") {
                        out.links.entry(relating).or_default().push(Link { id: *id, related, description: name(p.get(2)) });
                    } else if e.has("MAKE_FROM_USAGE_OPTION") {
                        out.made_from.entry(relating).or_default().push(related);
                        out.made_into.entry(related).or_default().push(relating);
                    }
                    out.related.entry(relating).or_default().push(related);
                    out.related.entry(related).or_default().push(relating);
                }
                continue;
            }
            if let Some(p) =
                inherited(e, &["PLY_ORIENTATION_ANGLE", "LAID_ORIENTATION_ANGLE", "DRAPED_ORIENTATION_ANGLE"], "REPRESENTATION_RELATIONSHIP")
            {
                if let (Some(basis), Some(angle)) = (id_at(p, 2), id_at(p, 3)) {
                    out.bases.entry(angle).or_default().push(basis);
                }
                continue;
            }
            for r in &e.records {
                let p = r.params.as_slice();
                match r.name.as_str() {
                    "PROPERTY_DEFINITION" | "PRODUCT_DEFINITION_SHAPE" => {
                        if let Some(of) = id_at(p, 2) {
                            out.properties.entry(of).or_default().push(*id);
                        }
                    }
                    "PROPERTY_DEFINITION_REPRESENTATION" | "SHAPE_DEFINITION_REPRESENTATION" => {
                        if let (Some(property), Some(representation)) = (id_at(p, 0), id_at(p, 1)) {
                            let to = if e.has("SHAPE_DEFINITION_REPRESENTATION") { &mut out.shapes } else { &mut out.representations };
                            to.entry(property).or_default().push(representation);
                        }
                    }
                    "SHAPE_ASPECT" | "COMPOSITE_SHAPE_ASPECT" | "COMPOSITE_GROUP_SHAPE_ASPECT" | "CONTINUOUS_SHAPE_ASPECT" => {
                        // Only the aspects of an area's own shape are asked for.
                        if let Some(shape) = id_at(p, 2).filter(|shape| area_shape(*shape)) {
                            out.aspects.entry(shape).or_default().push(*id);
                        }
                    }
                    "GEOMETRIC_ITEM_SPECIFIC_USAGE" | "ITEM_IDENTIFIED_REPRESENTATION_USAGE" => {
                        if let (Some(of), Some(item)) = (id_at(p, 2), p.get(4)) {
                            out.usages.entry(of).or_default().push((id_at(p, 3), item.clone()));
                        }
                    }
                    "APPLIED_DOCUMENT_REFERENCE" => {
                        // A complex instance keeps the document in its supertype's record.
                        let (document, items) = match e.record("DOCUMENT_REFERENCE") {
                            Some(supertype) => (id_at(supertype, 0), p.first()),
                            None => (id_at(p, 0), p.get(2)),
                        };
                        for of in items.and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_ref_id) {
                            out.documents.entry(of).or_default().extend(document);
                        }
                    }
                    "PRODUCT_RELATED_PRODUCT_CATEGORY" => {
                        let (category, products) = match e.record("PRODUCT_CATEGORY") {
                            Some(supertype) => (supertype.first(), p.first()),
                            None => (p.first(), p.get(2)),
                        };
                        let category = name(category).to_ascii_lowercase().replace([' ', '-'], "_");
                        for of in products.and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_ref_id) {
                            let known = out.categories.entry(of).or_default();
                            if known.len() < MAX_CATEGORIES && !known.contains(&category) {
                                known.push(category.clone());
                            }
                        }
                    }
                    "NAME_ATTRIBUTE" => {
                        if let Some(of) = id_at(p, 1) {
                            out.names.entry(of).or_insert_with(|| name(p.first()));
                        }
                    }
                    "REPRESENTATION" => {
                        let items = p.get(1).and_then(Param::as_list).unwrap_or(&[]);
                        if let Some(curve) = items.iter().filter_map(Param::as_ref_id).find(|i| ex.get(*i).is_some_and(|e| e.has("CURVE_11"))) {
                            let others = items.iter().filter_map(Param::as_ref_id).filter(|i| *i != curve);
                            out.curve_settings.entry(curve).or_default().extend(others);
                        }
                    }
                    _ => {}
                }
            }
        }
        let has_shape = |id: &u64| Self::of(&out.properties, *id).iter().any(|p| ex.get(*p).is_some_and(|e| e.has("PRODUCT_DEFINITION_SHAPE")));
        let mut parts: HashMap<u64, (bool, u64)> = HashMap::new();
        for (id, e) in &ex.entities {
            let Some(formation) = definition(e).and_then(|p| id_at(p, 2)).filter(|_| !found.is_own(*id) && !is_specification(e)) else { continue };
            let shaped = has_shape(id);
            let entry = parts.entry(formation).or_insert((shaped, *id));
            if shaped && !entry.0 {
                *entry = (shaped, *id);
            }
        }
        out.parts = parts.into_iter().map(|(formation, (_, part))| (formation, part)).collect();
        out
    }

    fn of<T>(map: &HashMap<u64, Vec<T>>, id: u64) -> &[T] {
        map.get(&id).map_or(&[], Vec::as_slice)
    }
}

/// A table, and what is only needed while its file is read.
struct Chain {
    table: LayupTable,
    owner: Owner,
    formation: Option<u64>,
    /// The entity id of each of its layers.
    layers: Vec<u64>,
}

/// What reading the layups of one file needs.
struct Book<'a> {
    ex: &'a Exchange,
    found: &'a Found,
    index: &'a Index,
    /// References followed so far.
    work: usize,
    rows: usize,
    /// What each constituent says of itself.
    facts: HashMap<u64, Rc<plies::Facts>>,
    references: HashMap<u64, Result<AngleReference, String>>,
    /// The units of each representation context asked for; `None` when it gives none of length.
    units: HashMap<u64, Option<Units>>,
    /// The descriptions of the file's tables, which links of zone tables name them by.
    descriptions: HashSet<String>,
    /// Layers some table's chain has.
    reached: HashSet<u64>,
    /// Where a layer, a ply or a table is, for the areas that are tied to one.
    places: areas::Rows,
}

impl<'a> Book<'a> {
    fn new(ex: &'a Exchange, found: &'a Found, index: &'a Index) -> Book<'a> {
        let mut book = Book {
            ex,
            found,
            index,
            work: 0,
            rows: 0,
            facts: HashMap::new(),
            references: HashMap::new(),
            units: HashMap::new(),
            descriptions: HashSet::new(),
            reached: HashSet::new(),
            places: areas::Rows::default(),
        };
        book.descriptions = found.tables.keys().map(|id| book.description(*id)).filter(|d| !d.is_empty()).collect();
        book
    }

    /// Count `n` more references followed; false once there are too many.
    fn spend(&mut self, n: usize) -> bool {
        self.work = self.work.saturating_add(n);
        !self.work_done()
    }

    fn work_done(&self) -> bool {
        self.work > MAX_WORK
    }

    fn definition(&self, id: u64) -> Option<&'a [Param]> {
        definition(self.ex.get(id)?)
    }

    /// The units of representation context `#id`; `None` when it gives none of length.
    fn units(&mut self, id: u64) -> Option<Units> {
        let ex = self.ex;
        *self.units.entry(id).or_insert_with(|| units::length_unit_note(ex, id).is_none().then(|| units::context(ex, id).units))
    }

    /// `#id` is the definition of a part that a layup can be of.
    fn is_part(&self, id: u64) -> bool {
        self.formation(id).and_then(|f| self.index.parts.get(&f)) == Some(&id)
    }

    fn description(&self, id: u64) -> String {
        name(self.definition(id).and_then(|p| p.get(1)))
    }

    fn formation(&self, id: u64) -> Option<u64> {
        self.definition(id)?.get(2)?.as_ref_id()
    }

    /// Number and name of the product `#id` is a definition of.
    fn product(&self, id: u64) -> Option<(u64, &'a [Param])> {
        self.product_of(self.formation(id)?)
    }

    fn product_of(&self, formation: u64) -> Option<(u64, &'a [Param])> {
        let f = self.ex.get(formation)?;
        let known = ["PRODUCT_DEFINITION_FORMATION", "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE"];
        let product = known.iter().find_map(|n| f.record(n).filter(|p| p.len() >= 3))?.get(2)?.as_ref_id()?;
        Some((product, self.ex.get(product)?.record("PRODUCT")?))
    }

    /// The name of a table, a layer or an area: its own, else its id.
    fn own_name(&self, id: u64) -> String {
        match self.index.names.get(&id) {
            Some(given) if !given.is_empty() => given.clone(),
            _ => name(self.definition(id).and_then(|p| p.first())),
        }
    }

    /// The name of a part, a ply or a document: its product's, else its product's number, else its
    /// own.
    fn product_name(&self, id: u64) -> String {
        let of_product = self.product(id).and_then(|(_, p)| [name(p.get(1)), name(p.first())].into_iter().find(|n| !n.is_empty()));
        of_product.unwrap_or_else(|| self.own_name(id))
    }

    fn owner_name(&self, owner: Owner) -> String {
        match owner {
            Owner::Part(id) => self.product_name(id),
            Owner::Product(id) => {
                let p = self.ex.get(id).and_then(|e| e.record("PRODUCT")).unwrap_or(&[]);
                [name(p.get(1)), name(p.first())].into_iter().find(|n| !n.is_empty()).unwrap_or_default()
            }
            Owner::Unknown => String::new(),
        }
    }

    /// A table, a layer or a ply in words.
    fn called(&self, id: u64) -> String {
        let own = if self.found.is_own(id) { self.own_name(id) } else { self.product_name(id) };
        if own.is_empty() { format!("#{id}") } else { format!("\"{own}\" (#{id})") }
    }

    fn owner_of_formation(&self, formation: Option<u64>) -> Owner {
        let Some(formation) = formation else { return Owner::Unknown };
        match self.index.parts.get(&formation) {
            Some(part) => Owner::Part(*part),
            None => self.product_of(formation).map_or(Owner::Unknown, |(product, _)| Owner::Product(product)),
        }
    }

    /// One table, its rows in the order of its chain.
    fn table(&mut self, id: u64, kind: LayupTableKind, record: &str) -> Chain {
        let made = Index::of(&self.index.made_into, id).iter().find(|part| self.definition(**part).is_some() && !self.found.is_own(**part));
        let formation = self.formation(id);
        let mut chain = Chain {
            table: LayupTable {
                id,
                name: self.own_name(id),
                description: self.description(id),
                kind,
                record: record.to_string(),
                layers: 0,
                plies: Vec::new(),
                counts: Vec::new(),
                findings: Vec::new(),
            },
            owner: made.map_or_else(|| self.owner_of_formation(formation), |part| Owner::Part(*part)),
            formation,
            layers: Vec::new(),
        };
        if kind.is_read() {
            let rosettes = self.rosettes(id);
            self.follow(&mut chain, &rosettes);
        } else {
            let what = match kind {
                LayupTableKind::Percentage => "a table of percentages",
                LayupTableKind::Assembly => "a table of a composite assembly, with its cores",
                LayupTableKind::Smeared => "one material that stands for all plies",
                _ => "a table the file does not say the kind of",
            };
            chain.find(LayupFindingKind::TableNotRead, format!("{record} is {what}, which is not read yet"));
        }
        self.table_counts(&mut chain);
        chain
    }

    /// The rows of `chain`'s table, layer by layer.
    fn follow(&mut self, chain: &mut Chain, rosettes: &HashSet<u64>) {
        let table = chain.table.id;
        let mut at = table;
        let mut seen: HashSet<u64> = HashSet::from([table]);
        // Whether the chain runs through layers with plies on them, rather than through the plies.
        let first = Index::of(&self.index.links, table);
        let by_layers = chain.table.kind == LayupTableKind::Plies || first.iter().any(|link| self.found.layers.contains(&link.related));
        loop {
            let (mut next, mut others, mut missing) = (Vec::new(), Vec::new(), None);
            let links = Index::of(&self.index.links, at);
            if !self.spend(links.len() + 1) {
                chain.find(LayupFindingKind::TooMany, "the chain is longer than is followed: the rest is left out".into());
                return;
            }
            for link in links {
                let related = link.related;
                if self.found.layers.contains(&related) {
                    next.push(link);
                } else if self.definition(related).is_none() {
                    missing = missing.or(Some(related));
                } else if !self.found.is_own(related) && !self.ex.get(related).is_some_and(is_specification) {
                    others.push(link);
                }
            }
            if !by_layers {
                next = self.of_this_zone(&chain.table.description, others);
                others = Vec::new();
            }
            others.dedup_by_key(|link| link.related);
            next.sort_by_key(|link| (link.related, link.id));
            next.dedup_by_key(|link| link.related);
            if at != table && by_layers {
                let name = self.own_name(at);
                for link in &others {
                    if !self.add_row(chain, link.related, name.clone(), rosettes) {
                        return;
                    }
                }
                if !self.layer_done(chain, at, others.len()) {
                    return;
                }
            } else if by_layers && next.is_empty() && !others.is_empty() {
                let n = others.len();
                let detail = format!("{} on the table itself and not on a {LAYER}, so the file gives no order", some(n, "ply hangs", "plies hang"));
                return chain.find(LayupFindingKind::BrokenChain, detail);
            }
            if let Some(missing) = missing {
                chain.find(LayupFindingKind::BrokenChain, format!("after {} comes #{missing}, which is not in the file", self.called(at)));
            }
            let link = match next.as_slice() {
                [link] => link,
                [] => {
                    if at == table && missing.is_none() {
                        chain.find(LayupFindingKind::BrokenChain, "nothing follows the table: it has no first layer".into());
                    }
                    return;
                }
                [first, ..] => {
                    let (n, first) = (next.len(), self.called(first.related));
                    let detail = format!("{n} follow {}, {first} among them, and the file does not say which is next", self.called(at));
                    return chain.find(LayupFindingKind::BrokenChain, detail);
                }
            };
            at = link.related;
            if !seen.insert(at) {
                let detail = format!("the chain comes back to {}, so it has no end", self.called(at));
                return chain.find(LayupFindingKind::BrokenChain, detail);
            }
            chain.table.layers += 1;
            chain.layers.push(at);
            if by_layers {
                self.reached.insert(at);
            } else if !self.add_row(chain, at, String::new(), rosettes) {
                return;
            }
        }
    }

    /// Of the constituents that follow one in a zone's chain, those of the zone's own chain: the
    /// links that carry the table's description, else those that carry no other table's.
    fn of_this_zone(&self, description: &str, links: Vec<&'a Link>) -> Vec<&'a Link> {
        let links: Vec<&Link> = links.into_iter().filter(|link| !self.is_piece(link.related)).collect();
        if !description.is_empty() && links.iter().any(|link| link.description == description) {
            return links.into_iter().filter(|link| link.description == description).collect();
        }
        links.into_iter().filter(|link| link.description == description || !self.descriptions.contains(&link.description)).collect()
    }

    /// Count one more row of `chain`'s table; false once the file has too many.
    fn has_room(&mut self, chain: &mut Chain) -> bool {
        if self.rows >= MAX_ROWS {
            chain.find(LayupFindingKind::TooMany, format!("the file has more than {MAX_ROWS} rows in its tables: the rest are left out"));
            return false;
        }
        self.rows += 1;
        true
    }

    /// Add `#id` to the table's last layer; false once there are too many rows.
    fn add_row(&mut self, chain: &mut Chain, id: u64, layer_name: String, rosettes: &HashSet<u64>) -> bool {
        if !self.has_room(chain) {
            return false;
        }
        let row = self.row(id, chain.table.layers, layer_name, rosettes);
        chain.table.plies.push(row);
        true
    }

    /// Layer `#id` of the chain has `rows` rows: say when that is none, or not what the file states.
    /// False once there are too many rows.
    fn layer_done(&mut self, chain: &mut Chain, id: u64, rows: usize) -> bool {
        if rows == 0 {
            if !self.has_room(chain) {
                return false;
            }
            chain.find(LayupFindingKind::EmptyLayer, format!("layer {} has no ply", self.called(id)));
        }
        let from = chain.table.plies.len().saturating_sub(rows);
        let plies = chain.table.plies.get(from..).unwrap_or(&[]).iter().filter(|p| p.kind == ConstituentKind::Ply).count();
        if let Some((what, stated)) = self.stated_counts(id).into_iter().find(|(what, _)| *what == "plies")
            && let (_, Some(differs)) = compared(what, stated, Some(plies), Some(rows))
        {
            chain.find(LayupFindingKind::CountDiffers, format!("layer {}: {differs}", self.called(id)));
        }
        true
    }

    /// Say of each layer no chain has that its table's chain breaks before it.
    fn layers_left_over(&self, tables: &mut [Chain], not_read: &mut Vec<String>) {
        let mut left: BTreeMap<Option<u64>, (u64, usize)> = BTreeMap::new();
        for id in self.found.layers.iter().filter(|id| !self.reached.contains(id)) {
            left.entry(self.formation(*id)).or_insert((*id, 0)).1 += 1;
        }
        let mut first_of: HashMap<u64, usize> = HashMap::new();
        for (i, chain) in tables.iter().enumerate().filter(|(_, c)| c.table.kind == LayupTableKind::Plies) {
            if let Some(formation) = chain.formation {
                first_of.entry(formation).or_insert(i);
            }
        }
        for (formation, (first, n)) in left {
            let table = formation.and_then(|f| first_of.get(&f)).and_then(|i| tables.get_mut(*i));
            let layers = some(n, "layer", "layers");
            let first = self.called(first);
            match table {
                // A chain cut short by a limit has said so.
                Some(chain) if chain.table.findings.iter().any(|f| f.kind == LayupFindingKind::TooMany) => {}
                Some(chain) => {
                    let detail = format!("{layers} of the part {} not in the chain: {first}{}", are(n), and_more(n));
                    chain.find(LayupFindingKind::BrokenChain, detail);
                }
                None => not_read.push(format!("{layers} {} in no table: {first}{}", are(n), and_more(n))),
            }
        }
        if let Some(first) = self.found.assembly_layers.first()
            && !self.found.tables.values().any(|(kind, _)| *kind == LayupTableKind::Assembly)
        {
            let n = self.found.assembly_layers.len();
            not_read.push(format!(
                "{} of a composite assembly {} in no table: {}{}",
                some(n, "layer", "layers"),
                are(n),
                self.called(*first),
                and_more(n)
            ));
        }
    }

    /// The counts the file states for `#id`: what is counted, and how many.
    fn stated_counts(&mut self, id: u64) -> Vec<(&'static str, i64)> {
        const COUNTED: [(&str, &str); 7] = [
            ("number of tables", "tables"),
            ("number of sequences", "sequences"),
            ("number of plies", "plies"),
            ("number of cores", "cores"),
            ("number of materials", "materials"),
            ("number of orientations", "orientations"),
            ("number of rosettes", "rosettes"),
        ];
        let mut out: Vec<(&'static str, i64)> = Vec::new();
        for (property, representation) in self.representations_of(id) {
            if !states_counts(&self.property_name(property)) {
                continue;
            }
            for item in self.items(representation) {
                let Some(e) = self.ex.get(item).filter(|e| e.has("INTEGER_REPRESENTATION_ITEM")) else { continue };
                let (label, value) = if e.is_complex() {
                    let literal = e.record("LITERAL_NUMBER").or_else(|| e.record("INT_LITERAL")).filter(|p| !p.is_empty());
                    (e.record("REPRESENTATION_ITEM").and_then(<[Param]>::first), literal.and_then(<[Param]>::first))
                } else {
                    (e.params().first(), e.params().get(1))
                };
                let label = name(label).to_ascii_lowercase();
                let Some((_, what)) = COUNTED.iter().find(|(n, _)| *n == label) else { continue };
                if let Some(stated) = value.and_then(Param::as_i64)
                    && out.len() < MAX_COUNTS
                    && !out.contains(&(*what, stated))
                {
                    out.push((*what, stated));
                }
            }
        }
        out
    }

    /// Compare the counts the file states for a table with its rows.
    fn table_counts(&mut self, chain: &mut Chain) {
        for (what, stated) in self.stated_counts(chain.table.id) {
            let is_read = chain.table.kind.is_read();
            let plies = &chain.table.plies;
            let (read, also) = match what {
                "sequences" => (Some(chain.table.layers), None),
                "plies" => (Some(count(plies, ConstituentKind::Ply)), Some(plies.len())),
                "cores" => (Some(count(plies, ConstituentKind::Core)), None),
                "materials" => (materials(plies.iter()), None),
                "orientations" => (orientations(plies.iter()), None),
                "rosettes" => (rosettes(plies.iter()), None),
                _ => (None, None),
            };
            let (count, differs) = compared(what, stated, read.filter(|_| is_read), also.filter(|_| is_read));
            chain.table.counts.push(count);
            if let Some(detail) = differs {
                chain.find(LayupFindingKind::CountDiffers, detail);
            }
        }
    }

    /// Compare the counts the file states for a part with all its tables.
    fn part_counts(&mut self, part: u64, tables: &[Chain], layup: &mut StatedLayup) {
        let is_read = tables.iter().all(|c| c.table.kind.is_read());
        let of_part: Vec<&LayupTable> = tables.iter().map(|c| &c.table).filter(|t| t.kind == LayupTableKind::Plies).collect();
        // The part's own table has every ply; the zones' tables repeat them.
        let whole: Vec<&LayupTable> = if of_part.is_empty() { tables.iter().map(|c| &c.table).collect() } else { of_part.clone() };
        let rows = || whole.iter().flat_map(|t| &t.plies);
        let number = |kind: Option<ConstituentKind>| {
            let of_kind = rows().filter(|p| kind.is_none_or(|k| p.kind == k));
            if of_part.is_empty() { of_kind.map(|p| p.id).collect::<HashSet<u64>>().len() } else { of_kind.count() }
        };
        for (what, stated) in self.stated_counts(part) {
            let (read, also) = match what {
                "tables" => (Some(tables.len()), Some(tables.iter().filter(|c| is_of_whole_part(c.table.kind)).count())),
                _ if !is_read => (None, None),
                "sequences" => {
                    (Some(tables.iter().flat_map(|c| &c.layers).filter(|id| self.found.layers.contains(id)).collect::<HashSet<_>>().len()), None)
                }
                "plies" => (Some(number(Some(ConstituentKind::Ply))), Some(number(None))),
                "cores" => (Some(number(Some(ConstituentKind::Core))), None),
                "materials" => (materials(rows()), None),
                "orientations" => (orientations(rows()), None),
                "rosettes" => (rosettes(rows()), None),
                _ => (None, None),
            };
            let (count, differs) = compared(what, stated, read, also);
            layup.counts.push(count);
            if let Some(detail) = differs {
                layup.findings.push(finding(LayupFindingKind::CountDiffers, detail));
            }
        }
    }

    fn property_name(&self, property: u64) -> String {
        let e = self.ex.get(property);
        name(e.and_then(|e| e.record("PROPERTY_DEFINITION").or_else(|| Some(e.params()))).and_then(<[Param]>::first))
    }

    /// The representations given for the properties of `#id` and of its shape, each with its
    /// property, but those of the shape itself.
    fn representations_of(&mut self, id: u64) -> Vec<(u64, u64)> {
        let index = self.index;
        let own = Index::of(&index.properties, id);
        let of_shape = own.iter().flat_map(|p| Index::of(&index.properties, *p));
        let mut out = Vec::new();
        for property in own.iter().chain(of_shape) {
            let given = Index::of(&index.representations, *property);
            if !self.spend(given.len() + 1) {
                break;
            }
            out.extend(given.iter().map(|r| (*property, *r)));
        }
        out
    }

    /// The items of representation `#id`.
    fn items(&mut self, id: u64) -> Vec<u64> {
        let items = self.ex.get(id).and_then(representation).map_or(&[][..], |(items, _)| items);
        if !self.spend(items.len()) {
            return Vec::new();
        }
        items.iter().filter_map(Param::as_ref_id).collect()
    }
}

impl Chain {
    fn find(&mut self, kind: LayupFindingKind, detail: String) {
        self.table.findings.push(LayupFinding { kind, detail });
    }
}

fn is_of_whole_part(kind: LayupTableKind) -> bool {
    matches!(kind, LayupTableKind::Plies | LayupTableKind::Assembly)
}

fn count(plies: &[LayupPly], kind: ConstituentKind) -> usize {
    plies.iter().filter(|p| p.kind == kind).count()
}

/// How many materials `plies` are made of, by name; `None` when one has none.
fn materials<'p>(plies: impl Iterator<Item = &'p LayupPly>) -> Option<usize> {
    let mut out: HashSet<String> = HashSet::new();
    for ply in plies {
        let m = ply.material.as_ref()?;
        out.insert([&m.name, &m.number].into_iter().find(|n| !n.is_empty()).cloned().unwrap_or_else(|| format!("#{}", m.id)));
    }
    Some(out.len())
}

/// How many angles `plies` have; `None` when one has none.
fn orientations<'p>(plies: impl Iterator<Item = &'p LayupPly>) -> Option<usize> {
    let mut out: HashSet<i64> = HashSet::new();
    for ply in plies.filter(|p| p.kind == ConstituentKind::Ply) {
        // A thousandth of a degree is far below what a ply is laid to.
        out.insert((ply.angle?.to_degrees() * 1e3).round() as i64);
    }
    Some(out.len())
}

/// How many directions the angles of `plies` start from; `None` when one names none.
fn rosettes<'p>(plies: impl Iterator<Item = &'p LayupPly>) -> Option<usize> {
    let mut out: HashSet<u64> = HashSet::new();
    for ply in plies.filter(|p| p.kind == ConstituentKind::Ply) {
        out.insert(ply.reference.as_ref()?.id);
    }
    Some(out.len())
}

/// A stated count beside the one read, and what to say when they differ. `also`: another way to
/// count that a file may mean and that is no fault.
fn compared(what: &str, stated: i64, read: Option<usize>, also: Option<usize>) -> (StatedCount, Option<String>) {
    let is = |n: Option<usize>| n.and_then(|n| i64::try_from(n).ok()) == Some(stated);
    let differs = read.filter(|_| !is(read) && !is(also)).map(|n| {
        let was = if n == 1 { "was" } else { "were" };
        format!("the file states {stated} {what}, and {n} {was} read")
    });
    (StatedCount { what: what.to_string(), stated, read }, differs)
}

fn finding(kind: LayupFindingKind, detail: impl Into<String>) -> LayupFinding {
    LayupFinding { kind, detail: detail.into() }
}

/// `n` of something in words.
fn some(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn are(n: usize) -> &'static str {
    if n == 1 { "is" } else { "are" }
}

/// What to add to the first of `n`.
fn and_more(n: usize) -> String {
    if n > 1 { format!(" and {} more", n - 1) } else { String::new() }
}

/// A text of the file without the blanks around it, cut to [`MAX_NAME`] characters.
fn name(p: Option<&Param>) -> String {
    p.and_then(Param::as_str).map_or("", str::trim).chars().take(MAX_NAME).collect()
}

/// What `e` is, for a message: the name of its record, cut to [`MAX_NAME`] characters.
fn record_name(e: &Entity) -> String {
    e.name().chars().take(MAX_NAME).collect()
}

/// The parameters `e` has from its supertype `of`: a complex instance keeps them in that record,
/// a simple one called one of `names` lists them first.
fn inherited<'e>(e: &'e Entity, names: &[&str], of: &str) -> Option<&'e [Param]> {
    if e.is_complex() { e.record(of).filter(|_| names.iter().any(|n| e.has(n))) } else { names.contains(&e.name()).then(|| e.params()) }
}

/// Id, name, description, relating and related definition of a `PRODUCT_DEFINITION_RELATIONSHIP`.
fn relationship(e: &Entity) -> Option<&[Param]> {
    const NAMES: [&str; 8] = [
        "PRODUCT_DEFINITION_RELATIONSHIP",
        "PRODUCT_DEFINITION_USAGE",
        "ASSEMBLY_COMPONENT_USAGE",
        "MAKE_FROM_USAGE_OPTION",
        "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
        "PROMISSORY_USAGE_OCCURRENCE",
        "QUANTIFIED_ASSEMBLY_COMPONENT_USAGE",
        "SPECIFIED_HIGHER_USAGE_OCCURRENCE",
    ];
    if e.is_complex() { e.record("PRODUCT_DEFINITION_RELATIONSHIP") } else { NAMES.contains(&e.name()).then(|| e.params()) }
}

/// Id, description, formation and context of a `PRODUCT_DEFINITION` or one of the kinds of it a
/// layup uses.
fn definition(e: &Entity) -> Option<&[Param]> {
    let is_one = |n: &str| {
        matches!(n, "PRODUCT_DEFINITION" | "PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS" | "PERCENTAGE_PLY_DEFINITION" | LAYER | ASSEMBLY_LAYER)
            || TABLES.iter().any(|(t, _)| *t == n)
            || areas::RECORDS.iter().any(|(a, _)| *a == n)
            || n.ends_with(areas::SPECIFICATION)
    };
    if e.is_complex() { e.record("PRODUCT_DEFINITION") } else { is_one(e.name()).then(|| e.params()) }
}

/// Whether `e` is the definition of a document that specifies an area.
fn is_specification(e: &Entity) -> bool {
    e.records.iter().any(|r| r.name.ends_with(areas::SPECIFICATION))
}

/// The items and the context of a representation of any kind.
fn representation(e: &Entity) -> Option<(&[Param], Option<u64>)> {
    let p = if e.is_complex() { e.record("REPRESENTATION")? } else { e.params() };
    Some((p.get(1)?.as_list()?, p.get(2).and_then(Param::as_ref_id)))
}

#[cfg(test)]
#[path = "layups_tests.rs"]
mod tests;
