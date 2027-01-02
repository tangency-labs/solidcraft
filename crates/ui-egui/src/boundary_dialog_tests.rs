//! The Boundary Surface dialog (#763): a loop of sketch curves becomes the loop patch, edges and
//! curves across become a network with its continuity and operation, curves that meet end to end
//! are one chain, and Edit Feature brings a network back as it was. The list of a network's
//! curves (#24168) names each curve as the command does, with a curve on a body's edges' own
//! continuity and tangent strength, and tags the curves in the view.
use crate::boundary_curves::{CurveSetting, chosen, sent, set};
use crate::dialogs::Kind;
use crate::dialogs_surface::Surf;
use crate::scenario::Harness;
use cad_geom::det::DetMath as _;
use cad_values::Vec3;
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{FeatureKind, Operation, kernel::Continuity};

fn ok(h: &mut Harness) {
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    // An edit is applied off the UI thread: give it the frames it takes.
    for _ in 0..200 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames(1);
    }
    assert!(h.app.dialog.is_none(), "{:?} {:?} {:?}", h.app.preview.error, h.app.dialog.as_ref().map(|d| (&d.error, &d.inputs)), h.app.session.log);
}

#[test]
fn a_loop_of_sketch_curves_is_the_loop_patch() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Loop"})).unwrap();
    for (id, a, b) in [("s1", [0, 0], [10, 0]), ("s2", [10, 0], [10, 10]), ("s3", [10, 10], [0, 10]), ("s4", [0, 10], [0, 0])] {
        h.app.run("sketch.line", json!({"points":[a, b],"ids":[id]})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.step(&json!({"call":"ui.start","params":{"command":"surface.boundary"}})).unwrap();
    h.frames(3);
    assert!(h.widget("Cross curves").is_some() && h.widget("Continuity").is_some() && h.widget("Operation").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = ["s1", "s2", "s3", "s4"].iter().map(|id| Sel::SketchCurve { id: (*id).into(), sketch: None }).collect();
    ok(&mut h);
    let f = h.app.session.doc.features.last().unwrap();
    let FeatureKind::SurfaceBoundary { curves, orders, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert_eq!(curves, &["s1", "s2", "s3", "s4"]);
    assert!(orders.iter().all(|o| *o == Continuity::G1), "{orders:?}");
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
}

/// The loop patch is a bridge, built up to Curvature change (G3): with a loop picked the
/// Continuity row offers G3, sends it and an edit brings it back in the row. A curve network
/// builds up to Curvature (G2), so with one picked the row offers no G3 and comes down to G2.
#[test]
fn a_loop_offers_curvature_change_and_a_network_does_not() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Loop"})).unwrap();
    for (id, a, b) in [("s1", [0, 0], [10, 0]), ("s2", [10, 0], [10, 10]), ("s3", [10, 10], [0, 10]), ("s4", [0, 10], [0, 0])] {
        h.app.run("sketch.line", json!({"points":[a, b],"ids":[id]})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    let curves: Vec<Sel> = ["s1", "s2", "s3", "s4"].iter().map(|id| Sel::SketchCurve { id: (*id).into(), sketch: None }).collect();
    started(&mut h, curves.clone(), Vec::new());
    click(&mut h, "dialog:Continuity");
    assert!(shown("dialog:Continuity:Curvature change (G3)"), "a loop offers G3");
    click(&mut h, "dialog:Continuity:Curvature change (G3)");
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::Surface(k) = &d.kind else { panic!("{:?}", d.kind) };
    assert!(matches!(k, Surf::Boundary { continuity: Continuity::G3, .. }), "{k:?}");
    let (cmd, p) = crate::dialogs_surface::commands(&h.app, k, &d.inputs, &d.extra).unwrap().remove(0);
    assert_eq!((cmd.as_str(), &p["continuity"]), ("surface.boundary", &json!("g3")), "{p}");
    ok(&mut h);
    let f = h.app.session.doc.features.last().unwrap();
    let FeatureKind::SurfaceBoundary { orders, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert!(orders.iter().all(|o| *o == Continuity::G3), "{orders:?}");
    let name = f.name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Surface(Surf::Boundary { continuity: Continuity::G3, .. })), "{:?}", d.kind);
    assert!(!d.extra.contains_key("continuity"), "the row holds G3, not the kept extras: {:?}", d.extra);
    ok(&mut h);

    // Join makes the picks a network: G2 is its highest, and the row comes down to it.
    started(&mut h, curves, Vec::new());
    if let Some(Kind::Surface(Surf::Boundary { continuity, join, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *continuity = Continuity::G3;
        *join = true;
    }
    h.frames(2);
    click(&mut h, "dialog:Continuity");
    assert!(shown("dialog:Continuity:Curvature (G2)") && !shown("dialog:Continuity:Curvature change (G3)"), "a network offers up to G2");
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Surface(Surf::Boundary { continuity: Continuity::G2, .. })));
}

/// A quarter cylinder sheet (its top edge open at y = 10, z = 0) and a 3D line above it.
fn cylinder_and_line(h: &mut Harness) -> String {
    h.app.run("sketch.create", json!({"plane":"YZ","name":"Arc"})).unwrap();
    let c = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    let r = h.app.run("sketch.arc.three_point", json!({"start":[0,-10],"end":[10,0],"through":[c,-c]})).unwrap();
    let arc = r["created"]["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch":"Arc","curves":[arc],"distance":10})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Top"})).unwrap();
    h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
    let r = h.app.run("sketch.line3d", json!({"points":[[0,3,12],[10,3,12]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    r["curves"][0].as_str().unwrap().to_string()
}

#[test]
fn edges_and_curves_make_a_network_and_come_back_in_an_edit() {
    let mut h = Harness::new();
    let top = cylinder_and_line(&mut h);
    let rim = crate::dialogs::edge_sel(&h.app.session, Vec3::new(5.0, 10.0, 0.0)).unwrap();
    let Sel::Edge { body, .. } = &rim else { panic!("{rim:?}") };
    let body = body.clone();
    h.step(&json!({"call":"ui.start","params":{"command":"surface.boundary"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![rim.clone(), Sel::SketchCurve { id: top.clone(), sketch: None }];
    let Kind::Surface(Surf::Boundary { continuity, join, .. }) = &mut d.kind else { panic!("{:?}", d.kind) };
    *continuity = Continuity::G2;
    *join = true;
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let network = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::SurfaceNetwork { u, v, operation, .. } => (u.clone(), v.clone(), *operation),
        k => panic!("{k:?}"),
    };
    let (u, v, operation) = network(&h);
    assert_eq!((u.len(), v.len(), operation), (2, 0, Operation::Join));
    assert_eq!(u[0].body.as_ref().map(|b| b.to_string()), Some(body.clone()));
    assert_eq!(u[0].continuity, Continuity::G2);
    assert_eq!(u[1].curves, vec![top.clone()]);
    // Joined into the sheet: one body, two faces.
    let st = h.app.session.world_state().unwrap();
    assert_eq!(st.bodies.len(), 1);
    assert_eq!(st.body(&body).map(|b| b.body.face_count()), Some(2));
    drop(st);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Surface(Surf::Boundary { continuity: Continuity::G2, join: true, .. })), "{:?}", d.kind);
    assert_eq!(d.inputs[0].items.len(), 2, "{:?}", d.inputs[0].items);
    ok(&mut h);
    let (u2, v2, op2) = network(&h);
    assert_eq!((u2.len(), v2.len(), op2), (2, 0, Operation::Join));
    assert_eq!((u2[0].continuity, &u2[1].curves), (Continuity::G2, &vec![top]));
}

/// Picks that meet end to end in one sketch are one curve of the network; a pick elsewhere is
/// another.
#[test]
fn curves_that_meet_are_one_chain() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Net"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[5,0]],"ids":["a1"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[5,0],[10,0]],"ids":["a2"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,8],[10,8]],"ids":["b"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,8]],"ids":["c"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10,0],[10,8]],"ids":["d"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Net").unwrap().id;
    let k = Surf::Boundary { continuity: Continuity::G0, crown: 0.0, join: false, curves: Vec::new(), mirrors: Vec::new() };
    let (_, mut inputs) = crate::dialogs_surface::start(&h.app, "surface.boundary").unwrap();
    inputs[0].items = ["a2", "b", "a1"].iter().map(|id| Sel::SketchCurve { id: (*id).into(), sketch: None }).collect();
    inputs[1].items = ["c", "d"].iter().map(|id| Sel::SketchCurve { id: (*id).into(), sketch: None }).collect();
    let cmds = crate::dialogs_surface::commands(&h.app, &k, &inputs, &Map::new()).unwrap();
    let (id, p) = &cmds[0];
    assert_eq!(id, "surface.boundary");
    assert_eq!(p["u"], json!([{"sketch": sketch, "curves": ["a2", "a1"]}, {"sketch": sketch, "curves": ["b"]}]), "{p}");
    assert_eq!(p["v"], json!([{"sketch": sketch, "curves": ["c"]}, {"sketch": sketch, "curves": ["d"]}]), "{p}");
    // And it builds: the chain a1–a2 is one boundary of the patch.
    h.app.run("surface.boundary", p.clone()).unwrap();
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
}

/// Whether the last frame painted a text that reads `text`.
fn painted(h: &Harness, text: &str) -> bool {
    let mut found = false;
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(t) = shape {
                found |= t.galley.text() == text;
            }
        });
    }
    found
}

fn click(h: &mut Harness, handle: &str) {
    h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
    h.frames(2);
}

fn shown(handle: &str) -> bool {
    crate::scenario::handle_at(handle).is_some()
}

/// Two flat sheets side by side in the plane y = 0, each a line of the sketch "Pair" extruded 10
/// up: the right edge of the first (x = 10) faces the left edge of the second (x = 20), and the
/// surface between them is flat whatever the continuity at either edge.
fn two_sheets(h: &mut Harness) -> (Sel, Sel) {
    h.app.run("sketch.create", json!({"plane":"XY","name":"Pair"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0, 0], [10, 0]],"ids":["a"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[20, 0], [30, 0]],"ids":["b"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    for id in ["a", "b"] {
        h.app.run("surface.extrude", json!({"sketch":"Pair","curves":[id],"distance":10})).unwrap();
    }
    let edge = |h: &Harness, x: f64| crate::dialogs::edge_sel(&h.app.session, Vec3::new(x, 0.0, 5.0)).unwrap();
    (edge(h, 10.0), edge(h, 20.0))
}

fn body_of(x: &Sel) -> String {
    match x {
        Sel::Edge { body, .. } => body.clone(),
        x => panic!("{x:?}"),
    }
}

/// The open list shows a row per curve, named as the command's messages name it: a chain of two
/// edges is one row (U1) with its own continuity and strength, a sketch curve a row with the
/// choice of a mirror plane, and each curve's name is a tag in the view while a list is open. A row's remove
/// button takes its whole curve out.
#[test]
fn the_list_shows_a_named_row_per_curve_and_tags_the_curves() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Ell"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0, 0], [10, 0]],"ids":["l1"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10, 0], [10, 10]],"ids":["l2"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch":"Ell","curves":["l1", "l2"],"distance":10})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Top"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0, 20], [10, 20]],"ids":["t"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0, 30], [0, 40]],"ids":["c"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let top = |x: f64, y: f64| crate::dialogs::edge_sel(&h.app.session, Vec3::new(x, y, 10.0)).unwrap();
    let (e1, e2) = (top(5.0, 0.0), top(10.0, 5.0));
    let body = body_of(&e1);
    assert_eq!(body_of(&e2), body);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.boundary"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.preview_enabled = false;
    let line = |id: &str| Sel::SketchCurve { id: id.into(), sketch: None };
    d.inputs[0].items = vec![e1.clone(), line("t"), e2.clone()];
    d.inputs[1].items = vec![line("c")];
    h.frames(2);
    assert!(!shown("dialog:list:Curves:U1:remove") && crate::scenario::rect_of("viewport:curve_tag:U1").is_none(), "the list starts folded");

    click(&mut h, "dialog:list_toggle:Curves");
    assert!(shown("dialog:list:Curves:U1:remove") && shown("dialog:list:Curves:U2:remove"));
    assert!(!shown("dialog:list:Curves:U3:remove"), "two edges that meet are one curve");
    assert!(painted(&h, &format!("U1  {body}, 2 edges")), "the chain's row");
    assert!(painted(&h, "U2  Top t"), "the sketch curve's row");
    let title = format!("U1  {body}, 2 edges");
    let header = crate::scenario::rect_of(&format!("dialog:card_header:{title}")).unwrap();
    let delete = crate::scenario::rect_of("dialog:list:Curves:U1:remove").unwrap();
    assert!(header.right() <= delete.left());
    assert_eq!(header.center().y, delete.center().y);
    if let Some(path) = std::env::var_os("SOLIDCRAFT_BOUNDARY_NORMS_EVIDENCE") {
        crate::test_support::capture_tool_panel(&mut h.app, path);
        h.frames(2);
    }
    // The edge curve has its continuity and (Tangent, the row's) its strength; the sketch curve, with
    // no face beside it, the choice of a mirror plane alone (#40202), so no strength at Position.
    assert!(shown("dialog:U1 continuity") && shown("dialog:U1 tangent strength"));
    assert!(shown("dialog:U2 continuity") && !shown("dialog:U2 tangent strength"));
    // Every curve of the network is tagged, the other input's too.
    for name in ["U1", "U2", "V1"] {
        assert!(crate::scenario::rect_of(&format!("viewport:curve_tag:{name}")).is_some(), "{name}'s tag");
        assert!(painted(&h, name), "{name}'s tag text");
    }
    assert!(crate::scenario::rect_of("viewport:curve_tag:V2").is_none());

    // Its remove button takes both edges of U1 out; the sketch curve is U1 now.
    click(&mut h, "dialog:list:Curves:U1:remove");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![line("t")]);
    assert!(painted(&h, "U1  Top t") && !shown("dialog:list:Curves:U2:remove"));

    // Folded, the list and the tags are gone.
    click(&mut h, "dialog:list_toggle:Curves");
    assert!(!shown("dialog:list:Curves:U1:remove") && crate::scenario::rect_of("viewport:curve_tag:U1").is_none());
}

