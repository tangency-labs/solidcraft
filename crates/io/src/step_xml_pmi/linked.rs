//! Bind only against a caller-supplied part. In particular a UUID is never
//! interpreted as a Part 21 entity number, and an item name is never a key.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_kernel::{ImportedBody, PmiFace, PmiFit, PmiItem, PmiMeasured, PmiQualifier, PmiSize, PmiToleranceKind, PmiZone, StepPmi};

use super::{Bore, FaceLink, Result, file_key, invalid};

/// Read once per linked file, including for E3 where all PMI comes from here.
pub struct LinkedPart<'a> {
    pub file: &'a str,
    pub pmi: StepPmi,
    pub not_read: Vec<String>,
    /// Explicit external UUID to ADVANCED_FACE entity id in this file only.
    pub face_ids: BTreeMap<String, u64>,
    origins: Vec<&'a [u64]>,
}

impl<'a> LinkedPart<'a> {
    /// Supply the text and bodies from the same Part 21 import. The assembly
    /// loader may then supply verified external identifiers in face_ids.
    pub fn read(file: &'a str, text: &str, bodies: &'a [ImportedBody]) -> Result<Self> {
        crate::design::check_step_importable(text)?;
        let read = solidcraft_kernel::guard("linked STEP PMI", || solidcraft_kernel::step_read_pmi(text, bodies))?;
        Ok(Self {
            file: file_key(file),
            pmi: read.pmi,
            not_read: read.not_read,
            face_ids: BTreeMap::new(),
            origins: bodies.iter().map(|b| b.face_origin.as_slice()).collect(),
        })
    }

    fn faces(&self, link: &FaceLink) -> Option<Vec<PmiFace>> {
        let entity = *self.face_ids.get(&link.uuid)?;
        if entity == 0 {
            return None;
        }
        let mut pieces = Vec::new();
        for (body, origins) in self.origins.iter().enumerate() {
            for (face, &id) in origins.iter().enumerate() {
                if id == entity {
                    // Pieces of a split face are all on one body. A second body
                    // with the same entity would need its own occurrence path.
                    if pieces.first().is_some_and(|p: &PmiFace| p.body != body) {
                        return None;
                    }
                    pieces.push(PmiFace { body, face });
                }
            }
        }
        (!pieces.is_empty()).then_some(pieces)
    }
}

/// Caller-verified correspondence for this read. Indices address the linked
/// StepPmi vectors, never persisted identities or record numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Counterpart<'a> {
    pub document: &'a str,
    pub size: &'a str,
    pub position: &'a str,
    pub file: &'a str,
    pub dimension_index: usize,
    pub tolerance_index: usize,
}

#[derive(Debug, PartialEq)]
pub enum Difference {
    DiameterMm { xml: f64, part21: f64 },
    DiameterDeviationsMm { part21: [f64; 2] },
    DiameterFit { part21: PmiFit },
    DiameterDatum { part21: String },
    BasicLocationMm { location: String, xml: f64, part21: f64 },
    ZoneDiameterMm { xml: f64, part21: f64 },
    ZoneForm { part21: PmiZone },
    Wall,
    Datums { xml: Vec<String>, part21: Vec<String> },
    DatumFaces,
    Modifiers,
}

#[derive(Debug, PartialEq)]
pub enum Comparison {
    /// No evidence that the files describe the same requirement.
    Unlinked,
    /// External geometry, a linked record or part of the PMI could not be read.
    Unresolved,
    /// The basic distances to this axis could not be paired one to one.
    UnresolvedLocations,
    Agrees,
    Conflict(Vec<Difference>),
}

/// A single requirement with all its occurrence paths, even when no shape loaded.
#[derive(Debug)]
pub struct Resolution<'a> {
    pub bore: &'a Bore,
    /// XML face uid to all imported pieces of that face.
    pub faces: BTreeMap<&'a str, Vec<PmiFace>>,
    pub unresolved: Vec<&'a FaceLink>,
    /// Keep both source references even if the linked file is unavailable.
    pub counterpart: Option<Counterpart<'a>>,
    pub comparison: Comparison,
}

