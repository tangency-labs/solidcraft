//! Sketches on flat faces that no construction certificate names: a Cut's walls and floor, a
//! chamfer, a pattern's copies, a side a Join merged from two features, the pieces of a split
//! face (#491, #492, #493, #557). They attach by the face's exact history name
//! (`FaceCertificate::Lineage`), follow the face through parameter edits and survive a save.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use crate::Session;
use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::FaceAttachmentStatus;
use solidcraft_doc::config::FaceCertificate;
use solidcraft_geom::prelude::*;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"))
}

fn sketch_on(s: &mut Session, at: [f64; 3], name: &str) {
    run(s, "sketch.create", json!({"plane": {"face": at}, "name": name}));
    run(s, "sketch.finish", json!({}));
}

fn status(s: &Session, sketch: &str) -> FaceAttachmentStatus {
    let id = s.doc.find_feature(sketch).map(|f| f.id).unwrap();
    s.placed_document().sketch_face_attachment(id, &s.model)
}

fn healthy(s: &Session, sketch: &str) -> (solidcraft_kernel::api::record::Plane, Option<FaceCertificate>) {
    match status(s, sketch) {
        FaceAttachmentStatus::Healthy { plane, target, .. } => (plane, target.certificate),
        other => panic!("{sketch}: {other:?}"),
    }
}

fn no_errors(s: &Session) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

fn reopened_from(doc: &Value) -> Session {
    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    t.refresh();
    no_errors(&t);
    t
}

fn reopened(s: &Session) -> Session {
    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    t.refresh();
    no_errors(&t);
    t
}

/// A 40 x 30 x 10 block with a slot cut 5 deep across it from x = `slot_x` (a parameter), 10 wide.
fn slotted_block() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "name": "Block"}));
    run(&mut s, "parameters.add", json!({"name": "slot_x", "expression": "15 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SlotSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [15, -5], "p1": [25, 35]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": "slot_x"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "10 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "SlotSketch", "distance": 12, "start_offset": 5, "operation": "cut", "name": "Slot"}));
    no_errors(&s);
    s
}

#[test]
fn a_cut_wall_and_floor_take_a_sketch_that_follows_the_cut() {
    let mut s = slotted_block();
    sketch_on(&mut s, [15., 15., 7.5], "Wall");
    sketch_on(&mut s, [20., 15., 5.], "Floor");
    let (wall, certificate) = healthy(&s, "Wall");
    assert_eq!(certificate, Some(FaceCertificate::Lineage));
    // The wall faces into the slot (+x), its frame's origin over the design origin.
    assert!((wall.normal().x - 1.).abs() < 1e-9 && wall.origin.x.abs() > 14.9 && (wall.origin.x - 15.).abs() < 1e-9, "{wall:?}");
    assert!((wall.origin.y.abs() + wall.origin.z.abs()) < 1e-9, "{wall:?}");
    let (floor, _) = healthy(&s, "Floor");
    assert!((floor.normal().z - 1.).abs() < 1e-9 && (floor.origin.z - 5.).abs() < 1e-9, "{floor:?}");

    // The slot moves: the sketch on its wall moves with it.
    run(&mut s, "parameters.change", json!({"name": "slot_x", "expression": "20 mm"}));
    no_errors(&s);
    let (wall, _) = healthy(&s, "Wall");
    assert!((wall.origin.x - 20.).abs() < 1e-9, "{wall:?}");
    let t = reopened(&s);
    assert!((healthy(&t, "Wall").0.origin.x - 20.).abs() < 1e-9);
    assert!((healthy(&t, "Floor").0.origin.z - 5.).abs() < 1e-9);
}

/// T-2073: the slotted block moved (100, 50, 0) in place, then a sketch on its slot floor with a
/// 4 x 20 rectangle at x 118..122, y 55..75 and a 3 mm pad from it.
fn pad_on_a_moved_floor() -> Session {
    let mut s = slotted_block();
    let body = s.model.state().bodies[0].name.clone();
    run(&mut s, "solid.move", json!({"bodies": [body], "translate": [100, 50, 0]}));
    no_errors(&s);
    run(&mut s, "sketch.create", json!({"plane": {"face": [120., 65., 5.]}, "name": "Floor"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [118, 55], "p1": [122, 75]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Floor", "distance": 3, "operation": "new_body", "name": "Pad"}));
    no_errors(&s);
    s
}

/// Where the pad stands: its x and y spans.
fn pad_spans(s: &Session) -> [f64; 4] {
    let state = s.model.state();
    let pad = state.bodies.iter().find(|b| b.feature == s.doc.find_feature("Pad").unwrap().id).unwrap();
    let b = pad.outline_bounds();
    [b.min.x, b.max.x, b.min.y, b.max.y]
}

fn assert_spans(s: &Session, expected: [f64; 4]) {
    let spans = pad_spans(s);
    assert!(spans.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "pad spans {spans:?}, expected {expected:?}");
}

/// The floor sketch's frame: its origin, with a +Z normal.
fn floor_origin(s: &Session) -> [f64; 3] {
    let (floor, certificate) = healthy(s, "Floor");
    assert_eq!(certificate, Some(FaceCertificate::Lineage));
    assert!((floor.normal().z - 1.).abs() < 1e-9, "{floor:?}");
    [floor.origin.x, floor.origin.y, floor.origin.z]
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
}

/// `s` saved as a build of design format `format` saved it, opened again.
fn saved_as_format(s: &Session, format: u32, edit: impl FnOnce(&mut Value)) -> Session {
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    file["format"] = json!(solidcraft_doc::format::format_string(format));
    file.as_object_mut().unwrap().remove("format_pending");
    edit(&mut file);
    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
    t.refresh();
    no_errors(&t);
    t
}

/// T-2073: a Move in place before a sketch leaves the sketch's frame where it was, its origin over
/// the design origin, so the pad stands where it was drawn, now and after a save.
#[test]
fn a_move_before_a_sketch_leaves_its_frame_over_the_design_origin() {
    let s = pad_on_a_moved_floor();
    assert!(near(floor_origin(&s), [0., 0., 5.]));
    assert_spans(&s, [118., 122., 55., 75.]);
    let t = reopened(&s);
    assert!(near(floor_origin(&t), [0., 0., 5.]));
    assert_spans(&t, [118., 122., 55., 75.]);
}

/// T-2073: 0.51 (format 74) measured the frame without the Move, as this build does: its design
/// opens with the pad where it was drawn. 0.52 and 0.53 had put the pad 100, 50 mm off.
#[test]
fn a_sketch_on_a_moved_body_saved_before_0_52_opens_where_it_was_drawn() {
    let t = saved_as_format(&pad_on_a_moved_floor(), 74, |_| {});
    assert!(near(floor_origin(&t), [0., 0., 5.]));
    assert_spans(&t, [118., 122., 55., 75.]);
}

/// The floor sketch's saved attachment.
fn floor_anchor(s: &Session) -> &solidcraft_doc::FaceAnchor {
    let floor = s.doc.find_feature("Floor").unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { anchor: Some(anchor), .. }, .. } = &floor.kind else {
        panic!("the floor sketch lost its attachment")
    };
    anchor
}

/// T-2073: 0.52 and 0.53 (formats 75, 76) measured the frame with the Move: a sketch drawn there
/// has its points 100, 50 mm nearer the frame's origin, and the design saved its plane there.
/// It keeps that frame and opens unchanged, saved again too.
#[test]
fn a_sketch_drawn_on_a_moved_body_by_0_52_or_0_53_opens_unchanged() {
    for format in [75, 76] {
        let t = saved_as_format(&pad_on_a_moved_floor(), format, |file| {
            let floor = file["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Floor").unwrap();
            for point in floor["sketch"]["points"].as_array_mut().unwrap() {
                if point["id"] != "origin" {
                    let pos = point["pos"].as_array_mut().unwrap();
                    pos[0] = json!(pos[0].as_f64().unwrap() - 100.);
                    pos[1] = json!(pos[1].as_f64().unwrap() - 50.);
                }
            }
            floor["plane"]["plane"]["origin"] = json!([100., 50., 5.]);
        });
        assert!(floor_anchor(&t).moved_frame, "format {format}");
        assert!(near(floor_origin(&t), [100., 50., 5.]), "format {format}");
        assert_spans(&t, [118., 122., 55., 75.]);
        let u = reopened(&t);
        assert!(near(floor_origin(&u), [100., 50., 5.]), "format {format}");
        assert_spans(&u, [118., 122., 55., 75.]);
    }
}

/// T-3665: a sketch drawn by 0.51 or earlier, in a design 0.52 or 0.53 opened and saved again. Its
/// points and its saved plane are still in the frame without the Move, so it takes that frame and
/// its pad comes back where it was drawn.
#[test]
fn a_sketch_drawn_before_0_52_in_a_design_saved_again_by_0_53_opens_where_it_was_drawn() {
    let t = saved_as_format(&pad_on_a_moved_floor(), 76, |_| {});
    assert!(floor_anchor(&t).moved_frame);
    assert!(near(floor_origin(&t), [0., 0., 5.]));
    assert_spans(&t, [118., 122., 55., 75.]);
    let u = reopened(&t);
    assert!(near(floor_origin(&u), [0., 0., 5.]));
    assert_spans(&u, [118., 122., 55., 75.]);
}

#[test]
fn the_pieces_of_a_split_top_take_a_sketch() {
    let mut s = slotted_block();
    // The slot splits the block's top in two; each piece takes a sketch (on that face's plane).
    for (name, x) in [("Left", 5.), ("Right", 35.)] {
        sketch_on(&mut s, [x, 15., 10.], name);
        assert!((healthy(&s, name).0.origin.z - 10.).abs() < 1e-9, "{name}");
    }
    run(&mut s, "parameters.change", json!({"name": "slot_x", "expression": "20 mm"}));
    no_errors(&s);
    assert!((healthy(&s, "Left").0.origin.z - 10.).abs() < 1e-9);
}

#[test]
fn a_chamfer_face_takes_a_sketch_that_follows_the_chamfer() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "bevel", "expression": "3 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Base"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[40, 15, 10]], "distance": "bevel", "name": "Bevel"}));
    no_errors(&s);
    sketch_on(&mut s, [38.5, 15., 8.5], "OnBevel");
    let (plane, certificate) = healthy(&s, "OnBevel");
    assert_eq!(certificate, Some(FaceCertificate::Lineage));
    let n = std::f64::consts::FRAC_1_SQRT_2;
    assert!((plane.normal().x - n).abs() < 1e-9 && (plane.normal().z - n).abs() < 1e-9, "{plane:?}");
    // A bigger chamfer moves the face inward: the sketch goes with it.
    let height = |p: &solidcraft_kernel::api::record::Plane| (p.origin - solidcraft_kernel::api::record::Vec3::new(40., 0., 10.)).dot(p.normal());
    assert!((height(&plane) + 3. * n).abs() < 1e-9, "{plane:?}");
    run(&mut s, "parameters.change", json!({"name": "bevel", "expression": "5 mm"}));
    no_errors(&s);
    assert!((height(&healthy(&s, "OnBevel").0) + 5. * n).abs() < 1e-9);
    healthy(&reopened(&s), "OnBevel");
}

/// #14639: a chamfer face named in the pre-format-52 form (`F2:blend:A|B`) still places a sketch.
#[test]
fn a_sketch_on_a_chamfer_face_saved_in_the_older_name_form_opens() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Base"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[40, 15, 10]], "distance": 3, "name": "Bevel"}));
    sketch_on(&mut s, [38.5, 15., 8.5], "OnBevel");
    let (saved_plane, _) = healthy(&s, "OnBevel");
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let sketch = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "OnBevel").unwrap();
    let name = sketch["plane"]["anchor"]["target"]["name"].as_str().unwrap().to_string();
    let (head, edge) = name.split_once(":blend(").unwrap();
    let older = format!("{head}:blend:{}", edge.strip_suffix(')').unwrap());
    sketch["plane"]["anchor"]["target"]["name"] = json!(older);

    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    t.refresh();
    no_errors(&t);
    let (plane, certificate) = healthy(&t, "OnBevel");
    assert_eq!(certificate, Some(FaceCertificate::Lineage));
    assert!((plane.origin - saved_plane.origin).len() < 1e-9 && plane.normal().dot(saved_plane.normal()) > 1. - 1e-12, "{plane:?}");
}

