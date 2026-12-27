//! What a layup's plies say of themselves: material, thickness, angle and the direction the angle
//! starts from.
//!
//! A ply is a `PRODUCT_DEFINITION` whose product has the category `ply`. It is made from its
//! material (`MAKE_FROM_USAGE_OPTION`), and its properties give its thickness, a
//! `MEASURE_REPRESENTATION_ITEM` that is a length, and its angle, a `PLY_ANGLE_REPRESENTATION`. A
//! `PLY_ORIENTATION_ANGLE` ties the angle to a `REINFORCEMENT_ORIENTATION_BASIS`, whose one item
//! gives the direction of 0°: the x axis of a frame, the tangent of a curve, along a cylinder,
//! outwards from a pole, single points, or a rule the file only names. The first edition of the
//! standard has another form for directions, which is said and not read.

use std::collections::HashSet;
use std::rc::Rc;

use super::{
    AngleReference, Book, ConstituentKind, Index, LayupFinding, LayupFindingKind, LayupMaterial, LayupPly, MAX_REASON, ReferenceKind, finding, name,
    record_name, representation,
};
use crate::p21::{Entity, Param};
use crate::read::{Reader, operator_axes};
use crate::units;

/// The categories of the products a ply is made from.
const MATERIALS: [&str; 7] = [
    "filament_assembly",
    "discontinuous_fiber_assembly",
    "woven_assembly",
    "braided_assembly",
    "isotropic_material",
    "anisotropic_material",
    "stock_core",
];

/// Most angles read of one ply. A ply that several tables share has one to a direction of each.
const MAX_ANGLES: usize = 100;
/// Two angles this close (in radians) are one that the file writes twice.
const SAME_ANGLE: f64 = 1e-9;
/// Most documents read of one material.
pub(super) const MAX_SPECIFICATIONS: usize = 8;

/// What a constituent says of itself, whichever table it is in.
pub(super) struct Facts {
    name: String,
    kind: ConstituentKind,
    material: Option<LayupMaterial>,
    thickness: Option<f64>,
    angles: Vec<Angle>,
    findings: Vec<LayupFinding>,
}

/// An angle a ply states.
#[derive(Clone, Copy, PartialEq)]
struct Angle {
    /// In radians.
    value: f64,
    /// The basis it is from.
    basis: Option<u64>,
}

/// What a measure of a file is.
enum Measured {
    /// In millimetres.
    Length(f64),
    /// In radians.
    Angle(f64),
    /// A length or an angle that cannot be read, and why.
    Unreadable { is_angle: bool, why: String },
}