impl Bore {
    /// Rebind after each import. Keep each independent link visible even
    /// when the part is missing or only some UUIDs are known.
    pub fn resolve<'a>(&'a self, part: Option<&LinkedPart<'_>>, counterpart: Option<Counterpart<'a>>) -> Result<Resolution<'a>> {
        if let Some(link) = counterpart
            && (link.document != self.document || link.size != self.size || link.position != self.position || file_key(link.file) != self.file)
        {
            return Err(invalid("correspondence belongs to another document or requirement"));
        }
        let part = part.filter(|p| p.file == self.file);
        let mut faces = BTreeMap::new();
        let mut unresolved = Vec::new();
        let mut used = BTreeSet::new();
        for link in std::iter::once(&self.wall).chain(self.datums.iter().map(|d| &d.face)) {
            if let Some(pieces) = part.and_then(|p| p.faces(link)) {
                if pieces.iter().any(|piece| !used.insert(*piece)) {
                    return Err(invalid("distinct external targets resolve to the same face"));
                }
                faces.insert(link.uid.as_str(), pieces);
            } else {
                unresolved.push(link);
            }
        }
        let mut result = Resolution { bore: self, faces, unresolved, counterpart, comparison: Comparison::Unresolved };
        if let Some(part) = part
            && result.unresolved.is_empty()
        {
            result.comparison = match counterpart {
                Some(link) => result.compare(part, link)?,
                None => Comparison::Unlinked,
            };
        }
        Ok(result)
    }
}

fn same_faces(items: &[PmiItem], faces: &[PmiFace]) -> bool {
    items.len() == faces.len()
        && items.iter().all(|item| matches!(item, PmiItem::Face(f) if faces.binary_search(f).is_ok()))
        && items.iter().collect::<BTreeSet<_>>().len() == items.len()
}

// Allow only roundoff after conversion to mm. No absolute floor: zero is distinct
// from even a very small nonzero requirement.
fn same_mm(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-12 * a.abs().max(b.abs())
}

