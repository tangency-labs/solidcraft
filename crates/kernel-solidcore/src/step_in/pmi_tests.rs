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
    let dimension =
        |measured, value, deviations, qualifier, fit, datum| PmiDimension { measured, value, deviations, qualifier, fit, datum, principle: None };
    let mut pmi = StepPmi {
        standard: None,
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
    // The tolerance principle a dimension states itself (CAx-IF PMI practice 4.1, table 5).
    pmi.dimensions[0].principle = Some(PmiPrinciple::Envelope);
    pmi.dimensions[1].principle = Some(PmiPrinciple::Independency);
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
        standard: pmi.standard,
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
    let (read, not_read) = read_ids(&ex);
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
    let ((ids, unread), on_bodies) = read(&today);
    assert_eq!((unread, &on_bodies.not_read), (vec![], &vec![]));
    let runouts: Vec<_> = ids.tolerances.iter().filter(|t| t.kind == PmiToleranceKind::CircularRunout).collect();
    assert_eq!(
        runouts.iter().map(|t| (t.name.as_str(), t.value_mm, t.material)).collect::<Vec<_>>(),
        [("F4", 0.02, None), ("F7", 0.02, Some(PmiMaterial::Maximum))]
    );
    assert!(runouts.iter().all(|t| t.datums == [PmiDatumRef { label: "C".into(), material: None }]), "{runouts:?}");
    assert_eq!(ids.dimensions.iter().filter_map(|d| d.datum.as_deref()).collect::<Vec<_>>(), ["C"]);
    assert_eq!(read(&older), ((ids, vec![]), on_bodies));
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
    assert!(read.standards.is_empty(), "the file names no standard: {:?}", read.standards);
    assert_eq!(read.pmi.datums.len(), 2);
    assert_eq!(read.pmi.tolerances.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["F1", "F2", "F4", "F5", "F6"]);
    assert_eq!(read.pmi.dimensions.len(), 3, "{:?}", read.not_read);
    assert_eq!(read.not_read.len(), 4, "{:?}", read.not_read);
    assert!(read.not_read.iter().any(|w| w.starts_with("tolerance `F3`") && w.contains("did not come in")), "{:?}", read.not_read);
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
        standard: None,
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
            principle: None,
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

/// The standard a file names is read as the CAx-IF PMI practice 4.1 has it written (section 4,
/// figure 1): an ASME one from the version its document stands for, an ISO one from the product. The
/// texts below are the figure's, not this writer's.
#[test]
fn the_standard_a_file_names_is_read_in_its_own_words() {
    let (bodies, pmi) = every_kind();
    let plain = export(&bodies, &pmi).text;
    let read = |lines: &str| {
        let end = plain.rfind("ENDSEC;").unwrap();
        step_read_pmi(&format!("{}{lines}{}", &plain[..end], &plain[end..]), &[]).unwrap().standards
    };
    let context = "#90001=APPLICATION_CONTEXT('geometrical dimensioning and tolerancing representation');\n\
                   #90002=PRODUCT_DEFINITION_CONTEXT('',#90001,'design');\n\
                   #90003=DOCUMENT_TYPE('configuration controlled document version');\n\
                   #90004=DOCUMENT(' ',' ',' ',#90003);\n\
                   #90005=APPLIED_DOCUMENT_REFERENCE(#90004,'',(#90002));\n";
    let asme = |edition: &str| {
        format!(
            "{context}#90006=PRODUCT('ASME Y14.5','Dimensioning and Tolerancing','',());\n\
             #90007=PRODUCT_DEFINITION_FORMATION('{edition}','',#90006);\n\
             #90008=DOCUMENT_PRODUCT_EQUIVALENCE('equivalence','',#90004,#90007);\n"
        )
    };
    let iso = |name: &str| {
        format!(
            "{context}#90006=PRODUCT('ISO 1101','{name}','',());\n\
             #90008=DOCUMENT_PRODUCT_EQUIVALENCE('equivalence','',#90004,#90006);\n"
        )
    };
    assert_eq!(read(&asme("ASME Y14.5-2009")), ["ASME Y14.5-2009"]);
    assert_eq!(read(&asme("ASME Y14.5M-1994")), ["ASME Y14.5M-1994"]);
    assert_eq!(read(&asme("")), ["ASME Y14.5"], "a version without an id: the product's");
    assert_eq!(read(&iso("Geometrical tolerancing")), ["ISO 1101"]);
    assert_eq!(read(&iso("ISO 1101:2017")), ["ISO 1101:2017"]);
    // A document that stands for no product: its own number, and nothing when that is blank.
    assert!(read(context).is_empty());
    assert_eq!(read(&context.replace("DOCUMENT(' '", "DOCUMENT('ISO 1101'")), ["ISO 1101"]);
    // Named twice it reads once; a document applied to anything but the PMI is not its standard.
    let twice = format!("{}#90009=APPLIED_DOCUMENT_REFERENCE(#90004,'',(#90002));\n", iso("x"));
    assert_eq!(read(&twice), ["ISO 1101"]);
    assert!(read(&iso("x").replace("geometrical dimensioning and tolerancing representation", "material specification")).is_empty());
    // Whatever a file holds there: a dangling reference, a product standing for itself, no end of text.
    assert!(read("#90005=APPLIED_DOCUMENT_REFERENCE(#90004,'',(#90002,$,'x'));\n#90008=DOCUMENT_PRODUCT_EQUIVALENCE($,$,$);\n").is_empty());
    // Cut to 64 characters, which here ends in a space: 12 times "ASME " and "ASME".
    assert_eq!(read(&asme(&"ASME ".repeat(500))), [["ASME"; 13].join(" ")]);
    // Control characters around a space leave nothing to name; the product's number is next.
    assert_eq!(read(&asme(r"\X2\000100200001\X0\")), ["ASME Y14.5"]);
    assert!(read(&context.replace("DOCUMENT(' '", r"DOCUMENT('\X2\000100200001\X0\'")).is_empty());
    assert_eq!(read(&asme(r"\X2\00010020\X0\ASME Y14.5-2018\X2\00200001\X0\")), ["ASME Y14.5-2018"]);
    // Many references to one document name it once, and a ninth standard is left out.
    let many: String = (0..2000).map(|k| format!("#{}=APPLIED_DOCUMENT_REFERENCE(#90004,'',(#90002));\n", 91000 + k)).collect();
    assert_eq!(read(&format!("{}{many}", asme(&"Y".repeat(1 << 16)))), ["Y".repeat(64)]);
    let nine: String = (0..9)
        .map(|k| format!("#{}=DOCUMENT('S{k}','','',#90003);\n#{}=APPLIED_DOCUMENT_REFERENCE(#{0},'',(#90002));\n", 91000 + k, 92000 + k))
        .collect();
    assert_eq!(read(&format!("{context}{nine}")), ["S0", "S1", "S2", "S3", "S4", "S5", "S6", "S7"]);
}
