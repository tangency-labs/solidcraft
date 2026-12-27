//! The areas, lines and points of a layup with a rule of their own (the standard's "limited length
//! or area indicators", in its fourth edition): no splice here, a core sample there, start laying at
//! this point.
//!
//! Each is a `PRODUCT_DEFINITION` of its own kind. Its shape's `SHAPE_ASPECT`s are the places it
//! applies at, which a file may leave out. A `PRODUCT_DEFINITION_RELATIONSHIP` ties it to a document
//! that specifies it. The table or ply it belongs to is the one another relationship ties it to,
//! else the one whose shape it uses, else the only table of its `PRODUCT_DEFINITION_FORMATION`. Of
//! several the first is given, and the others are named in a finding.

use std::collections::{HashMap, HashSet};

use super::{
    AreaExtent, AreaPlace, Book, Chain, Index, LayupArea, LayupDocument, LayupFindingKind, LayupTableKind, Owner, finding, is_specification, name,
    record_name, representation,
};
use crate::p21::{Entity, Param};
use crate::read::Reader;

/// What the name of a record that specifies an area ends with.
pub(super) const SPECIFICATION: &str = "_LLAI_SPECIFICATION";

/// The records of areas with a rule, and whether each is an area, a line or a point. The last four
/// are what the others are kinds of, and say no rule themselves.
pub(super) const RECORDS: [(&str, Option<AreaExtent>); 22] = [
    ("BUTT_SPLICE_AREA", Some(AreaExtent::Area)),
    ("DARTING_AREA", Some(AreaExtent::Area)),
    ("FIBER_ORIENTATION_ANGLE_TOLERANCE_DEVIATION_AREA", Some(AreaExtent::Area)),
    ("MANUFACTURING_EDGE_OF_PART", Some(AreaExtent::Area)),
    ("MANUFACTURING_EDGE_OF_PLY", Some(AreaExtent::Area)),
    ("NO_SPLICE_AREA", Some(AreaExtent::Area)),
    ("OVERLAP_SPLICE_AREA", Some(AreaExtent::Area)),
    ("PLY_DROP_OFF_STAY_OUT_AREA", Some(AreaExtent::Area)),
    ("PLY_WRINKLE_ALLOWANCE_AREA", Some(AreaExtent::Area)),
    ("POTTING_AREA", Some(AreaExtent::Area)),
    ("STITCHING_AREA", Some(AreaExtent::Area)),
    ("SURFACE_POROSITY_ALLOWANCE_AREA", Some(AreaExtent::Area)),
    ("SURFACE_PREPARATION_AREA", Some(AreaExtent::Area)),
    ("EDGE_SEALING", Some(AreaExtent::Line)),
    ("GUIDE_CURVE", Some(AreaExtent::Line)),
    ("CORE_SAMPLE", Some(AreaExtent::Point)),
    ("STRATEGY_POINT", Some(AreaExtent::Point)),
    (USER_DEFINED, None),
    ("AREA_BASED_LLAI", Some(AreaExtent::Area)),
    ("LINE_BASED_LLAI", Some(AreaExtent::Line)),
    ("POINT_BASED_LLAI", Some(AreaExtent::Point)),
    ("LIMITED_LENGTH_AREA_INDICATOR", None),
];
const USER_DEFINED: &str = "USER_DEFINED_LLAI";
/// Most kinds of geometry named of one place.
pub(super) const MAX_GEOMETRY: usize = 20;
/// Most plies or tables named in a finding.
const MAX_NAMED: usize = 5;
/// How many of [`RECORDS`] say a rule.
const RULES: usize = 18;

/// Where the layers and plies of the file's tables are.
#[derive(Default)]
pub(super) struct Rows {
    tables: HashMap<u64, Owner>,
    /// Formation → its tables.
    by_formation: HashMap<u64, Vec<u64>>,
    /// Layer → its table and its place in it.
    layers: HashMap<u64, (u64, usize)>,
    plies: HashMap<u64, PlyRows>,
    /// Shape representation → the ply or table whose shape it is; `None` when it is several's.
    shapes: HashMap<u64, Option<u64>>,
}

