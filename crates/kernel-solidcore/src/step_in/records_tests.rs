//! Imports kept as records build the bodies a STEP import builds: the step-conformance parts
//! (cones, cylinders, a dome, a NURBS torus ring, a washer, a sheet) read by the STEP reader into
//! records, then made into bodies from those records alone. Records from a file are hostile: a
//! broken one fails its import with the reason, never a panic.

use super::super::{IDENTITY, StepMetadata, StepNode, step_import};
use super::{ImportRecords, RecordBody, RecordMesh, SharedRecords, records_digest, records_import, records_noted, records_text};
use crate::measure;
use solidcore_record::brep::{self, Brep};

/// The records the STEP reader assembles from `text`, kept as an import.
fn kept(text: &str) -> ImportRecords {
    let ex = solidcore_step::p21::parse(text).unwrap();
    let read = solidcore_step::topology::read_solids_with(&ex, &solidcraft_smlib::pcurves::SmlibImportTrims);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    let bodies: Vec<RecordBody> = read
        .solids
        .into_iter()
        .map(|s| RecordBody {
            name: s.name,
            path: Vec::new(),
            instance: None,
            color: None,
            paint: None,
            hidden: false,
            placement: None,
            brep: Some(s.brep),
            face_origin: s.face_origin,
            sheet: s.sheet,
            copy_of: None,
            mesh: None,
            unchecked_faces: Vec::new(),
            own_form: None,
        })
        .collect();
    let tree = vec![StepNode {
        name: "part".into(),
        occurrence: None,
        transform: IDENTITY,
        metadata: StepMetadata::default(),
        bodies: (0..bodies.len()).collect(),
        items: Vec::new(),
        left_out: Vec::new(),
        children: Vec::new(),
    }];
    ImportRecords::new(bodies, tree, Vec::new(), String::new())
}

#[test]
fn records_build_the_bodies_the_step_text_builds() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    for part in ["cone_point", "cylinder_seam", "dome", "dome_nurbs", "torus_ring_nurbs", "washer", "grooved_shaft", "sheet_disc"] {
        let text = std::fs::read_to_string(dir.join(format!("{part}.step"))).unwrap();
        let from_step = step_import(&text).unwrap();
        // Only parts the reader reads whole compare: the records are what it assembled.
        if from_step.bodies.iter().any(|b| b.refused.is_some()) {
            continue;
        }
        let from_records = records_import(&kept(&text)).unwrap_or_else(|e| panic!("{part}: {e}"));
        assert_eq!(from_records.bodies.len(), from_step.bodies.len(), "{part}");
        for (r, s) in from_records.bodies.iter().zip(&from_step.bodies) {
            let (mr, ms) = (measure(&r.body).unwrap(), measure(&s.body).unwrap());
            assert_eq!((mr.faces, r.closed, &r.face_origin, r.file_faces), (ms.faces, s.closed, &s.face_origin, s.file_faces), "{part}");
            assert!((mr.volume - ms.volume).abs() <= 1e-9 * ms.volume.abs().max(1.0), "{part}: {} vs {}", mr.volume, ms.volume);
        }
    }
}

#[test]
fn a_record_placed_moves_its_body() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let text = std::fs::read_to_string(dir.join("washer.step")).unwrap();
    let mut records = kept(&text);
    let at = records_import(&records).unwrap();
    // Column-major: the last column is the move.
    records.bodies[0].placement = Some([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 0.0, 0.0, 1.0]]);
    let moved = records_import(&records).unwrap();
    let (a, b) = (measure(&at.bodies[0].body).unwrap(), measure(&moved.bodies[0].body).unwrap());
    assert!((b.centroid.x - a.centroid.x - 5.0).abs() < 1e-9 && (b.volume - a.volume).abs() < 1e-9, "{a:?} {b:?}");
}

/// A stored tree's left-out solids are kept at their places among the node's solids, and a body
/// left out now takes the place it had between them: with a solid left out first (item 42), the
/// broken record after it is at place 1 and the good one, at place 2, comes in.
#[test]
fn a_stored_trees_left_out_solids_are_kept_where_they_are() {
    use super::super::LeftOut;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let mut r = kept(&std::fs::read_to_string(dir.join("cone_point.step")).unwrap());
    let mut broken = r.bodies[0].clone();
    broken.face_origin.pop();
    r.bodies.insert(0, broken);
    r.tree[0].bodies = vec![0, 1];
    r.tree[0].left_out = vec![LeftOut { at: 0, item: 42 }];
    let imp = records_import(&r).unwrap();
    assert_eq!(imp.bodies.len(), 1);
    assert_eq!(imp.tree[0].bodies, vec![0]);
    assert_eq!(imp.tree[0].left_out, vec![LeftOut { at: 0, item: 42 }, LeftOut { at: 1, item: 0 }]);
}

#[test]
fn a_broken_record_is_left_out_with_the_reason_and_the_others_still_come_in() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let good = kept(&std::fs::read_to_string(dir.join("cone_point.step")).unwrap());
    let with_broken = |break_it: &dyn Fn(&mut RecordBody)| {
        let mut r = good.clone();
        let mut broken = r.bodies[0].clone();
        break_it(&mut broken);
        r.bodies.insert(0, broken);
        r.tree[0].bodies = vec![0, 1];
        let imp = records_import(&r).unwrap();
        // The good body comes in, and the tree names it where it now is.
        assert_eq!(imp.bodies.len(), 1);
        assert_eq!(imp.tree[0].bodies, vec![0]);
        imp.warnings.join("; ")
    };
    assert!(
        with_broken(&|b| {
            b.face_origin.pop();
        })
        .contains("face origins")
    );
    assert!(with_broken(&|b| b.brep.as_mut().unwrap().edges[0].vertices[0] = 999).contains("invalid"));
    assert!(with_broken(&|b| b.placement = Some([[f64::NAN; 4]; 4])).contains("not finite"));
    // A face origin that cannot be numbered from 1 (hostile: the file's own faces never reach it).
    assert!(with_broken(&|b| b.face_origin[0] = u64::MAX).contains("face origin out of range"));
    // A product naming a body the import does not have refuses the whole import.
    let mut r = good;
    r.tree[0].bodies.push(7);
    assert!(records_import(&r).unwrap_err().to_string().contains("names a body"));
    // A tree of more products than an assembly the STEP reader reads, however shallow, refuses
    // it too; one of as many as it reads still imports.
    r.tree[0].bodies.pop();
    let leaf = StepNode { bodies: Vec::new(), children: Vec::new(), ..r.tree[0].clone() };
    r.tree.resize(super::super::MAX_VISITS, leaf);
    assert!(records_import(&r).is_ok());
    r.tree.push(r.tree[1].clone());
    assert!(records_import(&r).unwrap_err().to_string().contains("more than"));
}

/// A record body's colour is its body's, and each face is known by its record body and its face
/// in the file, as a STEP import's faces are known by their entities (from 1).
#[test]
fn a_record_body_has_its_colour_and_face_sources() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let mut r = kept(&std::fs::read_to_string(dir.join("cylinder_seam.step")).unwrap());
    r.bodies[0].color = Some([0.2, 0.6, 0.8]);
    let imp = records_import(&r).unwrap();
    let body = &imp.bodies[0].body;
    assert_eq!(body.color(), Some([0.2, 0.6, 0.8]));
    let sources = body.face_sources().expect("face sources");
    assert_eq!(sources.len(), body.face_count());
    for (s, origin) in sources.iter().zip(&imp.bodies[0].face_origin) {
        assert!(matches!(s, Some(crate::FaceSource::Imported { item: 1, face, .. }) if *face == origin + 1), "{s:?}");
    }
}

/// A square sheet: one planar face in an open shell of a surface model.
const SQUARE_SHEET: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','hand','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n\
#1=CARTESIAN_POINT('',(0.,0.,0.));#2=CARTESIAN_POINT('',(10.,0.,0.));#3=CARTESIAN_POINT('',(10.,10.,0.));#4=CARTESIAN_POINT('',(0.,10.,0.));\n\
#5=VERTEX_POINT('',#1);#6=VERTEX_POINT('',#2);#7=VERTEX_POINT('',#3);#8=VERTEX_POINT('',#4);\n\
#9=DIRECTION('',(1.,0.,0.));#10=DIRECTION('',(0.,1.,0.));#11=DIRECTION('',(-1.,0.,0.));#12=DIRECTION('',(0.,-1.,0.));\n\
#13=VECTOR('',#9,1.);#14=VECTOR('',#10,1.);#15=VECTOR('',#11,1.);#16=VECTOR('',#12,1.);\n\
#17=LINE('',#1,#13);#18=LINE('',#2,#14);#19=LINE('',#3,#15);#20=LINE('',#4,#16);\n\
#21=EDGE_CURVE('',#5,#6,#17,.T.);#22=EDGE_CURVE('',#6,#7,#18,.T.);#23=EDGE_CURVE('',#7,#8,#19,.T.);#24=EDGE_CURVE('',#8,#5,#20,.T.);\n\
#25=ORIENTED_EDGE('',*,*,#21,.T.);#26=ORIENTED_EDGE('',*,*,#22,.T.);#27=ORIENTED_EDGE('',*,*,#23,.T.);#28=ORIENTED_EDGE('',*,*,#24,.T.);\n\
#29=EDGE_LOOP('',(#25,#26,#27,#28));#30=FACE_OUTER_BOUND('',#29,.T.);\n\
#31=DIRECTION('',(0.,0.,1.));#32=AXIS2_PLACEMENT_3D('',#1,#31,#9);#33=PLANE('',#32);\n\
#34=ADVANCED_FACE('',(#30),#33,.T.);#35=OPEN_SHELL('',(#34));#36=SHELL_BASED_SURFACE_MODEL('Sheet',(#35));\n\
#37=SHAPE_REPRESENTATION('',(#36),$);\nENDSEC;\nEND-ISO-10303-21;\n";