/// One edge curve set to Position in its row while the other keeps the Continuity row's Tangent,
/// with a tangent strength typed for it: the command and the feature have both, and Edit Feature
/// brings each curve's own back. Position shows no strength.
#[test]
fn each_edge_curve_keeps_its_own_continuity_and_strength_through_an_edit() {
    let mut h = Harness::new();
    let (a, b) = two_sheets(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.boundary"}})).unwrap();
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![a.clone(), b.clone()];
    h.frames(2);
    click(&mut h, "dialog:list_toggle:Curves");
    assert!(shown("dialog:U1 tangent strength") && shown("dialog:U2 tangent strength"), "Tangent from the Continuity row");
    click(&mut h, "dialog:U1 continuity");
    click(&mut h, "dialog:U1 continuity:Position (G0)");
    assert!(!shown("dialog:U1 tangent strength"), "no strength at Position");
    click(&mut h, "dialog:U2 tangent strength");
    h.step(&json!({"text": "0.5"})).unwrap();
    h.frames(2);
    let u = |h: &Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        let Kind::Surface(k) = &d.kind else { panic!("{:?}", d.kind) };
        crate::dialogs_surface::commands(&h.app, k, &d.inputs, &d.extra).unwrap()[0].1["u"].clone()
    };
    let want = json!([
        {"body": body_of(&a), "edges": [[10.0, 0.0, 5.0]]},
        {"body": body_of(&b), "edges": [[20.0, 0.0, 5.0]], "continuity": "g1", "strength": "0.5"},
    ]);
    assert_eq!(u(&h), want);
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let saved = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::SurfaceNetwork { u, .. } => {
            u.iter().map(|c| (c.continuity, c.strength.as_ref().map(|e| e.as_str().to_string()))).collect::<Vec<_>>()
        }
        k => panic!("{k:?}"),
    };
    assert_eq!(saved(&h), vec![(Continuity::G0, None), (Continuity::G1, Some("0.5".to_string()))]);

    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    // The Continuity row shows the first edge curve's (U1's Position); U2 keeps its own Tangent.
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Surface(Surf::Boundary { continuity: Continuity::G0, .. })));
    assert_eq!(u(&h), want, "each curve's own is back");
    click(&mut h, "dialog:list_toggle:Curves");
    assert!(!shown("dialog:U1 tangent strength") && shown("dialog:U2 tangent strength"));
    ok(&mut h);
    assert_eq!(saved(&h), vec![(Continuity::G0, None), (Continuity::G1, Some("0.5".to_string()))]);
}

