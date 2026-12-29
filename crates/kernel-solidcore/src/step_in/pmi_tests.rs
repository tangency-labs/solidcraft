use super::*;
use crate::body::Body;
use crate::{ExportBody, StepHeader, step_export_bodies_with_pmi};
use solidcore_record::Vec3;

/// The box's record face on `axis` at its low or high end.
fn box_face(body: &Body, axis: u8, high: bool) -> usize {
    let sources = body.face_sources().unwrap();
    sources.iter().position(|s| matches!(s.as_ref(), Some(crate::FaceSource::Box { axis: a, high: h, .. }) if *a == axis && *h == high)).unwrap()
}

fn side(pin: &Body) -> usize {
    (0..pin.face_count()).find(|f| matches!(crate::face_surface(pin, *f), Some(crate::FaceSurface::Cylinder { .. }))).unwrap()
}

/// A block and two pins, one part, and PMI of every kind the writer writes on them: datums on a
/// face and an edge, a size establishing a datum, the form, orientation, location and runout
/// tolerances with zones and modifiers, a size of two like features, distances between faces,
/// edges, a vertex and a centre, an angle, a basic and a reference dimension, and a fit.
fn every_kind() -> (Vec<Body>, StepPmi) {
    let block = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let pins: Vec<Body> = [60.0, 80.0].iter().map(|x| crate::cylinder(Vec3::new(*x, 15.0, 0.0), Vec3::Z, 5.0, 10.0).unwrap()).collect();
    let face = |axis, high| PmiItem::Face(PmiFace { body: 0, face: box_face(&block, axis, high) });
    let pin = |i: usize| PmiFace { body: i + 1, face: side(&pins[i]) };
    let r = block.record();
    let edge = r.edges.iter().position(|e| e.vertices.iter().all(|v| r.vertices[*v as usize].point[2].abs() < 1e-9)).unwrap();
    let other = r.edges.iter().position(|e| e.vertices.iter().all(|v| (r.vertices[*v as usize].point[2] - 10.0).abs() < 1e-9)).unwrap();
    let corner = r.vertices.iter().position(|v| (0..3).all(|i| v.point[i].abs() < 1e-9)).unwrap();
    let to = |label: &str, material| PmiDatumRef { label: label.into(), material };
    let tolerance =
        |kind, name: &str, value_mm, zone, material, datums, items| PmiTolerance { kind, name: name.into(), value_mm, zone, material, datums, items };
    let dimension = |measured, value, deviations, qualifier, fit, datum| PmiDimension { measured, value, deviations, qualifier, fit, datum };
    let pmi = StepPmi {
        datums: vec![
            PmiDatum { label: "A".into(), items: vec![face(2, false)] },
            PmiDatum { label: "B".into(), items: vec![PmiItem::Edge(PmiEdge { body: 0, edge })] },
        ],
        dimensions: vec![
            dimension(PmiMeasured::Size { size: PmiSize::Diameter, items: vec![PmiItem::Face(pin(0))] }, 10.0, None, None, None, Some("C".into())),
            dimension(
                PmiMeasured::PatternSize { size: PmiSize::Radius, features: vec![vec![PmiItem::Face(pin(0))], vec![PmiItem::Face(pin(1))]] },
                5.0,
                Some([0.1, -0.05]),
                None,
                None,
                None,
            ),
            dimension(
                PmiMeasured::Distance { from: vec![face(1, false)], to: vec![face(1, true)] },
                30.0,
                None,
                None,
                Some(PmiFit { deviation: "h".into(), grade: "7".into() }),
                None,
            ),
            dimension(
                PmiMeasured::Distance { from: vec![PmiItem::Edge(PmiEdge { body: 0, edge: other })], to: vec![face(2, false)] },
                10.0,
                None,
                Some(PmiQualifier::Theoretical),
                None,
                None,
            ),
            dimension(
                PmiMeasured::Distance { from: vec![PmiItem::Vertex(PmiVertex { body: 0, vertex: corner })], to: vec![PmiItem::Centre(pin(1))] },
                80.0,
                None,
                Some(PmiQualifier::Auxiliary),
                None,
                None,
            ),
            dimension(
                PmiMeasured::Angle { from: vec![face(2, false)], to: vec![face(0, false)] },
                std::f64::consts::FRAC_PI_2,
                Some([0.5f64.to_radians(), -0.25f64.to_radians()]),
                None,
                None,
                None,
            ),
        ],
        tolerances: vec![
            tolerance(PmiToleranceKind::Flatness, "F1", 0.05, PmiZone::Width, None, vec![], vec![face(2, false)]),
            tolerance(PmiToleranceKind::Perpendicularity, "F2", 0.1, PmiZone::Width, None, vec![to("A", None)], vec![face(0, true)]),
            tolerance(
                PmiToleranceKind::Position,
                "F3",
                0.2,
                PmiZone::Diameter,
                Some(PmiMaterial::Maximum),
                vec![to("A", None), to("B", Some(PmiMaterial::Least)), to("C", Some(PmiMaterial::Maximum))],
                vec![PmiItem::Face(pin(1))],
            ),
            tolerance(PmiToleranceKind::CircularRunout, "F4", 0.02, PmiZone::Width, None, vec![to("C", None)], vec![face(1, false)]),
            tolerance(
                PmiToleranceKind::Straightness,
                "F5",
                0.01,
                PmiZone::Width,
                None,
                vec![],
                vec![PmiItem::Edge(PmiEdge { body: 0, edge: other })],
            ),
            tolerance(PmiToleranceKind::Position, "F6", 0.3, PmiZone::SphericalDiameter, None, vec![to("A", None)], vec![face(0, false)]),
        ],
    };
    let mut bodies = vec![block];
    bodies.extend(pins);
    (bodies, pmi)
}

fn export(bodies: &[Body], pmi: &StepPmi) -> crate::StepExport {
    let names = ["Block", "Pin", "Pin 2"];
    let bodies: Vec<ExportBody> = bodies.iter().zip(names).map(|(body, name)| ExportBody { name: name.into(), body, color: None }).collect();
    step_export_bodies_with_pmi(&bodies, &StepHeader::default(), |_, _| String::new(), pmi).unwrap()
}

/// `pmi` with each item renamed by `rename`.
fn renamed(pmi: &StepPmi, rename: impl Fn(&PmiItem) -> PmiItem) -> StepPmi {
    let all = |items: &[PmiItem]| items.iter().map(&rename).collect::<Vec<_>>();
    StepPmi {
        datums: pmi.datums.iter().map(|d| PmiDatum { items: all(&d.items), ..d.clone() }).collect(),
        tolerances: pmi.tolerances.iter().map(|t| PmiTolerance { items: all(&t.items), ..t.clone() }).collect(),
        dimensions: pmi
            .dimensions
            .iter()
            .map(|d| PmiDimension {
                measured: match &d.measured {
                    PmiMeasured::Size { size, items } => PmiMeasured::Size { size: *size, items: all(items) },
                    PmiMeasured::PatternSize { size, features } => {
                        PmiMeasured::PatternSize { size: *size, features: features.iter().map(|f| all(f)).collect() }
                    }
                    PmiMeasured::Distance { from, to } => PmiMeasured::Distance { from: all(from), to: all(to) },
                    PmiMeasured::Angle { from, to } => PmiMeasured::Angle { from: all(from), to: all(to) },
                },
                ..d.clone()
            })
            .collect(),
    }
}

