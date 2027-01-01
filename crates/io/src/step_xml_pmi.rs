//! Part-level inspection requirements in an AP242 Domain Model assembly.
//!
//! The assembly reader owns placements and file access. This layer follows local
//! references in one E4 bore profile and joins them to explicitly identified
//! Part 21 faces. E3 uses only the linked part's PMI ([LinkedPart::read]).
//! Neither filenames nor labels establish correspondence between requirements.

mod domain;
mod linked;

use std::collections::BTreeSet;

use crate::{IoError, Result};
use domain::{Element, Targets, unique};
pub use linked::{Comparison, Counterpart, Difference, LinkedPart, Resolution};

fn invalid(reason: impl std::fmt::Display) -> IoError {
    IoError::Invalid(format!("STEP XML PMI: {reason}"))
}

/// One use of this part. The assembly reader supplies the transform by its local id.
#[derive(Debug, PartialEq)]
pub struct Usage {
    pub assembly: String,
    pub relationship: String,
    pub occurrence: String,
    pub placement: String,
}

/// A local reference to an ADVANCED_FACE in the part's external file.
#[derive(Debug, PartialEq)]
pub struct FaceLink {
    pub uid: String,
    pub uuid: String,
}

#[derive(Debug, PartialEq)]
pub struct Datum {
    pub uid: String,
    pub label: String,
    pub feature: String,
    pub face: FaceLink,
}

/// A theoretically exact distance from a datum feature to the bore axis.
#[derive(Debug, PartialEq)]
pub struct Location {
    pub uid: String,
    pub origin: String,
    pub mm: f64,
}

/// All uids are scoped to this XML document. The external UUIDs are scoped to the
/// indicated part file. The nominal diameter carries no implicit size tolerance.
#[derive(Debug, PartialEq)]
pub struct Bore {
    pub document: String,
    pub part: String,
    pub version: String,
    pub view: String,
    pub file: String,
    pub hole: String,
    pub wall: FaceLink,
    pub axis: String,
    pub size: String,
    pub diameter_mm: f64,
    pub position: String,
    pub zone: String,
    pub zone_diameter_mm: f64,
    pub system: String,
    /// Primary first, in compartment order.
    pub datums: Vec<Datum>,
    pub locations: Vec<Location>,
    pub uses: Vec<Usage>,
}

fn measure(ids: &Targets<'_>, data: &Element, owner: &Element, field: &str) -> Result<f64> {
    let value = owner.one(field)?.require(field, "NumericalValue")?;
    value.only(&["Unit", "ValueComponent"])?;
    let unit = ids.get(data, value.reference("Unit")?, "Unit", "Unit")?;
    if unit.one("Name")?.value("ClassString")? != "metre" || unit.one("Prefix")?.value("ClassString")? != "milli" {
        return Err(invalid("expected a millimetre unit"));
    }
    let mm = value.value("ValueComponent")?.parse::<f64>().map_err(invalid)?;
    if !mm.is_finite() || mm < 0.0 || (owner.kind() == "DiameterSize" && mm == 0.0) {
        return Err(invalid(format!("invalid {field}")));
    }
    Ok(mm)
}

fn file_key(url: &str) -> &str {
    url.strip_prefix("./").unwrap_or(url)
}

struct Geometry<'a> {
    ids: &'a Targets<'a>,
    data: &'a Element,
    items: &'a Element,
    file: &'a str,
}

impl<'a> Geometry<'a> {
    fn new(ids: &'a Targets<'a>, data: &'a Element, view: &Element) -> Result<Self> {
        let representations = data.one("RepresentationContext")?.one("Representations")?;
        let model = ids.get(representations, view.reference("DefiningGeometry")?, "Representation", "ExternalAdvancedBrepShapeRepresentation")?;
        let file = ids.get(data, model.reference("ExternalFile")?, "File", "DigitalFile")?.one("Id")?.attr("id")?;
        Ok(Self { ids, data, items: model.one("Items")?, file: file_key(file) })
    }

    fn face(&self, feature: &Element) -> Result<FaceLink> {
        let uid = feature.reference("RepresentedGeometry")?;
        unique(self.items.named("RepresentationItem").filter(|item| item.attr("uidRef").ok() == Some(uid)), "representation item")?;
        let link = self.ids.get(self.data, uid, "ExternalRefBaseObject", "ExternalRefBaseObject")?;
        if link.attr("typeRef")? != "AdvancedFace" || file_key(link.attr("URL")?) != self.file {
            return Err(invalid(format!("'{uid}' must name an AdvancedFace in the defining file")));
        }
        let uuid = link.one("extIdRef")?.value("UUID")?;
        Ok(FaceLink { uid: uid.into(), uuid: uuid.into() })
    }
}