#[test]
fn a_sphere_intersection_keeps_its_curved_face_after_an_edit_and_reopen() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":330,"width":30,"height":280,"corner":[45,-30,120],"body_name":"Screen"}));
    let sphere = run(&mut s, "solid.sphere", json!({"radius":1428,"center":[210,1400,260],"operation":"intersect","targets":["Screen"]}));
    let id = sphere["feature"].as_u64().unwrap();
    let side = format!("F{id}:side");
    let point = [210, -28, 260];
    let screen = run(&mut s, "plugin.screen", json!({"plugin":"arcade","body":"Screen","point":point}));
    assert_eq!(screen["face"], side);
    let table = run(&mut s, "config.configure", json!({"face_appearances":[{"body":"Screen","point":point}]}));
    assert_eq!(table["targets"][0]["target"]["face_appearance"]["name"], side);

    run(&mut s, "timeline.edit", json!({"feature":id,"set":{"radius":"1427"}}));
    let mut s = reopened(&s);
    let table = run(&mut s, "config.table", json!({}));
    assert_eq!(table["targets"][0]["target"]["face_appearance"]["name"], side);
    assert_eq!(table["style_status"][0]["dormant"], false);
    let world = s.world_state().unwrap();
    let screen = s.doc.plugin_screen(&world, "arcade").unwrap().unwrap();
    assert_eq!(solidcraft_doc::naming::face_names(screen.body)[screen.face], side);
    assert!(matches!(
        solidcraft_kernel::face_surface(&screen.body.body, screen.face),
        Some(solidcraft_kernel::FaceSurface::Sphere { radius, .. }) if (radius - 1427.0).abs() < 1e-6
    ));
}

/// #7476: a cone's base and the flat top of a cut-off cone take a sketch, as a cylinder's caps
/// do, on the origin and placed along a slanted axis. The sketch on the top follows the height.
#[test]
fn the_flat_faces_of_a_cone_take_a_sketch_that_follows_the_cone() {
    use solidcraft_kernel::api::record::Vec3;
    let slant = Vec3::new(1., 1., 0.).normalized().unwrap();
    for (base, axis, along) in [(Vec3::ZERO, json!("Z"), Vec3::Z), (Vec3::new(5., -3., 2.), json!([1, 1, 0]), slant)] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "tall", "expression": "20 mm"}));
        let at = [base.x, base.y, base.z];
        run(&mut s, "solid.cone", json!({"radius": 10, "top_radius": 4, "height": "tall", "base": at, "axis": axis, "name": "Cut"}));
        run(&mut s, "solid.cone", json!({"radius": 3, "height": 5, "base": [40, 0, 0], "name": "Full"}));
        no_errors(&s);
        let top = |tall: f64| base + along * tall;
        sketch_on(&mut s, [top(20.).x, top(20.).y, top(20.).z], "OnTop");
        sketch_on(&mut s, at, "OnBase");
        sketch_on(&mut s, [40., 0., 0.], "OnFullBase");
        let height = |p: &solidcraft_kernel::api::record::Plane| (p.origin - base).dot(along);
        for (name, role) in [("OnTop", ":top"), ("OnBase", ":bottom"), ("OnFullBase", ":bottom")] {
            let FaceAttachmentStatus::Healthy { plane, target, .. } = status(&s, name) else { panic!("{name}: {:?}", status(&s, name)) };
            assert_eq!(target.certificate, Some(FaceCertificate::Lineage), "{name}");
            assert!(target.name.ends_with(role), "{name}: {}", target.name);
            let axis = if name == "OnFullBase" { Vec3::Z } else { along };
            assert!(plane.normal().cross(axis).len() < 1e-9, "{name}: {plane:?}");
        }
        assert!((height(&healthy(&s, "OnTop").0) - 20.).abs() < 1e-9);
        assert!(height(&healthy(&s, "OnBase").0).abs() < 1e-9);
        run(&mut s, "parameters.change", json!({"name": "tall", "expression": "30 mm"}));
        no_errors(&s);
        assert!((height(&healthy(&s, "OnTop").0) - 30.).abs() < 1e-9);
        assert!(height(&healthy(&s, "OnBase").0).abs() < 1e-9);
        let t = reopened(&s);
        assert!((height(&healthy(&t, "OnTop").0) - 30.).abs() < 1e-9);
    }
}

/// #14897: a pipe's end faces take a sketch, as a sweep's caps do: a solid pipe and a hollow one
/// (its ends are rings), each along a slanted line. The sketches follow the pipe when its path
/// gets longer and keep their faces after a save.
#[test]
fn the_end_faces_of_a_pipe_take_a_sketch_that_follows_the_pipe() {
    use solidcraft_kernel::api::record::Vec3;
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [25, 25]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 40], [25, 65]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch": "Path", "path": ["l1"], "diameter": 5, "operation": "new", "name": "Solid"}));
    run(&mut s, "solid.pipe", json!({"path_sketch": "Path", "path": ["l2"], "diameter": 5, "wall": 1, "operation": "new", "name": "Hollow"}));
    no_errors(&s);
    // The solid pipe's ends hold the path's ends; the hollow pipe's rings hold points 2 mm above
    // its path's ends (between the 1.5 mm hole and the 2.5 mm outside).
    sketch_on(&mut s, [0., 0., 0.], "SolidStart");
    sketch_on(&mut s, [25., 25., 0.], "SolidEnd");
    sketch_on(&mut s, [0., 40., 2.], "HollowStart");
    sketch_on(&mut s, [25., 65., 2.], "HollowEnd");
    let along = Vec3::new(1., 1., 0.).normalized().unwrap();
    let ends = [("SolidStart", ":start", Vec3::ZERO), ("SolidEnd", ":end", Vec3::new(25., 25., 0.))];
    let rings = [("HollowStart", ":start", Vec3::new(0., 40., 0.)), ("HollowEnd", ":end", Vec3::new(25., 65., 0.))];
    for (name, role, at) in ends.into_iter().chain(rings) {
        let FaceAttachmentStatus::Healthy { plane, target, .. } = status(&s, name) else { panic!("{name}: {:?}", status(&s, name)) };
        assert_eq!(target.certificate, Some(FaceCertificate::Lineage), "{name}");
        assert!(target.name.ends_with(role), "{name}: {}", target.name);
        assert!(plane.normal().cross(along).len() < 1e-9, "{name}: {plane:?}");
        assert!((plane.origin - at).dot(along).abs() < 1e-9, "{name}: {plane:?}");
    }
    // The solid pipe's path gets longer: the sketch on its end goes with it.
    run(&mut s, "sketch.edit", json!({"sketch": "Path"}));
    run(&mut s, "sketch.move_point", json!({"point": "l1.end", "to": [30, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    no_errors(&s);
    let end = |s: &Session| (healthy(s, "SolidEnd").0.origin - Vec3::new(30., 30., 0.)).dot(along);
    assert!(end(&s).abs() < 1e-9, "{:?}", healthy(&s, "SolidEnd"));
    let t = reopened(&s);
    assert!(end(&t).abs() < 1e-9);
    for name in ["SolidStart", "HollowStart", "HollowEnd"] {
        healthy(&t, name);
    }
}

/// #19178: the flat ends of a coil, made with its own round section or from a sketch's profile,
/// take a sketch that attaches by the end's history name and survives a save.
#[test]
fn the_ends_of_a_coil_take_a_sketch() {
    use solidcraft_kernel::api::record::Vec3;
    let mut s = crate::session();
    // As in the report: 20 mm across, 5 turns of 4 mm, a round section of 2 mm. It starts at
    // (10, 0, 0) and ends 20 mm above.
    run(&mut s, "solid.coil", json!({"diameter": 20, "revolutions": 5, "pitch": 4, "section": "circular", "section_size": 2, "body_name": "Spring"}));
    // A coil from a 1 mm square on the YZ plane, centred 18.5 mm off the axis: 3 turns of 8 mm.
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Groove"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [18, 1], "p1": [19, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.coil", json!({"sketch": "Groove", "revolutions": 3, "pitch": 8, "operation": "new", "body_name": "Thread"}));
    no_errors(&s);
    let ends = [
        ("SpringStart", ":start", Vec3::new(10., 0., 0.)),
        ("SpringEnd", ":end", Vec3::new(10., 0., 20.)),
        ("ThreadStart", ":start", Vec3::new(0., 18.5, 1.5)),
        ("ThreadEnd", ":end", Vec3::new(0., 18.5, 25.5)),
    ];
    for (name, _, at) in ends {
        sketch_on(&mut s, [at.x, at.y, at.z], name);
    }
    for (name, role, at) in ends {
        let FaceAttachmentStatus::Healthy { plane, target, .. } = status(&s, name) else { panic!("{name}: {:?}", status(&s, name)) };
        assert_eq!(target.certificate, Some(FaceCertificate::Lineage), "{name}");
        assert!(target.name.ends_with(role), "{name}: {}", target.name);
        assert!((at - plane.origin).dot(plane.normal()).abs() < 1e-9, "{name}: {plane:?}");
    }
    let t = reopened(&s);
    for (name, ..) in ends {
        healthy(&t, name);
    }
}

/// A round on the edge of a coil's end, saved under the names builds before #19178 gave the
/// coil's ends (`F1:face:<k>`, the face's number in the body the coil built) and opened again:
/// the same edge is rounded.
#[test]
fn a_round_on_a_coil_saved_under_numbered_names_opens() {
    let mut s = crate::session();
    // A 4 mm square section 20 mm off the axis: its start's outer edge runs up x = 22 at y = 0.
    run(&mut s, "solid.coil", json!({"diameter": 40, "revolutions": 1.5, "pitch": 8, "section": "square", "section_size": 4, "body_name": "Coil"}));
    let names = solidcraft_doc::naming::face_names(&s.model.state().bodies[0]).to_vec();
    let coil = names.iter().find(|name| name.ends_with(":start")).and_then(|name| name.split_once(':')).unwrap().0.to_string();
    let mut renames: Vec<(String, String)> = names
        .iter()
        .enumerate()
        .filter(|(_, name)| name.ends_with(":start") || name.ends_with(":end"))
        .map(|(k, name)| (name.clone(), format!("{coil}:face:{k}")))
        .collect();
    assert_eq!(renames.len(), 2, "{names:?}");
    renames.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    run(&mut s, "solid.fillet", json!({"edges": [[22, 0, 0]], "radius": 0.5, "name": "Round"}));
    no_errors(&s);
    let measure = |s: &Session| solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap();
    let made = measure(&s);

    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let round = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Round").unwrap();
    let edge = round["edge_names"][0].as_str().unwrap().to_string();
    let old = renames.iter().fold(edge.clone(), |e, (name, old)| e.replace(name.as_str(), old));
    assert!(old != edge && !old.contains(":start"), "{edge} -> {old}");
    round["edge_names"][0] = json!(old);

    let t = reopened_from(&doc);
    let opened = measure(&t);
    assert!((opened.volume - made.volume).abs() < 1e-6, "the same edge is rounded");
    assert!((opened.centroid - made.centroid).len() < 1e-6, "{:?} is not {:?}", opened.centroid, made.centroid);
}

/// `coil-joined-and-cut-rounds-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: `Post`, a
/// cylinder with a coil joined to it and a 0.5 mm round on an edge of the coil's start, and `Rod`,
/// one with such a coil cut from it and a round on an edge of the cut's start. A joined or cut
/// coil's faces are numbered by their places in the finished body (`F2:face:11|F2:face:9` is the
/// first round's edge), which the coil alone can't give, so they keep those names: both rounds
/// build again and the bodies are as they were saved (bherbruck on #34715).
#[test]
fn rounds_on_a_joined_and_a_cut_coil_saved_by_0_69_0_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/coil-joined-and-cut-rounds-0.69.0.sc");
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let volumes = |s: &Session| -> Vec<(String, f64)> {
        s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect()
    };
    let saved = volumes(&s);
    assert_eq!(saved.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Post", "Rod"]);
    let said = s.settle_recheck(true).join(" ");
    no_errors(&s);
    assert!(!said.contains("came out differently"), "{said}");
    for ((name, was), (_, now)) in saved.iter().zip(volumes(&s)) {
        assert!((now - was).abs() < 1e-6 * was, "{name}: {now} mm³, saved {was} mm³");
    }
}

/// A round on the edge between a pipe's end and its wall, saved under the names builds before
/// #14897 gave the pipe's faces (`F2:face:<k>`, the face's number in the body the pipe built) and
/// opened again: the round is on the same end. `operation` is how the pipe is made; with no body
/// to join, a join makes a body of its own.
fn a_pipe_round_saved_under_numbered_names(operation: &str) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch": "Path", "path": ["l1"], "diameter": 10, "operation": operation, "name": "Tube"}));
    // Each face's name now, and the name the earlier builds gave it: its number in the pipe's body.
    let names = solidcraft_doc::naming::face_names(&s.model.state().bodies[0]).to_vec();
    let pipe = names[0].split_once(':').unwrap().0.to_string();
    let mut renames: Vec<(String, String)> = names.iter().enumerate().map(|(k, name)| (name.clone(), format!("{pipe}:face:{k}"))).collect();
    renames.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 0, 5]], "radius": 1, "name": "Round"}));
    no_errors(&s);
    let measure = |s: &Session| solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap();
    let made = measure(&s);

    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let round = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Round").unwrap();
    let edge = round["edge_names"][0].as_str().unwrap().to_string();
    let old = renames.iter().fold(edge.clone(), |e, (name, old)| e.replace(name.as_str(), old));
    assert!(old != edge && !old.contains(":end") && !old.contains(":side"), "{edge} -> {old}");
    round["edge_names"][0] = json!(old);

    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    t.refresh();
    no_errors(&t);
    let opened = measure(&t);
    assert!((opened.volume - made.volume).abs() < 1e-6, "the same edge is rounded");
    // The pipe's ends are alike, so the volume cannot tell them apart: the round takes material
    // from the end at x = 40, which moves the centre of the pipe, and the other end moves it back.
    assert!(made.centroid.x < 20.0 - 0.01, "the round is at x = 40: {:?}", made.centroid);
    assert!((opened.centroid.x - made.centroid.x).abs() < 1e-6, "the same end is rounded: {:?} is not {:?}", opened.centroid, made.centroid);
}