/// RFC 0025 S4: everything the writer writes reads back as it was given, on the file's own
/// `ADVANCED_FACE`, `EDGE_CURVE` and `VERTEX_POINT` ids, with nothing left out.
#[test]
fn the_pmi_the_writer_writes_reads_back_as_given() {
    let (bodies, pmi) = every_kind();
    let written = export(&bodies, &pmi);
    let ex = p21::parse(&written.text).unwrap();
    let (read, _, not_read) = read_ids(&ex);
    assert_eq!(not_read, Vec::<String>::new());
    let ids = renamed(&pmi, |item| match item {
        PmiItem::Face(f) => PmiItem::Face(PmiFace { body: 0, face: written.face_ids[f.body][f.face] as usize }),
        PmiItem::Centre(f) => PmiItem::Centre(PmiFace { body: 0, face: written.face_ids[f.body][f.face] as usize }),
        PmiItem::Edge(e) => PmiItem::Edge(PmiEdge { body: 0, edge: written.edge_ids[e.body][e.edge] as usize }),
        PmiItem::Vertex(v) => PmiItem::Vertex(PmiVertex { body: 0, vertex: written.vertex_ids[v.body][v.vertex] as usize }),
    });
    assert_eq!(read, ids);
}

/// Files written up to 0.71.0 give a circular runout a sixth, unset value (`$`, also in the record
/// of a complex one) and leave the `applies_to` of a size on a datum feature as `*`. They read the
/// same as today's files, where the runout has its five inherited values and the size names itself.
#[test]
fn runouts_and_datum_sizes_of_older_exports_read_as_todays_do() {
    let (bodies, mut pmi) = every_kind();
    let simple = pmi.tolerances.iter().find(|t| t.kind == PmiToleranceKind::CircularRunout).unwrap().clone();
    pmi.tolerances.push(PmiTolerance { name: "F7".into(), material: Some(PmiMaterial::Maximum), ..simple });
    let today = export(&bodies, &pmi).text;
    let mut changed = Vec::new();
    let older: String = today
        .lines()
        .map(|line| {
            let id = line.split('=').next().unwrap();
            let was = if line.contains("=CIRCULAR_RUNOUT_TOLERANCE(") {
                line.replace("));", "),$);")
            } else if line.contains("CIRCULAR_RUNOUT_TOLERANCE()") {
                line.replace("CIRCULAR_RUNOUT_TOLERANCE()", "CIRCULAR_RUNOUT_TOLERANCE($)")
            } else if line.contains("=DIMENSIONAL_SIZE_WITH_DATUM_FEATURE(") {
                line.replace(&format!(",.T.,{id},"), ",.T.,*,")
            } else {
                line.to_owned()
            };
            if was != line {
                changed.push(id);
            }
            was + "\n"
        })
        .collect();
    assert_eq!(changed.len(), 3, "the simple runout, the complex one and the size: {changed:?}");
    let read = |text: &str| {
        let imported = crate::step_import(text).unwrap();
        (read_ids(&p21::parse(text).unwrap()), step_read_pmi(text, &imported.bodies).unwrap())
    };
    let ((ids, datum_ids, unread), on_bodies) = read(&today);
    assert_eq!((unread, &on_bodies.not_read), (vec![], &vec![]));
    let runouts: Vec<_> = ids.tolerances.iter().filter(|t| t.kind == PmiToleranceKind::CircularRunout).collect();
    assert_eq!(
        runouts.iter().map(|t| (t.name.as_str(), t.value_mm, t.material)).collect::<Vec<_>>(),
        [("F4", 0.02, None), ("F7", 0.02, Some(PmiMaterial::Maximum))]
    );
    assert!(runouts.iter().all(|t| t.datums == [PmiDatumRef { label: "C".into(), material: None }]), "{runouts:?}");
    assert_eq!(ids.dimensions.iter().filter_map(|d| d.datum.as_deref()).collect::<Vec<_>>(), ["C"]);
    assert_eq!(read(&older), ((ids, datum_ids, vec![]), on_bodies));
}

/// RFC 0025 S4: export, import, read: every annotation comes back on the imported faces, edges
/// and vertices that came from the ones it was written on (faces by the file face they came from,
/// edges by the faces they bound, a vertex by where it is).
#[test]
fn the_pmi_of_an_export_reads_back_on_the_imported_bodies() {
    let (bodies, pmi) = every_kind();
    let written = export(&bodies, &pmi);
    let imported = crate::step_import(&written.text).unwrap();
    let read = step_read_pmi(&written.text, &imported.bodies).unwrap();
    assert_eq!(read.not_read, Vec::<String>::new());
    // Each item as the file names it: a face by its ADVANCED_FACE, an edge by the faces it bounds,
    // a vertex by its point.
    let key = |faces: &dyn Fn(usize, u32) -> u64, record: &solidcore_record::brep::Brep, item: &PmiItem| -> PmiItem {
        match item {
            PmiItem::Face(f) => PmiItem::Face(PmiFace { body: 0, face: faces(f.body, f.face as u32) as usize }),
            PmiItem::Centre(f) => PmiItem::Centre(PmiFace { body: 0, face: faces(f.body, f.face as u32) as usize }),
            PmiItem::Edge(e) => {
                let mut ids: Vec<u64> = record.edges[e.edge].uses.iter().map(|u| faces(e.body, u.face)).collect();
                ids.sort_unstable();
                PmiItem::Edge(PmiEdge { body: 0, edge: ids.iter().fold(0u64, |h, id| h.wrapping_mul(1_000_003).wrapping_add(*id)) as usize })
            }
            PmiItem::Vertex(v) => {
                let p = record.vertices[v.vertex].point;
                PmiItem::Vertex(PmiVertex { body: 0, vertex: p.iter().fold(0i64, |h, c| h * 100_003 + (c * 1e3).round() as i64) as usize })
            }
        }
    };
    let written_faces = |body: usize, face: u32| written.face_ids[body][face as usize];
    let read_faces = |body: usize, face: u32| imported.bodies[body].face_origin[face as usize];
    let item_body = |item: &PmiItem| match item {
        PmiItem::Face(f) | PmiItem::Centre(f) => f.body,
        PmiItem::Edge(e) => e.body,
        PmiItem::Vertex(v) => v.body,
    };
    let expected = renamed(&pmi, |item| key(&written_faces, bodies[item_body(item)].record(), item));
    let got = renamed(&read.pmi, |item| key(&read_faces, imported.bodies[item_body(item)].body.record(), item));
    assert_eq!(got, expected);
}

/// #38933: two parts of one file may each have a datum A, and each tolerance says which `DATUM` it
/// names. The writer gives a letter once, so its datum B is relettered to A in the text. F2 names
/// the first A (the block's bottom), and F3, which named A, B and C, now names both: its first two
/// letters are the same and their ids are not.
#[test]
fn a_tolerance_says_which_of_two_datums_of_one_letter_it_names() {
    let (bodies, pmi) = every_kind();
    let written = export(&bodies, &pmi);
    let relettered = written.text.replace("DATUM_FEATURE('B'", "DATUM_FEATURE('A'").replace(".F.,'B')", ".F.,'A')");
    assert_ne!(relettered, written.text);
    let imported = crate::step_import(&relettered).unwrap();
    let read = step_read_pmi(&relettered, &imported.bodies).unwrap();
    assert_eq!(read.not_read, Vec::<String>::new());
    assert_eq!(read.pmi.datums.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(), ["A", "A"]);
    let ids = &read.datum_ids;
    let [Some(first), Some(second)] = ids.datums[..] else { panic!("both have their DATUM: {ids:?}") };
    assert_ne!(first, second);
    // Datum C is the first size's; no other dimension establishes one.
    let c = ids.dimensions[0].unwrap();
    assert_eq!(ids.dimensions, [Some(c), None, None, None, None, None]);
    // F1 to F6, as `every_kind` gives their datums.
    assert_eq!(ids.tolerances, [vec![], vec![first], vec![first, second, c], vec![c], vec![], vec![first]]);
}

