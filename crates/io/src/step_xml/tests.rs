//! The STEP XML reader on small files written here by hand, after the examples of the recommended
//! practices.

use super::*;

const ED3: &str = "http://standards.iso.org/iso/ts/10303/-4442/ed-3/tech/xml-schema/domain_model";

const MM: &str = r#"<Unit uid="u-mm"><Kind><ClassString>SI system</ClassString></Kind><Name><ClassString>metre</ClassString></Name><Prefix><ClassString>milli</ClassString></Prefix><Quantity><ClassString>length</ClassString></Quantity></Unit>
<ExchangeContext uid="ec"><DefaultUnit uidRef="u-mm"/></ExchangeContext>"#;

/// A file with these objects, in the schema `namespace`.
fn file_in(namespace: &str, objects: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<n0:Uos xmlns:n0="{namespace}" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:schemaLocation="{namespace} DomainModel.xsd">
<Header xmlns=""><Name>test.stpx</Name><TimeStamp>2026-12-24T10:00:00</TimeStamp><OriginatingSystem>by hand</OriginatingSystem></Header>
<DataContainer xmlns="" xsi:type="n0:AP242DataContainer">
{objects}
</DataContainer>
</n0:Uos>"#
    )
}

fn file(objects: &str) -> String {
    file_in(ED3, objects)
}

/// A part `id` with this inside its one view.
fn part(id: &str, view: &str) -> String {
    format!(
        r#"<Part uid="p-{id}"><Id><Identifier uid="pid-{id}" id="{id}-01" idContextRef="o1"/></Id><Name><CharacterString>{id}</CharacterString></Name><PartTypes><ClassString>discrete</ClassString></PartTypes>
<Versions><PartVersion uid="pv-{id}"><Id id="A"/><Views><PartView uid="v-{id}" xsi:type="n0:AssemblyDefinition">{view}</PartView></Views></PartVersion></Versions></Part>"#
    )
}

