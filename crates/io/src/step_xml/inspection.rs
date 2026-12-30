//! Follow the measurement behind an evaluation in one AP242 Domain Model XML member.
//! Assembly import reads only E3. This smaller, read-only view also understands E2's
//! embedded observation and E4's reference, without enabling other assembly schemas.

use std::collections::{BTreeMap, HashMap};

use quick_xml::events::BytesStart;

use super::{Error, LengthUnit, Named, Result, Schema, Tree, counted, decoded, is_unset, tree::raw_attributes};

/// UIDs belong to this member only. Several evaluations may point to the same entry.
#[derive(Debug, PartialEq)]
pub struct Inspections {
    pub schema: Schema,
    /// Evaluation UID to measurement UID.
    pub evaluations: BTreeMap<String, String>,
    /// Only measurements used by the evaluations.
    pub measurements: BTreeMap<String, Measurement>,
}

/// A supplier reading in the unit it was given in. No display-unit conversion or rounding.
#[derive(Debug, PartialEq)]
pub struct Measurement {
    pub value: f64,
    pub unit: LengthUnit,
    pub unit_uid: String,
}

/// Read a single XML member, including one with no geometry. This profile requires a
/// numerical length with an explicit unit. It never searches another file for a missing UID.
pub fn read_inspections(bytes: &[u8]) -> Result<Inspections> {
    parse(&decoded(bytes))
}

fn parse(text: &str) -> Result<Inspections> {
    let tree = Tree::inspections(text)?;
    let result = resolve(&tree);
    if tree.is_exhausted() { Err(Error::TooManyElements) } else { result }
}

/// The assembly commands can report which readings are left out, even when the evaluation
/// is inside an activity the assembly reader would have counted as a single skipped object.
pub(super) fn report(text: &str) -> String {
    let data = match parse(text) {
        Ok(data) => data,
        Err(e) => return format!("Inspection data left out of the assembly: {e}"),
    };
    let mut links = Named::default();
    for (evaluation, uid) in &data.evaluations {
        if let Some(m) = data.measurements.get(uid) {
            links.add(|| {
                let unit =
                    if m.unit == LengthUnit::MILLIMETRE { "mm".to_string() } else { format!("{}{}", m.unit.prefix.unwrap_or_default(), m.unit.name) };
                format!("`{evaluation}` uses `{uid}` ({} {unit})", m.value)
            });
        }
    }
    format!("{} left out of the assembly: {links}", counted(links.count, "inspection evaluation", "inspection evaluations"))
}

const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

// Keep the Uos namespace fixed even when a descendant rebinds its prefix.
#[derive(Default)]
pub(super) struct Binding {
    model: String,
    scopes: Vec<HashMap<String, String>>,
}

impl Binding {
    // Keep only the open ancestors' declarations, dropping even an empty sibling's
    // scope. Local declarations apply to attributes written before them, too.
    fn enter(&mut self, element: &BytesStart, at: u64, depth: usize) -> Result<()> {
        self.scopes.truncate(depth);
        let mut local = HashMap::new();
        if element.attributes_raw().windows(5).any(|w| w == b"xmlns") {
            raw_attributes(element, at, |key, value| {
                if let Some(prefix) = key.strip_prefix("xmlns:") {
                    if prefix.is_empty()
                        || prefix.contains(':')
                        || prefix == "xmlns"
                        || (prefix == "xml" && value != "http://www.w3.org/XML/1998/namespace")
                    {
                        return Err(Error::Inspection("invalid namespace declaration".into()));
                    }
                    local.insert(prefix.to_owned(), value.to_owned());
                } else if key == "xmlns" && !value.is_empty() {
                    return Err(Error::Inspection("expected unqualified local fields".into()));
                }
                Ok(())
            })?;
        }
        self.scopes.push(local);
        Ok(())
    }

    fn namespace(&self, prefix: &str) -> Option<&str> {
        self.scopes.iter().rev().find_map(|scope| scope.get(prefix).map(String::as_str))
    }

    pub fn root(&mut self, root: &BytesStart, at: u64) -> Result<Schema> {
        let qname = root.name();
        let name = std::str::from_utf8(qname.as_ref()).unwrap_or_default();
        let prefix =
            name.strip_suffix(":Uos").filter(|p| !p.is_empty()).ok_or_else(|| Error::Inspection("expected a namespace-qualified Uos".into()))?;
        self.enter(root, at, 0)?;
        self.model = self.namespace(prefix).unwrap_or_default().to_owned();
        // The E2 download directory says ed-2. Its target namespace says -ed-1.
        let schema = Schema::of_namespace(&self.model).filter(|s| *s != Schema::Edition2 || self.model.contains("/-ed-1/"));
        match schema {
            Some(s @ (Schema::Edition2 | Schema::Edition3 | Schema::Edition4)) => Ok(s),
            _ => Err(Error::Inspection("expected the AP242 E2, E3 or E4 Domain Model namespace".into())),
        }
    }

