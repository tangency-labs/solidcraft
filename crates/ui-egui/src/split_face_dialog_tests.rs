//! The Split Face dialog with 3D curves as its tool (#22414): the 3D curves picked (each one
//! splits) and an optional direction become `solid.split_face`'s `wires` and `direction`, the
//! feature it makes is the one the command makes, Edit Feature brings the picks and a saved
//! direction back, and a split the command refuses leaves the design as it was. The planar
//! sketch, plane and face tools are covered where they always were (`preselect_tests`).
//!
//! The sheet: a circular arc 40 mm wide with an 8 mm rise (radius 29 mm, centre (20, -21)) in the
//! XY plane, extruded 30 mm along Z, as in the engine's own tests (`split_face_tests`). Its area
//! is 29 · 2 asin(20/29) · 30 = 1324.17 mm²; face areas come from meshes, so they are checked to
//! 0.1 %.
use crate::dialogs::{Dialog, Kind, apply_commands};
use crate::dialogs_surface::Surf;
use crate::scenario::Harness;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;

const R: f64 = 29.0;

/// Half the arc's angle, asin(20/29).
fn half() -> f64 {
    (20.0 / R).det_asin()
}

/// The whole sheet's area, 29 · 2 asin(20/29) · 30.
fn whole() -> f64 {
    R * 2.0 * half() * 30.0
}

/// The strip of the sheet past x = 30 (or short of x = 10): 29 · (asin(20/29) − asin(10/29)) · 30.
fn side() -> f64 {
    R * (half() - (10.0 / R).det_asin()) * 30.0
}

/// The sheet's height at `x`: y = sqrt(29² − (x − 20)²) − 21.
fn height(x: f64) -> f64 {
    (R * R - (x - 20.0) * (x - 20.0)).sqrt() - 21.0
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * b.abs()
}

/// A point on the top of the sheet.
const ON_SHEET: Vec3 = Vec3 { x: 20.0, y: 8.0, z: 15.0 };

/// The sheet, and the sketch `Marks` (3D Sketch on) holding the curves `draw` makes, finished.
/// Returns the sketch's id and the ids of its 3D curves, in the order drawn.
fn sheet_with(h: &mut Harness, draw: &[(&str, Value)]) -> (u64, Vec<String>) {
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Arc"})).unwrap();
    h.app.run("sketch.arc.three_point", json!({"start": [0, 0], "end": [40, 0], "through": [20, 8]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch": "Arc", "curves": ["a1"], "distance": 30, "body_name": "Sheet"})).unwrap();
    marks(h, draw)
}

/// The sketch `Marks` (3D Sketch on) with the curves `draw` makes, finished: its id and the ids of
/// its 3D curves, in the order drawn.
fn marks(h: &mut Harness, draw: &[(&str, Value)]) -> (u64, Vec<String>) {
    let sketch = h.app.run("sketch.create", json!({"plane": "XY", "name": "Marks"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
    for (command, params) in draw {
        h.app.run(command, params.clone()).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    (sketch, sketch_curves(h, sketch).0)
}

/// The ids of a sketch's 3D curves and of its planar curves.
fn sketch_curves(h: &Harness, sketch: u64) -> (Vec<String>, Vec<String>) {
    let st = crate::open_meshing::session_world(&h.app.session);
    let ss = st.sketch(sketch).unwrap();
    (ss.sketch.wires.iter().map(|w| w.id.clone()).collect(), ss.sketch.curves.iter().map(|c| c.id.clone()).collect())
}

/// A straight 3D line lying on the sheet along its length at `x`, from edge to edge.
fn line_on_sheet(x: f64) -> (&'static str, Value) {
    ("sketch.line3d", json!({"points": [[x, height(x), 0.0], [x, height(x), 30.0]]}))
}

/// The areas of the faces of `body`, smallest first.
fn areas(h: &mut Harness, body: &str) -> Vec<f64> {
    let f = h.app.run("model.faces", json!({"body": body})).unwrap();
    let mut a: Vec<f64> = f["faces"].as_array().unwrap().iter().map(|x| x["area"].as_f64().unwrap()).collect();
    a.sort_by(f64::total_cmp);
    a
}

/// 3D curve `id` of `sketch` as a pick.
fn wire(sketch: u64, id: &str) -> Sel {
    Sel::ExternalSketchCurve { sketch, id: id.to_string() }
}

/// The Split Face dialog on the face at `face` with `tool` picked (and `direction`, if any).
fn split_dialog(h: &Harness, face: Vec3, tool: Vec<Sel>, direction: Option<Sel>) -> Dialog {
    let mut d = Dialog::for_command(&h.app, "solid.split_face").unwrap();
    d.inputs[0].items = vec![crate::dialogs::face_sel(&h.app.session, face).expect("a face at the point")];
    d.inputs[1].items = tool;
    d.inputs[2].items = direction.into_iter().collect();
    d
}

/// Press OK and wait until the dialog has closed.
fn ok(h: &mut Harness) {
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    for _ in 0..200 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames(1);
    }
    assert!(h.app.dialog.is_none(), "{:?} {:?}", h.app.preview.error, h.app.dialog.as_ref().map(|d| (&d.error, &d.inputs)));
}

/// Open the Edit Feature dialog of feature `name`.
fn edit(h: &mut Harness, name: &str) {
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(4);
}

/// The kind of the feature called `name`.
fn kind(h: &Harness, name: &str) -> FeatureKind {
    h.app.session.doc.find_feature(name).unwrap().kind.clone()
}

/// The last feature: its name and kind.
fn last(h: &Harness) -> (String, FeatureKind) {
    let f = h.app.session.doc.features.last().unwrap();
    (f.name.clone(), f.kind.clone())
}

/// A 3D line on the sheet picked as the tool: the dialog sends the line by id, with no `loops`
/// and no direction, and makes the feature the command makes from the same values. The line,
/// swept along the sheet's normal there (the default), cuts it along itself: the piece past
/// x = 30 spans asin(10/29) to asin(20/29) of the arc, 29 · (asin(20/29) − asin(10/29)) · 30 =
/// 355.82 mm², and the rest is 968.35 mm².
#[test]
fn a_3d_curve_picked_as_the_tool_makes_the_commands_split() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(30.0)]);
    let [line] = wires.as_slice() else { panic!("{wires:?}") };
    let d = split_dialog(&h, ON_SHEET, vec![wire(sketch, line)], None);
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands.len(), 1);
    let (command, p) = &commands[0];
    assert_eq!(command, "solid.split_face");
    assert_eq!((&p["sketch"], &p["wires"], &p["body"]), (&json!(sketch), &json!([line]), &json!("Sheet")), "{p}");
    assert!(p.get("loops").is_none() && p.get("direction").is_none(), "{p}");
    h.app.dialog = Some(d);
    ok(&mut h);
    let (_, made) = last(&h);
    let a = areas(&mut h, "Sheet");
    assert_eq!(a.len(), 2, "{a:?}");
    assert!(close(a[0], side()) && close(a[1], whole() - side()), "{a:?} against {} and {}", side(), whole() - side());

    // The command from the command line, on the same design.
    let mut c = Harness::new();
    let (_, wires) = sheet_with(&mut c, &[line_on_sheet(30.0)]);
    c.app.run("solid.split_face", json!({"faces": [[20, 8, 15]], "body": "Sheet", "sketch": "Marks", "wires": wires})).unwrap();
    assert_eq!(made, last(&c).1, "the dialog stores what the command stores");
}

/// Several 3D curves of one sketch split at once, each one picked. Lines along the sheet at
/// x = 10 and x = 30 leave three strips: two of 355.82 mm² and the middle one,
/// 29 · 2 asin(10/29) · 30 = 612.53 mm².
#[test]
fn several_3d_curves_picked_split_with_each_one() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(30.0), line_on_sheet(10.0)]);
    let [first, second] = wires.as_slice() else { panic!("{wires:?}") };
    let d = split_dialog(&h, ON_SHEET, vec![wire(sketch, first), wire(sketch, second)], None);
    let (_, p) = apply_commands(&h.app, &d).unwrap().remove(0);
    assert_eq!(p["wires"], json!([first, second]), "{p}");
    h.app.dialog = Some(d);
    ok(&mut h);
    let a = areas(&mut h, "Sheet");
    let middle = R * 2.0 * (10.0 / R).det_asin() * 30.0;
    assert_eq!(a.len(), 3, "{a:?}");
    assert!(close(a[0], side()) && close(a[1], side()) && close(a[2], middle), "{a:?} against {}, {} and {middle}", side(), side());
    assert!(close(a.iter().sum(), whole()));
}