/// While the preview shows, a curve with Tangent or Curvature says how the surface meets the face
/// beside it: the gap, the angle and the curvature difference (#40199), all 0 between two sheets
/// in one plane. A curve set to Position says nothing.
#[test]
fn an_edge_curves_row_says_how_the_surface_meets_the_face_beside_it() {
    let mut h = Harness::new();
    let (a, b) = two_sheets(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.boundary"}})).unwrap();
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![a, b];
    h.frames(2);
    click(&mut h, "dialog:list_toggle:Curves");
    let previewed = |h: &mut Harness, sides: usize| {
        for _ in 0..600 {
            if !h.app.preview.busy && h.app.preview.boundary_sides.len() == sides {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.frames(1);
        }
        h.frames(2);
        let named: Vec<String> = h.app.preview.boundary_sides.iter().map(|x| x.curve.clone()).collect();
        (h.app.preview.error.clone(), named)
    };
    assert_eq!(previewed(&mut h, 2), (None, vec!["U1".to_string(), "U2".to_string()]));
    let says = "Meets the face beside it with a gap of 0.00 mm, an angle of 0.000° and a curvature difference of 0.00000 /mm.";
    assert!(painted(&h, says), "the row's line");
    if let Some(path) = std::env::var_os("SOLIDCRAFT_BOUNDARY_SIDES_EVIDENCE") {
        crate::test_support::capture_tool_panel(&mut h.app, path);
        h.frames(2);
    }
    for name in ["U1", "U2"] {
        click(&mut h, &format!("dialog:{name} continuity"));
        click(&mut h, &format!("dialog:{name} continuity:Position (G0)"));
    }
    assert_eq!(previewed(&mut h, 0), (None, Vec::new()));
    assert!(!painted_starting(&h, "Meets the face"), "Position has none");
}

/// The rows say the same of a surface that joins the first sheet, while it is made and when it is
/// edited: such a preview is built as a body of its own (#40199 review).
#[test]
fn an_edge_curves_row_says_how_a_joined_surface_meets_the_face_beside_it() {
    let mut h = Harness::new();
    let (a, b) = two_sheets(&mut h);
    let u: Vec<Value> = [(&a, 10), (&b, 20)].iter().map(|(x, at)| json!({"body": body_of(x), "edges": [[at, 0, 5]], "continuity": "g1"})).collect();
    let made = h.app.run("surface.boundary", json!({"u": u, "operation": "join"})).unwrap();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":made["name"]}})).unwrap();
    h.frames(8);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Surface(Surf::Boundary { join: true, .. })));
    click(&mut h, "dialog:list_toggle:Curves");
    for _ in 0..600 {
        if !h.app.preview.busy && h.app.preview.boundary_sides.len() == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.frames(1);
    }
    h.frames(2);
    assert_eq!(h.app.preview.error, None);
    let says = "Meets the face beside it with a gap of 0.00 mm, an angle of 0.000° and a curvature difference of 0.00000 /mm.";
    assert!(painted(&h, says), "the row's line");
}