fn datums(view: &Element, system: &Element, geometry: &Geometry<'_>) -> Result<Vec<Datum>> {
    let compartments = system.one("Constituents")?;
    if !(1..=3).contains(&compartments.children.len()) {
        return Err(invalid("expected one to three datum compartments"));
    }
    let mut datums = Vec::new();
    for compartment in &compartments.children {
        compartment.only(&["Base"])?;
        let base = compartment.require("DatumReferenceCompartment", "DatumReferenceCompartment")?.reference("Base")?;
        let datum = geometry.ids.get(view, base, "ShapeElement", "Datum")?;
        let feature =
            unique(view.named("ShapeElement").filter(|e| e.kind() == "DatumFeature" && e.reference("OfDatum").ok() == Some(base)), "datum feature")?;
        let label = datum.one("Identification")?.value("IdentifierString")?;
        datums.push(Datum { uid: base.into(), label: label.into(), feature: feature.uid()?.into(), face: geometry.face(feature)? });
    }
    Ok(datums)
}

fn locations(ids: &Targets<'_>, data: &Element, axis: &str, datums: &[Datum]) -> Result<Vec<Location>> {
    let mut result = Vec::new();
    for dimension in data.named("GeometricDimension").filter(|d| d.kind() == "LinearDistance") {
        dimension.only(&["Auxiliary", "DimensionValue", "Id", "TheoreticalExact", "TolerancePrinciple", "Origin", "Target"])?;
        let origin = dimension.reference("Origin")?;
        if dimension.value("Auxiliary")? != "false"
            || dimension.value("TheoreticalExact")? != "true"
            || dimension.reference("Target")? != axis
            || !datums.iter().any(|d| d.feature == origin)
        {
            return Err(invalid("expected a basic location from a datum feature to this axis"));
        }
        if result.iter().any(|d: &Location| d.origin == origin) {
            return Err(invalid("duplicate basic location"));
        }
        result.push(Location { uid: dimension.uid()?.into(), origin: origin.into(), mm: measure(ids, data, dimension, "DimensionValue")? });
    }
    Ok(result)
}

fn uses(ids: &Targets<'_>, view: &Element, assembly: &Element) -> Result<Vec<Usage>> {
    let mut uses = Vec::new();
    let mut seen = BTreeSet::new();
    for usage in assembly.named("ViewOccurrenceRelationship") {
        let id = usage.require("ViewOccurrenceRelationship", "NextAssemblyOccurrenceUsage")?.reference("Related")?;
        ids.get(view, id, "Occurrence", "SingleOccurrence")?;
        if !seen.insert(id) {
            return Err(invalid(format!("Related '{id}' must identify a distinct SingleOccurrence of the part")));
        }
        let placement = usage.one("Placement")?.one("CartesianTransformation")?.require("CartesianTransformation", "CartesianTransformation")?;
        uses.push(Usage {
            assembly: assembly.uid()?.into(),
            relationship: usage.uid()?.into(),
            occurrence: id.into(),
            placement: placement.uid()?.into(),
        });
    }
    Ok(uses)
}

