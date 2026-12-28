//! The Blend Surface dialog (#764): edges at each end, the continuity and bulge of each end and
//! the stitch toggle become `surface.blend`, and Edit Feature brings them back with what the
//! dialog does not show (the seams) kept as they were.
use crate::dialogs::Kind;
use crate::dialogs_surface::Surf;
use crate::scenario::Harness;
use serde_json::json;
use solidcraft_engine::doc::{FeatureKind, kernel::Continuity};
use solidcraft_values::Vec3;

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

/// What the blend feature `name` was made with: the bodies at each end, continuity, bulge, seams
/// and stitch.
#[allow(clippy::type_complexity)]
fn blend(h: &Harness, name: &str) -> (String, String, [Continuity; 2], [f64; 2], Option<[Vec3; 2]>, bool) {
    match &h.app.session.doc.find_feature(name).unwrap().kind {
        FeatureKind::SurfaceBlend { from, to, continuity, bulge, seam, stitch, .. } => {
            (from.body.to_string(), to.body.to_string(), *continuity, *bulge, seam.map(|[p, q]| [p.0, q.0]), *stitch)
        }
        k => panic!("{k:?}"),
    }
}

#[test]
fn edges_at_each_end_make_a_blend_and_come_back_in_an_edit() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "A"})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 20, 5], "body_name": "B"})).unwrap();
    let from = crate::dialogs::edge_sel(&h.app.session, Vec3::new(20.0, 10.0, 10.0)).unwrap();
    let to = crate::dialogs::edge_sel(&h.app.session, Vec3::new(20.0, 20.0, 15.0)).unwrap();
    h.step(&json!({"call":"ui.start","params":{"command":"surface.blend"}})).unwrap();
    h.frames(3);
    assert!(h.widget("From edges").is_some() && h.widget("Start continuity").is_some() && h.widget("End bulge").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![from];
    d.inputs[1].items = vec![to];
    let Kind::Surface(Surf::Blend { continuity, bulge, .. }) = &mut d.kind else { panic!("{:?}", d.kind) };
    *continuity = [Continuity::G2, Continuity::G1];
    *bulge = [0.5, 0.0];
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let (a, b, continuity, bulge, seam, stitch) = blend(&h, &name);
    assert_eq!((a.as_str(), b.as_str()), ("A", "B"));
    assert_eq!(continuity, [Continuity::G2, Continuity::G1]);
    assert_eq!((bulge, seam, stitch), ([0.5, 0.0], None, false));
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 3, "a new surface body beside the boxes");
    // A blend made by the command with a seam the dialog does not show: an edit keeps it.
    h.app.session.execute("edit.undo", &json!({})).unwrap();
    h.app
        .run(
            "surface.blend",
            json!({"from": {"body": "A", "edges": [[20, 10, 10]]}, "to": {"body": "B", "edges": [[20, 20, 15]]},
                "continuity": ["g2", "g1"], "seam": [[0, 10, 10], [0, 20, 15]]}),
        )
        .unwrap();
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_mut().unwrap();
    assert!(matches!(d.kind, Kind::Surface(Surf::Blend { continuity: [Continuity::G2, Continuity::G1], stitch: false, .. })), "{:?}", d.kind);
    assert_eq!((d.inputs[0].items.len(), d.inputs[1].items.len()), (1, 1), "{:?}", d.inputs);
    let Kind::Surface(Surf::Blend { stitch, .. }) = &mut d.kind else { panic!() };
    *stitch = true;
    ok(&mut h);
    let (_, _, continuity, _, seam, stitch) = blend(&h, &name);
    assert_eq!(continuity, [Continuity::G2, Continuity::G1]);
    assert_eq!(seam, Some([Vec3::new(0.0, 10.0, 10.0), Vec3::new(0.0, 20.0, 15.0)]));
    assert!(stitch);
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1, "stitched onto both boxes");
}