/// The Continuity row sets every edge curve but one whose own was chosen in the list: that one
/// keeps it when the row changes, until the row's value is chosen for it. A strength of 1 and a
/// strength at Position are not sent.
#[test]
fn the_continuity_row_leaves_a_curve_its_own() {
    let mut h = Harness::new();
    let (a, b) = two_sheets(&mut h);
    let (_, mut inputs) = crate::dialogs_surface::start(&h.app, "surface.boundary").unwrap();
    inputs[0].items = vec![a.clone(), b.clone()];
    let u = |global: Continuity, curves: &[CurveSetting]| -> Vec<Value> {
        let k = Surf::Boundary { continuity: global, crown: 0.0, join: false, curves: curves.to_vec(), mirrors: Vec::new() };
        let p = &crate::dialogs_surface::commands(&h.app, &k, &inputs, &Map::new()).unwrap()[0].1;
        p["u"].as_array().unwrap().iter().map(|c| json!([c.get("continuity"), c.get("strength")])).collect()
    };
    let mut curves = Vec::new();
    set(&mut curves, 0, &[&a], chosen(Continuity::G0, Continuity::G1), String::new());
    assert_eq!(u(Continuity::G1, &curves), [json!([null, null]), json!(["g1", null])]);
    assert_eq!(u(Continuity::G2, &curves), [json!([null, null]), json!(["g2", null])], "U1 keeps its Position");
    set(&mut curves, 0, &[&a], chosen(Continuity::G2, Continuity::G2), String::new());
    assert!(curves.is_empty(), "the row's value for U1: it follows the row again");
    assert_eq!(u(Continuity::G1, &curves), [json!(["g1", null]), json!(["g1", null])]);
    set(&mut curves, 0, &[&b], None, "1".into());
    assert_eq!(u(Continuity::G1, &curves), [json!(["g1", null]), json!(["g1", null])], "1 is not sent");
    set(&mut curves, 0, &[&b], None, "k/2".into());
    assert_eq!(u(Continuity::G1, &curves)[1], json!(["g1", "k/2"]), "an expression is sent as typed");
    assert_eq!(u(Continuity::G0, &curves)[1], json!([null, null]), "no strength at Position");
}

