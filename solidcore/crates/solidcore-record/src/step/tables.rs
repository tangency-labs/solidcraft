//! Source records of tables, structured text and general tolerances in AP242.
//!
//! ISO 10303-442, MIM long form (WG12 N11521): table_representation_item WR1,
//! row_representation_item, structured_text_representation, default_tolerance_table and
//! default_tolerance_table_cell WR1–5. A row is a list. A table can hold a list or a set.
//! A representation's items are a set. No order, role as an instruction, interval convention
//! or connection to a particular dimension follows from the spelling or position of a record.
//!
//! Keep the records flat. A shared item is read once even in a cycle. Bound the total number
//! of records, links and copied bytes independently of the size of the Part 21 exchange.

use std::collections::{BTreeMap, BTreeSet};

use super::p21::{Entity, Exchange, Param};

/// A reference in a source record. A missing entry still occupies its slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableLink {
    /// The attribute or member's role in its owner.
    pub role: &'static str,
    /// The file's instance number, even for a dangling reference.
    pub target: Option<u64>,
    /// Why the link could not be followed.
    pub problem: Option<&'static str>,
}

/// A measure as supplied, before conversion or application of any tolerance.
#[derive(Clone, Debug, PartialEq)]
pub struct TableMeasure {
    /// The type around the number, for example `LENGTH_MEASURE`.
    pub quantity: String,
    /// The number in the supplied unit.
    pub value: f64,
    /// The instance number of the unit.
    pub unit_id: u64,
    /// The SI prefix and base together, or a conversion-based unit's stated name.
    pub unit: String,
}

/// A single Part 21 instance. These ids are local to the exchange.
#[derive(Clone, Debug, PartialEq)]
pub struct TableSource {
    /// Instance number.
    pub id: u64,
    /// Long entity name.
    pub kind: &'static str,
    /// Name of the item, representation or relationship.
    pub name: Option<String>,
    /// The description of a text item.
    pub text: Option<String>,
    /// Whether member links have an order. Absent for non-aggregates or unknown order.
    pub ordered: Option<bool>,
    /// A named measure or one limit of an individual tolerance.
    pub measure: Option<TableMeasure>,
    /// Explicit references, in source order, including unresolved ones.
    pub links: Vec<TableLink>,
    /// Other records in this result that explicitly name this one.
    pub referenced_by: Vec<u64>,
    /// A defect of the record itself, independently of its links.
    pub problem: Option<&'static str>,
}

const TABLE: &str = "TABLE_REPRESENTATION_ITEM";
const ROW: &str = "ROW_REPRESENTATION_ITEM";
const DEFAULTS: &str = "DEFAULT_TOLERANCE_TABLE";
const CELL: &str = "DEFAULT_TOLERANCE_TABLE_CELL";
const IDENTIFICATION: &str = "APPLIED_IDENTIFICATION_ASSIGNMENT";
const DOCUMENT: &str = "APPLIED_DOCUMENT_REFERENCE";
const TEXT: &str = "STRUCTURED_TEXT_REPRESENTATION";
const COMPOSITION: &str = "STRUCTURED_TEXT_COMPOSITION";
const MAX_RECORDS: usize = 4096;
const MAX_LINKS: usize = 16384;
const MAX_TEXT: usize = 1 << 20;
const LIMIT: &str =
    "STEP table sources exceed the import reply limit (4096 records, 16384 links or 1 MiB of text)";

type Read<T> = Result<T, &'static str>;

struct Reader<'a> {
    ex: &'a Exchange,
    duplicates: BTreeSet<u64>,
    records: BTreeMap<u64, TableSource>,
    pending: BTreeSet<u64>,
    links_left: usize,
    bytes_left: usize,
}