/// A record whose shells bound no region is an open body, whatever its `sheet` flag says.
#[test]
fn an_open_record_marked_closed_is_still_open() {
    let mut r = kept(SQUARE_SHEET);
    assert!(r.bodies[0].sheet && r.bodies[0].brep.as_ref().unwrap().regions.len() == 1, "the reader reads the square as a sheet");
    r.bodies[0].sheet = false;
    let imp = records_import(&r).unwrap();
    assert!(!imp.bodies[0].closed);
    assert_eq!(imp.report.solids, 0);
}

/// The washer's record with a loose square beside it, in one body: a closed region and an open
/// shell, as a reader leaves a solid whose other faces it could not read.
fn washer_and_loose_square() -> ImportRecords {
    use solidcore_record::brep::{Loop, Shell};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let mut r = kept(&std::fs::read_to_string(dir.join("washer.step")).unwrap());
    // Clear of the washer: 500 mm above where the sheet is written.
    let far = ["0.,0.", "10.,0.", "10.,10.", "0.,10."].iter().fold(SQUARE_SHEET.to_string(), |text, at| {
        text.replace(&format!("CARTESIAN_POINT('',({at},0.))"), &format!("CARTESIAN_POINT('',({at},500.))"))
    });
    let mut square = kept(&far).bodies.remove(0).brep.unwrap();
    let all = r.bodies[0].brep.as_mut().unwrap();
    let [s0, f0, e0, v0] = [all.shells.len(), all.faces.len(), all.edges.len(), all.vertices.len()].map(|n| u32::try_from(n).unwrap());
    all.regions[0].shells.extend(square.regions[0].shells.iter().map(|s| s + s0));
    for shell in &mut square.shells {
        let Shell::Faces { faces, .. } = shell else { panic!("the square is a face") };
        faces.iter_mut().for_each(|f| f.face += f0);
    }
    for l in square.faces.iter_mut().flat_map(|f| &mut f.loops) {
        let Loop::Edges { edges } = l else { panic!("the square has edges") };
        edges.iter_mut().for_each(|u| u.edge += e0);
    }
    for e in &mut square.edges {
        e.vertices = e.vertices.map(|v| v + v0);
        e.uses.iter_mut().for_each(|u| u.face += f0);
    }
    all.shells.append(&mut square.shells);
    all.faces.append(&mut square.faces);
    all.edges.append(&mut square.edges);
    all.vertices.append(&mut square.vertices);
    *all = all.canonical().unwrap().brep;
    let faces = all.faces.len() as u64;
    r.bodies[0].face_origin = (0..faces).collect();
    r
}

/// A body with a closed region and an open shell beside it is no solid: it has no volume, so the
/// import does not count it as one.
#[test]
fn a_solid_with_loose_faces_beside_it_is_open() {
    let r = washer_and_loose_square();
    let brep = r.bodies[0].brep.as_ref().unwrap();
    assert!(!r.bodies[0].sheet && brep.regions.len() > 1, "its record alone looks like a solid");
    assert!(r.bodies[0].is_open());
    let imp = records_import(&r).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].body.is_surface() && !imp.bodies[0].closed);
    assert_eq!((imp.report.parts, imp.report.solids), (1, 0));
    // The washer alone is a solid.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let washer = kept(&std::fs::read_to_string(dir.join("washer.step")).unwrap());
    let imp = records_import(&washer).unwrap();
    assert!(!washer.bodies[0].is_open() && imp.bodies[0].closed);
    assert_eq!(imp.report.solids, 1);
}

/// Every kind of solid is still counted as one: poles and seams (a sphere, a cone, a torus, a
/// cylinder), a void, two lumps in one body, and a copy placed elsewhere.
#[test]
fn whole_solids_are_not_taken_for_open_bodies() {
    use crate::BoolOp;
    use solidcore_record::Vec3;
    let cube = |at: f64, size: f64| crate::box_solid(Vec3::new(at, at, at), Vec3::new(at + size, at + size, at + size)).unwrap();
    let cone = crate::revolve_about_axis(Vec3::ZERO, Vec3::Z, &[[0.0, 0.0], [5.0, 0.0], [0.0, 10.0]]).remove(0);
    let shapes = [
        ("sphere", crate::sphere(Vec3::ZERO, 5.0).unwrap()),
        ("cone", cone),
        ("torus", crate::torus(Vec3::ZERO, 10.0, 3.0).unwrap()),
        ("cylinder", crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap()),
        ("void", crate::boolean(&cube(0.0, 20.0), &cube(5.0, 5.0), BoolOp::Cut).unwrap().unwrap()),
        ("round void", crate::boolean(&cube(-10.0, 20.0), &crate::sphere(Vec3::ZERO, 5.0).unwrap(), BoolOp::Cut).unwrap().unwrap()),
        ("two lumps", crate::boolean(&cube(0.0, 5.0), &cube(20.0, 5.0), BoolOp::Union).unwrap().unwrap()),
    ];
    for (name, body) in &shapes {
        let input = [super::NativeRecordBody { name: (*name).into(), body, issues: Vec::new() }];
        let (shared, made) = super::records_from_bodies("Part", &input).unwrap();
        let mut records = ImportRecords::clone(&shared);
        let mut copy = RecordBody { brep: None, face_origin: Vec::new(), copy_of: Some(0), ..records.bodies[0].clone() };
        copy.placement = Some([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 400.0, 0.0, 1.0]]);
        records.bodies.push(copy);
        records.tree[0].bodies = vec![0, 1];
        let read = records_import(&records).unwrap();
        let regions = records.bodies[0].brep.as_ref().unwrap().material_regions().len();
        assert_eq!(regions, if *name == "two lumps" { 2 } else { 1 }, "{name}");
        assert!(records.bodies.iter().all(|b| !b.is_open()), "{name}");
        assert!(made.bodies[0].closed && read.bodies.len() == 2 && read.bodies.iter().all(|b| b.closed), "{name}: {:?}", read.warnings);
        assert_eq!((made.report.solids, read.report.solids, read.report.parts), (1, 1, 1), "{name}: a part placed twice is one solid");
        let volume = |b: &crate::Body| measure(b).unwrap().volume;
        let v = volume(body);
        assert!(read.bodies.iter().all(|b| (volume(&b.body) - v).abs() < 1e-6 * v), "{name}");
    }
}

/// Why a body came in as surfaces is the same whether its records are made from bodies or read
/// back, and a body beside it has no such reason.
#[test]
fn records_from_bodies_keep_why_a_body_came_in_as_surfaces() {
    let open = records_import(&kept(SQUARE_SHEET)).unwrap().bodies.remove(0).body;
    let solid = crate::box_solid(solidcore_record::Vec3::ZERO, solidcore_record::Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let why = crate::ImportIssue {
        kind: crate::IssueKind::ImportedAsSurfaces,
        item: None,
        part: "Open".into(),
        paths: Vec::new(),
        faces: 0,
        times: 1,
        detail: "Open: came in as surfaces".into(),
    };
    let inputs = [
        super::NativeRecordBody { name: "Open".into(), body: &open, issues: vec![why] },
        super::NativeRecordBody { name: "Box".into(), body: &solid, issues: Vec::new() },
    ];
    let (records, made) = super::records_from_bodies("Part", &inputs).unwrap();
    let read = records_import(&records).unwrap();
    let refused = |imp: &crate::StepImport| imp.bodies.iter().map(|b| b.refused.clone()).collect::<Vec<_>>();
    assert_eq!(refused(&made), [Some("Open: came in as surfaces".to_string()), None]);
    assert_eq!(refused(&read), refused(&made));
}

/// A copy of a record body is that body's part placed again: the same faces and volume where its
/// own placement puts it, and the same file item and face sources, so the design knows both as one
/// part, and the import's report counts it once. The copy carries no record of its own.
#[test]
fn a_copy_is_the_same_part_placed_again() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let mut records = kept(&std::fs::read_to_string(dir.join("washer.step")).unwrap());
    let mut copy = records.bodies[0].clone();
    copy.brep = None;
    copy.face_origin = Vec::new();
    copy.copy_of = Some(0);
    copy.placement = Some([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 40.0, 0.0, 1.0]]);
    records.bodies.push(copy);
    if let Some(root) = records.tree.first_mut() {
        root.bodies = vec![0, 1];
    }
    let imp = records_import(&records).unwrap();
    assert_eq!(imp.bodies.len(), 2, "{:?}", imp.warnings);
    let (a, b) = (&imp.bodies[0], &imp.bodies[1]);
    assert_eq!(a.source_item, b.source_item);
    assert_eq!(a.face_origin, b.face_origin);
    assert_eq!(a.body.face_sources(), b.body.face_sources());
    let (ma, mb) = (measure(&a.body).unwrap(), measure(&b.body).unwrap());
    assert!((mb.centroid.y - ma.centroid.y - 40.0).abs() < 1e-9 && (mb.volume - ma.volume).abs() < 1e-9, "{ma:?} {mb:?}");
    assert_eq!(ma.faces, mb.faces);
    assert_eq!((imp.report.parts, imp.report.solids), (1, 1), "one part, placed twice");
}