/// A direction picked (the Y axis) is sent, and Edit Feature brings the curve and the axis back:
/// OK on the unchanged dialog leaves the feature as it was. A control point spline across the
/// sheet (control points (0, 0, 10), (20, 16, 0), (40, 0, 10): z = 5 + (x − 20)²/80 seen along
/// Y), swept along +Y, leaves on the z = 0 side
/// 29 · (10 asin(20/29) + (29² asin(20/29) − 20 · 21) / 80) = 300.45 mm² (the mesh of a face
/// trimmed by a free-form edge sags more: checked to 0.2 %).
#[test]
fn a_picked_direction_is_sent_and_comes_back_in_an_edit() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[("sketch.spline3d.control_point", json!({"points": [[0, 0, 10], [20, 16, 0], [40, 0, 10]]}))]);
    let [spline] = wires.as_slice() else { panic!("{wires:?}") };
    let d = split_dialog(&h, ON_SHEET, vec![wire(sketch, spline)], Some(Sel::Axis { name: "Y".into(), feature: None }));
    let (_, p) = apply_commands(&h.app, &d).unwrap().remove(0);
    assert_eq!((&p["wires"], &p["direction"]), (&json!([spline]), &json!([0.0, 1.0, 0.0])), "{p}");
    h.app.dialog = Some(d);
    ok(&mut h);
    let (name, made) = last(&h);
    let FeatureKind::SplitFace { wires, direction, .. } = &made else { panic!("{made:?}") };
    assert_eq!((wires.clone(), direction.map(|d| d.0)), (vec![spline.clone()], Some(Vec3::Y)));
    let a = areas(&mut h, "Sheet");
    let near = R * (10.0 * half() + (R * R * half() - 20.0 * 21.0) / 80.0);
    assert_eq!(a.len(), 2, "{a:?}");
    assert!((a[0] - near).abs() <= 2e-3 * near && (a[1] - (whole() - near)).abs() <= 2e-3 * (whole() - near), "{a:?} against {near}");

    edit(&mut h, &name);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Surface(Surf::SplitFace { direction: None, .. })), "{:?}", d.kind);
    assert_eq!(d.inputs[1].items, vec![wire(sketch, spline)]);
    assert_eq!(d.inputs[2].items, vec![Sel::Axis { name: "Y".into(), feature: None }]);
    assert!(h.widget("Keep the saved direction").is_none(), "an axis is shown as the pick");
    ok(&mut h);
    assert_eq!(kind(&h, &name), made, "OK on the unchanged edit keeps the feature");
}