/// What a curve's row set is kept on each of its picks, so it stays with the curve when an edge
/// joins it or one is taken out. Curves joined by a new edge take the setting of the one picked
/// first, or the other's when the first has none (#24168 review).
#[test]
fn a_curve_keeps_its_setting_as_its_picks_change() {
    let edge = |x: f64| Sel::Edge { body: "Body1".into(), index: 0, point: Vec3::new(x, 0.0, 0.0) };
    let (e1, e2, e3) = (edge(1.0), edge(2.0), edge(3.0));
    let mut curves = Vec::new();
    set(&mut curves, 0, &[&e1, &e2], Some(Continuity::G2), "0.5".into());
    let strength = |curves: &[CurveSetting], picks: &[&Sel]| sent(curves, Continuity::G1, 0, picks);
    assert_eq!(strength(&curves, &[&e2]), (Continuity::G2, Some("0.5".into())), "e1 taken out");
    assert_eq!(strength(&curves, &[&e2, &e3]), (Continuity::G2, Some("0.5".into())), "e3 joins");
    assert_eq!(strength(&curves, &[&e3]), (Continuity::G1, None), "another curve");
    assert_eq!(sent(&curves, Continuity::G1, 1, &[&e1]), (Continuity::G1, None), "the same edge across");
    set(&mut curves, 0, &[&e3], None, "2".into());
    assert_eq!(strength(&curves, &[&e1, &e3]), (Continuity::G2, Some("0.5".into())), "joined: the first curve's");
    let e4 = edge(4.0);
    assert_eq!(strength(&curves, &[&e4, &e3]), (Continuity::G1, Some("2".into())), "joined to a plain curve picked first: the other's");
}