/// The rows a ply has: a table, and the layer in it.
struct PlyRows {
    first: (u64, usize),
    /// It has more than that one.
    several: bool,
    /// The same of a part's own tables: `Some(None)` when it is in them more than once.
    of_part: Option<Option<(u64, usize)>>,
}

/// What an area belongs to.
#[derive(Default)]
struct Tie {
    owner: Option<Owner>,
    table: Option<u64>,
    layer: Option<usize>,
    ply: Option<u64>,
    /// The plies, layers or tables the file ties it to just as much, and what they are.
    others: Vec<u64>,
    what: &'static str,
}

impl Rows {
    /// What of these records is a ply, else a layer, else a table.
    fn tie(&self, records: &[u64]) -> Option<Tie> {
        let mut seen = HashSet::new();
        let records: Vec<u64> = records.iter().copied().filter(|r| seen.insert(*r)).collect();
        let of_kind = |is: &dyn Fn(&u64) -> bool| {
            let mut of = records.iter().copied().filter(is);
            Some((of.next()?, of.collect::<Vec<u64>>()))
        };
        if let Some((ply, others)) = of_kind(&|r| self.plies.contains_key(r)) {
            let places = self.plies.get(&ply)?;
            // The part's own table rather than a zone's; none when there are several.
            let place = places.of_part.unwrap_or_else(|| (!places.several).then_some(places.first));
            let owner = self.tables.get(&place.unwrap_or(places.first).0).copied();
            return Some(Tie { owner, table: place.map(|(t, _)| t), layer: place.map(|(_, l)| l), ply: Some(ply), others, what: "plies" });
        }
        if let Some((layer, others)) = of_kind(&|r| self.layers.contains_key(r)) {
            let (table, layer) = *self.layers.get(&layer)?;
            let owner = self.tables.get(&table).copied();
            return Some(Tie { owner, table: Some(table), layer: Some(layer), ply: None, others, what: "layers" });
        }
        let (table, others) = of_kind(&|r| self.tables.contains_key(r))?;
        Some(Tie { owner: self.tables.get(&table).copied(), table: Some(table), others, what: "tables", ..Tie::default() })
    }
}

