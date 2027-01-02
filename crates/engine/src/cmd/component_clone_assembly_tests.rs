#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use cad_values::Vec3;
use solidcraft_doc::joints::{Coupling, Joint, JointKind, MotionLink, NamedOrigin, Size, Snap, XRef};
use solidcraft_doc::motion::{ContactSet, ExplodedView, MotionStudy, StudyKey};
use solidcraft_doc::{IDENTITY, Occurrence};

fn at(occurrence: u64) -> JointOrigin {
    JointOrigin::new(occurrence, Snap::Point { point: Vec3::ZERO, z: None, x: None, slot_faces: None })
}

#[test]
fn copied_flat_chamfer_seat_keeps_the_wall_end_and_walk() {
    let source = JointOrigin::new(
        1,
        Snap::CircleCenter {
            pick: Vec3::new(23.3, 15.0, 18.0),
            face: Some("F10:bore:side:0".into()),
            end: Some("F1:top".into()),
            past_chamfer: true,
            x: None,
        },
    );
    let copied = origin(&source, &BTreeMap::from([(1, 101)]), &BTreeMap::from([(1, 11), (10, 110)]), &BTreeMap::new(), &Document::default()).unwrap();
    assert_eq!(copied.occurrence, 101);
    assert!(matches!(
        copied.snap,
        Snap::CircleCenter { face: Some(face), end: Some(end), past_chamfer: true, .. }
            if face == "F110:bore:side:0" && end == "F11:top"
    ));
}

#[test]
fn secondary_construction_axis_clone_remaps_the_feature_identity() {
    let source = JointOrigin::new(
        1,
        Snap::Plane {
            plane: Box::new(solidcraft_doc::PlaneRef::Origin { name: "XY".into() }),
            pick: None,
            x: Some(serde_json::from_value(solidcraft_derive::json!({"reference": {"type": "construction", "feature": 17}})).unwrap()),
        },
    );
    let doc = Document::default();
    let copied = origin(&source, &BTreeMap::from([(1, 101)]), &BTreeMap::from([(17, 117)]), &BTreeMap::new(), &doc).unwrap();
    let wire = serde_json::to_value(&copied).unwrap();
    assert_eq!(wire["snap"]["x"]["reference"]["feature"], 117);
    assert!(origin(&source, &BTreeMap::from([(1, 101)]), &BTreeMap::new(), &BTreeMap::new(), &doc).is_none());
}

#[test]
fn round_axis_clone_remaps_face_and_qualified_body() {
    use solidcraft_doc::{construct::GeoRef, joints::AxisRef};

    let source = JointOrigin::new(
        1,
        Snap::Axis {
            axis: Box::new(AxisRef::geo(GeoRef::Face { at: Vec3::ZERO, name: Some("F10:side".into()), body: Some("SourceBody".into()) })),
            pick: None,
            x: None,
        },
    );
    let doc = Document::default();
    let occurrences = BTreeMap::from([(1, 101)]);
    let features = BTreeMap::from([(10, 110)]);
    let bodies = BTreeMap::from([("SourceBody".into(), "CopiedBody".into())]);
    let copied = origin(&source, &occurrences, &features, &bodies, &doc).unwrap();
    let Snap::Axis { axis, .. } = copied.snap else { panic!("expected axis") };
    assert_eq!(*axis, AxisRef::geo(GeoRef::Face { at: Vec3::ZERO, name: Some("F110:side".into()), body: Some("CopiedBody".into()) }));
    assert!(origin(&source, &occurrences, &features, &BTreeMap::new(), &doc).is_none());
}

#[test]
fn round_axis_clone_remaps_named_circular_edge_and_refuses_an_uncopied_edge() {
    use solidcraft_doc::{construct::GeoRef, joints::AxisRef};
    let source = JointOrigin::new(
        1,
        Snap::Axis { axis: Box::new(AxisRef::geo(GeoRef::Edge { at: Vec3::ZERO, name: Some("F10:rim".into()) })), pick: None, x: None },
    );
    let doc = Document::default();
    let occurrences = BTreeMap::from([(1, 101)]);
    let features = BTreeMap::from([(10, 110)]);
    let copied = origin(&source, &occurrences, &features, &BTreeMap::new(), &doc).unwrap();
    let Snap::Axis { axis, .. } = copied.snap else { panic!("expected axis") };
    assert_eq!(*axis, AxisRef::geo(GeoRef::Edge { at: Vec3::ZERO, name: Some("F110:rim".into()) }));
    assert!(origin(&source, &occurrences, &BTreeMap::new(), &BTreeMap::new(), &doc).is_none());
}

fn joint(id: u64, a: u64, b: u64) -> Joint {
    Joint {
        id,
        name: format!("Joint{id}"),
        kind: JointKind::Revolute,
        a: at(a),
        b: at(b),
        values: vec![0.25],
        limits: vec![Some((-1.0, 1.0))],
        flip: true,
        offset: 2.0,
        angle: 0.1,
        suppressed: false,
        exprs: Default::default(),
        offset_xy: [3.0, -4.0],
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
        dynamics: Vec::new(),
        reverse: false,
    }
}

fn occurrence(id: u64) -> Occurrence {
    Occurrence {
        id,
        component: id,
        parent: 0,
        name: format!("Occurrence{id}"),
        transform: IDENTITY,
        base_transform: None,
        grounded: false,
        expressed_moves: Vec::new(),
        bom_type: None,
    }
}