/// A copy of a body that comes after it, of itself, or of another copy is left out with the
/// reason, and the original still comes in. Records from a file are hostile.
#[test]
fn a_copy_of_nothing_it_can_use_is_left_out_with_why() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let records = kept(&std::fs::read_to_string(dir.join("washer.step")).unwrap());
    let copy = |of: usize| RecordBody { brep: None, face_origin: Vec::new(), copy_of: Some(of), ..records.bodies[0].clone() };
    for (bodies, why) in [
        (vec![copy(1), records.bodies[0].clone()], "does not come before it"),
        (vec![records.bodies[0].clone(), copy(1)], "does not come before it"),
        (vec![records.bodies[0].clone(), copy(0), copy(1)], "itself a copy"),
        (vec![records.bodies[0].clone(), copy(usize::MAX)], "does not come before it"),
    ] {
        let n = bodies.len();
        let r = ImportRecords::new(bodies, Vec::new(), records.warnings.clone(), records.system.clone());
        let imp = records_import(&r).unwrap();
        assert!(imp.warnings.iter().any(|w| w.contains(why)), "{why}: {:?}", imp.warnings);
        assert!(!imp.bodies.is_empty() && imp.bodies.len() < n, "{why}: {}", imp.bodies.len());
    }
    // A copy whose original was refused is refused too.
    let mut broken = records.bodies[0].clone();
    if let Some(b) = broken.brep.as_mut() {
        b.edges.clear();
    }
    let r = ImportRecords::new(vec![broken, copy(0)], Vec::new(), records.warnings.clone(), records.system.clone());
    let imp = records_import(&r).unwrap();
    assert!(imp.bodies.is_empty() && imp.warnings.iter().any(|w| w.contains("was not imported")), "{:?}", imp.warnings);
    // A copy of an original whose own placement is refused still comes in where it is placed,
    // the part counted once.
    let mut unplaced = records.bodies[0].clone();
    unplaced.placement = Some([[f64::NAN; 4]; 4]);
    let r = ImportRecords::new(vec![unplaced, copy(0)], Vec::new(), records.warnings.clone(), records.system.clone());
    let imp = records_import(&r).unwrap();
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.warnings.iter().any(|w| w.contains("not finite")), "{:?}", imp.warnings);
    assert_eq!((imp.report.parts, imp.report.solids), (1, 1));
}

/// A record body's paint names faces by their face in the file; the body's paint has them on its
/// own faces. Colours and opacities from a file are hostile: each comes in within 0..1, the body's
/// own colour too, and a colour on a face the body does not have is dropped.
#[test]
fn a_record_bodys_paint_is_on_its_own_faces_within_range() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let mut records = kept(&std::fs::read_to_string(dir.join("washer.step")).unwrap());
    let file_face = records.bodies[0].face_origin[2];
    records.bodies[0].paint = Some(crate::Paint {
        opacity: f32::NAN,
        faces: vec![
            crate::FacePaint { face: file_face as usize, color: [2.0, -1.0, 0.5], opacity: 0.25, name: Some("Accent".into()) },
            crate::FacePaint { face: usize::MAX, color: [0.0; 3], opacity: 1.0, name: None },
        ],
        name: Some("Body".into()),
        layer: None,
    });
    records.bodies[0].color = Some([-1.0, 0.5, 2.0]);
    let imp = records_import(&records).unwrap();
    let body = &imp.bodies[0];
    assert_eq!((body.color, body.body.color()), (Some([0.0, 0.5, 1.0]), Some([0.0, 0.5, 1.0])));
    let paint = body.body.paint().expect("paint");
    assert_eq!((paint.opacity, paint.name.as_deref()), (1.0, Some("Body")));
    assert_eq!(paint.faces.len(), 1, "{paint:?}");
    let f = &paint.faces[0];
    assert_eq!((body.face_origin[f.face], f.color, f.opacity, f.name.as_deref()), (file_face, [1.0, 0.0, 0.5], 0.25, Some("Accent")));
}

/// Notes about a file found after its import was made (its stated volume, say) are file issues
/// of the import, after the records' own warnings, as an import of the noted records has them:
/// the design's evaluation of those records shows them without making the bodies again.
#[test]
fn notes_about_the_file_are_its_imports_file_issues() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let mut records = kept(&std::fs::read_to_string(dir.join("washer.step")).unwrap());
    records.warnings = vec!["read: a loss".into()];
    let mut broken = records.bodies[0].clone();
    broken.face_origin.pop();
    records.bodies.push(broken);
    let imp = records_import(&records).unwrap();
    let note = "part 'washer': the file states its volume as 1 mm³".to_string();
    let (noted, noted_imp) = records_noted(records, &imp, vec![note.clone()]).unwrap();
    assert_eq!(noted.warnings, vec!["read: a loss".to_string(), note.clone()]);
    let rebuilt = records_import(&noted).unwrap();
    assert_eq!(noted_imp.report, rebuilt.report);
    assert_eq!(noted_imp.warnings, rebuilt.warnings);
    assert_eq!(noted_imp.report.issues[1].detail, note);
    assert_eq!(noted_imp.report.issues[1].kind, super::super::IssueKind::File);
    // The evaluation of the noted records finds this import.
    let shared = super::records_import_shared(&noted).unwrap();
    assert!(std::sync::Arc::ptr_eq(&shared, &noted_imp));
}

/// Check both display and export, including welded topology: a successful partial display is
/// not a successful mesh of a closed imported solid.
fn assert_closed_import_mesh(b: &Brep, size: f64, chord: f64) {
    use solidcore_tess::{MeshSpec, MeshTolerance};
    let plans = [
        solidcore_tess::plan(b, &MeshTolerance::display(chord), size).unwrap(),
        solidcore_tess::plan(b, &MeshTolerance::chord(chord), size).unwrap(),
        solidcore_tess::mesh(b, &MeshSpec::chord(chord), size, None).unwrap(),
    ];
    for (plan, stats) in plans {
        assert!(stats.unmeshed.is_empty(), "{stats:?}");
        assert!(stats.lenient.is_empty(), "{stats:?}");
        assert!(stats.edges_capped.is_empty(), "{stats:?}");
        assert!(stats.over_tolerance.is_empty(), "{stats:?}");
        let (mesh, refused) = plan.welded().unwrap();
        assert!(refused.is_empty(), "{refused:?}");
        assert!(!mesh.triangles.is_empty());
        let mut sides: std::collections::BTreeMap<(u32, u32), (usize, i32)> = Default::default();
        for t in &mesh.triangles {
            assert!(t[0] != t[1] && t[1] != t[2] && t[2] != t[0], "{t:?}");
            for k in 0..3 {
                let (a, z) = (t[k], t[(k + 1) % 3]);
                let s = sides.entry((a.min(z), a.max(z))).or_default();
                s.0 += 1;
                s.1 += if a < z { 1 } else { -1 };
            }
        }
        assert!(sides.values().all(|s| *s == (2, 0)), "every mesh side has two opposing uses");
        assert!((0..b.faces.len()).all(|f| mesh.tri_face.contains(&(f as u32))), "every imported face is meshed");
    }
}

/// Write a synthetic solid with the requested STEP context accuracy, then import it through
/// the production trim provider. The optional top is the same spline as the import-only
/// regression in solidcore-step: S(u,v) = (u, v + 0.016 u(1-u), 1).
fn coarse_accuracy_import(record: &Brep, accuracy: f64, spline_top: Option<usize>) -> Brep {
    use solidcore_step::p21::Param;
    use solidcore_step::write::{GeomWriter, Writer, topology};
    let mut w = Writer::new();
    let written = topology::brep(&mut GeomWriter::new(&mut w), record, "coarse accuracy").unwrap();
    let spline = spline_top.map(|_| {
        let surface = brep::Surface::Spline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![-0.016, -0.016, 1.0, 1.0],
            points: [(0.0, 0.0), (0.5, 0.008), (1.0, 0.0)].into_iter().map(|(x, bump)| vec![[x, -0.016 + bump, 1.0], [x, 1.0 + bump, 1.0]]).collect(),
        };
        let (surface, _) = topology::surface(&surface, 0.0).unwrap();
        GeomWriter::new(&mut w).surface(&surface)
    });
    let empty = || Param::Str(String::new());
    let mm = w.add_complex(&[
        ("LENGTH_UNIT", vec![]),
        ("NAMED_UNIT", vec![Param::Derived]),
        ("SI_UNIT", vec![Param::Enum("MILLI".into()), Param::Enum("METRE".into())]),
    ]);
    let uncertainty = w.add(
        "UNCERTAINTY_MEASURE_WITH_UNIT",
        &[Param::Typed("LENGTH_MEASURE".into(), vec![Param::Real(accuracy)]), Param::Ref(mm), Param::Str("distance_accuracy_value".into()), empty()],
    );
    let context = w.add_complex(&[
        ("GEOMETRIC_REPRESENTATION_CONTEXT", vec![Param::Int(3)]),
        ("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT", vec![Param::List(vec![Param::Ref(uncertainty)])]),
        ("GLOBAL_UNIT_ASSIGNED_CONTEXT", vec![Param::List(vec![Param::Ref(mm)])]),
        ("REPRESENTATION_CONTEXT", vec![empty(), empty()]),
    ]);
    w.add(
        "ADVANCED_BREP_SHAPE_REPRESENTATION",
        &[empty(), Param::List(written.solids.iter().copied().map(Param::Ref).collect()), Param::Ref(context)],
    );
    let mut ex = solidcore_step::p21::parse(&w.file("coarse accuracy", "AUTOMOTIVE_DESIGN")).unwrap();
    if let (Some(top), Some(surface)) = (spline_top, spline) {
        // Replace just the top's support; its edges still bound the unit square in 3D. The
        // reader constructs pcurves from those edges, as in the STEP unit regression.
        ex.entities.get_mut(&written.faces[top]).unwrap().records[0].params[2] = Param::Ref(surface);
    }
    let read = solidcore_step::topology::read_solids_with(&ex, &solidcraft_smlib::pcurves::SmlibTrims);
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(read.solids.len(), 1);
    let solid = read.solids.into_iter().next().unwrap();
    assert!(!solid.sheet);
    assert_eq!(solid.brep.tolerance, accuracy);
    solidcore_ops::record_check::validate(&solid.brep).unwrap();
    solidcore_ops::record_check::agreement(&solid.brep).unwrap();
    solid.brep
}