/// Read just the source records. On a limit, return a reason instead of a partial table.
pub fn read(ex: &Exchange) -> Result<Vec<TableSource>, &'static str> {
    let mut reader = Reader {
        ex,
        duplicates: BTreeSet::new(),
        records: BTreeMap::new(),
        pending: BTreeSet::new(),
        links_left: MAX_LINKS,
        bytes_left: MAX_TEXT,
    };
    let mut defaults = false;
    for (&id, e) in &ex.entities {
        let general = e.has(DEFAULTS) || is_defaults(e);
        if general || e.has(TABLE) || e.has(TEXT) {
            reader.queue(id)?;
            defaults |= general;
        }
    }
    if reader.pending.is_empty() {
        return Ok(Vec::new());
    }
    for &id in &ex.duplicates {
        reader.duplicates.insert(id);
        if reader.duplicates.len() > MAX_RECORDS {
            return Err(LIMIT);
        }
    }
    // Individual deviations and nominal sizes belong to their own dimensions. Never join
    // them to a table by value, even when only one size appears to match.
    if defaults {
        for (&id, e) in &ex.entities {
            if e.has("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION") || e.has("PLUS_MINUS_TOLERANCE") {
                reader.queue(id)?;
            }
        }
    }
    reader.drain()?;
    // Follow incoming links in layers, independent of the order of the instance numbers.
    // A table's containing representation precedes the property, then its presentation.
    for layer in [Layer::Representation, Layer::Property, Layer::Association] {
        for (&id, e) in &ex.entities {
            if reader.incoming(e, layer) {
                reader.queue(id)?;
            }
        }
        reader.drain()?;
    }
    let mut incoming = BTreeMap::<u64, Vec<u64>>::new();
    for (&id, record) in &reader.records {
        for link in &record.links {
            if let Some(target) = link.target
                && link.problem.is_none()
            {
                let owners = incoming.entry(target).or_default();
                if owners.last() != Some(&id) {
                    owners.push(id);
                }
            }
        }
    }
    for (id, owners) in incoming {
        if let Some(record) = reader.records.get_mut(&id) {
            record.referenced_by = owners;
        }
    }
    Ok(reader.records.into_values().collect())
}

#[derive(Clone, Copy)]
enum Layer {
    Representation,
    Property,
    Association,
}

fn is_defaults(e: &Entity) -> bool {
    e.record("REPRESENTATION")
        .and_then(|p| p.first())
        .and_then(Param::as_str)
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("default tolerances"))
}

fn is_dimension(e: &Entity) -> bool {
    e.has("DIMENSIONAL_SIZE")
        || e.has("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE")
        || e.has("DIMENSIONAL_LOCATION")
        || e.has("ANGULAR_LOCATION")
}

fn kind(e: &Entity) -> Option<&'static str> {
    // Check subtypes before the attributes they inherit in a complex instance.
    [
        DEFAULTS,
        CELL,
        TABLE,
        ROW,
        TEXT,
        COMPOSITION,
        IDENTIFICATION,
        DOCUMENT,
        "TAGGED_TEXT_ITEM",
        "DESCRIPTIVE_REPRESENTATION_ITEM",
        "MEASURE_REPRESENTATION_ITEM",
        "LENGTH_MEASURE_WITH_UNIT",
        "PLANE_ANGLE_MEASURE_WITH_UNIT",
        "MEASURE_WITH_UNIT",
        "SHAPE_DIMENSION_REPRESENTATION",
        "REPRESENTATION_RELATIONSHIP",
        "REPRESENTATION_ITEM_RELATIONSHIP",
        "PROPERTY_DEFINITION_REPRESENTATION",
        "PROPERTY_DEFINITION",
        "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_EXTERNAL_IMAGE_PLACEMENT",
        "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER",
        "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
        "ITEM_IDENTIFIED_REPRESENTATION_USAGE",
        "REPRESENTATION",
        "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION",
        "PLUS_MINUS_TOLERANCE",
        "TOLERANCE_VALUE",
        "LIMITS_AND_FITS",
    ]
    .into_iter()
    .find(|k| e.has(k))
}