/// #36562: the file reads back the same whichever AP242 edition it declares, its bodies and every
/// kind of PMI.
#[test]
fn bodies_and_pmi_read_back_the_same_from_every_edition() {
    let (bodies, pmi) = every_kind();
    let exported: Vec<ExportBody> = bodies.iter().map(|body| ExportBody { name: "Part".into(), body, color: None }).collect();
    let read = |edition| {
        let header = StepHeader { edition, ..Default::default() };
        let text = step_export_bodies_with_pmi(&exported, &header, |_, _| String::new(), &pmi).unwrap().text;
        let imported = crate::step_import(&text).unwrap();
        assert!(imported.warnings.is_empty(), "{edition:?}: {:?}", imported.warnings);
        let pmi = step_read_pmi(&text, &imported.bodies).unwrap();
        assert_eq!(pmi.not_read, Vec::<String>::new(), "{edition:?}");
        let geometry: Vec<_> = imported.bodies.iter().map(|b| (b.face_origin.clone(), crate::measure(&b.body).unwrap().volume)).collect();
        (text, geometry, pmi)
    };
    let (first, geometry, annotations) = read(crate::Ap242Edition::First);
    assert_eq!((geometry.len(), annotations.pmi.datums.is_empty()), (3, false));
    for edition in [crate::Ap242Edition::Third, crate::Ap242Edition::Fourth] {
        let (text, bodies, pmi) = read(edition);
        assert!(text.contains(&edition.schema()) && !first.contains(&edition.schema()));
        assert_eq!((bodies, pmi), (geometry.clone(), annotations.clone()), "{edition:?}");
    }
}

/// A file with no PMI reads as none; a record whose face is not in the file is left out and said.
#[test]
fn a_file_without_pmi_reads_none_and_what_cannot_be_read_is_listed() {
    let (bodies, pmi) = every_kind();
    let plain = export(&bodies, &StepPmi::default());
    let imported = crate::step_import(&plain.text).unwrap();
    assert_eq!(step_read_pmi(&plain.text, &imported.bodies).unwrap(), ReadPmi::default());
    // Read against the block alone: what is on the pins is listed, the rest still read.
    let written = export(&bodies, &pmi);
    let imported = crate::step_import(&written.text).unwrap();
    let block: Vec<ImportedBody> = imported.bodies.into_iter().filter(|b| b.face_origin.len() == 6).collect();
    let read = step_read_pmi(&written.text, &block).unwrap();
    assert_eq!(read.pmi.datums.len(), 2);
    assert_eq!(read.pmi.tolerances.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["F1", "F2", "F4", "F5", "F6"]);
    assert_eq!(read.pmi.dimensions.len(), 3, "{:?}", read.not_read);
    assert_eq!(read.not_read.len(), 4, "{:?}", read.not_read);
    assert!(read.not_read.iter().any(|w| w.starts_with("tolerance `F3`") && w.contains("did not come in")), "{:?}", read.not_read);
    // Datum C, on a pin's size, is left out, and `F4`, the third tolerance read, names it: the file
    // still ties it to its feature.
    let c = read.datum_ids.tolerances[2][0];
    assert!(!read.datum_ids.dimensions.contains(&Some(c)) && read.datum_ids.established.contains(&c), "{:?}", read.datum_ids);
    assert_eq!(read.datum_ids.established.len(), 3, "A, B and C: {:?}", read.datum_ids);
    assert!(step_read_pmi("not a step file", &[]).is_err());
}