fn documents() -> (Document, Document) {
    let mut source = Document { occurrences: [1, 2, 8, 9].map(occurrence).to_vec(), ..Document::default() };
    source.assembly.joints = vec![joint(1, 1, 2), joint(2, 1, 2), joint(3, 2, 9), joint(4, 8, 9)];
    source.assembly.origins = vec![
        NamedOrigin {
            name: "Typed origin".into(),
            origin: JointOrigin::new(
                1,
                Snap::FaceCenter {
                    pick: Vec3::new(1.0, 2.0, 3.0),
                    face: Some("F1:start@F10.2".into()),
                    x: Some(XRef::Face { face: "F10:side".into(), pick: None }),
                    mesh_centre: false,
                },
            ),
            export_frame: false,
        },
        NamedOrigin {
            name: "Foreign geometry".into(),
            origin: JointOrigin::new(
                1,
                Snap::CircleCenter { pick: Vec3::ZERO, face: Some("F99:end".into()), end: None, past_chamfer: false, x: None },
            ),
            export_frame: false,
        },
        NamedOrigin { name: "Outside".into(), origin: at(9), export_frame: false },
    ];
    source.assembly.links = vec![
        MotionLink { a: 1, ia: 0, b: 2, ib: 0, ratio: -2.0, offset: 0.3, coupling: None, lift: Vec::new(), carried_cam: false, offset_expr: None },
        MotionLink { a: 1, ia: 0, b: 3, ib: 0, ratio: 1.0, offset: 0.0, coupling: None, lift: Vec::new(), carried_cam: false, offset_expr: None },
    ];
    source.assembly.contact_sets = vec![
        ContactSet { id: 1, name: "Internal contact".into(), occurrences: vec![1, 2], suppressed: true },
        ContactSet { id: 2, name: "Cross contact".into(), occurrences: vec![1, 9], suppressed: false },
    ];
    let key = |joint| StudyKey { joint, index: 0, points: vec![(0.0, 0.0), (10.0, 0.5)], exprs: Vec::new(), easings: Vec::new(), curves: Vec::new() };
    source.assembly.studies = vec![
        MotionStudy { id: 3, name: "Internal study".into(), steps: 10, keys: vec![key(1), key(2)], configs: Vec::new(), params: Vec::new() },
        MotionStudy { id: 4, name: "Cross study".into(), steps: 10, keys: vec![key(1), key(3)], configs: Vec::new(), params: Vec::new() },
    ];
    source.assembly.exploded = vec![
        ExplodedView { id: 5, name: "Internal explode".into(), moves: vec![(1, Vec3::X * 10.0), (2, Vec3::Y * 20.0)] },
        ExplodedView { id: 6, name: "Cross explode".into(), moves: vec![(1, Vec3::X), (9, Vec3::Y)] },
    ];
    let mut destination = source.clone();
    destination.occurrences.extend([101, 102].map(occurrence));
    (source, destination)
}

#[test]
fn secondary_alignment_hole_axis_clone_remaps_cylinder_face_and_occurrence() {
    use solidcraft_doc::joints::AlignmentRef;
    let (mut source, mut destination) = documents();
    source.assembly.joints[0].a.snap = Snap::FaceCenter {
        pick: Vec3::ZERO,
        face: Some("F1:top".into()),
        x: Some(XRef::Reference { reference: AlignmentRef::Cylinder { name: "F10:bore:side:0".into() }, reverse: true }),
        mesh_centre: false,
    };
    clone_assembly(&mut destination, &source, &BTreeMap::from([(1, 101), (2, 102)]), &BTreeMap::from([(1, 11), (10, 110)]), &BTreeMap::new())
        .unwrap();
    let a = &destination.assembly.joints[4].a;
    assert_eq!(a.occurrence, 101);
    assert!(
        matches!(&a.snap,Snap::FaceCenter{x:Some(XRef::Reference{reference:AlignmentRef::Cylinder{name},reverse:true}),..} if name=="F110:bore:side:0")
    );
}

#[test]
fn secondary_alignment_circle_center_clone_remaps_both_rim_identities() {
    use solidcraft_doc::joints::AlignmentRef;
    let (mut source, mut destination) = documents();
    source.assembly.joints[0].a.snap = Snap::FaceCenter {
        pick: Vec3::ZERO,
        face: Some("F1:top".into()),
        x: Some(XRef::Reference {
            reference: serde_json::from_value::<AlignmentRef>(
                solidcraft_derive::json!({"type":"circle_center","name":"F10:bore:side:0","end":"F1:top"}),
            )
            .unwrap(),
            reverse: true,
        }),
        mesh_centre: false,
    };
    clone_assembly(&mut destination, &source, &BTreeMap::from([(1, 101), (2, 102)]), &BTreeMap::from([(1, 11), (10, 110)]), &BTreeMap::new())
        .unwrap();
    let a = &destination.assembly.joints[4].a;
    assert_eq!(a.occurrence, 101);
    assert!(
        matches!(&a.snap,Snap::FaceCenter{x:Some(XRef::Reference{reference:AlignmentRef::CircleCenter(rim),reverse:true}),..} if rim.name=="F110:bore:side:0" && rim.end=="F11:top")
    );
}

#[test]
fn internal_relationships_receive_independent_ids_and_remapped_typed_references() {
    let (source, mut destination) = documents();
    destination.next_id = 1000;
    let report =
        clone_assembly(&mut destination, &source, &BTreeMap::from([(1, 101), (2, 102)]), &BTreeMap::from([(1, 11), (10, 110)]), &BTreeMap::new())
            .unwrap();
    let a = &destination.assembly;
    assert_eq!(a.joints.len(), 6);
    assert_eq!((a.joints[4].id, a.joints[5].id), (1000, 1001));
    assert_eq!((a.joints[4].a.occurrence, a.joints[4].b.occurrence), (101, 102));
    assert_eq!(a.joints[4].values, source.assembly.joints[0].values);
    assert_eq!(a.joints[4].limits, source.assembly.joints[0].limits);
    assert_eq!(a.joints[4].offset_xy, source.assembly.joints[0].offset_xy);
    assert_eq!(a.joints[4].name, "Joint1 (2)");
    assert_eq!(a.origins.len(), 4);
    // Its x reference's face is the copy's too.
    assert!(matches!(&a.origins[3].origin.snap, Snap::FaceCenter { face: Some(face), x: Some(XRef::Face { face: x, .. }), .. }
        if face == "F11:start@F110.2" && x == "F110:side"));
    assert_eq!((a.links[2].a, a.links[2].b, a.links[2].ratio), (1000, 1001, -2.0));
    assert_eq!(a.contact_sets[2].id, 1002);
    assert_eq!(a.contact_sets[2].occurrences, vec![101, 102]);
    assert!(a.contact_sets[2].suppressed);
    assert_eq!(a.studies[2].id, 1003);
    assert_eq!(a.studies[2].keys.iter().map(|k| k.joint).collect::<Vec<_>>(), vec![1000, 1001]);
    assert_eq!(a.exploded[2].id, 1004);
    assert_eq!(destination.next_id, 1005);
    assert_eq!(a.exploded[2].moves, vec![(101, Vec3::X * 10.0), (102, Vec3::Y * 20.0)]);
    assert_eq!(report.len(), 6);
    for kind in ["joint origin", "joint `Joint3`", "motion link", "contact set", "motion study", "exploded view"] {
        assert!(report.iter().any(|m| m.contains(kind)), "{kind}: {report:?}");
    }
    assert!(!report.iter().any(|m| m.contains("Outside") || m.contains("Joint4")));
    assert_eq!(destination.assembly.joints[..4], source.assembly.joints);
    destination.assembly.joints[4].values[0] = 0.75;
    assert_eq!(source.assembly.joints[0].values[0], 0.25);
}