/// #12485: a design saved under a pipe's numbered face names opens with the round on that edge.
#[test]
fn a_round_on_a_pipe_saved_under_numbered_names_opens() {
    a_pipe_round_saved_under_numbered_names("new");
}

/// #12485: a join with no body to join makes the pipe a body of its own, whose faces were
/// numbered in it as a new body's were.
#[test]
fn a_round_on_a_join_pipe_with_nothing_to_join_saved_under_numbered_names_opens() {
    a_pipe_round_saved_under_numbered_names("join");
}

/// A round on the end of a copy of a pipe (`copy`: the command that copies it, `y` where the
/// copy's path lies), saved under the names builds before #14897 gave the copy's faces
/// (`F2:face:<k>@F3.1`, after the faces of the pipe it copies) and opened again: the round is on
/// the same end of the same copy.
fn a_copied_pipe_round_saved_under_numbered_names(copy: (&str, Value), y: f64) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [40, 10]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch": "Path", "path": ["l1"], "diameter": 10, "operation": "new", "name": "Tube"}));
    run(&mut s, copy.0, copy.1);
    no_errors(&s);
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 2);
    let names = solidcraft_doc::naming::face_names(&bodies[1]).to_vec();
    // `F2:<role>@F3.1`: the copy's faces now, and the names the earlier builds gave them.
    let mut renames: Vec<(String, String)> = names
        .iter()
        .enumerate()
        .map(|(k, name)| {
            let (pipe, copied) = (name.split_once(':').unwrap().0, name.split_once('@').unwrap().1);
            (name.clone(), format!("{pipe}:face:{k}@{copied}"))
        })
        .collect();
    renames.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    run(&mut s, "solid.fillet", json!({"edges": [[40, y, 5]], "radius": 1, "name": "Round"}));
    no_errors(&s);
    let measure = |s: &Session| solidcraft_kernel::measure(&s.model.state().bodies[1].body).unwrap();
    let made = measure(&s);

    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let round = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Round").unwrap();
    let edge = round["edge_names"][0].as_str().unwrap().to_string();
    let old = renames.iter().fold(edge.clone(), |e, (name, old)| e.replace(name.as_str(), old));
    assert!(old != edge && old.contains("@F") && !old.contains(":end") && !old.contains(":side"), "{edge} -> {old}");
    round["edge_names"][0] = json!(old);

    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    t.refresh();
    no_errors(&t);
    let opened = measure(&t);
    assert!((opened.volume - made.volume).abs() < 1e-6, "the same edge is rounded");
    // The round at x = 40 moves the copy's centre off x = 20; on the other end it would move it back.
    assert!(made.centroid.x < 20.0 - 0.01, "the round is at x = 40: {:?}", made.centroid);
    assert!((opened.centroid.x - made.centroid.x).abs() < 1e-6, "the same end is rounded: {:?} is not {:?}", opened.centroid, made.centroid);
}

/// #12485: a pattern's copy of a pipe that is a body of its own answers to its numbered names.
#[test]
fn a_round_on_a_pattern_copy_of_a_pipe_saved_under_numbered_names_opens() {
    let row = json!({"features": ["Tube"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20, "name": "Row"});
    a_copied_pipe_round_saved_under_numbered_names(("solid.pattern.rectangular", row), 30.0);
}

/// #12485: a mirror's copy of a pipe that is a body of its own answers to its numbered names.
#[test]
fn a_round_on_a_mirror_copy_of_a_pipe_saved_under_numbered_names_opens() {
    let twin = json!({"features": ["Tube"], "plane": "XZ", "name": "Twin"});
    a_copied_pipe_round_saved_under_numbered_names(("solid.mirror", twin), -10.0);
}

/// #12485: rounds on the two edges where a pipe's middle wall comes out of a block's face, saved
/// under the pipe's numbered face names (`F2:face:<k>`) and opened again, round those edges. The
/// pipe bends through the block in a U and out over it; the wall along the U's arc is one of the
/// pipe's three middle walls, numbered among them (`side#<n>`), and meets the block's face twice
/// (`~1`, `~2`).
#[test]
fn rounds_where_a_pipe_wall_crosses_a_face_twice_saved_under_numbered_names_open() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-40, -20, -10], "length": 80, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 40], [-20, 15]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-20, 15], "end": [20, 15], "through": [0, -5]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 15], [20, 25]]}));
    let half = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.arc.three_point", json!({"start": [20, 25], "end": [30, 35], "through": [30.0 - half, 25.0 + half]}));
    run(&mut s, "sketch.line", json!({"points": [[30, 35], [50, 35]]}));
    run(&mut s, "sketch.finish", json!({}));
    let path = json!(["l1", "a1", "l2", "a2", "l3"]);
    run(&mut s, "solid.pipe", json!({"path_sketch": "Path", "path": path, "diameter": 5, "operation": "new", "name": "Tube"}));
    no_errors(&s);
    // Each of the pipe's faces' names now, and the name the earlier builds gave it.
    let state = s.model.state();
    let tube = state.bodies.iter().find(|b| b.name != "Block").unwrap();
    let tube_name = tube.name.clone();
    let names = solidcraft_doc::naming::face_names(tube).to_vec();
    let pipe = names[0].split_once(':').unwrap().0.to_string();
    let mut renames: Vec<(String, String)> = names.iter().enumerate().map(|(k, name)| (name.clone(), format!("{pipe}:face:{k}"))).collect();
    renames.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": [tube_name], "operation": "cut"}));
    // The arc's middle runs through the block's face y = 10 at x = ±√375, the wall 2.5 mm off it.
    let x = 375f64.sqrt();
    run(&mut s, "solid.fillet", json!({"edges": [[-x, 10, 2.5], [x, 10, 2.5]], "radius": 0.5, "name": "Round"}));
    no_errors(&s);
    let measure = |s: &Session| solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap();
    let made = measure(&s);

    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let round = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Round").unwrap();
    for k in 0..2 {
        let edge = round["edge_names"][k].as_str().unwrap().to_string();
        let old = renames.iter().fold(edge.clone(), |e, (name, old)| e.replace(name.as_str(), old));
        let numbered = edge.contains(&format!("{pipe}:side#")) && !edge.contains(&format!("{pipe}:side#["));
        assert!(numbered && edge.contains('~') && old.contains(":face:"), "{edge} -> {old}");
        round["edge_names"][k] = json!(old);
    }

    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    t.refresh();
    no_errors(&t);
    assert!((measure(&t).volume - made.volume).abs() < 1e-6, "both edges are rounded");
}

/// #20622: a rib's walls take a sketch, as a thin extrude's walls do: a 2 mm rib along a line
/// across a shelled box (the issue's steps). Each wall is named by the line and its side, so the
/// sketches follow the rib when its line moves and keep their faces after a save.
#[test]
fn the_walls_of_a_rib_take_a_sketch_that_follows_the_rib() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.shell", json!({"faces": [[30, 20, 10]], "thickness": "1mm"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "RibLine"}));
    run(&mut s, "sketch.line", json!({"points": [[30, 1], [30, 39]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"sketch": "RibLine", "curves": ["l1"], "thickness": "2 mm", "direction": "normal"}));
    no_errors(&s);
    sketch_on(&mut s, [31., 20., 5.], "PlusX");
    sketch_on(&mut s, [29., 20., 5.], "MinusX");
    let wall_x = |s: &Session, name: &str| {
        let (plane, certificate) = healthy(s, name);
        assert_eq!(certificate, Some(FaceCertificate::Lineage), "{name}");
        plane.origin.x
    };
    assert!((wall_x(&s, "PlusX") - 31.).abs() < 1e-9 && (wall_x(&s, "MinusX") - 29.).abs() < 1e-9);
    // The rib's line moves 5 mm along x: the sketches on its walls go with it.
    run(&mut s, "sketch.edit", json!({"sketch": "RibLine"}));
    run(&mut s, "sketch.move_point", json!({"point": "l1.start", "to": [35, 1]}));
    run(&mut s, "sketch.move_point", json!({"point": "l1.end", "to": [35, 39]}));
    run(&mut s, "sketch.finish", json!({}));
    no_errors(&s);
    for t in [&s, &reopened(&s)] {
        assert!((wall_x(t, "PlusX") - 36.).abs() < 1e-9, "{:?}", healthy(t, "PlusX"));
        assert!((wall_x(t, "MinusX") - 34.).abs() < 1e-9, "{:?}", healthy(t, "MinusX"));
    }
}

/// #21724: builds before #20622 named every face of a rib by its number among the faces the rib
/// made (`F5:face:2`). A design saved so, with a fillet on the edge between a rib wall and the
/// floor, opens with the fillet on that edge, and a face saved so is the rib's face its saved
/// point lies on: the saved points say which face of the rib each name was.
#[test]
fn a_fillet_and_a_sketch_on_rib_walls_saved_under_numbered_names_open() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.shell", json!({"faces": [[30, 20, 10]], "thickness": "1mm"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "RibLine"}));
    run(&mut s, "sketch.line", json!({"points": [[30, 1], [30, 39]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"sketch": "RibLine", "curves": ["l1"], "thickness": "2 mm", "direction": "normal"}));
    sketch_on(&mut s, [31., 20., 5.], "PlusX");
    sketch_on(&mut s, [29., 20., 5.], "MinusX");
    run(&mut s, "solid.fillet", json!({"edges": [[31, 20, 1]], "radius": 0.5, "name": "Round"}));
    no_errors(&s);
    let volume = s.model.state().bodies[0].volume().unwrap();

    // Save, then name the walls as the earlier builds did.
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let anchor = |doc: &Value, sketch: &str| {
        let f = doc["features"].as_array().unwrap().iter().find(|f| f["name"] == sketch).unwrap();
        f["plane"]["anchor"]["target"]["name"].as_str().unwrap().to_string()
    };
    let (plus, minus) = (anchor(&doc, "PlusX"), anchor(&doc, "MinusX"));
    let rib = plus.split_once(':').unwrap().0.to_string();
    assert!(minus.starts_with(&format!("{rib}:")) && plus != minus, "{plus} {minus}");
    let (old_plus, old_minus) = (format!("{rib}:face:3"), format!("{rib}:face:4"));
    let features = doc["features"].as_array_mut().unwrap();
    let round = features.iter_mut().find(|f| f["name"] == "Round").unwrap();
    let edge = round["edge_names"][0].as_str().unwrap().to_string();
    assert!(edge.contains(plus.as_str()), "the fillet's edge is on the +x wall: {edge}");
    round["edge_names"][0] = json!(edge.replace(plus.as_str(), &old_plus));

    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    t.refresh();
    no_errors(&t);
    let round = t.doc.find_feature("Round").map(|f| f.id).unwrap();
    let result = t.model.results.iter().find(|r| r.id == round).unwrap();
    assert!(result.warning.is_none(), "{:?}", result.warning);
    assert!((t.model.state().bodies[0].volume().unwrap() - volume).abs() < 1e-6, "the same edge is rounded");
    let state = t.model.state();
    let hit = solidcraft_doc::naming::locate_face(&state, &old_minus, solidcraft_kernel::api::record::Vec3::new(29., 20., 5.)).expect("the -x wall");
    assert_eq!(solidcraft_doc::naming::face_names(&state.bodies[hit.body])[hit.face], minus);
    assert!(
        solidcraft_doc::naming::locate_face(&state, &old_minus, solidcraft_kernel::api::record::Vec3::new(10., 20., 1.)).is_none(),
        "the floor is no face of the rib"
    );
}