    pub fn element(&mut self, element: &BytesStart, at: u64, depth: usize) -> Result<&'static str> {
        let qname = element.name();
        let name = std::str::from_utf8(qname.as_ref()).unwrap_or_default();
        if name.contains(':') {
            return Err(Error::Inspection("expected unqualified local fields".into()));
        }
        self.enter(element, at, depth)?;
        let mut seen_type = false;
        let mut seen_nil = false;
        let mut reference = false;
        let mut extra = false;
        raw_attributes(element, at, |key, value| {
            if key == "xmlns" || key.starts_with("xmlns:") {
                return Ok(());
            }
            reference |= key == "uidRef";
            extra |= key != "uidRef";
            // The local-reference grammar applies to the links we follow. An unrelated
            // assembly identifier still participates in duplicate detection.
            if matches!(name, "EvaluatedCharacteristic" | "ActualCharacteristic" | "MeasuredCharacteristic" | "Unit")
                && matches!(key, "uid" | "uidRef")
            {
                let id = value.trim();
                if is_unset(id) || id.len() > 256 || !id.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.')) {
                    return Err(Error::Inspection(format!("invalid local {key}")));
                }
            }
            if let Some(prefix) = key.strip_suffix(":type") {
                let in_model = value.trim().split_once(':').is_some_and(|(alias, local)| {
                    self.namespace(alias) == Some(self.model.as_str())
                        && !local.is_empty()
                        && !local.contains(':')
                        && !local.contains(char::is_whitespace)
                });
                if seen_type || self.namespace(prefix) != Some(XSI) || !in_model {
                    return Err(Error::Inspection("expected one xsi:type in the declared Domain Model".into()));
                }
                seen_type = true;
            }
            if name == "ValueComponent"
                && let Some(prefix) = key.strip_suffix(":nil")
            {
                if seen_nil || self.namespace(prefix) != Some(XSI) || !matches!(value.trim(), "false" | "0") {
                    return Err(Error::Inspection("expected a non-nil ValueComponent".into()));
                }
                seen_nil = true;
            }
            if key == "href" || key.ends_with(":href") {
                return Err(Error::Inspection("external references are not supported".into()));
            }
            Ok(())
        })?;
        if reference && name == "ValueComponent" {
            return Err(Error::Inspection("expected a ValueComponent without uidRef".into()));
        }
        if reference && extra && matches!(name, "ActualCharacteristic" | "Unit") {
            return Err(Error::Inspection(format!("expected only a local uidRef on {name}")));
        }
        // Keep even unnamed wrappers. Discarding their UIDs could make an ambiguous
        // reference appear unique, or turn a nested value into a direct child.
        const FIELDS: &[&str] = &[
            "ActualCharacteristic",
            "ClassString",
            "DataContainer",
            "EvaluatedCharacteristic",
            "MeasuredCharacteristic",
            "MeasuredCharacteristics",
            "Name",
            "Prefix",
            "PropertyValue",
            "PropertyValueAssignment",
            "Quantity",
            "Unit",
            "ValueComponent",
        ];
        Ok(FIELDS.binary_search(&name).ok().and_then(|i| FIELDS.get(i)).copied().unwrap_or(""))
    }
}

fn invalid(uid: &str, why: &str) -> Error {
    Error::Inspection(format!("`{uid}`: {why}"))
}

fn identity(tree: &Tree, node: usize) -> Result<&str> {
    tree.uid(node).ok_or_else(|| Error::Inspection(format!("{} has no uid", tree.name(node))))
}

fn one(tree: &Tree, node: usize, field: &str, owner: &str) -> Result<usize> {
    let mut found = tree.each(node, field);
    match (found.next(), found.next()) {
        (Some(child), None) => Ok(child),
        _ => Err(invalid(owner, &format!("expected exactly one {field}"))),
    }
}

fn reference<'a>(tree: &'a Tree, node: usize, owner: &str) -> Result<&'a str> {
    if tree.uid(node).is_some() || tree.children(node).next().is_some() || tree.text(node).is_some() {
        return Err(invalid(owner, "expected a local reference with no embedded object"));
    }
    tree.uid_ref(node).ok_or_else(|| invalid(owner, "missing local uidRef"))
}