// Only these edges expand the graph. Every other endpoint (a dimension, a view,
// a part, a unit) stays a file id. No expansion through arbitrary back references.
fn children(owner: &str, role: &str) -> Option<&'static [&'static str]> {
    const DESCRIPTION: &str = "DESCRIPTIVE_REPRESENTATION_ITEM";
    const MEASURE: &str = "MEASURE_REPRESENTATION_ITEM";
    match role {
        "row" => Some(&[ROW]),
        "tolerance_cell" => Some(&[CELL]),
        "item" if owner == TEXT => Some(&[COMPOSITION, DESCRIPTION, "TAGGED_TEXT_ITEM"]),
        "item" if owner == "SHAPE_DIMENSION_REPRESENTATION" => Some(&[DESCRIPTION, MEASURE]),
        "cell" | "item" => Some(&[TABLE, COMPOSITION, DESCRIPTION, "TAGGED_TEXT_ITEM", MEASURE]),
        "member" => Some(&[MEASURE, DESCRIPTION]),
        "property" => Some(&["PROPERTY_DEFINITION"]),
        "shape_dimension" => Some(&["SHAPE_DIMENSION_REPRESENTATION"]),
        "range" => Some(&["TOLERANCE_VALUE", "LIMITS_AND_FITS"]),
        "lower" | "upper" => Some(&[
            "LENGTH_MEASURE_WITH_UNIT",
            "PLANE_ANGLE_MEASURE_WITH_UNIT",
            "MEASURE_WITH_UNIT",
            MEASURE,
        ]),
        _ => None,
    }
}

// A compound item and an identified use both accept a list or set. A bare
// aggregate gives no order unless the owning attribute itself requires a list.
fn aggregate(p: &Param) -> Option<(&[Param], Option<bool>)> {
    match p {
        Param::Typed(t, values) if values.len() == 1 => {
            let ordered = match t.as_str() {
                "LIST_REPRESENTATION_ITEM" => true,
                "SET_REPRESENTATION_ITEM" => false,
                _ => return None,
            };
            Some((values.first()?.as_list()?, Some(ordered)))
        }
        Param::List(values) => Some((values, None)),
        _ => None,
    }
}

fn assigned_items(e: &Entity) -> Option<&[Param]> {
    let params = e.record(IDENTIFICATION).or_else(|| e.record(DOCUMENT))?;
    params.get(if e.is_complex() { 0 } else { 2 })?.as_list()
}

// A complex instance can repeat attributes. Picking the first would invent a
// single answer when two different values or names were supplied.
fn record_count(e: &Entity, kinds: &[&str]) -> usize {
    e.records
        .iter()
        .filter(|r| kinds.contains(&r.name.as_str()))
        .take(2)
        .count()
}

fn reference(params: &[Param], index: usize) -> Option<u64> {
    params.get(index).and_then(Param::as_ref_id)
}