/// A saved direction along no axis (made by the command) comes back as saved: the dialog shows
/// it and sends it unchanged while "Keep the saved direction" is ticked, and unticked the split
/// goes back to the default direction. On a 40 × 30 × 20 box a 3D line across the top at y = 15
/// splits the top into two halves of 600 mm² either way (the box's 30 × 20 ends are 600 mm² too).
#[test]
fn a_saved_direction_is_kept_until_unticked() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"})).unwrap();
    let sixes = |h: &mut Harness| areas(h, "B").into_iter().filter(|a| close(*a, 600.0)).count();
    assert_eq!(sixes(&mut h), 2, "the two ends");
    marks(&mut h, &[("sketch.line3d", json!({"points": [[5, 15, 20], [35, 15, 20]]}))]);
    h.app
        .run("solid.split_face", json!({"faces": [[20, 10, 20]], "body": "B", "sketch": "Marks", "direction": [0.0, 0.6, 0.8], "name": "Slanted"}))
        .unwrap();
    let made = kind(&h, "Slanted");
    assert_eq!(sixes(&mut h), 4, "the ends and the two halves of the top");

    edit(&mut h, "Slanted");
    let d = h.app.dialog.as_ref().unwrap();
    assert!(
        matches!(d.kind, Kind::Surface(Surf::SplitFace { direction: Some(v), keep_direction: true, .. }) if v == Vec3::new(0.0, 0.6, 0.8)),
        "{:?}",
        d.kind
    );
    assert!(d.inputs[2].items.is_empty());
    assert!(h.widget("Keep the saved direction").is_some());
    // A direction picked is used, and the saved one's rows stay where they were (a pick changes
    // only its own value); cleared again, the saved direction is used.
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    h.frames(2);
    assert!(h.widget("Keep the saved direction").is_some(), "the saved direction's rows stay with a pick");
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    // An edit sends the split's own parameters inside `params`.
    assert_eq!(p["params"]["direction"], json!([0.0, 0.0, 1.0]), "{p}");
    h.app.dialog.as_mut().unwrap().inputs[2].items.clear();
    ok(&mut h);
    assert_eq!(kind(&h, "Slanted"), made, "kept as saved");

    edit(&mut h, "Slanted");
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::Surface(Surf::SplitFace { keep_direction, .. }) = &mut d.kind else { panic!("{:?}", d.kind) };
    *keep_direction = false;
    ok(&mut h);
    let FeatureKind::SplitFace { direction, .. } = kind(&h, "Slanted") else { panic!() };
    assert_eq!(direction, None, "unticked: the default direction");
    assert_eq!(sixes(&mut h), 4);
}

/// Whether two vectors are equal to 1e-9 in each coordinate (a turn by 90° leaves ~1e-16).
fn near3(a: Vec3, b: Vec3) -> bool {
    (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9 && (a.z - b.z).abs() < 1e-9
}

/// A split made in a component that is then turned 90° about Z keeps its saved direction through
/// an edit: the dialog shows it in world axes ((0.6, 0, 0.8) in the component is (0, 0.6, 0.8) in
/// the world) and OK on the unchanged dialog stores (0.6, 0, 0.8) again, not (0, −0.6, 0.8). A
/// direction picked goes the way it did: the Z axis is sent and stored as Z. On the 40 × 30 × 20
/// box a 3D line across the top at x = 20 (in the component) swept along either direction cuts
/// the top into two halves of 600 mm² (the 30 × 20 ends are 600 mm² too).
#[test]
fn a_saved_direction_survives_an_edit_in_a_turned_component() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"})).unwrap();
    marks(&mut h, &[("sketch.line3d", json!({"points": [[20, 5, 20], [20, 25, 20]]}))]);
    h.app
        .run("solid.split_face", json!({"faces": [[10, 15, 20]], "body": "B", "sketch": "Marks", "direction": [0.6, 0.0, 0.8], "name": "Slanted"}))
        .unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "90 deg"})).unwrap();
    let made = kind(&h, "Slanted");
    let FeatureKind::SplitFace { direction: Some(saved), .. } = &made else { panic!("{made:?}") };
    assert_eq!(saved.0, Vec3::new(0.6, 0.0, 0.8));
    let sixes = |h: &mut Harness| areas(h, "B").into_iter().filter(|a| close(*a, 600.0)).count();
    assert_eq!(sixes(&mut h), 4, "the ends and the two halves of the top");

    edit(&mut h, "Slanted");
    let (_, shown, keep) = values(&h);
    let shown = shown.expect("the saved direction is shown");
    assert!(keep && near3(shown, Vec3::new(0.0, 0.6, 0.8)), "shown in world axes: {shown:?}");
    ok(&mut h);
    let FeatureKind::SplitFace { direction: Some(kept), .. } = kind(&h, "Slanted") else { panic!("{:?}", kind(&h, "Slanted")) };
    assert!(near3(kept.0, Vec3::new(0.6, 0.0, 0.8)), "OK on the unchanged edit keeps the saved direction: {kept:?}");
    assert_eq!(sixes(&mut h), 4);

    // A direction picked goes the way it did: the Z axis is sent as picked and stored as Z.
    edit(&mut h, "Slanted");
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(p["params"]["direction"], json!([0.0, 0.0, 1.0]), "{p}");
    ok(&mut h);
    let FeatureKind::SplitFace { direction: Some(picked), .. } = kind(&h, "Slanted") else { panic!("{:?}", kind(&h, "Slanted")) };
    assert!(near3(picked.0, Vec3::Z), "the picked axis is stored: {picked:?}");
    assert_eq!(sixes(&mut h), 4);
}