/// #40981: the level tops of blocks a Combine joins are one face. 0.18.2 named it by its number
/// among the Combine's faces (`F8:face:5`) or after another of the blocks than today. A design
/// saved so opens: the face is the one the saved point lies on, and so is an edge of it. A face a
/// later feature made is none of the Combine's.
#[test]
fn a_combines_merged_face_saved_under_its_old_name_opens() {
    let block = |s: &mut Session, name: &str, points: Value| {
        run(s, "sketch.create", json!({"plane": "XY"}));
        run(s, "sketch.line", json!({"points": points}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"distance": 11, "operation": "new", "body_name": name, "name": name}));
    };
    let mut s = crate::session();
    block(&mut s, "A", json!([[0, 0], [15, 0], [15, 8], [0, 8], [0, 0]]));
    block(&mut s, "B", json!([[0, 8], [7.2, 8], [7.2, 21], [0, 14], [0, 8]]));
    block(&mut s, "C", json!([[8.4, 8], [16.7, 8], [16.7, 21.7], [8.4, 14], [8.4, 8]]));
    run(&mut s, "solid.fillet", json!({"body": "A", "edges": [[15, 4, 11]], "radius": 1}));
    run(&mut s, "solid.combine", json!({"target": "C", "tools": ["A", "B"], "operation": "join", "name": "Joined"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [7.5, 4], "radius": 0.2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"to": [7.5, 4, 11], "direction": "positive", "operation": "new", "body_name": "Pin", "name": "Pin"}));
    run(&mut s, "solid.fillet", json!({"body": "C", "edges": [[7.5, 0, 11]], "radius": 0.5, "name": "Round"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [3, 11, 11], "face_body": "C"}}));
    run(&mut s, "sketch.circle.center", json!({"center": [3, 11], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "operation": "join", "targets": ["C"], "name": "Boss"}));
    no_errors(&s);
    let volumes = |s: &Session| -> Vec<f64> { s.model.state().bodies.iter().map(|b| b.volume().unwrap()).collect() };
    let made = volumes(&s);
    assert!(made.iter().any(|v| (v - std::f64::consts::PI * 0.04 * 11.).abs() < 1e-6), "the pin ends on the top: {made:?}");

    let id = |name: &str| s.doc.find_feature(name).unwrap().id;
    let (joined, boss, a, b) = (id("Joined"), id("Boss"), id("A"), id("B"));
    let doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let at = |name: &str| doc["features"].as_array().unwrap().iter().position(|f| f["name"] == name).unwrap();
    let today = doc["features"][at("Pin")]["face_names"][0].as_str().unwrap().to_string();
    let edge = doc["features"][at("Round")]["edge_names"][0].as_str().unwrap().to_string();
    assert!(edge.contains(&today), "the round's edge is on the top: {edge} {today}");
    let others: Vec<String> = [a, b].iter().map(|f| format!("F{f}:top")).filter(|n| *n != today).collect();
    assert!(!others.is_empty(), "{today}");
    for old in others.into_iter().chain([format!("F{joined}:face:5")]) {
        let mut doc = doc.clone();
        doc["features"][at("Pin")]["face_names"][0] = json!(old);
        if old.contains(":face:") {
            doc["features"][at("Round")]["edge_names"][0] = json!(edge.replace(&today, &old));
        }
        let mut t = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
        t.refresh();
        no_errors(&t);
        for (now, was) in volumes(&t).iter().zip(&made) {
            assert!((now - was).abs() < 1e-6, "{old}: {now} for {was}");
        }
    }
    let state = s.model.state();
    let find = |x: f64, y: f64, z: f64| {
        let p = solidcraft_kernel::api::record::Vec3::new(x, y, z);
        let hit = solidcraft_doc::naming::locate_face(&state, &format!("F{joined}:face:5"), p)?;
        Some(solidcraft_doc::naming::face_names(&state.bodies[hit.body])[hit.face].clone())
    };
    assert!(find(12., 4., 11.).is_some_and(|n| !n.starts_with(&format!("F{boss}:"))), "a point of the top");
    assert_eq!(find(3., 11., 13.), None, "the top of the boss joined later");
    assert_eq!(find(12., 4., 10.), None, "a point on no face");
}

/// A plate with a boss patterned 3 times along x, `pitch` apart.
fn patterned_bosses(sketch_on_seed_first: bool) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "pitch", "expression": "20 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [40, 10, 5]}}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 6, "operation": "join", "name": "Boss"}));
    if sketch_on_seed_first {
        sketch_on(&mut s, [10., 10., 11.], "Seed");
    }
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Boss"], "dir1": [1, 0, 0], "count1": 3, "spacing1": "pitch", "name": "Row"}));
    no_errors(&s);
    s
}

#[test]
fn each_patterned_copy_takes_its_own_sketch() {
    let mut s = patterned_bosses(true);
    // A sketch made on the seed before the pattern keeps its construction certificate: the
    // copies carry it too, but are named as copies.
    assert!(matches!(healthy(&s, "Seed").1, Some(FaceCertificate::ExtrudeCap { .. })));
    for (name, x) in [("First", 10.), ("Middle", 30.), ("Last", 50.)] {
        sketch_on(&mut s, [x, 10., 11.], name);
        assert!((healthy(&s, name).0.origin.z - 11.).abs() < 1e-9, "{name}");
    }
    run(&mut s, "parameters.change", json!({"name": "pitch", "expression": "25 mm"}));
    no_errors(&s);
    for name in ["Seed", "First", "Middle", "Last"] {
        healthy(&s, name);
    }
    let t = reopened(&s);
    for name in ["Seed", "Middle", "Last"] {
        healthy(&t, name);
    }
}

/// A piece of a face split on purpose takes a sketch by the name Split Face gave it (the face's,
/// with the piece's side of the tool), and follows that piece when the split moves.
#[test]
fn a_piece_of_a_face_split_on_purpose_takes_a_sketch_by_its_own_name() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "at", "expression": "5 mm"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Modified"}));
    run(&mut s, "solid.split_face", json!({"body": "Modified", "faces": [[5, 5, 10]], "plane": {"origin": ["at", 0, 0], "normal": [1, 0, 0]}}));
    sketch_on(&mut s, [2.5, 5., 10.], "Low");
    let (plane, certificate) = healthy(&s, "Low");
    assert_eq!(certificate, Some(FaceCertificate::Lineage));
    assert!((plane.origin.z - 10.).abs() < 1e-9 && (plane.normal().z - 1.).abs() < 1e-9, "{plane:?}");
    run(&mut s, "parameters.change", json!({"name": "at", "expression": "7 mm"}));
    no_errors(&s);
    healthy(&s, "Low");
    healthy(&reopened(&s), "Low");
}

/// Offset Face raises one piece of a split top: the pieces no longer share a plane, so each
/// takes a sketch by its own name (the face's, qualified by the faces around it) and follows it.
#[test]
fn a_raised_piece_of_a_split_top_takes_a_sketch_by_its_own_name() {
    let mut s = slotted_block();
    run(&mut s, "parameters.add", json!({"name": "raise", "expression": "2 mm"}));
    run(&mut s, "solid.offset_face", json!({"faces": [[5, 15, 10]], "distance": "raise", "name": "Raise"}));
    no_errors(&s);
    sketch_on(&mut s, [5., 15., 12.], "Raised");
    sketch_on(&mut s, [35., 15., 10.], "Kept");
    let (raised, certificate) = healthy(&s, "Raised");
    assert_eq!(certificate, Some(FaceCertificate::Lineage));
    assert!((raised.origin.z - 12.).abs() < 1e-9 && (raised.normal().z - 1.).abs() < 1e-9, "{raised:?}");
    assert!((healthy(&s, "Kept").0.origin.z - 10.).abs() < 1e-9);
    run(&mut s, "parameters.change", json!({"name": "raise", "expression": "3 mm"}));
    no_errors(&s);
    assert!((healthy(&s, "Raised").0.origin.z - 13.).abs() < 1e-9);
    assert!((healthy(&s, "Kept").0.origin.z - 10.).abs() < 1e-9);
    let t = reopened(&s);
    assert!((healthy(&t, "Raised").0.origin.z - 13.).abs() < 1e-9);
}

#[test]
fn transform_face_moves_only_the_picked_piece_and_rebuilds_through_zero() {
    let mut s = slotted_block();
    run(&mut s, "parameters.add", json!({"name":"raise","expression":"2 mm"}));
    run(&mut s, "solid.transform_face", json!({"face":[5,15,10],"translate":[0,0,"raise"],"name":"Raise"}));
    no_errors(&s);
    sketch_on(&mut s, [5., 15., 12.], "Raised");
    sketch_on(&mut s, [35., 15., 10.], "Kept");
    for height in [0, -1, 3] {
        run(&mut s, "parameters.change", json!({"name":"raise","expression":format!("{height} mm")}));
        no_errors(&s);
        assert!((healthy(&s, "Raised").0.origin.z - f64::from(10 + height)).abs() < 1e-9);
        assert!((healthy(&s, "Kept").0.origin.z - 10.).abs() < 1e-9);
    }
    assert!((healthy(&reopened(&s), "Raised").0.origin.z - 13.).abs() < 1e-9);
}

#[test]
fn transform_face_patterns_carry_the_pivot_and_mirror_the_rotation() {
    for (command, params) in [
        ("solid.pattern.rectangular", json!({"features":["Tilt"],"dir1":[1,0,0],"count1":2,"spacing1":25})),
        ("solid.mirror", json!({"features":["Tilt"],"plane":{"origin":[20,0,0],"normal":[1,0,0]}})),
    ] {
        let mut s = slotted_block();
        run(&mut s, "solid.transform_face", json!({"face":[5,15,10],"axis":[0,-1,0],"angle":"10 deg","origin":[0,0,10],"name":"Tilt"}));
        no_errors(&s);
        run(&mut s, command, params);
        no_errors(&s);
        let measured = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        // Stock minus the slot, plus two triangular prisms (width 15, depth 30).
        let want = 40. * 30. * 10. - 10. * 30. * 5. + 30. * 15. * 15. * 10_f64.to_radians().det_tan();
        assert!((measured - want).abs() < 1e-5, "{command}: {measured} vs {want}");
    }
}

#[test]
fn transform_face_edits_each_rebuilt_body_not_the_source_or_a_coincident_neighbour() {
    for (command, params, count) in [
        ("solid.pattern.rectangular", json!({"features":["Stock","Tilt"],"dir1":[1,0,0],"count1":3,"spacing1":30}), 4),
        ("solid.mirror", json!({"features":["Tilt","Stock"],"plane":{"origin":[20,0,0],"normal":[1,0,0]}}), 3),
    ] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"operation":"new","body_name":"Block","name":"Stock"}));
        run(&mut s, "solid.box", json!({"corner":[30,0,0],"length":10,"width":10,"height":10,"operation":"new","body_name":"Neighbour"}));
        run(
            &mut s,
            "solid.transform_face",
            json!({"body":"Block","face":[5,5,10],"translate":[0,0,2],"axis":[0,-1,0],"origin":[0,0,10],"angle":"45 deg","name":"Tilt"}),
        );
        run(&mut s, command, params);
        no_errors(&s);
        let measured = run(&mut s, "inspect.measure", json!({}));
        let bodies = measured["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), count, "{command}: {measured}");
        for body in bodies {
            // Each copy has the same area 100 and mean roof height (12 + 22)/2. The
            // neighbour also holds the copied pick but must not receive any part of the edit.
            let want = if body["name"] == "Neighbour" { 1000. } else { 1700. };
            assert!((body["volume_mm3"].as_f64().unwrap() - want).abs() < 1e-6, "{command}: {body}");
        }
    }
}