impl Reader<'_> {
    fn queue(&mut self, id: u64) -> Read<()> {
        if !self.records.contains_key(&id) {
            self.pending.insert(id);
            if self.pending.len() + self.records.len() > MAX_RECORDS {
                return Err(LIMIT);
            }
        }
        Ok(())
    }

    fn incoming(&self, e: &Entity, layer: Layer) -> bool {
        let known =
            |p: &[Param], at| reference(p, at).is_some_and(|id| self.records.contains_key(&id));
        match layer {
            Layer::Representation => {
                if let Some(p) = e.record("REPRESENTATION_RELATIONSHIP") {
                    return known(p, 2) || known(p, 3);
                }
                e.record("REPRESENTATION")
                    .and_then(|p| p.get(1))
                    .and_then(Param::as_list)
                    .is_some_and(|items| {
                        items
                            .iter()
                            .filter_map(Param::as_ref_id)
                            .any(|id| self.records.get(&id).is_some_and(|r| r.kind == TABLE))
                    })
            }
            Layer::Property => e
                .record("PROPERTY_DEFINITION_REPRESENTATION")
                .is_some_and(|p| known(p, 1)),
            Layer::Association => {
                if let Some(items) = assigned_items(e) {
                    return items
                        .iter()
                        .filter_map(Param::as_ref_id)
                        .any(|id| self.records.contains_key(&id));
                }
                if let Some(p) = e.record("REPRESENTATION_ITEM_RELATIONSHIP") {
                    return known(p, 2) || known(p, 3);
                }
                e.record("ITEM_IDENTIFIED_REPRESENTATION_USAGE")
                    .or_else(|| e.record("DRAUGHTING_MODEL_ITEM_ASSOCIATION"))
                    .or_else(|| {
                        e.record("DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_EXTERNAL_IMAGE_PLACEMENT")
                    })
                    .or_else(|| e.record("DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER"))
                    .is_some_and(|p| {
                        known(p, 2)
                            || known(p, 3)
                            || known(p, 4)
                            || p.get(4).and_then(aggregate).is_some_and(|(items, _)| {
                                items
                                    .iter()
                                    .filter_map(Param::as_ref_id)
                                    .any(|id| self.records.contains_key(&id))
                            })
                    })
            }
        }
    }

    fn copy(&mut self, value: &str) -> Read<String> {
        self.bytes_left = self.bytes_left.checked_sub(value.len()).ok_or(LIMIT)?;
        Ok(value.to_owned())
    }

    fn drain(&mut self) -> Read<()> {
        while let Some(id) = self.pending.pop_first() {
            if self.records.len() >= MAX_RECORDS {
                return Err(LIMIT);
            }
            let Some(e) = self.ex.get(id) else { continue };
            let Some(kind) = kind(e) else { continue };
            let mut out = TableSource {
                id,
                kind,
                name: None,
                text: None,
                ordered: None,
                measure: None,
                links: Vec::new(),
                referenced_by: Vec::new(),
                problem: None,
            };
            if self.duplicates.contains(&id) {
                out.problem = Some("duplicate_id");
            } else if e.is_complex()
                && (record_count(e, &[TABLE, ROW, DEFAULTS, CELL, TEXT, COMPOSITION]) > 1
                    || record_count(
                        e,
                        &["LENGTH_MEASURE_WITH_UNIT", "PLANE_ANGLE_MEASURE_WITH_UNIT"],
                    ) > 1
                    || [
                        "REPRESENTATION_ITEM",
                        "COMPOUND_REPRESENTATION_ITEM",
                        "REPRESENTATION",
                        "MEASURE_WITH_UNIT",
                        kind,
                    ]
                    .iter()
                    .any(|k| record_count(e, &[*k]) > 1))
            {
                out.problem = Some("ambiguous_kind");
            } else {
                self.read_record(e, &mut out)?;
            }
            self.records.insert(id, out);
        }
        Ok(())
    }

    // External references (a shape, view or dimension) stop at their file id. Only expand
    // members of the supported kinds, never a body or an entire drawing through a backlink.
    fn link(&mut self, out: &mut TableSource, role: &'static str, target: Option<u64>) -> Read<()> {
        self.links_left = self.links_left.checked_sub(1).ok_or(LIMIT)?;
        let problem = match target {
            None => Some("missing_reference"),
            Some(id) if self.duplicates.contains(&id) => Some("duplicate_id"),
            Some(id) if id == out.id => Some("self_reference"),
            Some(id) => match self.ex.get(id) {
                None => Some("missing_record"),
                Some(e) if role == "dimension" && !is_dimension(e) => Some("unexpected_kind"),
                Some(e) => {
                    if let Some(types) = children(out.kind, role) {
                        if kind(e).is_some_and(|k| types.contains(&k)) {
                            self.queue(id)?;
                            None
                        } else {
                            Some("unexpected_kind")
                        }
                    } else {
                        None
                    }
                }
            },
        };
        out.links.push(TableLink {
            role,
            target,
            problem,
        });
        Ok(())
    }

    fn read_record(&mut self, e: &Entity, out: &mut TableSource) -> Read<()> {
        fn name(p: &[Param]) -> Option<&str> {
            p.first().and_then(Param::as_str)
        }
        let own = e.record(out.kind).unwrap_or_default();
        let inherited = |base: &str| e.record(base).unwrap_or(own);
        let item = inherited("REPRESENTATION_ITEM");
        let mut label = name(item);
        match out.kind {
            TABLE | ROW | COMPOSITION | CELL => {
                let members = if e.is_complex() {
                    e.record("COMPOUND_REPRESENTATION_ITEM")
                        .and_then(<[Param]>::first)
                } else {
                    own.get(1)
                };
                let role = match out.kind {
                    TABLE => "row",
                    ROW => "cell",
                    CELL => "member",
                    _ => "item",
                };
                let list = members.and_then(aggregate).map(|(items, ordered)| {
                    out.ordered = ordered.or_else(|| (out.kind == ROW).then_some(true));
                    items
                });
                if out.kind == ROW && out.ordered == Some(false) {
                    out.problem = Some("unordered_row");
                }
                self.members(out, role, list)?;
            }
            DEFAULTS | TEXT | "REPRESENTATION" | "SHAPE_DIMENSION_REPRESENTATION" => {
                let p = inherited("REPRESENTATION");
                label = name(p);
                out.ordered = Some(false);
                let role = if out.kind == DEFAULTS {
                    "tolerance_cell"
                } else {
                    "item"
                };
                self.members(out, role, p.get(1).and_then(Param::as_list))?;
            }
            "TAGGED_TEXT_ITEM" | "DESCRIPTIVE_REPRESENTATION_ITEM" => {
                let p = inherited("DESCRIPTIVE_REPRESENTATION_ITEM");
                let text = p.get(usize::from(!e.is_complex())).and_then(Param::as_str);
                out.text = text.map(|s| self.copy(s)).transpose()?;
                if text.is_none() {
                    out.problem = Some("missing_text");
                }
            }
            "MEASURE_REPRESENTATION_ITEM"
            | "MEASURE_WITH_UNIT"
            | "LENGTH_MEASURE_WITH_UNIT"
            | "PLANE_ANGLE_MEASURE_WITH_UNIT" => {
                let p = if out.kind == "MEASURE_REPRESENTATION_ITEM" && !e.is_complex() {
                    own.get(1..).unwrap_or_default()
                } else {
                    inherited("MEASURE_WITH_UNIT")
                };
                self.measure(out, e, p)?;
            }
            IDENTIFICATION | DOCUMENT => {
                out.ordered = Some(false);
                if out.kind == IDENTIFICATION {
                    let p = inherited("IDENTIFICATION_ASSIGNMENT");
                    label = name(p);
                    self.link(out, "role", reference(p, 1))?;
                } else {
                    let p = inherited("DOCUMENT_REFERENCE");
                    label = p.get(1).and_then(Param::as_str);
                    self.link(out, "document", reference(p, 0))?;
                }
                self.members(out, "assigned_to", assigned_items(e))?;
            }
            "PROPERTY_DEFINITION_REPRESENTATION" => {
                self.link(out, "property", reference(own, 0))?;
                self.link(out, "representation", reference(own, 1))?;
            }
            "PROPERTY_DEFINITION" => self.link(out, "definition", reference(own, 2))?,
            "REPRESENTATION_ITEM_RELATIONSHIP" | "REPRESENTATION_RELATIONSHIP" => {
                self.link(out, "relating", reference(own, 2))?;
                self.link(out, "related", reference(own, 3))?;
            }
            "DRAUGHTING_MODEL_ITEM_ASSOCIATION"
            | "ITEM_IDENTIFIED_REPRESENTATION_USAGE"
            | "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_EXTERNAL_IMAGE_PLACEMENT"
            | "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER" => {
                let p = inherited("ITEM_IDENTIFIED_REPRESENTATION_USAGE");
                label = name(p);
                self.link(out, "definition", reference(p, 2))?;
                self.link(out, "representation", reference(p, 3))?;
                if let Some((items, ordered)) = p.get(4).and_then(aggregate) {
                    out.ordered = ordered;
                    self.members(out, "identified_item", Some(items))?;
                } else {
                    self.link(out, "identified_item", reference(p, 4))?;
                }
            }
            "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION" => {
                self.link(out, "dimension", reference(own, 0))?;
                self.link(out, "shape_dimension", reference(own, 1))?;
            }
            "PLUS_MINUS_TOLERANCE" => {
                self.link(out, "range", reference(own, 0))?;
                self.link(out, "dimension", reference(own, 1))?;
            }
            "TOLERANCE_VALUE" => {
                self.link(out, "lower", reference(own, 0))?;
                self.link(out, "upper", reference(own, 1))?;
            }
            _ => out.problem = Some("unsupported"),
        }
        out.name = label
            .filter(|s| !s.is_empty())
            .map(|s| self.copy(s))
            .transpose()?;
        Ok(())
    }

    fn members(
        &mut self,
        out: &mut TableSource,
        role: &'static str,
        list: Option<&[Param]>,
    ) -> Read<()> {
        let Some(items) = list.filter(|items| !items.is_empty()) else {
            out.problem = Some("missing_members");
            return Ok(());
        };
        let mut seen = BTreeSet::new();
        for p in items {
            let target = p.as_ref_id();
            if out.ordered == Some(false) && target.is_some() && !seen.insert(target) {
                out.problem = Some("repeated_set_member");
            }
            self.link(out, role, target)?;
        }
        Ok(())
    }

    // Preserve the actual measure and named unit, including a non-SI unit's own name.
    // No context default, scaling or parsing of text is appropriate in source evidence.
    fn measure(&mut self, out: &mut TableSource, e: &Entity, p: &[Param]) -> Read<()> {
        let unit_id = reference(p, 1);
        self.link(out, "unit", unit_id)?;
        let [Param::Typed(quantity, v), _] = p else {
            out.problem = Some("invalid_measure");
            return Ok(());
        };
        let number = match v.as_slice() {
            [n @ (Param::Real(_) | Param::Int(_))] => n.as_f64(),
            _ => None,
        };
        let Some(value) = number else {
            out.problem = Some("invalid_measure");
            return Ok(());
        };
        let Some(id) = unit_id.filter(|id| *id != out.id && !self.duplicates.contains(id)) else {
            return Ok(());
        };
        let Some(unit) = self.ex.get(id) else {
            return Ok(());
        };
        let length = matches!(
            quantity.as_str(),
            "LENGTH_MEASURE" | "POSITIVE_LENGTH_MEASURE" | "NON_NEGATIVE_LENGTH_MEASURE"
        );
        let angle = matches!(
            quantity.as_str(),
            "PLANE_ANGLE_MEASURE" | "POSITIVE_PLANE_ANGLE_MEASURE"
        );
        if record_count(unit, &["SI_UNIT", "CONVERSION_BASED_UNIT"]) > 1
            || record_count(unit, &["LENGTH_UNIT", "PLANE_ANGLE_UNIT"]) > 1
        {
            out.problem = Some("ambiguous_unit");
            return Ok(());
        }
        let name = if let Some(si) = unit.record("SI_UNIT") {
            match si {
                [prefix, Param::Enum(base)]
                    if (length && base == "METRE") || (angle && base == "RADIAN") =>
                {
                    let prefix = match prefix {
                        Param::Enum(s) if super::units::si_prefix(Some(prefix)) != 1.0 => {
                            Some(s.as_str())
                        }
                        Param::Null => Some(""),
                        _ => None,
                    };
                    if let Some(prefix) = prefix {
                        let mut name = self.copy(prefix)?;
                        self.bytes_left = self.bytes_left.checked_sub(base.len()).ok_or(LIMIT)?;
                        name.push_str(base);
                        Some(name)
                    } else {
                        None
                    }
                }
                _ => None,
            }
        } else if let Some([Param::Str(name), Param::Ref(factor)]) =
            unit.record("CONVERSION_BASED_UNIT")
        {
            self.link(out, "conversion_factor", Some(*factor))?;
            let Some(scale) = self.ex.get(*factor) else {
                return Ok(());
            };
            if self.duplicates.contains(factor)
                || *factor == out.id
                || *factor == id
                || !matches!(
                    kind(scale),
                    Some(
                        "MEASURE_WITH_UNIT"
                            | "LENGTH_MEASURE_WITH_UNIT"
                            | "PLANE_ANGLE_MEASURE_WITH_UNIT"
                            | "MEASURE_REPRESENTATION_ITEM"
                    )
                )
                || super::units::unit_factor(self.ex, id).is_none()
            {
                out.problem = Some("invalid_conversion");
                return Ok(());
            }
            Some(self.copy(name)?)
        } else {
            None
        };
        if let Some(unit_name) = name.filter(|s| !s.is_empty())
            && unit.has("LENGTH_UNIT") == length
            && unit.has("PLANE_ANGLE_UNIT") == angle
            && (length || angle)
            && (!e.has("LENGTH_MEASURE_WITH_UNIT") || length)
            && (!e.has("PLANE_ANGLE_MEASURE_WITH_UNIT") || angle)
        {
            out.measure = Some(TableMeasure {
                quantity: self.copy(quantity)?,
                value,
                unit_id: id,
                unit: unit_name,
            });
        } else {
            out.problem = Some("unsupported_unit");
        }
        Ok(())
    }
}