/// An edge that joins a curve takes the curve's setting, so the curve keeps it when the edge it
/// was set on is taken out (#24168 review): U1 is the L's first top edge with a strength of 2,
/// its second edge joins it, and with the first taken out the curve still has 2.
#[test]
fn a_curve_keeps_its_setting_when_the_edge_it_was_set_on_goes() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Ell"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0, 0], [10, 0]],"ids":["l1"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10, 0], [10, 10]],"ids":["l2"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch":"Ell","curves":["l1", "l2"],"distance":10})).unwrap();
    let top = |x: f64, y: f64| crate::dialogs::edge_sel(&h.app.session, Vec3::new(x, y, 10.0)).unwrap();
    let (e1, e2) = (top(5.0, 0.0), top(10.0, 5.0));
    started(&mut h, vec![e1.clone()], vec![]);
    click(&mut h, "dialog:list_toggle:Curves");
    click(&mut h, "dialog:U1 tangent strength");
    h.step(&json!({"text": "2"})).unwrap();
    h.frames(2);
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(e2.clone());
    h.frames(2);
    h.app.dialog.as_mut().unwrap().inputs[0].items.retain(|x| *x != e1);
    h.frames(2);
    let u = sent_list(&h, "u");
    assert_eq!(u.as_array().map(Vec::len), Some(1), "{u}");
    assert_eq!((&u[0]["continuity"], &u[0]["strength"]), (&json!("g1"), &json!("2")), "{u}");
}

/// Whether the last frame painted a text that starts with `text`.
fn painted_starting(h: &Harness, text: &str) -> bool {
    let mut found = false;
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(t) = shape {
                found |= t.galley.text().starts_with(text);
            }
        });
    }
    found
}