fn resolve(tree: &Tree) -> Result<Inspections> {
    let container = one(tree, 0, "DataContainer", "Uos")?;
    if tree.kind(container) != Some("AP242DataContainer") {
        return Err(Error::Inspection("expected an AP242DataContainer".into()));
    }
    let mut ids = HashMap::new();
    for node in tree.all() {
        if let Some(uid) = tree.uid(node)
            && ids.insert(uid, node).is_some()
        {
            return Err(invalid(&uid.chars().take(256).collect::<String>(), "duplicate uid in this member"));
        }
    }
    let mut measurements = BTreeMap::new();
    let mut evaluations = BTreeMap::new();
    for node in tree.all().filter(|&n| tree.name(n) == "EvaluatedCharacteristic") {
        let evaluation = identity(tree, node)?;
        if tree.around(node, "DataContainer") != Some(container)
            || tree.uid_ref(node).is_some()
            || tree.kind(node).is_some_and(|k| k != "EvaluatedCharacteristic")
        {
            return Err(invalid(evaluation, "expected an evaluation in the data container"));
        }
        let actual = one(tree, node, "ActualCharacteristic", evaluation)?;
        let target = if tree.schema == Schema::Edition2 {
            actual
        } else {
            let uid = reference(tree, actual, evaluation)?;
            ids.get(uid)
                .copied()
                .filter(|&n| tree.name(n) == "MeasuredCharacteristic" && tree.parent(n) == Some(container))
                .ok_or_else(|| invalid(evaluation, &format!("missing or wrong measurement `{uid}`")))?
        };
        let uid = tree.uid(target).ok_or_else(|| invalid(evaluation, "measurement has no uid"))?;
        if let std::collections::btree_map::Entry::Vacant(slot) = measurements.entry(uid.to_owned()) {
            slot.insert(measurement(tree, target, uid, &ids)?);
        }
        evaluations.insert(evaluation.to_owned(), uid.to_owned());
    }
    Ok(Inspections { schema: tree.schema, evaluations, measurements })
}

fn measurement(tree: &Tree, node: usize, uid: &str, ids: &HashMap<&str, usize>) -> Result<Measurement> {
    if tree.uid_ref(node).is_some() || tree.kind(node).is_some_and(|k| k != "MeasuredCharacteristic") {
        return Err(invalid(uid, "expected a measurement definition"));
    }
    let values = one(tree, node, "MeasuredCharacteristics", uid)?;
    let value = if tree.schema == Schema::Edition2 {
        let assignment = one(tree, values, "PropertyValueAssignment", uid)?;
        if tree.uid_ref(values).is_some() || tree.uid_ref(assignment).is_some() || tree.children(values).count() != 1 {
            return Err(invalid(uid, "expected a single embedded assignment"));
        }
        one(tree, assignment, "PropertyValue", uid)?
    } else {
        values
    };
    if tree.kind(value) != Some("NumericalValue") || tree.uid_ref(value).is_some() {
        return Err(invalid(uid, "expected a numerical property value"));
    }
    if tree.child(value, "PropertyValueAssignment").is_some() {
        return Err(invalid(uid, "mixed numerical value and assignment"));
    }
    let component = one(tree, value, "ValueComponent", uid)?;
    let number = tree
        .text(component)
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && tree.children(component).next().is_none())
        .ok_or_else(|| invalid(uid, "invalid numerical value"))?;
    let unit_uid = reference(tree, one(tree, value, "Unit", uid)?, uid)?;
    let unit = length_unit(tree, ids.get(unit_uid).copied(), uid)?;
    Ok(Measurement { value: number, unit, unit_uid: unit_uid.to_owned() })
}

fn length_unit(tree: &Tree, target: Option<usize>, uid: &str) -> Result<LengthUnit> {
    let unit = target
        .filter(|&n| {
            tree.name(n) == "Unit"
                && tree.uid_ref(n).is_none()
                && tree.kind(n).is_none_or(|kind| kind == "Unit")
                && tree.parent(n).is_some_and(|p| tree.name(p) == "DataContainer" && tree.parent(p) == Some(0))
        })
        .ok_or_else(|| invalid(uid, "missing or wrong unit"))?;
    let word = |field| {
        let wrapper = one(tree, unit, field, uid)?;
        let class = one(tree, wrapper, "ClassString", uid)?;
        if tree.children(wrapper).count() != 1 || tree.children(class).next().is_some() {
            return Err(invalid(uid, "ambiguous unit description"));
        }
        tree.text(class).ok_or_else(|| invalid(uid, "missing unit description"))
    };
    if tree.child(unit, "Quantity").is_some() && !word("Quantity")?.eq_ignore_ascii_case("length") {
        return Err(invalid(uid, "expected a length"));
    }
    let prefix = tree.child(unit, "Prefix").map(|_| word("Prefix")).transpose()?;
    LengthUnit::of(word("Name")?, prefix).ok_or_else(|| invalid(uid, "unknown length unit"))
}