#[test]
fn transform_face_on_a_placed_move_copy_is_not_applied_twice_by_a_mirror() {
    use solidcraft_kernel::api::record::Vec3;

    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Blank"}));
    run(&mut s, "solid.move", json!({"bodies":["Blank"],"translate":[20,0,0],"copy":true,"name":"Duplicate"}));
    let duplicate = s.model.state().bodies.last().unwrap().name.clone();
    run(&mut s, "solid.transform_face", json!({"body":duplicate,"face":[30,5,5],"translate":[2,0,0],"name":"Extend"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence":"Part:1","axis":[0,0,1],"angle":"90 deg","origin":[0,0,0],"translate":[50,0,0],"capture":true}),
    );
    run(&mut s, "solid.mirror", json!({"features":["Duplicate","Extend"],"plane":"YZ","name":"Echo"}));
    no_errors(&s);
    let echo = s.doc.find_feature("Echo").unwrap().id;
    let world = s.world_state().unwrap();
    let copy = world.bodies.iter().find(|b| b.feature == echo).unwrap();
    // The extended face is at local x=32, world y=32. The mirror changes x, not y.
    assert!(world.body(&duplicate).unwrap().body.face_at_point(Vec3::new(45., 32., 5.)).unwrap().is_some());
    assert!(copy.body.face_at_point(Vec3::new(-45., 32., 5.)).unwrap().is_some());
}

/// A plastic Boss keeps the history of the body it stands on (#494): the plate's faces still
/// take attached sketches, and so does the boss's own top, which follows its height.
#[test]
fn faces_after_a_boss_take_a_sketch_that_follows_it() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "boss_h", "expression": "12 mm"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 2, "name": "Plate"}));
    run(
        &mut s,
        "plastic.boss",
        json!({"position": [20, 20, 2], "diameter": 7, "height": "boss_h", "hole_diameter": 2.5, "fillet": 0.5, "name": "Boss"}),
    );
    no_errors(&s);
    sketch_on(&mut s, [5., 25., 2.], "OnPlate");
    sketch_on(&mut s, [80., 25., 1.], "OnSide");
    sketch_on(&mut s, [22.5, 20., 14.], "OnBoss");
    for name in ["OnPlate", "OnSide"] {
        healthy(&s, name);
    }
    let (top, certificate) = healthy(&s, "OnBoss");
    assert_eq!(certificate, Some(FaceCertificate::Lineage));
    assert!((top.origin.z - 14.).abs() < 1e-9, "{top:?}");
    run(&mut s, "parameters.change", json!({"name": "boss_h", "expression": "15 mm"}));
    no_errors(&s);
    assert!((healthy(&s, "OnBoss").0.origin.z - 17.).abs() < 1e-9);
    healthy(&reopened(&s), "OnBoss");
}

/// A Hole names its faces by the part they cut (a counterbore's floor is `F<hole>:cbore:base`),
/// and a pattern's copies of it as copies: each floor takes its own sketch, which follows the
/// counterbore's depth. The plate's faces stay attachable too.
#[test]
fn counterbore_floors_and_their_pattern_copies_take_a_sketch() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "cb", "expression": "3 mm"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 30, "height": 10, "name": "Plate"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 15, 10], "diameter": 5, "type": "counterbore", "cb_diameter": 10, "cb_depth": "cb", "name": "Hole"}),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 25, "name": "Row"}));
    no_errors(&s);
    for (name, x) in [("Seed", 18.5), ("Copy", 43.5), ("Top", 30.)] {
        sketch_on(&mut s, [x, 15., if name == "Top" { 10. } else { 7. }], name);
    }
    for name in ["Seed", "Copy"] {
        let (floor, certificate) = healthy(&s, name);
        assert_eq!(certificate, Some(FaceCertificate::Lineage), "{name}");
        assert!((floor.origin.z - 7.).abs() < 1e-9, "{name}: {floor:?}");
    }
    healthy(&s, "Top");
    run(&mut s, "parameters.change", json!({"name": "cb", "expression": "4 mm"}));
    no_errors(&s);
    for name in ["Seed", "Copy"] {
        assert!((healthy(&s, name).0.origin.z - 6.).abs() < 1e-9, "{name}");
    }
    healthy(&reopened(&s), "Copy");
}

/// The middle of the largest triangle of each flat face of the first body.
fn flat_faces(s: &Session) -> Vec<(usize, solidcraft_kernel::api::record::Vec3)> {
    let state = s.model.state();
    let body = &state.bodies[0].body;
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    (0..body.face_count())
        .filter(|index| body.planar_face(*index).is_some())
        .filter_map(|index| {
            let point = mesh
                .triangles
                .iter()
                .zip(&mesh.tri_face)
                .filter(|(_, f)| **f as usize == index)
                .filter_map(|(t, _)| mesh.tri(t))
                .max_by(|[a, b, c], [d, e, f]| (*b - *a).cross(*c - *a).len().total_cmp(&(*e - *d).cross(*f - *d).len()))
                .map(|[a, b, c]| (a + b + c) * (1.0 / 3.0))?;
            Some((index, point))
        })
        .collect()
}

/// Every flat face of the first body takes an attached sketch (#681: a flat face is a flat face,
/// whichever features it was merged from).
fn every_flat_face_takes_a_sketch(s: &mut Session) {
    no_errors(s);
    let faces = flat_faces(s);
    assert!(faces.len() >= 8, "{}", faces.len());
    let mut failed = Vec::new();
    for (index, point) in faces {
        match s.execute("sketch.create", &json!({"plane": {"face": point, "body": "Body1", "index": index}})) {
            Ok(made) => {
                run(s, "sketch.finish", json!({}));
                let id = made["sketch"].as_u64().unwrap();
                if !matches!(s.placed_document().sketch_face_attachment(id, &s.model), FaceAttachmentStatus::Healthy { .. }) {
                    failed.push(format!("face {index} at {point:?}: not healthy"));
                }
            }
            Err(e) => failed.push(format!("face {index} at {point:?}: {e}")),
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// #681: a block with a lower step joined flush beside it. The step's side walls continue the
/// block's (a Join merged them), and they take a sketch like every other flat face.
#[test]
fn every_flat_face_of_a_block_and_a_flush_step_takes_a_sketch() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 10, "name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 10], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "B", "distance": 5, "operation": "join", "name": "Step"}));
    every_flat_face_takes_a_sketch(&mut s);
}

/// #681 as reported: one sketch of a 2 x 2 grid, three cells extruded up (an elbow) and three
/// joined down (the inverse elbow).
#[test]
fn every_flat_face_of_an_elbow_up_and_an_elbow_down_takes_a_sketch() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Grid"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 20], [0, 20]], "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 20]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [20, 10]]}));
    run(&mut s, "sketch.finish", json!({}));
    let cells = |pts: [[f64; 2]; 3]| pts.iter().map(|p| json!({"point": p})).collect::<Vec<_>>();
    run(&mut s, "solid.extrude", json!({"sketch": "Grid", "distance": 10, "profiles": cells([[5., 5.], [15., 5.], [5., 15.]]), "name": "Up"}));
    let down = cells([[15., 5.], [5., 15.], [15., 15.]]);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Grid", "distance": 10, "direction": "negative", "operation": "join", "profiles": down, "name": "Down"}),
    );
    every_flat_face_takes_a_sketch(&mut s);
}

/// #565: Split Body by a plane a parameter moves (a raw plane, a construction plane or a sketch
/// line). The face the split cuts on each part is named after the half-space that cut it
/// (`F<split>:section`): a sketch and an offset plane attach to it and follow the plane.
#[test]
fn the_face_a_split_cuts_takes_a_sketch_and_an_offset_plane_that_follow_the_plane() {
    for tool in ["plane", "construction", "line"] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "split_x", "expression": "15 mm"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Block"}));
        let split = match tool {
            "plane" => json!({"body": "Block", "plane": {"origin": ["split_x", 0, 0], "normal": [1, 0, 0]}}),
            "construction" => {
                run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": "split_x", "name": "Cut"}));
                json!({"body": "Block", "plane": "Cut"})
            }
            _ => {
                let id = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Guide"}))["sketch"].as_u64().unwrap();
                run(&mut s, "sketch.line", json!({"points": [[15, -10], [15, 30]], "ids": ["cut"], "connect": false}));
                run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "cut", "mode": "vertical"}));
                run(&mut s, "sketch.dimension", json!({"entities": ["origin", "cut.start"], "type": "horizontal", "value": "split_x"}));
                run(&mut s, "sketch.finish", json!({}));
                json!({"body": "Block", "sketch": id, "line": "cut"})
            }
        };
        run(&mut s, "solid.split_body", split);
        no_errors(&s);
        // Each part's cut face (the two lie on one another, so each is picked by body and index).
        let cut_face = |s: &Session, body: &str, x: f64| {
            let state = s.model.state();
            let b = &state.body(body).unwrap().body;
            let index = (0..b.face_count())
                .find(|i| b.planar_face(*i).is_some_and(|p| p.normal().x.abs() > 0.999 && (p.origin.x - x).abs() < 1e-9))
                .unwrap_or_else(|| panic!("{tool}: no cut face on `{body}`"));
            json!({"face": [x, 10, 5], "body": body, "index": index})
        };
        let mut normals = Vec::new();
        for (k, body) in ["Block", "Block (1)"].into_iter().enumerate() {
            let pick = cut_face(&s, body, 15.);
            run(&mut s, "sketch.create", json!({"plane": pick, "name": format!("OnCut{k}")}));
            run(&mut s, "sketch.finish", json!({}));
            let (plane, certificate) = healthy(&s, &format!("OnCut{k}"));
            assert_eq!(certificate, Some(FaceCertificate::Lineage), "{tool} {body}");
            assert!((plane.origin.x - 15.).abs() < 1e-9 && plane.normal().x.abs() > 0.999, "{tool} {body}: {plane:?}");
            normals.push(plane.normal().x);
            let pick = cut_face(&s, body, 15.);
            run(&mut s, "construct.plane.offset", json!({"base": pick, "offset": 2, "name": format!("Off{k}")}));
        }
        assert!(normals[0] * normals[1] < 0., "{tool}: the two cut faces face each other's way: {normals:?}");
        no_errors(&s);

        run(&mut s, "parameters.change", json!({"name": "split_x", "expression": "20 mm"}));
        no_errors(&s);
        let offset = |s: &Session, name: &str| {
            let feature = s.doc.find_feature(name).map(|f| f.id).unwrap();
            let state = s.model.state();
            match state.construct.iter().find(|c| c.feature == feature).map(|c| &c.geom) {
                Some(solidcraft_doc::construct::ConstructGeom::Plane(p)) => *p,
                other => panic!("{tool} {name}: {other:?}"),
            }
        };
        for (k, n) in normals.iter().enumerate() {
            let (plane, _) = healthy(&s, &format!("OnCut{k}"));
            assert!((plane.origin.x - 20.).abs() < 1e-9 && (plane.normal().x - n).abs() < 1e-9, "{tool} OnCut{k}: {plane:?}");
            let off = offset(&s, &format!("Off{k}"));
            assert!((off.origin.x - (20. + 2. * n)).abs() < 1e-9, "{tool} Off{k}: {off:?}");
        }
        let t = reopened(&s);
        for k in 0..2 {
            assert!((healthy(&t, &format!("OnCut{k}")).0.origin.x - 20.).abs() < 1e-9, "{tool} reopened OnCut{k}");
        }
    }
}

/// A case's wall (a block with a rib across its top) and a cover extruded above it from an
/// offset start, cut by the wall so the rib leaves a groove across the cover's underside, with a
/// pocket in the cover mirrored twice. Both caps of the cover lie above its sketch plane.
fn grooved_cover() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "wall_h", "expression": "10 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "WallSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -15], "p1": [20, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "WallSketch", "distance": "wall_h", "name": "Wall"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "RibSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2, -15], "p1": [2, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "RibSketch", "distance": 1, "start_offset": "wall_h", "operation": "join", "targets": ["Body1"], "name": "Rib"}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "CoverSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -15], "p1": [20, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "CoverSketch", "distance": 5, "start_offset": "wall_h", "operation": "new_body", "name": "Cover"}));
    run(&mut s, "solid.combine", json!({"target": "Body2", "tools": ["Body1"], "operation": "cut", "keep_tools": true, "name": "Groove"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PocketSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 8], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "PocketSketch", "distance": 3, "start_offset": "wall_h + 2 mm", "operation": "cut", "targets": ["Body2"], "name": "Pocket"}),
    );
    run(&mut s, "solid.mirror", json!({"features": ["Pocket"], "plane": "YZ", "name": "MirrorX"}));
    run(&mut s, "solid.mirror", json!({"features": ["Pocket", "MirrorX"], "plane": "XZ", "name": "MirrorY"}));
    no_errors(&s);
    s
}