#[test]
fn secondary_alignment_copy_remaps_face_names_and_keeps_independent_inversion() {
    let (mut source, mut destination) = documents();
    source.assembly.joints[0].a.snap = Snap::FaceCenter {
        pick: Vec3::ZERO,
        face: Some("F1:top".into()),
        x: Some(XRef::Planar { planar_face: "F10:side".into(), reverse: true }),
        mesh_centre: false,
    };
    clone_assembly(&mut destination, &source, &BTreeMap::from([(1, 101), (2, 102)]), &BTreeMap::from([(1, 11), (10, 110)]), &BTreeMap::new())
        .unwrap();
    assert!(matches!(&destination.assembly.joints[4].a.snap,
        Snap::FaceCenter { face: Some(face), x: Some(XRef::Planar { planar_face, reverse: true }), .. }
        if face=="F11:top" && planar_face=="F110:side"));
    assert_eq!(source.assembly.joints[0].a.snap.face_names(), [&"F1:top".to_string(), &"F10:side".to_string()]);
}

#[test]
fn secondary_alignment_feedback_copy_remaps_construction_and_sketch_author_features() {
    use solidcraft_doc::joints::AlignmentRef;
    for reference in [AlignmentRef::Construction { feature: 10 }, AlignmentRef::SketchLine { sketch: 10, curve: "l1".into() }] {
        let (mut source, mut destination) = documents();
        source.assembly.joints[0].a.snap = Snap::FaceCenter {
            pick: Vec3::ZERO,
            face: Some("F1:top".into()),
            x: Some(XRef::Reference { reference, reverse: true }),
            mesh_centre: false,
        };
        clone_assembly(&mut destination, &source, &BTreeMap::from([(1, 101), (2, 102)]), &BTreeMap::from([(1, 11), (10, 110)]), &BTreeMap::new())
            .unwrap();
        let Snap::FaceCenter { x: Some(XRef::Reference { reference, reverse: true }), .. } = &destination.assembly.joints[4].a.snap else { panic!() };
        assert!(matches!(reference, AlignmentRef::Construction { feature: 110 } | AlignmentRef::SketchLine { sketch: 110, .. }));
    }
}

/// A gear's picked round face is on the copy's occurrence and face; one picked on geometry the
/// copy doesn't have is reported, not pointed back at the original.
#[test]
fn copied_gears_take_their_picked_faces_along() {
    let (mut source, _) = documents();
    let circle = |face: &str| {
        Size::Circle(JointOrigin::new(
            1,
            Snap::CircleCenter { pick: Vec3::X, face: Some(face.into()), end: Some("F1:top".into()), past_chamfer: false, x: None },
        ))
    };
    let gear = |ra| Coupling::Gear { ra, rb: Size::Length(5.0), internal: false, reverse: false };
    source.assembly.links = vec![
        MotionLink {
            a: 1,
            ia: 0,
            b: 2,
            ib: 0,
            ratio: -2.0,
            offset: 0.0,
            coupling: Some(gear(circle("F1:side"))),
            lift: Vec::new(),
            carried_cam: false,
            offset_expr: None,
        },
        MotionLink {
            a: 2,
            ia: 0,
            b: 1,
            ib: 0,
            ratio: -0.5,
            offset: 0.0,
            coupling: Some(gear(circle("F99:side"))),
            lift: Vec::new(),
            carried_cam: false,
            offset_expr: None,
        },
    ];
    let mut destination = source.clone();
    destination.occurrences.extend([101, 102].map(occurrence));
    let report =
        clone_assembly(&mut destination, &source, &BTreeMap::from([(1, 101), (2, 102)]), &BTreeMap::from([(1, 11), (10, 110)]), &BTreeMap::new())
            .unwrap();
    let copied = destination.assembly.links.get(2).and_then(|l| l.coupling.clone());
    let Some(Coupling::Gear { ra: Size::Circle(o), .. }) = copied else { panic!("{:?}", destination.assembly.links) };
    assert!(
        o.occurrence == 101 && matches!(&o.snap, Snap::CircleCenter { face: Some(f), end: Some(e), .. } if f == "F11:side" && e == "F11:top"),
        "{o:?}"
    );
    assert_eq!(destination.assembly.links.len(), 3, "the gear on foreign geometry stays behind");
    assert!(report.iter().any(|m| m.contains("motion link")), "{report:?}");
}

#[test]
fn naming_remaps_exact_tokens_unicode_and_legacy_body_identity() {
    let features = BTreeMap::from([(1, 21), (10, 30)]);
    let bodies = BTreeMap::from([("Wheel: inner".into(), "Wheel copy: inner".into())]);
    assert_eq!(face_name("F1:blend:F10:start@F1.3", &features, &bodies).as_deref(), Some("F21:blend(F30:start@F21.3)"));
    assert_eq!(face_name("F1:side:曲線F10", &features, &bodies).as_deref(), Some("F21:side:曲線F10"));
    assert_eq!(face_name("F1:side:F100.7", &features, &bodies).as_deref(), Some("F21:side:F100.7"));
    assert_eq!(face_name("Wheel: inner:face:7", &features, &bodies).as_deref(), Some("Wheel copy: inner:face:7"));
    assert!(face_name("F100:start", &features, &bodies).is_none());
    assert!(face_name("F1:start@F99.1", &features, &bodies).is_none());
    assert!(face_name("Foreign:face:0", &features, &bodies).is_none());
    assert!(face_name("Foreign:face:0@F1.1", &features, &bodies).is_none());
    // A piece's faces around it are copied too; one from a feature not copied stays.
    assert_eq!(face_name("F1:top#[F1:side:l2,F10:side:l2]", &features, &bodies).as_deref(), Some("F21:top#[F21:side:l2,F30:side:l2]"));
    assert_eq!(face_name("F1:top#[F99:x]", &features, &bodies).as_deref(), Some("F21:top#[F99:x]"));
    let bodies = BTreeMap::from([("F1:Housing".into(), "F1:Housing (copy)".into())]);
    assert_eq!(face_name("F1:Housing:face:0@F10.1", &features, &bodies).as_deref(), Some("F1:Housing (copy):face:0@F30.1"));
}