/// The geometry of a view: a model in the file `f-<file>`.
fn shape(file: &str) -> String {
    format!(r#"<DefiningGeometry uidRef="m-{file}"/>"#)
}

/// The model and the `DigitalFile` that [`shape`] refers to.
fn stored(file: &str) -> String {
    format!(
        r#"<RepresentationContext uid="c-{file}" xsi:type="n0:GeometricCoordinateSpace"><Id id="/NULL"/><Representations><Representation uid="m-{file}" xsi:type="n0:ExternalGeometricModel"><Id id="{file}"/><ExternalFile uidRef="f-{file}"/></Representation></Representations><DimensionCount>3</DimensionCount></RepresentationContext>
<File uid="f-{file}" xsi:type="n0:DigitalFile"><Locations><ExternalItem uid="i-{file}"><Id id="{file}"/></ExternalItem></Locations></File>"#
    )
}

fn occurrence(name: &str) -> String {
    format!(r#"<Occurrence uid="occ-{name}" xsi:type="n0:SingleOccurrence"><Id id="{name}"/></Occurrence>"#)
}

fn usage(name: &str, placement: &str) -> String {
    format!(
        r#"<ViewOccurrenceRelationship uid="use-{name}" xsi:type="n0:NextAssemblyOccurrenceUsage"><Related uidRef="occ-{name}"/><RelationType><ClassString>next assembly occurrence</ClassString></RelationType><Placement>{placement}</Placement></ViewOccurrenceRelationship>"#
    )
}

fn matrix(turn: &str, shift: &str) -> String {
    format!(
        r#"<CartesianTransformation uid="t-{}"><RotationMatrix>{turn}</RotationMatrix><TranslationVector>{shift}</TranslationVector></CartesianTransformation>"#,
        shift.replace([' ', '.'], "_")
    )
}

const NO_TURN: &str = "1 0 0 0 1 0 0 0 1";

#[track_caller]
fn read_ok(xml: &str) -> Read {
    match read(xml.as_bytes()) {
        Ok(read) => read,
        Err(e) => panic!("{e}"),
    }
}

/// Bracket with two bolts, one turned.
fn bracket() -> String {
    let plate = part("bracket", &(usage("bolt.1", &matrix(NO_TURN, "10 20 30")) + &usage("bolt.2", &matrix("0 1 0 -1 0 0 0 0 1", "1.5,-2,0"))));
    let bolt = part("bolt", &(shape("bolt.stp") + &occurrence("bolt.1") + &occurrence("bolt.2")));
    file(&[MM, &plate, &bolt, &stored("bolt.stp")].concat())
}

#[test]
fn one_part_with_its_file() {
    let read = read_ok(&file(&[MM, &part("plate", &shape("plate.stp")), &stored("plate.stp")].concat()));
    let s = &read.structure;
    assert_eq!((s.schema, s.tops.as_slice(), s.parts.len()), (Schema::Edition3, &[0][..], 1));
    let plate = &s.parts[0];
    assert_eq!((plate.number.as_deref(), plate.name.as_deref(), plate.version.as_deref()), (Some("plate-01"), Some("plate"), Some("A")));
    assert_eq!((plate.geometry.as_slice(), plate.alternatives.len(), plate.children.len()), (&[0][..], 0, 0));
    assert_eq!(s.files, [File { path: "plate.stp".into(), format: None }]);
    assert_eq!(s.header.originating_system.as_deref(), Some("by hand"));
    assert!(read.warnings.is_empty() && read.skipped.is_empty(), "{read:?}");
}

/// The part is one, its placements two, each with the numbers and the unit of the file.
#[test]
fn an_assembly_places_one_part_twice() {
    let read = read_ok(&bracket());
    let s = &read.structure;
    assert_eq!((s.parts.len(), s.tops.as_slice(), s.files.len()), (2, &[0][..], 1));
    let children = &s.parts[0].children;
    assert_eq!(children.iter().map(|u| (u.part, u.name.as_deref())).collect::<Vec<_>>(), [(1, Some("bolt.1")), (1, Some("bolt.2"))]);
    let unit = LengthUnit::MILLIMETRE;
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    assert_eq!(children[0].placement, Placement::Axes { axes, origin: [10.0, 20.0, 30.0], unit });
    // The first three numbers are where the part's x axis points.
    let axes = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    assert_eq!(children[1].placement, Placement::Axes { axes, origin: [1.5, -2.0, 0.0], unit });
}

#[test]
fn a_subassembly_is_a_part_with_parts() {
    let top = part("top", &(usage("left", &matrix(NO_TURN, "0 0 0")) + &usage("right", &matrix(NO_TURN, "100 0 0"))));
    let sub = part("sub", &(occurrence("left") + &occurrence("right") + &usage("pin.1", &matrix(NO_TURN, "0 0 5"))));
    let pin = part("pin", &(shape("pin.stp") + &occurrence("pin.1")));
    let s = read_ok(&file(&[MM, &pin, &sub, &top, &stored("pin.stp")].concat())).structure;
    assert_eq!(s.parts.iter().map(Part::label).collect::<Vec<_>>(), ["top", "sub", "pin"]);
    assert_eq!(s.parts.iter().map(|p| p.children.len()).collect::<Vec<_>>(), [2, 1, 0]);
    assert_eq!(s.tops, [0]);
}

/// 7.3.2: the relationship is written with the geometry of the assembly, the frames each in the
/// coordinate space of their part, and each in the unit of that space.
#[test]
fn a_placement_by_two_frames_keeps_each_ones_unit() {
    let top = part("top", &(shape("top") + &usage("bolt.1", r#"<RepresentationRelationship uidRef="r1"/>"#)));
    let bolt = part("bolt", &(shape("bolt.stp") + &occurrence("bolt.1")));
    let inch = r#"<Unit uid="u-in"><Name><ClassString>inch</ClassString></Name><Quantity><ClassString>length</ClassString></Quantity></Unit>"#;
    let spaces = r#"<RepresentationContext uid="c-top" xsi:type="n0:GeometricCoordinateSpace"><Representations><Representation uid="m-top" xsi:type="n0:ComposedGeometricModel">
<RepresentationRelationship uid="r1" xsi:type="n0:GeometricRepresentationRelationshipWithPlacementTransformation"><Definitional>true</Definitional><Related uidRef="m-bolt.stp"/><Origin uidRef="a1"/><Target uidRef="a2"/></RepresentationRelationship>
</Representation></Representations><Items><RepresentationItem uid="a2" xsi:type="n0:AxisPlacement"><Axis>1,0.,0E+000</Axis><Position>7. 8 9</Position><RefDirection>0 0 0</RefDirection></RepresentationItem></Items></RepresentationContext>
<RepresentationContext uid="c-bolt" xsi:type="n0:GeometricCoordinateSpace"><Units><Unit uidRef="u-in"/></Units><Items><RepresentationItem uid="a1" xsi:type="n0:AxisPlacement"><Position>1 0 0</Position></RepresentationItem></Items></RepresentationContext>"#;
    let read = read_ok(&file(&[MM, inch, &top, &bolt, spaces, &stored("bolt.stp")].concat()));
    let s = &read.structure;
    let from = Frame { position: [1.0, 0.0, 0.0], axis: None, ref_direction: None, unit: LengthUnit::of("inch", None).unwrap() };
    let to = Frame { position: [7.0, 8.0, 9.0], axis: Some([1.0, 0.0, 0.0]), ref_direction: None, unit: LengthUnit::MILLIMETRE };
    assert_eq!(s.parts[0].children[0].placement, Placement::Frames { from, to });
    assert!(s.parts[0].geometry.is_empty(), "the bolt is no shape of the assembly itself");
    assert_eq!(read.warnings, ["1 axis placement gives a reference direction of no length: read as if none was given"]);
}

/// 7.1: each shape of a part has a relationship of its own. The part goes where its own shape is,
/// and a file that is put anywhere else is kept with where that is.
#[test]
fn each_shape_of_a_part_has_its_own_position() {
    fn shift(placement: Placement) -> f64 {
        let Placement::Axes { origin, .. } = placement else { panic!("not a matrix") };
        origin[0]
    }
    let relation = |uid: &str, shape: &str, shift: &str| {
        format!(
            r#"<RepresentationRelationship uid="{uid}" xsi:type="n0:GeometricRepresentationRelationshipWithCartesianTransformation"><Related uidRef="m-{shape}"/><Transformation><RotationMatrix>{NO_TURN}</RotationMatrix><TranslationVector>{shift}</TranslationVector></Transformation></RepresentationRelationship>"#
        )
    };
    let relations = [
        relation("own", "a.jt", "100 0 0"),
        relation("other", "a.stp", "200 0 0"),
        relation("same", "a.stp", "100 0 0"),
        relation("unread", "a.stp", "200 0"),
        relation("mine", "a.jt", "300 0 0"),
    ];
    let space = format!(
        r#"<RepresentationContext uid="c-top" xsi:type="n0:GeometricCoordinateSpace"><Representations><Representation uid="m-top" xsi:type="n0:ComposedGeometricModel">{}</Representation></Representations></RepresentationContext>"#,
        relations.concat()
    );
    let of = |given: &[&str]| {
        let refs: String = given.iter().map(|uid| format!(r#"<RepresentationRelationship uidRef="{uid}"/>"#)).collect();
        let view = shape("a.jt") + r#"<AuxiliaryGeometry><GeometricModel uidRef="m-a.stp"/></AuxiliaryGeometry>"# + &occurrence("a.1");
        let xml = file(&[MM, &part("top", &usage("a.1", &refs)), &part("a", &view), &space, &stored("a.jt"), &stored("a.stp")].concat());
        let read = read_ok(&xml);
        let s = &read.structure;
        let used = &s.parts[0].children[0];
        let elsewhere: Vec<_> = used.elsewhere.iter().map(|(file, at)| (s.files[*file].path.clone(), at.map(shift))).collect();
        (shift(used.placement), elsewhere, read.warnings.clone())
    };
    let stp = |at: Option<f64>| vec![("a.stp".to_string(), at)];
    // Whichever comes first.
    assert_eq!(of(&["own", "other"]), (100.0, stp(Some(200.0)), vec![]));
    assert_eq!(of(&["other", "own"]), (100.0, stp(Some(200.0)), vec![]));
    assert_eq!(of(&["own", "unread"]), (100.0, stp(None), vec![]));
    assert_eq!(of(&["own", "same"]), (100.0, vec![], vec![]));
    assert_eq!(of(&["own"]), (100.0, vec![], vec![]));
    // The file of the part's own shape is where the part is, whatever else is said of it.
    assert_eq!(of(&["own", "mine"]), (100.0, vec![], vec![]));
    let borrowed = "1 part was placed by the position given for another shape, because its own shape has none: `a.1` of `top`";
    assert_eq!(of(&["other"]), (200.0, vec![], vec![borrowed.to_string()]));
}

/// 7.3.1: the unit of the assembly's own coordinate space goes before the file's default.
#[test]
fn a_position_is_in_the_unit_of_its_assembly() {
    let top = part("top", &(r#"<DefiningGeometry uidRef="m-dummy"/>"#.to_string() + &usage("bolt.1", &matrix(NO_TURN, "1 2 3"))));
    let bolt = part("bolt", &(shape("bolt.stp") + &occurrence("bolt.1")));
    let space = r#"<Unit uid="u-m"><Name><ClassString>metre</ClassString></Name></Unit><RepresentationContext uid="c-top" xsi:type="n0:GeometricCoordinateSpace"><Units><Unit uidRef="u-m"/></Units><Representations><Representation uid="m-dummy" xsi:type="n0:GeometricModel"/></Representations></RepresentationContext>"#;
    let of = |objects: &[&str]| {
        let read = read_ok(&file(&objects.concat()));
        let Placement::Axes { unit, .. } = read.structure.parts[0].children[0].placement else { panic!("not a matrix") };
        (unit.mm, read.warnings)
    };
    assert_eq!(of(&[MM, space, &top, &bolt, &stored("bolt.stp")]), (1000.0, vec![]));
    let dummy = composed("m-dummy", &[]);
    assert_eq!(of(&[MM, &dummy, &top, &bolt, &stored("bolt.stp")]), (1.0, vec![]));
    let (mm, warnings) = of(&[&dummy, &top, &bolt, &stored("bolt.stp")]);
    assert_eq!((mm, warnings), (1.0, vec!["the file names no unit of length for 1 position: read as millimetres".to_string()]));
}

#[test]
fn units_of_length_by_name() {
    for (name, prefix, mm) in
        [("metre", Some("milli"), 1.0), ("Metre", None, 1000.0), ("meter", Some("centi"), 10.0), ("inch", None, 25.4), ("foot", None, 304.8)]
    {
        assert_eq!(LengthUnit::of(name, prefix).map(|u| u.mm), Some(mm), "{prefix:?} {name}");
    }
    assert_eq!(LengthUnit::of("cubit", None), None);
    let furlongs = MM.replace("metre", "furlong");
    let error = read(file(&[furlongs, part("a", &shape("a.stp")), stored("a.stp")].concat()).as_bytes());
    assert_eq!(error, Err(Error::UnknownUnit("millifurlong".into())));
}

/// A placement with a scale or a mirrored one is no place for a part: the part is left out by name.
#[test]
fn a_placement_that_cannot_be_read_leaves_its_part_out() {
    let scaled = |by: &str| matrix(NO_TURN, "0 0 0").replace("<Translation", &format!("<Scale>{by}</Scale><Translation"));
    let placed = |placement: &str| {
        let top = part("top", &(usage("bolt.1", placement) + &usage("bolt.2", &matrix(NO_TURN, "0 0 0"))));
        let bolt = part("bolt", &(shape("bolt.stp") + &occurrence("bolt.1") + &occurrence("bolt.2")));
        read_ok(&file(&[MM, &top, &bolt, &stored("bolt.stp")].concat()))
    };
    let of_size = placed(&scaled("1"));
    assert_eq!((of_size.structure.parts[0].children.len(), of_size.warnings), (2, vec![]));
    for placement in [
        scaled("2.0"),
        scaled("NaN"),
        scaled("inf"),
        scaled("-inf"),
        scaled("one"),
        matrix("1 0 0", "0 0 0"),
        matrix(NO_TURN, "0 nan 0"),
        matrix(NO_TURN, "0 1e999 0"),
        String::new(),
    ] {
        let read = placed(&placement);
        assert_eq!(read.structure.parts[0].children.len(), 1, "{placement}");
        assert_eq!(read.warnings, ["1 part was left out because the position can't be read or is not a rigid one: `bolt.1` of `top`"], "{placement}");
    }
}

/// The file of the one part of an assembly, as `written` has it: a `File` with the uid `f`.
fn file_of(written: &str) -> File {
    let model = r#"<RepresentationContext uid="c"><Representations><Representation uid="m" xsi:type="n0:ExternalGeometricModel"><ExternalFile uidRef="f"/></Representation></Representations></RepresentationContext>"#;
    read_ok(&file(&[&part("a", r#"<DefiningGeometry uidRef="m"/>"#), model, written].concat())).structure.files.remove(0)
}

#[test]
fn files_by_every_way_the_practice_names_them() {
    let item = |source: &str| {
        file_of(&format!(r#"<File uid="f" xsi:type="n0:DigitalFile"><Id id="other.stp"/><Locations><ExternalItem uid="i"><Id id="a b.stp"/><Source><IdentifierString>{source}</IdentifierString></Source></ExternalItem></Locations></File>"#)).path
    };
    assert_eq!(item("parts/left"), "parts/left/a b.stp");
    assert_eq!(item(r"parts\left\"), r"parts\left/a b.stp");
    assert_eq!(item("parts/a b.stp"), "parts/a b.stp", "a source that is the whole path");
    assert_eq!((item("."), item("/NULL")), ("a b.stp".to_string(), "a b.stp".to_string()));
    assert_eq!(item("../secret"), "../secret/a b.stp", "judged by who opens it, not here");
    let by_id = file_of(
        r#"<File uid="f" xsi:type="n0:DigitalFile"><FileFormat uidRef="ff"/><Id><Identifier uid="x" id="a.jt"/></Id></File><FormatProperty uid="ff"><DataFormat><ClassString>ISO 14306 JT</ClassString></DataFormat></FormatProperty>"#,
    );
    assert_eq!(by_id, File { path: "a.jt".into(), format: Some("ISO 14306 JT".into()) });
    let by_location = |external: &str| {
        file_of(&format!(r#"<File uid="f" xsi:type="n0:DigitalFile"><FileLocations><FileLocationIdentification uid="l">{external}<SourceId>sub</SourceId><SourceType>URL</SourceType></FileLocationIdentification></FileLocations></File>"#)).path
    };
    assert_eq!(by_location("<ExternalId>a.stp</ExternalId>"), "sub/a.stp");
    assert_eq!(by_location(""), "sub");
}

/// A path is looked up, not shown, so it is whole by both ways, and so is a name in it. By hand: four
/// folders of 124 characters with `/` between them are 499, so `/deep` ends at 504, past where a name to
/// show ends (500). Only of one past 4096 bytes, by which no file is opened, the end can be missing.
#[test]
fn a_path_is_whole_where_a_name_is_cut() {
    let digital = |inner: String| format!(r#"<File uid="f" xsi:type="n0:DigitalFile">{inner}</File>"#);
    let item = |folder: &str, name: &str| {
        digital(format!(
            r#"<Locations><ExternalItem uid="i"><Id id="{name}"/><Source><IdentifierString>{folder}</IdentifierString></Source></ExternalItem></Locations>"#
        ))
    };
    let location = |folder: &str, name: &str| {
        digital(format!(
            r#"<FileLocations><FileLocationIdentification uid="l"><ExternalId>{name}</ExternalId><SourceId>{folder}</SourceId><SourceType>URL</SourceType></FileLocationIdentification></FileLocations>"#
        ))
    };
    let folder = ["a", "b", "c", "d"].map(|c| c.repeat(124)).join("/") + "/deep";
    assert_eq!(folder.len(), 504);
    let name = "n".repeat(600) + ".stp";
    let too_long = "y/".repeat(2_500);
    for by in [&item as &dyn Fn(&str, &str) -> String, &location] {
        assert_eq!(file_of(&by(&folder, "a.stp")).path, format!("{folder}/a.stp"));
        assert_eq!(file_of(&by("/NULL", &name)).path, name);
        assert_eq!(file_of(&by("su&#9;b", "a&#10;.stp")).path, "su\tb/a\n.stp", "judged by who opens it");
        assert_eq!(file_of(&by(&too_long, "a.stp")).path, too_long[..4097], "still too long");
    }
    assert_eq!(file_of(&location(&(folder.clone() + "/a.stp"), "")).path, format!("{folder}/a.stp"), "a source that is the whole path");
    assert_eq!(file_of(&digital(format!(r#"<Id id="{name}"/>"#))).path, name, "with no location");

    // For a message it is short, and still ends with the name of the file.
    assert_eq!(shown_path("su\tb/a\n.stp"), "su\u{fffd}b/a\u{fffd}.stp");
    let (first, last) = (&folder[..250], &folder[254..]);
    assert_eq!(shown_path(&folder), format!("{first}…{last}"));
    assert_eq!(shown_path(&folder[..500]), folder[..500]);
}

/// A word that says what a file is counts as the file has it too: with a character of its own in it, it
/// is another one. A drawing is no shape, and a part with nothing else is none to read.
#[test]
fn a_word_is_compared_as_it_is_written() {
    let read_as = |kind: &str| {
        let typed = format!(r#"<File uid="f"><FileType><ClassString>{kind}</ClassString></FileType><Id id="a.stp"/></File>"#);
        read(file(&[part("a", &conforms("f")), typed].concat()).as_bytes()).map(|read| read.structure.files.len())
    };
    assert_eq!(read_as("drawing"), Err(Error::Nothing));
    assert_eq!(read_as("draw&#9;ing"), Ok(1));
}

/// 11.1 and 11.2: with the simplified placement a part names its files as documents, straight or
/// by a version of a document. A drawing is a document too, and no shape.
#[test]
fn files_named_as_documents() {
    let assigned = |to: &str, role: &str| {
        format!(
            r#"<DocumentAssignment uid="da-{to}"><AssignedDocument uidRef="{to}"/><Role><ClassString>{role}</ClassString></Role></DocumentAssignment>"#
        )
    };
    let view = assigned("f1", "mandatory") + &assigned("dv", "mandatory") + &assigned("f4", "mandatory") + &assigned("f3", "informative");
    let files = r#"<Document uid="d"><Versions><DocumentVersion uid="dv"><Views><DocumentDefinition uid="dd" xsi:type="n0:DigitalDocumentDefinition"><Files><DigitalFile uidRef="f2"/></Files></DocumentDefinition></Views></DocumentVersion></Versions></Document>
<File uid="f1"><Id id="a.stp"/></File><File uid="f2"><Id id="a.jt"/></File><File uid="f3"><Id id="b.stp"/></File><File uid="f4"><FileType><ClassString>drawing</ClassString></FileType><Id id="a.pdf"/></File>"#;
    let read = read_ok(&file(&[&part("a", &view), files].concat()));
    let names: Vec<&str> = read.structure.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!((names, &read.structure.parts[0].geometry), (vec!["a.stp", "a.jt"], &vec![0, 1]));
    let skipped: Vec<_> = read.skipped.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    assert_eq!(skipped, [("DigitalFile of type drawing", 1), ("DocumentAssignment", 1)]);
}

/// The assignment of the document `d` to a view.
fn conforms(d: &str) -> String {
    format!(r#"<DocumentAssignment uid="da-{d}"><AssignedDocument uidRef="{d}"/></DocumentAssignment>"#)
}

/// A document: for each of its versions, oldest first, the files of each definition ([`stored`]).
fn document(uid: &str, versions: &[&[&[&str]]]) -> String {
    let mut out = String::new();
    for (v, definitions) in versions.iter().enumerate() {
        out += &format!(r#"<DocumentVersion uid="{uid}-{v}"><Views>"#);
        for (i, files) in definitions.iter().enumerate() {
            let files: String = files.iter().map(|f| format!(r#"<DigitalFile uidRef="f-{f}"/>"#)).collect();
            out += &format!(
                r#"<DocumentDefinition uid="{uid}-{v}-{i}" xsi:type="n0:DigitalDocumentDefinition"><Files>{files}</Files></DocumentDefinition>"#
            );
        }
        out += "</Views></DocumentVersion>";
    }
    format!(r#"<Document uid="{uid}"><Versions>{out}</Versions></Document>"#)
}

/// Without a model, the definitions of one document are one shape (11.2), the first the part's own;
/// files of several documents are all its own. Of a document given as a whole, the newest version
/// with files is read, as of a part, and the older one is counted.
#[test]
fn one_document_is_one_shape_in_its_newest_version() {
    let files = ["old.stp", "new.jt", "new.stp", "more.stp"];
    let objects =
        [document("d", &[&[&["old.stp"]], &[&["new.jt"], &["new.stp"]], &[]]), document("e", &[&[&["more.stp"]]]), files.map(stored).concat()]
            .concat();
    let of = |documents: &[&str]| {
        let view: String = documents.iter().map(|d| conforms(d)).collect();
        let read = read_ok(&file(&[part("a", &view), objects.clone()].concat()));
        let names = |files: &[usize]| files.iter().map(|i| read.structure.files[*i].path.clone()).collect::<Vec<_>>();
        let part = &read.structure.parts[0];
        (names(&part.geometry), part.alternatives.iter().map(|files| names(files)).collect::<Vec<_>>(), read.skipped.get("DocumentVersion").copied())
    };
    let list = |files: &[&str]| files.iter().map(|f| f.to_string()).collect::<Vec<_>>();
    assert_eq!(of(&["d"]), (list(&["new.jt"]), vec![list(&["new.stp"])], Some(1)));
    assert_eq!(of(&["d-1"]), (list(&["new.jt"]), vec![list(&["new.stp"])], None), "given by its version");
    assert_eq!(of(&["d-0"]), (list(&["old.stp"]), vec![], None), "an older one that is asked for");
    assert_eq!(of(&["d", "e"]), (list(&["new.jt", "new.stp", "more.stp"]), vec![], Some(1)));
    assert_eq!(of(&["d-1", "e-0"]), (list(&["new.jt", "new.stp", "more.stp"]), vec![], None));
}

/// The top and the pin each get both shapes. The pin's first mandatory assignment counts even
/// after an informative one, and its second adds no shape. Both placements still count.
#[test]
fn a_document_version_counts_once_per_view() {
    let uses = usage("left", &matrix(NO_TURN, "0 0 0")) + &usage("right", &matrix(NO_TURN, "80 0 0"));
    let top = part("top", &(conforms("d-0") + &uses));
    let assigned = |id: &str, role: &str| {
        format!(
            r#"<DocumentAssignment uid="{id}"><AssignedDocument uidRef="d-0"/><Role><ClassString>{role}</ClassString></Role></DocumentAssignment>"#
        )
    };
    let view = assigned("note", "informative") + &assigned("first", "mandatory") + &assigned("again", "mandatory");
    let pin = part("pin", &(view + &occurrence("left") + &occurrence("right")));
    let doc = document("d", &[&[&["a.stp"], &["b.stp"]]]);
    let read = read_ok(&file(&[MM, &top, &pin, &doc, &stored("a.stp"), &stored("b.stp")].concat()));
    assert_eq!(read.skipped.get("DocumentAssignment"), Some(&1));
    let s = &read.structure;
    assert_eq!(s.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a.stp", "b.stp"]);
    assert_eq!(s.parts.len(), 2);
    for part in &s.parts {
        assert_eq!(part.geometry, [0]);
        assert_eq!(part.alternatives, [vec![1]]);
    }
    let children = &s.parts[0].children;
    assert_eq!(children.iter().map(|u| (u.part, u.name.as_deref())).collect::<Vec<_>>(), [(1, Some("left")), (1, Some("right"))]);
    assert_ne!(children[0].placement, children[1].placement);
}

/// Another shape of a part keeps its files together: those of a model split into two, those of one
/// definition of a document. A file of the part's own stays in it, a shape of nothing else is none, and
/// neither is the document of one half of a split model (11.2).
#[test]
fn another_shape_keeps_its_files_together() {
    let model = |uid: &str, files: &[&str]| {
        let related: String = files
            .iter()
            .map(|f| format!(r#"<RepresentationRelationship uid="r-{uid}-{f}" xsi:type="n0:GeneralGeometricRepresentationRelationship"><Related uidRef="m-{f}"/></RepresentationRelationship>"#))
            .collect();
        format!(
            r#"<RepresentationContext uid="c-{uid}"><Representations><Representation uid="{uid}" xsi:type="n0:ComposedGeometricModel">{related}</Representation></Representations></RepresentationContext>"#
        )
    };
    let view = [
        shape("own.jt"),
        r#"<AuxiliaryGeometry><GeometricModel uidRef="halves"/><GeometricModel uidRef="m-own.jt"/><GeometricModel uidRef="with-own"/></AuxiliaryGeometry>"#.into(),
        ["d1", "d2"].map(conforms).concat(),
    ]
    .concat();
    let files = ["own.jt", "a.stp", "b.stp", "c.stp", "d.stp", "e.stp", "f.stp"];
    let objects = [
        part("a", &view),
        model("halves", &["a.stp", "b.stp"]),
        model("with-own", &["own.jt", "c.stp"]),
        document("d1", &[&[&["b.stp"]]]),
        document("d2", &[&[&["d.stp", "e.stp"], &["f.stp"]]]),
        files.map(stored).concat(),
    ];
    let s = read_ok(&file(&objects.concat())).structure;
    let names = |shape: &[usize]| shape.iter().map(|i| s.files[*i].path.as_str()).collect::<Vec<_>>();
    assert_eq!(names(&s.parts[0].geometry), ["own.jt"]);
    let others: Vec<_> = s.parts[0].alternatives.iter().map(|files| names(files)).collect();
    assert_eq!(others, [vec!["a.stp", "b.stp"], vec!["own.jt", "c.stp"], vec!["d.stp", "e.stp"], vec!["f.stp"]]);
}

/// The model `uid`, made of others: each with the type of the relationship to it and what
/// that has besides.
fn composed(uid: &str, parts: &[(&str, &str, &str)]) -> String {
    let related: String = parts
        .iter()
        .map(|(model, kind, more)| format!(r#"<RepresentationRelationship uid="r-{uid}-{model}" xsi:type="n0:{kind}">{more}<Related uidRef="{model}"/></RepresentationRelationship>"#))
        .collect();
    format!(
        r#"<RepresentationContext uid="c-{uid}"><Representations><Representation uid="{uid}" xsi:type="n0:ComposedGeometricModel"><Id id="{uid}"/>{related}</Representation></Representations></RepresentationContext>"#
    )
}

const SAME: &str = "GeometricRepresentationRelationshipWithSameCoordinateSpace";
const MOVED: &str = "GeometricRepresentationRelationshipWithCartesianTransformation";
const BY_FRAMES: &str = "GeometricRepresentationRelationshipWithPlacementTransformation";

/// A piece of a shape with a position of its own there, or a mirrored one, is left out, and told once
/// for each part it is missing in, also where two shapes of a part have the same model. By hand: `a`
/// names the model twice and `b` once, so each piece is missing in two parts.
#[test]
fn a_piece_of_a_shape_in_another_place_is_told() {
    let of = |parts: &[(&str, &str, &str)]| {
        let twice = r#"<DefiningGeometry uidRef="m"/><AuxiliaryGeometry><GeometricModel uidRef="m"/></AuxiliaryGeometry>"#;
        let stored = ["a.stp", "b.stp", "c.stp", "d.stp"].map(stored).concat();
        let class = r#"<Classification uid="mirror"><Class><ClassString>mirroring</ClassString></Class></Classification>"#;
        let read =
            read_ok(&file(&[MM, class, &part("a", twice), &part("b", r#"<DefiningGeometry uidRef="m"/>"#), &composed("m", parts), &stored].concat()));
        (read.structure.files.into_iter().map(|f| f.path).collect::<Vec<_>>(), read.warnings)
    };
    let mirrored = r#"<ClassifiedAs><Classification uidRef="mirror"/></ClassifiedAs>"#;
    let unused = |files: &str| format!("{files} in the shape of no part: not read: ");
    let (files, warnings) = of(&[("m-a.stp", SAME, ""), ("m-b.stp", MOVED, ""), ("m-c.stp", SAME, ""), ("m-d.stp", SAME, "")]);
    assert_eq!(files, ["a.stp", "c.stp", "d.stp"]);
    let left_out = "models in the shapes of parts were left out because they have a position of their own there or are mirrored";
    assert_eq!(warnings, [format!("2 {left_out}: `b.stp` of `a`, `b.stp` of `b`")]);
    let (files, warnings) = of(&[("m-a.stp", SAME, ""), ("m-b.stp", BY_FRAMES, ""), ("m-c.stp", SAME, mirrored)]);
    assert_eq!(files, ["a.stp"]);
    let left_out = format!("4 {left_out}: `b.stp` of `a`, `c.stp` of `a`, `b.stp` of `b`, `c.stp` of `b`");
    assert_eq!(warnings, [left_out, unused("1 file of a geometric model is") + "`d.stp`"]);
    let (_, warnings) = of(&[("m-a.stp", SAME, "")]);
    assert_eq!(warnings, [unused("3 files of geometric models are") + "`b.stp`, `c.stp`, `d.stp`"]);
}

/// The model of an assembly refers to those of its parts by where they are. They come in as parts:
/// that is no geometry left out, whether or not the placement names the relationship. In a part that
/// has no parts of its own it is one, as in the mirrored shape of another part (7.7).
#[test]
fn an_ordinary_assembly_has_nothing_to_tell() {
    let bolt =
        part("bolt", &(shape("bolt.jt") + r#"<AuxiliaryGeometry><GeometricModel uidRef="m-bolt.stp"/></AuxiliaryGeometry>"# + &occurrence("bolt.1")));
    let turn = format!("<Transformation><RotationMatrix>{NO_TURN}</RotationMatrix><TranslationVector>1 2 3</TranslationVector></Transformation>");
    let space = composed("m", &[("m-weld.stp", SAME, ""), ("m-bolt.jt", MOVED, &turn), ("m-bolt.stp", MOVED, &turn)]);
    let own = r#"<DefiningGeometry uidRef="m"/>"#;
    let of = |parts: &str| read_ok(&file(&[MM, parts, &bolt, &space, &["weld.stp", "bolt.jt", "bolt.stp"].map(stored).concat()].concat()));
    for placement in [
        r#"<RepresentationRelationship uidRef="r-m-m-bolt.jt"/><RepresentationRelationship uidRef="r-m-m-bolt.stp"/>"#.to_string(),
        r#"<RepresentationRelationship uidRef="r-m-m-bolt.jt"/>"#.to_string(),
        matrix(NO_TURN, "1 2 3"),
    ] {
        let read = of(&part("top", &(own.to_string() + &usage("bolt.1", &placement))));
        assert_eq!((read.structure.parts.len(), read.warnings), (2, vec![]), "{placement}");
    }
    let top = part("top", &usage("bolt.1", &matrix(NO_TURN, "1 2 3")));
    let read = of(&(top + &part("mirrored", own)));
    let left_out = "2 models in the shapes of parts were left out because they have a position of their own there or are mirrored: `bolt.jt` of `mirrored`, `bolt.stp` of `mirrored`";
    assert!(read.warnings.contains(&left_out.to_string()), "{:?}", read.warnings);
}

/// The model of an assembly can refer to those of its parts in the same place as well, with the
/// positions in the uses. The files of the parts are in the parts, also where a use is left out or the
/// part is deeper in the assembly. A part with no parts of its own that has the same model has them all.
#[test]
fn the_shape_of_an_assembly_is_without_those_of_its_parts() {
    let own = r#"<DefiningGeometry uidRef="m"/>"#;
    let same = matrix(NO_TURN, "0 0 0");
    let scaled = same.replace("<Translation", "<Scale>2</Scale><Translation");
    let model = composed("m", &[("m-weld.stp", SAME, ""), ("m-bolt.stp", SAME, ""), ("m-nut.stp", SAME, "")]);
    let bolt = part("bolt", &(shape("bolt.stp") + &occurrence("bolt.1")));
    let nut = part("nut", &(shape("nut.stp") + &occurrence("nut.1")));
    let sub = part("sub", &(occurrence("sub.1") + &usage("nut.1", &same)));
    let left_out = "1 part was left out because the position can't be read or is not a rigid one: `bolt.1` of `top`".to_string();
    for (placement, children, warnings) in [(&same, 2, vec![]), (&scaled, 1, vec![left_out])] {
        let top = part("top", &(own.to_string() + &usage("bolt.1", placement) + &usage("sub.1", &same)));
        let stored = ["weld.stp", "bolt.stp", "nut.stp"].map(stored).concat();
        let read = read_ok(&file(&[MM, &top, &bolt, &sub, &nut, &part("twin", own), &model, &stored].concat()));
        let s = &read.structure;
        let named = |label: &str| s.parts.iter().find(|p| p.label() == label).unwrap();
        let files = |label: &str| named(label).geometry.iter().map(|f| s.files[*f].path.as_str()).collect::<Vec<_>>();
        assert_eq!((named("top").children.len(), files("top")), (children, vec!["weld.stp"]), "{placement}");
        assert_eq!((files("sub"), files("nut")), (vec![], vec!["nut.stp"]), "{placement}");
        assert_eq!(files("twin"), ["weld.stp", "bolt.stp", "nut.stp"], "{placement}");
        assert_eq!(read.warnings, warnings, "{placement}");
    }
}

/// The same with the positions in the relationships of the model, which the uses name. They are no
/// piece of the shape of the assembly they place parts in, here one of its own use and one of a use in
/// its subassembly, also where the part placed does not name the model. The other part has them all,
/// and is told of the one it has in another place.
#[test]
fn a_relationship_that_places_a_part_is_left_out_of_that_assembly_only() {
    let own = r#"<DefiningGeometry uidRef="m"/>"#;
    let by = |model: &str| format!(r#"<RepresentationRelationship uidRef="r-m-{model}"/>"#);
    let turn = format!("<Transformation><RotationMatrix>{NO_TURN}</RotationMatrix><TranslationVector>1 2 3</TranslationVector></Transformation>");
    let left_out = "1 model in the shape of a part was left out because it has a position of its own there or is mirrored: `bolt.stp` of `twin`";
    let cases: [(&str, &str, &[&str], &[&str]); 2] =
        [(SAME, "", &["weld.stp", "bolt.stp", "nut.stp"], &[]), (MOVED, &turn, &["weld.stp", "nut.stp"], &[left_out])];
    for (kind, more, of_twin, warnings) in cases {
        let model = composed("m", &[("m-weld.stp", SAME, ""), ("m-bolt.stp", kind, more), ("m-nut.stp", SAME, "")]);
        let top = part("top", &(own.to_string() + &usage("bolt.1", &by("m-bolt.stp")) + &usage("sub.1", &matrix(NO_TURN, "0 0 0"))));
        let sub = part("sub", &(occurrence("sub.1") + &usage("nut.1", &by("m-nut.stp"))));
        let stored = ["weld.stp", "bolt.stp", "nut.stp"].map(stored).concat();
        for named in [true, false] {
            let screw = |id: &str| {
                let geometry = if named { shape(&format!("{id}.stp")) } else { String::new() };
                part(id, &(geometry + &occurrence(&format!("{id}.1"))))
            };
            let read = read_ok(&file(&[MM, &top, &screw("bolt"), &sub, &screw("nut"), &part("twin", own), &model, &stored].concat()));
            let s = &read.structure;
            let of = |label: &str| s.parts.iter().find(|p| p.label() == label).unwrap();
            let files = |label: &str| of(label).geometry.iter().map(|f| s.files[*f].path.as_str()).collect::<Vec<_>>();
            assert_eq!((of("top").children.len(), of("sub").children.len()), (2, 1), "{kind} {named}");
            assert_eq!((files("top"), files("twin")), (vec!["weld.stp"], of_twin.to_vec()), "{kind} {named}");
            assert_eq!(read.warnings, warnings, "{kind} {named}");
        }
    }
}

/// 7.8.2: a flexible part has another shape in one of its uses.
#[test]
fn a_shape_of_one_use_only_is_told() {
    let bent = |own: &str| occurrence("hose.2").replace("</Occurrence>", &(own.to_string() + "</Occurrence>"));
    let of = |own: &str, files: &[&str]| {
        let top = part("top", &(usage("hose.1", &matrix(NO_TURN, "0 0 0")) + &usage("hose.2", &matrix(NO_TURN, "0 0 9"))));
        let hose = part("hose", &(shape("hose.stp") + &occurrence("hose.1") + &bent(own)));
        let read = read_ok(&file(&([MM, &top, &hose].concat() + &files.iter().map(|f| stored(f)).collect::<String>())));
        assert_eq!((read.structure.files.len(), read.structure.parts[0].children.len()), (1, 2));
        read.warnings
    };
    let told = "1 occurrence has a shape for that use only, which is not read: the shape of the part is used: `hose.2`";
    assert_eq!(of(&shape("bent.stp"), &["hose.stp", "bent.stp"]), [told]);
    assert_eq!(of(&shape("bent.stp"), &["hose.stp"]), [told], "its model is not in the file");
    assert_eq!(of(&shape("hose.stp"), &["hose.stp"]), [""; 0]);

    // The other shape is one with a position of its own in the model the use names.
    let top = part("top", &(usage("hose.1", &matrix(NO_TURN, "0 0 0")) + &usage("hose.2", &matrix(NO_TURN, "0 0 9"))));
    let hose = part("hose", &(shape("hose.stp") + &occurrence("hose.1") + &bent(r#"<DefiningGeometry uidRef="m"/>"#)));
    let turn = format!("<Transformation><RotationMatrix>{NO_TURN}</RotationMatrix><TranslationVector>1 2 3</TranslationVector></Transformation>");
    let model = composed("m", &[("m-bent.stp", MOVED, &turn)]);
    let read = read_ok(&file(&[MM, &top, &hose, &model, &stored("hose.stp"), &stored("bent.stp")].concat()));
    assert_eq!(read.warnings, [told]);
}

/// A reference to a model or a file that is not there leaves a shape without a piece.
#[test]
fn a_model_or_a_file_that_is_not_there_is_told() {
    let without = "1 part names a geometric model or a file that is not in the STEP XML file: `a`";
    let of = |view: &str, more: &str| {
        let read = read_ok(&file(&[MM, &part("a", view), more, &stored("a.stp")].concat()));
        assert_eq!(read.structure.files.len(), 1);
        (read.warnings, read.skipped.into_iter().collect::<Vec<_>>())
    };
    let own = shape("a.stp");
    assert_eq!(of(&own, ""), (vec![], vec![]));
    assert_eq!(of(&(own.clone() + &shape("gone.stp")), ""), (vec![without.to_string()], vec![]));
    let made = r#"<DefiningGeometry uidRef="m"/>"#;
    assert_eq!(of(made, &composed("m", &[("m-a.stp", SAME, ""), ("m-gone.stp", SAME, "")])), (vec![without.to_string()], vec![]));
    let no_file = stored("b.stp").replace(r#"<File uid="f-b.stp""#, r#"<File uid="f-other""#);
    assert_eq!(of(&(own.clone() + &shape("b.stp")), &no_file), (vec![without.to_string()], vec![]));
    // A model that does not say its file has it from the document of the part (11.1).
    let by_document = shape("b.stp") + &conforms("f-a.stp");
    let bare = stored("b.stp").replace(r#"<ExternalFile uidRef="f-b.stp"/>"#, "").replace("m-a.stp", "x");
    let (warnings, _) = of(&by_document, &bare);
    assert_eq!(warnings, [""; 0]);
    let halves = document("d", &[&[&["a.stp", "gone.stp"]]]);
    assert_eq!(of(&conforms("d"), &halves), (vec![], vec![("DigitalFile".to_string(), 1)]));
}

/// Geometry at assembly level and a split model: a composed model names others in the same place.
#[test]
fn a_composed_model_brings_the_files_it_is_made_of() {
    let context = r#"<RepresentationContext uid="c"><Representations><Representation uid="m" xsi:type="n0:ComposedGeometricModel"><RepresentationRelationship uid="r1" xsi:type="n0:GeometricRepresentationRelationshipWithSameCoordinateSpace"><Related uidRef="m-weld.stp"/></RepresentationRelationship><RepresentationRelationship uid="r2" xsi:type="n0:GeneralGeometricRepresentationRelationship"><Related uidRef="m-half.stp"/></RepresentationRelationship><RepresentationRelationship uid="r3" xsi:type="n0:GeneralGeometricRepresentationRelationship"><Related uidRef="m"/></RepresentationRelationship></Representation></Representations></RepresentationContext>"#;
    let xml = [&part("a", r#"<DefiningGeometry uidRef="m"/>"#), context, &stored("weld.stp"), &stored("half.stp")].concat();
    let s = read_ok(&file(&xml)).structure;
    assert_eq!(s.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["weld.stp", "half.stp"]);
}

#[test]
fn what_is_not_used_is_counted() {
    let view = [
        shape("a.stp"),
        occurrence("a.1"),
        r#"<Occurrence uid="q" xsi:type="n0:QuantifiedOccurrence"><Id id="q"/></Occurrence>"#.into(),
        r#"<PartViewRelationship uid="nv" xsi:type="n0:NextAssemblyViewUsage"><Related uidRef="v-a"/></PartViewRelationship>"#.into(),
        r#"<PropertyValueAssignment uid="x1"><DefinedValues uid="ignored"/></PropertyValueAssignment><PropertyValueAssignment uid="x2"/>"#.into(),
    ]
    .concat();
    let xml = file(&[MM, &part("a", &view), &stored("a.stp"), r#"<Organization uid="o1"><Id id="x"/></Organization>"#, &part("empty", "")].concat());
    let read = read_ok(&xml);
    let skipped: Vec<_> = read.skipped.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    assert_eq!(skipped, [("NextAssemblyViewUsage", 1), ("PropertyValueAssignment", 2)]);
    assert_eq!(read.warnings, ["2 occurrences are placed in no assembly: left out", "1 part has no geometry and no place in an assembly: left out"]);
}

/// An alternative part is not placed beside the one it may replace (7.5.3), and a position given to
/// a part deep in a subassembly (7.2) is told.
#[test]
fn alternatives_and_positions_of_one_use_are_not_placed() {
    let alternative =
        usage("b.1", &matrix(NO_TURN, "0 0 0")).replace("<Related", r#"<ClassifiedAs><Classification uidRef="alt"/></ClassifiedAs><Related"#);
    let deep = usage("deep", &matrix(NO_TURN, "0 0 0"));
    let top = part("top", &(usage("a.1", &matrix(NO_TURN, "0 0 0")) + &alternative + &deep));
    let a = part(
        "a",
        &(shape("a.stp")
            + r#"<Occurrence uid="occ-a.1" xsi:type="n0:SingleOccurrence"><Id id="a.1"/><Occurrence uid="occ-deep" xsi:type="n0:SpecifiedOccurrence"><Id id="deep"/><UpperUsage uidRef="use-a.1"/></Occurrence></Occurrence>"#),
    );
    let b = part("b", &(shape("a.stp") + &occurrence("b.1")));
    let class = r#"<Classification uid="alt"><Class><ClassString>alternative</ClassString></Class><Role>alternative</Role></Classification>"#;
    let read = read_ok(&file(&[MM, class, &top, &a, &b, &stored("a.stp")].concat()));
    assert_eq!(read.structure.parts[0].children.iter().map(|u| u.name.as_deref()).collect::<Vec<_>>(), [Some("a.1")]);
    assert_eq!(read.structure.tops, [0]);
    assert_eq!(read.skipped.get("alternative NextAssemblyOccurrenceUsage"), Some(&1));
    assert_eq!(read.warnings, ["1 position given for one use of a subassembly only: the parts are where the subassembly has them"]);
}

/// A part belongs in the assembly that uses it, also where that use is left out: at the top it would
/// come in at the origin. Beside a part that is placed, only that one is read; without one, nothing.
#[test]
fn a_part_whose_only_use_is_left_out_is_not_at_the_top() {
    let (used, occurs) = (usage("b.1", &matrix(NO_TURN, "0 0 0")), occurrence("b.1"));
    let class = r#"<Classification uid="alt"><Class><ClassString>alternative</ClassString></Class></Classification>"#;
    let alternative = used.replace("<Related", r#"<ClassifiedAs><Classification uidRef="alt"/></ClassifiedAs><Related"#);
    for (why, used, occurs) in [
        ("an alternative", alternative, occurs.clone()),
        ("twice the size", used.replace("<Translation", "<Scale>2.0</Scale><Translation"), occurs.clone()),
        ("no position to read", usage("b.1", &matrix("1 0 0", "0 0 0")), occurs.clone()),
        ("a use of another kind", used.replace("NextAssembly", "PromissoryAssembly"), occurs.clone()),
        ("a place in one use of a subassembly", used.clone(), occurs.replace("SingleOccurrence", "SpecifiedOccurrence")),
        ("a quantity", used.clone(), occurs.replace("SingleOccurrence", "QuantifiedOccurrence")),
    ] {
        let a = part("a", &(shape("a.stp") + &occurrence("a.1")));
        let b = part("b", &(shape("b.stp") + &occurs));
        let top = part("top", &(usage("a.1", &matrix(NO_TURN, "0 0 0")) + &used));
        let s = read_ok(&file(&[MM, class, &top, &a, &b, &stored("a.stp"), &stored("b.stp")].concat())).structure;
        assert_eq!((s.parts.iter().map(Part::label).collect::<Vec<_>>(), s.tops.as_slice()), (vec!["top", "a"], &[0][..]), "{why}");
        assert_eq!(s.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a.stp"], "{why}");
        let alone = file(&[MM, class, &part("top", &used), &b, &stored("b.stp")].concat());
        assert_eq!(read(alone.as_bytes()), Err(Error::Nothing), "{why}");
    }
}

/// The class of a role has an identifier too, and that one can have a role: its own class, a circle
/// of three, or one after the other through the whole file. The role of "AB" is the first
/// identifier of its class each time, the one for exchange, which goes before one without a role.
#[test]
fn roles_that_lead_in_a_circle_come_to_an_end() {
    let class = |i: usize, next: usize| {
        let name = if i == 0 { "exchange identification information" } else { "something else" };
        format!(r#"<Class uid="c{i}"><Id><Identifier uid="ci{i}" id="{name}" idRoleRef="c{next}"/></Id></Class>"#)
    };
    let several = part("a", &shape("a.stp")).replace(
        r#"<Identifier uid="pid-a" id="a-01" idContextRef="o1"/>"#,
        r#"<Identifier uid="i1" id="internal"/><Identifier uid="i2" id="AB" idRoleRef="c0"/>"#,
    );
    let chain = (0..50_000).map(|i| class(i, i + 1)).collect::<String>();
    for classes in [class(0, 0), class(0, 1) + &class(1, 2) + &class(2, 0), chain] {
        let read = read_ok(&file(&[classes.as_str(), &several, &stored("a.stp")].concat()));
        assert_eq!(read.structure.parts[0].number.as_deref(), Some("AB"));
    }
}

/// Wherever the reader runs out of steps, the file is refused: none is read with names or paths of
/// files missing.
#[test]
fn a_search_that_is_broken_off_is_never_a_smaller_assembly() {
    let xml = bracket();
    let (whole, tree) = (read_ok(&xml), Tree::read(&xml).unwrap());
    let needed = (0..100_000).find(|steps| {
        tree.leave_steps(*steps);
        match Reading::new(&tree).run() {
            Ok(read) => {
                assert_eq!(read, whole, "{steps} steps");
                true
            }
            Err(e) => {
                assert_eq!(e, Error::TooManyElements, "{steps} steps");
                false
            }
        }
    });
    assert!(needed.is_some_and(|steps| steps > 0), "{needed:?}");
}

#[test]
fn an_identifier_for_exchange_goes_before_others() {
    let classes =
        r#"<Class uid="c1"><Id id="identification information"/></Class><Class uid="c2"><Id id="exchange identification information"/></Class>"#;
    let several = part("a", &shape("a.stp")).replace(
        r#"<Identifier uid="pid-a" id="a-01" idContextRef="o1"/>"#,
        r#"<Identifier uid="i0" id="/NULL"/><Identifier uid="i1" id="internal" idRoleRef="c1"/><Identifier uid="i2" id="AB &amp; &#67;" idRoleRef="c2"/>"#,
    );
    let read = read_ok(&file(&[classes, &several, &stored("a.stp")].concat()));
    assert_eq!(read.structure.parts[0].number.as_deref(), Some("AB & C"));
}

#[test]
fn of_several_versions_the_newest_and_of_its_views_the_mechanical_one() {
    let view =
        |uid: &str, context: &str, file: &str| format!(r#"<PartView uid="{uid}"><InitialContext uidRef="{context}"/>{}</PartView>"#, shape(file));
    let contexts = r#"<ViewContext uid="e"><ApplicationDomain><ProxyString>electrical design</ProxyString></ApplicationDomain></ViewContext><ViewContext uid="m"><ApplicationDomain><ProxyString>mechanical design</ProxyString></ApplicationDomain></ViewContext>"#;
    let versions = format!(
        r#"<Part uid="p"><Id id="p"/><Versions><PartVersion uid="1"><Id id="1"/><Views>{}</Views></PartVersion><PartVersion uid="2"><Id id="2"/><Views>{}{}</Views></PartVersion></Versions></Part>"#,
        view("v1", "m", "old.stp"),
        view("v2", "e", "wires.stp"),
        view("v3", "m", "new.stp")
    );
    let read = read_ok(&file(&[contexts, &versions, &stored("old.stp"), &stored("wires.stp"), &stored("new.stp")].concat()));
    assert_eq!(read.structure.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["new.stp"]);
    assert_eq!(read.structure.parts[0].version.as_deref(), Some("2"));
    assert_eq!(read.warnings, ["2 more versions or views of parts not read"]);
}

#[test]
fn a_cycle_is_told_by_its_names() {
    let a = part("a", &(occurrence("a.1") + &usage("b.1", &matrix(NO_TURN, "0 0 0"))));
    let b = part("b", &(occurrence("b.1") + &usage("a.1", &matrix(NO_TURN, "0 0 0"))));
    let top = part("top", &usage("a.2", &matrix(NO_TURN, "0 0 0")));
    let a = a.replace(r#"xsi:type="n0:AssemblyDefinition">"#, &(r#"xsi:type="n0:AssemblyDefinition">"#.to_string() + &occurrence("a.2")));
    let error = read(file(&[MM, &top, &a, &b].concat()).as_bytes()).unwrap_err();
    assert_eq!(error.to_string(), "the assembly contains itself: a › b › a");
    let itself = part("a", &(occurrence("a.1") + &usage("a.1", &matrix(NO_TURN, "0 0 0"))));
    assert_eq!(read(file(&[MM, &itself].concat()).as_bytes()), Err(Error::Cycle("a › a".into())));
}

/// Each level places the next one ten times: few elements, and more parts than there is room for.
#[test]
fn repeated_subassemblies_do_not_multiply_without_end() {
    let level = |i: usize, next: Option<usize>| {
        let own = (0..10).map(|k| occurrence(&format!("{i}-{k}"))).collect::<String>();
        let placed = next.map(|n| (0..10).map(|k| usage(&format!("{n}-{k}"), &matrix(NO_TURN, "0 0 0"))).collect::<String>()).unwrap_or_default();
        part(&format!("l{i}"), &(own + &placed))
    };
    let xml = (0..7).map(|i| level(i, (i < 6).then_some(i + 1))).collect::<String>();
    assert_eq!(read(file(&(MM.to_string() + &xml)).as_bytes()), Err(Error::TooManyPlacements));
    let deep = (0..=MAX_LEVELS + 1)
        .map(|i| level(i, None).replace("</PartView>", &(usage(&format!("{}-0", i + 1), &matrix(NO_TURN, "0 0 0")) + "</PartView>")));
    assert_eq!(read(file(&(MM.to_string() + &deep.collect::<String>())).as_bytes()), Err(Error::TooManyLevels));
}

/// Each placement costs the same however many there are: with a search through all of them for each,
/// this file is over the reader's limit of steps.
#[test]
fn a_part_can_be_placed_thousands_of_times() {
    let names: Vec<String> = (0..20_000).map(|i| format!("b{i}")).collect();
    let placed: String = names.iter().map(|n| usage(n, &matrix("1 0 0 0 1 0 0 0 1", "1 2 3"))).collect();
    let occurrences: String = names.iter().map(|n| occurrence(n)).collect();
    let xml = file(&[MM.to_string(), part("bolt", &(occurrences + &shape("bolt.stp"))), part("top", &placed), stored("bolt.stp")].concat());
    let read = read_ok(&xml);
    let top = read.structure.tops.first().and_then(|t| read.structure.parts.get(*t)).unwrap();
    assert_eq!((top.children.len(), read.warnings.len()), (names.len(), 0));
}

/// A message names the first few of many and says how many more there are.
#[test]
fn a_long_list_is_cut_with_its_count() {
    let mut named = Named::default();
    for i in 0..25 {
        named.add(|| i.to_string());
    }
    assert_eq!((named.count, named.to_string()), (25, "0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19 and 5 more".into()));
}

#[test]
fn other_schemas_are_named_and_refused() {
    let refused = |namespace: &str| read(file_in(namespace, "").as_bytes()).unwrap_err();
    let iso = "standards.iso.org/iso/ts/10303";
    for (namespace, schema) in [
        (format!("http://{iso}/-3001/-ed-2/tech/xml-schema/bo_model"), Schema::BusinessObjectModel),
        (format!("http://{iso}/-3001/-ed-1/tech/xml-schema/bo_model"), Schema::BusinessObjectModel),
        (format!("http://{iso}/-4442/-ed-1/tech/xml-schema/domain_model"), Schema::Edition2),
        (format!("https://{iso}/-4442/ed-4/tech/xml-schema/domain_model"), Schema::Edition4Draft),
        (format!("https://{iso}/-4442/ed-5/tech/xml-schema/domain_model/"), Schema::Edition4),
    ] {
        assert_eq!(refused(&namespace), Error::Edition(schema), "{namespace}");
    }
    assert!(refused(&format!("https://{iso}/-4442/ed-5/tech/xml-schema/domain_model")).to_string().contains("AP242 Edition 4"));
    let unknown = format!("https://{iso}/-4442/ed-9/tech/xml-schema/domain_model");
    assert_eq!(refused(&unknown), Error::UnknownSchema(unknown));
    let part28 = r#"<iso_10303_28 xmlns="urn:iso:std:iso:10303:-28:ed-2:tech:XMLschema:document" version="2.0"/>"#;
    assert_eq!(read(part28.as_bytes()), Err(Error::Part28));
    assert_eq!(read(b"<?xml version='1.0'?><html><body/></html>"), Err(Error::NotStepXml("html".into())));
    // The third edition's namespace written the other ways the registry has them.
    for namespace in [ED3.replace("http:", "https:"), ED3.replace("/ed-3", "/-ed-3"), format!("{ED3}/")] {
        read_ok(&file_in(&namespace, &[part("a", &shape("a.stp")), stored("a.stp")].concat()));
    }
    // Where the schema is said to be counts only for a root element in no namespace.
    let xml = file(&[part("a", &shape("a.stp")), stored("a.stp")].concat());
    let declared = format!(r#"xmlns:n0="{ED3}""#);
    let foreign = xml.replace(&declared, r#"xmlns:n0="urn:example:other""#);
    assert_eq!(read(foreign.as_bytes()), Err(Error::UnknownSchema("urn:example:other".into())));
    read_ok(&xml.replace(&declared, "").replace("n0:Uos", "Uos"));
}

#[test]
fn a_dtd_and_entities_are_refused() {
    let dtd = bracket().replace("<n0:Uos", "<!DOCTYPE n0:Uos [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;\">]><n0:Uos");
    assert_eq!(read(dtd.as_bytes()), Err(Error::DocType));
    let in_text = bracket().replace("<CharacterString>bolt<", "<CharacterString>&secret;<");
    assert_eq!(read(in_text.as_bytes()), Err(Error::Entity("secret".into())));
    let in_attribute = bracket().replace(r#"id="bolt.stp""#, r#"id="&secret;""#);
    assert_eq!(read(in_attribute.as_bytes()), Err(Error::Entity("secret".into())));
    // Also where the reader looks at nothing.
    let passed_over = bracket().replace("discrete", "&secret;");
    assert_eq!(read(passed_over.as_bytes()), Err(Error::Entity("secret".into())));
}

/// Cut off anywhere, or with a byte changed anywhere, a file is an error or a structure, never a
/// panic; cut off inside the root element, it is always an error.
#[test]
fn a_broken_file_is_an_error() {
    let whole = bracket();
    let end = whole.find("</n0:Uos>").unwrap();
    let start = whole.find("<DataContainer").unwrap();
    assert_eq!(read(&whole.as_bytes()[..start]), Err(Error::Truncated));
    for cut in 0..end {
        assert!(read(&whole.as_bytes()[..cut]).is_err(), "cut at {cut}");
    }
    for at in (0..whole.len()).step_by(3) {
        for with in [b'<', b'"', b'&', 0, 0xFF, b'9'] {
            let mut bytes = whole.clone().into_bytes();
            bytes[at] = with;
            let _ = read(&bytes);
        }
    }
}

#[test]
fn elements_nested_too_deep_are_refused() {
    for name in ["Name", "Unknown"] {
        let deep = format!("{}{}", format!("<{name}>").repeat(300), format!("</{name}>").repeat(300));
        assert_eq!(read(file(&deep).as_bytes()), Err(Error::TooDeep(256)), "{name}");
    }
}

#[test]
fn xml_is_told_from_step_text_by_its_start() {
    for xml in ["<?xml version=\"1.0\"?><a/>", "  \n<a/>", "\u{feff}<a/>"] {
        assert!(is_xml(xml.as_bytes()), "{xml}");
    }
    assert!(is_xml(&[0xFF, 0xFE, b'<', 0]) && is_xml(&[0xFE, 0xFF, 0, b'<']));
    for other in ["ISO-10303-21;\nHEADER;", "", "PK\u{3}\u{4}", "/* <a/> */ ISO-10303-21;"] {
        assert!(!is_xml(other.as_bytes()), "{other}");
    }
}

/// The declared encoding is used, and a byte order mark goes before it.
#[test]
fn names_in_another_encoding() {
    let xml = bracket().replace("<CharacterString>bolt<", "<CharacterString>Mutter ü<");
    let latin = xml.replace("UTF-8", "ISO-8859-1");
    let bytes: Vec<u8> = latin.chars().map(|c| u8::try_from(u32::from(c)).unwrap()).collect();
    let utf16: Vec<u8> = "\u{feff}".chars().chain(xml.chars()).collect::<String>().encode_utf16().flat_map(u16::to_le_bytes).collect();
    for bytes in [xml.into_bytes(), bytes, utf16] {
        assert_eq!(read(&bytes).unwrap().structure.parts[1].label(), "Mutter ü");
    }
}

// Small Domain Model projections. The two supplier readings deliberately share a unit.
// The expected ownership below is independent of both element order and numerical order.
const INSPECTION_E2: &str = "http://standards.iso.org/iso/ts/10303/-4442/-ed-1/tech/xml-schema/domain_model";
const INSPECTION_E4: &str = "https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model";

fn inspection_e2(evaluation: &str, measurement: &str, value: &str) -> String {
    format!(
        r#"<EvaluatedCharacteristic uid="{evaluation}">
    <ActualCharacteristic uid="{measurement}"><MeasuredCharacteristics>
      <PropertyValueAssignment uid="a-{measurement}">
        <PropertyValue uid="v-{measurement}" xsi:type="n0:NumericalValue"><Unit uidRef="u-mm"/><ValueComponent>{value}</ValueComponent></PropertyValue>
      </PropertyValueAssignment>
    </MeasuredCharacteristics></ActualCharacteristic>
    </EvaluatedCharacteristic>"#
    )
}

fn inspection_link(evaluation: &str, measurement: &str) -> String {
    format!(r#"<EvaluatedCharacteristic uid="{evaluation}"><ActualCharacteristic uidRef="{measurement}"/></EvaluatedCharacteristic>"#)
}

fn inspection_reading(measurement: &str, value: &str) -> String {
    format!(
        r#"<MeasuredCharacteristic uid="{measurement}">
      <MeasuredCharacteristics uid="v-{measurement}" xsi:type="n0:NumericalValue">
        <Unit uidRef="u-mm"/><ValueComponent>{value}</ValueComponent>
      </MeasuredCharacteristics>
    </MeasuredCharacteristic>"#
    )
}

#[test]
fn inspection_embedded_and_referenced_readings_have_the_same_owners() {
    let second = inspection_e2("e2", "m1", "8.012");
    let first = inspection_e2("e1", "m2", "8.006");
    let embedded = file_in(INSPECTION_E2, &format!("{MM}<Activity uid=\"check\">{second}{first}</Activity>"));
    let links = inspection_link("e1", "m2") + &inspection_link("e2", "m1");
    let values = inspection_reading("m1", "8.012") + &inspection_reading("m2", "8.006");
    for (schema, input) in [
        (Schema::Edition2, embedded),
        (Schema::Edition3, file(&format!("{links}{values}{MM}"))),
        (Schema::Edition4, file_in(INSPECTION_E4, &format!("{MM}{values}{links}"))),
    ] {
        let data = read_inspections(input.as_bytes()).unwrap();
        assert_eq!(data.schema, schema);
        assert_eq!((data.evaluations.len(), data.measurements.len()), (2, 2));
        for (evaluation, uid, value) in [("e1", "m2", 8.006), ("e2", "m1", 8.012)] {
            assert_eq!(data.evaluations[evaluation], uid);
            assert_eq!(data.measurements[uid], Measurement { value, unit: LengthUnit::MILLIMETRE, unit_uid: "u-mm".into() });
        }
        if schema != Schema::Edition3 {
            assert_eq!(read(input.as_bytes()), Err(Error::Edition(schema)));
        }
    }
}

#[test]
fn inspection_sharing_is_local_to_one_member() {
    let member = |reading: &str| file(&[MM, &inspection_link("a", "m"), reading, &inspection_link("b", "m")].concat());
    let first = read_inspections(member(&inspection_reading("m", "8.006")).as_bytes()).unwrap();
    let second = read_inspections(member(&inspection_reading("m", "8.012")).as_bytes()).unwrap();
    for (data, value) in [(first, 8.006), (second, 8.012)] {
        assert_eq!(data.evaluations["a"], "m");
        assert_eq!(data.evaluations["b"], "m");
        assert_eq!(data.measurements.len(), 1);
        assert_eq!(data.measurements["m"].value, value);
    }
    for wrong in [
        String::new(),
        r#"<Part uid="m"/>"#.to_string(),
        inspection_reading("m", "8.006") + r#"<Other uid="m"/>"#,
        inspection_reading("m", "8.012") + &inspection_reading("m", "8.006"),
    ] {
        let why = read_inspections(member(&wrong).as_bytes()).unwrap_err().to_string();
        assert!(why.contains("`m`"), "{why}");
    }
}

#[test]
fn inspection_follows_the_value_unit_even_when_the_assembly_default_is_different() {
    let inch = r#"<Unit uid="u-in"><Name><ClassString>inch</ClassString></Name></Unit>"#;
    let reading = inspection_reading("m", "0.375").replace("u-mm", "u-in");
    let xml = file(&[MM, inch, &reading, &inspection_link("e", "m")].concat());
    let data = read_inspections(xml.as_bytes()).unwrap();
    let m = &data.measurements[&data.evaluations["e"]];
    assert_eq!((m.value, m.unit_uid.as_str(), m.unit.mm), (0.375, "u-in", 25.4));
}

#[test]
fn inspection_refuses_two_assignments_instead_of_picking_one() {
    let original = inspection_e2("e", "bore", "8.006");
    let pair = original.replace(
        "</MeasuredCharacteristics>",
        r#"<PropertyValueAssignment uid="another">
        <PropertyValue uid="other" xsi:type="n0:NumericalValue"><Unit uidRef="u-mm"/><ValueComponent>8.012</ValueComponent></PropertyValue>
    </PropertyValueAssignment></MeasuredCharacteristics>"#,
    );
    let why = read_inspections(file_in(INSPECTION_E2, &format!("{MM}{pair}")).as_bytes()).unwrap_err().to_string();
    assert!(why.contains("`bore`") && why.contains("exactly one PropertyValueAssignment"), "{why}");
}

#[test]
fn inspection_binding_comes_from_the_namespace_and_not_a_location_hint() {
    let records = format!("{MM}{}{}", inspection_link("e", "m"), inspection_reading("m", "8.006"));
    let xml = file(&records).replace(&format!("{ED3} DomainModel.xsd"), &format!("{INSPECTION_E2} DomainModel.xsd"));
    assert_eq!(read_inspections(xml.as_bytes()).unwrap().schema, Schema::Edition3);
    for wrong in [
        file_in(INSPECTION_E2, &records),
        file_in(&INSPECTION_E2.replace("-ed-1", "ed-2"), &format!("{MM}{}", inspection_e2("e", "m", "8.006"))),
        file_in(&INSPECTION_E4.replace("ed-5", "ed-4"), &records),
        file(&format!("{MM}{}", inspection_e2("e", "m", "8.006"))),
        xml.replace(&format!(r#"xmlns:n0="{ED3}""#), ""),
        xml.replace("uidRef=\"m\"", "uidRef=\"m\" href=\"other.stpx\""),
        xml.replace("<MeasuredCharacteristic ", "<MeasuredCharacteristic xmlns=\"urn:foreign\" "),
        xml.replace(r#"uidRef="m""#, r#"uidRef="m" documentRef="foreign""#),
        xml.replace("n0:NumericalValue", "other:NumericalValue"),
        xml.replace("n0:NumericalValue", "n0:other:NumericalValue"),
        xml.replace("n0:AP242DataContainer", "n0:OtherContainer"),
        xml.replace(r#"uid="m""#, r#"uid="m" xsi:type="n0:Part""#),
        xml.replace(r#"uidRef="m""#, r#"uidRef="other.stpx#m""#),
        xml.replace("<MeasuredCharacteristic ", "<Other><MeasuredCharacteristic ")
            .replace("</MeasuredCharacteristic>", "</MeasuredCharacteristic></Other>"),
        xml.replace("<ActualCharacteristic", r#"<ActualCharacteristic uidRef="m"/><ActualCharacteristic"#),
        xml.replace("<ValueComponent>", "<ValueComponent>9.500</ValueComponent><ValueComponent>"),
        xml.replace("<Prefix>", "<Prefix><ClassString>micro</ClassString></Prefix><Prefix>"),
        xml.replace("8.006", "NaN"),
        xml.replace("8.006", "1e400"),
        xml.replace("8.006", "8.006<Extra/>"),
        xml.replace("uidRef=\"u-mm\"", "uidRef=\"missing\""),
        xml.replace(">length<", ">time<"),
    ] {
        assert!(read_inspections(wrong.as_bytes()).is_err(), "{wrong}");
    }
}

#[test]
fn inspection_type_aliases_follow_the_namespace_in_scope_in_each_edition() {
    let xsi = "http://www.w3.org/2001/XMLSchema-instance";
    let linked = inspection_link("e", "m") + &inspection_reading("m", "8.006");
    for (ns, records) in [(INSPECTION_E2, inspection_e2("e", "m", "8.006")), (ED3, linked.clone()), (INSPECTION_E4, linked)] {
        let xml = file_in(ns, &format!("{MM}{records}"));
        let alias = format!(r#"xmlns:i="{xsi}" xmlns:dm="{ns}""#);
        let original = format!(r#"xmlns:xsi="{xsi}""#);
        let typed = xml.replace(r#"xsi:type="n0:NumericalValue""#, r#"i:type="dm:NumericalValue""#);
        for valid in [
            xml.replace(&original, &format!("{original} {alias}")),
            typed.replace(&original, &format!("{alias} {original}")),
            typed.replace(r#"i:type="dm:NumericalValue""#, &format!(r#"i:type="dm:NumericalValue" {alias}"#)),
            typed
                .replace("<DataContainer ", &format!("<DataContainer {alias} "))
                .replace(r#"<Unit uid="u-mm">"#, r#"<Unit uid="u-mm" i:type="dm:Unit" xmlns:type="urn:other">"#)
                .replace("<ValueComponent>", r#"<ValueComponent i:nil="0">"#),
        ] {
            let data = read_inspections(valid.as_bytes()).unwrap();
            assert_eq!(data.evaluations["e"], "m");
            assert_eq!(data.measurements["m"], Measurement { value: 8.006, unit: LengthUnit::MILLIMETRE, unit_uid: "u-mm".into() });
        }
        for wrong in [
            xml.replace("<ValueComponent>", r#"<ValueComponent uidRef="x">"#),
            xml.replace("<ValueComponent>", r#"<ValueComponent xsi:nil="true">"#),
            xml.replace(r#"<Unit uid="u-mm">"#, r#"<Unit uid="u-mm" xsi:type="n0:Part">"#),
        ] {
            assert!(matches!(read_inspections(wrong.as_bytes()), Err(Error::Inspection(_))), "{wrong}");
        }
    }
}

#[test]
fn inspection_namespace_shadowing_stops_at_the_end_of_an_element() {
    let records = inspection_link("e", "m") + &inspection_reading("m", "8.006");
    let xml = file(&format!("{MM}{records}"));
    let shadow = r#"<Other xmlns:n0="urn:foreign"><Child/></Other><Other xmlns:xsi="urn:other"/>"#;
    let restored = xml.replace("<MeasuredCharacteristic ", &format!("{shadow}<MeasuredCharacteristic "));
    assert_eq!(read_inspections(restored.as_bytes()).unwrap().measurements["m"].value, 8.006);
    for wrong in [
        xml.replace("<MeasuredCharacteristic ", r#"<MeasuredCharacteristic xmlns:n0="urn:foreign" "#),
        xml.replace("<MeasuredCharacteristic ", r#"<MeasuredCharacteristic xmlns:xsi="urn:foreign" "#),
        xml.replace("n0:NumericalValue\"", &format!("n0:NumericalValue\" xmlns:n0=\"{INSPECTION_E4}\"")),
        xml.replace("n0:NumericalValue\"", r#"n0:NumericalValue" xmlns:xsi="urn:foreign""#),
        xml.replace("<MeasuredCharacteristic ", &format!(r#"<Other xmlns:dm="{ED3}"/><MeasuredCharacteristic "#))
            .replace("n0:NumericalValue", "dm:NumericalValue"),
        xml.replace("<MeasuredCharacteristics ", r#"<MeasuredCharacteristics xmlns:i="http://www.w3.org/2001/XMLSchema-instance" i:type="n0:Part" "#),
    ] {
        assert!(matches!(read_inspections(wrong.as_bytes()), Err(Error::Inspection(_))), "{wrong}");
    }
}

#[test]
fn inspection_conflicting_numbers_and_unit_types_leave_the_assembly_intact() {
    let parts = read_ok(&bracket()).structure;
    let records = inspection_link("e", "m") + &inspection_reading("m", "8.006");
    let xml = bracket().replace("</DataContainer>", &format!("{records}</DataContainer>"));
    let component = |attrs: &str| xml.replace("<ValueComponent>", &format!("<ValueComponent {attrs}>"));
    let valid = component(r#"xsi:nil="false""#);
    let linked = read_ok(&valid);
    assert_eq!(linked.structure, parts);
    assert!(linked.warnings.iter().any(|w| w.contains("`e` uses `m` (8.006 mm)")), "{:?}", linked.warnings);
    for (wrong, reason) in [
        (component(r#"uidRef="x""#), "uidRef"),
        (component(r#"uidRef="x" xsi:nil="true""#), "ValueComponent"),
        (component(r#"xsi:nil="1""#), "ValueComponent"),
        (component(r#"xsi:nil="unknown""#), "ValueComponent"),
        (component(r#"xsi:nil="false" i:nil="0" xmlns:i="http://www.w3.org/2001/XMLSchema-instance""#), "ValueComponent"),
        (component(r#"i:nil="true" xmlns:i="http://www.w3.org/2001/XMLSchema-instance""#), "ValueComponent"),
        (component(r#"xsi:nil="false" xmlns:xsi="urn:other""#), "ValueComponent"),
        (xml.replace(r#"<Unit uid="u-mm">"#, r#"<Unit uid="u-mm" xsi:type="n0:Part">"#), "wrong unit"),
    ] {
        let why = read_inspections(wrong.as_bytes()).unwrap_err().to_string();
        assert!(why.contains(reason), "{why}");
        let result = read_ok(&wrong);
        assert_eq!(result.structure, parts);
        assert!(result.warnings.iter().any(|w| w.contains(&why)), "{:?}", result.warnings);
        assert!(!result.warnings.iter().any(|w| w.contains("8.006")));
    }
}

#[test]
fn inspection_assembly_reports_the_link_or_its_failure_and_keeps_the_same_parts() {
    let original = bracket();
    let parts = read_ok(&original).structure;
    let add = |reading: &str| {
        let activity = format!("<Activity uid=\"check\">{}</Activity>", inspection_link("e", "m"));
        read_ok(&original.replace("</DataContainer>", &format!("{activity}{reading}</DataContainer>")))
    };
    let linked = add(&inspection_reading("m", "8.006"));
    assert_eq!(linked.structure, parts);
    assert!(linked.warnings.iter().any(|w| w.contains("`e` uses `m` (8.006 mm)")), "{:?}", linked.warnings);
    let broken = add("");
    assert_eq!(broken.structure, parts);
    assert!(broken.warnings.iter().any(|w| w.contains("`e`") && w.contains("missing or wrong measurement `m`")), "{:?}", broken.warnings);
}