#[test]
fn a_spline_face_imported_with_coarse_distance_accuracy_meshes() {
    let record = solidcore_ops::make_box([0.0; 3], [1.0; 3]).unwrap().to_record().unwrap().0;
    let top = record
        .faces
        .iter()
        .position(|f| {
            f.loops.iter().all(|l| match l {
                brep::Loop::Edges { edges } => {
                    edges.iter().all(|u| record.edges[u.edge as usize].vertices.iter().all(|v| record.vertices[*v as usize].point[2] == 1.0))
                }
                brep::Loop::Vertex { .. } => false,
            })
        })
        .unwrap();
    for accuracy in [0.01, 0.005] {
        let b = coarse_accuracy_import(&record, accuracy, Some(top));
        assert_eq!((b.regions.len(), b.shells.len(), b.faces.len(), b.edges.len(), b.vertices.len()), (2, 1, 6, 12, 8));
        assert!(b.faces.iter().any(|f| matches!(f.surface, brep::Surface::Spline { .. })));
        assert_closed_import_mesh(&b, 3f64.sqrt(), 1e-3);
    }
}

#[test]
fn a_small_cylinder_imported_with_coarse_distance_accuracy_meshes() {
    let (r, h) = (0.05, 0.1);
    let record = solidcore_ops::make_cylinder([0.0; 3], r, h).unwrap().to_record().unwrap().0;
    for accuracy in [0.01, 0.005] {
        let b = coarse_accuracy_import(&record, accuracy, None);
        assert_eq!((b.regions.len(), b.shells.len(), b.faces.len(), b.edges.len(), b.vertices.len()), (2, 1, 3, 3, 2));
        assert!(b.faces.iter().any(|f| matches!(f.surface, brep::Surface::Cylinder { .. })));
        assert_closed_import_mesh(&b, (8.0 * r * r + h * h).sqrt(), 1e-4);
    }
}

/// [`SharedRecords`] serialises identically to [`ImportRecords`] and short-circuits [`PartialEq`]
/// on [`std::sync::Arc::ptr_eq`], falling back to value comparison for distinct allocations.
#[test]
fn shared_records_wire_compatible_and_ptr_eq_short_circuit() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let mut raw = kept(&std::fs::read_to_string(dir.join("washer.step")).unwrap());
    raw.warnings = vec!["note".into()];
    raw.system = "FreeCAD".into();
    let shared = SharedRecords::new(raw.clone());

    // Wire-compatibility: identical JSON bytes to raw `ImportRecords`.
    let raw_json = serde_json::to_string(&raw).unwrap();
    let shared_json = serde_json::to_string(&shared).unwrap();
    assert_eq!(shared_json, raw_json);
    let decoded: SharedRecords = serde_json::from_str(&raw_json).unwrap();
    assert_eq!(*decoded, raw);
    assert_eq!(shared, decoded);
    assert!(!SharedRecords::ptr_eq(&shared, &decoded));

    let mut changed = raw.clone();
    changed.system = "Rhino".into();
    assert_ne!(shared, SharedRecords::new(changed));

    // Deterministic proof of `Arc::ptr_eq` short-circuit: NaN != NaN under value comparison, so
    // `nan_a == nan_a_clone` can only hold when pointer equality short-circuits.
    let nan_body = RecordBody {
        name: "NaN".into(),
        path: Vec::new(),
        instance: None,
        color: None,
        paint: None,
        hidden: false,
        placement: None,
        brep: None,
        face_origin: Vec::new(),
        mesh: Some(RecordMesh { positions: vec![[f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], triangles: vec![[0, 1, 2]] }),
        copy_of: None,
        sheet: false,
        unchecked_faces: Vec::new(),
        own_form: None,
    };
    let nan_raw = ImportRecords::new(vec![nan_body], Vec::new(), Vec::new(), String::new());
    let nan_a = SharedRecords::new(nan_raw.clone());
    let nan_a_clone = nan_a.clone();
    let nan_b = SharedRecords::new(nan_raw);
    assert!(SharedRecords::ptr_eq(&nan_a, &nan_a_clone));
    assert_eq!(nan_a, nan_a_clone);
    assert_ne!(nan_a, nan_b);
}