/// Both caps of an extrude from an offset start lie on one side of its sketch plane, so their
/// height gives both one role (`top`, numbered `top#1` and `top#2`), and the pieces of its
/// underside the groove left are named after that shared role. Each cap also answers to the end
/// it closes (`cap:low`, `cap:high`): the pieces take a sketch by it that keeps its attachment,
/// without a fixed plane, and follows them when the offset changes (T-1986). The faces' names
/// stay as they were.
#[test]
fn the_split_underside_of_an_extrude_from_an_offset_start_takes_a_sketch() {
    let mut s = grooved_cover();
    let cover = s.doc.find_feature("Cover").map(|f| f.id).unwrap();
    let state = s.model.state();
    let body = state.bodies.iter().find(|b| b.name == "Body2").unwrap();
    let names = solidcraft_doc::naming::face_names(body);
    assert!(names.iter().any(|n| n == &format!("F{cover}:top#2")), "{names:?}");
    let under: Vec<&String> = names.iter().filter(|n| n.starts_with(&format!("F{cover}:top#[")) && n.ends_with("]#1")).collect();
    assert_eq!(under.len(), 2, "the groove splits the underside in two: {names:?}");

    let faces = run(&mut s, "model.faces", json!({"body": "Body2"}));
    let piece = |x: f64| {
        let face = faces["faces"].as_array().unwrap().iter().find(|f| {
            let c = &f["centroid"];
            (c[2].as_f64().unwrap() - 10.).abs() < 1e-6 && c[0].as_f64().unwrap() * x > 0.
        });
        let face = face.unwrap_or_else(|| panic!("no underside piece at x {x}: {faces}"));
        (face["index"].as_u64().unwrap(), face["point"].clone())
    };
    for (name, x) in [("UnderLeft", -10.), ("UnderRight", 10.)] {
        let (index, point) = piece(x);
        run(&mut s, "sketch.create", json!({"plane": {"body": "Body2", "face": point, "index": index}, "name": name}));
        run(&mut s, "sketch.finish", json!({}));
        let (plane, certificate) = healthy(&s, name);
        assert_eq!(certificate, Some(FaceCertificate::Lineage), "{name}");
        let FaceAttachmentStatus::Healthy { target, .. } = status(&s, name) else { panic!("{name}") };
        assert_eq!(target.name, format!("F{cover}:cap:low"), "{name}");
        assert!((plane.normal().z + 1.).abs() < 1e-9 && (plane.origin.z - 10.).abs() < 1e-9, "{name}: {plane:?}");
    }
    sketch_on(&mut s, [0., 0., 15.], "OnTop");
    run(&mut s, "parameters.change", json!({"name": "wall_h", "expression": "12 mm"}));
    no_errors(&s);
    for (name, z) in [("UnderLeft", 12.), ("UnderRight", 12.), ("OnTop", 17.)] {
        assert!((healthy(&s, name).0.origin.z - z).abs() < 1e-9, "{name}");
    }
    let t = reopened(&s);
    for (name, z) in [("UnderLeft", 12.), ("UnderRight", 12.), ("OnTop", 17.)] {
        assert!((healthy(&t, name).0.origin.z - z).abs() < 1e-9, "{name}");
    }
}

/// A sketch on the floor of a pocket cut from an offset start, attached while the floor was the
/// pocket's only cap (`top`, by its height), stays on the floor when a wider pocket reaches under
/// a boss: the pocket's start cap then shows there as a small ceiling, also named `top` (both caps
/// lie above the sketch plane). The floor faces up and the ceiling down, so the sketch, its
/// projection of the floor's outline and the cut it makes keep to the floor.
#[test]
fn a_sketch_on_a_pocket_floor_stays_there_when_the_pocket_reaches_under_a_boss() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "4 mm"}));
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"corner": [5, -2, 10], "length": 4, "width": 4, "height": 10, "operation": "join", "targets": ["Block"]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "PocketSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "radius", "value": "r"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "PocketSketch", "operation": "cut", "direction": "negative", "distance": "1 mm", "from": [0, -15, 10], "targets": ["Block"], "name": "Pocket"}),
    );
    sketch_on(&mut s, [-1., -1., 9.], "OnFloor");
    run(
        &mut s,
        "solid.extrude",
        json!({"faces": [[-1, -1, 9]], "operation": "cut", "direction": "negative", "distance": "0.5 mm", "targets": ["Block"], "name": "FloorCut"}),
    );
    no_errors(&s);
    let pocket = s.doc.find_feature("Pocket").map(|f| f.id).unwrap();
    let FaceAttachmentStatus::Healthy { target, .. } = status(&s, "OnFloor") else { panic!("{:?}", status(&s, "OnFloor")) };
    assert_eq!(target.name, format!("F{pocket}:top"), "attached while the floor was the only cap");
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "5.5 mm"}));
    no_errors(&s);
    let state = s.model.state();
    let names = solidcraft_doc::naming::face_names(state.bodies.iter().find(|b| b.name == "Block").unwrap());
    // The floor cut took the floor's name with it; the ceiling under the boss keeps the shared one.
    assert!(names.iter().any(|n| n.starts_with(&format!("F{pocket}:top#["))), "the ceiling under the boss: {names:?}");
    let sketch = s.doc.find_feature("OnFloor").map(|f| f.id).unwrap();
    for t in [&s, &reopened(&s)] {
        let (plane, _) = healthy(t, "OnFloor");
        assert!((plane.normal().z - 1.).abs() < 1e-9 && (plane.origin.z - 9.).abs() < 1e-9, "{plane:?}");
        // The projected outline is the floor's (the whole disc: the boss stands above it), not the
        // ceiling's under the boss (under 2 mm²).
        let state = t.model.state();
        let largest = state.sketch(sketch).unwrap().profiles.iter().map(|p| p.area).fold(0., f64::max);
        let disc = std::f64::consts::PI * 5.5 * 5.5;
        assert!((largest - disc).abs() < 1e-6 * disc, "the floor's outline: {largest} mm², want {disc}");
    }
    // The block and boss, less the pocket and the floor cut under the whole floor (1.5 mm deep).
    let volume = run(&mut s, "inspect.measure", json!({"bodies": ["Block"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let want = 40. * 40. * 10. + 4. * 4. * 10. - 1.5 * std::f64::consts::PI * 5.5 * 5.5;
    assert!((volume - want).abs() < 1e-6 * want, "volume {volume}, want {want}");
}

/// A sketch attached to a piece of the low cap of an extrude from an offset start still finds that
/// cap when the offset moves across the sketch plane, so the caps lie on both sides of it and are
/// named `bottom` and `top` by their height: the cap answers to the end it closes wherever its
/// start lies, and the design reopens with the sketch on it. The plate sits on a base with a rib
/// across its top, which cuts the plate and is kept (as in `grooved_cover`), all placed by `off`.
/// A tapered plate's caps answer to their ends too.
#[test]
fn a_sketch_on_a_split_low_cap_follows_it_when_the_offset_crosses_the_sketch_plane() {
    split_low_cap_across_the_sketch_plane(None);
    split_low_cap_across_the_sketch_plane(Some("3 deg"));
}

fn split_low_cap_across_the_sketch_plane(taper: Option<&str>) {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "off", "expression": "10 mm"}));
    let rectangle = |s: &mut Session, name: &str, p0: [f64; 2], p1: [f64; 2]| {
        run(s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(s, "sketch.finish", json!({}));
    };
    rectangle(&mut s, "BaseSketch", [-20., -15.], [20., 15.]);
    run(&mut s, "solid.extrude", json!({"sketch": "BaseSketch", "distance": 5, "start_offset": "off - 5 mm", "name": "Base"}));
    rectangle(&mut s, "RibSketch", [-2., -15.], [2., 15.]);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "RibSketch", "distance": 1, "start_offset": "off", "operation": "join", "targets": ["Body1"], "name": "Rib"}),
    );
    rectangle(&mut s, "PlateSketch", [-20., -15.], [20., 15.]);
    let mut plate = json!({"sketch": "PlateSketch", "distance": 5, "start_offset": "off", "operation": "new_body", "name": "Plate"});
    if let Some(taper) = taper {
        plate["taper"] = json!(taper);
    }
    run(&mut s, "solid.extrude", plate);
    run(&mut s, "solid.combine", json!({"target": "Body2", "tools": ["Body1"], "operation": "cut", "keep_tools": true, "name": "Groove"}));
    no_errors(&s);
    let plate_id = s.doc.find_feature("Plate").map(|f| f.id).unwrap();
    let faces = run(&mut s, "model.faces", json!({"body": "Body2"}));
    let face = faces["faces"].as_array().unwrap().iter().find(|f| {
        let c = &f["centroid"];
        (c[2].as_f64().unwrap() - 10.).abs() < 1e-6 && c[0].as_f64().unwrap() < 0.
    });
    let face = face.unwrap_or_else(|| panic!("{taper:?}: no underside piece: {faces}"));
    let pick = json!({"body": "Body2", "face": face["point"].clone(), "index": face["index"].clone()});
    run(&mut s, "sketch.create", json!({"plane": pick, "name": "Under"}));
    run(&mut s, "sketch.finish", json!({}));
    let FaceAttachmentStatus::Healthy { target, plane, .. } = status(&s, "Under") else { panic!("{:?}", status(&s, "Under")) };
    assert_eq!(target.name, format!("F{plate_id}:cap:low"), "{taper:?}");
    assert!((plane.origin.z - 10.).abs() < 1e-9, "{taper:?}: {plane:?}");
    // The plate now runs from z -2 to 3, across the sketch plane.
    run(&mut s, "parameters.change", json!({"name": "off", "expression": "-2 mm"}));
    no_errors(&s);
    assert!((healthy(&s, "Under").0.origin.z + 2.).abs() < 1e-9, "{taper:?}");
    let t = reopened(&s);
    assert!((healthy(&t, "Under").0.origin.z + 2.).abs() < 1e-9, "{taper:?}");
}