/// The dialog started with `u` picked as Curves and `v` as Cross curves, previews off.
fn started(h: &mut Harness, u: Vec<Sel>, v: Vec<Sel>) {
    h.step(&json!({"call":"ui.start","params":{"command":"surface.boundary"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.preview_enabled = false;
    d.inputs[0].items = u;
    d.inputs[1].items = v;
    h.frames(2);
}

/// The command's `key` list (`u` or `v`) as the dialog would send it.
fn sent_list(h: &Harness, key: &str) -> Value {
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::Surface(k) = &d.kind else { panic!("{:?}", d.kind) };
    crate::dialogs_surface::commands(&h.app, k, &d.inputs, &d.extra).unwrap()[0].1[key].clone()
}

/// Picks that make no curves (one is gone from its sketch) list as picks, as every dialog lists
/// them, so each can be removed; with it removed the list names curves again (#24168 review).
#[test]
fn picks_that_make_no_curves_list_as_picks() {
    let mut h = Harness::new();
    let (a, _) = two_sheets(&mut h);
    let gone = Sel::SketchCurve { id: "gone".into(), sketch: None };
    started(&mut h, vec![a.clone(), gone], vec![]);
    click(&mut h, "dialog:list_toggle:Curves");
    assert!(shown("dialog:list:Curves:0:remove") && shown("dialog:list:Curves:1:remove"), "the picks");
    assert!(!shown("dialog:list:Curves:U1:remove"), "no curves");
    click(&mut h, "dialog:list:Curves:1:remove");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![a]);
    assert!(shown("dialog:list:Curves:U1:remove") && !shown("dialog:list:Curves:0:remove"), "curves again");
}

/// A strength the command would refuse, a number out of range or text that is not a value, is
/// outlined and said in words under its row, with the range; a value in range and an empty field
/// (1) are not (#24168 review).
#[test]
fn a_strength_the_command_would_refuse_is_said_in_words() {
    let mut h = Harness::new();
    let (a, b) = two_sheets(&mut h);
    started(&mut h, vec![a, b.clone()], vec![]);
    click(&mut h, "dialog:list_toggle:Curves");
    let caption = "U2: the tangent strength must be a number from 0.1 to 3";
    for (typed, flagged) in [("5", true), ("nope", true), ("0.05", true), ("2", false), ("", false), ("1", false)] {
        if let Some(Kind::Surface(Surf::Boundary { curves, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            set(curves, 0, &[&b], None, typed.into());
        }
        h.frames(2);
        assert_eq!(painted_starting(&h, caption), flagged, "{typed:?}");
    }
}

/// A curve on a body's edges among the Cross curves has its own continuity and strength row
/// too, named V1, and the command gets them on its `v` curve (#24168 review).
#[test]
fn a_cross_curve_has_its_own_continuity_and_strength() {
    let mut h = Harness::new();
    let (a, b) = two_sheets(&mut h);
    started(&mut h, vec![a], vec![b.clone()]);
    click(&mut h, "dialog:list_toggle:Cross curves");
    assert!(shown("dialog:V1 continuity") && shown("dialog:V1 tangent strength"));
    assert!(!shown("dialog:U1 continuity"), "the Curves list is folded");
    click(&mut h, "dialog:V1 tangent strength");
    h.step(&json!({"text": "0.5"})).unwrap();
    h.frames(2);
    assert_eq!(sent_list(&h, "v"), json!([{"body": body_of(&b), "edges": [[20.0, 0.0, 5.0]], "continuity": "g1", "strength": "0.5"}]));
}

/// Curvature chosen in a curve's row keeps its strength field, and the command gets G2 with the
/// strength for that curve alone (#24168 review).
#[test]
fn a_curvature_row_keeps_its_strength() {
    let mut h = Harness::new();
    let (a, b) = two_sheets(&mut h);
    started(&mut h, vec![a.clone(), b.clone()], vec![]);
    click(&mut h, "dialog:list_toggle:Curves");
    click(&mut h, "dialog:U1 continuity");
    click(&mut h, "dialog:U1 continuity:Curvature (G2)");
    assert!(shown("dialog:U1 tangent strength"), "a strength at Curvature");
    click(&mut h, "dialog:U1 tangent strength");
    h.step(&json!({"text": "2"})).unwrap();
    h.frames(2);
    let want = json!([
        {"body": body_of(&a), "edges": [[10.0, 0.0, 5.0]], "continuity": "g2", "strength": "2"},
        {"body": body_of(&b), "edges": [[20.0, 0.0, 5.0]], "continuity": "g1"},
    ]);
    assert_eq!(sent_list(&h, "u"), want);
}

/// A strength on a curve that follows the Continuity row: Edit Feature brings the strength back
/// and leaves the curve following the row, so a new row value reaches it with its strength
/// (#24168 review).
#[test]
fn an_edit_keeps_a_strength_on_a_curve_that_follows_the_row() {
    let mut h = Harness::new();
    let (a, b) = two_sheets(&mut h);
    started(&mut h, vec![a.clone(), b.clone()], vec![]);
    click(&mut h, "dialog:list_toggle:Curves");
    click(&mut h, "dialog:U2 tangent strength");
    h.step(&json!({"text": "0.5"})).unwrap();
    h.frames(2);
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let want = |g: &str| {
        json!([
            {"body": body_of(&a), "edges": [[10.0, 0.0, 5.0]], "continuity": g},
            {"body": body_of(&b), "edges": [[20.0, 0.0, 5.0]], "continuity": g, "strength": "0.5"},
        ])
    };
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Surface(Surf::Boundary { continuity: Continuity::G1, .. })));
    assert_eq!(sent_list(&h, "u"), want("g1"));
    if let Some(Kind::Surface(Surf::Boundary { continuity, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *continuity = Continuity::G2;
    }
    assert_eq!(sent_list(&h, "u"), want("g2"), "U2 follows the row with its strength");
}

/// A chain of two edges has its tag halfway along the two together: at the corner where the
/// two 10 mm edges of the L meet (#24168 review).
#[test]
fn a_chains_tag_sits_halfway_along_its_edges() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Ell"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0, 0], [10, 0]],"ids":["l1"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[10, 0], [10, 10]],"ids":["l2"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch":"Ell","curves":["l1", "l2"],"distance":10})).unwrap();
    let top = |x: f64, y: f64| crate::dialogs::edge_sel(&h.app.session, Vec3::new(x, y, 10.0)).unwrap();
    let (e1, e2) = (top(5.0, 0.0), top(10.0, 5.0));
    let at = crate::boundary_curves::middle(&h.app.session, &[&e2, &e1]).unwrap();
    assert!((at.x - 10.0).abs() < 1e-6 && at.y.abs() < 1e-6 && (at.z - 10.0).abs() < 1e-6, "{at:?}");
}

/// The pieces of a curve, in any order and either way round, run end to end for its tag.
#[test]
fn a_curves_pieces_join_end_to_end_for_its_tag() {
    let p = |x: f64| Vec3::new(x, 0.0, 0.0);
    let line = crate::boundary_curves::joined(vec![vec![p(1.0), p(2.0)], vec![p(3.0), p(2.0)], vec![p(1.0), p(0.0)]]);
    assert_eq!((line.first().copied(), line.last().copied()), (Some(p(0.0)), Some(p(3.0))), "{line:?}");
    assert_eq!(crate::selection::polyline_mid(&line), p(1.5));
}

/// The Mirror Plane input's picks; none while the dialog does not show it.
fn mirror_planes(h: &mut Harness) -> Option<&mut Vec<Sel>> {
    h.app.dialog.as_mut().unwrap().inputs.iter_mut().find(|i| i.label == "Mirror Plane").map(|i| &mut i.items)
}

/// The Boundary Surface of #40202: from the edge of the cylinder sheet `Side` (radius 20 about y,
/// 0° to 45°, 30 long) to the line x = 0, z = 20 of the sketch `Middle` in the plane x = 0. The
/// line's row offers Position and Mirror Plane; chosen, the Mirror Plane input takes the plane a
/// straight line needs. Edit Feature brings the choice, its strength and its plane back and saves
/// the feature as it was; Position takes the input away again.
#[test]
fn a_sketch_curve_in_a_mirror_plane_is_chosen_in_its_row_and_comes_back() {
    let mut h = Harness::new();
    let d = 10.0 * 2.0f64.sqrt();
    let at = |deg: f64| [20.0 * deg.to_radians().det_sin(), 20.0 * deg.to_radians().det_cos()];
    // sketch x is z, sketch y is x, so the sketch's normal is +y
    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]}, "name": "Arc"})).unwrap();
    let arc = h.app.run("sketch.arc.three_point", json!({"start": at(0.0), "end": at(45.0), "through": at(22.5)})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let arc = arc["created"]["curves"][0].clone();
    h.app.run("surface.extrude", json!({"sketch": "Arc", "curves": [arc], "distance": 30, "body_name": "Side"})).unwrap();
    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Middle"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 20], [30, 20]], "ids": ["m"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let edge = crate::dialogs::edge_sel(&h.app.session, Vec3::new(d, 15.0, d)).unwrap();
    let middle = h.app.session.doc.find_feature("Middle").unwrap().id;
    started(&mut h, vec![edge, Sel::SketchCurve { id: "m".into(), sketch: None }], vec![]);
    let plain = sent_list(&h, "u");
    assert_eq!(plain[1], json!({"sketch": middle, "curves": ["m"]}));
    assert!(mirror_planes(&mut h).is_none(), "no curve in a mirror plane, no input for one");

    click(&mut h, "dialog:list_toggle:Curves");
    click(&mut h, "dialog:U2 continuity");
    assert!(shown("dialog:U2 continuity:Position (G0)") && !shown("dialog:U2 continuity:Tangent (G1)"), "a sketch curve has no face beside it");
    click(&mut h, "dialog:U2 continuity:Mirror Plane");
    assert_eq!(sent_list(&h, "u")[1], json!({"sketch": middle, "curves": ["m"], "continuity": "mirror"}), "no plane picked yet");
    mirror_planes(&mut h).expect("the Mirror Plane input").push(Sel::Plane { name: "YZ".into(), feature: None });
    h.frames(2);
    click(&mut h, "dialog:U2 tangent strength");
    h.step(&json!({"text": "1.5"})).unwrap();
    h.frames(2);
    let u = sent_list(&h, "u");
    assert_eq!(u[0], plain[0], "the edge beside it keeps its own");
    assert_eq!(u[1], json!({"sketch": middle, "curves": ["m"], "continuity": "mirror", "plane": "YZ", "strength": "1.5"}));
    ok(&mut h);
    let saved = |h: &Harness| h.app.session.doc.features.last().unwrap().clone();
    let made = saved(&h);
    let FeatureKind::SurfaceNetwork { u: curves, .. } = &made.kind else { panic!("{:?}", made.kind) };
    assert!(curves[0].mirror.is_none() && curves[1].mirror.as_ref().is_some_and(|m| m.plane.is_some()), "{curves:?}");

    h.step(&json!({"call":"ui.editFeature","params":{"feature": made.name}})).unwrap();
    h.frames(8);
    assert_eq!(sent_list(&h, "u"), u);
    assert_eq!(mirror_planes(&mut h).cloned(), Some(vec![Sel::Plane { name: "YZ".into(), feature: None }]));
    ok(&mut h);
    assert_eq!(saved(&h).kind, made.kind);

    h.step(&json!({"call":"ui.editFeature","params":{"feature": made.name}})).unwrap();
    h.frames(8);
    click(&mut h, "dialog:list_toggle:Curves");
    click(&mut h, "dialog:U2 continuity");
    click(&mut h, "dialog:U2 continuity:Position (G0)");
    assert_eq!(sent_list(&h, "u"), plain);
    assert!(mirror_planes(&mut h).is_none());
}