/// The zero-allocation streaming digest of [`ImportRecords`] ([`records_digest`]) matches
/// `text_key(&serde_json::to_string(r))` and SHA-256 of the serialised bytes bit-for-bit, caches
/// lazily, starts fresh on [`Clone`], and refreshes after [`ImportRecords::invalidate_digest`].
#[test]
fn streaming_digest_matches_serialized_text_key_and_sha256_bit_for_bit() {
    use sha2::{Digest, Sha256};

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let mut records = kept(&std::fs::read_to_string(dir.join("washer.step")).unwrap());
    records.bodies[0].path = vec!["Asm".into(), "Washer".into()];
    records.bodies[0].instance = Some("Washer:1".into());
    records.bodies[0].color = Some([0.2, 0.4, 0.6]);
    records.bodies[0].paint = Some(crate::Paint {
        opacity: 0.9,
        faces: vec![crate::FacePaint { face: 0, color: [0.8, 0.1, 0.2], opacity: 0.75, name: Some("Red".into()) }],
        name: Some("Blue".into()),
        layer: None,
    });
    let mut copy = records.bodies[0].clone();
    copy.name = "WasherCopy".into();
    copy.brep = None;
    copy.face_origin = Vec::new();
    copy.copy_of = Some(0);
    copy.placement = Some([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [10.0, 20.0, 30.0, 1.0]]);
    let mesh = RecordBody {
        name: "Tri".into(),
        path: Vec::new(),
        instance: None,
        color: None,
        paint: None,
        hidden: true,
        placement: None,
        brep: None,
        face_origin: Vec::new(),
        mesh: Some(RecordMesh { positions: vec![[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [0.0, 5.0, 0.0]], triangles: vec![[0, 1, 2]] }),
        copy_of: None,
        sheet: false,
        unchecked_faces: Vec::new(),
        own_form: None,
    };
    records.bodies.push(copy);
    records.bodies.push(mesh);
    records.warnings = vec!["first warning".into()];
    records.system = "FreeCAD".into();

    let text = records_text(&records).unwrap();
    let (want_hash, want_len, _) = super::super::text_key(&text, None);
    let want_sha = format!("{:x}", Sha256::digest(text.as_bytes()));

    let first = records_digest(&records).unwrap();
    assert_eq!(first.hash, want_hash);
    assert_eq!(first.bytes, want_len);
    assert_eq!(first.sha256, want_sha);
    assert!(std::ptr::eq(first, records_digest(&records).unwrap()), "subsequent calls return the cached digest");

    // Cloning does not carry a stale cache into a mutated clone.
    let mut cloned = records.clone();
    cloned.warnings.push("clone note".into());
    let cloned_text = records_text(&cloned).unwrap();
    let cloned_digest = records_digest(&cloned).unwrap();
    assert_eq!((cloned_digest.hash, cloned_digest.bytes, None), super::super::text_key(&cloned_text, None));
    assert_eq!(cloned_digest.sha256, format!("{:x}", Sha256::digest(cloned_text.as_bytes())));
    assert_ne!(cloned_digest.sha256, want_sha);

    // Mutating in place and calling `invalidate_digest` recomputes accurately.
    records.warnings.push("mutated note".into());
    records.invalidate_digest();
    let mutated_text = records_text(&records).unwrap();
    let mutated_digest = records_digest(&records).unwrap();
    assert_eq!((mutated_digest.hash, mutated_digest.bytes, None), super::super::text_key(&mutated_text, None));
    assert_eq!(mutated_digest.sha256, format!("{:x}", Sha256::digest(mutated_text.as_bytes())));
}

/// Parallel two-pass [`records_import`] preserves exact body ordering, geometry, transformed copy
/// placements, warning order, solid counts and product-tree renumbering.
#[test]
fn parallel_records_import_preserves_order_geometry_copies_and_placements() {
    use super::super::LeftOut;

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let washer_rec = kept(&std::fs::read_to_string(dir.join("washer.step")).unwrap());
    let cone_rec = kept(&std::fs::read_to_string(dir.join("cone_point.step")).unwrap());
    let cyl_rec = kept(&std::fs::read_to_string(dir.join("cylinder_seam.step")).unwrap());

    let washer_ref = measure(&records_import(&washer_rec).unwrap().bodies[0].body).unwrap();
    let cone_ref = measure(&records_import(&cone_rec).unwrap().bodies[0].body).unwrap();
    let cyl_ref = measure(&records_import(&cyl_rec).unwrap().bodies[0].body).unwrap();

    let translate = |dx: f64, dy: f64, dz: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [dx, dy, dz, 1.0]];
    // 90° CCW about Z followed by +25 mm along Y: (x, y, z) -> (-y, x + 25, z).
    let rot_z_90_y25 = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 25.0, 0.0, 1.0]];

    let mut b0 = washer_rec.bodies[0].clone();
    b0.name = "Washer0".into();
    b0.color = Some([0.1, 0.2, 0.3]);

    let mut b1 = cone_rec.bodies[0].clone();
    b1.name = "Cone1".into();
    b1.placement = Some(translate(10.0, 0.0, 0.0));

    let mut b2_broken = washer_rec.bodies[0].clone();
    b2_broken.name = "Broken2".into();
    b2_broken.face_origin.pop();

    let mut b3_nan = cyl_rec.bodies[0].clone();
    b3_nan.name = "CylNan3".into();
    b3_nan.placement = Some([[f64::NAN; 4]; 4]);

    let b4_washer_copy =
        RecordBody { name: "WasherCopy4".into(), brep: None, face_origin: Vec::new(), copy_of: Some(0), placement: Some(rot_z_90_y25), ..b0.clone() };

    let b5_cyl_copy = RecordBody {
        name: "CylCopy5".into(),
        brep: None,
        face_origin: Vec::new(),
        copy_of: Some(3),
        placement: Some(translate(0.0, 0.0, 40.0)),
        ..cyl_rec.bodies[0].clone()
    };

    let b6_broken_copy =
        RecordBody { name: "BrokenCopy6".into(), brep: None, face_origin: Vec::new(), copy_of: Some(2), placement: None, ..b0.clone() };

    let b7_washer_id =
        RecordBody { name: "WasherIdentity7".into(), brep: None, face_origin: Vec::new(), copy_of: Some(0), placement: Some(IDENTITY), ..b0.clone() };

    let tree = vec![StepNode {
        name: "Asm".into(),
        occurrence: None,
        transform: IDENTITY,
        metadata: StepMetadata::default(),
        bodies: (0..8).collect(),
        items: Vec::new(),
        left_out: Vec::new(),
        children: Vec::new(),
    }];
    let records = ImportRecords::new(
        vec![b0, b1, b2_broken, b3_nan, b4_washer_copy, b5_cyl_copy, b6_broken_copy, b7_washer_id],
        tree,
        Vec::new(),
        String::new(),
    );
    let imp = records_import(&records).unwrap();

    // Exact imported order and source items: [0, 1, 4, 5, 7].
    let names: Vec<&str> = imp.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, vec!["Washer0", "Cone1", "WasherCopy4", "CylCopy5", "WasherIdentity7"]);
    let items: Vec<u64> = imp.bodies.iter().map(|b| b.source_item).collect();
    assert_eq!(items, vec![0, 1, 0, 3, 0]);
    assert_eq!((imp.report.parts, imp.report.solids), (4, 3));

    // Exact warning order matches failing indices 2, 3, 6.
    assert_eq!(imp.warnings.len(), 3, "{:?}", imp.warnings);
    assert!(imp.warnings[0].contains("Broken2") && imp.warnings[0].contains("face origins"), "{:?}", imp.warnings);
    assert!(imp.warnings[1].contains("CylNan3") && imp.warnings[1].contains("not finite"), "{:?}", imp.warnings);
    assert!(imp.warnings[2].contains("BrokenCopy6") && imp.warnings[2].contains("was not imported"), "{:?}", imp.warnings);

    // Tree renumbering and left-out slots preserved deterministically.
    assert_eq!(imp.tree[0].bodies, vec![0, 1, 2, 3, 4]);
    assert_eq!(imp.tree[0].left_out, vec![LeftOut { at: 2, item: 2 }, LeftOut { at: 3, item: 3 }, LeftOut { at: 6, item: 6 }]);

    // Verify exact volumes and transformed centroids against single-body reference imports.
    let m0 = measure(&imp.bodies[0].body).unwrap();
    let m1 = measure(&imp.bodies[1].body).unwrap();
    let m2 = measure(&imp.bodies[2].body).unwrap();
    let m3 = measure(&imp.bodies[3].body).unwrap();
    let m4 = measure(&imp.bodies[4].body).unwrap();

    assert!((m0.volume - washer_ref.volume).abs() < 1e-9);
    assert!((m0.centroid.x - washer_ref.centroid.x).abs() < 1e-9);
    assert!((m1.volume - cone_ref.volume).abs() < 1e-9);
    assert!((m1.centroid.x - (cone_ref.centroid.x + 10.0)).abs() < 1e-9);
    assert!((m2.volume - washer_ref.volume).abs() < 1e-9);
    assert!((m2.centroid.x - (-washer_ref.centroid.y)).abs() < 1e-9);
    assert!((m2.centroid.y - (washer_ref.centroid.x + 25.0)).abs() < 1e-9);
    assert!((m2.centroid.z - washer_ref.centroid.z).abs() < 1e-9);
    assert!((m3.volume - cyl_ref.volume).abs() < 1e-9);
    assert!((m3.centroid.z - (cyl_ref.centroid.z + 40.0)).abs() < 1e-9);
    assert!((m4.volume - washer_ref.volume).abs() < 1e-9);
    assert!((m4.centroid.x - washer_ref.centroid.x).abs() < 1e-9);
    assert!((m4.centroid.y - washer_ref.centroid.y).abs() < 1e-9);
}

#[test]
fn native_records_from_bodies_round_trip_exactly_without_smlib() {
    use solidcore_record::Vec3;
    let paint = crate::Paint {
        opacity: 0.75,
        faces: vec![crate::FacePaint { face: 2, color: [0.1, 0.5, 0.9], opacity: 0.5, name: Some("Accent".into()) }],
        name: Some("ShellBlue".into()),
        layer: None,
    };
    let bx = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap().with_color(Some([0.2, 0.4, 0.6])).with_paint(Some(paint));
    let cyl = crate::cylinder(Vec3::new(40.0, 0.0, 0.0), Vec3::Z, 5.0, 12.0).unwrap();
    let inputs = [
        super::NativeRecordBody { name: "Plate".into(), body: &bx, issues: Vec::new() },
        super::NativeRecordBody { name: "Pin".into(), body: &cyl, issues: Vec::new() },
    ];
    let (records, imp) = super::records_from_bodies("Bracket", &inputs).unwrap();
    assert!(records.native);
    assert_eq!(records.bodies.len(), 2);
    assert_eq!(imp.bodies.len(), 2);
    assert_eq!(imp.tree.len(), 1);
    assert_eq!(imp.tree[0].name, "Bracket");
    assert_eq!(imp.tree[0].bodies, vec![0, 1]);
    assert_eq!(imp.tree[0].items, vec![0, 1]);
    assert_eq!((imp.report.parts, imp.report.solids, imp.report.single_root), (2, 2, true));
    // Cached lookup hits without re-importing.
    let shared = super::records_import_shared(&records).unwrap();
    assert!(std::sync::Arc::ptr_eq(&shared, &imp));
    // JSON round-trip and cold records_import restore identical records, face order, colour and paint.
    let text = records_text(&records).unwrap();
    let decoded: ImportRecords = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded, *records);
    let cold = records_import(&decoded).unwrap();
    assert_eq!(cold.bodies.len(), imp.bodies.len());
    assert_eq!(cold.tree, imp.tree);
    assert_eq!(cold.report, imp.report);
    for (a, b) in imp.bodies.iter().zip(&cold.bodies) {
        assert_eq!(a.body.record(), b.body.record());
        assert_eq!(a.face_origin, b.face_origin);
        assert_eq!(a.body.color(), b.body.color());
        assert_eq!(a.body.paint(), b.body.paint());
        assert_eq!(a.body.face_sources(), b.body.face_sources());
        assert_eq!(a.closed, b.closed);
        assert!(!b.body.holds_kernel_form(), "native records restore without calling SMLib");
    }
    // Hostile native records are still validated structurally and geometrically.
    let mut broken = decoded.clone();
    broken.bodies[0].face_origin.pop();
    let imp_broken = records_import(&broken).unwrap();
    assert_eq!(imp_broken.bodies.len(), 1);
    assert!(imp_broken.warnings.iter().any(|w| w.contains("face origins")));

    let mut bad_idx = decoded.clone();
    bad_idx.bodies[0].brep.as_mut().unwrap().edges[0].vertices[0] = 999;
    let imp_bad = records_import(&bad_idx).unwrap();
    assert_eq!(imp_bad.bodies.len(), 1);
    assert!(imp_bad.warnings.iter().any(|w| w.contains("invalid")));

    // Structurally valid records whose geometry disagrees are refused identically with or without
    // `native: true`; the intact sibling body still restores without SMLib when `native: true`.
    let mut disagree_native = decoded;
    let bad_brep = disagree_native.bodies[0].brep.as_mut().unwrap();
    bad_brep.vertices[0].point[2] += 0.5;
    solidcore_ops::record_check::validate(bad_brep).expect("mutated record must remain structurally valid");
    let mut disagree_plain = disagree_native.clone();
    disagree_plain.native = false;
    let imp_disagree_native = records_import(&disagree_native).unwrap();
    let imp_disagree_plain = records_import(&disagree_plain).unwrap();
    assert_eq!(imp_disagree_native.bodies.len(), 1);
    assert_eq!(imp_disagree_plain.bodies.len(), 1);
    assert!(!imp_disagree_native.bodies[0].body.holds_kernel_form(), "good native sibling still restores without SMLib");
    assert_eq!(imp_disagree_native.warnings, imp_disagree_plain.warnings);
    assert_eq!(imp_disagree_native.report, imp_disagree_plain.report);
    assert!(imp_disagree_native.warnings.iter().any(|w| w.contains("geometry disagrees")));
}