#[test]
fn malformed_maps_identifier_exhaustion_and_aggregate_budgets_are_atomic() {
    let (source, destination) = documents();
    let mut cases = Vec::new();
    cases.push((source.clone(), destination.clone(), BTreeMap::from([(1, 101), (2, 101)])));
    cases.push((source.clone(), destination.clone(), BTreeMap::from([(1, 999)])));
    let mut overflow = destination.clone();
    overflow.assembly.joints[0].id = u64::MAX;
    cases.push((source.clone(), overflow, BTreeMap::from([(1, 101), (2, 102)])));
    let mut oversized = source.clone();
    oversized.assembly.contact_sets[0].occurrences = vec![1; MAX_REFERENCES + 1];
    cases.push((oversized, destination.clone(), BTreeMap::from([(1, 101), (2, 102)])));
    let mut invalid = source.clone();
    invalid.assembly.links[0].ratio = f64::NAN;
    cases.push((invalid, destination, BTreeMap::from([(1, 101), (2, 102)])));
    for (source, mut destination, occurrences) in cases {
        let before = destination.clone();
        assert!(clone_assembly(&mut destination, &source, &occurrences, &BTreeMap::from([(1, 11), (10, 110)]), &BTreeMap::new()).is_err());
        assert_eq!(destination, before);
    }
}

#[test]
fn second_copy_has_unique_names_and_keeps_global_contact_switches_unchanged() {
    let (source, mut destination) = documents();
    destination.assembly.contact_enabled = true;
    destination.assembly.contact_all = true;
    let features = BTreeMap::from([(1, 11), (10, 110)]);
    clone_assembly(&mut destination, &source, &BTreeMap::from([(1, 101), (2, 102)]), &features, &BTreeMap::new()).unwrap();
    destination.occurrences.extend([201, 202].map(occurrence));
    clone_assembly(&mut destination, &source, &BTreeMap::from([(1, 201), (2, 202)]), &features, &BTreeMap::new()).unwrap();
    assert_eq!(destination.assembly.joints[6].name, "Joint1 (3)");
    assert!(destination.assembly.contact_enabled && destination.assembly.contact_all);
    let names: BTreeSet<&str> = destination.assembly.origins.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names.len(), destination.assembly.origins.len());
}

#[test]
fn paste_new_internal_motion_study_drives_only_the_copied_assembly_and_reopens() {
    use serde_json::Value;
    use solidcraft_derive::json;
    fn run(s: &mut crate::Session, command: &str, params: Value) -> Value {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
    }
    let mut s = crate::Session::default();
    let parent = run(&mut s, "component.create", json!({"name":"Mechanism"}))["component"].as_u64().unwrap();
    let fixed = run(&mut s, "component.create", json!({"name":"Support"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"SupportBox"}));
    run(&mut s, "occurrence.ground", json!({"occurrence":fixed,"grounded":true}));
    run(&mut s, "component.activate", json!({"component":parent}));
    let moving = run(&mut s, "component.create", json!({"name":"Carriage"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[0,0,5],"body_name":"CarriageBox"}));
    run(&mut s, "joint.origin", json!({"name":"Support origin","occurrence":fixed,"point":[0,0,0]}));
    let source_joint = run(&mut s, "joint.as_built", json!({"type":"slider","a":fixed,"b":moving,"name":"Rail"}))["joint"].as_u64().unwrap();
    run(&mut s, "contact.create", json!({"name":"Internal contact","occurrences":[fixed,moving]}));
    run(&mut s, "motion.study", json!({"name":"Travel","steps":10,"keys":[{"joint":source_joint,"points":[[0,0],[10,6]]}]}));
    run(
        &mut s,
        "explode.create",
        json!({"name":"Exploded mechanism","moves":[{"occurrence":fixed,"translate":[10,0,0]},{"occurrence":moving,"translate":[0,10,0]}]}),
    );
    let original = s.doc.occurrences.iter().find(|o| o.id == moving).unwrap().transform;
    run(&mut s, "component.activate", json!({"component":"root"}));
    let result = run(&mut s, "component.paste_new", json!({"component":parent,"translate":[20,0,0]}));
    assert_eq!(result["notices"], json!([]));
    assert_eq!(s.doc.assembly.joints.len(), 2);
    assert_eq!(s.doc.assembly.origins.len(), 2);
    assert_eq!(s.doc.assembly.contact_sets.len(), 2);
    assert_eq!(s.doc.assembly.exploded.len(), 2);
    let copied_joint = s.doc.assembly.joints.iter().find(|j| j.name == "Rail (2)").unwrap().id;
    let copied_moving = s.doc.assembly.joints.iter().find(|j| j.id == copied_joint).unwrap().b.occurrence;
    assert_ne!(copied_moving, moving);
    run(&mut s, "motion.play", json!({"study":"Travel (2)","step":10}));
    assert_eq!(s.doc.assembly.joints.iter().find(|j| j.id == source_joint).unwrap().values, vec![0.0]);
    assert_eq!(s.doc.assembly.joints.iter().find(|j| j.id == copied_joint).unwrap().values, vec![6.0]);
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == moving).unwrap().transform, original);
    let reopened = Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.assembly, s.doc.assembly);
    assert!(reopened.assembly.studies.iter().any(|m| m.name == "Travel (2)" && m.keys[0].joint == copied_joint));
}