/// A box with a joined cylinder, a suppressed hole far from it and a rib between the cylinder's
/// side and top. The rib's end face is one of the faces its feature numbers.
fn rib_on_a_cylinder() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 180, "width": 160, "height": 8, "corner": [-50, -80, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 60, "base": [0, 0, 0], "operation": "join"}));
    run(&mut s, "solid.hole", json!({"position": [-45, -70, 8], "diameter": 6, "name": "Far"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Far", "suppressed": true}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "flip": "x"}));
    run(&mut s, "sketch.line", json!({"points": [[40, 60], [80, 26]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.rib", json!({"thickness": 2, "curves": ["l1"], "name": "Rib1"}));
    no_errors(&s);
    s
}

/// The middle of the rib's end face, and of its copy turned 60 degrees about Z.
const RIB_END: [f64; 3] = [72.35, 0.0, 17.0];
const RIB_END_COPY: [f64; 3] = [36.175, 62.656937963804126, 17.0];

fn v(p: [f64; 3]) -> solidcraft_kernel::api::record::Vec3 {
    solidcraft_kernel::api::record::Vec3::new(p[0], p[1], p[2])
}

/// The name of the face a name and a point find, `None` when they find none.
fn found_face(s: &Session, name: &str, at: [f64; 3]) -> Option<String> {
    let state = s.model.state();
    let hit = solidcraft_doc::naming::locate_face(&state, name, v(at))?;
    Some(solidcraft_doc::naming::face_names(&state.bodies[hit.body])[hit.face].to_string())
}

/// The name of the face with its middle at `at`.
fn face_at_middle(s: &mut Session, at: [f64; 3]) -> String {
    let faces = run(s, "model.faces", json!({"body": "Body1"}));
    let near = |f: &&Value| (0..3).all(|k| (f["centroid"][k].as_f64().unwrap() - at[k]).abs() < 1e-6);
    let face = faces["faces"].as_array().unwrap().iter().find(near).unwrap_or_else(|| panic!("no face at {at:?}: {faces}"));
    face["name"].as_str().unwrap().to_string()
}

/// The points of sketch `sketch` as the model has them, its links read again (the document keeps
/// those of the sketch's last edit).
fn linked_points(s: &Session, sketch: &str) -> Vec<[f64; 2]> {
    let id = s.doc.find_feature(sketch).unwrap().id;
    let state = s.model.state();
    let solved = state.sketches.iter().find(|k| k.feature == id).unwrap_or_else(|| panic!("{sketch}"));
    let saved = serde_json::to_value(&solved.sketch).unwrap();
    saved["points"].as_array().unwrap().iter().map(|p| [p["pos"][0].as_f64().unwrap(), p["pos"][1].as_f64().unwrap()]).collect()
}

fn assert_same_points(a: &[[f64; 2]], b: &[[f64; 2]]) {
    assert_eq!(a.len(), b.len(), "{a:?} {b:?}");
    assert!(a.iter().zip(b).all(|(p, q)| (p[0] - q[0]).abs() < 1e-6 && (p[1] - q[1]).abs() < 1e-6), "{a:?} {b:?}");
}

/// #33935: the kernel's face order decides the number in a numbered face name (`F6:face:28`), so
/// an edit that adds a face elsewhere, or a kernel update, renumbers the faces of a patterned
/// rib. A sketch and Project links saved on a copy keep the face their saved point lies on.
#[test]
fn a_numbered_face_of_a_patterned_rib_is_found_at_its_saved_point_after_renumbering() {
    let mut s = rib_on_a_cylinder();
    run(&mut s, "solid.pattern.circular", json!({"features": ["Rib1"], "axis": "Z", "count": 3, "angle": "60 deg", "name": "Pat"}));
    let (end, copy) = (face_at_middle(&mut s, RIB_END), face_at_middle(&mut s, RIB_END_COPY));
    assert!(end.contains(":face:") && copy.contains(":face:"), "{end} {copy}");
    let frames = [
        ("OnEnd", &end, RIB_END, [0.0, 1.0, 0.0], [0.647_648_420_095_540_5, 0.0, 0.761_939_317_759_459_3]),
        (
            "OnCopy",
            &copy,
            RIB_END_COPY,
            [-0.866_025_403_784_438_6, 0.5, 0.0],
            [0.323_824_210_047_770_3, 0.560_879_984_523_594_1, 0.761_939_317_759_459_3],
        ),
    ];
    for (name, face, at, x_dir, y_dir) in frames {
        let plane = json!({"type": "face", "at": at, "name": face, "plane": {"origin": at, "x_dir": x_dir, "y_dir": y_dir}});
        let sketch =
            json!({"constraints": [], "counters": {}, "curves": [], "links": [], "points": [{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}]});
        run(&mut s, "timeline.add", json!({"feature": {"type": "sketch", "name": name, "suppressed": false, "plane": plane, "sketch": sketch}}));
    }
    // The edge between the copy's end and its side: its name holds the end's number.
    let corner = [RIB_END_COPY[0] - 0.866_025_403_784_438_6, RIB_END_COPY[1] + 0.5, RIB_END_COPY[2]];
    for (name, pick) in [("FaceLink", json!({"face": RIB_END_COPY})), ("EdgeLink", json!({"edge": corner}))] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.project", json!({"refs": [pick]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    no_errors(&s);
    let (face_link, edge_link) = (linked_points(&s, "FaceLink"), linked_points(&s, "EdgeLink"));

    // The hole adds a face ahead of the rib's: every number after it moves.
    run(&mut s, "timeline.suppress", json!({"feature": "Far", "suppressed": false}));
    assert_ne!(face_at_middle(&mut s, RIB_END_COPY), copy, "the copy's end was renumbered");
    for t in [&s, &reopened(&s)] {
        no_errors(t);
        assert_same_points(&linked_points(t, "FaceLink"), &face_link);
        assert_same_points(&linked_points(t, "EdgeLink"), &edge_link);
    }
    let now = face_at_middle(&mut s, RIB_END_COPY);
    assert_eq!(found_face(&s, &copy, RIB_END_COPY), Some(now.clone()));

    // A number that a face of another kind holds now is not that face: the saved point decides.
    let other = sliver(&mut s, copy.split_once(':').unwrap().0);
    assert_eq!(found_face(&s, &other, RIB_END_COPY), Some(now.clone()));
    // With no face at the point, the number is followed, as a face a dimension moved is.
    assert_eq!(found_face(&s, &other, [100.0, 0.0, 8.0]), Some(other.clone()));
    let gone = format!("{}:face:999", copy.split_once(':').unwrap().0);
    assert_eq!(found_face(&s, &gone, corner), None, "two faces hold the point: pick it again");

    // A Project link whose number a face of another kind holds now does not take that face.
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let link = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "FaceLink").unwrap();
    assert!(link["sketch"]["links"][0]["face_name"].is_string(), "{link}");
    link["sketch"]["links"][0]["face_name"] = json!(other);
    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    t.refresh();
    no_errors(&t);
    assert_same_points(&linked_points(&t, "FaceLink"), &face_link);
}

/// The name of one of the narrow slivers feature `maker` numbers beside its end faces.
fn sliver(s: &mut Session, maker: &str) -> String {
    let faces = run(s, "model.faces", json!({"body": "Body1"}));
    let narrow = |f: &&Value| f["area"].as_f64().unwrap() < 1.0 && f["name"].as_str().unwrap().starts_with(&format!("{maker}:face:"));
    let face = faces["faces"].as_array().unwrap().iter().find(narrow).unwrap_or_else(|| panic!("{faces}"));
    face["name"].as_str().unwrap().to_string()
}

/// A sketch saved on a face by its number, as earlier builds stored it.
fn add_numbered_sketch(s: &mut Session, name: &str, face: &str, at: [f64; 3], x_dir: [f64; 3], y_dir: [f64; 3]) {
    let plane = json!({"type": "face", "at": at, "name": face, "plane": {"origin": at, "x_dir": x_dir, "y_dir": y_dir}});
    let sketch =
        json!({"constraints": [], "counters": {}, "curves": [], "links": [], "points": [{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}]});
    run(s, "timeline.add", json!({"feature": {"type": "sketch", "name": name, "suppressed": false, "plane": plane, "sketch": sketch}}));
}

fn project(s: &mut Session, sketch: &str, pick: Value) {
    run(s, "sketch.create", json!({"plane": "XY", "name": sketch}));
    run(s, "sketch.project", json!({"refs": [pick]}));
    run(s, "sketch.finish", json!({}));
}

/// The end face's frame: along the rib's width, and up its slope.
const END_X: [f64; 3] = [0.0, 1.0, 0.0];
const END_Y: [f64; 3] = [0.647_648_420_095_540_5, 0.0, 0.761_939_317_759_459_3];

/// #33935: a rib's line moved takes its end face along; a numbered sketch and Project link on it
/// follow the face, though their saved point is on no face any more.
#[test]
fn a_numbered_rib_face_a_line_edit_moved_is_still_followed() {
    let mut s = rib_on_a_cylinder();
    let end = face_at_middle(&mut s, RIB_END);
    assert!(end.contains(":face:"), "{end}");
    add_numbered_sketch(&mut s, "OnEnd", &end, RIB_END, END_X, END_Y);
    project(&mut s, "FaceLink", json!({"face": RIB_END}));
    no_errors(&s);
    let before = linked_points(&s, "FaceLink");

    run(&mut s, "sketch.edit", json!({"sketch": "Sketch1"}));
    run(&mut s, "sketch.move_point", json!({"point": "l1.end", "to": [85, 21.75]}));
    run(&mut s, "sketch.finish", json!({}));
    no_errors(&s);
    let faces = run(&mut s, "model.faces", json!({"body": "Body1"}));
    let moved = faces["faces"].as_array().unwrap().iter().find(|f| f["name"] == end.as_str()).unwrap_or_else(|| panic!("{faces}"));
    let middle = [0, 1, 2].map(|k| moved["centroid"][k].as_f64().unwrap());
    assert!((middle[0] - RIB_END[0]).abs() > 1.0, "the end face moved: {middle:?}");
    project(&mut s, "Fresh", json!({"face": middle}));
    let now = linked_points(&s, "FaceLink");
    assert!((now[1][0] - before[1][0]).abs() > 1.0 || (now[0][0] - before[0][0]).abs() > 1.0, "{before:?} {now:?}");
    assert_same_points(&now, &linked_points(&s, "Fresh"));
    for t in [&s, &reopened(&s)] {
        no_errors(t);
        assert_eq!(found_face(t, &end, RIB_END), Some(end.clone()));
    }
}

/// #33935: a pattern's angle edited moves another copy to where a copy was picked. A numbered
/// reference keeps to its copy; it never takes the one now at its saved point.
#[test]
fn a_numbered_face_of_a_pattern_copy_keeps_to_its_copy_when_another_moves_there() {
    let mut s = rib_on_a_cylinder();
    run(&mut s, "parameters.add", json!({"name": "spread", "expression": "90 deg"}));
    run(&mut s, "solid.pattern.circular", json!({"features": ["Rib1"], "axis": "Z", "count": 3, "angle": "spread", "name": "Pat"}));
    let (sin, cos) = (std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2);
    let at = [RIB_END[0] * cos, RIB_END[0] * sin, RIB_END[2]];
    let copy = face_at_middle(&mut s, at);
    assert!(copy.contains(":face:"), "{copy}");
    add_numbered_sketch(&mut s, "OnCopy", &copy, at, [-sin, cos, 0.0], [END_Y[0] * cos, END_Y[0] * sin, END_Y[2]]);
    project(&mut s, "FaceLink", json!({"face": at}));
    no_errors(&s);
    let before = linked_points(&s, "FaceLink");

    run(&mut s, "parameters.change", json!({"name": "spread", "expression": "45 deg"}));
    // The second copy now stands where the first was picked.
    assert_ne!(face_at_middle(&mut s, at), copy);
    assert_eq!(found_face(&s, &copy, at), Some(copy.clone()));
    // The link reads the copy it was made from, at 22.5 degrees now. Its straight edges have no
    // names to carry them through a turn, so it keeps its outline and asks to be picked again.
    let id = s.doc.find_feature("FaceLink").map(|f| f.id).unwrap();
    let state = s.model.state();
    let link = serde_json::to_value(&state.sketches.iter().find(|k| k.feature == id).unwrap().sketch).unwrap();
    let read = &link["links"][0]["source"]["at"];
    let slope = read[1].as_f64().unwrap() / read[0].as_f64().unwrap();
    assert!((slope - (std::f64::consts::SQRT_2 - 1.0)).abs() < 0.05, "{link}");
    let warning = s.model.results.iter().find(|r| r.id == id).and_then(|r| r.warning.clone());
    assert!(warning.as_deref().is_some_and(|w| w.contains("pick the face again")), "{warning:?}");
    assert_same_points(&linked_points(&s, "FaceLink"), &before);
    // The sketch's copy has turned from its saved plane: it asks to be picked again.
    let sketch = s.doc.find_feature("OnCopy").map(|f| f.id).unwrap();
    let error = s.model.results.iter().find(|r| r.id == sketch).and_then(|r| r.error.clone());
    assert!(error.as_deref().is_some_and(|e| e.contains("reselect")), "{error:?}");
}

/// A plain rib's numbered names are read at the reach they always were: a saved point a little
/// off the face or the edge still finds it.
#[test]
fn a_plain_ribs_numbered_names_allow_the_reach_they_always_did() {
    let mut s = rib_on_a_cylinder();
    let end = face_at_middle(&mut s, RIB_END);
    // 0.01 mm off the end face, along its normal.
    let off = [RIB_END[0] + 0.0076, RIB_END[1], RIB_END[2] - 0.0065];
    let gone = format!("{}:face:999", end.split_once(':').unwrap().0);
    assert_eq!(found_face(&s, &gone, off), Some(end.clone()));

    // The edge between the end and a wall, saved the same 0.01 mm off it.
    let corner = [RIB_END[0], RIB_END[1] + 1.0, RIB_END[2]];
    project(&mut s, "EdgeLink", json!({"edge": corner}));
    no_errors(&s);
    let before = linked_points(&s, "EdgeLink");
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let feature = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "EdgeLink").unwrap();
    let link = &mut feature["sketch"]["links"][0];
    let name = link["edge_name"].as_str().unwrap_or_else(|| panic!("{link}")).to_string();
    assert!(name.contains(&end), "{name}");
    link["edge_name"] = json!(name.replace(&end, &gone));
    link["source"]["at"] = json!([corner[0] + 0.0076, corner[1], corner[2] - 0.0065]);
    let mut t = crate::session_new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    t.refresh();
    no_errors(&t);
    assert_same_points(&linked_points(&t, "EdgeLink"), &before);
}

/// #33935: a mirrored rib's numbered faces are found at the saved point, as a patterned one's are.
#[test]
fn a_numbered_face_of_a_mirrored_rib_is_found_at_its_saved_point() {
    let mut s = rib_on_a_cylinder();
    // The plane at 30 degrees about Z: the rib's copy stands at 60 degrees.
    let plane = json!({"origin": [0, 0, 0], "normal": [-0.5, 0.866_025_403_784_438_6, 0]});
    let mirror = run(&mut s, "solid.mirror", json!({"features": ["Rib1"], "plane": plane}));
    no_errors(&s);
    let at = RIB_END_COPY;
    let now = face_at_middle(&mut s, at);
    let gone = format!("F{}:face:999", mirror["feature"]);
    assert_eq!(found_face(&s, &gone, at), Some(now));
}

/// A 40 x 30 x 10 block, its top edges at x = 40 and x = 0 rounded 2 mm, the round at x = 40 cut in
/// two by a slot (x from 35, y 14 to 16, 5 deep), and `Copy`, an Offset of 0 mm of the face at
/// `pick`, whose saved name is then `saved`.
fn copy_beside_a_round(pick: [f64; 3], saved: &str) -> Value {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "long", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "long", "width": 30, "height": 10, "body_name": "Body1"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10], [0, 15, 10]], "radius": 2}));
    let slot = json!({"corner": [35, 14, 5], "length": 30, "width": 2, "height": 10, "operation": "cut", "targets": ["Body1"]});
    run(&mut s, "solid.box", slot);
    run(&mut s, "surface.offset", json!({"faces": [pick], "distance": 0, "body": "Body1", "body_name": "Copy", "name": "Copied"}));
    no_errors(&s);
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let copied = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Copied").unwrap();
    assert!(copied["face_names"][0].is_string(), "{copied}");
    copied["face_names"] = json!([saved]);
    doc
}