/// A linked body whose edges state a smaller tolerance than their pcurves lie off them, as SMLib
/// can report one, comes back when the design is read again. Its record states the gaps it has, on
/// those edges and their ends only, and the geometry is the same. The check of a record from a file
/// stays as it was: the record stored as the body has it is refused, and so is an edge that is
/// really off.
#[test]
fn a_linked_body_whose_edges_understate_their_gaps_comes_back() {
    use solidcore_ops::record_check::largest_gap;
    use solidcore_record::Vec3;
    use solidcore_record::brep::{Curve2, Loop};
    let bx = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    // The box, the pcurve of each edge of one face `off` in (u, v) away at its middle, or at its end.
    let moved = |off: f64, at_end: bool| {
        let mut record = bx.record().clone();
        let Loop::Edges { edges } = &mut record.faces[0].loops[0] else { panic!("an edge loop") };
        for u in edges.iter_mut() {
            let [t0, t1] = record.edges[u.edge as usize].interval;
            let at = |t| solidcore_ops::pcurve::eval(&u.pcurve, t).unwrap();
            let (a, z) = (at(t0), at(t1));
            let along = [z[0] - a[0], z[1] - a[1]];
            let by = off / cad_geom::det::hypot(along[0], along[1]);
            let away = |p: [f64; 2], by: f64| [p[0] - by * along[1], p[1] + by * along[0]];
            let (knots, points) = if at_end {
                (vec![t0, t0, t1, t1], vec![a, away(z, by)])
            } else {
                let middle = [0.5 * (a[0] + z[0]), 0.5 * (a[1] + z[1])];
                (vec![t0, t0, t0, t1, t1, t1], vec![a, away(middle, 2.0 * by), z])
            };
            u.pcurve = Curve2::Spline { knots, points }.into();
        }
        record
    };
    // The face is flat, so the gap in mm follows `off`.
    let largest = |record: &Brep| largest_gap(record).unwrap().unwrap();
    let off_by = |mm: f64, at_end: bool| moved(1e-3 * mm / largest(&moved(1e-3, at_end)).gap, at_end);
    let linked = |record: &Brep| {
        let body = crate::Body::from_record(record.clone()).unwrap();
        let inputs = [super::NativeRecordBody { name: "Pin".into(), body: &body, issues: Vec::new() }];
        super::records_from_bodies("Part", &inputs).unwrap()
    };
    let reopened = |records: &ImportRecords| records_import(&serde_json::from_str(&records_text(records).unwrap()).unwrap()).unwrap();

    let tolerance = bx.record().edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
    // The two gaps reported, in tolerances: 2.03e-6 mm for 1e-6 mm, and 3.26e-5 mm for 2e-5 mm.
    let cases = [(2.03, false, "pcurve middle lifts off its edge's curve"), (1.63, true, "pcurve end lifts off its edge's curve")];
    for (times, at_end, what) in cases {
        let record = off_by(times * tolerance, at_end);
        let gap = largest(&record);
        assert!(gap.gap > gap.tolerance, "{gap:?}");
        assert_eq!(gap.what, what);
        let (records, imp) = linked(&record);
        let again = reopened(&records);
        assert_eq!(again.bodies.len(), 1, "the body is lost: {:?}", again.warnings);
        assert!(again.warnings.is_empty(), "{:?}", again.warnings);
        assert_eq!(again.bodies[0].body.record(), imp.bodies[0].body.record(), "the same body as before it was saved");
        let mut stored = records.bodies[0].brep.clone().unwrap();
        let Loop::Edges { edges } = &record.faces[0].loops[0] else { panic!("an edge loop") };
        // Put the tolerances of those edges and their ends back: nothing else changed.
        for u in edges {
            let e = u.edge as usize;
            let states = stored.edges[e].tolerance;
            assert!((2.0 * gap.gap..=4.0 * gap.gap).contains(&states), "edge {e} states {states} mm for a gap of {} mm", gap.gap);
            stored.edges[e].tolerance = record.edges[e].tolerance;
            for v in record.edges[e].vertices {
                stored.vertices[v as usize].tolerance = record.vertices[v as usize].tolerance;
            }
        }
        assert_eq!(stored, record);

        let mut as_it_is = (*records).clone();
        as_it_is.bodies[0].brep = Some(record);
        let refused = records_import(&as_it_is).unwrap();
        assert!(refused.bodies.is_empty(), "a record from a file is held to its own tolerances");
        assert!(refused.warnings.iter().any(|w| w.contains(what)), "{:?}", refused.warnings);
    }

    // Ten times past what is covered: kept as it is, and refused when it is read.
    let off = off_by(10.0 * super::MAX_COVERED_GAP, false);
    let (records, _) = linked(&off);
    assert_eq!(records.bodies[0].brep.as_ref(), Some(&off));
    assert!(reopened(&records).bodies.is_empty());
}

#[test]
fn parallel_records_import_matches_serial_and_respects_cancellation() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    let parts = ["cone_point", "cylinder_seam", "dome", "washer"];
    let mut combined = ImportRecords::new(Vec::new(), Vec::new(), vec!["header note".into()], "test".into());
    let mut indices = Vec::new();
    for (idx, part) in parts.iter().enumerate() {
        let mut r = kept(&std::fs::read_to_string(dir.join(format!("{part}.step"))).unwrap());
        let mut orig = r.bodies.remove(0);
        orig.name = format!("{part}_{idx}");
        let orig_index = combined.bodies.len();
        combined.bodies.push(orig);
        indices.push(orig_index);
        // Add a placed copy of the original to exercise both parallel prep and copy ordering.
        let copy_index = combined.bodies.len();
        combined.bodies.push(RecordBody {
            name: format!("{part}_{idx}_copy"),
            path: Vec::new(),
            instance: Some(format!("inst_{idx}")),
            color: None,
            paint: None,
            hidden: false,
            placement: Some([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [50.0 * (idx as f64 + 1.0), 0.0, 0.0, 1.0]]),
            brep: None,
            face_origin: Vec::new(),
            sheet: false,
            copy_of: Some(orig_index),
            mesh: None,
            unchecked_faces: Vec::new(),
            own_form: None,
        });
        indices.push(copy_index);
    }
    // Insert a broken record to verify deterministic warning and left-out placement.
    let mut broken = combined.bodies[0].clone();
    broken.name = "broken_mid".into();
    broken.face_origin.pop();
    let broken_idx = combined.bodies.len();
    combined.bodies.push(broken);
    indices.push(broken_idx);
    combined.tree.push(StepNode {
        name: "assembly".into(),
        occurrence: None,
        transform: IDENTITY,
        metadata: StepMetadata::default(),
        bodies: indices,
        items: Vec::new(),
        left_out: Vec::new(),
        children: Vec::new(),
    });

    let serial = super::records_import_with_workers(&combined, 1).unwrap();
    let parallel = super::records_import_with_workers(&combined, 4).unwrap();
    assert_eq!(parallel.bodies.len(), serial.bodies.len());
    assert_eq!(parallel.warnings, serial.warnings);
    assert_eq!(parallel.tree, serial.tree);
    assert_eq!(parallel.report.parts, serial.report.parts);
    assert_eq!(parallel.report.solids, serial.report.solids);
    assert_eq!(parallel.report.issues, serial.report.issues);
    for (p, s) in parallel.bodies.iter().zip(&serial.bodies) {
        let (mp, ms) = (measure(&p.body).unwrap(), measure(&s.body).unwrap());
        assert_eq!((&p.name, p.source_item, p.closed, &p.face_origin, mp.faces), (&s.name, s.source_item, s.closed, &s.face_origin, ms.faces));
        assert_eq!(mp.volume.to_bits(), ms.volume.to_bits());
        assert_eq!(mp.area.to_bits(), ms.area.to_bits());
    }

    struct CancelWatch(AtomicBool);
    impl crate::watch::Watch for CancelWatch {
        fn cancelled(&self) -> bool {
            self.0.load(Ordering::Relaxed)
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let watch = Arc::new(CancelWatch(AtomicBool::new(true)));
    let err = crate::watch::watching(watch, || super::records_import_with_workers(&combined, 4)).unwrap_err();
    assert!(err.to_string().contains("cancel"), "{err}");
}

/// `records_from_bodies` as it was before #27257: the record cloned, then cloned again and checked
/// again by [`crate::Body::from_record`]. The reference the parity and count tests compare to.
fn old_records_from_bodies(entries: &[super::NativeRecordBody<'_>]) -> (Vec<RecordBody>, Vec<crate::Body>) {
    use std::sync::Arc;
    let (mut records, mut made) = (Vec::new(), Vec::new());
    for (k, entry) in entries.iter().enumerate() {
        let brep = entry.body.record().clone();
        crate::body::path_counts::BREP_CLONES.with(|c| c.set(c.get() + 2));
        let face_count = brep.faces.len();
        let face_origin: Vec<u64> = (0..face_count as u64).collect();
        let sheet = brep.regions.len() <= 1 || entry.body.is_surface();
        let color = entry.body.color().map(|c| c.map(super::unit));
        let paint = entry.body.paint().cloned();
        let item = k as u64 + 1;
        let sources: Vec<_> =
            face_origin.iter().map(|f| Some(crate::FaceSource::Imported { item, face: f + 1, payload_sha256: None, producer: None })).collect();
        let unchecked: Vec<usize> = entry.body.unchecked_faces().into_iter().filter(|f| *f < face_count).collect();
        let body = crate::Body::from_record(brep.clone()).unwrap().with_color(color).with_face_sources(Some(Arc::new(sources)));
        let body = match &paint {
            Some(paint) => body.with_paint(Some(super::body_paint(paint, &face_origin))),
            None => body,
        };
        let body = body.with_unchecked_faces(unchecked.clone());
        records.push(RecordBody {
            name: entry.name.clone(),
            path: vec!["Part".to_string()],
            instance: None,
            color,
            paint,
            hidden: false,
            placement: None,
            brep: Some(brep),
            face_origin,
            mesh: None,
            copy_of: None,
            sheet,
            unchecked_faces: unchecked,
            own_form: None,
        });
        made.push(body);
    }
    (records, made)
}

/// Bodies of different kinds for #27257: a box, a drilled and rounded block, a coloured and
/// painted body, bodies a STEP file of the repository gives, and one placed (lazily moved).
fn imported_parity_bodies() -> Vec<(String, crate::Body)> {
    use solidcore_record::Vec3;
    let mut out: Vec<(String, crate::Body)> = Vec::new();
    let bx = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    out.push(("box".into(), bx.clone()));
    let rounded = crate::fillet(&bx, &[Vec3::new(20.0, 0.0, 0.0), Vec3::new(0.0, 15.0, 0.0)], 2.0).unwrap();
    let tool = crate::cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 4.0, 22.0).unwrap();
    let drilled = crate::boolean(&rounded, &tool, crate::BoolOp::Cut).unwrap().unwrap();
    let tool2 = crate::cylinder(Vec3::new(8.0, 8.0, -1.0), Vec3::Z, 2.0, 22.0).unwrap();
    let drilled = crate::boolean(&drilled, &tool2, crate::BoolOp::Cut).unwrap().unwrap();
    out.push(("drilled_and_rounded".into(), drilled));
    let paint = crate::Paint {
        opacity: 0.75,
        faces: vec![crate::FacePaint { face: 2, color: [0.1, 0.5, 0.9], opacity: 0.5, name: Some("Accent".into()) }],
        name: Some("ShellBlue".into()),
        layer: None,
    };
    out.push(("coloured".into(), bx.clone().with_color(Some([0.2, 0.4, 0.6]))));
    out.push(("painted".into(), bx.clone().with_color(Some([0.9, 0.1, 0.3])).with_paint(Some(paint))));
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-conformance");
    for part in ["plate_100_holes", "grooved_shaft", "washer", "cylinder_nurbs"] {
        let text = std::fs::read_to_string(dir.join(format!("{part}.step"))).unwrap();
        let imp = step_import(&text).unwrap();
        for (i, b) in imp.bodies.into_iter().enumerate().filter(|(_, b)| b.refused.is_none()) {
            out.push((format!("{part}#{i}"), b.body));
        }
    }
    let placed = crate::transform_matrix(&bx, [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, -7.0, 11.0, 1.0]]).unwrap();
    out.push(("placed".into(), placed));
    out
}

