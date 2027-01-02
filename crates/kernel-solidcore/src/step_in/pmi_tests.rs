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
    for edition in [crate::Ap242Edition::Second, crate::Ap242Edition::Third, crate::Ap242Edition::Fourth] {
        let (text, bodies, pmi) = read(edition);
        assert!(text.contains(&edition.schema()) && !first.contains(&edition.schema()));
        assert_eq!((bodies, pmi), (geometry.clone(), annotations.clone()), "{edition:?}");
    }
}

/// #34015: every kind of PMI reads back the same from a file in any length unit: the sizes,
/// distances, deviations and tolerance zones in millimetres, the angles as they were.
#[test]
fn every_kind_of_pmi_reads_back_the_same_from_every_length_unit() {
    let (bodies, pmi) = every_kind();
    let exported: Vec<ExportBody> = bodies.iter().map(|body| ExportBody { name: "Part".into(), body, color: None }).collect();
    // Dividing by the unit and multiplying back rounds the last digits.
    let round = |x: f64| (x * 1e9).round() / 1e9;
    let read = |length_unit| {
        let header = StepHeader { length_unit, ..Default::default() };
        let text = step_export_bodies_with_pmi(&exported, &header, |_, _| String::new(), &pmi).unwrap().text;
        let imported = crate::step_import(&text).unwrap();
        assert!(imported.warnings.is_empty(), "{length_unit:?}: {:?}", imported.warnings);
        let mut read = step_read_pmi(&text, &imported.bodies).unwrap();
        assert_eq!(read.not_read, Vec::<String>::new(), "{length_unit:?}");
        for t in &mut read.pmi.tolerances {
            t.value_mm = round(t.value_mm);
        }
        for d in &mut read.pmi.dimensions {
            d.value = round(d.value);
            d.deviations = d.deviations.map(|d| d.map(round));
        }
        // The axis a distance is measured from is geometry added after the export: the second pin's,
        // through (80, 15).
        let ex = p21::parse(&text).unwrap();
        let axis = ex.entities.values().find(|e| e.name() == "AXIS1_PLACEMENT").unwrap().params()[1].as_ref_id().unwrap();
        let point =
            ex.get(axis).unwrap().params()[1].as_list().unwrap().iter().map(|x| round(x.as_f64().unwrap() * length_unit.mm())).collect::<Vec<_>>();
        assert_eq!(point[..2], [80.0, 15.0], "{length_unit:?}");
        read.pmi
    };
    let mm = read(crate::LengthUnit::Millimetre);
    assert_eq!((mm.datums.is_empty(), mm.dimensions.len(), mm.tolerances.len()), (false, pmi.dimensions.len(), pmi.tolerances.len()));
    assert_eq!(mm.dimensions[0].value, 10.0);
    for unit in crate::LengthUnit::ALL {
        assert_eq!(read(unit), mm, "{unit:?}");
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

const MAGNITUDE: &str = "#224=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.05),#5);";

/// #42346: a tolerance of 0.02 in is 0.02 x 25.4 = 0.508 mm however the file defines the inch: over
/// any SI length, with its records together or alone, and with a factor of one record or two. A
/// centimetre written alone came in as 0.0508 mm, and a metre as 0.000508 mm.
#[test]
fn an_inch_reads_at_its_size_whatever_it_is_defined_over() {
    let mut want = edited(&[]);
    let mut check = |value: &str, unit: &str| {
        let records =
            format!("#224=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({value}),#303);\n#302=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\n{unit}");
        let read = edited(&[(MAGNITUDE, &records)]);
        let got = read.pmi.tolerances[0].value_mm;
        assert!((got - 0.508).abs() < 1e-12, "{got}: {unit}");
        want.pmi.tolerances[0].value_mm = got;
        assert_eq!(read, want, "{unit}");
    };
    for (prefix, factor) in
        [(".MILLI.", "25.4"), (".CENTI.", "2.54"), (".DECI.", "0.254"), ("$", "0.0254"), (".KILO.", "2.54E-5"), (".MICRO.", "25400.")]
    {
        for base in [format!("SI_UNIT(*,{prefix},.METRE.)"), format!("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT({prefix},.METRE.))")] {
            for measure in [
                format!("LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({factor}),#300)"),
                format!("(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE({factor}),#300))"),
            ] {
                for inch in ["(CONVERSION_BASED_UNIT('INCH',#301)LENGTH_UNIT()NAMED_UNIT(#302))", "CONVERSION_BASED_UNIT(#302,'INCH',#301)"] {
                    check("0.02", &format!("#300={base};\n#301={measure};\n#303={inch};"));
                }
            }
        }
    }
    // The SI units themselves written alone, and 0.001 of 20 in given as a unit of its own.
    check("0.508", "#303=SI_UNIT(*,.MILLI.,.METRE.);");
    check("0.0508", "#303=SI_UNIT(*,.CENTI.,.METRE.);");
    check("0.000508", "#303=SI_UNIT(*,$,.METRE.);");
    check(
        "0.001",
        "#299=SI_UNIT(*,.CENTI.,.METRE.);
#300=CONVERSION_BASED_UNIT(#302,'INCH',#298);
#298=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.54),#299);
#301=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(20.),#300);
#303=(CONVERSION_BASED_UNIT('TWENTY INCH',#301)LENGTH_UNIT()NAMED_UNIT(#302));",
    );
}

/// #42346: a tolerance whose unit is no length, or has no size this reader can tell, is listed with
/// its measure and unit, never read as so many mm; the others still read.
#[test]
fn a_tolerance_in_a_unit_that_is_no_known_length_is_listed_with_its_unit() {
    let all = edited(&[]);
    let known = "unit #303 is not one this reader knows";
    for (unit, why) in [
        ("SI_UNIT(*,$,.RADIAN.)", "#224 is a length, and its unit #303 is an angle's"),
        ("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))", "#224 is a length, and its unit #303 is an angle's"),
        ("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.RADIAN.))", known),
        ("(CONVERSION_BASED_UNIT('INCH',#304)LENGTH_UNIT()NAMED_UNIT(*))", known),
        ("(CONVERSION_BASED_UNIT('INCH',#305)LENGTH_UNIT()NAMED_UNIT(*))", known),
        ("(CONVERSION_BASED_UNIT('INCH',#306)LENGTH_UNIT()NAMED_UNIT(*))", known),
        ("SI_UNIT(*,.WIBBLE.,.METRE.)", known),
        ("SI_UNIT(*,$,.GRAM.)", known),
        ("SI_UNIT(.METRE.)", known),
        ("(CONTEXT_DEPENDENT_UNIT('INCH')LENGTH_UNIT()NAMED_UNIT(*))", known),
    ] {
        let records = format!(
            "#224=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.05),#303);\n#303={unit};\n#304=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(25.4),#6);\n#305=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.),#5);\n#306=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#303);"
        );
        let read = edited(&[(MAGNITUDE, &records)]);
        assert_eq!(read.pmi.tolerances, all.pmi.tolerances[1..], "{unit}");
        let [line] = read.not_read.as_slice() else { panic!("{unit}: {:?}", read.not_read) };
        assert!(line.contains("`F1`") && line.contains("#224") && line.contains(why), "{unit}: {line}");
    }
}

/// #42346: a dimension on a vertex finds it where the bodies have it. Once in a file whose own unit
/// is an inch over a centimetre written alone, whose points come in at 2.54 mm per unit while its
/// tolerances read as the inches they are; and once where only the product's context is in inches
/// and the bodies' own is in mm.
#[test]
fn a_vertex_is_found_at_the_size_the_bodies_came_in() {
    let (bodies, pmi) = every_kind();
    let text = export(&bodies, &pmi).text;
    let changed = |changes: &[(&str, &str)]| {
        changes.iter().fold(text.clone(), |text, (line, by)| {
            assert_eq!(text.matches(line).count(), 1, "the export has `{line}` once");
            text.replace(line, by)
        })
    };
    // The block's length along x, and what is read.
    let read = |text: &str| {
        let bodies = crate::step_import(text).unwrap().bodies;
        let xs: Vec<f64> = bodies.iter().find(|b| b.face_origin.len() == 6).unwrap().body.record().vertices.iter().map(|v| v.point[0]).collect();
        (xs.iter().copied().fold(f64::MIN, f64::max) - xs.iter().copied().fold(f64::MAX, f64::min), step_read_pmi(text, &bodies).unwrap())
    };
    let near = |got: f64, want: f64| assert!((got - want).abs() < 1e-9, "{got}, not {want}");
    let unit = "#5=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));";
    let (length, mm) = read(&changed(&[(unit, unit)]));
    near(length, 40.0);
    assert!(mm.not_read.is_empty(), "{:?}", mm.not_read);

    let over_cm = "#5=(CONVERSION_BASED_UNIT('INCH',#999001)LENGTH_UNIT()NAMED_UNIT(*));
#999000=SI_UNIT(*,.CENTI.,.METRE.);
#999001=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.54),#999000);";
    let (length, inch) = read(&changed(&[(unit, over_cm)]));
    near(length, 40.0 * 2.54);
    assert!(inch.not_read.is_empty(), "{:?}", inch.not_read);
    assert_eq!(inch.pmi.dimensions.len(), mm.pmi.dimensions.len());
    for (inch, mm) in inch.pmi.tolerances.iter().zip(&mm.pmi.tolerances) {
        near(inch.value_mm, mm.value_mm * 25.4);
    }

    let context = text.lines().find(|l| l.starts_with("#9=(GEOMETRIC_REPRESENTATION_CONTEXT(3)")).unwrap();
    let in_inches = format!(
        "{}\n{}\n#999002=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#5);\n#999003=(CONVERSION_BASED_UNIT('INCH',#999002)LENGTH_UNIT()NAMED_UNIT(*));",
        context.replace("_CONTEXT((#5,", "_CONTEXT((#999003,"),
        context.replace("#9=", "#999009=")
    );
    assert!(in_inches.contains("((#999003,"));
    // The bodies' representation written as one record, and as one of several.
    for complex in [false, true] {
        let of_bodies = |l: &str| match l.split_once("=ADVANCED_BREP_SHAPE_REPRESENTATION(") {
            Some((id, values)) if complex => {
                let values = values.replace(",#9);", ",#999009)");
                format!("{id}=(ADVANCED_BREP_SHAPE_REPRESENTATION()REPRESENTATION({}SHAPE_REPRESENTATION());", values.replace(");", ")"))
            }
            Some(_) => l.replace(",#9);", ",#999009);"),
            None if l == context => in_inches.clone(),
            None => l.to_owned(),
        };
        let (length, two) = read(&text.lines().map(of_bodies).collect::<Vec<_>>().join("\n"));
        near(length, 40.0);
        assert_eq!(two, mm, "{complex}");
    }
}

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

/// P1 and P3 name the same face. P2 is a complex instance on another face.
fn position_zones(zones: &str) -> (Vec<PmiTolerance>, Vec<String>) {
    let text = format!(
        "ISO-10303-21;DATA;
#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.04),#1);
#3=TOLERANCE_ZONE_FORM('within a cylinder');
#4=DATUM_REFERENCE_COMPARTMENT('',$,#90,.F.,#5,$);
#5=DATUM('',$,#90,.F.,'A');
#6=DIMENSIONAL_SIZE(#21,'diameter');
#7=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#6,#8);
#8=SHAPE_DIMENSION_REPRESENTATION('',(#9),#91);
#9=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE(5.),#1)REPRESENTATION_ITEM('nominal value'));
#11=ADVANCED_FACE();
#12=ADVANCED_FACE();
#21=SHAPE_ASPECT('','',#90,.T.);
#22=SHAPE_ASPECT('','',#90,.T.);
#23=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#21,#91,#11);
#24=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#22,#91,#12);
{zones}
#30=TOLERANCE_ZONE('','',#90,.F.,(#33),#3);
#31=POSITION_TOLERANCE('P1','',#2,#21);
#32=(GEOMETRIC_TOLERANCE('P2','',#2,#22)POSITION_TOLERANCE());
#33=POSITION_TOLERANCE('P3','',#2,#21);
ENDSEC;END-ISO-10303-21;"
    );
    let (pmi, _, not_read) = read_ids(&p21::parse(&text).unwrap());
    assert_eq!(pmi.dimensions.len(), 1);
    (pmi.tolerances, not_read)
}

/// Two position tolerances can use the same zone form without sharing a zone. Read the
/// entity ids before matching faces to bodies so the case needs no geometry from a sample file.
#[test]
fn a_shared_zone_is_reported_only_for_the_tolerances_that_define_it() {
    let (separate, notes) = position_zones("#40=TOLERANCE_ZONE('','',#90,.F.,(#31),#3);#41=TOLERANCE_ZONE('','',#90,.F.,(#32),#3);");
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(separate.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["P1", "P2", "P3"]);
    assert!(separate.iter().all(|t| t.zone == PmiZone::Diameter));

    for zone in [
        "#40=TOLERANCE_ZONE('','',#90,.F.,(#31,#32),#3);",
        "#40=(SHAPE_ASPECT('','',#90,.F.)TOLERANCE_ZONE((#32,#31),#3));",
        "#40=TOLERANCE_ZONE('','',#90,.F.,(#31,#4,#32),#3);",
    ] {
        let (kept, notes) = position_zones(zone);
        assert_eq!(kept, &separate[2..]);
        let why = "SolidCraft can't keep this condition yet: zone #40 shared with another tolerance";
        assert_eq!(notes, [format!("tolerance `P1` (#31): {why}"), format!("tolerance `P2` (#32): {why}")]);
    }

    // A repeated id, a datum reference and a size do not add a second geometric tolerance.
    for targets in ["#31,#31", "#4,#31", "#31,#6"] {
        let (kept, notes) = position_zones(&format!("#40=TOLERANCE_ZONE('','',#90,.F.,({targets}),#3);#41=TOLERANCE_ZONE('','',#90,.F.,(#32),#3);"));
        assert!(notes.is_empty(), "{targets}: {notes:?}");
        assert_eq!(kept, separate);
    }
}

/// Four pad flatness controls and an independent one on the same face as B. The first
/// pad can have two faces. Only the membership is read here.
fn pad_zones(first: &str, zones: &str) -> (Vec<PmiTolerance>, Vec<String>) {
    let text = format!(
        "ISO-10303-21;DATA;
#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.04),#1);
#3=TOLERANCE_ZONE_FORM('between two equidistant surfaces');
#11=ADVANCED_FACE();#12=ADVANCED_FACE();#13=ADVANCED_FACE();#14=ADVANCED_FACE();#15=ADVANCED_FACE();
#21=SHAPE_ASPECT('','',#90,.T.);#22=SHAPE_ASPECT('','',#90,.T.);
#23=SHAPE_ASPECT('','',#90,.T.);#24=SHAPE_ASPECT('','',#90,.T.);
#25=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#21,#91,{first});
#26=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#22,#91,#12);
#27=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#23,#91,#13);
#28=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#24,#91,#14);
#34=FLATNESS_TOLERANCE('D','',#2,#24);
#33=FLATNESS_TOLERANCE('C','',#2,#23);
{zones}
#32=(FLATNESS_TOLERANCE()GEOMETRIC_TOLERANCE('B','',#2,#22));
#31=FLATNESS_TOLERANCE('A','',#2,#21);
#35=FLATNESS_TOLERANCE('other','',#2,#22);
#45=TOLERANCE_ZONE('','',#90,.F.,(#35),#3);
ENDSEC;END-ISO-10303-21;"
    );
    let (pmi, ids, notes) = read_ids(&p21::parse(&text).unwrap());
    assert_eq!(ids.tolerances.len(), pmi.tolerances.len());
    (pmi.tolerances, notes)
}

#[test]
fn four_pads_keep_their_zone_when_reordered_or_split() {
    let separate: String = (1..=4).map(|i| format!("#4{i}=TOLERANCE_ZONE('','',#90,.F.,(#3{i}),#3);")).collect();
    let (all, notes) = pad_zones("#11", &separate);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(all.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["A", "B", "C", "D", "other"]);
    for (t, face) in all.iter().zip([11, 12, 13, 14, 12]) {
        assert_eq!(t.items, [PmiItem::Face(PmiFace { body: 0, face })]);
        assert_eq!(t.zone, PmiZone::Width);
    }
    let (split, notes) = pad_zones("(#11,#15)", &separate);
    assert_eq!(split, &all[1..]);
    assert_eq!(notes, ["tolerance `A` (#31): it is on 2 faces, and SolidCraft can't keep more than one yet"]);

    let listed = |zones: [u64; 4]| {
        ["A", "B", "C", "D"]
            .into_iter()
            .zip(zones)
            .enumerate()
            .map(|(i, (name, zone))| {
                format!("tolerance `{name}` (#{}): SolidCraft can't keep this condition yet: zone #{zone} shared with another tolerance", 31 + i)
            })
            .collect::<Vec<_>>()
    };
    for first in ["#11", "(#15,#11)", "(#11,#15)"] {
        for zone in [
            "#40=TOLERANCE_ZONE('','',#90,.F.,(#31,#32,#33,#34),#3);",
            "#40=(SHAPE_ASPECT('','',#90,.F.)TOLERANCE_ZONE((#34,#33,#32,#31),#3));",
            "#40=TOLERANCE_ZONE('','',#90,.F.,(#32,#32,#34,#31,#33),#3);",
        ] {
            let (kept, notes) = pad_zones(first, zone);
            assert_eq!(kept, &all[4..]);
            assert_eq!(notes, listed([40; 4]));
        }
    }
    let pairs = "#40=TOLERANCE_ZONE('','',#90,.F.,(#31,#33),#3);#41=TOLERANCE_ZONE('','',#90,.F.,(#34,#32),#3);";
    let (kept, notes) = pad_zones("#11", pairs);
    assert_eq!(kept, &all[4..]);
    assert_eq!(notes, listed([40, 41, 40, 41]));
}

#[test]
fn a_broken_zone_member_does_not_leave_an_independent_tolerance() {
    for members in ["(#31,#999)", "($,#31)", "(#31,#11)", "#31"] {
        let (kept, notes) = pad_zones("#11", &format!("#40=TOLERANCE_ZONE('','',#90,.F.,{members},#3);"));
        assert_eq!(kept.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["B", "C", "D", "other"], "{members}");
        assert_eq!(notes, ["tolerance `A` (#31): SolidCraft can't keep this condition yet: a zone with an unresolved member"]);
    }
}

#[test]
fn a_direction_or_an_unsupported_tolerance_does_not_hide_a_shared_zone() {
    let (kept, notes) = pad_zones("#11", "#40=DIRECTION_FEATURE_TOLERANCE_ZONE('','',#90,.F.,(#31,#32),#3,#50,.PARALLEL.,$);");
    assert_eq!(kept.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["C", "D", "other"]);
    let why = "SolidCraft can't keep these conditions yet: a zone with a direction, zone #40 shared with another tolerance";
    assert_eq!(notes, [format!("tolerance `A` (#31): {why}"), format!("tolerance `B` (#32): {why}")]);

    let (kept, notes) = pad_zones(
        "#11",
        "#40=TOLERANCE_ZONE('','',#90,.F.,(#31,#39),#3);
#39=GROUP_GEOMETRIC_TOLERANCE_WITH_DATUM_SYSTEM_REFERENCE('G','',#2,#50,(#51));",
    );
    assert_eq!(kept.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["B", "C", "D", "other"]);
    assert_eq!(
        notes,
        [
            "tolerance `A` (#31): SolidCraft can't keep this condition yet: zone #40 shared with another tolerance",
            "tolerance `G` (#39): its characteristic is not one this reader knows (zone #40 shared with another tolerance)",
        ]
    );
}

/// A link between rows is not evidence that they share a TOLERANCE_ZONE.
#[test]
fn linked_rows_and_shared_zones_are_reported_separately() {
    for name in ["composite", "composite tolerance"] {
        let zones = format!(
            "#40=TOLERANCE_ZONE('','',#90,.F.,(#31,#32),#3);
#41=GEOMETRIC_TOLERANCE_RELATIONSHIP('{name}','',#31,#33);"
        );
        let (kept, notes) = position_zones(&zones);
        assert!(kept.is_empty());
        assert_eq!(
            notes,
            [
                "tolerance `P1` (#31): SolidCraft can't keep these conditions yet: a frame of several rows, zone #40 shared with another tolerance",
                "tolerance `P2` (#32): SolidCraft can't keep this condition yet: zone #40 shared with another tolerance",
                "tolerance `P3` (#33): SolidCraft can't keep this condition yet: a frame of several rows",
            ]
        );
    }
}

/// A bad third link cannot undo either known link or merge two overlapping zones.
#[test]
fn overlapping_zones_keep_their_ids_even_with_a_missing_member() {
    let (kept, notes) = position_zones(
        "#42=TOLERANCE_ZONE('','',#90,.F.,(#32,#33),#3);
#40=TOLERANCE_ZONE('','',#90,.F.,(#31,#999,#32),#3);",
    );
    assert!(kept.is_empty());
    let shared = |id| format!("zone #{id} shared with another tolerance");
    let missing = "SolidCraft can't keep these conditions yet: a zone with an unresolved member";
    assert_eq!(
        notes,
        [
            format!("tolerance `P1` (#31): {missing}, {}", shared(40)),
            format!("tolerance `P2` (#32): {missing}, {}, {}", shared(40), shared(42)),
            format!("tolerance `P3` (#33): SolidCraft can't keep this condition yet: {}", shared(42)),
        ]
    );
}

/// Read the block's bodies too. Losing F3 must not move its two datum ids onto F4.
#[test]
fn a_shared_zone_on_import_keeps_other_frames_and_their_datums() {
    let read = edited(&[("(#238),#239", "(#300,#238),#239"), (END, &format!("#300=POSITION_TOLERANCE('P','',#234,#226);\n{END}"))]);
    assert_eq!(tolerance_names(&read), ["F1", "F2", "F4"]);
    assert_eq!(read.datum_ids.tolerances, [vec![], vec![216], vec![216]]);
    let why = "SolidCraft can't keep this condition yet: zone #240 shared with another tolerance";
    assert_eq!(read.not_read, [format!("tolerance `F3` (#238): {why}"), format!("tolerance `P` (#300): {why}")]);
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
    assert_eq!(group.not_read, ["datum A: it is on 2 faces, and SolidCraft can't keep more than one yet"]);

    let faceless = edited(&[(feature, combined), ("#215=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#214,#211,#208);", "")]);
    assert_eq!(faceless.not_read, ["datum A: #214 is a group with no members"]);
    // As one record with a size: the datum reads, and the size has a line of its own.
    let sized = "#214=(DATUM_FEATURE()DIMENSIONAL_SIZE(#214,'diameter')DIMENSIONAL_SIZE_WITH_DATUM_FEATURE()SHAPE_ASPECT('A','',#17,.T.));";
    let sized = edited(&[(feature, sized)]);
    assert_eq!((sized.pmi.datums, sized.pmi.tolerances), (read.pmi.datums, read.pmi.tolerances));
    assert_eq!(sized.not_read, ["dimension #214 (datum A): a dimension of this kind is not read yet"]);
    let unnamed = edited(&[(feature, "#214=DATUM_FEATURE('','',#17,.T.);"), ("#217=SHAPE_ASPECT_RELATIONSHIP('','',#214,#216);", "")]);
    assert_eq!(unnamed.not_read, ["datum feature #214: it has no datum letters"]);
}

/// F1's feature, and what names its face (the block's bottom, `#208`, which datum A is on too).
const FEATURE: &str = "#222=SHAPE_ASPECT('','',#17,.T.);";
const USAGE: &str = "#223=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#222,#211,#208);";

/// F1's feature as a group of `kind` with one member per item of `on` (`#208`, or a set of them),
/// each a shape aspect of its own.
fn group(kind: &str, on: &[&str]) -> (String, String) {
    let members: Vec<String> = (300..)
        .step_by(3)
        .zip(on)
        .map(|(id, item)| {
            let usage = if item.starts_with('#') { "GEOMETRIC_ITEM_SPECIFIC_USAGE" } else { "ITEM_IDENTIFIED_REPRESENTATION_USAGE" };
            format!(
                "#{id}=SHAPE_ASPECT('','',#17,.T.);\n#{}={usage}('','',#{id},#211,{item});\n#{}=SHAPE_ASPECT_RELATIONSHIP('','',#222,#{id});",
                id + 1,
                id + 2
            )
        })
        .collect();
    (format!("#222={kind}('','',#17,.T.);"), members.join("\n"))
}

/// #36561: a tolerance on a group with one feature is on that feature's face, through as many
/// groups as the file has, and however the usage names it.
#[test]
fn a_tolerance_on_a_group_is_followed_to_its_members_face() {
    let sample = edited(&[]);
    let on = |kind: &str, item: &str| {
        let (feature, members) = group(kind, &[item]);
        edited(&[(FEATURE, &feature), (USAGE, &members)])
    };
    for kind in ["COMPOSITE_SHAPE_ASPECT", "COMPOSITE_GROUP_SHAPE_ASPECT", "CONTINUOUS_SHAPE_ASPECT"] {
        assert_eq!(on(kind, "#208"), sample, "{kind}");
    }
    let (feature, member) = group("COMPOSITE_GROUP_SHAPE_ASPECT", &["#208"]);
    let nested = member
        .replace(
            "#300=SHAPE_ASPECT(",
            "#310=COMPOSITE_SHAPE_ASPECT('','',#17,.T.);\n#311=SHAPE_ASPECT_RELATIONSHIP('','',#310,#300);\n#300=SHAPE_ASPECT(",
        )
        .replace("#222,#300", "#222,#310");
    assert_eq!(edited(&[(FEATURE, &feature), (USAGE, &nested)]), sample, "a group in a group");

    for item in ["#208", "SET_REPRESENTATION_ITEM((#208))", "SET_REPRESENTATION_ITEM(#208)", "LIST_REPRESENTATION_ITEM((#208))"] {
        let usage = format!("#223=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#222,#211,{item});");
        assert_eq!(edited(&[(USAGE, &usage)]), sample, "{item}");
    }
    // As one record of several, beside a callout's link to the same feature, which names no face.
    let combined = "#223=(GEOMETRIC_ITEM_SPECIFIC_USAGE()ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#222,#211,#208));\n#300=(DRAUGHTING_MODEL_ITEM_ASSOCIATION()ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#222,#301,#302));";
    assert_eq!(edited(&[(USAGE, combined)]), sample);
}

/// #36561: a tolerance or a datum on several faces is listed with their number, never put on the
/// first of them, whichever way the file names them.
#[test]
fn a_tolerance_or_a_datum_on_several_faces_is_listed_with_their_number() {
    let several = |n: usize, of: &str| format!("it is on {n} {of}, and SolidCraft can't keep more than one yet");
    let around = |n: &str| format!("it is all around {n}, which SolidCraft can't keep yet");
    let set = "SET_REPRESENTATION_ITEM((#201,#165))";
    let cases = [
        ("COMPOSITE_SHAPE_ASPECT", vec!["#208", "#201"], several(2, "faces")),
        ("COMPOSITE_GROUP_SHAPE_ASPECT", vec!["#208", set, "#98"], several(4, "faces")),
        ("ALL_AROUND_SHAPE_ASPECT", vec!["#201", "#165", "#187"], around("3 faces")),
        ("ALL_AROUND_SHAPE_ASPECT", vec!["#98"], around("1 face")),
        ("COMPOSITE_SHAPE_ASPECT", vec!["#137", "#94"], several(2, "edges")),
        ("COMPOSITE_SHAPE_ASPECT", vec!["#208", "#137"], several(2, "items")),
    ];
    for (kind, on, why) in cases {
        let (feature, members) = group(kind, &on);
        let read = edited(&[(FEATURE, &feature), (USAGE, &members)]);
        assert_eq!(tolerance_names(&read), ["F2", "F3", "F4"], "{kind} {on:?}");
        assert_eq!(read.not_read, [format!("tolerance `F1` (#225): {why}")], "{kind} {on:?}");
    }
    // One feature of two faces, in one usage or in two.
    let one = edited(&[(USAGE, "#223=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#222,#211,SET_REPRESENTATION_ITEM((#208,#201)));")]);
    let two = edited(&[(USAGE, &format!("{USAGE}\n#300=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#222,#211,#201);"))]);
    for read in [one, two] {
        assert_eq!(read.not_read, [format!("tolerance `F1` (#225): {}", several(2, "faces"))]);
    }
    let usage = "#215=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#214,#211,#208);";
    let datum = edited(&[(usage, "#215=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#214,#211,SET_REPRESENTATION_ITEM((#208,#142)));")]);
    assert_eq!(datum.pmi.datums.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(), ["B"]);
    assert_eq!(datum.not_read, [format!("datum A: {}", several(2, "faces"))]);
}

/// All around a face means more than the face, however deep in a group the file says it: the
/// tolerance or the datum is listed, not read without it (Codex and CodeRabbit on #39072).
#[test]
fn all_around_inside_a_group_is_not_lost() {
    let why = "it is on 1 face with an all around condition, which SolidCraft can't keep yet";
    let member = "#300=SHAPE_ASPECT('','',#17,.T.);\n#301=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#300,#211,#208);\n#302=ALL_AROUND_SHAPE_ASPECT('','',#17,.T.);\n#303=SHAPE_ASPECT_RELATIONSHIP('','',#302,#300);\n";
    let (feature, _) = group("COMPOSITE_SHAPE_ASPECT", &["#208"]);
    let tolerance = edited(&[(FEATURE, &feature), (USAGE, &format!("{member}#304=SHAPE_ASPECT_RELATIONSHIP('','',#222,#302);"))]);
    assert_eq!(tolerance_names(&tolerance), ["F2", "F3", "F4"]);
    assert_eq!(tolerance.not_read, [format!("tolerance `F1` (#225): {why}")]);

    let usage = "#215=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#214,#211,#208);";
    let datum = edited(&[(usage, &format!("{member}#304=SHAPE_ASPECT_RELATIONSHIP('','',#214,#302);"))]);
    assert_eq!(datum.pmi.datums.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(), ["B"]);
    assert_eq!(datum.not_read, [format!("datum A: {why}")]);
}

/// #36561: a datum feature's face can be its own, a member's or a group's (CAx-IF PMI practice
/// 4.1, 6.5.2), and its letter comes from its datum whichever of the two names the other.
#[test]
fn a_datum_reads_through_its_members_and_from_both_ends_of_its_link() {
    let sample = edited(&[]);
    let usage = "#215=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#214,#211,#208);";
    let member = "#300=SHAPE_ASPECT('','',#17,.T.);\n#301=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#300,#211,#208);\n";
    let direct = format!("{member}#302=SHAPE_ASPECT_RELATIONSHIP('','datum feature',#214,#300);");
    let grouped = format!(
        "{member}#302=COMPOSITE_GROUP_SHAPE_ASPECT('','multiple elements',#17,.T.);\n#303=SHAPE_ASPECT_RELATIONSHIP('','',#302,#300);\n#304=SHAPE_ASPECT_RELATIONSHIP('','',#214,#302);"
    );
    for records in [direct, grouped] {
        assert_eq!(edited(&[(usage, &records)]), sample, "{records}");
    }
    // The feature's own name is another letter: only its datum gives the right one.
    let (feature, renamed) = ("#214=DATUM_FEATURE('A','',#17,.T.);", "#214=DATUM_FEATURE('X','',#17,.T.);");
    let (link, turned) = ("#217=SHAPE_ASPECT_RELATIONSHIP('','',#214,#216);", "#217=SHAPE_ASPECT_RELATIONSHIP('','',#216,#214);");
    assert_eq!(edited(&[(feature, renamed)]), sample);
    assert_eq!(edited(&[(feature, renamed), (link, turned)]), sample);
}

/// #36561: a member named twice is one feature, as is a face two members share.
#[test]
fn a_member_or_a_face_named_twice_counts_once() {
    let sample = edited(&[]);
    let (feature, member) = group("COMPOSITE_GROUP_SHAPE_ASPECT", &["#208"]);
    let twice = format!("{member}\n#310=SHAPE_ASPECT_RELATIONSHIP('','',#222,#300);");
    assert_eq!(edited(&[(FEATURE, &feature), (USAGE, &twice)]), sample, "the member twice");
    let (feature, members) = group("COMPOSITE_GROUP_SHAPE_ASPECT", &["#208", "SET_REPRESENTATION_ITEM((#208,#208))"]);
    assert_eq!(edited(&[(FEATURE, &feature), (USAGE, &members)]), sample, "the face three times");
}

/// #36561: a group with no members, or a member with no face, is listed: the rest of the group
/// alone would be less than the file asks for.
#[test]
fn an_empty_group_or_member_is_listed() {
    let empty = edited(&[(FEATURE, "#222=COMPOSITE_GROUP_SHAPE_ASPECT('','multiple elements',#17,.T.);"), (USAGE, "")]);
    assert_eq!(empty.not_read, ["tolerance `F1` (#225): #222 is a group with no members"]);
    let (feature, members) = group("COMPOSITE_SHAPE_ASPECT", &["#208"]);
    let more =
        |record: &str| edited(&[(FEATURE, &feature), (USAGE, &format!("{members}\n#311=SHAPE_ASPECT_RELATIONSHIP('','',#222,#310);\n{record}"))]);
    assert_eq!(more("#310=SHAPE_ASPECT('','',#17,.T.);").not_read, ["tolerance `F1` (#225): #310 names no face, edge or vertex"]);
    assert_eq!(more("").not_read, ["tolerance `F1` (#225): #310 names no face, edge or vertex"], "a member the file does not have");
    let set = edited(&[(USAGE, "#223=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#222,#211,SET_REPRESENTATION_ITEM((#208,$)));")]);
    assert_eq!(set.not_read, ["tolerance `F1` (#225): #0 is a missing entity (not a face, edge or vertex)"]);
    let between = edited(&[(FEATURE, "#222=BETWEEN_SHAPE_ASPECT('','',#17,.T.);")]);
    assert_eq!(between.not_read, ["tolerance `F1` (#225): #222 runs between two ends, which are not read yet"]);
}

/// #36561: a group that comes back to itself, and one too large or too deep to follow, end in a
/// line.
#[test]
fn a_group_in_a_circle_or_too_large_is_listed() {
    let group = |id: usize, member: usize| {
        format!("#{id}=COMPOSITE_SHAPE_ASPECT('','',#17,.T.);\n#{}=SHAPE_ASPECT_RELATIONSHIP('','',#{id},#{member});\n", id + 1)
    };
    let feature = "#222=COMPOSITE_SHAPE_ASPECT('','',#17,.T.);";
    let link = |to: usize| format!("{USAGE}\n#299=SHAPE_ASPECT_RELATIONSHIP('','',#222,#{to});\n");
    let itself = edited(&[(FEATURE, feature), (USAGE, &link(222))]);
    let circle = edited(&[(FEATURE, feature), (USAGE, &(link(300) + &group(300, 302) + &group(302, 222)))]);
    for read in [itself, circle] {
        assert_eq!(read.not_read, ["tolerance `F1` (#225): #222 is a group that is a member of itself"]);
    }
    let deep: String = (0..40).map(|i| group(300 + 2 * i, 302 + 2 * i)).collect();
    let members: String = (1000..6000)
        .map(|i| format!("#{i}=SHAPE_ASPECT('','',#17,.T.);\n#{}=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#{i},#211,#208);\n#{}=SHAPE_ASPECT_RELATIONSHIP('','',#222,#{i});\n", i + 10_000, i + 20_000))
        .collect();
    for records in [link(300) + &deep, format!("{USAGE}\n{members}")] {
        let read = edited(&[(FEATURE, feature), (USAGE, &records)]);
        let [line] = read.not_read.as_slice() else { panic!("one line: {:?}", read.not_read) };
        assert!(line.starts_with("tolerance `F1` (#225): #") && line.ends_with(" has too many members or levels to follow"), "{line}");
    }
}

/// #36561: a large group is followed once however many tolerances are on it, and a file whose
/// groups all share it is followed so far and no further: every tolerance is read or listed.
#[test]
fn many_tolerances_on_large_groups_are_each_read_or_listed() {
    let member = |i: usize| {
        let (usage, link) = (i + 10_000, i + 20_000);
        format!(
            "#{i}=SHAPE_ASPECT('','',#17,.T.);\n#{usage}=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#{i},#211,#208);\n#{link}=SHAPE_ASPECT_RELATIONSHIP('','',#222,#{i});\n"
        )
    };
    let shared = |i: usize| format!("#{i}=FLATNESS_TOLERANCE('shared','',#224,#222);\n");
    let own = |i: usize| {
        let (link, tolerance) = (i + 10_000, i + 20_000);
        format!(
            "#{i}=COMPOSITE_SHAPE_ASPECT('','',#17,.T.);\n#{link}=SHAPE_ASPECT_RELATIONSHIP('','',#{i},#222);\n#{tolerance}=FLATNESS_TOLERANCE('own','',#224,#{i});\n"
        )
    };
    let records: String = (1000..5000).map(member).chain((40_000..43_000).map(shared)).chain((50_000..50_600).map(own)).collect();
    let read = edited(&[(FEATURE, "#222=COMPOSITE_SHAPE_ASPECT('','',#17,.T.);"), (USAGE, &records)]);
    let named = |name: &str| tolerance_names(&read).iter().filter(|n| **n == name).count();
    assert_eq!(named("shared"), 3000);
    let (own, listed) = (named("own"), read.not_read.iter().filter(|l| l.starts_with("tolerance `own` (#")).count());
    assert!(own > 0 && listed > 0 && own + listed == 600, "{own} read, {listed} listed");
}

/// #36561: a size on a pattern keeps each feature with all its faces (a bore of two halves is
/// one), and a size with a datum on several faces lists that datum.
#[test]
fn a_size_on_a_group_keeps_its_features_apart() {
    let value = "#320=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#321,#322);\n#322=SHAPE_DIMENSION_REPRESENTATION('',(#323),#211);\n#323=(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE(6.),#5)REPRESENTATION_ITEM('nominal value'));";
    let size = "#321=DIMENSIONAL_SIZE(#222,'diameter');";
    let on = |kind: &str, items: &[&str], more: &str| {
        let (feature, members) = group(kind, items);
        edited(&[(FEATURE, &feature), (USAGE, &format!("{members}\n{value}\n{size}\n{more}"))])
    };
    let faces = |read: &ReadPmi| match &read.pmi.dimensions[0].measured {
        PmiMeasured::PatternSize { features, .. } => features.iter().map(Vec::len).collect::<Vec<_>>(),
        PmiMeasured::Size { items, .. } => vec![items.len()],
        other => panic!("a size: {other:?}"),
    };
    let halves = ["SET_REPRESENTATION_ITEM((#208,#201))", "SET_REPRESENTATION_ITEM((#165,#187))"];
    assert_eq!(faces(&on("COMPOSITE_GROUP_SHAPE_ASPECT", &halves, "")), [2, 2]);
    assert_eq!(faces(&on("COMPOSITE_GROUP_SHAPE_ASPECT", &halves, "#330=SHAPE_ASPECT_RELATIONSHIP('','',#222,#300);")), [2, 2], "the first twice");
    assert_eq!(faces(&on("COMPOSITE_SHAPE_ASPECT", &["#208", "#201"], "")), [2]);
    let distance = on("COMPOSITE_GROUP_SHAPE_ASPECT", &halves, "#331=DIMENSIONAL_LOCATION('linear distance','',#222,#226);");
    assert!(
        distance.not_read.iter().any(|l| l == "dimension #331: a location of several features at once is not read yet"),
        "{:?}",
        distance.not_read
    );

    let records = format!(
        "{}\n#330=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#321,#211,SET_REPRESENTATION_ITEM((#98,#187)));\n#331=DATUM('','',#17,.F.,'C');\n#332=SHAPE_ASPECT_RELATIONSHIP('','',#321,#331);\n#321=DIMENSIONAL_SIZE_WITH_DATUM_FEATURE('','',#17,.T.,#321,'diameter');\n{END}",
        value
    );
    let sized = edited(&[(END, &records)]);
    assert_eq!((faces(&sized), &sized.pmi.dimensions[0].datum), (vec![2], &None));
    assert_eq!(sized.not_read, ["datum C: it is on 2 faces, and SolidCraft can't keep more than one yet"]);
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
        "COMPOSITE_SHAPE_ASPECT",
        "COMPOSITE_GROUP_SHAPE_ASPECT",
        "ALL_AROUND_SHAPE_ASPECT",
        "GEOMETRIC_ITEM_SPECIFIC_USAGE",
        "ITEM_IDENTIFIED_REPRESENTATION_USAGE",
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

/// A table's own list, not the order of its definitions or their numbers, orders its rows.
#[test]
fn step_table_sources_follow_reordered_and_missing_rows_without_rebinding() {
    let source = "#21=DESCRIPTIVE_REPRESENTATION_ITEM('','Deburr');
#22=DESCRIPTIVE_REPRESENTATION_ITEM('','Inspect');
#31=ROW_REPRESENTATION_ITEM('',(#21));
#32=(COMPOUND_REPRESENTATION_ITEM((#22))REPRESENTATION_ITEM('')ROW_REPRESENTATION_ITEM());
#33=TBRPIT('Instructions',LIST_REPRESENTATION_ITEM((#31,#32)));
#34=REPRESENTATION_ITEM_RELATIONSHIP('use','',#32,#21);";
    let read = |s: &str| step_read_pmi(&format!("ISO-10303-21;DATA;{s}ENDSEC;END-ISO-10303-21;"), &[]).unwrap().table_sources;
    let original = read(source);
    let backwards = source.lines().rev().collect::<Vec<_>>().join("\n");
    assert_eq!(original, read(&backwards));
    let moved = read(&source.replace("#31,#32", "#32,#31"));
    let table = moved.iter().find(|r| r.id == 33).unwrap();
    assert_eq!(table.links.iter().map(|l| l.target).collect::<Vec<_>>(), [Some(32), Some(31)]);
    assert_eq!(moved.iter().find(|r| r.id == 32).unwrap().referenced_by, [33, 34]);
    let missing = read(&source.replace("#32=(", "#35=("));
    let slot = &missing.iter().find(|r| r.id == 33).unwrap().links[1];
    assert_eq!((slot.target, slot.problem), (Some(32), Some("missing_record")));
    assert!(!missing.iter().any(|r| r.id == 35));
    assert_eq!(missing.iter().find(|r| r.id == 34).unwrap().links[0].problem, Some("missing_record"));
    assert!(read("#310=ANNOTATION_OCCURRENCE('10 mm +/-0.1',(),$);").is_empty());
    assert!(edited(&[]).table_sources.is_empty());
}

#[test]
fn step_table_sources_report_bad_links_and_units_and_limit_shared_lists() {
    let read = |data: &str| step_read_pmi(&format!("ISO-10303-21;DATA;{data}ENDSEC;END-ISO-10303-21;"), &[]).unwrap();
    let result = read(
        "
#1=TABLE_REPRESENTATION_ITEM('A',LIST_REPRESENTATION_ITEM((#1,#2,#3,#4,$,#5)));
#2=ROW_VALUE('',());
#3=ROW_REPRESENTATION_ITEM('',(#7));
#3=ROW_REPRESENTATION_ITEM('',(#8));
#5=ROW_REPRESENTATION_ITEM('',(#6,#7,#8,#9,#15,#16,#18));
#6=MEASURE_REPRESENTATION_ITEM('upper limit',LENGTH_MEASURE(1.),#10);
#7=MEASURE_REPRESENTATION_ITEM('lower limit',LENGTH_MEASURE(1.E400),#11);
#8=MEASURE_REPRESENTATION_ITEM('lower limit',LENGTH_MEASURE(2.),#12);
#9=MEASURE_REPRESENTATION_ITEM('lower limit',LENGTH_MEASURE(0.01),#11);
#10=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#11=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));
#13=(CONVERSION_BASED_UNIT('inch',#14)LENGTH_UNIT()NAMED_UNIT(*));
#14=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.0254),#11);
#15=MEASURE_REPRESENTATION_ITEM('lower limit',LENGTH_MEASURE(1.),#13);
#16=MEASURE_REPRESENTATION_ITEM('upper limit',LENGTH_MEASURE(2.),#17);
#17=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.)SI_UNIT($,.METRE.));
#18=MEASURE_REPRESENTATION_ITEM('upper limit',LENGTH_MEASURE(3.),#19);
#19=(CONVERSION_BASED_UNIT('inch',#5)LENGTH_UNIT()NAMED_UNIT(*));",
    );
    let at = |id| result.table_sources.iter().find(|r| r.id == id).unwrap();
    assert!(at(1).referenced_by.is_empty());
    assert_eq!(
        at(1).links.iter().map(|l| l.problem).collect::<Vec<_>>(),
        [Some("self_reference"), Some("unexpected_kind"), Some("duplicate_id"), Some("missing_record"), Some("missing_reference"), None,]
    );
    assert_eq!(at(6).problem, Some("unsupported_unit"));
    assert_eq!(at(7).problem, Some("invalid_measure"));
    assert_eq!(at(8).links[0].problem, Some("missing_record"));
    for id in 6..=8 {
        assert!(at(id).measure.is_none());
    }
    let m = at(9).measure.as_ref().unwrap();
    assert_eq!((m.value, m.unit.as_str()), (0.01, "METRE"));
    let inch = at(15).measure.as_ref().unwrap();
    assert_eq!((inch.value, inch.unit.as_str(), inch.unit_id), (1., "inch", 13));
    assert_eq!(at(15).links[1].target, Some(14));
    assert_eq!(at(16).problem, Some("ambiguous_unit"));
    assert_eq!(at(18).problem, Some("invalid_conversion"));
    assert!(at(16).measure.is_none() && at(18).measure.is_none());
    let many = "#2,  ".repeat(16_384);
    let limited = read(&format!("#1=TABLE_REPRESENTATION_ITEM('A',LIST_REPRESENTATION_ITEM(({many}#2)));#2=ROW_REPRESENTATION_ITEM('',(#3));"));
    assert!(limited.table_sources.is_empty());
    assert!(limited.not_read.iter().any(|s| s.contains("table sources exceed")));
}

#[test]
fn step_table_sources_keep_set_members_and_ordered_uses_distinct() {
    let source = "ISO-10303-21;DATA;
#1=TABLE_REPRESENTATION_ITEM('Notes',SET_REPRESENTATION_ITEM((#2,#3)));
#2=ROW_REPRESENTATION_ITEM('',(#4));
#3=ROW_REPRESENTATION_ITEM('',(#5));
#4=DESCRIPTIVE_REPRESENTATION_ITEM('','Inspect');
#5=DESCRIPTIVE_REPRESENTATION_ITEM('','Deburr');
#6=ITEM_IDENTIFIED_REPRESENTATION_USAGE('front','',#7,#8,LIST_REPRESENTATION_ITEM((#3,#2)));
#7=PROPERTY_DEFINITION('notes','',#9);
#8=REPRESENTATION('front',(#2,#3),#10);
#11=TABLE_REPRESENTATION_ITEM('Repeated',SET_REPRESENTATION_ITEM((#2,#2)));
#12=(COMPOUND_REPRESENTATION_ITEM((#2))REPRESENTATION_ITEM('')ROW_REPRESENTATION_ITEM()TABLE_REPRESENTATION_ITEM());
#13=TABLE_REPRESENTATION_ITEM('Cycle',LIST_REPRESENTATION_ITEM((#14)));
#14=ROW_REPRESENTATION_ITEM('',(#13));
ENDSEC;END-ISO-10303-21;";
    let read = step_read_pmi(source, &[]).unwrap();
    let at = |id| read.table_sources.iter().find(|r| r.id == id).unwrap();
    assert_eq!(at(1).ordered, Some(false));
    assert_eq!(at(6).ordered, Some(true));
    assert_eq!(at(6).links.iter().filter(|l| l.role == "identified_item").map(|l| l.target).collect::<Vec<_>>(), [Some(3), Some(2)]);
    assert_eq!(at(2).referenced_by, [1, 6, 11]);
    assert_eq!(at(11).problem, Some("repeated_set_member"));
    assert_eq!(at(12).problem, Some("ambiguous_kind"));
    assert!(at(12).links.is_empty());
    assert_eq!(at(13).referenced_by, [14]);
    assert_eq!(at(14).referenced_by, [13]);
}

#[test]
fn step_table_sources_follow_relationships_to_the_containing_representation() {
    let data = "#1=REPRESENTATION_RELATIONSHIP('before','',#2,#10);
#2=REPRESENTATION('other',(#13),#20);
#10=REPRESENTATION('instructions',(#11),#20);
#11=TABLE_REPRESENTATION_ITEM('',LIST_REPRESENTATION_ITEM((#12)));
#12=ROW_REPRESENTATION_ITEM('',(#13));
#13=DESCRIPTIVE_REPRESENTATION_ITEM('','Inspect');
#20=REPRESENTATION_CONTEXT('','');
#21=REPRESENTATION_RELATIONSHIP('after','',#10,#2);";
    let read = |s: &str| step_read_pmi(&format!("ISO-10303-21;DATA;{s}ENDSEC;END-ISO-10303-21;"), &[]).unwrap().table_sources;
    let records = read(data);
    assert_eq!(records, read(&data.lines().rev().collect::<Vec<_>>().join("\n")));
    let at = |id| records.iter().find(|r| r.id == id).unwrap();
    assert_eq!(at(10).referenced_by, [1, 21]);
    for (id, role) in [(1, "related"), (21, "relating")] {
        let link = at(id).links.iter().find(|l| l.role == role).unwrap();
        assert_eq!((link.target, link.problem), (Some(10), None));
    }
    assert!(!records.iter().any(|r| r.id == 2));
}

#[test]
fn step_table_sources_check_dimension_subtypes_on_both_links() {
    let check = |dimension: &str, problem: Option<&str>| {
        let source = format!(
            "ISO-10303-21;DATA;
#1=DEFAULT_TOLERANCE_TABLE('',(#2),#20);
#2=DEFAULT_TOLERANCE_TABLE_CELL('A',SET_REPRESENTATION_ITEM((#8)));
#3=PLUS_MINUS_TOLERANCE(#4,#5);
#4=LIMITS_AND_FITS('H','7','','');
#5={dimension};
#6=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#5,#7);
#7=SHAPE_DIMENSION_REPRESENTATION('',(#8),#20);
#8=DESCRIPTIVE_REPRESENTATION_ITEM('','A');
#20=REPRESENTATION_CONTEXT('','');
ENDSEC;END-ISO-10303-21;"
        );
        let records = step_read_pmi(&source, &[]).unwrap().table_sources;
        for id in [3, 6] {
            let record = records.iter().find(|r| r.id == id).unwrap();
            let link = record.links.iter().find(|l| l.role == "dimension").unwrap();
            assert_eq!((link.target, link.problem), (Some(5), problem), "{dimension}");
        }
        assert!(!records.iter().any(|r| r.id == 5));
    };
    for dimension in [
        "ANGULAR_SIZE(#11,'angle',.SMALL.)",
        "DIRECTED_DIMENSIONAL_LOCATION('offset','',#11,#12)",
        "DIMENSIONAL_SIZE_WITH_PATH(#11,'length',#13)",
        "DIMENSIONAL_LOCATION_WITH_PATH('distance','',#11,#12,#13)",
        "DIMENSIONAL_LOCATION_WITH_NORMAL_CONSTRAINT('distance','',#11,#12,.UNIFORM_THICKNESS_PLANE_PLANE.)",
        "(ANGULAR_SIZE(.SMALL.)DIMENSIONAL_SIZE(#11,'angle'))",
    ] {
        check(dimension, None);
    }
    check("DESCRIPTIVE_REPRESENTATION_ITEM('','ANGULAR_SIZE')", Some("unexpected_kind"));
}

#[test]
fn step_table_sources_validate_every_unit_in_a_conversion() {
    let read = |factor: &str, base: &str| {
        let source = format!(
            "ISO-10303-21;DATA;
#1=TABLE_REPRESENTATION_ITEM('',LIST_REPRESENTATION_ITEM((#2)));
#2=ROW_REPRESENTATION_ITEM('',(#3));
#3=MEASURE_REPRESENTATION_ITEM('upper limit',LENGTH_MEASURE(2.),#4);
#4=(CONVERSION_BASED_UNIT('foot',#5)LENGTH_UNIT()NAMED_UNIT(*));
#5=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(12.),#6);
#6=(CONVERSION_BASED_UNIT('inch',#7)LENGTH_UNIT()NAMED_UNIT(*));
#7={factor};
#8={base};
ENDSEC;END-ISO-10303-21;"
        );
        step_read_pmi(&source, &[]).unwrap().table_sources.into_iter().find(|r| r.id == 3).unwrap()
    };
    let metre = "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.))";
    let simple = "LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.0254),#8)";
    let complex = "(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(0.0254),#8))";
    let record = read(complex, metre);
    assert_eq!(record, read(simple, metre));
    assert_eq!(record.problem, None);
    let m = record.measure.unwrap();
    assert_eq!((m.value, m.unit.as_str(), m.unit_id), (2., "foot", 4));
    for (factor, base) in [
        (complex, "DESCRIPTIVE_REPRESENTATION_ITEM('','metre')"),
        (simple, "(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))"),
        (simple, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.RADIAN.))"),
        (simple, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.UNKNOWN.,.METRE.))"),
        ("MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(1.),#8)", metre),
        ("PLANE_ANGLE_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#8)", metre),
        ("MEASURE_WITH_UNIT(LENGTH_MEASURE(0.),#8)", metre),
        ("MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#4)", metre),
    ] {
        let bad = read(factor, base);
        assert_eq!(bad.problem, Some("invalid_conversion"), "{factor} over {base}");
        assert!(bad.measure.is_none());
        assert_eq!(bad.links[1].target, Some(5));
    }
}

#[test]
fn step_table_sources_discard_the_whole_list_on_record_or_text_overflow() {
    let records = (1..=4097).map(|id| format!("#{id}=TABLE_REPRESENTATION_ITEM('',());")).collect::<Vec<_>>().join("\n");
    let long = format!("#1=STRUCTURED_TEXT_REPRESENTATION('',(#2),#3);#2=DESCRIPTIVE_REPRESENTATION_ITEM('','{}');", "x".repeat((1 << 20) + 1));
    for data in [records, long] {
        let read = step_read_pmi(&format!("ISO-10303-21;DATA;{data}ENDSEC;END-ISO-10303-21;"), &[]).unwrap();
        assert!(read.table_sources.is_empty());
        assert!(read.not_read.iter().any(|s| s.contains("table sources exceed")));
    }
}

#[test]
fn drawn_pmi_text_keeps_links_on_members_and_does_not_infer_values_from_names() {
    let records = r"#200=DRAUGHTING_CALLOUT('diameter 12',(#201,#202));
#201=(ANNOTATION_CURVE_OCCURRENCE() ANNOTATION_OCCURRENCE() STYLED_ITEM('',(),#203));
#203=GEOMETRIC_CURVE_SET('diameter',());
#204=DIMENSIONAL_SIZE(#205,'diameter');
#205=SHAPE_ASPECT('','',#13,.T.);
#206=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#204,#100,#201);
#207=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#204,#100,#200);
#208=ANNOTATION_CURVE_OCCURRENCE('Flatness.1',(),#203);
";
    let file = |lines: &str| crate::STEP_WASHER.replace("ENDSEC;\nEND-ISO", &format!("{lines}ENDSEC;\nEND-ISO"));
    let readings = step_read_callout_text(&file(records)).unwrap();
    assert_eq!(readings.len(), 2);
    assert_eq!(readings[0].semantic, [204]);
    assert_eq!(readings[0].missing, [202]);
    assert_eq!(readings[0].kinds, ["diameter"]);
    assert!(readings[0].texts.is_empty());
    assert_eq!(readings[1].item, 208);
    assert!(readings[1].semantic.is_empty());
    assert!(readings[1].texts.is_empty());
    let duplicate = file("#200=DRAUGHTING_CALLOUT('a',());\n#200=DRAUGHTING_CALLOUT('b',());\n");
    assert!(step_read_callout_text(&duplicate).is_err());
}

#[test]
fn drawn_pmi_text_bounds_the_work_of_repeated_references() {
    // The text itself fits. Expanding one long literal for every occurrence does not.
    let text = "1".repeat(4096);
    let members = vec!["#201"; 1025].join(",");
    let records = format!(
        "#200=DRAUGHTING_CALLOUT('a',({members}));\n#201=ANNOTATION_TEXT_OCCURRENCE('',(),#202);\n\
         #202=TEXT_LITERAL('','{text}',#17,'',.RIGHT.,$);\n"
    );
    let file = crate::STEP_WASHER.replace("ENDSEC;\nEND-ISO", &format!("{records}ENDSEC;\nEND-ISO"));
    let error = step_read_callout_text(&file).unwrap_err();
    assert!(error.to_string().contains("too much STEP annotation text"), "{error}");
}

#[test]
fn drawn_pmi_keeps_validation_text_and_missing_links_on_their_own_callout() {
    let records = "#200=DRAUGHTING_CALLOUT('A',(#201));
#201=ANNOTATION_CURVE_OCCURRENCE('',(),#202);
#202=GEOMETRIC_CURVE_SET('',());
#203=CHARACTERIZED_ITEM_WITHIN_REPRESENTATION('','',#201,#100);
#204=PROPERTY_DEFINITION('pmi validation property','',#203);
#205=PROPERTY_DEFINITION_REPRESENTATION(#204,#206);
#206=REPRESENTATION('',(#207,#208,#209),#5);
#207=DESCRIPTIVE_REPRESENTATION_ITEM('equivalent unicode string','12');
#208=DESCRIPTIVE_REPRESENTATION_ITEM('count','1');
#210=DRAUGHTING_CALLOUT('B',(#211));
#211=ANNOTATION_CURVE_OCCURRENCE('',(),#202);
#212=CHARACTERIZED_ITEM_WITHIN_REPRESENTATION('','',#210,#100);
#213=PROPERTY_DEFINITION('pmi validation property','',#212);
#214=PROPERTY_DEFINITION_REPRESENTATION(#213,#215);
";
    let file = crate::STEP_WASHER.replace("ENDSEC;\nEND-ISO", &format!("{records}ENDSEC;\nEND-ISO"));
    let readings = step_read_callout_text(&file).unwrap();
    assert_eq!(readings.len(), 2);
    assert_eq!(readings[0].item, 200);
    assert_eq!(readings[0].missing, [209]);
    assert_eq!(readings[0].texts.len(), 1);
    let text = &readings[0].texts[0];
    assert_eq!((text.owner, text.record, text.text.as_str()), (201, 207, "12"));
    assert_eq!(readings[1].item, 210);
    assert_eq!(readings[1].missing, [215]);
    assert!(readings[1].texts.is_empty());
}

#[test]
fn drawn_pmi_reads_names_and_literals_on_simple_and_complex_items() {
    let records = "#200=(DRAUGHTING_CALLOUT((#201)) GEOMETRICAL_TOLERANCE_CALLOUT() REPRESENTATION_ITEM('Bore'));
#201=ANNOTATION_TEXT_OCCURRENCE('Label',(#204),#202);
#202=TEXT_LITERAL('','10',#17,'',.RIGHT.,$);
#203=(ANNOTATION_OCCURRENCE() ANNOTATION_TEXT_OCCURRENCE() DRAUGHTING_ANNOTATION_OCCURRENCE()
      GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('Note') STYLED_ITEM((#204),#202));
#204=PRESENTATION_STYLE_ASSIGNMENT(());
#205=ANNOTATION_TEXT_OCCURRENCE('Free',(#204),#202);
";
    let file = crate::STEP_WASHER.replace("ENDSEC;\nEND-ISO", &format!("{records}ENDSEC;\nEND-ISO"));
    let readings = step_read_callout_text(&file).unwrap();
    assert_eq!(readings.len(), 3);
    for (row, (item, name, owner)) in readings.iter().zip([(200, "Bore", 201), (203, "Note", 203), (205, "Free", 205)]) {
        assert_eq!((row.item, row.name.as_str()), (item, name));
        assert_eq!(row.occurrences, [owner]);
        assert!(row.missing.is_empty());
        assert_eq!(row.texts.len(), 1);
        let text = &row.texts[0];
        assert_eq!((text.owner, text.record, text.text.as_str(), text.placement), (owner, 202, "10", Some(17)));
    }
}