fn copy_area(s: &Session) -> f64 {
    let state = s.model.state();
    solidcraft_kernel::measure(&state.body("Copy").unwrap().body).unwrap().area
}

/// [`copy_beside_a_round`] opened from a file with no bodies, which an older build saved.
fn opened_without_bodies(pick: [f64; 3], saved: &str) -> Session {
    open_as_older(copy_beside_a_round(pick, saved))
}

/// `doc` opened from a file with no bodies, which an older build saved.
fn open_as_older(mut doc: Value) -> Session {
    doc["rounds_named_before"] = json!(true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("block.json");
    std::fs::write(&path, doc.to_string()).unwrap();
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// #36528: 0.70.0 could name a face beside a round as a numbered piece of that round. With no saved
/// body to tell the face by, its saved point does where the name finds nothing: the top between the
/// two rounds less the slot, 36 x 30 - 3 x 2 mm², not a piece of a round, pi / 2 x 2 x 14 mm² =
/// 44.0 mm². The step has the top's name then, and a longer block's top is copied, 10 mm longer.
#[test]
fn a_face_saved_as_a_piece_of_the_round_beside_it_is_found_at_its_saved_point() {
    let top = [20.0, 15.0, 10.0];
    let mut s = opened_without_bodies(top, "F2:blend(F1:+x|F1:+z)#3");
    no_errors(&s);
    assert!((copy_area(&s) - 1074.0).abs() < 1e-6, "{}", copy_area(&s));
    assert_eq!(s.doc.find_feature("Copied").unwrap().face_names, ["F1:+z"]);
    assert!(!s.is_dirty() && s.undo.is_empty(), "nothing unsaved and nothing to undo");
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "50 mm"}));
    no_errors(&s);
    // The slot stays at x = 35 to 65: it cuts the top from there to its round at x = 48.
    assert!((copy_area(&s) - (46.0 * 30.0 - 13.0 * 2.0)).abs() < 1e-6, "{}", copy_area(&s));
    // A name that finds a piece of the round keeps it, also at a point on the top: the piece from
    // the slot to the end of the edge, a quarter circle of 2 mm, 14 mm long.
    let kept = opened_without_bodies(top, "F2:blend(F1:+x|F1:+z)#[F1:+y]");
    no_errors(&kept);
    assert!((copy_area(&kept) - 14.0 * std::f64::consts::PI).abs() < 1e-3, "{}", copy_area(&kept));
    // A name that fits, at a point on no face: the name stands.
    let piece = "F2:blend(F1:+x|F1:+z)#[F1:+y,F3:+y]";
    let half = 2.0 * std::f64::consts::FRAC_1_SQRT_2;
    let kept = opened_without_bodies([38.0 + half, 22.0, 8.0 + half], piece);
    no_errors(&kept);
    assert_eq!(kept.doc.find_feature("Copied").unwrap().face_names, [piece]);
}

/// Open fixture `file` in one of the two modes: `with_window` = true shows it as 0.70.0 saved it
/// and rebuilds beside the window; `with_window` = false rebuilds before showing.
fn open_fixture_mode(file: &str, with_window: bool) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = crate::session();
    if with_window {
        s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    }
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    if with_window {
        s.settle_recheck(true);
    }
    if s.undo.is_empty() {
        assert!(!s.is_dirty(), "a new name for a face is nothing unsaved");
    } else {
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(s.undo.is_empty(), "a new name for a face is nothing to undo");
    no_errors(&s);
    s
}

/// Fixture `file`, opened and rebuilt: shown at once as 0.70.0 saved it and rebuilt beside the window,
/// and rebuilt before it is shown. A body that comes out otherwise now is kept as it was saved, with a
/// step to undo: that is undone, so each has every body as rebuilt.
fn both_opens(file: &str) -> [Session; 2] {
    std::thread::scope(|scope| {
        let window =
            std::thread::Builder::new().stack_size(8 << 20).spawn_scoped(scope, || open_fixture_mode(file, true)).expect("spawn window open");
        let rebuilt = open_fixture_mode(file, false);
        [window.join().expect("window open"), rebuilt]
    })
}

/// `post-side-named-after-its-rim-round-0.70.0.sc` was saved by SolidCraft 0.70.0: a 20 x 20 mm
/// post with a side boss whose foot is rounded 4 mm, both rims rounded 2 mm, and `Copy`, an Offset
/// of 0 mm of the post's side, 549.938 mm², which 0.70.0 named as piece 6 of the rims' round
/// (#36528). The copy is still the side, not the piece of the round beside it, 21.472 mm².
#[test]
fn a_posts_side_saved_as_a_piece_of_its_rim_round_by_0_70_0_stays_the_side() {
    for s in both_opens("post-side-named-after-its-rim-round-0.70.0.sc") {
        assert!((copy_area(&s) - 549.938).abs() < 5e-3, "{} mm²", copy_area(&s));
    }
}

/// `post-rim-round-piece-0.70.0.sc` was saved by SolidCraft 0.70.0: the same post, and `Copy`, an
/// Offset of 0 mm of the piece of the lower rim's round under the boss, 21.472 mm². `post-shelled-0.70.0.sc`
/// has rims rounded 2.3 mm and is shelled 1 mm through the boss's end, and the piece is 25.947 mm²;
/// its body holds faces 0.70.0 did not check. `post-shelled-smaller-rims-0.70.0.sc` has rims rounded
/// 1.7 mm, and the piece is 17.155 mm². The copies are still those pieces, whatever pieces the
/// round has now.
#[test]
fn a_rim_rounds_piece_picked_in_0_70_0_is_still_that_piece() {
    let cases = [
        ("post-rim-round-piece-0.70.0.sc", 21.472_437_723, true),
        ("post-rim-round-piece-0.70.0.sc", 21.472_437_723, false),
        ("post-shelled-0.70.0.sc", 25.946_966, true),
        ("post-shelled-0.70.0.sc", 25.946_966, false),
        ("post-shelled-smaller-rims-0.70.0.sc", 17.155_207_452, true),
        ("post-shelled-smaller-rims-0.70.0.sc", 17.155_207_452, false),
    ];
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(cases.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(file, saved, with_window)) = cases.get(i) else { break };
                            let s = open_fixture_mode(file, with_window);
                            // Two builds may fit the piece's ends a micrometre apart.
                            assert!((copy_area(&s) - saved).abs() < 5e-3, "{file} (window={with_window}): {} mm²", copy_area(&s));
                        }
                    })
                    .expect("spawn rim round worker")
            })
            .collect();
        for h in handles {
            h.join().expect("rim round worker panicked");
        }
    });
}

/// The area of one piece of the chamfer of the disc of radius 20 mm in
/// `disc-chamfer-piece-0.70.0.sc`, in mm².
const CHAMFER_PIECE: f64 = 133.051_755_019;

/// The area of that piece where the disc's radius is 22 mm.
///
/// The piece runs from the slot's wall, 1 mm beside the axis, to the chamfer's seam, a plane through
/// the axis that no edit turns. At radius r it is so r (`turn` - asin(1 / r)) long, and r asin(1 / r) is
/// 1 + 1 / 6r² to within 1e-6. Over the chamfer, from radius R - 2 to R and sqrt 2 long per mm of that,
/// its area is sqrt 2 ((2R - 2) `turn` - 2 - (1 / (R - 2) - 1 / R) / 6).
fn chamfer_piece_of_the_larger_disc() -> f64 {
    let slope = std::f64::consts::SQRT_2;
    let slot = |radius: f64| 2.0 + (1.0 / (radius - 2.0) - 1.0 / radius) / 6.0;
    let turn = (CHAMFER_PIECE / slope + slot(20.0)) / 38.0;
    slope * (42.0 * turn - slot(22.0))
}

/// `disc-chamfer-piece-0.70.0.sc` was saved by SolidCraft 0.70.0: a disc of radius 20 mm (`D`) and
/// height 12 mm (`H`), its upper rim chamfered 2 mm and cut by a slot 2 mm wide, and `K`, an Offset of
/// 0 mm of one piece of the chamfer, 133.052 mm². A disc of radius 22 mm and height 11 mm has its top at
/// the point the piece was picked at, 588 mm²: the copy is still the chamfer's piece.
#[test]
fn a_chamfers_piece_picked_in_0_70_0_stays_it_when_the_top_comes_to_its_point() {
    let larger = chamfer_piece_of_the_larger_disc();
    let area = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("K").unwrap().body).unwrap().area;
    for mut s in both_opens("disc-chamfer-piece-0.70.0.sc") {
        assert!((area(&s) - CHAMFER_PIECE).abs() < 1e-3, "{} mm²", area(&s));
        run(&mut s, "parameters.change", json!({"name": "D", "expression": "22 mm"}));
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "11 mm"}));
        no_errors(&s);
        assert!((area(&s) - larger).abs() < 1e-3, "{} mm², not {larger}", area(&s));
    }
}

/// The same disc and copy, made larger before it was saved by an older build with no bodies. The top
/// is at the picked point then, and the copy is still the chamfer's piece.
#[test]
fn a_chamfers_piece_keeps_its_name_where_the_top_came_to_its_point_before_the_save() {
    let mut s = crate::session();
    for (name, size) in [("D", "20 mm"), ("H", "12 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": size}));
    }
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": "D", "height": "H", "body_name": "Body1"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[20, 0, 12]], "distance": 2}));
    let slot = json!({"corner": [-60, -1, 7], "length": 120, "width": 2, "height": 50, "operation": "cut", "targets": ["Body1"]});
    run(&mut s, "solid.box", slot);
    let copy = json!({"faces": [[0, 19, 11]], "distance": 0, "body": "Body1", "body_name": "Copy", "name": "Copied"});
    run(&mut s, "surface.offset", copy);
    run(&mut s, "parameters.change", json!({"name": "D", "expression": "22 mm"}));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "11 mm"}));
    no_errors(&s);
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let copied = doc["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Copied").unwrap();
    // As 0.70.0 names the piece.
    copied["face_names"] = json!(["F2:blend(F1:side|F1:top)#[F3:+y]#1"]);

    let s = open_as_older(doc);
    no_errors(&s);
    let want = chamfer_piece_of_the_larger_disc();
    assert!((copy_area(&s) - want).abs() < 1e-3, "{} mm², not {want}", copy_area(&s));
}