/// A split made in a component with the component's Z as its direction, the component then
/// turned 90° about X, so that direction points along world −Y. Edit Feature shows it where it
/// points, (0, −1, 0) in world axes with Keep ticked, not as the world Z axis picked, and OK on
/// the unchanged dialog stores the component's Z again. The world Y axis picked then is mapped
/// into the component, where it is −Z: the same cut. On the 40 × 30 × 20 box a 3D line along the
/// top at y = 15 cuts it into two halves of 40 · 15 = 600 mm² (the 30 × 20 ends are 600 mm² too).
#[test]
fn a_saved_axis_direction_in_a_turned_component_is_shown_where_it_points() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"})).unwrap();
    marks(&mut h, &[("sketch.line3d", json!({"points": [[5, 15, 20], [35, 15, 20]]}))]);
    h.app.run("solid.split_face", json!({"faces": [[20, 5, 20]], "body": "B", "sketch": "Marks", "direction": [0, 0, 1], "name": "Down"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg"})).unwrap();
    let sixes = |h: &mut Harness| areas(h, "B").into_iter().filter(|a| close(*a, 600.0)).count();
    assert_eq!(sixes(&mut h), 4, "the ends and the two halves of the top");

    edit(&mut h, "Down");
    let (picks, shown, keep) = values(&h);
    assert!(picks[2].is_empty(), "not shown as a world axis picked: {:?}", picks[2]);
    let shown = shown.expect("the saved direction is shown");
    assert!(keep && near3(shown, Vec3::new(0.0, -1.0, 0.0)), "shown in world axes: {shown:?}");
    ok(&mut h);
    let FeatureKind::SplitFace { direction: Some(kept), .. } = kind(&h, "Down") else { panic!("{:?}", kind(&h, "Down")) };
    assert!(near3(kept.0, Vec3::Z), "OK on the unchanged edit keeps the component's Z: {kept:?}");
    assert_eq!(sixes(&mut h), 4);

    // A world axis picked is stored in the component's frame: world Y is the component's −Z.
    edit(&mut h, "Down");
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    ok(&mut h);
    let FeatureKind::SplitFace { direction: Some(picked), .. } = kind(&h, "Down") else { panic!("{:?}", kind(&h, "Down")) };
    assert!(near3(picked.0, Vec3::new(0.0, 0.0, -1.0)), "world Y is stored as the component's −Z: {picked:?}");
    assert_eq!(sixes(&mut h), 4);
}

/// A part's origin axis picked by its Browser row while the part's Origin folder is off (as it is
/// by default) is a Direction the dialog sends, as it is for Ruled Surface and Sweep (#29270): the
/// part is turned 90° about Z, so its X axis is sent as world Y.
#[test]
fn a_parts_hidden_origin_axis_is_a_direction() {
    let mut h = Harness::new();
    let created = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg"})).unwrap();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(30.0)]);
    h.frames(2);
    assert!(h.app.session.visibility.shown_component_origins.is_empty(), "the part's Origin is off");
    let axis = Sel::Axis { name: solidcraft_engine::origins::key(&[occurrence], "X"), feature: None };
    let d = split_dialog(&h, ON_SHEET, wires.iter().map(|id| wire(sketch, id)).collect(), Some(axis));
    let (_, p) = apply_commands(&h.app, &d).unwrap().remove(0);
    let sent: Vec<f64> = p["direction"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!(sent[0].abs() < 1e-9 && (sent[1] - 1.0).abs() < 1e-9 && sent[2].abs() < 1e-9, "{p}");
}

/// A split saved with every 3D curve of a sketch that has no planar curves (none named, as the
/// command makes it) comes back with those curves picked, and OK keeps it naming none.
#[test]
fn a_split_with_every_3d_curve_stays_so_in_an_edit() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(30.0)]);
    h.app.run("solid.split_face", json!({"faces": [[20, 8, 15]], "body": "Sheet", "sketch": "Marks", "name": "Every"})).unwrap();
    let made = kind(&h, "Every");
    assert!(matches!(&made, FeatureKind::SplitFace { wires, .. } if wires.is_empty()), "{made:?}");
    edit(&mut h, "Every");
    let picked: Vec<Sel> = wires.iter().map(|id| wire(sketch, id)).collect();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, picked);
    ok(&mut h);
    assert_eq!(kind(&h, "Every"), made);
    assert_eq!(areas(&mut h, "Sheet").len(), 2);
}