/// Two edges in different mirror planes, as the quarter of a part has them: each is sent the picked
/// plane it lies in, whichever was picked first.
#[test]
fn each_mirrored_curve_takes_the_picked_plane_it_lies_in() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Two"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0, 5], [0, 15]],"ids":["y"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[5, 0], [15, 0]],"ids":["x"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    // Cross curves too, so the two are no loop patch of one sketch's curves.
    started(&mut h, vec![Sel::SketchCurve { id: "y".into(), sketch: None }], vec![Sel::SketchCurve { id: "x".into(), sketch: None }]);
    for (list, curve) in [("Curves", "U1"), ("Cross curves", "V1")] {
        click(&mut h, &format!("dialog:list_toggle:{list}"));
        click(&mut h, &format!("dialog:{curve} continuity"));
        click(&mut h, &format!("dialog:{curve} continuity:Mirror Plane"));
    }
    let plane = |name: &str| Sel::Plane { name: name.into(), feature: None };
    for picks in [["XZ", "YZ"], ["YZ", "XZ"]] {
        *mirror_planes(&mut h).unwrap() = picks.map(plane).to_vec();
        h.frames(2);
        assert_eq!((&sent_list(&h, "u")[0]["plane"], &sent_list(&h, "v")[0]["plane"]), (&json!("YZ"), &json!("XZ")), "{picks:?}");
    }
}