/// Where the faces at the picked edges do not hold the way to the other end, the blend is refused
/// until it is given `align` points (#24876): the dialog's Align points take them, one per end in
/// pick order, and an edit brings them back as picks.
#[test]
fn align_points_picked_in_the_dialog_let_a_refused_blend_build() {
    let mut h = Harness::new();
    for (cmd, p) in [
        ("solid.box", json!({"length": 120, "width": 80, "height": 40, "corner": [0, 0, 0], "body_name": "Body1"})),
        ("solid.fillet", json!({"body": "Body1", "edges": [[0, 0, 20], [120, 0, 20], [0, 80, 20], [120, 80, 20]], "radius": "10 mm"})),
        ("solid.fillet", json!({"body": "Body1", "edges": [[0, 40, 40], [60, 80, 40], [60, 0, 40], [120, 40, 40]], "radius": "6 mm"})),
        ("surface.unstitch", json!({"body": "Body1", "faces": [[60, 40, 40]]})),
        ("solid.remove", json!({"bodies": ["Body2"]})),
        ("surface.unstitch", json!({"body": "Body1", "faces": [[1.757, 40, 38.243], [118.243, 40, 38.243]]})),
        ("solid.remove", json!({"bodies": ["Body4"]})),
        ("solid.remove", json!({"bodies": ["Body3"]})),
    ] {
        h.app.run(cmd, p).unwrap();
    }
    let s = &h.app.session;
    let from = crate::dialogs::edge_sel(s, Vec3::new(0.0, 40.0, 34.0)).unwrap();
    let to = crate::dialogs::edge_sel(s, Vec3::new(120.0, 40.0, 34.0)).unwrap();
    let wall = |x: f64| crate::dialogs::face_sel(s, Vec3::new(x, 40.0, 10.0)).unwrap();
    let (near, far) = (wall(0.0), wall(120.0));
    h.step(&json!({"call":"ui.start","params":{"command":"surface.blend"}})).unwrap();
    h.frames(3);
    assert!(h.widget("Align points").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![from];
    d.inputs[1].items = vec![to];
    // One point is not one for each end.
    d.inputs[2].items = vec![near.clone()];
    let (Kind::Surface(k), inputs) = (d.kind.clone(), d.inputs.clone()) else { panic!("{:?}", d.kind) };
    let err = crate::dialogs_surface::commands(&h.app, &k, &inputs, &Default::default()).unwrap_err();
    assert!(err.contains("two align points"), "{err}");
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![near, far];
    ok(&mut h);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let align = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::SurfaceBlend { align, .. } => align.map(|[p, q]| [p.0, q.0]),
        k => panic!("{k:?}"),
    };
    assert_eq!(align(&h), Some([Vec3::new(0.0, 40.0, 10.0), Vec3::new(120.0, 40.0, 10.0)]));
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 2, "the blend beside the open box");
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[2].items.len(), 2);
    ok(&mut h);
    assert_eq!(align(&h), Some([Vec3::new(0.0, 40.0, 10.0), Vec3::new(120.0, 40.0, 10.0)]));
}

/// The ends of a sketch line clicked for Align points: with no sketch open such a pick names its
/// sketch, and OK refused the points as if they had not been picked (#41743).
#[test]
fn sketch_points_picked_for_align_points_are_used() {
    use crate::viewport::Hit;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "A"})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 20, 5], "body_name": "B"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let sketch = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.line", json!({"points": [[20, 15], [30, 15]], "ids": ["m"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let from = crate::dialogs::edge_sel(&h.app.session, Vec3::new(20.0, 10.0, 10.0)).unwrap();
    let to = crate::dialogs::edge_sel(&h.app.session, Vec3::new(20.0, 20.0, 15.0)).unwrap();
    h.step(&json!({"call":"ui.start","params":{"command":"surface.blend"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![from];
    d.inputs[1].items = vec![to];
    d.active = 2;
    for (id, x) in [("m.start", 20.0), ("m.end", 30.0)] {
        let hit = Hit::SketchPoint { sketch, id: id.into(), at: solidcraft_values::Vec2::new(x, 15.0) };
        let pick = d.candidate(&h.app.session, &hit).expect("Align points takes the point");
        d.pick(&h.app.session, pick);
    }
    assert_eq!(d.inputs[2].items.len(), 2, "{:?}", d.inputs[2].items);
    ok(&mut h);
    let made = &h.app.session.doc.features.last().unwrap().kind;
    let FeatureKind::SurfaceBlend { align, .. } = made else { panic!("{made:?}") };
    assert_eq!(align.map(|[p, q]| [p.0, q.0]), Some([Vec3::new(20.0, 15.0, 0.0), Vec3::new(30.0, 15.0, 0.0)]));
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 3, "the blend beside the boxes");
}

/// A point of the open sketch may have a colon in its own id, also after a number: it is found
/// under that id, and `<sketch>:<point>` still names a point of any sketch (#41820).
#[test]
fn a_picked_point_with_a_colon_in_its_id_is_found() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let first = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.point", json!({"point": [5, 6], "id": "p"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let numbered = format!("{first}:centre");
    for (id, x) in [("custom:point", 10), (numbered.as_str(), 20)] {
        h.app.run("sketch.point", json!({"point": [x, 7], "id": id})).unwrap();
    }
    let at = |h: &Harness, id: &str| crate::primitive_placement::world_point(&h.app.session, &solidcraft_engine::Sel::SketchPoint { id: id.into() });
    let other = format!("{first}:p");
    assert_eq!(at(&h, "custom:point"), Some(Vec3::new(10.0, 7.0, 0.0)));
    assert_eq!(at(&h, &numbered), Some(Vec3::new(20.0, 7.0, 0.0)));
    assert_eq!(at(&h, &other), Some(Vec3::new(5.0, 6.0, 0.0)));
    h.app.run("sketch.finish", json!({})).unwrap();
    assert_eq!(at(&h, &other), Some(Vec3::new(5.0, 6.0, 0.0)));
    assert_eq!(at(&h, "custom:point"), None, "no open sketch and no sketch named");
}