/// What the dialog refuses itself, in the user's words: a plane picked with a direction (a plane
/// cuts along itself), a direction that is no axis, line or edge, 3D curves picked with a curve of
/// a planar sketch, and a plane among curves.
#[test]
fn the_dialog_refuses_tools_it_cannot_send() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(30.0), ("sketch.line", json!({"points": [[0, -5], [40, -5]]}))]);
    let [line] = wires.as_slice() else { panic!("{wires:?}") };
    let planar = sketch_curves(&h, sketch).1;
    let [flat] = planar.as_slice() else { panic!("{planar:?}") };
    let refusal = |d: &Dialog| apply_commands(&h.app, d).unwrap_err();

    let d = split_dialog(&h, ON_SHEET, vec![Sel::Plane { name: "YZ".into(), feature: None }], Some(Sel::Axis { name: "Y".into(), feature: None }));
    assert_eq!(refusal(&d), h.app.tr("ui.split_face_direction_needs_curves"));
    let d = split_dialog(&h, ON_SHEET, vec![wire(sketch, line)], Some(Sel::Plane { name: "XY".into(), feature: None }));
    assert_eq!(refusal(&d), h.app.tr("ui.split_face_direction_pick"));
    let d = split_dialog(&h, ON_SHEET, vec![wire(sketch, line), wire(sketch, flat)], None);
    assert_eq!(refusal(&d), h.app.tr("ui.split_face_mixed_curves"));
    // A plane among curves never reaches OK from the view (the last pick replaces it), but is
    // refused if it does.
    let d = split_dialog(&h, ON_SHEET, vec![wire(sketch, line), Sel::Plane { name: "YZ".into(), feature: None }], None);
    assert_eq!(refusal(&d), h.app.tr("ui.split_face_one_tool"));
    // The planar curve alone is the planar sketch tool, as before: the sketch, its loops joined.
    let d = split_dialog(&h, ON_SHEET, vec![wire(sketch, flat)], None);
    let (_, p) = apply_commands(&h.app, &d).unwrap().remove(0);
    assert_eq!((&p["sketch"], &p["loops"]), (&json!(sketch), &json!(true)), "{p}");
    assert!(p.get("wires").is_none(), "{p}");
}

/// Whether the window draws `text` (whole, or as part of a longer text).
fn drawn(h: &Harness, text: &str) -> bool {
    fn has(shape: &egui::Shape, text: &str) -> bool {
        match shape {
            egui::Shape::Text(t) => t.galley.text().contains(text),
            egui::Shape::Vec(shapes) => shapes.iter().any(|s| has(s, text)),
            _ => false,
        }
    }
    h.shapes.iter().any(|s| has(&s.shape, text))
}

/// The dialog's own refusals are drawn in the window while OK is held back, not only told to the
/// control port: a direction picked with a plane (as in the app, the YZ plane and the Y axis), a
/// direction that is no axis, line or edge, 3D curves with a curve of a planar sketch, and a
/// curve gone from its sketch. Nothing picked yet draws no refusal (the pick fields ask).
#[test]
fn the_dialogs_refusals_are_drawn_in_the_window() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(30.0), ("sketch.line", json!({"points": [[0, -5], [40, -5]]}))]);
    let [line] = wires.as_slice() else { panic!("{wires:?}") };
    let planar = sketch_curves(&h, sketch).1;
    let [flat] = planar.as_slice() else { panic!("{planar:?}") };
    let (yz, xy, y) = (
        Sel::Plane { name: "YZ".into(), feature: None },
        Sel::Plane { name: "XY".into(), feature: None },
        Sel::Axis { name: "Y".into(), feature: None },
    );
    let cases = [
        (vec![yz], Some(y), "ui.split_face_direction_needs_curves"),
        (vec![wire(sketch, line)], Some(xy), "ui.split_face_direction_pick"),
        (vec![wire(sketch, line), wire(sketch, flat)], None, "ui.split_face_mixed_curves"),
        (vec![wire(sketch, "gone")], None, "ui.split_face_curve_gone"),
    ];
    for (tool, direction, key) in cases {
        let refusal = h.app.tr(key).to_string();
        h.app.dialog = Some(split_dialog(&h, ON_SHEET, tool, direction));
        h.frames(4);
        let d = h.app.dialog.as_ref().expect("the dialog stays open");
        assert_eq!(apply_commands(&h.app, d).unwrap_err(), refusal, "{key}");
        assert!(crate::scenario::rect_of("dialog:split_face_refusal").is_some(), "{key}: the refusal row");
        assert!(drawn(&h, &refusal), "{key}: {refusal:?} is drawn");
    }
    h.app.dialog = Some(Dialog::for_command(&h.app, "solid.split_face").unwrap());
    h.frames(4);
    assert!(crate::scenario::rect_of("dialog:split_face_refusal").is_none(), "nothing picked: no refusal");
}

/// A 3D curve saved in a split but since deleted from its sketch (Edit Feature still picks it) is
/// refused, alone or with curves that are still there: the split never falls back to the sketch's
/// planar curves.
#[test]
fn a_curve_no_longer_in_its_sketch_is_refused() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(30.0), ("sketch.line", json!({"points": [[0, -5], [40, -5]]}))]);
    let [line] = wires.as_slice() else { panic!("{wires:?}") };
    let gone = wire(sketch, "gone");
    for tool in [vec![gone.clone()], vec![wire(sketch, line), gone]] {
        let d = split_dialog(&h, ON_SHEET, tool, None);
        assert_eq!(apply_commands(&h.app, &d).unwrap_err(), h.app.tr("ui.split_face_curve_gone"));
    }
}

/// The tool keeps what one split can take: a plane or a face picked replaces the other picks, and
/// a curve picked replaces a plane, a face or curves of another sketch.
#[test]
fn a_pick_replaces_tool_picks_that_cannot_go_with_it() {
    let plane = Sel::Plane { name: "XY".into(), feature: None };
    let tidy = |mut picks: Vec<Sel>| {
        crate::dialogs_surface::tidy_split_tool(&mut picks);
        picks
    };
    assert_eq!(tidy(vec![wire(3, "w1"), wire(3, "w2")]), vec![wire(3, "w1"), wire(3, "w2")]);
    assert_eq!(tidy(vec![wire(3, "w1"), plane.clone()]), vec![plane.clone()]);
    assert_eq!(tidy(vec![plane, wire(3, "w1")]), vec![wire(3, "w1")]);
    assert_eq!(tidy(vec![wire(3, "w1"), wire(5, "w1")]), vec![wire(5, "w1")]);
    assert_eq!(tidy(Vec::new()), Vec::new());
}