impl Resolution<'_> {
    // A linear distance can be written either way round. Its ends must identify
    // the derived axis (not the wall surface) and the whole mapped datum feature.
    fn compare_locations(&self, pmi: &StepPmi, wall: &[PmiFace], differences: &mut Vec<Difference>) -> bool {
        let axis = |end: &[PmiItem]| matches!(end, [PmiItem::Centre(face)] if wall.binary_search(face).is_ok());
        let mut distances = BTreeMap::new();
        for dim in &pmi.dimensions {
            let PmiMeasured::Distance { from, to } = &dim.measured else { continue };
            if dim.qualifier != Some(PmiQualifier::Theoretical) {
                continue;
            }
            let origin = match (axis(from), axis(to)) {
                (true, false) => to,
                (false, true) => from,
                (false, false) => continue,
                (true, true) => return false,
            };
            // Part 21 resolves a centre only for a single imported face.
            if wall.len() != 1 || dim.deviations.is_some() || dim.fit.is_some() || dim.datum.is_some() {
                return false;
            }
            let mut datums = self.bore.datums.iter();
            let Some(datum) = datums.find(|d| self.faces.get(d.face.uid.as_str()).is_some_and(|faces| same_faces(origin, faces))) else {
                return false;
            };
            if distances.insert(datum.feature.as_str(), dim.value).is_some() {
                return false;
            }
        }
        let mut complete = distances.len() == self.bore.locations.len();
        for location in &self.bore.locations {
            let Some(&part21) = distances.get(location.origin.as_str()) else {
                complete = false;
                continue;
            };
            if !same_mm(location.mm, part21) {
                differences.push(Difference::BasicLocationMm { location: location.uid.clone(), xml: location.mm, part21 });
            }
        }
        complete
    }

    fn compare(&self, part: &LinkedPart<'_>, link: Counterpart<'_>) -> Result<Comparison> {
        let bore = self.bore;
        let (Some(size), Some(position)) = (part.pmi.dimensions.get(link.dimension_index), part.pmi.tolerances.get(link.tolerance_index)) else {
            return Ok(Comparison::Unresolved);
        };
        let PmiMeasured::Size { size: PmiSize::Diameter, items } = &size.measured else {
            return Err(invalid("linked dimension is not a diameter"));
        };
        if position.kind != PmiToleranceKind::Position {
            return Err(invalid("linked tolerance is not a position tolerance"));
        }
        let mut differences = Vec::new();
        let wall = self.faces.get(bore.wall.uid.as_str()).ok_or_else(|| invalid("missing wall"))?;
        if !same_faces(items, wall) || !same_faces(&position.items, wall) {
            differences.push(Difference::Wall);
        }
        if !same_mm(size.value, bore.diameter_mm) {
            differences.push(Difference::DiameterMm { xml: bore.diameter_mm, part21: size.value });
        }
        if let Some(part21) = size.deviations {
            differences.push(Difference::DiameterDeviationsMm { part21 });
        }
        if let Some(fit) = &size.fit {
            differences.push(Difference::DiameterFit { part21: fit.clone() });
        }
        if let Some(datum) = &size.datum {
            differences.push(Difference::DiameterDatum { part21: datum.clone() });
        }
        if position.zone != PmiZone::Diameter {
            differences.push(Difference::ZoneForm { part21: position.zone });
        } else if !same_mm(position.value_mm, bore.zone_diameter_mm) {
            differences.push(Difference::ZoneDiameterMm { xml: bore.zone_diameter_mm, part21: position.value_mm });
        }
        if size.qualifier.is_some() || position.material.is_some() || position.datums.iter().any(|d| d.material.is_some()) {
            differences.push(Difference::Modifiers);
        }
        let xml: Vec<_> = bore.datums.iter().map(|d| d.label.clone()).collect();
        let part21: Vec<_> = position.datums.iter().map(|d| d.label.clone()).collect();
        if xml != part21 {
            differences.push(Difference::Datums { xml, part21 });
        }
        // Check the feature under each letter independently of its position.
        // Moving a compartment alone does not move its face.
        for reference in &position.datums {
            let Some(datum) = bore.datums.iter().find(|d| d.label == reference.label) else { continue };
            let mut candidates = part.pmi.datums.iter().filter(|d| d.label == reference.label);
            let Some(feature) = candidates.next() else { return Ok(Comparison::Unresolved) };
            if candidates.next().is_some() {
                return Ok(Comparison::Unresolved);
            }
            if !self.faces.get(datum.face.uid.as_str()).is_some_and(|faces| same_faces(&feature.items, faces)) {
                differences.push(Difference::DatumFaces);
                break;
            }
        }
        let locations_complete = self.compare_locations(&part.pmi, wall, &mut differences);
        Ok(if !differences.is_empty() {
            Comparison::Conflict(differences)
        } else if !locations_complete {
            Comparison::UnresolvedLocations
        } else if !part.not_read.is_empty() {
            // A partial read can leave a different same-letter datum as the only candidate.
            Comparison::Unresolved
        } else {
            Comparison::Agrees
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::step_xml_pmi::read_e4;

    #[test]
    fn rebinds_every_piece_of_a_split_wall_without_guessing_across_bodies_or_files() {
        let bore = read_e4("pair.stpx", include_str!("../../tests/fixtures/step/assembly.stpx")).unwrap();
        let mut part = LinkedPart {
            file: "plate.stp",
            pmi: StepPmi::default(),
            not_read: Vec::new(),
            face_ids: BTreeMap::from([(bore.wall.uuid.clone(), 42)]),
            origins: vec![&[42, 17, 42]],
        };
        let bound = bore.resolve(Some(&part), None).unwrap();
        assert_eq!(bound.faces["wall"], [PmiFace { body: 0, face: 0 }, PmiFace { body: 0, face: 2 }]);
        assert_eq!(bound.unresolved.len(), 3);
        part.origins = vec![&[17, 42]];
        assert_eq!(bore.resolve(Some(&part), None).unwrap().faces["wall"], [PmiFace { body: 0, face: 1 }]);
        part.origins.push(&[42]);
        assert_eq!(bore.resolve(Some(&part), None).unwrap().unresolved.len(), 4);
        part.origins.pop();
        part.file = "other.stp";
        assert_eq!(bore.resolve(Some(&part), None).unwrap().unresolved.len(), 4);
    }
}