/// Where a D-cut shaft's flat meets its cylinder, two straight edges bound the same two faces: a
/// datum on each comes back on its own edge, told apart by the vertices at its ends, and a vertex
/// end comes back on its own vertex.
#[test]
fn two_edges_between_the_same_two_faces_each_come_back_on_their_own_edge() {
    let shaft = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let cutter = crate::box_solid(Vec3::new(6.0, -20.0, -1.0), Vec3::new(26.0, 20.0, 21.0)).unwrap();
    let d = crate::boolean(&shaft, &cutter, crate::BoolOp::Cut).unwrap().unwrap();
    let r = d.record();
    let at = |v: u32| r.vertices[v as usize].point;
    // The flat's two lines along z, at y = +8 and y = -8.
    let line = |side: f64| {
        r.edges
            .iter()
            .position(|e| {
                e.vertices.iter().all(|v| (at(*v)[0] - 6.0).abs() < 1e-6 && (at(*v)[1] - 8.0 * side).abs() < 1e-6) && e.vertices[0] != e.vertices[1]
            })
            .unwrap()
    };
    let (upper, lower) = (line(1.0), line(-1.0));
    let corner =
        r.vertices.iter().position(|v| (v.point[0] - 6.0).abs() < 1e-6 && (v.point[1] - 8.0).abs() < 1e-6 && v.point[2].abs() < 1e-6).unwrap();
    let pmi = StepPmi {
        datums: vec![
            PmiDatum { label: "A".into(), items: vec![PmiItem::Edge(PmiEdge { body: 0, edge: upper })] },
            PmiDatum { label: "B".into(), items: vec![PmiItem::Edge(PmiEdge { body: 0, edge: lower })] },
        ],
        dimensions: vec![PmiDimension {
            measured: PmiMeasured::Distance {
                from: vec![PmiItem::Vertex(PmiVertex { body: 0, vertex: corner })],
                to: vec![PmiItem::Edge(PmiEdge { body: 0, edge: lower })],
            },
            value: 16.0,
            deviations: None,
            qualifier: None,
            fit: None,
            datum: None,
        }],
        ..StepPmi::default()
    };
    let written = export(std::slice::from_ref(&d), &pmi);
    let imported = crate::step_import(&written.text).unwrap();
    let read = step_read_pmi(&written.text, &imported.bodies).unwrap();
    assert_eq!(read.not_read, Vec::<String>::new());
    let got = imported.bodies[0].body.record();
    let ends = |item: &PmiItem| -> Vec<[i64; 3]> {
        let round = |p: [f64; 3]| p.map(|c| (c * 1e3).round() as i64);
        match item {
            PmiItem::Edge(e) => got.edges[e.edge].vertices.iter().map(|v| round(got.vertices[*v as usize].point)).collect(),
            PmiItem::Vertex(v) => vec![round(got.vertices[v.vertex].point)],
            _ => panic!("an edge or a vertex: {item:?}"),
        }
    };
    let mut sides: Vec<i64> = read.pmi.datums.iter().map(|d| ends(&d.items[0])[0][1]).collect();
    assert_eq!(read.pmi.datums.iter().map(|d| d.items.len()).collect::<Vec<_>>(), [1, 1]);
    assert_eq!(read.pmi.datums.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    assert_eq!(sides, [8000, -8000], "A on the y = +8 line, B on the y = -8 line");
    let PmiMeasured::Distance { from, to } = &read.pmi.dimensions[0].measured else { panic!("a distance") };
    assert_eq!(ends(&from[0]), [[6000, 8000, 0]]);
    sides = ends(&to[0]).iter().map(|p| p[1]).collect();
    assert_eq!(sides, [-8000, -8000]);
}

/// The sample file (`docs/formats/samples/pmi-block.step`), a block with datums A and B, flatness
/// F1, perpendicularity F2, position F3 and circular runout F4, with lines changed by hand.
fn edited(changes: &[(&str, &str)]) -> ReadPmi {
    let mut text = include_str!("../../../../docs/formats/samples/pmi-block.step").to_owned();
    for (line, by) in changes {
        assert_eq!(text.matches(line).count(), 1, "the sample has one line `{line}`");
        text = text.replace(line, by);
    }
    step_read_pmi(&text, &crate::step_import(&text).unwrap().bodies).unwrap()
}

fn tolerance_names(read: &ReadPmi) -> Vec<&str> {
    read.pmi.tolerances.iter().map(|t| t.name.as_str()).collect()
}

const FLATNESS: &str = "#225=FLATNESS_TOLERANCE('F1','',#224,#222);";
const RUNOUT: &str = "#246=CIRCULAR_RUNOUT_TOLERANCE('F4','',#243,#241,(#245));";
const ZONE_FORM: &str = "#239=TOLERANCE_ZONE_FORM('cylindrical or circular');";
const END: &str = "ENDSEC;\nEND-ISO-10303-21;";

/// #38934: a tolerance read without its condition is another requirement (a flatness for each
/// 6 × 6 mm is not one for the whole face), so it is listed by its name with the condition.
#[test]
fn a_tolerance_with_a_condition_solidcraft_cannot_keep_is_listed_and_not_read_without_it() {
    let sample = edited(&[]);
    assert_eq!((tolerance_names(&sample), &sample.not_read), (vec!["F1", "F2", "F3", "F4"], &vec![]));
    let with = |records: &str| format!("#225=(FLATNESS_TOLERANCE()GEOMETRIC_TOLERANCE('F1','',#224,#222){records});");
    let after = |records: &str| format!("{records}\n{END}");
    let (one, two) = ("SolidCraft can't keep this condition yet: ", "SolidCraft can't keep these conditions yet: ");
    let cases: [(&str, String, &str, &str); 21] = [
        (FLATNESS, with("GEOMETRIC_TOLERANCE_WITH_MODIFIERS((.FREE_STATE.))"), "F1", &format!("{one}free state")),
        (FLATNESS, with("GEOMETRIC_TOLERANCE_WITH_MODIFIERS(.TANGENT_PLANE.)"), "F1", &format!("{one}tangent plane")),
        (
            FLATNESS,
            with("GEOMETRIC_TOLERANCE_WITH_MODIFIERS((.MAXIMUM_MATERIAL_REQUIREMENT.,.FREE_STATE.,.COMMON_ZONE.))"),
            "F1",
            &format!("{two}free state, common zone"),
        ),
        (FLATNESS, with("GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT(#228)"), "F1", &format!("{one}a value for each unit of length")),
        (
            FLATNESS,
            with("GEOMETRIC_TOLERANCE_WITH_DEFINED_AREA_UNIT(.SQUARE.,$)GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT(#228)"),
            "F1",
            &format!("{one}a value for each unit of area"),
        ),
        (
            FLATNESS,
            with("GEOMETRIC_TOLERANCE_WITH_MAXIMUM_TOLERANCE(#228)GEOMETRIC_TOLERANCE_WITH_MODIFIERS((.MAXIMUM_MATERIAL_REQUIREMENT.))"),
            "F1",
            &format!("{one}a maximum value"),
        ),
        (
            FLATNESS,
            "#225=(GEOMETRIC_TOLERANCE('F1','',#224,#222)SURFACE_PROFILE_TOLERANCE()UNEQUALLY_DISPOSED_GEOMETRIC_TOLERANCE(#228));".into(),
            "F1",
            &format!("{one}an unequally divided zone"),
        ),
        (FLATNESS, with("A_NEWER_KIND_OF_TOLERANCE(#228)"), "F1", &format!("{one}its A_NEWER_KIND_OF_TOLERANCE record")),
        (FLATNESS, "#225=GEOMETRIC_TOLERANCE('F1','',#224,#222);".into(), "F1", "its characteristic is not one this reader knows"),
        (RUNOUT, RUNOUT.replace("));", "),#300);"), "F4", &format!("{one}an angle it is measured at")),
        (END, after("#300=PROJECTED_ZONE_DEFINITION(#240,(),#98,#228);"), "F3", &format!("{one}a projected zone")),
        (END, after("#300=NON_UNIFORM_ZONE_DEFINITION(#240,());"), "F3", &format!("{one}a zone of changing width")),
        (END, after("#300=TOLERANCE_ZONE_DEFINITION(#240,(#222));"), "F3", &format!("{one}a zone with its own boundaries")),
        (END, after("#300=(RUNOUT_ZONE_DEFINITION(#301)TOLERANCE_ZONE_DEFINITION(#240,()));"), "F3", &format!("{one}a zone with a direction")),
        (
            "#240=TOLERANCE_ZONE('','',#17,.F.,(#238),#239);",
            "#240=DIRECTED_TOLERANCE_ZONE('','',#17,.F.,(#238),#239,#216,.PARALLEL.);".into(),
            "F3",
            &format!("{one}a zone with a direction"),
        ),
        (ZONE_FORM, "#239=TOLERANCE_ZONE_FORM('within a cone');".into(), "F3", &format!("{one}the zone form `within a cone`")),
        (ZONE_FORM, String::new(), "F3", &format!("{one}the zone form `missing`")),
        (
            "#229=DATUM_REFERENCE_COMPARTMENT('','',#17,.F.,#216,$);",
            "#229=DATUM_REFERENCE_COMPARTMENT('','',#17,.F.,#216,(SIMPLE_DATUM_REFERENCE_MODIFIER(.FREE_STATE.),#300));".into(),
            "F2",
            &format!("{two}free state on datum A, a modifier with a value on datum A"),
        ),
        ("#230=DATUM_SYSTEM('','',#17,.F.,(#229));", "#230=DATUM_SYSTEM('','',#17,.F.,());".into(), "F2", "a datum system with no datums"),
        (
            "#230=DATUM_SYSTEM('','',#17,.F.,(#229));",
            "#230=DATUM_SYSTEM('','',#17,.F.,(#229,#229,#229,#229));".into(),
            "F2",
            &format!("{one}more than 3 datums"),
        ),
        ("(#230));", "(#230,#245));".into(), "F2", "it does not name one datum system"),
    ];
    for (line, by, name, why) in cases {
        let read = edited(&[(line, &by)]);
        let others: Vec<&str> = ["F1", "F2", "F3", "F4"].into_iter().filter(|n| *n != name).collect();
        assert_eq!(tolerance_names(&read), others, "{by}");
        let [listed] = read.not_read.as_slice() else { panic!("one line for `{by}`: {:?}", read.not_read) };
        assert!(listed.starts_with(&format!("tolerance `{name}` (#")) && listed.ends_with(&format!("): {why}")), "{by}: {listed}");
    }
    // Three datums are the most a frame names. Many tolerances can share one system, so a longer one
    // is not looked through (Codex on #38945).
    let three = edited(&[("#230=DATUM_SYSTEM('','',#17,.F.,(#229));", "#230=DATUM_SYSTEM('','',#17,.F.,(#229,#229,#229));")]);
    assert_eq!((three.not_read.len(), three.pmi.tolerances[1].datums.len()), (0, 3));
    // A zone's definition with no boundaries is no condition.
    assert_eq!(edited(&[(END, &after("#300=TOLERANCE_ZONE_DEFINITION(#240,());"))]), sample);
    // Both rows of a composite frame: either alone is another frame.
    let rows = edited(&[(END, &after("#300=GEOMETRIC_TOLERANCE_RELATIONSHIP('composite','',#225,#231);"))]);
    assert_eq!(tolerance_names(&rows), ["F3", "F4"]);
    assert_eq!(rows.not_read, ["F1` (#225)", "F2` (#231)"].map(|t| format!("tolerance `{t}: {one}a frame of several rows")));
}

/// #38934: each name STEP has for a zone reads as the zone it stands for. `within a cylinder` is
/// a ⌀ zone (CAx-IF PMI practice 4.1, table 13), not one between two planes.
#[test]
fn a_zone_reads_as_the_zone_its_form_stands_for() {
    let zones = [
        ("cylindrical or circular", PmiZone::Diameter),
        ("within a cylinder", PmiZone::Diameter),
        ("within a circle", PmiZone::Diameter),
        ("spherical", PmiZone::SphericalDiameter),
        ("within a sphere", PmiZone::SphericalDiameter),
        ("between two equidistant surfaces", PmiZone::Width),
        ("unknown", PmiZone::Width),
    ];
    for (form, zone) in zones {
        let read = edited(&[(ZONE_FORM, &format!("#239=TOLERANCE_ZONE_FORM('{form}');"))]);
        assert_eq!(read.not_read, Vec::<String>::new(), "{form}");
        assert_eq!(read.pmi.tolerances[2].zone, zone, "{form}");
    }
    // A name longer than any STEP has is not looked through: many tolerances can share it (Codex on
    // #38945). So what it says further on is not known, and it is listed by its start.
    for end in ["", " non-equidistant"] {
        let form = format!("between two {}{end}", "x".repeat(1_000));
        let read = edited(&[(ZONE_FORM, &format!("#239=TOLERANCE_ZONE_FORM('{form}');"))]);
        assert_eq!(tolerance_names(&read), ["F1", "F2", "F4"]);
        let start: String = form.chars().take(60).collect();
        let [listed] = read.not_read.as_slice() else { panic!("one line: {:?}", read.not_read) };
        assert!(listed.ends_with(&format!("the zone form `{start}`")), "{listed}");
    }
}

/// #38934: Ⓜ and Ⓛ still read, in a list or alone as the CAx-IF practice's examples have them.
#[test]
fn the_material_modifiers_read_with_and_without_their_list() {
    let sample = edited(&[]);
    let alone = edited(&[("((.MAXIMUM_MATERIAL_REQUIREMENT.))P", "(.MAXIMUM_MATERIAL_REQUIREMENT.)P")]);
    assert_eq!(sample.pmi.tolerances[2].material, Some(PmiMaterial::Maximum));
    assert_eq!(sample.pmi.tolerances[2].datums[1].material, Some(PmiMaterial::Maximum));
    assert_eq!(alone, sample);
}

/// A list of modifiers longer than STEP has kinds of is not looked through, since many tolerances
/// can share the datum it is on (Codex on #38945). The tolerance is listed instead.
#[test]
fn a_list_of_modifiers_without_end_is_listed_and_not_looked_through() {
    let compartment = "#229=DATUM_REFERENCE_COMPARTMENT('','',#17,.F.,#216,$);";
    let with = |n: usize| {
        let modifiers = vec!["SIMPLE_DATUM_REFERENCE_MODIFIER(.MAXIMUM_MATERIAL_REQUIREMENT.)"; n].join(",");
        edited(&[(compartment, &format!("#229=DATUM_REFERENCE_COMPARTMENT('','',#17,.F.,#216,({modifiers}));"))])
    };
    let most = with(MODIFIER_LIMIT);
    assert_eq!(most.not_read, Vec::<String>::new());
    assert_eq!(most.pmi.tolerances[1].datums[0].material, Some(PmiMaterial::Maximum));
    let more = with(MODIFIER_LIMIT + 1);
    assert_eq!(tolerance_names(&more), ["F1", "F3", "F4"]);
    assert_eq!(more.not_read, ["tolerance `F2` (#231): SolidCraft can't keep this condition yet: more than 64 modifiers on datum A"]);
}

/// #38934: a datum feature written as one record with a group reads when it names its own face,
/// and is listed by its letter when the group has more members, or none has a face.
#[test]
fn a_datum_feature_in_a_combined_record_is_read_or_listed_by_its_letter() {
    let feature = "#214=DATUM_FEATURE('A','',#17,.T.);";
    let combined = "#214=(COMPOSITE_SHAPE_ASPECT()DATUM_FEATURE()SHAPE_ASPECT('A','',#17,.T.));";
    let read = edited(&[(feature, combined)]);
    assert_eq!(read, edited(&[]), "the same datum A, on the same face");
    assert_eq!(read.pmi.datums[0].label, "A");

    let member = format!("#300=SHAPE_ASPECT_RELATIONSHIP('','',#214,#226);\n{END}");
    let group = edited(&[(feature, combined), (END, &member)]);
    assert_eq!(group.pmi.datums.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(), ["B"]);
    assert_eq!(group.not_read, ["datum A: #214 is a group of other features, which are not read yet"]);

    let faceless = edited(&[(feature, combined), ("#215=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#214,#211,#208);", "")]);
    assert_eq!(faceless.not_read, ["datum A: #214 names no face, edge or vertex"]);
    // As one record with a size: the datum reads, and the size has a line of its own.
    let sized = "#214=(DATUM_FEATURE()DIMENSIONAL_SIZE(#214,'diameter')DIMENSIONAL_SIZE_WITH_DATUM_FEATURE()SHAPE_ASPECT('A','',#17,.T.));";
    let sized = edited(&[(feature, sized)]);
    assert_eq!((sized.pmi.datums, sized.pmi.tolerances), (read.pmi.datums, read.pmi.tolerances));
    assert_eq!(sized.not_read, ["dimension #214 (datum A): a dimension of this kind is not read yet"]);
    let unnamed = edited(&[(feature, "#214=DATUM_FEATURE('','',#17,.T.);"), ("#217=SHAPE_ASPECT_RELATIONSHIP('','',#214,#216);", "")]);
    assert_eq!(unnamed.not_read, ["datum feature #214: it has no datum letters"]);
}

/// #38934: datum targets, the dimension kinds the reader does not read, text notes and callouts
/// that are only drawn each have their line.
#[test]
fn what_the_reader_has_no_kind_for_is_listed() {
    let records = [
        "#300=PLACED_DATUM_TARGET_FEATURE('T','point',#17,.T.,'1');",
        "#301=SHAPE_ASPECT_RELATIONSHIP('','',#300,#216);",
        "#302=(DATUM_TARGET('2')SHAPE_ASPECT('','area',#17,.T.));",
        "#303=ANGULAR_SIZE(#222,'angle',.SMALL.);",
        "#304=DIRECTED_DIMENSIONAL_LOCATION('linear distance','',#222,#226);",
        "#305=DIMENSIONAL_SIZE_WITH_PATH(#222,'curve length',#226);",
        "#306=(DIMENSIONAL_LOCATION()DIMENSIONAL_LOCATION_WITH_PATH(#222)SHAPE_ASPECT_RELATIONSHIP('','',#222,#226));",
        "#307=DIMENSIONAL_SIZE_WITH_DATUM_FEATURE('','',#17,.T.,#307,'thickness');",
        "#308=SHAPE_ASPECT_RELATIONSHIP('','',#307,#220);",
        "#309=DIMENSIONAL_LOCATION_WITH_NORMAL_CONSTRAINT('linear distance','',#222,#226,#17);",
        // A note in a callout, one with no callout, and the frame of F1 with its own callout.
        "#310=PROPERTY_DEFINITION('semantic text','',#222);",
        "#311=PROPERTY_DEFINITION('','',#226);",
        "#312=DRAUGHTING_CALLOUT('Note',(#313));",
        "#313=TESSELLATED_ANNOTATION_OCCURRENCE('Note',(),$);",
        "#314=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#311,#319,#312);",
        "#315=DRAUGHTING_CALLOUT('F1',(#316));",
        "#316=TESSELLATED_ANNOTATION_OCCURRENCE('F1',(),$);",
        "#317=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#225,#319,#315);",
        "#318=DRAUGHTING_CALLOUT('Roughness',());",
        END,
    ];
    let records = records.join("\n");
    let read = edited(&[(END, &records)]);
    assert_eq!(read.pmi, edited(&[]).pmi);
    // The same with each link on the annotation in the callout, with a link written as one record
    // of several, and with the note on F1's callout.
    let on_annotations = records.replace("#319,#312)", "#319,#313)").replace("#319,#315)", "#319,#316)");
    let combined = records.replace(
        "DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#225,#319,#315);",
        "(DRAUGHTING_MODEL_ITEM_ASSOCIATION()ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#225,#319,#315));",
    );
    let shared = records
        .replace("#312=DRAUGHTING_CALLOUT('Note',(#313));", "")
        .replace("#313=TESSELLATED_ANNOTATION_OCCURRENCE('Note',(),$);", "")
        .replace("#319,#312)", "#319,#315)");
    // A callout can be written as the kind of callout it is, alone or beside its supertype.
    let subtype = records.replace("#315=DRAUGHTING_CALLOUT(", "#315=GEOMETRICAL_TOLERANCE_CALLOUT(");
    let dimension = records.replace("#315=DRAUGHTING_CALLOUT(", "#315=DIMENSION_CALLOUT(");
    let subtypes = records.replace(
        "#315=DRAUGHTING_CALLOUT('F1',(#316));",
        "#315=(DRAUGHTING_CALLOUT((#316))GEOMETRICAL_TOLERANCE_CALLOUT()REPRESENTATION_ITEM('F1'));",
    );
    // A link can be written as a kind of its own, with the same first five values.
    let kinds = ["WITH_PLACEHOLDER", "WITH_EXTERNAL_IMAGE_PLACEMENT"].map(|kind| {
        let link = format!("#317=DRAUGHTING_MODEL_ITEM_ASSOCIATION_{kind}('','',#225,#319,#315,#316);");
        records.replace("#317=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#225,#319,#315);", &link)
    });
    assert!(kinds.iter().all(|changed| *changed != records));
    for records in [on_annotations, combined, shared, subtype, dimension, subtypes].into_iter().chain(kinds) {
        assert_eq!(edited(&[(END, &records)]), read, "{records}");
    }
    assert_eq!(
        read.not_read,
        [
            "datum target A1 (#300): datum targets are not brought in yet",
            "datum target 2 (#302): datum targets are not brought in yet",
            "dimension #303: the angle of one feature is not read yet",
            "dimension #304: a distance measured from one side is not read yet",
            "dimension #305: a dimension along a path is not read yet",
            "dimension #306: a dimension of this kind is not read yet",
            "dimension #307 (datum B): a size named `thickness` (diameter and radius are read)",
            "dimension #309: a dimension of this kind is not read yet",
            "2 text notes: notes are not brought in from STEP yet",
            "1 callout: only drawn, with no datum, tolerance or dimension to read",
        ]
    );
}

/// A feature that thousands of tolerances share and thousands of relationships start from is looked
/// through once, not once for each tolerance (Codex on #38945).
#[test]
fn many_tolerances_on_one_feature_with_many_links_each_read_on_its_face() {
    let mut records = String::from("#1000=COMPOSITE_SHAPE_ASPECT('','',#17,.T.);\n#1001=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#1000,#211,#208);\n");
    for i in 0..5_000 {
        records += &format!("#{}=SHAPE_ASPECT_RELATIONSHIP('','',#1000,#216);\n", 2_000 + i);
        records += &format!("#{}=FLATNESS_TOLERANCE('N{i}','',#224,#1000);\n", 10_000 + i);
    }
    let read = edited(&[(END, &format!("{records}{END}"))]);
    assert_eq!(read.not_read, edited(&[]).not_read);
    let names = tolerance_names(&read);
    assert_eq!(names.iter().filter(|n| n.starts_with('N')).count(), 5_000);
    let first = &read.pmi.datums[0].items;
    assert!(read.pmi.tolerances.iter().filter(|t| t.name.starts_with('N')).all(|t| t.items == *first), "each on the face of datum A");
}

/// Many targets, features, sizes and tolerances can share one datum, so a line has the start of its
/// letters only, and a datum with more letters than that is listed and not read: a small file could
/// fill the memory otherwise (Codex on #38945).
#[test]
fn a_datum_with_letters_without_end_is_listed_by_their_start() {
    let datum = "#216=DATUM('A','',#17,.F.,'A');";
    let most = "L".repeat(NAME_LEN);
    let read = edited(&[(datum, &format!("#216=DATUM('A','',#17,.F.,'{most}');"))]);
    assert_eq!(read.not_read, Vec::<String>::new());
    assert_eq!(read.pmi.datums[0].label, most, "read as the file has it");
    assert_eq!(read.pmi.tolerances[1].datums[0].label, most);

    let letters = "L".repeat(1_000);
    let records = [
        "#300=PLACED_DATUM_TARGET_FEATURE('T','point',#17,.T.,'1');",
        "#301=SHAPE_ASPECT_RELATIONSHIP('','',#300,#216);",
        "#302=PLACED_DATUM_TARGET_FEATURE('T','point',#17,.T.,'2');",
        "#303=SHAPE_ASPECT_RELATIONSHIP('','',#302,#216);",
        &format!("#304=DIMENSIONAL_SIZE_WITH_DATUM_FEATURE('','',#17,.T.,#304,'{letters}');"),
        "#305=SHAPE_ASPECT_RELATIONSHIP('','',#304,#216);",
        "#306=DIMENSIONAL_SIZE_WITH_DATUM_FEATURE('','',#17,.T.,#306,'diameter');",
        "#307=SHAPE_ASPECT_RELATIONSHIP('','',#306,#216);",
        "#308=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#306,#211,#208);",
        "#309=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#306,#310);",
        "#310=SHAPE_DIMENSION_REPRESENTATION('',(#311),#9);",
        "#311=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE(8.),#5)REPRESENTATION_ITEM('nominal value'));",
        &format!("#312=FLATNESS_TOLERANCE('{letters}','',#224,#300);"),
        END,
    ];
    let read = edited(&[(datum, &format!("#216=DATUM('A','',#17,.F.,'{letters}');")), (END, &records.join("\n"))]);
    let start = &letters[..NAME_LEN];
    assert_eq!(
        read.not_read,
        [
            format!("datum {start} (#214): its letters are too long to read"),
            format!("datum target {start}1 (#300): datum targets are not brought in yet"),
            format!("datum target {start}2 (#302): datum targets are not brought in yet"),
            format!("dimension #304 (datum {start}): a size named `{start}` (diameter and radius are read)"),
            format!("datum {start} (#306): its letters are too long to read"),
            format!("tolerance `F2` (#231): it names datum {start}: its letters are too long to read"),
            format!("tolerance `F3` (#238): it names datum {start}: its letters are too long to read"),
            format!("tolerance `F4` (#246): it names datum {start}: its letters are too long to read"),
            format!("tolerance `{start}` (#312): #300 names no face, edge or vertex"),
        ]
    );
    assert_eq!(read.pmi.datums.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(), ["B"]);
    assert_eq!(read.pmi.dimensions.iter().map(|d| (d.value, d.datum.as_deref())).collect::<Vec<_>>(), [(8.0, None)]);
    assert_eq!(tolerance_names(&read), ["F1"]);
    // Each list of ids is as long as the list it is for: B's `DATUM`, a size without its datum, and F1.
    let ids = &read.datum_ids;
    assert_eq!(ids.datums, [Some(220)]);
    assert_eq!(ids.dimensions, [None]);
    assert_eq!(ids.tolerances, [Vec::<u64>::new()]);
    assert_eq!(ids.established.iter().copied().collect::<Vec<_>>(), [216, 220]);
}

mod sheet_diagnostics {
    use super::{StepPmi, step_read_pmi};

    // Part 21 excerpts for the diagnostic, not drawings to render. Both sheets use
    // the same view. Only the first has a layout, reached through a symbol occurrence.
    const SHEETS: &str = "\
#1=DRAWING_DEFINITION('P-7',$);
#2=DRAWING_REVISION('C',#1,$);
#3=DRAWING_SHEET_REVISION_USAGE(#10,#2,'1');
#4=(AREA_IN_SET(#20,#2)DRAWING_SHEET_REVISION_USAGE('2'));
#10=DRAWING_SHEET_REVISION('Plan',(#31,#40,#70),#80,'B');
#20=(DRAWING_SHEET_REVISION('A')PRESENTATION_AREA()PRESENTATION_REPRESENTATION()REPRESENTATION('Plan',(#32),#80));
#30=PRESENTATION_VIEW('Plan',(#70),#80);
#31=MAPPED_ITEM('',#33,#81);
#32=MAPPED_ITEM('',#33,#82);
#33=REPRESENTATION_MAP(#81,#30);
#40=ANNOTATION_SYMBOL_OCCURRENCE('',(),#41);
#41=(ANNOTATION_SYMBOL()GEOMETRIC_REPRESENTATION_ITEM()MAPPED_ITEM(#42,#81)REPRESENTATION_ITEM(''));
#42=SYMBOL_REPRESENTATION_MAP(#81,#50);
#50=DRAWING_SHEET_LAYOUT('A3',(#70),#80);
#60=DRAWING_SHEET_LAYOUT('Plan',(#70),#80);
#70=ANNOTATION_TEXT_OCCURRENCE('40 mm',(),$);
#80=GEOMETRIC_REPRESENTATION_CONTEXT(2);
#81=CARTESIAN_POINT('',(0.,0.));
#82=CARTESIAN_POINT('',(30.,0.));";

    fn lines(data: &str) -> Vec<String> {
        let text = format!("ISO-10303-21;DATA;\n{data}\nENDSEC;END-ISO-10303-21;");
        let read = step_read_pmi(&text, &[]).unwrap();
        assert_eq!(read.pmi, StepPmi::default(), "a drawn note must not create semantic PMI");
        read.not_read.into_iter().filter(|s| s.starts_with("drawing sheet ")).collect()
    }

    #[test]
    fn separate_sheet_and_drawing_revisions_survive_renumbering() {
        let first = "drawing sheet #10, sheet revision B, sheet 1 of drawing P-7 revision C (#2), layout #50: not brought in";
        let second = "drawing sheet #20, sheet revision A, sheet 2 of drawing P-7 revision C (#2), layout unresolved: not brought in";
        assert_eq!(lines(SHEETS), [first, second]);
        let reversed = SHEETS.lines().rev().collect::<Vec<_>>().join("\n");
        assert_eq!(lines(&reversed), [first, second]);
        let renumbered = reversed.replace("#10", "#91").replace("#50", "#95");
        assert_eq!(lines(&renumbered), [second.to_owned(), first.replace("#10", "#91").replace("#50", "#95")]);
        assert!(lines("#10=PRESENTATION_VIEW('Plan',(),$);#20=DRAWING_SHEET_LAYOUT('Plan',(),$);").is_empty());
    }

    #[test]
    fn a_broken_or_ambiguous_layout_never_uses_another_sheets_layout() {
        let two = SHEETS.replace("#31,#40", "#31,#40,#43");
        for (data, reason) in [
            (SHEETS.replace("#81,#50", "#81,#99"), "missing or repeated mapped representation"),
            (format!("{SHEETS}\n#50=DRAWING_SHEET_LAYOUT('Other',(),$);"), "missing or repeated mapped representation"),
            (format!("{two}\n#43=ANNOTATION_SYMBOL('',#44,#81);\n#44=SYMBOL_REPRESENTATION_MAP(#81,#60);"), "multiple layouts"),
            (SHEETS.replace("#42,#81", "#50,#81"), "invalid symbol map"),
            (SHEETS.replace("DRAWING_SHEET_LAYOUT('A3',(#70),#80)", "DRAWING_SHEET_LAYOUT()"), "invalid sheet layout"),
        ] {
            let got = lines(&data);
            assert_eq!(got.len(), 2);
            assert!(got[0].contains(&format!("revision C (#2), layout unresolved ({reason})")), "{got:?}");
            assert_eq!(got[1], lines(SHEETS)[1]);
        }
    }

    #[test]
    fn a_missing_or_competing_usage_never_selects_a_drawing_by_order() {
        for (data, reason) in [
            (SHEETS.replace("#10,#2", "#10,#99"), "invalid reference #99"),
            (SHEETS.replace("#10,#2", "#10,#30"), "invalid reference #30"),
            (SHEETS.replace("#10,#2", "#99,#2"), "no usage"),
            (format!("{SHEETS}\n#5=DRAWING_REVISION('D',#1,$);#6=DRAWING_SHEET_REVISION_USAGE(#10,#5,'3');"), "invalid or multiple usages"),
            (format!("{SHEETS}\n#2=DRAWING_REVISION('D',#1,$);"), "invalid reference #2"),
            (SHEETS.replace("#20,#2)DRAWING_SHEET_REVISION_USAGE('2')", "#20,#2)DRAWING_SHEET_REVISION_USAGE('1')"), "repeated sheet number"),
        ] {
            let got = lines(&data);
            assert!(got[0].contains(&format!("sheet revision B, drawing revision unresolved ({reason}), layout #50")), "{got:?}");
            assert!(!got[0].contains("P-7"));
        }
        let repeated = lines(&format!("{SHEETS}\n#10=DRAWING_SHEET_REVISION('Other',(),$,'Z');"));
        assert_eq!(repeated[0], "drawing sheet #10: repeated record, revision and layout unresolved");
        assert_eq!(repeated[1], lines(SHEETS)[1]);
    }

    #[test]
    fn a_repeated_id_cannot_hide_a_sheet_behind_an_unrelated_record() {
        let point = "#10=CARTESIAN_POINT('',(0.,0.));";
        let mut expected = lines(SHEETS);
        expected[0] = "drawing sheet #10: repeated record, revision and layout unresolved".into();
        assert_eq!(lines(&format!("{point}\n{SHEETS}")), expected);
        assert_eq!(lines(&format!("{SHEETS}\n{point}")), expected);
        assert_eq!(lines(&format!("{point}\n{point}\n{SHEETS}")), expected);
        assert_eq!(lines(&format!("{point}#10=DRAWING_SHEET_REVISION('Plan',(),$,'B');")), expected[..1]);
        assert!(lines(&format!("{point}\n{point}")).is_empty());
    }

    #[test]
    fn every_target_of_an_ambiguous_usage_loses_its_drawing_link_in_either_order() {
        let third = "#90=DRAWING_SHEET_REVISION('Plan',(),#80,'T');#91=DRAWING_SHEET_REVISION_USAGE(#90,#2,'3');";
        let original = "#3=DRAWING_SHEET_REVISION_USAGE(#10,#2,'1');";
        let expected = [
            "drawing sheet #10, sheet revision B, drawing revision unresolved (invalid or multiple usages), layout #50: not brought in",
            "drawing sheet #20, sheet revision A, drawing revision unresolved (invalid or multiple usages), layout unresolved: not brought in",
            "drawing sheet #90, sheet revision T, sheet 3 of drawing P-7 revision C (#2), layout unresolved: not brought in",
        ];
        for (a, b) in [(10, 20), (20, 10)] {
            let areas = format!("#3=(AREA_IN_SET(#{a},#2)AREA_IN_SET(#{b},#2)DRAWING_SHEET_REVISION_USAGE('1'));");
            let simple = format!("#3=DRAWING_SHEET_REVISION_USAGE(#{a},#2,'1');");
            let complex = format!("#3=(AREA_IN_SET(#{b},#2)DRAWING_SHEET_REVISION_USAGE('1'));");
            let discarded = format!("#3=CARTESIAN_POINT('',(0.,0.));{areas}");
            for usage in [areas, format!("{simple}{complex}"), format!("{complex}{simple}"), discarded] {
                let data = SHEETS.replace(original, &usage);
                assert_eq!(lines(&format!("{data}\n{third}")), expected, "{usage}");
            }
        }
    }

    #[test]
    fn discarded_usage_targets_have_a_limit_even_with_one_repeated_id() {
        use std::fmt::Write as _;
        let mut data = SHEETS.to_string();
        for id in 1..=4096 {
            writeln!(data, "#3=DRAWING_SHEET_REVISION_USAGE(#{id},#2,'1');").unwrap();
        }
        assert_eq!(lines(&data).len(), 2);
        // Same number of repeated IDs, but one more distinct target.
        let over = data.replace(
            "#3=DRAWING_SHEET_REVISION_USAGE(#4096,#2,'1');",
            "#3=(AREA_IN_SET(#4096,#2)AREA_IN_SET(#4097,#2)DRAWING_SHEET_REVISION_USAGE('1'));",
        );
        let text = format!("ISO-10303-21;DATA;\n{over}ENDSEC;END-ISO-10303-21;");
        assert_eq!(step_read_pmi(&text, &[]).unwrap().not_read, ["drawing sheets: too many sheet usages to list them safely"]);
    }

    #[test]
    fn cancelling_while_reading_repeated_usages_returns_no_partial_report() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Stop(AtomicBool);
        impl crate::watch::Watch for Stop {
            fn cancelled(&self) -> bool {
                self.0.load(Ordering::Relaxed)
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let repeated = "#3=DRAWING_SHEET_REVISION_USAGE(#10,#2,'1');\n".repeat(4097);
        let text = format!("ISO-10303-21;DATA;\n{SHEETS}\n{repeated}ENDSEC;END-ISO-10303-21;");
        let result = crate::watch::watching(std::sync::Arc::new(Stop(AtomicBool::new(false))), || step_read_pmi(&text, &[]));
        assert!(matches!(result, Err(crate::KernelError::Failed(message)) if message == "STEP import cancelled"));
    }

    #[test]
    fn sheet_identifiers_are_never_truncated_into_matches() {
        let long = "A".repeat(super::super::NAME_LEN + 1);
        let got = lines(&SHEETS.replace("'B'", &format!("'{long}'")).replace("'P-7'", &format!("'{long}'")));
        assert!(got[0].contains("sheet revision unresolved, drawing revision unresolved"), "{got:?}");
        assert!(got.iter().all(|line| !line.contains("AAAA")));
    }

    #[test]
    fn excess_sheets_give_one_warning_instead_of_a_partial_list() {
        use std::fmt::Write as _;
        let mut data = String::new();
        for id in 1..=4097 {
            writeln!(data, "#{id}=DRAWING_SHEET_REVISION('Plan',(),$,'B');").unwrap();
        }
        let text = format!("ISO-10303-21;DATA;\n{data}ENDSEC;END-ISO-10303-21;");
        let read = step_read_pmi(&text, &[]).unwrap();
        assert_eq!(read.not_read, ["drawing sheets: too many sheets or repeated record numbers to list them safely"]);
    }
}

/// #38934: a file whose PMI is only drawn says how much there is, whether callouts hold the
/// drawings or, as older files have it, the drawings stand alone.
#[test]
fn a_file_with_only_drawn_callouts_gives_one_line_with_their_number() {
    let plain = export(&every_kind().0, &StepPmi::default()).text;
    let read = |records: &str| {
        let text = plain.replace("ENDSEC;\nEND-ISO", &format!("{records}\nENDSEC;\nEND-ISO"));
        step_read_pmi(&text, &crate::step_import(&text).unwrap().bodies).unwrap()
    };
    let callouts = read(
        "#90001=DRAUGHTING_CALLOUT('Flatness.1',(#90003,#90004));\n#90002=DRAUGHTING_CALLOUT('Note.1',(#90005));\n#90003=ANNOTATION_CURVE_OCCURRENCE('Flatness.1',(),$);\n#90004=ANNOTATION_FILL_AREA_OCCURRENCE('Flatness.1',(),$,$);\n#90005=ANNOTATION_CURVE_OCCURRENCE('Note.1',(),$);\n#90006=ANNOTATION_PLANE('',(),$,(#90001,#90002));",
    );
    let alone =
        read("#90001=ANNOTATION_OCCURRENCE('Flatness.1',(),$);\n#90002=(ANNOTATION_CURVE_OCCURRENCE()ANNOTATION_OCCURRENCE()STYLED_ITEM('',(),$));");
    let draughting = read("#90001=DRAUGHTING_ANNOTATION_OCCURRENCE('Flatness.1',(),$);\n#90002=ANNOTATION_SUBFIGURE_OCCURRENCE('Note.1',(),$);");
    for drawn in [callouts, alone, draughting] {
        assert_eq!(drawn.pmi, StepPmi::default());
        assert_eq!(drawn.not_read, ["2 callouts: only drawn, with no datum, tolerance or dimension to read"]);
    }
}

/// #38934: whatever a damaged file holds in these records, reading it ends in a reply.
#[test]
fn damaged_pmi_records_never_panic() {
    let sample = include_str!("../../../../docs/formats/samples/pmi-block.step");
    let bodies = crate::step_import(sample).unwrap().bodies;
    let kinds = [
        "FLATNESS_TOLERANCE",
        "GEOMETRIC_TOLERANCE",
        "GEOMETRIC_TOLERANCE_WITH_MODIFIERS",
        "GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE",
        "GEOMETRIC_TOLERANCE_RELATIONSHIP",
        "TOLERANCE_ZONE",
        "TOLERANCE_ZONE_FORM",
        "DIRECTED_TOLERANCE_ZONE",
        "PROJECTED_ZONE_DEFINITION",
        "DATUM",
        "DATUM_FEATURE",
        "DATUM_TARGET",
        "DATUM_SYSTEM",
        "DATUM_REFERENCE_COMPARTMENT",
        "SHAPE_ASPECT_RELATIONSHIP",
        "ANGULAR_SIZE",
        "DIMENSIONAL_SIZE",
        "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE",
        "DRAUGHTING_CALLOUT",
        "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
        "ANNOTATION_OCCURRENCE",
        "PROPERTY_DEFINITION",
    ];
    // Each kind, simple and combined, with values of the wrong type and ids that miss, name the
    // record itself or another of the damaged ones.
    let values =
        ["", "$", "''", "(),()", "#300", "'',$,#300,#300", "'','',#17,.T.,(#300,#301,$),#302", "(.FREE_STATE.,$,1.E400,#301)", "*,*,*,*,*,*"];
    for (i, value) in values.iter().enumerate() {
        let records: String =
            (300..).zip(kinds).map(|(id, k)| format!("#{id}={k}({value});\n#{}=({k}({value})SHAPE_ASPECT({value}));\n", id + 100)).collect();
        let text = sample.replace(END, &format!("{records}{END}"));
        let read = step_read_pmi(&text, &bodies).unwrap();
        assert!(!read.not_read.is_empty(), "values {i}");
    }
}