/// Picked in the view, a plane is the tool as it was before 3D curves: clicked again it stays
/// picked, and another plane replaces it. 3D curves add up and, clicked again, come out.
#[test]
fn a_plane_clicked_again_stays_the_tool() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(10.0), line_on_sheet(30.0)]);
    let [w1, w2] = wires.as_slice() else { panic!("{wires:?}") };
    let (yz, xy) = (Sel::Plane { name: "YZ".into(), feature: None }, Sel::Plane { name: "XY".into(), feature: None });
    let mut d = split_dialog(&h, ON_SHEET, Vec::new(), None);
    assert_eq!(d.inputs.len(), 3);
    let s = &h.app.session;
    // Each click is in the Splitting tool field: a plane picked moves the dialog on to the next
    // input, as it did before 3D curves.
    d.active = 1;
    d.pick(s, yz.clone());
    d.active = 1;
    d.pick(s, yz.clone());
    assert_eq!(d.inputs[1].items, vec![yz.clone()], "a second click keeps the plane");
    d.active = 1;
    d.pick(s, xy.clone());
    assert_eq!(d.inputs[1].items, vec![xy], "another plane replaces it");
    d.active = 1;
    d.pick(s, wire(sketch, w1));
    d.pick(s, wire(sketch, w2));
    crate::dialogs_surface::tidy_split_tool(&mut d.inputs[1].items);
    assert_eq!(d.inputs[1].items, vec![wire(sketch, w1), wire(sketch, w2)], "3D curves add up");
    d.pick(s, wire(sketch, w1));
    assert_eq!(d.inputs[1].items, vec![wire(sketch, w2)], "a 3D curve clicked again comes out");
}

/// A plane picked as the tool is one pick, as the Splitting tool took it before 3D curves: the
/// field shows the plane by name, takes no more picks, and the dialog moves on to the Direction.
#[test]
fn a_plane_picked_as_the_tool_shows_its_name_and_moves_on() {
    let mut h = Harness::new();
    sheet_with(&mut h, &[line_on_sheet(30.0)]);
    let yz = Sel::Plane { name: "YZ".into(), feature: None };
    let mut d = split_dialog(&h, ON_SHEET, Vec::new(), None);
    d.active = 1;
    d.pick(&h.app.session, yz.clone());
    assert_eq!(d.inputs[1].items, vec![yz.clone()]);
    assert!(!d.inputs[1].multi, "one pick, as before 3D curves");
    assert_eq!(d.active, 2, "the dialog moves on to the next input");
    let label = crate::dialogs::selection_label(&h.app.session, h.app.preferences.origin_plane_names, &d, &d.inputs[1], &yz);
    h.app.dialog = Some(d);
    h.frames(4);
    assert!(drawn(&h, &label), "the field shows the plane by name: {label}");
    assert!(!h.app.dialog.as_ref().unwrap().inputs[1].multi, "still one pick once drawn");
}

/// A 3D curve picked as the tool makes it take several picks: the dialog stays on the tool, and a
/// second 3D curve adds to the first. A plane picked then is the one pick again, and moves on.
#[test]
fn a_3d_curve_pick_makes_the_tool_take_several() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(10.0), line_on_sheet(30.0)]);
    let [w1, w2] = wires.as_slice() else { panic!("{wires:?}") };
    let mut d = split_dialog(&h, ON_SHEET, Vec::new(), None);
    d.active = 1;
    let s = &h.app.session;
    d.pick(s, wire(sketch, w1));
    assert!(d.inputs[1].multi, "3D curves take several picks");
    assert_eq!(d.active, 1, "the dialog stays on the tool for more curves");
    d.pick(s, wire(sketch, w2));
    assert_eq!(d.inputs[1].items, vec![wire(sketch, w1), wire(sketch, w2)], "a second 3D curve adds to the first");
    let yz = Sel::Plane { name: "YZ".into(), feature: None };
    d.pick(s, yz.clone());
    assert_eq!(d.inputs[1].items, vec![yz]);
    assert!(!d.inputs[1].multi && d.active == 2, "a plane is one pick again, and the dialog moves on");
}

/// Edit Feature on a split made with a plane (as before 3D curves) opens the tool as one pick; on
/// a split made with 3D curves it opens taking several. The plane splits the top of a box set
/// below the sheet; the curves split the sheet.
#[test]
fn an_edit_opens_the_tool_as_it_was_picked() {
    let mut h = Harness::new();
    let (_, wires) = sheet_with(&mut h, &[line_on_sheet(10.0), line_on_sheet(30.0)]);
    // A box below the sheet, its top across the YZ plane.
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "center": [0, 0, -50], "body_name": "B"})).unwrap();
    h.app.run("solid.split_face", json!({"faces": [[5, 5, -40]], "body": "B", "plane": "YZ", "name": "ByPlane"})).unwrap();
    edit(&mut h, "ByPlane");
    let d = h.app.dialog.as_ref().expect("the dialog is open");
    assert!(matches!(d.inputs[1].items.as_slice(), [Sel::Plane { .. }]), "{:?}", d.inputs[1].items);
    assert!(!d.inputs[1].multi, "a plane split reopens with one pick");
    h.app.dialog = None;
    h.app.run("solid.split_face", json!({"faces": [[20, 8, 15]], "body": "Sheet", "sketch": "Marks", "wires": wires, "name": "ByCurves"})).unwrap();
    edit(&mut h, "ByCurves");
    let d = h.app.dialog.as_ref().expect("the dialog is open");
    assert_eq!(d.inputs[1].items.len(), 2, "{:?}", d.inputs[1].items);
    assert!(d.inputs[1].multi, "a 3D-curve split reopens taking several");
}