/// A motion link whose offset follows a parameter keeps following it when its assembly is copied
/// within the design (the parameters are the same), and is copied with the offset as a number
/// into another design, whose parameter of the same name is another one (#34095).
#[test]
fn a_copied_motion_link_offset_follows_a_parameter_only_in_its_own_design() {
    use serde_json::Value;
    use solidcraft_derive::json;
    fn run(s: &mut crate::Session, command: &str, params: Value) -> Value {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
    }
    let mut s = crate::Session::default();
    run(&mut s, "parameters.add", json!({"name":"Phase","expression":"10 mm"}));
    let made = run(&mut s, "component.create", json!({"name":"Mechanism"}));
    let (parent, placed) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let fixed = run(&mut s, "component.create", json!({"name":"Support"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"SupportBox"}));
    run(&mut s, "occurrence.ground", json!({"occurrence":fixed,"grounded":true}));
    for (name, z) in [("Driver", 5), ("Follower", 10)] {
        run(&mut s, "component.activate", json!({"component":parent}));
        let moving = run(&mut s, "component.create", json!({"name":name}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[0,0,z],"body_name":format!("{name}Box")}));
        run(&mut s, "joint.as_built", json!({"type":"slider","a":fixed,"b":moving,"name":format!("{name} rail")}));
    }
    run(&mut s, "joint.motion_link", json!({"a":"Driver rail","b":"Follower rail","ratio":1,"offset":"Phase"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    assert_eq!((s.doc.assembly.links[0].offset, s.doc.assembly.links[0].offset_expr.as_deref()), (10.0, Some("Phase")));
    // Another design with its own Phase: the copy keeps 10 as a number.
    let mut target = crate::Session::default();
    run(&mut target, "parameters.add", json!({"name":"Phase","expression":"100 mm"}));
    target.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![placed]]).unwrap()));
    run(&mut target, "component.paste_from_design", json!({}));
    let links = &target.doc.assembly.links;
    assert_eq!(links.iter().map(|l| (l.offset, l.offset_expr.clone())).collect::<Vec<_>>(), vec![(10.0, None)], "{links:?}");
    // Within the design, the copy follows Phase as the original does.
    run(&mut s, "component.paste_new", json!({"component":parent,"translate":[20,0,0]}));
    let links = &s.doc.assembly.links;
    assert_eq!(links.len(), 2, "{links:?}");
    assert!(links.iter().all(|l| l.offset_expr.as_deref() == Some("Phase")), "{links:?}");
}

/// A joint offset that follows a parameter is pasted into another design as the number it is,
/// when the parameter doesn't come with the copy: that design's parameter of the same name is
/// another one, and it may have none. One that comes along (a feature uses it) is followed under
/// its new name. Within its own design the copy goes on following the parameter.
#[test]
fn a_copied_joint_offset_follows_a_parameter_only_in_its_own_design() {
    use serde_json::Value;
    use solidcraft_derive::json;
    fn run(s: &mut crate::Session, command: &str, params: Value) -> Value {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
    }
    let mut s = crate::Session::default();
    run(&mut s, "parameters.add", json!({"name":"Gap","expression":"10 mm"}));
    let made = run(&mut s, "component.create", json!({"name":"Mechanism"}));
    let (parent, placed) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let fixed = run(&mut s, "component.create", json!({"name":"Support"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"SupportBox"}));
    run(&mut s, "occurrence.ground", json!({"occurrence":fixed,"grounded":true}));
    run(&mut s, "component.activate", json!({"component":parent}));
    let moving = run(&mut s, "component.create", json!({"name":"Slide"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[0,0,5],"body_name":"SlideBox"}));
    let rail = run(&mut s, "joint.as_built", json!({"type":"slider","a":fixed,"b":moving,"name":"Rail"}))["joint"].as_u64().unwrap();
    run(&mut s, "joint.edit", json!({"joint":rail,"offset":"Gap"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let source = s.doc.assembly.joints[0].clone();
    assert_eq!((source.offset, source.exprs.offset.as_deref()), (10.0, Some("Gap")));
    for own in [Some("100 mm"), None] {
        let mut target = crate::Session::default();
        if let Some(own) = own {
            run(&mut target, "parameters.add", json!({"name":"Gap","expression":own}));
        }
        target.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![placed]]).unwrap()));
        let pasted = run(&mut target, "component.paste_from_design", json!({}));
        let joint = &target.doc.assembly.joints[0];
        assert_eq!((joint.offset, joint.exprs.offset.clone()), (10.0, None), "{own:?}: {pasted}");
    }
    // A feature that uses Gap brings it along, as Gap_2 where the name is taken.
    let mut with_feature = crate::Session::new((*s.doc).clone());
    run(&mut with_feature, "component.activate", json!({"component":parent}));
    run(&mut with_feature, "solid.box", json!({"length":"Gap","width":2,"height":2,"corner":[0,10,0],"body_name":"Bar"}));
    run(&mut with_feature, "component.activate", json!({"component":"root"}));
    let mut target = crate::Session::default();
    run(&mut target, "parameters.add", json!({"name":"Gap","expression":"100 mm"}));
    target.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&with_feature, Vec::new(), vec![vec![placed]]).unwrap()));
    run(&mut target, "component.paste_from_design", json!({}));
    let joint = &target.doc.assembly.joints[0];
    assert_eq!((joint.offset, joint.exprs.offset.as_deref()), (10.0, Some("Gap_2")));
    // Capture Position keeps its own copy of a joint's expressions, and the value from before it.
    let mut captured = crate::Session::new((*s.doc).clone());
    run(&mut captured, "component.activate", json!({"component":parent}));
    run(&mut captured, "component.capture_position", json!({"joints":[{"joint":rail,"values":[0],"exprs":["Gap"]}]}));
    captured.doc_mut().assembly.joints[0].base_values = Some(vec![1.0]);
    captured.doc_mut().assembly.joints[0].base_exprs = vec![Some("Gap".into())];
    let mut target = crate::Session::default();
    run(&mut target, "parameters.add", json!({"name":"Gap","expression":"100 mm"}));
    target.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&captured, Vec::new(), vec![vec![placed]]).unwrap()));
    run(&mut target, "component.paste_from_design", json!({}));
    let held = target
        .doc
        .features
        .iter()
        .find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::CapturePosition { joints, .. } => joints.first().cloned(),
            _ => None,
        })
        .unwrap();
    assert_eq!((held.values, held.exprs.iter().flatten().count()), (vec![10.0], 0));
    let joint = &target.doc.assembly.joints[0];
    assert_eq!((joint.values.clone(), joint.base_values.clone()), (vec![10.0], Some(vec![10.0])));
    // Within the design, the copy follows Gap as the original does.
    run(&mut s, "component.paste_new", json!({"component":parent,"translate":[20,0,0]}));
    let joints = &s.doc.assembly.joints;
    assert_eq!(joints.len(), 2, "{joints:?}");
    assert!(joints.iter().all(|j| j.exprs.offset.as_deref() == Some("Gap")), "{joints:?}");
}