/// The record and body made from a body's own record are equal to the bit to what the previous
/// path made, whatever the body (#27257).
#[test]
fn own_record_and_body_is_bit_identical_to_the_double_clone_and_check() {
    let bodies = imported_parity_bodies();
    assert!(bodies.len() >= 8, "{} bodies", bodies.len());
    for (name, src) in &bodies {
        let old_record = src.record().clone();
        let old_body = crate::Body::from_record(old_record.clone()).unwrap();
        let (record, body) = src.own_record_and_body().unwrap();
        assert_eq!(record, old_record, "{name}: record");
        assert_eq!(serde_json::to_string(&record).unwrap(), serde_json::to_string(&old_record).unwrap(), "{name}: record bytes");
        assert_eq!(body.record(), old_body.record(), "{name}: body record");
        assert_eq!(serde_json::to_string(body.record()).unwrap(), serde_json::to_string(old_body.record()).unwrap(), "{name}: body bytes");
        assert_eq!(body.size.to_bits(), old_body.size.to_bits(), "{name}: size");
        assert_eq!(body.holds_kernel_form(), old_body.holds_kernel_form(), "{name}: kernel form");
        assert_eq!((body.color(), body.paint(), body.face_sources(), body.unchecked_faces()), (None, None, None, Vec::new()), "{name}: bare");
        assert_ne!(body.solid_id(), src.solid_id(), "{name}: own allocation");
    }
}

/// `records_from_bodies` gives the same records and bodies as before, colour, paint, face sources
/// and unchecked faces included (#27257).
#[test]
fn records_from_bodies_matches_the_previous_path_exactly() {
    let mut named = imported_parity_bodies();
    // Faces the source body names unchecked travel as before (those inside its face count).
    let (_, last) = named.last().cloned().unwrap();
    named.push(("unchecked".into(), last.with_unchecked_faces(vec![0, 99])));
    let entries: Vec<_> = named.iter().map(|(n, b)| super::NativeRecordBody { name: n.clone(), body: b, issues: Vec::new() }).collect();
    let (old_records, old_bodies) = old_records_from_bodies(&entries);
    let (new_records, imp) = super::records_from_bodies("Part", &entries).unwrap();
    assert_eq!(new_records.bodies.len(), old_records.len());
    for ((name, _), ((new, old), (new_body, old_body))) in
        named.iter().zip(new_records.bodies.iter().zip(&old_records).zip(imp.bodies.iter().map(|i| &i.body).zip(&old_bodies)))
    {
        assert_eq!(new, old, "{name}: RecordBody");
        assert_eq!(serde_json::to_string(new).unwrap(), serde_json::to_string(old).unwrap(), "{name}: RecordBody bytes");
        assert_eq!(new_body.record(), old_body.record(), "{name}: record");
        assert_eq!(new_body.size.to_bits(), old_body.size.to_bits(), "{name}: size");
        assert_eq!(new_body.color(), old_body.color(), "{name}: colour");
        assert_eq!(new_body.paint(), old_body.paint(), "{name}: paint");
        assert_eq!(new_body.face_sources(), old_body.face_sources(), "{name}: face sources");
        assert_eq!(new_body.unchecked_faces(), old_body.unchecked_faces(), "{name}: unchecked faces");
    }
}

/// Counts, not times: before, a ready body's import cloned its record twice and checked it once;
/// now it clones twice (the record and the body are two owners) and checks nothing again. A body
/// whose record is not ready is checked as before (#27257).
#[test]
fn records_from_bodies_checks_a_ready_record_once_not_again() {
    let bodies = imported_parity_bodies();
    let mut ready = 0;
    for (name, src) in &bodies {
        let entries = [super::NativeRecordBody { name: name.clone(), body: src, issues: Vec::new() }];
        crate::body::path_counts::take();
        let _ = old_records_from_bodies(&entries);
        let before = crate::body::path_counts::take();
        let _ = super::records_from_bodies("Part", &entries).unwrap();
        let after = crate::body::path_counts::take();
        assert_eq!(before, (1, 2), "{name}: before (record checks, record clones)");
        if matches!(src.record, crate::body::RecordCell::Ready(_)) {
            assert_eq!(after, (0, 2), "{name}: after");
            ready += 1;
        } else {
            assert_eq!(after, (1, 2), "{name}: a record not ready is checked as before");
        }
    }
    assert!(ready >= 8 && ready < bodies.len(), "{ready} ready of {}", bodies.len());
}

/// A and B: the old path and the new one on the same bodies, times printed (profiling profile,
/// never release). `cargo test -p solidcraft-kernel --lib --profile profiling -- --ignored
/// import_path_bench --nocapture`
#[test]
#[ignore = "bench: prints times"]
fn import_path_bench() {
    let bodies = imported_parity_bodies();
    let ready: Vec<_> = bodies.iter().filter(|(_, b)| matches!(b.record, crate::body::RecordCell::Ready(_))).collect();
    let rounds = 200;
    let time = |f: &dyn Fn(&crate::Body)| {
        let mut per_round = Vec::new();
        for _ in 0..rounds {
            let t = std::time::Instant::now();
            for (_, b) in &ready {
                f(b);
            }
            per_round.push(t.elapsed().as_secs_f64() * 1e3);
        }
        per_round.sort_by(f64::total_cmp);
        per_round[per_round.len() / 2]
    };
    for pass in 0..2 {
        let a = time(&|b| {
            let r = b.record().clone();
            std::hint::black_box((r.clone(), crate::Body::from_record(r).unwrap()));
        });
        let n = time(&|b| {
            std::hint::black_box(b.own_record_and_body().unwrap());
        });
        println!(
            "pass {pass}: A (clone, clone, check) {a:.3} ms  B (clone, clone) {n:.3} ms  per round of {} bodies, median of {rounds}",
            ready.len()
        );
    }
}