/// A 3D curve selected in the open sketch before Split Face starts (a selection there holds it
/// without its sketch's id) stays in the tool when another curve of that sketch is picked in the
/// view (which names the sketch): both are sent, as each one picked splits.
#[test]
fn a_3d_curve_selected_in_the_open_sketch_stays_when_another_is_picked() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(10.0), line_on_sheet(30.0)]);
    let [w1, w2] = wires.as_slice() else { panic!("{wires:?}") };
    h.app.run("sketch.edit", json!({"sketch": "Marks"})).unwrap();
    h.app.session.selection = vec![Sel::SketchCurve { id: w1.clone(), sketch: None }];
    h.app.start("solid.split_face");
    h.frames(3);
    let face = crate::dialogs::face_sel(&h.app.session, ON_SHEET).expect("a face at the point");
    let d = h.app.dialog.as_mut().expect("Split Face is open");
    assert_eq!(d.inputs[1].items.len(), 1, "the selected curve is the tool: {:?}", d.inputs[1].items);
    d.inputs[0].items = vec![face];
    d.active = 1;
    d.pick(&h.app.session, wire(sketch, w2));
    h.frames(2);
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(p["wires"], json!([w1, w2]), "{p}");
}

/// The remove action on the card of 3D curve `id` of the sketch `Marks`.
fn card_remove(id: &str) -> String {
    format!("dialog:list:Splitting tool:Marks · curve {id}:remove")
}

/// Whether the card of 3D curve `id` of `Marks` is drawn (its remove action is).
fn card_shown(id: &str) -> bool {
    crate::scenario::handle_at(&card_remove(id)).is_some()
}

/// The dialog's values: the picks of each input and the saved direction with its tick.
fn values(h: &Harness) -> (Vec<Vec<Sel>>, Option<Vec3>, bool) {
    let d = h.app.dialog.as_ref().expect("the dialog is open");
    let Kind::Surface(Surf::SplitFace { direction, keep_direction, .. }) = &d.kind else { panic!("{:?}", d.kind) };
    (d.inputs.iter().map(|i| i.items.clone()).collect(), *direction, *keep_direction)
}

/// The 3D curves picked as the tool show one card each, named by sketch and curve, and the cards
/// follow the picks made in the view. A plane, or a curve of a planar sketch, is one reference:
/// its pick field shows it, with no card.
#[test]
fn each_3d_curve_picked_has_its_own_card() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(10.0), line_on_sheet(20.0), line_on_sheet(30.0)]);
    let [w1, w2, w3] = wires.as_slice() else { panic!("{wires:?}") };
    for n in 1..=3 {
        let picked: Vec<Sel> = wires.iter().take(n).map(|id| wire(sketch, id)).collect();
        h.app.dialog = Some(split_dialog(&h, ON_SHEET, picked, None));
        h.frames(4);
        let cards = wires.iter().filter(|id| card_shown(id)).count();
        assert_eq!(cards, n, "{n} curves picked: {n} cards");
        assert!(wires.iter().take(n).all(|id| card_shown(id)), "each picked curve has its card");
        assert!(drawn(&h, &format!("Marks · curve {}", wires[n - 1])), "the card names its curve");
    }
    // A curve picked in the view adds its card; clicked again, its card goes.
    h.app.dialog = Some(split_dialog(&h, ON_SHEET, vec![wire(sketch, w1)], None));
    h.app.dialog.as_mut().unwrap().active = 1;
    let app = &mut h.app;
    app.dialog.as_mut().unwrap().pick(&app.session, wire(sketch, w2));
    h.frames(4);
    assert!(card_shown(w1) && card_shown(w2) && !card_shown(w3));
    let app = &mut h.app;
    app.dialog.as_mut().unwrap().pick(&app.session, wire(sketch, w1));
    h.frames(4);
    assert!(!card_shown(w1) && card_shown(w2), "the card follows the pick");

    // One reference: no cards.
    h.app.dialog = Some(split_dialog(&h, ON_SHEET, vec![Sel::Plane { name: "YZ".into(), feature: None }], None));
    h.frames(4);
    assert!(wires.iter().all(|id| !card_shown(id)) && !drawn(&h, "Marks · curve"), "a plane has no card");
    let mut p = Harness::new();
    let (flat_sketch, _) = sheet_with(&mut p, &[("sketch.line", json!({"points": [[0, -5], [40, -5]]}))]);
    let planar = sketch_curves(&p, flat_sketch).1;
    let [flat] = planar.as_slice() else { panic!("{planar:?}") };
    p.app.dialog = Some(split_dialog(&p, ON_SHEET, vec![wire(flat_sketch, flat)], None));
    p.frames(4);
    assert!(!card_shown(flat), "a planar sketch's curve has no card");
}