/// Read the single-bore profile: one detail, its direct uses in one assembly,
/// a diameter and a cylindrical position tolerance on the derived axis.
/// Unsupported or ambiguous links are errors. No file is opened here.
pub fn read_e4(document: &str, xml: &str) -> Result<Bore> {
    let root = domain::read(xml)?;
    let ids = Targets::new(&root)?;
    let data = root.one("DataContainer")?.require("DataContainer", "AP242DataContainer")?;
    let mut views = Vec::new();
    for part in data.named("Part") {
        let version = part.one("Versions")?.one("PartVersion")?;
        views.push((part, version, version.one("Views")?.one("PartView")?));
    }
    let (part, version, view) = unique(views.iter().copied().filter(|(_, _, v)| v.kind() == "PartView"), "detail view")?;
    let (_, _, assembly) = unique(views.iter().copied().filter(|(_, _, v)| v.kind() == "AssemblyDefinition"), "assembly view")?;
    let size = unique(data.named("GeometricDimension").filter(|d| d.kind() == "DiameterSize"), "DiameterSize")?;
    size.only(&["Auxiliary", "DimensionValue", "Id", "TheoreticalExact", "TolerancePrinciple", "IsAppliedTo", "GeometryType"])?;
    if size.value("Auxiliary")? != "false" || size.value("TheoreticalExact")? != "false" || size.value("TolerancePrinciple")? != "default" {
        return Err(invalid("expected a nominal diameter"));
    }
    if size.value("GeometryType")? != "circular_or_cylindrical_diameter" {
        return Err(invalid("unsupported diameter GeometryType"));
    }
    let hole = ids.get(view, size.reference("IsAppliedTo")?, "ShapeElement", "ShapeElement")?;
    let position = data.one("GeometricTolerance")?.require("GeometricTolerance", "PositionTolerance")?;
    position.only(&["AppliedTo", "Id", "ToleranceValue", "DatumSystem"])?;
    let axis = ids.get(view, position.reference("AppliedTo")?, "ShapeElement", "CentreOfSymmetry")?;
    if axis.one("DerivedFrom")?.reference("ShapeElement")? != hole.uid()? {
        return Err(invalid("the position axis is not derived from the diameter target"));
    }
    let zone = unique(view.named("ShapeElement").filter(|e| e.kind() == "ToleranceZone"), "ToleranceZone")?;
    zone.only(&["Id", "FormType", "ZoneFor"])?;
    if zone.one("ZoneFor")?.reference("GeometricTolerance")? != position.uid()? || zone.value("FormType")? != "within_a_cylinder" {
        return Err(invalid("expected a cylindrical zone for this position tolerance"));
    }
    let geometry = Geometry::new(&ids, data, view)?;
    let system = ids.get(view, position.reference("DatumSystem")?, "ShapeElement", "DatumSystem")?;
    system.only(&["Id", "ProductDefinitional", "Constituents"])?;
    let datums = datums(view, system, &geometry)?;
    let wall = geometry.face(hole)?;
    let mut faces = BTreeSet::from([&wall.uuid]);
    if datums.iter().any(|datum| !faces.insert(&datum.face.uuid)) {
        return Err(invalid("the wall and datum features must reference distinct faces"));
    }
    if datums.iter().map(|d| &d.label).collect::<BTreeSet<_>>().len() != datums.len() {
        return Err(invalid("ambiguous datum letters"));
    }
    Ok(Bore {
        document: document.into(),
        part: part.uid()?.into(),
        version: version.uid()?.into(),
        view: view.uid()?.into(),
        file: geometry.file.into(),
        hole: hole.uid()?.into(),
        wall,
        axis: axis.uid()?.into(),
        size: size.uid()?.into(),
        diameter_mm: measure(&ids, data, size, "DimensionValue")?,
        position: position.uid()?.into(),
        zone: zone.uid()?.into(),
        zone_diameter_mm: measure(&ids, data, position, "ToleranceValue")?,
        system: system.uid()?.into(),
        locations: locations(&ids, data, axis.uid()?, &datums)?,
        datums,
        uses: uses(&ids, view, assembly)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLATE: &str = include_str!("../tests/fixtures/step/assembly.stpx");

    fn read(xml: &str) -> Bore {
        read_e4("pair.stpx", xml).unwrap()
    }

    #[test]
    fn one_requirement_two_paths_and_four_missing_external_faces() {
        let bore = read(PLATE);
        assert_eq!((&*bore.part, &*bore.version, &*bore.view, &*bore.file), ("p", "pv", "child", "plate.stp"));
        assert_eq!((&*bore.hole, &*bore.axis, &*bore.size, &*bore.position), ("hole", "axis", "size", "pos"));
        assert_eq!((bore.diameter_mm, bore.zone_diameter_mm), (10.0, 0.20));
        assert_eq!(bore.locations.iter().map(|d| (d.origin.as_str(), d.mm)).collect::<Vec<_>>(), [("fB", 20.0), ("fC", 15.0)]);
        // The structure reader owns the placements (ti at x=0, tj at x=80 mm).
        assert_eq!(
            bore.uses.iter().map(|u| (u.relationship.as_str(), u.occurrence.as_str(), u.placement.as_str())).collect::<Vec<_>>(),
            [("ui", "i", "ti"), ("uj", "j", "tj")]
        );
        let result = bore.resolve(None, None).unwrap();
        assert_eq!(result.comparison, Comparison::Unresolved);
        assert!(result.faces.is_empty());
        assert_eq!(result.unresolved.iter().map(|f| f.uid.as_str()).collect::<Vec<_>>(), ["wall", "planeA", "planeB", "planeC"]);
    }

    #[test]
    fn references_have_a_type_and_an_owner() {
        for (before, after, reason) in [
            (r#"AppliedTo uidRef="axis""#, r#"AppliedTo uidRef="mm""#, "found Unit"),
            (r#"Related uidRef="j""#, r#"Related uidRef="child""#, "found PartView"),
            (r#"IsAppliedTo uidRef="hole""#, r#"IsAppliedTo uidRef="axis""#, "ShapeElement"),
            (r#"DerivedFrom><ShapeElement uidRef="hole""#, r#"DerivedFrom><ShapeElement uidRef="fA""#, "derived"),
            (r#"GeometricTolerance uidRef="pos""#, r#"GeometricTolerance uidRef="size""#, "cylindrical zone"),
            (r#"Base uidRef="dB""#, r#"Base uidRef="fB""#, "Datum"),
            (r#"uid="mag""#, r#"uid="nom""#, "duplicate uid"),
            ("<GeometryType>circular_or_cylindrical_diameter</GeometryType>", "", "GeometryType"),
            ("<ValueComponent>0.20", "<ValueComponent>NaN", "ToleranceValue"),
            ("<ClassString>milli", "<ClassString>centi", "millimetre"),
            (r#"Related uidRef="j""#, r#"Related uidRef="i""#, "distinct SingleOccurrence"),
            (r#"Related uidRef="j""#, r#"Related uidRef="absent""#, "missing SingleOccurrence"),
            ("AdvancedFace", "Unit", "AdvancedFace"),
            ("./plate.stp", "./other.stp", "defining file"),
        ] {
            let xml = PLATE.replacen(before, after, 1);
            let error = read_e4("pair.stpx", &xml).unwrap_err().to_string();
            assert!(error.contains(reason), "{before}: {error}");
        }
    }

    #[test]
    fn namespaces_are_scoped_and_the_xml_reader_is_bounded() {
        let renamed = PLATE.replace("xmlns:m=", "xmlns:z=").replace("m:", "z:").replace("xmlns:xsi=", "xmlns:s=").replace("xsi:", "s:");
        assert_eq!(read(&renamed), read(PLATE));
        let local = PLATE.replace(
            "xsi:type=\"m:DiameterSize\"",
            r#"xmlns:d="https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model" xsi:type="d:DiameterSize""#,
        );
        assert_eq!(read(&local), read(PLATE));
        for xml in [
            PLATE.replace("https://standards.iso.org", "http://standards.iso.org"),
            PLATE.replace("XMLSchema-instance", "unrelated"),
            PLATE.replace("<GeometricTolerance uid=", r#"<GeometricTolerance xmlns:m="urn:other" uid="#),
            PLATE.replace("<DatumSystem ", "<m:DatumSystem "),
            PLATE.replace("<m:Uos ", r#"<m:Uos xml:base="elsewhere/" "#),
            format!("<!DOCTYPE m:Uos>{PLATE}"),
            PLATE.replace("<Header>", &format!("<Header>{}", "<n>".repeat(60))),
            PLATE.replace("<Header>", &format!("<Header>{}", "<n/>".repeat(17_000))),
            PLATE.replace("<Header>", &format!("<Header>{}", " ".repeat(2 << 20))),
            format!("{PLATE}{PLATE}"),
        ] {
            assert!(read_e4("pair.stpx", &xml).is_err());
        }
    }

    #[test]
    fn xml_text_decodes_only_character_references_and_the_five_xml_entities_once() {
        let named = PLATE.replace(">Plate<", ">Plate &amp; Bracket<");
        assert_eq!(read(&named), read(PLATE));
        let encoded = PLATE.replace(">B</IdentifierString>", ">B&amp;&lt;&gt;&quot;&apos;&#32;&#x2300;&amp;amp;</IdentifierString>");
        assert_eq!(read(&encoded).datums[1].label, "B&<>\"' ⌀&amp;");
        for bad in ["&custom;", "&nbsp;", "&#0;", "&#x1f;", "&#xD800;", "&#xFFFF;", "&#x110000;", "&#xno;"] {
            assert!(read_e4("pair.stpx", &named.replace("&amp;", bad)).is_err(), "{bad}");
        }
        assert!(read_e4("pair.stpx", &format!("&#32;{PLATE}")).is_err());
        assert!(read_e4("pair.stpx", &format!(r#"<!DOCTYPE m:Uos [<!ENTITY custom "Plate">]>{PLATE}"#)).is_err());
    }

    #[cfg(feature = "solidcore")]
    struct Plate {
        text: String,
        bodies: Vec<solidcraft_kernel::ImportedBody>,
        faces: [u64; 4],
    }

    #[cfg(feature = "solidcore")]
    fn plate_with_pmi() -> Plate {
        use cad_values::Vec3;
        use solidcraft_kernel::{
            self as kernel, FaceSurface, PmiDatum, PmiDatumRef, PmiDimension, PmiFace, PmiItem, PmiMeasured, PmiQualifier, PmiSize, PmiTolerance,
            PmiToleranceKind, PmiZone, StepPmi,
        };

        // An independent Part 21 source for the XML example. The synthetic UUID
        // correspondence below is supplied explicitly, never inferred from names.
        let plate = kernel::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 8.0)).unwrap();
        let tool = kernel::cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 10.0).unwrap();
        let body = kernel::boolean(&plate, &tool, kernel::BoolOp::Cut).unwrap().unwrap();
        let face = |normal: Option<Vec3>| {
            (0..body.face_count())
                .find(|&f| match kernel::face_surface(&body, f) {
                    Some(FaceSurface::Plane { normal: n, .. }) => normal == Some(n.vec()),
                    Some(FaceSurface::Cylinder { .. }) => normal.is_none(),
                    _ => false,
                })
                .unwrap()
        };
        let wall = face(None);
        let planes = [-Vec3::Z, -Vec3::X, -Vec3::Y].map(|n| face(Some(n)));
        let items = |face| vec![PmiItem::Face(PmiFace { body: 0, face })];
        let labels = ["A", "B", "C"];
        let mut pmi = StepPmi {
            datums: labels.into_iter().zip(planes).map(|(label, f)| PmiDatum { label: label.into(), items: items(f) }).collect(),
            dimensions: vec![PmiDimension {
                measured: PmiMeasured::Size { size: PmiSize::Diameter, items: items(wall) },
                value: 10.0,
                deviations: None,
                qualifier: None,
                fit: None,
                datum: None,
            }],
            tolerances: vec![PmiTolerance {
                kind: PmiToleranceKind::Position,
                name: "independent name".into(),
                value_mm: 0.20,
                zone: PmiZone::Diameter,
                material: None,
                items: items(wall),
                datums: labels.into_iter().map(|label| PmiDatumRef { label: label.into(), material: None, common: Vec::new() }).collect(),
            }],
        };
        for (plane, value) in [(planes[1], 20.0), (planes[2], 15.0)] {
            pmi.dimensions.push(PmiDimension {
                measured: PmiMeasured::Distance { from: items(plane), to: vec![PmiItem::Centre(PmiFace { body: 0, face: wall })] },
                value,
                qualifier: Some(PmiQualifier::Theoretical),
                deviations: None,
                fit: None,
                datum: None,
            });
        }
        let product = kernel::ExportBody { name: "plate".into(), body: &body, color: None };
        let header = kernel::StepHeader { edition: kernel::Ap242Edition::Third, ..Default::default() };
        let written = kernel::step_export_bodies_with_pmi(&[product], &header, |_, _| String::new(), &pmi).unwrap();
        let import = kernel::step_import(&written.text).unwrap();
        let faces = [wall, planes[0], planes[1], planes[2]].map(|face| written.face_ids[0][face]);
        Plate { text: written.text, bodies: import.bodies, faces }
    }

    #[cfg(feature = "solidcore")]
    const LINK: Counterpart<'static> =
        Counterpart { document: "pair.stpx", size: "size", position: "pos", file: "plate.stp", dimension_index: 0, tolerance_index: 0 };

    #[cfg(feature = "solidcore")]
    impl Plate {
        fn linked(&self) -> LinkedPart<'_> {
            let mut part = LinkedPart::read("plate.stp", &self.text, &self.bodies).unwrap();
            for (i, face) in self.faces.into_iter().enumerate() {
                part.face_ids.insert(format!("c6c3e3ed-5280-4bd0-96ef-ee6c7d81211{i}"), face);
            }
            part
        }
    }

    #[cfg(feature = "solidcore")]
    fn compare(bore: &Bore, part: &LinkedPart<'_>) -> Comparison {
        bore.resolve(Some(part), Some(LINK)).unwrap().comparison
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_nominal_diameter_has_neither_deviations_nor_a_fit() {
        let bore = read(PLATE);
        let plate = plate_with_pmi();
        let mut part = plate.linked();
        let deviations = [0.1, -0.05];
        part.pmi.dimensions[0].deviations = Some(deviations);
        assert_eq!(compare(&bore, &part), Comparison::Conflict(vec![Difference::DiameterDeviationsMm { part21: deviations }]));

        let mut part = plate.linked();
        let fit = solidcraft_kernel::PmiFit { deviation: "H".into(), grade: "7".into() };
        part.pmi.dimensions[0].fit = Some(fit.clone());
        assert_eq!(compare(&bore, &part), Comparison::Conflict(vec![Difference::DiameterFit { part21: fit }]));
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_datum_established_by_the_diameter_is_a_separate_requirement() {
        let plate = plate_with_pmi();
        let mut part = plate.linked();
        part.pmi.dimensions[0].datum = Some("D".into());
        assert_eq!(compare(&read(PLATE), &part), Comparison::Conflict(vec![Difference::DiameterDatum { part21: "D".into() }]));
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn basic_locations_match_by_datum_feature_and_axis_in_either_order() {
        use solidcraft_kernel::PmiMeasured;
        let bore = read(PLATE);
        let plate = plate_with_pmi();
        let mut part = plate.linked();
        part.pmi.dimensions[1].value = 25.0;
        assert_eq!(
            compare(&bore, &part),
            Comparison::Conflict(vec![Difference::BasicLocationMm { location: "locB".into(), xml: 20.0, part21: 25.0 }])
        );
        part.pmi.dimensions[1].value = 20.0;
        part.pmi.dimensions.swap(1, 2);
        let PmiMeasured::Distance { from, to } = &mut part.pmi.dimensions[1].measured else { panic!("expected the distance from C") };
        std::mem::swap(from, to);
        assert_eq!(compare(&bore, &part), Comparison::Agrees);
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn missing_ambiguous_or_unrelated_distances_cannot_confirm_a_location() {
        use solidcraft_kernel::{PmiMeasured, PmiQualifier};
        let bore = read(PLATE);
        let plate = plate_with_pmi();
        let mut part = plate.linked();
        let distance = part.pmi.dimensions.pop().unwrap();
        assert_eq!(compare(&bore, &part), Comparison::UnresolvedLocations);
        part.pmi.dimensions.extend([distance.clone(), distance]);
        assert_eq!(compare(&bore, &part), Comparison::UnresolvedLocations);

        let mut part = plate.linked();
        part.pmi.dimensions[1].qualifier = Some(PmiQualifier::Auxiliary);
        assert_eq!(compare(&bore, &part), Comparison::UnresolvedLocations);
        let mut part = plate.linked();
        let PmiMeasured::Distance { to, .. } = &mut part.pmi.dimensions[1].measured else { panic!("expected the distance from B") };
        *to = part.pmi.tolerances[0].items.clone(); // The wall itself is not the axis.
        assert_eq!(compare(&bore, &part), Comparison::UnresolvedLocations);
        let mut part = plate.linked();
        let PmiMeasured::Distance { from, .. } = &mut part.pmi.dimensions[1].measured else { panic!("expected the distance from B") };
        *from = part.pmi.datums[0].items.clone(); // Same value, measured from A instead of B.
        assert_eq!(compare(&bore, &part), Comparison::UnresolvedLocations);
        let mut part = plate.linked();
        part.not_read.push("datum B: unmapped feature".into());
        assert_eq!(compare(&bore, &part), Comparison::Unresolved);
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn millimetres_allow_conversion_roundoff_but_no_absolute_tolerance() {
        let bore = read(&PLATE.replace(">0.20<", ">0.03<"));
        let plate = plate_with_pmi();
        let mut part = plate.linked();
        part.pmi.tolerances[0].value_mm = 0.00003 * 1000.0;
        assert_ne!(part.pmi.tolerances[0].value_mm, bore.zone_diameter_mm);
        assert_eq!(compare(&bore, &part), Comparison::Agrees);

        let bore = read(PLATE);
        let mut part = plate.linked();
        part.pmi.dimensions[0].value = 10.0_f64.next_up();
        assert_eq!(compare(&bore, &part), Comparison::Agrees);
        part.pmi.dimensions[0].value = 10.00001;
        assert_eq!(compare(&bore, &part), Comparison::Conflict(vec![Difference::DiameterMm { xml: 10.0, part21: 10.00001 }]));

        let mut part = plate.linked();
        part.pmi.dimensions[1].value = 20.0_f64.next_down();
        assert_eq!(compare(&bore, &part), Comparison::Agrees);

        let mut part = plate.linked();
        part.pmi.tolerances[0].value_mm = 1e-15;
        let zero = read(&PLATE.replace(">0.20<", ">0<"));
        assert_eq!(compare(&zero, &part), Comparison::Conflict(vec![Difference::ZoneDiameterMm { xml: 0.0, part21: 1e-15 }]));
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn linked_part_supplies_e3_pmi_and_checks_e4_only_with_explicit_identity() {
        let plate = plate_with_pmi();
        let mut part = plate.linked();
        assert!(part.not_read.is_empty(), "{:?}", part.not_read);
        assert_eq!(part.pmi.dimensions[0].value, 10.0);
        assert_eq!(part.pmi.tolerances[0].value_mm, 0.20);

        let bore = read(PLATE);
        let link = LINK;
        let mapping = std::mem::take(&mut part.face_ids);
        assert_eq!(bore.resolve(Some(&part), Some(link)).unwrap().unresolved.len(), 4);
        part.face_ids = mapping;
        assert_eq!(bore.resolve(Some(&part), None).unwrap().comparison, Comparison::Unlinked);
        let resolved = bore.resolve(Some(&part), Some(link)).unwrap();
        assert_eq!(resolved.counterpart, Some(link));
        assert_eq!(resolved.comparison, Comparison::Agrees);
        assert!(bore.resolve(Some(&part), Some(Counterpart { document: "other.stpx", ..link })).is_err());

        let changed = read(&PLATE.replace(">0.20<", ">0.25<"));
        assert_eq!(
            changed.resolve(Some(&part), Some(link)).unwrap().comparison,
            Comparison::Conflict(vec![Difference::ZoneDiameterMm { xml: 0.25, part21: 0.20 }])
        );

        // A,C,B is valid input in its own right. Only the comparison disagrees.
        let swapped = read(
            &PLATE
                .replace(r#"Base uidRef="dB""#, r#"Base uidRef="tmp""#)
                .replace(r#"Base uidRef="dC""#, r#"Base uidRef="dB""#)
                .replace(r#"Base uidRef="tmp""#, r#"Base uidRef="dC""#),
        );
        assert_eq!(swapped.datums.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(), ["A", "C", "B"]);
        assert_eq!(
            swapped.resolve(Some(&part), Some(link)).unwrap().comparison,
            Comparison::Conflict(vec![Difference::Datums {
                xml: ["A", "C", "B"].map(String::from).to_vec(),
                part21: ["A", "B", "C"].map(String::from).to_vec()
            }])
        );
        part.pmi.tolerances[0].datums.swap(1, 2);
        assert_eq!(swapped.resolve(Some(&part), Some(link)).unwrap().comparison, Comparison::Agrees);
        part.pmi.tolerances[0].datums.swap(1, 2);
        let wrong_face = part.pmi.datums[1].items.clone();
        let old = std::mem::replace(&mut part.pmi.datums[0].items, wrong_face);
        assert_eq!(bore.resolve(Some(&part), Some(link)).unwrap().comparison, Comparison::Conflict(vec![Difference::DatumFaces]));
        part.pmi.datums[0].items = old;
        part.pmi.tolerances[0].items = part.pmi.datums[0].items.clone();
        assert_eq!(bore.resolve(Some(&part), Some(link)).unwrap().comparison, Comparison::Conflict(vec![Difference::Wall]));
        part.face_ids.remove(&bore.wall.uuid);
        let missing = bore.resolve(Some(&part), Some(link)).unwrap();
        assert_eq!(missing.unresolved, [&bore.wall]);
        assert_eq!(missing.counterpart, Some(link));
        assert_eq!(missing.comparison, Comparison::Unresolved);
    }
}