/// A configuration row that suppresses a joint inside the pasted assembly suppresses the copy's
/// joint too: the copy's joint takes the column the original's has, with the same cell in each row.
/// Before, the copy's joint kept whatever state it had when it was copied, in every row.
#[test]
fn paste_new_copies_a_joints_suppression_column_to_the_copys_joint() {
    use serde_json::Value;
    use solidcraft_derive::json;
    fn run(s: &mut crate::Session, command: &str, params: Value) -> Value {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
    }
    let mut s = crate::Session::default();
    let parent = run(&mut s, "component.create", json!({"name":"Mechanism"}))["component"].as_u64().unwrap();
    let fixed = run(&mut s, "component.create", json!({"name":"Support"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"SupportBox"}));
    run(&mut s, "occurrence.ground", json!({"occurrence":fixed,"grounded":true}));
    run(&mut s, "component.activate", json!({"component":parent}));
    let moving = run(&mut s, "component.create", json!({"name":"Carriage"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[0,0,5],"body_name":"CarriageBox"}));
    let rail = run(&mut s, "joint.as_built", json!({"type":"slider","a":fixed,"b":moving,"name":"Rail"}))["joint"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "config.configure", json!({"params":[],"joints":["Rail"]}));
    run(&mut s, "config.row", json!({"name":"Locked","values":{"suppress_joint:Rail":true}}));
    run(&mut s, "component.paste_new", json!({"component":parent,"translate":[20,0,0]}));
    let copy = s.doc.assembly.joints.iter().find(|j| j.name == "Rail (2)").unwrap().id;
    let suppressed = |s: &crate::Session, id: u64| s.doc.assembly.joints.iter().find(|j| j.id == id).unwrap().suppressed;
    assert_eq!(s.doc.configs.columns.len(), 2, "{:?}", s.doc.configs.columns);
    for (row, expected) in [("Locked", true), ("Default", false), ("Locked", true)] {
        run(&mut s, "config.activate", json!({"row":row}));
        assert_eq!((suppressed(&s, rail), suppressed(&s, copy)), (expected, expected), "row {row}");
    }
}