/// A card's remove action takes out its own curve and nothing else: the other curves, the faces
/// and the direction picked stay as they were.
#[test]
fn removing_a_card_removes_only_its_curve() {
    let mut h = Harness::new();
    let (sketch, wires) = sheet_with(&mut h, &[line_on_sheet(10.0), line_on_sheet(20.0), line_on_sheet(30.0)]);
    let [w1, w2, w3] = wires.as_slice() else { panic!("{wires:?}") };
    let y = Sel::Axis { name: "Y".into(), feature: None };
    let picked = vec![wire(sketch, w1), wire(sketch, w2), wire(sketch, w3)];
    h.app.dialog = Some(split_dialog(&h, ON_SHEET, picked, Some(y.clone())));
    h.frames(4);
    let (before, direction, keep) = values(&h);
    h.step(&json!({"click": {"handle": card_remove(w2)}})).unwrap();
    h.frames(4);
    let (after, direction_after, keep_after) = values(&h);
    assert_eq!(after[1], vec![wire(sketch, w1), wire(sketch, w3)], "only the curve of that card");
    assert_eq!((&after[0], &after[2]), (&before[0], &before[2]), "the faces and the direction stay");
    assert_eq!((direction_after, keep_after), (direction, keep));
    assert!(card_shown(w1) && !card_shown(w2) && card_shown(w3), "its card goes, the others stay");
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!((&p["wires"], &p["direction"]), (&json!([w1, w3]), &json!([0.0, 1.0, 0.0])), "{p}");
}

/// Each control changes its own value only. In an edit of a split with a saved direction:
/// "Keep the saved direction" changes only its tick; a direction picked, or cleared, changes only
/// the Direction pick (the tick stays; its tip says a picked direction is used instead); a curve
/// picked changes only the tool; a card removed changes only the tool.
#[test]
fn no_control_changes_another_controls_value() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"})).unwrap();
    let (sketch, wires) = marks(
        &mut h,
        &[("sketch.line3d", json!({"points": [[5, 15, 20], [35, 15, 20]]})), ("sketch.line3d", json!({"points": [[5, 5, 20], [35, 5, 20]]}))],
    );
    let [w1, w2] = wires.as_slice() else { panic!("{wires:?}") };
    h.app
        .run(
            "solid.split_face",
            json!({"faces": [[20, 10, 20]], "body": "B", "sketch": "Marks", "wires": [w1], "direction": [0.0, 0.6, 0.8], "name": "Slanted"}),
        )
        .unwrap();
    edit(&mut h, "Slanted");
    let start = values(&h);
    assert_eq!((start.0[1].clone(), start.1, start.2), (vec![wire(sketch, w1)], Some(Vec3::new(0.0, 0.6, 0.8)), true));
    let tip = solidcraft_ui_text::tr_by_id("ui.split_face_keep_direction_tip");
    assert!(tip.contains("direction picked is used instead"), "the tip says which applies: {tip:?}");

    // The tick: its own value only.
    h.step(&json!({"widget": "Keep the saved direction"})).unwrap();
    h.frames(2);
    let ticked = values(&h);
    assert_eq!((&ticked.0, ticked.1, ticked.2), (&start.0, start.1, false), "only the tick changed");
    h.step(&json!({"widget": "Keep the saved direction"})).unwrap();
    h.frames(2);
    assert_eq!(values(&h), start);

    // A direction picked, then cleared: the Direction pick only.
    let z = Sel::Axis { name: "Z".into(), feature: None };
    let app = &mut h.app;
    let d = app.dialog.as_mut().unwrap();
    d.active = 2;
    d.pick(&app.session, z.clone());
    h.frames(2);
    let picked = values(&h);
    assert_eq!((&picked.0[..2], &picked.0[2], picked.1, picked.2), (&start.0[..2], &vec![z], start.1, start.2), "only the Direction pick");
    h.app.dialog.as_mut().unwrap().inputs[2].items.clear();
    h.frames(2);
    assert_eq!(values(&h), start);

    // A curve picked in the view: the tool only.
    let app = &mut h.app;
    let d = app.dialog.as_mut().unwrap();
    d.active = 1;
    d.pick(&app.session, wire(sketch, w2));
    h.frames(4);
    let added = values(&h);
    assert_eq!(added.0[1], vec![wire(sketch, w1), wire(sketch, w2)]);
    assert_eq!((&added.0[0], &added.0[2], added.1, added.2), (&start.0[0], &start.0[2], start.1, start.2), "only the tool");

    // A card removed: the tool only.
    h.step(&json!({"click": {"handle": card_remove(w1)}})).unwrap();
    h.frames(4);
    let removed = values(&h);
    assert_eq!(removed.0[1], vec![wire(sketch, w2)]);
    assert_eq!((&removed.0[0], &removed.0[2], removed.1, removed.2), (&start.0[0], &start.0[2], start.1, start.2), "only the tool");
}

/// A split the command refuses leaves the design unchanged and says why in the dialog: on a box,
/// a 3D line across the top swept along Y lies in the top all along, so it cannot cut across it.
#[test]
fn a_refused_split_leaves_the_design_unchanged() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "B"})).unwrap();
    let (sketch, wires) = marks(&mut h, &[("sketch.line3d", json!({"points": [[5, 15, 20], [35, 15, 20]]}))]);
    let [line] = wires.as_slice() else { panic!("{wires:?}") };
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let d = split_dialog(&h, Vec3::new(20.0, 10.0, 20.0), vec![wire(sketch, line)], Some(Sel::Axis { name: "Y".into(), feature: None }));
    h.app.dialog = Some(d);
    h.frames(4);
    // OK may be held back while the preview fails; pressed or not, nothing is made.
    let _ = h.step(&json!({"widget":"OK"}));
    for _ in 0..50 {
        h.frames(1);
    }
    let d = h.app.dialog.as_ref().expect("the dialog stays open");
    let said = d.error.clone().or_else(|| h.app.preview.error.clone()).unwrap_or_default();
    assert!(said.contains("tangent"), "the command's refusal is shown: {said:?}");
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
}