impl Book<'_> {
    /// Constituent `#id` as a row in layer `layer` of a table whose directions are `rosettes`.
    pub(super) fn row(&mut self, id: u64, layer: usize, layer_name: String, rosettes: &HashSet<u64>) -> LayupPly {
        let facts = match self.facts.get(&id) {
            Some(known) => known.clone(),
            None => {
                let read = Rc::new(self.read_facts(id));
                self.facts.insert(id, read.clone());
                read
            }
        };
        let mut row = LayupPly {
            id,
            name: facts.name.clone(),
            kind: facts.kind,
            layer,
            layer_name,
            material: facts.material.clone(),
            thickness: facts.thickness,
            angle: None,
            reference: None,
            findings: facts.findings.clone(),
        };
        if row.kind != ConstituentKind::Ply {
            return row;
        }
        // A ply several tables share may state its angle to a direction of each.
        let of_table = |a: &&Angle| a.basis.is_some_and(|b| rosettes.contains(&b));
        let Some(angle) = facts.angles.iter().find(of_table).or_else(|| facts.angles.first()) else { return row };
        // Two angles to one direction, or to none: the file does not say which is right.
        if let Some(other) = facts.angles.iter().find(|a| a.basis == angle.basis && (a.value - angle.value).abs() > SAME_ANGLE) {
            let [one, two] = [angle.value, other.value].map(|a| (a.to_degrees() * 1e6).round() / 1e6 + 0.0);
            let from = if angle.basis.is_some() { "from one direction" } else { "and no direction for them" };
            let detail = format!("the file gives it several angles {from}, {one}° and {two}° among them, and does not say which is right");
            row.findings.push(finding(LayupFindingKind::Ambiguous, detail));
            return row;
        }
        let known = rosettes.is_empty() || of_table(&angle);
        if !known && facts.angles.len() > 1 {
            let n = facts.angles.len();
            row.findings
                .push(finding(LayupFindingKind::Ambiguous, format!("it states {n} angles, none to a direction of this table: the first is given")));
        }
        row.angle = Some(angle.value);
        match angle.basis.map(|basis| self.reference(basis)) {
            None => {
                row.findings.push(finding(LayupFindingKind::AngleWithoutReference, "the file does not say which direction its angle starts from"))
            }
            Some(Err(why)) => {
                row.findings
                    .push(finding(LayupFindingKind::AngleWithoutReference, format!("the direction its angle starts from cannot be read: {why}")));
            }
            Some(Ok(reference)) => {
                if !known {
                    let of =
                        if reference.name.is_empty() { format!("#{}", reference.id) } else { format!("\"{}\" (#{})", reference.name, reference.id) };
                    let detail = format!("its angle starts from {of}, which is not one of this table's directions");
                    row.findings.push(finding(LayupFindingKind::ReferenceNotOfTable, detail));
                }
                row.reference = Some(reference);
            }
        }
        row
    }

    /// The directions table `#id` gives for its plies' angles.
    pub(super) fn rosettes(&mut self, id: u64) -> HashSet<u64> {
        let mut given = self.representations_of(id);
        given.retain(|(_, r)| self.ex.get(*r).is_some_and(|e| e.has("REINFORCEMENT_ORIENTATION_BASIS")));
        self.used.extend(given.iter().map(|(property, _)| *property));
        given.into_iter().map(|(_, r)| r).collect()
    }

    /// Whether `#id` is a piece of a ply.
    pub(super) fn is_piece(&self, id: u64) -> bool {
        self.categories(id).iter().any(|c| c == "ply_piece")
    }

    fn categories(&self, id: u64) -> &[String] {
        self.product(id).map_or(&[], |(product, _)| Index::of(&self.index.categories, product))
    }

    fn read_facts(&mut self, id: u64) -> Facts {
        let kind = self.categories(id).iter().find_map(|c| match c.as_str() {
            "ply" => Some(ConstituentKind::Ply),
            "processed_core" | "core" => Some(ConstituentKind::Core),
            "filament_laminate" => Some(ConstituentKind::FilamentLaminate),
            "ply_laminate" | "composite_assembly" => Some(ConstituentKind::Laminate),
            _ => None,
        });
        let mut facts = Facts {
            name: self.product_name(id),
            kind: kind.unwrap_or(ConstituentKind::Ply),
            material: None,
            thickness: None,
            angles: Vec::new(),
            findings: Vec::new(),
        };
        let what = match facts.kind {
            ConstituentKind::Ply => None,
            ConstituentKind::Core => Some("a core, of which only the name and the material are read yet"),
            ConstituentKind::FilamentLaminate => Some("a wound laminate, of which only the name and the material are read yet"),
            ConstituentKind::Laminate => Some("a laminate of its own, of which only the name is read here"),
        };
        if let Some(what) = what {
            facts.findings.push(finding(LayupFindingKind::NotAPly, format!("it is {what}")));
        }
        if facts.kind != ConstituentKind::Laminate {
            self.read_material(id, &mut facts);
        }
        if facts.kind == ConstituentKind::Ply {
            self.read_measures(id, &mut facts);
        }
        facts
    }

    fn read_material(&mut self, id: u64, facts: &mut Facts) {
        let made_from = Index::of(&self.index.made_from, id);
        self.spend(made_from.len());
        let mut known: Vec<u64> = made_from.iter().copied().filter(|m| self.definition(*m).is_some() && !self.found.is_own(*m)).collect();
        known.dedup();
        let Some(material) = known.first().copied() else {
            let detail = match made_from.first() {
                Some(missing) => format!("the file does not have its material, #{missing}"),
                None => "the file gives it no material".into(),
            };
            return facts.findings.push(finding(LayupFindingKind::NoMaterial, detail));
        };
        if known.len() > 1 {
            let n = known.len();
            facts.findings.push(finding(LayupFindingKind::Ambiguous, format!("the file gives it {n} materials: the first is given here")));
        }
        let product = self.product(material).map_or(&[][..], |(_, p)| p);
        let (number, own) = (name(product.first()), name(product.get(1)));
        if own.is_empty() {
            let detail = if number.is_empty() {
                format!("its material #{material} has no name")
            } else {
                format!("its material has a number, \"{number}\", and no name")
            };
            facts.findings.push(finding(LayupFindingKind::MaterialWithoutName, detail));
        }
        let documents = Index::of(&self.index.documents, material).iter().take(MAX_SPECIFICATIONS);
        let specifications = documents.filter_map(|d| self.ex.get(*d)?.record("DOCUMENT")).map(|p| name(p.first())).filter(|n| !n.is_empty());
        facts.material = Some(LayupMaterial {
            id: material,
            name: own,
            number,
            category: self.categories(material).iter().find(|c| MATERIALS.contains(&c.as_str())).cloned().unwrap_or_default(),
            specifications: specifications.collect(),
        });
    }

    /// The thickness and the angles of ply `#id`.
    fn read_measures(&mut self, id: u64, facts: &mut Facts) {
        // Each length, whether the file calls it a thickness, and the property it is from.
        let mut lengths: Vec<(Result<f64, String>, bool, u64)> = Vec::new();
        // The properties the angles are from, and whether they tie them to a direction.
        let mut angles_from: Vec<(u64, bool)> = Vec::new();
        // Why an angle cannot be read, whether it is called the ply's, and its property.
        let mut unreadable_angle: Option<(String, bool, u64)> = None;
        for (property, representation) in self.representations_of(id) {
            let property_name = self.property_name(property).to_ascii_lowercase();
            // Those hold what a reader checks itself by, such as the length of the ply's outline.
            if property_name.contains("validation property") {
                continue;
            }
            let Some(e) = self.ex.get(representation) else { continue };
            let is_angle_of_ply = e.has("PLY_ANGLE_REPRESENTATION");
            let bases = Index::of(&self.index.bases, representation);
            let called = |text: &str| text.to_ascii_lowercase().contains("thickness");
            let of_thickness = called(&property_name) || called(&own_name(e, "REPRESENTATION"));
            for item in self.items(representation) {
                let Some(item) = self.ex.get(item) else { continue };
                let is_thickness = of_thickness || called(&own_name(item, "REPRESENTATION_ITEM"));
                match self.measured(item) {
                    Some(Measured::Length(mm)) => lengths.push((Ok(mm), is_thickness, property)),
                    Some(Measured::Unreadable { is_angle: false, why }) => lengths.push((Err(why), is_thickness, property)),
                    Some(Measured::Angle(value)) => {
                        let room = MAX_ANGLES.saturating_sub(facts.angles.len());
                        let untied = bases.is_empty().then_some(None);
                        let tied = bases.iter().copied().map(Some).chain(untied);
                        facts.angles.extend(tied.take(room).map(|basis| Angle { value, basis }));
                        angles_from.push((property, !bases.is_empty()));
                    }
                    Some(Measured::Unreadable { is_angle: true, why }) => unreadable_angle = Some((why, is_angle_of_ply, property)),
                    None if is_angle_of_ply => {
                        unreadable_angle = unreadable_angle.or(Some(("it is no angle".into(), false, property)));
                    }
                    None => {}
                }
            }
        }
        // Not all of it was looked at, so what is not there may only not have been reached.
        if self.work_done() {
            facts.angles.clear();
            let detail = "the file's records refer to one another more often than is followed: its angle and thickness are left out";
            return facts.findings.push(finding(LayupFindingKind::TooMany, detail));
        }
        // An angle tied to a direction says more than one that is not.
        if facts.angles.iter().any(|a| a.basis.is_some()) {
            facts.angles.retain(|a| a.basis.is_some());
            angles_from.retain(|(_, tied)| *tied);
        }
        self.used.extend(angles_from.into_iter().map(|(property, _)| property));
        if !facts.angles.is_empty() {
            if let Some((why, true, property)) = unreadable_angle {
                self.used.insert(property);
                facts.findings.push(finding(LayupFindingKind::NotRead, format!("another angle of it cannot be read: {why}")));
            }
        } else {
            facts.findings.push(match (unreadable_angle, self.found.old_directions) {
                (Some((why, _, property)), _) => {
                    self.used.insert(property);
                    finding(LayupFindingKind::NotRead, format!("its angle cannot be read: {why}"))
                }
                (None, Some(record)) => finding(
                    LayupFindingKind::NotRead,
                    format!(
                        "it states no angle, and the file gives directions as {record}, a form of the standard's first edition that is not read yet"
                    ),
                ),
                (None, None) => finding(LayupFindingKind::NoAngle, "the file gives it no angle"),
            });
        }
        if lengths.iter().any(|(_, named, _)| *named) {
            lengths.retain(|(_, named, _)| *named);
        }
        self.used.extend(lengths.iter().map(|(_, _, property)| *property));
        lengths.dedup_by(|a, b| a.0 == b.0);
        let detail = match lengths.as_slice() {
            [(Ok(mm), ..)] if *mm > 0.0 => {
                facts.thickness = Some(*mm);
                return;
            }
            [(Ok(mm), ..)] => (LayupFindingKind::NotRead, format!("its thickness is {mm} mm, which is not above zero")),
            [(Err(why), ..)] => (LayupFindingKind::NotRead, format!("its thickness cannot be read: {why}")),
            [] => (LayupFindingKind::NoThickness, "the file gives it no thickness".into()),
            several => (LayupFindingKind::Ambiguous, format!("the file gives it {} lengths and does not say which is its thickness", several.len())),
        };
        facts.findings.push(finding(detail.0, detail.1));
    }

    /// The length or angle `e` measures; `None` when it is no measure or one of something else.
    /// Its unit is never guessed.
    fn measured(&self, e: &Entity) -> Option<Measured> {
        let own = e.records.iter().find(|r| r.name.ends_with("MEASURE_WITH_UNIT") && r.params.len() >= 2);
        // A simple representation item has its name first.
        let (value, unit) = match own {
            Some(r) => (r.params.first(), r.params.get(1)),
            None => e.record("MEASURE_REPRESENTATION_ITEM").map(|p| (p.get(1), p.get(2)))?,
        };
        let typed = match value {
            Some(Param::Typed(name, _)) => name.as_str(),
            _ => "",
        };
        let unit = unit.and_then(Param::as_ref_id);
        let unit_is = |kind: &str| unit.and_then(|u| self.ex.get(u)).is_some_and(|u| u.has(kind));
        let is_angle = match typed {
            "PLANE_ANGLE_MEASURE" | "POSITIVE_PLANE_ANGLE_MEASURE" => true,
            "LENGTH_MEASURE" | "POSITIVE_LENGTH_MEASURE" | "NON_NEGATIVE_LENGTH_MEASURE" => false,
            _ if unit_is("PLANE_ANGLE_UNIT") => true,
            _ if unit_is("LENGTH_UNIT") => false,
            _ => return None,
        };
        let unreadable = |why: String| Some(Measured::Unreadable { is_angle, why });
        let Some(value) = value.and_then(Param::as_f64) else { return unreadable("its value is no number".into()) };
        let per = unit.and_then(|u| if is_angle { units::angle_rad(self.ex, u) } else { units::length_mm(self.ex, u) });
        match per.map(|per| value * per) {
            Some(v) if !v.is_finite() => unreadable("its value is no number".into()),
            Some(v) if is_angle => Some(Measured::Angle(v)),
            Some(v) => Some(Measured::Length(v)),
            None => unreadable(format!("the unit of its value, {value}, is missing or unknown")),
        }
    }

    /// The direction basis `#id` gives.
    fn reference(&mut self, id: u64) -> Result<AngleReference, String> {
        if let Some(known) = self.references.get(&id) {
            return known.clone();
        }
        let read = self.read_reference(id).map_err(|why| why.chars().take(MAX_REASON).collect());
        self.references.insert(id, read.clone());
        read
    }

    fn read_reference(&mut self, id: u64) -> Result<AngleReference, String> {
        let e = self.ex.get(id).ok_or_else(|| format!("#{id} is not in the file"))?;
        if !e.has("REINFORCEMENT_ORIENTATION_BASIS") {
            return Err(format!("#{id} is a {} and no REINFORCEMENT_ORIENTATION_BASIS", record_name(e)));
        }
        let (items, context) = representation(e).ok_or_else(|| format!("#{id} has no items"))?;
        let item_id = items.first().and_then(Param::as_ref_id).ok_or_else(|| format!("#{id} has no item"))?;
        let item = self.ex.get(item_id).ok_or_else(|| format!("#{item_id} is not in the file"))?;
        let kinds = [
            ("CARTESIAN_11", ReferenceKind::Frame),
            ("POLAR_11", ReferenceKind::Pole),
            ("CYLINDRICAL_11", ReferenceKind::Cylinder),
            ("CURVE_11", ReferenceKind::Curve),
            ("POINT_ARRAY", ReferenceKind::Points),
            ("USER_DEFINED_11", ReferenceKind::UserDefined),
            // A plain frame says as much as one that is also a CARTESIAN_11.
            ("AXIS2_PLACEMENT_3D", ReferenceKind::Frame),
        ];
        let kind = kinds.iter().find(|(n, _)| item.has(n)).map(|(_, k)| *k).ok_or_else(|| format!("#{item_id} is a {}", record_name(item)))?;
        let own = own_name(item, "REPRESENTATION_ITEM");
        let mut out = AngleReference {
            id,
            name: if own.is_empty() { own_name(e, "REPRESENTATION") } else { own },
            kind,
            origin: None,
            direction: None,
            normal: None,
            offset: None,
            reversed: None,
        };
        match kind {
            ReferenceKind::Frame | ReferenceKind::Pole => {
                let units = context.and_then(|c| self.units(c));
                let reader = Reader::new(self.ex, units.unwrap_or_default());
                // A complex instance keeps its location in PLACEMENT and its axes in its own record.
                let (location, axes) = match item.record("PLACEMENT") {
                    Some(placement) if item.is_complex() => (placement.first(), item.record("AXIS2_PLACEMENT_3D").unwrap_or(&[])),
                    _ => (item.params().get(1), item.params().get(2..).unwrap_or(&[])),
                };
                if let Some(at) = location.and_then(Param::as_ref_id) {
                    let origin = reader.point(at).map_err(|why| format!("the origin of its frame #{item_id}: {why}"))?;
                    // Without a unit of length the point has no place; the axes need none.
                    out.origin = units.map(|_| origin);
                }
                if kind == ReferenceKind::Frame {
                    let axis = |i: usize| axes.get(i).and_then(Param::as_ref_id).map(|d| reader.direction(d)).transpose();
                    let [x, _, z] = axis(0)
                        .and_then(|z| operator_axes(axis(1)?, None, z, "its axes"))
                        .map_err(|why| format!("the axes of its frame #{item_id}: {why}"))?;
                    (out.direction, out.normal) = (Some(x), Some(z));
                }
            }
            ReferenceKind::Curve => {
                let mut settings = Index::of(&self.index.curve_settings, item_id);
                if !self.spend(settings.len()) {
                    settings = &[];
                }
                for setting in std::iter::once(item).chain(settings.iter().filter_map(|s| self.ex.get(*s))) {
                    if let Some(Measured::Angle(offset)) = self.measured(setting) {
                        out.offset = out.offset.or(Some(offset));
                    } else if setting.has("BOOLEAN_REPRESENTATION_ITEM") {
                        let value =
                            if setting.is_complex() { setting.record("BOOLEAN_LITERAL").and_then(<[Param]>::first) } else { setting.params().get(1) };
                        out.reversed = out.reversed.or(value.and_then(Param::as_bool));
                    }
                }
            }
            ReferenceKind::Cylinder | ReferenceKind::Points | ReferenceKind::UserDefined => {}
        }
        Ok(out)
    }
}

/// The name of an item or a representation: its first parameter, which a complex instance keeps in
/// the record of its supertype `of`.
pub(super) fn own_name(e: &Entity, of: &str) -> String {
    name(if e.is_complex() { e.record(of).and_then(<[Param]>::first) } else { e.params().first() })
}