impl Book<'_> {
    /// Note where each layer and ply of `tables` is.
    pub(super) fn index_rows(&mut self, tables: &[Chain]) {
        if self.found.areas.is_empty() {
            return;
        }
        let mut rows = Rows::default();
        for chain in tables {
            let id = chain.table.id;
            rows.tables.insert(id, chain.owner);
            if let Some(formation) = chain.formation {
                rows.by_formation.entry(formation).or_default().push(id);
            }
            for (i, layer) in chain.layers.iter().enumerate().filter(|(_, layer)| self.found.layers.contains(layer)) {
                rows.layers.entry(*layer).or_insert((id, i + 1));
            }
            for ply in &chain.table.plies {
                let row = (id, ply.layer);
                let known = rows.plies.entry(ply.id);
                let known = known.and_modify(|of| of.several = true).or_insert(PlyRows { first: row, several: false, of_part: None });
                if chain.table.kind == LayupTableKind::Plies {
                    known.of_part = Some(if known.of_part.is_none() { Some(row) } else { None });
                }
            }
        }
        for id in rows.plies.keys().chain(rows.tables.keys()) {
            for shape in self.shapes_of(*id) {
                rows.shapes.entry(shape).and_modify(|of| *of = of.filter(|other| other == id)).or_insert(Some(*id));
            }
        }
        self.places = rows;
    }

    /// The representations given as the shape of `#id`.
    fn shapes_of(&mut self, id: u64) -> Vec<u64> {
        let index = self.index;
        let mut out = Vec::new();
        for property in Index::of(&index.properties, id) {
            let given = Index::of(&index.shapes, *property);
            if !self.spend(given.len() + 1) {
                break;
            }
            out.extend_from_slice(given);
        }
        out
    }

    /// Area `#id`, and what its layup is of.
    pub(super) fn area(&mut self, id: u64) -> (Owner, LayupArea) {
        let e = self.ex.get(id);
        let (kind, record, extent) = e.map_or_else(|| (String::new(), String::new(), None), rule);
        let mut findings = Vec::new();
        let tie = self.tie(id);
        let places = self.places(id);
        if self.work_done() {
            let detail = "the file's records refer to one another more often than is followed: what it belongs to or its places may be missing";
            findings.push(finding(LayupFindingKind::TooMany, detail));
        } else {
            if tie.table.is_none() && tie.ply.is_none() {
                findings.push(finding(LayupFindingKind::NotTied, "the file does not say which table or ply it belongs to"));
            }
            if places.is_empty() {
                findings.push(finding(LayupFindingKind::NoPlace, "no place given"));
            }
        }
        if !tie.others.is_empty() {
            let named: Vec<String> = tie.others.iter().take(MAX_NAMED).map(|other| self.called(*other)).collect();
            let more = tie.others.len() - named.len();
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            let detail =
                format!("the file ties it to {} {}: the first is given here, not {}{more}", tie.others.len() + 1, tie.what, named.join(", "));
            findings.push(finding(LayupFindingKind::Ambiguous, detail));
        }
        // Its product has the name, unless that is the part's own.
        let of_part = tie.owner.is_some_and(|owner| match owner {
            Owner::Part(part) => self.product(part).map(|(p, _)| p) == self.product(id).map(|(p, _)| p),
            Owner::Product(product) => self.product(id).map(|(p, _)| p) == Some(product),
            Owner::Unknown => false,
        });
        let area = LayupArea {
            id,
            name: if of_part || self.index.names.contains_key(&id) { self.own_name(id) } else { self.product_name(id) },
            user_type: if kind == "user_defined" { self.description(id) } else { String::new() },
            kind,
            record,
            extent,
            table: tie.table,
            layer: tie.layer,
            ply: tie.ply,
            places,
            documents: self.documents(id),
            findings,
        };
        (tie.owner.unwrap_or(Owner::Unknown), area)
    }

    /// The table, layer or ply area `#id` belongs to.
    fn tie(&mut self, id: u64) -> Tie {
        let index = self.index;
        let related = Index::of(&index.related, id);
        self.spend(related.len());
        let shapes = self.shapes_of(id);
        let rows = &self.places;
        let shared: Vec<u64> = shapes.iter().filter_map(|shape| rows.shapes.get(shape).copied().flatten()).collect();
        if let Some(tie) = rows.tie(related).or_else(|| rows.tie(&shared)) {
            return tie;
        }
        let formation = self.formation(id);
        if let Some([table]) = formation.and_then(|f| rows.by_formation.get(&f)).map(Vec::as_slice) {
            return Tie { owner: rows.tables.get(table).copied(), table: Some(*table), ..Tie::default() };
        }
        // No table: the part, where a relationship or the formation names one.
        let part = related.iter().chain(&shared).find(|o| self.is_part(**o)).map(|part| Owner::Part(*part));
        let of_formation = formation.and_then(|f| index.parts.get(&f)).map(|part| Owner::Part(*part));
        Tie { owner: part.or(of_formation), ..Tie::default() }
    }

    /// The places area `#id` applies at.
    fn places(&mut self, id: u64) -> Vec<AreaPlace> {
        let index = self.index;
        let mut aspects: Vec<u64> = Vec::new();
        for shape in Index::of(&index.properties, id) {
            let of_shape = Index::of(&index.aspects, *shape);
            if !self.spend(of_shape.len() + 1) {
                break;
            }
            aspects.extend_from_slice(of_shape);
        }
        aspects.into_iter().map(|aspect| self.place(aspect)).collect()
    }

    fn place(&mut self, aspect: u64) -> AreaPlace {
        let index = self.index;
        let p = self.ex.get(aspect).and_then(|e| e.record("SHAPE_ASPECT").or_else(|| Some(e.params()))).unwrap_or(&[]);
        // Its geometry, each item with the representation it is in.
        let mut items: Vec<(u64, u64)> = Vec::new();
        for shape in self.shapes_of(aspect) {
            items.extend(self.items(shape).into_iter().map(|item| (item, shape)));
        }
        for (shape, item) in Index::of(&index.usages, aspect) {
            let listed = item.as_list().unwrap_or(std::slice::from_ref(item));
            if !self.spend(listed.len() + 1) {
                break;
            }
            items.extend(listed.iter().filter_map(Param::as_ref_id).map(|item| (item, shape.unwrap_or(0))));
        }
        // The file may give one item both ways.
        let mut seen = HashSet::new();
        items.retain(|(item, _)| seen.insert(*item));
        let mut geometry: Vec<String> = Vec::new();
        for record in items.iter().filter_map(|(item, _)| self.ex.get(*item)).map(record_name) {
            if geometry.len() < MAX_GEOMETRY && !geometry.contains(&record) {
                geometry.push(record);
            }
        }
        let point = match items.as_slice() {
            // One item is the whole place only when nothing was left out.
            [(item, shape)] if !self.work_done() => self.point(*item, *shape),
            _ => None,
        };
        AreaPlace { id: aspect, name: name(p.first()), description: name(p.get(1)), geometry, point }
    }

    /// Where point or vertex `#id` of representation `#shape` is, in mm; `None` when it is neither
    /// or the representation gives no unit of length.
    fn point(&mut self, id: u64, shape: u64) -> Option<[f64; 3]> {
        let e = self.ex.get(id)?;
        let point = match e.name() {
            "CARTESIAN_POINT" => id,
            "VERTEX_POINT" => e.params().get(1)?.as_ref_id()?,
            _ => return None,
        };
        let units = self.units(representation(self.ex.get(shape)?)?.1?)?;
        Reader::new(self.ex, units).point(point).ok()
    }

    /// The documents that specify area `#id`, by a relationship or a reference.
    fn documents(&mut self, id: u64) -> Vec<LayupDocument> {
        let index = self.index;
        let mut out: Vec<LayupDocument> = Vec::new();
        for other in Index::of(&index.related, id) {
            let Some((product, p)) = self.product(*other) else { continue };
            let is_document =
                self.ex.get(*other).is_some_and(is_specification) || Index::of(&index.categories, product).iter().any(|c| c == "document");
            if is_document {
                out.push(LayupDocument { number: name(p.first()), name: name(p.get(1)) });
            }
        }
        let referred = Index::of(&index.documents, id);
        self.spend(referred.len());
        out.extend(
            referred
                .iter()
                .filter_map(|d| self.ex.get(*d)?.record("DOCUMENT"))
                .map(|p| LayupDocument { number: name(p.first()), name: name(p.get(1)) }),
        );
        // One document may be given both ways.
        let mut seen = HashSet::new();
        out.retain(|d| seen.insert((d.number.clone(), d.name.clone())));
        out
    }
}

/// The rule area `e` states: its kind, its record, and whether it is an area, a line or a point.
fn rule(e: &Entity) -> (String, String, Option<AreaExtent>) {
    let held = |of: &[(&'static str, Option<AreaExtent>)]| of.iter().find(|(n, _)| e.has(n)).copied();
    let (rules, supertypes) = RECORDS.split_at_checked(RULES).unwrap_or((&RECORDS, &[]));
    match held(rules) {
        Some((USER_DEFINED, extent)) => ("user_defined".into(), USER_DEFINED.into(), extent),
        Some((record, extent)) => (record.to_ascii_lowercase(), record.into(), extent),
        None => {
            // A kind of area this reader does not know: a record that is no supertype of one.
            let known = |n: &str| n == "PRODUCT_DEFINITION" || supertypes.iter().any(|(s, _)| *s == n);
            let (supertype, extent) = held(supertypes).unwrap_or_default();
            let record = e.records.iter().map(|r| r.name.as_str()).find(|n| !known(n)).unwrap_or(supertype);
            ("other".into(), record.chars().take(super::MAX_NAME).collect(), extent)
        }
    }
}
