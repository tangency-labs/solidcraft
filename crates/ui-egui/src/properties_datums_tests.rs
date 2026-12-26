//! Create Point and Create Axes in the Properties window (`properties_datums`, #36623).

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::construct::ConstructGeom;
use solidcraft_engine::geom::Vec3Geom as _;

use crate::scenario::Harness;

/// Every construction point and axis of the design as the world shows it, by name: its place, and
/// its direction for an axis.
fn datums(h: &Harness) -> Vec<(String, Vec3, Option<Vec3>)> {
    let state = h.app.session.world_state().unwrap();
    let datum = |geom: &ConstructGeom| match geom {
        ConstructGeom::Point(at) => Some((*at, None)),
        ConstructGeom::Axis { origin, dir } => Some((*origin, Some(*dir))),
        ConstructGeom::Plane(_) => None,
    };
    state.construct.iter().filter_map(|c| datum(&c.geom).map(|(at, dir)| (c.name.clone(), at, dir))).collect()
}

/// Open Properties as the menu does and click `label` in it.
fn click(h: &mut Harness, label: &str) {
    h.step(&json!({"start": "component.properties"})).unwrap();
    // The card settles its size over a few frames.
    h.frames(4);
    h.step(&json!({"widget": label})).unwrap();
    h.frames(3);
}

/// The buttons make the point and the three axes the window shows, each click one undo step, and
/// what they make follows the design.
#[test]
fn the_buttons_make_a_point_and_axes_that_follow_the_design() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name": "long", "expression": "40 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": "long", "width": 20, "height": 10, "body_name": "Block"})).unwrap();
    let undo = h.app.session.undo.len();
    click(&mut h, "Create Point");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(h.app.menu.props.is_some(), "the window stays open for the other button");
    h.step(&json!({"widget": "Create Axes"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.undo.len(), undo + 2, "three axes, one undo step");
    let made = datums(&h);
    let at = Vec3::new(20.0, 10.0, 5.0);
    assert!(made.iter().all(|(_, p, _)| p.dist(at) < 1e-9), "{made:?}");
    let ways: Vec<_> = made.iter().map(|(_, _, dir)| *dir).collect();
    assert_eq!(ways, [None, Some(Vec3::X), Some(Vec3::Y), Some(Vec3::Z)]);
    h.app.run("parameters.change", json!({"name": "long", "expression": "60 mm"})).unwrap();
    assert!(datums(&h).iter().all(|(_, p, _)| p.dist(Vec3::new(30.0, 10.0, 5.0)) < 1e-9), "{:?}", datums(&h));
}

/// One of two placements is selected: the point is at that placement's centre of mass, by the
/// placement's own name, not at the first one's.
#[test]
fn the_point_is_made_at_the_placement_the_window_shows() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let copy = h.app.run("occurrence.copy", json!({"component": "Part", "translate": [100, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.session.selection = vec![Sel::Occurrence { path: vec![copy] }];
    click(&mut h, "Create Point");
    let made = datums(&h);
    assert_eq!(made.len(), 1, "{:?}", h.app.status);
    assert!(made[0].1.dist(Vec3::new(110.0, 10.0, 10.0)) < 1e-9, "{made:?}");
    h.step(&json!({"widget": "Close"})).unwrap();

    // A step inside the component sees its body once, not at the two placements shown: the status
    // line says why nothing is made.
    let first = h.app.session.doc.occurrences.iter().map(|o| o.id).find(|id| *id != copy).unwrap();
    h.app.run("component.activate", json!({"component": "Part"})).unwrap();
    h.app.session.selection = [first, copy].map(|id| Sel::Occurrence { path: vec![id] }).to_vec();
    let before = h.app.session.doc.to_json();
    click(&mut h, "Create Point");
    let (said, _, error) = h.app.status.clone().expect("the reason");
    assert!(error && said.contains("activate the root"), "{said}");
    assert_eq!(h.app.session.doc.to_json(), before);
}

/// Nothing shown has a mass (a surface body alone, a body left out of the mass): no buttons.
#[test]
fn there_are_no_buttons_without_a_mass() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    let shown = |h: &mut Harness| {
        let measured = h.app.run("inspect.measure", json!({"bodies": ["Block"]})).unwrap();
        h.app.menu.props = Some(("Block".into(), measured));
        h.frames(3);
        ["Create Point", "Create Axes"].map(|label| h.widget(label).is_some())
    };
    assert_eq!(shown(&mut h), [true, true]);
    h.app.run("body.mass", json!({"body": "Block", "include": false})).unwrap();
    assert_eq!(shown(&mut h), [false, false]);
    h.app.run("body.mass", json!({"body": "Block", "include": true})).unwrap();
    h.app.run("surface.unstitch", json!({"body": "Block", "faces": [[5, 5, 10]]})).unwrap();
    assert_eq!(shown(&mut h), [false, false]);
}