/// A folder column that holds the joint wins over the joint's own column, as activation applies them,
/// and a joint only a folder column drives (here through a nested folder) takes a column too.
#[test]
fn paste_new_gives_the_copys_joint_what_folder_columns_do_to_the_originals() {
    use serde_json::Value;
    use solidcraft_derive::json;
    fn run(s: &mut crate::Session, command: &str, params: Value) -> Value {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
    }
    for own_column in [true, false] {
        let mut s = crate::Session::default();
        let parent = run(&mut s, "component.create", json!({"name":"Mechanism"}))["component"].as_u64().unwrap();
        let fixed = run(&mut s, "component.create", json!({"name":"Support"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"SupportBox"}));
        run(&mut s, "occurrence.ground", json!({"occurrence":fixed,"grounded":true}));
        run(&mut s, "component.activate", json!({"component":parent}));
        let moving = run(&mut s, "component.create", json!({"name":"Carriage"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[0,0,5],"body_name":"CarriageBox"}));
        let rail = run(&mut s, "joint.as_built", json!({"type":"slider","a":fixed,"b":moving,"name":"Rail"}))["joint"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component":"root"}));
        let outer = run(&mut s, "timeline.group", json!({"name":"Outer","features":[]}))["group"].as_u64();
        let outer = outer.unwrap();
        run(&mut s, "timeline.group", json!({"name":"G","joints":[rail],"parent":outer}));
        let (columns, locked) = if own_column {
            (json!({"joints":["Rail"],"folders":["Outer"]}), json!({"suppress_joint:Rail":false,"suppress_folder:Outer":true}))
        } else {
            (json!({"folders":["Outer"]}), json!({"suppress_folder:Outer":true}))
        };
        run(&mut s, "config.configure", columns);
        run(&mut s, "config.row", json!({"name":"Locked","values":locked}));
        run(&mut s, "component.paste_new", json!({"component":parent,"translate":[20,0,0]}));
        let copy = s.doc.assembly.joints.iter().find(|j| j.name == "Rail (2)").unwrap().id;
        let suppressed = |s: &crate::Session, id: u64| s.doc.assembly.joints.iter().find(|j| j.id == id).unwrap().suppressed;
        for (row, expected) in [("Locked", true), ("Default", false), ("Locked", true)] {
            run(&mut s, "config.activate", json!({"row":row}));
            assert_eq!((suppressed(&s, rail), suppressed(&s, copy)), (expected, expected), "own column {own_column}, row {row}");
        }
    }
}

/// What a configuration row suppresses inside the pasted component by a placement's column or a
/// timeline folder's, it suppresses in the copy too, also when the copy is made while that row is
/// active. Before, the copy kept the state it was copied in, in every row.
#[test]
fn paste_new_copies_what_placement_and_folder_columns_suppress() {
    use serde_json::Value;
    use solidcraft_derive::json;
    fn run(s: &mut crate::Session, command: &str, params: Value) -> Value {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
    }
    fn volume(s: &mut crate::Session, component: u64) -> f64 {
        run(s, "component.properties", json!({"component":component}))["total"]["volume_mm3"].as_f64().unwrap()
    }
    for pasted_in in ["Default", "Bare"] {
        let mut s = crate::Session::default();
        let plate = run(&mut s, "component.create", json!({"name":"Plate"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":2}));
        let pin = run(&mut s, "component.create", json!({"name":"Pin"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":2,"width":2,"height":8}));
        run(&mut s, "component.activate", json!({"component":plate}));
        let lug = run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"corner":[20,0,0]}))["feature"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component":"root"}));
        run(&mut s, "timeline.group", json!({"name":"Extras","features":[lug]}));
        run(&mut s, "config.configure", json!({"occurrences":[pin],"folders":["Extras"]}));
        let pin_key = format!("suppress_occurrence:{pin}");
        run(&mut s, "config.row", json!({"name":"Bare","values":{pin_key:true,"suppress_folder:Extras":true}}));
        run(&mut s, "config.activate", json!({"row":pasted_in}));
        let copy = run(&mut s, "component.paste_new", json!({"component":plate,"translate":[0,50,0]}));
        let copy = copy["component"].as_u64().unwrap();
        for (row, expected) in [(pasted_in, None), ("Bare", Some(200.0)), ("Default", Some(233.0)), ("Bare", Some(200.0))] {
            run(&mut s, "config.activate", json!({"row":row}));
            let (source, copy) = (volume(&mut s, plate), volume(&mut s, copy));
            let expected = expected.unwrap_or(source);
            assert!((source - expected).abs() < 1e-6 && (copy - expected).abs() < 1e-6, "pasted in {pasted_in}, row {row}: {source} {copy}");
        }
    }
}

/// An edge origin's edge, face and corner edge are the copy's too.
#[test]
fn an_edge_origin_is_copied_onto_the_copys_edges() {
    let (source, mut destination) = documents();
    let edge = |e: &str| Some(e.to_string());
    let mut source = source;
    source.assembly.origins = vec![NamedOrigin {
        name: "Corner".into(),
        origin: JointOrigin::new(
            1,
            Snap::Edge {
                pick: Vec3::new(1.0, 2.0, 3.0),
                edge: edge("F1:top|F1:side"),
                face: edge("F1:top"),
                corner: edge("F1:top|F10:end"),
                axis: None,
            },
        ),
        export_frame: false,
    }];
    destination.assembly.origins.clear();
    clone_assembly(&mut destination, &source, &BTreeMap::from([(1, 101), (2, 102)]), &BTreeMap::from([(1, 11), (10, 110)]), &BTreeMap::new())
        .unwrap();
    let copied = destination.assembly.origins.last().map(|o| &o.origin.snap);
    assert!(
        matches!(copied, Some(Snap::Edge { edge: Some(e), face: Some(f), corner: Some(c), .. })
            if e == "F11:top|F11:side" && f == "F11:top" && c == "F11:top|F110:end"),
        "{copied:?}"
    );
}

#[test]
fn an_origin_on_a_construction_plane_or_axis_needs_the_copys_own() {
    use solidcraft_doc::PlaneRef;
    use solidcraft_doc::construct::{DatumItem, DatumRef, GeoRef};
    let plane = |plane: PlaneRef| Snap::Plane { plane: Box::new(plane), pick: None, x: None };
    let above = |feature: u64| PlaneRef::Construction { feature: feature.into(), placement: None };
    let flipped = |feature: u64| PlaneRef::Flipped { base: Box::new(above(feature)), about_y: false };
    let on = |axis: AxisRef| Snap::Axis { axis: Box::new(axis), pick: None, x: None };
    let axis = |feature: u64| on(AxisRef::construction(feature));
    let geo_axis = |feature: u64| on(AxisRef::geo(GeoRef::Axis { feature: feature.into() }));
    let line = |sketch: u64| on(AxisRef::geo(GeoRef::SketchCurve { sketch, curve: "l1".into() }));
    let (occurrences, doc) = (BTreeMap::from([(1, 101)]), Document { occurrences: vec![occurrence(101)], ..Document::default() });
    for (old, new) in [
        (plane(above(17)), plane(above(117))),
        (plane(flipped(17)), plane(flipped(117))),
        (axis(17), axis(117)),
        (geo_axis(17), geo_axis(117)),
        (line(17), line(117)),
    ] {
        let source = JointOrigin::new(1, old);
        let copied = origin(&source, &occurrences, &BTreeMap::from([(17, 117)]), &BTreeMap::new(), &doc);
        assert_eq!(copied, Some(JointOrigin::new(101, new)));
        assert_eq!(origin(&source, &occurrences, &BTreeMap::new(), &BTreeMap::new(), &doc), None, "its plane or axis was not copied");
    }
    let datum = |occurrence: u64| on(AxisRef::geo(GeoRef::Datum { datum: DatumRef { path: vec![occurrence], item: DatumItem::Z } }));
    let copied = origin(&JointOrigin::new(1, datum(1)), &occurrences, &BTreeMap::new(), &BTreeMap::new(), &doc);
    assert_eq!(copied, Some(JointOrigin::new(101, datum(101))));
}

/// Paste New puts joint origins, and the joints inside a copied subassembly, on the copy's own
/// construction planes and axes, and each follows its own when it is moved (#45437).
#[test]
fn pasted_joint_origins_and_joints_are_on_the_copys_own_planes_and_axes() {
    use serde_json::Value;
    use solidcraft_derive::json;
    fn run(s: &mut crate::Session, command: &str, params: Value) -> Value {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
    }
    /// Where a named joint origin is on its part.
    fn place(s: &crate::Session, name: &str) -> [f64; 3] {
        let named = s.doc.assembly.origins.iter().find(|o| o.name == name).unwrap_or_else(|| panic!("no origin {name}"));
        let frame = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &named.origin).unwrap_or_else(|e| panic!("{name}: {e}"));
        [frame[3][0], frame[3][1], frame[3][2]]
    }
    let mut s = crate::Session::default();
    let unit = run(&mut s, "component.create", json!({"name":"Unit"}))["component"].as_u64().unwrap();
    let part = run(&mut s, "component.create", json!({"name":"Part"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"PartBox"}));
    run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":25,"name":"Above"}));
    run(&mut s, "construct.axis.two_points", json!({"a":{"point":[3,4,0]},"b":{"point":[3,4,10]},"name":"Spin"}));
    run(&mut s, "component.activate", json!({"component":unit}));
    let arm = run(&mut s, "component.create", json!({"name":"Arm"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"ArmBox"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "joint.origin", json!({"name":"Mount","occurrence":part,"plane":"Above"}));
    run(&mut s, "joint.origin", json!({"name":"Pivot","occurrence":part,"axis":"Spin"}));
    let hinge = json!({"type":"revolute","name":"Hinge","a":{"occurrence":part,"axis":"Spin"},"b":{"occurrence":arm,"point":[0,0,0]}});
    run(&mut s, "joint.create", hinge);
    let level = json!({"type":"parallel","name":"Level","a":{"occurrence":part,"plane":"Above"},"b":{"occurrence":arm,"point":[0,0,0]}});
    run(&mut s, "joint.create", level);

    let pasted = run(&mut s, "component.paste_new", json!({"component":unit,"translate":[40,0,0]}));
    assert_eq!(pasted["notices"], json!([]));
    for name in ["Mount", "Mount (2)"] {
        assert_eq!(place(&s, name), [0.0, 0.0, 25.0], "{name}");
    }
    for name in ["Pivot", "Pivot (2)"] {
        assert_eq!(place(&s, name)[..2], [3.0, 4.0], "{name}");
    }
    for name in ["Hinge (2)", "Level (2)"] {
        let joint = s.doc.assembly.joints.iter().find(|j| j.name == name).unwrap();
        solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &joint.a).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let lid = run(&mut s, "component.create", json!({"name":"Lid"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"LidBox"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "joint.create", json!({"type":"rigid","name":"On the copy","a":"Mount (2)","b":{"occurrence":lid,"point":[0,0,0]}}));

    // Moving the copy's plane leaves the original's origin where it was.
    let copied = s.doc.features.iter().rfind(|f| f.name.starts_with("Above")).unwrap();
    assert_ne!(copied.name, "Above");
    let offset = copied.param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":offset,"expression":"40"}));
    assert_eq!((place(&s, "Mount"), place(&s, "Mount (2)")), ([0.0, 0.0, 25.0], [0.0, 0.0, 40.0]));
}

/// Gear sizes and motion study expressions pasted into another design read the parameters that come
/// with them, under the names they have there, not that design's parameters of the same names.
#[test]
fn pasted_gear_sizes_and_study_keys_read_the_parameters_that_come_with_them() {
    use serde_json::Value;
    use solidcraft_derive::json;
    fn run(s: &mut crate::Session, command: &str, params: Value) -> Value {
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
    }
    let mut s = crate::Session::default();
    for (name, value) in [("Teeth", "10 mm"), ("Swing", "30 deg"), ("Lift", "5 deg"), ("Sweep", "1"), ("Amp", "3")] {
        run(&mut s, "parameters.add", json!({"name":name,"expression":value}));
    }
    run(&mut s, "parameters.add", json!({"name":"Caption","expression":"ABC","unit":"text"}));
    let made = run(&mut s, "component.create", json!({"name":"Mechanism"}));
    let (parent, placed) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let fixed = run(&mut s, "component.create", json!({"name":"Support"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"SupportBox"}));
    run(&mut s, "occurrence.ground", json!({"occurrence":fixed,"grounded":true}));
    for (name, x) in [("Driver", 10), ("Follower", 30)] {
        run(&mut s, "component.activate", json!({"component":parent}));
        let moving = run(&mut s, "component.create", json!({"name":name}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[x,0,5],"body_name":format!("{name}Box")}));
        run(&mut s, "joint.as_built", json!({"type":"revolute","a":fixed,"b":moving,"name":format!("{name} pin")}));
    }
    run(&mut s, "joint.gear", json!({"a":"Driver pin","b":"Follower pin","ra":"Teeth","rb":20}));
    run(
        &mut s,
        "motion.study",
        json!({"name":"Turn","steps":10,
            "keys":[{"joint":"Driver pin","points":[[0,0],[10,"Swing"]],"curves":["Lift * t"]}],
            "params":[{"step":0,"name":"Sweep","value":"Amp * 2"},{"step":0,"name":"Caption","value":"Teeth"}]}),
    );
    run(&mut s, "component.activate", json!({"component":"root"}));
    let ratio = s.doc.assembly.links[0].ratio;

    let mut target = crate::Session::default();
    for (name, value) in [("Teeth", "40 mm"), ("Swing", "90 deg"), ("Lift", "80 deg"), ("Sweep", "7"), ("Amp", "9")] {
        run(&mut target, "parameters.add", json!({"name":name,"expression":value}));
    }
    target.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![placed]]).unwrap()));
    run(&mut target, "component.paste_from_design", json!({}));
    let link = &target.doc.assembly.links[0];
    assert_eq!(link.ratio, ratio, "{link:?}");
    assert_eq!(serde_json::to_value(&link.coupling).unwrap()["ra"], json!("Teeth_2"));
    let study = &target.doc.assembly.studies[0];
    assert_eq!(study.keys[0].expr(1), Some("Swing_2"));
    assert_eq!(study.keys[0].curve(0), Some("Lift_2 * t"));
    assert_eq!((study.params[0].name.as_str(), study.params[0].value.as_str()), ("Sweep_2", "Amp_2 * 2"));
    let words = study.params.iter().find(|k| k.name == "Caption").map(|k| k.value.as_str());
    assert_eq!(words, Some("Teeth"), "a text parameter's words stay as typed");
    let own: Vec<_> = target.doc.params.iter().filter(|p| !p.model).map(|p| (p.name.as_str(), p.expr.as_str())).collect();
    for added in [("Teeth_2", "10 mm"), ("Swing_2", "30 deg"), ("Lift_2", "5 deg"), ("Sweep_2", "1"), ("Amp_2", "3")] {
        assert!(own.contains(&added), "{own:?}");
    }
    // Into a design in other units, a name alone still follows: the parameter keeps its unit.
    let mut inches = crate::Session::default();
    run(&mut inches, "document.units", json!({"units":"in"}));
    inches.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![placed]]).unwrap()));
    run(&mut inches, "component.paste_from_design", json!({}));
    let link = &inches.doc.assembly.links[0];
    assert_eq!(link.ratio, ratio, "{link:?}");
    assert_eq!(serde_json::to_value(&link.coupling).unwrap()["ra"], json!("Teeth"));
    assert_eq!(inches.doc.assembly.studies[0].keys[0].expr(1), Some("Swing"));
    // A parameter that reads a dimension outside the copy does not come: the size is its number.
    run(&mut s, "solid.box", json!({"length":10,"width":2,"height":2,"corner":[0,20,0],"body_name":"Outside"}));
    let dimension = s.doc.features.last().unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":"Teeth","expression":dimension}));
    let mut bare = crate::Session::default();
    run(&mut bare, "parameters.add", json!({"name":"Teeth","expression":"40 mm"}));
    bare.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![placed]]).unwrap()));
    run(&mut bare, "component.paste_from_design", json!({}));
    let link = &bare.doc.assembly.links[0];
    assert_eq!(link.ratio, ratio, "{link:?}");
    assert_eq!(serde_json::to_value(&link.coupling).unwrap()["ra"], json!(10.0));
    assert!(!bare.doc.params.iter().any(|p| p.name == "Teeth_2"), "{:?}", bare.doc.params);
}