#[test]
fn native_records_from_bodies_preserve_body_issues_across_json_reload_without_flagging_healthy_bodies() {
    use solidcore_record::Vec3;
    let healthy = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let needs_repair = crate::box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let open_shell = crate::box_solid(Vec3::new(40.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();

    let needs_detail = "solid 'Bracket': needs repair before it can be modelled: SMLib's check fails it: SmBSplineCurve::Test #13";
    let open_detail = "solid 'Shell': imported as an open body (the shell is not closed)";
    let left_detail = "solid 'Shell': left out: face #2: degenerate";

    let inputs = [
        super::NativeRecordBody { name: "Healthy".into(), body: &healthy, issues: Vec::new() },
        super::NativeRecordBody {
            name: "BracketRenamed".into(),
            body: &needs_repair,
            issues: vec![super::ImportIssue {
                kind: super::IssueKind::NeedsRepair,
                item: Some(99),
                part: "Bracket".into(),
                paths: Vec::new(),
                faces: 0,
                times: 1,
                detail: needs_detail.into(),
            }],
        },
        super::NativeRecordBody {
            name: "Shell".into(),
            body: &open_shell,
            issues: vec![
                super::ImportIssue {
                    kind: super::IssueKind::OpenBody,
                    item: Some(100),
                    part: "Shell".into(),
                    paths: Vec::new(),
                    faces: 0,
                    times: 1,
                    detail: open_detail.into(),
                },
                super::ImportIssue {
                    kind: super::IssueKind::FaceLeftOut,
                    item: Some(100),
                    part: "Shell".into(),
                    paths: Vec::new(),
                    faces: 1,
                    times: 1,
                    detail: left_detail.into(),
                },
            ],
        },
    ];

    let (records, imp) = super::records_from_bodies("Subasm", &inputs).unwrap();
    assert_eq!(imp.warnings, vec![needs_detail, open_detail, left_detail]);
    assert_eq!(imp.report.issues.len(), 3);
    assert_eq!(imp.report.issues[0].item, Some(2));
    assert_eq!(imp.report.issues[0].kind, super::IssueKind::NeedsRepair);
    assert_eq!(imp.report.issues[1].item, Some(3));
    assert_eq!(imp.report.issues[1].kind, super::IssueKind::OpenBody);
    assert_eq!(imp.report.issues[2].item, Some(3));
    assert_eq!((imp.report.issues[2].kind, imp.report.issues[2].faces), (super::IssueKind::FaceLeftOut, 1));

    // JSON round-trip and cold records_import_shared preserve identical issues and clean warnings
    // without touching SMLib.
    let decoded: ImportRecords = serde_json::from_str(&records_text(&records).unwrap()).unwrap();
    let cold = super::records_import_shared(&decoded).unwrap();
    assert_eq!(cold.warnings, imp.warnings);
    assert_eq!(cold.report, imp.report);
    assert!(cold.bodies.iter().all(|b| !b.body.holds_kernel_form()));
    // Healthy body (item 1) has no issues attached.
    assert!(!cold.report.issues.iter().any(|i| i.item == Some(1)));

    // `records_noted` keeps decoded body issues and appends file notes cleanly.
    let file_note = "declared volume differs by 1%".to_string();
    let (noted_records, noted_imp) = records_noted(decoded, &cold, vec![file_note.clone()]).unwrap();
    let reloaded_noted = records_import(&noted_records).unwrap();
    assert_eq!(reloaded_noted.warnings, noted_imp.warnings);
    assert_eq!(reloaded_noted.report, noted_imp.report);
    assert_eq!(reloaded_noted.report.issues.len(), 4);
    assert_eq!(reloaded_noted.report.issues[3].kind, super::IssueKind::File);
    assert_eq!(reloaded_noted.report.issues[3].detail, file_note);
}

/// A box record whose first edge is a polyline of `points` points, an item each. `at` places point
/// `i` of the edge that runs from `a` to `b`.
fn box_with_dense_edge(points: usize, at: impl Fn(usize, [f64; 3], [f64; 3]) -> [f64; 3]) -> ImportRecords {
    use solidcore_record::Vec3;
    let bx = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let input = super::NativeRecordBody { name: "Dense".into(), body: &bx, issues: Vec::new() };
    let (records, _) = super::records_from_bodies("Dense", &[input]).unwrap();
    let mut records: ImportRecords = (*records).clone();
    let brep = records.bodies[0].brep.as_mut().unwrap();
    let [a, b] = brep.edges[0].vertices.map(|v| brep.vertices[v as usize].point);
    let [old0, old1] = brep.edges[0].interval;
    // A polyline's parameter counts its segments, and each pcurve runs on its edge's interval.
    let last = (points - 1) as f64;
    for u in brep.edges[0].uses.clone() {
        let brep::Loop::Edges { edges } = &mut brep.faces[u.face as usize].loops[u.r#loop as usize] else { panic!("an edge loop") };
        let (brep::Curve2::Spline { knots, .. } | brep::Curve2::RationalSpline { knots, .. }) = &mut *edges[u.position as usize].pcurve;
        knots.iter_mut().for_each(|k| *k = (*k - old0) / (old1 - old0) * last);
    }
    brep.edges[0].curve = brep::Curve::Polyline { points: (0..points).map(|i| at(i, a, b)).collect() };
    brep.edges[0].interval = [0.0, last];
    records
}

#[test]
fn a_record_past_the_fixed_item_cap_reads_when_its_size_pays_for_it() {
    // A body the kernel built can hold more items than the fixed cap on a record from outside it.
    // SolidCraft writes its record, so it should read it back: the cap rises with the length of
    // the records as SolidCraft writes them.
    let n = brep::MAX_ITEMS;
    let records = box_with_dense_edge(n, |i, a, b| std::array::from_fn(|k| a[k] + (b[k] - a[k]) * (i as f64 / (n - 1) as f64)));
    assert!(records.bodies[0].brep.as_ref().unwrap().validate().is_err(), "past the fixed cap");
    let bytes = records_digest(&records).unwrap().bytes as u64;
    assert!(brep::item_limit(bytes) > n + 1000, "{bytes} bytes pay for the record");
    let imp = records_import(&records).unwrap();
    assert_eq!(imp.warnings, Vec::<String>::new());
    assert_eq!(imp.bodies.len(), 1);
    assert_eq!(imp.bodies[0].body.record().faces.len(), 6);
    assert!((measure(&imp.bodies[0].body).unwrap().volume - 6000.0).abs() < 1e-6);
}

#[test]
fn a_record_with_more_items_than_its_size_pays_for_is_refused() {
    // Points as short as SolidCraft writes them, 14 bytes an item where the cap charges 16: the
    // records as written again do not pay for a raised cap, and the body is refused before
    // anything is built.
    let n = brep::MAX_ITEMS;
    let records = box_with_dense_edge(n, |i, _, _| [if i % 2 == 0 { 0.0 } else { 1.0 }, 0.0, 0.0]);
    let bytes = records_digest(&records).unwrap().bytes as u64;
    assert_eq!(brep::item_limit(bytes), brep::MAX_ITEMS, "{bytes} bytes keep the floor");
    let imp = records_import(&records).unwrap();
    assert!(imp.bodies.is_empty());
    assert!(imp.warnings.iter().any(|w| w.contains("too large")), "{:?}", imp.warnings);
}

/// A body of a kernel that has a record to give, and whose own form can't be written: writing it
/// panics, or is cancelled.
#[derive(Debug)]
struct Unwritable {
    record: Brep,
    cancelled: bool,
}

impl solidcraft_kernel_api::HeldBody for Unwritable {
    fn backend(&self) -> solidcraft_kernel_api::BackendId {
        solidcraft_kernel_api::BackendId("unwritable")
    }
    fn export(&self) -> Result<solidcraft_kernel_api::Exported, solidcraft_kernel_api::BackendError> {
        Ok(solidcraft_kernel_api::Exported { record: self.record.clone(), history: None })
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn write_form(&self) -> Option<Result<solidcraft_kernel_api::KernelForm, solidcraft_kernel_api::BackendError>> {
        assert!(self.cancelled, "this form can't be written");
        Some(Err(solidcraft_kernel_api::BackendError::Cancelled("the form".into())))
    }
}

#[derive(Debug)]
struct UnwritableKernel;

impl solidcraft_kernel_api::HeldKernel for UnwritableKernel {
    fn backend(&self) -> solidcraft_kernel_api::BackendId {
        solidcraft_kernel_api::BackendId("unwritable")
    }
}

/// A body is kept in its kernel's own form only in work held to that kernel. On the program's route,
/// and in work held to solidcore, it is kept as its record and its form is never asked for. A kernel
/// that panics writing its form is an error naming the body; a Cancel stays a Cancel.
#[test]
fn a_body_is_kept_in_its_kernels_form_only_in_that_kernels_work() {
    use solidcraft_kernel_api::asked::WorkKernel;
    let block = crate::box_solid(solidcore_record::Vec3::new(0.0, 0.0, 0.0), solidcore_record::Vec3::new(1.0, 2.0, 3.0)).unwrap();
    let held = |cancelled| crate::Body::held(std::sync::Arc::new(Unwritable { record: block.record().clone(), cancelled }));
    let kept_as =
        |body: &crate::Body| super::records_from_bodies("Part", &[super::NativeRecordBody { name: "Block".into(), body, issues: Vec::new() }]);
    let (body, stopped) = (held(false), held(true));
    let keep = || kept_as(&body);
    for (what, kept) in [("the program's route", keep()), ("solidcore's work", WorkKernel::solidcore().run(keep))] {
        let (records, _) = kept.unwrap_or_else(|e| panic!("{what}: {e}"));
        let kept = &records.bodies[0];
        assert_eq!((kept.brep.as_ref().map(|brep| brep.faces.len()), kept.own_form.is_some()), (Some(6), false), "{what}");
    }
    let its = WorkKernel::only(std::sync::Arc::new(UnwritableKernel));
    let cancelled = its.run(|| kept_as(&stopped)).err();
    assert!(matches!(cancelled, Some(crate::KernelError::Stopped(_))), "{cancelled:?}");
    let refused = its.run(keep).err().map(|e| e.to_string());
    assert!(refused.as_ref().is_some_and(|why| why.contains("Block") && why.contains("keep a body")), "{refused:?}");
}
